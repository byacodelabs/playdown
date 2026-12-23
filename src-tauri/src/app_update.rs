//! Settings > General > Updates: is there a newer Playdown, and install it.
//! GitHub is asked only when the user clicks; Playdown checks nothing on its
//! own.
//!
//! On macOS the update is the same install script as `playdown --update`. It
//! swaps the app on disk while this one keeps running, so a restart finishes
//! it. On Linux that script needs sudo, and on Windows there is none: there
//! Settings shows the command or opens the release page instead.

use crate::proc::{failure_text, run, Job};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// `curl | bash` alone would call a failed download a success (bash runs an
/// empty script), hence pipefail.
const INSTALLER: &str = "set -o pipefail; \
    curl -fsSL https://raw.githubusercontent.com/z-alamsyah/playdown/main/install.sh | bash";

static INSTALL: Job = Job::new();
/// Open the app again once this one has cleaned up (see `relaunch`).
static RESTART: AtomicBool = AtomicBool::new(false);

/// How the name of this platform's installer ends in a release.
const FILE: &str = if cfg!(windows) {
    "_x64-setup.exe"
} else if cfg!(target_os = "linux") {
    "_amd64.deb"
} else if cfg!(target_arch = "aarch64") {
    "_aarch64.dmg"
} else {
    "_x64.dmg"
};

/// The newest release of one of our repositories that has a file ending in
/// `file`, as "0.3.0". Not every release is built for every platform, so look
/// further back when the latest has none (the install scripts do the same).
pub(crate) fn latest_release(repo: &str, file: &str) -> Result<String, String> {
    for from in ["/latest", "?per_page=30"] {
        let mut cmd = Command::new("curl");
        cmd.args(["-fsSL", "--max-time", "15", "-H", "Accept: application/vnd.github+json"])
            .arg(format!("https://api.github.com/repos/z-alamsyah/{repo}/releases{from}"));
        let out = run(&mut cmd, Duration::from_secs(20))?;
        if !out.status.success() {
            return Err(failure_text(&out));
        }
        let answer = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        if let Some(version) = newest_with(&answer, file) {
            return Ok(version);
        }
    }
    Err("No recent release has a build for this computer.".into())
}

/// The first release with a file ending in `file`, in GitHub's answer: one
/// release, or a list with the newest first.
fn newest_with(answer: &serde_json::Value, file: &str) -> Option<String> {
    let releases = answer.as_array().map_or(std::slice::from_ref(answer), |list| list.as_slice());
    let has_file = |r: &&serde_json::Value| {
        r["assets"]
            .as_array()
            .is_some_and(|a| a.iter().any(|f| f["name"].as_str().is_some_and(|n| n.ends_with(file))))
    };
    let tag = releases.iter().find(has_file)?["tag_name"].as_str()?;
    Some(tag.trim_start_matches('v').to_string())
}

/// Is version `a` newer than `b`? Dotted numbers compared as numbers
/// ("0.10.0" is newer than "0.9.9"); a leading "v" and anything after "-" or
/// "+" are ignored, and a missing part counts as 0.
pub(crate) fn is_newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        let core = v.trim().trim_start_matches('v').split(['-', '+']).next().unwrap_or("");
        core.split('.').map(|p| p.parse().unwrap_or(0)).collect()
    };
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// The app this process runs from: ".../Playdown.app", on macOS only.
fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let app = exe.parent()?.parent()?.parent()?;
    (cfg!(target_os = "macos") && app.extension()? == "app").then(|| app.to_path_buf())
}

fn bundle() -> Option<PathBuf> {
    bundle_of(&std::env::current_exe().ok()?)
}

/// How this copy can be updated. The script always writes to /Applications,
/// so a copy that runs from anywhere else would not be the one it replaces.
fn way() -> &'static str {
    if bundle().is_some_and(|b| b == Path::new("/Applications/Playdown.app")) {
        "install"
    } else if cfg!(target_os = "linux") {
        "command"
    } else {
        "page"
    }
}

#[derive(serde::Serialize)]
pub struct AppUpdate {
    /// The newest release, as "0.3.0".
    latest: String,
    newer: bool,
    /// "install" (from here), "command" (in a terminal) or "page" (download).
    way: &'static str,
}

#[tauri::command]
pub async fn app_update_check() -> Result<AppUpdate, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let latest = latest_release("playdown", FILE)?;
        let newer = is_newer(&latest, env!("CARGO_PKG_VERSION"));
        Ok(AppUpdate { latest, newer, way: way() })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Install the newest release over this one; Ok = its version. The running
/// app is not touched: it keeps the files it has open until the restart.
#[tauri::command]
pub async fn app_update_install() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let app = bundle().filter(|_| way() == "install").ok_or("This copy can't update itself.")?;
        let mut cmd = Command::new("/bin/bash");
        // The script would open the app; it is already open.
        cmd.args(["-c", INSTALLER]).env("PLAYDOWN_NO_OPEN", "1");
        let out = INSTALL.run(&mut cmd, Duration::from_secs(600))?;
        if !out.status.success() {
            return Err(failure_text(&out));
        }
        // Ask the new app itself: this also shows that it starts.
        let mut ask = Command::new(app.join("Contents/MacOS/playdown"));
        let out = run(ask.arg("--version"), Duration::from_secs(20))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let version = text.trim().trim_start_matches("playdown ").to_string();
        if !is_newer(&version, env!("CARGO_PKG_VERSION")) {
            return Err(format!("The installer finished, but the app is still v{version}."));
        }
        Ok(version)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Quit the normal way (everything Playdown started ends with it) and open
/// the app again.
#[tauri::command]
pub fn app_update_restart(app: tauri::AppHandle) {
    RESTART.store(true, Ordering::Release);
    app.exit(0);
}

/// On quit: stop an install that still runs. The script swaps the app in as
/// its last step, so the one on disk stays whole.
pub fn shutdown() {
    INSTALL.stop();
}

/// The last thing on quit. `open` starts the new app through the system, as a
/// click on its icon does. It would pass its environment on, so it gets none.
pub fn relaunch() {
    if !RESTART.load(Ordering::Acquire) {
        return;
    }
    if let Some(app) = bundle() {
        let _ = Command::new("/usr/bin/open").arg("-n").arg(app).env_clear().spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_versions_compare_as_numbers() {
        assert!(is_newer("0.3.0", "0.2.9"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("0.3.1", "0.3"));
        assert!(!is_newer("0.3.0", "0.3.0"));
        assert!(!is_newer("v0.3.0", "0.3.0"));
        assert!(!is_newer("0.3", "0.3.0"));
        assert!(!is_newer("0.2.9", "0.3.0"));
        assert!(!is_newer("0.3.0-rc.1", "0.3.0"));
    }

    #[test]
    fn skips_releases_without_a_file_for_this_platform() {
        let release = |tag: &str, files: &[&str]| {
            let assets: Vec<_> = files.iter().map(|n| serde_json::json!({ "name": n })).collect();
            serde_json::json!({ "tag_name": tag, "assets": assets })
        };
        let new = release("v0.35.0", &["Playdown_0.35.0_aarch64.dmg", "Playdown_0.35.0_amd64.deb"]);
        let old = release("v0.34.0", &["Playdown_0.34.0_aarch64.dmg", "Playdown_0.34.0_x64.dmg"]);
        assert_eq!(newest_with(&new, "_aarch64.dmg").as_deref(), Some("0.35.0"));
        assert_eq!(newest_with(&new, "_x64.dmg"), None);
        let list = serde_json::json!([new, old]);
        assert_eq!(newest_with(&list, "_aarch64.dmg").as_deref(), Some("0.35.0"));
        assert_eq!(newest_with(&list, "_x64.dmg").as_deref(), Some("0.34.0"));
        assert_eq!(newest_with(&list, "_x64-setup.exe"), None);
        assert_eq!(newest_with(&serde_json::json!({ "message": "Not Found" }), ".dmg"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finds_the_app_it_runs_from() {
        let exe = Path::new("/Applications/Playdown.app/Contents/MacOS/playdown");
        assert_eq!(bundle_of(exe).as_deref(), Some(Path::new("/Applications/Playdown.app")));
        assert_eq!(bundle_of(Path::new("/x/target/debug/playdown")), None);
        assert_eq!(bundle_of(Path::new("/playdown")), None);
    }
}
