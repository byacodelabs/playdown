mod alerts;
mod http;
mod link;
mod monitor;
mod platform;
mod pair;
mod store;

use serde_json::Value;
use std::sync::Mutex;
use tauri::{ipc::Channel, Manager, State};

struct Core {
    prefs: std::sync::Arc<Mutex<alerts::Prefs>>,
    prefs_path: Option<std::path::PathBuf>,
    monitors: monitor::Monitors,
    /// A notification tap that arrived before the page asked (cold start).
    open_req: Mutex<Option<Value>>,
    store: std::sync::Arc<store::Store>,
    links: link::Links,
    pairing: Mutex<Option<http::Cancel>>,
}

#[tauri::command]
fn computers_list(core: State<Core>) -> Vec<store::ComputerView> {
    core.store.list()
}

#[tauri::command]
fn computer_forget(core: State<Core>, id: String) -> Result<(), String> {
    core.store.forget(&id)?;
    core.monitors.reconcile(&core.store, &core.prefs);
    Ok(())
}

/// Pair with a computer. `addrs` come from the QR (Tailscale first) or were typed.
/// Progress goes to `on_event`: `{stage:"waiting", confirm, addr, computerName, kind}`.
/// Errors are short codes the page turns into words.
#[tauri::command]
async fn computer_pair(
    core: State<'_, Core>,
    addrs: Vec<String>,
    code: String,
    device_name: String,
    on_event: Channel<Value>,
) -> Result<store::ComputerView, String> {
    if code.len() > 32 || device_name.len() > 200 {
        return Err("bad_request".into());
    }
    let cancel = http::Cancel::default();
    *core.pairing.lock().unwrap() = Some(cancel.clone());
    let store = core.store.clone();
    // Blocking socket work belongs off the async runtime.
    let r = tauri::async_runtime::spawn_blocking(move || {
        pair::pair(&store, addrs, &code, &device_name, "android", &cancel, &|v| {
            let _ = on_event.send(v);
        })
    })
    .await
    .map_err(|e| e.to_string())?;
    *core.pairing.lock().unwrap() = None;
    if r.is_ok() {
        core.monitors.reconcile(&core.store, &core.prefs);
    }
    r
}

#[tauri::command]
fn computer_pair_cancel(core: State<Core>) {
    if let Some(c) = core.pairing.lock().unwrap().take() {
        c.cancel();
    }
}

/// Open the live link to a paired computer; returns `{handle, addr}`.
#[tauri::command]
async fn link_open(core: State<'_, Core>, id: String, on_event: Channel<Value>) -> Result<Value, String> {
    let o = core.links.open(&core.store, &id, move |v| {
        let _ = on_event.send(v);
    })
    .await?;
    Ok(serde_json::json!({ "handle": o.handle, "addr": o.addr }))
}

#[tauri::command]
fn link_send(core: State<Core>, handle: u32, text: String) -> Result<(), String> {
    core.links.send(handle, text)
}

#[tauri::command]
fn link_close(core: State<Core>, handle: u32) {
    core.links.close(handle)
}

static APP: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

/// Allow / Deny pressed on a notification (called from Kotlin).
pub fn on_action(computer: String, session: String, req: String, act: String) {
    if let Some(app) = APP.get() {
        let core = app.state::<Core>();
        let ok = core.monitors.action(&computer, &session, &req, &act);
        if ok {
            platform::cancel(&monitor::notification_key(&computer, &session));
        }
    }
}

/// A notification was tapped: remember it for the page and tell it if it is up.
pub fn on_open(computer: String, ws: String, session: String) {
    use tauri::Emitter;
    if let Some(app) = APP.get() {
        let v = serde_json::json!({ "computer": computer, "ws": ws, "session": session });
        *app.state::<Core>().open_req.lock().unwrap() = Some(v.clone());
        let _ = app.emit("notify-open", v);
    }
}

#[tauri::command]
fn open_request_take(core: State<Core>) -> Option<Value> {
    core.open_req.lock().unwrap().take()
}

#[tauri::command]
fn notify_get(core: State<Core>) -> Value {
    serde_json::json!({
        "prefs": *core.prefs.lock().unwrap(),
        "canNotify": platform::can_notify(),
        "batteryOk": platform::battery_unrestricted(),
        "monitors": core.monitors.statuses(),
    })
}

#[tauri::command]
fn notify_set(core: State<Core>, prefs: alerts::Prefs) -> Result<(), String> {
    if prefs.muted.len() > 200 || prefs.muted.iter().any(|m| m.len() > 4096) {
        return Err("bad_request".into());
    }
    *core.prefs.lock().unwrap() = prefs.clone();
    if let Some(p) = &core.prefs_path {
        let _ = std::fs::write(p, serde_json::to_string_pretty(&prefs).unwrap_or_default());
    }
    if prefs.keep_connected {
        core.monitors.reconcile(&core.store, &core.prefs);
    } else {
        core.monitors.stop_all();
    }
    Ok(())
}

/// Colour the status and navigation bars like the page (`#rrggbb`).
#[tauri::command]
fn system_bars(color: String, light: bool) -> Result<(), String> {
    let h = color.trim().trim_start_matches('#');
    if h.len() != 6 {
        return Err("bad_request".into());
    }
    let rgb = u32::from_str_radix(h, 16).map_err(|_| "bad_request".to_string())?;
    platform::bars((0xff00_0000u32 | rgb) as i32, light);
    Ok(())
}

#[tauri::command]
fn notify_request_permission() {
    platform::request_notify();
}

#[tauri::command]
fn notify_battery_settings() {
    platform::battery_settings();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let b = tauri::Builder::default();
    #[cfg(mobile)]
    let b = b.plugin(tauri_plugin_barcode_scanner::init());
    #[cfg(mobile)]
    let b = b.plugin(tauri_plugin_opener::init());
    b.setup(|app| {
        let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
        let prefs_path = dir.join("prefs.json");
        let prefs: alerts::Prefs = std::fs::read_to_string(&prefs_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        platform::init();
        let _ = APP.set(app.handle().clone());
        app.manage(Core {
            prefs: std::sync::Arc::new(Mutex::new(prefs)),
            prefs_path: Some(prefs_path),
            monitors: monitor::Monitors::default(),
            open_req: Mutex::new(None),
            store: std::sync::Arc::new(store::Store::load_with(Some(dir.join("computers.json")), store::Sealer { seal: platform::seal, unseal: platform::unseal })),
            links: link::Links::default(),
            pairing: Mutex::new(None),
        });
        let core = app.state::<Core>();
        core.monitors.reconcile(&core.store, &core.prefs);
        Ok(())
    })
    .invoke_handler(tauri::generate_handler![
        computers_list,
        computer_forget,
        computer_pair,
        computer_pair_cancel,
        link_open,
        link_send,
        link_close,
        open_request_take,
        notify_get,
        notify_set,
        system_bars,
        notify_request_permission,
        notify_battery_settings
    ])
    .run(tauri::generate_context!())
    .expect("error while running Playdown mobile");
}
