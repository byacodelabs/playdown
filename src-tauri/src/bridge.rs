//! Remote Bridge — Playdown's local extension point (see BRIDGE_PROTOCOL.md).
//!
//! An opt-in Unix domain socket exposing terminal sessions (output, input,
//! agent status) to same-user companion processes like `playdown-remote`.
//! JSON-lines framing; PTY data is base64. Unix-only for now.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, State};
use tokio::sync::broadcast;

use crate::terminal::TerminalState;

pub const PROTOCOL_VERSION: u32 = 1;
const SCROLLBACK_CAP: usize = 64 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
    pub status: String,
    /// "claude-ui" for a chat-UI Claude session (no PTY). Only companions that
    /// declared the `claude-ui` capability in `hello` are told about these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The Playdown window (project) that owns the session: `main`, `win-1`...
    /// Set by the hub, never by the frontend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws: Option<String>,
}

/// One Playdown window: its folder and the sessions its tabs hold.
#[derive(Default)]
struct WinState {
    root: String,
    sessions: Vec<SessionInfo>,
}

/// Window labels in a stable order: `main` first, then `win-1`, `win-2`...
fn win_order(label: &str) -> (u32, String) {
    match label {
        "main" => (0, String::new()),
        l => (1 + l.strip_prefix("win-").and_then(|n| n.parse::<u32>().ok()).unwrap_or(u32::MAX - 1), l.to_string()),
    }
}

/// What a chat-UI session looks like to a companion: the frontend pushes a
/// simplified view (`meta`, `pending`, `turns`), the hub keeps the latest so a
/// device that attaches later gets it whole. See BRIDGE_PROTOCOL.md.
#[derive(Default)]
struct UiState {
    meta: serde_json::Value,
    pending: serde_json::Value,
    turns: Vec<serde_json::Value>,
    /// Turns the frontend left out at the start (only the recent ones are kept).
    offset: u64,
    /// Turns in the whole chat (chat sync v2: phones page back through the rest).
    n: u64,
    /// Slash commands: several KB that hardly ever change, so an update carries
    /// them only when they did.
    cmds: serde_json::Value,
}

/// Replace `turns[from..]` with `tail` (the frontend sends only what changed).
fn apply_ui_tail(turns: &mut Vec<serde_json::Value>, from: usize, tail: Vec<serde_json::Value>) {
    turns.truncate(from.min(turns.len()));
    turns.extend(tail);
}

/// The full state of every watched chat that has one (after a missed update).
fn ui_resync(
    all: &Mutex<HashMap<String, UiState>>,
    watched: &std::collections::HashSet<String>,
) -> Vec<String> {
    let all = all.lock().unwrap();
    watched
        .iter()
        .filter_map(|id| all.get(id).map(|st| ui_whole(id, st)))
        .collect()
}

/// `[[ix, h], …]` for every turn the hub holds (chat sync v2): a phone checks
/// its own copy against it and asks again for what it lacks. Built from the
/// turns themselves, so it can never disagree with them.
fn ui_win(turns: &[serde_json::Value]) -> serde_json::Value {
    turns
        .iter()
        .filter_map(|t| Some(json!([t["ix"].as_u64()?, t["h"].as_str()?])))
        .collect()
}

fn ui_event(
    id: &str,
    st: &UiState,
    from: usize,
    tail: &[serde_json::Value],
    with_cmds: bool,
) -> String {
    let mut ev = json!({
        "ev": "ui", "id": id, "meta": st.meta, "pending": st.pending,
        "offset": st.offset, "from": from, "turns": tail,
        "n": st.n, "win": ui_win(&st.turns),
    });
    if with_cmds {
        ev["cmds"] = st.cmds.clone();
    }
    ev.to_string()
}

/// Everything about a chat, for a device that has nothing of it yet.
fn ui_whole(id: &str, st: &UiState) -> String {
    ui_event(id, st, 0, &st.turns, true)
}

/// Most `[ix, h]` pairs read from a phone's `have` (it sends at most 50).
const MAX_HAVE: usize = 100;

/// The answer to `ui_attach`. A v2 phone (`v: 2`, `have: [[ix, h], …]`) gets
/// the window from the first turn it lacks or holds differently on; anything
/// else gets the whole chat, as before. Not just the missing turns one by one:
/// the companion hands this event to every phone watching the chat, and an
/// older one applies it as "replace from `from` on", so it has to be a valid
/// update for them too. Usually the phone lacks only the newest turns, and
/// then it is exactly those.
fn ui_attach_reply(id: &str, st: &UiState, req: &serde_json::Value) -> String {
    let Some(have) = req["have"].as_array().filter(|_| req["v"].as_u64() == Some(2)) else {
        return ui_whole(id, st);
    };
    let have: HashMap<u64, &str> = have
        .iter()
        .take(MAX_HAVE)
        .filter_map(|p| Some((p[0].as_u64()?, p[1].as_str()?)))
        .collect();
    let held = |t: &serde_json::Value| {
        matches!((t["ix"].as_u64(), t["h"].as_str()), (Some(ix), Some(h)) if have.get(&ix) == Some(&h))
    };
    let from = st.turns.iter().position(|t| !held(t)).unwrap_or(st.turns.len());
    ui_event(id, st, from, &st.turns[from..], true)
}

/// A device's id for a message (`ui_send` `cid`): up to 64 letters, digits
/// and `. _ : -`, as the frontend checks it too (remote.ts `cidOf`). A send
/// with any other `cid` is dropped there, so it gets no answer here either.
fn cid_ok(c: &str) -> bool {
    (1..=64).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// `ui_page`: older turns, for a phone scrolling up (chat sync v2).
fn ui_page_event(id: &str, before: u64, from: u64, n: u64, turns: &serde_json::Value) -> String {
    json!({ "ev": "ui_page", "id": id, "before": before, "from": from, "n": n, "turns": turns }).to_string()
}

/// `ui_ack`: what became of a phone's message (chat sync v2).
fn ui_ack_event(id: &str, cid: &str, ok: bool, why: Option<&str>) -> String {
    let mut ev = json!({ "ev": "ui_ack", "id": id, "cid": cid, "ok": ok });
    if let Some(why) = why {
        ev["why"] = json!(why);
    }
    ev.to_string()
}

/// Per-session replay state: output ring + tracked DEC private modes.
///
/// TUIs enable mouse tracking / the alternate screen ONCE at startup; when a
/// remote client attaches later, those DECSET sequences have usually scrolled
/// out of the 64KB ring, so its xterm would never learn the modes (taps not
/// forwarded as clicks, scroll misrouted). We track `ESC [ ? n h/l` in the
/// stream and append a synthetic restore suffix to every attach replay.
#[derive(Default)]
struct SessionBuf {
    data: Vec<u8>,
    modes: std::collections::BTreeMap<u16, bool>,
    /// Tail of the previous chunk — a sequence can split across reads.
    carry: Vec<u8>,
}

/// A companion currently attached to the socket (playdown-remote, or anything
/// else speaking the protocol). Surfaced in Settings so the user can see what
/// is connected and cut it loose.
#[derive(Clone, Serialize)]
pub struct ClientInfo {
    pub id: u64,
    /// Self-reported in `hello`; "unknown" until then.
    pub name: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// Devices attached to that companion (phones on its web UI).
    pub viewers: u32,
    /// Unix seconds since the connection opened.
    pub since: u64,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub struct BridgeHub {
    /// Live PTY output, tee'd from the reader threads: (session id, bytes).
    output_tx: broadcast::Sender<(String, Vec<u8>)>,
    /// Pre-serialized JSON-line events (session list changes). The flag marks
    /// the list that includes chat-UI sessions (for `claude-ui` companions).
    event_tx: broadcast::Sender<(bool, String)>,
    /// Chat-UI updates: (session id, JSON line). Sent only to attached companions.
    ui_tx: broadcast::Sender<(String, String)>,
    ui_state: Mutex<HashMap<String, UiState>>,
    /// How many companions watch each chat-UI session (the frontend only does
    /// the work of building updates while someone does).
    ui_watchers: Mutex<HashMap<String, u32>>,
    /// Per window, so three windows are three projects instead of the last\n    /// one to change overwriting the others.
    windows: Mutex<HashMap<String, WinState>>,
    scrollback: Mutex<HashMap<String, SessionBuf>>,
    server: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    /// Attached companions, keyed by connection id.
    clients: Mutex<HashMap<u64, ClientInfo>>,
    next_client_id: AtomicU64,
    /// Broadcasts the id of a connection the user asked to drop; the matching
    /// serve_client task says goodbye and closes.
    kick_tx: broadcast::Sender<u64>,
}

impl Default for BridgeHub {
    fn default() -> Self {
        Self {
            output_tx: broadcast::channel(256).0,
            event_tx: broadcast::channel(64).0,
            ui_tx: broadcast::channel(256).0,
            ui_state: Mutex::new(HashMap::new()),
            ui_watchers: Mutex::new(HashMap::new()),
            windows: Mutex::new(HashMap::new()),
            scrollback: Mutex::new(HashMap::new()),
            server: Mutex::new(None),
            clients: Mutex::new(HashMap::new()),
            next_client_id: AtomicU64::new(1),
            kick_tx: broadcast::channel(16).0,
        }
    }
}

pub type Hub = Arc<BridgeHub>;

/// Scan for DEC private mode changes (`ESC [ ? n(;n)* h|l`) and record them.
fn scan_modes(buf: &[u8], modes: &mut std::collections::BTreeMap<u16, bool>) {
    let mut i = 0;
    while i + 3 < buf.len() {
        if buf[i] == 0x1b && buf[i + 1] == b'[' && buf[i + 2] == b'?' {
            let mut j = i + 3;
            let mut params: Vec<u16> = Vec::new();
            let mut cur: u32 = 0;
            let mut has = false;
            while j < buf.len() {
                match buf[j] {
                    b'0'..=b'9' => {
                        cur = (cur * 10 + (buf[j] - b'0') as u32).min(65535);
                        has = true;
                        j += 1;
                    }
                    b';' => {
                        if has {
                            params.push(cur as u16);
                        }
                        cur = 0;
                        has = false;
                        j += 1;
                    }
                    b'h' | b'l' => {
                        if has {
                            params.push(cur as u16);
                        }
                        let v = buf[j] == b'h';
                        for p in &params {
                            modes.insert(*p, v);
                        }
                        i = j;
                        break;
                    }
                    _ => break,
                }
            }
        }
        i += 1;
    }
}

/// Synthetic sequence restoring the tracked mode state (diffs from defaults).
fn mode_restore(modes: &std::collections::BTreeMap<u16, bool>) -> Vec<u8> {
    let mut out = Vec::new();
    for (p, v) in modes {
        let default_on = matches!(p, 7 | 12 | 25); // wrap, blink, cursor visible
        if *v != default_on {
            out.extend_from_slice(format!("\x1b[?{}{}", p, if *v { 'h' } else { 'l' }).as_bytes());
        }
    }
    out
}

/// Called from the PTY reader threads (sync context) for every chunk.
pub fn push_output(hub: &Hub, id: &str, data: &[u8]) {
    {
        let mut sb = hub.scrollback.lock().unwrap();
        let buf = sb.entry(id.to_string()).or_default();
        // Mode scan over carry+chunk so split sequences are still seen.
        let mut scan = std::mem::take(&mut buf.carry);
        scan.extend_from_slice(data);
        scan_modes(&scan, &mut buf.modes);
        let keep = scan.len().min(16);
        buf.carry = scan[scan.len() - keep..].to_vec();

        buf.data.extend_from_slice(data);
        if buf.data.len() > SCROLLBACK_CAP {
            let excess = buf.data.len() - SCROLLBACK_CAP;
            buf.data.drain(..excess);
        }
    }
    let _ = hub.output_tx.send((id.to_string(), data.to_vec()));
}

/// Called when a session closes — drop its replay buffer.
pub fn drop_session(hub: &Hub, id: &str) {
    hub.scrollback.lock().unwrap().remove(id);
}

fn socket_path() -> Result<std::path::PathBuf, String> {
    let home = std::env::var("HOME").map_err(|e| e.to_string())?;
    Ok(std::path::Path::new(&home).join(".playdown").join("bridge.sock"))
}

fn sessions_event(sessions: &[SessionInfo], with_ui: bool) -> String {
    let list: Vec<&SessionInfo> = sessions.iter().filter(|s| with_ui || s.kind.is_none()).collect();
    json!({ "ev": "sessions", "sessions": list }).to_string()
}

impl BridgeHub {
    /// Every window's sessions, each stamped with its window label.
    fn all_sessions(&self) -> Vec<SessionInfo> {
        let wins = self.windows.lock().unwrap();
        let mut labels: Vec<&String> = wins.keys().collect();
        labels.sort_by_key(|l| win_order(l));
        labels
            .into_iter()
            .flat_map(|l| {
                wins[l].sessions.iter().cloned().map(move |mut s| {
                    s.ws = Some(l.clone());
                    s
                })
            })
            .collect()
    }

    /// The folders open in Playdown, one per window that has one. A view-only
    /// device reads only inside these (rpc.rs).
    fn open_roots(&self) -> Vec<String> {
        self.windows.lock().unwrap().values().map(|w| w.root.clone()).filter(|r| !r.is_empty()).collect()
    }

    /// `workspaces` line: one entry per open window.
    fn workspaces_event(&self) -> String {
        let wins = self.windows.lock().unwrap();
        let mut labels: Vec<&String> = wins.keys().collect();
        labels.sort_by_key(|l| win_order(l));
        let list: Vec<serde_json::Value> = labels
            .into_iter()
            .map(|l| {
                let root = &wins[l].root;
                let name = root.split(['/', '\\']).filter(|p| !p.is_empty()).last().unwrap_or("").to_string();
                json!({ "ws": l, "root": root, "name": name, "open": true,
                        "sessions": wins[l].sessions.len(),
                        "blocked": wins[l].sessions.iter().filter(|s| s.status == "blocked").count() })
            })
            .collect();
        json!({ "ev": "workspaces", "workspaces": list }).to_string()
    }

    /// Tell every companion: sessions (with and without chat UIs) and windows.
    fn announce(&self) {
        let all = self.all_sessions();
        let ws = self.workspaces_event();
        for with_ui in [false, true] {
            let _ = self.event_tx.send((with_ui, sessions_event(&all, with_ui)));
            let _ = self.event_tx.send((with_ui, ws.clone()));
        }
    }

    /// A `ui_send` with a `cid` for a chat no window has (closed, or Playdown
    /// restarted since): answered here with `ui_ack` "gone", as no window
    /// would take the request up.
    fn ui_gone(&self, req: &serde_json::Value) -> Option<String> {
        if req["op"] != "ui_send" {
            return None;
        }
        let cid = req["cid"].as_str().filter(|c| cid_ok(c))?;
        let id = req["id"].as_str()?;
        let wins = self.windows.lock().unwrap();
        let known = wins.values().any(|w| w.sessions.iter().any(|s| s.id == id && s.kind.as_deref() == Some("claude-ui")));
        (!known).then(|| ui_ack_event(id, cid, false, Some("gone")))
    }

    /// A window closed: its sessions and project are gone from the lists.
    pub fn drop_window(&self, label: &str) {
        if self.windows.lock().unwrap().remove(label).is_some() {
            self.announce();
        }
    }
}

/// Frontend pushes its window's session list (names + agent status) and
/// folder whenever anything changes; the bridge merges the windows and fans
/// the result out to companions.
#[tauri::command]
pub fn bridge_sync(hub: State<Hub>, window: tauri::Window, sessions: Vec<SessionInfo>, root: Option<String>) {
    // Store first, then announce: a companion that connects in between reads
    // the stored lists for its snapshot, so they must already be the new ones.
    {
        let mut wins = hub.windows.lock().unwrap();
        let w = wins.entry(window.label().to_string()).or_default();
        w.sessions = sessions;
        if let Some(r) = root {
            w.root = r;
        }
    }
    hub.announce();
}

/// Frontend pushes what changed in a chat-UI session: the (small) `meta` and
/// `pending` permission requests, the turns from index `from` on, and the slash
/// commands when those changed.
#[allow(clippy::too_many_arguments)] // one per field the frontend sends
#[tauri::command]
pub fn bridge_ui_state(
    hub: State<Hub>,
    id: String,
    meta: serde_json::Value,
    pending: serde_json::Value,
    cmds: Option<serde_json::Value>,
    offset: u64,
    from: usize,
    n: Option<u64>,
    turns: Vec<serde_json::Value>,
) {
    let line = {
        let mut all = hub.ui_state.lock().unwrap();
        let st = all.entry(id.clone()).or_default();
        st.meta = meta;
        st.pending = pending;
        st.offset = offset;
        let new_cmds = cmds.is_some();
        if let Some(cmds) = cmds {
            st.cmds = cmds;
        }
        let from = from.min(st.turns.len());
        apply_ui_tail(&mut st.turns, from, turns.clone());
        st.n = n.unwrap_or(offset + st.turns.len() as u64);
        ui_event(&id, st, from, &turns, new_cmds)
    };
    let _ = hub.ui_tx.send((id, line));
}

/// A chat-UI session ended: forget its state.
/// The biggest file a phone may hand over.
const MAX_UPLOAD: usize = 8 * 1024 * 1024;

/// A file name that is safe to create: no folders, no hidden/odd characters.
fn upload_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' })
        .collect();
    let clean = clean.trim().trim_start_matches('.');
    let clean: String = clean.chars().take(100).collect();
    if clean.is_empty() { "file".into() } else { clean }
}

/// Phone uploads older than this are removed the next time one is saved.
const UPLOAD_KEEP: std::time::Duration = std::time::Duration::from_secs(3 * 24 * 3600);

/// Where phone uploads go. On unix a folder under the user's own `~/.playdown`
/// (the bridge socket lives there too): the shared system temp folder is not
/// safe on Linux, where `/tmp` is common to all users and its names guessable.
fn uploads_root() -> Result<std::path::PathBuf, String> {
    #[cfg(unix)]
    {
        let home = std::env::var("HOME").map_err(|e| e.to_string())?;
        Ok(std::path::Path::new(&home).join(".playdown").join("uploads"))
    }
    #[cfg(not(unix))]
    {
        // Per-user on Windows.
        Ok(std::env::temp_dir().join("playdown-uploads"))
    }
}

/// Make sure `path` is a real folder that only this user can use: created with
/// mode 0700, and, when it already exists, refused unless it is a plain folder
/// (not a symlink) owned by this user; loose permissions are tightened.
#[cfg(unix)]
fn ensure_private_dir(path: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    match std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.to_string()),
    }
    let md = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    // SAFETY: plain getter, no arguments.
    if !md.is_dir() || md.uid() != unsafe { libc::geteuid() } {
        return Err("the upload folder is not yours".into());
    }
    if md.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn ensure_private_dir(path: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| e.to_string())
}

/// Remove upload folders older than `keep` (they are this app's own, one per file).
fn prune_uploads(root: &std::path::Path, keep: std::time::Duration) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    let now = std::time::SystemTime::now();
    for e in rd.flatten() {
        let old = e
            .path()
            .symlink_metadata()
            .ok()
            .filter(|m| m.is_dir())
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > keep);
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Save one upload under `root` in a fresh private folder; returns the path.
/// The folder is created exclusively (never reused, never followed through a
/// link) and the file is created exclusively too.
fn save_upload_in(root: &std::path::Path, name: &str, bytes: &[u8]) -> Result<String, String> {
    use std::io::Write;
    ensure_private_dir(root)?;
    prune_uploads(root, UPLOAD_KEEP);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = root.join(format!("{nanos:x}-{}", std::process::id()));
    let mut db = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        db.mode(0o700);
    }
    db.create(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(upload_name(name));
    let mut oo = std::fs::OpenOptions::new();
    oo.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        oo.mode(0o600);
    }
    oo.open(&path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// A phone attached a file to a chat message. Claude reads files from disk, so
/// it is saved in a private per-user folder (a fresh one each) and the path goes
/// into the message. Returns that path.
#[tauri::command]
pub async fn bridge_save_upload(name: String, data: String) -> Result<String, String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|_| "not valid base64".to_string())?;
    if bytes.len() > MAX_UPLOAD {
        return Err("file too large".into());
    }
    let root = uploads_root()?;
    tokio::task::spawn_blocking(move || save_upload_in(&root, &name, &bytes))
        .await
        .map_err(|e| e.to_string())?
}

/// A phone asked for one attachment in full (it only has the thumbnail):
/// the frontend answers with the picture, to phones watching that chat.
#[tauri::command]
pub fn bridge_ui_pic(hub: State<Hub>, id: String, k: String, n: u32, mime: String, data: String) {
    let line = json!({ "ev": "ui_pic", "id": id, "k": k, "n": n, "mime": mime, "data": data }).to_string();
    let _ = hub.ui_tx.send((id, line));
}

/// A phone asked for every step of one workflow agent (it only has the
/// newest few): the frontend answers, to phones watching that chat.
#[tauri::command]
pub fn bridge_ui_steps(hub: State<Hub>, id: String, tool: String, agent: String, count: usize, steps: serde_json::Value) {
    let line = json!({ "ev": "ui_steps", "id": id, "tool": tool, "agent": agent, "count": count, "steps": steps }).to_string();
    let _ = hub.ui_tx.send((id, line));
}

/// A page of older turns a phone asked for (`ui_page`), from the frontend
/// (which has the whole chat), to phones watching that chat.
#[tauri::command]
pub fn bridge_ui_page(hub: State<Hub>, id: String, before: u64, from: u64, n: u64, turns: serde_json::Value) {
    let line = ui_page_event(&id, before, from, n, &turns);
    let _ = hub.ui_tx.send((id, line));
}

/// A phone's message was not sent (busy, empty, gone…): the frontend says so,
/// to phones watching that chat, so the one that sent it can offer a retry.
#[tauri::command]
pub fn bridge_ui_ack(hub: State<Hub>, id: String, cid: String, ok: bool, why: Option<String>) {
    let line = ui_ack_event(&id, &cid, ok, why.as_deref());
    let _ = hub.ui_tx.send((id, line));
}

/// The answer to a phone's `ui_history`: past Claude sessions of the open
/// folder (computed by the frontend), to companions that asked for chat UIs.
#[tauri::command]
pub fn bridge_ui_history(hub: State<Hub>, cwd: String, sessions: serde_json::Value) {
    let line = json!({ "ev": "ui_history", "cwd": cwd, "sessions": sessions }).to_string();
    let _ = hub.event_tx.send((true, line));
}

#[tauri::command]
pub fn bridge_ui_drop(hub: State<Hub>, id: String) {
    hub.ui_state.lock().unwrap().remove(&id);
    hub.ui_watchers.lock().unwrap().remove(&id);
}

// Async so the body runs inside Tauri's tokio runtime —
// tokio::net::UnixListener::from_std panics without a reactor.
#[tauri::command]
pub async fn bridge_start(
    app: tauri::AppHandle,
    hub: State<'_, Hub>,
    term: State<'_, TerminalState>,
) -> Result<String, String> {
    let _ = &app; // used on unix only
    #[cfg(not(unix))]
    {
        return Err("The remote bridge is only available on macOS/Linux for now.".into());
    }
    #[cfg(unix)]
    {
        let mut server = hub.server.lock().unwrap();
        let path = socket_path()?;
        if server.is_some() {
            return Ok(path.to_string_lossy().into_owned());
        }
        let dir = path.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let _ = std::fs::remove_file(&path); // stale socket from a previous run
        let listener =
            std::os::unix::net::UnixListener::bind(&path).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let listener =
            tokio::net::UnixListener::from_std(listener).map_err(|e| e.to_string())?;

        let hub2: Hub = hub.inner().clone();
        let term2: TerminalState = term.inner().clone();
        let app2 = app.clone();
        *server = Some(tauri::async_runtime::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        let hub3 = hub2.clone();
                        let term3 = term2.clone();
                        let app3 = app2.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = serve_client(stream, hub3, term3, app3).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        }));
        Ok(path.to_string_lossy().into_owned())
    }
}

/// Companions currently attached, newest last.
#[tauri::command]
pub fn bridge_clients(hub: State<Hub>) -> Vec<ClientInfo> {
    let mut v: Vec<ClientInfo> = hub.clients.lock().unwrap().values().cloned().collect();
    v.sort_by_key(|c| c.id);
    v
}

/// Drop one companion. It is told to go ("bye") before the socket closes, so a
/// supervised playdown-remote exits instead of reconnecting - disconnecting
/// here really does end the process.
#[tauri::command]
pub fn bridge_disconnect(hub: State<Hub>, id: u64) {
    let _ = hub.kick_tx.send(id);
}

#[tauri::command]
pub fn bridge_stop(hub: State<Hub>) {
    if let Some(handle) = hub.server.lock().unwrap().take() {
        handle.abort();
    }
    if let Ok(path) = socket_path() {
        let _ = std::fs::remove_file(path);
    }
}

/// The folder a device asked to open: an existing absolute directory, as the
/// computer spells it (symlinks resolved, so "already open" compares equal).
fn workspace_folder(path: Option<&str>) -> Result<String, String> {
    let p = path.filter(|p| !p.is_empty() && p.len() <= 4096).ok_or("missing argument: path")?;
    let p = std::path::Path::new(p);
    if !p.is_absolute() {
        return Err("the folder must be a full path".into());
    }
    let real = std::fs::canonicalize(p).map_err(|_| "no such folder".to_string())?;
    if !real.is_dir() {
        return Err("not a folder".into());
    }
    real.to_str().map(str::to_string).ok_or_else(|| "unsupported folder name".into())
}

/// A tab name from a device: one line, at most 80 characters, no control
/// characters. `None` when it can't be one.
fn tab_name(raw: &str) -> Option<String> {
    let name: String = raw.trim().chars().filter(|c| !c.is_control()).take(80).collect();
    (raw.len() <= 1024).then_some(name)
}

/// Is this call read-only? The connection's mode, or the companion saying the
/// device behind it is view-only (`ro`): either one is enough.
fn rpc_read_only(connection_view_only: bool, req: &serde_json::Value) -> bool {
    connection_view_only || req["ro"].as_bool().unwrap_or(false)
}

/// The terminal a companion's device last sized ("last client wins"). The
/// window shows an "in use on another device" cover over it until someone
/// takes it back there; when the device moves to another terminal, stops
/// viewing, or the companion goes away (any exit path: this is a drop
/// guard), the cover is lifted.
struct Held {
    app: tauri::AppHandle,
    id: Option<String>,
}

impl Held {
    fn sized(&mut self, id: &str) {
        if self.id.as_deref() != Some(id) {
            self.release();
            self.id = Some(id.to_string());
        }
        let _ = self.app.emit("bridge://remote-size", id);
    }

    fn release(&mut self) {
        if let Some(old) = self.id.take() {
            let _ = self.app.emit("bridge://remote-release", old);
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.release();
    }
}

/// The chat-UI sessions one companion watches. Counted in the hub so the
/// frontend builds updates only while someone looks; the drop guard releases
/// them on every exit path (a phone losing signal included).
struct UiAttach {
    hub: Hub,
    app: tauri::AppHandle,
    ids: std::collections::HashSet<String>,
}

impl UiAttach {
    fn attach(&mut self, id: &str) {
        if self.ids.insert(id.to_string()) {
            *self.hub.ui_watchers.lock().unwrap().entry(id.to_string()).or_insert(0) += 1;
        }
        // Every attach tells the frontend, which starts building updates if
        // nobody watched yet and brings the hub's copy (what the reply came
        // from) up to date.
        let _ = self.app.emit("bridge://ui-attach", id);
    }

    fn detach(&mut self, id: &str) {
        if self.ids.remove(id) {
            self.release(id);
        }
    }

    fn release(&self, id: &str) {
        let last = {
            let mut w = self.hub.ui_watchers.lock().unwrap();
            match w.get_mut(id) {
                Some(n) if *n > 1 => {
                    *n -= 1;
                    false
                }
                Some(_) => {
                    w.remove(id);
                    true
                }
                None => false,
            }
        };
        if last {
            let _ = self.app.emit("bridge://ui-detach", id);
        }
    }
}

impl Drop for UiAttach {
    fn drop(&mut self) {
        let ids: Vec<String> = self.ids.drain().collect();
        for id in ids {
            self.release(&id);
        }
    }
}

/// Requests from a phone to a chat-UI session. They are handed to the
/// frontend, which owns the session (like `open` / `close`).
/// Largest `ui_send` request: text plus base64 attachments.
const MAX_UI_SEND: usize = 16 * 1024 * 1024;

const UI_OPS: [&str; 12] = [
    "ui_send", "ui_allow", "ui_deny", "ui_interrupt", "ui_mode", "ui_model", "ui_effort", "ui_open",
    "ui_pic", "ui_history", "ui_steps", "ui_page",
];

/// Whether a chat-UI request goes on to the frontend: one it knows, naming a
/// chat (`ui_open` / `ui_history` need none), and not too large. A message may
/// carry photos and files; everything else is tiny.
fn ui_op_ok(op: &str, req: &serde_json::Value, len: usize) -> bool {
    let has_id = req["id"].as_str().is_some_and(|i| !i.is_empty() && i.len() <= 64);
    let cap = if op == "ui_send" { MAX_UI_SEND } else { 256 * 1024 };
    // A page is asked for below a turn index; without one there is nothing to answer.
    let page_ok = op != "ui_page" || req["before"].as_u64().is_some();
    UI_OPS.contains(&op) && (op == "ui_open" || op == "ui_history" || has_id) && page_ok && len <= cap
}

/// Largest `rpc` request line accepted (a saved file travels inside one).
const MAX_RPC: usize = 16 * 1024 * 1024;

#[cfg(unix)]
async fn serve_client(
    stream: tokio::net::UnixStream,
    hub: Hub,
    term: TerminalState,
    app: tauri::AppHandle,
) -> Result<(), std::io::Error> {
    use base64::Engine;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let (read_half, mut write) = stream.into_split();
    let mut lines = BufReader::new(read_half).lines();
    let mut output_rx = hub.output_tx.subscribe();
    let mut event_rx = hub.event_tx.subscribe();
    let mut ui_rx = hub.ui_tx.subscribe();
    // Set by `hello` (caps: ["claude-ui"]): older companions never see chat-UI sessions.
    let mut caps_ui = false;
    // Set by `hello` (caps: ["rpc"], view_only): which commands a device behind
    // this companion may run (rpc.rs). A companion that did not ask never can.
    let mut caps_rpc = false;
    let mut rpc_view_only = true;
    // Replies of finished calls, written back by this loop. At most a few run
    // at once per companion, so a flood from one device cannot starve the rest.
    let (rpc_tx, mut rpc_rx) = tokio::sync::mpsc::channel::<String>(64);
    let rpc_slots = std::sync::Arc::new(tokio::sync::Semaphore::new(8));
    // Folder watchers, one per device (`cid`); dropped with the device or this connection.
    let mut fs_watchers: HashMap<u64, notify::RecommendedWatcher> = HashMap::new();
    let mut watching = UiAttach { hub: hub.clone(), app: app.clone(), ids: Default::default() };
    let mut kick_rx = hub.kick_tx.subscribe();
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut held = Held {
        app: app.clone(),
        id: None,
    };

    // Register the connection so Settings can list it (and drop it).
    let client_id = hub.next_client_id.fetch_add(1, Ordering::Relaxed);
    hub.clients.lock().unwrap().insert(
        client_id,
        ClientInfo {
            id: client_id,
            name: "unknown".into(),
            version: String::new(),
            pid: None,
            viewers: 0,
            since: now_secs(),
        },
    );

    // Greet + initial snapshot.
    let hello = json!({
        "ev": "hello", "v": PROTOCOL_VERSION,
        "app": "playdown", "version": env!("CARGO_PKG_VERSION"),
    });
    write.write_all(format!("{hello}\n").as_bytes()).await?;
    let snapshot = sessions_event(&hub.all_sessions(), false);
    write.write_all(format!("{snapshot}\n").as_bytes()).await?;
    let wsline = hub.workspaces_event();
    write.write_all(format!("{wsline}\n").as_bytes()).await?;

    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                let Ok(req) = serde_json::from_str::<serde_json::Value>(&line) else {
                    write.write_all(b"{\"ev\":\"error\",\"msg\":\"bad json\"}\n").await?;
                    continue;
                };
                match req["op"].as_str().unwrap_or("") {
                    "hello" => {
                        // Greeted already; record whatever it tells us about itself.
                        {
                            let mut cs = hub.clients.lock().unwrap();
                            if let Some(c) = cs.get_mut(&client_id) {
                                if let Some(n) = req["name"].as_str() { c.name = n.to_string(); }
                                if let Some(v) = req["version"].as_str() { c.version = v.to_string(); }
                                if let Some(p) = req["pid"].as_u64() { c.pid = Some(p as u32); }
                            }
                        }
                        let has_cap = |name: &str| req["caps"].as_array().is_some_and(|a| a.iter().any(|c| c == name));
                        caps_rpc = has_cap("rpc");
                        // Absent means view-only: writes need an explicit `view_only: false`.
                        rpc_view_only = req["view_only"].as_bool().unwrap_or(true);
                        let wants_ui = has_cap("claude-ui");
                        if wants_ui && !caps_ui {
                            caps_ui = true;
                            // The first snapshot went out without chat-UI sessions.
                            let ev = sessions_event(&hub.all_sessions(), true);
                            write.write_all(format!("{ev}\n").as_bytes()).await?;
                        }
                    }
                    "status" => {
                        // How many devices that companion is serving right now.
                        if let Some(v) = req["viewers"].as_u64() {
                            let mut cs = hub.clients.lock().unwrap();
                            if let Some(c) = cs.get_mut(&client_id) { c.viewers = v as u32; }
                            if v == 0 { held.release(); }
                        }
                    }
                    // A command from a device behind the companion (rpc.rs): run it
                    // off this loop and answer with `rpc_result`, carrying `rid`
                    // (the caller's request id) and `cid` (which device) back.
                    "rpc" if caps_rpc && line.len() <= MAX_RPC && matches!(req["cmd"].as_str(), Some("fs_watch" | "fs_unwatch")) => {
                        let (rid, cid) = (req["rid"].clone(), req["cid"].clone());
                        let res = match (req["cid"].as_u64(), req["cmd"].as_str()) {
                            (Some(c), Some("fs_unwatch")) => {
                                fs_watchers.remove(&c);
                                Ok(serde_json::Value::Null)
                            }
                            (Some(c), _) if fs_watchers.len() < 16 || fs_watchers.contains_key(&c) => {
                                // A view-only device watches only a folder it may look at.
                                let may = if rpc_read_only(rpc_view_only, &req) {
                                    crate::rpc::look_only_may("fs_watch", &req["args"], &hub.open_roots())
                                } else {
                                    Ok(())
                                };
                                match (may, req["args"]["path"].as_str()) {
                                    (Err(e), _) => Err(e),
                                    (Ok(()), Some(p)) => crate::rpc::start_watch(c, p, rpc_tx.clone()).map(|w| {
                                        fs_watchers.insert(c, w); // replaces this device's earlier folder
                                        serde_json::Value::Null
                                    }),
                                    (Ok(()), None) => Err("missing argument: path".into()),
                                }
                            }
                            (None, _) => Err("no device".into()),
                            _ => Err("too many watched folders".into()),
                        };
                        let ev = crate::rpc::reply(&rid, &cid, res);
                        write.write_all(format!("{ev}\n").as_bytes()).await?;
                    }
                    // Open a folder as a new Playdown window (a project). A folder
                    // that is already open answers with that window instead.
                    "rpc" if caps_rpc && line.len() <= MAX_RPC && req["cmd"].as_str() == Some("workspace_open") => {
                        let (rid, cid) = (req["rid"].clone(), req["cid"].clone());
                        let res = if rpc_read_only(rpc_view_only, &req) {
                            Err("this device is view-only".to_string())
                        } else {
                            match workspace_folder(req["args"]["path"].as_str()) {
                                Err(e) => Err(e),
                                Ok(root) => {
                                    let same = |r: &str| r == root || std::fs::canonicalize(r).ok().and_then(|p| p.to_str().map(|s| s == root)).unwrap_or(false);
                                    let open = hub.windows.lock().unwrap().iter().find(|(_, w)| same(&w.root)).map(|(l, _)| l.clone());
                                    match open {
                                        Some(ws) => Ok(json!({ "ws": ws, "existing": true })),
                                        None => crate::open_window(&app, Some(root)).map(|ws| json!({ "ws": ws, "existing": false })),
                                    }
                                }
                            }
                        };
                        let ev = crate::rpc::reply(&rid, &cid, res);
                        write.write_all(format!("{ev}\n").as_bytes()).await?;
                    }
                    // A device left: its folder watcher goes with it.
                    "client_gone" => {
                        if let Some(c) = req["cid"].as_u64() {
                            fs_watchers.remove(&c);
                        }
                    }
                    "rpc" if caps_rpc && line.len() <= MAX_RPC => {
                        let (rid, cid) = (req["rid"].clone(), req["cid"].clone());
                        let cmd = req["cmd"].as_str().unwrap_or("").to_string();
                        let args = req["args"].clone();
                        // A view-only device reads only inside the folders open right now.
                        let look_only = rpc_read_only(rpc_view_only, &req).then(|| hub.open_roots());
                        let (tx, slots) = (rpc_tx.clone(), rpc_slots.clone());
                        tauri::async_runtime::spawn(async move {
                            let _slot = slots.acquire_owned().await;
                            let res = crate::rpc::call(&cmd, args, look_only.as_deref()).await;
                            let _ = tx.send(crate::rpc::reply(&rid, &cid, res)).await;
                        });
                    }
                    "rpc" => {
                        let why = if caps_rpc { "request too large" } else { "rpc not enabled for this connection" };
                        let ev = crate::rpc::reply(&req["rid"], &req["cid"], Err(why.into()));
                        write.write_all(format!("{ev}\n").as_bytes()).await?;
                    }
                    "sessions" => {
                        let ev = sessions_event(&hub.all_sessions(), caps_ui);
                        write.write_all(format!("{ev}\n").as_bytes()).await?;
                    }
                    "attach" => {
                        if let Some(id) = req["id"].as_str() {
                            // Ring + synthetic mode restore: the client's
                            // terminal ends up with the app's CURRENT modes
                            // (mouse tracking, alt screen, …) even when the
                            // DECSETs scrolled out of the ring long ago.
                            let data = {
                                let sb = hub.scrollback.lock().unwrap();
                                match sb.get(id) {
                                    Some(buf) => {
                                        let mut d = buf.data.clone();
                                        d.extend_from_slice(&mode_restore(&buf.modes));
                                        d
                                    }
                                    None => Vec::new(),
                                }
                            };
                            let ev = json!({ "ev": "scrollback", "id": id, "data": b64.encode(&data) });
                            write.write_all(format!("{ev}\n").as_bytes()).await?;
                        }
                    }
                    "input" => {
                        let (Some(id), Some(data)) = (req["id"].as_str(), req["data"].as_str()) else { continue };
                        let Ok(bytes) = b64.decode(data) else { continue };
                        if term.write_bytes(id, &bytes).is_err() {
                            write.write_all(b"{\"ev\":\"error\",\"msg\":\"write failed\"}\n").await?;
                        }
                    }
                    "resize" => {
                        let (Some(id), Some(cols), Some(rows)) =
                            (req["id"].as_str(), req["cols"].as_u64(), req["rows"].as_u64())
                        else { continue };
                        let _ = term.resize_pty(id, cols.min(500) as u16, rows.min(300) as u16);
                        held.sized(id);
                    }
                    // Tab management is a REQUEST to the frontend — sessions
                    // are owned by the UI (xterm lifecycle, tab state), so the
                    // bridge can't create them itself. The frontend confirms
                    // via the next `sessions` event.
                    "open" => {
                        let agent = req["agent"].as_bool().unwrap_or(false);
                        // `ws` says which window (project) the tab is for; without
                        // it (older companions) the main window takes it.
                        let ws = req["ws"].as_str().filter(|w| w.len() <= 32).unwrap_or("main");
                        let _ = app.emit("bridge://open", json!({ "agent": agent, "ws": ws }));
                    }
                    "close" => {
                        if let Some(id) = req["id"].as_str() {
                            let _ = app.emit("bridge://close", id);
                        }
                    }
                    // Name a tab (an empty name goes back to the automatic one).
                    // Like open/close, a request to the frontend that owns it.
                    "rename" => {
                        if let (Some(id), Some(name)) = (req["id"].as_str(), req["name"].as_str()) {
                            if let Some(name) = tab_name(name) {
                                let _ = app.emit("bridge://rename", json!({ "id": id, "name": name }));
                            }
                        }
                    }
                    // Chat-UI sessions (capability `claude-ui`): watch one, and
                    // act on it. The frontend owns the session; see BRIDGE_PROTOCOL.md.
                    "ui_attach" if caps_ui => {
                        if let Some(id) = req["id"].as_str().filter(|i| i.len() <= 64) {
                            watching.attach(id);
                            let full = {
                                let all = hub.ui_state.lock().unwrap();
                                all.get(id).map(|st| ui_attach_reply(id, st, &req))
                            };
                            if let Some(ev) = full {
                                write.write_all(format!("{ev}\n").as_bytes()).await?;
                            }
                        }
                    }
                    "ui_detach" if caps_ui => {
                        if let Some(id) = req["id"].as_str() {
                            watching.detach(id);
                        }
                    }
                    op if caps_ui && UI_OPS.contains(&op) => {
                        if ui_op_ok(op, &req, line.len()) {
                            match hub.ui_gone(&req) {
                                Some(ev) => write.write_all(format!("{ev}\n").as_bytes()).await?,
                                None => {
                                    let _ = app.emit("bridge://ui", &req);
                                }
                            }
                        }
                    }
                    // Chat-UI ops from a companion that did not ask for the
                    // capability: ignored, as BRIDGE_PROTOCOL.md says.
                    op if op.starts_with("ui_") && !caps_ui => {}
                    _ => {
                        write.write_all(b"{\"ev\":\"error\",\"msg\":\"unknown op\"}\n").await?;
                    }
                }
            }
            Some(done) = rpc_rx.recv() => {
                write.write_all(format!("{done}\n").as_bytes()).await?;
            }
            out = output_rx.recv() => {
                match out {
                    Ok((id, data)) => {
                        let ev = json!({ "ev": "output", "id": id, "data": b64.encode(&data) });
                        write.write_all(format!("{ev}\n").as_bytes()).await?;
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            ev = event_rx.recv() => {
                match ev {
                    // The list with chat-UI sessions goes only to companions that asked.
                    Ok((with_ui, line)) => {
                        if with_ui == caps_ui {
                            write.write_all(format!("{line}\n").as_bytes()).await?;
                        }
                    }
                    // Missed updates: send the current list again.
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let ev = sessions_event(&hub.all_sessions(), caps_ui);
                        write.write_all(format!("{ev}\n").as_bytes()).await?;
                    }
                    Err(_) => break,
                }
            }
            ui = ui_rx.recv() => {
                match ui {
                    Ok((id, line)) => {
                        if watching.ids.contains(&id) {
                            write.write_all(format!("{line}\n").as_bytes()).await?;
                        }
                    }
                    // A `ui` event carries only the turns from some index on, so
                    // a missed one would leave the phone's chat wrong for good:
                    // send every watched chat again in full.
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        for ev in ui_resync(&hub.ui_state, &watching.ids) {
                            write.write_all(format!("{ev}\n").as_bytes()).await?;
                        }
                    }
                    Err(_) => break,
                }
            }
            kicked = kick_rx.recv() => {
                match kicked {
                    // Say goodbye before closing: a supervised companion takes
                    // this as "you're done" and exits instead of reconnecting.
                    Ok(id) if id == client_id => {
                        let _ = write.write_all(b"{\"ev\":\"bye\"}\n").await;
                        break;
                    }
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        }
    }
    hub.clients.lock().unwrap().remove(&client_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_set_and_reset_across_chunks() {
        let mut m = std::collections::BTreeMap::new();
        // mouse + SGR + alt screen on, then bracketed paste on
        scan_modes(b"\x1b[?1000h\x1b[?1006h\x1b[?1049h", &mut m);
        scan_modes(b"\x1b[?2004h", &mut m);
        // sequence split across chunks: ESC [ ? 10  |  02 h
        let mut scan = b"\x1b[?10".to_vec();
        scan.extend_from_slice(b"02h");
        scan_modes(&scan, &mut m);
        // later the app turns mouse off
        scan_modes(b"\x1b[?1000l", &mut m);
        assert_eq!(m.get(&1000), Some(&false));
        assert_eq!(m.get(&1002), Some(&true));
        assert_eq!(m.get(&1006), Some(&true));
        assert_eq!(m.get(&1049), Some(&true));
        assert_eq!(m.get(&2004), Some(&true));
    }

    #[test]
    fn multi_param_and_restore_diffs_only() {
        let mut m = std::collections::BTreeMap::new();
        scan_modes(b"\x1b[?1002;1006h\x1b[?25l", &mut m);
        let out = String::from_utf8(mode_restore(&m)).unwrap();
        assert!(out.contains("\x1b[?1002h"));
        assert!(out.contains("\x1b[?1006h"));
        assert!(out.contains("\x1b[?25l")); // cursor hidden differs from default
        // 1000 was never seen — nothing emitted for it
        assert!(!out.contains("1000"));
    }

    fn sess(id: &str, kind: Option<&str>) -> SessionInfo {
        SessionInfo {
            id: id.into(),
            label: "zsh".into(),
            title: None,
            custom: None,
            status: "idle".into(),
            kind: kind.map(String::from),
            ws: None,
        }
    }

    #[test]
    fn workspace_folder_wants_an_existing_absolute_directory() {
        assert!(workspace_folder(None).is_err());
        assert!(workspace_folder(Some("")).is_err());
        assert!(workspace_folder(Some("relative/dir")).is_err());
        assert!(workspace_folder(Some("/no/such/folder/here-xyz")).is_err());
        let tmp = std::env::temp_dir();
        let f = tmp.join(format!("pd-wsf-{}", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        assert_eq!(workspace_folder(f.to_str()).unwrap_err(), "not a folder");
        let _ = std::fs::remove_file(&f);
        let real = std::fs::canonicalize(&tmp).unwrap();
        assert_eq!(workspace_folder(tmp.to_str()).unwrap(), real.to_str().unwrap());
    }

    #[test]
    fn three_windows_are_three_projects_not_last_writer_wins() {
        let hub = BridgeHub::default();
        {
            let mut w = hub.windows.lock().unwrap();
            w.insert("win-2".into(), WinState { root: "/p/c".into(), sessions: vec![sess("c1", None)] });
            w.insert("main".into(), WinState { root: "/p/a/".into(), sessions: vec![sess("a1", None), sess("a2", None)] });
            w.insert("win-1".into(), WinState { root: "/p/b".into(), sessions: vec![sess("b1", None)] });
        }
        let all = hub.all_sessions();
        let got: Vec<(String, String)> = all.iter().map(|s| (s.id.clone(), s.ws.clone().unwrap())).collect();
        assert_eq!(
            got,
            [("a1", "main"), ("a2", "main"), ("b1", "win-1"), ("c1", "win-2")]
                .map(|(a, b)| (a.to_string(), b.to_string()))
        );
        let ws: serde_json::Value = serde_json::from_str(&hub.workspaces_event()).unwrap();
        let names: Vec<&str> = ws["workspaces"].as_array().unwrap().iter().map(|w| w["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["a", "b", "c"], "main first, then win-1, win-2; trailing slash ignored");
        hub.drop_window("win-1");
        assert_eq!(hub.all_sessions().len(), 3);
        assert!(!hub.workspaces_event().contains("\"b\""));
    }

    #[test]
    fn chat_ui_sessions_only_reach_companions_that_ask() {
        let all = [sess("t1", None), sess("u1", Some("claude-ui"))];
        let old: serde_json::Value = serde_json::from_str(&sessions_event(&all, false)).unwrap();
        let new: serde_json::Value = serde_json::from_str(&sessions_event(&all, true)).unwrap();
        assert_eq!(old["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(old["sessions"][0]["id"], "t1");
        assert!(old["sessions"][0].get("kind").is_none(), "terminals carry no kind (unchanged for old companions)");
        assert_eq!(new["sessions"].as_array().unwrap().len(), 2);
        assert_eq!(new["sessions"][1]["kind"], "claude-ui");
    }

    #[test]
    fn ui_tail_replaces_from_the_first_changed_turn() {
        let mut t = vec![json!("a"), json!("b"), json!("c")];
        apply_ui_tail(&mut t, 2, vec![json!("c2"), json!("d")]);
        assert_eq!(t, vec![json!("a"), json!("b"), json!("c2"), json!("d")]);
        // `from` past the end (the hub restarted and lost state) appends, never panics.
        apply_ui_tail(&mut t, 99, vec![json!("e")]);
        assert_eq!(t.len(), 5);
        // `from` 0 is a full replace.
        apply_ui_tail(&mut t, 0, vec![json!("only")]);
        assert_eq!(t, vec![json!("only")]);
    }

    #[test]
    fn upload_names_cannot_escape_or_hide() {
        assert_eq!(upload_name("../../etc/passwd"), "passwd");
        assert_eq!(upload_name("C:\\Users\\me\\report final.pdf"), "report final.pdf");
        assert_eq!(upload_name(".bashrc"), "bashrc");
        assert_eq!(upload_name("a\u{0}b$(x).txt"), "a_b__x_.txt");
        assert_eq!(upload_name("///"), "file");
        assert_eq!(upload_name(&"x".repeat(300)).len(), 100);
    }

    #[test]
    fn a_tab_name_from_a_device_is_one_short_clean_line() {
        assert_eq!(tab_name("  verifier "), Some("verifier".into()));
        assert_eq!(tab_name("a\nb\u{1b}[31m"), Some("ab[31m".into()));
        assert_eq!(tab_name(""), Some(String::new()), "empty: back to the automatic name");
        assert_eq!(tab_name(&"x".repeat(200)).map(|n| n.chars().count()), Some(80));
        assert_eq!(tab_name(&"x".repeat(2000)), None);
    }

    #[test]
    fn a_device_marked_read_only_cannot_write_even_on_a_writable_connection() {
        assert!(!rpc_read_only(false, &json!({ "cmd": "write_file" })));
        assert!(!rpc_read_only(false, &json!({ "ro": false })));
        assert!(rpc_read_only(false, &json!({ "ro": true })));
        assert!(rpc_read_only(true, &json!({ "ro": false })), "the connection's own mode still applies");
        assert!(rpc_read_only(true, &json!({})));
    }

    #[test]
    fn default_states_not_emitted() {
        let mut m = std::collections::BTreeMap::new();
        scan_modes(b"\x1b[?25h\x1b[?1000h\x1b[?1000l", &mut m);
        let out = String::from_utf8(mode_restore(&m)).unwrap();
        assert!(out.is_empty(), "back-to-default modes must emit nothing, got {out:?}");
    }

    #[test]
    fn a_missed_update_is_replaced_by_the_whole_chat() {
        let mut all = HashMap::new();
        let st = UiState {
            turns: vec![json!({"k": 1}), json!({"k": 2}), json!({"k": 3})],
            offset: 7,
            cmds: json!([["review", "Review a pull request"]]),
            ..Default::default()
        };
        let update = |with_cmds| -> serde_json::Value {
            serde_json::from_str(&ui_event("a", &st, 2, &st.turns[2..], with_cmds)).unwrap()
        };
        assert!(update(false).get("cmds").is_none(), "not with every update");
        assert_eq!(update(true)["cmds"], st.cmds);
        all.insert("a".to_string(), st);
        all.insert("other".to_string(), UiState::default());
        let all = Mutex::new(all);
        let watched: std::collections::HashSet<String> =
            ["a".to_string(), "gone".to_string()].into_iter().collect();
        let evs = ui_resync(&all, &watched);
        assert_eq!(evs.len(), 1, "only watched chats that have state");
        let v: serde_json::Value = serde_json::from_str(&evs[0]).unwrap();
        assert_eq!(v["id"], "a");
        assert_eq!(v["from"], 0, "must replace everything, not patch");
        assert_eq!(v["turns"].as_array().unwrap().len(), 3);
        assert_eq!(v["offset"], 7);
        assert_eq!(v["cmds"][0][0], "review", "a device that joins late needs them");
        assert!(v["win"].is_array() && v.get("n").is_some(), "v2 phones check their copy against it");
    }

    /// A window of turns as the frontend sends them: `ix` from `offset` on, `h` per turn.
    fn turns(offset: u64, hs: &[&str]) -> Vec<serde_json::Value> {
        hs.iter().enumerate().map(|(i, h)| json!({ "k": format!("k{i}"), "ix": offset + i as u64, "h": h })).collect()
    }

    fn state(offset: u64, hs: &[&str]) -> UiState {
        let turns = turns(offset, hs);
        UiState { n: offset + turns.len() as u64, turns, offset, cmds: json!([["review", ""]]), ..Default::default() }
    }

    fn parse(line: &str) -> serde_json::Value {
        serde_json::from_str(line).unwrap()
    }

    #[test]
    fn every_ui_event_carries_the_total_and_the_window() {
        let st = state(10, &["a", "b", "c"]);
        let v = parse(&ui_event("x", &st, 2, &st.turns[2..], false));
        assert_eq!(v["n"], 13);
        assert_eq!(v["win"], json!([[10, "a"], [11, "b"], [12, "c"]]), "the whole window, not just the update");
        // Turns without ix/h (nothing to compare) are left out of `win`.
        let old = UiState { turns: vec![json!({"k": "k1"})], ..Default::default() };
        assert_eq!(parse(&ui_whole("x", &old))["win"], json!([]));
    }

    #[test]
    fn a_v1_attach_gets_the_whole_chat_as_before() {
        let st = state(10, &["a", "b", "c"]);
        for req in [json!({ "op": "ui_attach", "id": "x" }), json!({ "op": "ui_attach", "id": "x", "have": [[10, "a"]] })] {
            let v = parse(&ui_attach_reply("x", &st, &req));
            assert_eq!(v["from"], 0);
            assert_eq!(v["offset"], 10);
            assert_eq!(v["turns"].as_array().unwrap().len(), 3);
            assert_eq!(v["cmds"][0][0], "review");
        }
        // Without v:2 the answer is byte for byte the old whole-chat event.
        assert_eq!(ui_attach_reply("x", &st, &json!({ "op": "ui_attach", "id": "x" })), ui_whole("x", &st));
    }

    #[test]
    fn a_v2_attach_gets_only_what_the_phone_lacks() {
        let st = state(10, &["a", "b", "c", "d"]);
        let reply = |have: serde_json::Value| parse(&ui_attach_reply("x", &st, &json!({ "op": "ui_attach", "id": "x", "v": 2, "have": have })));
        // Has the older turns: gets the newest two, and `from` says where they go.
        let v = reply(json!([[8, "y"], [9, "z"], [10, "a"], [11, "b"]]));
        assert_eq!(v["from"], 2);
        assert_eq!(v["turns"], json!([st.turns[2], st.turns[3]]));
        assert_eq!(v["n"], 14);
        assert_eq!(v["win"].as_array().unwrap().len(), 4);
        assert_eq!(v["cmds"][0][0], "review", "a phone that joins needs the commands");
        // Has everything: no turns, still meta, pending, n and win.
        let v = reply(json!([[10, "a"], [11, "b"], [12, "c"], [13, "d"]]));
        assert_eq!(v["from"], 4);
        assert_eq!(v["turns"], json!([]));
        assert!(v.get("meta").is_some() && v.get("pending").is_some());
        // A changed turn in the middle: from there on (still a valid update for an older phone).
        let v = reply(json!([[10, "a"], [11, "OLD"], [12, "c"], [13, "d"]]));
        assert_eq!(v["from"], 1);
        assert_eq!(v["turns"].as_array().unwrap().len(), 3);
        // Nothing usable: the whole window.
        let v = reply(json!(["junk", [10], [-1, "a"]]));
        assert_eq!(v["from"], 0);
        assert_eq!(v["turns"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn a_v2_attach_reply_applied_by_an_older_phone_gives_the_same_chat() {
        // An older phone on the same companion gets the reply too and does
        // turns[..from] + reply.turns: it must end up with the hub's window.
        let st = state(10, &["a", "b2", "c", "d"]);
        let old_phone = turns(10, &["a", "b", "c"]); // missed "b" changing and "d"
        let v = parse(&ui_attach_reply("x", &st, &json!({ "op": "ui_attach", "id": "x", "v": 2, "have": [[10, "a"], [11, "b"], [12, "c"]] })));
        let mut got = old_phone.clone();
        apply_ui_tail(&mut got, v["from"].as_u64().unwrap() as usize, v["turns"].as_array().unwrap().clone());
        assert_eq!(got, st.turns);
    }

    #[test]
    fn ui_page_is_a_read_only_request_that_reaches_watchers_of_its_chat() {
        let page = json!({ "op": "ui_page", "id": "x", "before": 50, "n": 50, "have": [] });
        assert!(ui_op_ok("ui_page", &page, 100));
        assert!(!ui_op_ok("ui_page", &json!({ "op": "ui_page", "before": 50 }), 100), "it names a chat");
        assert!(!ui_op_ok("ui_page", &page, 256 * 1024 + 1), "small requests only");
        for before in [json!(-1), json!(1.5), json!("50"), json!(null)] {
            assert!(!ui_op_ok("ui_page", &json!({ "op": "ui_page", "id": "x", "before": before }), 100), "{before}");
        }
        assert!(!ui_op_ok("ui_nope", &page, 10));
        assert!(ui_op_ok("ui_send", &json!({ "id": "x" }), 1024 * 1024), "a message may carry files");

        let hub = BridgeHub::default();
        let mut rx = hub.ui_tx.subscribe();
        let turns = json!([{ "k": "k1", "ix": 0, "h": "a" }]);
        let _ = hub.ui_tx.send(("x".into(), ui_page_event("x", 1, 0, 60, &turns)));
        let (id, line) = rx.try_recv().unwrap();
        assert_eq!(id, "x", "fanned out by chat, like `ui`");
        let v = parse(&line);
        assert_eq!((v["ev"].as_str(), v["before"].as_u64(), v["from"].as_u64(), v["n"].as_u64()), (Some("ui_page"), Some(1), Some(0), Some(60)));
        assert_eq!(v["turns"], turns);
    }

    #[test]
    fn a_message_to_a_chat_that_is_gone_is_answered_by_the_hub() {
        let hub = BridgeHub::default();
        hub.windows.lock().unwrap().insert("main".into(), WinState { root: "/p".into(), sessions: vec![sess("u1", Some("claude-ui")), sess("t1", None)] });
        let send = |id: &str, cid: Option<&str>| json!({ "op": "ui_send", "id": id, "text": "hi", "cid": cid });
        assert!(hub.ui_gone(&send("u1", Some("c1"))).is_none(), "a chat that exists: the frontend answers");
        let v = parse(&hub.ui_gone(&send("u9", Some("c1"))).unwrap());
        assert_eq!(v, json!({ "ev": "ui_ack", "id": "u9", "cid": "c1", "ok": false, "why": "gone" }));
        assert!(hub.ui_gone(&send("t1", Some("c1"))).is_some(), "a terminal is not a chat");
        assert!(hub.ui_gone(&send("u9", None)).is_none(), "no cid: dropped silently, as before");
        let long = "c".repeat(65);
        for bad in ["", "a b", "\"x\"", "é", long.as_str()] {
            assert!(hub.ui_gone(&send("u9", Some(bad))).is_none(), "a bad cid is not echoed: {bad:?}");
        }
        assert!(hub.ui_gone(&send("u9", Some("3f2a-9c:1_b.x"))).is_some());
        assert!(hub.ui_gone(&json!({ "op": "ui_allow", "id": "u9", "cid": "c1" })).is_none());
        let v = parse(&ui_ack_event("u1", "c2", false, Some("busy")));
        assert_eq!((v["ok"].as_bool(), v["why"].as_str()), (Some(false), Some("busy")));
        assert!(parse(&ui_ack_event("u1", "c2", true, None)).get("why").is_none());
    }

    #[cfg(unix)]
    fn scratch(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pd-up-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(unix)]
    #[test]
    fn uploads_are_private_and_exclusive() {
        use std::os::unix::fs::PermissionsExt;
        let base = scratch("save");
        let root = base.join("uploads");
        let p = save_upload_in(&root, "../../evil name.txt", b"hi").unwrap();
        let path = std::path::Path::new(&p);
        assert!(path.starts_with(&root));
        assert_eq!(std::fs::read(path).unwrap(), b"hi");
        let mode = |q: &std::path::Path| std::fs::metadata(q).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&root), 0o700);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(mode(path), 0o600);
        // Two uploads never share a folder.
        let q = save_upload_in(&root, "evil name.txt", b"x").unwrap();
        assert_ne!(path.parent(), std::path::Path::new(&q).parent());
        std::fs::remove_dir_all(&base).ok();
    }

    /// A pre-made folder that another user (or an attacker) controls is not used.
    #[cfg(unix)]
    #[test]
    fn a_foreign_or_linked_upload_root_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let base = scratch("root");
        // Loose permissions on our own folder are tightened, not trusted.
        let loose = base.join("loose");
        std::fs::create_dir(&loose).unwrap();
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o777)).unwrap();
        ensure_private_dir(&loose).unwrap();
        assert_eq!(std::fs::metadata(&loose).unwrap().permissions().mode() & 0o777, 0o700);
        // A symlink in its place (pointing at someone else's folder) is refused.
        let target = base.join("target");
        std::fs::create_dir(&target).unwrap();
        let link = base.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(ensure_private_dir(&link).is_err());
        assert!(save_upload_in(&link, "a.txt", b"x").is_err());
        assert!(std::fs::read_dir(&target).unwrap().next().is_none(), "wrote through the link");
        std::fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn old_uploads_are_pruned() {
        let base = scratch("prune");
        let old = base.join("old");
        let fresh = base.join("fresh");
        std::fs::create_dir(&old).unwrap();
        std::fs::create_dir(&fresh).unwrap();
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(10 * 24 * 3600);
        std::fs::File::open(&old).unwrap().set_modified(long_ago).unwrap();
        prune_uploads(&base, UPLOAD_KEEP);
        assert!(!old.exists());
        assert!(fresh.exists());
        std::fs::remove_dir_all(&base).ok();
    }
}
