//! La pantalla que tapa una app que no toca usar. Es una ventana normal: el compositor reconoce su `app_id`, la
//! pone justo encima de la que tapa, del mismo tamaño, y la lleva con ella.

use std::cell::Cell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, Align, Application, Box as GtkBox, Button, Entry, GestureClick, Image, Label, Orientation, PolicyType, ScrolledWindow, Stack, Window};
use malus_de_common::config::is_dark_mode_active;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{send_ipc_message, AppSwitcherItem, IpcMessage, SHIELD_APP_ID};
use malus_de_common::screen_time::{ScreenTimeConfig, Verdict};
use malus_de_common::usage::{App, Moment};
use malus_de_ui::surface::Pill;
use malus_de_ui::{button, window_id};

const ICON: i32 = 64;

pub struct Shield {
    window: Window,
    pub verdict: Verdict,
}

fn ensure_css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    let Some(display) = gdk::Display::default().filter(|_| !DONE.replace(true)) else { return };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(include_str!("shield.css"));
    gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_USER + 1);
}

/// Lo que se puede alargar: el texto y hasta cuándo.
fn options(now: Moment) -> [(&'static str, i64); 3] {
    [
        ("screen_time.quarter", now.unix + 15 * 60),
        ("screen_time.hour", now.unix + 3600),
        ("screen_time.today", now.unix + now.until_midnight()),
    ]
}

impl Shield {
    /// `one_minute`: aún se puede pedir el minuto de cortesía del día, que no necesita el código.
    pub fn open(
        app: &Application,
        covers: &AppSwitcherItem,
        owner: &App,
        verdict: Verdict,
        config: &ScreenTimeConfig,
        one_minute: bool,
        grant: impl Fn(i64) + 'static,
    ) -> Self {
        ensure_css();
        let window = Window::builder()
            .application(app)
            .title(t("screen_time.title"))
            .decorated(false)
            .css_classes(["screen-time-shield"])
            .default_width(320)
            .default_height(240)
            .build();
        window_id::set_app_id(&window, format!("{SHIELD_APP_ID}{}", covers.window_id));
        window.connect_close_request(|_| glib::Propagation::Stop);

        let (title, body) = match &verdict {
            Verdict::Downtime => ("screen_time.downtime_title", tf("screen_time.downtime_body", &[("app", &owner.name)])),
            Verdict::Limit(id) => {
                let category = config.all_categories().into_iter().find(|c| &c.id == id);
                let body = match category.filter(|c| c.id != malus_de_common::screen_time::ALL) {
                    Some(category) => tf("screen_time.limit_body", &[("what", &category.title())]),
                    None => t("screen_time.limit_body_all").to_string(),
                };
                ("screen_time.limit_title", body)
            }
            _ => ("screen_time.blocked_title", tf("screen_time.blocked_body", &[("app", &owner.name)])),
        };
        let column = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .halign(Align::Center)
            .valign(Align::Center)
            .margin_top(16)
            .margin_bottom(16)
            .margin_start(16)
            .margin_end(16)
            .build();
        let icon = if owner.icon.starts_with('/') { Image::from_file(&owner.icon) } else { Image::from_icon_name(&owner.icon) };
        icon.set_pixel_size(ICON);
        icon.set_margin_bottom(12);
        column.append(&icon);
        let label = |text: &str, class: &str| {
            Label::builder().label(text).wrap(true).justify(gtk4::Justification::Center).max_width_chars(44).css_classes([class]).build()
        };
        column.append(&label(t(title), "screen-time-title"));
        column.append(&label(&body, "screen-time-body"));

        let grant: Rc<dyn Fn(i64)> = Rc::new(grant);
        let pages = Stack::builder().vhomogeneous(true).hhomogeneous(false).halign(Align::Center).margin_top(18).build();
        let row = || GtkBox::builder().spacing(8).halign(Align::Center).build();
        let add = |row: &GtkBox, text: &str, look: Pill| -> Button {
            let (wrap, button) = button::pill(text, look);
            row.append(&wrap);
            button
        };

        // Lo primero que se ofrece.
        let first = row();
        let quit = add(&first, t("screen_time.quit"), Pill::Accent);
        let app_id = covers.app_id.clone();
        quit.connect_clicked(move |_| drop(send_ipc_message(&IpcMessage::QuitApp { app_id: app_id.clone() })));
        let locked = config.has_passcode();
        if locked && one_minute {
            let grant = grant.clone();
            add(&first, t("screen_time.minute"), Pill::Soft).connect_clicked(move |_| grant(Moment::now().unix + 60));
        }
        let more = add(&first, t(if locked { "screen_time.enter_code" } else { "screen_time.ignore" }), Pill::Soft);
        pages.add_named(&first, Some("first"));

        // Cuánto más.
        let longer = row();
        for (i, (text, _)) in options(Moment::now()).into_iter().enumerate() {
            let grant = grant.clone();
            // La hora se mira al pulsar: esta pantalla puede llevar un rato puesta.
            add(&longer, t(text), Pill::Soft).connect_clicked(move |_| grant(options(Moment::now())[i].1));
        }
        pages.add_named(&longer, Some("longer"));

        // El código.
        let code = row();
        let entry = Entry::builder().max_length(4).width_chars(6).max_width_chars(6).visibility(false).xalign(0.5).input_purpose(gtk4::InputPurpose::Pin).css_classes(["screen-time-code"]).build();
        entry.set_placeholder_text(Some(t("screen_time.code")));
        code.append(&entry);
        pages.add_named(&code, Some("code"));
        let note = label("", "screen-time-error");
        note.set_margin_top(8);
        note.set_opacity(0.0);
        column.append(&pages);
        column.append(&note);
        let (config, stack, wrong) = (config.clone(), pages.clone(), note.clone());
        entry.connect_changed(move |entry| {
            let text = entry.text();
            if !text.is_empty() {
                wrong.set_opacity(0.0);
            }
            if text.len() < 4 {
                return;
            }
            if config.verify_passcode(&text) {
                stack.set_visible_child_name("longer");
            } else {
                wrong.set_label(t("screen_time.wrong_code"));
                wrong.set_opacity(1.0);
                let entry = entry.clone();
                glib::idle_add_local_once(move || entry.set_text(""));
            }
        });
        let (stack, field) = (pages.clone(), entry);
        more.connect_clicked(move |_| {
            stack.set_visible_child_name(if locked { "code" } else { "longer" });
            if locked {
                field.grab_focus();
            }
        });

        // Una ventana pequeña no obliga a esta a ser mayor: se recorta.
        let scroll = ScrolledWindow::builder().hscrollbar_policy(PolicyType::External).vscrollbar_policy(PolicyType::External).child(&column).build();
        // Se arrastra por su fondo, y con ella va la que tapa.
        let drag = GestureClick::new();
        let weak = window.downgrade();
        drag.connect_pressed(move |gesture, _, x, y| {
            // Lo que se pulsa por sí mismo se queda el clic: mover la ventana se lo quitaría.
            let mut under = gesture.widget().and_then(|w| w.pick(x, y, gtk4::PickFlags::DEFAULT));
            while let Some(widget) = under {
                if widget.is::<Button>() || widget.is::<Entry>() {
                    return;
                }
                under = widget.parent();
            }
            let toplevel = weak.upgrade().and_then(|w| w.surface()).and_downcast::<gdk::Toplevel>();
            if let (Some(toplevel), Some(device)) = (toplevel, gesture.device()) {
                toplevel.begin_move(&device, gesture.current_button() as i32, x, y, gesture.current_event_time());
            }
        });
        scroll.add_controller(drag);
        window.set_child(Some(&scroll));
        let shield = Self { window, verdict };
        shield.sync_theme();
        shield.window.present();
        shield
    }

    pub fn sync_theme(&self) {
        if is_dark_mode_active() {
            self.window.add_css_class("dark");
        } else {
            self.window.remove_css_class("dark");
        }
    }

    pub fn close(self) {
        self.window.destroy();
    }
}
