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

/// Familia de baldosa rellena capaz de adaptarse dinámicamente a los *Estilos de íconos y widgets*
/// (Predeterminado, Obscuro, Transparente y Teñido).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicTileKind {
    /// Branches: cielo y follaje azul recoloreables con el árbol 3D marfil intacto.
    Branches,
    /// Ajustes y Contraseñas: dial de aluminio anodizado con LED/marcas/huella luminosos.
    MetallicDial,
    /// Terminal: pantalla squircle adaptable con prompt `>_` de alto contraste y filo diagonal.
    Terminal,
}

/// Paleta compartida para el icono de **Terminal** (tanto la baldosa estática en
/// `icon_tile.rs` como el icono vivo animado del Dock en `live_icons.rs`), derivada de
/// *Ajustes › Aspecto › Estilo de íconos y widgets*.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerminalIconPalette {
    pub bg_top: [f64; 4],
    pub bg_bot: [f64; 4],
    pub sheen_top: Option<f64>,
    pub prompt: [f64; 4],
    pub sweep_rgb: [f64; 3],
    pub rim_alpha: f64,
}

impl TerminalIconPalette {
    /// Resuelve la paleta de Terminal para modo claro/oscuro, estilo de icono (`0..=3`),
    /// color de énfasis y opciones de transparencia.
    pub fn resolve(
        dark: bool,
        style_idx: usize,
        accent: (f64, f64, f64),
        reduce_transparency: bool,
        glass_scale: f64,
    ) -> Self {
        match style_idx {
            // Obscuro: pizarra grafito oscura uniforme con el resto de baldosas oscuras.
            1 => Self {
                bg_top: [0.14, 0.15, 0.18, 1.0],
                bg_bot: [0.06, 0.07, 0.09, 1.0],
                sheen_top: None,
                prompt: [0.96, 0.97, 0.99, 1.0],
                sweep_rgb: [0.88, 0.92, 0.98],
                rim_alpha: 0.80,
            },
            // Transparente: cristal Liquid Glass (o gris sólido con «Reducir transparencia»).
            2 if reduce_transparency => {
                if dark {
                    Self {
                        bg_top: [0.22, 0.23, 0.26, 1.0],
                        bg_bot: [0.16, 0.17, 0.20, 1.0],
                        sheen_top: None,
                        prompt: [0.98, 0.985, 1.0, 1.0],
                        sweep_rgb: [0.92, 0.95, 1.0],
                        rim_alpha: 0.85,
                    }
                } else {
                    Self {
                        bg_top: [0.78, 0.80, 0.84, 1.0],
                        bg_bot: [0.70, 0.72, 0.76, 1.0],
                        sheen_top: None,
                        prompt: [0.06, 0.06, 0.08, 0.96],
                        sweep_rgb: [0.06, 0.07, 0.10],
                        rim_alpha: 0.85,
                    }
                }
            }
            2 => {
                let alpha = crate::config::scaled_liquid_glass_alpha(
                    if dark { 0.46 } else { 0.38 },
                    glass_scale,
                    0.16,
                    0.88,
                );
                if dark {
                    Self {
                        bg_top: [0.12, 0.13, 0.16, alpha],
                        bg_bot: [0.08, 0.09, 0.12, alpha],
                        sheen_top: Some(0.20),
                        prompt: [1.0, 1.0, 1.0, 0.98],
                        sweep_rgb: [0.92, 0.95, 1.0],
                        rim_alpha: 0.92,
                    }
                } else {
                    Self {
                        bg_top: [0.95, 0.96, 0.99, alpha],
                        bg_bot: [0.89, 0.91, 0.96, alpha],
                        sheen_top: Some(0.34),
                        prompt: [0.06, 0.06, 0.08, 0.95],
                        sweep_rgb: [0.06, 0.07, 0.10],
                        rim_alpha: 1.0,
                    }
                }
            }
            // Teñido con el color de énfasis activo y contraste automático para `>_`.
            3 => {
                let (r, g, b) = accent;
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let top = [(r * 1.12).min(1.0), (g * 1.12).min(1.0), (b * 1.12).min(1.0), 1.0];
                let bot = [r * 0.72, g * 0.72, b * 0.72, 1.0];
                if lum > 0.62 {
                    Self {
                        bg_top: top,
                        bg_bot: bot,
                        sheen_top: Some(0.14),
                        prompt: [0.06, 0.06, 0.08, 0.96],
                        sweep_rgb: [0.06, 0.06, 0.08],
                        rim_alpha: 0.60,
                    }
                } else {
                    Self {
                        bg_top: top,
                        bg_bot: bot,
                        sheen_top: Some(0.14),
                        prompt: [1.0, 1.0, 1.0, 0.98],
                        sweep_rgb: [1.0, 1.0, 1.0],
                        rim_alpha: 0.88,
                    }
                }
            }
            // Predeterminado: pantalla negra clásica de la Terminal con prompt blanco.
            _ => Self {
                bg_top: [0.0, 0.0, 0.0, 1.0],
                bg_bot: [0.0, 0.0, 0.0, 1.0],
                sheen_top: None,
                prompt: [0.973, 0.980, 0.988, 1.0],
                sweep_rgb: [0.88, 0.92, 0.98],
                rim_alpha: 1.0,
            },
        }
    }
}

/// Devuelve la familia de tintado dinámico si `icon_name` corresponde a una app nativa con
/// baldosa rellena adaptable (**Branches**, **Ajustes**, **Contraseñas** o **Terminal**).
pub fn dynamic_tile_kind(icon_name: &str) -> Option<DynamicTileKind> {
    match canonical_icon_stem(icon_name).as_deref()? {
        "dev.malus.branches" | "branches-logo" | "malus-de-branches" | "system-file-manager" => {
            Some(DynamicTileKind::Branches)
        }
        "dev.malus.settings"
        | "settings-logo"
        | "malus-de-settings"
        | "preferences-system"
        | "dev.malus.passwords"
        | "passwords-logo"
        | "malus-de-passwords" => Some(DynamicTileKind::MetallicDial),
        "dev.malus.terminal"
        | "terminal-logo"
        | "malus-de-terminal"
        | "utilities-terminal" => Some(DynamicTileKind::Terminal),
        _ => None,
    }
}

/// `true` cuando el icono pertenece a **Branches**.
pub fn is_branches_tintable_icon(icon_name: &str) -> bool {
    dynamic_tile_kind(icon_name) == Some(DynamicTileKind::Branches)
}

/// Estiliza una baldosa rellena adaptable (`BGRA` opaco) según el estilo activo en
/// *Ajustes › Aspecto › Estilo de íconos y widgets*. Devuelve un búfer `BGRA` premultiplicado
/// listo para `cairo::Format::ARgb32`.
pub fn style_dynamic_tile_bgra(kind: DynamicTileKind, source_bgra: &[u8], dark: bool) -> Vec<u8> {
    let style_idx = crate::config::load_icon_widget_style_index();
    let accent = crate::config::load_accent_color();
    let reduce_transparency = crate::config::load_reduce_transparency();
    let glass_scale = crate::config::current_liquid_glass_scale();
    style_dynamic_tile_bgra_with(
        kind,
        source_bgra,
        dark,
        style_idx,
        accent,
        reduce_transparency,
        glass_scale,
    )
}

/// Variante determinista de [`style_dynamic_tile_bgra`] para pruebas y renderizado explícito.
pub fn style_dynamic_tile_bgra_with(
    kind: DynamicTileKind,
    source_bgra: &[u8],
    dark: bool,
    style_idx: usize,
    accent: (f64, f64, f64),
    reduce_transparency: bool,
    glass_scale: f64,
) -> Vec<u8> {
    match kind {
        DynamicTileKind::Branches => style_branches_tile_bgra_with(
            source_bgra,
            dark,
            style_idx,
            accent,
            reduce_transparency,
            glass_scale,
        ),
        DynamicTileKind::MetallicDial => style_metallic_dial_tile_bgra_with(
            source_bgra,
            dark,
            style_idx,
            accent,
            reduce_transparency,
            glass_scale,
        ),
        DynamicTileKind::Terminal => style_terminal_tile_bgra_with(
            source_bgra,
            dark,
            style_idx,
            accent,
            reduce_transparency,
            glass_scale,
        ),
    }
}

/// Recolorea el cielo y el follaje azul de una baldosa de **Branches** (`BGRA` opaco) según el
/// estilo activo en *Ajustes › Aspecto › Estilo de íconos y widgets*, conservando intacto el árbol
/// 3D marfil. Devuelve un búfer `BGRA` premultiplicado listo para `cairo::Format::ARgb32`.
pub fn style_branches_tile_bgra(source_bgra: &[u8], dark: bool) -> Vec<u8> {
    style_dynamic_tile_bgra(DynamicTileKind::Branches, source_bgra, dark)
}

/// Variante determinista de [`style_branches_tile_bgra`] para pruebas y renderizado con estado explícito.
pub fn style_branches_tile_bgra_with(
    source_bgra: &[u8],
    dark: bool,
    style_idx: usize,
    accent: (f64, f64, f64),
    reduce_transparency: bool,
    glass_scale: f64,
) -> Vec<u8> {
    // Predeterminado en modo claro: conserva los colores azules originales intactos.
    if style_idx == 0 && !dark {
        return source_bgra.to_vec();
    }

    let smoothstep = |e0: f64, e1: f64, x: f64| -> f64 {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };

    let (ar, ag, ab) = accent;
    let mut out = vec![0u8; source_bgra.len()];

    for (src, dst) in source_bgra.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        let b = f64::from(src[0]) / 255.0;
        let g = f64::from(src[1]) / 255.0;
        let r = f64::from(src[2]) / 255.0;
        let a = f64::from(src[3]) / 255.0;
        if a <= 0.004 {
            continue;
        }
        // Separación limpia entre el fondo/follaje azul (b - r ≈ 0.62..0.72) y el árbol marfil (b - r <= 0).
        let mask = smoothstep(0.06, 0.34, b - r);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let tone = ((luma - 0.22) / 0.42).clamp(0.0, 1.0);

        let (tr, tg, tb, ta) = match style_idx {
            // Obscuro: cielo pizarra ahumado y follaje obsidiana profundo.
            1 => (0.08 + 0.16 * tone, 0.09 + 0.17 * tone, 0.12 + 0.20 * tone, 1.0),
            // Transparente: cristal Liquid Glass (o gris sólido con «Reducir transparencia»).
            2 if reduce_transparency => {
                if dark {
                    (0.14 + 0.14 * tone, 0.15 + 0.15 * tone, 0.18 + 0.16 * tone, 1.0)
                } else {
                    (0.42 + 0.22 * tone, 0.44 + 0.22 * tone, 0.48 + 0.22 * tone, 1.0)
                }
            }
            2 => {
                let sky_a = crate::config::scaled_liquid_glass_alpha(
                    if dark { 0.40 } else { 0.34 },
                    glass_scale,
                    0.16,
                    0.86,
                );
                // Las sombras de las ramas (tonos bajos) son más opacas y oscuras que el cielo
                // de cristal para que se distingan sobre cualquier fondo.
                let canopy_a = (sky_a + 0.36).min(0.96);
                let ta = canopy_a + (sky_a - canopy_a) * tone;
                if dark {
                    (0.02 + 0.20 * tone, 0.03 + 0.22 * tone, 0.06 + 0.26 * tone, ta)
                } else {
                    (0.22 + 0.70 * tone, 0.26 + 0.68 * tone, 0.36 + 0.58 * tone, ta)
                }
            }
            // Teñido con el color de énfasis activo (cielo luminoso + copa en tono profundo).
            3 => {
                let (can_r, can_g, can_b) = (ar * 0.42, ag * 0.42, ab * 0.42);
                let sky_r = (ar + (1.0 - ar) * 0.24).min(1.0);
                let sky_g = (ag + (1.0 - ag) * 0.24).min(1.0);
                let sky_b = (ab + (1.0 - ab) * 0.24).min(1.0);
                (
                    can_r + (sky_r - can_r) * tone,
                    can_g + (sky_g - can_g) * tone,
                    can_b + (sky_b - can_b) * tone,
                    1.0,
                )
            }
            // Predeterminado en modo oscuro: azul noche elegante.
            _ => (0.05 + 0.10 * tone, 0.13 + 0.24 * tone, 0.28 + 0.38 * tone, 1.0),
        };

        let nr = r * (1.0 - mask) + tr * mask;
        let ng = g * (1.0 - mask) + tg * mask;
        let nb = b * (1.0 - mask) + tb * mask;
        let na = a * (1.0 - mask + ta * mask);

        // Premultiplicar para cairo::Format::ARgb32 (orden BGRA en little-endian).
        dst[0] = (nb * na * 255.0).round().clamp(0.0, 255.0) as u8;
        dst[1] = (ng * na * 255.0).round().clamp(0.0, 255.0) as u8;
        dst[2] = (nr * na * 255.0).round().clamp(0.0, 255.0) as u8;
        dst[3] = (na * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    out
}

/// Estiliza los iconos de dial metálico anodizado (**Ajustes** y **Contraseñas**):
/// - **Predeterminado (Claro):** aluminio plateado original con LED/marcas/huella azul.
/// - **Modo Oscuro / Obscuro:** titanio negro espacial conservando todo el relieve 3D + LED azul vivo.
/// - **Transparente:** cristal óptico Liquid Glass con relieve translúcido + acento blanco luminoso.
/// - **Teñido:** aluminio anodizado en el color de énfasis + LED/marcas/huella en blanco (o tinta
///   oscura si el acento es muy luminoso como amarillo).
pub fn style_metallic_dial_tile_bgra_with(
    source_bgra: &[u8],
    dark: bool,
    style_idx: usize,
    accent: (f64, f64, f64),
    reduce_transparency: bool,
    glass_scale: f64,
) -> Vec<u8> {
    if style_idx == 0 && !dark {
        return source_bgra.to_vec();
    }

    let smoothstep = |e0: f64, e1: f64, x: f64| -> f64 {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };

    let (ar, ag, ab) = accent;
    let accent_luma = 0.2126 * ar + 0.7152 * ag + 0.0722 * ab;
    let mut out = vec![0u8; source_bgra.len()];

    for (src, dst) in source_bgra.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        let b = f64::from(src[0]) / 255.0;
        let g = f64::from(src[1]) / 255.0;
        let r = f64::from(src[2]) / 255.0;
        let a = f64::from(src[3]) / 255.0;
        if a <= 0.004 {
            continue;
        }

        // Separación limpia entre los elementos azules luminosos (LED, marcas, huella) y el cuerpo de aluminio.
        let accent_mask = smoothstep(0.08, 0.36, b - r);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let m_tone = ((luma - 0.30) / 0.68).clamp(0.0, 1.0);

        let (nr, ng, nb, na) = match style_idx {
            // Obscuro o Predeterminado en modo oscuro: titanio negro espacial + LED azul vibrante.
            0 | 1 => {
                let d = 0.055 + 0.225 * m_tone.powf(1.35);
                let (mr, mg, mb) = (d * 0.95, d * 0.98, d * 1.08);
                let lr = (r * 1.05 + 0.04).min(1.0);
                let lg = (g * 1.08 + 0.05).min(1.0);
                let lb = (b * 1.12 + 0.06).min(1.0);
                (
                    mr * (1.0 - accent_mask) + lr * accent_mask,
                    mg * (1.0 - accent_mask) + lg * accent_mask,
                    mb * (1.0 - accent_mask) + lb * accent_mask,
                    a,
                )
            }
            // Transparente con «Reducir transparencia»: gris sólido pulido + acento blanco limpio.
            2 if reduce_transparency => {
                let d = if dark {
                    0.12 + 0.20 * m_tone
                } else {
                    0.36 + 0.34 * m_tone
                };
                (
                    d * (1.0 - accent_mask) + 0.98 * accent_mask,
                    d * (1.0 - accent_mask) + 0.99 * accent_mask,
                    (d * 1.04).min(1.0) * (1.0 - accent_mask) + 1.0 * accent_mask,
                    a,
                )
            }
            // Transparente: dial de cristal óptico Liquid Glass + LED/huella blancos 100% opacos.
            2 => {
                let base_a = crate::config::scaled_liquid_glass_alpha(
                    if dark { 0.38 } else { 0.34 },
                    glass_scale,
                    0.16,
                    0.86,
                );
                let edge_contrast = (m_tone - 0.72).abs() * 1.85;
                let ma = (base_a + 0.40 * edge_contrast).min(0.90);
                let (mr, mg, mb) = if dark {
                    (0.08 + 0.24 * m_tone, 0.10 + 0.25 * m_tone, 0.14 + 0.28 * m_tone)
                } else {
                    (0.46 + 0.52 * m_tone, 0.50 + 0.48 * m_tone, 0.58 + 0.40 * m_tone)
                };
                (
                    mr * (1.0 - accent_mask) + 1.0 * accent_mask,
                    mg * (1.0 - accent_mask) + 1.0 * accent_mask,
                    mb * (1.0 - accent_mask) + 1.0 * accent_mask,
                    a * (ma * (1.0 - accent_mask) + 1.0 * accent_mask),
                )
            }
            // Teñido: aluminio anodizado en el color de énfasis + LED/marcas/huella de alto contraste.
            _ => {
                let (sh_r, sh_g, sh_b) = (ar * 0.34, ag * 0.34, ab * 0.34);
                let (mid_r, mid_g, mid_b) = (ar * 0.94, ag * 0.94, ab * 0.94);
                let hi_r = (ar + (1.0 - ar) * 0.42).min(1.0);
                let hi_g = (ag + (1.0 - ag) * 0.42).min(1.0);
                let hi_b = (ab + (1.0 - ab) * 0.42).min(1.0);
                let (mr, mg, mb) = if m_tone < 0.65 {
                    let t = m_tone / 0.65;
                    (
                        sh_r + (mid_r - sh_r) * t,
                        sh_g + (mid_g - sh_g) * t,
                        sh_b + (mid_b - sh_b) * t,
                    )
                } else {
                    let t = (m_tone - 0.65) / 0.35;
                    (
                        mid_r + (hi_r - mid_r) * t,
                        mid_g + (hi_g - mid_g) * t,
                        mid_b + (hi_b - mid_b) * t,
                    )
                };
                let (lr, lg, lb) = if accent_luma > 0.72 {
                    (ar * 0.25, ag * 0.22, ab * 0.12)
                } else {
                    (0.98, 0.99, 1.0)
                };
                (
                    mr * (1.0 - accent_mask) + lr * accent_mask,
                    mg * (1.0 - accent_mask) + lg * accent_mask,
                    mb * (1.0 - accent_mask) + lb * accent_mask,
                    a,
                )
            }
        };

        dst[0] = (nb * na * 255.0).round().clamp(0.0, 255.0) as u8;
        dst[1] = (ng * na * 255.0).round().clamp(0.0, 255.0) as u8;
        dst[2] = (nr * na * 255.0).round().clamp(0.0, 255.0) as u8;
        dst[3] = (na * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    out
}

/// Estiliza la baldosa estática de **Terminal** (`BGRA` opaco) según el estilo activo en
/// *Ajustes › Aspecto › Estilo de íconos y widgets* usando [`TerminalIconPalette`], separando
/// limpiamente la pantalla negra, el prompt `>_` y el filo diagonal perimetral.
pub fn style_terminal_tile_bgra_with(
    source_bgra: &[u8],
    dark: bool,
    style_idx: usize,
    accent: (f64, f64, f64),
    reduce_transparency: bool,
    glass_scale: f64,
) -> Vec<u8> {
    // Predeterminado: conserva la baldosa negra original intacta.
    if style_idx == 0 {
        return source_bgra.to_vec();
    }

    let palette = TerminalIconPalette::resolve(
        dark,
        style_idx,
        accent,
        reduce_transparency,
        glass_scale,
    );
    let total_px = source_bgra.len() / 4;
    let side = (total_px as f64).sqrt().round().max(1.0) as usize;
    let side_f = (side.saturating_sub(1)).max(1) as f64;
    let mut out = vec![0u8; source_bgra.len()];

    for (idx, (src, dst)) in source_bgra.chunks_exact(4).zip(out.chunks_exact_mut(4)).enumerate() {
        let a = f64::from(src[3]) / 255.0;
        if a <= 0.004 {
            continue;
        }
        let b = f64::from(src[0]) / 255.0;
        let g = f64::from(src[1]) / 255.0;
        let r = f64::from(src[2]) / 255.0;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;

        let rx = idx % side;
        let ry = (idx / side).min(side.saturating_sub(1));
        let x_norm = rx as f64 / side_f;
        let y_norm = ry as f64 / side_f;

        // Fondo de pantalla (gradiente vertical + brillo cenital suave en cristal/teñido).
        let mut bg_r = palette.bg_top[0] + (palette.bg_bot[0] - palette.bg_top[0]) * y_norm;
        let mut bg_g = palette.bg_top[1] + (palette.bg_bot[1] - palette.bg_top[1]) * y_norm;
        let mut bg_b = palette.bg_top[2] + (palette.bg_bot[2] - palette.bg_top[2]) * y_norm;
        let bg_a = (palette.bg_top[3] + (palette.bg_bot[3] - palette.bg_top[3]) * y_norm) * a;
        if let Some(sheen) = palette.sheen_top {
            let s = sheen * (1.0 - y_norm * 2.0).max(0.0);
            bg_r = (bg_r + (1.0 - bg_r) * s).min(1.0);
            bg_g = (bg_g + (1.0 - bg_g) * s).min(1.0);
            bg_b = (bg_b + (1.0 - bg_b) * s).min(1.0);
        }

        // Zona interior del prompt `>_` (x ∈ 11%..62%, y ∈ 15%..54%) vs filo perimetral.
        let in_prompt = (0.11..=0.62).contains(&x_norm) && (0.15..=0.54).contains(&y_norm);
        let (fg_r, fg_g, fg_b, fg_a) = if in_prompt {
            let glyph = (luma / 0.96).clamp(0.0, 1.0);
            (
                palette.prompt[0],
                palette.prompt[1],
                palette.prompt[2],
                palette.prompt[3] * glyph * a,
            )
        } else {
            let rim = (luma * palette.rim_alpha).clamp(0.0, 0.85);
            (1.0, 1.0, 1.0, rim * a)
        };

        // Composición Porter-Duff Source-Over premultiplicada (BGRA para cairo::Format::ARgb32).
        let inv = 1.0 - fg_a;
        let out_a = (fg_a + bg_a * inv).clamp(0.0, 1.0);
        let pr = (fg_r * fg_a + bg_r * bg_a * inv).clamp(0.0, 1.0);
        let pg = (fg_g * fg_a + bg_g * bg_a * inv).clamp(0.0, 1.0);
        let pb = (fg_b * fg_a + bg_b * bg_a * inv).clamp(0.0, 1.0);

        dst[0] = (pb * 255.0).round() as u8;
        dst[1] = (pg * 255.0).round() as u8;
        dst[2] = (pr * 255.0).round() as u8;
        dst[3] = (out_a * 255.0).round() as u8;
    }

    out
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

        assert!(is_branches_tintable_icon("dev.malus.Branches"));
        assert!(is_branches_tintable_icon("branches-logo.svg"));
        assert!(!is_branches_tintable_icon("dev.malus.Notes"));

        assert_eq!(dynamic_tile_kind("dev.malus.Settings"), Some(DynamicTileKind::MetallicDial));
        assert_eq!(dynamic_tile_kind("settings-logo.svg"), Some(DynamicTileKind::MetallicDial));
        assert_eq!(dynamic_tile_kind("dev.malus.Passwords"), Some(DynamicTileKind::MetallicDial));
        assert_eq!(dynamic_tile_kind("passwords-logo.svg"), Some(DynamicTileKind::MetallicDial));
        assert_eq!(dynamic_tile_kind("dev.malus.Terminal"), Some(DynamicTileKind::Terminal));
        assert_eq!(dynamic_tile_kind("terminal-logo.svg"), Some(DynamicTileKind::Terminal));
    }

    #[test]
    fn terminal_styles_adapt_screen_and_prompt_contrast() {
        // Lienzo 16×16 negro con un píxel blanco del prompt `>_` en (4, 5) → (26.6%, 33.3%).
        let side = 16usize;
        let mut src = vec![0u8; side * side * 4];
        for px in src.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let p_idx = (5 * side + 4) * 4;
        src[p_idx..p_idx + 4].copy_from_slice(&[252, 250, 248, 255]);
        let bg_idx = (12 * side + 12) * 4;

        // Teñido azul: fondo azul y prompt blanco brillante.
        let tinted_blue =
            style_terminal_tile_bgra_with(&src, false, 3, (0.04, 0.52, 1.0), false, 1.0);
        assert!(tinted_blue[bg_idx] > 180 && tinted_blue[bg_idx + 2] < 40);
        assert!(tinted_blue[p_idx] > 235 && tinted_blue[p_idx + 2] > 235);

        // Teñido amarillo muy luminoso: prompt cambia a tinta oscura para mantener contraste.
        let tinted_yellow =
            style_terminal_tile_bgra_with(&src, false, 3, (1.0, 0.88, 0.15), false, 1.0);
        assert!(tinted_yellow[p_idx] < 50 && tinted_yellow[p_idx + 2] < 50);

        // Transparente claro: pantalla translúcida y prompt oscuro casi opaco.
        let glass_light =
            style_terminal_tile_bgra_with(&src, false, 2, (0.04, 0.52, 1.0), false, 1.0);
        assert!(glass_light[bg_idx + 3] < 200);
        assert!(glass_light[p_idx + 3] > 235 && glass_light[p_idx + 2] < 60);
    }

    #[test]
    fn metallic_dial_styles_adapt_aluminum_body_and_blue_led() {
        // Pixel 0: cuerpo aluminio plateado (BGRA: B=225, G=222, R=220, A=255)
        // Pixel 1: LED / huella azul (BGRA: B=250, G=145, R=24, A=255)
        let src = vec![225, 222, 220, 255, 250, 145, 24, 255];

        // Obscuro: aluminio pasa a titanio oscuro y el LED azul sigue vivo.
        let dark = style_metallic_dial_tile_bgra_with(&src, false, 1, (0.0, 0.5, 1.0), false, 1.0);
        assert!(dark[2] < 85 && dark[0] < 95, "aluminio debe oscurecerse: {:?}", &dark[0..4]);
        assert!(dark[4] > 200 && dark[6] < 70, "LED azul debe brillar en oscuro: {:?}", &dark[4..8]);

        // Teñido morado: aluminio adopta tono morado y el LED pasa a blanco luminoso.
        let tinted = style_metallic_dial_tile_bgra_with(&src, false, 3, (0.69, 0.32, 0.87), false, 1.0);
        assert!(tinted[0] > tinted[1] + 50 && tinted[2] > tinted[1] + 30, "dial debe teñirse morado: {:?}", &tinted[0..4]);
        assert!(tinted[4] > 235 && tinted[5] > 235 && tinted[6] > 235, "LED/huella debe destacar en blanco: {:?}", &tinted[4..8]);

        // Transparente: cuerpo translúcido, LED 100% opaco.
        let glass = style_metallic_dial_tile_bgra_with(&src, false, 2, (0.0, 0.5, 1.0), false, 1.0);
        assert!(glass[3] < 210, "dial en modo Transparente debe ser translúcido");
        assert_eq!(glass[7], 255, "LED/huella en modo Transparente debe ser opaco");
    }

    #[test]
    fn branches_tint_recolors_blue_sky_and_preserves_ivory_tree() {
        // Pixel 0: cielo azul (BGRA: B=235, G=175, R=62, A=255)
        // Pixel 1: tronco marfil (BGRA: B=199, G=212, R=220, A=255)
        let src = vec![235, 175, 62, 255, 199, 212, 220, 255];

        // Teñido naranja (1.0, 0.58, 0.0): el cielo pasa a naranja (R >> B), el tronco sigue marfil.
        let tinted = style_branches_tile_bgra_with(&src, false, 3, (1.0, 0.58, 0.0), false, 1.0);
        assert!(tinted[2] > 200 && tinted[0] < 80, "cielo debe teñirse a naranja: {:?}", &tinted[0..4]);
        assert_eq!(&tinted[4..8], &[199, 212, 220, 255], "árbol marfil debe permanecer intacto");

        // Transparente: el cielo adquiere alfa parcial, el árbol sigue 100% opaco.
        let glass = style_branches_tile_bgra_with(&src, false, 2, (0.0, 0.5, 1.0), false, 1.0);
        assert!(glass[3] < 200, "cielo en modo Transparente debe ser translúcido");
        assert_eq!(glass[7], 255, "árbol en modo Transparente debe seguir opaco");
    }
}
