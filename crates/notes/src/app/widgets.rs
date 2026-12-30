//! Piezas pequeñas: botones de la barra, menús con submenús y campos.

use gtk4::prelude::*;
use gtk4::{gdk, glib, Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Overlay, Popover, PositionType};
use malus_de_ui::bubble::{self, Bubble};
use malus_de_ui::tokens::Rgba;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Un icono de la app.
pub fn image(id: &str, size: i32) -> gtk4::Image {
    gtk4::Image::builder().icon_name(format!("notes-{id}-symbolic")).pixel_size(size).build()
}

/// Botón de la barra de herramientas.
pub fn tool(id: &str, tip: &str, action: Option<&str>) -> Button {
    let b = Button::builder().child(&image(id, 16)).tooltip_text(tip).has_frame(false).valign(Align::Center).css_classes(["nt-tool"]).build();
    b.set_focus_on_click(false);
    if let Some(a) = action {
        b.set_action_name(Some(&format!("app.{a}")));
    }
    b
}

pub fn capsule(children: &[&Button]) -> GtkBox {
    let p = malus_de_ui::glass::GlassPill::new_box();
    p.add_css_class("nt-pill");
    p.set_valign(Align::Center);
    children.iter().for_each(|c| p.append(*c));
    p
}

pub fn label(text: &str, class: &str) -> Label {
    Label::builder().label(text).xalign(0.0).css_classes([class]).build()
}

/// Una línea que se corta si no cabe.
pub fn line(text: &str, class: &str) -> Label {
    let l = label(text, class);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    l
}

/// Texto en varias líneas.
pub fn para(text: &str, class: &str, chars: i32) -> Label {
    Label::builder().label(text).xalign(0.0).wrap(true).wrap_mode(gtk4::pango::WrapMode::WordChar).max_width_chars(chars).css_classes([class]).build()
}

/// Campo de texto de diálogo estilo macOS: fondo limpio (`@view_bg_color`), esquinas squircle y
/// halo dorado de foco al activarse.
pub fn sheet_entry(text: &str, chars: i32) -> (Overlay, gtk4::Entry) {
    const RING: f64 = 3.0;
    const RADIUS: f64 = 7.0;
    let e = gtk4::Entry::builder()
        .text(text)
        .width_chars(chars)
        .has_frame(false)
        .margin_top(RING as i32)
        .margin_bottom(RING as i32)
        .margin_start(RING as i32)
        .margin_end(RING as i32)
        .css_classes(["flat", "nt-entry"])
        .build();
    let bg = DrawingArea::builder().can_target(false).build();
    let weak = e.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(field) = weak.upgrade() else { return };
        let (w, h) = (f64::from(w), f64::from(h));
        let (iw, ih) = (w - 2.0 * RING, h - 2.0 * RING);
        if iw <= 2.0 || ih <= 2.0 {
            return;
        }
        let r = RADIUS.min(ih * 0.5);
        let focused = field.state_flags().contains(gtk4::StateFlags::FOCUS_WITHIN);
        let fg = malus_de_ui::paint::foreground(area);
        let fill = malus_de_ui::paint::theme_color(area, "view_bg_color")
            .unwrap_or_else(|| if malus_de_ui::glass::widget_is_dark(area) { Rgba::new(0.16, 0.16, 0.17, 1.0) } else { Rgba::new(1.0, 1.0, 1.0, 1.0) });
        let accent = malus_de_ui::paint::theme_accent(area);
        if focused {
            if cr.save().is_ok() {
                malus_de_ui::shape::squircle(cr, RING, RING, iw, ih, r);
                cr.rectangle(0.0, 0.0, w, h);
                cr.set_fill_rule(gtk4::cairo::FillRule::EvenOdd);
                cr.clip();
                malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, r + RING);
                malus_de_ui::shape::fill(cr, accent.with_alpha(0.42));
                let _ = cr.restore();
            }
            malus_de_ui::shape::squircle(cr, RING, RING, iw, ih, r);
            malus_de_ui::shape::fill(cr, fill);
            malus_de_ui::shape::hairline(cr, RING, RING, iw, ih, r, accent.with_alpha(0.95));
        } else {
            malus_de_ui::shape::squircle(cr, RING, RING, iw, ih, r);
            malus_de_ui::shape::fill(cr, fill);
            malus_de_ui::shape::hairline(cr, RING, RING, iw, ih, r, fg.with_alpha(0.16));
        }
    });
    let bg_ref = bg.clone();
    e.connect_state_flags_changed(move |_, _| bg_ref.queue_draw());
    let root = Overlay::builder().child(&bg).hexpand(true).build();
    root.add_overlay(&e);
    root.set_measure_overlay(&e, true);
    (root, e)
}

type Later = Rc<RefCell<Option<glib::SourceId>>>;

/// Menú que se hace al abrirse. Las órdenes se lanzan con él ya cerrado.
#[derive(Clone)]
pub struct Menu {
    pub popover: Popover,
    body: GtkBox,
    /// El primero de la cadena, que es el que se cierra al elegir.
    top: glib::WeakRef<Popover>,
    children: Rc<RefCell<Vec<glib::WeakRef<Popover>>>>,
    hover: Later,
    /// Solo reserva la columna de `✓` si al menos una fila de este nivel está marcada.
    has_checks: Rc<Cell<bool>>,
    check_slots: Rc<RefCell<Vec<Label>>>,
}

impl Menu {
    pub fn new() -> Self {
        Self::from_bubble(Bubble::menu())
    }

    /// Menú en globo con pico y borde gris nítido apuntando al botón de la barra (Compartir, Formato…).
    pub fn with_arrow() -> Self {
        Self::from_bubble(Bubble::with_arrow_bordered())
    }

    fn from_bubble(pop: Bubble) -> Self {
        Self {
            top: pop.popover.downgrade(),
            popover: pop.popover,
            body: pop.body,
            children: Rc::default(),
            hover: Rc::default(),
            has_checks: Rc::new(Cell::new(false)),
            check_slots: Rc::default(),
        }
    }

    pub fn set_width(&self, width: i32) {
        self.body.set_width_request(width);
    }

    fn content(&self, text: &str, icon: &str, on: bool) -> GtkBox {
        let row = GtkBox::new(Orientation::Horizontal, 7);
        let mark = Label::builder()
            .label(if on { "✓" } else { "" })
            .width_request(12)
            .visible(self.has_checks.get() || on)
            .build();
        if on && !self.has_checks.replace(true) {
            for slot in self.check_slots.borrow().iter() {
                slot.set_visible(true);
            }
        }
        self.check_slots.borrow_mut().push(mark.clone());
        row.append(&mark);
        if !icon.is_empty() {
            row.append(&image(icon, 15));
        }
        row.append(&Label::builder().label(text).xalign(0.0).hexpand(true).build());
        row
    }

    /// Orden. `icon` es uno de la app, o nada.
    pub fn item(&self, text: &str, icon: &str, on: bool, f: impl Fn() + 'static) -> Button {
        let content = self.content(text, icon, on);
        self.row(&content, f)
    }

    /// Orden con etiqueta de atajo atenuada a la derecha (ej. `⌥⌘{`).
    pub fn item_with_shortcut(&self, text: &str, shortcut: &str, f: impl Fn() + 'static) -> Button {
        let content = self.content(text, "", false);
        if !shortcut.is_empty() {
            let hint = Label::builder()
                .label(shortcut)
                .xalign(1.0)
                .margin_start(18)
                .css_classes(["nt-menu-shortcut"])
                .build();
            content.append(&hint);
        }
        self.row(&content, f)
    }

    /// Orden con un icono simbólico estándar del tema (ej. `edit-copy-symbolic`).
    pub fn themed_item(&self, text: &str, icon_name: &str, f: impl Fn() + 'static) -> Button {
        let row = GtkBox::new(Orientation::Horizontal, 9);
        if !icon_name.is_empty() {
            row.append(&gtk4::Image::builder().icon_name(icon_name).pixel_size(15).build());
        }
        row.append(&Label::builder().label(text).xalign(0.0).hexpand(true).build());
        self.row(&row, f)
    }

    /// Orden de la app con un icono simbólico estándar del tema.
    pub fn themed_action(&self, app: &gtk4::Application, text: &str, icon_name: &str, action: &str) {
        let (a, name) = (app.clone(), action.to_string());
        let b = self.themed_item(text, icon_name, move || a.activate_action(&name, None));
        b.set_sensitive(app.is_action_enabled(action));
    }

    pub fn row(&self, content: &impl IsA<gtk4::Widget>, f: impl Fn() + 'static) -> Button {
        let b = self.button(content);
        let top = self.top.clone();
        let f = Rc::new(f);
        b.connect_clicked(move |_| {
            if let Some(p) = top.upgrade() {
                p.popdown();
            }
            let f = f.clone();
            glib::idle_add_local_once(move || f());
        });
        self.close_children_on(&b);
        b
    }

    fn button(&self, content: &impl IsA<gtk4::Widget>) -> Button {
        let b = Button::builder().child(content).has_frame(false).build();
        malus_de_ui::button::style_menu_row(&b, 8, 4);
        self.body.append(&b);
        b
    }

    /// Pasar por otra fila cierra el submenú abierto, con un margen para ir a él en diagonal.
    fn close_children_on(&self, b: &Button) {
        let (children, hover) = (self.children.clone(), self.hover.clone());
        let enter = gtk4::EventControllerMotion::new();
        enter.connect_enter(move |_, _, _| {
            let children = children.clone();
            later(&hover, 180, move || children.borrow().iter().filter_map(glib::WeakRef::upgrade).for_each(|p| p.popdown()));
        });
        b.add_controller(enter);
    }

    /// Orden de la app: apagada si no se puede usar.
    pub fn action(&self, app: &gtk4::Application, text: &str, icon: &str, action: &str) {
        let (a, name) = (app.clone(), action.to_string());
        let b = self.item(text, icon, false, move || a.activate_action(&name, None));
        b.set_sensitive(app.is_action_enabled(action));
    }

    pub fn sep(&self) {
        self.body.append(&bubble::separator());
    }

    pub fn add(&self, w: &impl IsA<gtk4::Widget>) {
        self.body.append(w);
    }

    /// Submenú: se abre al pasar por su fila o con un clic.
    pub fn sub(&self, text: &str, icon: &str, on: bool, build: impl FnOnce(&Menu)) -> Button {
        let content = self.content(text, icon, on);
        content.append(&gtk4::Image::builder().icon_name("go-next-symbolic").pixel_size(11).build());
        let b = self.button(&content);
        let bubble = Bubble::menu();
        let pop = bubble.popover;
        pop.set_autohide(false);
        pop.set_position(PositionType::Right);
        pop.set_halign(Align::Fill);
        pop.set_valign(Align::Start);
        // Después del cristal, que fija su propio desplazamiento.
        pop.set_offset(-4, -5);
        pop.set_parent(&b);
        malus_de_ui::select::mark_while_open(&b, &pop);
        let sub = Menu {
            popover: pop.clone(),
            body: bubble.body,
            top: self.top.clone(),
            children: Rc::default(),
            hover: self.hover.clone(),
            has_checks: Rc::new(Cell::new(false)),
            check_slots: Rc::default(),
        };
        build(&sub);
        // Dentro del submenú ya no hay nada que cerrar en el de fuera.
        let stay = gtk4::EventControllerMotion::new();
        let hover = self.hover.clone();
        stay.connect_enter(move |_, _, _| cancel(&hover));
        pop.add_controller(stay);
        self.children.borrow_mut().push(pop.downgrade());

        let open = {
            let (children, pop, btn) = (self.children.clone(), pop.downgrade(), b.downgrade());
            Rc::new(move || {
                if !btn.upgrade().is_some_and(|w| w.is_sensitive()) {
                    return;
                }
                let Some(pop) = pop.upgrade().filter(|p| !p.is_visible()) else { return };
                children.borrow().iter().filter_map(glib::WeakRef::upgrade).filter(|p| *p != pop).for_each(|p| p.popdown());
                pop.popup();
            })
        };
        let enter = gtk4::EventControllerMotion::new();
        let (hover, now) = (self.hover.clone(), open.clone());
        enter.connect_enter(move |_, _, _| {
            let now = now.clone();
            later(&hover, 90, move || now());
        });
        b.add_controller(enter);
        b.connect_clicked(move |_| open());
        let pop = pop.downgrade();
        self.popover.connect_closed(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
        });
        b
    }

    pub fn popup(self, anchor: &impl IsA<gtk4::Widget>, at: Option<(f64, f64)>) {
        let (hover, children) = (self.hover, self.children);
        // Los submenús se sueltan con él, y antes: si no, sus filas desaparecen con ellos dentro.
        self.popover.connect_closed(move |_| {
            cancel(&hover);
            let children = children.clone();
            glib::idle_add_local_once(move || {
                for p in children.borrow_mut().drain(..).filter_map(|p| p.upgrade()) {
                    if p.parent().is_some() {
                        p.unparent();
                    }
                }
            });
        });
        popup(&self.popover, anchor, at);
    }
}

fn cancel(slot: &Later) {
    if let Some(id) = slot.borrow_mut().take() {
        id.remove();
    }
}

fn later(slot: &Later, ms: u64, f: impl FnOnce() + 'static) {
    cancel(slot);
    let done = slot.clone();
    let id = glib::timeout_add_local_once(Duration::from_millis(ms), move || {
        done.borrow_mut().take();
        f();
    });
    *slot.borrow_mut() = Some(id);
}

/// Abre un globo Liquid Glass encima (`Bubble::menu`) o debajo (`Bubble::with_arrow`) de `anchor`,
/// con limpieza segura al cerrar.
pub fn open_bubble(anchor: &impl IsA<gtk4::Widget>, above: bool, build: impl FnOnce(&Popover, &GtkBox)) {
    let bubble = if above { Bubble::menu() } else { Bubble::with_arrow_bordered() };
    let pop = bubble.popover;
    build(&pop, &bubble.body);
    pop.set_parent(anchor);
    pop.set_position(if above { PositionType::Top } else { PositionType::Bottom });
    let window = anchor.root().and_downcast::<gtk4::Window>();
    let focus = window.as_ref().and_then(GtkWindowExt::focus).map(|w| w.downgrade());
    pop.connect_closed(move |p| {
        let (p, window, focus) = (p.clone(), window.clone(), focus.clone());
        glib::idle_add_local_once(move || {
            let inside = window
                .as_ref()
                .and_then(GtkWindowExt::focus)
                .is_none_or(|w| w.is_ancestor(&p) || p.parent().is_some_and(|a| w == a));
            if p.parent().is_some() {
                p.unparent();
            }
            if let Some(w) = focus.and_then(|w| w.upgrade()).filter(|w| inside && w.is_mapped()) {
                w.grab_focus();
            }
        });
    });
    pop.popup();
}

/// Abre un popover bajo `anchor` (o en un punto suyo) y lo suelta al cerrarse.
pub fn popup(pop: &Popover, anchor: &impl IsA<gtk4::Widget>, at: Option<(f64, f64)>) {
    pop.set_parent(anchor);
    pop.set_position(PositionType::Bottom);
    if let Some((x, y)) = at {
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        pop.set_offset(0, 0);
        pop.set_halign(Align::Start);
    }
    // Al cerrarse, el foco vuelve a donde estaba (la nota), no al botón que lo abrió.
    let window = anchor.root().and_downcast::<gtk4::Window>();
    let focus = window.as_ref().and_then(GtkWindowExt::focus).map(|w| w.downgrade());
    pop.connect_closed(move |p| {
        let (p, window, focus) = (p.clone(), window.clone(), focus.clone());
        glib::idle_add_local_once(move || {
            let inside = window.as_ref().and_then(GtkWindowExt::focus).is_none_or(|w| w.is_ancestor(&p) || p.parent().is_some_and(|a| w == a));
            if p.parent().is_some() {
                p.unparent();
            }
            if let Some(w) = focus.and_then(|w| w.upgrade()).filter(|w| inside && w.is_mapped()) {
                w.grab_focus();
            }
        });
    });
    pop.popup();
}

/// Llama a `f` con el botón derecho (o la tecla de menú) sobre `widget`.
pub fn on_context(widget: &impl IsA<gtk4::Widget>, f: impl Fn(f64, f64) + 'static) {
    let click = gtk4::GestureClick::builder().button(gdk::BUTTON_SECONDARY).propagation_phase(gtk4::PropagationPhase::Capture).build();
    click.connect_pressed(move |g, _, x, y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        f(x, y);
    });
    widget.add_controller(click);
}
