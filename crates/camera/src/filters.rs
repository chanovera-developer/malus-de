//! Filtros de color en tiempo real y volteo horizontal (espejo) sobre búferes RGB24.
//!
//! Se ejecutan en el hilo de captura con aritmética entera para evitar reiniciar `ffmpeg` al
//! cambiar de filtro o activar el espejo.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum ColorFilter {
    #[default]
    Normal = 0,
    Warm = 1,
    Cool = 2,
    Mono = 3,
    Sepia = 4,
    Vivid = 5,
    Noir = 6,
}

impl ColorFilter {
    pub const ALL: &'static [ColorFilter] = &[
        ColorFilter::Normal,
        ColorFilter::Warm,
        ColorFilter::Cool,
        ColorFilter::Vivid,
        ColorFilter::Mono,
        ColorFilter::Sepia,
        ColorFilter::Noir,
    ];

    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Warm,
            2 => Self::Cool,
            3 => Self::Mono,
            4 => Self::Sepia,
            5 => Self::Vivid,
            6 => Self::Noir,
            _ => Self::Normal,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Normal => "camera.filter_normal",
            Self::Warm => "camera.filter_warm",
            Self::Cool => "camera.filter_cool",
            Self::Mono => "camera.filter_mono",
            Self::Sepia => "camera.filter_sepia",
            Self::Vivid => "camera.filter_vivid",
            Self::Noir => "camera.filter_noir",
        }
    }

    /// Color representativo del punto de muestra en la barra de filtros.
    pub const fn swatch_hex(self) -> &'static str {
        match self {
            Self::Normal => "#E2E8F0",
            Self::Warm => "#F59E0B",
            Self::Cool => "#38BDF8",
            Self::Vivid => "#F43F5E",
            Self::Mono => "#94A3B8",
            Self::Sepia => "#C08457",
            Self::Noir => "#334155",
        }
    }
}

#[inline(always)]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Aplica espejo horizontal y filtro de color en el sitio sobre un fotograma RGB24.
pub fn apply_frame_transforms(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    mirror: bool,
    filter: ColorFilter,
) {
    let row_bytes = width.saturating_mul(3);
    if row_bytes == 0 || rgb.len() < row_bytes.saturating_mul(height) {
        return;
    }

    if mirror {
        for y in 0..height {
            let row = &mut rgb[y * row_bytes..(y + 1) * row_bytes];
            let half = width / 2;
            for x in 0..half {
                let left = x * 3;
                let right = (width - 1 - x) * 3;
                row.swap(left, right);
                row.swap(left + 1, right + 1);
                row.swap(left + 2, right + 2);
            }
        }
    }

    match filter {
        ColorFilter::Normal => {}
        ColorFilter::Warm => {
            for px in rgb.chunks_exact_mut(3) {
                px[0] = clamp_u8((px[0] as i32 * 282) >> 8);
                px[1] = clamp_u8((px[1] as i32 * 264) >> 8);
                px[2] = clamp_u8((px[2] as i32 * 224) >> 8);
            }
        }
        ColorFilter::Cool => {
            for px in rgb.chunks_exact_mut(3) {
                px[0] = clamp_u8((px[0] as i32 * 226) >> 8);
                px[1] = clamp_u8((px[1] as i32 * 252) >> 8);
                px[2] = clamp_u8((px[2] as i32 * 286) >> 8);
            }
        }
        ColorFilter::Mono => {
            for px in rgb.chunks_exact_mut(3) {
                let y = (px[0] as u32 * 77 + px[1] as u32 * 150 + px[2] as u32 * 29) >> 8;
                let v = y as u8;
                px[0] = v;
                px[1] = v;
                px[2] = v;
            }
        }
        ColorFilter::Sepia => {
            for px in rgb.chunks_exact_mut(3) {
                let r = px[0] as i32;
                let g = px[1] as i32;
                let b = px[2] as i32;
                px[0] = clamp_u8((r * 101 + g * 197 + b * 48) >> 8);
                px[1] = clamp_u8((r * 89 + g * 176 + b * 43) >> 8);
                px[2] = clamp_u8((r * 70 + g * 137 + b * 34) >> 8);
            }
        }
        ColorFilter::Vivid => {
            for px in rgb.chunks_exact_mut(3) {
                let r = px[0] as i32;
                let g = px[1] as i32;
                let b = px[2] as i32;
                let avg = (r + g + b) / 3;
                // Aumento de saturación (~1.35x) y ligero contraste.
                let nr = avg + (((r - avg) * 346) >> 8);
                let ng = avg + (((g - avg) * 346) >> 8);
                let nb = avg + (((b - avg) * 346) >> 8);
                px[0] = clamp_u8(((nr - 128) * 276 >> 8) + 128);
                px[1] = clamp_u8(((ng - 128) * 276 >> 8) + 128);
                px[2] = clamp_u8(((nb - 128) * 276 >> 8) + 128);
            }
        }
        ColorFilter::Noir => {
            for px in rgb.chunks_exact_mut(3) {
                let luma = ((px[0] as i32 * 77 + px[1] as i32 * 150 + px[2] as i32 * 29) >> 8)
                    as i32;
                // Alto contraste dramático en blanco y negro.
                let contrasted = clamp_u8((((luma - 128) * 368) >> 8) + 120);
                px[0] = contrasted;
                px[1] = contrasted;
                px[2] = contrasted;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_twice_restores_original_frame() {
        let orig = vec![
            10, 20, 30, 40, 50, 60, 70, 80, 90,
            1, 2, 3, 4, 5, 6, 7, 8, 9,
        ];
        let mut buf = orig.clone();
        apply_frame_transforms(&mut buf, 3, 2, true, ColorFilter::Normal);
        assert_eq!(&buf[0..3], &[70, 80, 90]);
        assert_eq!(&buf[6..9], &[10, 20, 30]);
        apply_frame_transforms(&mut buf, 3, 2, true, ColorFilter::Normal);
        assert_eq!(buf, orig);
    }

    #[test]
    fn mono_and_noir_produce_equal_rgb_channels() {
        for filter in [ColorFilter::Mono, ColorFilter::Noir] {
            let mut buf = vec![200, 100, 50, 20, 180, 240];
            apply_frame_transforms(&mut buf, 2, 1, false, filter);
            assert_eq!(buf[0], buf[1]);
            assert_eq!(buf[1], buf[2]);
            assert_eq!(buf[3], buf[4]);
            assert_eq!(buf[4], buf[5]);
        }
    }
}
