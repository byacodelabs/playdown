//! Claude Code sessions shown as a chat UI instead of a terminal.
//!
//! Each session is one `claude -p` process speaking stream-json on its
//! stdin/stdout (the same protocol the Agent SDK uses). This module is only
//! the transport: it starts the process, forwards every stdout line to the
//! window as a `claude://{id}` event, writes lines the window sends to stdin,
//! and ends the process. The protocol itself (initialize, user messages,
//! permission answers) lives in the frontend (src/lib/claude-ui).
//!
//! No zombies: every process runs in its own process group; ending a session
//! closes stdin, signals the whole group (SIGTERM, then SIGKILL) and waits.
//! A closed window ends its sessions, and so does quitting the app.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
    window: String,
}

#[derive(Default, Clone)]
pub struct ClaudeState(Arc<Mutex<HashMap<String, Proc>>>);

impl ClaudeState {
    /// A window closed: end the sessions it showed.
    pub fn release_window(&self, window: &str) {
        let gone: Vec<Proc> = {
            let mut map = self.0.lock().unwrap();
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, p)| p.window == window)
                .map(|(id, _)| id.clone())
                .collect();
            ids.into_iter().filter_map(|id| map.remove(&id)).collect()
        };
        for p in gone {
            end(p, false);
        }
    }

    /// The app is quitting: end every session and wait for each.
    pub fn shutdown_all(&self) {
        let all: Vec<Proc> = self.0.lock().unwrap().drain().map(|(_, p)| p).collect();
        for p in all {
            end(p, true);
        }
    }
}

/// End a process: close stdin (claude exits on EOF between turns), then
/// SIGTERM the group, SIGKILL after a grace period, and always reap it.
/// `block` waits here (app exit); otherwise a thread does the waiting.
fn end(mut p: Proc, block: bool) {
    drop(p.stdin.take());
    let mut run = move || {
        let pid = p.child.id();
        signal_tree(pid, false);
        let give_up = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < give_up && matches!(p.child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(20));
        }
        if matches!(p.child.try_wait(), Ok(None)) {
            signal_tree(pid, true);
            let _ = p.child.kill();
        }
        let _ = p.child.wait();
    };
    if block {
        run();
    } else {
        std::thread::spawn(run);
    }
}

/// Signal the session's whole process tree. On unix the child leads its own
/// process group (process_group(0) at spawn), so the group id is its pid.
fn signal_tree(pid: u32, hard: bool) {
    #[cfg(unix)]
    {
        let sig = if hard { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: plain syscall on a group we created; errors (group already
        // gone) are fine to ignore.
        unsafe {
            libc::killpg(pid as i32, sig);
        }
    }
    #[cfg(windows)]
    {
        if hard {
            let mut cmd = Command::new("taskkill");
            cmd.args(["/T", "/F", "/PID", &pid.to_string()]);
            no_window(&mut cmd);
            let _ = cmd.status();
        }
    }
}

#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
}

/// The stream-json arguments, the same ones the Agent SDK passes.
fn claude_args(resume: Option<&str>, model: Option<&str>, mode: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--input-format",
        "stream-json",
        "--include-partial-messages",
        "--permission-prompt-tool=stdio",
        // Only makes "Bypass permissions" selectable from the mode menu; the
        // session still starts in whatever mode was asked for (never bypass by
        // default). Without it the CLI refuses to switch to bypass later.
        "--allow-dangerously-skip-permissions",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(id) = resume.filter(|s| is_session_id(s)) {
        a.push("--resume".into());
        a.push(id.into());
    }
    if let Some(m) = model.filter(|s| is_plain_word(s)) {
        a.push("--model".into());
        a.push(m.into());
    }
    if let Some(m) = mode.filter(|s| is_plain_word(s)) {
        a.push("--permission-mode".into());
        a.push(m.into());
    }
    a
}

/// Session ids are UUIDs; anything else is refused before it reaches argv.
fn is_session_id(s: &str) -> bool {
    s.len() == 36 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Model names and permission modes: letters, digits, `-`, `.`, `_`, `[`, `]`.
fn is_plain_word(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '[' | ']'))
}

/// Build the command. On unix it runs through the user's login shell, the way
/// Playdown's terminals start, so `claude` resolves on the same PATH and sees
/// the same environment as when typed in a terminal (a GUI app inherits only
/// launchd's minimal PATH). The arguments travel as positional parameters,
/// never inside the script string.
fn build_command(args: &[String]) -> Command {
    #[cfg(unix)]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let name = std::path::Path::new(&shell)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        // POSIX-style shells understand `exec "$0" "$@"`; for others (fish,
        // nu) fall back to finding the binary directly.
        if matches!(name, "zsh" | "bash" | "sh" | "dash" | "ksh") {
            let mut cmd = Command::new(&shell);
            cmd.arg("-l")
                .arg("-c")
                .arg(r#"exec claude "$@""#)
                .arg("claude")
                .args(args);
            return cmd;
        }
        let bin = crate::proc::find_tool("claude")
            .map(|p| p.into_os_string())
            .unwrap_or_else(|| "claude".into());
        let mut cmd = Command::new(bin);
        cmd.args(args);
        cmd
    }
    #[cfg(windows)]
    {
        // npm installs a claude.cmd shim, which only cmd can start.
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg("claude").args(args);
        no_window(&mut cmd);
        cmd
    }
}

/// Start a session. Output arrives as `claude://{id}` events, one JSON line
/// each (non-JSON lines, e.g. a login shell's greeting, are the frontend's to
/// skip); `claude-exit://{id}` carries the exit code and the stderr tail.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn claude_open(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, ClaudeState>,
    id: String,
    cwd: String,
    resume: Option<String>,
    model: Option<String>,
    permission_mode: Option<String>,
) -> Result<(), String> {
    if state.0.lock().unwrap().contains_key(&id) {
        return Ok(());
    }
    if !std::path::Path::new(&cwd).is_dir() {
        return Err(format!("Folder not found: {cwd}"));
    }
    let args = claude_args(resume.as_deref(), model.as_deref(), permission_mode.as_deref());
    let mut cmd = build_command(&args);
    cmd.current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not start Claude Code: {e}"))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;

    // stderr: keep the last few KB for the exit report.
    let tail = Arc::new(Mutex::new(Vec::<u8>::new()));
    let tail2 = tail.clone();
    let err_thread = std::thread::spawn(move || {
        let mut r = stderr;
        let mut buf = [0u8; 4096];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut t = tail2.lock().unwrap();
            t.extend_from_slice(&buf[..n]);
            let len = t.len();
            if len > 8192 {
                t.drain(..len - 8192);
            }
        }
    });

    let out_event = format!("claude://{id}");
    let exit_event = format!("claude-exit://{id}");
    let st = state.inner().clone();
    let sid = id.clone();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let reader = BufReader::with_capacity(1 << 16, stdout);
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let _ = app2.emit(&out_event, line);
        }
        let _ = err_thread.join();
        // stdout closed: the process ended (or is ending). Reap it here
        // unless claude_close already took it over.
        let code = st
            .0
            .lock()
            .unwrap()
            .remove(&sid)
            .and_then(|mut p| {
                drop(p.stdin.take());
                p.child.wait().ok().and_then(|s| s.code())
            });
        let stderr_tail = String::from_utf8_lossy(&tail.lock().unwrap()).to_string();
        let _ = app2.emit(
            &exit_event,
            serde_json::json!({ "code": code, "stderr": stderr_tail }),
        );
    });

    state.0.lock().unwrap().insert(
        id,
        Proc {
            child,
            stdin,
            window: window.label().to_string(),
        },
    );
    Ok(())
}

/// Write one stream-json line to a session's stdin.
#[tauri::command]
pub fn claude_send(state: State<'_, ClaudeState>, id: String, line: String) -> Result<(), String> {
    let mut map = state.0.lock().unwrap();
    let p = map.get_mut(&id).ok_or("This Claude session is not running.")?;
    let w = p.stdin.as_mut().ok_or("This Claude session is closing.")?;
    let mut data = line.replace('\n', " ");
    data.push('\n');
    w.write_all(data.as_bytes())
        .and_then(|_| w.flush())
        .map_err(|e| format!("Could not reach Claude Code: {e}"))
}

/// End a session's process. Harmless when it is already gone.
#[tauri::command]
pub fn claude_close(state: State<'_, ClaudeState>, id: String) -> Result<(), String> {
    let p = state.0.lock().unwrap().remove(&id);
    if let Some(p) = p {
        end(p, false);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_carry_the_stream_json_flags() {
        let a = claude_args(None, None, None);
        for f in ["-p", "--input-format", "--output-format", "--permission-prompt-tool=stdio"] {
            assert!(a.iter().any(|x| x == f), "missing {f}");
        }
        assert!(!a.iter().any(|x| x == "--resume"));
    }

    #[test]
    fn bypass_is_selectable_but_never_the_default() {
        let a = claude_args(None, None, None);
        assert!(a.iter().any(|x| x == "--allow-dangerously-skip-permissions"));
        assert!(!a.iter().any(|x| x == "--dangerously-skip-permissions"));
        assert!(!a.iter().any(|x| x == "--permission-mode"));
    }

    #[test]
    fn resume_takes_only_a_session_id() {
        let id = "de9012c2-dbee-439e-b96c-52bf6e7efaf6";
        let a = claude_args(Some(id), None, None);
        assert!(a.windows(2).any(|w| w[0] == "--resume" && w[1] == id));
        let bad = claude_args(Some("x; rm -rf ~"), Some("opus; ls"), Some("$(id)"));
        assert!(!bad.iter().any(|x| x == "--resume" || x == "--model" || x == "--permission-mode"));
    }

    #[test]
    fn model_and_mode_pass_when_plain() {
        let a = claude_args(None, Some("claude-opus-5-5[1m]"), Some("acceptEdits"));
        assert!(a.windows(2).any(|w| w[0] == "--model" && w[1] == "claude-opus-5-5[1m]"));
        assert!(a.windows(2).any(|w| w[0] == "--permission-mode" && w[1] == "acceptEdits"));
    }

    /// A stand-in for claude: the real one is not run in tests. Checks that
    /// ending a session takes its whole group down and reaps it.
    #[cfg(unix)]
    #[test]
    fn ending_a_session_kills_its_group() {
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg("sleep 30 & echo $!; wait")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0);
        let mut child = cmd.spawn().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let grandchild: i32 = line.trim().parse().unwrap();
        let stdin = child.stdin.take();
        end(
            Proc {
                child,
                stdin,
                window: "main".into(),
            },
            true,
        );
        std::thread::sleep(Duration::from_millis(100));
        // SAFETY: probing a pid with signal 0.
        let alive = unsafe { libc::kill(grandchild, 0) } == 0;
        assert!(!alive, "background child survived");
    }
}
