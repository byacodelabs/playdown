//! Past Claude Code sessions of a folder, read from Claude Code's own files
//! (`~/.claude/projects/<folder slug>/<session id>.jsonl`). Read-only.
//!
//! The list reads only the ends of each file (titles and the last prompt are
//! appended there), so it stays quick for transcripts of tens of MB. A
//! transcript opened in the chat UI is read from its tail, capped.

use serde::Serialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

const TAIL_SCAN: u64 = 256 * 1024;
const HEAD_SCAN: u64 = 128 * 1024;
const DEFAULT_READ: u64 = 6 * 1024 * 1024;
const MAX_LIST: usize = 200;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct HistSession {
    pub id: String,
    pub title: String,
    pub last_prompt: String,
    /// Seconds since the epoch.
    pub modified: u64,
    pub size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    /// JSON lines, starting at a line boundary.
    pub text: String,
    /// The start of the file was left out.
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentInfo {
    pub agent_id: String,
    pub tool_use_id: Option<String>,
    pub agent_type: Option<String>,
    pub description: Option<String>,
}

/// Folders Claude Code may have filed this working folder under: it uses the
/// resolved path (/tmp → /private/tmp on macOS), so try both spellings.
fn project_dirs(cwd: &str) -> Vec<PathBuf> {
    let Some(base) = crate::agent_usage::claude_dir().map(|d| d.join("projects")) else {
        return vec![];
    };
    let mut names = vec![crate::agent_usage::slug(cwd)];
    if let Ok(real) = std::fs::canonicalize(cwd) {
        let s = crate::agent_usage::slug(&real.to_string_lossy());
        if !names.contains(&s) {
            names.push(s);
        }
    }
    names
        .into_iter()
        .map(|n| base.join(n))
        .filter(|p| p.is_dir())
        .collect()
}

fn is_session_id(s: &str) -> bool {
    s.len() == 36 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

fn is_agent_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn session_file(cwd: &str, id: &str) -> Option<PathBuf> {
    if !is_session_id(id) {
        return None;
    }
    project_dirs(cwd)
        .into_iter()
        .map(|d| d.join(format!("{id}.jsonl")))
        .find(|p| p.is_file())
}

/// Read `len` bytes at `from` (lossy UTF-8).
fn read_range(f: &mut File, from: u64, len: u64) -> String {
    let mut buf = Vec::with_capacity(len as usize);
    if f.seek(SeekFrom::Start(from)).is_ok() {
        let _ = f.take(len).read_to_end(&mut buf);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Title and last prompt from the lines of one chunk; later lines win
/// (Claude Code appends a fresh title as the session goes on).
fn scan(text: &str, title: &mut Option<String>, custom: &mut Option<String>, prompt: &mut Option<String>) {
    for line in text.lines() {
        // Cheap prefilter before parsing.
        if !(line.contains("\"ai-title\"") || line.contains("\"custom-title\"") || line.contains("\"last-prompt\"")) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string());
        match v.get("type").and_then(|t| t.as_str()) {
            Some("ai-title") => *title = s("aiTitle").or(title.take()),
            Some("custom-title") => *custom = s("customTitle").or(custom.take()),
            Some("last-prompt") => *prompt = s("lastPrompt").or(prompt.take()),
            _ => {}
        }
    }
}

/// The start of a long transcript may hold titles the tail lacks. Anything the
/// tail already gave is newer, so the head only fills what is still empty.
fn fill_from_head(
    head: &str,
    title: &mut Option<String>,
    custom: &mut Option<String>,
    prompt: &mut Option<String>,
) {
    let (mut t, mut c, mut p) = (None, None, None);
    scan(head, &mut t, &mut c, &mut p);
    *title = title.take().or(t);
    *custom = custom.take().or(c);
    *prompt = prompt.take().or(p);
}

/// First real user prompt, for sessions that never got a title.
fn first_prompt(text: &str) -> Option<String> {
    for line in text.lines() {
        if !line.contains("\"type\":\"user\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v.get("isMeta").and_then(|b| b.as_bool()) == Some(true) {
            continue;
        }
        let c = v.pointer("/message/content");
        let t = match c {
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            Some(serde_json::Value::Array(a)) => a.iter().find_map(|b| {
                (b.get("type")?.as_str()? == "text").then(|| b.get("text")?.as_str().map(|s| s.to_string()))?
            }),
            _ => None,
        };
        if let Some(t) = t.filter(|t| !t.trim().is_empty() && !t.starts_with('<')) {
            return Some(t);
        }
    }
    None
}

fn one_line(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        flat.chars().take(max).collect::<String>() + "…"
    }
}

type Key = (PathBuf, u64, u64);
fn cache() -> &'static Mutex<HashMap<Key, HistSession>> {
    static C: OnceLock<Mutex<HashMap<Key, HistSession>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn summarize(path: &Path, id: &str, size: u64, modified: u64) -> Option<HistSession> {
    let key = (path.to_path_buf(), size, modified);
    if let Some(h) = cache().lock().unwrap().get(&key) {
        return Some(h.clone());
    }
    let mut f = File::open(path).ok()?;
    let (mut title, mut custom, mut prompt) = (None, None, None);
    let from = size.saturating_sub(TAIL_SCAN);
    scan(&read_range(&mut f, from, size - from), &mut title, &mut custom, &mut prompt);
    let mut head = None;
    if title.is_none() && custom.is_none() || prompt.is_none() {
        let h = read_range(&mut f, 0, HEAD_SCAN.min(size));
        if from > 0 {
            fill_from_head(&h, &mut title, &mut custom, &mut prompt);
        }
        head = Some(h);
    }
    let first = head.as_deref().and_then(first_prompt);
    let last_prompt = prompt.or(first.clone()).unwrap_or_default();
    let title = custom.or(title).or(first).unwrap_or_else(|| "Untitled session".into());
    let h = HistSession {
        id: id.to_string(),
        title: one_line(&title, 120),
        last_prompt: one_line(&last_prompt, 160),
        modified,
        size,
    };
    let mut c = cache().lock().unwrap();
    if c.len() > 2000 {
        c.clear();
    }
    c.insert(key, h.clone());
    Some(h)
}

/// Sessions of this folder, newest first.
#[tauri::command]
pub async fn claude_history_list(cwd: String) -> Vec<HistSession> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut files: Vec<(PathBuf, String, u64, u64)> = vec![];
        for dir in project_dirs(&cwd) {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
                if p.extension().and_then(|x| x.to_str()) != Some("jsonl") || !is_session_id(stem) {
                    continue;
                }
                let Ok(m) = e.metadata() else { continue };
                let modified = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                if m.len() == 0 {
                    continue;
                }
                files.push((p.clone(), stem.to_string(), m.len(), modified));
            }
        }
        files.sort_by_key(|f| std::cmp::Reverse(f.3));
        files.truncate(MAX_LIST);
        files
            .into_iter()
            .filter_map(|(p, id, size, modified)| summarize(&p, &id, size, modified))
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// The tail of a session's transcript (at most `max_bytes`, default 6 MB).
#[tauri::command]
pub async fn claude_history_read(cwd: String, id: String, max_bytes: Option<u64>) -> Result<Transcript, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = session_file(&cwd, &id).ok_or("Session transcript not found.")?;
        read_tail(&path, max_bytes.unwrap_or(DEFAULT_READ))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn read_tail(path: &Path, max: u64) -> Result<Transcript, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    let from = size.saturating_sub(max);
    let mut text = read_range(&mut f, from, size - from);
    if from > 0 {
        // Drop the partial first line.
        match text.find('\n') {
            Some(i) => text.drain(..=i),
            None => text.drain(..),
        };
    }
    Ok(Transcript {
        text,
        truncated: from > 0,
    })
}

/// Subagents a session started (for nesting their work under the Agent card).
#[tauri::command]
pub async fn claude_subagents(cwd: String, id: String) -> Vec<SubagentInfo> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(file) = session_file(&cwd, &id) else { return vec![] };
        let dir = file.with_extension("").join("subagents");
        let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
        let mut out = vec![];
        for e in rd.flatten() {
            let p = e.path();
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else { continue };
            let Some(agent) = name.strip_prefix("agent-").and_then(|s| s.strip_suffix(".meta.json")) else {
                continue;
            };
            let meta: serde_json::Value = std::fs::read_to_string(&p)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let s = |k: &str| meta.get(k).and_then(|x| x.as_str()).map(|x| x.to_string());
            out.push(SubagentInfo {
                agent_id: agent.to_string(),
                tool_use_id: s("toolUseId"),
                agent_type: s("agentType"),
                description: s("description"),
            });
        }
        out
    })
    .await
    .unwrap_or_default()
}

/// One subagent's transcript (tail, capped like a session's).
#[tauri::command]
pub async fn claude_subagent_read(cwd: String, id: String, agent_id: String) -> Result<Transcript, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !is_agent_id(&agent_id) {
            return Err("Bad agent id.".to_string());
        }
        let file = session_file(&cwd, &id).ok_or("Session transcript not found.")?;
        let path = file
            .with_extension("")
            .join("subagents")
            .join(format!("agent-{agent_id}.jsonl"));
        read_tail(&path, 2 * 1024 * 1024)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_titles_win_and_custom_beats_ai() {
        let text = r#"{"type":"ai-title","aiTitle":"Old"}
{"type":"user","message":{"role":"user","content":"hi"}}
{"type":"ai-title","aiTitle":"New"}
{"type":"custom-title","customTitle":"Mine"}
{"type":"last-prompt","lastPrompt":"do it"}"#;
        let (mut t, mut c, mut p) = (None, None, None);
        scan(text, &mut t, &mut c, &mut p);
        assert_eq!(t.as_deref(), Some("New"));
        assert_eq!(c.as_deref(), Some("Mine"));
        assert_eq!(p.as_deref(), Some("do it"));
    }

    #[test]
    fn first_prompt_skips_meta_and_tags() {
        let text = r#"{"type":"user","isMeta":true,"message":{"content":"meta"}}
{"type":"user","message":{"content":"<command-name>/x</command-name>"}}
{"type":"user","message":{"content":[{"type":"text","text":"real one"}]}}"#;
        assert_eq!(first_prompt(text).as_deref(), Some("real one"));
    }

    #[test]
    fn ids_are_checked_before_touching_paths() {
        assert!(is_session_id("de9012c2-dbee-439e-b96c-52bf6e7efaf6"));
        assert!(!is_session_id("../../etc/passwd"));
        assert!(is_agent_id("a0358dec06395044e"));
        assert!(!is_agent_id("../x"));
    }

    #[test]
    fn tail_starts_on_a_line_boundary() {
        let dir = std::env::temp_dir().join(format!("pdhist-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("t.jsonl");
        std::fs::write(&f, "{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n").unwrap();
        let t = read_tail(&f, 12).unwrap();
        assert!(t.truncated);
        assert_eq!(t.text, "{\"c\":3}\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn head_titles_never_replace_newer_tail_ones() {
        let head = r#"{"type":"ai-title","aiTitle":"Old"}
{"type":"last-prompt","lastPrompt":"first ask"}"#;
        let (mut title, mut custom, mut prompt) = (Some("New".to_string()), None, None);
        fill_from_head(head, &mut title, &mut custom, &mut prompt);
        assert_eq!(title.as_deref(), Some("New"), "older head title overwrote the tail's");
        assert_eq!(prompt.as_deref(), Some("first ask"), "empty field should be filled");
    }
}
