//! Contraseña de una red Wi-Fi: el aviso que abre la barra superior ([`ask`]) y su contenido
//! ([`content`]), que Ajustes pone en su propio modal. Sigue abierto hasta que la red funciona; si la
//! contraseña está mal, lo dice y deja probar otra.

use gtk4::prelude::*;
use gtk4::{gio, glib, Align, Application, ApplicationWindow, Box as GtkBox, Button, Image, Label, Orientation, PasswordEntry};
use malus_de_common::i18n::{t, tf};
use malus_de_common::wifi::{join, JoinError};
use malus_de_ui::surface::Pill;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const WIDTH: i32 = 320;
const PADDING: i32 = 16;
const TEXT_INDENT: i32 = 4;

thread_local! {
    static OPEN: RefCell<Option<glib::WeakRef<ApplicationWindow>>> = const { RefCell::new(None) };
}

/// El contenido del aviso y el botón que responde a Intro.
pub struct Content {
    pub root: GtkBox,
    pub entry: PasswordEntry,
    pub join: Button,
    cancelled: Arc<AtomicBool>,
}

impl Content {
    /// Deja de intentarlo: para cuando el aviso se cierra sin haber entrado.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Pregunta por la contraseña de `ssid` y se une. `close` cierra el aviso; `joined` se llama al entrar.
/// `why`: por qué se pregunta, si se acaba de fallar.
pub fn content(ssid: &str, why: Option<&JoinError>, close: impl Fn() + 'static, joined: impl Fn() + 'static) -> Content {
    crate::ensure_dialog_css_loaded();
    let label = |text: &str, class: &str| {
        Label::builder()
            .label(text)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            // El ancho lo pone la tarjeta; sin esto, el texto la ensancharía.
            .max_width_chars(1)
            .hexpand(true)
            .margin_start(TEXT_INDENT)
            .margin_end(TEXT_INDENT)
            .css_classes([class])
            .build()
    };
    let icon = Image::from_icon_name("network-wireless-signal-excellent-symbolic");
    icon.set_pixel_size(36);
    icon.set_halign(Align::Start);
    icon.set_margin_start(TEXT_INDENT);
    icon.set_margin_bottom(12);
    icon.add_css_class("malus-wifi-icon");

    let entry = PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text(t("dialogs.wifi_password_placeholder"))
        .hexpand(true)
        .build();
    let field = malus_de_ui::field::wrap(&entry, Some(malus_de_ui::tokens::radius::FIELD));
    field.set_margin_top(12);
    let error = label("", "malus-wifi-error");
    error.set_margin_top(6);
    let show_error = {
        let error = error.clone();
        move |text: Option<String>| {
            error.set_visible(text.is_some());
            error.set_label(&text.unwrap_or_default());
        }
    };
    // Que haga falta la contraseña ya lo dice el título.
    show_error(why.filter(|w| **w != JoinError::NeedsPassword).map(JoinError::message));

    let buttons = GtkBox::builder().orientation(Orientation::Horizontal).spacing(8).homogeneous(true).margin_top(16).build();
    let (cancel_pill, cancel) = crate::dialog_button(t("common.cancel"), Pill::Soft);
    let (join_pill, join_btn) = crate::dialog_button(t("dialogs.wifi_join"), Pill::Accent);
    for (pill, button) in [(&cancel_pill, &cancel), (&join_pill, &join_btn)] {
        pill.set_halign(Align::Fill);
        button.set_halign(Align::Fill);
        buttons.append(pill);
    }

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .margin_top(PADDING + TEXT_INDENT)
        .margin_bottom(PADDING)
        .margin_start(PADDING)
        .margin_end(PADDING)
        .build();
    root.append(&icon);
    root.append(&label(&tf("dialogs.wifi_heading", &[("ssid", ssid)]), "malus-empty-trash-heading"));
    root.append(&field);
    root.append(&error);
    root.append(&buttons);

    let set_ready = {
        let (entry, join_btn, join_pill) = (entry.clone(), join_btn.clone(), join_pill.clone());
        move || {
            let ready = entry.is_sensitive() && is_valid(&entry.text());
            join_btn.set_sensitive(ready);
            join_pill.set_sensitive(ready);
        }
    };
    set_ready();
    entry.connect_changed({
        let (set_ready, show_error) = (set_ready.clone(), show_error.clone());
        move |_| {
            set_ready();
            show_error(None);
        }
    });

    entry.connect_activate({
        let join_btn = join_btn.clone();
        move |_| {
            if join_btn.is_sensitive() {
                join_btn.emit_clicked();
            }
        }
    });

    let cancelled = Arc::new(AtomicBool::new(false));
    let close = Rc::new(close);
    cancel.connect_clicked({
        let (close, cancelled) = (close.clone(), cancelled.clone());
        move |_| {
            cancelled.store(true, Ordering::Relaxed);
            close();
        }
    });
    let joined = Rc::new(joined);
    join_btn.connect_clicked({
        let (entry, cancelled, ssid) = (entry.clone(), cancelled.clone(), ssid.to_string());
        move |button| {
            let password = entry.text().to_string();
            entry.set_sensitive(false);
            set_ready();
            button.set_label(t("dialogs.wifi_joining"));
            show_error(None);
            let (ssid, stop) = (ssid.clone(), cancelled.clone());
            let work = gio::spawn_blocking(move || join(&ssid, Some(&password), false, &stop));
            let (entry, button, close, joined) = (entry.clone(), button.clone(), close.clone(), joined.clone());
            let (set_ready, show_error) = (set_ready.clone(), show_error.clone());
            glib::spawn_future_local(async move {
                let result = work.await.unwrap_or_else(|_| Err(JoinError::Failed(t("dialogs.wifi_failed").into())));
                match result {
                    Ok(()) => {
                        close();
                        joined();
                    }
                    Err(JoinError::Cancelled) => {}
                    Err(why) => {
                        button.set_label(t("dialogs.wifi_join"));
                        entry.set_sensitive(true);
                        entry.grab_focus();
                        entry.select_region(0, -1);
                        set_ready();
                        show_error(Some(why.message()));
                    }
                }
            });
        }
    });
    Content { root, entry, join: join_btn, cancelled }
}

/// Entre 8 y 63 caracteres, o la clave ya calculada (64 cifras hexadecimales).
fn is_valid(password: &str) -> bool {
    (8..=63).contains(&password.len()) || (password.len() == 64 && password.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Abre el aviso en su propia ventana, para la barra superior.
pub fn ask(ssid: &str, why: Option<&JoinError>, joined: impl Fn() + 'static) {
    if let Some(open) = OPEN.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade())) {
        open.close();
    }
    let Some(app) = gio::Application::default().and_downcast::<Application>() else {
        tracing::warn!("Wi-Fi: no hay ventana para pedir la contraseña");
        return;
    };
    let dialog = ApplicationWindow::builder()
        .application(&app)
        // Por este título lo reconoce el compositor como aviso.
        .title(t("dialogs.system_action_title"))
        .css_classes(["malus-confirmation-window"])
        .modal(true)
        .decorated(false)
        .resizable(false)
        .build();
    let weak = dialog.downgrade();
    let content = content(
        ssid,
        why,
        move || {
            if let Some(d) = weak.upgrade() {
                d.close();
            }
        },
        joined,
    );
    let card = GtkBox::builder().width_request(WIDTH).css_classes(["malus-empty-trash-card"]).build();
    card.append(&content.root);
    dialog.set_child(Some(&card));
    malus_de_ui::modal::keys(&dialog, Some(&content.join));
    gtk4::prelude::GtkWindowExt::set_focus(&dialog, Some(&content.entry));
    dialog.connect_close_request(move |_| {
        content.cancel();
        glib::Propagation::Proceed
    });
    OPEN.with(|c| *c.borrow_mut() = Some(dialog.downgrade()));
    dialog.present();
}

#[cfg(test)]
mod tests {
    use super::is_valid;

    #[test]
    fn only_passwords_a_network_can_have_are_accepted() {
        assert!(!is_valid("corta"));
        assert!(is_valid("12345678"));
        assert!(!is_valid(&"z".repeat(64)));
        assert!(is_valid(&"a1".repeat(32)));
    }
}
