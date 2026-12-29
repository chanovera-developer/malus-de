//! La hoja que confirma una instalación, como la del App Store: qué se instala, de dónde y para
//! quién. Al aceptar espera a que la operación arranque (con un paquete del sistema, a que se dé
//! la contraseña), lo dice y se cierra; el avance sigue en el botón de la app.

use super::account::{alert, user, window};
use super::cards::{label, line, lines};
use super::detail::Facts;
use super::{size, Ui, UiRc};
use gtk4::prelude::*;
use gtk4::{gio, glib, Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Stack, Window};
use malus_de_common::i18n::{t, tf};
use malus_de_common::screen_time::Restrictions;
use malus_de_ui::progress_ring::ProgressRing;
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::tokens::radius;
use malus_de_ui::{button, glass, modal, paint, shape, Rgba};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use store_core::catalog::{App, Offer, Package};
use store_core::flatpak;
use store_core::jobs::{Action, Job, Status};
use store_core::process::Step;

const WIDTH: i32 = 366;
const MARGIN: i32 = 18;
/// Lo que se queda «Listo» antes de cerrarse.
const READY: Duration = Duration::from_millis(900);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    /// Falta aceptar.
    Confirm,
    /// Aceptada; la operación aún no arranca.
    Working,
    /// Arrancó, o falló: cerrar ya no la detiene.
    Over,
}

pub struct Sheet {
    pub key: String,
    window: Window,
    stack: Stack,
    cancel: Button,
    phase: Cell<Phase>,
}

/// Por qué Tiempo en pantalla no deja instalar una app para mayores de `age`.
pub fn refused(restrictions: &Restrictions, age: Option<u8>) -> Option<String> {
    if restrictions.no_install {
        return Some(t("screen_time.restricted_install").into());
    }
    let age = age.filter(|age| restrictions.max_age > 0 && *age > restrictions.max_age)?;
    Some(tf("screen_time.restricted_age", &[("age", &age.to_string())]))
}

/// Pregunta antes de instalar `app` con `offer`.
pub fn confirm(ui: &UiRc, app: &Arc<App>, offer: &Offer) {
    if ui.sheet.borrow().is_some() {
        return;
    }
    if let Some(why) = refused(&malus_de_common::screen_time::restrictions(), app.info.age) {
        return alert(ui, &app.info.name, &why);
    }
    let w = window(ui, WIDTH, -1);
    w.add_css_class("store-install");
    let root = GtkBox::new(Orientation::Vertical, 0);

    let head = GtkBox::builder().margin_top(16).margin_bottom(16).margin_start(MARGIN).margin_end(MARGIN).build();
    let title = line(t("store.app_name"), "store-dialog-title");
    title.set_hexpand(true);
    head.append(&title);
    let (cancel_pill, cancel) = button::pill(t("common.cancel"), Pill::Soft);
    head.append(&cancel_pill);
    root.append(&head);
    root.append(&card(ui, app, offer));

    let (stack, accept) = action(&offer.package);
    root.append(&stack);
    w.set_child(Some(&root));

    let key = app.id().to_string();
    let sheet = Rc::new(Sheet { key: key.clone(), window: w.clone(), stack, cancel: cancel.clone(), phase: Cell::new(Phase::Confirm) });
    *ui.sheet.borrow_mut() = Some(sheet.clone());
    {
        let weak = w.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.close();
            }
        });
    }
    {
        // Cerrarla de cualquier forma es cancelar, salvo que la operación ya haya arrancado.
        let weak = Rc::downgrade(ui);
        w.connect_close_request(move |_| {
            if let Some(ui) = weak.upgrade() {
                let sheet = ui.sheet.take();
                if let Some(sheet) = sheet {
                    if sheet.phase.get() == Phase::Working {
                        ui.queue.cancel(&sheet.key);
                    }
                    ui.refresh_buttons(Some(&sheet.key));
                }
            }
            glib::Propagation::Proceed
        });
    }
    {
        let (weak, package) = (Rc::downgrade(ui), offer.package.clone());
        let sheet = Rc::downgrade(&sheet);
        accept.connect_clicked(move |accept| {
            let (Some(ui), Some(sheet)) = (weak.upgrade(), sheet.upgrade()) else { return };
            if sheet.phase.replace(Phase::Working) != Phase::Confirm {
                return;
            }
            accept.set_sensitive(false);
            sheet.stack.set_visible_child_name("working");
            // Con otra en marcha, espera su turno: no hay nada más que confirmar.
            let queued = ui.queue.busy();
            ui.queue.push(Job { keys: vec![key.clone()], action: Action::Install(package.clone()) });
            if queued {
                sheet.ready();
            }
        });
    }
    modal::keys(&w, Some(&accept));
    ui.scrim.present(&w);
    accept.grab_focus();
    ui.refresh_buttons(Some(app.id()));
}

/// Cómo va la operación que confirmó la hoja abierta.
pub fn on_status(ui: &Ui, job: &Job, status: &Status) {
    let Some(sheet) = ui.sheet.borrow().clone() else { return };
    if sheet.phase.get() != Phase::Working || !job.keys.contains(&sheet.key) {
        return;
    }
    match status {
        Status::Waiting | Status::Running(Step::Asking) => {}
        Status::Running(_) | Status::Done => sheet.ready(),
        Status::Failed(_) => {
            sheet.phase.set(Phase::Over);
            sheet.window.close();
        }
    }
}

impl Sheet {
    fn ready(&self) {
        self.phase.set(Phase::Over);
        self.cancel.set_sensitive(false);
        self.stack.set_visible_child_name("ready");
        let weak = self.window.downgrade();
        glib::timeout_add_local_once(READY, move || {
            if let Some(w) = weak.upgrade() {
                w.close();
            }
        });
    }
}

/// Qué, de quién, de dónde y para quién.
fn card(ui: &UiRc, app: &App, offer: &Offer) -> gtk4::Overlay {
    let body = GtkBox::builder().orientation(Orientation::Vertical).margin_start(15).margin_end(15).margin_top(14).margin_bottom(12).build();
    let row = GtkBox::builder().spacing(14).build();
    let icon = ui.images.icon(&app.icon, 40);
    icon.set_valign(Align::Center);
    row.append(&icon);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
    let name = GtkBox::builder().spacing(5).build();
    name.append(&line(&app.info.name, "store-install-name"));
    if let Some(age) = app.info.age.filter(|a| *a >= 3) {
        name.append(&age_badge(age));
    }
    texts.append(&name);
    if !app.info.developer.is_empty() {
        texts.append(&line(&app.info.developer, "store-install-note"));
    }
    let origin = tf("store.install_from", &[("origin", &offer.origin)]);
    let from = line(&origin, "store-install-note");
    texts.append(&from);
    row.append(&texts);
    body.append(&row);
    body.append(&gtk4::Separator::builder().orientation(Orientation::Horizontal).margin_top(12).margin_bottom(10).build());
    let whose = match &offer.package {
        Package::Flatpak { system: false, .. } => tf("store.install_account", &[("name", &user().1)]),
        _ => t("store.install_everyone").into(),
    };
    body.append(&line(&whose, "store-install-note"));

    {
        // El tamaño se le pregunta al origen y llega después.
        let package = matches!(offer.package, Package::System { .. });
        let (from, id, offer) = (from.downgrade(), app.id().to_string(), offer.clone());
        glib::spawn_future_local(async move {
            let facts = gio::spawn_blocking(move || Facts::read(&id, &offer)).await.unwrap_or_default();
            if let (Some(from), Some(bytes)) = (from.upgrade(), facts.download.filter(|b| *b > 0)) {
                // El de un paquete del sistema no cuenta los paquetes que arrastra.
                let size = if package { tf("store.install_at_least", &[("size", &size(bytes))]) } else { size(bytes) };
                from.set_label(&format!("{origin} · {size}"));
            }
        });
    }
    let (card, _) = surface::backdrop(&body, radius::POPOVER, |a| {
        if glass::widget_is_dark(a) { Rgba::new(1.0, 1.0, 1.0, 0.08) } else { Rgba::hex(0xffffff) }
    });
    card.set_margin_start(MARGIN);
    card.set_margin_end(MARGIN);
    card
}

/// «12+» en un recuadro fino.
fn age_badge(age: u8) -> gtk4::Overlay {
    let text = Label::builder().label(format!("{age}+")).css_classes(["store-install-age"]).margin_start(4).margin_end(4).build();
    let bg = DrawingArea::builder().can_target(false).build();
    bg.set_draw_func(|area, cr, w, h| {
        shape::hairline(cr, 0.0, 0.0, f64::from(w), f64::from(h), 4.0, paint::foreground(area).with_alpha(0.55));
    });
    let o = gtk4::Overlay::builder().child(&bg).valign(Align::Center).tooltip_text(t("store.age")).build();
    o.add_overlay(&text);
    o.set_measure_overlay(&text, true);
    o
}

/// «Instalar», que pasa a «Procesando» y a «Listo».
fn action(package: &Package) -> (Stack, Button) {
    let stack = Stack::builder()
        .transition_type(gtk4::StackTransitionType::Crossfade)
        .transition_duration(180)
        .margin_top(16)
        .margin_bottom(18)
        .margin_start(MARGIN)
        .margin_end(MARGIN)
        .height_request(58)
        .build();
    let column = || GtkBox::builder().orientation(Orientation::Vertical).spacing(7).halign(Align::Center).valign(Align::Center).build();

    let ask = column();
    let (pill, accept) = button::pill(t("store.install"), Pill::Accent);
    accept.add_css_class("store-install-accept");
    ask.append(&pill);
    let note = match package {
        Package::Flatpak { .. } if flatpak::available() => None,
        Package::Flatpak { .. } => Some("store.install_with_flatpak"),
        Package::System { .. } => Some("store.install_password"),
    };
    if let Some(note) = note {
        let l = lines(t(note), "store-install-note", 3);
        l.set_justify(gtk4::Justification::Center);
        l.set_xalign(0.5);
        l.set_max_width_chars(46);
        ask.append(&l);
    }
    stack.add_named(&ask, Some("confirm"));

    let working = column();
    let spinner = ProgressRing::spinner(30);
    // El alto del ✓, que lleva su propio margen.
    spinner.widget().set_margin_top(3);
    spinner.widget().set_margin_bottom(3);
    working.append(spinner.widget());
    working.append(&status(t("store.installing_wait")));
    stack.add_named(&working, Some("working"));

    let ready = column();
    ready.append(&gtk4::Image::builder().icon_name("store-done-symbolic").pixel_size(36).css_classes(["store-category-icon"]).build());
    ready.append(&status(t("store.done")));
    stack.add_named(&ready, Some("ready"));
    (stack, accept)
}

fn status(text: &str) -> Label {
    let l = label(text, "store-install-status");
    l.set_xalign(0.5);
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_time_refuses_by_age_or_altogether() {
        let up_to = |max_age| Restrictions { max_age, ..Default::default() };
        let refuses = |r: &Restrictions, age| refused(r, age).is_some();
        assert_eq!([None, Some(12), Some(15), Some(18)].map(|age| refuses(&up_to(12), age)), [false, false, true, true]);
        assert!(!refuses(&up_to(0), Some(18)));
        assert!(refuses(&Restrictions { no_install: true, ..Default::default() }, None));
    }
}
