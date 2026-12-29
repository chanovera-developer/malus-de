//! Reparto de las tarjetas de aviso: un solo hijo y un ancho que no cambia.
//!
//! El `Overlay` de la tarjeta pregunta el alto sin decir el ancho; aquí se responde con el de
//! verdad, que es el que parte el texto en líneas.

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, Orientation};

pub const WIDTH: i32 = 344;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CardLayout;

    #[glib::object_subclass]
    impl ObjectSubclass for CardLayout {
        const NAME: &'static str = "MalusLockCardLayout";
        type Type = super::CardLayout;
        type ParentType = gtk4::LayoutManager;
    }

    impl ObjectImpl for CardLayout {}

    impl LayoutManagerImpl for CardLayout {
        fn request_mode(&self, _: &gtk4::Widget) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, shell: &gtk4::Widget, orientation: Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == Orientation::Horizontal {
                return (WIDTH, WIDTH, -1, -1);
            }
            let width = if for_size < 0 { WIDTH } else { for_size };
            let height = shell.first_child().map_or(0, |c| c.measure(Orientation::Vertical, width).1);
            (height, height, -1, -1)
        }

        fn allocate(&self, shell: &gtk4::Widget, width: i32, height: i32, _: i32) {
            if let Some(child) = shell.first_child() {
                child.size_allocate(&gtk4::Allocation::new(0, 0, width, height), -1);
            }
        }
    }
}

glib::wrapper! {
    pub struct CardLayout(ObjectSubclass<imp::CardLayout>) @extends gtk4::LayoutManager;
}

impl Default for CardLayout {
    fn default() -> Self {
        glib::Object::new()
    }
}
