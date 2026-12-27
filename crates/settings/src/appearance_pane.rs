use malus_de_ui::select::Select;
use malus_de_ui::{badge, button, surface};
use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, Box as GtkBox, Button, CheckButton, ColorDialog, DrawingArea,
    EventControllerScroll, EventControllerScrollFlags, GestureClick, Image, Label,
    Orientation, PolicyType, Scale, ScrolledWindow, Stack,
};
use malus_de_ui::switch::MacSwitch as Switch;
use malus_de_common::config::{
    DesktopIconsConfig, DisplaysConfig, CUSTOM_ACCENT_COLOR_IDX, DEFAULT_CUSTOM_ACCENT_HEX,
};
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use crate::appearance_art as art;
use crate::wifi_pane::{WIFI_BADGE_SQUIRCLE_RADIUS, WIFI_CARD_SQUIRCLE_RADIUS};

pub const ACCENT_COLORS: [(&str, (f64, f64, f64)); 9] = [
    ("Multicolor", (0.04, 0.52, 1.0)),
    ("Azul", (0.0, 0.48, 1.0)),
    ("Morado", (0.58, 0.30, 0.86)),
    ("Rosa", (0.96, 0.31, 0.62)),
    ("Rojo", (0.88, 0.24, 0.24)),
    ("Naranja", (0.96, 0.52, 0.14)),
    ("Amarillo", (0.96, 0.78, 0.12)),
    ("Verde", (0.38, 0.73, 0.28)),
    ("Grafito", (0.55, 0.55, 0.58)),
];

const ACCENT_COLOR_KEYS: [&str; 9] = [
    "settings_appearance.color_multicolor",
    "settings_appearance.color_blue",
    "settings_appearance.color_purple",
    "settings_appearance.color_pink",
    "settings_appearance.color_red",
    "settings_appearance.color_orange",
    "settings_appearance.color_yellow",
    "settings_appearance.color_green",
    "settings_appearance.color_graphite",
];

fn default_custom_accent_hex() -> String {
    DEFAULT_CUSTOM_ACCENT_HEX.to_string()
}

fn accent_color_label(idx: usize) -> &'static str {
    if idx == CUSTOM_ACCENT_COLOR_IDX {
        t("settings_appearance.color_custom")
    } else {
        t(ACCENT_COLOR_KEYS[idx.min(ACCENT_COLOR_KEYS.len() - 1)])
    }
}

fn accent_color_caption(idx: usize, custom_hex: &str) -> String {
    if idx == CUSTOM_ACCENT_COLOR_IDX {
        format!("{} · {}", t("settings_appearance.color_custom"), custom_hex)
    } else {
        accent_color_label(idx).to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppearancePreferences {
    /// 0 = Claro, 1 = Obscuro, 2 = Automático
    pub mode_idx: usize,
    pub liquid_glass_opacity: f64,
    /// «Reducir transparencia»: superficies sólidas y sin blur. Sin valor mientras el usuario no
    /// elija, para que decida `load_reduce_transparency` según haya GPU o no.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduce_transparency: Option<bool>,
    pub accent_color_idx: usize,
    /// Color hexadecimal personalizado (`#RRGGBB`) cuando `accent_color_idx == CUSTOM_ACCENT_COLOR_IDX`.
    #[serde(default = "default_custom_accent_hex")]
    pub custom_accent_hex: String,
    pub highlight_color_idx: usize,
    /// 0 = Predeterminado, 1 = Obscuro, 2 = Transparente, 3 = Teñido
    pub icon_widget_style_idx: usize,
    pub folder_color_idx: usize,
    /// 0 = Pequeños, 1 = Medianos, 2 = Grandes
    pub sidebar_icon_size_idx: usize,
    pub tint_windows_with_wallpaper: bool,
    /// «Teñir suavemente el panel de contenido con el color del tema».
    #[serde(default)]
    pub tint_content_pane: bool,
    /// «Mostrar los botones del lado derecho» (`:minimize,maximize,close`).
    #[serde(default)]
    pub window_buttons_right: bool,
    /// 0 = Automáticamente, 1 = Durante el desplazamiento, 2 = Siempre
    pub show_scrollbars_idx: usize,
    /// 0 = Ir a la página siguiente, 1 = Ir a donde se hizo clic
    pub scrollbar_click_idx: usize,
}

impl Default for AppearancePreferences {
    fn default() -> Self {
        Self {
            mode_idx: if crate::is_dark_mode_active() { 1 } else { 0 },
            liquid_glass_opacity: 0.55,
            reduce_transparency: None,
            accent_color_idx: 0,
            custom_accent_hex: default_custom_accent_hex(),
            highlight_color_idx: 0,
            icon_widget_style_idx: 0,
            folder_color_idx: 0,
            sidebar_icon_size_idx: 1,
            tint_windows_with_wallpaper: false,
            tint_content_pane: false,
            window_buttons_right: false,
            show_scrollbars_idx: 0,
            scrollbar_click_idx: 0,
        }
    }
}

impl AppearancePreferences {
    fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/appearance-settings.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(raw) = toml::to_string_pretty(self) {
            let _ = fs::write(path, raw);
            malus_de_common::config::invalidate_appearance_settings_cache();
        }
    }
}

thread_local! {
    /// Interruptores de «Reducir transparencia» ya creados (Aspecto y Accesibilidad).
    static REDUCE_TRANSPARENCY_VIEWS: RefCell<Vec<Rc<dyn Fn(bool)>>> = RefCell::new(Vec::new());
}

/// Llama a `f` cada vez que cambie «Reducir transparencia» desde cualquier panel.
pub fn on_reduce_transparency_changed(f: impl Fn(bool) + 'static) {
    REDUCE_TRANSPARENCY_VIEWS.with_borrow_mut(|views| views.push(Rc::new(f)));
}

/// Guarda «Reducir transparencia», lo aplica en todo el sistema y actualiza ambos paneles.
pub fn set_reduce_transparency(active: bool) {
    let mut prefs = AppearancePreferences::load();
    prefs.reduce_transparency = Some(active);
    prefs.save();
    for view in REDUCE_TRANSPARENCY_VIEWS.with_borrow(Clone::clone) {
        view(active);
    }
    let opacity = prefs.liquid_glass_opacity;
    crate::apply_liquid_glass_opacity_css(opacity);
    malus_de_common::config::sync_system_appearance(crate::is_dark_mode_active());
    let _ = malus_de_common::ipc::IpcClient::send_command(
        malus_de_common::ipc::IpcMessage::LiquidGlassOpacityChanged { opacity },
    );
}

pub fn is_appearance_subpanel(id: &str) -> bool {
    matches!(id, "appearance" | "appearance-themes")
}

pub fn appearance_subpanel_title(id: &str) -> Option<&'static str> {
    match id {
        "appearance" => Some(t("settings_appearance.title")),
        "appearance-themes" => Some(t("settings_appearance.themes_title")),
        _ => None,
    }
}

/// Devuelve un cargador bajo demanda para `Aspecto` (`"appearance"`) y su subsección
/// `Personalización` (`"appearance-themes"`). Cada vista se construye una sola vez al visitarla
/// y queda conservada en el `Stack`.
pub fn create_appearance_pane_loader(
    stack: &Stack,
    navigate: Rc<dyn Fn(&str)>,
) -> Rc<dyn Fn(&str)> {
    let stack_c = stack.clone();
    let prefs_cell: Rc<RefCell<Option<Rc<RefCell<AppearancePreferences>>>>> =
        Rc::new(RefCell::new(None));
    let refresh_main: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let refresh_themes: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    Rc::new(move |target: &str| match target {
        "appearance" => {
            if stack_c.child_by_name("appearance").is_none() {
                let prefs = {
                    let mut slot = prefs_cell.borrow_mut();
                    slot.get_or_insert_with(|| {
                        Rc::new(RefCell::new(AppearancePreferences::load()))
                    })
                    .clone()
                };
                let (main_pane, rf) = build_appearance_main_pane(&prefs, &navigate);
                crate::configure_right_pane_widget(main_pane.upcast_ref());
                stack_c.add_named(&main_pane, Some("appearance"));
                *refresh_main.borrow_mut() = Some(rf);
            }
            if let Some(rf) = refresh_main.borrow().as_ref() {
                rf();
            }
        }
        "appearance-themes" => {
            let mut just_created = false;
            if stack_c.child_by_name("appearance-themes").is_none() {
                let (themes_pane, rf) = build_appearance_themes_subpane(&navigate);
                crate::configure_right_pane_widget(themes_pane.upcast_ref());
                stack_c.add_named(&themes_pane, Some("appearance-themes"));
                *refresh_themes.borrow_mut() = Some(rf);
                just_created = true;
            }
            if !just_created {
                if let Some(rf) = refresh_themes.borrow().as_ref() {
                    rf();
                }
            }
        }
        _ => {}
    })
}

fn make_scrolled_pane() -> (ScrolledWindow, GtkBox) {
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

// ============================================================================
// 1. Vista principal "Aspecto" (assets/screenshots/Aspecto.png)
// ============================================================================

fn build_appearance_main_pane(
    prefs: &Rc<RefCell<AppearancePreferences>>,
    navigate: &Rc<dyn Fn(&str)>,
) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let (scrolled, pane) = make_scrolled_pane();

    // ------------------------------------------------------------------------
    // Tarjeta 1: Aspecto (Claro / Obscuro / Automático) + Liquid Glass
    // ------------------------------------------------------------------------
    let top_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let mode_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    mode_row.append(
        &Label::builder()
            .label(t("settings_appearance.mode_label"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .valign(Align::Start)
            .margin_top(6)
            .hexpand(true)
            .build(),
    );

    let thumbs_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .homogeneous(true)
        .halign(Align::End)
        .build();

    let selected_mode = Rc::new(Cell::new(if crate::is_dark_mode_active() {
        if prefs.borrow().mode_idx == 2 {
            2
        } else {
            1
        }
    } else if prefs.borrow().mode_idx == 2 {
        2
    } else {
        0
    }));

    let mut thumb_areas: Vec<(DrawingArea, Label)> = Vec::new();
    for (idx, title) in [
        (0usize, t("settings_appearance.mode_light")),
        (1, t("settings_appearance.mode_dark")),
        (2, t("settings_appearance.mode_auto")),
    ] {
        let col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .halign(Align::Center)
            .build();
        let area = DrawingArea::new();
        area.set_content_width(76);
        area.set_content_height(52);
        area.set_halign(Align::Center);
        area.set_valign(Align::Center);
        area.set_hexpand(false);
        area.set_vexpand(false);
        crate::register_accent_draw_area(&area);
        let sel_c = selected_mode.clone();
        let mode = [art::Mode::Light, art::Mode::Dark, art::Mode::Auto][idx];
        area.set_draw_func(move |_, cr, w, h| {
            art::mode_thumbnail(cr, w as f64, h as f64, mode, sel_c.get() == idx, crate::accent_color());
        });
        let lbl = Label::builder()
            .label(title)
            .css_classes(if selected_mode.get() == idx {
                vec!["app-thumb-label", "app-thumb-label-active"]
            } else {
                vec!["app-thumb-label"]
            })
            .halign(Align::Center)
            .build();
        col.append(&area);
        col.append(&lbl);
        thumbs_box.append(&col);
        thumb_areas.push((area, lbl));
    }
    let thumb_areas_rc = Rc::new(thumb_areas);

    let update_mode_thumbs: Rc<dyn Fn()> = {
        let ta = thumb_areas_rc.clone();
        let sel = selected_mode.clone();
        Rc::new(move || {
            let cur = sel.get();
            for (i, (area, lbl)) in ta.iter().enumerate() {
                area.queue_draw();
                if i == cur {
                    lbl.add_css_class("app-thumb-label-active");
                } else {
                    lbl.remove_css_class("app-thumb-label-active");
                }
            }
        })
    };

    for (idx, (area, _)) in thumb_areas_rc.iter().enumerate() {
        let click = GestureClick::new();
        let sel_c = selected_mode.clone();
        let prefs_c = prefs.clone();
        let upd_c = update_mode_thumbs.clone();
        click.connect_released(move |_, _, _, _| {
            sel_c.set(idx);
            prefs_c.borrow_mut().mode_idx = idx;
            prefs_c.borrow().save();
            let to_dark = match idx {
                0 => false,
                1 => true,
                _ => {
                    let hour = glib::DateTime::now_local()
                        .map(|dt| dt.hour())
                        .unwrap_or(12);
                    !(7..19).contains(&hour)
                }
            };
            crate::set_system_appearance_mode(to_dark);
            upd_c();
        });
        area.add_controller(click);
    }

    mode_row.append(&thumbs_box);
    top_card.append(&mode_row);
    top_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Fila Liquid Glass
    let glass_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    glass_row.append(
        &Label::builder()
            .label(t("settings_appearance.liquid_glass_label"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .valign(Align::Start)
            .margin_top(4)
            .hexpand(true)
            .build(),
    );

    let glass_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .halign(Align::End)
        .build();
    let glass_preview = DrawingArea::new();
    glass_preview.set_content_width(246);
    glass_preview.set_content_height(160);
    glass_preview.set_tooltip_text(Some(t("settings_appearance.liquid_glass_tooltip")));
    let glass_reduce = Rc::new(Cell::new(malus_de_common::config::load_reduce_transparency()));
    let glass_op = Rc::new(Cell::new(if glass_reduce.get() {
        0.95
    } else {
        prefs.borrow().liquid_glass_opacity
    }));
    let glass_scroll_y = Rc::new(Cell::new(0.0_f64));
    {
        let op_c = glass_op.clone();
        let sc_c = glass_scroll_y.clone();
        let red_c = glass_reduce.clone();
        glass_preview.set_draw_func(move |area, cr, w, h| {
            draw_liquid_glass_preview(
                cr,
                w as f64,
                h as f64,
                op_c.get(),
                sc_c.get(),
                red_c.get(),
                malus_de_ui::glass::widget_is_dark(area),
            );
        });
    }
    {
        let scroll_ctrl = EventControllerScroll::new(EventControllerScrollFlags::VERTICAL);
        let sc_c = glass_scroll_y.clone();
        let prev_c = glass_preview.clone();
        scroll_ctrl.connect_scroll(move |_, _dx, dy| {
            let next = (sc_c.get() + dy * 20.0).clamp(0.0, 128.0);
            if (next - sc_c.get()).abs() > f64::EPSILON {
                sc_c.set(next);
                prev_c.queue_draw();
            }
            glib::Propagation::Stop
        });
        glass_preview.add_controller(scroll_ctrl);
    }
    glass_col.append(&glass_preview);

    let glass_slider_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .valign(Align::Center)
        .build();
    let (clear_icon, solid_icon) = (glass_amount_icon(false), glass_amount_icon(true));
    glass_slider_row.append(&clear_icon);
    let glass_adj = Adjustment::new(glass_op.get(), 0.15, 0.95, 0.05, 0.05, 0.0);
    let glass_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&glass_adj)
        .draw_value(false)
        .hexpand(true)
        .css_classes(["bat-limit-slider", "mui-range-dots"])
        .build();
    malus_de_ui::range::style(&glass_slider);
    // Los extremos y el valor predeterminado.
    malus_de_ui::range::add_marks(&glass_slider, &[(0.15, None), (0.55, None), (0.95, None)]);
    malus_de_ui::range::bounce_ends(&glass_slider, &clear_icon, &solid_icon);
    let glass_preview_ref = glass_preview.clone();
    {
        let op_c = glass_op.clone();
        let prev_c = glass_preview;
        let prefs_c = prefs.clone();
        glass_slider.connect_value_changed(move |sc| {
            let v = sc.value().clamp(0.15, 0.95);
            op_c.set(v);
            prefs_c.borrow_mut().liquid_glass_opacity = v;
            prefs_c.borrow().save();
            prev_c.queue_draw();
            crate::apply_liquid_glass_opacity_css(v);
            malus_de_common::config::sync_system_appearance(crate::is_dark_mode_active());
            let _ = malus_de_common::ipc::IpcClient::send_command(
                malus_de_common::ipc::IpcMessage::LiquidGlassOpacityChanged { opacity: v },
            );
        });
    }
    glass_slider_row.append(&glass_slider);
    glass_slider_row.append(&solid_icon);
    glass_col.append(&glass_slider_row);

    glass_row.append(&glass_col);
    top_card.append(&glass_row);

    // Fila «Reducir transparencia»: todo sólido y sin blur (sin detener ningún servicio).
    top_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    glass_slider.set_sensitive(!glass_reduce.get());
    {
        let prefs_c = prefs.clone();
        let slider_c = glass_slider.clone();
        let preview_c = glass_preview_ref.clone();
        let op_c = glass_op.clone();
        let red_c = glass_reduce.clone();
        let (row, sw) = switch_row(
            t("settings_appearance.reduce_transparency"),
            Some(t("settings_appearance.reduce_transparency_desc")),
            glass_reduce.get(),
            set_reduce_transparency,
        );
        on_reduce_transparency_changed(move |active| {
            sw.set_active(active);
            prefs_c.borrow_mut().reduce_transparency = Some(active);
            slider_c.set_sensitive(!active);
            red_c.set(active);
            op_c.set(if active { 0.95 } else { prefs_c.borrow().liquid_glass_opacity });
            preview_c.queue_draw();
        });
        top_card.append(&row);
    }
    pane.append(&surface::section_card(&top_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ------------------------------------------------------------------------
    // Sección "Tema": Color, Resaltado, Estilo de íconos y widgets, Carpetas y Subsección Temas
    // ------------------------------------------------------------------------
    pane.append(
        &Label::builder()
            .label(t("settings_appearance.section_theme"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let color_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let color_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    color_row.append(
        &Label::builder()
            .label(t("settings_appearance.color_label"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .valign(Align::Start)
            .margin_top(4)
            .hexpand(true)
            .build(),
    );

    let swatches_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .halign(Align::End)
        .build();
    let swatches_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .build();
    let active_accent = Rc::new(Cell::new(
        prefs.borrow().accent_color_idx.min(CUSTOM_ACCENT_COLOR_IDX),
    ));
    let accent_caption = Label::builder()
        .label(&accent_color_caption(
            active_accent.get(),
            &prefs.borrow().custom_accent_hex,
        ))
        .css_classes(["card-section-sub"])
        .halign(Align::Start)
        .build();
    place_accent_caption(&accent_caption, active_accent.get());
    // Al cambiar el texto cambia su ancho: sigue centrado bajo la muestra elegida.
    {
        let active = active_accent.clone();
        accent_caption.connect_label_notify(move |caption| place_accent_caption(caption, active.get()));
    }

    let mut swatch_areas: Vec<DrawingArea> = Vec::new();
    for idx in 0..ACCENT_COLORS.len() {
        let sw_area = DrawingArea::new();
        sw_area.set_content_width(SWATCH_PITCH);
        sw_area.set_content_height(SWATCH_PITCH);
        sw_area.set_tooltip_text(Some(accent_color_label(idx)));
        crate::register_accent_draw_area(&sw_area);
        let acc_c = active_accent.clone();
        sw_area.set_draw_func(move |_, cr, w, h| {
            draw_accent_swatch(cr, w as f64, h as f64, idx, acc_c.get() == idx);
        });
        swatches_row.append(&sw_area);
        swatch_areas.push(sw_area);
    }

    // Muestra adicional de color personalizado (abre selector de color GTK4)
    let custom_sw_area = DrawingArea::new();
    custom_sw_area.set_content_width(SWATCH_PITCH);
    custom_sw_area.set_content_height(SWATCH_PITCH);
    custom_sw_area.set_tooltip_text(Some(t("settings_appearance.custom_color_tooltip")));
    crate::register_accent_draw_area(&custom_sw_area);
    {
        let acc_c = active_accent.clone();
        let p_c = prefs.clone();
        custom_sw_area.set_draw_func(move |_, cr, w, h| {
            let custom_rgb = malus_de_common::config::parse_hex_rgb(&p_c.borrow().custom_accent_hex)
                .unwrap_or_else(malus_de_common::config::load_custom_accent_color);
            draw_custom_accent_swatch(
                cr,
                w as f64,
                h as f64,
                custom_rgb,
                acc_c.get() == CUSTOM_ACCENT_COLOR_IDX,
            );
        });
    }
    swatches_row.append(&custom_sw_area);
    swatch_areas.push(custom_sw_area);
    let swatch_areas_rc = Rc::new(swatch_areas);

    swatches_col.append(&swatches_row);
    swatches_col.append(&accent_caption);
    color_row.append(&swatches_col);
    color_card.append(&color_row);
    color_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let hl_names: Vec<&str> = std::iter::once(t("settings_appearance.option_auto"))
        .chain(ACCENT_COLOR_KEYS.iter().skip(1).map(|k| t(k)))
        .collect();
    color_card.append(&build_color_dot_selector_row(
        t("settings_appearance.highlight_color_label"),
        &hl_names,
        prefs.borrow().highlight_color_idx,
        |idx| {
            if idx == 0 {
                Dot::Blend((0.55, 0.53, 0.84), (1.0, 0.55, 0.53))
            } else {
                Dot::Solid(ACCENT_COLORS[idx.min(ACCENT_COLORS.len() - 1)].1)
            }
        },
        {
            let p = prefs.clone();
            move |idx| {
                p.borrow_mut().highlight_color_idx = idx;
                p.borrow().save();
            }
        },
    ));
    pane.append(&surface::section_card(&color_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Tarjeta: Estilo de íconos y widgets + Color de carpetas
    let icon_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let icon_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    icon_row.append(
        &Label::builder()
            .label(t("settings_appearance.icon_widget_style_label"))
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .valign(Align::Start)
            .margin_top(6)
            .hexpand(true)
            .build(),
    );

    let icon_tiles_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(14)
        .halign(Align::End)
        .build();
    let active_icon_style = Rc::new(Cell::new(prefs.borrow().icon_widget_style_idx.min(3)));
    let mut icon_style_areas: Vec<(DrawingArea, Label)> = Vec::new();
    for (idx, name) in [
        (0usize, t("settings_appearance.icon_style_default")),
        (1, t("settings_appearance.icon_style_dark")),
        (2, t("settings_appearance.icon_style_clear")),
        (3, t("settings_appearance.icon_style_tinted")),
    ] {
        let col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .halign(Align::Center)
            .build();
        let area = DrawingArea::new();
        area.set_content_width(42);
        area.set_content_height(42);
        area.set_halign(Align::Center);
        area.set_valign(Align::Center);
        area.set_hexpand(false);
        area.set_vexpand(false);
        crate::register_accent_draw_area(&area);
        let st_c = active_icon_style.clone();
        let acc_c = active_accent.clone();
        area.set_draw_func(move |_, cr, w, h| {
            let tint = malus_de_common::config::resolve_accent_color_rgb(acc_c.get());
            art::icon_style_tile(cr, w as f64, h as f64, idx, st_c.get() == idx, tint);
        });
        let lbl = Label::builder()
            .label(name)
            .css_classes(if active_icon_style.get() == idx {
                vec!["app-thumb-label", "app-thumb-label-active"]
            } else {
                vec!["app-thumb-label"]
            })
            .halign(Align::Center)
            .build();
        col.append(&area);
        col.append(&lbl);
        icon_tiles_box.append(&col);
        icon_style_areas.push((area, lbl));
    }
    let icon_style_areas_rc = Rc::new(icon_style_areas);

    for (idx, (area, _)) in icon_style_areas_rc.iter().enumerate() {
        let click = GestureClick::new();
        let st_c = active_icon_style.clone();
        let p_c = prefs.clone();
        let all_c = icon_style_areas_rc.clone();
        click.connect_released(move |_, _, _, _| {
            st_c.set(idx);
            p_c.borrow_mut().icon_widget_style_idx = idx;
            p_c.borrow().save();
            for (i, (a, l)) in all_c.iter().enumerate() {
                a.queue_draw();
                if i == idx {
                    l.add_css_class("app-thumb-label-active");
                } else {
                    l.remove_css_class("app-thumb-label-active");
                }
            }
        });
        area.add_controller(click);
    }

    // Conectar clic en muestras de color de acento (predefinidos + personalizado)
    for (idx, area) in swatch_areas_rc.iter().enumerate() {
        let click = GestureClick::new();
        let acc_c = active_accent.clone();
        let cap_c = accent_caption.clone();
        let p_c = prefs.clone();
        let sw_all = swatch_areas_rc.clone();
        let ic_all = icon_style_areas_rc.clone();
        if idx == CUSTOM_ACCENT_COLOR_IDX {
            let area_ref = area.clone();
            click.connect_released(move |_, _, _, _| {
                let dialog = ColorDialog::builder()
                    .title(t("settings_appearance.custom_color_dialog_title"))
                    .modal(true)
                    .with_alpha(false)
                    .build();
                let (ir, ig, ib) = malus_de_common::config::parse_hex_rgb(
                    &p_c.borrow().custom_accent_hex,
                )
                .unwrap_or_else(malus_de_common::config::load_accent_color);
                let initial = gtk4::gdk::RGBA::new(ir as f32, ig as f32, ib as f32, 1.0);
                let parent_win = area_ref
                    .root()
                    .and_then(|r| r.downcast::<gtk4::Window>().ok());
                let acc_cb = acc_c.clone();
                let cap_cb = cap_c.clone();
                let p_cb = p_c.clone();
                let sw_cb = sw_all.clone();
                let ic_cb = ic_all.clone();
                dialog.choose_rgba(
                    parent_win.as_ref(),
                    Some(&initial),
                    gtk4::gio::Cancellable::NONE,
                    move |res| {
                        if let Ok(rgba) = res {
                            let hex = malus_de_common::config::format_rgb_hex((
                                rgba.red() as f64,
                                rgba.green() as f64,
                                rgba.blue() as f64,
                            ));
                            acc_cb.set(CUSTOM_ACCENT_COLOR_IDX);
                            cap_cb.set_label(&accent_color_caption(
                                CUSTOM_ACCENT_COLOR_IDX,
                                &hex,
                            ));
                            {
                                let mut prefs_mut = p_cb.borrow_mut();
                                prefs_mut.accent_color_idx = CUSTOM_ACCENT_COLOR_IDX;
                                prefs_mut.custom_accent_hex = hex;
                                prefs_mut.save();
                            }
                            crate::apply_accent_color_css(CUSTOM_ACCENT_COLOR_IDX);
                            malus_de_common::config::sync_system_appearance(
                                crate::is_dark_mode_active(),
                            );
                            let _ = malus_de_common::ipc::IpcClient::send_command(
                                malus_de_common::ipc::IpcMessage::AccentColorChanged {
                                    index: CUSTOM_ACCENT_COLOR_IDX,
                                },
                            );
                            for a in sw_cb.iter() {
                                a.queue_draw();
                            }
                            for (ia, _) in ic_cb.iter() {
                                ia.queue_draw();
                            }
                        }
                    },
                );
            });
        } else {
            click.connect_released(move |_, _, _, _| {
                acc_c.set(idx);
                cap_c.set_label(accent_color_label(idx));
                p_c.borrow_mut().accent_color_idx = idx;
                p_c.borrow().save();
                crate::apply_accent_color_css(idx);
                malus_de_common::config::sync_system_appearance(crate::is_dark_mode_active());
                let _ = malus_de_common::ipc::IpcClient::send_command(
                    malus_de_common::ipc::IpcMessage::AccentColorChanged { index: idx },
                );
                for a in sw_all.iter() {
                    a.queue_draw();
                }
                for (ia, _) in ic_all.iter() {
                    ia.queue_draw();
                }
            });
        }
        area.add_controller(click);
    }

    icon_row.append(&icon_tiles_box);
    icon_card.append(&icon_row);
    icon_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    icon_card.append(&build_color_dot_selector_row(
        t("settings_appearance.folder_color_label"),
        &[
            t("settings_appearance.option_auto"),
            t("settings_appearance.folder_color_classic_blue"),
            t("settings_appearance.folder_color_accent"),
            t("settings_appearance.color_graphite"),
        ],
        prefs.borrow().folder_color_idx,
        |idx| {
            Dot::Solid(malus_de_common::config::resolve_folder_tint_rgb(
                idx,
                malus_de_common::config::load_accent_color_index(),
            ))
        },
        {
            let p = prefs.clone();
            move |idx| {
                p.borrow_mut().folder_color_idx = idx;
                p.borrow().save();
            }
        },
    ));
    pane.append(&surface::section_card(&icon_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ------------------------------------------------------------------------
    // Sección "Ventanas" (Aspecto.png)
    // ------------------------------------------------------------------------
    pane.append(
        &Label::builder()
            .label(t("settings_appearance.section_windows"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let win_card1 = GtkBox::builder().orientation(Orientation::Vertical).build();
    win_card1.append(&build_simple_selector_row(
        t("settings_appearance.sidebar_icon_size"),
        &[
            t("settings_appearance.size_small"),
            t("settings_appearance.size_medium"),
            t("settings_appearance.size_large"),
        ],
        prefs.borrow().sidebar_icon_size_idx,
        {
            let p = prefs.clone();
            move |idx| {
                p.borrow_mut().sidebar_icon_size_idx = idx;
                p.borrow().save();
                malus_de_ui::sidebar_style::apply_sidebar_size_index(idx);
            }
        },
    ));
    win_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let tint_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    tint_row.append(
        &Label::builder()
            .label(t("settings_appearance.tint_sidebar"))
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let tint_sw = Switch::builder()
        .active(prefs.borrow().tint_windows_with_wallpaper)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    {
        let p = prefs.clone();
        tint_sw.connect_state_set(move |_, active| {
            p.borrow_mut().tint_windows_with_wallpaper = active;
            p.borrow().save();
            crate::apply_liquid_glass_opacity_css(p.borrow().liquid_glass_opacity);
            malus_de_ui::sidebar_style::apply_sidebar_size_now();
            glib::Propagation::Proceed
        });
    }
    tint_row.append(&*tint_sw);
    win_card1.append(&tint_row);
    win_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let content_tint_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    content_tint_row.append(
        &Label::builder()
            .label(t("settings_appearance.tint_content_pane"))
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let content_tint_sw = Switch::builder()
        .active(prefs.borrow().tint_content_pane)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    {
        let p = prefs.clone();
        content_tint_sw.connect_state_set(move |_, active| {
            p.borrow_mut().tint_content_pane = active;
            p.borrow().save();
            crate::apply_liquid_glass_opacity_css(p.borrow().liquid_glass_opacity);
            malus_de_ui::sidebar_style::apply_sidebar_size_now();
            glib::Propagation::Proceed
        });
    }
    content_tint_row.append(&*content_tint_sw);
    win_card1.append(&content_tint_row);
    win_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let right_btns_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    right_btns_row.append(
        &Label::builder()
            .label(t("settings_appearance.window_buttons_right"))
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let right_btns_sw = Switch::builder()
        .active(prefs.borrow().window_buttons_right)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    {
        let p = prefs.clone();
        right_btns_sw.connect_state_set(move |_, active| {
            p.borrow_mut().window_buttons_right = active;
            p.borrow().save();
            malus_de_common::config::apply_window_buttons_layout(active);
            malus_de_ui::sidebar_style::apply_window_buttons_layout_now();
            let _ = IpcClient::send_command(IpcMessage::WindowButtonsLayoutChanged {
                right: active,
            });
            glib::Propagation::Proceed
        });
    }
    right_btns_row.append(&*right_btns_sw);
    win_card1.append(&right_btns_row);
    pane.append(&surface::section_card(&win_card1, WIFI_CARD_SQUIRCLE_RADIUS));

    // Mostrar barras de desplazamiento + Hacer clic en la barra de desplazamiento
    let win_card2 = GtkBox::builder().orientation(Orientation::Vertical).build();
    let sb_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .css_classes(["wifi-pref-row"])
        .build();
    sb_box.append(
        &Label::builder()
            .label(t("settings_appearance.show_scrollbars"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .build(),
    );
    let rb_sb0 = CheckButton::with_label(t("settings_appearance.scrollbars_auto"));
    let rb_sb1 = CheckButton::with_label(t("settings_appearance.scrollbars_scrolling"));
    let rb_sb2 = CheckButton::with_label(t("settings_appearance.scrollbars_always"));
    rb_sb1.set_group(Some(&rb_sb0));
    rb_sb2.set_group(Some(&rb_sb0));
    match prefs.borrow().show_scrollbars_idx {
        1 => rb_sb1.set_active(true),
        2 => rb_sb2.set_active(true),
        _ => rb_sb0.set_active(true),
    }
    for (idx, rb) in [(0usize, &rb_sb0), (1, &rb_sb1), (2, &rb_sb2)] {
        rb.add_css_class("macos-radio");
        let p = prefs.clone();
        rb.connect_toggled(move |b| {
            if b.is_active() {
                p.borrow_mut().show_scrollbars_idx = idx;
                p.borrow().save();
                let gs = gtk4::gio::Settings::new("org.gnome.desktop.interface");
                let _ = gs.set_boolean("overlay-scrolling", idx != 2);
            }
        });
    }
    sb_box.append(&rb_sb0);
    sb_box.append(&rb_sb1);
    sb_box.append(&rb_sb2);
    win_card2.append(&sb_box);
    win_card2.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let sc_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .css_classes(["wifi-pref-row"])
        .build();
    sc_box.append(
        &Label::builder()
            .label(t("settings_appearance.scrollbar_click"))
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    let rb_sc0 = CheckButton::with_label(t("settings_appearance.scrollbar_click_next_page"));
    let rb_sc1 = CheckButton::with_label(t("settings_appearance.scrollbar_click_spot"));
    rb_sc1.set_group(Some(&rb_sc0));
    if prefs.borrow().scrollbar_click_idx == 1 {
        rb_sc1.set_active(true);
    } else {
        rb_sc0.set_active(true);
    }
    for (idx, rb) in [(0usize, &rb_sc0), (1, &rb_sc1)] {
        rb.add_css_class("macos-radio");
        let p = prefs.clone();
        rb.connect_toggled(move |b| {
            if b.is_active() {
                p.borrow_mut().scrollbar_click_idx = idx;
                p.borrow().save();
            }
        });
    }
    sc_box.append(&rb_sc0);
    sc_box.append(&rb_sc1);
    win_card2.append(&sc_box);
    pane.append(&surface::section_card(&win_card2, WIFI_CARD_SQUIRCLE_RADIUS));

    // "Personalización", al fondo: lo que Malus DE añade (curvatura de esquinas, tema de aplicaciones,
    // puntero y superficie de escritorio), en "appearance-themes".
    let themes_nav_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let themes_nav_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .build();
    let themes_badge = badge::blue(
        30,
        "preferences-desktop-appearance-symbolic",
        16,
        WIFI_BADGE_SQUIRCLE_RADIUS,
    );
    themes_badge.set_valign(Align::Center);
    let themes_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    themes_text.append(
        &Label::builder()
            .label(t("settings_appearance.themes_title"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .build(),
    );
    themes_text.append(
        &Label::builder()
            .label(t("settings_appearance.themes_nav_subtitle"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    themes_nav_row.append(&themes_badge);
    themes_nav_row.append(&themes_text);
    themes_nav_row.append(
        &Image::builder()
            .icon_name("go-next-symbolic")
            .pixel_size(14)
            .css_classes(["net-row-chevron"])
            .valign(Align::Center)
            .build(),
    );
    let themes_nav_btn = Button::builder()
        .child(&themes_nav_row)
        .css_classes(["net-service-row"])
        .has_frame(false)
        .hexpand(true)
        .build();
    let nav_themes = navigate.clone();
    themes_nav_btn.connect_clicked(move |_| nav_themes("appearance-themes"));
    themes_nav_card.append(&themes_nav_btn);
    pane.append(&surface::section_card(
        &themes_nav_card,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    // Pie inferior: [Más en la configuración de Accesibilidad...] [?]
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(2)
        .build();
    let (a11y_wrap, a11y_btn) =
        button::pill(t("settings_appearance.more_accessibility_btn"), surface::Pill::Soft);
    let nav_a11y = navigate.clone();
    a11y_btn.connect_clicked(move |_| nav_a11y("a11y-display"));
    let (help_wrap, _) = button::help(t("settings_appearance.help_tooltip"));
    footer.append(&a11y_wrap);
    footer.append(&help_wrap);
    pane.append(&footer);

    let refresh: Rc<dyn Fn()> = {
        let sel = selected_mode;
        let prefs_c = prefs.clone();
        let upd = update_mode_thumbs;
        Rc::new(move || {
            if prefs_c.borrow().mode_idx != 2 {
                sel.set(if crate::is_dark_mode_active() { 1 } else { 0 });
            }
            upd();
        })
    };

    let ref_notify = refresh.clone();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        ref_notify();
    });

    (scrolled, refresh)
}

/// Builds a compact Apple-like slider row for screen/window squircle corner radius.
fn make_corner_radius_row(
    title: &str,
    subtitle: &str,
    initial_px: f64,
    recommended_px: f64,
    syncing: Rc<Cell<bool>>,
    on_commit: impl Fn(&mut DisplaysConfig, f64) + 'static,
) -> (GtkBox, Scale, Label) {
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

    let initial_clamped = initial_px.round().clamp(0.0, 48.0);
    let val_lbl = Label::builder()
        .label(&format!("{initial_clamped:.0} px"))
        .css_classes(["card-section-sub"])
        .width_chars(5)
        .xalign(1.0)
        .valign(Align::Center)
        .build();

    let adj = Adjustment::new(initial_clamped, 0.0, 48.0, 1.0, 4.0, 0.0);
    let slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&adj)
        .draw_value(false)
        .width_request(156)
        .css_classes(["bat-limit-slider"])
        .valign(Align::Center)
        .build();
    malus_de_ui::range::style(&slider);
    slider.add_mark(0.0, gtk4::PositionType::Bottom, Some("0 px"));
    let rec_mark = format!("{recommended_px:.0} px");
    slider.add_mark(recommended_px, gtk4::PositionType::Bottom, Some(&rec_mark));
    slider.add_mark(48.0, gtk4::PositionType::Bottom, Some("48 px"));

    let lbl_c = val_lbl.clone();
    slider.connect_value_changed(move |sc| {
        let px = sc.value().round().clamp(0.0, 48.0);
        lbl_c.set_label(&format!("{px:.0} px"));
        if syncing.get() {
            return;
        }
        let mut cfg = DisplaysConfig::load();
        on_commit(&mut cfg, px);
        let _ = cfg.save();
        let _ = IpcClient::send_command(IpcMessage::ReloadDisplaysConfig);
    });

    let controls = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .valign(Align::Center)
        .build();
    controls.append(&slider);
    controls.append(&val_lbl);

    row.append(&text_col);
    row.append(&controls);
    (row, slider, val_lbl)
}

// ============================================================================
// 2. Subsección "Personalización" ("appearance-themes") con diseño Apple-like:
//    - Curvatura de esquinas
//    - Tema de aplicaciones
//    - Tema y estilo del puntero
//    - Superficie de escritorio
// ============================================================================

fn build_appearance_themes_subpane(navigate: &Rc<dyn Fn(&str)>) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let (scrolled, pane) = make_scrolled_pane();

    // ------------------------------------------------------------------------
    // A. Curvatura de esquinas del escritorio y de las ventanas
    // ------------------------------------------------------------------------
    pane.append(
        &Label::builder()
            .label(t("settings_appearance.section_corners"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .build(),
    );
    let win_corners_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let corner_sync = Rc::new(Cell::new(false));
    let displays_cfg = DisplaysConfig::load();
    let (screen_radius_row, screen_radius_slider, screen_radius_lbl) = make_corner_radius_row(
        t("settings_appearance.screen_corner_radius"),
        t("settings_appearance.screen_corner_radius_sub"),
        displays_cfg.screen_corner_radius,
        24.0,
        corner_sync.clone(),
        |cfg, px| cfg.screen_corner_radius = px,
    );
    let (window_radius_row, window_radius_slider, window_radius_lbl) = make_corner_radius_row(
        t("settings_appearance.window_corner_radius"),
        t("settings_appearance.window_corner_radius_sub"),
        displays_cfg.window_corner_radius,
        32.0,
        corner_sync.clone(),
        |cfg, px| cfg.window_corner_radius = px,
    );
    win_corners_card.append(&screen_radius_row);
    win_corners_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    win_corners_card.append(&window_radius_row);
    pane.append(&surface::section_card(&win_corners_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ------------------------------------------------------------------------
    // B. Tema de aplicaciones (GTK3 / GTK4 / Libadwaita)
    // ------------------------------------------------------------------------
    pane.append(
        &Label::builder()
            .label(t("settings_appearance.section_app_theme"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .build(),
    );

    let gtk_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let gtk_themes = crate::get_installed_gtk_themes();
    let gtk_check_labels: Rc<RefCell<Vec<(String, Label, DrawingArea)>>> =
        Rc::new(RefCell::new(Vec::new()));

    for (idx, (theme_id, label_txt, desc_txt)) in gtk_themes.iter().enumerate() {
        if idx > 0 {
            gtk_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        let is_dark_theme = theme_id.contains("Dark");
        let thumb = DrawingArea::new();
        thumb.set_content_width(56);
        thumb.set_content_height(40);
        crate::register_accent_draw_area(&thumb);
        let t_id_draw = theme_id.clone();
        thumb.set_draw_func(move |_, cr, w, h| {
            let active = crate::get_current_gtk_theme() == t_id_draw;
            let mode = if is_dark_theme { art::Mode::Dark } else { art::Mode::Light };
            art::mode_thumbnail(cr, w as f64, h as f64, mode, active, crate::accent_color());
        });

        let text_col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(Align::Center)
            .build();
        text_col.append(
            &Label::builder()
                .label(label_txt)
                .css_classes(["wifi-row-title"])
                .xalign(0.0)
                .build(),
        );
        text_col.append(
            &Label::builder()
                .label(*desc_txt)
                .css_classes(["card-section-sub"])
                .wrap(true)
                .xalign(0.0)
                .build(),
        );

        let check_lbl = Label::builder()
            .label("")
            .css_classes(["app-theme-active-tag"])
            .valign(Align::Center)
            .build();

        let row_inner = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .build();
        row_inner.append(&thumb);
        row_inner.append(&text_col);
        row_inner.append(&check_lbl);

        let row_btn = Button::builder()
            .child(&row_inner)
            .css_classes(["net-service-row"])
            .has_frame(false)
            .hexpand(true)
            .build();

        gtk_check_labels
            .borrow_mut()
            .push((theme_id.clone(), check_lbl, thumb));
        gtk_card.append(&row_btn);
    }
    pane.append(&surface::section_card(&gtk_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ------------------------------------------------------------------------
    // B. Tema y estilo del puntero
    // ------------------------------------------------------------------------
    pane.append(
        &Label::builder()
            .label(t("settings_appearance.section_pointer_theme"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let cursor_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let cursor_themes = crate::get_installed_cursor_themes();
    let (init_cursor_theme, init_cursor_size) = crate::get_current_cursor_config();
    let state_cursor_theme = Rc::new(RefCell::new(init_cursor_theme));
    let state_cursor_size = Rc::new(Cell::new(init_cursor_size));
    let cursor_rows: Rc<RefCell<Vec<(String, Label, DrawingArea, Button)>>> =
        Rc::new(RefCell::new(Vec::new()));

    for (idx, (theme_id, label_txt, desc_txt)) in cursor_themes.iter().enumerate() {
        if idx > 0 {
            cursor_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        let is_white_variant = theme_id.contains("White") || theme_id == "Adwaita";
        let badge = DrawingArea::new();
        badge.set_content_width(34);
        badge.set_content_height(34);
        crate::register_accent_draw_area(&badge);
        let t_id_draw = theme_id.clone();
        let st_t_draw = state_cursor_theme.clone();
        badge.set_draw_func(move |_, cr, w, h| {
            draw_cursor_preview_badge(
                cr,
                w as f64,
                h as f64,
                is_white_variant,
                *st_t_draw.borrow() == t_id_draw,
            );
        });

        let text_col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(Align::Center)
            .build();
        text_col.append(
            &Label::builder()
                .label(label_txt)
                .css_classes(["wifi-row-title"])
                .xalign(0.0)
                .build(),
        );
        text_col.append(
            &Label::builder()
                .label(*desc_txt)
                .css_classes(["card-section-sub"])
                .wrap(true)
                .xalign(0.0)
                .build(),
        );

        let check_lbl = Label::builder()
            .label("")
            .css_classes(["app-theme-active-tag"])
            .valign(Align::Center)
            .build();

        let row_inner = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .build();
        row_inner.append(&badge);
        row_inner.append(&text_col);
        row_inner.append(&check_lbl);

        let row_btn = Button::builder()
            .child(&row_inner)
            .css_classes(["net-service-row"])
            .has_frame(false)
            .hexpand(true)
            .build();

        cursor_rows
            .borrow_mut()
            .push((theme_id.clone(), check_lbl, badge, row_btn.clone()));
        cursor_card.append(&row_btn);
    }

    cursor_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Selector segmentado Apple-like para Tamaño del puntero
    let size_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    size_row.append(
        &Label::builder()
            .label(t("settings_appearance.pointer_size_label"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let size_seg = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(2)
        .css_classes(["bat-segmented-track"])
        .build();
    let size_btns: Rc<RefCell<Vec<(u32, Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for (sz, txt) in [
        (24u32, t("settings_appearance.pointer_size_standard")),
        (32, t("settings_appearance.pointer_size_medium")),
        (48, t("settings_appearance.pointer_size_large")),
    ] {
        let b = Button::builder()
            .label(txt)
            .has_frame(false)
            .css_classes(["bat-seg-tab"])
            .build();
        size_seg.append(&b);
        size_btns.borrow_mut().push((sz, b));
    }
    size_row.append(&size_seg);
    cursor_card.append(&size_row);
    pane.append(&surface::section_card(&cursor_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ------------------------------------------------------------------------
    // C. Superficie de escritorio (Archivos, Pilas, Cuadrícula y Fondo)
    // ------------------------------------------------------------------------
    pane.append(
        &Label::builder()
            .label(t("settings_appearance.section_desktop_surface"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let desk_cfg = DesktopIconsConfig::load();
    let desk_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    desk_card.append(&apple_switch_row(
        t("settings_appearance.show_desktop_files"),
        Some(t("settings_appearance.show_desktop_files_sub")),
        desk_cfg.show_icons,
        |active| {
            let mut cfg = DesktopIconsConfig::load();
            cfg.show_icons = active;
            let _ = cfg.save();
        },
    ));
    desk_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    desk_card.append(&apple_switch_row(
        t("settings_appearance.use_desktop_stacks"),
        Some(t("settings_appearance.use_desktop_stacks_sub")),
        desk_cfg.use_stacks,
        |active| {
            let mut cfg = DesktopIconsConfig::load();
            cfg.use_stacks = active;
            let _ = cfg.save();
        },
    ));
    desk_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    desk_card.append(&apple_switch_row(
        t("settings_appearance.snap_to_grid"),
        Some(t("settings_appearance.snap_to_grid_sub")),
        desk_cfg.snap_to_grid,
        |active| {
            let mut cfg = DesktopIconsConfig::load();
            cfg.snap_to_grid = active;
            let _ = cfg.save();
        },
    ));
    desk_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    desk_card.append(&build_simple_selector_row(
        t("settings_appearance.grid_alignment"),
        &[
            t("settings_appearance.grid_align_right"),
            t("settings_appearance.grid_align_left"),
        ],
        if desk_cfg.align_left { 1 } else { 0 },
        |idx| {
            let mut cfg = DesktopIconsConfig::load();
            cfg.align_left = idx == 1;
            let _ = cfg.save();
        },
    ));
    desk_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let icon_sz_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let icon_sz_lbl = Label::builder()
        .label(&tf(
            "settings_appearance.desktop_icon_size",
            &[("px", &desk_cfg.clamped_icon_size().to_string())],
        ))
        .css_classes(["wifi-row-title"])
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let icon_sz_adj = Adjustment::new(
        desk_cfg.clamped_icon_size() as f64,
        32.0,
        96.0,
        4.0,
        4.0,
        0.0,
    );
    let icon_sz_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&icon_sz_adj)
        .draw_value(false)
        .width_request(156)
        .css_classes(["bat-limit-slider"])
        .valign(Align::Center)
        .build();
    malus_de_ui::range::style(&icon_sz_slider);
    icon_sz_slider.add_mark(32.0, gtk4::PositionType::Bottom, Some("32 px"));
    icon_sz_slider.add_mark(64.0, gtk4::PositionType::Bottom, Some("64 px"));
    icon_sz_slider.add_mark(96.0, gtk4::PositionType::Bottom, Some("96 px"));
    {
        let lbl_c = icon_sz_lbl.clone();
        icon_sz_slider.connect_value_changed(move |sc| {
            let val = sc.value().round() as u32;
            lbl_c.set_label(&tf(
                "settings_appearance.desktop_icon_size",
                &[("px", &val.to_string())],
            ));
            let mut cfg = DesktopIconsConfig::load();
            cfg.icon_size = val;
            let _ = cfg.save();
        });
    }
    icon_sz_row.append(&icon_sz_lbl);
    icon_sz_row.append(&icon_sz_slider);
    desk_card.append(&icon_sz_row);
    desk_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let wp_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let wp_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .build();
    wp_col.append(
        &Label::builder()
            .label(t("settings_appearance.desktop_wallpaper"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .build(),
    );
    wp_col.append(
        &Label::builder()
            .label(t("settings_appearance.desktop_wallpaper_sub"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    let (wp_btn_wrap, wp_btn) =
        button::pill(t("settings_appearance.wallpaper_btn"), surface::Pill::Soft);
    let nav_wp = navigate.clone();
    wp_btn.connect_clicked(move |_| nav_wp("wallpaper"));
    wp_row.append(&wp_col);
    wp_row.append(&wp_btn_wrap);
    desk_card.append(&wp_row);

    pane.append(&surface::section_card(&desk_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Sincronización reactiva de selección de temas GTK y cursores
    let refresh_themes: Rc<dyn Fn()> = {
        let c_sync = corner_sync;
        let s_sld = screen_radius_slider;
        let s_lbl = screen_radius_lbl;
        let w_sld = window_radius_slider;
        let w_lbl = window_radius_lbl;
        let gtk_c = gtk_check_labels.clone();
        let cur_c = cursor_rows.clone();
        let sz_c = size_btns.clone();
        let st_t = state_cursor_theme.clone();
        let st_s = state_cursor_size.clone();
        Rc::new(move || {
            let dcfg = DisplaysConfig::load();
            let s_px = dcfg.screen_corner_radius.round().clamp(0.0, 48.0);
            let w_px = dcfg.window_corner_radius.round().clamp(0.0, 48.0);
            c_sync.set(true);
            s_sld.set_value(s_px);
            s_lbl.set_label(&format!("{s_px:.0} px"));
            w_sld.set_value(w_px);
            w_lbl.set_label(&format!("{w_px:.0} px"));
            c_sync.set(false);

            let cur_gtk = crate::get_current_gtk_theme();
            for (id, lbl, area) in gtk_c.borrow().iter() {
                lbl.set_label(if id == &cur_gtk {
                    t("settings_appearance.active_tag")
                } else {
                    ""
                });
                area.queue_draw();
            }

            let (cur_theme, cur_size) = crate::get_current_cursor_config();
            *st_t.borrow_mut() = cur_theme.clone();
            st_s.set(cur_size);
            for (id, lbl, area, _) in cur_c.borrow().iter() {
                lbl.set_label(if id == &cur_theme {
                    t("settings_appearance.active_tag")
                } else {
                    ""
                });
                area.queue_draw();
            }
            for (sz, btn) in sz_c.borrow().iter() {
                if *sz == cur_size {
                    btn.add_css_class("bat-seg-tab-active");
                } else {
                    btn.remove_css_class("bat-seg-tab-active");
                }
            }
        })
    };

    // Conectar clics de filas de tema GTK
    {
        let gtk_list = crate::get_installed_gtk_themes();
        let mut child = gtk_card.first_child();
        let mut idx = 0;
        while let Some(w) = child {
            if let Ok(btn) = w.clone().downcast::<Button>() {
                if let Some((t_id, _, _)) = gtk_list.get(idx) {
                    let target = t_id.clone();
                    let rf = refresh_themes.clone();
                    btn.connect_clicked(move |_| {
                        crate::set_gtk_theme(&target);
                        rf();
                    });
                }
                idx += 1;
            }
            child = w.next_sibling();
        }
    }

    // Conectar clics de filas de tema de cursor
    for (t_id, _, _, btn) in cursor_rows.borrow().iter() {
        let target = t_id.clone();
        let st_s = state_cursor_size.clone();
        let rf = refresh_themes.clone();
        btn.connect_clicked(move |_| {
            crate::set_cursor_theme_and_size(&target, st_s.get());
            rf();
        });
    }

    // Conectar clics de tamaño de cursor
    for (sz, btn) in size_btns.borrow().iter() {
        let target_sz = *sz;
        let st_t = state_cursor_theme.clone();
        let rf = refresh_themes.clone();
        btn.connect_clicked(move |_| {
            let cur_t = st_t.borrow().clone();
            crate::set_cursor_theme_and_size(&cur_t, target_sz);
            rf();
        });
    }

    refresh_themes();
    (scrolled, refresh_themes)
}

// ============================================================================
// Primitivas Cairo de previsualización (Aspecto.png y Temas)
// ============================================================================

const ASPECTO_LIQUID_GLASS_WEBP: &[u8] =
    include_bytes!("../../../assets/screenshots/aspecto-liquid-glass.webp");
fn load_pixbuf_from_bytes(bytes: &[u8], image_type: &str) -> Option<gdk_pixbuf::Pixbuf> {
    let loader = gdk_pixbuf::PixbufLoader::with_type(image_type).ok()?;
    loader.write(bytes).ok()?;
    loader.close().ok()?;
    loader.pixbuf()
}

fn with_liquid_glass_bg_pixbuf<F: FnOnce(&gdk_pixbuf::Pixbuf)>(f: F) -> bool {
    thread_local! {
        static BG_PIXBUF: RefCell<Option<gdk_pixbuf::Pixbuf>> = const { RefCell::new(None) };
    }
    BG_PIXBUF.with(|cell| {
        let mut opt = cell.borrow_mut();
        if opt.is_none() {
            *opt = load_pixbuf_from_bytes(ASPECTO_LIQUID_GLASS_WEBP, "webp");
        }
        if let Some(pb) = opt.as_ref() {
            f(pb);
            true
        } else {
            false
        }
    })
}

fn load_malus_symbolic_pixbuf(icon_name: &str, px_size: i32) -> Option<gtk4::gdk_pixbuf::Pixbuf> {
    let file = format!("Malus/actions/symbolic/{icon_name}.svg");
    let raw = std::fs::read_to_string(std::path::Path::new("/usr/share/icons").join(&file))
        .or_else(|_| {
            std::fs::read_to_string(malus_de_common::paths::data_dir().join("icons").join(&file))
        })
        .ok()?;
    let tinted = raw
        .replace("currentColor", "#1f2128")
        .replace("#363636", "#1f2128");
    let loader = gtk4::gdk_pixbuf::PixbufLoader::with_type("svg").ok()?;
    loader.set_size(px_size, px_size);
    loader.write(tinted.as_bytes()).ok()?;
    loader.close().ok()?;
    loader.pixbuf()
}

fn paint_malus_symbolic_glyph(
    cr: &gtk4::cairo::Context,
    icon_name: &str,
    x: f64,
    y: f64,
    size: f64,
) {
    thread_local! {
        static CACHE: std::cell::RefCell<std::collections::HashMap<(&'static str, i32), Option<gtk4::gdk_pixbuf::Pixbuf>>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let key_name: &'static str = match icon_name {
        "share-symbolic" => "share-symbolic",
        "view-more-symbolic" => "view-more-symbolic",
        "edit-copy-symbolic" => "edit-copy-symbolic",
        "search-symbolic" => "search-symbolic",
        _ => return,
    };
    let render_px = ((size * 2.0).round() as i32).max(16);
    CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        let pb_opt = map
            .entry((key_name, render_px))
            .or_insert_with(|| load_malus_symbolic_pixbuf(key_name, render_px));
        if let Some(pb) = pb_opt {
            let sw = pb.width() as f64;
            let sh = pb.height() as f64;
            if sw > 0.0 && sh > 0.0 {
                // El dibujo solo da la forma; el color es el que ya tenga puesto `cr`.
                let ink = cr.source();
                let _ = cr.save();
                cr.push_group();
                cr.translate(x, y);
                cr.scale(size / sw, size / sh);
                cr.set_source_pixbuf(pb, 0.0, 0.0);
                cr.source().set_filter(gtk4::cairo::Filter::Bilinear);
                let _ = cr.paint();
                if let Ok(shape) = cr.pop_group() {
                    let _ = cr.set_source(&ink);
                    let _ = cr.mask(&shape);
                }
                let _ = cr.restore();
                let _ = cr.set_source(&ink);
            }
        }
    });
}

fn draw_liquid_glass_article_content(
    cr: &gtk4::cairo::Context,
    w: f64,
    scroll_y: f64,
    dark: bool,
) {
    // Fondo papel del artículo de prueba
    let paper = if dark { (0.115, 0.118, 0.130) } else { (0.968, 0.970, 0.982) };
    cr.set_source_rgb(paper.0, paper.1, paper.2);
    let _ = cr.paint();

    let hero_h = 132.0_f64;
    let clamped_scroll = scroll_y.clamp(0.0, 128.0);

    let _ = cr.save();
    cr.translate(0.0, -clamped_scroll);

    // Cabecera fotográfica del artículo (ocupa la mayor parte de la vista inicial)
    let _ = cr.save();
    cr.rectangle(0.0, 0.0, w, hero_h);
    cr.clip();
    let painted_bg = with_liquid_glass_bg_pixbuf(|pb| {
        let sw = pb.width() as f64;
        let sh = pb.height() as f64;
        if sw > 0.0 && sh > 0.0 {
            let scale = (w / sw).max(hero_h / sh);
            let dx = (w - sw * scale) * 0.5;
            let dy = (hero_h - sh * scale) * 0.5;
            let _ = cr.save();
            cr.translate(dx, dy);
            cr.scale(scale, scale);
            cr.set_source_pixbuf(pb, 0.0, 0.0);
            cr.source().set_filter(gtk4::cairo::Filter::Bilinear);
            let _ = cr.paint();
            let _ = cr.restore();
        }
    });

    if !painted_bg {
        let sky = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, hero_h);
        sky.add_color_stop_rgb(0.0, 0.48, 0.69, 0.93);
        sky.add_color_stop_rgb(1.0, 0.78, 0.87, 0.96);
        let _ = cr.set_source(&sky);
        cr.rectangle(0.0, 0.0, w, hero_h);
        let _ = cr.fill();

        cr.set_source_rgb(0.20, 0.38, 0.16);
        cr.arc(w * 0.22, hero_h * 0.78, 48.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        cr.set_source_rgb(0.84, 0.86, 0.88);
        cr.arc(w * 0.92, hero_h * 0.72, 62.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
    let _ = cr.restore();

    // Línea divisoria entre imagen y artículo
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.07);
    cr.rectangle(0.0, hero_h, w, 1.0);
    let _ = cr.fill();

    // Titular y reseña ampliados sobre Malus DE
    // Tinta del titular, del subtítulo y del texto.
    let ink = |light: f64, night: f64, a: f64| {
        let v = if dark { night } else { light };
        cr.set_source_rgba(v, v, v + 0.02, a);
    };
    ink(0.09, 0.95, 0.95);
    cr.select_font_face(
        "Sans",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Bold,
    );
    cr.set_font_size(14.5);
    cr.move_to(14.0, hero_h + 21.5);
    let _ = cr.show_text(t("settings_appearance.preview_title"));

    ink(0.40, 0.66, 0.92);
    cr.select_font_face(
        "Sans",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Normal,
    );
    cr.set_font_size(9.8);
    cr.move_to(14.0, hero_h + 38.5);
    let _ = cr.show_text(t("settings_appearance.preview_subtitle"));

    ink(0.17, 0.84, 0.92);
    cr.set_font_size(10.4);
    let review_lines_1 = [
        t("settings_appearance.preview_p1_line1"),
        t("settings_appearance.preview_p1_line2"),
        t("settings_appearance.preview_p1_line3"),
    ];
    for (i, line) in review_lines_1.iter().enumerate() {
        cr.move_to(14.0, hero_h + 57.5 + (i as f64) * 14.5);
        let _ = cr.show_text(line);
    }

    let review_lines_2 = [
        t("settings_appearance.preview_p2_line1"),
        t("settings_appearance.preview_p2_line2"),
        t("settings_appearance.preview_p2_line3"),
    ];
    for (i, line) in review_lines_2.iter().enumerate() {
        cr.move_to(14.0, hero_h + 109.0 + (i as f64) * 14.5);
        let _ = cr.show_text(line);
    }

    let _ = cr.restore();
}

fn box_blur_argb_strip(
    src: &mut gtk4::cairo::ImageSurface,
    strip_h: i32,
    radius: usize,
) -> Option<gtk4::cairo::ImageSurface> {
    src.flush();
    let w = src.width();
    let h = strip_h.min(src.height());
    if w <= 0 || h <= 0 || radius == 0 {
        return None;
    }
    let src_stride = src.stride() as usize;
    let src_data = src.data().ok()?;

    let mut dst = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, w, h).ok()?;
    let dst_stride = dst.stride() as usize;
    let uw = w as usize;
    let uh = h as usize;
    let mut buf_a = vec![0u32; uw * uh];
    let mut buf_b = vec![0u32; uw * uh];

    for y in 0..uh {
        let row = &src_data[y * src_stride..y * src_stride + uw * 4];
        for x in 0..uw {
            let p = &row[x * 4..x * 4 + 4];
            buf_a[y * uw + x] = u32::from_ne_bytes([p[0], p[1], p[2], p[3]]);
        }
    }
    drop(src_data);

    let win = (radius * 2 + 1) as u32;
    for _pass in 0..3 {
        // Pasada horizontal
        for y in 0..uh {
            let row_off = y * uw;
            let mut s0 = 0u32;
            let mut s1 = 0u32;
            let mut s2 = 0u32;
            let mut s3 = 0u32;
            for d in -(radius as isize)..=(radius as isize) {
                let sx = d.clamp(0, (uw - 1) as isize) as usize;
                let px = buf_a[row_off + sx].to_ne_bytes();
                s0 += px[0] as u32;
                s1 += px[1] as u32;
                s2 += px[2] as u32;
                s3 += px[3] as u32;
            }
            for x in 0..uw {
                buf_b[row_off + x] = u32::from_ne_bytes([
                    (s0 / win) as u8,
                    (s1 / win) as u8,
                    (s2 / win) as u8,
                    (s3 / win) as u8,
                ]);
                let rem_x = (x as isize - radius as isize).max(0) as usize;
                let add_x = (x + radius + 1).min(uw - 1);
                let pr = buf_a[row_off + rem_x].to_ne_bytes();
                let pa = buf_a[row_off + add_x].to_ne_bytes();
                s0 = s0 + pa[0] as u32 - pr[0] as u32;
                s1 = s1 + pa[1] as u32 - pr[1] as u32;
                s2 = s2 + pa[2] as u32 - pr[2] as u32;
                s3 = s3 + pa[3] as u32 - pr[3] as u32;
            }
        }
        // Pasada vertical
        for x in 0..uw {
            let mut s0 = 0u32;
            let mut s1 = 0u32;
            let mut s2 = 0u32;
            let mut s3 = 0u32;
            for d in -(radius as isize)..=(radius as isize) {
                let sy = d.clamp(0, (uh - 1) as isize) as usize;
                let px = buf_b[sy * uw + x].to_ne_bytes();
                s0 += px[0] as u32;
                s1 += px[1] as u32;
                s2 += px[2] as u32;
                s3 += px[3] as u32;
            }
            for y in 0..uh {
                buf_a[y * uw + x] = u32::from_ne_bytes([
                    (s0 / win) as u8,
                    (s1 / win) as u8,
                    (s2 / win) as u8,
                    (s3 / win) as u8,
                ]);
                let rem_y = (y as isize - radius as isize).max(0) as usize;
                let add_y = (y + radius + 1).min(uh - 1);
                let pr = buf_b[rem_y * uw + x].to_ne_bytes();
                let pa = buf_b[add_y * uw + x].to_ne_bytes();
                s0 = s0 + pa[0] as u32 - pr[0] as u32;
                s1 = s1 + pa[1] as u32 - pr[1] as u32;
                s2 = s2 + pa[2] as u32 - pr[2] as u32;
                s3 = s3 + pa[3] as u32 - pr[3] as u32;
            }
        }
    }

    {
        let mut dst_data = dst.data().ok()?;
        for y in 0..uh {
            let row = &mut dst_data[y * dst_stride..y * dst_stride + uw * 4];
            for x in 0..uw {
                let bytes = buf_a[y * uw + x].to_ne_bytes();
                row[x * 4..x * 4 + 4].copy_from_slice(&bytes);
            }
        }
    }
    dst.mark_dirty();
    Some(dst)
}

/// Tonos del cristal de la vista previa en claro y en oscuro (grises).
struct Tone {
    body: f64,
    ink: f64,
    edge: f64,
    /// Fuerza del brillo del filo.
    shine: f64,
}

impl Tone {
    fn of(dark: bool) -> Self {
        if dark {
            Self { body: 0.13, ink: 0.97, edge: 1.0, shine: 0.45 }
        } else {
            Self { body: 0.97, ink: 0.10, edge: 0.0, shine: 1.0 }
        }
    }
}

fn draw_liquid_glass_preview(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    glass_opacity: f64,
    scroll_y: f64,
    reduce_transparency: bool,
    dark: bool,
) {
    let _ = cr.save();
    crate::squircle_path(cr, w, h, 20.0);
    cr.clip();

    // Renderizamos el artículo a 2x en una superficie intermedia para aplicar blur real bajo las píldoras
    let scale = 2.0_f64;
    let sw = (w * scale).round().max(1.0) as i32;
    let sh = (h * scale).round().max(1.0) as i32;
    let mut blurred_strip: Option<gtk4::cairo::ImageSurface> = None;

    if let Ok(mut article_surface) =
        gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, sw, sh)
    {
        if let Ok(acr) = gtk4::cairo::Context::new(&article_surface) {
            acr.scale(scale, scale);
            draw_liquid_glass_article_content(&acr, w, scroll_y, dark);
        }
        let _ = cr.save();
        cr.scale(1.0 / scale, 1.0 / scale);
        let _ = cr.set_source_surface(&article_surface, 0.0, 0.0);
        cr.source().set_filter(gtk4::cairo::Filter::Bilinear);
        let _ = cr.paint();
        let _ = cr.restore();

        if !reduce_transparency {
            // Con más opacidad, el cristal difumina más.
            let blur = (2.0 + 10.0 * (glass_opacity.clamp(0.15, 0.95) - 0.15) / 0.8).round() as usize;
            blurred_strip = box_blur_argb_strip(&mut article_surface, (48.0 * scale) as i32, blur as _);
        }
    } else {
        draw_liquid_glass_article_content(cr, w, scroll_y, dark);
    }

    // Cápsulas de cristal fijas: lo de detrás, difuminado y curvado en el filo, con un velo que se
    // cierra al subir la opacidad.
    let glass = Tone::of(dark);
    let veil = if reduce_transparency { 0.98 } else { (0.10 + (glass_opacity.clamp(0.15, 0.95) - 0.15) * 0.92).min(0.84) };
    for (idx, (px, pw)) in [(8.0_f64, 68.0_f64), (83.0, 34.0), (124.0, w - 132.0)].into_iter().enumerate() {
        const PILL_Y: f64 = 8.0;
        const PILL_H: f64 = 34.0;
        let pill = malus_de_ui::lens::Rect::new(px, PILL_Y, pw, PILL_H);
        let path = |inset: f64| pill.inset(inset).capsule(cr);
        // Sombra corta alrededor.
        for i in 0..4 {
            let k = 0.5 + i as f64;
            let halo = pill.inset(-k);
            malus_de_ui::lens::Rect { y: halo.y + 1.0, ..halo }.capsule(cr);
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.022);
            let _ = cr.fill();
        }
        if let Some(ref behind) = blurred_strip {
            malus_de_ui::lens::refract(cr, pill, scale, 9.0, 8.0, 1.0, |c| {
                c.scale(1.0 / scale, 1.0 / scale);
                if c.set_source_surface(behind, 0.0, 0.0).is_ok() {
                    let _ = c.paint();
                }
            });
        }
        path(0.0);
        cr.set_source_rgba(glass.body, glass.body, glass.body + 0.01, veil);
        let _ = cr.fill();
        if !reduce_transparency {
            let shine = gtk4::cairo::LinearGradient::new(0.0, PILL_Y, 0.0, PILL_Y + PILL_H);
            for (stop, a) in [(0.0, 0.75), (0.5, 0.12), (1.0, 0.50)] {
                shine.add_color_stop_rgba(stop, 1.0, 1.0, 1.0, a * glass.shine);
            }
            path(1.0);
            let _ = cr.set_source(&shine);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        }
        path(0.5);
        cr.set_source_rgba(glass.edge, glass.edge, glass.edge, 0.16);
        cr.set_line_width(0.75);
        let _ = cr.stroke();

        const GLYPH: f64 = 15.0;
        let gy = PILL_Y + (PILL_H - GLYPH) / 2.0;
        cr.set_source_rgba(glass.ink, glass.ink, glass.ink, 0.90);
        match idx {
            0 => {
                paint_malus_symbolic_glyph(cr, "share-symbolic", px + 12.0, gy, GLYPH);
                paint_malus_symbolic_glyph(cr, "view-more-symbolic", px + 41.0, gy, GLYPH);
            }
            1 => paint_malus_symbolic_glyph(cr, "edit-copy-symbolic", px + (pw - GLYPH) / 2.0, gy, GLYPH),
            _ => {
                paint_malus_symbolic_glyph(cr, "search-symbolic", px + 11.0, gy, GLYPH - 1.0);
                cr.select_font_face(
                    "Sans",
                    gtk4::cairo::FontSlant::Normal,
                    gtk4::cairo::FontWeight::Normal,
                );
                cr.set_font_size(12.5);
                cr.set_source_rgba(glass.ink, glass.ink, glass.ink, 0.58);
                cr.move_to(px + 32.0, PILL_Y + PILL_H / 2.0 + 4.5);
                let _ = cr.show_text(t("settings_appearance.preview_search"));
            }
        }
    }

    // Borde exterior sutil del contenedor del artículo
    cr.reset_clip();
    let _ = cr.save();
    cr.translate(0.5, 0.5);
    crate::squircle_path(cr, w - 1.0, h - 1.0, 19.5);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.09);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    let _ = cr.restore();

    let _ = cr.restore();
}

/// Separación entre los centros de dos muestras de color; cada una, con sitio para su anillo.
const SWATCH_PITCH: i32 = 32;
/// Radio de una muestra de color.
const SWATCH_RADIUS: f64 = 11.5;

/// Centra el nombre del color bajo su muestra, sin salirse de la fila.
fn place_accent_caption(caption: &Label, idx: usize) {
    let (_, width, _, _) = caption.measure(Orientation::Horizontal, -1);
    let width = width - caption.margin_start();
    let row = SWATCH_PITCH * (CUSTOM_ACCENT_COLOR_IDX as i32 + 1);
    let center = SWATCH_PITCH * idx as i32 + SWATCH_PITCH / 2;
    caption.set_margin_start((center - width / 2).clamp(0, (row - width).max(0)));
}

fn draw_accent_swatch(cr: &gtk4::cairo::Context, w: f64, h: f64, idx: usize, selected: bool) {
    let (cx, cy) = (w * 0.5, h * 0.5);
    if idx == 0 {
        // Rueda de color continua.
        const SLICES: usize = 60;
        let step = std::f64::consts::TAU / SLICES as f64;
        for i in 0..SLICES {
            let (r, g, b) = wheel_color(i as f64 / SLICES as f64);
            cr.set_source_rgb(r, g, b);
            cr.move_to(cx, cy);
            // Se solapan un poco para que no se vean las juntas.
            let from = i as f64 * step - std::f64::consts::FRAC_PI_2;
            cr.arc(cx, cy, SWATCH_RADIUS, from, from + step * 1.4);
            cr.close_path();
            let _ = cr.fill();
        }
    } else {
        let (r, g, b) = ACCENT_COLORS[idx].1;
        cr.set_source_rgb(r, g, b);
        cr.arc(cx, cy, SWATCH_RADIUS, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
    draw_swatch_edge(cr, cx, cy, selected, crate::accent_color());
}

/// Color de la rueda multicolor a `t` vueltas (0..1) desde arriba, en el sentido del reloj.
fn wheel_color(t: f64) -> (f64, f64, f64) {
    const STOPS: [(f64, f64, f64); 7] = [
        (0.74, 0.20, 0.80),
        (0.98, 0.20, 0.42),
        (0.98, 0.45, 0.13),
        (0.93, 0.74, 0.12),
        (0.36, 0.74, 0.30),
        (0.05, 0.60, 0.86),
        (0.36, 0.30, 0.90),
    ];
    let at = t.rem_euclid(1.0) * STOPS.len() as f64;
    let (a, b) = (STOPS[at as usize % STOPS.len()], STOPS[(at as usize + 1) % STOPS.len()]);
    let k = at.fract();
    (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k, a.2 + (b.2 - a.2) * k)
}

/// Filo de una muestra de color: el anillo de la elegida, separado por un aro claro, o una línea
/// tenue.
fn draw_swatch_edge(cr: &gtk4::cairo::Context, cx: f64, cy: f64, selected: bool, ring: (f64, f64, f64)) {
    if selected {
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_line_width(1.5);
        cr.arc(cx, cy, SWATCH_RADIUS + 0.75, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
        cr.set_source_rgb(ring.0, ring.1, ring.2);
        cr.set_line_width(2.5);
        cr.arc(cx, cy, SWATCH_RADIUS + 2.75, 0.0, std::f64::consts::TAU);
    } else {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.12);
        cr.set_line_width(1.0);
        cr.arc(cx, cy, SWATCH_RADIUS - 0.5, 0.0, std::f64::consts::TAU);
    }
    let _ = cr.stroke();
}

fn draw_custom_accent_swatch(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    (r, g, b): (f64, f64, f64),
    selected: bool,
) {
    let (cx, cy) = (w * 0.5, h * 0.5);
    cr.set_source_rgb(r, g, b);
    cr.arc(cx, cy, SWATCH_RADIUS, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();

    // Un «+» con contraste, para distinguir el selector personalizado.
    if 0.299 * r + 0.587 * g + 0.114 * b > 0.68 {
        cr.set_source_rgba(0.10, 0.10, 0.12, 0.85);
    } else {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
    }
    cr.set_line_width(1.5);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    let arm = 4.0;
    cr.move_to(cx - arm, cy);
    cr.line_to(cx + arm, cy);
    cr.move_to(cx, cy - arm);
    cr.line_to(cx, cy + arm);
    let _ = cr.stroke();
    draw_swatch_edge(cr, cx, cy, selected, (r, g, b));
}

/// Icono de un extremo del rango de Liquid Glass.
fn glass_amount_icon(solid: bool) -> DrawingArea {
    let area = DrawingArea::builder().content_width(18).content_height(15).valign(Align::Center).build();
    area.set_draw_func(move |area, cr, w, h| {
        let fg = area.color();
        let fg = (fg.red() as f64, fg.green() as f64, fg.blue() as f64);
        art::glass_amount_icon(cr, w as f64, h as f64, fg, solid);
    });
    area
}

fn draw_cursor_preview_badge(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    white_fill: bool,
    active: bool,
) {
    let _ = cr.save();
    cr.translate(1.0, 1.0);
    crate::squircle_path(cr, w - 2.0, h - 2.0, 10.0);
    if active {
        let (r, g, b) = crate::accent_color();
        cr.set_source_rgba(r, g, b, 0.16);
    } else {
        cr.set_source_rgba(0.5, 0.5, 0.55, 0.12);
    }
    let _ = cr.fill_preserve();
    if active {
        let (r, g, b) = crate::accent_color();
        cr.set_source_rgb(r, g, b);
        cr.set_line_width(1.6);
    } else {
        cr.set_source_rgba(0.5, 0.5, 0.55, 0.25);
        cr.set_line_width(1.0);
    }
    let _ = cr.stroke();

    // Silueta de puntero estilo macOS
    cr.move_to(11.0, 7.0);
    cr.line_to(11.0, 23.0);
    cr.line_to(15.2, 19.2);
    cr.line_to(18.0, 25.0);
    cr.line_to(20.2, 24.0);
    cr.line_to(17.4, 18.2);
    cr.line_to(22.5, 18.2);
    cr.close_path();

    if white_fill {
        cr.set_source_rgb(0.97, 0.97, 0.99);
        let _ = cr.fill_preserve();
        cr.set_source_rgb(0.15, 0.16, 0.18);
    } else {
        cr.set_source_rgb(0.10, 0.11, 0.13);
        let _ = cr.fill_preserve();
        cr.set_source_rgb(1.0, 1.0, 1.0);
    }
    cr.set_line_width(1.3);
    let _ = cr.stroke();
    let _ = cr.restore();
}

// ============================================================================
// Constructores Apple-like reutilizables
// ============================================================================

fn apple_switch_row<F: Fn(bool) + 'static>(
    title: &str,
    subtitle: Option<&str>,
    initial: bool,
    on_toggle: F,
) -> GtkBox {
    switch_row(title, subtitle, initial, on_toggle).0
}

/// Como [`apple_switch_row`], con el interruptor para poder cambiarlo desde fuera.
fn switch_row<F: Fn(bool) + 'static>(
    title: &str,
    subtitle: Option<&str>,
    initial: bool,
    on_toggle: F,
) -> (GtkBox, Switch) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    col.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    if let Some(sub) = subtitle {
        col.append(
            &Label::builder()
                .label(sub)
                .css_classes(["card-section-sub"])
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
    }
    let sw = Switch::builder()
        .active(initial)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    sw.connect_state_set(move |_, active| {
        on_toggle(active);
        glib::Propagation::Proceed
    });
    row.append(&col);
    row.append(&*sw);
    (row, sw)
}

/// Punto de color delante del valor de un selector.
#[derive(Clone, Copy)]
enum Dot {
    Solid((f64, f64, f64)),
    /// Degradado de izquierda a derecha: el color automático del resaltado.
    Blend((f64, f64, f64), (f64, f64, f64)),
}

fn build_color_dot_selector_row(
    title: &str,
    options: &[&str],
    initial_idx: usize,
    dot_color: impl Fn(usize) -> Dot + 'static,
    on_select: impl Fn(usize) + 'static,
) -> GtkBox {
    let select = Select::new(options, initial_idx.min(options.len().saturating_sub(1)) as u32);
    let dot = DrawingArea::builder().content_width(16).content_height(16).valign(Align::Center).build();
    crate::register_accent_draw_area(&dot);
    let current = Rc::downgrade(&select);
    dot.set_draw_func(move |_, cr, w, h| {
        let Some(select) = current.upgrade() else { return };
        let (cx, cy) = (w as f64 * 0.5, h as f64 * 0.5);
        cr.arc(cx, cy, cx.min(cy), 0.0, std::f64::consts::TAU);
        match dot_color(select.selected() as usize) {
            Dot::Solid((r, g, b)) => cr.set_source_rgb(r, g, b),
            Dot::Blend(a, b) => {
                let blend = gtk4::cairo::LinearGradient::new(0.0, 0.0, w as f64, 0.0);
                blend.add_color_stop_rgb(0.0, a.0, a.1, a.2);
                blend.add_color_stop_rgb(1.0, b.0, b.1, b.2);
                let _ = cr.set_source(&blend);
            }
        }
        let _ = cr.fill();
    });
    select.prepend(&dot);
    select.connect_changed(move |idx| {
        on_select(idx as usize);
        dot.queue_draw();
    });
    selector_row(title, select.widget())
}

fn build_simple_selector_row(
    title: &str,
    options: &[&str],
    initial_idx: usize,
    on_select: impl Fn(usize) + 'static,
) -> GtkBox {
    let (button, _) = crate::select_row::compact(options, initial_idx, on_select);
    selector_row(title, &button)
}

fn selector_row(title: &str, select: &Button) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    row.append(select);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_appearance_and_themes_subpanels() {
        malus_de_common::i18n::set_language(malus_de_common::i18n::Language::Es);
        assert!(is_appearance_subpanel("appearance"));
        assert!(is_appearance_subpanel("appearance-themes"));
        assert!(!is_appearance_subpanel("wifi"));
        assert_eq!(appearance_subpanel_title("appearance"), Some("Aspecto"));
        assert_eq!(
            appearance_subpanel_title("appearance-themes"),
            Some("Personalización")
        );
        assert_eq!(ACCENT_COLORS.len(), 9);
    }
}
