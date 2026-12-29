//! Los avisos en la pantalla bloqueada. Los tiene el servicio de notificaciones, que decide cuáles se enseñan y
//! cuánto se lee de ellos; aquí solo se dibujan, se apartan o se deja dicho cuál abrir al entrar.

use crate::card_layout::CardLayout;
use crate::{blur_bg, glass_card};
use gio::prelude::*;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, GestureClick, Image, Label, Orientation, Overlay, Revealer, RevealerTransitionType};
use malus_de_common::apps::resolve_icon_file_path;
use malus_de_common::i18n::{t, tf};
use std::cell::RefCell;
use std::rc::Rc;

const RADIUS: f64 = 18.0;

/// Caja que mide siempre lo mismo de ancho, pida lo que pida el texto.
fn fixed_width(content: &GtkBox) -> GtkBox {
    let shell = GtkBox::new(Orientation::Horizontal, 0);
    shell.set_layout_manager(Some(CardLayout::default()));
    shell.append(content);
    shell
}
/// Cuántos caben sin tapar el reloj; del resto se dice el número.
const SHOWN: usize = 3;
const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "dev.malus.Notifications.LockScreen";

#[derive(Debug, Clone, PartialEq)]
struct Notice {
    id: u32,
    icon: String,
    title: String,
    text: String,
    more: u32,
}

struct Panel {
    column: GtkBox,
    left: Label,
    root: glib::WeakRef<Overlay>,
    assets: Option<blur_bg::LockWallpaperAssets>,
    cards: RefCell<Vec<(Notice, Revealer)>>,
    /// Pide la contraseña.
    reveal_login: Box<dyn Fn()>,
}

/// La columna con los avisos, vacía hasta que llegue alguno.
pub fn build(root: &Overlay, assets: Option<blur_bg::LockWallpaperAssets>, reveal_login: impl Fn() + 'static) -> GtkBox {
    let column = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .halign(Align::Center)
        .valign(Align::End)
        .css_classes(["lock-activities"])
        .visible(false)
        .build();
    let left = Label::builder().css_classes(["lock-notices-left"]).visible(false).build();
    column.append(&left);
    let panel = Rc::new(Panel {
        column: column.clone(),
        left,
        root: root.downgrade(),
        assets,
        cards: RefCell::default(),
        reveal_login: Box::new(reveal_login),
    });
    let weak = column.downgrade();
    glib::spawn_future_local(async move {
        match gio::bus_get_future(gio::BusType::Session).await {
            Ok(bus) if weak.upgrade().is_some() => listen(&bus, &panel),
            Ok(_) => {}
            Err(err) => tracing::warn!("Sin avisos en la pantalla bloqueada: {err}"),
        }
    });
    column
}

fn listen(bus: &gio::DBusConnection, panel: &Rc<Panel>) {
    let here = Rc::downgrade(panel);
    let id = bus.signal_subscribe(
        Some(SERVICE),
        Some(INTERFACE),
        Some("Changed"),
        Some(PATH),
        None,
        gio::DBusSignalFlags::NONE,
        move |bus, _, _, _, _, _| {
            if let Some(panel) = here.upgrade() {
                panel.refresh(bus);
            }
        },
    );
    let (known, on, id) = (panel.clone(), bus.clone(), RefCell::new(Some(id)));
    panel.column.connect_destroy(move |_| {
        // `known` mantiene vivo el panel mientras exista su columna.
        known.cards.borrow_mut().clear();
        if let Some(id) = id.take() {
            on.signal_unsubscribe(id);
        }
    });
    panel.refresh(bus);
}

/// Lo que responde el servicio.
fn parse(reply: &glib::Variant) -> Vec<Notice> {
    let list = reply.try_child_value(0).and_then(|v| v.get::<Vec<(u32, String, String, String, u32)>>());
    list.unwrap_or_default().into_iter().map(|(id, icon, title, text, more)| Notice { id, icon, title, text, more }).collect()
}

fn ask(bus: &gio::DBusConnection, method: &'static str, id: u32) {
    let call = bus.call_future(Some(SERVICE), PATH, INTERFACE, method, Some(&(id,).to_variant()), None, gio::DBusCallFlags::NO_AUTO_START, 2000);
    glib::spawn_future_local(async move {
        if let Err(err) = call.await {
            tracing::warn!("El aviso no se pudo atender: {err}");
        }
    });
}

impl Panel {
    fn refresh(self: &Rc<Self>, bus: &gio::DBusConnection) {
        let (panel, on) = (self.clone(), bus.clone());
        let call = bus.call_future(Some(SERVICE), PATH, INTERFACE, "List", None, None, gio::DBusCallFlags::NO_AUTO_START, 2000);
        glib::spawn_future_local(async move {
            match call.await {
                Ok(reply) => panel.show(&on, parse(&reply)),
                Err(err) => tracing::warn!("Sin avisos en la pantalla bloqueada: {err}"),
            }
        });
    }

    fn show(self: &Rc<Self>, bus: &gio::DBusConnection, all: Vec<Notice>) {
        let left = all.len().saturating_sub(SHOWN);
        let list = &all[..all.len().min(SHOWN)];
        let mut old = self.cards.take();
        let mut above: Option<Revealer> = None;
        let mut cards = Vec::new();
        for notice in list {
            // Un aviso más de una conversación cambia el número del grupo: su tarjeta es la que lo tenía.
            let known = old.iter().position(|(o, _)| o.id == notice.id).map(|at| old.remove(at));
            let (is_new, slot) = match known {
                Some((_, slot)) => (false, slot),
                None => (true, Revealer::builder().transition_type(RevealerTransitionType::SlideDown).transition_duration(260).build()),
            };
            if is_new {
                self.column.append(&slot);
                let column = self.column.downgrade();
                // Al parar, cada cristal vuelve a tomar el trozo de fondo que tiene detrás.
                slot.connect_child_revealed_notify(move |_| {
                    if let Some(column) = column.upgrade() {
                        redraw(column.upcast_ref());
                    }
                });
            }
            // La separación va en una caja: el Revealer no cuenta bien el margen de lo que lleva dentro.
            let spaced = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["lock-notice-slot"]).build();
            spaced.append(&self.card(bus, notice));
            slot.set_child(Some(&spaced));
            self.column.reorder_child_after(&slot, above.as_ref());
            above = Some(slot.clone());
            cards.push((notice.clone(), slot));
        }
        for (_, slot) in old {
            self.column.remove(&slot);
        }
        self.left.set_visible(left > 0);
        self.left.set_label(&match left {
            1 => t("session_lock.notices_left_one").to_string(),
            _ => tf("session_lock.notices_left", &[("count", &left.to_string())]),
        });
        self.column.reorder_child_after(&self.left, above.as_ref());
        self.column.set_visible(!cards.is_empty());
        for (_, slot) in &cards {
            slot.set_reveal_child(true);
        }
        self.cards.replace(cards);
        redraw(self.column.upcast_ref());
    }

    fn card(self: &Rc<Self>, bus: &gio::DBusConnection, notice: &Notice) -> Overlay {
        let icon = match resolve_icon_file_path(&notice.icon) {
            Some(path) => Image::from_file(path),
            None if notice.icon.is_empty() || notice.icon.contains('/') => Image::from_icon_name("preferences-system-notifications-symbolic"),
            None => Image::from_icon_name(&notice.icon),
        };
        icon.set_pixel_size(34);
        icon.set_valign(Align::Center);
        let line = |text: &str, class: &str, lines: i32| {
            Label::builder()
                .label(text)
                .css_classes([class])
                .xalign(0.0)
                .wrap(lines > 1)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .lines(lines)
                .hexpand(true)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build()
        };
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
        texts.append(&line(&notice.title, "lock-activity-title", 1));
        if !notice.text.is_empty() {
            texts.append(&line(&notice.text, "lock-activity-note", 2));
        }
        let row = GtkBox::builder().spacing(11).css_classes(["lock-activity", "lock-notice"]).build();
        row.append(&icon);
        row.append(&texts);
        if notice.more > 0 {
            row.append(&Label::builder().label(format!("+{}", notice.more)).css_classes(["lock-notice-more", "numeric"]).valign(Align::Center).build());
        }
        let close = Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(t("session_lock.notice_close"))
            .has_frame(false)
            .can_focus(false)
            .valign(Align::Center)
            .css_classes(["lock-activity-button", "lock-notice-close"])
            .build();
        let (id, on) = (notice.id, bus.clone());
        close.connect_clicked(move |_| ask(&on, "Dismiss", id));
        row.append(&close);

        let click = GestureClick::new();
        let (weak, on) = (Rc::downgrade(self), bus.clone());
        click.connect_released(move |_, _, _, _| {
            ask(&on, "Open", id);
            if let Some(panel) = weak.upgrade() {
                (panel.reveal_login)();
            }
        });
        row.add_controller(click);
        row.set_cursor_from_name(Some("pointer"));

        glass_card(&fixed_width(&row), RADIUS, self.root.clone(), self.assets.clone())
    }
}

fn redraw(widget: &gtk4::Widget) {
    widget.queue_draw();
    let mut child = widget.first_child();
    while let Some(next) = child {
        redraw(&next);
        child = next.next_sibling();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_of_the_service() {
        let reply = (vec![(7u32, "telegram", "Ana", "¿Vienes?", 2u32)],).to_variant();
        let list = parse(&reply);
        assert_eq!(list, [Notice { id: 7, icon: "telegram".into(), title: "Ana".into(), text: "¿Vienes?".into(), more: 2 }]);
        // Otra cosa no es una lista.
        assert!(parse(&("x",).to_variant()).is_empty());
    }
}
