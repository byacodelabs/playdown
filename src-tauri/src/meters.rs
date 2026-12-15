//! CPU and memory readings for the Meters panel.
//!
//! No thread and no history: the frontend asks while a meter is on screen,
//! and each answer is computed from the previous one (CPU needs two readings).
//! A value the OS would not give is `None`, so the UI says "n/a" instead of 0.

use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Serialize, Clone, Debug, Default)]
pub struct SysSample {
    /// Share of CPU time spent busy since the previous reading, 0.0-1.0.
    pub cpu_busy: Option<f32>,
    pub cores: u32,
    pub mem_total: Option<u64>,
    pub mem_used: Option<u64>,
    /// "normal" | "warn" | "critical" (macOS only).
    pub pressure: Option<&'static str>,
}

/// Cumulative CPU ticks: busy and total (busy + idle).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ticks {
    busy: u64,
    total: u64,
}

/// Busy share between two readings. `None` when a counter went backwards
/// (macOS counters are 32-bit and wrap) or no time passed.
fn busy_fraction(prev: Ticks, cur: Ticks) -> Option<f32> {
    if cur.total <= prev.total || cur.busy < prev.busy {
        return None;
    }
    let busy = (cur.busy - prev.busy) as f64;
    let total = (cur.total - prev.total) as f64;
    Some((busy / total).clamp(0.0, 1.0) as f32)
}

struct Last {
    ticks: Option<Ticks>,
    at: Instant,
    sample: SysSample,
}

static LAST: Mutex<Option<Last>> = Mutex::new(None);

/// Readings closer together than this are noise, and several windows may
/// ask at once: they share the last answer.
const MIN_GAP: Duration = Duration::from_millis(250);

#[tauri::command]
pub fn sys_sample() -> SysSample {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(l) = last.as_ref() {
        if l.at.elapsed() < MIN_GAP {
            return l.sample.clone();
        }
    }
    let ticks = os::cpu_ticks();
    let cpu_busy = match (last.as_ref().and_then(|l| l.ticks), ticks) {
        (Some(p), Some(c)) => busy_fraction(p, c),
        _ => None,
    };
    let (mem_total, mem_used) = os::memory();
    let sample = SysSample {
        cpu_busy,
        cores: std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(0),
        mem_total,
        mem_used,
        pressure: os::pressure(),
    };
    *last = Some(Last {
        ticks,
        at: Instant::now(),
        sample: sample.clone(),
    });
    sample
}

/// Activity Monitor's "Memory Used": app memory (anonymous pages that are not
/// purgeable) + wired + compressed. File cache is not counted as used.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
fn mac_used_pages(internal: u64, purgeable: u64, wired: u64, compressed: u64) -> u64 {
    internal.saturating_sub(purgeable) + wired + compressed
}

/// First line of /proc/stat: "cpu  user nice system idle iowait irq softirq steal ...".
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
fn parse_proc_stat(text: &str) -> Option<Ticks> {
    let line = text.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .map_while(|s| s.parse().ok())
        .collect();
    if v.len() < 4 {
        return None;
    }
    // Guest time is already inside user and nice, so only the first 8 count.
    let total: u64 = v.iter().take(8).sum();
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some(Ticks {
        busy: total.saturating_sub(idle),
        total,
    })
}

/// /proc/meminfo: (MemTotal, MemTotal - MemAvailable) in bytes.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
fn parse_meminfo(text: &str) -> (Option<u64>, Option<u64>) {
    let field = |name: &str| {
        text.lines()
            .find_map(|l| {
                l.strip_prefix(name)?
                    .trim()
                    .strip_suffix("kB")?
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .map(|kb| kb * 1024)
    };
    let total = field("MemTotal:");
    let used = match (total, field("MemAvailable:")) {
        (Some(t), Some(a)) => Some(t.saturating_sub(a)),
        _ => None,
    };
    (total, used)
}

#[cfg(target_os = "macos")]
mod os {
    use super::{mac_used_pages, Ticks};
    use std::sync::OnceLock;

    /// mach_host_self() hands out a new port reference on every call; asking
    /// once keeps the count from growing for the life of the app.
    #[allow(deprecated)]
    fn host() -> libc::mach_port_t {
        static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
        *HOST.get_or_init(|| unsafe { libc::mach_host_self() })
    }

    pub fn cpu_ticks() -> Option<Ticks> {
        let mut info = libc::host_cpu_load_info {
            cpu_ticks: [0; libc::CPU_STATE_MAX as usize],
        };
        let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
        let rc = unsafe {
            libc::host_statistics(
                host(),
                libc::HOST_CPU_LOAD_INFO,
                &mut info as *mut _ as libc::host_info_t,
                &mut count,
            )
        };
        if rc != libc::KERN_SUCCESS {
            return None;
        }
        let t = info.cpu_ticks.map(u64::from);
        let busy = t[libc::CPU_STATE_USER as usize]
            + t[libc::CPU_STATE_SYSTEM as usize]
            + t[libc::CPU_STATE_NICE as usize];
        Some(Ticks {
            busy,
            total: busy + t[libc::CPU_STATE_IDLE as usize],
        })
    }

    fn sysctl<T: Copy + Default>(name: &std::ffi::CStr) -> Option<T> {
        let mut v = T::default();
        let mut len = std::mem::size_of::<T>();
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                &mut v as *mut T as *mut _,
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (rc == 0 && len == std::mem::size_of::<T>()).then_some(v)
    }

    #[allow(deprecated)]
    pub fn memory() -> (Option<u64>, Option<u64>) {
        let total = sysctl::<u64>(c"hw.memsize");
        let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let rc = unsafe {
            libc::host_statistics64(
                host(),
                libc::HOST_VM_INFO64,
                &mut vm as *mut _ as libc::host_info64_t,
                &mut count,
            )
        };
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if rc != libc::KERN_SUCCESS || page <= 0 {
            return (total, None);
        }
        let pages = mac_used_pages(
            u64::from(vm.internal_page_count),
            u64::from(vm.purgeable_count),
            u64::from(vm.wire_count),
            u64::from(vm.compressor_page_count),
        );
        (total, Some(pages * page as u64))
    }

    pub fn pressure() -> Option<&'static str> {
        match sysctl::<i32>(c"kern.memorystatus_vm_pressure_level")? {
            1 => Some("normal"),
            2 => Some("warn"),
            4 => Some("critical"),
            _ => None,
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    use super::{parse_meminfo, parse_proc_stat, Ticks};

    pub fn cpu_ticks() -> Option<Ticks> {
        parse_proc_stat(&std::fs::read_to_string("/proc/stat").ok()?)
    }

    pub fn memory() -> (Option<u64>, Option<u64>) {
        std::fs::read_to_string("/proc/meminfo")
            .map(|t| parse_meminfo(&t))
            .unwrap_or((None, None))
    }

    pub fn pressure() -> Option<&'static str> {
        None
    }
}

/// Windows and others: not measured yet, so every value is unknown.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod os {
    use super::Ticks;

    pub fn cpu_ticks() -> Option<Ticks> {
        None
    }

    pub fn memory() -> (Option<u64>, Option<u64>) {
        (None, None)
    }

    pub fn pressure() -> Option<&'static str> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_share_between_readings() {
        let a = Ticks {
            busy: 100,
            total: 400,
        };
        let b = Ticks {
            busy: 150,
            total: 600,
        };
        assert_eq!(busy_fraction(a, b), Some(0.25));
    }

    #[test]
    fn counter_going_back_or_standing_still_is_unknown() {
        let a = Ticks {
            busy: 100,
            total: 400,
        };
        assert_eq!(
            busy_fraction(
                a,
                Ticks {
                    busy: 90,
                    total: 500
                }
            ),
            None
        );
        assert_eq!(
            busy_fraction(
                a,
                Ticks {
                    busy: 100,
                    total: 400
                }
            ),
            None
        );
        assert_eq!(
            busy_fraction(
                a,
                Ticks {
                    busy: 100,
                    total: 300
                }
            ),
            None
        );
    }

    #[test]
    fn proc_stat_counts_iowait_as_idle() {
        let text = "cpu  100 20 30 800 50 0 0 0 0 0\ncpu0 1 2 3 4\nintr 1\n";
        assert_eq!(
            parse_proc_stat(text),
            Some(Ticks {
                busy: 150,
                total: 1000
            })
        );
        assert_eq!(parse_proc_stat("cpu  1 2\n"), None);
        assert_eq!(parse_proc_stat("intr 1\n"), None);
    }

    #[test]
    fn meminfo_uses_available() {
        let text = "MemTotal:       16000 kB\nMemFree:          500 kB\nMemAvailable:    4000 kB\n";
        assert_eq!(
            parse_meminfo(text),
            (Some(16000 * 1024), Some(12000 * 1024))
        );
        assert_eq!(parse_meminfo("MemTotal: 10 kB\n"), (Some(10 * 1024), None));
        assert_eq!(parse_meminfo(""), (None, None));
    }

    #[test]
    fn mac_used_never_underflows() {
        assert_eq!(mac_used_pages(100, 20, 30, 40), 150);
        assert_eq!(mac_used_pages(10, 20, 30, 40), 70);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn live_sample_is_sane() {
        let _ = sys_sample();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let s = sys_sample();
        assert!(s.cores > 0);
        let total = s.mem_total.expect("hw.memsize");
        assert!(total > 1 << 30);
        let used = s.mem_used.expect("vm statistics");
        assert!(used > 0 && used <= total, "used {used} total {total}");
        let cpu = s.cpu_busy.expect("cpu share after two readings");
        assert!((0.0..=1.0).contains(&cpu));
        assert!(s.pressure.is_some());
    }
}
