//! Casilla de verificación estilo macOS (`checkbox::new`): cuadrado squircle `15 × 15 px`
//! dibujado en Cairo (`n = 4.2`), relleno con el color de énfasis al marcarse y tilde blanca
//! nítida, sobre un `ToggleButton` sin cromo de GTK.

use crate::paint;
use crate::shape;
use crate::tokens::Rgba;
use gtk4::cairo::{LineCap, LineJoin};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, DrawingArea, Label, Orientation, StateFlags, ToggleButton};

/// Lado del recuadro squircle de la casilla, en píxeles lógicos.
const BOX_SIZE: i32 = 15;
/// Lado en [`small`]: el alto de las mayúsculas de un texto de 13 px, y un poco más.
const SMALL_BOX_SIZE: i32 = 12;
/// Separación entre el recuadro y la etiqueta.
const SPACING: i32 = 8;
/// Margen izquierdo para alinear una descripción secundaria con el texto de la casilla.
pub const LABEL_OFFSET: i32 = BOX_SIZE + SPACING;

/// Crea una casilla de verificación estilo macOS con `label` y estado inicial `active`.
pub fn new(label: &str, active: bool) -> ToggleButton {
    with_size(label, active, BOX_SIZE)
}

/// Como [`new`], con el recuadro más pequeño, a la medida del texto.
pub fn small(label: &str, active: bool) -> ToggleButton {
    with_size(label, active, SMALL_BOX_SIZE)
}

fn with_size(label: &str, active: bool, size: i32) -> ToggleButton {
    crate::style::ensure();
    let btn = ToggleButton::builder()
        .active(active)
        .has_frame(false)
        .halign(Align::Start)
        .valign(Align::Center)
        .css_classes(["mui-button", "mui-checkbox", crate::TAB_STOP_CLASS])
        .build();

    let box_area = DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .valign(Align::Center)
        .can_target(false)
        .build();
    paint::repaint_on_accent_change(&box_area);

    let weak = btn.downgrade();
    box_area.set_draw_func(move |area, cr, w, h| {
        let Some(btn) = weak.upgrade() else { return };
        draw_box(cr, area, &btn, f64::from(w), f64::from(h));
    });

    let area_toggled = box_area.clone();
    btn.connect_toggled(move |_| area_toggled.queue_draw());
    let area_state = box_area.clone();
    btn.connect_state_flags_changed(move |_, _| area_state.queue_draw());

    let row = GtkBox::new(Orientation::Horizontal, SPACING);
    row.set_valign(Align::Center);
    row.append(&box_area);
    if !label.is_empty() {
        let text = Label::builder()
            .label(label)
            .xalign(0.0)
            .valign(Align::Center)
            .css_classes(["mui-checkbox-label"])
            .build();
        row.append(&text);
    }
    btn.set_child(Some(&row));
    btn
}

fn draw_box(cr: &gtk4::cairo::Context, area: &DrawingArea, btn: &ToggleButton, w: f64, h: f64) {
    let side = w.min(h);
    if side < 4.0 {
        return;
    }
    let ox = (w - side) * 0.5;
    let oy = (h - side) * 0.5;
    // Con superelipse n = 4.2, el radio ~0.46·lado (el mismo que las baldosas del Dock)
    // produce esquinas claramente redondeadas y suaves en formato squircle.
    let radius = side * 0.46;

    let flags = btn.state_flags();
    let checked = btn.is_active();
    let hover = flags.contains(StateFlags::PRELIGHT);
    let pressed = flags.contains(StateFlags::ACTIVE);
    let disabled = !btn.is_sensitive();
    let backdrop = flags.contains(StateFlags::BACKDROP);
    let fg = paint::foreground(area);
    let dim = if disabled { 0.45 } else { 1.0 };

    if checked {
        let fill = if backdrop {
            fg.with_alpha(0.22 * dim)
        } else {
            let mut acc = paint::theme_accent(area);
            if pressed {
                acc = acc.scaled(0.88);
            }
            acc.with_alpha(acc.a * dim)
        };
        shape::squircle(cr, ox, oy, side, side, radius);
        shape::fill(cr, fill);

        // Tilde nítida centrada: oscura sobre acentos claros (amarillo de Notas) y blanca sobre oscuros.
        let check_color = if backdrop {
            fg.with_alpha(0.76 * dim)
        } else if paint::is_light(fill) {
            Rgba::new(0.114, 0.114, 0.122, 0.96 * dim)
        } else {
            Rgba::new(1.0, 1.0, 1.0, 0.98 * dim)
        };
        cr.save().ok();
        cr.set_source_rgba(check_color.r, check_color.g, check_color.b, check_color.a);
        cr.set_line_width((side * 0.125).max(1.5));
        cr.set_line_cap(LineCap::Round);
        cr.set_line_join(LineJoin::Round);
        cr.move_to(ox + side * 0.24, oy + side * 0.53);
        cr.line_to(ox + side * 0.42, oy + side * 0.71);
        cr.line_to(ox + side * 0.76, oy + side * 0.31);
        let _ = cr.stroke();
        cr.restore().ok();
    } else {
        // Sin borde duro: relleno suave translúcido igual que `menubar-check` en Ajustes (0.12 / 0.18 hover).
        let fill_alpha = if pressed {
            0.24
        } else if hover {
            0.18
        } else {
            0.12
        };
        shape::squircle(cr, ox, oy, side, side, radius);
        shape::fill(cr, fg.with_alpha(fill_alpha * dim));
    }
}
