use malus_de_ui::{badge, button, surface};
use gtk4::prelude::*;
use malus_de_common::i18n::t;
use gtk4::{
    Align, Box as GtkBox, Button, Image, Label, Orientation, PolicyType,
    ScrolledWindow, Stack,
};
use malus_de_common::apps::{index_applications, resolve_icon_file_path, DesktopAppEntry};
use malus_de_common::config::{NotificationPreviewMode, NotificationsConfig};
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::RefCell;
use std::rc::Rc;

use crate::wifi_pane::{WIFI_BADGE_SQUIRCLE_RADIUS, WIFI_CARD_SQUIRCLE_RADIUS};

pub const NOTIFICATIONS_PANEL_ID: &str = "notifications";
pub const NOTIFICATIONS_APP_SUBPANEL_ID: &str = "notifications-app";
pub const NOTIFICATIONS_SUMMARY_SUBPANEL_ID: &str = "notifications-summary";

/// Lo que sigue en la lista una app sin lanzador después de su último aviso.
const RECENT_SECS: i64 = 7 * 86_400;

pub type Config = Rc<RefCell<NotificationsConfig>>;
pub type SharedApp = Rc<RefCell<Option<SelectedApp>>>;

const RED_TOP: (f64, f64, f64) = (1.0, 0.31, 0.27);
const RED_BOT: (f64, f64, f64) = (0.89, 0.16, 0.14);

const PREVIEW_OPTIONS: [(&str, NotificationPreviewMode); 3] = [
    ("settings_notifications.preview_always", NotificationPreviewMode::Always),
    ("settings_notifications.preview_when_unlocked", NotificationPreviewMode::WhenUnlocked),
    ("settings_notifications.preview_never", NotificationPreviewMode::Never),
];

const SHARED_OPTIONS: [(&str, bool); 2] = [
    ("settings_notifications.notifications_off", false),
    ("settings_notifications.notifications_on", true),
];

pub fn is_notifications_subpanel(id: &str) -> bool {
    matches!(id, NOTIFICATIONS_PANEL_ID | NOTIFICATIONS_APP_SUBPANEL_ID | NOTIFICATIONS_SUMMARY_SUBPANEL_ID)
}

/// Cambia lo guardado partiendo de lo que haya en el disco: la lista de avisos también lo cambia.
pub fn change(cfg: &Config, edit: impl FnOnce(&mut NotificationsConfig)) {
    let mut latest = NotificationsConfig::load();
    edit(&mut latest);
    if let Err(err) = latest.save() {
        tracing::warn!("No se pudieron guardar los ajustes de notificaciones: {err}");
    }
    *cfg.borrow_mut() = latest;
}

pub fn scrolled_pane() -> (ScrolledWindow, GtkBox) {
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .build();
    let pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .css_classes(["wifi-content-pane"])
        .valign(Align::Start)
        .vexpand(false)
        .build();
    scrolled.set_child(Some(&pane));
    (scrolled, pane)
}

/// Una fila con su título; lo que se elige va detrás.
pub fn row(title: &str) -> GtkBox {
    let row = GtkBox::builder().spacing(12).css_classes(["wifi-pref-row"]).build();
    row.append(&Label::builder().label(title).css_classes(["wifi-row-title"]).xalign(0.0).hexpand(true).valign(Align::Center).build());
    row
}

pub fn switch_row(title: &str, on: bool, set: impl Fn(bool) + 'static) -> (GtkBox, Switch) {
    let row = row(title);
    let switch = Switch::builder().active(on).css_classes(["macos-switch"]).valign(Align::Center).build();
    switch.connect_state_set(move |_, on| {
        set(on);
        glib::Propagation::Proceed
    });
    row.append(&*switch);
    (row, switch)
}

/// Selector de `options` (clave del texto y valor) con `current` elegido. La función devuelta lo cambia sin avisar.
pub fn select<T: Copy + PartialEq + 'static>(
    options: &'static [(&'static str, T)],
    current: T,
    on_select: impl Fn(T) + 'static,
) -> (Button, impl Fn(T)) {
    let labels: Vec<&str> = options.iter().map(|(key, _)| t(key)).collect();
    let index = |value: T| options.iter().position(|(_, v)| *v == value).unwrap_or(0);
    let (button, set) = crate::select_row::compact(&labels, index(current), move |i| on_select(options[i].1));
    (button, move |value: T| set(index(value)))
}

/// El «?» del final, con lo que conviene saber.
pub fn help_footer() -> GtkBox {
    let footer = GtkBox::builder().halign(Align::End).margin_top(2).build();
    let (wrap, button) = button::help(t("settings_notifications.help_tooltip"));
    let text = Label::builder().label(t("settings_notifications.help_body")).wrap(true).max_width_chars(44).xalign(0.0).build();
    text.set_margin_top(8);
    text.set_margin_bottom(8);
    text.set_margin_start(10);
    text.set_margin_end(10);
    let popover = gtk4::Popover::builder().autohide(true).child(&text).build();
    malus_de_ui::popover::style(&popover);
    button.set_popover(Some(&popover));
    footer.append(&wrap);
    footer
}

fn on_off(on: bool) -> &'static str {
    t(if on { "settings_notifications.on_short" } else { "settings_notifications.off_short" })
}

fn build_switch_row_with_sub<F: Fn(bool) + 'static>(
    title: &str,
    subtitle: &str,
    initial: bool,
    on_toggle: F,
) -> (GtkBox, Switch) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    text_col.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    text_col.append(
        &Label::builder()
            .label(subtitle)
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    row.append(&text_col);
    let sw = Switch::builder()
        .active(initial)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    sw.connect_state_set(move |_, active| {
        on_toggle(active);
        glib::Propagation::Proceed
    });
    row.append(&*sw);
    (row, sw)
}

pub struct SelectedApp {
    pub name: String,
    pub icon: String,
}

/// Devuelve un cargador bajo demanda para «Notificaciones» y la vista de detalle por app
/// (`notifications-app`), junto con un proveedor del título activo de cabecera.
pub fn create_notifications_pane_loader(
    stack: &Stack,
    navigate: Rc<dyn Fn(&str)>,
) -> (Rc<dyn Fn(&str)>, Rc<dyn Fn(&str) -> Option<String>>) {
    let stack_c = stack.clone();
    let cfg = Rc::new(RefCell::new(NotificationsConfig::load()));
    let selected_app: Rc<RefCell<Option<SelectedApp>>> = Rc::new(RefCell::new(None));
    let refresh_main: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let rebuild_app_detail: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    let title_fn: Rc<dyn Fn(&str) -> Option<String>> = {
        let sel = selected_app.clone();
        Rc::new(move |id: &str| match id {
            NOTIFICATIONS_PANEL_ID => Some(t("settings_notifications.panel_title").to_string()),
            NOTIFICATIONS_APP_SUBPANEL_ID => Some(
                sel.borrow()
                    .as_ref()
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| t("settings_notifications.panel_title").to_string()),
            ),
            NOTIFICATIONS_SUMMARY_SUBPANEL_ID => Some(t("settings_notifications.summarize_notifications").to_string()),
            _ => None,
        })
    };

    let loader: Rc<dyn Fn(&str)> = Rc::new(move |target: &str| match target {
        NOTIFICATIONS_PANEL_ID => {
            if stack_c.child_by_name(NOTIFICATIONS_PANEL_ID).is_none() {
                let (pane, rf) =
                    build_notifications_main_pane(&cfg, &selected_app, &navigate);
                crate::configure_right_pane_widget(pane.upcast_ref());
                stack_c.add_named(&pane, Some(NOTIFICATIONS_PANEL_ID));
                *refresh_main.borrow_mut() = Some(rf);
            }
            if let Some(rf) = refresh_main.borrow().as_ref() {
                rf();
            }
        }
        NOTIFICATIONS_APP_SUBPANEL_ID => {
            if stack_c.child_by_name(NOTIFICATIONS_APP_SUBPANEL_ID).is_none() {
                let (pane, rebuild) = crate::notifications_app::build(&cfg, &selected_app);
                crate::configure_right_pane_widget(pane.upcast_ref());
                stack_c.add_named(&pane, Some(NOTIFICATIONS_APP_SUBPANEL_ID));
                *rebuild_app_detail.borrow_mut() = Some(rebuild);
            }
            if let Some(rb) = rebuild_app_detail.borrow().as_ref() {
                rb();
            }
        }
        NOTIFICATIONS_SUMMARY_SUBPANEL_ID => {
            if let Some(old) = stack_c.child_by_name(target) {
                stack_c.remove(&old);
            }
            let pane = build_summary_pane(&cfg);
            crate::configure_right_pane_widget(pane.upcast_ref());
            stack_c.add_named(&pane, Some(target));
        }
        _ => {}
    });

    (loader, title_fn)
}

fn build_notifications_main_pane(
    cfg: &Rc<RefCell<NotificationsConfig>>,
    selected_app: &Rc<RefCell<Option<SelectedApp>>>,
    navigate: &Rc<dyn Fn(&str)>,
) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let (scrolled, pane) = scrolled_pane();

    // 1. Tarjeta superior (campana roja + Notificaciones + descripción)
    let banner_card = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();
    banner_card.append(&badge::badge(
        34,
        "preferences-system-notifications-symbolic",
        18,
        WIFI_BADGE_SQUIRCLE_RADIUS,
        RED_TOP,
        RED_BOT,
    ));
    let banner_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    banner_col.append(
        &Label::builder()
            .label(t("settings_notifications.panel_title"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    banner_col.append(
        &Label::builder()
            .label(t("settings_notifications.banner_subtitle"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    banner_card.append(&banner_col);
    pane.append(&surface::section_card(&banner_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // 2. Cabecera "Centro de notificaciones"
    let center_hdr = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .margin_top(4)
        .build();
    center_hdr.append(
        &Label::builder()
            .label(t("settings_notifications.section_center"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .build(),
    );
    center_hdr.append(
        &Label::builder()
            .label(t("settings_notifications.section_center_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    pane.append(&center_hdr);

    // 3. Tarjeta de opciones de "Centro de notificaciones"
    let center_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let hairline = |indent: i32| GtkBox::builder().css_classes(["wifi-hairline-sep"]).margin_start(indent).build();
    // Las tres de «Mostrar notificaciones:» van más adentro.
    const INDENT: i32 = 18;

    let preview_row = row(t("settings_notifications.show_previews"));
    let (preview_menu, set_preview) = select(&PREVIEW_OPTIONS, cfg.borrow().preview_mode, {
        let cfg = cfg.clone();
        move |mode| change(&cfg, |c| c.preview_mode = mode)
    });
    preview_row.append(&preview_menu);
    center_card.append(&preview_row);
    center_card.append(&hairline(0));

    center_card.append(&row(t("settings_notifications.allow_notifications_when")));
    let (asleep_row, asleep) = switch_row(t("settings_notifications.when_display_sleeping"), cfg.borrow().when_asleep, {
        let cfg = cfg.clone();
        move |on| change(&cfg, |c| c.when_asleep = on)
    });
    let (locked_row, locked) = switch_row(t("settings_notifications.when_screen_locked"), cfg.borrow().when_locked, {
        let cfg = cfg.clone();
        move |on| change(&cfg, |c| c.when_locked = on)
    });
    let shared_row = row(t("settings_notifications.when_mirroring_or_sharing"));
    let (shared_menu, set_shared) = select(&SHARED_OPTIONS, cfg.borrow().when_shared, {
        let cfg = cfg.clone();
        move |on| change(&cfg, |c| c.when_shared = on)
    });
    shared_row.append(&shared_menu);
    for (i, line) in [&asleep_row, &locked_row, &shared_row].into_iter().enumerate() {
        if i > 0 {
            center_card.append(&hairline(INDENT));
        }
        line.set_margin_start(INDENT);
        center_card.append(line);
    }
    center_card.append(&hairline(0));

    let summary_line = GtkBox::builder().spacing(12).margin_start(2).build();
    summary_line.append(&Label::builder().label(t("settings_notifications.summarize_notifications")).css_classes(["wifi-row-title"]).xalign(0.0).hexpand(true).build());
    let summary_state = Label::builder().label(on_off(cfg.borrow().summarize)).css_classes(["card-section-sub"]).valign(Align::Center).build();
    summary_line.append(&summary_state);
    summary_line.append(&chevron());
    let summary_row = Button::builder().child(&summary_line).css_classes(["net-service-row", "notif-app-row"]).has_frame(false).hexpand(true).build();
    let go = navigate.clone();
    summary_row.connect_clicked(move |_| go(NOTIFICATIONS_SUMMARY_SUBPANEL_ID));
    center_card.append(&summary_row);
    pane.append(&surface::section_card(&center_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // 3. Sección "Notificaciones de apps" (REAL: lista de apps instaladas + subvista editable)
    pane.append(
        &Label::builder()
            .label(t("settings_notifications.section_app_notifications"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let apps_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let installed = listed_apps();
    let summary_labels: Rc<RefCell<Vec<(String, Label)>>> = Rc::new(RefCell::new(Vec::new()));

    if installed.is_empty() {
        let empty = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["wifi-pref-row"])
            .build();
        empty.append(
            &Label::builder()
                .label(t("settings_notifications.no_apps_found"))
                .css_classes(["card-section-sub"])
                .xalign(0.0)
                .build(),
        );
        apps_card.append(&empty);
    } else {
        for (idx, app) in installed.iter().enumerate() {
            if idx > 0 {
                apps_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
            }
            let row_box = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .build();

            let icon_img = make_app_icon_image(&app.icon, 28);
            row_box.append(&icon_img);

            let text_col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(1)
                .hexpand(true)
                .valign(Align::Center)
                .build();
            text_col.append(
                &Label::builder()
                    .label(&app.name)
                    .css_classes(["wifi-row-title"])
                    .xalign(0.0)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .build(),
            );
            let sum_lbl = Label::builder()
                .label(&cfg.borrow().rule_for_app(&app.name).summary_label())
                .css_classes(["card-section-sub"])
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build();
            text_col.append(&sum_lbl);
            summary_labels
                .borrow_mut()
                .push((app.name.clone(), sum_lbl));

            row_box.append(&text_col);
            row_box.append(&chevron());

            let btn = Button::builder()
                .child(&row_box)
                .css_classes(["net-service-row", "notif-app-row"])
                .has_frame(false)
                .hexpand(true)
                .build();
            let sel_c = selected_app.clone();
            let nav_c = navigate.clone();
            let app_name = app.name.clone();
            let app_icon = app.icon.clone();
            btn.connect_clicked(move |_| {
                *sel_c.borrow_mut() = Some(SelectedApp {
                    name: app_name.clone(),
                    icon: app_icon.clone(),
                });
                nav_c(NOTIFICATIONS_APP_SUBPANEL_ID);
            });
            apps_card.append(&btn);
        }
    }
    pane.append(&surface::section_card(&apps_card, WIFI_CARD_SQUIRCLE_RADIUS));

    pane.append(&help_footer());

    let refresh: Rc<dyn Fn()> = {
        let c = cfg.clone();
        let sums = summary_labels;
        Rc::new(move || {
            let loaded = NotificationsConfig::load();
            *c.borrow_mut() = loaded.clone();
            set_preview(loaded.preview_mode);
            set_shared(loaded.when_shared);
            asleep.set_active(loaded.when_asleep);
            locked.set_active(loaded.when_locked);
            summary_state.set_label(on_off(loaded.summarize));
            for (name, lbl) in sums.borrow().iter() {
                lbl.set_label(&loaded.rule_for_app(name).summary_label());
            }
        })
    };

    (scrolled, refresh)
}

fn chevron() -> Image {
    Image::builder().icon_name("go-next-symbolic").pixel_size(14).css_classes(["net-row-chevron"]).valign(Align::Center).build()
}

/// «Resumir notificaciones».
fn build_summary_pane(cfg: &Config) -> ScrolledWindow {
    let (scrolled, pane) = scrolled_pane();
    let content = GtkBox::builder().orientation(Orientation::Vertical).build();
    let cfg_c = cfg.clone();
    let (row, _) = build_switch_row_with_sub(
        t("settings_notifications.summarize_notifications"),
        t("settings_notifications.summarize_body"),
        NotificationsConfig::load().summarize,
        move |on| change(&cfg_c, |c| c.summarize = on),
    );
    content.append(&row);
    pane.append(&surface::section_card(&content, WIFI_CARD_SQUIRCLE_RADIUS));
    scrolled
}

/// Las apps instaladas, y las que no tienen lanzador si han avisado hace poco o se les ha puesto una regla.
fn listed_apps() -> Vec<SelectedApp> {
    let mut apps: Vec<SelectedApp> = load_sorted_unique_apps().into_iter().map(|app| SelectedApp { name: app.name, icon: app.icon }).collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs() as i64);
    for name in NotificationsConfig::known_senders(now - RECENT_SECS) {
        let known = |app: &SelectedApp| NotificationsConfig::normalize_app_key(&app.name) == name;
        if apps.iter().any(known) || malus_de_common::usage::sender("", &name).is_some() {
            continue;
        }
        let mut letters = name.chars();
        let shown = letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default();
        apps.push(SelectedApp { name: shown, icon: "preferences-system-notifications-symbolic".into() });
    }
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

fn load_sorted_unique_apps() -> Vec<DesktopAppEntry> {
    let mut apps = index_applications();
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    apps
}

pub fn make_app_icon_image(icon_name: &str, size: i32) -> Image {
    let img = if !icon_name.is_empty() {
        if let Some(path) = resolve_icon_file_path(icon_name) {
            Image::from_file(path)
        } else {
            Image::from_icon_name(icon_name)
        }
    } else {
        Image::from_icon_name("application-x-executable-symbolic")
    };
    img.set_pixel_size(size);
    img.set_valign(Align::Center);
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_subpanel_ids_and_labels_are_consistent() {
        assert!(is_notifications_subpanel("notifications"));
        assert!(is_notifications_subpanel("notifications-app"));
        assert!(is_notifications_subpanel("notifications-summary"));
        assert!(!is_notifications_subpanel("sound"));
    }
}
