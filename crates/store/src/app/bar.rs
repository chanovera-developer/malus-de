//! Lo que la barra de herramientas enseña en la ficha de una app: su nombre y su botón cuando la
//! cabecera ya no se ve, y el menú de compartir.

use super::{cards, get_button, search, Ui, UiRc};
use gtk4::prelude::*;
use gtk4::{gio, Align, Box as GtkBox, Button, Orientation, Revealer};
use malus_de_common::i18n::t;
use malus_de_ui::bubble::{self, Bubble};
use malus_de_ui::sidebar_window::SidebarWindow;
use malus_de_ui::surface::Pill;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use store_core::appstream::UrlKind;
use store_core::catalog::{App, Package};

pub struct Bar {
    name: Revealer,
    action: Revealer,
    share: GtkBox,
    share_button: Button,
    app: RefCell<Option<Arc<App>>>,
}

fn revealer() -> Revealer {
    Revealer::builder().transition_type(gtk4::RevealerTransitionType::Crossfade).transition_duration(180).valign(Align::Center).build()
}

impl Bar {
    pub fn new(win: &SidebarWindow) -> Self {
        let (share, share_button) = SidebarWindow::toolbar_button("store-share-symbolic", t("store.share"));
        share.set_visible(false);
        let (name, action) = (revealer(), revealer());
        win.toolbar_center().append(&name);
        win.toolbar_end().append(&action);
        win.toolbar_end().append(&share);
        Self { name, action, share, share_button, app: RefCell::default() }
    }

    pub fn wire(&self, ui: &UiRc) {
        let weak = Rc::downgrade(ui);
        self.share_button.connect_clicked(move |b| {
            if let Some(ui) = weak.upgrade() {
                let app = ui.bar.app.borrow().clone();
                if let Some((app, link)) = app.and_then(|a| Some((a.clone(), link(&a)?))) {
                    share(&ui, &app, link, b);
                }
            }
        });
    }

    /// Pone lo de `app`, o nada. `scrolled`: la cabecera de la ficha ya no se ve.
    pub fn show(&self, ui: &UiRc, app: Option<Arc<App>>, scrolled: bool) {
        let same = match (&*self.app.borrow(), &app) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.name.set_child(app.as_ref().map(|app| {
                let row = GtkBox::builder().spacing(8).build();
                row.append(&ui.images.icon(&app.icon, 18));
                let name = cards::line(&app.info.name, "store-bar-name");
                name.set_max_width_chars(32);
                row.append(&name);
                row
            }).as_ref());
            self.action.set_child(app.as_ref().map(|app| {
                let b = get_button::new(ui, app, Pill::Accent);
                b.add_css_class("store-bar-action");
                b
            }).as_ref());
            self.share.set_visible(app.as_ref().is_some_and(|a| link(a).is_some()));
            *self.app.borrow_mut() = app;
        }
        let on = scrolled && self.app.borrow().is_some();
        self.name.set_reveal_child(on);
        self.action.set_reveal_child(on);
        // Escondido no debe tapar el sitio desde el que se arrastra la ventana.
        self.action.set_can_target(on);
    }
}

/// La página de la app en la red: la de Flathub si está allí, o la del proyecto.
pub fn link(app: &App) -> Option<String> {
    let flathub = app.offers.iter().find_map(|o| match &o.package {
        Package::Flatpak { remote, reference, .. } if remote == "flathub" => {
            let mut parts = reference.split('/');
            let first = parts.next()?;
            Some(if matches!(first, "app" | "runtime") { parts.next()? } else { first })
        }
        _ => None,
    });
    match flathub {
        Some(id) => Some(format!("https://flathub.org/apps/{id}")),
        None => app.url(UrlKind::Homepage).filter(|u| store_core::http::is_url(u)).map(String::from),
    }
}

fn share(ui: &UiRc, app: &App, link: String, anchor: &Button) {
    let menu = Bubble::with_arrow();
    menu.set_width(210);
    let head = GtkBox::builder().spacing(9).margin_start(4).margin_end(10).margin_top(4).margin_bottom(2).build();
    head.append(&ui.images.icon(&app.icon, 32));
    let texts = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Center).build();
    texts.append(&cards::line(&app.info.name, "store-share-name"));
    let host = link.split('/').nth(2).unwrap_or("").trim_start_matches("www.").to_string();
    texts.append(&cards::line(&host, "store-fact-note"));
    head.append(&texts);
    menu.body.append(&head);
    menu.body.append(&bubble::separator());
    let mail = format!("mailto:?subject={}&body={}", escape(&app.info.name), escape(&link));
    let rows: [(&str, &str, Box<dyn Fn(&Ui)>); 3] = [
        ("mail-unread-symbolic", "share_mail", Box::new(move |ui| ui.open_link(&mail))),
        ("web-browser-symbolic", "share_open", { let link = link.clone(); Box::new(move |ui| ui.open_link(&link)) }),
        ("edit-copy-symbolic", "share_copy", Box::new(move |ui| {
            ui.win.window().clipboard().set_text(&link);
            ui.toast.show(t("store.share_copied"));
        })),
    ];
    for (icon, key, act) in rows {
        let row = search::icon_row(icon, t(&format!("store.{key}")));
        let (weak, pop) = (Rc::downgrade(ui), menu.popover.downgrade());
        row.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            if let Some(ui) = weak.upgrade() {
                act(&ui);
            }
        });
        menu.body.append(&row);
    }
    search::show_menu(&menu.popover, anchor);
}

fn escape(text: &str) -> String {
    gtk4::glib::Uri::escape_string(text, None, false).to_string()
}

impl Ui {
    /// Abre una dirección en la app que le toque.
    pub fn open_link(&self, url: &str) {
        gtk4::UriLauncher::new(url).launch(Some(self.win.window()), gio::Cancellable::NONE, |_| {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use store_core::catalog::Offer;

    #[test]
    fn link_prefers_flathub() {
        let offer = |package| Offer { package, origin: "x".into(), version: String::new() };
        let mut app = App::default();
        app.offers = vec![offer(Package::System { name: "a".into() })];
        assert_eq!(link(&app), None);
        app.info.urls = vec![(UrlKind::Homepage, "https://a.org/".into())];
        assert_eq!(link(&app).as_deref(), Some("https://a.org/"));
        for reference in ["org.a.A/x86_64/stable", "app/org.a.A/x86_64/stable"] {
            app.offers = vec![offer(Package::Flatpak { remote: "flathub".into(), system: true, reference: reference.into() })];
            assert_eq!(link(&app).as_deref(), Some("https://flathub.org/apps/org.a.A"));
        }
    }
}
