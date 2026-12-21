//! The Claude Code session running inside a Playdown terminal, so the row can
//! switch to the chat UI (the reverse of "Show as terminal").
//!
//! Claude Code keeps a small record per running interactive process in
//! `<Claude folder>/sessions/<pid>.json`: its session id, folder and whether
//! it is busy. This module looks for a process under the terminal's shell
//! that has such a record. The record belongs to Claude Code and is not a
//! documented interface: when it is missing or changes shape, the switch is
//! simply not offered.
//!
//! Claude Code writes the record once the first message (or command) is
//! sent. Before that, a claude started with `--resume <id>` or
//! `--session-id <id>` (as "Show as terminal" and "Resume Claude session"
//! do) is recognized from its arguments and folder; with no message since it
//! started, it cannot be busy.
//!
//! Only process details and that one small file are read, nothing goes over
//! the network, and nothing runs between calls.
//!
//! Local terminals on macOS and Linux only; server terminals are skipped.

use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::State;

use crate::terminal::TerminalState;

/// Claude Code running in a terminal.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TermClaude {
    pub pid: i32,
    /// When that process started (seconds since the epoch): with the pid, it
    /// names this exact process, so a signal never lands on a reused pid.
    #[serde(skip)]
    pub started: u64,
    pub session_id: String,
    /// The folder it runs in: `claude --resume` finds the conversation there.
    pub cwd: String,
    /// In a turn, or waiting on a question: not safe to move.
    pub busy: bool,
}

/// A record is well under 1 KB; anything this big is not one.
const MAX_RECORD: u64 = 64 * 1024;
/// How far below the shell to look (a wrapper script may sit in between).
const MAX_DEPTH: usize = 4;
/// Processes looked at below one shell, at most.
const MAX_PROCS: usize = 64;

const NOT_FOUND: &str = "No Claude Code session is running in this terminal.";
const BUSY: &str = "Claude is working. Wait until the turn ends (or stop it), then try again.";

fn sessions_dir() -> Option<PathBuf> {
    crate::agent_usage::claude_dir().map(|d| d.join("sessions"))
}

/// Claude Code session ids are UUIDs.
fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Read process `pid`'s record, if it is one of an interactive Claude Code
/// that started at `started` (a record left by an earlier process with the
/// same pid is older than that).
fn parse_record(raw: &[u8], pid: i32, started: u64) -> Option<TermClaude> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    if v.get("pid")?.as_i64()? != i64::from(pid) {
        return None;
    }
    // `claude -p` and SDK runs have nothing to continue in the chat UI.
    if let Some(kind) = v.get("kind").and_then(Value::as_str) {
        if kind != "interactive" {
            return None;
        }
    }
    let session_id = v.get("sessionId")?.as_str()?;
    let cwd = v.get("cwd")?.as_str()?;
    if !is_uuid(session_id) || !Path::new(cwd).is_absolute() {
        return None;
    }
    // Claude Code writes `startedAt` just after its process starts; a record
    // older than this process (seconds are whole, hence the slack) was left
    // by an earlier one with the same pid.
    if let Some(ms) = v.get("startedAt").and_then(Value::as_u64) {
        if ms / 1000 + 2 < started {
            return None;
        }
    }
    // Anything but a plain "idle" counts as busy; a record without a status
    // leaves the check to the terminal's own activity (see the frontend).
    let busy = v
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|s| s != "idle");
    Some(TermClaude {
        pid,
        started,
        session_id: session_id.to_string(),
        cwd: cwd.to_string(),
        busy,
    })
}

fn read_record(dir: &Path, pid: i32, started: u64) -> Option<TermClaude> {
    let path = dir.join(format!("{pid}.json"));
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_RECORD {
        return None;
    }
    parse_record(&std::fs::read(&path).ok()?, pid, started)
}

/// Whether these are the arguments of a claude (the binary, or node running
/// Claude Code's script).
fn is_claude(args: &[String]) -> bool {
    args.iter()
        .any(|a| a.to_ascii_lowercase().contains("claude"))
}

/// The session a claude was started on, from its arguments: `--resume <id>`
/// (`-r`) or `--session-id <id>`. None for anything else, with
/// `--fork-session` (the conversation moves to a new id) and in print mode
/// (`-p`: a one-shot run, possibly still working).
fn launched_id(args: &[String]) -> Option<&str> {
    if !is_claude(args)
        || args
            .iter()
            .any(|a| matches!(a.as_str(), "--fork-session" | "-p" | "--print"))
    {
        return None;
    }
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let v = match a.as_str() {
            "--resume" | "-r" | "--session-id" => it.next().map(String::as_str),
            _ => a
                .strip_prefix("--resume=")
                .or_else(|| a.strip_prefix("--session-id=")),
        };
        if let Some(v) = v.filter(|v| is_uuid(v)) {
            return Some(v);
        }
    }
    None
}

/// A claude below the shell that has not written its record yet, but was
/// started on a known session (see the module notes).
fn from_args(pid: i32, started: u64) -> Option<TermClaude> {
    let args = os::args(pid)?;
    let session_id = launched_id(&args)?.to_string();
    let cwd = os::cwd(pid).filter(|c| Path::new(c).is_absolute())?;
    Some(TermClaude {
        pid,
        started,
        session_id,
        cwd,
        busy: false,
    })
}

/// The nearest process below `shell` that has a Claude Code record, else
/// the nearest claude started on a known session.
fn find_in(dir: &Path, shell: i32) -> Option<TermClaude> {
    let mut level = vec![shell];
    let mut seen = 0;
    let mut launched = None;
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for p in level {
            for c in os::children(p) {
                seen += 1;
                if seen > MAX_PROCS {
                    return launched;
                }
                let Some(started) = os::started(c) else {
                    continue;
                };
                // A record counts only for a process that is a claude.
                if let Some(t) = read_record(dir, c, started) {
                    if os::args(c).is_some_and(|a| is_claude(&a)) {
                        return Some(t);
                    }
                }
                if launched.is_none() {
                    launched = from_args(c, started);
                }
                next.push(c);
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    launched
}

fn find(shell: i32) -> Option<TermClaude> {
    find_in(&sessions_dir()?, shell)
}

/// Whether the process `pid` that started at `started` still runs.
fn alive(pid: i32, started: u64) -> bool {
    os::started(pid) == Some(started)
}

/// The processes below `pid` (MCP servers, tool commands), each with its
/// start time.
fn tree(pid: i32) -> Vec<(i32, u64)> {
    let mut out = Vec::new();
    let mut level = vec![pid];
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for p in level {
            for c in os::children(p) {
                if out.len() >= MAX_PROCS {
                    return out;
                }
                if let Some(s) = os::started(c) {
                    out.push((c, s));
                    next.push(c);
                }
            }
        }
        level = next;
    }
    out
}

/// Wait until that process has exited. The terminal closing hangs it up,
/// and Claude Code then shuts down on its own (about 2.5 s for a used
/// session, closing its MCP servers). Still there after 5 s: SIGTERM; after
/// 10 s: SIGKILL for it and everything it started, so nothing is left.
fn wait_gone(pid: i32, started: u64) -> Result<(), String> {
    let t0 = Instant::now();
    let (mut termed, mut killed) = (false, false);
    loop {
        if !alive(pid, started) {
            return Ok(());
        }
        let waited = t0.elapsed();
        if waited > Duration::from_secs(12) {
            return Err(
                "The terminal was closed, but its Claude Code did not exit, so the chat was not started."
                    .into(),
            );
        }
        if !killed && waited > Duration::from_secs(10) {
            killed = true;
            for (c, s) in tree(pid) {
                os::signal(c, s, true);
            }
            os::signal(pid, started, true);
        } else if !termed && waited > Duration::from_secs(5) {
            termed = true;
            os::signal(pid, started, false);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The Claude Code session running in terminal `id`, if any.
#[tauri::command]
pub async fn term_claude(
    state: State<'_, TerminalState>,
    id: String,
) -> Result<Option<TermClaude>, String> {
    let Some(shell) = state.shell_pid(&id) else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || find(shell))
        .await
        .map_err(|e| e.to_string())
}

/// Hand terminal `id`'s Claude Code session to the chat UI: close the
/// terminal, then wait until that claude has exited, so the chat's
/// `claude --resume` never shares the session file with it. Refused while
/// Claude is busy.
#[tauri::command]
pub async fn term_claude_take(
    state: State<'_, TerminalState>,
    hub: State<'_, crate::bridge::Hub>,
    id: String,
) -> Result<TermClaude, String> {
    let shell = state.shell_pid(&id).ok_or(NOT_FOUND)?;
    let found = tauri::async_runtime::spawn_blocking(move || find(shell))
        .await
        .map_err(|e| e.to_string())?;
    let c = found.ok_or(NOT_FOUND)?;
    if c.busy {
        return Err(BUSY.into());
    }
    // A second switch of the same row (a double click) finds it closed.
    if !crate::terminal::close_session(&state, &hub, &id) {
        return Err(NOT_FOUND.into());
    }
    let (pid, started) = (c.pid, c.started);
    tauri::async_runtime::spawn_blocking(move || wait_gone(pid, started))
        .await
        .map_err(|e| e.to_string())??;
    Ok(c)
}

#[cfg(target_os = "macos")]
mod os {
    use std::mem::{size_of, MaybeUninit};

    pub fn children(pid: i32) -> Vec<i32> {
        let mut buf = vec![0i32; 256];
        // SAFETY: writes at most the byte size passed into a buffer we own;
        // returns how many pids it wrote.
        let n = unsafe {
            libc::proc_listchildpids(
                pid,
                buf.as_mut_ptr().cast(),
                (buf.len() * size_of::<i32>()) as libc::c_int,
            )
        };
        if n <= 0 {
            return Vec::new();
        }
        buf.truncate((n as usize).min(buf.len()));
        buf.retain(|&p| p > 0);
        buf
    }

    /// Start time of a running process (seconds since the epoch); None when
    /// it is gone or has exited and waits to be reaped.
    pub fn started(pid: i32) -> Option<u64> {
        // SAFETY: as in procs.rs: the call writes at most `size` bytes into a
        // struct we own, and the result is checked before it is read.
        unsafe {
            let mut bsd = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
            let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
            if libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                bsd.as_mut_ptr().cast(),
                size,
            ) != size
            {
                return None;
            }
            let bsd = bsd.assume_init();
            if bsd.pbi_status == libc::SZOMB {
                return None;
            }
            Some(bsd.pbi_start_tvsec)
        }
    }

    pub fn signal(pid: i32, started: u64, hard: bool) {
        if super::alive(pid, started) {
            let sig = if hard { libc::SIGKILL } else { libc::SIGTERM };
            // SAFETY: plain syscall; the pid was just checked to be that process.
            unsafe { libc::kill(pid, sig) };
        }
    }

    /// A process's arguments (the user's own processes only).
    pub fn args(pid: i32) -> Option<Vec<String>> {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut buf = vec![0u8; 256 * 1024];
        let mut len = buf.len();
        // SAFETY: the kernel writes at most `len` bytes into a buffer we own
        // and sets `len` to the count written.
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as libc::c_uint,
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 || len < 4 {
            return None;
        }
        super::parse_procargs(&buf[..len.min(buf.len())])
    }

    /// A process's working folder.
    pub fn cwd(pid: i32) -> Option<String> {
        // SAFETY: as in `started`: at most `size` bytes into a struct we own,
        // checked before it is read.
        unsafe {
            let mut vpi = MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
            let size = size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
            if libc::proc_pidinfo(
                pid,
                libc::PROC_PIDVNODEPATHINFO,
                0,
                vpi.as_mut_ptr().cast(),
                size,
            ) != size
            {
                return None;
            }
            let vpi = vpi.assume_init();
            let raw: Vec<u8> = vpi
                .pvi_cdir
                .vip_path
                .iter()
                .flatten()
                .map(|&c| c as u8)
                .collect();
            let end = raw.iter().position(|&b| b == 0)?;
            String::from_utf8(raw[..end].to_vec())
                .ok()
                .filter(|s| !s.is_empty())
        }
    }
}

/// Split macOS `KERN_PROCARGS2` output: argc, the executable path, NUL
/// padding, then the arguments (the environment follows; it is left out).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_procargs(buf: &[u8]) -> Option<Vec<String>> {
    let argc = usize::try_from(i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?)).ok()?;
    let mut parts = buf[4..].split(|&b| b == 0).filter(|p| !p.is_empty());
    parts.next()?; // the executable path
    Some(
        parts
            .take(argc)
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect(),
    )
}

#[cfg(target_os = "linux")]
mod os {
    pub fn children(pid: i32) -> Vec<i32> {
        // One small file per process on most kernels; else scan /proc.
        if let Ok(s) = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")) {
            return s
                .split_whitespace()
                .filter_map(|p| p.parse().ok())
                .collect();
        }
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<i32>().ok())
            .filter(|&p| {
                std::fs::read_to_string(format!("/proc/{p}/stat"))
                    .ok()
                    .and_then(|s| super::parse_stat(&s))
                    .is_some_and(|st| st.ppid == pid)
            })
            .collect()
    }

    fn boot_time() -> Option<u64> {
        let s = std::fs::read_to_string("/proc/stat").ok()?;
        s.lines()
            .find_map(|l| l.strip_prefix("btime "))?
            .trim()
            .parse()
            .ok()
    }

    pub fn started(pid: i32) -> Option<u64> {
        let st = super::parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)?;
        if st.state == 'Z' || st.state == 'X' {
            return None;
        }
        // SAFETY: plain sysconf query.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if hz <= 0 {
            return None;
        }
        Some(boot_time()? + st.start_ticks / hz as u64)
    }

    pub fn signal(pid: i32, started: u64, hard: bool) {
        if super::alive(pid, started) {
            let sig = if hard { libc::SIGKILL } else { libc::SIGTERM };
            // SAFETY: plain syscall; the pid was just checked to be that process.
            unsafe { libc::kill(pid, sig) };
        }
    }

    pub fn args(pid: i32) -> Option<Vec<String>> {
        let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        Some(
            raw.split(|&b| b == 0)
                .filter(|p| !p.is_empty())
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .collect(),
        )
    }

    pub fn cwd(pid: i32) -> Option<String> {
        std::fs::read_link(format!("/proc/{pid}/cwd"))
            .ok()?
            .to_str()
            .map(str::to_string)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod os {
    pub fn children(_pid: i32) -> Vec<i32> {
        Vec::new()
    }
    pub fn started(_pid: i32) -> Option<u64> {
        None
    }
    pub fn signal(_pid: i32, _started: u64, _hard: bool) {}
    pub fn args(_pid: i32) -> Option<Vec<String>> {
        None
    }
    pub fn cwd(_pid: i32) -> Option<String> {
        None
    }
}

/// The parts of a Linux `/proc/<pid>/stat` line this module needs.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Stat {
    state: char,
    ppid: i32,
    /// Clock ticks after boot.
    start_ticks: u64,
}

/// Parse `/proc/<pid>/stat`. The command name (field 2) may hold spaces and
/// parentheses, so fields are counted from its last `)`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_stat(line: &str) -> Option<Stat> {
    let rest = &line[line.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    Some(Stat {
        state: f.first()?.chars().next()?,
        ppid: f.get(1)?.parse().ok()?,
        // Field 22 overall; field 3 (state) is index 0 here.
        start_ticks: f.get(19)?.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "2c5aa45e-1b80-4ed6-9f00-f8ce3d71518e";

    fn record(pid: i32, started_ms: u64, status: &str) -> Vec<u8> {
        format!(
            r#"{{"pid":{pid},"sessionId":"{SID}","cwd":"/work/app","startedAt":{started_ms},"kind":"interactive","status":"{status}"}}"#
        )
        .into_bytes()
    }

    #[test]
    fn session_ids_must_be_uuids() {
        assert!(is_uuid(SID));
        assert!(!is_uuid("2c5aa45e-1b80-4ed6-9f00-f8ce3d71518"));
        assert!(!is_uuid("2c5aa45e/1b80-4ed6-9f00-f8ce3d71518e"));
        assert!(!is_uuid("../../../../etc/passwd-0000-0000000000"));
    }

    #[test]
    fn reads_an_idle_and_a_busy_record() {
        let t = parse_record(&record(42, 1_000_002_000, "idle"), 42, 1_000_000).unwrap();
        assert_eq!(t.session_id, SID);
        assert_eq!(t.cwd, "/work/app");
        assert!(!t.busy);
        assert!(
            parse_record(&record(42, 1_000_002_000, "busy"), 42, 1_000_000)
                .unwrap()
                .busy
        );
        // An unknown status is treated as busy.
        assert!(
            parse_record(&record(42, 1_000_002_000, "waiting"), 42, 1_000_000)
                .unwrap()
                .busy
        );
    }

    #[test]
    fn rejects_records_that_belong_to_another_process() {
        // Another pid in the file.
        assert!(parse_record(&record(41, 1_000_002_000, "idle"), 42, 1_000_000).is_none());
        // Left by an earlier process with the same pid.
        assert!(parse_record(&record(42, 900_000_000, "idle"), 42, 1_000_000).is_none());
        // Not interactive, a relative folder, or not JSON at all.
        let print = br#"{"pid":42,"sessionId":"2c5aa45e-1b80-4ed6-9f00-f8ce3d71518e","cwd":"/w","kind":"print"}"#;
        assert!(parse_record(print, 42, 0).is_none());
        let rel = br#"{"pid":42,"sessionId":"2c5aa45e-1b80-4ed6-9f00-f8ce3d71518e","cwd":"w"}"#;
        assert!(parse_record(rel, 42, 0).is_none());
        assert!(parse_record(b"not json", 42, 0).is_none());
    }

    fn strs(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reads_the_session_a_claude_was_started_on() {
        let id = |a: &[&str]| launched_id(&strs(a)).map(str::to_string);
        assert_eq!(id(&["claude", "--resume", SID]).as_deref(), Some(SID));
        assert_eq!(id(&["/opt/bin/claude", "-r", SID]).as_deref(), Some(SID));
        assert_eq!(
            id(&["node", "/x/claude-code/cli.js", &format!("--resume={SID}")]).as_deref(),
            Some(SID)
        );
        assert_eq!(
            id(&["claude", "--model", "opus", "--session-id", SID]).as_deref(),
            Some(SID)
        );
        // Forked to a new id, no id, a bad id, or not claude at all.
        assert_eq!(id(&["claude", "--resume", SID, "--fork-session"]), None);
        assert_eq!(id(&["claude", "--resume"]), None);
        assert_eq!(id(&["claude", "--resume", "latest"]), None);
        assert_eq!(id(&["vim", "--resume", SID]), None);
        assert_eq!(id(&["claude", "-p", "fix it", "--resume", SID]), None);
    }

    #[test]
    fn splits_macos_process_arguments() {
        let mut buf = 3i32.to_ne_bytes().to_vec();
        buf.extend_from_slice(
            b"/usr/local/bin/claude\0\0\0\0claude\0--resume\0abc\0HOME=/Users/me\0",
        );
        assert_eq!(
            parse_procargs(&buf).unwrap(),
            strs(&["claude", "--resume", "abc"])
        );
        assert!(parse_procargs(b"\x01").is_none());
    }

    #[test]
    fn parses_a_proc_stat_line_with_an_odd_name() {
        let line =
            "1234 (a (b) c) S 99 1234 1234 0 -1 4194560 1 0 0 0 5 6 0 0 20 0 1 0 777 1000 100";
        let s = parse_stat(line).unwrap();
        assert_eq!((s.state, s.ppid, s.start_ticks), ('S', 99, 777));
        assert!(parse_stat("garbage").is_none());
    }

    /// A real process tree: this test -> sh (the terminal's shell) -> sh
    /// named claude -> sleep. A record counts only for the claude; the
    /// claude is then waited for, and nothing is left running.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn finds_the_process_under_the_shell_and_waits_for_it_to_exit() {
        let dir = std::env::temp_dir().join(format!("pd-term-claude-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut sh = std::process::Command::new("sh")
            .args(["-c", "sh -c 'sleep 30; true' claude; true"])
            .spawn()
            .unwrap();
        let shell = sh.id() as i32;
        let t0 = Instant::now();
        let (kid, sleeper) = loop {
            if let Some(&k) = os::children(shell).first() {
                if let Some(&z) = os::children(k).first() {
                    break (k, z);
                }
            }
            assert!(t0.elapsed() < Duration::from_secs(5), "no child appeared");
            std::thread::sleep(Duration::from_millis(20));
        };
        let started = os::started(kid).unwrap();
        let sleeper_started = os::started(sleeper).unwrap();
        assert!(find_in(&dir, shell).is_none(), "no record yet");

        // A record on a process that is not a claude is ignored.
        let at = |s: u64| s * 1000 + 1500;
        std::fs::write(
            dir.join(format!("{sleeper}.json")),
            record(sleeper, at(sleeper_started), "idle"),
        )
        .unwrap();
        assert!(find_in(&dir, shell).is_none(), "sleep is not a claude");

        std::fs::write(
            dir.join(format!("{kid}.json")),
            record(kid, at(started), "idle"),
        )
        .unwrap();
        let found = find_in(&dir, shell).unwrap();
        assert_eq!(
            (found.pid, found.started, found.busy),
            (kid, started, false)
        );
        assert_eq!(tree(kid), vec![(sleeper, sleeper_started)]);

        // SAFETY: plain syscalls on processes this test started.
        unsafe {
            libc::kill(sleeper, libc::SIGKILL);
            libc::kill(kid, libc::SIGTERM);
        }
        wait_gone(kid, started).unwrap();
        assert!(!alive(kid, started) && !alive(sleeper, sleeper_started));
        sh.wait().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// No record yet: a process started as `claude --resume <id>` is found
    /// from its arguments, with its folder. Here: this test -> sh (the
    /// terminal's shell) -> sh named claude -> sleep.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn finds_a_resumed_claude_before_it_writes_a_record() {
        let empty =
            std::env::temp_dir().join(format!("pd-term-claude-none-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        let inner = format!("sh -c 'sleep 30; true' claude --resume {SID}; true");
        let mut shell = std::process::Command::new("sh")
            .args(["-c", &inner])
            .spawn()
            .unwrap();
        let sh_pid = shell.id() as i32;
        let t0 = Instant::now();
        let found = loop {
            if let Some(t) = find_in(&empty, sh_pid) {
                break t;
            }
            assert!(t0.elapsed() < Duration::from_secs(5), "not found");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(found.session_id, SID);
        assert!(!found.busy);
        let here = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(Path::new(&found.cwd).canonicalize().unwrap(), here);

        // End the whole little tree, leaving nothing behind.
        for p in os::children(found.pid) {
            // SAFETY: plain syscalls on processes this test started.
            unsafe { libc::kill(p, libc::SIGKILL) };
        }
        unsafe { libc::kill(found.pid, libc::SIGKILL) };
        shell.wait().unwrap();
        std::fs::remove_dir_all(&empty).unwrap();
    }
}
