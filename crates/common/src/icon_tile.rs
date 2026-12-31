//! Reconoce los iconos que ya son una baldosa cuadrada con relleno, que comparten el Dock y el selector de
//! aplicaciones.

/// Baldosa lista para recortarse con la silueta que haga falta: sin margen exterior y con las esquinas
/// rellenas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolidTile {
    pub width: usize,
    pub height: usize,
    /// Filas de `width` × 4 bytes en orden BGRA (el de Cairo en little-endian), todo opaco.
    pub bgra: Vec<u8>,
}

/// Analiza los píxeles de un icono (RGB o RGBA sin premultiplicar) para determinar si ya es una baldosa
/// cuadrada o squircle con relleno sólido.
/// - Si es un símbolo con canal alfa, un círculo o un logo con forma libre (como Antigravity), devuelve
///   `None`: necesita un fondo propio y verse algo más pequeño.
/// - Si ya es un icono con relleno sólido, recorta el margen exterior transparente y rellena las esquinas
///   extrapolando los colores del borde de cada fila.
pub fn solid_tile(
    pixels: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    rowstride: usize,
    has_alpha: bool,
) -> Option<SolidTile> {
    if channels < 3 || width < 16 || height < 16 {
        return None;
    }

    let sample_rgba = |x: usize, y: usize| -> (u8, u8, u8, u8) {
        let idx = y * rowstride + x * channels;
        let r = pixels.get(idx).copied().unwrap_or(0);
        let g = pixels.get(idx + 1).copied().unwrap_or(0);
        let b = pixels.get(idx + 2).copied().unwrap_or(0);
        let a = if has_alpha && channels >= 4 {
            pixels.get(idx + 3).copied().unwrap_or(0)
        } else {
            255
        };
        (r, g, b, a)
    };

    // 1. Hallar el bounding box de los píxeles opacos (alpha >= 225)
    let mut min_x = width;
    let mut max_x = 0usize;
    let mut min_y = height;
    let mut max_y = 0usize;
    let mut opaque_count = 0usize;

    for y in 0..height {
        for x in 0..width {
            let (_, _, _, a) = sample_rgba(x, y);
            if a >= 225 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                opaque_count += 1;
            }
        }
    }

    if min_x >= max_x || min_y >= max_y || opaque_count == 0 {
        return None;
    }

    let bw = max_x - min_x + 1;
    let bh = max_y - min_y + 1;

    // La baldosa rellena debe tener proporción prácticamente cuadrada (1:1) y cubrir una fracción significativa del lienzo
    let aspect = bw as f64 / bh as f64;
    if bw < width * 55 / 100 || bh < height * 55 / 100 || !(0.85..=1.18).contains(&aspect) {
        return None;
    }

    // 2. Relación de relleno dentro de su propio bounding box:
    // Un círculo inscrito tiene pi/4 ≈ 0.785 (78.5%) y un logo en forma de 'A' o triángulo tiene < 75%.
    // Un bloque cuadrado o squircle relleno supera siempre el 86% de su bounding box.
    let mut bbox_opaque = 0usize;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            if sample_rgba(x, y).3 >= 225 {
                bbox_opaque += 1;
            }
        }
    }
    let bbox_fill_ratio = bbox_opaque as f64 / (bw * bh) as f64;
    if bbox_fill_ratio < 0.86 {
        return None;
    }

    // 3. El núcleo central (20%..80%) debe ser completamente sólido sin huecos internos transparentes (>= 98.5%)
    let core_x0 = min_x + bw * 20 / 100;
    let core_x1 = max_x.saturating_sub(bw * 20 / 100).max(core_x0);
    let core_y0 = min_y + bh * 20 / 100;
    let core_y1 = max_y.saturating_sub(bh * 20 / 100).max(core_y0);
    let mut core_total = 0usize;
    let mut core_opaque = 0usize;
    for y in core_y0..=core_y1 {
        for x in core_x0..=core_x1 {
            core_total += 1;
            if sample_rgba(x, y).3 >= 240 {
                core_opaque += 1;
            }
        }
    }
    if core_total == 0 || (core_opaque as f64 / core_total as f64) < 0.985 {
        return None;
    }

    // 4. Los 4 «hombros» diagonales del squircle (u, v en {0.13, 0.87}) deben ser opacos:
    // En un círculo o logo libre, (0.13, 0.13) está a distancia sqrt(0.37^2 + 0.37^2) = 0.523 > 0.50 del centro (transparente),
    // mientras que en un icono cuadrado o squircle está dentro del cuerpo sólido.
    for (u, v) in [(0.13, 0.13), (0.87, 0.13), (0.13, 0.87), (0.87, 0.87)] {
        let sx = min_x + ((bw - 1) as f64 * u).round() as usize;
        let sy = min_y + ((bh - 1) as f64 * v).round() as usize;
        if sample_rgba(sx, sy).3 < 225 {
            return None;
        }
    }

    // 5. Cada una de las 4 bandas rectas cardinales (arriba, abajo, izquierda, derecha, a 2% del borde
    // entre 28%..72%) debe ser opaca por separado (>= 95%), para que siluetas con muescas o pestañas
    // sobresalientes en un solo lado (como una bolsa con tarjetas, un portapapeles o un separador de
    // hojas) no se confundan con una baldosa.
    let edge_inset_x = (bw * 2 / 100).max(1);
    let edge_inset_y = (bh * 2 / 100).max(1);
    let span_x0 = min_x + bw * 28 / 100;
    let span_x1 = min_x + bw * 72 / 100;
    let span_y0 = min_y + bh * 28 / 100;
    let span_y1 = min_y + bh * 72 / 100;

    let mut top_opaque = 0usize;
    let mut bottom_opaque = 0usize;
    let horiz_total = span_x1.saturating_sub(span_x0) + 1;
    for x in span_x0..=span_x1 {
        if sample_rgba(x, min_y + edge_inset_y).3 >= 225 {
            top_opaque += 1;
        }
        if sample_rgba(x, max_y - edge_inset_y).3 >= 225 {
            bottom_opaque += 1;
        }
    }

    let mut left_opaque = 0usize;
    let mut right_opaque = 0usize;
    let vert_total = span_y1.saturating_sub(span_y0) + 1;
    for y in span_y0..=span_y1 {
        if sample_rgba(min_x + edge_inset_x, y).3 >= 225 {
            left_opaque += 1;
        }
        if sample_rgba(max_x - edge_inset_x, y).3 >= 225 {
            right_opaque += 1;
        }
    }

    if horiz_total == 0
        || vert_total == 0
        || (top_opaque as f64 / horiz_total as f64) < 0.95
        || (bottom_opaque as f64 / horiz_total as f64) < 0.95
        || (left_opaque as f64 / vert_total as f64) < 0.95
        || (right_opaque as f64 / vert_total as f64) < 0.95
    {
        return None;
    }

    // 6. Rellenar cualquier esquina transparente con el color opaco del borde de cada fila, para que al
    // recortar la silueta quede 100 % rellena.
    let mut bgra = vec![255u8; bw * bh * 4];
    let mut fallback_left = (48u8, 48u8, 52u8);
    let mut fallback_right = (48u8, 48u8, 52u8);

    // Pre-muestrear la primera fila con píxeles opacos para inicializar el color de respaldo
    for sy in min_y..=max_y {
        let mut first = None;
        let mut last = None;
        for sx in min_x..=max_x {
            let (r, g, b, a) = sample_rgba(sx, sy);
            if a >= 240 {
                if first.is_none() {
                    first = Some((r, g, b));
                }
                last = Some((r, g, b));
            }
        }
        if let (Some(l), Some(r)) = (first, last) {
            fallback_left = l;
            fallback_right = r;
            break;
        }
    }

    for ry in 0..bh {
        let sy = min_y + ry;
        let mut row_left_rgb = None;
        let mut row_right_rgb = None;
        for rx in 0..bw {
            let (r, g, b, a) = sample_rgba(min_x + rx, sy);
            if a >= 240 {
                if row_left_rgb.is_none() {
                    row_left_rgb = Some((r, g, b));
                }
                row_right_rgb = Some((r, g, b));
            }
        }
        let left_fill = row_left_rgb.unwrap_or(fallback_left);
        let right_fill = row_right_rgb.unwrap_or(fallback_right);
        fallback_left = left_fill;
        fallback_right = right_fill;

        let dst_row = &mut bgra[ry * bw * 4..];
        for rx in 0..bw {
            let (sr, sg, sb, sa) = sample_rgba(min_x + rx, sy);
            let bg = if rx < bw / 2 { left_fill } else { right_fill };
            let alpha = u32::from(sa);
            let over = |c: u8, b: u8| ((u32::from(c) * alpha + u32::from(b) * (255 - alpha) + 127) / 255) as u8;
            let di = rx * 4;
            dst_row[di] = over(sb, bg.2);
            dst_row[di + 1] = over(sg, bg.1);
            dst_row[di + 2] = over(sr, bg.0);
        }
    }
    Some(SolidTile { width: bw, height: bh, bgra })
}

/// Detecta si los píxeles visibles de un icono con fondo transparente son predominantemente claros
/// (por ejemplo, hojas blancas o símbolos muy pálidos que perderían contraste sobre la baldosa
/// blanca del modo claro).
pub fn is_predominantly_light(
    pixels: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    rowstride: usize,
    has_alpha: bool,
) -> bool {
    if channels < 3 || width == 0 || height == 0 {
        return false;
    }

    let mut total = 0usize;
    let mut sum_lum = 0.0_f64;
    let mut light_pixels = 0usize;
    let mut pale_pixels = 0usize;

    for y in 0..height {
        let row_off = y * rowstride;
        for x in 0..width {
            let idx = row_off + x * channels;
            let a = if has_alpha && channels >= 4 {
                pixels.get(idx + 3).copied().unwrap_or(0)
            } else {
                255
            };
            if a < 160 {
                continue;
            }
            let r = f64::from(pixels.get(idx).copied().unwrap_or(0));
            let g = f64::from(pixels.get(idx + 1).copied().unwrap_or(0));
            let b = f64::from(pixels.get(idx + 2).copied().unwrap_or(0));
            let lum = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let sat = if max_c > 0.0 { (max_c - min_c) / max_c } else { 0.0 };

            total += 1;
            sum_lum += lum;
            if lum >= 0.75 {
                light_pixels += 1;
            }
            if lum >= 0.80 && sat <= 0.28 {
                pale_pixels += 1;
            }
        }
    }

    if total < 16 {
        return false;
    }
    let avg_lum = sum_lum / total as f64;
    let light_frac = light_pixels as f64 / total as f64;
    let pale_frac = pale_pixels as f64 / total as f64;

    (avg_lum >= 0.74 && light_frac >= 0.55) || pale_frac >= 0.48
}

/// Fondo que llevan los iconos que no son ya una baldosa, según el estilo elegido en Ajustes › Aspecto.
/// Los colores son RGBA sin premultiplicar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paper {
    /// Relleno de arriba y de abajo.
    pub fill: [[f64; 4]; 2],
    /// Brillo blanco encima: opacidad arriba. Baja a 0,04 en el centro y a 0 abajo.
    pub sheen: Option<f64>,
    /// Opacidad del filo blanco de un píxel.
    pub border: Option<f64>,
}

impl Paper {
    pub fn current(dark: bool) -> Self {
        Self::for_icon(dark, false)
    }

    /// Igual que [`Paper::current`], pero en modo claro predeterminado aplica un fondo azul Malus
    /// cuando el icono es mayoritariamente claro para mantener contraste legible.
    pub fn for_icon(dark: bool, predominantly_light: bool) -> Self {
        let plain = |r, g, b| [[r, g, b, 1.0]; 2];
        let (fill, sheen, border) = match crate::config::load_icon_widget_style_index() {
            // Obscuro: baldosa oscura estilo macOS incluso en modo claro.
            1 => ([[0.15, 0.16, 0.19, 1.0], [0.07, 0.08, 0.10, 1.0]], None, Some(0.12)),
            // Transparente: cristal translúcido, o gris sólido con «Reducir transparencia».
            2 if crate::config::load_reduce_transparency() => {
                let fill = if dark { plain(0.24, 0.25, 0.28) } else { plain(0.56, 0.58, 0.62) };
                (fill, None, Some(0.22))
            }
            2 => {
                let alpha = crate::config::scaled_liquid_glass_alpha(
                    if dark { 0.44 } else { 0.36 },
                    crate::config::current_liquid_glass_scale(),
                    0.16,
                    0.88,
                );
                let fill = if dark { [0.14, 0.15, 0.19, alpha] } else { [0.95, 0.96, 0.99, alpha] };
                let (sheen, border) = if dark { (0.20, 0.26) } else { (0.34, 0.52) };
                ([fill; 2], Some(sheen), Some(border))
            }
            // Teñido con el color de énfasis.
            3 => {
                let (r, g, b) = crate::config::load_accent_color();
                let top = [r, g, b].map(|c| (c * 1.12).min(1.0));
                ([[top[0], top[1], top[2], 1.0], [r * 0.80, g * 0.80, b * 0.80, 1.0]], None, Some(0.26))
            }
            // Predeterminado: azul Malus en modo claro si el icono es predominantemente claro,
            // blanco para el resto en modo claro y oscuro en modo oscuro.
            _ if dark => (plain(0.06, 0.06, 0.07), None, None),
            _ if predominantly_light => (
                [[0.227, 0.710, 1.0, 1.0], [0.098, 0.490, 0.902, 1.0]],
                None,
                Some(0.22),
            ),
            _ => (plain(1.0, 1.0, 1.0), None, None),
        };
        Self { fill, sheen, border }
    }

    /// Igual que [`Paper::for_icon`], pero aplica los fondos de firma de las apps propias en modo
    /// claro predeterminado:
    /// - **Notas:** amarillo ámbar (`#FBC740` → `#DF9612`)
    /// - **Contactos:** libreta de cuero coñac (`#D77B4A` → `#8F3D1E`)
    ///
    /// En modo oscuro o cuando el usuario elige otro estilo en Ajustes › Aspecto (Obscuro,
    /// Transparente o Teñido), siguen automáticamente la apariencia global del sistema.
    pub fn for_app_icon(icon_name: &str, dark: bool, predominantly_light: bool) -> Self {
        if !dark && crate::config::load_icon_widget_style_index() == 0 {
            if is_notes_accent_backdrop_icon(icon_name) {
                return Self {
                    fill: [[0.984, 0.780, 0.251, 1.0], [0.875, 0.588, 0.071, 1.0]],
                    sheen: None,
                    border: Some(0.24),
                };
            }
            if is_contacts_leather_backdrop_icon(icon_name) {
                return Self {
                    fill: [[0.843, 0.482, 0.290, 1.0], [0.561, 0.239, 0.118, 1.0]],
                    sheen: Some(0.14),
                    border: Some(0.24),
                };
            }
        }
        Self::for_icon(dark, predominantly_light)
    }
}

fn canonical_icon_stem(icon_name: &str) -> Option<String> {
    let name = icon_name.trim();
    if name.is_empty() {
        return None;
    }
    let file_name = std::path::Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    let lower = file_name.to_ascii_lowercase();
    let trimmed = lower
        .strip_suffix(".svg")
        .or_else(|| lower.strip_suffix(".png"))
        .unwrap_or(&lower);
    Some(trimmed.to_string())
}

fn is_notes_accent_backdrop_icon(icon_name: &str) -> bool {
    matches!(
        canonical_icon_stem(icon_name).as_deref(),
        Some("dev.malus.notes" | "notes-logo" | "malus-de-notes")
    )
}

/// `true` cuando el icono pertenece a **Contactos** (libreta de cuero con costura concéntrica).
pub fn is_contacts_leather_backdrop_icon(icon_name: &str) -> bool {
    matches!(
        canonical_icon_stem(icon_name).as_deref(),
        Some("dev.malus.contacts" | "contacts-logo" | "malus-de-contacts")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_rgba_block(width: usize, height: usize, color: [u8; 4]) -> Vec<u8> {
        let mut buf = vec![0u8; width * height * 4];
        for y in 4..(height - 4) {
            for x in 4..(width - 4) {
                let idx = (y * width + x) * 4;
                buf[idx..idx + 4].copy_from_slice(&color);
            }
        }
        buf
    }

    #[test]
    fn detects_predominantly_light_icons_and_ignores_dark_or_saturated_ones() {
        let white_doc = make_rgba_block(32, 32, [246, 248, 250, 255]);
        assert!(is_predominantly_light(&white_doc, 32, 32, 4, 32 * 4, true));

        let dark_logo = make_rgba_block(32, 32, [28, 34, 46, 255]);
        assert!(!is_predominantly_light(&dark_logo, 32, 32, 4, 32 * 4, true));

        let saturated_orange = make_rgba_block(32, 32, [240, 120, 30, 255]);
        assert!(!is_predominantly_light(&saturated_orange, 32, 32, 4, 32 * 4, true));
    }

    #[test]
    fn notched_top_silhouette_is_not_treated_as_solid_tile() {
        let mut buf = vec![0u8; 64 * 64 * 4];
        for y in 4..60 {
            for x in 4..60 {
                // Muesca transparente en el centro del borde superior (similar a una bolsa con tarjetas).
                if y < 12 && (28..36).contains(&x) {
                    continue;
                }
                let idx = (y * 64 + x) * 4;
                buf[idx..idx + 4].copy_from_slice(&[235, 238, 242, 255]);
            }
        }
        assert!(solid_tile(&buf, 64, 64, 4, 64 * 4, true).is_none());
    }

    #[test]
    fn protruding_ribbon_silhouette_is_not_treated_as_solid_tile() {
        let mut buf = vec![0u8; 128 * 128 * 4];
        for y in 16..116 {
            for x in 16..112 {
                let idx = (y * 128 + x) * 4;
                buf[idx..idx + 4].copy_from_slice(&[248, 247, 243, 255]);
            }
        }
        // Pestaña/separador dorado sobresaliendo un ~4% por el borde superior derecho.
        for y in 12..16 {
            for x in 76..94 {
                let idx = (y * 128 + x) * 4;
                buf[idx..idx + 4].copy_from_slice(&[240, 178, 46, 255]);
            }
        }
        assert!(solid_tile(&buf, 128, 128, 4, 128 * 4, true).is_none());
        assert!(is_predominantly_light(&buf, 128, 128, 4, 128 * 4, true));
    }

    #[test]
    fn notes_accent_backdrop_matches_notes_icon_identifiers() {
        assert!(is_notes_accent_backdrop_icon("dev.malus.Notes"));
        assert!(is_notes_accent_backdrop_icon("/usr/share/icons/hicolor/scalable/apps/dev.malus.Notes.svg"));
        assert!(is_notes_accent_backdrop_icon("notes-logo.svg"));
        assert!(!is_notes_accent_backdrop_icon("dev.malus.Preview"));
        assert!(!is_notes_accent_backdrop_icon("dev.malus.Store"));
        assert!(!is_notes_accent_backdrop_icon("dev.malus.Clipboard"));

        assert!(is_contacts_leather_backdrop_icon("dev.malus.Contacts"));
        assert!(is_contacts_leather_backdrop_icon(
            "/usr/share/icons/hicolor/scalable/apps/dev.malus.Contacts.svg"
        ));
        assert!(is_contacts_leather_backdrop_icon("contacts-logo.svg"));
        assert!(!is_contacts_leather_backdrop_icon("dev.malus.Notes"));
    }
}
