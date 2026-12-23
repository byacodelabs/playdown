//! The environment a terminal has, for programs Playdown starts without one.
//!
//! An app opened from the Dock inherits only the system's minimal environment.
//! What a terminal adds comes from the user's shell files, and a good part of
//! those (~/.zshrc, the usual place for PATH and for the tokens MCP servers
//! ask for) is read by interactive shells only. So a shell is run the way a
//! terminal runs it, and asked what it ended up with.
//!
//! The answer stays in memory. It is never logged, written or sent anywhere.

use crate::proc::{find_tool, is_runnable, Job};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Vars = Arc<Vec<(OsString, OsString)>>;

/// A shell that takes longer is slow, or waits for something it will not get.
const TIMEOUT: Duration = Duration::from_secs(10);
/// How long an answer, or none, stands. Tokens expire and shell files change:
/// a session started later asks again, as a new terminal would.
const FRESH: Duration = Duration::from_secs(60);
/// Printed right before the environment: shell files may print things too.
const MARK: &str = "__PLAYDOWN_ENV__";
/// In a shell of its own, so nothing the user's shell prints around a command
/// (a bash DEBUG trap) gets between the mark and the environment. These words
/// mean the same in zsh, bash, ksh, dash and fish.
const PRINT: &str = "/bin/sh -c 'printf %s __PLAYDOWN_ENV__; exec /usr/bin/env -0'";
/// About the shell that was asked, not about the user's setup.
const SKIP: [&str; 4] = ["PWD", "OLDPWD", "SHLVL", "_"];
/// Taken from a login shell that is not interactive, or not at all.
/// ANTHROPIC_API_KEY: without a terminal, Claude Code uses it instead of the
/// user's plan, even when they turned the key down in a terminal.
/// CLAUDE_CONFIG_DIR: Playdown reads titles and past sessions from the folder
/// in its own environment, and would look in the wrong one.
const LOGIN_ONLY: [&str; 2] = ["ANTHROPIC_API_KEY", "CLAUDE_CONFIG_DIR"];

struct State {
    /// The last answer. It stays when the shell gives none later on.
    vars: Option<Vars>,
    /// When the shell was last asked, and whether it answered.
    asked: Option<(Instant, bool)>,
}

impl State {
    /// Nothing to ask now? An answer without `tool` does not count, so
    /// installing it needs no wait.
    fn fresh(&self, tool: &str) -> bool {
        let found = || self.vars.as_ref().is_some_and(|v| find(v, tool).is_some());
        self.asked
            .is_some_and(|(t, answered)| t.elapsed() < FRESH && (!answered || found()))
    }
}

static STATE: Mutex<State> = Mutex::new(State { vars: None, asked: None });
/// One shell at a time: a second caller waits for the first one's answer.
static ASKING: Mutex<()> = Mutex::new(());
static JOB: Job = Job::new();

/// What `load` found, if anything. Never waits.
pub fn vars() -> Option<Vars> {
    STATE.lock().unwrap().vars.clone()
}

/// Ask the shell, unless there is a fresh answer. Blocks for as long as the
/// user's shell takes to start.
pub fn load(tool: &str) {
    let _one = ASKING.lock().unwrap();
    {
        let st = STATE.lock().unwrap();
        if st.fresh(tool) {
            return;
        }
    }
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
    let got = ask(&JOB, || Command::new(&shell), is_posix(&shell), TIMEOUT);
    let mut st = STATE.lock().unwrap();
    st.asked = Some((Instant::now(), got.is_some()));
    if let Some(v) = got {
        st.vars = Some(Arc::new(v));
    }
}

/// On quit: an interactive shell ignores a polite request to end.
pub fn shutdown() {
    JOB.kill();
}

/// A program on the PATH in `vars`, or in one of the usual install places (a
/// shell alias may be all that points there).
pub fn find(vars: &[(OsString, OsString)], name: &str) -> Option<PathBuf> {
    on_path(vars, name).or_else(|| find_tool(name))
}

fn on_path(vars: &[(OsString, OsString)], name: &str) -> Option<PathBuf> {
    let (_, path) = vars.iter().find(|(k, _)| k == "PATH")?;
    std::env::split_paths(path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| is_runnable(p))
}

/// A shell that understands `sh` scripts (fish and nu do not).
pub fn is_posix(shell: &OsStr) -> bool {
    let name = std::path::Path::new(shell).file_name().and_then(|n| n.to_str());
    matches!(name, Some("zsh" | "bash" | "sh" | "dash" | "ksh"))
}

fn ask(
    job: &Job,
    shell: impl Fn() -> Command,
    posix: bool,
    timeout: Duration,
) -> Option<Vec<(OsString, OsString)>> {
    let run = |flags: &[&str]| {
        let mut cmd = shell();
        cmd.args(flags).arg("-c").arg(PRINT);
        parse(&job.run_shell(&mut cmd, timeout).ok()?.stdout)
    };
    let login_only = |k: &OsString| LOGIN_ONLY.iter().any(|n| k == n);
    let mut vars = run(&["-l", "-i"])?;
    if vars.iter().any(|(k, _)| login_only(k)) {
        vars.retain(|(k, _)| !login_only(k));
        if posix {
            let login = run(&["-l"]).unwrap_or_default();
            vars.extend(login.into_iter().filter(|(k, _)| login_only(k)));
        }
    }
    Some(vars)
}

/// `NAME=value` entries, each ended by a NUL. Anything before the mark, or
/// after the last NUL (a logout file's words), is not part of the answer.
/// The last mark counts: a shell that shows its commands shows it too.
fn parse(out: &[u8]) -> Option<Vec<(OsString, OsString)>> {
    use std::os::unix::ffi::OsStringExt;
    let mark = MARK.as_bytes();
    let start = out.windows(mark.len()).rposition(|w| w == mark)? + mark.len();
    let body = &out[start..];
    let end = body.iter().rposition(|b| *b == 0)?;
    let vars: Vec<_> = body[..end]
        .split(|b| *b == 0)
        .filter_map(|e| {
            let eq = e.iter().position(|b| *b == b'=').filter(|i| *i > 0)?;
            let (name, value) = (e[..eq].to_vec(), e[eq + 1..].to_vec());
            Some((OsString::from_vec(name), OsString::from_vec(value)))
        })
        .filter(|(k, _)| !SKIP.iter().any(|s| k == s))
        .collect();
    vars.iter().any(|(k, _)| k == "PATH").then_some(vars)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn get<'a>(v: &'a [(OsString, OsString)], k: &str) -> Option<&'a str> {
        v.iter().find(|(n, _)| n == k).and_then(|(_, v)| v.to_str())
    }

    #[test]
    fn reads_only_what_follows_the_mark() {
        let out = b"Welcome! A=no\n__PLAYDOWN_ENV__PATH=/a:/b\0TWO=x\ny=z\0PWD=/tmp\0_=/usr/bin/env\0bye A=no";
        let v = parse(out).unwrap();
        assert_eq!(get(&v, "PATH"), Some("/a:/b"));
        assert_eq!(get(&v, "TWO"), Some("x\ny=z"), "a value may hold lines and =");
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(parse(b"nothing here").is_none());
        assert!(parse(b"__PLAYDOWN_ENV__").is_none());
        assert!(parse(b"__PLAYDOWN_ENV__HOME=/x\0").is_none(), "no PATH: not usable");
    }

    #[test]
    fn asks_again_after_a_while_or_when_the_tool_is_missing() {
        let state = |secs: u64, answered: bool| {
            let vars = answered.then(|| Arc::new(vec![("PATH".into(), "/usr/bin:/bin".into())]));
            // None right after a computer started: no such moment exists.
            Instant::now()
                .checked_sub(Duration::from_secs(secs))
                .map(|t| State { vars, asked: Some((t, answered)) })
        };
        assert!(!State { vars: None, asked: None }.fresh("ls"));
        assert!(state(0, true).unwrap().fresh("ls"));
        assert!(!state(0, true).unwrap().fresh("pd-no-such-tool"));
        assert!(state(0, false).unwrap().fresh("ls"), "a shell that hangs is not asked every time");
        for answered in [true, false] {
            assert!(!state(61, answered).is_some_and(|s| s.fresh("ls")));
        }
    }

    /// A home folder whose interactive shell file is `rc`.
    fn home(tag: &str, rc: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pd-env-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("bin")).unwrap();
        std::fs::write(d.join(".zshrc"), rc).unwrap();
        let tool = d.join("bin/pd-tool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        d
    }

    fn ask_in(shell: &str, home: &std::path::Path, secs: u64) -> Option<Vec<(OsString, OsString)>> {
        let shell = find_tool(shell)?;
        let cmd = || {
            let mut c = Command::new(&shell);
            c.env("ZDOTDIR", home).env("HOME", home).env("PATH", "/usr/bin:/bin");
            for k in LOGIN_ONLY {
                c.env_remove(k);
            }
            c
        };
        ask(&Job::new(), cmd, is_posix(shell.as_os_str()), Duration::from_secs(secs))
    }

    #[test]
    fn sees_what_only_an_interactive_shell_sets() {
        if find_tool("zsh").is_none() {
            return; // not on every Linux machine
        }
        // Prints without a newline and reads its input, like real ones do.
        let d = home("rc", "printf 'hello '\nread -k 1 x\nexport PATH=\"$HOME/bin:$PATH\"\nexport PD_TOKEN='a b'\n");
        let v = ask_in("zsh", &d, 10).expect("an answer");
        assert_eq!(get(&v, "PD_TOKEN"), Some("a b"));
        assert_eq!(find(&v, "pd-tool"), Some(d.join("bin/pd-tool")));
        assert!(find(&v, "pd-no-such-tool").is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_key_or_folder_set_for_terminals_only_is_left_out() {
        if find_tool("zsh").is_none() {
            return;
        }
        let d = home("key", "export ANTHROPIC_API_KEY=rc\nexport CLAUDE_CONFIG_DIR=/rc\nexport PD_TOKEN=x\n");
        let v = ask_in("zsh", &d, 10).expect("an answer");
        assert_eq!(get(&v, "PD_TOKEN"), Some("x"));
        assert_eq!(get(&v, "ANTHROPIC_API_KEY"), None);
        assert_eq!(get(&v, "CLAUDE_CONFIG_DIR"), None);
        // In a login file it always reached claude, and still does.
        std::fs::write(d.join(".zprofile"), "export ANTHROPIC_API_KEY=login\n").unwrap();
        let v = ask_in("zsh", &d, 10).expect("an answer");
        assert_eq!(get(&v, "ANTHROPIC_API_KEY"), Some("login"));
        assert_eq!(get(&v, "CLAUDE_CONFIG_DIR"), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_bash_that_shows_its_commands_does_not_garble_the_answer() {
        if find_tool("bash").is_none() {
            return;
        }
        let d = home("trap", "");
        std::fs::write(d.join(".bash_profile"), "export PD_TOKEN=x\ntrap 'printf \"[%s]\" \"$BASH_COMMAND\"' DEBUG\n").unwrap();
        let v = ask_in("bash", &d, 10).expect("an answer");
        assert_eq!(get(&v, "PD_TOKEN"), Some("x"));
        let odd: Vec<_> = v.iter().filter(|(k, _)| k.to_string_lossy().contains(['[', '\'', ' '])).collect();
        assert!(odd.is_empty(), "{odd:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// On a real computer, as if opened from the Dock:
    /// env -i HOME="$HOME" SHELL="$SHELL" PATH=/usr/bin:/bin <test binary> --ignored --nocapture this_computer
    #[test]
    #[ignore]
    fn this_computer() {
        let start = std::time::Instant::now();
        load("claude");
        let v = vars().expect("the shell gave no answer");
        println!("{} variables in {:?}, claude at {:?}", v.len(), start.elapsed(), find(&v, "claude"));
        let again = std::time::Instant::now();
        load("claude");
        println!("asked again: {:?}", again.elapsed());
    }

    #[test]
    fn a_shell_that_hangs_is_killed_with_what_it_started() {
        if find_tool("zsh").is_none() {
            return;
        }
        let d = home("hang", "/bin/sleep 31.7 &\necho $! > $HOME/pid\nwait\n");
        assert!(ask_in("zsh", &d, 2).is_none());
        let pid: i32 = std::fs::read_to_string(d.join("pid")).unwrap().trim().parse().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        // SAFETY: signal 0 only checks whether the process exists.
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "its child still runs");
        let _ = std::fs::remove_dir_all(&d);
    }
}
