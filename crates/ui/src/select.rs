//! Selector emergente estilo macOS (`Select`): el botón muestra la opción elegida y un círculo
//! con `⌃⌄` (que se funde en un fondo squircle suave al pasar el cursor); el menú de cristal se
//! abre alineado encima con la opción elegida sobre el botón y una `✓`.
//!
//! Sus piezas sirven también a los selectores cuyo menú cambia al abrirse (el de «Ubicación»
//! del panel Abrir/Guardar de Branches): [`trigger`] para el botón y [`Menu`] para el menú.

use crate::bubble;
use crate::button::{self, Look};
use crate::glass;
use crate::popover;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{gdk, Align, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation, Popover, StateFlags};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Ancho de la columna de la `✓` en las filas del menú.
pub(crate) const CHECK_WIDTH: i32 = 14;
/// Separación entre las piezas de una fila (✓, icono, texto).
pub(crate) const ROW_SPACING: i32 = 6;
/// Relleno horizontal y vertical de una fila del menú.
pub(crate) const ROW_PAD_X: i32 = 8;
pub(crate) const ROW_PAD_Y: i32 = 3;
/// Tamaño de los iconos de las filas y del botón.
const ICON_SIZE: i32 = 16;

/// Lo que se llama al cambiar la opción elegida, con su índice.
type ChangedHandler = Rc<dyn Fn(u32)>;

/// Entrada de acción al final de un [`Select`], separada de las opciones elegibles.
#[derive(Clone)]
pub struct SelectAction {
    pub label: String,
    pub enabled: bool,
    pub on_activate: Rc<dyn Fn()>,
}

/// Selector emergente estilo macOS (pop-up button) compartido entre Ajustes y las apps de Malus DE.
pub struct Select {
    widget: Button,
    value: Label,
    items: RefCell<Vec<String>>,
    actions: RefCell<Vec<SelectAction>>,
    hidden: RefCell<Vec<bool>>,
    separators_before: RefCell<Vec<usize>>,
    selected: Cell<u32>,
    align_menu_left: Cell<bool>,
    match_width: Cell<bool>,
    on_changed: RefCell<Vec<ChangedHandler>>,
}

impl Select {
    pub fn new(items: &[&str], selected: u32) -> Rc<Self> {
        let value = Label::builder().xalign(1.0).build();
        let widget = trigger(None, &value, Size::Regular);
        Self::with_trigger(widget, value, items, selected)
    }

    /// Selector que ocupa todo el ancho que se le dé, con fondo gris y el valor a la izquierda.
    pub fn wide(items: &[&str], selected: u32) -> Rc<Self> {
        Self::wide_with_look(items, selected, Look::Soft)
    }

    /// Selector a todo el ancho sin fondo en reposo (solo aparece al pasar el cursor o abrirlo),
    /// con el menú emergente alineado a la izquierda y del mismo ancho que el selector.
    pub fn wide_hover(items: &[&str], selected: u32) -> Rc<Self> {
        let s = Self::wide_with_look(items, selected, Look::Icon);
        s.align_menu_left.set(true);
        s.match_width.set(true);
        s
    }

    fn wide_with_look(items: &[&str], selected: u32, look: Look) -> Rc<Self> {
        let value = Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk4::pango::EllipsizeMode::End).build();
        let widget = trigger_with(None, &value, Size::Regular, look);
        widget.set_hexpand(true);
        if let Some(content) = button::content(&widget) {
            content.set_halign(Align::Fill);
            content.set_hexpand(true);
        }
        Self::with_trigger(widget, value, items, selected)
    }

    fn with_trigger(widget: Button, value: Label, items: &[&str], selected: u32) -> Rc<Self> {
        value.set_label(items.get(selected as usize).copied().unwrap_or(""));
        let select = Rc::new(Self {
            widget,
            value,
            items: RefCell::new(items.iter().map(|s| (*s).to_string()).collect()),
            actions: RefCell::new(Vec::new()),
            hidden: RefCell::new(vec![false; items.len()]),
            separators_before: RefCell::new(Vec::new()),
            selected: Cell::new(selected),
            align_menu_left: Cell::new(false),
            match_width: Cell::new(false),
            on_changed: RefCell::new(Vec::new()),
        });

        // El botón mantiene vivo su selector; el ciclo se rompe al destruirse el botón.
        let holder: Rc<RefCell<Option<Rc<Select>>>> = Rc::new(RefCell::new(Some(select.clone())));
        let holder_click = holder.clone();
        select.widget.connect_clicked(move |_| {
            let s = holder_click.borrow().clone();
            if let Some(s) = s {
                s.open_menu();
            }
        });
        select.widget.connect_destroy(move |_| {
            holder.borrow_mut().take();
        });

        select
    }

    pub fn widget(&self) -> &Button {
        &self.widget
    }

    /// Pone `child` delante del valor, dentro del botón (un punto de estado, un icono…).
    pub fn prepend(&self, child: &impl IsA<gtk4::Widget>) {
        prepend_leading(&self.value, child.as_ref());
    }

    /// Oculta del menú la opción `index` (sigue pudiendo mostrarse como valor actual).
    pub fn with_hidden(self: Rc<Self>, index: usize) -> Rc<Self> {
        if let Some(h) = self.hidden.borrow_mut().get_mut(index) {
            *h = true;
        }
        self
    }

    /// Dibuja un separador en el menú antes de la opción `index`.
    pub fn with_separator_before(self: Rc<Self>, index: usize) -> Rc<Self> {
        self.separators_before.borrow_mut().push(index);
        self
    }

    /// Alinea el borde izquierdo del menú emergente con el borde izquierdo del selector
    /// (útil en formularios con etiquetas a la izquierda para no invadirlas).
    pub fn with_menu_aligned_left(self: Rc<Self>) -> Rc<Self> {
        self.align_menu_left.set(true);
        self
    }

    pub fn selected(&self) -> u32 {
        self.selected.get()
    }

    /// Sustituye las opciones y elige `selected` sin avisar a `connect_changed`.
    pub fn set_items(&self, items: Vec<String>, selected: u32) {
        let selected = selected.min(items.len().saturating_sub(1) as u32);
        self.value
            .set_label(items.get(selected as usize).map(String::as_str).unwrap_or(""));
        *self.hidden.borrow_mut() = vec![false; items.len()];
        *self.items.borrow_mut() = items;
        self.selected.set(selected);
    }

    /// Entradas de acción al final del menú (no cambian la opción elegida).
    pub fn set_actions(&self, actions: Vec<SelectAction>) {
        *self.actions.borrow_mut() = actions;
    }

    /// Cambia la opción elegida sin avisar a `connect_changed`.
    pub fn set_selected_silent(&self, index: u32) {
        let Some(label) = self.items.borrow().get(index as usize).cloned() else {
            return;
        };
        self.value.set_label(&label);
        self.selected.set(index);
    }

    pub fn set_selected(&self, index: u32) {
        let Some(label) = self.items.borrow().get(index as usize).cloned() else {
            return;
        };
        self.value.set_label(&label);
        let changed = self.selected.replace(index) != index;
        if changed {
            let cbs: Vec<_> = self.on_changed.borrow().clone();
            for cb in cbs {
                cb(index);
            }
        }
    }

    pub fn connect_changed(&self, f: impl Fn(u32) + 'static) {
        self.on_changed.borrow_mut().push(Rc::new(f));
    }

    pub fn set_sensitive(&self, sensitive: bool) {
        self.widget.set_sensitive(sensitive);
    }

    fn open_menu(self: &Rc<Self>) {
        let menu = Menu::new(false);
        let current = self.selected.get() as usize;
        let items = self.items.borrow().clone();
        for (i, item) in items.iter().enumerate() {
            if self.hidden.borrow().get(i).copied().unwrap_or(false) {
                continue;
            }
            if self.separators_before.borrow().contains(&i) {
                menu.append_separator();
            }
            let weak = Rc::downgrade(self);
            menu.append_option(item, None, i == current, move || {
                if let Some(s) = weak.upgrade() {
                    s.set_selected(i as u32);
                }
            });
        }
        let actions: Vec<_> = self.actions.borrow().clone();
        if !actions.is_empty() {
            menu.append_separator();
        }
        for action in actions {
            let cb = action.on_activate.clone();
            menu.append_action(&action.label, action.enabled, move || cb());
        }
        if self.match_width.get() {
            let inner = self.widget.width() - bubble::BODY_PADDING as i32 * 2;
            if inner > 0 {
                menu.set_min_width(inner);
            }
        }
        if self.align_menu_left.get() {
            menu.popup_left(&self.widget);
        } else {
            menu.popup(&self.widget, &self.value);
        }
    }
}

/// Alto del botón de un selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// 24 px: el de las filas de Ajustes.
    Regular,
    /// 22 px: el de los botones de un pie de diálogo o de una cápsula de barra.
    Small,
}

/// Botón de un selector: `leading` (un icono, un punto…), el valor y el círculo con `⌃⌄`, con
/// el fondo squircle de los botones de icono al pasar el cursor.
pub fn trigger(leading: Option<&gtk4::Widget>, value: &Label, size: Size) -> Button {
    trigger_with(leading, value, size, Look::Icon)
}

fn trigger_with(leading: Option<&gtk4::Widget>, value: &Label, size: Size, look: Look) -> Button {
    crate::style::ensure();
    let content = GtkBox::new(Orientation::Horizontal, ROW_SPACING);
    content.append(value);
    let chevrons = chevrons(
        match size {
            Size::Regular => 20,
            Size::Small => 18,
        },
        look != Look::Soft,
    );
    content.append(&chevrons);
    let widget = Button::builder().child(&content).has_frame(false).valign(Align::Center).build();
    button::style(&widget, look, 4, 2);
    widget.add_css_class("mui-select");
    value.add_css_class("mui-select-value");
    // El texto empieza a 12 px del borde, como en macOS (4 del botón + 8).
    value.set_margin_start(8);
    if let Some(leading) = leading {
        prepend_leading(value, leading);
    }
    widget.connect_state_flags_changed(move |_, _| chevrons.queue_draw());
    widget
}

/// Deja `button` (un [`trigger`]) marcado, con el fondo más oscuro, mientras `popover` está abierto.
/// [`Menu`] ya lo hace.
pub fn mark_while_open(button: &Button, popover: &Popover) {
    let (open, closed) = (button.downgrade(), button.downgrade());
    popover.connect_show(move |_| {
        if let Some(button) = open.upgrade() {
            button.set_state_flags(StateFlags::CHECKED, false);
        }
    });
    popover.connect_closed(move |_| {
        if let Some(button) = closed.upgrade() {
            button.unset_state_flags(StateFlags::CHECKED);
        }
    });
}

/// Mete `child` delante del valor de un [`trigger`]; el margen inicial pasa a él.
fn prepend_leading(value: &Label, child: &gtk4::Widget) {
    let Some(content) = value.parent().and_downcast::<GtkBox>() else { return };
    let first = content.first_child();
    let margin = first.as_ref().map(|w| w.margin_start()).unwrap_or(8);
    if let Some(first) = first {
        first.set_margin_start(0);
    }
    child.set_margin_start(margin);
    content.prepend(child);
}

/// El círculo con `⌃⌄`. Con el cursor sobre el botón el círculo desaparece: el fondo lo pone
/// el botón. En selectores con relleno permanente (`Look::Soft`), no lleva círculo extra.
fn chevrons(diameter: i32, show_circle: bool) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(diameter);
    area.set_content_height(diameter);
    area.set_valign(Align::Center);
    area.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let dark = glass::widget_is_dark(area);
        let fg = area.color();
        // Con el cursor encima o el menú abierto, el fondo es el del botón entero.
        let filled = area
            .ancestor(Button::static_type())
            .is_some_and(|b| b.is_sensitive() && b.state_flags().intersects(StateFlags::PRELIGHT | StateFlags::ACTIVE | StateFlags::CHECKED));
        if show_circle && !filled {
            cr.arc(w / 2.0, h / 2.0, w.min(h) / 2.0, 0.0, std::f64::consts::TAU);
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.08);
            }
            let _ = cr.fill();
        }
        // Las puntas, a la cuarta parte del diámetro del centro (5 px en el de 20).
        paint_up_down(cr, w, h, &fg, 0.85, w.min(h) / 4.0, w.min(h) / 10.0);
    });
    area
}

/// `⌃⌄` centrado en `w` × `h`; `tip` y `base` son las distancias al centro de las puntas y las bases.
fn paint_up_down(cr: &gtk4::cairo::Context, w: f64, h: f64, fg: &gdk::RGBA, alpha: f64, tip: f64, base: f64) {
    cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, alpha);
    cr.set_line_width(1.5);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    let (cx, cy) = (w / 2.0, h / 2.0);
    cr.move_to(cx - 3.0, cy - base);
    cr.line_to(cx, cy - tip);
    cr.line_to(cx + 3.0, cy - base);
    cr.move_to(cx - 3.0, cy + base);
    cr.line_to(cx, cy + tip);
    cr.line_to(cx + 3.0, cy + base);
    let _ = cr.stroke();
}

/// El `⌃⌄` suelto, sin círculo: el de un selector dentro de una cápsula de barra de herramientas.
pub fn up_down() -> DrawingArea {
    let area = DrawingArea::builder().content_width(9).content_height(16).valign(Align::Center).build();
    area.set_draw_func(|area, cr, w, h| paint_up_down(cr, w as f64, h as f64, &area.color(), 1.0, 5.5, 2.5));
    area
}

/// Menú de cristal de un selector, que se arma cada vez que se abre: opciones con `✓` (y con
/// icono si `icons`), títulos, separadores y acciones. [`Menu::popup`] lo abre como en macOS:
/// el texto alineado con el del botón y la opción marcada justo encima de él.
#[derive(Clone)]
pub struct Menu {
    popover: Popover,
    body: GtkBox,
    icons: bool,
    checked: Rc<RefCell<Option<gtk4::Widget>>>,
    /// En un submenú, el menú del que cuelga: al elegir se cierra entero.
    root: glib::WeakRef<Popover>,
}

/// Aire entre un menú más alto que la pantalla y sus bordes (arriba y abajo, en total).
const SCREEN_MARGIN: i32 = 96;

impl Menu {
    /// Menú vacío. Con `icons`, las filas dejan sitio a un icono entre la `✓` y el texto.
    pub fn new(icons: bool) -> Self {
        let body = GtkBox::new(Orientation::Vertical, 0);
        let popover = Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .position(gtk4::PositionType::Right)
            .child(&body)
            .build();
        popover::style(&popover);
        let root = popover.downgrade();
        Self { popover, body, icons, checked: Rc::new(RefCell::new(None)), root }
    }

    /// Fija el ancho mínimo del menú.
    pub fn set_min_width(&self, width: i32) {
        self.body.set_width_request(width);
    }

    /// Opción elegible. Al pulsarla se cierra el menú y se llama a `on_pick`.
    pub fn append_option(&self, label: &str, icon: Option<&str>, checked: bool, on_pick: impl Fn() + 'static) -> Button {
        let row = self.row(label, icon, checked);
        // De dentro afuera: Wayland no deja cerrar un menú con un submenú suyo abierto.
        let menus = [self.popover.downgrade(), self.root.clone()];
        row.connect_clicked(move |_| {
            for p in menus.iter().filter_map(glib::WeakRef::upgrade) {
                p.popdown();
            }
            on_pick();
        });
        if checked {
            self.checked.replace(Some(row.clone().upcast()));
        }
        self.body.append(&row);
        row
    }

    /// Acción (no es una opción): se llama a `on_activate` ya cerrado el menú, por si abre otro
    /// modal.
    pub fn append_action(&self, label: &str, enabled: bool, on_activate: impl Fn() + 'static) {
        let row = self.row(label, None, false);
        row.set_sensitive(enabled);
        let pop = self.popover.downgrade();
        let cb = Rc::new(on_activate);
        row.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            let cb = cb.clone();
            glib::idle_add_local_once(move || cb());
        });
        self.body.append(&row);
    }

    /// Fila con `›` que abre otro menú a su derecha al pasar el cursor o pulsarla. `fill` lo
    /// llena la primera vez que se abre.
    pub fn append_submenu(&self, label: &str, fill: impl Fn(&Menu) + 'static) {
        let row = self.row(label, None, false);
        if let Some(content) = button::content(&row).and_downcast::<GtkBox>() {
            content.append(&Image::builder().icon_name("pan-end-symbolic").pixel_size(12).build());
        }
        let mut sub = Menu::new(false);
        sub.root = self.root.clone();
        sub.popover.set_autohide(false);
        sub.popover.set_parent(&row);
        mark_while_open(&row, &sub.popover);

        let filled = Cell::new(false);
        let (weak_row, menu) = (row.downgrade(), sub.clone());
        let open = Rc::new(move || {
            let Some(row) = weak_row.upgrade() else { return };
            if menu.popover.is_visible() {
                return;
            }
            if !filled.replace(true) {
                fill(&menu);
            }
            menu.fit_to_screen(row.upcast_ref());
            menu.popover.set_offset(0, 0);
            menu.popover.set_pointing_to(Some(&gdk::Rectangle::new(0, 0, row.width().max(1), row.height().max(1))));
            menu.popover.popup();
        });
        {
            let open = open.clone();
            row.connect_clicked(move |_| open());
        }
        let hover = gtk4::EventControllerMotion::new();
        hover.connect_enter(move |_, _, _| open());
        row.add_controller(hover);

        // Pasar por otra fila de este menú lo cierra.
        let (pop, own) = (sub.popover.downgrade(), row.downgrade());
        let motion = gtk4::EventControllerMotion::new();
        motion.connect_motion(move |ctrl, _, y| {
            let (Some(pop), Some(own), Some(body)) = (pop.upgrade(), own.upgrade(), ctrl.widget()) else { return };
            let inside = own.compute_bounds(&body).is_some_and(|b| y >= f64::from(b.y()) && y <= f64::from(b.y() + b.height()));
            if !inside && pop.is_visible() {
                pop.popdown();
            }
        });
        self.body.add_controller(motion);
        let pop = sub.popover.clone();
        self.popover.connect_closed(move |_| {
            pop.popdown();
            if pop.parent().is_some() {
                pop.unparent();
            }
        });
        self.body.append(&row);
    }

    /// Si el menú no cabe en la pantalla, lo deja con desplazamiento y la opción marcada a media
    /// altura. Devuelve si ha hecho falta.
    fn fit_to_screen(&self, anchor: &gtk4::Widget) -> bool {
        let (_, menu_h, _, _) = self.body.measure(Orientation::Vertical, -1);
        let Some(screen_h) = anchor
            .native()
            .and_then(|n| n.surface())
            .and_then(|s| s.display().monitor_at_surface(&s))
            .map(|m| m.geometry().height())
        else {
            return false;
        };
        let limit = screen_h - SCREEN_MARGIN;
        if menu_h <= limit {
            return false;
        }
        if let Some(holder) = self.body.parent().and_downcast::<GtkBox>() {
            holder.remove(&self.body);
            let scroll = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .propagate_natural_width(true)
                .min_content_height(limit)
                .max_content_height(limit)
                .child(&self.body)
                .build();
            holder.append(&scroll);
            let checked = self.checked.borrow().clone();
            let body = self.body.clone();
            scroll.connect_map(move |scroll| {
                let (scroll, checked, body) = (scroll.clone(), checked.clone(), body.clone());
                glib::idle_add_local_once(move || {
                    let Some(bounds) = checked.and_then(|c| c.compute_bounds(&body)) else { return };
                    let middle = f64::from(bounds.y() + bounds.height() / 2.0);
                    scroll.vadjustment().set_value(middle - f64::from(limit) / 2.0);
                });
            });
        }
        true
    }

    /// Línea de separación.
    pub fn append_separator(&self) {
        self.body.append(&bubble::separator());
    }

    /// Título de sección («Favoritos»), alineado con el texto de las opciones.
    pub fn append_heading(&self, text: &str) {
        let heading = bubble::heading(text);
        // `bubble::heading` ya lleva 10 px de relleno a cada lado.
        heading.set_margin_start((self.text_inset() - bubble::BODY_PADDING as i32 - 10).max(0));
        self.body.append(&heading);
    }

    /// Abre el menú sobre `anchor`, con su texto alineado con `value` y la opción marcada
    /// encima del botón. El menú se suelta del botón al cerrarse.
    pub fn popup(self, anchor: &Button, value: &impl IsA<gtk4::Widget>) {
        let inset = self.text_inset();
        self.popup_aligned(anchor, value.as_ref(), inset);
    }

    /// Abre el menú con su borde izquierdo alineado al borde izquierdo de `anchor` y la opción
    /// marcada encima del botón.
    pub fn popup_left(self, anchor: &Button) {
        self.popup_at(anchor, -1);
    }

    /// Como [`Menu::popup`], para un botón que solo muestra el icono de la opción elegida: el icono de
    /// esa fila queda encima de `icon`.
    pub fn popup_on_icon(self, anchor: &Button, icon: &impl IsA<gtk4::Widget>) {
        let inset = bubble::BODY_PADDING as i32 + ROW_PAD_X + CHECK_WIDTH + ROW_SPACING;
        self.popup_aligned(anchor, icon.as_ref(), inset);
    }

    /// Llama a `f` al cerrarse el menú.
    pub fn connect_closed(&self, f: impl Fn() + 'static) {
        self.popover.connect_closed(move |_| f());
    }

    /// Abre el menú con lo que está a `text_inset` de su borde justo encima de `value`.
    fn popup_aligned(self, anchor: &Button, value: &gtk4::Widget, text_inset: i32) {
        let text_x = value
            .compute_point(anchor, &gtk4::graphene::Point::new(0.0, 0.0))
            .map(|p| p.x() as i32)
            .unwrap_or(0);
        self.popup_at(anchor, text_x - text_inset - 1);
    }

    fn popup_at(self, anchor: &Button, point_x: i32) {
        let Self { popover, body, checked, .. } = &self;
        popover.set_parent(anchor);
        mark_while_open(anchor, popover);
        let scrolls = self.fit_to_screen(anchor.upcast_ref());
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        let bh = anchor.height().max(1);
        let (_, menu_h, _, _) = body.measure(Orientation::Vertical, -1);
        let mut y_checked = None;
        let mut y = 0;
        let mut child = body.first_child();
        let checked = checked.borrow();
        while let Some(c) = child {
            let (_, h, _, _) = c.measure(Orientation::Vertical, -1);
            // `measure` ya cuenta los márgenes.
            if checked.as_ref() == Some(&c) {
                y_checked = Some(y + h / 2);
            }
            y += h;
            child = c.next_sibling();
        }
        popover.set_pointing_to(Some(&gdk::Rectangle::new(point_x, bh / 2, 1, 1)));
        // El menú se centra en el botón; se desplaza para que la opción marcada quede encima.
        let dy = if scrolls { 0 } else { y_checked.map(|yc| menu_h / 2 - yc).unwrap_or(0) };
        popover.set_offset(0, dy);
        popover.popup();
    }

    /// Del borde del menú al texto de las opciones: relleno del cuerpo, de la fila, la `✓` y,
    /// si hay, el icono.
    fn text_inset(&self) -> i32 {
        let icon = if self.icons { ICON_SIZE + ROW_SPACING } else { 0 };
        bubble::BODY_PADDING as i32 + ROW_PAD_X + CHECK_WIDTH + ROW_SPACING + icon
    }

    fn row(&self, label: &str, icon: Option<&str>, checked: bool) -> Button {
        let row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(ROW_SPACING).hexpand(true).build();
        row.append(&Label::builder().label(if checked { "✓" } else { "" }).width_request(CHECK_WIDTH).xalign(0.5).build());
        if self.icons {
            let image = Image::builder().pixel_size(ICON_SIZE).build();
            image.set_icon_name(icon);
            row.append(&image);
        }
        row.append(&Label::builder().label(label).xalign(0.0).hexpand(true).build());
        let btn = Button::builder().child(&row).has_frame(false).hexpand(true).build();
        button::style(&btn, Look::MenuRow, ROW_PAD_X, ROW_PAD_Y);
        row.set_halign(Align::Fill);
        btn
    }
}
