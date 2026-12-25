//! ¿Dibuja la pantalla el procesador en vez de una GPU? Pasa en máquinas virtuales sin 3D.
//!
//! Solo el compositor lo sabe. Lo deja anotado en `XDG_RUNTIME_DIR` antes de abrir su socket, y
//! los demás procesos de la sesión lo leen una vez.

use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

const MARKER: &str = "malus-de-software-rendering";

const UNKNOWN: u8 = 0;
const GPU: u8 = 1;
const SOFTWARE: u8 = 2;

static ACTIVE: AtomicU8 = AtomicU8::new(UNKNOWN);

/// Nombres con los que Mesa y compañía se presentan cuando no hay GPU (`GL_RENDERER`).
pub fn is_software_renderer(gl_renderer: &str) -> bool {
    let name = gl_renderer.to_ascii_lowercase();
    ["llvmpipe", "softpipe", "swrast", "software rasterizer", "swiftshader"]
        .iter()
        .any(|known| name.contains(known))
}

/// Lo llama el compositor en cuanto abre la GPU. Manda sobre lo que [`active`] hubiera leído
/// antes: al cargar su configuración, el compositor ya pregunta sin saber aún la respuesta.
pub fn announce(software: bool) {
    remember(&ACTIVE, software);
    if let Err(err) = write_marker(&crate::wayland::runtime_dir(), software) {
        tracing::warn!("No se pudo anotar si hay GPU: {err}");
    }
}

pub fn active() -> bool {
    recall(&ACTIVE, || read_marker(&crate::wayland::runtime_dir()))
}

fn remember(state: &AtomicU8, software: bool) {
    state.store(if software { SOFTWARE } else { GPU }, Ordering::Relaxed);
}

fn recall(state: &AtomicU8, read: impl FnOnce() -> bool) -> bool {
    if state.load(Ordering::Relaxed) == UNKNOWN {
        let found = if read() { SOFTWARE } else { GPU };
        // Si entretanto llegó el aviso, vale el aviso.
        let _ = state.compare_exchange(UNKNOWN, found, Ordering::Relaxed, Ordering::Relaxed);
    }
    state.load(Ordering::Relaxed) == SOFTWARE
}

fn write_marker(dir: &Path, software: bool) -> std::io::Result<()> {
    let path = dir.join(MARKER);
    if software {
        return std::fs::write(path, "");
    }
    // La carpeta puede sobrevivir a la sesión anterior.
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn read_marker(dir: &Path) -> bool {
    dir.join(MARKER).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_software_renderers_but_not_gpus() {
        assert!(is_software_renderer("llvmpipe (LLVM 21.1.8, 256 bits)"));
        assert!(is_software_renderer("softpipe"));
        for gpu in [
            "AMD Radeon Graphics (radeonsi, renoir, ACO, DRM 3.64, 7.3.10)",
            "Mesa Intel(R) UHD Graphics (JSL)",
            "NVIDIA GeForce RTX 3060/PCIe/SSE2",
            "virgl (AMD Radeon Graphics (radeonsi, renoir))",
        ] {
            assert!(!is_software_renderer(gpu), "{gpu}");
        }
    }

    #[test]
    fn the_announcement_wins_over_an_earlier_read() {
        let state = AtomicU8::new(UNKNOWN);
        assert!(!recall(&state, || false));
        remember(&state, true);
        assert!(recall(&state, || unreachable!("ya se sabe")));
    }

    #[test]
    fn marker_from_a_previous_session_is_cleared() {
        let dir = std::env::temp_dir().join(format!("malus-soft-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!read_marker(&dir));
        write_marker(&dir, true).unwrap();
        assert!(read_marker(&dir));
        write_marker(&dir, false).unwrap();
        assert!(!read_marker(&dir));
        write_marker(&dir, false).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
