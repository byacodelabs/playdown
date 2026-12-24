//! Commands a paired device may run over the remote bridge (`op: "rpc"`).
//!
//! The tablet app reuses the desktop UI, whose file and meter calls are Tauri
//! commands. Here the same functions run on this computer for a remote
//! caller, but only those on the allowlist below: nothing else the UI can
//! invoke (windows, servers, voice, installs, ...) is reachable this way.
//!
//! Two classes: `Read` and `Write`. A companion that says it is view-only is
//! refused every `Write` here as well as in the companion itself, so one bug
//! in either layer does not make a view-only device writable.
//!
//! A view-only device also reads only inside the folders that are open in
//! Playdown (`look_only_may`): it is paired to look at the work on screen, not
//! at every file the user can read.

use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Read,
    Write,
}

/// The allowlist. `None` = not callable remotely.
pub fn class(cmd: &str) -> Option<Class> {
    match cmd {
        "fs_watch" | "fs_unwatch" | "list_dir_tree" | "is_dir" | "read_file" | "fs_read_stamped" | "read_image_data_url"
        | "search_in_files" | "is_git_repo" | "git_head_content" | "sys_sample" | "top_processes"
        | "agent_meters" | "agent_usage" | "agent_providers" | "default_shell" => Some(Class::Read),
        "write_file" | "fs_write_stamped" | "create_file" | "create_dir" | "rename_path"
        | "delete_path" | "kill_process" | "workspace_open" | "import_file" => Some(Class::Write),
        _ => None,
    }
}

fn s(args: &Value, key: &str) -> Result<String, String> {
    args[key]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing argument: {key}"))
}

fn ser<T: serde::Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// Version of a file as read: changes whenever it is written (time + size).
fn stamp_of(meta: &std::fs::Metadata) -> String {
    let t = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{t}-{}", meta.len())
}

/// Read text plus its version, for a save that refuses to overwrite newer work.
fn read_stamped(path: &str) -> Result<Value, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    Ok(json!({ "text": text, "stamp": stamp_of(&meta) }))
}

/// Write only if the file is still at `expect` (or `expect` is null = force,
/// or the file does not exist yet). A mismatch is not an error: it returns
/// `{ conflict }` so the app can offer "load theirs / compare / overwrite".
fn write_stamped(path: &str, contents: &str, expect: Option<&str>) -> Result<Value, String> {
    if let (Some(expect), Ok(meta)) = (expect, std::fs::metadata(path)) {
        let now = stamp_of(&meta);
        if now != expect {
            return Ok(json!({ "conflict": now }));
        }
    }
    std::fs::write(path, contents).map_err(|e| e.to_string())?;
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    Ok(json!({ "stamp": stamp_of(&meta) }))
}

/// The name of a file a device uploads: one plain file name. Separators, `..`
/// and control characters would let it land outside the chosen folder.
fn upload_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 255
        || name.chars().any(|c| c == '/' || c == '\\' || c.is_control());
    if bad {
        return Err(format!("not a file name: {raw:?}"));
    }
    Ok(name.to_string())
}

// ---- what a view-only device may read --------------------------------------

/// The answer to a view-only device that asks about a path outside the open
/// folders. The same for a path that exists and one that does not.
pub const OUTSIDE: &str = "outside the folders open in Playdown";

/// Where `path` really is, with links and `..` followed. A path that does not
/// exist is followed as far as it does exist. `None`: not absolute, or it
/// cannot be pinned down (a `..` after a folder that is not there).
fn real_path(path: &str) -> Option<std::path::PathBuf> {
    let asked = std::path::Path::new(path);
    if !asked.is_absolute() {
        return None;
    }
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    let mut at = asked;
    loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            return Some(missing.iter().rev().fold(real, |p, name| p.join(name)));
        }
        // `file_name` is `None` for a path that ends in `..`: refused, not guessed.
        missing.push(at.file_name()?.to_owned());
        at = at.parent()?;
    }
}

/// Is `path` inside one of `roots` (the folders open in Playdown)? Compared by
/// where both really are, so a link that leads out of a folder is outside.
pub fn in_open_folder(path: &str, roots: &[String]) -> bool {
    let Some(real) = real_path(path) else { return false };
    roots
        .iter()
        .filter(|r| !r.is_empty())
        .filter_map(|r| std::fs::canonicalize(r).ok())
        .any(|root| real.starts_with(root))
}

/// The paths a read command looks at, from its arguments.
fn looked_at(cmd: &str, args: &Value) -> Result<Vec<String>, String> {
    Ok(match cmd {
        "list_dir_tree" | "is_dir" | "read_file" | "fs_read_stamped" | "read_image_data_url" | "is_git_repo" | "fs_watch" => {
            vec![s(args, "path")?]
        }
        "search_in_files" => vec![s(args, "root")?],
        "git_head_content" => vec![s(args, "root")?, s(args, "path")?],
        _ => Vec::new(),
    })
}

/// May a view-only device run this read command? Only when every path it
/// looks at is inside a folder open in Playdown.
pub fn look_only_may(cmd: &str, args: &Value, roots: &[String]) -> Result<(), String> {
    if looked_at(cmd, args)?.iter().all(|p| in_open_folder(p, roots)) {
        Ok(())
    } else {
        Err(OUTSIDE.into())
    }
}

// ---- watching a folder for one device -------------------------------------

/// Is this changed path worth telling a device about? Build output and
/// dependency folders are noise (and thousands of events); inside `.git` only
/// what moves HEAD matters.
pub fn watch_worthy(path: &str) -> bool {
    if path.contains("/node_modules/") || path.contains("/target/") {
        return false;
    }
    match path.find("/.git/") {
        Some(i) => {
            let rest = &path[i + 6..];
            rest == "HEAD" || rest.starts_with("refs/") || rest == "index"
        }
        None => !path.ends_with("/.git"),
    }
}

/// Changed paths come back under the folder's real location (macOS says
/// `/private/tmp/x` for a watched `/tmp/x`, and a symlinked folder reports its
/// target). The editor knows files by the path it opened, so put them back
/// under the folder as it was asked for.
pub struct AskedPath {
    asked: String,
    real: String,
}

impl AskedPath {
    pub fn new(asked: &str) -> Self {
        let trim = |s: &str| if s.len() > 1 { s.trim_end_matches('/').to_string() } else { s.to_string() };
        let real = std::fs::canonicalize(asked).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| asked.to_string());
        AskedPath { asked: trim(asked), real: trim(&real) }
    }

    pub fn map(&self, path: &str) -> String {
        if self.real != self.asked {
            if let Some(rest) = path.strip_prefix(self.real.as_str()) {
                if rest.is_empty() || rest.starts_with('/') {
                    return format!("{}{rest}", self.asked);
                }
            }
        }
        path.to_string()
    }
}

/// Watch `path` for one device (`cid`): changes arrive as
/// `{"ev":"fs_change","cid":..,"paths":[..]}` lines on `tx`, a burst at a time.
/// Dropping the returned watcher stops it, so nothing outlives the device.
pub fn start_watch(cid: u64, path: &str, tx: tokio::sync::mpsc::Sender<String>) -> Result<notify::RecommendedWatcher, String> {
    use notify::{EventKind, RecursiveMode, Watcher};
    use std::sync::{Arc, Mutex};
    let pending: Arc<Mutex<std::collections::BTreeSet<String>>> = Default::default();
    let scheduled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let asked = AskedPath::new(path);
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        if !matches!(ev.kind, EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)) {
            return;
        }
        {
            let mut p = pending.lock().unwrap();
            for path in ev.paths.iter().map(|p| asked.map(&p.to_string_lossy())).filter(|p| watch_worthy(p)) {
                if p.len() < 512 {
                    p.insert(path);
                }
            }
            if p.is_empty() {
                return;
            }
        }
        // One message per burst: wait a moment, then send what piled up.
        if !scheduled.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let (pending, scheduled, tx) = (pending.clone(), scheduled.clone(), tx.clone());
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(250));
                scheduled.store(false, std::sync::atomic::Ordering::SeqCst);
                let paths: Vec<String> = std::mem::take(&mut *pending.lock().unwrap()).into_iter().take(200).collect();
                if !paths.is_empty() {
                    let _ = tx.try_send(json!({ "ev": "fs_change", "cid": cid, "paths": paths }).to_string());
                }
            });
        }
    })
    .map_err(|e| e.to_string())?;
    watcher.watch(std::path::Path::new(path), RecursiveMode::Recursive).map_err(|e| e.to_string())?;
    Ok(watcher)
}

/// Run one allowlisted command. `look_only`: the caller is view-only. It may
/// not use `Write`, and it reads only inside these folders (the ones open in
/// Playdown). `None`: the caller may do everything on the list.
pub async fn call(cmd: &str, args: Value, look_only: Option<&[String]>) -> Result<Value, String> {
    let Some(class) = class(cmd) else {
        return Err(format!("not available remotely: {cmd}"));
    };
    if let Some(roots) = look_only {
        if class == Class::Write {
            return Err("this device is view-only".into());
        }
        look_only_may(cmd, &args, roots)?;
    }
    match cmd {
        "list_dir_tree" => ser(crate::list_dir_tree(s(&args, "path")?).await?),
        "is_dir" => ser(crate::is_dir(s(&args, "path")?)),
        "read_file" => ser(crate::read_file(s(&args, "path")?)?),
        "fs_read_stamped" => read_stamped(&s(&args, "path")?),
        "read_image_data_url" => ser(crate::read_image_data_url(s(&args, "path")?)?),
        "search_in_files" => {
            let (root, query) = (s(&args, "root")?, s(&args, "query")?);
            ser(tauri::async_runtime::spawn_blocking(move || crate::search_in_files(root, query))
                .await
                .map_err(|e| e.to_string())??)
        }
        "is_git_repo" => {
            let path = s(&args, "path")?;
            ser(tauri::async_runtime::spawn_blocking(move || crate::is_git_repo(path))
                .await
                .map_err(|e| e.to_string())?)
        }
        "git_head_content" => {
            let (root, path) = (s(&args, "root")?, s(&args, "path")?);
            ser(tauri::async_runtime::spawn_blocking(move || crate::git_head_content(root, path))
                .await
                .map_err(|e| e.to_string())??)
        }
        "sys_sample" => ser(crate::meters::sys_sample()),
        "top_processes" => {
            let by = args["by"].as_str().unwrap_or("cpu").to_string();
            let limit = args["limit"].as_u64().map(|n| n as u32);
            ser(crate::procs::top_processes(by, limit).await)
        }
        "agent_meters" => {
            let ids: Vec<String> = serde_json::from_value(args["ids"].clone()).unwrap_or_default();
            ser(crate::meter_bridge::agent_meters(ids).await)
        }
        "agent_usage" => {
            let cwds: Vec<String> = serde_json::from_value(args["cwds"].clone()).unwrap_or_default();
            // A view-only device: only the folders it may look at.
            let seen = |c: &String| match look_only {
                Some(roots) => in_open_folder(c, roots),
                None => true,
            };
            // A bounded list: a device cannot make this scan unbounded folders.
            ser(crate::agent_usage::agent_usage(cwds.into_iter().filter(seen).take(16).collect()).await)
        }
        "agent_providers" => ser(crate::agent_setup::agent_providers().await),
        "default_shell" => ser(crate::terminal::default_shell()),
        // Handled by the bridge connection, which owns the per-device watchers.
        "fs_watch" | "fs_unwatch" => Err("handled by the bridge".into()),
        "write_file" => ser(crate::write_file(s(&args, "path")?, s(&args, "contents")?)?),
        "fs_write_stamped" => {
            let (path, contents) = (s(&args, "path")?, s(&args, "contents")?);
            write_stamped(&path, &contents, args["expect"].as_str())
        }
        "create_file" => ser(crate::create_file(s(&args, "path")?)?),
        "create_dir" => ser(crate::create_dir(s(&args, "path")?)?),
        "rename_path" => ser(crate::rename_path(s(&args, "from")?, s(&args, "to")?)?),
        "delete_path" => ser(crate::delete_path(s(&args, "path")?)?),
        // A file uploaded from the device: its name is only a name, never a path.
        "import_file" => {
            let name = upload_name(&s(&args, "name")?)?;
            ser(crate::import_file(s(&args, "dir")?, name, s(&args, "dataBase64")?)?)
        }
        "kill_process" => {
            let pid = args["pid"].as_i64().ok_or("missing argument: pid")? as i32;
            let started = args["started"].as_u64().ok_or("missing argument: started")?;
            ser(crate::procs::kill_process(pid, started, args["force"].as_bool().unwrap_or(false))?)
        }
        _ => Err(format!("not available remotely: {cmd}")),
    }
}

/// The reply line for a finished call. `cid` is echoed so the companion can
/// hand the answer to the device that asked (and nobody else).
pub fn reply(rid: &Value, cid: &Value, res: Result<Value, String>) -> String {
    match res {
        Ok(v) => json!({ "ev": "rpc_result", "rid": rid, "cid": cid, "ok": true, "result": v }),
        Err(e) => json!({ "ev": "rpc_result", "rid": rid, "cid": cid, "ok": false, "error": e }),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pd-rpc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_change_is_reported_under_the_folder_as_it_was_asked_for() {
        let base = std::env::temp_dir().join(format!("pd-asked-{}", std::process::id()));
        let real = base.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = base.join("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let real_s = std::fs::canonicalize(&real).unwrap().to_string_lossy().into_owned();
        let link_s = link.to_string_lossy().into_owned();

        let a = AskedPath::new(&link_s);
        assert_eq!(a.map(&format!("{real_s}/README.md")), format!("{link_s}/README.md"));
        assert_eq!(a.map(&real_s), link_s);
        // A sibling that only shares the prefix is left alone.
        assert_eq!(a.map(&format!("{real_s}x/README.md")), format!("{real_s}x/README.md"));
        // Asked with a trailing slash: no double slash.
        assert_eq!(AskedPath::new(&format!("{link_s}/")).map(&format!("{real_s}/a")), format!("{link_s}/a"));
        // A folder that is already its real self is untouched.
        assert_eq!(AskedPath::new(&real_s).map(&format!("{real_s}/a")), format!("{real_s}/a"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_upload_lands_in_its_folder_under_a_plain_name() {
        use base64::Engine;
        let d = scratch("upload");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(b"hi");
        let dir = d.to_string_lossy().to_string();
        let up = |name: &str| rt.block_on(call("import_file", json!({ "dir": dir, "name": name, "dataBase64": data }), None));
        let first = up("photo.png").unwrap();
        assert_eq!(std::fs::read(first.as_str().unwrap()).unwrap(), b"hi");
        assert!(up("photo.png").unwrap().as_str().unwrap().ends_with("photo (1).png"), "a taken name gets a number");
        for bad in ["../escape.txt", "a/b.txt", "..\\x", "..", "", "bad\nname"] {
            assert!(up(bad).is_err(), "{bad:?} must be refused");
        }
        assert!(!d.parent().unwrap().join("escape.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_listed_commands_are_callable() {
        assert_eq!(class("read_file"), Some(Class::Read));
        assert_eq!(class("write_file"), Some(Class::Write));
        for denied in ["term_open", "server_connect", "new_window", "install_cli", "bridge_stop", "voice_transcribe", "open_in_browser", "copy_into", ""] {
            assert_eq!(class(denied), None, "{denied} must not be reachable remotely");
        }
    }

    #[test]
    fn every_write_is_refused_for_a_view_only_device() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for w in ["write_file", "fs_write_stamped", "create_file", "create_dir", "rename_path", "delete_path", "kill_process", "import_file"] {
            assert_eq!(class(w), Some(Class::Write), "{w}");
            let r = rt.block_on(call(w, json!({ "path": "/tmp/never", "contents": "x" }), Some(&[])));
            assert_eq!(r.unwrap_err(), "this device is view-only", "{w}");
        }
    }

    #[test]
    fn a_stamped_save_refuses_to_overwrite_newer_work() {
        let d = scratch("stamp");
        let f = d.join("a.txt");
        std::fs::write(&f, "one").unwrap();
        let p = f.to_str().unwrap();
        let first = read_stamped(p).unwrap();
        let stamp = first["stamp"].as_str().unwrap().to_string();
        // Unchanged since we read it: saves, returns the new version.
        let saved = write_stamped(p, "two", Some(&stamp)).unwrap();
        assert!(saved.get("conflict").is_none());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "two");
        // Someone else writes (different size => different stamp even on a coarse clock).
        std::fs::write(&f, "three-longer").unwrap();
        let clash = write_stamped(p, "mine", Some(&stamp)).unwrap();
        assert!(clash.get("conflict").is_some());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "three-longer", "nothing overwritten");
        // Forced (expect = None) wins, and a new file needs no stamp.
        write_stamped(p, "forced", None).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "forced");
        let new = d.join("new.txt");
        write_stamped(new.to_str().unwrap(), "hi", Some("whatever")).unwrap();
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "hi");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn files_and_folders_round_trip_through_the_dispatcher() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let d = scratch("rt");
        let root = d.to_str().unwrap().to_string();
        let sub = d.join("src");
        let file = sub.join("a.ts");
        // A view-only device with this folder open in Playdown.
        let open = [root.clone()];
        let look = Some(&open[..]);
        rt.block_on(async {
            call("create_dir", json!({ "path": sub.to_str().unwrap() }), None).await.unwrap();
            call("create_file", json!({ "path": file.to_str().unwrap() }), None).await.unwrap();
            call("write_file", json!({ "path": file.to_str().unwrap(), "contents": "hello" }), None).await.unwrap();
            assert_eq!(call("read_file", json!({ "path": file.to_str().unwrap() }), look).await.unwrap(), json!("hello"));
            assert_eq!(call("is_dir", json!({ "path": root }), look).await.unwrap(), json!(true));
            let tree = call("list_dir_tree", json!({ "path": root }), look).await.unwrap();
            assert_eq!(tree["nodes"][0]["name"], "src");
            let hits = call("search_in_files", json!({ "root": root, "query": "HELLO" }), look).await.unwrap();
            assert_eq!(hits[0]["text"], "hello");
            let to = sub.join("b.ts");
            call("rename_path", json!({ "from": file.to_str().unwrap(), "to": to.to_str().unwrap() }), None).await.unwrap();
            assert!(to.exists() && !file.exists());
            assert!(call("read_file", json!({}), look).await.unwrap_err().contains("missing argument"));
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_view_only_device_reads_only_inside_the_open_folders() {
        let d = scratch("look");
        let open = d.join("open");
        let other = d.join("other");
        std::fs::create_dir_all(open.join("src")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(open.join("src/a.ts"), "inside").unwrap();
        std::fs::write(other.join("secret.txt"), "outside").unwrap();
        // A link inside the open folder that leads out of it.
        std::os::unix::fs::symlink(&other, open.join("way-out")).unwrap();
        let p = |x: &std::path::Path| x.to_str().unwrap().to_string();
        let roots = [p(&open)];

        assert!(in_open_folder(&p(&open), &roots), "the folder itself");
        assert!(in_open_folder(&p(&open.join("src/a.ts")), &roots));
        assert!(in_open_folder(&p(&open.join("src/not-there-yet.ts")), &roots), "a missing file in it");
        assert!(in_open_folder(&p(&open.join("gone/deeper/x.ts")), &roots), "under a missing folder in it");
        for outside in [
            p(&other.join("secret.txt")),
            p(&open.join("../other/secret.txt")),
            p(&open.join("way-out/secret.txt")),
            p(&open.join("way-out")),
            p(&open.join("gone/../../other/secret.txt")),
            format!("{}x", p(&open)),
            p(&d),
            "src/a.ts".to_string(),
            String::new(),
        ] {
            assert!(!in_open_folder(&outside, &roots), "{outside:?} is outside");
        }
        assert!(!in_open_folder(&p(&open.join("src/a.ts")), &[]), "no folder open: nothing");
        assert!(!in_open_folder(&p(&open.join("src/a.ts")), &[String::new()]), "a window without a folder opens nothing");

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let look = Some(&roots[..]);
            let secret = p(&other.join("secret.txt"));
            for (cmd, args) in [
                ("read_file", json!({ "path": secret })),
                ("fs_read_stamped", json!({ "path": secret })),
                ("read_image_data_url", json!({ "path": secret })),
                ("is_dir", json!({ "path": p(&other) })),
                ("is_dir", json!({ "path": p(&d.join("never-was")) })),
                ("list_dir_tree", json!({ "path": p(&other) })),
                ("is_git_repo", json!({ "path": p(&other) })),
                ("search_in_files", json!({ "root": p(&other), "query": "outside" })),
                ("git_head_content", json!({ "root": p(&other), "path": secret })),
                ("git_head_content", json!({ "root": p(&open), "path": secret })),
                ("read_file", json!({ "path": p(&open.join("way-out/secret.txt")) })),
            ] {
                assert_eq!(call(cmd, args.clone(), look).await.unwrap_err(), OUTSIDE, "{cmd} {args}");
            }
            // The same calls from a device that may do everything are answered.
            assert_eq!(call("read_file", json!({ "path": secret }), None).await.unwrap(), json!("outside"));
            // What needs no path stays open to a view-only device.
            assert!(call("default_shell", json!({}), look).await.is_ok());
        });
        assert_eq!(look_only_may("fs_watch", &json!({ "path": p(&other) }), &roots).unwrap_err(), OUTSIDE);
        assert!(look_only_may("fs_watch", &json!({ "path": p(&open) }), &roots).is_ok());
        assert!(look_only_may("fs_watch", &json!({}), &roots).unwrap_err().contains("missing argument"));
        assert!(look_only_may("sys_sample", &json!({}), &[]).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn replies_carry_the_ids_back() {
        let ok: Value = serde_json::from_str(&reply(&json!(7), &json!(3), Ok(json!("x")))).unwrap();
        assert_eq!((ok["ev"].as_str(), ok["rid"].as_i64(), ok["cid"].as_i64(), ok["ok"].as_bool()), (Some("rpc_result"), Some(7), Some(3), Some(true)));
        let err: Value = serde_json::from_str(&reply(&json!(8), &json!(3), Err("boom".into()))).unwrap();
        assert_eq!((err["ok"].as_bool(), err["error"].as_str()), (Some(false), Some("boom")));
    }

    #[test]
    fn noise_is_not_reported_but_head_moves_are() {
        assert!(watch_worthy("/p/src/main.rs"));
        assert!(!watch_worthy("/p/node_modules/x/index.js"));
        assert!(!watch_worthy("/p/target/debug/foo"));
        assert!(watch_worthy("/p/.git/HEAD"));
        assert!(watch_worthy("/p/.git/refs/heads/main"));
        assert!(!watch_worthy("/p/.git/objects/ab/cdef"));
    }
}

