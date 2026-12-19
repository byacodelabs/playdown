//! Plan limits for many agents (Claude Code, Codex, Cursor, GitHub Copilot,
//! Z.AI and more) through quota-axi (MIT, github.com/kunchenguid/quota-axi):
//! an outside tool Playdown installs only when asked, into its own folder,
//! and runs as a short child process while Meters is shown.
//!
//! Why an outside tool: every provider keeps its quota behind its own
//! endpoint and its own login store, and both change; quota-axi follows them
//! all, so Playdown does not have to.
//!
//! What it does for the user, and how that is kept narrow:
//! - it reads the agents' own local login stores and asks each provider's
//!   own usage endpoint with them. Playdown never sees a token: it gets the
//!   normalized report (percentages, reset times, plan, account email) and
//!   keeps it in memory only;
//! - the macOS Keychain (Claude Code keeps its token there) is read only
//!   after the user presses "Allow Keychain access" once;
//! - it never refreshes a login (`--no-credential-refresh`) and never updates
//!   itself: the version is pinned here, installed with `--ignore-scripts`;
//! - only the providers the user connected are read, at most every few
//!   minutes, with a 60 s reuse window against vendor rate limits;
//! - its cache and Keychain grants live under ~/.playdown, apart from any
//!   quota-axi the user runs on their own, and Uninstall removes them;
//! - every run is a stoppable job in its own process group: a timeout or
//!   Playdown quitting also ends anything it started.
//!
//! Several accounts: Claude Code and Codex keep each extra login in its own
//! folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`). The user adds those folders
//! in Settings; quota-axi gets them through its own opt-in variables and
//! reports one lane per folder, which `--full` names by path.

use crate::proc::{failure_text, find_tool, home, last_lines, Job};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

/// The quota-axi release Playdown installs, tested against this code.
pub const VERSION: &str = "0.1.74";
/// quota-axi's own engines field.
const MIN_NODE: (u32, u32, u32) = (22, 19, 0);

/// Everything quota-axi 0.1.74 reads, with the names people know them by.
pub const PROVIDERS: &[(&str, &str)] = &[
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("cursor", "Cursor"),
    ("copilot", "GitHub Copilot"),
    ("grok", "Grok"),
    ("kimi", "Kimi"),
    ("zai", "Z.AI"),
    ("agy", "Antigravity"),
    ("alibaba", "Alibaba"),
    ("opencode-go", "OpenCode Go"),
    ("commandcode", "Command Code"),
    ("minimax", "MiniMax"),
    ("mimo", "MiMo"),
    ("deepseek", "DeepSeek"),
    ("openrouter", "OpenRouter"),
    ("elevenlabs", "ElevenLabs"),
    ("devin", "Devin"),
    ("muse", "Muse"),
    ("higgsfield", "Higgsfield"),
];
/// Providers whose token sits in a secure store quota-axi reads only after
/// an explicit grant.
const KEYCHAIN: &[&str] = &["claude", "cursor", "copilot", "muse"];

static INSTALL: Job = Job::new();
static NODE_INSTALL: Job = Job::new();
static READ: Job = Job::new();
static AUTH: Job = Job::new();
static GRANT: Job = Job::new();

const INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const NODE_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// quota-axi gives each provider call 15 s; several run in parallel.
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const AUTH_TIMEOUT: Duration = Duration::from_secs(20);
/// Long enough for a person to read and answer the Keychain dialog.
const GRANT_TIMEOUT: Duration = Duration::from_secs(120);

fn name_of(id: &str) -> Option<&'static str> {
    PROVIDERS.iter().find(|(i, _)| *i == id).map(|(_, n)| *n)
}

// ---- where things live ------------------------------------------------------

fn tools_dir() -> Result<PathBuf, String> {
    Ok(home()
        .ok_or("no home folder")?
        .join(".playdown")
        .join("tools"))
}

fn tool_dir() -> Result<PathBuf, String> {
    Ok(tools_dir()?.join("quota-axi"))
}

/// quota-axi's cache and Keychain-grant markers, kept apart from the
/// ~/.cache/quota-axi of a quota-axi the user may run on their own.
fn cache_dir() -> Result<PathBuf, String> {
    Ok(tools_dir()?.join("quota-axi-cache"))
}

fn entry(dir: &Path) -> PathBuf {
    dir.join("node_modules/quota-axi/dist/bin/quota-axi.js")
}

/// The installed quota-axi's version, if it is there and complete.
fn installed_in(dir: &Path) -> Option<String> {
    if !entry(dir).is_file() {
        return None;
    }
    let raw = std::fs::read(dir.join("node_modules/quota-axi/package.json")).ok()?;
    let v: Value = serde_json::from_slice(&raw).ok()?;
    v.get("version")?.as_str().map(str::to_string)
}

// ---- Node.js ----------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct Node {
    path: PathBuf,
    version: (u32, u32, u32),
}

/// "v22.19.0\n" -> (22, 19, 0).
fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.trim().trim_start_matches('v').split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next()?.parse().ok()?;
    let patch = it
        .next()?
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    Some((major, minor, patch))
}

fn version_text(v: (u32, u32, u32)) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

/// Every Node.js this computer might have: PATH and Homebrew, then the
/// version managers that keep one folder per version (a GUI app does not get
/// the shell's PATH, so they are looked for by hand).
fn node_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(p) = find_tool("node") {
        out.push(p);
    }
    out.push("/opt/homebrew/bin/node".into());
    out.push("/usr/local/bin/node".into());
    if let Some(h) = home {
        out.push(h.join(".volta/bin/node"));
        for (root, tail) in [
            (".nvm/versions/node", "bin/node"),
            (".local/share/fnm/node-versions", "installation/bin/node"),
            (".asdf/installs/nodejs", "bin/node"),
            (".local/share/mise/installs/node", "bin/node"),
        ] {
            if let Ok(dirs) = std::fs::read_dir(h.join(root)) {
                out.extend(dirs.flatten().map(|d| d.path().join(tail)));
            }
        }
    }
    let mut seen = Vec::new();
    out.retain(|p| {
        let ok = p.is_file() && !seen.contains(p);
        if ok {
            seen.push(p.clone());
        }
        ok
    });
    out
}

/// The newest Node.js found, whatever its version (the caller checks it
/// against MIN_NODE, so Settings can say which one is too old).
static NODE: Mutex<Option<Node>> = Mutex::new(None);

fn best_node() -> Option<Node> {
    let mut cached = NODE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = cached.as_ref() {
        if n.path.is_file() && n.version >= MIN_NODE {
            return Some(n.clone());
        }
    }
    let found = node_candidates(home().as_deref())
        .into_iter()
        .filter_map(|path| {
            let out =
                crate::proc::run(Command::new(&path).arg("--version"), Duration::from_secs(5))
                    .ok()?;
            let version = parse_version(&String::from_utf8_lossy(&out.stdout))?;
            Some(Node { path, version })
        })
        .max_by_key(|n| n.version);
    cached.clone_from(&found);
    found
}

fn usable_node() -> Result<Node, String> {
    match best_node() {
        Some(n) if n.version >= MIN_NODE => Ok(n),
        Some(n) => Err(format!(
            "quota-axi needs Node.js 22.19 or newer; the newest found is {}.",
            version_text(n.version)
        )),
        None => Err("quota-axi needs Node.js 22.19 or newer, and none was found.".into()),
    }
}

/// npm's own script next to that Node.js, run with that Node.js: no
/// `#!/usr/bin/env node` lookup that could pick an older one.
fn npm_cli(node: &Path) -> Option<PathBuf> {
    let mut dirs = vec![node.parent()?.to_path_buf()];
    if let Some(real) = std::fs::canonicalize(node)
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        dirs.push(real);
    }
    dirs.into_iter()
        .flat_map(|d| {
            [
                d.join("../lib/node_modules/npm/bin/npm-cli.js"),
                d.join("node_modules/npm/bin/npm-cli.js"),
            ]
        })
        .find(|p| p.is_file())
}

/// PATH for quota-axi: its Node.js first, then where agent CLIs live (it
/// asks some of them, Codex for one, for their limits).
fn child_path(node: &Node) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = node
        .path
        .parent()
        .map(Path::to_path_buf)
        .into_iter()
        .collect();
    dirs.extend(
        ["/opt/homebrew/bin", "/usr/local/bin"]
            .iter()
            .map(PathBuf::from),
    );
    if let Some(h) = home() {
        dirs.push(h.join(".local/bin"));
    }
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

fn quota_cmd(node: &Node, dir: &Path, args: &[&str]) -> Result<Command, String> {
    let mut c = Command::new(&node.path);
    // Playdown started from a shell may carry the user's own selectors;
    // without them "the default account" is always ~/.claude and ~/.codex,
    // as Settings shows it, and only the folders set here are added.
    for var in [
        "CLAUDE_CONFIG_DIR",
        "CLAUDE_SECURESTORAGE_CONFIG_DIR",
        "CODEX_HOME",
        "QUOTA_AXI_CLAUDE_PROFILES",
        "QUOTA_AXI_CODEX_HOMES",
        "QUOTA_AXI_CLAUDE_SWAP",
    ] {
        c.env_remove(var);
    }
    c.arg(entry(dir))
        .args(args)
        .env("PATH", child_path(node))
        .env("XDG_CACHE_HOME", cache_dir()?)
        .env("NO_COLOR", "1")
        .current_dir(dir);
    Ok(c)
}

fn ready() -> Result<(Node, PathBuf), String> {
    let dir = tool_dir()?;
    if installed_in(&dir).is_none() {
        return Err(
            "quota-axi is not installed: install it in Settings ▸ Terminal & agents.".into(),
        );
    }
    Ok((usable_node()?, dir))
}

// ---- status, install, remove ------------------------------------------------

#[derive(Serialize)]
pub struct ProviderName {
    id: &'static str,
    name: &'static str,
}

#[derive(Serialize)]
pub struct QuotaStatus {
    /// The version Install puts in place.
    version: &'static str,
    /// What is installed now, if anything.
    installed: Option<String>,
    /// The newest Node.js found, and whether it is new enough.
    node: Option<String>,
    node_ok: bool,
    brew: bool,
    installing: bool,
    node_installing: bool,
    providers: Vec<ProviderName>,
}

#[tauri::command]
pub async fn quota_status() -> QuotaStatus {
    tauri::async_runtime::spawn_blocking(|| {
        let node = best_node();
        QuotaStatus {
            version: VERSION,
            installed: tool_dir().ok().and_then(|d| installed_in(&d)),
            node_ok: node.as_ref().is_some_and(|n| n.version >= MIN_NODE),
            node: node.map(|n| version_text(n.version)),
            brew: find_tool("brew").is_some(),
            installing: INSTALL.is_running(),
            node_installing: NODE_INSTALL.is_running(),
            providers: PROVIDERS
                .iter()
                .map(|(id, name)| ProviderName { id, name })
                .collect(),
        }
    })
    .await
    .unwrap_or_else(|_| QuotaStatus {
        version: VERSION,
        installed: None,
        node: None,
        node_ok: false,
        brew: false,
        installing: false,
        node_installing: false,
        providers: Vec::new(),
    })
}

/// Settings ▸ Install: the pinned quota-axi, with npm, into a fresh folder
/// that replaces ~/.playdown/tools/quota-axi only once it is complete.
/// `--ignore-scripts`: nothing from the package runs at install time.
#[tauri::command]
pub async fn quota_install() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let node = usable_node()?;
        let npm = npm_cli(&node.path).ok_or("npm was not found next to Node.js.")?;
        let dir = tool_dir()?;
        let part = dir.with_extension("part");
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
        let out = INSTALL.run(
            Command::new(&node.path)
                .arg(npm)
                .args(["install", "--prefix"])
                .arg(&part)
                .arg(format!("quota-axi@{VERSION}"))
                .args([
                    "--ignore-scripts",
                    "--omit=dev",
                    "--no-audit",
                    "--no-fund",
                    "--no-update-notifier",
                    "--loglevel=error",
                ])
                .env("PATH", child_path(&node))
                .current_dir(&part),
            INSTALL_TIMEOUT,
        );
        let fail = |e: String| {
            let _ = std::fs::remove_dir_all(&part);
            Err(e)
        };
        match out {
            Err(e) => return fail(e),
            Ok(o) if !o.status.success() => return fail(last_lines(&failure_text(&o), 4)),
            Ok(_) => {}
        }
        if installed_in(&part).as_deref() != Some(VERSION) {
            return fail("npm finished but quota-axi is not complete.".into());
        }
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&part, &dir).map_err(|e| e.to_string())?;
        Ok(VERSION.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Settings ▸ Install Node.js, when none new enough is found: Homebrew's.
#[tauri::command]
pub async fn quota_install_node() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let brew = find_tool("brew")
            .ok_or("Homebrew is needed to install Node.js: get it from brew.sh, or install Node.js 22.19+ from nodejs.org.")?;
        let out = NODE_INSTALL.run(
            Command::new(brew)
                .args(["install", "node"])
                .env("HOMEBREW_NO_ENV_HINTS", "1"),
            NODE_TIMEOUT,
        )?;
        if !out.status.success() {
            return Err(last_lines(&failure_text(&out), 4));
        }
        *NODE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        usable_node().map(|n| version_text(n.version))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn quota_setup_stop(job: String) {
    match job.as_str() {
        "node" => NODE_INSTALL.stop(),
        _ => INSTALL.stop(),
    }
}

/// Settings ▸ Uninstall: quota-axi, its cache and its Keychain grants.
#[tauri::command]
pub async fn quota_uninstall() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        for job in [&READ, &AUTH, &GRANT, &INSTALL] {
            job.stop();
        }
        for dir in [tool_dir()?, cache_dir()?] {
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// App exit: nothing of quota-axi outlives Playdown.
pub fn shutdown() {
    for job in [&INSTALL, &NODE_INSTALL, &READ, &AUTH, &GRANT] {
        job.stop();
    }
}

// ---- extra accounts: one folder per login ------------------------------------

/// The agents that keep each login in a folder of its own: the variable
/// that selects it, quota-axi's list variable for extra ones, and the
/// default folder's name in the home folder.
fn folder_vars(id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match id {
        "claude" => Some(("CLAUDE_CONFIG_DIR", "QUOTA_AXI_CLAUDE_PROFILES", ".claude")),
        "codex" => Some(("CODEX_HOME", "QUOTA_AXI_CODEX_HOMES", ".codex")),
        _ => None,
    }
}

/// Extra account folders, each a raw absolute path: Claude Code names the
/// Keychain item after the exact text of `CLAUDE_CONFIG_DIR`, so the same
/// text goes to the login command and to quota-axi.
#[derive(Deserialize, Default, Clone, Debug)]
pub struct Folders {
    #[serde(default)]
    claude: Vec<String>,
    #[serde(default)]
    codex: Vec<String>,
}

/// A handful is plenty, and keeps the command line short.
const MAX_FOLDERS: usize = 8;

impl Folders {
    fn of(&self, id: &str) -> &[String] {
        match id {
            "claude" => &self.claude,
            "codex" => &self.codex,
            _ => &[],
        }
    }

    /// Only well-formed, non-default folders, each once, so nothing else
    /// reaches a child's environment.
    fn checked(self, home: &Path) -> Folders {
        let keep = |id: &str, list: Vec<String>| {
            let mut out: Vec<String> = Vec::new();
            for f in list {
                if out.len() < MAX_FOLDERS && valid_folder(id, &f, home) && !out.contains(&f) {
                    out.push(f);
                }
            }
            out
        };
        Folders {
            claude: keep("claude", self.claude),
            codex: keep("codex", self.codex),
        }
    }
}

fn is_default_folder(id: &str, path: &Path, home: &Path) -> bool {
    folder_vars(id).is_some_and(|(_, _, d)| path == home.join(d))
}

/// Absolute, plain parts only, and none of the characters that would split
/// quota-axi's list (`:`) or break the quoted login command (`'`).
fn valid_folder(id: &str, path: &str, home: &Path) -> bool {
    let p = Path::new(path);
    folder_vars(id).is_some()
        && path.starts_with('/')
        && path.len() <= 512
        && !path.ends_with('/')
        && !path.contains("//")
        && !path
            .chars()
            .any(|c| c.is_control() || c == ':' || c == '\'')
        && p.components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
        && !is_default_folder(id, p, home)
}

/// "work" -> ~/.claude-work (or ~/.codex-work); "~/x" and "/x" are taken
/// as paths.
fn resolve_folder(id: &str, input: &str, home: &Path) -> Result<String, String> {
    let (_, _, default) = folder_vars(id).ok_or("This agent has one account per computer.")?;
    let input = input.trim();
    let raw = if let Some(rest) = input.strip_prefix("~/") {
        home.join(rest)
    } else if input.starts_with('/') {
        PathBuf::from(input)
    } else if !input.is_empty()
        && input.len() <= 40
        && !input.starts_with('.')
        && input
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        home.join(format!("{default}-{input}"))
    } else {
        return Err("Use a short name (letters, digits, - or _) or a folder path.".into());
    };
    // Rebuilt from its parts: no "//", "./" or trailing "/" in the stored text.
    let mut clean = PathBuf::new();
    for c in raw.components() {
        match c {
            Component::RootDir | Component::Normal(_) => clean.push(c),
            Component::CurDir => {}
            _ => return Err("Use a folder path without \"..\".".into()),
        }
    }
    if is_default_folder(id, &clean, home) {
        return Err(format!(
            "~/{default} is the default account: it is already there."
        ));
    }
    let text = clean.to_str().ok_or("Use a folder path in plain text.")?;
    if !valid_folder(id, text, home) {
        return Err("Use a folder path without \":\" or quotes.".into());
    }
    Ok(text.to_string())
}

/// Resolve, then make sure the folder exists (private to the user): Codex
/// refuses a `CODEX_HOME` that is not there.
fn add_folder(id: &str, input: &str, home: &Path) -> Result<String, String> {
    let path = resolve_folder(id, input, home)?;
    match std::fs::metadata(&path) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(format!("{path} is a file, not a folder.")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut b = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                b.mode(0o700);
            }
            b.create(&path)
                .map_err(|e| format!("Could not create {path}: {e}"))?;
        }
        Err(e) => return Err(format!("Could not open {path}: {e}")),
    }
    Ok(path)
}

/// Settings ▸ Add account.
#[tauri::command]
pub fn agent_folder_add(provider: String, input: String) -> Result<String, String> {
    add_folder(&provider, &input, &home().ok_or("No home folder.")?)
}

#[derive(Serialize, Default, Debug, PartialEq)]
pub struct FoundFolders {
    claude: Vec<String>,
    codex: Vec<String>,
}

/// Folders next to the default ones that an agent already uses for a login
/// (`~/.claude-work` holding `.claude.json`, `~/.codex-work` holding
/// `auth.json`), offered as one-click adds. Names and presence only: no file
/// is opened.
fn found_in(home: &Path) -> FoundFolders {
    let mut out = FoundFolders::default();
    let Ok(entries) = std::fs::read_dir(home) else {
        return out;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        let path = home.join(name);
        let (list, marker) = if name.starts_with(".claude-") || name.starts_with(".claude_") {
            (&mut out.claude, ".claude.json")
        } else if name.starts_with(".codex-") || name.starts_with(".codex_") {
            (&mut out.codex, "auth.json")
        } else {
            continue;
        };
        if path.is_dir() && path.join(marker).exists() {
            if let Some(p) = path.to_str() {
                list.push(p.to_string());
            }
        }
    }
    out.claude.sort();
    out.codex.sort();
    out
}

#[tauri::command]
pub fn agent_folders_found() -> FoundFolders {
    home().map(|h| found_in(&h)).unwrap_or_default()
}

// ---- which providers are set up here (local only) ---------------------------

#[derive(Serialize, Debug, PartialEq)]
pub struct AuthRow {
    id: String,
    name: String,
    /// "found": a login is there; "expired": it has run out (the agent
    /// renews it when next used); "keychain": in a secure store quota-axi
    /// may read only after a grant; "none": not set up on this computer.
    state: &'static str,
    /// An extra account's folder; None for the default account.
    folder: Option<String>,
}

fn auth_state(sources: &[Value]) -> &'static str {
    fn status(s: &Value) -> &str {
        s.get("status").and_then(Value::as_str).unwrap_or("")
    }
    let present = |s: &Value| s.get("credentialPresent").and_then(Value::as_bool) == Some(true);
    if sources.iter().any(|s| status(s) == "available") {
        "found"
    } else if sources.iter().any(|s| {
        present(s) && s.get("error").and_then(Value::as_str) == Some("keychain_prompt_required")
    }) {
        "keychain"
    } else if sources.iter().any(|s| status(s) == "expired") {
        "expired"
    } else if sources.iter().any(present) {
        "found"
    } else {
        "none"
    }
}

/// `quota-axi auth --json`: which login sources exist, never their values,
/// and nothing is sent anywhere. One row per provider, best state first.
fn parse_auth(raw: &[u8]) -> Option<Vec<AuthRow>> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    let rank = |s: &str| {
        ["found", "keychain", "expired", "none"]
            .iter()
            .position(|x| *x == s)
    };
    let mut out: Vec<AuthRow> = Vec::new();
    for p in v.get("auth")?.as_array()? {
        let Some(id) = p.get("provider").and_then(Value::as_str) else {
            continue;
        };
        let Some(name) = name_of(id) else { continue };
        let sources = p
            .get("sources")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let state = auth_state(&sources);
        match out.iter_mut().find(|r| r.id == id) {
            Some(r) if rank(state) < rank(r.state) => r.state = state,
            Some(_) => {}
            None => out.push(AuthRow {
                id: id.to_string(),
                name: name.to_string(),
                state,
                folder: None,
            }),
        }
    }
    Some(out)
}

/// Every provider's default login, then each extra account folder's (one
/// short run per folder, with the agent's own variable pointing at it).
#[tauri::command]
pub async fn quota_auth(folders: Option<Folders>) -> Result<Vec<AuthRow>, String> {
    let home = home().ok_or("No home folder.")?;
    let folders = folders.unwrap_or_default().checked(&home);
    tauri::async_runtime::spawn_blocking(move || {
        let (node, dir) = ready()?;
        let run = |args: &[&str], var: Option<(&str, &str)>| {
            let mut cmd = quota_cmd(&node, &dir, args)?;
            if let Some((k, v)) = var {
                cmd.env(k, v);
            }
            let out = AUTH.run(&mut cmd, AUTH_TIMEOUT)?;
            parse_auth(&out.stdout).ok_or_else(|| last_lines(&failure_text(&out), 3))
        };
        let mut rows = run(&["auth", "--json"], None)?;
        for id in ["claude", "codex"] {
            let Some((var, _, _)) = folder_vars(id) else {
                continue;
            };
            for f in folders.of(id) {
                for mut r in run(&["auth", "--json", "--provider", id], Some((var, f)))? {
                    if r.id == id {
                        r.folder = Some(f.clone());
                        rows.push(r);
                    }
                }
            }
        }
        Ok(rows)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---- the quota report -------------------------------------------------------

#[derive(Serialize, Debug, PartialEq)]
pub struct QuotaWin {
    id: String,
    label: String,
    /// "session" | "weekly" | "monthly" | "model" | "credits" | "unknown".
    kind: String,
    /// Share left and used, 0..1 (a window that is a share of another one
    /// has no "left" of its own).
    left: Option<f64>,
    used: Option<f64>,
    resets_at: Option<i64>,
    /// Share of the window's time still to run, 0..1.
    time_left: Option<f64>,
    /// "ahead" = used faster than the time passing (may run out), "behind"
    /// or "on_pace" = lasts, "unknown".
    pace: Option<String>,
    /// "$4.20 of $20.00" for money-capped windows.
    spend: Option<String>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct QuotaRow {
    /// Provider id plus, for a provider with several accounts, the account.
    key: String,
    id: String,
    name: String,
    plan: Option<String>,
    /// The signed-in email or organization, when the provider says.
    account: Option<String>,
    /// "fresh" | "stale" | "unavailable" | "auth_required" | "rate_limited" | "error".
    status: String,
    /// Why, in quota-axi's words ("keychain_access_required", …).
    reason: Option<String>,
    /// "usable" | "expired_refreshable" | "unusable".
    auth: Option<String>,
    error: Option<String>,
    refreshed_at: Option<i64>,
    windows: Vec<QuotaWin>,
    /// "$12.40 left" for prepaid balances.
    credits: Option<String>,
    /// The extra account folder this lane reads; None for the default one.
    folder: Option<String>,
    /// No login there at all (quota-axi's `notSetUp`).
    not_set_up: bool,
}

/// "2026-12-18T09:15:00.123Z" or "…+07:00" -> epoch seconds.
fn iso_secs(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    // Days from the civil date (Howard Hinnant's algorithm).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let mut rest = &s[19..];
    if let Some(frac) = rest.strip_prefix('.') {
        rest = frac.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let hh: i64 = rest.get(1..3)?.parse().ok()?;
            let mm: i64 = rest.get(4..6).or(rest.get(3..5))?.parse().ok()?;
            sign * (hh * 3600 + mm * 60)
        }
    };
    Some(days * 86_400 + h * 3600 + mi * 60 + sec - offset)
}

fn money(v: f64, unit: &str) -> String {
    match unit {
        "usd" => format!("${v:.2}"),
        "cny" => format!("¥{v:.2}"),
        _ => format!("{v:.0} credits"),
    }
}

fn parse_window(w: &Value) -> Option<QuotaWin> {
    let s = |k: &str| w.get(k).and_then(Value::as_str).map(str::to_string);
    let f = |k: &str| w.get(k).and_then(Value::as_f64);
    let share = |v: Option<f64>| v.map(|p| (p / 100.0).clamp(0.0, 1.0));
    let pace = w.get("pace");
    let spend = match (f("spentUsd"), f("limitUsd")) {
        (Some(a), Some(b)) => Some(format!("{} of {}", money(a, "usd"), money(b, "usd"))),
        (Some(a), None) => Some(format!("{} spent", money(a, "usd"))),
        _ => None,
    };
    Some(QuotaWin {
        id: s("id")?,
        label: s("label").unwrap_or_default(),
        kind: s("kind").unwrap_or_else(|| "unknown".into()),
        left: share(f("percentRemaining")),
        used: share(f("percentUsed")),
        resets_at: w.get("resetsAt").and_then(Value::as_str).and_then(iso_secs),
        time_left: share(
            pace.and_then(|p| p.get("timeRemainingPercent"))
                .and_then(Value::as_f64),
        ),
        pace: pace
            .and_then(|p| p.get("status"))
            .and_then(Value::as_str)
            .map(str::to_string),
        spend,
    })
}

/// The report, cut down to what Meters shows. A provider Playdown does not
/// know (a newer quota-axi) is skipped rather than guessed at.
/// `folders` are the extra account folders the read was given: a lane is
/// matched to one by the path `--full` names (`accountLocator`).
fn parse_report(raw: &[u8], folders: &Folders) -> Option<Vec<QuotaRow>> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    let mut out = Vec::new();
    for p in v.get("providers")?.as_array()? {
        let Some(id) = p.get("provider").and_then(Value::as_str) else {
            continue;
        };
        let Some(name) = name_of(id) else { continue };
        let state = p.get("state");
        let st = |k: &str| {
            state
                .and_then(|s| s.get(k))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let account = p.get("account").and_then(|a| {
            a.get("email")
                .or_else(|| a.get("organization"))
                .and_then(Value::as_str)
                .map(str::to_string)
        });
        let credits = p.get("credits").and_then(|c| {
            if c.get("unlimited").and_then(Value::as_bool) == Some(true) {
                return Some("unlimited".to_string());
            }
            let left = c.get("remaining")?.as_f64()?;
            let unit = c.get("unit").and_then(Value::as_str).unwrap_or("credits");
            Some(format!("{} left", money(left, unit)))
        });
        let key = match p.get("accountKey").and_then(Value::as_str) {
            Some(k) => format!("{id}:{k}"),
            None => id.to_string(),
        };
        let mine = folders.of(id);
        let first_key = p
            .get("accountKeys")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str);
        let folder = match p
            .get("accountLocator")
            .and_then(|l| l.get("path"))
            .and_then(Value::as_str)
        {
            Some(path) => mine.iter().find(|f| *f == path).cloned(),
            // A lone lane names no locator; for Codex a listed home's key
            // still tells it apart from the default "codex-home".
            None if id == "codex"
                && mine.len() == 1
                && first_key.is_some_and(|k| k.starts_with("codex-home:")) =>
            {
                Some(mine[0].clone())
            }
            None => None,
        };
        out.push(QuotaRow {
            key,
            id: id.to_string(),
            name: name.to_string(),
            plan: p.get("plan").and_then(Value::as_str).map(str::to_string),
            account,
            status: st("status").unwrap_or_else(|| "error".into()),
            reason: st("reason"),
            auth: st("authStatus"),
            error: st("error"),
            refreshed_at: st("refreshedAt").as_deref().and_then(iso_secs),
            windows: p
                .get("windows")
                .and_then(Value::as_array)
                .map(|ws| ws.iter().filter_map(parse_window).collect())
                .unwrap_or_default(),
            credits,
            folder,
            not_set_up: p.get("notSetUp").and_then(Value::as_bool) == Some(true),
        });
    }
    Some(out)
}

/// Ids Playdown knows, in its order, so nothing else reaches the command
/// line.
fn known(ids: &[String]) -> Vec<&'static str> {
    PROVIDERS
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| ids.iter().any(|x| x == id))
        .collect()
}

/// One quota-axi report. `--full` adds what Meters needs to tell accounts
/// apart (email, and which folder a lane reads); it stays in memory.
fn read(
    ids: &[&str],
    extra: &[&str],
    folders: &Folders,
    env: &[(&str, &str)],
    job: &Job,
    timeout: Duration,
) -> Result<Vec<QuotaRow>, String> {
    let (node, dir) = ready()?;
    let list = ids.join(",");
    let mut args = vec![
        "--json",
        "--full",
        "--no-credential-refresh",
        "--provider",
        &list,
    ];
    args.extend_from_slice(extra);
    let mut cmd = quota_cmd(&node, &dir, &args)?;
    for id in ids {
        if let Some((_, list_var, _)) = folder_vars(id) {
            if !folders.of(id).is_empty() {
                cmd.env(list_var, folders.of(id).join(":"));
            }
        }
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = job.run(&mut cmd, timeout)?;
    // Exit 1 means every provider failed; the report is still printed.
    parse_report(&out.stdout, folders).ok_or_else(|| last_lines(&failure_text(&out), 3))
}

/// Meters: the connected providers' plan limits. A reading at most 60 s old
/// is reused rather than asking the vendor again.
#[tauri::command]
pub async fn quota_read(
    providers: Vec<String>,
    folders: Option<Folders>,
) -> Result<Vec<QuotaRow>, String> {
    let ids = known(&providers);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let folders = folders
        .unwrap_or_default()
        .checked(&home().ok_or("No home folder.")?);
    tauri::async_runtime::spawn_blocking(move || {
        read(
            &ids,
            &["--max-age", "60"],
            &folders,
            &[],
            &READ,
            READ_TIMEOUT,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Settings ▸ Allow Keychain access: one read that may show macOS's
/// Keychain dialog. quota-axi remembers the grant (under ~/.playdown) and
/// reads the Keychain on later calls without asking again. Each Claude Code
/// account has its own Keychain item, so an extra account's folder is
/// granted on its own, selected as the agent selects it.
#[tauri::command]
pub async fn quota_allow_keychain(
    provider: String,
    folder: Option<String>,
) -> Result<Vec<QuotaRow>, String> {
    let id = KEYCHAIN
        .iter()
        .find(|k| **k == provider)
        .copied()
        .ok_or("this provider keeps no token in the Keychain")?;
    let home = home().ok_or("No home folder.")?;
    let var = match &folder {
        Some(f) if valid_folder(id, f, &home) => folder_vars(id).map(|(v, _, _)| (v, f.clone())),
        Some(_) => return Err("Not an account folder Playdown can use.".into()),
        None => None,
    };
    tauri::async_runtime::spawn_blocking(move || {
        let env: Vec<(&str, &str)> = var.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let mut rows = read(
            &[id],
            &["--allow-keychain-prompt", "--max-age", "0"],
            &Folders::default(),
            &env,
            &GRANT,
            GRANT_TIMEOUT,
        )?;
        for r in &mut rows {
            r.folder.clone_from(&folder);
        }
        Ok(rows)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_node_versions() {
        assert_eq!(parse_version("v22.19.0\n"), Some((22, 19, 0)));
        assert_eq!(parse_version("v26.5.0-nightly"), Some((26, 5, 0)));
        assert_eq!(parse_version("node"), None);
        assert!(parse_version("v22.14.0").unwrap() < MIN_NODE);
        assert!(parse_version("v24.1.0").unwrap() >= MIN_NODE);
    }

    #[test]
    fn reads_iso_times() {
        assert_eq!(iso_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_secs("2026-12-18T09:15:30.250Z"), Some(1_797_585_330));
        assert_eq!(iso_secs("2026-12-18T16:15:30+07:00"), Some(1_797_585_330));
        assert_eq!(iso_secs("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(iso_secs("soon"), None);
    }

    #[test]
    fn only_known_ids_reach_the_command_line() {
        let asked = vec![
            "zai".to_string(),
            "--allow-keychain-prompt".to_string(),
            "claude".to_string(),
        ];
        assert_eq!(known(&asked), ["claude", "zai"]);
    }

    #[test]
    fn auth_states_from_sources() {
        let raw = br#"{"schemaVersion":1,"auth":[
          {"provider":"claude","sources":[{"source":"oauth-file","status":"missing"},{"source":"keychain","status":"skipped","error":"keychain_prompt_required","credentialPresent":true}]},
          {"provider":"codex","sources":[{"source":"auth-json","status":"expired"}]},
          {"provider":"zai","sources":[{"source":"opencode:auth.json","status":"available"}]},
          {"provider":"grok","sources":[{"source":"auth-json","status":"missing"}]},
          {"provider":"someday","sources":[{"source":"x","status":"available"}]}
        ]}"#;
        let rows = parse_auth(raw).unwrap();
        let states: Vec<(&str, &str)> = rows.iter().map(|r| (r.id.as_str(), r.state)).collect();
        assert_eq!(
            states,
            [
                ("claude", "keychain"),
                ("codex", "expired"),
                ("zai", "found"),
                ("grok", "none")
            ]
        );
        assert_eq!(rows[2].name, "Z.AI");
    }

    #[test]
    fn report_keeps_what_meters_shows() {
        let raw = br#"{"generatedAt":"2026-12-18T09:00:00Z","schemaVersion":5,"providers":[
          {"provider":"zai","accountKeys":["default"],"plan":"GLM Coding Pro","account":{"email":"a@b.c"},
           "windows":[{"id":"five_hour","label":"5-hour","kind":"session","percentUsed":40,"percentRemaining":60,
             "resetsAt":"2026-12-18T11:00:00Z","pace":{"status":"ahead","timeRemainingPercent":40}},
             {"id":"tokens","label":"spend","kind":"monthly","spentUsd":4.2,"limitUsd":20}],
           "state":{"status":"fresh","stale":false}},
          {"provider":"claude","accountKeys":["default"],"windows":[],
           "state":{"status":"auth_required","stale":false,"reason":"keychain_access_required","error":"keychain_prompt_required"}},
          {"provider":"openrouter","windows":[],"credits":{"remaining":12.4,"unit":"usd"},"state":{"status":"fresh","stale":false}}
        ]}"#;
        let rows = parse_report(raw, &Folders::default()).unwrap();
        assert_eq!(rows.len(), 3);
        let z = &rows[0];
        assert_eq!(
            (z.name.as_str(), z.plan.as_deref(), z.account.as_deref()),
            ("Z.AI", Some("GLM Coding Pro"), Some("a@b.c"))
        );
        assert_eq!(z.windows[0].left, Some(0.6));
        assert_eq!(z.windows[0].time_left, Some(0.4));
        assert_eq!(z.windows[0].pace.as_deref(), Some("ahead"));
        assert_eq!(z.windows[0].resets_at, iso_secs("2026-12-18T11:00:00Z"));
        assert_eq!(z.windows[1].spend.as_deref(), Some("$4.20 of $20.00"));
        assert_eq!(rows[1].reason.as_deref(), Some("keychain_access_required"));
        assert_eq!(rows[2].credits.as_deref(), Some("$12.40 left"));
    }

    #[test]
    fn several_accounts_get_their_own_key() {
        let raw = br#"{"schemaVersion":6,"providers":[
          {"provider":"codex","accountKey":"work","windows":[],"state":{"status":"fresh"}},
          {"provider":"codex","accountKey":"home","windows":[],"state":{"status":"fresh"}}]}"#;
        let keys: Vec<String> = parse_report(raw, &Folders::default())
            .unwrap()
            .into_iter()
            .map(|r| r.key)
            .collect();
        assert_eq!(keys, ["codex:work", "codex:home"]);
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pd-quota-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn account_folders_from_names_and_paths() {
        let home = Path::new("/Users/me");
        let ok = |id: &str, input: &str| resolve_folder(id, input, home);
        assert_eq!(ok("claude", "work").unwrap(), "/Users/me/.claude-work");
        assert_eq!(ok("codex", " team_2 ").unwrap(), "/Users/me/.codex-team_2");
        assert_eq!(
            ok("claude", "~/accounts/c1/").unwrap(),
            "/Users/me/accounts/c1"
        );
        assert_eq!(
            ok("codex", "/Volumes/x//codex-b").unwrap(),
            "/Volumes/x/codex-b"
        );
        assert_eq!(ok("claude", "/a/./b").unwrap(), "/a/b");
        for bad in [
            "",
            ".hidden",
            "a b",
            "../x",
            "/a/../b",
            "/a:b",
            "/it's",
            "~/.claude",
            "/Users/me/.claude/",
        ] {
            assert!(ok("claude", bad).is_err(), "{bad:?} should be refused");
        }
        assert!(ok("codex", "~/.codex").is_err());
        assert!(ok("cursor", "work").is_err());
        // Only what resolve_folder would produce gets through to a child.
        let f = Folders {
            claude: vec![
                "/Users/me/.claude-work".into(),
                "/Users/me/.claude-work".into(),
                "/Users/me/.claude".into(),
                "relative".into(),
                "/a:b".into(),
                "/x/".into(),
            ],
            codex: vec!["/Users/me/.codex-2".into()],
        }
        .checked(home);
        assert_eq!(f.claude, ["/Users/me/.claude-work"]);
        assert_eq!(f.codex, ["/Users/me/.codex-2"]);
    }

    #[test]
    fn adding_a_folder_creates_it_privately() {
        let home = scratch("add");
        let p = add_folder("codex", "work", &home).unwrap();
        assert_eq!(Path::new(&p), home.join(".codex-work"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        // Adding it again keeps it; a file in the way is refused.
        assert_eq!(add_folder("codex", "work", &home).unwrap(), p);
        std::fs::write(home.join(".claude-file"), "").unwrap();
        assert!(add_folder("claude", "file", &home).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn finds_folders_that_hold_a_login() {
        let home = scratch("found");
        for d in [
            ".claude-work",
            ".claude-old",
            ".codex-team",
            ".codex",
            ".claude",
            ".codexbar",
        ] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join(".claude-work/.claude.json"), "").unwrap();
        std::fs::write(home.join(".codex-team/auth.json"), "").unwrap();
        std::fs::write(home.join(".codex/auth.json"), "").unwrap();
        std::fs::write(home.join(".claude-x"), "").unwrap();
        let f = found_in(&home);
        let rel = |l: &[String]| -> Vec<String> {
            l.iter()
                .map(|p| {
                    Path::new(p)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect()
        };
        assert_eq!(rel(&f.claude), [".claude-work"]);
        assert_eq!(rel(&f.codex), [".codex-team"]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn lanes_map_to_their_account_folders() {
        // The shape quota-axi 0.1.74 prints with --full and two folders.
        let raw = br#"{"schemaVersion":6,"providers":[
          {"provider":"claude","accountKey":"profile:db85","accountKeys":["profile:db85"],
           "accountLocator":{"kind":"config-dir","path":"/Users/me/.claude","keychainService":"Claude Code-credentials"},
           "account":{"email":"me@home.dev"},"notSetUp":false,"windows":[],"state":{"status":"fresh"}},
          {"provider":"claude","accountKey":"profile:254c","accountKeys":["profile:254c"],
           "accountLocator":{"kind":"config-dir","path":"/Users/me/.claude-work","keychainService":"Claude Code-credentials-a2caf432"},
           "notSetUp":true,"windows":[],"state":{"status":"auth_required"}},
          {"provider":"codex","accountKey":"codex-home:144b","accountKeys":["codex-home:144b"],"windows":[],"state":{"status":"fresh"}}
        ]}"#;
        let folders = Folders {
            claude: vec!["/Users/me/.claude-work".into()],
            codex: vec!["/Users/me/.codex-work".into()],
        };
        let rows = parse_report(raw, &folders).unwrap();
        let got: Vec<(&str, Option<&str>, bool)> = rows
            .iter()
            .map(|r| (r.key.as_str(), r.folder.as_deref(), r.not_set_up))
            .collect();
        assert_eq!(
            got,
            [
                ("claude:profile:db85", None, false),
                ("claude:profile:254c", Some("/Users/me/.claude-work"), true),
                // A lone Codex lane with a listed home's key: that home.
                (
                    "codex:codex-home:144b",
                    Some("/Users/me/.codex-work"),
                    false
                ),
            ]
        );
        assert_eq!(rows[0].account.as_deref(), Some("me@home.dev"));
    }

    /// The real thing, end to end: npm install, auth, a quota read, uninstall.
    /// Needs the network; run it with a throwaway HOME so nothing of the
    /// user's is touched:
    /// PD_LIVE_QUOTA=1 HOME=/tmp/x cargo test --lib live_ -- --ignored --nocapture
    #[test]
    #[ignore = "installs quota-axi from npm: see the comment"]
    fn live_install_auth_read_uninstall() {
        use tauri::async_runtime::block_on;
        assert!(
            std::env::var_os("PD_LIVE_QUOTA").is_some(),
            "set PD_LIVE_QUOTA=1 and a throwaway HOME"
        );
        let st = block_on(quota_status());
        eprintln!(
            "node {:?} ok {} installed {:?}",
            st.node, st.node_ok, st.installed
        );
        assert!(st.node_ok);
        assert_eq!(block_on(quota_install()).unwrap(), VERSION);
        assert_eq!(installed_in(&tool_dir().unwrap()).as_deref(), Some(VERSION));
        assert!(!tool_dir().unwrap().with_extension("part").exists());
        let auth = block_on(quota_auth(None)).unwrap();
        assert_eq!(auth.len(), PROVIDERS.len());
        let rows = block_on(quota_read(vec!["zai".into(), "codex".into()], None)).unwrap();
        for r in &rows {
            eprintln!("{} {} {:?} {:?}", r.id, r.status, r.reason, r.error);
        }
        assert_eq!(
            rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["codex", "zai"]
        );
        // Extra accounts: one folder each, reported as their own lanes and
        // matched back to the folder (no login there, so nothing is sent).
        let home = home().unwrap();
        let folders = Folders {
            claude: vec![add_folder("claude", "work", &home).unwrap()],
            codex: vec![add_folder("codex", "team", &home).unwrap()],
        };
        let auth = block_on(quota_auth(Some(folders.clone()))).unwrap();
        let extra: Vec<(&str, &str)> = auth
            .iter()
            .filter(|r| r.folder.is_some())
            .map(|r| (r.id.as_str(), r.state))
            .collect();
        assert_eq!(extra, [("claude", "none"), ("codex", "none")]);
        let rows = block_on(quota_read(
            vec!["claude".into(), "codex".into()],
            Some(folders.clone()),
        ))
        .unwrap();
        for r in &rows {
            eprintln!(
                "{} {:?} {} {} {:?}",
                r.key, r.folder, r.status, r.not_set_up, r.error
            );
        }
        for (id, f) in [("claude", &folders.claude[0]), ("codex", &folders.codex[0])] {
            let lane = rows
                .iter()
                .find(|r| r.id == id && r.folder.as_ref() == Some(f))
                .unwrap_or_else(|| panic!("no {id} lane for {f}"));
            assert!(lane.not_set_up && lane.windows.is_empty());
        }
        assert!(
            cache_dir().unwrap().exists(),
            "quota-axi's cache stays under ~/.playdown"
        );
        block_on(quota_uninstall()).unwrap();
        assert!(!tool_dir().unwrap().exists() && !cache_dir().unwrap().exists());
    }

    #[test]
    fn finds_npm_next_to_node() {
        let dir = std::env::temp_dir().join(format!("pd-npm-{}", std::process::id()));
        let bin = dir.join("bin");
        let npm = dir.join("lib/node_modules/npm/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&npm).unwrap();
        std::fs::write(bin.join("node"), b"").unwrap();
        std::fs::write(npm.join("npm-cli.js"), b"").unwrap();
        let found = npm_cli(&bin.join("node")).unwrap();
        assert!(found.ends_with("lib/node_modules/npm/bin/npm-cli.js"));
        assert_eq!(npm_cli(Path::new("/nonexistent/bin/node")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
