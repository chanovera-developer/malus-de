//! Lectura de códigos QR de configuración (`otpauth://`) en una imagen en escala de grises.
//!
//! La interfaz entrega los píxeles (de un archivo o de una captura de pantalla del compositor)
//! y aquí se buscan todos los QR con [`rqrr`]; se devuelve el primero que sea un enlace TOTP
//! válido. Una captura puede contener varios códigos (p. ej. el de la web y otros ajenos).

use crate::totp::Totp;

/// Qué se encontró en la imagen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrResult {
    /// Un enlace `otpauth://totp/…` válido.
    Totp(String),
    /// Había códigos QR, pero ninguno era de configuración TOTP.
    NotTotp,
    /// No se encontró ningún QR legible.
    NoCode,
}

/// Busca un QR de TOTP. `luma(x, y)` da el brillo (0 = negro) de cada píxel.
pub fn scan(width: usize, height: usize, luma: impl FnMut(usize, usize) -> u8) -> QrResult {
    if width == 0 || height == 0 {
        return QrResult::NoCode;
    }
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(width, height, luma);
    let mut found_any = false;
    for grid in img.detect_grids() {
        let Ok((_, content)) = grid.decode() else { continue };
        found_any = true;
        let content = content.trim();
        if content.starts_with("otpauth://") && Totp::parse_uri(content).is_ok() {
            return QrResult::Totp(content.to_string());
        }
    }
    if found_any {
        QrResult::NotTotp
    } else {
        QrResult::NoCode
    }
}

/// Brillo de un píxel RGB(A) empaquetado (Rec. 601), tratando la transparencia como blanco.
pub fn luma_of(px: &[u8]) -> u8 {
    let (r, g, b) = (px[0] as u32, px[1] as u32, px[2] as u32);
    let y = (299 * r + 587 * g + 114 * b) / 1000;
    match px.get(3) {
        Some(&a) => ((y * a as u32 + 255 * (255 - a as u32)) / 255) as u8,
        None => y as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qrcode::{Color, QrCode};

    /// Dibuja `text` como QR con margen blanco, `scale` píxeles por módulo, en una imagen
    /// `extra` píxeles más ancha (para simular una captura con otras cosas alrededor).
    fn render(text: &str, scale: usize, extra: usize) -> (usize, usize, Vec<u8>) {
        let code = QrCode::new(text.as_bytes()).unwrap();
        let modules = code.width();
        let colors = code.to_colors();
        let quiet = 4;
        let side = (modules + 2 * quiet) * scale;
        let (w, h) = (side + extra, side);
        let mut px = vec![255u8; w * h];
        for y in 0..modules {
            for x in 0..modules {
                if colors[y * modules + x] == Color::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            px[((y + quiet) * scale + dy) * w + extra + (x + quiet) * scale + dx] = 0;
                        }
                    }
                }
            }
        }
        (w, h, px)
    }

    #[test]
    fn totp_qr_is_read() {
        let uri = "otpauth://totp/Example:ana@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Example";
        let (w, h, px) = render(uri, 4, 300);
        assert_eq!(scan(w, h, |x, y| px[y * w + x]), QrResult::Totp(uri.to_string()));
    }

    #[test]
    fn other_qr_and_blank_images_are_told_apart() {
        let (w, h, px) = render("https://example.com", 4, 0);
        assert_eq!(scan(w, h, |x, y| px[y * w + x]), QrResult::NotTotp);
        assert_eq!(scan(64, 64, |_, _| 255), QrResult::NoCode);
        assert_eq!(scan(0, 0, |_, _| 255), QrResult::NoCode);
    }

    #[test]
    fn transparent_pixels_count_as_white() {
        assert_eq!(luma_of(&[0, 0, 0, 0]), 255);
        assert_eq!(luma_of(&[0, 0, 0, 255]), 0);
        assert_eq!(luma_of(&[255, 255, 255]), 255);
    }
}
