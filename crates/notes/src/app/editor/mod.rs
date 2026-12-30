//! El editor: un `GtkTextView` que dibuja en el margen lo que no es texto (viñetas, números, casillas y la
//! barra de la cita), con su propio deshacer y sus teclas.

pub mod buffer;
pub mod commands;
mod draw;
mod keys;
pub mod look;
mod table;

pub use buffer::{Embed, Enter, Line, NoteBuffer, Object};

use buffer::Edit;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, Snapshot, TextViewLayer};
use notes_core::doc::{Block, Marks, Style};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Sin escribir este rato, lo siguiente se deshace aparte.
const PAUSE: Duration = Duration::from_millis(1200);
const HISTORY: usize = 200;

/// Aire de las celdas de una tabla.
const CELL_SIDE: i32 = 9;
const CELL_EDGE: i32 = 5;

/// Una versión del documento, con el cursor (línea y letra).
#[derive(Clone)]
pub struct Version {
    blocks: Rc<Vec<Block>>,
    cursor: (usize, usize),
}

/// Lo que hay bajo el cursor, para los menús.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Format {
    pub marks: Marks,
    pub line: Line,
    /// En una tabla o un dibujo no hay estilo de párrafo.
    pub object: bool,
    pub selection: bool,
}

type Hook<T> = RefCell<Option<Rc<dyn Fn(T)>>>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct NoteView {
        pub note: NoteBuffer,
        /// Celda de una tabla: solo formato de texto.
        pub cell: Cell<bool>,
        pub date: RefCell<String>,
        pub undo: RefCell<Vec<Version>>,
        pub redo: RefCell<Vec<Version>>,
        pub last_edit: Cell<Option<(Edit, Instant)>>,
        pub on_change: Hook<()>,
        pub on_format: Hook<()>,
        pub on_link: Hook<String>,
        pub on_date: Hook<()>,
        pub on_equals: Hook<()>,
        pub on_paste: RefCell<Option<Rc<dyn Fn() -> bool>>>,
        /// Hace lo que se ancla al texto y no es de aquí: adjuntos y dibujos.
        pub on_object: RefCell<Option<Rc<dyn Fn(&Block) -> Option<Object>>>>,
        /// En una celda: la nota en la que está y sus teclas.
        pub outer: glib::WeakRef<super::NoteView>,
        pub on_key: RefCell<Option<Rc<dyn Fn(gdk::Key, gdk::ModifierType) -> bool>>>,
        /// Encabezado bajo el puntero, que enseña su flecha.
        pub hovered: Cell<Option<usize>>,
        /// Ancho que se ha dado a lo anclado.
        pub fitted: Cell<i32>,
        pub numbers: RefCell<Option<Rc<Vec<u32>>>>,
        pub tail: RefCell<Option<String>>,
        /// Alto de la barra que flota encima del texto.
        pub header: Cell<i32>,
        pub pending_scroll: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NoteView {
        const NAME: &'static str = "MalusNoteView";
        type Type = super::NoteView;
        type ParentType = gtk4::TextView;
    }

    impl ObjectImpl for NoteView {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().prepare();
        }
    }

    impl WidgetImpl for NoteView {
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            let obj = self.obj();
            if !self.cell.get() && self.fitted.replace(width) != width {
                let weak = obj.downgrade();
                // Fuera del reparto de tamaños: cambia lo que piden los anclados.
                glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                    if let Some(view) = weak.upgrade() {
                        view.fit_objects();
                    }
                    glib::ControlFlow::Break
                });
            }
        }
    }

    impl TextViewImpl for NoteView {
        fn snapshot_layer(&self, layer: TextViewLayer, snapshot: Snapshot) {
            if layer == TextViewLayer::BelowText {
                self.obj().draw_margin(&snapshot);
            }
            self.parent_snapshot_layer(layer, snapshot);
        }

        fn copy_clipboard(&self) {
            self.obj().copy();
        }

        fn cut_clipboard(&self) {
            let obj = self.obj();
            if obj.copy() {
                self.note.delete_selection(true, obj.is_editable());
            }
        }

        fn paste_clipboard(&self) {
            self.obj().paste();
        }
    }
}

glib::wrapper! {
    pub struct NoteView(ObjectSubclass<imp::NoteView>)
        @extends gtk4::TextView, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Scrollable;
}

impl NoteView {
    pub fn new() -> Self {
        glib::Object::builder().property("wrap-mode", gtk4::WrapMode::WordChar).build()
    }

    /// Vista para una celda de una tabla de `outer`: lo que cambia en ella es un cambio de la nota.
    pub fn cell(outer: &Self) -> Self {
        let view = Self::new();
        view.imp().cell.set(true);
        view.note().imp().side.set(Some(CELL_SIDE));
        view.imp().outer.set(Some(outer));
        view.set_accepts_tab(false);
        view.set_right_margin(CELL_SIDE);
        view.set_top_margin(CELL_EDGE);
        view.set_bottom_margin(CELL_EDGE);
        view.sync_tail();
        view
    }

    pub fn on_key(&self, f: impl Fn(gdk::Key, gdk::ModifierType) -> bool + 'static) {
        *self.imp().on_key.borrow_mut() = Some(Rc::new(f));
    }

    /// Quien hace los adjuntos y los dibujos.
    pub fn on_object(&self, f: impl Fn(&Block) -> Option<Object> + 'static) {
        *self.imp().on_object.borrow_mut() = Some(Rc::new(f));
    }

    fn make_object(&self, block: &Block) -> Option<Object> {
        match block {
            Block::Table(t) => Some(table::make(self, t)),
            Block::Divider => Some(divider()),
            _ => {
                let f = self.imp().on_object.borrow().clone();
                f.and_then(|f| f(block))
            }
        }
    }

    /// Ancho del texto.
    pub fn text_width(&self) -> i32 {
        self.width() - look::MARGIN * 2
    }

    fn fit_objects(&self) {
        let width = self.text_width();
        if width > 0 {
            self.note().objects().iter().for_each(|o| o.embed.fit(width));
        }
    }

    pub fn is_cell(&self) -> bool {
        self.imp().cell.get()
    }

    pub fn note(&self) -> &NoteBuffer {
        &self.imp().note
    }

    fn prepare(&self) {
        let note = self.note();
        self.set_buffer(Some(note));
        self.add_css_class("nt-text");
        self.set_right_margin(look::MARGIN);
        self.set_bottom_margin(60);
        self.set_input_hints(gtk4::InputHints::NONE);
        let weak = self.downgrade();
        note.set_before_edit(move |edit| {
            if let Some(view) = weak.upgrade() {
                view.before(edit);
            }
        });
        let weak = self.downgrade();
        note.set_after_edit(move || {
            if let Some(view) = weak.upgrade() {
                view.after_program();
                view.changed();
            }
        });
        let weak = self.downgrade();
        note.connect_changed(move |_| {
            if let Some(view) = weak.upgrade() {
                view.imp().numbers.take();
            }
        });
        let weak = self.downgrade();
        note.set_make_object(move |block, anchor| {
            let view = weak.upgrade()?;
            let object = view.make_object(block)?;
            let width = view.text_width();
            if width > 0 {
                object.embed.fit(width);
            }
            view.add_child_at_anchor(&object.widget, anchor);
            Some(object)
        });
        let weak = self.downgrade();
        note.connect_mark_set(move |note, _, mark| {
            let Some(view) = weak.upgrade() else { return };
            if note.imp().raw.get() || !(*mark == note.get_insert() || *mark == note.selection_bound()) {
                return;
            }
            // Lo elegido sin escribir vale mientras no se mueva el cursor.
            if note.imp().action_depth.get() == 0 {
                note.forget_typing();
            }
            view.tell_format();
            view.keep_cursor_in_sight();
        });
        let controllers = self.observe_controllers();
        let gestures = (0..controllers.n_items()).filter_map(|i| controllers.item(i).and_downcast::<gtk4::Gesture>());
        self.leave_clicks_to_objects(gestures.map(|g| (g.clone(), g.propagation_phase())).collect());
        // GTK no vuelve a enseñar el cursor cuando el foco viene de una celda, que está dentro.
        self.connect_has_focus_notify(|view| {
            if view.has_focus() {
                view.set_cursor_visible(false);
                view.set_cursor_visible(view.is_editable());
            }
        });
        self.install_keys();
        self.install_pointer();
        self.sync_tail();
    }

    // ---- Avisos ----

    pub fn on_change(&self, f: impl Fn() + 'static) {
        *self.imp().on_change.borrow_mut() = Some(Rc::new(move |()| f()));
    }

    pub fn on_format(&self, f: impl Fn() + 'static) {
        *self.imp().on_format.borrow_mut() = Some(Rc::new(move |()| f()));
    }

    pub fn on_link(&self, f: impl Fn(String) + 'static) {
        *self.imp().on_link.borrow_mut() = Some(Rc::new(f));
    }

    pub fn on_date(&self, f: impl Fn() + 'static) {
        *self.imp().on_date.borrow_mut() = Some(Rc::new(move |()| f()));
    }

    pub fn on_equals(&self, f: impl Fn() + 'static) {
        *self.imp().on_equals.borrow_mut() = Some(Rc::new(move |()| f()));
    }

    /// Antes de pegar texto: devuelve si ya se ha encargado (una imagen, unos archivos).
    pub fn on_paste(&self, f: impl Fn() -> bool + 'static) {
        *self.imp().on_paste.borrow_mut() = Some(Rc::new(f));
    }

    fn call<T>(hook: &Hook<T>, value: T) {
        let f = hook.borrow().clone();
        if let Some(f) = f {
            f(value);
        }
    }

    pub fn changed(&self) {
        if let Some(outer) = self.imp().outer.upgrade() {
            Self::call(&outer.imp().on_change, ());
        }
        Self::call(&self.imp().on_change, ());
        self.keep_cursor_in_sight();
    }

    fn tell_format(&self) {
        if let Some(outer) = self.imp().outer.upgrade() {
            Self::call(&outer.imp().on_format, ());
        }
        Self::call(&self.imp().on_format, ());
    }

    // ---- Contenido ----

    /// Enseña otra nota y olvida lo que se podía deshacer.
    pub fn load(&self, blocks: &[Block]) {
        self.note().replace_all(blocks);
        self.imp().undo.borrow_mut().clear();
        self.imp().redo.borrow_mut().clear();
        self.imp().last_edit.set(None);
        self.after_program();
        self.note().quietly(|| self.note().place_cursor(&self.note().start_iter()));
        self.tell_format();
    }

    pub fn blocks(&self) -> Vec<Block> {
        self.note().blocks()
    }

    /// Tras un cambio hecho por el programa.
    fn after_program(&self) {
        self.imp().numbers.take();
        self.note().refold();
        self.sync_tail();
        self.queue_draw();
    }

    fn cursor_place(&self) -> (usize, usize) {
        let cursor = self.note().cursor();
        (cursor.line() as usize, cursor.line_offset() as usize)
    }

    fn version(&self) -> Version {
        Version { blocks: Rc::new(self.blocks()), cursor: self.cursor_place() }
    }

    /// Guarda lo que hay antes de un cambio, si no sigue al anterior.
    fn before(&self, edit: Edit) {
        let imp = self.imp();
        if let Some(outer) = imp.outer.upgrade() {
            outer.before(edit);
            return;
        }
        let now = Instant::now();
        let follows = imp.last_edit.get().is_some_and(|(last, at)| last == edit && edit != Edit::Format && now - at < PAUSE);
        imp.last_edit.set(Some((edit, now)));
        if follows {
            return;
        }
        let version = self.version();
        let mut undo = imp.undo.borrow_mut();
        undo.push(version);
        if undo.len() > HISTORY {
            undo.remove(0);
        }
        imp.redo.borrow_mut().clear();
    }

    /// Para un cambio que no pasa por el teclado: un formato, una tabla, mover un elemento.
    pub fn checkpoint(&self) {
        self.before(Edit::Format);
    }

    pub fn can_undo(&self) -> bool {
        !self.imp().undo.borrow().is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.imp().redo.borrow().is_empty()
    }

    fn travel(&self, from: &RefCell<Vec<Version>>, to: &RefCell<Vec<Version>>) {
        let Some(version) = from.borrow_mut().pop() else { return };
        let now = self.version();
        // Escribiendo en una tabla, se sigue en la misma celda.
        let cell = self.note().objects().iter().find_map(|o| Some((self.note().line_of(&o.widget)?, o.embed.place()?)));
        self.show(&now.blocks, &version.blocks, version.cursor);
        to.borrow_mut().push(now);
        self.imp().last_edit.set(None);
        if let Some((line, (row, column))) = cell {
            if !self.note().object(line).is_some_and(|o| o.embed.enter(Enter::Cell(row, column))) {
                self.grab_focus();
            }
        }
        self.changed();
        self.tell_format();
    }

    pub fn undo(&self) {
        self.travel(&self.imp().undo, &self.imp().redo);
    }

    pub fn redo(&self) {
        self.travel(&self.imp().redo, &self.imp().undo);
    }

    fn show(&self, now: &[Block], new: &[Block], cursor: (usize, usize)) {
        let note = self.note();
        note.change(now, new);
        note.quietly(|| note.place_cursor(&note.at(cursor.0, cursor.1)));
        self.after_program();
    }

    /// Cambia el documento entero de una vez (como una orden que se puede deshacer).
    pub fn rewrite(&self, cursor: (usize, usize), f: impl FnOnce(&mut Vec<Block>)) {
        self.checkpoint();
        let now = self.blocks();
        let mut new = now.clone();
        f(&mut new);
        self.show(&now, &new, cursor);
        self.changed();
        self.tell_format();
    }

    // ---- Aspecto ----

    /// La última línea, si está vacía, toma su aspecto de la vista.
    fn sync_tail(&self) {
        let note = self.note();
        let last = note.line_count() as usize - 1;
        let line = note.line_info(last);
        let class = look::tail_class(if note.is_line_empty(last) { line.style } else { Style::Body });
        let old = self.imp().tail.replace(Some(class.clone()));
        if old.as_ref() != Some(&class) {
            if let Some(old) = old {
                self.remove_css_class(&old);
            }
            self.add_css_class(&class);
        }
        let margin = if self.is_cell() { CELL_SIDE } else { look::left(&line) };
        let (above, below) = look::spacing(line.style);
        self.set_left_margin(margin);
        self.set_pixels_above_lines(above);
        self.set_pixels_below_lines(below);
        self.set_justification(look::justification(line.align));
    }

    pub fn set_date(&self, text: &str) {
        *self.imp().date.borrow_mut() = text.to_string();
        self.queue_draw();
    }

    pub fn set_header(&self, height: i32) {
        self.imp().header.set(height);
        self.set_top_margin(height + draw::DATE_HEIGHT);
    }

    pub fn format(&self) -> Format {
        let note = self.note();
        let line = note.cursor().line() as usize;
        Format { marks: note.current_marks(), line: note.line_info(line), object: note.has_object(line), selection: note.has_selection() }
    }

    fn numbers(&self) -> Rc<Vec<u32>> {
        let known = self.imp().numbers.borrow().clone();
        known.unwrap_or_else(|| {
            let note = self.note();
            let numbers = Rc::new(note.with_lines(|lines| {
                notes_core::doc::numbers(lines.iter().enumerate().map(|(i, l)| (l.style.is_list() || !note.has_object(i)).then_some((l.style, l.indent))))
            }));
            *self.imp().numbers.borrow_mut() = Some(numbers.clone());
            numbers
        })
    }

    /// GTK deja el cursor debajo de la barra que flota: aquí se baja la vista lo que falte.
    fn keep_cursor_in_sight(&self) {
        if self.is_cell() || self.imp().pending_scroll.replace(true) {
            return;
        }
        let weak = self.downgrade();
        glib::idle_add_local_full(glib::Priority::LOW, move || {
            if let Some(view) = weak.upgrade() {
                view.imp().pending_scroll.set(false);
                let place = view.iter_location(&view.note().cursor());
                let (_, y) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, place.x(), place.y());
                let hidden = view.imp().header.get() + 6 - y;
                if let Some(adjustment) = view.vadjustment().filter(|_| hidden > 0 && view.has_focus()) {
                    adjustment.set_value(adjustment.value() - f64::from(hidden));
                }
            }
            glib::ControlFlow::Break
        });
    }

    /// Un punto de la vista en el texto.
    fn point(&self, x: f64, y: f64) -> (i32, i32) {
        self.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32)
    }

    /// Coloca el cursor donde cae un archivo soltado.
    pub fn place_cursor_at(&self, x: f64, y: f64) {
        let (bx, by) = self.point(x, y);
        if let Some(iter) = self.iter_at_location(bx, by) {
            self.note().place_cursor(&iter);
        }
    }

    /// GTK atiende también los clics de lo anclado (una celda, un adjunto) y se queda con el foco: sus
    /// gestos se apagan mientras el clic no es del texto.
    fn leave_clicks_to_objects(&self, own: Vec<(gtk4::Gesture, gtk4::PropagationPhase)>) {
        let press = gtk4::GestureClick::builder().button(0).propagation_phase(gtk4::PropagationPhase::Capture).build();
        let weak = self.downgrade();
        press.connect_pressed(move |_, _, x, y| {
            let Some(view) = weak.upgrade() else { return };
            let inside = view.pick(x, y, gtk4::PickFlags::DEFAULT).is_some_and(|w| view.note().objects().iter().any(|o| w == o.widget || w.is_ancestor(&o.widget)));
            for (gesture, phase) in &own {
                gesture.set_propagation_phase(if inside { gtk4::PropagationPhase::None } else { *phase });
            }
        });
        self.add_controller(press);
    }

    fn install_pointer(&self) {
        let click = gtk4::GestureClick::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk4::PropagationPhase::Capture).build();
        let weak = self.downgrade();
        click.connect_pressed(move |g, n, x, y| {
            let Some(view) = weak.upgrade() else { return };
            if view.is_cell() || n > 1 {
                return;
            }
            if let Some(line) = view.checkbox_at(x, y) {
                g.set_state(gtk4::EventSequenceState::Claimed);
                view.toggle_checked_line(line);
            } else if let Some(line) = view.fold_at(x, y) {
                g.set_state(gtk4::EventSequenceState::Claimed);
                view.set_folded(line, !view.note().line_info(line).collapsed);
            } else if view.on_date_text(y) {
                Self::call(&view.imp().on_date, ());
            }
        });
        self.add_controller(click);

        // Un enlace se abre al soltar, si no se estaba seleccionando.
        let release = gtk4::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
        let weak = self.downgrade();
        release.connect_released(move |_, n, x, y| {
            let Some(view) = weak.upgrade() else { return };
            if n == 1 && !view.note().has_selection() {
                if let Some(url) = view.link_under(x, y) {
                    Self::call(&view.imp().on_link, url);
                }
            }
        });
        self.add_controller(release);

        let motion = gtk4::EventControllerMotion::new();
        let weak = self.downgrade();
        motion.connect_motion(move |_, x, y| {
            let Some(view) = weak.upgrade() else { return };
            let hovered = view.heading_under(y);
            if view.imp().hovered.replace(hovered) != hovered {
                view.queue_draw();
            }
            let name = if view.link_under(x, y).is_some() {
                "pointer"
            } else if view.checkbox_at(x, y).is_some() || view.fold_at(x, y).is_some() || view.on_date_text(y) {
                "default"
            } else {
                "text"
            };
            if view.cursor().and_then(|c| c.name()).as_deref() != Some(name) {
                view.set_cursor_from_name(Some(name));
            }
        });
        let weak = self.downgrade();
        motion.connect_leave(move |_| {
            if let Some(view) = weak.upgrade().filter(|v| v.imp().hovered.take().is_some()) {
                view.queue_draw();
            }
        });
        self.add_controller(motion);
    }

    fn link_under(&self, x: f64, y: f64) -> Option<String> {
        let (bx, by) = self.point(x, y);
        let iter = self.iter_at_location(bx, by)?;
        self.note().link_at(&iter).map(|(url, ..)| url)
    }
}

struct Divider(gtk4::DrawingArea);

impl Embed for Divider {
    fn read(&self) -> Block {
        Block::Divider
    }

    fn fit(&self, width: i32) {
        self.0.set_width_request(width);
    }
}

fn divider() -> Object {
    let area = gtk4::DrawingArea::builder().height_request(21).can_target(false).build();
    area.set_draw_func(|area, cr, w, h| {
        let c = area.color();
        cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 0.18);
        cr.rectangle(0.0, f64::from(h / 2), f64::from(w), 1.0);
        let _ = cr.fill();
    });
    Object { widget: area.clone().upcast(), embed: Rc::new(Divider(area)) }
}
