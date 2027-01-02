//! Perfil de memoria del equipo, ajuste del asignador `glibc` y devolución de páginas libres
//! al sistema (ADR 0030).

use std::sync::OnceLock;
use std::time::Duration;

/// Nivel de presión de memoria del equipo según RAM total física.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryTier {
    /// Equipos con ≤ 8 GiB de RAM física (p. ej. Apple Silicon 8 GB unificados o portátiles modestos).
    Tight,
    /// Equipos con > 8 GiB de RAM física.
    Standard,
}

/// Características de memoria detectadas una vez por proceso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryProfile {
    pub total_ram_mib: u64,
    pub page_size_bytes: usize,
    pub tier: MemoryTier,
}

const TIGHT_RAM_THRESHOLD_MIB: u64 = 8_192;
const PAGE_16K: usize = 16_384;

static PROFILE: OnceLock<MemoryProfile> = OnceLock::new();

impl MemoryProfile {
    /// Devuelve el perfil detectado del sistema (cacheado una sola vez por proceso).
    pub fn current() -> Self {
        *PROFILE.get_or_init(Self::detect)
    }

    fn detect() -> Self {
        let total_ram_mib = read_total_ram_mib().unwrap_or(16_384);
        let page_size_bytes = detect_page_size();
        Self::from_metrics(total_ram_mib, page_size_bytes)
    }

    pub const fn from_metrics(total_ram_mib: u64, page_size_bytes: usize) -> Self {
        let tier = if total_ram_mib <= TIGHT_RAM_THRESHOLD_MIB {
            MemoryTier::Tight
        } else {
            MemoryTier::Standard
        };
        Self {
            total_ram_mib,
            page_size_bytes,
            tier,
        }
    }

    pub const fn is_tight(self) -> bool {
        matches!(self.tier, MemoryTier::Tight)
    }

    pub const fn is_large_page(self) -> bool {
        self.page_size_bytes >= PAGE_16K
    }

    /// Máximo de arenas `glibc` para demonios/shell/compositor de Malus DE.
    pub const fn arena_max(self) -> i32 {
        2
    }

    /// Umbral (bytes) a partir del cual `glibc` usa `mmap()` y devuelve memoria al instante con
    /// `munmap()` al liberarse (imágenes, miniaturas, `Pixbuf`, buffers temporales).
    pub const fn mmap_threshold(self) -> i32 {
        if self.is_tight() || self.is_large_page() {
            128 * 1024
        } else {
            256 * 1024
        }
    }

    /// Umbral (bytes) a partir del cual `glibc` recorta la cima del heap hacia el kernel.
    pub const fn trim_threshold(self) -> i32 {
        128 * 1024
    }

    /// Tope de píxeles que puede retener `glass_cache` por pantalla.
    pub const fn glass_cache_budget_pixels(self, screen_pixels: i64) -> i64 {
        if self.is_tight() {
            screen_pixels / 2
        } else {
            screen_pixels
        }
    }

    /// Intervalo recomendado para la devolución ociosa de páginas libres del montón.
    pub const fn idle_trim_interval(self) -> Duration {
        if self.is_tight() || self.is_large_page() {
            Duration::from_secs(45)
        } else {
            Duration::from_secs(90)
        }
    }

    /// Capacidad acotada para cachés LRU de miniaturas/iconos según presión de memoria.
    pub const fn thumb_cache_capacity(self, standard_entries: usize) -> usize {
        if self.is_tight() {
            let reduced = standard_entries / 3;
            if reduced < 32 {
                32
            } else {
                reduced
            }
        } else {
            standard_entries
        }
    }

    /// Número de hilos decodificadores de miniaturas en segundo plano.
    pub const fn thumb_worker_threads(self, standard_threads: usize) -> usize {
        if self.is_tight() {
            1
        } else if standard_threads == 0 {
            1
        } else {
            standard_threads
        }
    }
}

fn detect_page_size() -> usize {
    #[cfg(unix)]
    {
        // SAFETY: `sysconf(_SC_PAGESIZE)` es thread-safe y sin efectos secundarios.
        let sz = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if sz > 0 {
            return sz as usize;
        }
    }
    4096
}

fn read_total_ram_mib() -> Option<u64> {
    let raw = std::fs::read_to_string("/proc/meminfo").ok()?;
    parse_meminfo_total_mib(&raw)
}

pub fn parse_meminfo_total_mib(meminfo: &str) -> Option<u64> {
    for line in meminfo.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

/// Configura `glibc malloc` para minimizar la fragmentación por arenas (especialmente crítica
/// en sistemas con páginas de 16 KiB y procesos multihilo como `malus-de-shell` o el compositor)
/// y devolver bloques grandes al kernel en cuanto se liberan.
///
/// Debe llamarse lo antes posible al arrancar `main()`, antes de crear hilos secundarios.
pub fn configure_allocator() -> MemoryProfile {
    let profile = MemoryProfile::current();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `mallopt` acepta parámetros enteros válidos de glibc y es seguro al inicio del proceso.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, profile.arena_max());
        libc::mallopt(libc::M_MMAP_THRESHOLD, profile.mmap_threshold());
        libc::mallopt(libc::M_TRIM_THRESHOLD, profile.trim_threshold());
    }
    profile
}

/// Devuelve al sistema las páginas libres del montón. glibc las guarda para reutilizarlas, y tras
/// un pico (arranque, decodificar una imagen) un proceso en reposo se queda con ellas.
/// Tarda del orden de un milisegundo: llamar tras un pico o en reposo, nunca por fotograma.
pub fn release_free_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `malloc_trim` es segura entre hilos y no invalida memoria en uso.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_memtotal_from_proc_meminfo() {
        let sample = "MemTotal:        7676480 kB\nMemFree:         3165680 kB\n";
        assert_eq!(parse_meminfo_total_mib(sample), Some(7496));
    }

    #[test]
    fn tight_16k_profile_uses_stricter_thresholds_and_half_glass_budget() {
        let p = MemoryProfile::from_metrics(7496, 16_384);
        assert!(p.is_tight());
        assert!(p.is_large_page());
        assert_eq!(p.arena_max(), 2);
        assert_eq!(p.mmap_threshold(), 128 * 1024);
        assert_eq!(p.glass_cache_budget_pixels(2560 * 1600), (2560 * 1600) / 2);
        assert_eq!(p.idle_trim_interval(), Duration::from_secs(45));
        assert_eq!(p.thumb_cache_capacity(384), 128);
        assert_eq!(p.thumb_cache_capacity(256), 85);
        assert_eq!(p.thumb_worker_threads(2), 1);

        let std_p = MemoryProfile::from_metrics(16_384, 4096);
        assert_eq!(std_p.thumb_cache_capacity(384), 384);
        assert_eq!(std_p.thumb_worker_threads(2), 2);
    }

    #[test]
    fn standard_4k_profile_keeps_full_glass_budget() {
        let p = MemoryProfile::from_metrics(16_384, 4_096);
        assert!(!p.is_tight());
        assert!(!p.is_large_page());
        assert_eq!(p.mmap_threshold(), 256 * 1024);
        assert_eq!(p.glass_cache_budget_pixels(3840 * 2160), 3840 * 2160);
        assert_eq!(p.idle_trim_interval(), Duration::from_secs(90));
    }
}
