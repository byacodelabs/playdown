//! Deciding when a session deserves a notification. Pure: it only looks at the
//! `sessions` events a computer sends, so it is tested on the host.
//!
//! The first snapshot after connecting is a baseline and never alerts (a
//! session that was already waiting before the app looked is old news).
//! After that: `→ blocked` is "needs you", `working → done` is "finished".
//! The same session does not alert twice within `COOLDOWN` seconds.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

pub const COOLDOWN: u64 = 30;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Prefs {
    /// Master switch for the background connection (foreground service).
    pub keep_connected: bool,
    pub notify_blocked: bool,
    pub notify_done: bool,
    /// Show the project and session name on the lock screen too.
    pub show_text_on_lock: bool,
    /// Project folders (as the computer reports them) that never alert.
    pub muted: Vec<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { keep_connected: false, notify_blocked: true, notify_done: true, show_text_on_lock: false, muted: vec![] }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Blocked,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub kind: Kind,
    pub session: String,
    /// Session label (what the user calls it).
    pub name: String,
    /// "claude-ui" or "terminal".
    pub surface: String,
    pub ws: String,
    pub project: String,
    pub root: String,
}

#[derive(Default)]
pub struct Tracker {
    seen: HashMap<String, String>,
    last_alert: HashMap<String, u64>,
    baseline: bool,
    roots: HashMap<String, (String, String)>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

impl Tracker {
    /// `{ev:"workspaces", workspaces:[{ws,root,name,..}]}` → remember names.
    pub fn workspaces(&mut self, ev: &Value) {
        if let Some(a) = ev.get("workspaces").and_then(|x| x.as_array()) {
            self.roots = a.iter().map(|w| (s(w, "ws").to_string(), (s(w, "root").to_string(), s(w, "name").to_string()))).collect();
        }
    }

    /// `{ev:"sessions", sessions:[{id,label,status,kind?,ws?}]}`. `now` in seconds.
    pub fn sessions(&mut self, ev: &Value, now: u64, p: &Prefs) -> Vec<Alert> {
        let list = match ev.get("sessions").and_then(|x| x.as_array()) {
            Some(l) => l,
            None => return vec![],
        };
        let mut out = vec![];
        let mut next: HashMap<String, String> = HashMap::new();
        for x in list {
            let id = s(x, "id").to_string();
            if id.is_empty() {
                continue;
            }
            let st = s(x, "status").to_string();
            let before = self.seen.get(&id).cloned();
            next.insert(id.clone(), st.clone());
            if !self.baseline {
                continue;
            }
            let kind = match (before.as_deref(), st.as_str()) {
                (b, "blocked") if b != Some("blocked") => Some(Kind::Blocked),
                (Some("working"), "done") => Some(Kind::Done),
                _ => None,
            };
            let Some(kind) = kind else { continue };
            if (kind == Kind::Blocked && !p.notify_blocked) || (kind == Kind::Done && !p.notify_done) {
                continue;
            }
            let ws = { let w = s(x, "ws"); if w.is_empty() { "main" } else { w } }.to_string();
            let (root, project) = self.roots.get(&ws).cloned().unwrap_or_default();
            if p.muted.iter().any(|m| !m.is_empty() && *m == root) {
                continue;
            }
            if let Some(t) = self.last_alert.get(&id) {
                if now.saturating_sub(*t) < COOLDOWN {
                    continue;
                }
            }
            self.last_alert.insert(id.clone(), now);
            let name = { let l = s(x, "custom"); if l.is_empty() { s(x, "label") } else { l } }.to_string();
            out.push(Alert {
                kind,
                session: id,
                name,
                surface: if s(x, "kind") == "claude-ui" { "claude-ui".into() } else { "terminal".into() },
                ws,
                project,
                root,
            });
        }
        self.seen = next;
        self.baseline = true;
        self.last_alert.retain(|k, _| self.seen.contains_key(k));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ev(items: &[(&str, &str, &str)]) -> Value {
        json!({"ev":"sessions","sessions": items.iter().map(|(i,st,ws)| json!({"id":i,"label":format!("L{i}"),"status":st,"ws":ws})).collect::<Vec<_>>()})
    }

    #[test]
    fn first_snapshot_is_baseline() {
        let mut t = Tracker::default();
        assert!(t.sessions(&ev(&[("a", "blocked", "main")]), 100, &Prefs::default()).is_empty());
        // still blocked: not a transition
        assert!(t.sessions(&ev(&[("a", "blocked", "main")]), 200, &Prefs::default()).is_empty());
    }

    #[test]
    fn working_to_blocked_and_done_alert() {
        let mut t = Tracker::default();
        let p = Prefs::default();
        t.sessions(&ev(&[("a", "working", "main"), ("b", "working", "main")]), 100, &p);
        let r = t.sessions(&ev(&[("a", "blocked", "main"), ("b", "done", "main")]), 101, &p);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].kind, Kind::Blocked);
        assert_eq!(r[1].kind, Kind::Done);
        assert_eq!(r[0].name, "La");
    }

    #[test]
    fn idle_to_done_is_not_finished_work() {
        let mut t = Tracker::default();
        let p = Prefs::default();
        t.sessions(&ev(&[("a", "idle", "main")]), 100, &p);
        assert!(t.sessions(&ev(&[("a", "done", "main")]), 101, &p).is_empty());
    }

    #[test]
    fn new_session_that_starts_blocked_alerts() {
        let mut t = Tracker::default();
        let p = Prefs::default();
        t.sessions(&ev(&[]), 100, &p);
        assert_eq!(t.sessions(&ev(&[("a", "blocked", "main")]), 101, &p).len(), 1);
    }

    #[test]
    fn cooldown_stops_flapping() {
        let mut t = Tracker::default();
        let p = Prefs::default();
        t.sessions(&ev(&[("a", "working", "main")]), 100, &p);
        assert_eq!(t.sessions(&ev(&[("a", "blocked", "main")]), 101, &p).len(), 1);
        t.sessions(&ev(&[("a", "working", "main")]), 105, &p);
        assert!(t.sessions(&ev(&[("a", "blocked", "main")]), 110, &p).is_empty(), "within 30 s");
        t.sessions(&ev(&[("a", "working", "main")]), 150, &p);
        assert_eq!(t.sessions(&ev(&[("a", "blocked", "main")]), 160, &p).len(), 1);
    }

    #[test]
    fn prefs_and_mutes_apply() {
        let mut t = Tracker::default();
        t.workspaces(&json!({"workspaces":[{"ws":"win-1","root":"/p/x","name":"x"}]}));
        let mut p = Prefs::default();
        t.sessions(&ev(&[("a", "working", "win-1"), ("b", "working", "main")]), 100, &p);
        p.muted = vec!["/p/x".into()];
        let r = t.sessions(&ev(&[("a", "blocked", "win-1"), ("b", "blocked", "main")]), 101, &p);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].session, "b");
        p.notify_blocked = false;
        t.sessions(&ev(&[("b", "working", "main")]), 200, &p);
        assert!(t.sessions(&ev(&[("b", "blocked", "main")]), 201, &p).is_empty());
    }

    #[test]
    fn project_name_comes_from_workspaces() {
        let mut t = Tracker::default();
        t.workspaces(&json!({"workspaces":[{"ws":"win-1","root":"/p/x","name":"x"}]}));
        let p = Prefs::default();
        t.sessions(&ev(&[("a", "working", "win-1")]), 1, &p);
        let r = t.sessions(&ev(&[("a", "blocked", "win-1")]), 2, &p);
        assert_eq!(r[0].project, "x");
        assert_eq!(r[0].root, "/p/x");
    }
}
