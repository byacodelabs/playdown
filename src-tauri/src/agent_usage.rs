//! Token usage of Claude Code sessions for the Meters panel.
//!
//! Playdown does not run agents itself, so it reads what Claude Code leaves on
//! disk: one transcript per session at
//! `<config>/projects/<folder name>/<session id>.jsonl`. Claude Code calls that
//! format internal, so every field is optional here; a missing field shows as
//! unknown, a line that no longer parses is skipped. Only numbers and the
//! model name are kept - never the conversation itself.
//!
//! Files are read incrementally: each call reads only what was appended since
//! the last one.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Sessions untouched for longer than this are not shown.
const RECENT_FOR: Duration = Duration::from_secs(6 * 3600);
const FILES_PER_FOLDER: usize = 4;
const MAX_FOLDERS: usize = 16;
/// Remembered file states (one per transcript).
const MAX_FILES: usize = 32;
/// Lines longer than this hold pasted blobs, not usage; skip them unread.
const MAX_LINE: usize = 2 << 20;
/// Cap per file per call, so a huge transcript catches up over a few calls
/// instead of stalling one.
const MAX_READ: u64 = 64 << 20;
/// Claude Code writes one line per content block of a reply, each carrying
/// the same usage; remembering the last ids is enough to count a reply once.
const RECENT_IDS: usize = 256;
/// Claude Code shortens longer folder names and adds a hash we cannot rebuild.
const MAX_SLUG: usize = 200;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Limit {
    pub kind: String,
    pub resets_at: u64,
}

#[derive(Serialize, Clone, Debug)]
pub struct AgentSession {
    pub session_id: String,
    pub cwd: String,
    pub model: Option<String>,
    /// input + cache read + cache write of the last main-thread reply.
    pub context_tokens: Option<u64>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Claude Code's own estimate at list price (not a bill).
    pub cost_usd: Option<f64>,
    /// A usage limit that was hit and has not reset yet.
    pub limit: Option<Limit>,
    /// Last write to the transcript, epoch seconds.
    pub last_activity: Option<u64>,
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct Tokens {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
}

impl Tokens {
    fn add(&mut self, t: Tokens) {
        self.input += t.input;
        self.output += t.output;
        self.cache_read += t.cache_read;
        self.cache_write += t.cache_write;
    }
    fn sub(&mut self, t: Tokens) {
        self.input = self.input.saturating_sub(t.input);
        self.output = self.output.saturating_sub(t.output);
        self.cache_read = self.cache_read.saturating_sub(t.cache_read);
        self.cache_write = self.cache_write.saturating_sub(t.cache_write);
    }
}

// Only the fields used below; serde skips everything else in the line.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(rename = "isSidechain")]
    sidechain: Option<bool>,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    message: Option<Msg>,
    #[serde(rename = "quotaLimits")]
    quota: Option<Quota>,
    #[serde(rename = "totalCostUSD")]
    total_cost: Option<f64>,
}

#[derive(Deserialize)]
struct Msg {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct Quota {
    status: Option<String>,
    #[serde(rename = "rateLimitType")]
    kind: Option<String>,
    #[serde(rename = "resetsAt")]
    resets_at: Option<u64>,
}

/// What one transcript adds up to so far.
#[derive(Default)]
struct Tally {
    totals: Tokens,
    recent: VecDeque<(String, Tokens)>,
    model: Option<String>,
    context: Option<u64>,
    cost: Option<f64>,
    /// Last limit report: (status, kind, resets at).
    quota: Option<(String, String, Option<u64>)>,
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

impl Tally {
    fn line(&mut self, raw: &[u8]) {
        // Cheap test first: most lines are tool output and prompts.
        let assistant = contains(raw, br#""type":"assistant""#);
        if !assistant && !contains(raw, br#""type":"cost-state""#) {
            return;
        }
        let Ok(line) = serde_json::from_slice::<Line>(raw) else {
            return;
        };
        match line.kind.as_deref() {
            Some("cost-state") => {
                if let Some(c) = line.total_cost.filter(|c| c.is_finite() && *c >= 0.0) {
                    self.cost = Some(c);
                }
            }
            Some("assistant") => self.reply(line),
            _ => {}
        }
    }

    fn reply(&mut self, line: Line) {
        let reported = line.quota.is_some();
        if let Some(q) = line.quota {
            self.quota = Some((
                q.status.unwrap_or_default(),
                q.kind.unwrap_or_default(),
                q.resets_at,
            ));
        }
        let Some(msg) = line.message else { return };
        // "<synthetic>" marks replies Claude Code made up locally (errors).
        let Some(model) = msg.model.filter(|m| !m.is_empty() && m != "<synthetic>") else {
            return;
        };
        let Some(u) = msg.usage else { return };
        let t = Tokens {
            input: u.input_tokens.unwrap_or(0),
            output: u.output_tokens.unwrap_or(0),
            cache_read: u.cache_read_input_tokens.unwrap_or(0),
            cache_write: u.cache_creation_input_tokens.unwrap_or(0),
        };
        if let Some(id) = msg.id.filter(|s| !s.is_empty()) {
            let key = format!("{id}|{}", line.request_id.unwrap_or_default());
            // A repeated reply replaces its earlier copy instead of adding up.
            if let Some(pos) = self.recent.iter().position(|(k, _)| *k == key) {
                if let Some((_, old)) = self.recent.remove(pos) {
                    self.totals.sub(old);
                }
            }
            self.recent.push_back((key, t));
            if self.recent.len() > RECENT_IDS {
                self.recent.pop_front();
            }
        }
        self.totals.add(t);
        // A real reply after a refusal means the limit no longer blocks this
        // session (it reset, or it only covered another model).
        if !reported {
            self.quota = None;
        }
        // Subagent replies count toward the totals but not the main context.
        if !line.sidechain.unwrap_or(false) {
            self.model = Some(model);
            self.context = Some(t.input + t.cache_read + t.cache_write);
        }
    }

    fn limit(&self, now: u64) -> Option<Limit> {
        let (status, kind, resets_at) = self.quota.as_ref()?;
        let at = (*resets_at)?;
        (status == "rejected" && at > now).then(|| Limit {
            kind: kind.clone(),
            resets_at: at,
        })
    }
}

/// Read position and running tally of one transcript.
#[derive(Default)]
struct FileState {
    id: u64,
    offset: u64,
    partial: Vec<u8>,
    skipping: bool,
    tally: Tally,
}

impl FileState {
    fn feed(&mut self, chunk: &[u8]) {
        let mut rest = chunk;
        while let Some(nl) = rest.iter().position(|&b| b == b'\n') {
            if self.skipping {
                self.skipping = false;
            } else {
                self.partial.extend_from_slice(&rest[..nl]);
                let line = std::mem::take(&mut self.partial);
                self.tally.line(&line);
            }
            rest = &rest[nl + 1..];
        }
        if !self.skipping {
            self.partial.extend_from_slice(rest);
            if self.partial.len() > MAX_LINE {
                self.partial = Vec::new();
                self.skipping = true;
            }
        }
    }

    /// Read what was appended since the last call. A file that shrank or was
    /// replaced is read again from the start.
    fn update(&mut self, path: &Path, len: u64, id: u64) -> std::io::Result<()> {
        if len < self.offset || id != self.id {
            *self = FileState {
                id,
                ..Default::default()
            };
        }
        if len == self.offset {
            return Ok(());
        }
        let mut f = std::fs::File::open(path)?;
        f.seek(SeekFrom::Start(self.offset))?;
        let mut left = (len - self.offset).min(MAX_READ);
        let mut buf = vec![0u8; 1 << 20];
        while left > 0 {
            let want = (buf.len() as u64).min(left) as usize;
            let n = f.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            self.feed(&buf[..n]);
            self.offset += n as u64;
            left -= n as u64;
        }
        Ok(())
    }
}

/// Folder name Claude Code uses for a working directory.
pub(crate) fn slug(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn epoch(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(unix)]
fn file_id(m: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::ino(m)
}

#[cfg(not(unix))]
fn file_id(_: &std::fs::Metadata) -> u64 {
    0
}

/// Newest transcripts in one project folder, newest first.
fn recent_files(dir: &Path, now: SystemTime) -> Vec<(PathBuf, std::fs::Metadata)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, std::fs::Metadata, SystemTime)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let mtime = m.modified().ok()?;
            let fresh = now
                .duration_since(mtime)
                .map(|d| d <= RECENT_FOR)
                .unwrap_or(true);
            (m.is_file() && fresh).then(|| (e.path(), m, mtime))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.2));
    files
        .into_iter()
        .take(FILES_PER_FOLDER)
        .map(|(p, m, _)| (p, m))
        .collect()
}

struct Entry {
    state: FileState,
    used: Instant,
}

static FILES: Mutex<Option<HashMap<PathBuf, Entry>>> = Mutex::new(None);

fn collect_in(projects: &Path, cwds: &[String], now: SystemTime) -> Vec<AgentSession> {
    let mut seen = std::collections::HashSet::new();
    let folders: Vec<&String> = cwds
        .iter()
        .filter(|c| Path::new(c.as_str()).is_absolute() && !c.contains("://"))
        .filter(|c| seen.insert(c.as_str()))
        .take(MAX_FOLDERS)
        .collect();

    let mut guard = FILES.lock().unwrap_or_else(|e| e.into_inner());
    let files = guard.get_or_insert_with(HashMap::new);
    let mut out = Vec::new();
    for cwd in folders {
        let name = slug(cwd.trim_end_matches('/'));
        if name.len() > MAX_SLUG {
            continue;
        }
        for (path, meta) in recent_files(&projects.join(name), now) {
            let entry = files.entry(path.clone()).or_insert_with(|| Entry {
                state: FileState::default(),
                used: Instant::now(),
            });
            entry.used = Instant::now();
            if entry
                .state
                .update(&path, meta.len(), file_id(&meta))
                .is_err()
            {
                continue;
            }
            let t = &entry.state.tally;
            out.push(AgentSession {
                session_id: path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                cwd: cwd.clone(),
                model: t.model.clone(),
                context_tokens: t.context,
                input: t.totals.input,
                output: t.totals.output,
                cache_read: t.totals.cache_read,
                cache_write: t.totals.cache_write,
                cost_usd: t.cost,
                limit: t.limit(epoch(now)),
                last_activity: meta.modified().ok().map(epoch),
            });
        }
    }
    // Forget the transcripts looked at least recently.
    while files.len() > MAX_FILES {
        let Some(oldest) = files
            .iter()
            .min_by_key(|(_, e)| e.used)
            .map(|(p, _)| p.clone())
        else {
            break;
        };
        files.remove(&oldest);
    }
    out
}

/// Claude Code's config folder: `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
pub(crate) fn claude_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) if !d.is_empty() => Some(PathBuf::from(d)),
        _ => crate::proc::home().map(|h| h.join(".claude")),
    }
}

/// Recent Claude Code sessions for these working folders.
#[tauri::command]
pub async fn agent_usage(cwds: Vec<String>) -> Vec<AgentSession> {
    let Some(dir) = claude_dir() else {
        return Vec::new();
    };
    tauri::async_runtime::spawn_blocking(move || {
        collect_in(&dir.join("projects"), &cwds, SystemTime::now())
    })
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[allow(clippy::too_many_arguments)]
    fn reply(
        id: &str,
        req: &str,
        model: &str,
        i: u64,
        o: u64,
        cr: u64,
        cw: u64,
        side: bool,
    ) -> String {
        format!(
            r#"{{"parentUuid":"x","isSidechain":{side},"type":"assistant","requestId":"{req}","message":{{"id":"{id}","model":"{model}","role":"assistant","content":[{{"type":"text","text":"hi"}}],"usage":{{"input_tokens":{i},"output_tokens":{o},"cache_read_input_tokens":{cr},"cache_creation_input_tokens":{cw},"service_tier":"standard"}}}}}}"#
        )
    }

    fn tally(lines: &[String]) -> Tally {
        let mut s = FileState::default();
        for l in lines {
            s.feed(l.as_bytes());
            s.feed(b"\n");
        }
        s.tally
    }

    #[test]
    fn repeated_reply_lines_count_once() {
        let a = reply("m1", "r1", "claude-x", 2, 10, 100, 5, false);
        let t = tally(&[
            a.clone(),
            a.clone(),
            a,
            reply("m2", "r2", "claude-x", 1, 20, 200, 0, false),
        ]);
        assert_eq!(
            t.totals,
            Tokens {
                input: 3,
                output: 30,
                cache_read: 300,
                cache_write: 5
            }
        );
        assert_eq!(t.context, Some(201));
        assert_eq!(t.model.as_deref(), Some("claude-x"));
    }

    #[test]
    fn subagent_counts_in_totals_not_context() {
        let t = tally(&[
            reply("m1", "r1", "claude-main", 1, 1, 50, 0, false),
            reply("m2", "r2", "claude-sub", 1, 1, 999, 0, true),
        ]);
        assert_eq!(t.context, Some(51));
        assert_eq!(t.model.as_deref(), Some("claude-main"));
        assert_eq!(t.totals.cache_read, 1049);
    }

    #[test]
    fn synthetic_and_other_lines_are_ignored() {
        let user =
            r#"{"type":"user","message":{"role":"user","content":"\"type\":\"assistant\""}}"#
                .to_string();
        let t = tally(&[
            reply("m1", "r1", "<synthetic>", 0, 0, 0, 0, false),
            user,
            "not json".into(),
            r#"{"type":"assistant","message":"oops"}"#.into(),
        ]);
        assert_eq!(t.totals, Tokens::default());
        assert_eq!(t.context, None);
        assert_eq!(t.model, None);
    }

    #[test]
    fn line_split_across_reads_is_joined() {
        let line = reply("m1", "r1", "claude-x", 1, 2, 3, 4, false);
        let (a, b) = line.split_at(37);
        let mut s = FileState::default();
        s.feed(a.as_bytes());
        assert_eq!(s.tally.totals, Tokens::default());
        s.feed(b.as_bytes());
        s.feed(b"\n");
        assert_eq!(
            s.tally.totals,
            Tokens {
                input: 1,
                output: 2,
                cache_read: 3,
                cache_write: 4
            }
        );
    }

    #[test]
    fn huge_line_is_skipped_and_the_next_one_read() {
        let mut s = FileState::default();
        let mut big = String::from(r#"{"type":"assistant","x":""#);
        big.push_str(&"a".repeat(MAX_LINE + 10));
        s.feed(big.as_bytes());
        assert!(s.skipping);
        s.feed(b"\"}\n");
        s.feed(reply("m1", "r1", "claude-x", 1, 1, 1, 1, false).as_bytes());
        s.feed(b"\n");
        assert!(!s.skipping);
        assert_eq!(s.tally.totals.output, 1);
    }

    #[test]
    fn cost_state_and_limits() {
        let mut t = tally(&[
            r#"{"type":"cost-state","sessionId":"s","totalCostUSD":8.1,"modelUsage":{}}"#.into(),
            r#"{"type":"assistant","quotaLimits":{"status":"rejected","resetsAt":2000,"rateLimitType":"seven_day"},"message":{"model":"<synthetic>"}}"#.into(),
        ]);
        assert_eq!(t.cost, Some(8.1));
        assert_eq!(
            t.limit(1000),
            Some(Limit {
                kind: "seven_day".into(),
                resets_at: 2000
            })
        );
        assert_eq!(t.limit(3000), None);
        t.quota = Some(("allowed".into(), "five_hour".into(), Some(9999)));
        assert_eq!(t.limit(1000), None);
    }

    #[test]
    fn real_reply_after_refusal_clears_the_limit() {
        let refusal = r#"{"type":"assistant","quotaLimits":{"status":"rejected","resetsAt":2000,"rateLimitType":"seven_day"},"message":{"model":"<synthetic>","usage":{"input_tokens":0}}}"#;
        let t = tally(&[
            refusal.into(),
            reply("m1", "r1", "claude-x", 1, 1, 1, 1, false),
        ]);
        assert_eq!(t.limit(1000), None);
        let t = tally(&[
            reply("m1", "r1", "claude-x", 1, 1, 1, 1, false),
            refusal.into(),
        ]);
        assert!(t.limit(1000).is_some());
    }

    #[test]
    fn slug_matches_claude_code() {
        assert_eq!(
            slug("/Users/me/.claude/my-claude-space"),
            "-Users-me--claude-my-claude-space"
        );
        assert_eq!(slug("/a b/c_d"), "-a-b-c-d");
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pd-usage-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_appends_and_restarts_on_shrink() {
        let root = tmp("files");
        let cwd = "/work/app-one";
        let dir = root.join(slug(cwd));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sess-1.jsonl");
        std::fs::write(
            &path,
            reply("m1", "r1", "claude-x", 1, 10, 0, 0, false) + "\n",
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let old = dir.join("sess-old.jsonl");
        std::fs::write(
            &old,
            reply("m9", "r9", "claude-x", 1, 1, 1, 1, false) + "\n",
        )
        .unwrap();
        let f = std::fs::File::options().write(true).open(&old).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(7 * 3600))
            .unwrap();

        let cwds = vec![
            cwd.to_string(),
            cwd.to_string(),
            "relative/path".into(),
            "ssh://host/x".into(),
        ];
        let got = collect_in(&root, &cwds, SystemTime::now());
        assert_eq!(
            got.len(),
            1,
            "old file, duplicates and non-local folders are skipped"
        );
        assert_eq!(got[0].session_id, "sess-1");
        assert_eq!(got[0].output, 10);

        let mut f = std::fs::File::options().append(true).open(&path).unwrap();
        f.write_all((reply("m2", "r2", "claude-y", 1, 5, 0, 0, false) + "\n").as_bytes())
            .unwrap();
        let got = collect_in(&root, &cwds[..1], SystemTime::now());
        assert_eq!(got[0].output, 15);
        assert_eq!(got[0].model.as_deref(), Some("claude-y"));

        std::fs::write(
            &path,
            reply("m3", "r3", "claude-z", 1, 7, 0, 0, false) + "\n",
        )
        .unwrap();
        let got = collect_in(&root, &cwds[..1], SystemTime::now());
        assert_eq!(got[0].output, 7, "a rewritten file is read from the start");
        let _ = std::fs::remove_dir_all(&root);
    }
}
