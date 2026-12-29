//! La bandeja abierta: una cuadrícula en la que se eligen, se sacan arrastrando y se abren. La enseñan el
//! estante desplegado y la app Portapapeles.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, Box as GtkBox, DrawingArea, FlowBox, FlowBoxChild, GestureClick, Label, Orientation, SelectionMode, StateFlags};
use malus_de_common::config::is_dark_mode_active;
use malus_de_common::shelf::ShelfItem;
use malus_de_ui::file_thumb::paint_content;
use malus_de_ui::tokens::{alpha, radius, Rgba};
use malus_de_ui::{paint, surface};

use crate::hub::hub;
use crate::{actions, bar, drag};

/// Ancho de cada elemento y alto de su miniatura.
const CELL: i32 = 92;
const THUMB: i32 = 64;

pub struct Grid {
    flow: FlowBox,
    /// Los que se ven, en el orden de las casillas.
    shown: RefCell<Vec<ShelfItem>>,
    query: RefCell<String>,
}

impl Grid {
    pub fn new() -> Rc<Self> {
        let flow = FlowBox::builder()
            .selection_mode(SelectionMode::Multiple)
            .activate_on_single_click(false)
            .homogeneous(true)
            .min_children_per_line(3)
            .max_children_per_line(12)
            .valign(gtk4::Align::Start)
            .css_classes(["shelf-grid"])
            .build();
        crate::panel::ensure_css();
        let this = Rc::new(Self { flow, shown: RefCell::default(), query: RefCell::default() });
        let weak = Rc::downgrade(&this);
        this.flow.connect_child_activated(move |_, child| {
            let item = weak.upgrade().and_then(|g| g.shown.borrow().get(child.index() as usize).cloned());
            if let Some(item) = item {
                actions::open(&item);
            }
        });
        // Fuera de las casillas, un clic no deja ninguna elegida.
        let click = GestureClick::new();
        let weak = Rc::downgrade(&this);
        click.connect_released(move |_, _, x, y| {
            if let Some(g) = weak.upgrade() {
                if g.flow.child_at_pos(x as i32, y as i32).is_none() {
                    g.flow.unselect_all();
                }
            }
        });
        this.flow.add_controller(click);
        let weak = Rc::downgrade(&this);
        hub().connect_changed(&this.flow, move || {
            if let Some(g) = weak.upgrade() {
                g.refresh();
            }
        });
        this.refresh();
        this
    }

    pub fn widget(&self) -> &FlowBox {
        &self.flow
    }

    /// Enseña solo los que llevan `query` en el nombre.
    pub fn set_query(self: &Rc<Self>, query: &str) {
        *self.query.borrow_mut() = query.to_lowercase();
        self.refresh();
    }

    /// Cuántos se ven.
    pub fn len(&self) -> usize {
        self.shown.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.borrow().is_empty()
    }

    pub fn selected(&self) -> Vec<ShelfItem> {
        let shown = self.shown.borrow();
        let mut at: Vec<i32> = self.flow.selected_children().iter().map(FlowBoxChild::index).collect();
        at.sort_unstable();
        at.into_iter().filter_map(|i| shown.get(i as usize).cloned()).collect()
    }

    /// Los elegidos, o todos los que se ven si no hay ninguno.
    pub fn selected_or_all(&self) -> Vec<ShelfItem> {
        let selected = self.selected();
        if selected.is_empty() { self.shown.borrow().clone() } else { selected }
    }

    fn refresh(self: &Rc<Self>) {
        let query = self.query.borrow().clone();
        let next: Vec<ShelfItem> =
            hub().items().iter().filter(|i| query.is_empty() || i.title().to_lowercase().contains(&query)).cloned().collect();
        if next == *self.shown.borrow() {
            // Como mucho ha llegado una miniatura.
            redraw(self.flow.upcast_ref());
            return;
        }
        let selected: Vec<u64> = self.selected().iter().map(|i| i.id).collect();
        while let Some(child) = self.flow.first_child() {
            self.flow.remove(&child);
        }
        *self.shown.borrow_mut() = next.clone();
        for item in &next {
            let child = self.cell(item);
            self.flow.append(&child);
            if selected.contains(&item.id) {
                self.flow.select_child(&child);
            }
        }
    }

    /// Los que se cogen al arrastrar o al abrir el menú sobre `item`: todos los elegidos si es uno de ellos.
    fn with_selection(&self, item: &ShelfItem) -> Vec<ShelfItem> {
        let selected = self.selected();
        if selected.iter().any(|i| i.id == item.id) { selected } else { vec![item.clone()] }
    }

    fn cell(self: &Rc<Self>, item: &ShelfItem) -> FlowBoxChild {
        let body = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .width_request(CELL)
            .margin_top(6)
            .margin_bottom(5)
            .margin_start(4)
            .margin_end(4)
            .build();
        let thumb = DrawingArea::builder().content_width(CELL - 8).content_height(THUMB).can_target(false).build();
        let content = item.content.clone();
        thumb.set_draw_func(move |area, cr, w, h| {
            let hub = hub();
            let thumbs = hub.thumbs();
            let room = (2.0, 2.0, f64::from(w) - 4.0, f64::from(h) - 4.0);
            paint_content(cr, area, &content, thumbs.get(&content), room, 5.0, is_dark_mode_active());
        });
        body.append(&thumb);
        let name = Label::builder()
            .label(item.title())
            .css_classes(["shelf-name"])
            .justify(gtk4::Justification::Center)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .max_width_chars(1)
            .valign(gtk4::Align::Start)
            .vexpand(true)
            .build();
        body.append(&name);
        let (root, back) = surface::backdrop(&body, radius::CARD, |area| {
            let none = Rgba::new(0.0, 0.0, 0.0, 0.0);
            let Some(cell) = area.ancestor(FlowBoxChild::static_type()) else { return none };
            let flags = cell.state_flags();
            let ink = paint::foreground(area);
            if flags.contains(StateFlags::SELECTED) {
                ink.with_alpha(alpha::ROW_SELECTED)
            } else if flags.contains(StateFlags::PRELIGHT) {
                ink.with_alpha(alpha::ROW_HOVER)
            } else {
                none
            }
        });
        let child = FlowBoxChild::builder().child(&root).build();
        child.connect_state_flags_changed(move |_, _| back.queue_draw());
        child.set_tooltip_text(Some(&tooltip(item)));

        let (weak, one) = (Rc::downgrade(self), item.clone());
        child.add_controller(drag::drag_source(move |_, _| weak.upgrade().map(|g| g.with_selection(&one)).unwrap_or_default()));

        let menu = GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let (weak, one, on) = (Rc::downgrade(self), item.clone(), child.downgrade());
        menu.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            let Some((grid, child)) = weak.upgrade().zip(on.upgrade()) else { return };
            if !child.is_selected() {
                grid.flow.unselect_all();
                grid.flow.select_child(&child);
            }
            // El menú cuelga de la cuadrícula: la casilla puede desaparecer mientras está abierto.
            let at = child.compute_point(&grid.flow, &gtk4::graphene::Point::new(x as f32, y as f32));
            let (x, y) = at.map_or((x, y), |p| (f64::from(p.x()), f64::from(p.y())));
            bar::item_menu(&grid.flow, grid.with_selection(&one), x, y);
        });
        child.add_controller(menu);
        child
    }
}

fn redraw(widget: &gtk4::Widget) {
    widget.queue_draw();
    let mut child = widget.first_child();
    while let Some(c) = child {
        redraw(&c);
        child = c.next_sibling();
    }
}

/// Dónde está el archivo, la dirección entera o el principio del texto.
fn tooltip(item: &ShelfItem) -> String {
    use malus_de_common::shelf::ShelfContent as C;
    match &item.content {
        C::File(path) => {
            let home = glib::home_dir();
            path.strip_prefix(&home).map_or_else(|_| path.to_string_lossy().into_owned(), |p| format!("~/{}", p.to_string_lossy()))
        }
        C::Link(s) | C::Text(s) => s.chars().take(600).collect(),
    }
}
