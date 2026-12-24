//! Supervised playdown-remote companion (Settings → Phone access).
//!
//! Playdown spawns the separately-installed `playdown-remote` binary with
//! `--json --parent-pid <us>`, reads its one-line ready handshake (URLs +
//! QR art), and kills it on toggle-off or app exit. The companion's own
//! parent watchdog covers crashes, so no orphaned server ever survives.
//!
//! Pairing and the device list are the companion's. Settings talks to it over
//! the pipes of this one process: commands go to its stdin as JSON lines
//! (`remote_companion_cmd`), and its `https`, `pairing`, `request` and
//! `devices` lines come back as `remote://event`. Nothing else on the
//! computer can take part in that conversation.

use std::io::BufRead;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, State};

/// The running companion, kept with what it was started with and its latest
/// addresses so another window (or a reopened Settings) can show the same QR
/// instead of restarting it - a restart mints a new token and voids every
/// link already scanned.
pub struct Running {
    child: Child,
    args: Option<String>,
    /// Latest JSON line carrying `urls`: the ready line, then any updates.
    info: Arc<Mutex<String>>,
    /// Where commands go, one JSON line each.
    stdin: Option<ChildStdin>,
}

#[derive(Default)]
pub struct Companion(pub Mutex<Option<Running>>);

/// Kill + reap the supervised companion (idempotent).
pub fn shutdown(slot: &Companion) {
    if let Some(mut run) = slot.0.lock().unwrap().take() {
        end(&mut run.child);
    }
}

/// On quit: a running `--https-off` ends too. It is short, but it starts
/// `tailscale`, and nothing may be left running behind the app.
pub fn stop_helpers() {
    HTTPS_OFF.stop();
}

/// End the companion together with what it started. It runs in a process
/// group of its own, and a kill is nothing it can react to: a `tailscale`
/// call it was waiting for would stay behind without anyone to stop it.
fn end(child: &mut Child) {
    // Only while it still runs is the group id surely ours. Once it was
    // reaped, the number may belong to someone else.
    #[cfg(unix)]
    if matches!(child.try_wait(), Ok(None)) {
        crate::proc::signal_group(child.id() as i32, true);
    }
    let _ = child.kill();
    let _ = child.wait(); // reap: no zombies
}

/// What Settings may tell the companion. Only these, in exactly these shapes:
/// the line that is written is made here, not passed through.
#[derive(serde::Deserialize, serde::Serialize, Debug, PartialEq)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum CompanionCmd {
    /// Say the HTTPS state, the pairing window, a waiting request and the
    /// device list again.
    State,
    /// Open or close the pairing window.
    Pair { open: bool },
    /// Answer an app that asks to be let in.
    Decide { pid: u64, approve: bool, access: String },
    /// What a paired device may do.
    Access { id: String, access: String },
    Revoke { id: String },
    Rename { id: String, name: String },
}

const NOT_RUNNING: &str = "The phone companion is not running.";

/// The line for the companion's stdin, or why this command is not sent.
fn control_line(cmd: CompanionCmd) -> Result<String, String> {
    let id_ok = |id: &str| !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_graphic());
    let access_ok = |a: &str| a == "full" || a == "view";
    let cmd = match cmd {
        CompanionCmd::Decide { ref access, .. } | CompanionCmd::Access { ref access, .. } if !access_ok(access) => {
            return Err("access is full or view".into());
        }
        CompanionCmd::Access { ref id, .. } | CompanionCmd::Revoke { ref id } | CompanionCmd::Rename { ref id, .. }
            if !id_ok(id) =>
        {
            return Err("bad device id".into());
        }
        CompanionCmd::Rename { id, name } => {
            let name: String = name.chars().filter(|c| !c.is_control()).take(48).collect();
            if name.trim().is_empty() {
                return Err("a device needs a name".into());
            }
            CompanionCmd::Rename { id, name: name.trim().to_string() }
        }
        other => other,
    };
    // serde_json writes control characters as escapes, so this is one line.
    let mut line = serde_json::to_string(&cmd).map_err(|e| e.to_string())?;
    line.push('\n');
    Ok(line)
}

/// Tell the supervised companion something (see `CompanionCmd`). What it
/// answers comes as `remote://event`.
#[tauri::command]
pub fn remote_companion_cmd(state: State<Companion>, cmd: CompanionCmd) -> Result<(), String> {
    use std::io::Write;
    let line = control_line(cmd)?;
    let mut slot = state.0.lock().unwrap();
    let stdin = slot.as_mut().and_then(|r| r.stdin.as_mut()).ok_or(NOT_RUNNING)?;
    // The pipe does not block (see `remote_companion_start`): a companion
    // that stopped reading gets an error here, not a window that hangs.
    stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush()).map_err(|e| match e.kind() {
        std::io::ErrorKind::WouldBlock => "The phone companion is not answering. Turn Remote access off and on.".to_string(),
        _ => NOT_RUNNING.to_string(),
    })
}

/// What a stdout line after the ready line is for.
#[derive(Debug, PartialEq)]
enum Line {
    /// The addresses changed: kept, and the QR in every window follows.
    Urls,
    /// The HTTPS address, the pairing window, a request or the device list.
    Control,
    Other,
}

/// Told from the line's own fields, never from a word somewhere in it: a
/// device can be named anything, by whoever asks to be paired.
fn line_kind(line: &str) -> Line {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return Line::Other;
    };
    match v["event"].as_str() {
        Some("https" | "pairing" | "request" | "devices") => Line::Control,
        Some("urls") => Line::Urls,
        // A companion from before lines had a name.
        None if v["urls"].is_array() => Line::Urls,
        _ => Line::Other,
    }
}

/// The `--port` in the companion's arguments, when one is given.
fn port_arg(args: &str) -> Option<u16> {
    let mut words = args.split_whitespace();
    let mut port = None;
    while let Some(w) = words.next() {
        if w == "--port" {
            // As the companion reads it: the last one counts, a bad one is none.
            port = words.next().and_then(|p| p.parse().ok());
        }
    }
    port
}

/// One at a time, in a process group of its own, so that a `tailscale` call
/// it started ends with it.
static HTTPS_OFF: crate::proc::Job = crate::proc::Job::new();

/// Take the HTTPS address the companion set up out of Tailscale again:
/// `playdown-remote --https-off`, for the port in `args` (the companion's
/// arguments). Ok = what it said ("Removed https://..." or that there was
/// none). The companion leaves the address in place when it exits, on
/// purpose, so this is the only thing that removes it.
#[cfg(unix)]
#[tauri::command]
pub async fn remote_https_off(args: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let bin = find_binary().ok_or("playdown-remote is not installed.")?;
        // A companion from before this flag ignores it and starts its server
        // instead. Its help says whether it knows the flag.
        let mut help = Command::new(&bin);
        help.arg("--help");
        let help = crate::proc::run(&mut help, std::time::Duration::from_secs(5))?;
        if !String::from_utf8_lossy(&help.stdout).contains("--https-off") {
            return Err("This playdown-remote is too old to remove the address. Update it first.".into());
        }
        let mut cmd = Command::new(&bin);
        cmd.arg("--https-off");
        if let Some(port) = args.as_deref().and_then(port_arg) {
            cmd.arg("--port").arg(port.to_string());
        }
        let out = HTTPS_OFF.run(&mut cmd, std::time::Duration::from_secs(30))?;
        if !out.status.success() {
            return Err(crate::proc::failure_text(&out));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(unix))]
#[tauri::command]
pub async fn remote_https_off(args: Option<String>) -> Result<String, String> {
    let _ = args;
    Err("The companion is for macOS and Linux.".into())
}

/// Is the companion in the slot still the one that owns `info`? (A pid could
/// be reused; the `info` handle is unique to each spawn.)
fn is_current(app: &tauri::AppHandle, info: &Arc<Mutex<String>>) -> bool {
    let state = app.state::<Companion>();
    let slot = state.0.lock().unwrap();
    slot.as_ref().is_some_and(|r| Arc::ptr_eq(&r.info, info))
}

/// Take the companion out of the slot if it is still the one owning `info`.
fn take_if(app: &tauri::AppHandle, info: &Arc<Mutex<String>>) -> Option<Running> {
    let state = app.state::<Companion>();
    let mut slot = state.0.lock().unwrap();
    if slot.as_ref().is_some_and(|r| Arc::ptr_eq(&r.info, info)) {
        slot.take()
    } else {
        None
    }
}

fn find_binary() -> Option<std::path::PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    for c in [
        format!("{home}/.local/bin/playdown-remote"),
        "/usr/local/bin/playdown-remote".to_string(),
        "/opt/homebrew/bin/playdown-remote".to_string(),
    ] {
        let p = std::path::PathBuf::from(&c);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(out) = Command::new("which").arg("playdown-remote").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s.into());
            }
        }
    }
    None
}

#[tauri::command]
pub fn remote_companion_installed() -> bool {
    find_binary().is_some()
}

/// The companion's own installer, the same line its README gives: it picks
/// the latest release for this OS and CPU from GitHub and puts the binary in
/// /usr/local/bin, or ~/.local/bin when that is not writable (no sudo, no
/// prompt). Run here so Settings can install it with one click.
#[cfg(unix)]
const INSTALLER: &str =
    "curl -fsSL https://raw.githubusercontent.com/z-alamsyah/playdown-remote/main/install.sh | sh";

/// Install (or update to) the latest companion; Ok = the installer's
/// "Installed ..." line. Replacing the binary of a running companion is safe:
/// the installer unlinks the old file first, so the running one keeps its copy
/// until Settings restarts it.
#[cfg(unix)]
#[tauri::command]
pub async fn remote_companion_install() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", INSTALLER]);
        // proc::run kills and reaps it if the download hangs.
        let out = crate::proc::run(&mut cmd, std::time::Duration::from_secs(300))?;
        if !out.status.success() {
            return Err(crate::proc::failure_text(&out));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text
            .lines()
            .find(|l| l.starts_with("Installed"))
            .unwrap_or("Installed");
        // The installer picks /usr/local/bin when it can write there, while
        // Playdown looks in ~/.local/bin first: an older copy there would keep
        // running. Say so rather than report a success that changes nothing.
        if let (Some(wrote), Some(runs)) = (installed_path(line), find_binary()) {
            if !same_file(&wrote, &runs) {
                return Err(format!(
                    "{line}, but Playdown starts {} (found first). Remove that copy to use the new one.",
                    runs.display()
                ));
            }
        }
        Ok(line.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Where the installer's "Installed playdown-remote vX → /path" line put it.
#[cfg(unix)]
fn installed_path(line: &str) -> Option<std::path::PathBuf> {
    let path = line.split_once('→')?.1.trim();
    (!path.is_empty()).then(|| path.into())
}

#[cfg(unix)]
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[derive(serde::Serialize)]
pub struct CompanionUpdate {
    /// The newest release, as "0.3.0".
    latest: String,
    /// Newer than `current` (or `current` is not known).
    newer: bool,
}

/// How the name of this computer's companion file ends in a release.
#[cfg(unix)]
const FILE: &str = match (cfg!(target_os = "macos"), cfg!(target_arch = "aarch64")) {
    (true, true) => "-darwin-arm64.tar.gz",
    (true, false) => "-darwin-x64.tar.gz",
    (false, true) => "-linux-arm64.tar.gz",
    (false, false) => "-linux-x64.tar.gz",
};

/// Compare the running companion's version (from its ready line) with the
/// newest release. Asked only when the user clicks "Check for update".
#[cfg(unix)]
#[tauri::command]
pub async fn remote_companion_check_update(current: Option<String>) -> Result<CompanionUpdate, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let latest = crate::app_update::latest_release("playdown-remote", FILE)?;
        let newer = current.as_deref().is_none_or(|c| crate::app_update::is_newer(&latest, c));
        Ok(CompanionUpdate { latest, newer })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(unix))]
#[tauri::command]
pub async fn remote_companion_check_update(current: Option<String>) -> Result<CompanionUpdate, String> {
    let _ = current;
    Err("The companion is for macOS and Linux.".into())
}

#[cfg(not(unix))]
#[tauri::command]
pub async fn remote_companion_install() -> Result<String, String> {
    Err("The installer is for macOS and Linux.".into())
}

#[tauri::command]
pub fn remote_companion_running(state: State<Companion>) -> bool {
    let mut slot = state.0.lock().unwrap();
    match slot.as_mut() {
        Some(r) => match r.child.try_wait() {
            Ok(None) => true,
            _ => {
                *slot = None;
                false
            }
        },
        None => false,
    }
}

#[tauri::command]
pub fn remote_companion_stop(app: tauri::AppHandle, state: State<Companion>) {
    shutdown(&state);
    // Other windows still show the old QR; tell them it is gone.
    let _ = app.emit("remote://companion-exit", ());
}

/// Spawn the companion and return its JSON ready line (urls + QR art).
#[tauri::command]
pub fn remote_companion_start(
    app: tauri::AppHandle,
    state: State<Companion>,
    extra_args: Option<String>,
    restart: Option<bool>,
) -> Result<String, String> {
    // Every window asks for the companion when it loads. Hand back the live
    // one unless asked to restart (or the arguments changed).
    if !restart.unwrap_or(false) {
        let mut slot = state.0.lock().unwrap();
        if let Some(run) = slot.as_mut() {
            if run.args == extra_args && matches!(run.child.try_wait(), Ok(None)) {
                return Ok(run.info.lock().unwrap().clone());
            }
        }
    }
    shutdown(&state); // restart semantics — a stale instance would hold the port

    let bin = find_binary().ok_or(
        "playdown-remote is not installed. Run:\n\
         curl -fsSL https://raw.githubusercontent.com/z-alamsyah/playdown-remote/main/install.sh | sh",
    )?;

    let mut cmd = Command::new(bin);
    cmd.arg("--json")
        .arg("--parent-pid")
        .arg(std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(extra) = &extra_args {
        for a in extra.split_whitespace() {
            cmd.arg(a);
        }
    }
    // A group of its own, so that stopping it stops what it started (`end`).
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let stdin = child.stdin.take();
    // Commands are written from the window's thread: never let one wait on a
    // companion that does not read. A line is far smaller than the pipe, so
    // it goes in whole or not at all.
    #[cfg(unix)]
    if let Some(pipe) = &stdin {
        use std::os::fd::AsRawFd;
        // SAFETY: fcntl on a descriptor we own; our end of the pipe only.
        unsafe {
            let flags = libc::fcntl(pipe.as_raw_fd(), libc::F_GETFL);
            if flags >= 0 {
                libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }
    }

    // Drain stderr forever (a full pipe would block the companion); keep a
    // small tail for error reporting.
    let err_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let err_tail2 = err_tail.clone();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
            let mut t = err_tail2.lock().unwrap();
            t.push_str(&line);
            t.push('\n');
            if t.len() > 4096 {
                let cut = t.len() - 4096;
                let cut = t.char_indices().map(|(i, _)| i).find(|&i| i >= cut).unwrap_or(0);
                t.drain(..cut);
            }
        }
    });

    // First stdout line = ready handshake. Later lines carrying `urls` are
    // address changes (Tailscale or Wi-Fi coming up after start): keep them
    // and pass them to every window. EOF means the companion exited.
    let info: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let info2 = info.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let (filed_tx, filed_rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout);
        let mut line = String::new();
        let _ = reader.read_line(&mut line);
        *info2.lock().unwrap() = line.clone();
        let _ = tx.send(line);
        // Wait until the child is in the slot (or start gave up on it), so an
        // instant exit below can't miss it.
        let _ = filed_rx.recv();
        loop {
            let mut next = String::new();
            match reader.read_line(&mut next) {
                Ok(0) | Err(_) => break,
                _ => {}
            }
            if !is_current(&app, &info2) {
                continue;
            }
            match line_kind(&next) {
                Line::Urls => {
                    *info2.lock().unwrap() = next.clone();
                    let _ = app.emit("remote://companion", next);
                }
                // Not kept: Settings asks for the state again when it opens.
                Line::Control => {
                    let _ = app.emit("remote://event", next);
                }
                Line::Other => {}
            }
        }
        // It exited on its own (Disconnect, crash): reap it now rather than
        // leave a zombie until remote access is turned off, and tell the UI
        // its QR is dead. A companion we replaced or stopped is not ours to
        // report.
        if let Some(mut run) = take_if(&app, &info2) {
            end(&mut run.child); // already gone in practice
            let _ = app.emit("remote://companion-exit", ());
        }
    });

    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(line) if line.contains("\"ready\"") => {
            *state.0.lock().unwrap() = Some(Running { child, args: extra_args, info, stdin });
            let _ = filed_tx.send(());
            Ok(line)
        }
        _ => {
            end(&mut child);
            std::thread::sleep(std::time::Duration::from_millis(150)); // let the drain catch up
            let err = err_tail.lock().unwrap().trim().to_string();
            Err(if err.is_empty() {
                "playdown-remote did not start (port in use?)".into()
            } else {
                err
            })
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_installer_line_says_where_it_put_the_binary() {
        assert_eq!(
            installed_path("Installed playdown-remote v0.3.0 → /Users/me/.local/bin/playdown-remote"),
            Some("/Users/me/.local/bin/playdown-remote".into())
        );
        assert_eq!(installed_path("Installed"), None);
        assert_eq!(installed_path("Installed playdown-remote v0.3.0 → "), None);
    }

    fn cmd(json: &str) -> Result<String, String> {
        control_line(serde_json::from_str(json).map_err(|e| e.to_string())?)
    }

    #[test]
    fn settings_may_say_these_things_and_nothing_else() {
        for (said, written) in [
            (r#"{"cmd":"state"}"#, r#"{"cmd":"state"}"#),
            (r#"{"cmd":"pair","open":true}"#, r#"{"cmd":"pair","open":true}"#),
            (r#"{"cmd":"pair","open":false}"#, r#"{"cmd":"pair","open":false}"#),
            (
                r#"{"cmd":"decide","pid":7,"approve":true,"access":"full"}"#,
                r#"{"cmd":"decide","pid":7,"approve":true,"access":"full"}"#,
            ),
            (
                r#"{"cmd":"decide","pid":7,"approve":false,"access":"view"}"#,
                r#"{"cmd":"decide","pid":7,"approve":false,"access":"view"}"#,
            ),
            (r#"{"cmd":"access","id":"9f2c41d07ab3e615","access":"view"}"#, r#"{"cmd":"access","id":"9f2c41d07ab3e615","access":"view"}"#),
            (r#"{"cmd":"revoke","id":"9f2c41d07ab3e615"}"#, r#"{"cmd":"revoke","id":"9f2c41d07ab3e615"}"#),
            (r#"{"cmd":"rename","id":"a1","name":"  Work tablet "}"#, r#"{"cmd":"rename","id":"a1","name":"Work tablet"}"#),
            // What is not part of a command is not passed on.
            (r#"{"cmd":"pair","open":true,"token":"x","cmd2":"y"}"#, r#"{"cmd":"pair","open":true}"#),
        ] {
            assert_eq!(cmd(said).as_deref(), Ok(format!("{written}\n").as_str()), "{said}");
        }
        for refused in [
            r#"{"cmd":"exit"}"#,
            r#"{"cmd":"https","on":true}"#,
            r#"{"event":"pairing","open":true}"#,
            r#"{"cmd":"pair"}"#,
            r#"{"cmd":"pair","open":"yes"}"#,
            r#"{"cmd":"decide","pid":7,"approve":true}"#,
            r#"{"cmd":"decide","pid":7,"approve":true,"access":"admin"}"#,
            r#"{"cmd":"decide","pid":"7","approve":true,"access":"full"}"#,
            r#"{"cmd":"access","id":"a1","access":"FULL"}"#,
            r#"{"cmd":"revoke","id":""}"#,
            r#"{"cmd":"revoke","id":"a b"}"#,
            r#"{"cmd":"rename","id":"a1","name":"   "}"#,
            r#"[]"#,
        ] {
            assert!(cmd(refused).is_err(), "{refused}");
        }
        let long = "x".repeat(65);
        assert!(cmd(&format!(r#"{{"cmd":"revoke","id":"{long}"}}"#)).is_err());
    }

    #[test]
    fn a_command_is_always_one_line() {
        let line = cmd(r#"{"cmd":"rename","id":"a1","name":"a\nb\r{\"cmd\":\"pair\",\"open\":true}\u2028c"}"#).unwrap();
        assert_eq!(line.matches('\n').count(), 1, "{line:?}");
        assert!(line.ends_with('\n'));
        assert!(!line.contains('\r'));
        // The name is text inside one command, whatever it looks like.
        let back: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(back["cmd"], "rename");
        assert_eq!(back.as_object().unwrap().len(), 3);
        let long = cmd(&format!(r#"{{"cmd":"rename","id":"a1","name":"{}"}}"#, "é".repeat(500))).unwrap();
        assert!(long.len() < 200, "{}", long.len());
    }

    #[test]
    fn a_line_is_sorted_by_what_it_is_not_by_a_word_in_it() {
        for shown in [
            r#"{"event":"https","state":"ready","url":"https://mac.tail1.ts.net/"}"#,
            r#"{"event":"pairing","open":false,"reason":"closed"}"#,
            r#"{"event":"request","pid":3,"end":"left"}"#,
            r#"{"event":"devices","devices":[],"saved":true}"#,
            // A device that calls itself "urls" does not turn its line into
            // an address update (which would empty the QR in Settings).
            r#"{"event":"devices","devices":[{"id":"a1","name":"urls"}],"saved":true}"#,
            r#"{"event":"request","pid":4,"name":"urls","platform":"\"urls\"","via":"lan","encrypted":false,"confirm":"123456"}"#,
        ] {
            assert_eq!(line_kind(shown), Line::Control, "{shown}");
        }
        for addresses in [r#"{"event":"urls","urls":[]}"#, r#"{"urls":[{"url":"http://10.0.0.2:7423/#t=x","kind":"lan","qr":null}]}"#] {
            assert_eq!(line_kind(addresses), Line::Urls, "{addresses}");
        }
        for not in [
            r#"{"event":"ready","version":"0.7.0","urls":[]}"#,
            r#"{"event":"token","token":"x"}"#,
            r#"{"https":"ready"}"#,
            r#"{"urls":"none"}"#,
            "pairing",
            "",
        ] {
            assert_eq!(line_kind(not), Line::Other, "{not}");
        }
    }

    #[test]
    fn the_port_is_the_one_the_companion_would_use() {
        assert_eq!(port_arg("--port 7500"), Some(7500));
        assert_eq!(port_arg("--view-only --port 7500 --telegram x"), Some(7500));
        assert_eq!(port_arg("--port 7500 --port 7600"), Some(7600));
        assert_eq!(port_arg("--view-only"), None);
        assert_eq!(port_arg("--port"), None);
        assert_eq!(port_arg("--port nine"), None);
        assert_eq!(port_arg(""), None);
    }
}
