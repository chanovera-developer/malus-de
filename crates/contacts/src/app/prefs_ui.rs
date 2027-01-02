//! Piezas de la ventana de Configuración de Contactos: iconos de las secciones, colocación de los
//! controles, cambio de tamaño animado y hoja de etiqueta personalizada.

use super::modals::SettingsTab;
use gtk4::cairo::{Context, LineJoin};
use gtk4::prelude::*;
use gtk4::{glib, Align, Box as GtkBox, Button, DrawingArea, Entry, Fixed, Label, Orientation, Stack, Widget, Window};
use malus_de_common::i18n::t;
use malus_de_ui::bubble::Bubble;
use malus_de_ui::modal::{self, Scrim};
use malus_de_ui::{field, shape};
use std::cell::{Cell, RefCell};
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

/// Alto de la cabecera: título, secciones y la línea que las separa del contenido.
pub(super) const HEADER_H: i32 = 89;
/// Alto de la celda en la que se centra cada control.
const CELL_H: i32 = 28;
/// Duración del cambio de tamaño al pasar de una sección a otra (medida en la grabación de macOS).
const RESIZE_MS: f64 = 200.0;

/// Tamaño de la ventana en cada sección. El alto de Plantilla es el mínimo: crece con su ficha.
pub(super) const fn window_size(tab: SettingsTab) -> (i32, i32) {
    match tab {
        SettingsTab::General => (563, 371),
        SettingsTab::Accounts => (530, 477),
        SettingsTab::Template => (524, 300),
        SettingsTab::VCard => (538, 268),
    }
}

/// Icono de una sección, del color del texto de su botón.
pub(super) fn tab_icon(tab: SettingsTab) -> Widget {
    if tab == SettingsTab::General {
        return gtk4::Image::builder().icon_name("emblem-system-symbolic").pixel_size(22).build().upcast();
    }
    let area = DrawingArea::builder().content_width(26).content_height(22).halign(Align::Center).build();
    area.set_draw_func(move |area, cr, w, h| {
        let c = area.color();
        cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), c.alpha().into());
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        if tab == SettingsTab::Accounts {
            at_sign(cr, cx, cy, 21.0);
            return;
        }
        // Tarjeta: a la izquierda, el hueco de la foto (o una persona en vCard); a la derecha, «@».
        cr.set_line_width(1.5);
        cr.set_line_join(LineJoin::Round);
        shape::squircle(cr, cx - 11.0, cy - 8.25, 22.0, 16.5, 3.4);
        let _ = cr.stroke();
        let (x, y) = (cx - 7.7, cy - 3.7);
        if tab == SettingsTab::Template {
            cr.set_line_width(1.3);
            cr.rectangle(x + 0.65, y + 0.65, 6.1, 6.1);
            let _ = cr.stroke();
        } else {
            // La silueta queda en hueco sobre el cuadro lleno.
            cr.push_group();
            cr.rectangle(x, y, 7.4, 7.4);
            let _ = cr.fill();
            cr.set_operator(gtk4::cairo::Operator::DestOut);
            cr.arc(x + 3.7, y + 2.8, 1.45, 0.0, TAU);
            let _ = cr.fill();
            cr.arc(x + 3.7, y + 7.7, 2.7, PI, TAU);
            let _ = cr.fill();
            let _ = cr.pop_group_to_source();
            let _ = cr.paint();
            cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), c.alpha().into());
        }
        at_sign(cr, cx + 4.6, cy, 8.6);
    });
    area.upcast()
}

/// «@» de trazo: el círculo de la «a», su rabo y el anillo abierto. `d` es el diámetro.
fn at_sign(cr: &Context, cx: f64, cy: f64, d: f64) {
    let line = (d * 0.075).max(1.0);
    let (r, inner) = ((d - line) / 2.0, d * 0.19);
    cr.set_line_width(line);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.arc(cx, cy, inner, 0.0, TAU);
    let _ = cr.stroke();
    // Rabo de la «a» y anillo, de un trazo: baja, engancha con el anillo y da la vuelta.
    cr.move_to(cx + inner, cy - inner);
    cr.line_to(cx + inner, cy + inner * 0.35);
    cr.curve_to(cx + inner, cy + inner * 1.55, cx + r, cy + inner * 1.45, cx + r, cy);
    cr.arc_negative(cx, cy, r, 0.0, PI * 0.30);
    let _ = cr.stroke();
}

/// Pone `child` en `pane` con el borde izquierdo en `x` y centrado en la altura `cy`, las dos
/// medidas desde la esquina de la ventana. Con `width` > 0 ocupa ese ancho.
pub(super) fn place(pane: &Fixed, child: &impl IsA<Widget>, x: i32, cy: f64, width: i32) {
    let cell = GtkBox::new(Orientation::Horizontal, 0);
    cell.set_size_request(width.max(-1), CELL_H);
    child.set_valign(Align::Center);
    if width > 0 {
        child.set_hexpand(true);
    }
    cell.append(child);
    pane.put(&cell, f64::from(x), cy - f64::from(HEADER_H) - f64::from(CELL_H) / 2.0);
}

/// Pone a 11 px el texto de un control de `malus-de-ui`, cuya hoja manda sobre la de la app.
pub(super) fn small_text(control: &impl IsA<Widget>) {
    let mut child = control.as_ref().first_child();
    while let Some(c) = child {
        if let Some(label) = c.downcast_ref::<Label>() {
            let attrs = gtk4::pango::AttrList::new();
            attrs.insert(gtk4::pango::AttrSize::new_size_absolute(11 * gtk4::pango::SCALE));
            label.set_attributes(Some(&attrs));
        }
        small_text(&c);
        child = c.next_sibling();
    }
}

/// Etiqueta de un control, alineada a la derecha en `right`.
pub(super) fn place_label(pane: &Fixed, text: &str, right: i32, cy: f64, css: &str) {
    let label = Label::builder().label(text).xalign(1.0).css_classes([css]).build();
    place(pane, &label, 0, cy, right);
}

/// Botón `?` redondo con su explicación, centrado en (`cx`, `cy`).
pub(super) fn place_help(pane: &Fixed, text: &'static str, cx: i32, cy: f64) {
    let btn = Button::builder().label("?").css_classes(["ct-tpl-help-btn"]).build();
    btn.set_focus_on_click(false);
    btn.connect_clicked(move |anchor| {
        let bubble = Bubble::menu();
        bubble.popover.set_parent(anchor);
        bubble.body.append(
            &Label::builder()
                .label(text)
                .wrap(true)
                .max_width_chars(34)
                .xalign(0.0)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(8)
                .margin_end(8)
                .build(),
        );
        bubble.popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        bubble.popover.popup();
    });
    place(pane, &btn, cx - 12, cy, 24);
}

/// Parte del recorrido hecha en el instante `t` (de 0 a 1): arranca y frena suave.
fn ease(t: f64) -> f64 {
    (1.0 - (PI * t.clamp(0.0, 1.0)).cos()) / 2.0
}

/// Cambia de sección como macOS: el contenido desaparece al momento, la ventana va al tamaño de la
/// nueva con la esquina superior izquierda quieta, y al llegar aparecen su contenido y su título.
pub(super) struct Resizer {
    window: Window,
    title: Label,
    body: GtkBox,
    stack: Stack,
    size: Cell<(f64, f64)>,
    /// Cada cambio lleva un número: el que ya no es el último se detiene.
    turn: Cell<u64>,
    /// Sección a la vista, o a la que se está yendo.
    current: Cell<&'static str>,
    /// Secciones cuyo tamaño depende de lo que contienen.
    fits: RefCell<Vec<(&'static str, Fit)>>,
}

/// Calcula el tamaño de la ventana para lo que contiene una sección.
type Fit = Box<dyn Fn() -> (i32, i32)>;

/// Página vacía que se ve mientras la ventana cambia de tamaño.
const BLANK: &str = "blank";

impl Resizer {
    pub(super) fn new(window: &Window, title: &Label, root: &GtkBox) -> Rc<Self> {
        let stack = Stack::builder().hhomogeneous(false).vhomogeneous(false).hexpand(true).vexpand(true).build();
        stack.add_named(&GtkBox::new(Orientation::Vertical, 0), Some(BLANK));
        let body = GtkBox::new(Orientation::Vertical, 0);
        body.append(&stack);
        root.append(&body);
        Rc::new(Self {
            window: window.clone(),
            title: title.clone(),
            body,
            stack,
            size: Cell::new((0.0, 0.0)),
            turn: Cell::new(0),
            current: Cell::new(""),
            fits: RefCell::default(),
        })
    }

    pub(super) fn add(&self, name: &str, pane: &impl IsA<Widget>) {
        self.stack.add_named(pane, Some(name));
    }

    /// La sección `name` mide lo que diga `fit`, en vez de un tamaño fijo.
    pub(super) fn fit(&self, name: &'static str, fit: impl Fn() -> (i32, i32) + 'static) {
        self.fits.borrow_mut().push((name, Box::new(fit)));
    }

    fn fitted(&self, name: &str) -> Option<(i32, i32)> {
        self.fits.borrow().iter().find(|(n, _)| *n == name).map(|(_, fit)| fit())
    }

    /// Ha cambiado el contenido de la sección `name`: si está a la vista, la ventana se ajusta a él.
    pub(super) fn refit(self: &Rc<Self>, name: &'static str) {
        if self.current.get() != name {
            return;
        }
        if let Some(size) = self.fitted(name) {
            self.go_to(size, None);
        }
    }

    fn apply(&self, (w, h): (f64, f64)) {
        self.size.set((w, h));
        let (w, h) = (w.round() as i32, h.round() as i32);
        self.body.set_size_request(w, h - HEADER_H);
        self.window.set_default_size(w, h);
    }

    fn arrive(&self, name: &str, title: &str) {
        self.stack.set_visible_child_name(name);
        self.title.set_label(title);
        // La barra de menús toma de aquí el nombre de la app, lo que va tras la raya.
        self.window.set_title(Some(&format!("{title} — {}", t("contacts.app_name"))));
    }

    /// Va a la sección `name`, de tamaño `size` si no depende de su contenido. Sin `animate`, o con
    /// las animaciones apagadas, de golpe.
    pub(super) fn show(self: &Rc<Self>, name: &'static str, title: &'static str, size: (i32, i32), animate: bool) {
        self.current.set(name);
        let size = self.fitted(name).unwrap_or(size);
        if animate {
            self.go_to(size, Some((name, title)));
        } else {
            self.turn.set(self.turn.get() + 1);
            self.apply((f64::from(size.0), f64::from(size.1)));
            self.arrive(name, title);
        }
    }

    /// Lleva la ventana a `size`. Con `page`, vacía mientras dura y con esa sección al llegar.
    fn go_to(self: &Rc<Self>, size: (i32, i32), page: Option<(&'static str, &'static str)>) {
        let to = (f64::from(size.0), f64::from(size.1));
        let from = self.size.get();
        // De camino a la sección no se la interrumpe.
        if page.is_none() && (from == to || self.stack.visible_child_name().as_deref() == Some(BLANK)) {
            return;
        }
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let arrive = move |me: &Self| {
            me.apply(to);
            if let Some((name, title)) = page {
                me.arrive(name, title);
            }
        };
        if !self.window.settings().is_gtk_enable_animations() || !self.window.is_mapped() {
            arrive(self);
            return;
        }
        if page.is_some() {
            self.stack.set_visible_child_name(BLANK);
        }
        let me = Rc::downgrade(self);
        let start = Cell::new(None::<i64>);
        self.body.add_tick_callback(move |_, clock| {
            let Some(me) = me.upgrade().filter(|me| me.turn.get() == turn) else {
                return glib::ControlFlow::Break;
            };
            let now = clock.frame_time();
            let begun = start.get().unwrap_or(now);
            start.set(Some(begun));
            let at = (now - begun) as f64 / 1000.0 / RESIZE_MS;
            if at >= 1.0 {
                arrive(&me);
                return glib::ControlFlow::Break;
            }
            let k = ease(at);
            me.apply((from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k));
            glib::ControlFlow::Continue
        });
    }
}

thread_local! {
    /// Velo de cada ventana que puede tener hojas encima.
    static SCRIMS: RefCell<Vec<(glib::WeakRef<Window>, Scrim)>> = const { RefCell::new(Vec::new()) };
}

/// Apunta el velo de `window`, para oscurecerla cuando se le abra una hoja.
pub(super) fn register_scrim(window: &impl IsA<Window>, scrim: &Scrim) {
    SCRIMS.with_borrow_mut(|list| {
        list.retain(|(w, _)| w.upgrade().is_some());
        list.push((window.as_ref().downgrade(), scrim.clone()));
    });
}

/// Hoja «Agregar etiqueta personalizada» sobre la ventana de `anchor`.
pub(super) fn ask_custom_label(anchor: &impl IsA<Widget>, on_ok: impl Fn(String) + 'static) {
    let Some(parent) = anchor.root().and_downcast::<Window>() else { return };
    let win = Window::builder()
        .transient_for(&parent)
        .modal(true)
        .decorated(false)
        .resizable(false)
        .default_width(282)
        .title(t("contacts.custom_label_title"))
        .css_classes(["ct-modal-window"])
        .build();

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(18)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .build();
    root.append(
        &Label::builder().label(t("contacts.custom_label_title")).xalign(0.0).css_classes(["ct-modal-title"]).build(),
    );
    let entry = Entry::builder().hexpand(true).build();
    root.append(&field::wrap(&entry, None));
    let buttons = GtkBox::builder().spacing(8).halign(Align::End).margin_top(2).build();
    let cancel = Button::builder().label(t("common.cancel")).css_classes(["ct-modal-btn"]).build();
    let ok = Button::builder().label("OK").css_classes(["ct-modal-btn", "suggested"]).sensitive(false).build();
    buttons.append(&cancel);
    buttons.append(&ok);
    root.append(&buttons);
    win.set_child(Some(&root));

    {
        let ok = ok.clone();
        entry.connect_changed(move |e| ok.set_sensitive(!e.text().trim().is_empty()));
    }
    {
        let win = win.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(w) = win.upgrade() {
                w.close();
            }
        });
    }
    {
        let (win, entry) = (win.downgrade(), entry.clone());
        ok.connect_clicked(move |_| {
            on_ok(entry.text().trim().to_string());
            if let Some(w) = win.upgrade() {
                w.close();
            }
        });
    }
    modal::keys(&win, Some(&ok));
    let scrim = SCRIMS.with_borrow(|list| {
        list.iter().find(|(w, _)| w.upgrade().as_ref() == Some(&parent)).map(|(_, s)| s.clone())
    });
    match scrim {
        Some(scrim) => scrim.present(&win),
        None => win.present(),
    }
    entry.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_resize_follows_the_recording() {
        // Plantilla → General: milisegundos y parte del recorrido vistos en la grabación.
        for (ms, seen) in [(17.0, 0.01), (33.0, 0.05), (50.0, 0.13), (67.0, 0.25), (83.0, 0.38), (100.0, 0.53), (150.0, 0.91), (200.0, 1.0)] {
            let got = ease(ms / RESIZE_MS);
            assert!((got - seen).abs() < 0.07, "{ms} ms: {got}");
        }
    }
}
