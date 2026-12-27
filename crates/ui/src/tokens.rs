//! Valores comunes de la interfaz de Malus (ADR 0022, punto 2): forma, radios, texto,
//! opacidades y colores. Un único sitio: los componentes y las apps los leen de aquí en vez de
//! repetir números en constantes o en CSS.

/// Exponente de la superelipse de todos los bordes redondeados (`|x|ⁿ + |y|ⁿ = 1`). El mismo
/// que usa el compositor para recortar ventanas y sombras.
pub const SQUIRCLE_EXPONENT: f64 = 4.2;

/// Radios squircle, en píxeles lógicos.
pub mod radius {
    /// Botones pequeños: suave, icono, fila de menú.
    pub const BUTTON: f64 = 9.0;
    /// Campos de texto: el de las filas (con n = 4.2, un radio menor se ve cuadrado). Es el mismo
    /// que `malus_de_common::field_css` pone a los campos sin dibujar de cualquier app.
    pub const FIELD: f64 = ROW;
    /// Fila seleccionada de una lista: el mismo que la tarjeta de una lista agrupada, para que
    /// las dos listas se vean iguales.
    pub const ROW: f64 = CARD;
    /// Tarjetas y listas agrupadas.
    pub const CARD: f64 = 14.0;
    /// Mosaicos grandes (barra lateral de Contraseñas).
    pub const TILE: f64 = 32.0;
    /// Menús emergentes y globos.
    pub const POPOVER: f64 = 16.0;
    /// Paneles de la bandeja de la barra superior (Sonido, Wi-Fi, Bluetooth…): menú de cristal
    /// más redondo que un menú, como en macOS.
    pub const PANEL: f64 = 32.0;
    /// Radio de ventana si no hay configuración (`window_corner_radius`).
    pub const WINDOW_DEFAULT: f64 = 32.0;

    // Los radios crecen con el tamaño de la cosa: se comprueba al compilar.
    const _: () = assert!(BUTTON < FIELD && FIELD <= ROW && ROW <= CARD && CARD < POPOVER && POPOVER < PANEL && PANEL <= TILE);
}

/// Radio de las ventanas, el configurado en el sistema. Los modales no tienen radio propio:
/// el compositor los recorta con este, el mismo que su ventana padre.
pub fn window_radius() -> f64 {
    let r = malus_de_common::config::DisplaysConfig::current_window_corner_radius();
    if r.is_finite() && r >= 0.0 {
        r
    } else {
        radius::WINDOW_DEFAULT
    }
}

/// Radio concéntrico de algo de alto `height` a `gap` píxeles del borde de una ventana de
/// radio `window_radius`: el de la ventana menos la separación, sin pasar de la mitad del alto
/// (más sería una cápsula deformada).
pub fn concentric_radius(window_radius: f64, gap: f64, height: f64) -> f64 {
    (window_radius - gap).clamp(0.0, (height / 2.0).max(0.0))
}

/// Tamaños de texto en píxeles (los de macOS).
pub mod text {
    /// Base: cuerpo, botones, menús.
    pub const BODY: f64 = 13.0;
    /// Secundario: subtítulos de fila, avisos.
    pub const SECONDARY: f64 = 12.0;
    /// Diminuto: títulos de sección.
    pub const CAPTION: f64 = 11.0;
    /// Títulos de modal.
    pub const TITLE_SMALL: f64 = 15.0;
    /// Títulos de tarjeta grande.
    pub const TITLE: f64 = 18.0;
    /// Títulos de detalle.
    pub const TITLE_LARGE: f64 = 22.0;
}

/// Opacidades del color de primer plano para rellenos y filos.
pub mod alpha {
    /// Fondo de tarjeta.
    pub const CARD: f64 = 0.045;
    /// Filo de tarjeta.
    pub const CARD_BORDER: f64 = 0.06;
    /// Botón suave: normal, ratón encima, pulsado.
    pub const SOFT: f64 = 0.07;
    pub const SOFT_HOVER: f64 = 0.12;
    pub const SOFT_PRESSED: f64 = 0.17;
    /// Botón de icono: ratón encima, pulsado (normal, sin fondo).
    pub const ICON_HOVER: f64 = 0.08;
    pub const ICON_PRESSED: f64 = 0.14;
    /// Botón de un selector con su menú abierto.
    pub const ICON_OPEN: f64 = 0.19;
    /// Fila de lista: ratón encima y seleccionada sin foco.
    pub const ROW_HOVER: f64 = 0.04;
    pub const ROW_SELECTED: f64 = 0.10;
    /// Separadores.
    pub const SEPARATOR: f64 = 0.08;
    /// Filo de superficies opacas (menús, globos).
    pub const SURFACE_BORDER: f64 = 0.12;
    /// Velo negro detrás de un modal.
    pub const SCRIM: f64 = 0.22;
}

/// Color RGBA con componentes en `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const fn new(r: f64, g: f64, b: f64, a: f64) -> Self {
        Self { r, g, b, a }
    }

    /// `0xRRGGBB` opaco.
    pub const fn hex(rgb: u32) -> Self {
        Self::new(
            ((rgb >> 16) & 0xff) as f64 / 255.0,
            ((rgb >> 8) & 0xff) as f64 / 255.0,
            (rgb & 0xff) as f64 / 255.0,
            1.0,
        )
    }

    /// El mismo color con sus canales multiplicados por `k` (más oscuro si `k < 1`).
    pub fn scaled(self, k: f64) -> Self {
        Self { r: self.r * k, g: self.g * k, b: self.b * k, a: self.a }
    }

    /// El mismo color acercado al blanco en la proporción `t` (`0..=1`).
    pub fn toward_white(self, t: f64) -> Self {
        Self { r: self.r + (1.0 - self.r) * t, g: self.g + (1.0 - self.g) * t, b: self.b + (1.0 - self.b) * t, a: self.a }
    }

    pub const fn with_alpha(self, a: f64) -> Self {
        Self { a, ..self }
    }
}

/// Colores fijos del sistema.
/// Un `(r, g, b)` (`0..=1`), opaco.
impl From<(f64, f64, f64)> for Rgba {
    fn from((r, g, b): (f64, f64, f64)) -> Self {
        Self::new(r, g, b, 1.0)
    }
}

pub mod color {
    use super::Rgba;
    /// Rojo de aviso (contraseña débil o vulnerada, errores).
    pub const RED: Rgba = Rgba::hex(0xff3b30);
    pub const ORANGE: Rgba = Rgba::hex(0xff9500);
    pub const YELLOW: Rgba = Rgba::hex(0xf5c400);
    pub const GREEN: Rgba = Rgba::hex(0x34c759);
    pub const TEAL: Rgba = Rgba::hex(0x5ac8fa);
    pub const BLUE: Rgba = Rgba::hex(0x0a84ff);
    /// Texto oscuro sobre superficies siempre claras (modal del código QR).
    pub const INK: Rgba = Rgba::hex(0x1d1d1f);

    /// Color de una etiqueta de Branches por su identificador (`red`, `orange`, `yellow`,
    /// `green`, `blue`, `purple`, `gray`); `None` si es una etiqueta sin color.
    pub fn tag(id: &str) -> Option<Rgba> {
        Some(match id {
            "red" => Rgba::hex(0xff3b30),
            "orange" => Rgba::hex(0xff9500),
            "yellow" => Rgba::hex(0xffcc00),
            "green" => Rgba::hex(0x34c759),
            "blue" => Rgba::hex(0x007aff),
            "purple" => Rgba::hex(0xaf52de),
            "gray" => Rgba::hex(0x8e8e93),
            _ => return None,
        })
    }
}

/// Color de acento elegido en Ajustes > Apariencia.
pub fn accent() -> Rgba {
    let (r, g, b) = malus_de_common::config::load_accent_color();
    Rgba::new(r, g, b, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concentric_radius_never_exceeds_a_capsule() {
        assert_eq!(concentric_radius(32.0, 8.0, 100.0), 24.0);
        assert_eq!(concentric_radius(32.0, 8.0, 30.0), 15.0);
        assert_eq!(concentric_radius(4.0, 8.0, 30.0), 0.0);
    }

    #[test]
    fn hex_colors_decode() {
        assert_eq!(Rgba::hex(0xff0000), Rgba::new(1.0, 0.0, 0.0, 1.0));
        assert_eq!(color::RED.with_alpha(0.5).a, 0.5);
    }
}
