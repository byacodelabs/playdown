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

/// The title Claude Code gave a session (its own summary, or one the user set),
/// read from the end of the transcript. None until the CLI has written one: it does
/// that a moment after the first turn, so the caller asks again a little later.
fn title_of(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let from = size.saturating_sub(TAIL_SCAN);
    let (mut title, mut custom, mut prompt) = (None, None, None);
    scan(&read_range(&mut f, from, size - from), &mut title, &mut custom, &mut prompt);
    if from > 0 && title.is_none() && custom.is_none() {
        let head = read_range(&mut f, 0, HEAD_SCAN.min(size));
        fill_from_head(&head, &mut title, &mut custom, &mut prompt);
    }
    custom.or(title).map(|t| one_line(&t, 80)).filter(|t| !t.is_empty())
}

#[tauri::command]
pub async fn claude_session_title(cwd: String, id: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || title_of(&session_file(&cwd, &id)?))
        .await
        .ok()
        .flatten()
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

// ---- workflows ----------------------------------------------------------------
// A Workflow tool call runs agents in the background. Its live progress comes
// over stream-json (task_* events); what an agent is doing right now, and a
// workflow's state after a resume, are read from the files Claude Code writes
// for the run (`<session>/subagents/workflows/<run id>/`): `journal.jsonl`
// (agents started / finished), `agent-<id>.meta.json`, `agent-<id>.jsonl`
// (the agent's transcript), and `<session>/workflows/<run id>.json` once the
// run has ended.

/// Most steps returned for one agent.
const MAX_STEPS: usize = 1000;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WfStep {
    pub tool: String,
    pub text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WfSteps {
    pub agent_id: String,
    /// Steps in the part of the transcript that was read.
    pub count: usize,
    /// The newest steps, oldest first.
    pub steps: Vec<WfStep>,
    /// The transcript was longer than what was read.
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowState {
    /// `journal.jsonl`: `started` / `result` lines (result summaries clipped).
    pub journal: Vec<serde_json::Value>,
    /// agent id -> `agent-<id>.meta.json`.
    pub meta: HashMap<String, serde_json::Value>,
    /// `workflows/<run id>.json` (written when the run ends), without the
    /// script and prompts.
    pub summary: Option<serde_json::Value>,
    /// The newest steps of the agents asked for.
    pub steps: Vec<WfSteps>,
}

fn is_run_id(s: &str) -> bool {
    s.strip_prefix("wf_").is_some_and(is_agent_id)
}

fn clip_str(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n).collect();
    out.push('…');
    out
}

/// What a tool call was doing, in a few words: its own description when the
/// model gave one, else the command, file or pattern.
fn step_text(name: &str, input: &serde_json::Value) -> String {
    let s = |k: &str| input.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty());
    if let Some(d) = s("description") {
        return clip_str(d, 200);
    }
    let base = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let text = match name {
        "Bash" => s("command").map(|c| c.lines().next().unwrap_or("").to_string()),
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => s("file_path").map(|p| format!("{name} {}", base(p))),
        "Grep" | "Glob" => s("pattern").map(|p| format!("{name} {p}")),
        "WebFetch" => s("url").map(|u| format!("Fetch {u}")),
        "WebSearch" => s("query").map(|q| format!("Search {q}")),
        "StructuredOutput" => Some("Report the result".to_string()),
        _ => None,
    };
    clip_str(&text.unwrap_or_else(|| name.to_string()), 200)
}

/// Tool calls in a transcript, in order, each once (a message can be written
/// in parts that repeat earlier blocks).
fn steps_of(text: &str) -> Vec<WfStep> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for line in text.lines() {
        if !line.contains("\"tool_use\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["type"] != "assistant" {
            continue;
        }
        let Some(blocks) = v["message"]["content"].as_array() else { continue };
        for b in blocks {
            if b["type"] != "tool_use" {
                continue;
            }
            let id = b["id"].as_str().unwrap_or("").to_string();
            if !id.is_empty() && !seen.insert(id) {
                continue;
            }
            let name = b["name"].as_str().unwrap_or("Tool");
            out.push(WfStep { tool: name.to_string(), text: step_text(name, &b["input"]) });
        }
    }
    out
}

/// A run's folder and its end-of-run summary file.
fn run_paths(cwd: &str, id: &str, run_id: &str) -> Result<(PathBuf, PathBuf), String> {
    if !is_run_id(run_id) {
        return Err("Bad workflow run id.".to_string());
    }
    let file = session_file(cwd, id).ok_or("Session transcript not found.")?;
    let base = file.with_extension("");
    Ok((
        base.join("subagents").join("workflows").join(run_id),
        base.join("workflows").join(format!("{run_id}.json")),
    ))
}

fn agent_steps(dir: &Path, agent_id: &str, max_bytes: u64, last: usize) -> WfSteps {
    let path = dir.join(format!("agent-{agent_id}.jsonl"));
    let (all, truncated) = match read_tail(&path, max_bytes) {
        Ok(t) => (steps_of(&t.text), t.truncated),
        Err(_) => (vec![], false),
    };
    let count = all.len();
    let steps = all[count.saturating_sub(last)..].to_vec();
    WfSteps { agent_id: agent_id.to_string(), count, steps, truncated }
}

/// The summary file without what the chat never shows (the script, prompts).
fn slim_summary(mut v: serde_json::Value) -> serde_json::Value {
    if let Some(o) = v.as_object_mut() {
        for k in ["script", "args", "logs", "result"] {
            o.remove(k);
        }
        if let Some(list) = o.get_mut("workflowProgress").and_then(|p| p.as_array_mut()) {
            for e in list {
                if let Some(e) = e.as_object_mut() {
                    e.remove("promptPreview");
                    if let Some(r) = e.get("resultPreview").and_then(|r| r.as_str()).map(|r| clip_str(r, 300)) {
                        e.insert("resultPreview".into(), r.into());
                    }
                }
            }
        }
    }
    v
}

fn read_workflow(wf_dir: &Path, summary_file: &Path, agents: &[String], last: usize) -> WorkflowState {
    let mut journal = vec![];
    if let Ok(t) = read_tail(&wf_dir.join("journal.jsonl"), 2 * 1024 * 1024) {
        for line in t.text.lines() {
            let Ok(mut v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            if v["type"] != "started" && v["type"] != "result" {
                continue;
            }
            // An agent's result: its final text, or `{status, summary}`. Only the start goes to the UI.
            match v.get_mut("result") {
                Some(serde_json::Value::String(s)) => *s = clip_str(s, 300),
                Some(serde_json::Value::Object(r)) => {
                    if let Some(s) = r.get("summary").and_then(|s| s.as_str()).map(|s| clip_str(s, 300)) {
                        r.insert("summary".into(), s.into());
                    }
                }
                _ => {}
            }
            if let Some(o) = v.as_object_mut() {
                o.retain(|k, _| matches!(k.as_str(), "type" | "agentId" | "label" | "phase" | "result"));
            }
            journal.push(v);
        }
    }
    let mut meta = HashMap::new();
    if let Ok(rd) = std::fs::read_dir(wf_dir) {
        for e in rd.flatten() {
            let p = e.path();
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else { continue };
            let Some(agent) = name.strip_prefix("agent-").and_then(|s| s.strip_suffix(".meta.json")) else { continue };
            if let Some(v) = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()) {
                meta.insert(agent.to_string(), v);
            }
        }
    }
    let summary = std::fs::read_to_string(summary_file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .map(slim_summary);
    let steps = agents
        .iter()
        .filter(|a| is_agent_id(a))
        .take(16)
        .map(|a| agent_steps(wf_dir, a, 256 * 1024, last))
        .collect();
    WorkflowState { journal, meta, summary, steps }
}

/// A workflow run's state (for a resumed chat), plus the newest `last` steps
/// of the agents asked for (what they are doing now).
#[tauri::command]
pub async fn claude_workflow_read(
    cwd: String,
    id: String,
    run_id: String,
    agents: Vec<String>,
    last: usize,
) -> Result<WorkflowState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (dir, summary) = run_paths(&cwd, &id, &run_id)?;
        Ok(read_workflow(&dir, &summary, &agents, last.min(20)))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Every step of one workflow agent (its newest 1000).
#[tauri::command]
pub async fn claude_workflow_steps(cwd: String, id: String, run_id: String, agent_id: String) -> Result<WfSteps, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !is_agent_id(&agent_id) {
            return Err("Bad agent id.".to_string());
        }
        let (dir, _) = run_paths(&cwd, &id, &run_id)?;
        Ok(agent_steps(&dir, &agent_id, 8 * 1024 * 1024, MAX_STEPS))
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

    #[test]
    fn workflow_run_ids_are_checked() {
        assert!(is_run_id("wf_63c13c9d-c7b"));
        assert!(!is_run_id("63c13c9d"));
        assert!(!is_run_id("wf_../x"));
        assert!(!is_run_id("wf_"));
    }

    #[test]
    fn steps_use_the_description_once_per_call() {
        let text = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 4 && echo one","description":"Say one"}}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 4 && echo one","description":"Say one"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"one"}]}}
{"type":"assistant","message":{"content":[{"type":"text","text":"ok"},{"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"/a/b/c.go"}}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"go test ./...\necho done"}}]}}"#;
        let s = steps_of(text);
        assert_eq!(
            s,
            vec![
                WfStep { tool: "Bash".into(), text: "Say one".into() },
                WfStep { tool: "Read".into(), text: "Read c.go".into() },
                WfStep { tool: "Bash".into(), text: "go test ./...".into() },
            ]
        );
    }

    #[test]
    fn a_workflow_folder_reads_back() {
        let dir = std::env::temp_dir().join(format!("pdwf-{}", std::process::id()));
        let wf = dir.join("wf_abc-123");
        std::fs::create_dir_all(&wf).unwrap();
        std::fs::write(
            wf.join("journal.jsonl"),
            "{\"type\":\"launched\"}\n{\"type\":\"started\",\"agentId\":\"a1\",\"label\":\"Echo:alpha\",\"phase\":\"Echo\"}\n{\"type\":\"result\",\"agentId\":\"a1\",\"result\":{\"status\":\"ok\",\"summary\":\"DONE\"}}\n{\"type\":\"started\",\"agentId\":\"a2\",\"label\":\"Check\",\"key\":\"v2:x\"}\n{\"type\":\"result\",\"agentId\":\"a2\",\"result\":\"OK\",\"toolsUsed\":[\"Bash\"]}\n",
        )
        .unwrap();
        std::fs::write(wf.join("agent-a1.meta.json"), "{\"agentType\":\"qa-engineer\",\"workflowPhase\":\"Echo\"}").unwrap();
        let mut lines = String::new();
        for n in 0..5 {
            lines.push_str(&format!(
                "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"t{n}\",\"name\":\"Bash\",\"input\":{{\"command\":\"x\",\"description\":\"Step {n}\"}}}}]}}}}\n"
            ));
        }
        std::fs::write(wf.join("agent-a1.jsonl"), lines).unwrap();
        let summary = dir.join("wf_abc-123.json");
        std::fs::write(&summary, "{\"status\":\"completed\",\"script\":\"secret\",\"workflowProgress\":[{\"type\":\"workflow_agent\",\"promptPreview\":\"p\",\"resultPreview\":\"r\"}]}").unwrap();

        let st = read_workflow(&wf, &summary, &["a1".to_string(), "../x".to_string()], 3);
        assert_eq!(st.journal.len(), 4, "only started/result lines");
        assert_eq!(st.journal[3]["result"], "OK", "a plain-text result is kept");
        assert!(st.journal[3].get("toolsUsed").is_none() && st.journal[2].get("key").is_none(), "unused fields are dropped");
        assert_eq!(st.meta["a1"]["agentType"], "qa-engineer");
        let sm = st.summary.unwrap();
        assert_eq!(sm["status"], "completed");
        assert!(sm.get("script").is_none(), "the script is not passed on");
        assert!(sm["workflowProgress"][0].get("promptPreview").is_none());
        assert_eq!(st.steps.len(), 1, "a bad agent id is skipped");
        assert_eq!(st.steps[0].count, 5);
        let texts: Vec<_> = st.steps[0].steps.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["Step 2", "Step 3", "Step 4"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn title_of_reads_the_newest_title_and_none_before_one_exists() {
        let d = std::env::temp_dir().join(format!("pd-title-of-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("s.jsonl");
        std::fs::write(&f, "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n").unwrap();
        assert_eq!(title_of(&f), None);
        std::fs::write(
            &f,
            "{\"type\":\"ai-title\",\"aiTitle\":\"Go mutex explanation\"}\n{\"type\":\"ai-title\",\"aiTitle\":\"Newer\"}\n",
        )
        .unwrap();
        assert_eq!(title_of(&f).as_deref(), Some("Newer"));
        // a title the user set beats the summary
        let mut t = std::fs::read_to_string(&f).unwrap();
        t.push_str("{\"type\":\"custom-title\",\"customTitle\":\"Mine\"}\n");
        std::fs::write(&f, t).unwrap();
        assert_eq!(title_of(&f).as_deref(), Some("Mine"));
        assert_eq!(title_of(&d.join("missing.jsonl")), None);
        std::fs::remove_dir_all(&d).ok();
    }
}
