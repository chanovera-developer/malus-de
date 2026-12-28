//! Uso del procesador, la memoria y el disco.

use std::sync::Mutex;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Load {
    /// De `0` a `1`.
    pub cpu: f64,
    pub memory: f64,
    pub disk: f64,
    /// Bytes usados y totales.
    pub memory_bytes: (u64, u64),
    pub disk_bytes: (u64, u64),
}

/// (ocupado, total) de la lectura anterior de `/proc/stat`.
static LAST_CPU: Mutex<Option<(u64, u64)>> = Mutex::new(None);

pub fn read() -> Load {
    let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    let now = cpu_times(&stat);
    let last = LAST_CPU.lock().ok().and_then(|mut l| std::mem::replace(&mut *l, now));
    let cpu = match (last, now) {
        (Some(a), Some(b)) => busy_between(a, b),
        // La primera vez: la media desde el arranque.
        (None, Some(b)) => busy_between((0, 0), b),
        _ => 0.0,
    };
    let memory_bytes = memory(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default());
    let disk_bytes = disk("/");
    let part = |(used, total): (u64, u64)| if total == 0 { 0.0 } else { used as f64 / total as f64 };
    Load { cpu, memory: part(memory_bytes), disk: part(disk_bytes), memory_bytes, disk_bytes }
}

fn cpu_times(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line.split_whitespace().skip(1).take(8).filter_map(|n| n.parse().ok()).collect();
    let total: u64 = v.iter().sum();
    let idle = v.get(3)? + v.get(4).copied().unwrap_or(0);
    Some((total.checked_sub(idle)?, total))
}

fn busy_between(a: (u64, u64), b: (u64, u64)) -> f64 {
    let total = b.1.saturating_sub(a.1);
    if total == 0 {
        return 0.0;
    }
    (b.0.saturating_sub(a.0) as f64 / total as f64).clamp(0.0, 1.0)
}

/// Usada y total, en bytes. La caché que el núcleo puede soltar no cuenta como usada.
fn memory(info: &str) -> (u64, u64) {
    let get = |key: &str| {
        let line = info.lines().find(|l| l.starts_with(key))?;
        line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb * 1024)
    };
    let total = get("MemTotal:").unwrap_or(0);
    (total.saturating_sub(get("MemAvailable:").unwrap_or(total)), total)
}

fn disk(path: &str) -> (u64, u64) {
    let Ok(path) = std::ffi::CString::new(path) else { return (0, 0) };
    // SAFETY: `path` acaba en cero y `s` es un `statvfs` válido que rellena la llamada.
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(path.as_ptr(), &mut s) != 0 {
            return (0, 0);
        }
        let total = s.f_blocks * s.f_frsize;
        (total.saturating_sub(s.f_bavail * s.f_frsize), total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_is_what_changed_between_two_readings() {
        let a = cpu_times("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 1 1 1 1").unwrap();
        assert_eq!(a, (200, 1000));
        assert_eq!(busy_between(a, (250, 1100)), 0.5);
        assert_eq!(busy_between(a, a), 0.0);
        assert_eq!(cpu_times("nada"), None);
    }

    #[test]
    fn memory_that_can_be_freed_is_not_in_use() {
        let info = "MemTotal:       1000 kB\nMemFree: 10 kB\nMemAvailable:    400 kB\n";
        assert_eq!(memory(info), (600 * 1024, 1000 * 1024));
        assert_eq!(memory(""), (0, 0));
        assert!(disk("/").1 > 0);
    }
}
