//! Devolución al sistema de la memoria que glibc conserva tras liberarla.

/// Devuelve al sistema las páginas libres del montón. glibc las guarda para reutilizarlas, y tras
/// un pico (arranque, decodificar una imagen) un proceso en reposo se queda con ellas.
/// Tarda del orden de un milisegundo: llamar tras un pico, nunca por fotograma.
pub fn release_free_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `malloc_trim` es segura entre hilos y no invalida memoria en uso.
    unsafe {
        libc::malloc_trim(0);
    }
}
