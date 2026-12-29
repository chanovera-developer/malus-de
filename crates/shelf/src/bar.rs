//! Las acciones rápidas, en una fila de botones, y el menú de un elemento.

use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, Box as GtkBox, Button, Orientation, Popover};
use malus_de_common::i18n::t;
use malus_de_common::shelf::{ShelfConfig, ShelfItem};
use malus_de_ui::bubble::separator;
use malus_de_ui::button::{check_row, icon, menu_row};

use crate::actions::{self, Format};
use crate::hub::hub;

/// Los elementos sobre los que se actúa.
pub type Target = Rc<dyn Fn() -> Vec<ShelfItem>>;

/// Comprimir, convertir, compartir y vaciar. `target` dice con cuáles.
pub fn action_bar(target: Target) -> GtkBox {
    let bar = GtkBox::builder().spacing(6).halign(gtk4::Align::Center).build();
    let zip = icon("package-x-generic-symbolic", t("shelf.compress"));
    let convert = icon("image-x-generic-symbolic", t("shelf.convert"));
    let share = icon("share-symbolic", t("shelf.share"));
    let empty = icon("user-trash-symbolic", t("shelf.empty"));
    for b in [&zip, &convert, &share, &empty] {
        bar.append(b);
    }
    let what = target.clone();
    zip.connect_clicked(move |_| actions::compress(what()));
    let what = target.clone();
    convert.connect_clicked(move |b| {
        let menu = Menu::new();
        convert_rows(&menu, &what());
        menu.over(b);
    });
    let what = target.clone();
    share.connect_clicked(move |b| {
        let menu = Menu::new();
        share_rows(&menu, &what());
        menu.over(b);
    });
    empty.connect_clicked(|b| {
        let menu = Menu::new();
        empty_rows(&menu);
        menu.over(b);
    });
    let update = {
        let (zip, convert, share) = (zip.downgrade(), convert.downgrade(), share.downgrade());
        move || {
            let hub = hub();
            let (any, busy) = (!hub.is_empty(), hub.is_busy());
            let pictures = Format::ALL.iter().any(|f| f.has_work(&hub.items()));
            for (button, on) in [(&zip, any && !busy), (&convert, pictures && !busy), (&share, any)] {
                if let Some(b) = button.upgrade() {
                    b.set_sensitive(on);
                }
            }
        }
    };
    update();
    hub().connect_changed(&bar, update);
    bar
}

/// Un menú de cristal que se cierra al elegir.
struct Menu {
    pop: Popover,
    body: GtkBox,
}

impl Menu {
    fn new() -> Self {
        Self { pop: Popover::new(), body: GtkBox::new(Orientation::Vertical, 0) }
    }

    fn row(&self, row: &Button, run: impl Fn() + 'static) {
        let pop = self.pop.downgrade();
        row.connect_clicked(move |_| {
            if let Some(pop) = pop.upgrade() {
                pop.popdown();
            }
            run();
        });
        self.body.append(row);
    }

    fn line(&self) {
        self.body.append(&separator());
    }

    fn popup(self, parent: &impl IsA<gtk4::Widget>, at: Option<(f64, f64)>) {
        malus_de_ui::popover::set_content(&self.pop, &self.body);
        self.pop.set_parent(parent);
        if let Some((x, y)) = at {
            self.pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        }
        self.pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        self.pop.popup();
    }

    fn over(self, button: &Button) {
        self.popup(button, None);
    }
}

fn convert_rows(menu: &Menu, items: &[ShelfItem]) {
    for format in Format::ALL {
        let row = menu_row(format.label());
        row.set_sensitive(format.has_work(items));
        let items = items.to_vec();
        menu.row(&row, move || actions::convert(items.clone(), format));
    }
}

fn share_rows(menu: &Menu, items: &[ShelfItem]) {
    let add = |label: &str, run: fn(Vec<ShelfItem>)| {
        let items = items.to_vec();
        menu.row(&menu_row(label), move || run(items.clone()));
    };
    add(t("shelf.send"), actions::send);
    if actions::can_mail() {
        add(t("shelf.mail"), actions::mail);
    }
    menu.line();
    add(t("clipboard.copy_button"), actions::copy);
}

fn empty_rows(menu: &Menu) {
    let now = menu_row(t("shelf.empty_now"));
    now.set_sensitive(!hub().is_empty());
    menu.row(&now, actions::empty);
    menu.line();
    let daily = ShelfConfig::load().empty_daily;
    menu.row(&check_row(t("shelf.empty_daily"), daily), move || {
        save(move |cfg| cfg.empty_daily = !daily);
    });
}

pub(crate) fn save(change: impl FnOnce(&mut ShelfConfig)) {
    if let Err(err) = ShelfConfig::edit(change) {
        hub().set_notice(err.to_string());
    }
}

/// El menú del botón derecho sobre `items`.
pub fn item_menu(parent: &impl IsA<gtk4::Widget>, items: Vec<ShelfItem>, x: f64, y: f64) {
    if items.is_empty() {
        return;
    }
    let menu = Menu::new();
    if let [one] = &items[..] {
        let item = one.clone();
        menu.row(&menu_row(t("shelf.open")), move || actions::open(&item));
        if let Some(path) = one.path().map(ToOwned::to_owned) {
            menu.row(&menu_row(t("shelf.show_in_folder")), move || actions::show_in_folder(&path));
        }
        menu.line();
    }
    let all = items.clone();
    menu.row(&menu_row(t("shelf.compress")), move || actions::compress(all.clone()));
    if Format::ALL.iter().any(|f| f.has_work(&items)) {
        convert_rows(&menu, &items);
    }
    menu.line();
    share_rows(&menu, &items);
    menu.line();
    let ids: Vec<u64> = items.iter().map(|i| i.id).collect();
    menu.row(&menu_row(t("shelf.remove")), move || hub().remove(ids.clone()));
    menu.popup(parent, Some((x, y)));
}
