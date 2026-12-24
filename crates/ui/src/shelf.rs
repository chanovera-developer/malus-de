//! Estante horizontal del App Store: columnas de filas que pasan de página con ⟨ ⟩, y la columna siguiente
//! asomando por el borde.
//!
//! ```ignore
//! let shelf = Shelf::new(3, 360); // tres filas por columna, columnas de 360 px o más
//! shelf.append(&row);
//! ```
//!
//! Lo que queda fuera de la vista no se dibuja ni se considera mostrado (`map`), así que las
//! imágenes que se piden al mostrarse esperan a que se llegue a ellas.

use crate::glass::widget_is_dark;
use crate::shape;
use crate::tokens::Rgba;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, Align, Button, DrawingArea, Image, Orientation, Overlay};
use std::cell::{Cell, RefCell};

const ARROW_WIDTH: i32 = 28;
const ARROW_HEIGHT: i32 = 52;
/// Duración del paso de página.
const SLIDE: f64 = 0.42;

/// Reparto de un estante de `width` px: cuántas columnas enteras se ven y cuánto mide cada una.
/// Separación entre columnas.
const GAP: i32 = 20;

fn columns(width: i32, padding: i32, gap: i32, min_column: i32) -> (i32, i32) {
    let room = (width - 2 * padding).max(1);
    let n = ((room + gap) / (min_column + gap)).max(1);
    (n, (room - gap * (n - 1)) / n)
}

mod imp {
    use super::*;

    pub struct Shelf {
        pub children: RefCell<Vec<gtk4::Widget>>,
        pub rows: Cell<i32>,
        pub min_column: Cell<i32>,
        pub padding: Cell<i32>,
        pub gap: Cell<i32>,
        /// Desplazamiento en píxeles.
        pub offset: Cell<f64>,
        /// Paso de página en marcha: de dónde, a dónde y cuándo empezó.
        pub slide: Cell<Option<(f64, f64, i64)>>,
        pub ticking: Cell<bool>,
        pub hovered: Cell<bool>,
        pub arrows: RefCell<Option<[Overlay; 2]>>,
        /// Columna por la que empezar, hasta que haya medidas.
        pub start: Cell<Option<i32>>,
    }

    impl Default for Shelf {
        fn default() -> Self {
            Self {
                children: RefCell::default(),
                rows: Cell::new(1),
                min_column: Cell::new(360),
                padding: Cell::new(40),
                gap: Cell::new(GAP),
                offset: Cell::new(0.0),
                slide: Cell::new(None),
                ticking: Cell::new(false),
                hovered: Cell::new(false),
                arrows: RefCell::default(),
                start: Cell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Shelf {
        const NAME: &'static str = "MalusShelf";
        type Type = super::Shelf;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Shelf {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Shelf {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == Orientation::Horizontal {
                let min = 2 * self.padding.get() + 200;
                return (min, min.max(self.min_column.get() + 2 * self.padding.get()), -1, -1);
            }
            let width = if for_size > 0 { for_size } else { self.obj().width().max(900) };
            let (_, column) = columns(width, self.padding.get(), self.gap.get(), self.min_column.get());
            let children = self.children.borrow();
            let row = children.iter().map(|c| c.measure(Orientation::Vertical, column).1).max().unwrap_or(0);
            let height = row * self.rows.get().min(children.len() as i32).max(0);
            (height, height, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let (padding, gap, rows) = (self.padding.get(), self.gap.get(), self.rows.get().max(1));
            let (_, column) = columns(width, padding, gap, self.min_column.get());
            let count = self.children.borrow().len() as i32;
            let used = rows.min(count.max(1));
            let row = height / used;
            if let Some(start) = self.start.take() {
                self.offset.set(f64::from(start * (column + gap)));
            }
            let offset = self.offset.get().clamp(0.0, self.obj().max_offset());
            self.offset.set(offset);
            for (i, child) in self.children.borrow().iter().enumerate() {
                let i = i as i32;
                let x = padding + (i / rows) * (column + gap) - offset.round() as i32;
                let seen = x < width && x + column > 0;
                child.set_child_visible(seen);
                if seen {
                    child.allocate(column, row, -1, Some(gtk4::gsk::Transform::new().translate(&gtk4::graphene::Point::new(x as f32, ((i % rows) * row) as f32))));
                }
            }
            if let Some([left, right]) = self.arrows.borrow().as_ref() {
                let show = self.hovered.get();
                let max = self.obj().max_offset();
                let target = self.slide.get().map_or(offset, |s| s.1);
                for (arrow, on, x) in [
                    (left, show && target > 0.5, padding / 2 - ARROW_WIDTH / 2),
                    (right, show && target < max - 0.5, width - padding / 2 - ARROW_WIDTH / 2),
                ] {
                    arrow.set_child_visible(on);
                    if on {
                        let _ = arrow.measure(Orientation::Horizontal, -1);
                        let y = (height - ARROW_HEIGHT) / 2;
                        arrow.allocate(ARROW_WIDTH, ARROW_HEIGHT, -1, Some(gtk4::gsk::Transform::new().translate(&gtk4::graphene::Point::new(x as f32, y as f32))));
                    }
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Shelf(ObjectSubclass<imp::Shelf>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Shelf {
    /// Lo que medirá cada columna en un estante así de ancho, para pedir las imágenes a su tamaño.
    pub fn column_width(width: i32, padding: i32, min_column: i32) -> i32 {
        columns(width, padding, GAP, min_column).1
    }

    /// `rows` por columna; `min_column`, el ancho mínimo de cada una (caben las que quepan).
    pub fn new(rows: i32, min_column: i32) -> Self {
        crate::style::ensure();
        let this: Self = glib::Object::new();
        this.imp().rows.set(rows.max(1));
        this.imp().min_column.set(min_column);
        this.set_overflow(gtk4::Overflow::Hidden);
        this.set_hexpand(true);
        this.set_valign(Align::Start);

        let back = arrow("go-previous-symbolic", malus_de_common::i18n::t("common.back"));
        let forward = arrow("go-next-symbolic", malus_de_common::i18n::t("common.forward"));
        for ((shell, button), dir) in [(&back, -1), (&forward, 1)] {
            shell.set_parent(&this);
            let weak = this.downgrade();
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.page(dir);
                }
            });
        }
        *this.imp().arrows.borrow_mut() = Some([back.0, forward.0]);

        let motion = gtk4::EventControllerMotion::new();
        for on in [true, false] {
            let weak = this.downgrade();
            let set = move || {
                if let Some(this) = weak.upgrade() {
                    this.imp().hovered.set(on);
                    this.queue_allocate();
                }
            };
            if on {
                motion.connect_enter(move |_, _, _| set());
            } else {
                motion.connect_leave(move |_| set());
            }
        }
        this.add_controller(motion);

        // Dos dedos a los lados en el panel táctil; lo vertical sigue siendo de la página.
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
        {
            let weak = this.downgrade();
            scroll.connect_scroll(move |c, dx, dy| {
                let Some(this) = weak.upgrade() else { return glib::Propagation::Proceed };
                if dx.abs() <= dy.abs() {
                    return glib::Propagation::Proceed;
                }
                let step = if c.unit() == gtk4::gdk::ScrollUnit::Wheel { 80.0 } else { 1.0 };
                let imp = this.imp();
                imp.slide.set(None);
                imp.offset.set((imp.offset.get() + dx * step).clamp(0.0, this.max_offset()));
                this.queue_allocate();
                glib::Propagation::Stop
            });
        }
        this.add_controller(scroll);
        this
    }

    /// Margen a los lados: por él asoma la columna siguiente.
    pub fn set_padding(&self, padding: i32) {
        self.imp().padding.set(padding);
        self.queue_resize();
    }

    pub fn append(&self, child: &impl IsA<gtk4::Widget>) {
        let child = child.as_ref();
        // Por debajo de las flechas.
        match self.imp().arrows.borrow().as_ref() {
            Some([left, _]) => child.insert_before(self, Some(left)),
            None => child.set_parent(self),
        }
        self.imp().children.borrow_mut().push(child.clone());
        self.queue_resize();
    }

    /// Cuántas columnas hay.
    fn count(&self) -> i32 {
        (self.imp().children.borrow().len() as i32 + self.imp().rows.get() - 1) / self.imp().rows.get()
    }

    fn step(&self) -> f64 {
        let imp = self.imp();
        f64::from(columns(self.width(), imp.padding.get(), imp.gap.get(), imp.min_column.get()).1 + imp.gap.get())
    }

    fn max_offset(&self) -> f64 {
        let imp = self.imp();
        let (seen, _) = columns(self.width(), imp.padding.get(), imp.gap.get(), imp.min_column.get());
        f64::from((self.count() - seen).max(0)) * self.step()
    }

    /// Empieza en la columna `index`, sin animación.
    pub fn show_from(&self, index: usize) {
        self.imp().start.set(Some(index as i32));
        self.queue_allocate();
    }

    /// Avanza (`1`) o retrocede (`-1`) lo que se ve de una vez.
    pub fn page(&self, direction: i32) {
        let imp = self.imp();
        let (seen, _) = columns(self.width(), imp.padding.get(), imp.gap.get(), imp.min_column.get());
        let from = imp.offset.get();
        let base = imp.slide.get().map_or(from, |s| s.1);
        let step = self.step().max(1.0);
        let to = ((base / step).round() + f64::from(direction * seen)) * step;
        let to = to.clamp(0.0, self.max_offset());
        if (to - base).abs() < 0.5 {
            return;
        }
        if !self.settings().is_gtk_enable_animations() {
            imp.offset.set(to);
            self.queue_allocate();
            return;
        }
        let now = self.frame_clock().map_or(0, |c| c.frame_time());
        imp.slide.set(Some((from, to, now)));
        if !imp.ticking.replace(true) {
            self.add_tick_callback(|this, clock| {
                let imp = this.imp();
                let Some((from, to, start)) = imp.slide.get() else {
                    imp.ticking.set(false);
                    return glib::ControlFlow::Break;
                };
                let t = ((clock.frame_time() - start) as f64 / 1e6 / SLIDE).clamp(0.0, 1.0);
                // Sale rápido y se posa.
                let eased = 1.0 - (1.0 - t).powi(4);
                imp.offset.set(from + (to - from) * eased);
                if t >= 1.0 {
                    imp.slide.set(None);
                }
                this.queue_allocate();
                glib::ControlFlow::Continue
            });
        }
        self.queue_allocate();
    }
}

/// Cápsula translúcida con una flecha.
fn arrow(icon: &str, label: &str) -> (Overlay, Button) {
    let image = Image::builder().icon_name(icon).pixel_size(18).build();
    let button = Button::builder()
        .child(&image)
        .has_frame(false)
        .css_classes(["mui-button"])
        .tooltip_text(label)
        .width_request(ARROW_WIDTH)
        .height_request(ARROW_HEIGHT)
        .build();
    let bg = DrawingArea::builder().content_width(ARROW_WIDTH).content_height(ARROW_HEIGHT).can_target(false).build();
    let weak = button.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let flags = weak.upgrade().map(|b| b.state_flags()).unwrap_or(gtk4::StateFlags::empty());
        let hover = flags.contains(gtk4::StateFlags::PRELIGHT);
        let color = if widget_is_dark(area) {
            Rgba::new(0.42, 0.42, 0.44, if hover { 0.96 } else { 0.86 })
        } else {
            Rgba::new(0.85, 0.85, 0.87, if hover { 0.98 } else { 0.88 })
        };
        shape::squircle(cr, 0.0, 0.0, f64::from(w), f64::from(h), f64::from(w) / 2.0);
        shape::fill(cr, color);
    });
    {
        let bg = bg.clone();
        button.connect_state_flags_changed(move |_, _| bg.queue_draw());
    }
    let shell = Overlay::builder().child(&bg).build();
    shell.add_overlay(&button);
    (shell, button)
}

#[cfg(test)]
mod tests {
    use super::columns;

    #[test]
    fn the_next_column_peeks_out() {
        // La ventana del App Store: 960 px de contenido, dos columnas de 430 y 20 entre ellas.
        assert_eq!(columns(960, 40, 20, 360), (2, 430));
        assert_eq!(columns(1240, 40, 20, 360), (3, 373));
        assert_eq!(columns(300, 40, 20, 360), (1, 220), "estrecha, una y más pequeña");
        assert_eq!(columns(960, 40, 20, 10_000), (1, 880), "una sola a lo ancho");
    }
}
