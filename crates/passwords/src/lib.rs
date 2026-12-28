//! `passwords-core`: el núcleo de la app Contraseñas (ADR 0020), sin interfaz.
//!
//! - [`model`]: elementos (contraseñas y códigos) y su historial.
//! - [`vault`]: la colección en memoria con Eliminado de 30 días, categorías, búsqueda y orden,
//!   sobre un [`vault::Backend`] intercambiable.
//! - [`secret_service`]: el backend real, el llavero del usuario por `org.freedesktop.secrets`.
//! - [`keyring`]: los secretos propios en ese llavero; también los de Wallet (Ajustes).
//! - [`totp`]: códigos de verificación (RFC 6238) y URIs `otpauth://`.
//! - [`generator`]: contraseñas seguras al estilo de Apple (`abcdef-ghijk1-lmnOpq`).
//! - [`breach`]: contraseñas vulneradas (Have I Been Pwned, k-anonimato).
//! - [`strength`]: contraseñas débiles y reutilizadas.
//! - [`wifi`]: redes guardadas en NetworkManager y su QR para compartir.
//! - [`qr`]: lectura de códigos QR `otpauth://` en imágenes y capturas.

pub mod breach;
pub mod generator;
pub mod keyring;
pub mod model;
pub mod qr;
pub mod secret_service;
pub mod strength;
pub mod totp;
pub mod vault;
pub mod wifi;

/// Segundos desde la época Unix.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Bytes aleatorios del sistema (`getrandom`).
pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::getrandom(&mut buf).expect("el sistema no da números aleatorios");
    buf
}

/// Índice aleatorio uniforme en `0..n` (por rechazo, sin sesgo de módulo).
pub(crate) fn random_index(n: usize) -> usize {
    assert!(n > 0 && n <= u32::MAX as usize);
    let n = n as u32;
    let zone = u32::MAX - (u32::MAX % n);
    loop {
        let v = u32::from_le_bytes(random_bytes::<4>());
        if v < zone {
            return (v % n) as usize;
        }
    }
}
