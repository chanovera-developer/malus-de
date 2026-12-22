//! Piezas de la barra de herramientas que se adaptan al ancho, como en Finder:
//! - [`ToolbarRow`]: la fila de cápsulas. Al faltar sitio, primero el selector de vistas pasa a un solo
//!   botón, luego se acorta el título y por último las cápsulas de la derecha pasan al menú `»`.
//! - [`ViewSwitcher`]: el selector de vistas, con un botón por vista o uno solo.
//! - [`SearchField`]: el contenido de la cápsula de búsqueda, que pasa de lupa a campo de texto.

use crate::toolbar_customizer::ToolbarItemKind;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};

/// Separación entre cápsulas, medida en Finder.
pub const SPACING: i32 = 7;
/// El título no baja de este ancho mientras queden cápsulas por recoger en el menú `»`.
const TITLE_FLOOR: i32 = 110;
/// Ancho de la cápsula de búsqueda desplegada, medido en Finder.
pub const SEARCH_WIDTH: i32 = 242;
/// Lo que tarda en verse una cápsula que vuelve del menú `»`, en segundos.
const FADE_IN: f64 = 0.12;

/// Cómo cede sitio un elemento de la barra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Siempre visible (navegación y búsqueda). La búsqueda desplegada se encoge al final.
    Fixed,
    Title,
    /// Espacio flexible: se queda con lo que sobre.
    Flexible,
    /// Espacio fijo: desaparece antes de esconder ningún botón.
    Space,
    /// Tiene una versión de un solo botón, de ancho `min`.
    Compactable,
    /// Pasa al menú `»`.
    Collapsible,
}

#[derive(Debug, Clone, Copy)]
struct Item {
    role: Role,
    min: i32,
    nat: i32,
}

/// Anchos que tocan a cada elemento (`None`: no se ve) y si hace falta el botón `»`.
#[derive(Debug, Clone, PartialEq)]
struct Plan {
    widths: Vec<Option<i32>>,
    overflow: bool,
}

fn used(widths: &[Option<i32>], overflow: Option<i32>) -> i32 {
    let shown = widths.iter().flatten().count() + usize::from(overflow.is_some());
    widths.iter().flatten().sum::<i32>() + overflow.unwrap_or(0) + SPACING * (shown as i32 - 1).max(0)
}

/// Reparte `available` px. Con `collapsible` a falso (al personalizar la barra) no se esconde nada.
fn plan(available: i32, overflow_width: i32, items: &[Item], collapsible: bool) -> Plan {
    let mut widths: Vec<Option<i32>> =
        items.iter().map(|i| Some(if i.role == Role::Flexible { i.min } else { i.nat })).collect();
    let mut overflow = false;
    let excess = |widths: &[Option<i32>], overflow: bool| used(widths, overflow.then_some(overflow_width)) - available;
    // Quita a los elementos de `role` lo que sobre, sin bajar del ancho que da `floor`.
    let shrink = |widths: &mut Vec<Option<i32>>, overflow: bool, role: Role, floor: fn(&Item) -> i32| {
        for (i, item) in items.iter().enumerate().filter(|(_, i)| i.role == role) {
            let extra = excess(widths, overflow).max(0);
            if let Some(w) = widths[i].as_mut() {
                *w = (*w - extra).max(floor(item)).min(*w);
            }
        }
    };
    let title_floor: fn(&Item) -> i32 = |i| i.nat.min(i.min.max(TITLE_FLOOR));

    'fit: {
        if excess(&widths, overflow) <= 0 {
            break 'fit;
        }
        for (i, item) in items.iter().enumerate().rev().filter(|(_, i)| i.role == Role::Compactable) {
            widths[i] = Some(item.min);
            if excess(&widths, overflow) <= 0 {
                break 'fit;
            }
        }
        if collapsible {
            for (w, item) in widths.iter_mut().zip(items) {
                if item.role == Role::Space {
                    *w = None;
                }
            }
            shrink(&mut widths, overflow, Role::Title, title_floor);
            if excess(&widths, overflow) <= 0 {
                break 'fit;
            }
            for i in (0..items.len()).rev() {
                if !matches!(items[i].role, Role::Collapsible | Role::Compactable) {
                    continue;
                }
                widths[i] = None;
                overflow = true;
                // Al esconder una cápsula el título puede recuperar parte de su ancho.
                for (w, item) in widths.iter_mut().zip(items).filter(|(_, i)| i.role == Role::Title) {
                    *w = Some(item.nat);
                }
                shrink(&mut widths, overflow, Role::Title, title_floor);
                if excess(&widths, overflow) <= 0 {
                    break 'fit;
                }
            }
        }
        shrink(&mut widths, overflow, Role::Fixed, |i| i.min);
        shrink(&mut widths, overflow, Role::Title, |i| i.min);
    }

    let spare = -excess(&widths, overflow);
    let flexible: Vec<usize> = (0..items.len()).filter(|i| items[*i].role == Role::Flexible).collect();
    if spare > 0 && !flexible.is_empty() {
        let n = flexible.len() as i32;
        for (k, i) in flexible.into_iter().enumerate() {
            let part = spare / n + i32::from((k as i32) < spare % n);
            widths[i] = widths[i].map(|w| w + part);
        }
    }
    Plan { widths, overflow }
}

/// Dibujo del botón `»`: dos puntas de flecha, como en Finder.
pub fn overflow_glyph() -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::builder()
        .content_width(18)
        .content_height(18)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .build();
    area.set_draw_func(|area, cr, w, h| {
        let fg = area.color();
        cr.set_source_rgba(fg.red().into(), fg.green().into(), fg.blue().into(), fg.alpha().into());
        cr.set_line_width(1.8);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.set_line_join(gtk4::cairo::LineJoin::Round);
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        for x in [cx - 6.0, cx + 0.5] {
            cr.move_to(x, cy - 5.5);
            cr.line_to(x + 5.5, cy);
            cr.line_to(x, cy + 5.5);
        }
        let _ = cr.stroke();
    });
    area
}

/// Hijos de un widget, en orden.
fn children(widget: &impl IsA<gtk4::Widget>) -> Vec<gtk4::Widget> {
    std::iter::successors(widget.as_ref().first_child(), |c| c.next_sibling()).collect()
}

fn tallest(children: &[gtk4::Widget]) -> (i32, i32) {
    children.iter().filter(|c| c.is_visible()).fold((0, 0), |(min, nat), c| {
        let (m, n, _, _) = c.measure(gtk4::Orientation::Vertical, -1);
        (min.max(m), nat.max(n))
    })
}

fn place(child: &gtk4::Widget, x: i32, width: i32, height: i32, baseline: i32) {
    let at = gtk4::gsk::Transform::new().translate(&gtk4::graphene::Point::new(x as f32, 0.0));
    child.allocate(width, height, baseline, Some(at));
}

mod row_imp {
    use super::*;

    pub(super) struct Entry {
        pub widget: gtk4::Widget,
        pub role: Role,
        pub kinds: Vec<ToolbarItemKind>,
        /// Se ve en el último reparto.
        pub shown: Cell<bool>,
        /// Cuándo volvió del menú `»`, mientras aún se está fundiendo.
        pub since: Cell<Option<i64>>,
    }

    #[derive(Default)]
    pub struct ToolbarRow {
        pub(super) entries: RefCell<Vec<Entry>>,
        pub(super) overflow: RefCell<Option<gtk4::Widget>>,
        pub(super) locked: Cell<bool>,
        ticking: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ToolbarRow {
        const NAME: &'static str = "MalusBranchesToolbarRow";
        type Type = super::ToolbarRow;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for ToolbarRow {
        fn dispose(&self) {
            self.entries.borrow_mut().clear();
            self.overflow.borrow_mut().take();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl ToolbarRow {
        fn overflow_width(&self) -> i32 {
            self.overflow.borrow().as_ref().map_or(0, |w| w.measure(gtk4::Orientation::Horizontal, -1).1)
        }

        fn items(&self) -> Vec<Item> {
            self.entries
                .borrow()
                .iter()
                .map(|e| {
                    let (min, nat, _, _) = e.widget.measure(gtk4::Orientation::Horizontal, -1);
                    Item { role: e.role, min, nat }
                })
                .collect()
        }

        fn fade(&self, since: Option<i64>) -> f64 {
            since.map_or(1.0, |t| ((glib::monotonic_time() - t) as f64 / 1e6 / FADE_IN).clamp(0.0, 1.0))
        }

        fn start_ticking(&self) {
            if self.ticking.replace(true) {
                return;
            }
            self.obj().add_tick_callback(|row, _| {
                let imp = row.imp();
                for e in imp.entries.borrow().iter() {
                    if imp.fade(e.since.get()) >= 1.0 {
                        e.since.set(None);
                    }
                }
                row.queue_draw();
                let busy = imp.entries.borrow().iter().any(|e| e.since.get().is_some());
                imp.ticking.set(busy);
                if busy { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }
    }

    impl WidgetImpl for ToolbarRow {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk4::Orientation::Vertical {
                let (min, nat) = tallest(&children(&*self.obj()));
                return (min, nat, -1, -1);
            }
            let items = self.items();
            let nat: Vec<Option<i32>> = items.iter().map(|i| Some(i.nat)).collect();
            let nat = used(&nat, None);
            let hides = |r: Role| !self.locked.get() && matches!(r, Role::Collapsible | Role::Compactable | Role::Space);
            let least: Vec<Option<i32>> = items.iter().map(|i| (!hides(i.role)).then_some(i.min)).collect();
            let overflow = items.iter().any(|i| hides(i.role) && i.role != Role::Space).then(|| self.overflow_width());
            // Con pocos botones, el `»` puede ocupar más que ellos.
            let min = used(&least, overflow).min(nat);
            (min, nat, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let items = self.items();
            let overflow_width = self.overflow_width();
            let plan = plan(width, overflow_width, &items, !self.locked.get());
            let entries = self.entries.borrow();
            let overflow = self.overflow.borrow();
            let last_hidden = plan
                .overflow
                .then(|| (0..items.len()).rev().find(|i| plan.widths[*i].is_none() && items[*i].role != Role::Space))
                .flatten();
            let now = glib::monotonic_time();
            let animated = self.obj().settings().is_gtk_enable_animations() && self.obj().is_mapped();
            let mut x = 0;
            let mut fading = false;
            for (i, (entry, w)) in entries.iter().zip(&plan.widths).enumerate() {
                let was_shown = entry.shown.replace(w.is_some());
                entry.widget.set_child_visible(w.is_some());
                if let Some(w) = *w {
                    if !was_shown && animated {
                        entry.since.set(Some(now));
                        fading = true;
                    }
                    place(&entry.widget, x, w, height, baseline);
                    x += w + SPACING;
                }
                if last_hidden == Some(i) {
                    if let Some(button) = overflow.as_ref() {
                        place(button, x, overflow_width, height, baseline);
                        x += overflow_width + SPACING;
                    }
                }
            }
            if let Some(button) = overflow.as_ref() {
                button.set_child_visible(last_hidden.is_some());
            }
            if fading {
                self.start_ticking();
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            for entry in self.entries.borrow().iter() {
                let alpha = self.fade(entry.since.get());
                if alpha < 1.0 {
                    snapshot.push_opacity(alpha);
                }
                obj.snapshot_child(&entry.widget, snapshot);
                if alpha < 1.0 {
                    snapshot.pop();
                }
            }
            if let Some(button) = self.overflow.borrow().as_ref() {
                obj.snapshot_child(button, snapshot);
            }
        }
    }
}

glib::wrapper! {
    pub struct ToolbarRow(ObjectSubclass<row_imp::ToolbarRow>)
        @extends gtk4::Widget;
}

impl ToolbarRow {
    /// Fila vacía. `overflow` es la cápsula del botón `»`, que solo se ve si falta sitio.
    pub fn new(overflow: &impl IsA<gtk4::Widget>) -> Self {
        let row: Self = glib::Object::new();
        let overflow = overflow.as_ref();
        overflow.set_parent(&row);
        overflow.set_child_visible(false);
        row.imp().overflow.replace(Some(overflow.clone()));
        row
    }

    /// Añade un elemento al final. `kinds` son los botones que lleva dentro, para el menú `»`.
    pub fn append(&self, widget: &impl IsA<gtk4::Widget>, role: Role, kinds: Vec<ToolbarItemKind>) {
        let widget = widget.as_ref();
        widget.insert_before(self, self.imp().overflow.borrow().as_ref());
        self.imp().entries.borrow_mut().push(row_imp::Entry {
            widget: widget.clone(),
            role,
            kinds,
            shown: Cell::new(true),
            since: Cell::new(None),
        });
        self.queue_resize();
    }

    pub fn clear(&self) {
        let entries = self.imp().entries.take();
        for entry in entries {
            entry.widget.unparent();
        }
    }

    /// Con `locked` no se esconde ningún botón (al personalizar la barra).
    pub fn set_locked(&self, locked: bool) {
        if self.imp().locked.replace(locked) != locked {
            self.queue_resize();
        }
    }

    /// Botones que ahora mismo están en el menú `»`, en el orden de la barra.
    pub fn hidden_kinds(&self) -> Vec<ToolbarItemKind> {
        self.imp().entries.borrow().iter().filter(|e| !e.shown.get()).flat_map(|e| e.kinds.clone()).collect()
    }
}

mod view_imp {
    use super::*;

    #[derive(Default)]
    pub struct ViewSwitcher {
        pub(super) full: RefCell<Option<gtk4::Widget>>,
        pub(super) compact: RefCell<Option<gtk4::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ViewSwitcher {
        const NAME: &'static str = "MalusBranchesViewSwitcher";
        type Type = super::ViewSwitcher;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for ViewSwitcher {
        fn dispose(&self) {
            self.full.take();
            self.compact.take();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for ViewSwitcher {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk4::Orientation::Vertical {
                let (min, nat) = tallest(&children(&*self.obj()));
                return (min, nat, -1, -1);
            }
            let width = |w: &RefCell<Option<gtk4::Widget>>| w.borrow().as_ref().map_or(0, |w| w.measure(orientation, -1).1);
            let (full, compact) = (width(&self.full), width(&self.compact));
            (compact.min(full), full, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let (full, compact) = (self.full.borrow(), self.compact.borrow());
            let (Some(full), Some(compact)) = (full.as_ref(), compact.as_ref()) else { return };
            let fits = full.measure(gtk4::Orientation::Horizontal, -1).1 <= width;
            full.set_child_visible(fits);
            compact.set_child_visible(!fits);
            place(if fits { full } else { compact }, 0, width, height, baseline);
        }
    }
}

glib::wrapper! {
    pub struct ViewSwitcher(ObjectSubclass<view_imp::ViewSwitcher>)
        @extends gtk4::Widget;
}

impl ViewSwitcher {
    /// `full` se ve si cabe a su ancho natural; si no, `compact`.
    pub fn new(full: &impl IsA<gtk4::Widget>, compact: &impl IsA<gtk4::Widget>) -> Self {
        let switcher: Self = glib::Object::new();
        switcher.set_valign(gtk4::Align::Center);
        for (slot, widget) in [(&switcher.imp().full, full.as_ref()), (&switcher.imp().compact, compact.as_ref())] {
            widget.set_parent(&switcher);
            slot.replace(Some(widget.clone()));
        }
        switcher
    }
}

/// Lo que se ve de la lupa del botón y del campo cuando la búsqueda va por `p` (0 = botón, 1 = campo).
fn search_fade(p: f64) -> (f64, f64) {
    (1.0 - ((p - 0.25) / 0.45).clamp(0.0, 1.0), ((p - 0.35) / 0.45).clamp(0.0, 1.0))
}

mod search_imp {
    use super::*;

    #[derive(Default)]
    pub struct SearchField {
        pub(super) button: RefCell<Option<gtk4::Widget>>,
        pub(super) entry: RefCell<Option<gtk4::Widget>>,
        pub(super) progress: Cell<f64>,
        pub(super) opening: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SearchField {
        const NAME: &'static str = "MalusBranchesSearchField";
        type Type = super::SearchField;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for SearchField {
        fn dispose(&self) {
            self.button.take();
            self.entry.take();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl SearchField {
        /// Caja de la cápsula que nos envuelve, en nuestras coordenadas.
        fn pill_bounds(&self) -> Option<gtk4::graphene::Rect> {
            let obj = self.obj();
            obj.parent()?.compute_bounds(&*obj)
        }
    }

    impl WidgetImpl for SearchField {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let button = self.button.borrow();
            let Some(button) = button.as_ref() else { return (0, 0, -1, -1) };
            let (_, collapsed, _, _) = button.measure(orientation, -1);
            // El alto es siempre el del botón: la cápsula solo cambia de ancho.
            if orientation == gtk4::Orientation::Vertical {
                return (collapsed, collapsed, -1, -1);
            }
            let padding = self
                .pill_bounds()
                .map(|b| (b.width() - self.obj().width() as f32).round() as i32)
                .filter(|p| (0..=16).contains(p) && self.obj().width() > 0)
                .unwrap_or(8);
            let open = f64::from((SEARCH_WIDTH - padding).max(collapsed));
            let nat = f64::from(collapsed) + (open - f64::from(collapsed)) * self.progress.get();
            (collapsed, nat.round() as i32, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(entry) = self.entry.borrow().as_ref().filter(|e| e.is_child_visible()) {
                let (min, _, _, _) = entry.measure(gtk4::Orientation::Horizontal, -1);
                let (min_h, _, _, _) = entry.measure(gtk4::Orientation::Vertical, -1);
                let h = height.max(min_h);
                let at = gtk4::gsk::Transform::new()
                    .translate(&gtk4::graphene::Point::new(0.0, (height - h) as f32 * 0.5));
                entry.allocate(width.max(min), h, -1, Some(at));
            }
            if let Some(button) = self.button.borrow().as_ref().filter(|b| b.is_child_visible()) {
                let (_, w, _, _) = button.measure(gtk4::Orientation::Horizontal, -1);
                place(button, width - w, w, height, baseline);
            }
        }

        fn state_flags_changed(&self, old: &gtk4::StateFlags) {
            self.parent_state_flags_changed(old);
            self.obj().queue_draw();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let Some(pill) = self.pill_bounds() else { return };
            let p = self.progress.get();
            let (button_alpha, entry_alpha) = search_fade(p);
            if let Some(entry) = self.entry.borrow().as_ref().filter(|e| e.is_child_visible() && entry_alpha > 0.0) {
                snapshot.push_clip(&pill);
                snapshot.push_opacity(entry_alpha);
                obj.snapshot_child(entry, snapshot);
                snapshot.pop();
                snapshot.pop();
            }
            if let Some(button) = self.button.borrow().as_ref().filter(|b| b.is_child_visible() && button_alpha > 0.0) {
                snapshot.save();
                if let Some(b) = button.compute_bounds(&*obj).filter(|_| button_alpha < 1.0) {
                    let (cx, cy) = (b.x() + b.width() * 0.5, b.y() + b.height() * 0.5);
                    let k = (0.5 + 0.5 * button_alpha) as f32;
                    snapshot.translate(&gtk4::graphene::Point::new(cx, cy));
                    snapshot.scale(k, k);
                    snapshot.translate(&gtk4::graphene::Point::new(-cx, -cy));
                }
                snapshot.push_opacity(button_alpha);
                obj.snapshot_child(button, snapshot);
                snapshot.pop();
                snapshot.restore();
            }
            // El aro aparece al final de la apertura y se va en cuanto empieza el cierre.
            let flags = obj.state_flags();
            let focused = flags.contains(gtk4::StateFlags::FOCUS_WITHIN) && !flags.contains(gtk4::StateFlags::BACKDROP);
            let ring = if focused && self.opening.get() { ((p - 0.75) / 0.25).clamp(0.0, 1.0) } else { 0.0 };
            if ring > 0.0 {
                let (w, h) = (f64::from(pill.width()), f64::from(pill.height()));
                snapshot.push_opacity(ring);
                let cr = snapshot.append_cairo(&pill);
                cr.translate(f64::from(pill.x()), f64::from(pill.y()));
                let radius = malus_de_ui::glass::toolbar_pill_radius(h);
                malus_de_ui::glass::paint_glass_input_outline(&cr, w, h, radius, malus_de_ui::glass::widget_is_dark(&*obj), true);
                drop(cr);
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    pub struct SearchField(ObjectSubclass<search_imp::SearchField>)
        @extends gtk4::Widget;
}

impl SearchField {
    /// Va dentro de una cápsula de cristal: al avanzar la animación la ensancha.
    pub fn new(button: &impl IsA<gtk4::Widget>, entry: &impl IsA<gtk4::Widget>) -> Self {
        let field: Self = glib::Object::new();
        let (button, entry) = (button.as_ref(), entry.as_ref());
        entry.set_parent(&field);
        button.set_parent(&field);
        field.imp().button.replace(Some(button.clone()));
        field.imp().entry.replace(Some(entry.clone()));
        field.set_progress(0.0, false);
        field
    }

    /// 0 = botón, 1 = campo desplegado. `opening` distingue abrir de cerrar.
    pub fn set_progress(&self, progress: f64, opening: bool) {
        let imp = self.imp();
        imp.progress.set(progress);
        imp.opening.set(opening);
        if let Some(entry) = imp.entry.borrow().as_ref() {
            entry.set_child_visible(opening || progress > 0.0);
        }
        if let Some(button) = imp.button.borrow().as_ref() {
            button.set_child_visible(progress < 1.0);
            button.set_can_target(!opening && progress <= 0.0);
        }
        self.queue_resize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OVERFLOW: i32 = 37;

    /// Navegación, título, espacio, vistas, agrupar, acciones y búsqueda.
    fn bar(search: i32) -> Vec<Item> {
        let item = |role, min, nat| Item { role, min, nat };
        vec![
            item(Role::Fixed, 74, 74),
            item(Role::Title, 20, 150),
            item(Role::Flexible, 0, 0),
            item(Role::Compactable, 46, 158),
            item(Role::Collapsible, 46, 46),
            item(Role::Collapsible, 112, 112),
            item(Role::Fixed, 37, search),
        ]
    }

    fn total(p: &Plan) -> i32 {
        used(&p.widths, p.overflow.then_some(OVERFLOW))
    }

    #[test]
    fn wide_bar_shows_everything_and_the_space_takes_the_rest() {
        let p = plan(900, OVERFLOW, &bar(37), true);
        assert!(!p.overflow);
        assert_eq!(p.widths[3], Some(158));
        assert_eq!(total(&p), 900);
    }

    #[test]
    fn views_collapse_first_then_the_title_then_the_last_buttons() {
        let full = total(&plan(0, OVERFLOW, &bar(37), false)) + (158 - 46) + 130;
        // Un punto menos de lo que ocupa todo: solo cambia el selector de vistas.
        let p = plan(full - 1, OVERFLOW, &bar(37), true);
        assert_eq!((p.widths[3], p.widths[1], p.overflow), (Some(46), Some(150), false));
        // Ya compacto y sin sitio: se acorta el título.
        let p = plan(full - 112 - 10, OVERFLOW, &bar(37), true);
        assert_eq!((p.widths[1], p.overflow), (Some(140), false));
        // Y por último se recoge la cápsula de la derecha, no la búsqueda.
        let p = plan(full - 112 - 60, OVERFLOW, &bar(37), true);
        assert!(p.overflow);
        assert_eq!((p.widths[5], p.widths[4], p.widths[6]), (None, Some(46), Some(37)));
        assert_eq!(p.widths[1], Some(150), "el título recupera su ancho");
    }

    #[test]
    fn opening_the_search_makes_room_like_finder() {
        // Con este ancho cabe todo salvo las cuatro vistas; al abrir la búsqueda se va la última cápsula.
        let closed = plan(530, OVERFLOW, &bar(37), true);
        assert!(!closed.overflow);
        let open = plan(590, OVERFLOW, &bar(SEARCH_WIDTH), true);
        assert!(open.overflow);
        assert_eq!((open.widths[6], open.widths[5]), (Some(SEARCH_WIDTH), None));
        assert!(total(&open) <= 590);
    }

    #[test]
    fn the_plan_never_overflows_down_to_its_minimum() {
        for search in [37, 120, SEARCH_WIDTH] {
            let items = bar(search);
            let least = 74 + 20 + OVERFLOW + 37 + SPACING * 4;
            for width in least..1000 {
                let p = plan(width, OVERFLOW, &items, true);
                assert!(total(&p) <= width, "{width} px con búsqueda {search}: {p:?}");
                assert!(p.widths[0] == Some(74) && p.widths[6].is_some());
            }
        }
    }

    #[test]
    fn customizing_hides_nothing_and_fixed_spaces_go_before_buttons() {
        let mut items = bar(37);
        assert!(plan(100, OVERFLOW, &items, false).widths.iter().all(Option::is_some));
        items.insert(3, Item { role: Role::Space, min: 28, nat: 28 });
        let p = plan(480, OVERFLOW, &items, true);
        assert_eq!((p.widths[3], p.overflow), (None, false));
    }

    #[test]
    fn the_magnifier_gives_way_to_the_field() {
        assert_eq!(search_fade(0.0), (1.0, 0.0));
        assert_eq!(search_fade(1.0), (0.0, 1.0));
        let (button, entry) = search_fade(0.5);
        assert!(button > 0.0 && entry > 0.0, "se cruzan a mitad de camino");
    }
}
