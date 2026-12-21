//! Cápsula de cristal (Liquid Glass) para las barras de herramientas estilo Finder (Branches,
//! Ajustes…).
//!
//! `GlassPill` hereda de `GtkBox` para sustituir a las cajas de la barra sin cambiar el resto del
//! código, y dibuja en Cairo:
//! - el fondo de cristal squircle (`n = 4.2`, igual que las esquinas de la ventana), con radio
//!   **concéntrico** al de la ventana: `radio_ventana − separación al borde`;
//! - el resaltado del botón en hover/pulsado/activo, también squircle y concéntrico a la cápsula:
//!   `radio_cápsula − margen interior`.
//!
//! Los separadores verticales se ocultan junto al botón resaltado, como en Finder.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;

fn squircle_path(cr: &gtk4::cairo::Context, w: f64, h: f64, radius: f64) {
    malus_de_common::icon_selection::squircle_path_4corners(cr, 0.0, 0.0, w, h, radius, true, true, true, true);
}

/// Separación entre la cápsula y el borde de la ventana (= padding de `.branches-header-toolbar`).
pub const TOOLBAR_EDGE_GAP: f64 = 8.0;

const DIVIDER_CLASS: &str = "branches-pill-divider";

pub use crate::tokens::concentric_radius;

/// Radio de la cápsula de la barra de herramientas según el radio de ventana configurado.
pub fn toolbar_pill_radius(height: f64) -> f64 {
    let window_r = malus_de_common::config::DisplaysConfig::current_window_corner_radius();
    concentric_radius(window_r, TOOLBAR_EDGE_GAP, height)
}

/// Tema oscuro si el color de primer plano del widget es claro (vale con libadwaita o sin él).
pub fn widget_is_dark(widget: &impl IsA<gtk4::Widget>) -> bool {
    let fg = widget.as_ref().color();
    (0.299 * fg.red() + 0.587 * fg.green() + 0.114 * fg.blue()) > 0.5
}

/// Rellena y perfila la superficie de cristal en `(0, 0, w, h)` con radio squircle `radius`.
pub fn paint_glass_surface(cr: &gtk4::cairo::Context, w: f64, h: f64, radius: f64, dark: bool) {
    if cr.save().is_ok() {
        squircle_path(cr, w, h, radius);
        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
        } else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.94);
        }
        let _ = cr.fill();
        let _ = cr.restore();
    }
    paint_glass_rim(cr, w, h, radius, dark);
    if cr.save().is_ok() {
        let inset = 0.5;
        cr.translate(inset, inset);
        squircle_path(
            cr,
            (w - inset * 2.0).max(1.0),
            (h - inset * 2.0).max(1.0),
            (radius - inset).max(0.0),
        );
        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.13);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.07);
        }
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let _ = cr.restore();
    }
}

/// Alto común de los campos de búsqueda (buscador de Branches y filtro de Ajustes): el de las
/// cápsulas de la barra de herramientas (medidas de Finder).
pub const SEARCH_FIELD_HEIGHT: i32 = 37;
/// Grosor del borde de un campo de texto en reposo.
pub const INPUT_BORDER_WIDTH: f64 = 1.5;
/// Grosor del anillo de acento de un campo de texto con el foco.
pub const INPUT_FOCUS_RING_WIDTH: f64 = 2.5;

/// Contorno compartido de los campos de texto de cristal (Branches y Ajustes). El relleno lo pinta
/// cada llamador antes. Sin foco: brillo Liquid Glass y borde de [`INPUT_BORDER_WIDTH`]. Con foco:
/// anillo de color de acento de [`INPUT_FOCUS_RING_WIDTH`] (sin brillo, como en macOS).
pub fn paint_glass_input_outline(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    radius: f64,
    dark: bool,
    focused: bool,
) {
    if !focused {
        paint_glass_rim(cr, w, h, radius, dark);
    }
    let lw = if focused { INPUT_FOCUS_RING_WIDTH } else { INPUT_BORDER_WIDTH };
    if cr.save().is_ok() {
        let inset = lw / 2.0;
        cr.translate(inset, inset);
        squircle_path(
            cr,
            (w - lw).max(1.0),
            (h - lw).max(1.0),
            (radius - inset).max(0.0),
        );
        if focused {
            let (r, g, b) = malus_de_common::config::load_accent_color();
            cr.set_source_rgba(r, g, b, if dark { 0.85 } else { 0.80 });
        } else if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.12);
        }
        cr.set_line_width(lw);
        let _ = cr.stroke();
        let _ = cr.restore();
    }
}

/// Brillo Liquid Glass (el mismo de los menús, del Dock y del compositor): un velo suave en las
/// zonas curvas superior e inferior y 4 capas emplumadas de reflejo que abrazan las curvas y se
/// desvanecen en los laterales.
pub fn paint_glass_rim(cr: &gtk4::cairo::Context, w: f64, h: f64, radius: f64, dark: bool) {
    if w < 4.0 || h < 4.0 || cr.save().is_err() {
        return;
    }
    let reduce = malus_de_common::config::load_reduce_transparency();
    let r = radius.min(w / 2.0).min(h / 2.0);
    let curve_span = (r * 0.92).max(16.0).min(h * 0.44);
    let top_stop = (curve_span / h).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    squircle_path(cr, w, h, r);
    cr.clip();

    if !reduce {
        let (ts, bs) = if dark { (0.055, 0.03) } else { (0.12, 0.06) };
        let sheen = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, ts);
        sheen.add_color_stop_rgba((top_stop * 0.68).min(0.45), 1.0, 1.0, 1.0, ts * 0.22);
        sheen.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
        sheen.add_color_stop_rgba((1.0 - top_stop * 0.55).max(0.55), 1.0, 1.0, 1.0, bs * 0.25);
        sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, bs);
        let _ = cr.set_source(&sheen);
        cr.rectangle(0.0, 0.0, w, h);
        let _ = cr.fill();
    }

    let (top_peak, bot_peak) = match (reduce, dark) {
        (true, true) => (0.14, 0.08),
        (true, false) => (0.22, 0.14),
        (false, true) => (0.24, 0.15),
        (false, false) => (0.34, 0.22),
    };
    // (separación hacia dentro, grosor de línea, multiplicador de intensidad)
    let layers: [(f64, f64, f64); 4] = [
        (1.80, 5.2, 0.22),
        (1.20, 3.0, 0.34),
        (0.75, 1.3, 0.52),
        (0.55, 0.9, 0.78),
    ];
    for (inset, line_width, mult) in layers {
        let (iw, ih) = (w - inset * 2.0, h - inset * 2.0);
        if iw <= 2.0 || ih <= 2.0 {
            continue;
        }
        cr.save().ok();
        cr.translate(inset, inset);
        squircle_path(cr, iw, ih, (r - inset).max(1.0));
        cr.restore().ok();
        let grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        let (tp, bp) = ((top_peak * mult).min(1.0), (bot_peak * mult).min(1.0));
        grad.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, tp);
        grad.add_color_stop_rgba(top_stop * 0.39, 1.0, 1.0, 1.0, tp * 0.62);
        grad.add_color_stop_rgba(top_stop * 0.78, 1.0, 1.0, 1.0, tp * 0.12);
        grad.add_color_stop_rgba(top_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.28, 1.0, 1.0, 1.0, bp * 0.15);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.65, 1.0, 1.0, 1.0, bp * 0.65);
        grad.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, bp);
        cr.set_line_width(line_width);
        let _ = cr.set_source(&grad);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
}

/// Primer `Button` del subárbol (el propio widget, el botón interno de un `MenuButton` o el de
/// una ranura personalizable de la barra).
fn find_button(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
    if widget.is::<gtk4::Button>() {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(b) = find_button(&c) {
            return Some(b);
        }
        child = c.next_sibling();
    }
    None
}

#[derive(Clone, Copy, PartialEq)]
enum Highlight {
    Hover,
    Pressed,
}

fn highlight_of(child: &gtk4::Widget) -> Option<Highlight> {
    if !child.is_visible() || child.has_css_class(DIVIDER_CLASS) {
        return None;
    }
    let button = find_button(child)?;
    if !button.is_sensitive() {
        return None;
    }
    let flags = button.state_flags();
    if flags.intersects(gtk4::StateFlags::ACTIVE | gtk4::StateFlags::CHECKED)
        || button.has_css_class("active")
    {
        Some(Highlight::Pressed)
    } else if flags.contains(gtk4::StateFlags::PRELIGHT) {
        Some(Highlight::Hover)
    } else {
        None
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct GlassPill;

    #[glib::object_subclass]
    impl ObjectSubclass for GlassPill {
        const NAME: &'static str = "MalusGlassPill";
        type Type = super::GlassPill;
        type ParentType = gtk4::Box;
    }

    impl ObjectImpl for GlassPill {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.add_css_class("branches-toolbar-pill");
            obj.set_valign(gtk4::Align::Center);

            // Redibujar al entrar/salir/moverse: el resaltado sigue al estado PRELIGHT de cada botón.
            let motion = gtk4::EventControllerMotion::new();
            let weak = obj.downgrade();
            let redraw = move || {
                if let Some(p) = weak.upgrade() {
                    p.queue_draw();
                }
            };
            let r1 = redraw.clone();
            motion.connect_enter(move |_, _, _| r1());
            let r2 = redraw.clone();
            motion.connect_motion(move |_, _, _| r2());
            let r3 = redraw.clone();
            motion.connect_leave(move |_| r3());
            obj.add_controller(motion);

            // Clic: el estado ACTIVE cambia durante la pulsación.
            let click = gtk4::GestureClick::new();
            click.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let r4 = redraw.clone();
            click.connect_pressed(move |_, _, _, _| r4());
            let r5 = redraw;
            click.connect_released(move |_, _, _, _| r5());
            obj.add_controller(click);
        }
    }

    impl WidgetImpl for GlassPill {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            // En GTK4 el origen del snapshot es la caja de contenido (sin padding): la cápsula
            // debe cubrir la caja completa, con su margen interior, así que usamos los límites
            // del propio widget (border box), que empiezan en (−padding, −padding).
            let Some(outer) = obj.compute_bounds(&*obj) else { return };
            let (ox, oy) = (outer.x() as f64, outer.y() as f64);
            let w = outer.width() as f64;
            let h = outer.height() as f64;
            let children: Vec<gtk4::Widget> = {
                let mut v = Vec::new();
                let mut c = obj.first_child();
                while let Some(ch) = c {
                    c = ch.next_sibling();
                    v.push(ch);
                }
                v
            };
            if w < 2.0 || h < 2.0 || !children.iter().any(|c| c.is_visible()) {
                return;
            }

            let pill_r = toolbar_pill_radius(h);
            let dark = widget_is_dark(&*obj);

            // Sombra suave bajo la cápsula (las esquinas casi siempre son cápsula completa, así
            // que un rectángulo redondeado circular basta para la sombra difusa).
            let bounds = outer;
            let rr = gtk4::gsk::RoundedRect::from_rect(bounds, pill_r as f32);
            let shadow = gtk4::gdk::RGBA::new(0.0, 0.0, 0.0, if dark { 0.22 } else { 0.07 });
            snapshot.append_outset_shadow(&rr, &shadow, 0.0, 1.0, 0.0, 5.0);

            let highlights: Vec<Option<Highlight>> = children.iter().map(highlight_of).collect();

            let cr = snapshot.append_cairo(&bounds);
            cr.translate(ox, oy);
            paint_glass_surface(&cr, w, h, pill_r, dark);

            for (child, hl) in children.iter().zip(&highlights) {
                let Some(hl) = hl else { continue };
                let Some(b) = child.compute_bounds(&*obj) else { continue };
                // Coordenadas relativas a la esquina exterior de la cápsula.
                let (bx, by, bw, bh) = (
                    b.x() as f64 - ox,
                    b.y() as f64 - oy,
                    b.width() as f64,
                    b.height() as f64,
                );
                if bw < 1.0 || bh < 1.0 {
                    continue;
                }
                // Margen interior real entre cápsula y botón → radio concéntrico.
                let inset = by.min(bx).max(0.0);
                let inner_r = (pill_r - inset).clamp(0.0, bh / 2.0);
                let alpha = match (hl, dark) {
                    (Highlight::Hover, false) => 0.065,
                    (Highlight::Pressed, false) => 0.11,
                    (Highlight::Hover, true) => 0.10,
                    (Highlight::Pressed, true) => 0.16,
                };
                if cr.save().is_ok() {
                    cr.translate(bx, by);
                    squircle_path(&cr, bw, bh, inner_r);
                    if dark {
                        cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
                    } else {
                        cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
                    }
                    let _ = cr.fill();
                    let _ = cr.restore();
                }
            }
            drop(cr);

            // Hijos; el separador desaparece junto a un botón resaltado.
            for (i, child) in children.iter().enumerate() {
                if child.has_css_class(DIVIDER_CLASS) {
                    let prev_hl = i > 0 && highlights[i - 1].is_some();
                    let next_hl = highlights.get(i + 1).is_some_and(|h| h.is_some());
                    if prev_hl || next_hl {
                        continue;
                    }
                }
                obj.snapshot_child(child, snapshot);
            }
        }
    }

    impl BoxImpl for GlassPill {}
}

glib::wrapper! {
    pub struct GlassPill(ObjectSubclass<imp::GlassPill>)
        @extends gtk4::Box, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

impl GlassPill {
    /// Cápsula horizontal vacía, ya como `GtkBox` para encajar en el código existente.
    pub fn new_box() -> gtk4::Box {
        let pill: Self = glib::Object::builder()
            .property("orientation", gtk4::Orientation::Horizontal)
            .property("spacing", 0)
            .build();
        pill.upcast()
    }
}

/// Redibuja las cápsulas de un árbol de widgets (p. ej. tras cambiar el radio de la ventana).
pub fn redraw_pills_in(root: &gtk4::Widget) {
    if root.is::<GlassPill>() {
        root.queue_draw();
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        redraw_pills_in(&c);
        child = c.next_sibling();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concentric_radius_subtracts_gap_and_caps_at_half_height() {
        // Ventana 32 px, separación 10 px → 22 px, pero una cápsula de 36 px se queda en 18.
        assert_eq!(concentric_radius(32.0, 10.0, 36.0), 18.0);
        // Ventana 20 px → 10 px (squircle visible, no cápsula).
        assert_eq!(concentric_radius(20.0, 10.0, 36.0), 10.0);
        // Ventana más pequeña que la separación → esquinas rectas.
        assert_eq!(concentric_radius(6.0, 10.0, 36.0), 0.0);
    }
}



/// Campo de texto de cristal: cápsula squircle con relleno de cristal, brillo y borde, que pasa
/// a anillo de acento con el foco ([`paint_glass_input_outline`]). `field` es el campo (o una
/// caja con un icono y el campo); queda transparente con la clase `mui-glass-input`, y su
/// relleno y tamaño de letra los pone cada app. Sin `radius`, el radio concéntrico de las
/// cápsulas de la barra ([`toolbar_pill_radius`]).
pub fn input_shell(field: &impl IsA<gtk4::Widget>, height: i32, radius: Option<f64>) -> gtk4::Overlay {
    crate::style::ensure();
    let field = field.as_ref();
    field.add_css_class("mui-glass-input");
    let shell = gtk4::Overlay::builder().height_request(height).valign(gtk4::Align::Center).vexpand(false).build();
    let bg = gtk4::DrawingArea::builder().hexpand(true).vexpand(true).can_target(false).build();
    let focus = gtk4::EventControllerFocus::new();
    focus.connect_enter(glib::clone!(#[weak] bg, move |_| bg.queue_draw()));
    focus.connect_leave(glib::clone!(#[weak] bg, move |_| bg.queue_draw()));
    field.add_controller(focus.clone());
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let dark = widget_is_dark(area);
        let radius = radius.map(|r| r.min(h / 2.0)).unwrap_or_else(|| toolbar_pill_radius(h));
        if cr.save().is_ok() {
            squircle_path(cr, w, h, radius);
            cr.set_source_rgba(1.0, 1.0, 1.0, if dark { 0.10 } else { 0.94 });
            let _ = cr.fill();
            let _ = cr.restore();
        }
        paint_glass_input_outline(cr, w, h, radius, dark, focus.contains_focus());
    });
    shell.set_overflow(gtk4::Overflow::Hidden);
    shell.set_child(Some(&bg));
    shell.add_overlay(field);
    shell.set_measure_overlay(field, false);
    shell
}
