//! Registrar una huella: la petición de contraseña y la hoja con el dedo que se va llenando.

use crate::fingerprint_art::FingerprintArt;
use crate::mac_dialogs::show_mac_alert;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Label, Orientation, Overlay, Window};
use malus_de_biometrics::{Hint, Progress, Reader, Trouble};
use malus_de_common::config::BiometricsConfig;
use malus_de_common::i18n::t;
use malus_de_ui::{button, surface};
use std::cell::RefCell;
use std::rc::Rc;

const WIDTH: i32 = 780;
/// Lo que mide la hoja sin el pie.
const HEIGHT: i32 = 304;
const TEXT_WIDTH: i32 = 456;

struct Sheet {
    dialog: Window,
    art: FingerprintArt,
    title: Label,
    body: Label,
    cancel: Overlay,
    again: (Overlay, Button),
    ok: Overlay,
}

/// Registra `finger` y lo llama `name`. `done` se llama al terminar, también si no se registra.
pub(crate) fn start(window: &ApplicationWindow, finger: String, name: String, done: Rc<dyn Fn()>) {
    let window = window.clone();
    let task: Rc<RefCell<Option<glib::JoinHandle<()>>>> = Rc::default();
    let own = task.clone();
    *task.borrow_mut() = Some(glib::spawn_future_local(async move {
        if let Err(trouble) = enroll(&window, &finger, &name, &own, &done).await {
            show_trouble(&window, t("settings_biometrics.add_error"), &trouble);
            done();
        }
    }));
}

/// Cuenta por qué no se puede usar el lector. Cerrar la petición de contraseña no es un fallo.
pub(crate) fn show_trouble(window: &ApplicationWindow, title: &str, trouble: &Trouble) {
    let text = match trouble {
        Trouble::Denied => return,
        Trouble::Busy => t("settings_biometrics.busy"),
        Trouble::NoReader => t("settings_biometrics.no_reader"),
        Trouble::NoService => t("settings_biometrics.no_service"),
        Trouble::NoPrints => "",
        Trouble::Other(text) => text,
    };
    show_mac_alert(window, title, text);
}

async fn enroll(
    window: &ApplicationWindow,
    finger: &str,
    name: &str,
    task: &Rc<RefCell<Option<glib::JoinHandle<()>>>>,
    done: &Rc<dyn Fn()>,
) -> Result<(), Trouble> {
    let reader = Reader::claim().await?;
    // Aquí sale la petición de contraseña: la hoja no se enseña hasta que se acepta.
    let mut attempt = reader.enroll(finger).await?;
    let sheet = Sheet::new(window);
    let (task, done) = (task.clone(), done.clone());
    // Al cerrar la hoja se suelta el lector, y con él lo que estuviera capturando. Se mira su contenido
    // porque la ventana de un modal anclado nunca llega a mostrarse.
    sheet.title.connect_unrealize(move |_| {
        if let Some(task) = task.borrow_mut().take() {
            task.abort();
        }
        done();
    });
    let (send, again) = async_channel::bounded(1);
    sheet.again.1.connect_clicked(move |_| {
        let _ = send.try_send(());
    });
    crate::present_attached_modal(&sheet.dialog, window);
    loop {
        sheet.begin(reader.swipe);
        let mut captured = 0;
        let end = loop {
            match attempt.next().await {
                Progress::Captured => {
                    captured += 1;
                    // La última la da por buena el lector.
                    sheet.capture(f64::from(captured) / f64::from(reader.stages.max(captured + 1)), reader.swipe);
                }
                Progress::Retry(hint) => sheet.advise(hint),
                end => break end,
            }
        };
        if end == Progress::Completed {
            let mut config = BiometricsConfig::load();
            config.finger_names.insert(finger.to_string(), name.to_string());
            if let Err(err) = config.save() {
                tracing::warn!("no se pudo guardar el nombre de la huella: {err}");
            }
            sheet.finish();
            return Ok(());
        }
        sheet.fail(end);
        loop {
            if again.recv().await.is_err() {
                return Ok(());
            }
            match reader.enroll(finger).await {
                Ok(next) => {
                    attempt = next;
                    break;
                }
                Err(trouble) => show_trouble(window, t("settings_biometrics.add_error"), &trouble),
            }
        }
    }
}

impl Sheet {
    fn new(window: &ApplicationWindow) -> Self {
        let dialog = Window::builder()
            .transient_for(window)
            .destroy_with_parent(true)
            .modal(true)
            .resizable(false)
            .decorated(false)
            .title(t("settings_biometrics.add_label"))
            .default_width(WIDTH)
            .build();
        crate::attach_modal_scrim(&dialog, window);

        let art = FingerprintArt::new();
        art.area.set_margin_start(60);
        art.area.set_margin_top(59);
        art.area.set_valign(Align::Start);
        let text = |class: &str| {
            Label::builder().css_classes([class]).xalign(0.0).wrap(true).width_request(TEXT_WIDTH).max_width_chars(60).build()
        };
        let (title, body) = (text("bio-enroll-title"), text("bio-enroll-body"));
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(7).margin_start(62).margin_top(137).build();
        texts.append(&title);
        texts.append(&body);
        let row = GtkBox::builder().height_request(HEIGHT).build();
        row.append(&art.area);
        row.append(&texts);

        let (cancel, cancel_button) = button::pill(t("common.cancel"), surface::Pill::Soft);
        let (again, again_button) = button::pill(t("settings_biometrics.again_btn"), surface::Pill::Accent);
        let (ok, ok_button) = button::pill(t("settings_wifi.ok_short"), surface::Pill::Accent);
        for button in [&cancel_button, &ok_button] {
            let dialog = dialog.clone();
            button.connect_clicked(move |_| crate::close_attached_modal(&dialog));
        }
        let footer = GtkBox::builder().spacing(12).halign(Align::End).margin_end(20).margin_bottom(20).build();
        for (wrap, button) in [(&cancel, &cancel_button), (&again, &again_button), (&ok, &ok_button)] {
            button.set_width_request(78);
            footer.append(wrap);
        }
        let column = GtkBox::builder().orientation(Orientation::Vertical).build();
        column.append(&row);
        column.append(&footer);
        dialog.set_child(Some(&column));
        Self { dialog, art, title, body, cancel, again: (again, again_button), ok }
    }

    fn say(&self, title: &str, body: &str) {
        self.title.set_label(title);
        self.body.set_label(body);
    }

    fn buttons(&self, cancel: bool, again: bool, ok: bool) {
        self.cancel.set_visible(cancel);
        self.again.0.set_visible(again);
        self.ok.set_visible(ok);
    }

    fn begin(&self, swipe: bool) {
        self.art.fill_to(0.0);
        self.capture(0.0, swipe);
        self.buttons(true, false, false);
    }

    fn capture(&self, share: f64, swipe: bool) {
        self.art.fill_to(share);
        let title = if swipe { "settings_biometrics.swipe_title" } else { "settings_biometrics.place_title" };
        let body = match (self.art.is_edges(share), swipe) {
            (true, _) => "settings_biometrics.edges_body",
            (false, true) => "settings_biometrics.swipe_body",
            (false, false) => "settings_biometrics.place_body",
        };
        self.say(t(title), t(body));
    }

    fn advise(&self, hint: Hint) {
        self.body.set_label(t(match hint {
            Hint::Again => "settings_biometrics.hint_again",
            Hint::Longer => "settings_biometrics.hint_longer",
            Hint::Slower => "settings_biometrics.hint_slower",
            Hint::Center => "settings_biometrics.hint_center",
            Hint::Lift => "settings_biometrics.hint_lift",
        }));
    }

    fn finish(&self) {
        self.art.fill_to(1.0);
        self.say(t("settings_biometrics.ready_title"), t("settings_biometrics.ready_body"));
        self.buttons(false, false, true);
    }

    fn fail(&self, end: Progress) {
        let (title, body) = match end {
            Progress::Duplicate => ("settings_biometrics.duplicate_title", "settings_biometrics.duplicate_body"),
            Progress::Full => ("settings_biometrics.full_title", "settings_biometrics.full_body"),
            Progress::Unplugged => ("settings_biometrics.unplugged_title", "settings_biometrics.unplugged_body"),
            _ => ("settings_biometrics.failed_title", "settings_biometrics.failed_body"),
        };
        self.art.fill_to(0.0);
        self.say(t(title), t(body));
        // Sin sitio o sin lector, repetir no sirve de nada.
        self.buttons(true, !matches!(end, Progress::Full | Progress::Unplugged), false);
    }
}
