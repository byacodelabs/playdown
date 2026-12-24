//! Keeps one quiet connection per paired computer while "Keep connected" is on,
//! so the phone can say "a session needs you" with the app closed. Same token,
//! same companion, same rules as the page's own link: nothing new is trusted.

use crate::alerts::{Alert, Kind, Prefs, Tracker};
use crate::link::connect;
use crate::platform::{self, Post};
use crate::store::{access_from_hello, now, Computer, Store};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::Message;

const PING: Duration = Duration::from_secs(15);
const IDLE: Duration = Duration::from_secs(40);
/// How long a Claude chat gets to tell us what it is asking before we post anyway.
const ASK_WAIT: Duration = Duration::from_secs(3);

#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
pub struct Status {
    pub id: String,
    pub name: String,
    /// "connecting" | "connected" | "offline" | "revoked"
    pub state: String,
}

struct Running {
    stop: Arc<Notify>,
    cmd: UnboundedSender<String>,
}

#[derive(Default)]
pub struct Monitors {
    running: Mutex<HashMap<String, Running>>,
    status: Arc<Mutex<HashMap<String, Status>>>,
}

pub fn notification_key(computer: &str, session: &str) -> String {
    format!("{computer}/{session}")
}

/// The words on the notification. Private by default: the lock screen only
/// says that something needs you.
pub fn compose(computer_name: &str, computer: &str, a: &Alert, req: Option<&Value>, p: &Prefs, can_act: bool) -> Post {
    let place = if a.project.is_empty() { computer_name.to_string() } else { format!("{} · {}", a.project, computer_name) };
    let (title, text) = match a.kind {
        Kind::Blocked => {
            let what = req
                .and_then(|r| {
                    let n = r.get("n").and_then(|x| x.as_str()).unwrap_or("");
                    let d = r.get("cmd").or_else(|| r.get("d")).or_else(|| r.get("v")).and_then(|x| x.as_str()).unwrap_or("");
                    if n.is_empty() { None } else if d.is_empty() { Some(n.to_string()) } else { Some(format!("{n}: {}", d.chars().take(120).collect::<String>())) }
                })
                .unwrap_or_else(|| a.name.clone());
            (format!("Needs you — {place}"), what)
        }
        Kind::Done => (format!("Finished — {place}"), a.name.clone()),
    };
    Post {
        key: notification_key(computer, &a.session),
        title,
        text,
        public_title: "Playdown".into(),
        public_text: match a.kind {
            Kind::Blocked => "A session needs you".into(),
            Kind::Done => "A session finished".into(),
        },
        lock_visible: p.show_text_on_lock,
        computer: computer.into(),
        ws: a.ws.clone(),
        session: a.session.clone(),
        req: if can_act { req.and_then(|r| r.get("r")).and_then(|x| x.as_str()).unwrap_or("").to_string() } else { String::new() },
    }
}

/// A permission we can answer from a button: a plain tool request, not a
/// question with options or a plan to approve.
fn simple_request(pending: &Value) -> Option<&Value> {
    let first = pending.as_array()?.first()?;
    let r = first.get("r").and_then(|x| x.as_str()).unwrap_or("");
    if r.is_empty() || first.get("q").is_some() || first.get("plan").is_some() {
        return None;
    }
    Some(first)
}

impl Monitors {
    pub fn statuses(&self) -> Vec<Status> {
        let mut v: Vec<Status> = self.status.lock().unwrap().values().cloned().collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    /// Start monitors for every computer if `keep_connected`, stop the rest.
    /// Safe to call as often as needed (pairing, forgetting, a prefs change).
    pub fn reconcile(&self, store: &Arc<Store>, prefs: &Arc<Mutex<Prefs>>) {
        let want: Vec<Computer> = if prefs.lock().unwrap().keep_connected {
            store.list().iter().filter_map(|c| store.get(&c.id)).collect()
        } else {
            vec![]
        };
        let mut run = self.running.lock().unwrap();
        let ids: Vec<String> = want.iter().map(|c| c.id.clone()).collect();
        run.retain(|id, r| {
            let keep = ids.contains(id);
            if !keep {
                r.stop.notify_one();
            }
            keep
        });
        self.status.lock().unwrap().retain(|id, _| ids.contains(id));
        for c in want {
            if run.contains_key(&c.id) {
                continue;
            }
            let stop = Arc::new(Notify::new());
            let (tx, rx) = unbounded_channel();
            run.insert(c.id.clone(), Running { stop: stop.clone(), cmd: tx });
            let (status, prefs) = (self.status.clone(), prefs.clone());
            tauri::async_runtime::spawn(watch(c, store.clone(), stop, rx, status, prefs));
        }
        drop(run);
        let n = self.status.lock().unwrap().len().max(ids.len());
        platform::service(!ids.is_empty(), &format!("Watching {n} computer{}", if n == 1 { "" } else { "s" }));
    }

    pub fn stop_all(&self) {
        for (_, r) in self.running.lock().unwrap().drain() {
            r.stop.notify_one();
        }
        self.status.lock().unwrap().clear();
        platform::service(false, "");
    }

    /// Allow / Deny pressed on a notification.
    pub fn action(&self, computer: &str, session: &str, req: &str, act: &str) -> bool {
        let op = match act {
            "allow" => "ui_allow",
            "deny" => "ui_deny",
            _ => return false,
        };
        let line = json!({ "op": op, "id": session, "req": req }).to_string();
        self.running.lock().unwrap().get(computer).is_some_and(|r| r.cmd.send(line).is_ok())
    }
}

fn set(status: &Arc<Mutex<HashMap<String, Status>>>, c: &Computer, state: &str) {
    status.lock().unwrap().insert(c.id.clone(), Status { id: c.id.clone(), name: c.name.clone(), state: state.into() });
}

async fn watch(
    c: Computer,
    store: Arc<Store>,
    stop: Arc<Notify>,
    mut cmd: tokio::sync::mpsc::UnboundedReceiver<String>,
    status: Arc<Mutex<HashMap<String, Status>>>,
    prefs: Arc<Mutex<Prefs>>,
) {
    let mut backoff = 2u64;
    set(&status, &c, "connecting");
    loop {
        let conn = tokio::select! { r = connect(&c) => r, _ = stop.notified() => return };
        match conn {
            Ok((ws, _addr)) => {
                set(&status, &c, "connected");
                backoff = 2;
                if !session(&c, &store, ws, &stop, &mut cmd, &prefs).await {
                    return;
                }
                set(&status, &c, "offline");
            }
            Err(e) if e == "revoked" => {
                // Not coming back: say so once and stop knocking.
                set(&status, &c, "revoked");
                return;
            }
            Err(_) => set(&status, &c, "offline"),
        }
        tokio::select! { _ = tokio::time::sleep(Duration::from_secs(backoff)) => {}, _ = stop.notified() => return }
        backoff = (backoff * 2).min(30);
    }
}

/// One connection's life. false = told to stop.
async fn session(
    c: &Computer,
    store: &Arc<Store>,
    ws: crate::link::Ws,
    stop: &Notify,
    cmd: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    prefs: &Arc<Mutex<Prefs>>,
) -> bool {
    let (mut w, mut r) = ws.split();
    let mut tracker = Tracker::default();
    // What the stored value said at pairing; every `hello` corrects it.
    let mut can_act = c.access == "full";
    // Claude chats we attached to just to read the question.
    let mut asking: HashMap<String, (Alert, tokio::time::Instant)> = HashMap::new();
    let mut ping = tokio::time::interval(PING);
    let mut sweep = tokio::time::interval(Duration::from_secs(1));
    let mut last_rx = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = stop.notified() => { let _ = w.close().await; return false }
            _ = ping.tick() => {
                if last_rx.elapsed() > IDLE { return true }
                if w.send(Message::text("{\"op\":\"ping\"}")).await.is_err() { return true }
            }
            // Questions that never got an answer: post what we know.
            _ = sweep.tick(), if !asking.is_empty() => {
                let late: Vec<String> = asking.iter().filter(|(_, (_, t))| t.elapsed() > ASK_WAIT).map(|(k, _)| k.clone()).collect();
                for id in late {
                    if let Some((a, _)) = asking.remove(&id) {
                        let p = prefs.lock().unwrap().clone();
                        emit(c, &a, None, &p, false);
                        let _ = w.send(Message::text(json!({"op":"ui_detach","id":id}).to_string())).await;
                    }
                }
            }
            line = cmd.recv() => {
                let Some(line) = line else { return false };
                if w.send(Message::text(line)).await.is_err() { return true }
            }
            m = r.next() => {
                last_rx = tokio::time::Instant::now();
                let t = match m {
                    Some(Ok(Message::Text(t))) => t,
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return true,
                    Some(Ok(_)) => continue,
                };
                let Ok(ev) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                match ev.get("ev").and_then(|x| x.as_str()).unwrap_or("") {
                    "hello" => {
                        if let Some(a) = access_from_hello(&ev) {
                            can_act = a == "full";
                            store.set_access(&c.id, a);
                        }
                    }
                    "workspaces" => tracker.workspaces(&ev),
                    "sessions" => {
                        let p = prefs.lock().unwrap().clone();
                        for a in tracker.sessions(&ev, now(), &p) {
                            // A chat's question is worth reading first: the
                            // buttons answer that exact request.
                            if a.kind == Kind::Blocked && a.surface == "claude-ui" && can_act {
                                let _ = w.send(Message::text(json!({"op":"ui_attach","id":a.session}).to_string())).await;
                                asking.insert(a.session.clone(), (a, tokio::time::Instant::now()));
                            } else {
                                emit(c, &a, None, &p, false);
                            }
                        }
                    }
                    "ui" => {
                        let id = ev.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        if let Some((a, _)) = asking.remove(&id) {
                            let p = prefs.lock().unwrap().clone();
                            let pending = ev.get("pending").cloned().unwrap_or(Value::Null);
                            emit(c, &a, simple_request(&pending), &p, can_act);
                            let _ = w.send(Message::text(json!({"op":"ui_detach","id":id}).to_string())).await;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn emit(c: &Computer, a: &Alert, req: Option<&Value>, p: &Prefs, can_act: bool) {
    // The app is on screen: it already shows this.
    if platform::app_visible() {
        return;
    }
    platform::post(&compose(&c.name, &c.id, a, req, p, can_act));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(kind: Kind) -> Alert {
        Alert { kind, session: "s1".into(), name: "refactor".into(), surface: "claude-ui".into(), ws: "main".into(), project: "api".into(), root: "/p/api".into() }
    }

    #[test]
    fn lock_screen_is_private_by_default() {
        let p = compose("Home Mac", "c1", &alert(Kind::Blocked), None, &Prefs::default(), false);
        assert!(!p.lock_visible);
        assert_eq!(p.public_text, "A session needs you");
        assert!(!p.public_title.contains("api"), "project name must not leak to the lock screen");
        assert_eq!(p.title, "Needs you — api · Home Mac");
        assert_eq!(p.req, "");
    }

    #[test]
    fn question_text_and_buttons_only_for_full_access() {
        let req = json!({"r":"q7","n":"Bash","cmd":"rm -rf build"});
        let p = compose("Mac", "c1", &alert(Kind::Blocked), Some(&req), &Prefs::default(), true);
        assert_eq!(p.text, "Bash: rm -rf build");
        assert_eq!(p.req, "q7");
        let v = compose("Mac", "c1", &alert(Kind::Blocked), Some(&req), &Prefs::default(), false);
        assert_eq!(v.req, "", "a view-only device gets no buttons");
    }

    #[test]
    fn questions_and_plans_have_no_buttons() {
        assert!(simple_request(&json!([{"r":"q1","n":"AskUserQuestion","q":[{}]}])).is_none());
        assert!(simple_request(&json!([{"r":"q1","n":"ExitPlanMode","plan":"x"}])).is_none());
        assert!(simple_request(&json!([{"r":"","n":"Bash"}])).is_none());
        assert!(simple_request(&json!([])).is_none());
        assert!(simple_request(&json!([{"r":"q1","n":"Bash"}])).is_some());
    }

    #[test]
    fn long_commands_are_cut() {
        let req = json!({"r":"q7","n":"Bash","cmd":"x".repeat(500)});
        let p = compose("Mac", "c1", &alert(Kind::Blocked), Some(&req), &Prefs::default(), true);
        assert!(p.text.chars().count() < 140);
    }

    #[test]
    fn finished_says_the_session_name() {
        let p = compose("Mac", "c1", &alert(Kind::Done), None, &Prefs::default(), false);
        assert_eq!(p.title, "Finished — api · Mac");
        assert_eq!(p.text, "refactor");
    }
}
