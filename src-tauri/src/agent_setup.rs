//! One-click plan-limit meters for coding agents, and their login state.
//!
//! - Claude Code reports context and plan limits only to its status line, so
//!   "Connect" puts the pd-meter script in front of the user's status line in
//!   ~/.claude/settings.json. The file is edited as text, so its formatting
//!   and key order stay; the result is checked to parse with every other key
//!   unchanged before it replaces the file (temp + rename), and the previous
//!   file is kept as settings.json.playdown-bak. "Disconnect" puts the user's
//!   own status line back.
//! - Codex writes its plan limits into its session files
//!   (~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl, `token_count` events), so
//!   nothing is installed: "Connect" is a Playdown setting, and the newest
//!   file is read only once it is on.
//! - opencode is left out: it keeps no plan limits anywhere Playdown could
//!   read, and getting them would mean calling the providers with the user's
//!   login tokens, which Playdown does not do.
//!
//! Login checks run the agent's own status command (`claude auth status`,
//! `codex login status`). Kept from the answer: logged in or not, and, so the
//! Meters view can say whose limits it shows, Claude Code's account email and
//! plan name and the way Codex is signed in (ChatGPT or API key). Nothing
//! else, and none of it is stored or sent anywhere.

use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::meter_bridge::{sh_quote, wrapped, write_script, SCRIPT};

const STATUS_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Serialize, Clone, Debug, Default)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    /// The agent's command (or, for Codex, its data folder) was found.
    pub installed: bool,
    /// None = could not tell.
    pub logged_in: Option<bool>,
    /// Who is signed in, when the agent says (Claude Code: the email).
    pub account: Option<String>,
    /// The plan or sign-in kind ("max", "team", "ChatGPT", "API key").
    pub plan: Option<String>,
    /// The command that logs in, run in a terminal by the UI.
    pub login_cmd: Option<&'static str>,
    /// "bridge" (Connect edits the agent's settings) or "auto" (read from
    /// its files once the Playdown setting is on).
    pub limits: &'static str,
    /// Claude Code: the status line already goes through pd-meter.
    pub connected: bool,
}

/// Run an agent's status command with its own folder first on PATH: an npm
/// install is a node script, and a GUI app's PATH does not reach node.
fn status_run(tool: &Path, args: &[&str]) -> Option<std::process::Output> {
    let mut cmd = Command::new(tool);
    cmd.args(args);
    if let Some(dir) = tool.parent() {
        let mut paths = vec![dir.to_path_buf()];
        if let Some(p) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&p));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
    }
    crate::proc::run(&mut cmd, STATUS_TIMEOUT).ok()
}

struct Login {
    logged_in: Option<bool>,
    account: Option<String>,
    plan: Option<String>,
}

fn claude_login(tool: &Path) -> Login {
    let v: Option<Value> = status_run(tool, &["auth", "status", "--json"])
        .and_then(|out| serde_json::from_slice(&out.stdout).ok());
    claude_login_from(v.as_ref())
}

fn claude_login_from(v: Option<&Value>) -> Login {
    let text = |k: &str| {
        v.and_then(|v| v.get(k))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let logged_in = v.and_then(|v| v.get("loggedIn")).and_then(Value::as_bool);
    let signed = logged_in == Some(true);
    Login {
        logged_in,
        account: text("email").filter(|_| signed),
        plan: text("subscriptionType").filter(|_| signed),
    }
}

/// `codex login status` exits 0 when signed in and says how ("Logged in
/// using ChatGPT", "... using an API key - sk-..."). Only the kind is kept:
/// the key's visible start is never copied.
fn codex_login(tool: &Path) -> Login {
    let Some(out) = status_run(tool, &["login", "status"]) else {
        return Login {
            logged_in: None,
            account: None,
            plan: None,
        };
    };
    let said = format!(
        "{} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    codex_login_from(out.status.success(), &said)
}

fn codex_login_from(ok: bool, said: &str) -> Login {
    let plan = if !ok {
        None
    } else if said.contains("ChatGPT") {
        Some("ChatGPT".to_owned())
    } else if said.contains("API key") {
        Some("API key".to_owned())
    } else {
        None
    };
    Login {
        logged_in: Some(ok),
        account: None,
        plan,
    }
}

fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| crate::proc::home().map(|h| h.join(".codex")))
}

fn claude_settings() -> Result<PathBuf, String> {
    Ok(crate::agent_usage::claude_dir()
        .ok_or("no Claude Code folder")?
        .join("settings.json"))
}

fn script_path() -> Result<PathBuf, String> {
    Ok(crate::proc::home()
        .ok_or("no home folder")?
        .join(".playdown")
        .join("bin")
        .join("pd-meter"))
}

fn claude_connected() -> bool {
    claude_settings()
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| {
            v.pointer("/statusLine/command")?
                .as_str()
                .map(str::to_owned)
        })
        .is_some_and(|c| c.contains("pd-meter"))
}

fn providers() -> Vec<Provider> {
    let claude = crate::proc::find_tool("claude");
    let codex = crate::proc::find_tool("codex");
    let codex_dir = codex_home().filter(|d| d.is_dir());
    let cl = match claude.as_deref() {
        Some(t) => claude_login(t),
        None => Login {
            logged_in: None,
            account: None,
            plan: None,
        },
    };
    let cx = match codex.as_deref() {
        Some(t) => codex_login(t),
        // No command to ask (installed elsewhere): its login file is the
        // best sign. Only its presence is looked at.
        None => Login {
            logged_in: codex_dir.as_ref().map(|d| d.join("auth.json").is_file()),
            account: None,
            plan: None,
        },
    };
    vec![
        Provider {
            id: "claude",
            name: "Claude Code",
            installed: claude.is_some(),
            logged_in: cl.logged_in,
            account: cl.account,
            plan: cl.plan,
            login_cmd: Some("claude auth login"),
            limits: "bridge",
            connected: claude_connected(),
        },
        Provider {
            id: "codex",
            name: "Codex",
            installed: codex.is_some() || codex_dir.is_some(),
            logged_in: cx.logged_in,
            account: cx.account,
            plan: cx.plan,
            login_cmd: codex.is_some().then_some("codex login"),
            limits: "auto",
            connected: false,
        },
    ]
}

#[tauri::command]
pub async fn agent_providers() -> Vec<Provider> {
    tauri::async_runtime::spawn_blocking(providers)
        .await
        .unwrap_or_default()
}

// ---- settings.json, edited as text ----------------------------------------

/// End of the JSON value starting at `start` (exclusive).
fn value_end(b: &[u8], start: usize) -> Option<usize> {
    match *b.get(start)? {
        b'"' => {
            let mut i = start + 1;
            while i < b.len() {
                match b[i] {
                    b'\\' => i += 2,
                    b'"' => return Some(i + 1),
                    _ => i += 1,
                }
            }
            None
        }
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut i = start;
            while i < b.len() {
                match b[i] {
                    b'"' => {
                        i = value_end(b, i)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        _ => {
            let mut i = start;
            while i < b.len() && !matches!(b[i], b',' | b'}' | b']') && !b[i].is_ascii_whitespace()
            {
                i += 1;
            }
            Some(i)
        }
    }
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Where a top-level key sits: (start of its quoted name, start of its
/// value, end of its value).
fn member_span(text: &str, key: &str) -> Option<(usize, usize, usize)> {
    let b = text.as_bytes();
    let mut i = skip_ws(b, 0);
    if b.get(i) != Some(&b'{') {
        return None;
    }
    i += 1;
    loop {
        i = skip_ws(b, i);
        if b.get(i) != Some(&b'"') {
            return None;
        }
        let name_start = i;
        let name_end = value_end(b, i)?;
        i = skip_ws(b, name_end);
        if b.get(i) != Some(&b':') {
            return None;
        }
        let v_start = skip_ws(b, i + 1);
        let v_end = value_end(b, v_start)?;
        if &text[name_start + 1..name_end - 1] == key {
            return Some((name_start, v_start, v_end));
        }
        i = skip_ws(b, v_end);
        match b.get(i) {
            Some(b',') => i += 1,
            _ => return None,
        }
    }
}

/// Pretty JSON indented to sit under a key at `indent`.
fn pretty_at(v: &Value, indent: &str) -> String {
    serde_json::to_string_pretty(v)
        .unwrap_or_default()
        .replace('\n', &format!("\n{indent}"))
}

/// The indentation of the line `pos` is on.
fn line_indent(text: &str, pos: usize) -> &str {
    let line_start = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    let rest = &text[line_start..pos];
    &rest[..rest.len() - rest.trim_start().len()]
}

/// Set (Some) or remove (None) the top-level "statusLine" member.
fn set_status_line(text: &str, value: Option<&Value>) -> Result<String, String> {
    let text = if text.trim().is_empty() { "{}\n" } else { text };
    match (member_span(text, "statusLine"), value) {
        (Some((_, vs, ve)), Some(v)) => {
            let indent = line_indent(text, vs).to_string();
            Ok(format!(
                "{}{}{}",
                &text[..vs],
                pretty_at(v, &indent),
                &text[ve..]
            ))
        }
        (Some((ns, _, ve)), None) => {
            let b = text.as_bytes();
            let after = skip_ws(b, ve);
            if b.get(after) == Some(&b',') {
                // Drop the member and its comma, up to the next member.
                let next = skip_ws(b, after + 1);
                let line_start = text[..ns].rfind('\n').map_or(ns, |i| i + 1);
                let keep_from = text[..next].rfind('\n').map_or(next, |i| i + 1);
                Ok(format!("{}{}", &text[..line_start], &text[keep_from..]))
            } else {
                // Last member: drop the comma before it instead.
                let before = text[..ns].trim_end();
                let cut = if before.ends_with(',') {
                    before.len() - 1
                } else {
                    before.len()
                };
                Ok(format!("{}{}", &text[..cut], &text[ve..]))
            }
        }
        (None, Some(v)) => {
            let open = text.find('{').ok_or("settings.json is not a JSON object")?;
            let b = text.as_bytes();
            let first = skip_ws(b, open + 1);
            let body = pretty_at(v, "  ");
            if b.get(first) == Some(&b'}') {
                Ok(format!(
                    "{}\n  \"statusLine\": {body}\n{}",
                    &text[..=open],
                    &text[first..]
                ))
            } else {
                Ok(format!(
                    "{}\n  \"statusLine\": {body},{}",
                    &text[..=open],
                    &text[open + 1..]
                ))
            }
        }
        (None, None) => Ok(text.to_string()),
    }
}

/// The user's own status line command from a wrapped one (None = there was
/// none before Playdown's).
fn unwrapped(command: &str, script: &str) -> Option<String> {
    let q = sh_quote(script);
    let rest = command.strip_prefix(&q)?.trim_start();
    if rest.is_empty() {
        return None;
    }
    if let Some(inner) = rest.strip_prefix("sh -c ") {
        let inner = inner.trim();
        if inner.len() >= 2 && inner.starts_with('\'') && inner.ends_with('\'') {
            return Some(inner[1..inner.len() - 1].replace(r"'\''", "'"));
        }
        return Some(inner.to_string());
    }
    Some(rest.to_string())
}

/// The whole file with the bridge put in (`on`) or taken out, checked to
/// parse with every other top-level key unchanged.
fn edited(text: &str, script: &str, on: bool) -> Result<Option<String>, String> {
    let before: Value = if text.trim().is_empty() {
        Value::Object(Default::default())
    } else {
        serde_json::from_str(text)
            .map_err(|e| format!("settings.json is not valid JSON ({e}); nothing was changed"))?
    };
    let current = before.get("statusLine").cloned();
    let command = current
        .as_ref()
        .and_then(|s| s.get("command"))
        .and_then(Value::as_str);
    let new_value = if on {
        if command.is_some_and(|c| c.contains("pd-meter")) {
            return Ok(None);
        }
        let mut obj = match &current {
            Some(Value::Object(m)) => m.clone(),
            _ => serde_json::Map::new(),
        };
        obj.insert("type".into(), Value::from("command"));
        obj.insert("command".into(), Value::from(wrapped(command, script)));
        Some(Value::Object(obj))
    } else {
        let Some(cmd) = command.filter(|c| c.contains("pd-meter")) else {
            return Ok(None);
        };
        match unwrapped(cmd, script) {
            Some(own) => {
                let mut obj = current
                    .as_ref()
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                obj.insert("command".into(), Value::from(own));
                Some(Value::Object(obj))
            }
            None => None,
        }
    };
    let out = set_status_line(text, new_value.as_ref())?;
    let after: Value = serde_json::from_str(&out)
        .map_err(|e| format!("edit check failed ({e}); nothing was changed"))?;
    let strip = |v: &Value| {
        let mut m = v.as_object().cloned().unwrap_or_default();
        m.remove("statusLine");
        m
    };
    if strip(&before) != strip(&after) || after.get("statusLine") != new_value.as_ref() {
        return Err("edit check failed; nothing was changed".into());
    }
    Ok(Some(out))
}

fn replace_file(path: &Path, text: &str) -> Result<(), String> {
    let had = path.is_file();
    if had {
        let bak = path.with_extension("json.playdown-bak");
        std::fs::copy(path, &bak).map_err(|e| format!("could not back up settings.json: {e}"))?;
    } else if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.playdown-tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    if had {
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Connect (`on`) or disconnect Claude Code's plan-limit meter. Refused when
/// Claude Code is not logged in (it would report nothing).
#[tauri::command]
pub async fn claude_meter_connect(on: bool) -> Result<Vec<Provider>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if on {
            let tool = crate::proc::find_tool("claude").ok_or("Claude Code is not installed")?;
            if claude_login(&tool).logged_in == Some(false) {
                return Err("Claude Code is not logged in: log in first".into());
            }
        }
        let script = script_path()?;
        if on && std::fs::read_to_string(&script).ok().as_deref() != Some(SCRIPT) {
            write_script(&script)
                .map_err(|e| format!("could not write {}: {e}", script.display()))?;
        }
        let path = claude_settings()?;
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if let Some(out) = edited(&text, &script.to_string_lossy(), on)? {
            replace_file(&path, &out)?;
        }
        Ok(providers())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---- Codex plan limits -----------------------------------------------------

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CodexWindow {
    pub used_percentage: f64,
    pub window_minutes: Option<i64>,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CodexLimits {
    pub primary: Option<CodexWindow>,
    pub secondary: Option<CodexWindow>,
    /// Unix seconds of the file's last change.
    pub updated_at: u64,
}

/// How far back a Codex session still says something about the limits.
const CODEX_RECENT: Duration = Duration::from_secs(8 * 24 * 3600);
const CODEX_TAIL: u64 = 512 * 1024;

fn codex_window(v: &Value, seen: i64) -> Option<CodexWindow> {
    let used = v.get("used_percent")?.as_f64()?;
    // Older Codex versions wrote seconds-from-now instead of a timestamp.
    let resets_at = v.get("resets_at").and_then(Value::as_i64).or_else(|| {
        v.get("resets_in_seconds")
            .and_then(Value::as_i64)
            .map(|s| seen + s)
    });
    Some(CodexWindow {
        used_percentage: used,
        window_minutes: v.get("window_minutes").and_then(Value::as_i64),
        resets_at,
    })
}

/// The last rate-limit snapshot in a rollout file's text.
fn last_limits(text: &str, mtime: u64) -> Option<CodexLimits> {
    text.lines().rev().find_map(|line| {
        if !line.contains("rate_limits") {
            return None;
        }
        let v: Value = serde_json::from_str(line).ok()?;
        let rl = v
            .pointer("/payload/rate_limits")
            .or_else(|| v.get("rate_limits"))
            .filter(|r| r.is_object())?;
        let primary = rl
            .get("primary")
            .and_then(|w| codex_window(w, mtime as i64));
        let secondary = rl
            .get("secondary")
            .and_then(|w| codex_window(w, mtime as i64));
        (primary.is_some() || secondary.is_some()).then_some(CodexLimits {
            primary,
            secondary,
            updated_at: mtime,
        })
    })
}

/// Newest rollout files, newest first (the date folders are walked from the
/// latest day back, a few days at most).
fn newest_rollouts(sessions: &Path) -> Vec<(PathBuf, SystemTime)> {
    let sorted_dirs = |p: &Path| {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v.reverse();
        v
    };
    let mut out = Vec::new();
    let mut days = 0;
    'outer: for y in sorted_dirs(sessions) {
        for m in sorted_dirs(&y) {
            for d in sorted_dirs(&m) {
                if let Ok(rd) = std::fs::read_dir(&d) {
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.extension().is_some_and(|x| x == "jsonl") {
                            if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
                                out.push((p, t));
                            }
                        }
                    }
                }
                days += 1;
                if days >= 8 {
                    break 'outer;
                }
            }
        }
    }
    out.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    out
}

fn read_tail(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(CODEX_TAIL);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    // A cut first line is not JSON; drop it.
    Some(if start > 0 {
        text.split_once('\n')
            .map(|x| x.1.to_string())
            .unwrap_or_default()
    } else {
        text
    })
}

fn codex_limits_in(sessions: &Path, now: SystemTime) -> Option<CodexLimits> {
    newest_rollouts(sessions)
        .into_iter()
        .filter(|(_, t)| {
            now.duration_since(*t)
                .map_or(true, |age| age < CODEX_RECENT)
        })
        .take(6)
        .find_map(|(p, t)| {
            let mtime = t.duration_since(UNIX_EPOCH).ok()?.as_secs();
            last_limits(&read_tail(&p)?, mtime)
        })
}

#[tauri::command]
pub async fn codex_limits() -> Option<CodexLimits> {
    tauri::async_runtime::spawn_blocking(|| {
        let sessions = codex_home()?.join("sessions");
        codex_limits_in(&sessions, SystemTime::now())
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT_PATH: &str = "/Users/me/.playdown/bin/pd-meter";

    #[test]
    fn connect_adds_status_line_and_keeps_the_rest() {
        let text = "{\n  \"model\": \"opus\",\n  \"permissions\": {\"allow\": [\"Bash(ls)\"]}\n}\n";
        let out = edited(text, SCRIPT_PATH, true).unwrap().unwrap();
        assert!(out.starts_with(
            "{\n  \"statusLine\": {\n    \"command\": \"/Users/me/.playdown/bin/pd-meter\""
        ));
        assert!(
            out.contains("\"model\": \"opus\",\n  \"permissions\": {\"allow\": [\"Bash(ls)\"]}\n}")
        );
        // Already connected: nothing to do.
        assert!(edited(&out, SCRIPT_PATH, true).unwrap().is_none());
        // Disconnect removes what was added and leaves the file as it was.
        let back = edited(&out, SCRIPT_PATH, false).unwrap().unwrap();
        assert_eq!(back, text);
    }

    #[test]
    fn connect_wraps_an_existing_status_line_and_disconnect_restores_it() {
        let text = "{\n  \"statusLine\": {\n    \"type\": \"command\",\n    \"command\": \"bash ~/.claude/sl.sh | head -1\",\n    \"padding\": 0\n  },\n  \"theme\": \"dark\"\n}";
        let out = edited(text, SCRIPT_PATH, true).unwrap().unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            v.pointer("/statusLine/command").unwrap(),
            "/Users/me/.playdown/bin/pd-meter sh -c 'bash ~/.claude/sl.sh | head -1'"
        );
        assert_eq!(v.pointer("/statusLine/padding").unwrap(), 0);
        assert!(out.ends_with("  },\n  \"theme\": \"dark\"\n}"));
        let back = edited(&out, SCRIPT_PATH, false).unwrap().unwrap();
        let v: Value = serde_json::from_str(&back).unwrap();
        assert_eq!(
            v.pointer("/statusLine/command").unwrap(),
            "bash ~/.claude/sl.sh | head -1"
        );
        assert_eq!(v["theme"], "dark");
    }

    #[test]
    fn last_member_and_empty_files() {
        let text = "{\"a\": 1, \"statusLine\": {\"type\": \"command\", \"command\": \"/Users/me/.playdown/bin/pd-meter\"}}";
        let out = edited(text, SCRIPT_PATH, false).unwrap().unwrap();
        assert_eq!(out, "{\"a\": 1}");
        let out = edited("", SCRIPT_PATH, true).unwrap().unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v.pointer("/statusLine/type").unwrap(), "command");
        let out = edited("{}", SCRIPT_PATH, true).unwrap().unwrap();
        assert!(serde_json::from_str::<Value>(&out).is_ok());
        // Not JSON: refused, nothing written.
        assert!(edited("{ nope", SCRIPT_PATH, true).is_err());
    }

    #[test]
    fn claude_login_keeps_only_account_and_plan() {
        let v: Value = serde_json::from_str(
            r#"{"loggedIn": true, "email": "me@example.com", "orgId": "o-1",
                "subscriptionType": "max", "storedLoginOrganizationUuid": "u-1"}"#,
        )
        .unwrap();
        let l = claude_login_from(Some(&v));
        assert_eq!(l.logged_in, Some(true));
        assert_eq!(l.account.as_deref(), Some("me@example.com"));
        assert_eq!(l.plan.as_deref(), Some("max"));

        // Signed out: whatever else the answer holds is not shown.
        let v: Value =
            serde_json::from_str(r#"{"loggedIn": false, "email": "old@example.com"}"#).unwrap();
        let l = claude_login_from(Some(&v));
        assert_eq!((l.logged_in, l.account, l.plan), (Some(false), None, None));

        let l = claude_login_from(None);
        assert_eq!(l.logged_in, None);
    }

    #[test]
    fn codex_login_keeps_the_kind_never_the_key() {
        let l = codex_login_from(true, "Logged in using ChatGPT\n");
        assert_eq!(
            (l.logged_in, l.plan.as_deref()),
            (Some(true), Some("ChatGPT"))
        );
        let l = codex_login_from(true, "Logged in using an API key - sk-proj-abcd***\n");
        assert_eq!(l.plan.as_deref(), Some("API key"));
        assert!(l.account.is_none());
        let l = codex_login_from(false, "Not logged in\n");
        assert_eq!((l.logged_in, l.plan), (Some(false), None));
    }

    #[test]
    fn strings_with_braces_do_not_confuse_the_scan() {
        let text = "{\"note\": \"a } and \\\" { \", \"statusLine\": {\"command\": \"echo '}'\"}, \"z\": [1, {\"y\": \"]\"}]}";
        let out = edited(text, SCRIPT_PATH, true).unwrap().unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["note"], "a } and \" { ");
        assert_eq!(v["z"][1]["y"], "]");
        assert!(v
            .pointer("/statusLine/command")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("pd-meter sh -c"));
    }

    #[test]
    fn reads_codex_limits_from_the_newest_session() {
        let dir = std::env::temp_dir().join(format!("pd-codex-{}", std::process::id()));
        let day = dir.join("2026/12/16");
        std::fs::create_dir_all(&day).unwrap();
        let older = r#"{"timestamp":"2026-12-16T01:00:00Z","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":10.0,"window_minutes":300,"resets_at":1797400000},"secondary":null}}}"#;
        let newer = r#"{"timestamp":"2026-12-16T02:00:00Z","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":42.5,"window_minutes":300,"resets_at":1797410000},"secondary":{"used_percent":7.0,"window_minutes":10080,"resets_in_seconds":3600}}}}"#;
        let file = day.join("rollout-2026-12-16T01-00-00-abc.jsonl");
        std::fs::write(&file, format!("{older}\n{{\"type\":\"response_item\"}}\n{newer}\n{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"agent_message\"}}}}\n")).unwrap();
        let l = codex_limits_in(&dir, SystemTime::now()).unwrap();
        assert_eq!(l.primary.as_ref().unwrap().used_percentage, 42.5);
        assert_eq!(l.primary.as_ref().unwrap().resets_at, Some(1797410000));
        assert_eq!(l.secondary.as_ref().unwrap().window_minutes, Some(10080));
        assert_eq!(
            l.secondary.as_ref().unwrap().resets_at,
            Some(l.updated_at as i64 + 3600)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
