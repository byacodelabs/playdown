//! Top processes for the Meters view: the user's own processes ranked by CPU
//! or memory, and a kill for one of them.
//!
//! macOS only, read straight from the kernel (libproc), no `ps` spawned:
//! - memory is the physical footprint, the number Activity Monitor shows;
//! - CPU is the share of one core since the previous reading (so a busy
//!   multi-threaded process can pass 100%), like Activity Monitor.
//!
//! An ordinary user can read only their own processes; system and other
//! users' processes are left out, and they could not be killed from here
//! anyway. Nothing runs between calls: the view polls while it is open.

use serde::Serialize;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ProcRow {
    pub pid: i32,
    /// Seconds since the epoch the process started: with the pid, it names
    /// this exact process, so a kill never lands on a reused pid.
    pub started: u64,
    pub name: String,
    /// The app bundle it belongs to ("Google Chrome"), when inside one.
    pub app: Option<String>,
    /// Share of one core, 0..n (None on the very first reading).
    pub cpu: Option<f64>,
    /// Physical footprint in bytes.
    pub mem: u64,
    /// Playdown itself: no kill button.
    pub own: bool,
}

#[derive(Serialize, Default)]
pub struct TopProcs {
    pub supported: bool,
    pub rows: Vec<ProcRow>,
}

/// Rank by "cpu" or "mem", keep `limit`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn rank(mut rows: Vec<ProcRow>, by: &str, limit: usize) -> Vec<ProcRow> {
    if by == "mem" {
        rows.sort_by_key(|r| std::cmp::Reverse(r.mem));
    } else {
        rows.sort_by(|a, b| {
            b.cpu
                .unwrap_or(0.0)
                .total_cmp(&a.cpu.unwrap_or(0.0))
                .then(b.mem.cmp(&a.mem))
        });
    }
    rows.truncate(limit);
    rows
}

/// "/Applications/Google Chrome.app/Contents/.../Helper" -> "Google Chrome":
/// the outermost bundle, so helpers group under the app people know.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn app_of(path: &str) -> Option<String> {
    let end = path.find(".app/")?;
    let start = path[..end].rfind('/').map_or(0, |i| i + 1);
    Some(path[start..end].to_string()).filter(|s| !s.is_empty())
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::collections::HashMap;
    use std::mem::{size_of, MaybeUninit};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// CPU time per process at the previous reading, keyed by (pid, start).
    struct Prev {
        at: Instant,
        ticks: HashMap<(i32, u64), u64>,
    }
    static PREV: Mutex<Option<Prev>> = Mutex::new(None);
    /// Older than this, the previous reading is no base for a rate: take a
    /// fresh pair instead.
    const STALE: Duration = Duration::from_secs(10);
    /// Shortest span a CPU share is measured over: a reading right after
    /// another (a sort switch just after a poll) would otherwise divide by
    /// a few milliseconds and jump about.
    const MIN_WINDOW: Duration = Duration::from_millis(500);

    struct Sample {
        pid: i32,
        started: u64,
        name: String,
        ticks: u64,
        mem: u64,
    }

    fn c_name(raw: &[libc::c_char]) -> String {
        let bytes: Vec<u8> = raw
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn pids() -> Vec<i32> {
        // SAFETY: a null buffer asks for the count; the second call fills a
        // buffer of the stated size and returns how many it wrote.
        unsafe {
            let n = libc::proc_listallpids(std::ptr::null_mut(), 0);
            if n <= 0 {
                return Vec::new();
            }
            let mut buf = vec![0i32; n as usize + 64];
            let got = libc::proc_listallpids(
                buf.as_mut_ptr().cast(),
                (buf.len() * size_of::<i32>()) as libc::c_int,
            );
            buf.truncate(got.max(0) as usize);
            buf.retain(|&p| p > 0);
            buf
        }
    }

    /// One process of this user, or None (gone, or not ours to read).
    fn sample(pid: i32, uid: libc::uid_t) -> Option<Sample> {
        // SAFETY: each call writes at most the size passed for a struct we
        // own; the result is checked before the struct is read.
        unsafe {
            let mut bsd = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
            let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
            if libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                bsd.as_mut_ptr().cast(),
                size,
            ) != size
            {
                return None;
            }
            let bsd = bsd.assume_init();
            if bsd.pbi_uid != uid {
                return None;
            }
            let mut ru = MaybeUninit::<libc::rusage_info_v2>::zeroed();
            if libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, ru.as_mut_ptr().cast()) != 0 {
                return None;
            }
            let ru = ru.assume_init();
            let name = Some(c_name(&bsd.pbi_name))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| c_name(&bsd.pbi_comm));
            Some(Sample {
                pid,
                started: bsd.pbi_start_tvsec,
                name,
                ticks: ru.ri_user_time + ru.ri_system_time,
                mem: ru.ri_phys_footprint,
            })
        }
    }

    fn read_all() -> (Instant, Vec<Sample>) {
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        let at = Instant::now();
        let all = pids().into_iter().filter_map(|p| sample(p, uid)).collect();
        (at, all)
    }

    /// Nanoseconds per Mach tick (125/3 on Apple silicon, 1 on Intel): the
    /// unit of rusage CPU times. Fixed for the machine, so read once.
    /// libc marks the Mach calls deprecated in favour of the mach2 crate;
    /// one call does not justify a new dependency (as in meters.rs).
    #[allow(deprecated)]
    fn ns_per_tick() -> f64 {
        static NS: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
        *NS.get_or_init(|| {
            let mut tb = libc::mach_timebase_info { numer: 0, denom: 0 };
            // SAFETY: fills the struct we pass.
            unsafe { libc::mach_timebase_info(&mut tb) };
            if tb.denom == 0 {
                1.0
            } else {
                tb.numer as f64 / tb.denom as f64
            }
        })
    }

    fn full_path(pid: i32) -> Option<String> {
        let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: writes at most buf.len() bytes and returns the length.
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
    }

    pub fn top(by: &str, limit: usize) -> TopProcs {
        let mut prev = PREV.lock().unwrap_or_else(|e| e.into_inner());
        if prev.as_ref().is_none_or(|p| p.at.elapsed() > STALE) {
            // No usable base: take one now, so the first answer has numbers.
            let (at, base) = read_all();
            *prev = Some(Prev {
                at,
                ticks: base.iter().map(|s| ((s.pid, s.started), s.ticks)).collect(),
            });
        }
        let age = prev.as_ref().map_or(MIN_WINDOW, |p| p.at.elapsed());
        if age < MIN_WINDOW {
            drop(prev);
            std::thread::sleep(MIN_WINDOW - age);
            prev = PREV.lock().unwrap_or_else(|e| e.into_inner());
        }
        let (at, now) = read_all();
        let base = prev.take();
        let wall_ns = base
            .as_ref()
            .map_or(0.0, |b| at.duration_since(b.at).as_nanos() as f64);
        let tick = ns_per_tick();
        // SAFETY: getpid cannot fail.
        let me = unsafe { libc::getpid() };
        let rows = now
            .iter()
            .map(|s| {
                let cpu = base
                    .as_ref()
                    .and_then(|b| b.ticks.get(&(s.pid, s.started)))
                    .filter(|_| wall_ns > 0.0)
                    .map(|&t0| (s.ticks.saturating_sub(t0) as f64 * tick) / wall_ns);
                ProcRow {
                    pid: s.pid,
                    started: s.started,
                    name: s.name.clone(),
                    app: None,
                    cpu,
                    mem: s.mem,
                    own: s.pid == me,
                }
            })
            .collect();
        *prev = Some(Prev {
            at,
            ticks: now.iter().map(|s| ((s.pid, s.started), s.ticks)).collect(),
        });
        drop(prev);
        let mut rows = rank(rows, by, limit);
        // The full path only for the rows shown: a better name than the
        // kernel's 32 characters, and the app it belongs to.
        for r in &mut rows {
            if let Some(p) = full_path(r.pid) {
                r.app = app_of(&p);
                let exe = last_part(&p);
                if exe.len() > r.name.len() && exe.starts_with(r.name.as_str()) {
                    r.name = exe.to_string();
                }
            }
        }
        TopProcs {
            supported: true,
            rows,
        }
    }

    /// SIGTERM (or SIGKILL with `force`) to one of the user's processes,
    /// after checking it is still the process the row showed.
    pub fn kill(pid: i32, started: u64, force: bool) -> Result<(), String> {
        // SAFETY: getuid/getpid cannot fail.
        let (uid, me) = unsafe { (libc::getuid(), libc::getpid()) };
        if pid <= 1 || pid == me {
            return Err("that process cannot be ended from here".into());
        }
        let s = sample(pid, uid).ok_or("the process has already ended, or is not yours")?;
        if s.started != started {
            return Err("the process has already ended".into());
        }
        let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: plain syscall on a pid checked above.
        if unsafe { libc::kill(pid, sig) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

#[tauri::command]
pub async fn top_processes(by: String, limit: Option<u32>) -> TopProcs {
    let limit = limit.unwrap_or(10).clamp(1, 50) as usize;
    #[cfg(target_os = "macos")]
    {
        tauri::async_runtime::spawn_blocking(move || mac::top(&by, limit))
            .await
            .unwrap_or_default()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (by, limit);
        TopProcs::default()
    }
}

#[tauri::command]
pub fn kill_process(pid: i32, started: u64, force: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        mac::kill(pid, started, force)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (pid, started, force);
        Err("macOS only for now".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: i32, cpu: Option<f64>, mem: u64) -> ProcRow {
        ProcRow {
            pid,
            started: 1,
            name: format!("p{pid}"),
            app: None,
            cpu,
            mem,
            own: false,
        }
    }

    #[test]
    fn ranks_by_cpu_or_memory_and_keeps_the_top() {
        let rows = vec![
            row(1, Some(0.1), 500),
            row(2, Some(2.5), 100),
            row(3, None, 900),
            row(4, Some(0.7), 300),
        ];
        let cpu: Vec<i32> = rank(rows.clone(), "cpu", 3).iter().map(|r| r.pid).collect();
        assert_eq!(cpu, [2, 4, 1]);
        let mem: Vec<i32> = rank(rows, "mem", 2).iter().map(|r| r.pid).collect();
        assert_eq!(mem, [3, 1]);
    }

    #[test]
    fn names_the_outermost_app_bundle() {
        assert_eq!(
            app_of("/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)").as_deref(),
            Some("Google Chrome")
        );
        assert_eq!(app_of("/opt/homebrew/bin/node"), None);
        assert_eq!(last_part("/opt/homebrew/bin/node"), "node");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reads_this_process_and_never_kills_itself() {
        let me = std::process::id() as i32;
        // Busy for a moment so this test process has CPU to report.
        let t = std::time::Instant::now();
        let mut x = 0u64;
        while t.elapsed() < std::time::Duration::from_millis(50) {
            x = x.wrapping_add(1);
        }
        assert!(x > 0);
        let top = mac::top("mem", 50_000);
        assert!(top.supported);
        // Another test may start a process between readings (it has no CPU
        // share yet), so only this one's row is checked for one.
        let mine = top.rows.iter().find(|r| r.pid == me).expect("own row");
        assert!(mine.own && mine.mem > 0 && mine.cpu.is_some());
        assert!(mac::kill(me, 0, false).is_err());
        assert!(mac::kill(1, 0, false).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn kills_only_the_process_it_was_shown() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        let top = mac::top("mem", 50_000);
        let started = top
            .rows
            .iter()
            .find(|r| r.pid == pid)
            .map(|r| r.started)
            .expect("child listed");
        // A wrong start time is a different process: refused.
        assert!(mac::kill(pid, started + 1, false).is_err());
        assert_eq!(mac::kill(pid, started, false), Ok(()));
        let status = child.wait().unwrap();
        assert!(!status.success());
    }
}
