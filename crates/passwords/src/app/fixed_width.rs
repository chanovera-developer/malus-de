//! Caja vertical de ancho fijo para la barra lateral: mide exactamente lo que se le pide en
//! total (con relleno y borde CSS), pida lo que pida su contenido, y apila los hijos como el
//! GtkBox al que sustituye. Así la barra no se sale nunca del cristal que esmerila el compositor.

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, Orientation};

mod imp {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct FixedWidthLayout {
        pub width: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FixedWidthLayout {
        const NAME: &'static str = "MalusPasswordsFixedWidthLayout";
        type Type = super::FixedWidthLayout;
        type ParentType = gtk4::LayoutManager;
    }

    impl ObjectImpl for FixedWidthLayout {}

    impl LayoutManagerImpl for FixedWidthLayout {
        fn request_mode(&self, _widget: &gtk4::Widget) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, widget: &gtk4::Widget, orientation: Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let width = inner_width(widget, self.width.get());
            if orientation == Orientation::Horizontal {
                return (width, width, -1, -1);
            }
            let for_w = if for_size < 0 { width } else { for_size };
            let (mut min, mut nat) = (0, 0);
            for c in children(widget) {
                let (cm, cn, _, _) = c.measure(Orientation::Vertical, for_w);
                min += cm;
                nat += cn;
            }
            (min, nat, -1, -1)
        }

        fn allocate(&self, widget: &gtk4::Widget, w: i32, h: i32, _baseline: i32) {
            let kids = children(widget);
            let mins: Vec<i32> = kids.iter().map(|c| c.measure(Orientation::Vertical, w).0).collect();
            let extra = (h - mins.iter().sum::<i32>()).max(0);
            let expanders = kids.iter().filter(|c| c.compute_expand(Orientation::Vertical)).count().max(1) as i32;
            let mut y = 0;
            for (c, m) in kids.iter().zip(mins) {
                // El sobrante de altura va al que se expande (el ScrolledWindow).
                let ch = if c.compute_expand(Orientation::Vertical) { m + extra / expanders } else { m };
                c.size_allocate(&gtk4::Allocation::new(0, y, w, ch), -1);
                y += ch;
            }
        }
    }

    fn children(widget: &gtk4::Widget) -> Vec<gtk4::Widget> {
        let mut v = Vec::new();
        let mut child = widget.first_child();
        while let Some(c) = child {
            if c.should_layout() {
                v.push(c.clone());
            }
            child = c.next_sibling();
        }
        v
    }

    /// Ancho del contenido si en total (con relleno y borde CSS) debe medir `outer`.
    #[allow(deprecated)]
    fn inner_width(widget: &gtk4::Widget, outer: i32) -> i32 {
        let ctx = widget.style_context();
        let (p, b) = (ctx.padding(), ctx.border());
        (outer - (p.left() + p.right() + b.left() + b.right()) as i32).max(0)
    }
}

glib::wrapper! {
    pub struct FixedWidthLayout(ObjectSubclass<imp::FixedWidthLayout>) @extends gtk4::LayoutManager;
}

impl FixedWidthLayout {
    pub fn new(width: i32) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().width.set(width);
        obj
    }
}
