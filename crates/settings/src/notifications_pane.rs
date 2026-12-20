use gtk4::prelude::*;
use malus_de_common::i18n::t;
use gtk4::{
    Adjustment, Align, Box as GtkBox, Button, Image, Label, MenuButton, Orientation, PolicyType,
    Popover, Scale, ScrolledWindow, Stack,
};
use malus_de_common::apps::{index_applications, resolve_icon_file_path, DesktopAppEntry};
use malus_de_common::config::{
    AppNotificationRule, NotificationAlertStyle, NotificationPreviewMode, NotificationsConfig,
};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::general_pane::make_pending_badge;
use crate::wifi_pane::{
    make_help_circle_button, make_popover_action_row, make_squircle_colored_badge,
    wrap_squircle_card, WIFI_BADGE_SQUIRCLE_RADIUS, WIFI_CARD_SQUIRCLE_RADIUS,
};

pub const NOTIFICATIONS_PANEL_ID: &str = "notifications";
pub const NOTIFICATIONS_APP_SUBPANEL_ID: &str = "notifications-app";

const RED_TOP: (f64, f64, f64) = (1.0, 0.31, 0.27);
const RED_BOT: (f64, f64, f64) = (0.89, 0.16, 0.14);

const PREVIEW_OPTIONS: [(&str, NotificationPreviewMode); 3] = [
    ("settings_notifications.preview_always", NotificationPreviewMode::Always),
    ("settings_notifications.preview_when_unlocked", NotificationPreviewMode::WhenUnlocked),
    ("settings_notifications.preview_never", NotificationPreviewMode::Never),
];

const APP_PREVIEW_OPTIONS: [(&str, Option<NotificationPreviewMode>); 4] = [
    ("settings_notifications.preview_default", None),
    ("settings_notifications.preview_always", Some(NotificationPreviewMode::Always)),
    ("settings_notifications.preview_when_unlocked", Some(NotificationPreviewMode::WhenUnlocked)),
    ("settings_notifications.preview_never", Some(NotificationPreviewMode::Never)),
];

const STYLE_OPTIONS: [(&str, NotificationAlertStyle); 3] = [
    ("settings_notifications.style_none", NotificationAlertStyle::None),
    ("settings_notifications.style_banners", NotificationAlertStyle::Banners),
    ("settings_notifications.style_alerts", NotificationAlertStyle::Alerts),
];

pub fn is_notifications_subpanel(id: &str) -> bool {
    matches!(id, NOTIFICATIONS_PANEL_ID | NOTIFICATIONS_APP_SUBPANEL_ID)
}

fn preview_label(mode: NotificationPreviewMode) -> &'static str {
    PREVIEW_OPTIONS
        .iter()
        .find(|(_, m)| *m == mode)
        .map(|(k, _)| t(k))
        .unwrap_or(t("settings_notifications.preview_when_unlocked"))
}

fn app_preview_label(mode: Option<NotificationPreviewMode>) -> &'static str {
    APP_PREVIEW_OPTIONS
        .iter()
        .find(|(_, m)| *m == mode)
        .map(|(k, _)| t(k))
        .unwrap_or(t("settings_notifications.preview_default"))
}

fn style_label(style: NotificationAlertStyle) -> &'static str {
    STYLE_OPTIONS
        .iter()
        .find(|(_, s)| *s == style)
        .map(|(k, _)| t(k))
        .unwrap_or(t("settings_notifications.style_banners"))
}

fn save_notifications_appearance_and_reload(appearance: &NotificationsConfig) {
    let mut latest = NotificationsConfig::load();
    latest.background_opacity = appearance.background_opacity;
    latest.blur_enabled = appearance.blur_enabled;
    latest.refraction_enabled = appearance.refraction_enabled;
    latest.refraction_intensity = appearance.refraction_intensity;
    let _ = latest.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadNotificationsConfig);
}

fn notif_opacity_to_transparency_pct(opacity: f32) -> f64 {
    ((1.0 - (opacity.clamp(0.0, 0.95) / 0.95)) * 100.0)
        .round()
        .clamp(0.0, 100.0) as f64
}

fn notif_transparency_pct_to_opacity(pct: f64) -> f32 {
    (((1.0 - (pct.clamp(0.0, 100.0) / 100.0)) * 0.95).clamp(0.0, 0.95)) as f32
}

fn notif_intensity_to_pct(intensity: f32) -> f64 {
    (intensity.clamp(0.10, 1.50) * 100.0)
        .round()
        .clamp(10.0, 150.0) as f64
}

fn notif_pct_to_intensity(pct: f64) -> f32 {
    (pct.clamp(10.0, 150.0) / 100.0).clamp(0.10, 1.50) as f32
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

#[derive(Clone)]
struct SelectedApp {
    name: String,
    icon: String,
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
                let (pane, rebuild) = build_app_detail_pane(&cfg, &selected_app);
                crate::configure_right_pane_widget(pane.upcast_ref());
                stack_c.add_named(&pane, Some(NOTIFICATIONS_APP_SUBPANEL_ID));
                *rebuild_app_detail.borrow_mut() = Some(rebuild);
            }
            if let Some(rb) = rebuild_app_detail.borrow().as_ref() {
                rb();
            }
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

    // 1. Tarjeta superior (campana roja + Notificaciones + descripción)
    let banner_card = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();
    banner_card.append(&make_squircle_colored_badge(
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
    pane.append(&wrap_squircle_card(&banner_card, WIFI_CARD_SQUIRCLE_RADIUS));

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

    // 3.1 Previsualizar (REAL, conectado a malus-de-notifications)
    let preview_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    preview_row.append(
        &Label::builder()
            .label(t("settings_notifications.show_previews"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    let preview_lbl = Label::builder()
        .label(preview_label(cfg.borrow().preview_mode))
        .css_classes(["card-section-sub"])
        .valign(Align::Center)
        .build();
    let preview_menu = build_inline_popover_menu(&preview_lbl, &PREVIEW_OPTIONS, {
        let c = cfg.clone();
        let lbl = preview_lbl.clone();
        move |label, mode| {
            c.borrow_mut().preview_mode = mode;
            let _ = c.borrow().save();
            lbl.set_label(label);
        }
    });
    preview_row.append(&preview_menu);
    center_card.append(&preview_row);
    center_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // 3.2 Subtítulo "Mostrar notificaciones:" + filas indentadas (por implementar)
    let show_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["wifi-pref-row"])
        .build();
    show_hdr.append(
        &Label::builder()
            .label(t("settings_notifications.allow_notifications_when"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .build(),
    );
    center_card.append(&show_hdr);

    center_card.append(&make_indented_pending_switch_row(
        t("settings_notifications.when_display_sleeping"),
        false,
    ));
    center_card.append(&make_indented_hairline());
    center_card.append(&make_indented_pending_switch_row(
        t("settings_notifications.when_screen_locked"),
        true,
    ));
    center_card.append(&make_indented_hairline());

    let share_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .margin_start(18)
        .build();
    share_row.append(
        &Label::builder()
            .label(t("settings_notifications.when_mirroring_or_sharing"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    share_row.append(&make_pending_badge());
    share_row.append(
        &Label::builder()
            .label(t("settings_notifications.notifications_off"))
            .css_classes(["card-section-sub"])
            .valign(Align::Center)
            .build(),
    );
    center_card.append(&share_row);
    center_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // 3.3 Resumir notificaciones (por implementar)
    let sum_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();
    sum_row.append(
        &Label::builder()
            .label(t("settings_notifications.summarize_notifications"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    sum_row.append(&make_pending_badge());
    sum_row.append(
        &Label::builder()
            .label(t("settings_notifications.off_short"))
            .css_classes(["card-section-sub"])
            .valign(Align::Center)
            .build(),
    );
    sum_row.append(
        &Image::builder()
            .icon_name("go-next-symbolic")
            .pixel_size(14)
            .css_classes(["net-row-chevron"])
            .valign(Align::Center)
            .build(),
    );
    center_card.append(&sum_row);
    pane.append(&wrap_squircle_card(&center_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // 3b. Tarjeta: Apariencia aislada de Notificaciones y globos de volumen (Transparencia + Blur XOR Refracción)
    let syncing_appearance = Rc::new(Cell::new(false));
    pane.append(
        &Label::builder()
            .label(t("settings_notifications.section_appearance"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let appearance_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let make_range_header = |title: &str, initial_val: &str| -> (GtkBox, Label) {
        let header = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .hexpand(true)
            .build();
        header.append(
            &Label::builder()
                .label(title)
                .css_classes(["wifi-row-title"])
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        let value_lbl = Label::builder()
            .label(initial_val)
            .css_classes(["dock-range-value"])
            .xalign(1.0)
            .build();
        header.append(&value_lbl);
        (header, value_lbl)
    };

    let make_range_marks = |left: &str, right: &str| -> GtkBox {
        let marks_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .hexpand(true)
            .css_classes(["dock-range-marks"])
            .build();
        marks_box.append(
            &Label::builder()
                .label(left)
                .halign(Align::Start)
                .hexpand(true)
                .css_classes(["dock-range-mark-label"])
                .build(),
        );
        marks_box.append(
            &Label::builder()
                .label(right)
                .halign(Align::End)
                .css_classes(["dock-range-mark-label"])
                .build(),
        );
        marks_box
    };

    let init_transparency =
        notif_opacity_to_transparency_pct(cfg.borrow().clamped_background_opacity());
    let bg_row = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();
    let (bg_header, bg_val_lbl) = make_range_header(
        t("settings_notifications.bg_transparency_label"),
        &format!("{init_transparency:.0}%"),
    );
    bg_row.append(&bg_header);
    let bg_adj = Adjustment::new(init_transparency, 0.0, 100.0, 2.0, 5.0, 0.0);
    let bg_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&bg_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&bg_slider);
    bg_slider.add_mark(0.0, gtk4::PositionType::Bottom, None);
    bg_slider.add_mark(50.0, gtk4::PositionType::Bottom, None);
    bg_slider.add_mark(100.0, gtk4::PositionType::Bottom, None);
    {
        let c = cfg.clone();
        let sc = syncing_appearance.clone();
        let lbl = bg_val_lbl.clone();
        bg_slider.connect_value_changed(move |s| {
            let pct = s.value().round().clamp(0.0, 100.0);
            lbl.set_label(&format!("{pct:.0}%"));
            if sc.get() {
                return;
            }
            let mut b = c.borrow_mut();
            b.background_opacity = notif_transparency_pct_to_opacity(pct);
            save_notifications_appearance_and_reload(&b);
        });
    }
    bg_row.append(&bg_slider);
    bg_row.append(&make_range_marks(
        t("settings_notifications.bg_transparency_solid"),
        t("settings_notifications.bg_transparency_clear"),
    ));
    appearance_card.append(&bg_row);
    appearance_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let init_blur = cfg.borrow().effective_blur_enabled();
    let init_refract = cfg.borrow().effective_refraction_enabled();
    let init_lens_pct = notif_intensity_to_pct(cfg.borrow().clamped_refraction_intensity());

    let lens_row = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();
    let (lens_header, lens_val_lbl) = make_range_header(
        t("settings_notifications.refraction_intensity_label"),
        &format!("{init_lens_pct:.0}%"),
    );
    lens_row.append(&lens_header);
    let lens_adj = Adjustment::new(init_lens_pct, 10.0, 150.0, 5.0, 10.0, 0.0);
    let lens_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&lens_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&lens_slider);
    lens_slider.add_mark(10.0, gtk4::PositionType::Bottom, None);
    lens_slider.add_mark(65.0, gtk4::PositionType::Bottom, None);
    lens_slider.add_mark(150.0, gtk4::PositionType::Bottom, None);
    {
        let c = cfg.clone();
        let sc = syncing_appearance.clone();
        let lbl = lens_val_lbl.clone();
        lens_slider.connect_value_changed(move |s| {
            let pct = s.value().round().clamp(10.0, 150.0);
            lbl.set_label(&format!("{pct:.0}%"));
            if sc.get() {
                return;
            }
            let mut b = c.borrow_mut();
            b.refraction_intensity = notif_pct_to_intensity(pct);
            save_notifications_appearance_and_reload(&b);
        });
    }
    lens_row.append(&lens_slider);
    lens_row.append(&make_range_marks(
        t("settings_notifications.refraction_intensity_subtle"),
        t("settings_notifications.refraction_intensity_strong"),
    ));
    lens_slider.set_sensitive(init_refract);
    lens_row.set_opacity(if init_refract { 1.0 } else { 0.55 });

    let blur_sw_slot: Rc<RefCell<Option<Switch>>> = Rc::new(RefCell::new(None));
    let (refract_row, refract_sw) = build_switch_row_with_sub(
        t("settings_notifications.refraction_layer_label"),
        t("settings_notifications.refraction_layer_sub"),
        init_refract,
        {
            let c = cfg.clone();
            let sc = syncing_appearance.clone();
            let l_row = lens_row.clone();
            let l_sld = lens_slider.clone();
            let b_slot = blur_sw_slot.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = c.borrow_mut();
                b.refraction_enabled = active;
                if active {
                    b.blur_enabled = false;
                    if let Some(ref b_sw) = *b_slot.borrow() {
                        sc.set(true);
                        b_sw.set_active(false);
                        sc.set(false);
                    }
                }
                l_sld.set_sensitive(active);
                l_row.set_opacity(if active { 1.0 } else { 0.55 });
                save_notifications_appearance_and_reload(&b);
            }
        },
    );

    let (blur_row, blur_sw) = build_switch_row_with_sub(
        t("settings_notifications.blur_layer_label"),
        t("settings_notifications.blur_layer_sub"),
        init_blur,
        {
            let c = cfg.clone();
            let sc = syncing_appearance.clone();
            let r_sw = refract_sw.clone();
            let l_row = lens_row.clone();
            let l_sld = lens_slider.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = c.borrow_mut();
                b.blur_enabled = active;
                if active {
                    b.refraction_enabled = false;
                    sc.set(true);
                    r_sw.set_active(false);
                    sc.set(false);
                    l_sld.set_sensitive(false);
                    l_row.set_opacity(0.55);
                }
                save_notifications_appearance_and_reload(&b);
            }
        },
    );
    *blur_sw_slot.borrow_mut() = Some(blur_sw.clone());

    appearance_card.append(&blur_row);
    appearance_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    appearance_card.append(&refract_row);
    appearance_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    appearance_card.append(&lens_row);
    pane.append(&wrap_squircle_card(
        &appearance_card,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    // 4. Sección "Notificaciones de apps" (REAL: lista de apps instaladas + subvista editable)
    pane.append(
        &Label::builder()
            .label(t("settings_notifications.section_app_notifications"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let apps_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let installed = load_sorted_unique_apps();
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
            row_box.append(
                &Image::builder()
                    .icon_name("go-next-symbolic")
                    .pixel_size(14)
                    .css_classes(["net-row-chevron"])
                    .valign(Align::Center)
                    .build(),
            );

            let btn = Button::builder()
                .child(&row_box)
                .css_classes(["net-service-row"])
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
    pane.append(&wrap_squircle_card(&apps_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // 5. Pie inferior ("?")
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(Align::End)
        .margin_top(2)
        .build();
    let (help_wrap, _) = make_help_circle_button(t("settings_notifications.help_tooltip"));
    footer.append(&help_wrap);
    pane.append(&footer);

    let refresh: Rc<dyn Fn()> = {
        let c = cfg.clone();
        let p_lbl = preview_lbl;
        let sums = summary_labels;
        let sc = syncing_appearance;
        let bg_sld = bg_slider;
        let bg_lbl = bg_val_lbl;
        let b_sw = blur_sw;
        let r_sw = refract_sw;
        let l_row = lens_row;
        let l_sld = lens_slider;
        let l_lbl = lens_val_lbl;
        Rc::new(move || {
            let loaded = NotificationsConfig::load();
            *c.borrow_mut() = loaded.clone();
            p_lbl.set_label(preview_label(loaded.preview_mode));
            for (name, lbl) in sums.borrow().iter() {
                lbl.set_label(&loaded.rule_for_app(name).summary_label());
            }
            sc.set(true);
            let bg_pct = notif_opacity_to_transparency_pct(loaded.clamped_background_opacity());
            bg_lbl.set_label(&format!("{bg_pct:.0}%"));
            bg_sld.set_value(bg_pct);
            let eff_blur = loaded.effective_blur_enabled();
            let eff_refr = loaded.effective_refraction_enabled();
            let lens_pct = notif_intensity_to_pct(loaded.clamped_refraction_intensity());
            b_sw.set_active(eff_blur);
            r_sw.set_active(eff_refr);
            l_sld.set_sensitive(eff_refr);
            l_row.set_opacity(if eff_refr { 1.0 } else { 0.55 });
            l_lbl.set_label(&format!("{lens_pct:.0}%"));
            l_sld.set_value(lens_pct);
            sc.set(false);
        })
    };

    (scrolled, refresh)
}

fn build_app_detail_pane(
    cfg: &Rc<RefCell<NotificationsConfig>>,
    selected_app: &Rc<RefCell<Option<SelectedApp>>>,
) -> (ScrolledWindow, Rc<dyn Fn()>) {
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

    let rebuild: Rc<dyn Fn()> = {
        let pane_c = pane.clone();
        let cfg_c = cfg.clone();
        let sel_c = selected_app.clone();
        Rc::new(move || {
            while let Some(child) = pane_c.first_child() {
                pane_c.remove(&child);
            }
            let Some(app) = sel_c.borrow().clone() else {
                return;
            };
            let current_rule = cfg_c.borrow().rule_for_app(&app.name);

            // Cabecera de la app
            let hdr_card = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .css_classes(["wifi-card-compact", "wifi-header-section"])
                .build();
            hdr_card.append(&make_app_icon_image(&app.icon, 36));
            let hdr_col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .hexpand(true)
                .valign(Align::Center)
                .build();
            hdr_col.append(
                &Label::builder()
                    .label(&app.name)
                    .css_classes(["card-section-title"])
                    .xalign(0.0)
                    .build(),
            );
            hdr_col.append(
                &Label::builder()
                    .label(t("settings_notifications.app_detail_subtitle"))
                    .css_classes(["card-section-sub"])
                    .wrap(true)
                    .xalign(0.0)
                    .build(),
            );
            hdr_card.append(&hdr_col);
            pane_c.append(&wrap_squircle_card(&hdr_card, WIFI_CARD_SQUIRCLE_RADIUS));

            // Tarjeta "Permitir notificaciones"
            let allow_card = GtkBox::builder().orientation(Orientation::Vertical).build();
            let allow_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .css_classes(["wifi-pref-row"])
                .build();
            allow_row.append(
                &Label::builder()
                    .label(t("settings_notifications.allow_notifications"))
                    .css_classes(["wifi-row-title"])
                    .xalign(0.0)
                    .hexpand(true)
                    .valign(Align::Center)
                    .build(),
            );
            let allow_sw = Switch::builder()
                .active(current_rule.enabled)
                .css_classes(["macos-switch"])
                .valign(Align::Center)
                .build();
            allow_row.append(&*allow_sw);
            allow_card.append(&allow_row);
            pane_c.append(&wrap_squircle_card(&allow_card, WIFI_CARD_SQUIRCLE_RADIUS));

            // Tarjeta de opciones activas de la app
            let opts_card = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .sensitive(current_rule.enabled)
                .build();

            // Estilo de alerta (Ninguno / Tiras / Alertas)
            let style_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .css_classes(["wifi-pref-row"])
                .build();
            style_row.append(
                &Label::builder()
                    .label(t("settings_notifications.alert_style"))
                    .css_classes(["wifi-row-title"])
                    .xalign(0.0)
                    .hexpand(true)
                    .valign(Align::Center)
                    .build(),
            );
            let style_lbl = Label::builder()
                .label(style_label(current_rule.style))
                .css_classes(["card-section-sub"])
                .valign(Align::Center)
                .build();
            let style_menu = build_inline_popover_menu(&style_lbl, &STYLE_OPTIONS, {
                let c = cfg_c.clone();
                let app_name = app.name.clone();
                let lbl = style_lbl.clone();
                move |label, style| {
                    let mut guard = c.borrow_mut();
                    let mut rule = guard.rule_for_app(&app_name);
                    rule.style = style;
                    guard.set_rule_for_app(&app_name, rule);
                    let _ = guard.save();
                    lbl.set_label(label);
                }
            });
            style_row.append(&style_menu);
            opts_card.append(&style_row);
            opts_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

            // Sonido
            let sound_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .css_classes(["wifi-pref-row"])
                .build();
            sound_row.append(
                &Label::builder()
                    .label(t("settings_notifications.play_sound"))
                    .css_classes(["wifi-row-title"])
                    .xalign(0.0)
                    .hexpand(true)
                    .valign(Align::Center)
                    .build(),
            );
            let sound_sw = Switch::builder()
                .active(current_rule.sound)
                .css_classes(["macos-switch"])
                .valign(Align::Center)
                .build();
            {
                let c = cfg_c.clone();
                let app_name = app.name.clone();
                sound_sw.connect_state_set(move |_, active| {
                    let mut guard = c.borrow_mut();
                    let mut rule = guard.rule_for_app(&app_name);
                    rule.sound = active;
                    guard.set_rule_for_app(&app_name, rule);
                    let _ = guard.save();
                    glib::Propagation::Proceed
                });
            }
            sound_row.append(&*sound_sw);
            opts_card.append(&sound_row);
            opts_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

            // Previsualizaciones por app
            let prev_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .css_classes(["wifi-pref-row"])
                .build();
            prev_row.append(
                &Label::builder()
                    .label(t("settings_notifications.show_previews"))
                    .css_classes(["wifi-row-title"])
                    .xalign(0.0)
                    .hexpand(true)
                    .valign(Align::Center)
                    .build(),
            );
            let prev_lbl = Label::builder()
                .label(app_preview_label(current_rule.preview_override))
                .css_classes(["card-section-sub"])
                .valign(Align::Center)
                .build();
            let prev_menu = build_inline_popover_menu(&prev_lbl, &APP_PREVIEW_OPTIONS, {
                let c = cfg_c.clone();
                let app_name = app.name.clone();
                let lbl = prev_lbl.clone();
                move |label, ovr| {
                    let mut guard = c.borrow_mut();
                    let mut rule = guard.rule_for_app(&app_name);
                    rule.preview_override = ovr;
                    guard.set_rule_for_app(&app_name, rule);
                    let _ = guard.save();
                    lbl.set_label(label);
                }
            });
            prev_row.append(&prev_menu);
            opts_card.append(&prev_row);
            opts_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

            // Contadores en el ícono de la app (globo push en el Dock)
            let badge_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .css_classes(["wifi-pref-row"])
                .build();
            badge_row.append(
                &Label::builder()
                    .label(t("settings_notifications.badge_app_icon"))
                    .css_classes(["wifi-row-title"])
                    .xalign(0.0)
                    .hexpand(true)
                    .valign(Align::Center)
                    .build(),
            );
            let badge_sw = Switch::builder()
                .active(current_rule.badge_icon)
                .css_classes(["macos-switch"])
                .valign(Align::Center)
                .build();
            {
                let c = cfg_c.clone();
                let app_name = app.name.clone();
                badge_sw.connect_state_set(move |_, active| {
                    let mut guard = c.borrow_mut();
                    let mut rule = guard.rule_for_app(&app_name);
                    rule.badge_icon = active;
                    guard.set_rule_for_app(&app_name, rule);
                    let _ = guard.save();
                    glib::Propagation::Proceed
                });
            }
            badge_row.append(&*badge_sw);
            opts_card.append(&badge_row);
            opts_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

            // Notificaciones urgentes / críticas (por implementar)
            opts_card.append(&make_pending_switch_row(t("settings_notifications.time_sensitive")));

            let opts_card_c = opts_card.clone();
            {
                let c = cfg_c.clone();
                let app_name = app.name.clone();
                allow_sw.connect_state_set(move |_, active| {
                    let mut guard = c.borrow_mut();
                    let mut rule: AppNotificationRule = guard.rule_for_app(&app_name);
                    rule.enabled = active;
                    guard.set_rule_for_app(&app_name, rule);
                    let _ = guard.save();
                    opts_card_c.set_sensitive(active);
                    glib::Propagation::Proceed
                });
            }

            pane_c.append(&wrap_squircle_card(&opts_card, WIFI_CARD_SQUIRCLE_RADIUS));
        })
    };

    (scrolled, rebuild)
}

fn load_sorted_unique_apps() -> Vec<DesktopAppEntry> {
    let mut apps = index_applications();
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    apps
}

fn make_app_icon_image(icon_name: &str, size: i32) -> Image {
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

fn make_indented_hairline() -> GtkBox {
    GtkBox::builder()
        .css_classes(["wifi-hairline-sep"])
        .margin_start(18)
        .build()
}

fn make_indented_pending_switch_row(title: &str, visual_on: bool) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .margin_start(18)
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    row.append(&make_pending_badge());
    let sw = Switch::builder()
        .active(visual_on)
        .sensitive(false)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    row.append(&*sw);
    row
}

fn make_pending_switch_row(title: &str) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    row.append(&make_pending_badge());
    let sw = Switch::builder()
        .active(false)
        .sensitive(false)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    row.append(&*sw);
    row
}

fn build_inline_popover_menu<T: Copy + 'static>(
    value_label: &Label,
    options: &[(&'static str, T)],
    on_select: impl Fn(&'static str, T) + 'static,
) -> MenuButton {
    let btn_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    btn_box.append(value_label);
    btn_box.append(
        &Image::builder()
            .icon_name("pan-down-symbolic")
            .pixel_size(12)
            .css_classes(["net-row-chevron"])
            .valign(Align::Center)
            .build(),
    );
    let menu_btn = MenuButton::builder()
        .child(&btn_box)
        .has_frame(false)
        .css_classes(["macos-inline-selector-btn"])
        .valign(Align::Center)
        .build();

    let popover = Popover::builder()
        .has_arrow(false)
        .autohide(true)
        .css_classes(["macos-popover"])
        .build();
    let pop_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .css_classes(["wifi-popover-box"])
        .build();

    let cb = Rc::new(on_select);
    for &(label_key, val) in options {
        let label = t(label_key);
        let (item_wrap, item_btn) = make_popover_action_row(label, false, None);
        let cb_c = cb.clone();
        let pop_c = popover.clone();
        item_btn.connect_clicked(move |_| {
            cb_c(label, val);
            pop_c.popdown();
        });
        pop_box.append(&item_wrap);
    }
    popover.set_child(Some(&pop_box));
    menu_btn.set_popover(Some(&popover));
    menu_btn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_subpanel_ids_and_labels_are_consistent() {
        assert!(is_notifications_subpanel("notifications"));
        assert!(is_notifications_subpanel("notifications-app"));
        assert!(!is_notifications_subpanel("sound"));
        assert_eq!(preview_label(NotificationPreviewMode::Always), "Siempre");
        assert_eq!(
            preview_label(NotificationPreviewMode::WhenUnlocked),
            "Si desbloqueaste"
        );
        assert_eq!(preview_label(NotificationPreviewMode::Never), "Nunca");
        assert_eq!(style_label(NotificationAlertStyle::None), "Ninguno");
        assert_eq!(style_label(NotificationAlertStyle::Banners), "Tiras");
        assert_eq!(style_label(NotificationAlertStyle::Alerts), "Alertas");
    }

    #[test]
    fn notifications_appearance_slider_conversions_roundtrip_and_clamp() {
        assert_eq!(notif_opacity_to_transparency_pct(0.95), 0.0);
        assert_eq!(notif_opacity_to_transparency_pct(0.0), 100.0);
        assert!((notif_transparency_pct_to_opacity(0.0) - 0.95).abs() < 1e-5);
        assert!((notif_transparency_pct_to_opacity(100.0) - 0.0).abs() < 1e-5);
        let mid_opacity = notif_transparency_pct_to_opacity(50.0);
        assert_eq!(notif_opacity_to_transparency_pct(mid_opacity), 50.0);

        assert_eq!(notif_intensity_to_pct(0.65), 65.0);
        assert_eq!(notif_intensity_to_pct(3.0), 150.0);
        assert_eq!(notif_intensity_to_pct(0.0), 10.0);
        assert!((notif_pct_to_intensity(65.0) - 0.65).abs() < 1e-5);
    }
}
