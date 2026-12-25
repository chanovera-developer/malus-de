//! Campos de texto squircle para cualquier app GTK del sistema.
//!
//! El `border-radius` de CSS es circular, así que la forma va en una imagen SVG con la
//! superelipse de Malus (n = 4.2) que `border-image` reparte en nueve trozos: las esquinas no se
//! deforman mida lo que mida el campo. Al ir en el `gtk.css` del sistema, alcanza a todas las
//! apps, también a las ajenas. Los campos que dibuja `malus-de-ui` con Cairo se excluyen allí.

use std::f64::consts::FRAC_PI_2;
use std::fmt::Write;

/// Exponente de la superelipse, el de `malus_de_ui::tokens::SQUIRCLE_EXPONENT`.
const EXPONENT: f64 = 4.2;
/// Radio de los campos, el de `malus_de_ui::tokens::radius::FIELD`.
const FIELD_RADIUS: u32 = 14;
/// Radio del campo que sustituye a una etiqueta al renombrar: mide unos 20 px de alto.
const RENAME_RADIUS: u32 = 7;
/// Píxeles de imagen por píxel lógico: nítido hasta escala 2.
const OVERSAMPLE: u32 = 2;
/// Radio circular del relleno, en partes del radio squircle.
const FILL_CORNER: f64 = 0.52;
/// Tramos por esquina.
const SEGMENTS: usize = 16;

/// Gris neutro translúcido: aclara sobre oscuro y oscurece sobre claro lo mismo que el 6 % y el
/// 10 % del color del texto de `malus_de_ui::field`, sin saber qué fondo hay debajo.
const FILL: &str = "rgba(127,127,127,0.13)";
const EDGE: &str = "rgba(127,127,127,0.22)";

/// Contorno cerrado de un cuadrado squircle de lado `side` con radio `r`, separado `inset` de
/// los bordes de la imagen.
fn outline(inset: f64, side: f64, r: f64) -> String {
    let (near, far) = (inset + r, inset + side - r);
    let corner = |i: usize| {
        let a = FRAC_PI_2 * i as f64 / SEGMENTS as f64;
        (r * a.sin().powf(2.0 / EXPONENT), r * a.cos().powf(2.0 / EXPONENT))
    };
    let mut d = String::new();
    let mut point = |x: f64, y: f64| {
        let command = if d.is_empty() { 'M' } else { 'L' };
        let _ = write!(d, "{command}{x:.2} {y:.2}");
    };
    // En el sentido de las agujas, desde el borde de arriba.
    for i in 0..=SEGMENTS {
        let (s, c) = corner(i);
        point(far + s, near - c);
    }
    for i in 0..=SEGMENTS {
        let (s, c) = corner(i);
        point(far + c, far + s);
    }
    for i in 0..=SEGMENTS {
        let (s, c) = corner(i);
        point(near - s, far + c);
    }
    for i in 0..=SEGMENTS {
        let (s, c) = corner(i);
        point(near - c, near - s);
    }
    d.push('Z');
    d
}

/// Filo de un campo, de `width` píxeles por dentro del contorno.
fn edge_svg(radius: u32, color: &str, width: f64) -> String {
    let k = f64::from(OVERSAMPLE);
    let r = f64::from(radius) * k;
    let side = 2.0 * r + 4.0;
    let w = width * k;
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{side}' height='{side}'>\
         <path fill='{color}' fill-rule='evenodd' d='{}{}'/></svg>",
        outline(0.0, side, r),
        outline(w, side - 2.0 * w, r - w)
    )
}

/// Filo en reposo y con el foco.
fn field_edges(accent: &str) -> [String; 2] {
    [edge_svg(FIELD_RADIUS, EDGE, 1.0), edge_svg(FIELD_RADIUS, accent, 1.0)]
}

fn data_url(svg: &str) -> String {
    let escaped = svg.replace('%', "%25").replace('#', "%23").replace('<', "%3C").replace('>', "%3E").replace(' ', "%20");
    format!("data:image/svg+xml,{escaped}")
}

/// Declaraciones CSS de un campo con el filo de `url`. El relleno es el fondo de siempre: GTK no
/// pinta el centro de los nueve trozos (`fill`). Su esquina es un círculo de poco más de medio
/// radio, el que mejor cubre la superelipse: se separan menos de 0,4 px, debajo del filo.
fn declarations(url: &str, radius: u32, fill: &str) -> String {
    format!(
        "border-image: url(\"{url}\") {} / {radius}px stretch; border-color: transparent; \
         background-image: none; background-color: {fill}; background-clip: border-box; \
         border-radius: {:.1}px; box-shadow: none; outline: none;",
        radius * OVERSAMPLE,
        f64::from(radius) * FILL_CORNER,
    )
}

/// Halo del foco, los 3 px de `malus_de_ui::field::RING`.
fn halo(accent: &str) -> String {
    format!("box-shadow: 0 0 0 3px alpha({accent}, 0.45);")
}

/// Reglas para GTK 4. `accent` y `view_bg` son colores CSS (`#rrggbb`).
///
/// - Todo `entry` y `spinbutton`, y las cajas con la clase `malus-field` (las que llevan dentro
///   un campo transparente).
/// - Con la clase `malus-field-quiet`, el campo no se ve hasta que recibe el foco.
/// - `malus-inline-rename`: el campo opaco que sustituye a un nombre mientras se cambia.
///
/// Los campos unidos a un botón (`.linked`) siguen siendo un tramo recto de su grupo.
pub fn gtk4_field_css(accent: &str, view_bg: &str) -> String {
    let [rest, focus] = field_edges(accent).map(|svg| declarations(&data_url(&svg), FIELD_RADIUS, FILL));
    let halo = halo(accent);
    let rename = declarations(&data_url(&edge_svg(RENAME_RADIUS, accent, 1.5)), RENAME_RADIUS, view_bg);
    format!(
        "entry:not(.flat), spinbutton:not(.vertical), .malus-field {{ {rest} }}\n\
         entry:not(.flat):focus-within, spinbutton:not(.vertical):focus-within, .malus-field:focus-within {{ {focus} {halo} }}\n\
         entry.malus-field-quiet:not(:focus-within), \
         .malus-field entry, .malus-field entry:focus-within, .malus-field textview, .malus-field textview > text, \
         row.spin spinbutton, row.spin spinbutton:focus-within {{ \
         border-image: none; background-color: transparent; box-shadow: none; outline: none; }}\n\
         .linked > entry, .linked > entry:focus-within {{ border-image: none; border-radius: 0; }}\n\
         .linked:not(.vertical) > entry:first-child {{ border-radius: 9px 0 0 9px; }}\n\
         .linked:not(.vertical) > entry:last-child {{ border-radius: 0 9px 9px 0; }}\n\
         .linked > entry:focus-within {{ box-shadow: inset 0 0 0 2px {accent}; }}\n\
         text.malus-inline-rename {{ {rename} }}\n"
    )
}

/// Reglas para GTK 3, que no admite imágenes `data:`: usan los ficheros de [`gtk3_field_files`].
pub fn gtk3_field_css(accent: &str) -> String {
    let halo = halo(accent);
    let [rest, focus] = GTK3_FILES.map(|name| declarations(name, FIELD_RADIUS, FILL));
    format!(
        "entry:not(.flat), spinbutton:not(.vertical) {{ {rest} }}\n\
         entry:not(.flat):focus, spinbutton:not(.vertical):focus {{ {focus} {halo} }}\n\
         spinbutton entry:not(.flat), spinbutton entry:not(.flat):focus {{ border-image: none; background-color: transparent; }}\n\
         .linked > entry, .linked > entry:focus {{ border-image: none; border-color: {EDGE}; border-radius: 0; }}\n\
         .linked:not(.vertical) > entry:first-child {{ border-radius: 5px 0 0 5px; }}\n\
         .linked:not(.vertical) > entry:last-child {{ border-radius: 0 5px 5px 0; }}\n\
         .linked > entry:focus {{ box-shadow: inset 0 0 0 1px {accent}; }}\n"
    )
}

const GTK3_FILES: [&str; 2] = ["malus-field.svg", "malus-field-focus.svg"];

/// Imágenes que [`gtk3_field_css`] espera junto a `gtk.css`: nombre y contenido.
pub fn gtk3_field_files(accent: &str) -> [(&'static str, String); 2] {
    let [rest, focus] = field_edges(accent);
    [(GTK3_FILES[0], rest), (GTK3_FILES[1], focus)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corner_is_a_superellipse_not_a_circle() {
        let r = 100.0;
        let d = outline(0.0, 2.0 * r, r);
        // A mitad de la primera esquina, |x|ⁿ + |y|ⁿ = rⁿ; en un círculo sería n = 2.
        let (x, y) = d.trim_start_matches('M').split('L').nth(SEGMENTS / 2).unwrap().split_once(' ').unwrap();
        let (x, y) = (x.parse::<f64>().unwrap() - r, r - y.parse::<f64>().unwrap());
        assert!(((x / r).powf(EXPONENT) + (y / r).powf(EXPONENT) - 1.0).abs() < 1e-2);
        assert!(x.hypot(y) > 1.15 * r);
    }

    #[test]
    fn the_sheets_carry_the_accent_and_no_raw_svg() {
        let css = gtk4_field_css("#ff8800", "#ffffff");
        assert!(css.contains("%23ff8800") && css.contains("entry:not(.flat)"));
        assert!(!css.contains("<svg") && !css.contains("url(\"malus-field"));
        assert_eq!(css.matches('{').count(), css.matches('}').count());

        let gtk3 = gtk3_field_css("#ff8800");
        for (name, svg) in gtk3_field_files("#ff8800") {
            assert!(gtk3.contains(&format!("url(\"{name}\")")));
            assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        }
        assert!(!gtk3.contains("data:"));
    }
}
