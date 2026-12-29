//! Lo que se elige para una app en Notificaciones: dónde salen sus avisos, cuánto duran y qué los acompaña.

use crate::notifications_pane::{change, help_footer, make_app_icon_image, row, select, switch_row, Config, SelectedApp, SharedApp};
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;
use gtk4::prelude::*;
use gtk4::{cairo, Align, Box as GtkBox, CheckButton, DrawingArea, Label, Orientation, ScrolledWindow};
use malus_de_common::config::{AppNotificationRule, NotificationAlertStyle, NotificationGrouping, NotificationPreviewMode, NotificationsConfig};
use malus_de_common::i18n::t;
use malus_de_ui::{shape, surface};
use std::rc::Rc;

const PREVIEWS: [(&str, Option<NotificationPreviewMode>); 4] = [
    ("settings_notifications.preview_default", None),
    ("settings_notifications.preview_always", Some(NotificationPreviewMode::Always)),
    ("settings_notifications.preview_when_unlocked", Some(NotificationPreviewMode::WhenUnlocked)),
    ("settings_notifications.preview_never", Some(NotificationPreviewMode::Never)),
];

const GROUPINGS: [(&str, NotificationGrouping); 3] = [
    ("settings_notifications.grouping_automatic", NotificationGrouping::Automatic),
    ("settings_notifications.grouping_by_app", NotificationGrouping::ByApp),
    ("settings_notifications.grouping_off", NotificationGrouping::Off),
];

/// La vista, y con qué se rehace para la app elegida.
pub fn build(cfg: &Config, selected: &SharedApp) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let (scrolled, pane) = crate::notifications_pane::scrolled_pane();
    let (cfg, selected) = (cfg.clone(), selected.clone());
    let rebuild = Rc::new(move || {
        while let Some(child) = pane.first_child() {
            pane.remove(&child);
        }
        *cfg.borrow_mut() = NotificationsConfig::load();
        if let Some(app) = selected.borrow().as_ref() {
            fill(&pane, &cfg, app);
        }
    });
    (scrolled, rebuild)
}

/// Cambia la regla de la app con lo último que haya en el disco.
fn setter<T: 'static>(cfg: &Config, app: &str, set: impl Fn(&mut AppNotificationRule, T) + 'static) -> impl Fn(T) + 'static {
    let (cfg, app) = (cfg.clone(), app.to_string());
    move |value| {
        change(&cfg, |c| {
            let mut rule = c.rule_for_app(&app);
            set(&mut rule, value);
            c.set_rule_for_app(&app, rule);
        });
    }
}

fn hairline() -> GtkBox {
    GtkBox::builder().css_classes(["wifi-hairline-sep"]).build()
}

fn card() -> GtkBox {
    GtkBox::builder().orientation(Orientation::Vertical).build()
}

fn fill(pane: &GtkBox, cfg: &Config, app: &SelectedApp) {
    let (rule, summaries) = (cfg.borrow().rule_for_app(&app.name), cfg.borrow().summarize);
    let name = app.name.as_str();
    let place = |content: &GtkBox| {
        let card = surface::section_card(content, WIFI_CARD_SQUIRCLE_RADIUS);
        pane.append(&card);
        card
    };

    // Permitir notificaciones
    let header = GtkBox::builder().spacing(12).css_classes(["wifi-card-compact", "wifi-header-section"]).build();
    header.append(&make_app_icon_image(&app.icon, 32));
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
    texts.append(&Label::builder().label(t("settings_notifications.allow_notifications")).css_classes(["wifi-row-title"]).xalign(0.0).build());
    texts.append(&Label::builder().label(name).css_classes(["card-section-sub"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build());
    header.append(&texts);
    let allow = malus_de_ui::switch::MacSwitch::builder().active(rule.enabled).css_classes(["macos-switch"]).valign(Align::Center).build();
    header.append(&*allow);
    place(&header);

    // Dónde salen y cuánto duran
    let places = card();
    let shots = GtkBox::builder().halign(Align::Center).spacing(34).margin_top(16).margin_bottom(14).build();
    let style = row(t("settings_notifications.alert_style"));
    let style_choice = GtkBox::builder().spacing(16).valign(Align::Center).sensitive(rule.desktop).build();
    for (key, kind, on) in [
        ("settings_notifications.place_desktop", Place::Desktop, rule.desktop),
        ("settings_notifications.place_center", Place::Center, rule.center),
        ("settings_notifications.place_lock_screen", Place::LockScreen, rule.lock_screen),
    ] {
        let set = setter(cfg, name, move |rule, on| match kind {
            Place::Desktop => rule.desktop = on,
            Place::Center => rule.center = on,
            Place::LockScreen => rule.lock_screen = on,
        });
        let choice = style_choice.clone();
        shots.append(&place_choice(t(key), kind, on, move |on| {
            set(on);
            if kind == Place::Desktop {
                choice.set_sensitive(on);
            }
        }));
    }
    places.append(&shots);
    places.append(&hairline());
    let set_style = Rc::new(setter(cfg, name, |rule, style| rule.style = style));
    let mut first: Option<CheckButton> = None;
    for (key, value) in [
        ("settings_notifications.style_temporary", NotificationAlertStyle::Banners),
        ("settings_notifications.style_persistent", NotificationAlertStyle::Alerts),
    ] {
        let radio = CheckButton::builder().label(t(key)).css_classes(["macos-radio"]).build();
        radio.set_group(first.as_ref());
        radio.set_active(rule.style == value);
        let set = set_style.clone();
        radio.connect_toggled(move |radio| {
            if radio.is_active() {
                set(value);
            }
        });
        style_choice.append(&radio);
        first.get_or_insert(radio);
    }
    style.append(&style_choice);
    places.append(&style);
    let places = place(&places);

    // Con qué llegan
    let with = card();
    with.append(&switch_row(t("settings_notifications.time_sensitive"), rule.urgent, setter(cfg, name, |rule, on| rule.urgent = on)).0);
    with.append(&hairline());
    with.append(&switch_row(t("settings_notifications.badge_app_icon"), rule.badge_icon, setter(cfg, name, |rule, on| rule.badge_icon = on)).0);
    with.append(&hairline());
    with.append(&switch_row(t("settings_notifications.play_sound"), rule.sound, setter(cfg, name, |rule, on| rule.sound = on)).0);
    let with = place(&with);

    // Cómo se leen
    let read = card();
    let preview = row(t("settings_notifications.show_previews"));
    preview.append(&select(&PREVIEWS, rule.preview_override, setter(cfg, name, |rule, mode| rule.preview_override = mode)).0);
    read.append(&preview);
    read.append(&hairline());
    let grouping = row(t("settings_notifications.grouping"));
    grouping.append(&select(&GROUPINGS, rule.grouping, setter(cfg, name, |rule, how| rule.grouping = how)).0);
    read.append(&grouping);
    read.append(&hairline());
    let (summary, switch) = switch_row(t("settings_notifications.summarize_notifications"), rule.summarize, setter(cfg, name, |rule, on| rule.summarize = on));
    // Solo cuenta con los resúmenes activados para todas.
    switch.set_sensitive(summaries);
    read.append(&summary);
    let read = place(&read);
    pane.append(&help_footer());

    let below = [places, with, read];
    below.iter().for_each(|card| card.set_sensitive(rule.enabled));
    let set = setter(cfg, name, |rule, on| rule.enabled = on);
    allow.connect_state_set(move |_, on| {
        set(on);
        below.iter().for_each(|card| card.set_sensitive(on));
        glib::Propagation::Proceed
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Desktop,
    Center,
    LockScreen,
}

/// Un dibujo del sitio con su casilla debajo. Se puede pulsar en cualquier parte.
fn place_choice(title: &str, place: Place, on: bool, set: impl Fn(bool) + 'static) -> GtkBox {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).halign(Align::Center).build();
    let shot = DrawingArea::builder().content_width(SHOT.0 as i32).content_height(SHOT.1 as i32).halign(Align::Center).build();
    shot.set_draw_func(move |_, cr, _, _| draw(cr, place));
    column.append(&shot);
    column.append(&Label::builder().label(title).css_classes(["wifi-row-title"]).build());
    let check = CheckButton::builder().css_classes(["menubar-check"]).halign(Align::Center).active(on).tooltip_text(title).build();
    check.connect_toggled(move |check| set(check.is_active()));
    column.append(&check);
    let click = gtk4::GestureClick::new();
    let toggled = check.downgrade();
    click.connect_released(move |_, _, _, _| {
        if let Some(check) = toggled.upgrade() {
            check.set_active(!check.is_active());
        }
    });
    shot.add_controller(click);
    column
}

const SHOT: (f64, f64) = (88.0, 58.0);

/// Una pantalla en pequeño con los avisos donde salen.
fn draw(cr: &cairo::Context, place: Place) {
    let (w, h) = SHOT;
    let white = |a: f64| (1.0, 1.0, 1.0, a);
    let slab = |x: f64, y: f64, w: f64, h: f64, radius: f64, color: (f64, f64, f64, f64)| {
        shape::squircle(cr, x, y, w, h, radius);
        cr.set_source_rgba(color.0, color.1, color.2, color.3);
        let _ = cr.fill();
    };
    shape::squircle(cr, 0.0, 0.0, w, h, 5.0);
    let _ = cr.save();
    cr.clip();
    let sky = cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
    for (at, r, g, b) in [(0.0, 0.33, 0.58, 0.74), (0.55, 0.45, 0.38, 0.62), (1.0, 0.50, 0.36, 0.60)] {
        sky.add_color_stop_rgb(at, r, g, b);
    }
    let _ = cr.set_source(&sky);
    let _ = cr.paint();
    let notice = |x: f64, y: f64| slab(x, y, 23.0, 5.5, 1.6, white(0.86));
    if place == Place::LockScreen {
        // El reloj, los avisos encima de la cuenta y la cuenta, como en la pantalla bloqueada de Malus.
        slab(w / 2.0 - 8.0, 6.0, 16.0, 1.6, 0.8, white(0.55));
        slab(w / 2.0 - 11.0, 9.5, 22.0, 8.0, 2.4, white(0.72));
        notice(w / 2.0 - 11.5, 34.0);
        cr.arc(w / 2.0, 46.5, 2.4, 0.0, std::f64::consts::TAU);
        cr.set_source_rgba(0.86, 0.74, 0.94, 0.95);
        let _ = cr.fill();
        slab(w / 2.0 - 4.0, 51.0, 8.0, 1.4, 0.7, (0.86, 0.74, 0.94, 0.95));
    } else {
        for (x, len) in [(3.0, 2.0), (7.0, 5.0), (14.0, 4.0), (20.0, 4.0), (w - 14.0, 5.0), (w - 7.5, 4.5)] {
            slab(x, 2.0, len, 1.3, 0.6, white(0.65));
        }
        slab(w / 2.0 - 17.0, h - 6.5, 34.0, 4.8, 1.6, (0.78, 0.62, 0.89, 0.95));
        let x = w - 25.0;
        match place {
            Place::Center => {
                for y in [5.5, 12.3, 19.1, 30.0, 36.8, 43.6] {
                    notice(x, y);
                }
                slab(x, 26.4, 12.0, 1.4, 0.7, white(0.55));
            }
            _ => notice(x, 5.5),
        }
    }
    let _ = cr.restore();
}
