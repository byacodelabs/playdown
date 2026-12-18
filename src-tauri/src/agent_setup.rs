//! One-click plan-limit meters for coding agents, and their login state.
//!
//! - Claude Code reports context and plan limits only to its status line, so
//!   "Connect" puts the pd-meter script in front of the user's status line in
//!   ~/.claude/settings.json. The file is edited as text, so its formatting
//!   and key order stay; the result is checked to parse with every other key
//!   unchanged before it replaces the file (temp + rename), and the previous
//!   file is kept as settings.json.playdown-bak. "Disconnect" puts the user's
//!   own status line back.
//! - Every other agent's plan limits (Codex, Cursor, GitHub Copilot, Z.AI and
//!   more) come from quota-axi, see quota.rs.
//!
//! The login check runs Claude Code's own status command (`claude auth
//! status`). Kept from the answer: logged in or not, and, so the Meters view
//! can say whose limits it shows, the account email and plan name. Nothing
//! else, and none of it is stored or sent anywhere.

use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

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
    let cl = match claude.as_deref() {
        Some(t) => claude_login(t),
        None => Login {
            logged_in: None,
            account: None,
            plan: None,
        },
    };
    vec![Provider {
        id: "claude",
        name: "Claude Code",
        installed: claude.is_some(),
        logged_in: cl.logged_in,
        account: cl.account,
        plan: cl.plan,
        login_cmd: Some("claude auth login"),
        limits: "bridge",
        connected: claude_connected(),
    }]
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
}
