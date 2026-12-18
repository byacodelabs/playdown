//! Run helper programs (git, gh) without hanging and without leaving zombies.
//!
//! Every child is reaped: `try_wait` sees it exit, or the deadline passes and
//! it is killed and then waited for. Nothing here keeps a process or a thread
//! around after the call returns, except a reader thread whose pipe a stray
//! grandchild still holds open (see `collect`).

use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Only hits are cached: installing `gh` while Playdown runs must be noticed.
static FOUND: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn is_runnable(p: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Find a program on PATH, then in the usual install places. A GUI app on
/// macOS inherits only launchd's minimal PATH, so /opt/homebrew/bin (where
/// `gh` lives) is not on it.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    let cache = FOUND.get_or_init(Default::default);
    if let Some(p) = cache.lock().unwrap().get(name) {
        return Some(p.clone());
    }
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.extend(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/home/linuxbrew/.linuxbrew/bin",
        ]
        .iter()
        .map(PathBuf::from),
    );
    if let Some(h) = home() {
        dirs.push(h.join(".local/bin"));
    }
    let hit = dirs
        .into_iter()
        .map(|d| d.join(&file))
        .find(|p| is_runnable(p))?;
    cache.lock().unwrap().insert(name.to_string(), hit.clone());
    Some(hit)
}

/// Read a pipe to the end on its own thread. If a grandchild (a git
/// background job, say) keeps the pipe open after the child is gone, give up
/// after a moment instead of hanging; the thread ends when the pipe closes.
fn collect(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    rx
}

/// Run to completion or to the deadline. Never prompts: stdin is closed and
/// git/gh are told not to ask. Err = could not start, or timed out (killed
/// and reaped). A non-zero exit is NOT an error here: check `status`.
pub fn run(cmd: &mut Command, timeout: Duration) -> Result<Output, String> {
    run_inner(cmd, timeout, None)
}

/// A long job the user starts and can stop (an install, a download), one at
/// a time. It runs in its own process group, so stopping it, or Playdown
/// quitting, ends the helpers it started as well (brew runs curl, git and
/// ruby): nothing is left running behind the app.
pub struct Job {
    running: AtomicBool,
    stop: AtomicBool,
    /// Process group of the running child, 0 when none.
    pgid: AtomicI32,
}

impl Job {
    pub const fn new() -> Self {
        Job {
            running: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            pgid: AtomicI32::new(0),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// Like `run`, but stoppable. Err("stopped") when `stop` ended it.
    pub fn run(&self, cmd: &mut Command, timeout: Duration) -> Result<Output, String> {
        if self.running.swap(true, Ordering::AcqRel) {
            return Err("already running".into());
        }
        self.stop.store(false, Ordering::Release);
        let out = run_inner(cmd, timeout, Some(self));
        self.pgid.store(0, Ordering::Release);
        self.running.store(false, Ordering::Release);
        out
    }

    /// Ask the running child (and its group) to end now. Safe to call when
    /// nothing runs, and from the app's exit handler: the signal is sent
    /// right here, not left to the waiting thread.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        signal_group(self.pgid.load(Ordering::Acquire), false);
    }
}

impl Default for Job {
    fn default() -> Self {
        Self::new()
    }
}

/// SIGTERM (or SIGKILL with `hard`) to a whole process group.
fn signal_group(pgid: i32, hard: bool) {
    #[cfg(unix)]
    if pgid > 0 {
        let sig = if hard { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: plain syscall on a group id we created; errors (group
        // already gone) are fine to ignore.
        unsafe {
            libc::killpg(pgid, sig);
        }
    }
    #[cfg(not(unix))]
    let _ = (pgid, hard);
}

fn run_inner(cmd: &mut Command, timeout: Duration, job: Option<&Job>) -> Result<Output, String> {
    #[cfg(unix)]
    if job.is_some() {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1");
    #[cfg(windows)]
    {
        // No console window flashing up from a GUI app.
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(j) = job {
        // The group id is the child's pid (process_group(0) above).
        j.pgid.store(child.id() as i32, Ordering::Release);
    }
    // Ends the child: the whole group for a job (a polite SIGTERM, then
    // SIGKILL if it lingers), the child alone otherwise; always reaped.
    let end = |child: &mut std::process::Child| {
        if let Some(j) = job {
            let pgid = j.pgid.load(Ordering::Acquire);
            signal_group(pgid, false);
            let give_up = Instant::now() + Duration::from_secs(2);
            while Instant::now() < give_up && matches!(child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            signal_group(pgid, true);
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    // Read both pipes while waiting: a child that fills a pipe buffer would
    // otherwise block forever.
    let out = child.stdout.take().map(collect);
    let err = child.stderr.take().map(collect);

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if job.is_some_and(|j| j.stop.load(Ordering::Acquire)) => {
                end(&mut child);
                return Err("stopped".to_string());
            }
            Ok(None) if Instant::now() >= deadline => {
                end(&mut child);
                return Err("timed out".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                end(&mut child);
                return Err(e.to_string());
            }
        }
    };
    if let Some(j) = job {
        // Whatever the child left in its group (a helper it did not wait
        // for) goes with it.
        signal_group(j.pgid.load(Ordering::Acquire), true);
        // stop() signals the group itself, so the child may be gone before
        // the loop saw the request: that is still a stop, not a result.
        if j.stop.load(Ordering::Acquire) {
            return Err("stopped".to_string());
        }
    }
    let grab = |rx: Option<mpsc::Receiver<Vec<u8>>>| {
        rx.and_then(|r| r.recv_timeout(Duration::from_secs(2)).ok())
            .unwrap_or_default()
    };
    Ok(Output {
        status,
        stdout: grab(out),
        stderr: grab(err),
    })
}

/// stderr (or stdout when stderr is empty), trimmed: the message to show.
/// Installers print pages; the end says what went wrong.
pub fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

pub fn failure_text(o: &Output) -> String {
    let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
    if !err.is_empty() {
        return err;
    }
    let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if out.is_empty() {
        format!("exited with {}", o.status)
    } else {
        out
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn last_lines_keeps_the_end_of_a_long_log() {
        let log = "==> Fetching\n\nline 1\nline 2\nError: no space left\n";
        assert_eq!(last_lines(log, 2), "line 2\nError: no space left");
        assert_eq!(last_lines("one", 4), "one");
        assert_eq!(last_lines("", 4), "");
    }

    #[test]
    fn a_stopped_job_ends_its_whole_group() {
        static JOB: Job = Job::new();
        let dir = std::env::temp_dir().join(format!("pd-job-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pidfile = dir.join("grandchild.pid");
        // The child starts a grandchild (like brew starting curl) and waits.
        let script = format!("sleep 30 & echo $! > {}; wait", pidfile.display());
        let t = std::thread::spawn(move || JOB.run(&mut sh(&script), Duration::from_secs(20)));
        let start = Instant::now();
        while !pidfile.exists() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(100));
        assert!(JOB.is_running());
        assert_eq!(
            JOB.run(&mut sh("true"), Duration::from_secs(1))
                .unwrap_err(),
            "already running"
        );
        JOB.stop();
        assert_eq!(t.join().unwrap().unwrap_err(), "stopped");
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(!JOB.is_running());
        let pid: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // SAFETY: signal 0 only checks whether the process exists.
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        assert!(!alive, "grandchild still running");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_job_runs_again_after_it_finishes() {
        let job = Job::new();
        let o = job.run(&mut sh("echo hi"), Duration::from_secs(5)).unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "hi");
        let o = job.run(&mut sh("exit 2"), Duration::from_secs(5)).unwrap();
        assert_eq!(o.status.code(), Some(2));
    }

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.arg("-c").arg(script);
        c
    }

    #[test]
    fn captures_output_and_exit_status() {
        let o = run(
            &mut sh("echo out; echo err 1>&2; exit 3"),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(o.status.code(), Some(3));
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "out");
        assert_eq!(failure_text(&o), "err");
    }

    #[test]
    fn large_output_does_not_block_the_child() {
        // 1 MB, far past a pipe buffer: only works if both pipes are drained.
        // awk, not head: `head` is not always the coreutils one.
        let o = run(
            &mut sh("awk 'BEGIN { for (i = 0; i < 100000; i++) print \"012345678\" }'"),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(o.stdout.len(), 1_000_000);
    }

    #[test]
    fn a_slow_child_is_killed_and_reaped() {
        let started = Instant::now();
        let r = run(&mut sh("sleep 30"), Duration::from_millis(300));
        assert_eq!(r.unwrap_err(), "timed out");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "did not stop at the deadline"
        );
    }

    #[test]
    fn stdin_is_closed_so_nothing_waits_for_input() {
        let o = run(&mut sh("cat"), Duration::from_secs(5)).unwrap();
        assert!(o.status.success());
        assert!(o.stdout.is_empty());
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_panic() {
        assert!(run(
            &mut Command::new("definitely-not-a-real-program-xyz"),
            Duration::from_secs(1)
        )
        .is_err());
        assert!(find_tool("definitely-not-a-real-program-xyz").is_none());
    }

    #[test]
    fn finds_a_tool_that_exists() {
        assert!(find_tool("sh").is_some());
    }
}
