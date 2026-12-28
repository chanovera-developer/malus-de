//! Menú del botón derecho de un widget.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib, Box as GtkBox, Button, Orientation, Popover};
use malus_de_common::file_chooser::ChooserRequest;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::button::{check_row, menu_row};

use crate::stage::Rect;
use crate::widget_editor;
use crate::widget_store::{edit, read};

/// Quien enseña un widget: el centro de notificaciones o el escritorio de una pantalla.
pub trait Host {
    /// De donde cuelgan los globos.
    fn view(&self) -> gtk4::Widget;
    fn is_editing(&self) -> bool;
    fn remove_widget(self: Rc<Self>, id: u32);
    /// Abre «Editar widgets».
    fn edit_all(&self);
    /// Su pantalla, y dónde está el widget `id` en ella.
    fn spot(&self, id: u32) -> Option<(gdk::Monitor, Rect)>;
}

/// Abre un globo colgado de (`x`, `y`) con `content`.
fn pop_at(host: &Rc<dyn Host>, content: &impl IsA<gtk4::Widget>, x: f64, y: f64) -> Popover {
    let pop = Popover::new();
    malus_de_ui::popover::set_content(&pop, content);
    pop.set_parent(&host.view());
    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    pop
}

pub fn show(host: &Rc<dyn Host>, id: u32, x: f64, y: f64) {
    let Some(item) = read(|cfg| cfg.get(id).cloned()) else { return };
    let rows = GtkBox::new(Orientation::Vertical, 0);
    let pop: Rc<RefCell<Option<Popover>>> = Rc::default();
    let add = |row: &Button, run: Box<dyn Fn(&Rc<dyn Host>)>| {
        let (weak, pop) = (Rc::downgrade(host), pop.clone());
        row.connect_clicked(move |_| {
            let menu = pop.borrow().clone();
            if let Some(menu) = menu {
                menu.popdown();
            }
            if let Some(host) = weak.upgrade() {
                run(&host);
            }
        });
        rows.append(row);
    };
    let line = || {
        rows.append(&malus_de_ui::bubble::separator());
    };
    if item.kind.cities() > 0 {
        let edit = tf("widgets.edit_one", &[("name", item.kind.display_name())]);
        add(&menu_row(&edit), Box::new(move |host| edit_widget(host, id)));
        line();
    }
    if item.kind.sizes().len() > 1 {
        rows.append(&malus_de_ui::bubble::heading(t("widgets.size_title")));
        for size in item.kind.sizes().iter().copied() {
            let row = check_row(size.display_name(), size == item.size);
            add(&row, Box::new(move |_| {
                edit(|cfg| {
                    if let Some(i) = cfg.get_mut(id) {
                        i.size = size;
                    }
                });
            }));
        }
        line();
    }
    if item.kind.has_folder() {
        add(&menu_row(t("widgets.choose_folder")), Box::new(move |_| choose_folder(id)));
        if item.folder.is_some() {
            add(&menu_row(t("widgets.default_folder")), Box::new(move |_| set_folder(id, None)));
        }
    }
    add(&menu_row(t("widgets.remove")), Box::new(move |host| host.clone().remove_widget(id)));
    if !host.is_editing() {
        line();
        add(&menu_row(t("widgets.edit_all")), Box::new(|host| host.edit_all()));
    }
    let menu = pop_at(host, &rows, x, y);
    // Las filas lo guardan para cerrarlo: al cerrarse, que lo suelten.
    let held = pop.clone();
    menu.connect_closed(move |_| {
        held.take();
    });
    menu.popup();
    *pop.borrow_mut() = Some(menu);
}

fn set_folder(id: u32, folder: Option<std::path::PathBuf>) {
    edit(|cfg| {
        if let Some(i) = cfg.get_mut(id) {
            i.folder = folder;
        }
    });
}

fn choose_folder(id: u32) {
    let request = ChooserRequest::open_folder(t("widgets.choose_folder"));
    // La lista se cierra al salir el panel, que es una ventana: el cambio se guarda igual.
    malus_de_ui::file_chooser::choose(None, request, move |picked| {
        if let Some(path) = picked.into_iter().next() {
            set_folder(id, Some(path));
        }
    });
}

/// Abre la ficha en la que se elige su ciudad.
pub fn edit_widget(host: &Rc<dyn Host>, id: u32) {
    let app = host.view().root().and_downcast::<gtk4::Window>().and_then(|w| w.application());
    if let Some((app, (monitor, spot))) = app.zip(host.spot(id)) {
        widget_editor::open(&app, id, &monitor, spot);
    }
}
