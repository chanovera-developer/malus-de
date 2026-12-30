//! Piezas pequeñas: botones de la barra, menús con submenús y campos.

use gtk4::prelude::*;
use gtk4::{gdk, glib, Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Overlay, Popover, PositionType};
use malus_de_ui::bubble::{self, Bubble};
use malus_de_ui::tokens::Rgba;
use std::cell::RefCell;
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

/// Campo gris que no se resalta al elegirlo: solo aparece el cursor.
pub fn framed(content: &impl IsA<gtk4::Widget>) -> Overlay {
    let bg = DrawingArea::builder().can_target(false).build();
    bg.set_draw_func(|area, cr, w, h| {
        let c = area.color();
        let fg = Rgba::new(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), 1.0);
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, f64::from(w), f64::from(h), 9.0);
        malus_de_ui::shape::fill(cr, fg.with_alpha(0.06));
        malus_de_ui::shape::hairline(cr, 0.0, 0.0, f64::from(w), f64::from(h), 9.0, fg.with_alpha(0.10));
    });
    let root = Overlay::builder().child(&bg).build();
    root.add_overlay(content);
    root.set_measure_overlay(content, true);
    root
}

pub fn entry(text: &str, chars: i32) -> (Overlay, gtk4::Entry) {
    let e = gtk4::Entry::builder().text(text).width_chars(chars).has_frame(false).css_classes(["flat", "nt-entry"]).build();
    (framed(&e), e)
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
}

impl Menu {
    pub fn new() -> Self {
        let pop = Bubble::menu();
        Self { top: pop.popover.downgrade(), popover: pop.popover, body: pop.body, children: Rc::default(), hover: Rc::default() }
    }

    pub fn set_width(&self, width: i32) {
        self.body.set_width_request(width);
    }

    fn content(text: &str, icon: &str, on: bool) -> GtkBox {
        let row = GtkBox::new(Orientation::Horizontal, 7);
        row.append(&Label::builder().label(if on { "✓" } else { "" }).width_request(12).build());
        if !icon.is_empty() {
            row.append(&image(icon, 15));
        }
        row.append(&Label::builder().label(text).xalign(0.0).hexpand(true).build());
        row
    }

    /// Orden. `icon` es uno de la app, o nada.
    pub fn item(&self, text: &str, icon: &str, on: bool, f: impl Fn() + 'static) -> Button {
        self.row(&Self::content(text, icon, on), f)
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
        malus_de_ui::button::style_menu_row(&b, 6, 4);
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
    pub fn sub(&self, text: &str, icon: &str, on: bool, build: impl FnOnce(&Menu)) {
        let content = Self::content(text, icon, on);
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
        let sub = Menu { popover: pop.clone(), body: bubble.body, top: self.top.clone(), children: Rc::default(), hover: self.hover.clone() };
        build(&sub);
        // Dentro del submenú ya no hay nada que cerrar en el de fuera.
        let stay = gtk4::EventControllerMotion::new();
        let hover = self.hover.clone();
        stay.connect_enter(move |_, _, _| cancel(&hover));
        pop.add_controller(stay);
        self.children.borrow_mut().push(pop.downgrade());

        let open = {
            let (children, pop) = (self.children.clone(), pop.downgrade());
            Rc::new(move || {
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

/// Abre un globo Liquid Glass (`Bubble::menu`) encima o debajo de `anchor`, con limpieza segura al cerrar.
pub fn open_bubble(anchor: &impl IsA<gtk4::Widget>, above: bool, build: impl FnOnce(&Popover, &GtkBox)) {
    let bubble = Bubble::menu();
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
