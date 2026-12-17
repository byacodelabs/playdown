//! Keep awake (macOS): hold the Mac out of idle sleep during a long run.
//!
//! An IOKit power assertion, the same thing `caffeinate` takes, without a
//! child process: the system lists it in `pmset -g assertions` as
//! "Playdown: keep awake" and drops it by itself if Playdown quits or
//! crashes, so nothing is left behind. A timer, when set, is a tokio task
//! that ends with the session; a newer session makes an older timer a no-op.
//!
//! Closing the lid still sleeps the Mac (unless it runs on power with an
//! external display): stopping that needs `pmset disablesleep` and an
//! administrator password, which Playdown does not ask for.

use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct KeepAwake {
    pub supported: bool,
    pub on: bool,
    /// The screen is kept on too (otherwise it may dim and sleep as usual).
    pub display: bool,
    /// Unix seconds when it ends by itself; None = until turned off.
    pub until: Option<u64>,
}

struct Active {
    ids: Vec<u32>,
    display: bool,
    until: Option<u64>,
    generation: u64,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
static GENERATION: Mutex<u64> = Mutex::new(0);

const MAX_MINUTES: u32 = 24 * 60;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn snapshot() -> KeepAwake {
    let active = ACTIVE.lock().unwrap();
    KeepAwake {
        supported: cfg!(target_os = "macos"),
        on: active.is_some(),
        display: active.as_ref().is_some_and(|a| a.display),
        until: active.as_ref().and_then(|a| a.until),
    }
}

fn release_all() {
    if let Some(a) = ACTIVE.lock().unwrap().take() {
        for id in a.ids {
            os::release(id);
        }
    }
}

#[tauri::command]
pub fn keep_awake_get() -> KeepAwake {
    snapshot()
}

/// Turn keep awake on (for `minutes`, or until turned off when None) or off.
/// Turning it on again replaces the running session and its timer.
#[tauri::command]
pub fn keep_awake_set(
    app: AppHandle,
    on: bool,
    minutes: Option<u32>,
    display: bool,
) -> Result<KeepAwake, String> {
    release_all();
    if !on {
        return Ok(snapshot());
    }
    if !cfg!(target_os = "macos") {
        return Err("keep awake is available on macOS only".into());
    }
    let mut kinds = vec!["PreventUserIdleSystemSleep"];
    if display {
        kinds.push("PreventUserIdleDisplaySleep");
    }
    let mut ids = Vec::new();
    for kind in kinds {
        match os::take(kind, "Playdown: keep awake") {
            Some(id) => ids.push(id),
            None => {
                ids.into_iter().for_each(os::release);
                return Err("macOS refused the keep-awake request".into());
            }
        }
    }
    let minutes = minutes.map(|m| m.clamp(1, MAX_MINUTES));
    let generation = {
        let mut g = GENERATION.lock().unwrap();
        *g += 1;
        *g
    };
    *ACTIVE.lock().unwrap() = Some(Active {
        ids,
        display,
        until: minutes.map(|m| now_secs() + u64::from(m) * 60),
        generation,
    });
    if let Some(m) = minutes {
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(u64::from(m) * 60)).await;
            let mine = ACTIVE
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|a| a.generation == generation);
            if mine {
                release_all();
                let _ = app.emit("keep-awake://changed", snapshot());
            }
        });
    }
    Ok(snapshot())
}

#[cfg(target_os = "macos")]
mod os {
    use std::ffi::{c_char, c_void, CString};

    type CFStringRef = *const c_void;
    const UTF8: u32 = 0x0800_0100; // kCFStringEncodingUTF8
    const LEVEL_ON: u32 = 255; // kIOPMAssertionLevelOn

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            s: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPMAssertionCreateWithName(
            kind: CFStringRef,
            level: u32,
            name: CFStringRef,
            id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    /// An owned CFString, released on drop.
    struct CfStr(CFStringRef);

    impl CfStr {
        fn new(s: &str) -> Option<Self> {
            let c = CString::new(s).ok()?;
            let r = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) };
            (!r.is_null()).then_some(CfStr(r))
        }
    }

    impl Drop for CfStr {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0) };
        }
    }

    pub fn take(kind: &str, name: &str) -> Option<u32> {
        let (kind, name) = (CfStr::new(kind)?, CfStr::new(name)?);
        let mut id = 0u32;
        let rc = unsafe { IOPMAssertionCreateWithName(kind.0, LEVEL_ON, name.0, &mut id) };
        (rc == 0).then_some(id)
    }

    pub fn release(id: u32) {
        unsafe { IOPMAssertionRelease(id) };
    }
}

#[cfg(not(target_os = "macos"))]
mod os {
    pub fn take(_: &str, _: &str) -> Option<u32> {
        None
    }

    pub fn release(_: u32) {}
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::os;

    /// The assertion shows up in `pmset -g assertions` while held and is gone
    /// after release.
    #[test]
    fn assertion_is_taken_and_released() {
        let listed = || {
            let out = std::process::Command::new("pmset")
                .args(["-g", "assertions"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).contains("Playdown test: keep awake")
        };
        let id = os::take("PreventUserIdleSystemSleep", "Playdown test: keep awake").unwrap();
        assert!(listed());
        os::release(id);
        assert!(!listed());
    }
}
