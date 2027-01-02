use malus_de_ui::{button, list, popover, surface};
use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Image, Label, Orientation, Popover, PolicyType,
    Scale, ScrolledWindow,
};
use malus_de_common::config::{
    connector_has_hardware_backlight, default_bundled_wallpaper_path, is_dark_mode_active,
    is_builtin_connector_name, panel_brightness_min_pct, read_sysfs_backlight_pct, DisplayModeConfig,
    DisplayOutputConfig, DisplaysConfig, TvChoice, VrrMode, WallpaperConfig, WallpaperMode, SOFTWARE_BRIGHTNESS_MIN,
};
use malus_de_common::edid::Edid;
use malus_de_common::light_sensor::LightSensor;
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_common::night_shift::NightShiftConfig;
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::displays_scale;
use crate::displays_stage::Stage;
use crate::general_pane::make_pending_badge;
use crate::wifi_pane::{WIFI_CARD_SQUIRCLE_RADIUS};

/// Los giros que se ofrecen, en grados.
const ROTATIONS: [u16; 4] = [0, 90, 180, 270];
const TV_CHOICES: [TvChoice; 3] = [TvChoice::Ask, TvChoice::Mirror, TvChoice::Extend];
/// Lo que se espera a que alguien confirme un cambio que puede dejar la pantalla en negro.
const CONFIRM_SECONDS: u32 = 15;

pub(crate) fn save_displays_and_reload(cfg: &DisplaysConfig) {
    let _ = cfg.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadDisplaysConfig);
}

/// El brillo automático cambia la retroiluminación sin escribir en monitors.toml.
/// Solo las acciones del usuario deben volver a mandar un nivel al panel.
fn bind_brightness(
    slider: &Scale,
    panel_minimum: f64,
    read_panel: impl Fn() -> Option<f64> + 'static,
    write: impl Fn(f64) + 'static,
) -> impl Fn(Option<&DisplayOutputConfig>) + 'static {
    const INTERVAL: Duration = Duration::from_millis(250);
    let hardware = Rc::new(Cell::new(false));
    let last_edit = Rc::new(Cell::new(None));
    let handler = slider.connect_value_changed({
        let last_edit = last_edit.clone();
        let hardware = hardware.clone();
        move |slider| {
            last_edit.set(hardware.get().then(Instant::now));
            write(slider.value());
        }
    });
    let sync = Rc::new({
        let hardware = hardware.clone();
        move |slider: &Scale, fallback: Option<f64>| {
            let level = if hardware.get() {
                // La escritura en segundo plano puede tardar más que el aviso de monitors.toml.
                if slider.state_flags().contains(gtk4::StateFlags::ACTIVE)
                    || last_edit.get().is_some_and(|at| at.elapsed() < INTERVAL)
                {
                    return;
                }
                read_panel().or(fallback)
            } else {
                fallback
            };
            if let Some(level) = level {
                slider.block_signal(&handler);
                let min = if hardware.get() { panel_minimum } else { SOFTWARE_BRIGHTNESS_MIN };
                if slider.adjustment().lower() != min {
                    slider.set_range(min, 100.0);
                }
                slider.set_value(level);
                slider.unblock_signal(&handler);
            }
        }
    });

    // Mientras se muestre un monitor externo o se oculte la vista no hace falta sondear.
    let timer = Cell::new(None::<glib::SourceId>);
    let watch = Rc::new({
        let hardware = hardware.clone();
        let sync = sync.clone();
        move |slider: &Scale| {
            if let Some(id) = timer.take() {
                id.remove();
            }
            if !slider.is_mapped() || !hardware.get() {
                return;
            }
            let slider = slider.downgrade();
            let sync = sync.clone();
            timer.set(Some(glib::timeout_add_local(INTERVAL, move || {
                let Some(slider) = slider.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                sync(&slider, None);
                glib::ControlFlow::Continue
            })));
        }
    });
    slider.connect_map({
        let watch = watch.clone();
        let sync = sync.clone();
        move |slider| {
            sync(slider, None);
            watch(slider);
        }
    });
    slider.connect_unmap({
        let watch = watch.clone();
        move |slider| watch(slider)
    });

    let slider = slider.clone();
    move |output| {
        let builtin = output.is_some_and(|out| is_builtin_connector_name(&out.connector));
        if hardware.replace(builtin) != builtin {
            watch(&slider);
        }
        sync(&slider, output.map(|out| out.brightness));
    }
}

fn apply_output_brightness(output_idx: usize, pct: f64) {
    let mut cfg = DisplaysConfig::load();
    let Some(out) = cfg.outputs.get_mut(output_idx) else { return };
    let hardware = connector_has_hardware_backlight(&out.connector);
    let minimum = if hardware { panel_brightness_min_pct() } else { SOFTWARE_BRIGHTNESS_MIN };
    let clamped = pct.clamp(minimum, 100.0);
    out.brightness = clamped;
    if out.primary {
        cfg.brightness = clamped;
    }
    let _ = cfg.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadDisplayBrightness);

    if hardware {
        malus_de_common::config::apply_hardware_backlight_pct(clamped);
    }
}

fn schedule_output_brightness(output_idx: usize, pct: f64) {
    static WORKER: OnceLock<Arc<(Mutex<Option<(usize, f64)>>, Condvar)>> = OnceLock::new();
    let shared = WORKER.get_or_init(|| {
        let pair = Arc::new((Mutex::new(None::<(usize, f64)>), Condvar::new()));
        let bg = Arc::clone(&pair);
        std::thread::spawn(move || loop {
            let task = {
                let (lock, cvar) = &*bg;
                let mut guard = match lock.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                while guard.is_none() {
                    guard = match cvar.wait(guard) {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                }
                guard.take()
            };
            if let Some((idx, val)) = task {
                apply_output_brightness(idx, val);
            }
        });
        pair
    });

    if let Ok(mut guard) = shared.0.lock() {
        *guard = Some((output_idx, pct));
        shared.1.notify_one();
    }
}

/// Guarda Night Shift (el Centro de Control también lo cambia) y hace que el compositor lo aplique.
pub(crate) fn update_night_shift(change: impl FnOnce(&mut NightShiftConfig)) {
    let mut cfg = NightShiftConfig::load();
    change(&mut cfg);
    let _ = cfg.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadDisplayBrightness);
}

/// El nombre comercial que da el monitor. Se dibuja a menudo: se recuerda unos segundos.
fn monitor_name(connector: &str) -> Option<String> {
    type Known = std::collections::HashMap<String, (Instant, Option<String>)>;
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let known = known.get_or_insert_with(Known::new);
    if let Some((at, name)) = known.get(connector) {
        if at.elapsed() < Duration::from_secs(10) {
            return name.clone();
        }
    }
    let name = Edid::of_connector(connector).and_then(|edid| edid.name);
    known.insert(connector.to_string(), (Instant::now(), name.clone()));
    name
}

pub(crate) fn friendly_display_name(o: &DisplayOutputConfig) -> String {
    let trimmed = o.name.trim();
    if !is_builtin_connector(&o.connector) && (trimmed.is_empty() || trimmed == o.connector) {
        return monitor_name(&o.connector).unwrap_or_else(|| o.connector.clone());
    }
    if is_builtin_connector(&o.connector) && (trimmed.is_empty() || trimmed.eq_ignore_ascii_case("eDP-1")) {
        t("settings_displays.builtin_display").to_string()
    } else if trimmed.is_empty() {
        o.connector.clone()
    } else if is_builtin_connector(&o.connector) {
        tf("settings_displays.builtin_display_named", &[("name", trimmed)])
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn is_builtin_connector(connector: &str) -> bool {
    let low = connector.to_lowercase();
    low.starts_with("edp") || low.starts_with("lvds") || low.starts_with("dsi")
}

pub(crate) fn load_hero_wallpaper_pixbuf() -> Option<gdk_pixbuf::Pixbuf> {
    let wp = WallpaperConfig::load();
    let path = match wp.mode {
        WallpaperMode::DynamicPair => {
            let p = if is_dark_mode_active() {
                wp.dark_image_path.as_deref()
            } else {
                wp.light_image_path.as_deref()
            };
            p.map(PathBuf::from).filter(|p| p.is_file())
        }
        WallpaperMode::Image => wp
            .image_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(default_bundled_wallpaper_path),
        _ => None,
    };
    // Decodificar un fondo grande tarda casi medio segundo, y la sección se refresca con cada ajuste.
    type Kept = Option<(PathBuf, Option<std::time::SystemTime>, Option<gdk_pixbuf::Pixbuf>)>;
    thread_local! { static KEPT: RefCell<Kept> = const { RefCell::new(None) }; }
    let path = path?;
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    KEPT.with_borrow_mut(|kept| {
        if let Some((_, _, picture)) = kept.as_ref().filter(|(p, m, _)| (p, m) == (&path, &modified)) {
            return picture.clone();
        }
        let picture = gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 240, 150, true).ok().map(|pb| pb.apply_embedded_orientation().unwrap_or(pb));
        *kept = Some((path, modified, picture.clone()));
        picture
    })
}

fn build_switch_row(
    title: &str,
    subtitle: Option<&str>,
    initial: bool,
    pending: bool,
    on_toggle: impl Fn(bool) + 'static,
) -> (GtkBox, Switch) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["mui-row"])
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
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    if let Some(sub) = subtitle {
        text_col.append(
            &Label::builder()
                .label(sub)
                .css_classes(["card-section-sub"])
                .xalign(0.0)
                .wrap(true)
                .build(),
        );
    }
    row.append(&text_col);

    if pending {
        row.append(&make_pending_badge());
    }

    let sw = Switch::new(initial);
    sw.set_valign(Align::Center);
    if pending {
        sw.set_sensitive(false);
    } else {
        sw.connect_state_set(move |_, active| {
            on_toggle(active);
            gtk4::glib::Propagation::Proceed
        });
    }
    row.append(sw.widget());
    (row, sw)
}

fn make_card_separator() -> gtk4::Separator {
    gtk4::Separator::builder().css_classes(["mui-separator"]).margin_start(10).margin_end(10).build()
}

fn refresh_vrr(select: &Select, output: &DisplayOutputConfig) -> bool {
    let choices = output.vrr_capability.choices();
    if output.is_mirror() || choices.is_empty() {
        return false;
    }
    let labels = choices.iter().map(|mode| match mode {
        VrrMode::Off => t("settings_displays.vrr_off"),
        VrrMode::Fullscreen => t("settings_displays.vrr_fullscreen"),
        VrrMode::Always => t("settings_displays.vrr_always"),
    }.to_owned()).collect();
    let selected = choices.iter().position(|mode| *mode == output.vrr).unwrap_or(0);
    select.set_items(labels, selected as u32);
    true
}

/// Aplica un cambio que el monitor podría no admitir y vuelve atrás si nadie lo confirma.
fn apply_with_confirmation(window: &ApplicationWindow, next: &DisplaysConfig, refresh: Rc<dyn Fn()>) {
    let before = DisplaysConfig::load();
    save_displays_and_reload(next);
    refresh();
    crate::mac_dialogs::show_mac_countdown(
        window,
        t("settings_displays.keep_title"),
        |left| tf("settings_displays.keep_body", &[("seconds", &left.to_string())]),
        (t("settings_displays.keep_yes"), t("settings_displays.keep_no")),
        CONFIRM_SECONDS,
        move || {
            save_displays_and_reload(&before);
            refresh();
        },
    );
}

/// La cabecera con los monitores se queda quieta y las tarjetas se desplazan por debajo.
pub fn create_displays_pane(window: &ApplicationWindow) -> (GtkBox, Rc<dyn Fn()>) {
    let pane = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).vexpand(true).build();
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Automatic)
        .vscrollbar_policy(PolicyType::Automatic)
        .min_content_width(crate::SETTINGS_RIGHT_PANE_MIN_WIDTH)
        .overlay_scrolling(true)
        .hexpand(true)
        .vexpand(true)
        .build();

    let selected_idx = Rc::new(Cell::new(0usize));
    let syncing_ui = Rc::new(Cell::new(false));
    let show_all_modes = Rc::new(Cell::new(false));

    // ========================================================================
    // 1. Banner superior gris (Pantallas0/1) con escenario de pantallas y separador
    // ========================================================================
    let stage_overlay = gtk4::Overlay::builder()
        .css_classes(["disp-stage-banner"])
        .hexpand(true)
        .build();

    let cards_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_start(20)
        .margin_end(20)
        .margin_top(20)
        .margin_bottom(18)
        .valign(Align::Start)
        .build();

    let stage = Rc::new(Stage::new(selected_idx.clone()));

    let (arrange_wrap, arrange_btn) = button::pill(t("settings_displays.arrange_btn"), surface::Pill::Soft);
    arrange_wrap.set_halign(Align::Start);
    arrange_wrap.set_valign(Align::End);
    arrange_wrap.set_margin_start(20);
    arrange_wrap.set_margin_bottom(15);
    stage_overlay.set_child(Some(&stage.area));
    stage_overlay.add_overlay(&arrange_wrap);
    pane.append(&stage_overlay);

    // ========================================================================
    // 2. Tarjeta 1: Usar como + Escala
    // ========================================================================
    let main_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let use_as_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["mui-row"])
        .build();
    use_as_row.append(
        &Label::builder()
            .label(t("settings_displays.use_as"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    let use_as_val_lbl = Label::builder()
        .label(t("settings_displays.main_display"))
        .css_classes(["disp-inline-val"])
        .valign(Align::Center)
        .build();
    let use_as_btn = malus_de_ui::select::trigger(None, &use_as_val_lbl, malus_de_ui::select::Size::Regular);
    let use_as_popover = Popover::new();
    use_as_popover.set_parent(&use_as_btn);
    malus_de_ui::select::mark_while_open(&use_as_btn, &use_as_popover);
    use_as_row.append(&use_as_btn);
    let use_as_sep = make_card_separator();
    main_card.append(&use_as_row);
    main_card.append(&use_as_sep);

    // Miniaturas, de «Texto más grande» a «Más espacio»
    let thumbs_row = GtkBox::builder().homogeneous(true).css_classes(["disp-sizes"]).build();
    main_card.append(&thumbs_row);

    // Contenedor alternativo: Modo Lista de resoluciones (Pantallas3.png)
    let list_mode_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .visible(false)
        .build();
    let list_rows_box = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["disp-res-list"]).build();
    list_mode_box.append(&list_rows_box);
    list_mode_box.append(&make_card_separator());
    let (show_all_res_row, show_all_res_sw) = build_switch_row(
        t("settings_displays.show_all_resolutions"),
        None,
        false,
        false,
        |_| {},
    );
    list_mode_box.append(&show_all_res_row);
    main_card.append(&list_mode_box);

    cards_col.append(&surface::section_card(&main_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ========================================================================
    // 3. Tarjeta 2: Brillo + Brillo automático + True Tone
    // ========================================================================
    let brightness = list::Grouped::section(WIFI_CARD_SQUIRCLE_RADIUS);
    let sun = |icon: &str, size: i32| Image::builder().icon_name(icon).pixel_size(size).css_classes(["wp-add-photo-icon"]).build();
    let bright_slider = Scale::with_range(Orientation::Horizontal, 5.0, 100.0, 1.0);
    bright_slider.set_increments(1.0, 5.0);
    bright_slider.set_draw_value(false);
    bright_slider.set_width_request(236);
    malus_de_ui::range::style(&bright_slider);
    let bright_control = GtkBox::builder().spacing(6).build();
    bright_control.append(&sun("display-brightness-low-symbolic", 14));
    bright_control.append(&bright_slider);
    let refresh_brightness = bind_brightness(&bright_slider, panel_brightness_min_pct(), read_sysfs_backlight_pct, {
        let selected = selected_idx.clone();
        move |level| schedule_output_brightness(selected.get(), level)
    });
    bright_control.append(&sun("display-brightness-symbolic", 16));
    brightness.append(&list::row(t("settings_displays.brightness"), None, &bright_control));
    // Lo que sigue a la luz de la sala, solo si el equipo puede medirla.
    if let Some(sensor) = LightSensor::find() {
        let now = DisplaysConfig::load();
        if read_sysfs_backlight_pct().is_some() {
            let (row, _) = build_switch_row(t("settings_displays.auto_brightness"), None, now.auto_brightness, false, |on| {
                let mut cfg = DisplaysConfig::load();
                cfg.auto_brightness = on;
                save_displays_and_reload(&cfg);
            });
            brightness.append(&row);
        }
        if sensor.kelvin().is_some() {
            let (row, _) = build_switch_row(
                t("settings_displays.true_tone_title"),
                Some(t("settings_displays.true_tone_desc")),
                now.true_tone,
                false,
                |on| {
                    let mut cfg = DisplaysConfig::load();
                    cfg.true_tone = on;
                    save_displays_and_reload(&cfg);
                },
            );
            brightness.append(&row);
        }
    }
    cards_col.append(&brightness.root);

    // ========================================================================
    // 5. Tarjeta 4: Perfil de color
    // ========================================================================
    let color_picker = crate::displays_color::Picker::new(window);
    let color_row = malus_de_ui::list::row(t("settings_displays.color_profile"), None, color_picker.select.widget());
    cards_col.append(&surface::section_card(&color_row, WIFI_CARD_SQUIRCLE_RADIUS));

    // ========================================================================
    // 6. Frecuencia de actualización y alto rango dinámico; rotación
    // ========================================================================
    let refresh_val_lbl = Label::builder().css_classes(["disp-inline-val"]).valign(Align::Center).build();
    let refresh_menu_btn = malus_de_ui::select::trigger(None, &refresh_val_lbl, malus_de_ui::select::Size::Regular);
    let refresh_popover = Popover::new();
    refresh_popover.set_parent(&refresh_menu_btn);
    malus_de_ui::select::mark_while_open(&refresh_menu_btn, &refresh_popover);
    let refresh_card = list::Grouped::section(WIFI_CARD_SQUIRCLE_RADIUS);
    refresh_card.append(&list::row(t("settings_displays.refresh_rate"), None, &refresh_menu_btn));
    let vrr = Select::new(&[], 0);
    let vrr_row = list::row(t("settings_displays.vrr_title"), None, vrr.widget());
    refresh_card.append(&vrr_row);
    let (hdr_row, hdr_sw) = build_switch_row(
        t("settings_displays.hdr_title"),
        Some(t("settings_displays.hdr_desc")),
        false,
        false,
        |_| {},
    );
    refresh_card.append(&hdr_row);
    cards_col.append(&refresh_card.root);

    let rotation = Select::new(&[t("settings_displays.rotation_standard"), "90°", "180°", "270°"], 0);
    let rot_card = list::section(
        WIFI_CARD_SQUIRCLE_RADIUS,
        &[list::row(t("settings_displays.rotation"), None, rotation.widget())],
    );
    cards_col.append(&rot_card);

    // ========================================================================
    // 7. Tarjeta 6: Al conectarse a la TV
    // ========================================================================
    let tv_now = TV_CHOICES.iter().position(|c| *c == DisplaysConfig::load().tv_choice).unwrap_or(0);
    let tv = Select::new(
        &[t("settings_displays.tv_ask"), t("settings_displays.tv_mirror"), t("settings_displays.extended_display")],
        tv_now as u32,
    );
    tv.connect_changed(|i| {
        let mut cfg = DisplaysConfig::load();
        cfg.tv_choice = TV_CHOICES[(i as usize).min(2)];
        save_displays_and_reload(&cfg);
    });
    let tv_row = malus_de_ui::list::row(t("settings_displays.tv_connect_title"), Some(t("settings_displays.tv_connect_desc")), tv.widget());
    let tv_card = surface::section_card(&tv_row, WIFI_CARD_SQUIRCLE_RADIUS);
    cards_col.append(&tv_card);

    // ========================================================================
    // 8. Barra inferior derecha: Avanzado... | Night Shift... | ?
    // ========================================================================
    let bottom_actions = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(4)
        .build();

    let (adv_wrap, adv_btn) = button::pill(t("settings_displays.advanced_btn"), surface::Pill::Soft);
    let (ns_wrap, ns_btn) = button::pill(t("settings_displays.night_shift_btn"), surface::Pill::Soft);
    let (help_wrap, help_btn) = button::help(t("settings_displays.help_tooltip"));
    let help_pop = Popover::new();
    help_pop.set_child(Some(
        &Label::builder()
            .label(t("settings_displays.help_body"))
            .css_classes(["card-section-sub"])
            .max_width_chars(38)
            .wrap(true)
            .margin_top(10)
            .margin_bottom(10)
            .margin_start(12)
            .margin_end(12)
            .build(),
    ));
    popover::style(&help_pop);
    help_btn.set_popover(Some(&help_pop));

    bottom_actions.append(&adv_wrap);
    bottom_actions.append(&ns_wrap);
    bottom_actions.append(&help_wrap);
    cards_col.append(&bottom_actions);
    scrolled.set_child(Some(&cards_col));
    pane.append(&scrolled);

    // ========================================================================
    // Refresco completo sincronizado con DisplaysConfig + DRM
    // ========================================================================
    let refresh_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    let refresh_all: Rc<dyn Fn()> = {
        let sel_c = selected_idx.clone();
        let sync_c = syncing_ui.clone();
        let stage_c = stage.clone();
        let arrange_wrap_c = arrange_wrap.clone();
        let arrange_c = arrange_btn.clone();
        let use_as_row_c = use_as_row.clone();
        let use_as_sep_c = use_as_sep.clone();
        let use_as_lbl_c = use_as_val_lbl.clone();
        let use_as_pop_c = use_as_popover.clone();
        let use_as_btn_c = use_as_btn.clone();
        let list_box_c = list_mode_box.clone();
        let thumbs_row_c = thumbs_row.clone();
        let list_rows_c = list_rows_box.clone();
        let show_all_sw_c = show_all_res_sw.clone();
        let show_all_flag_c = show_all_res_flag(&show_all_modes);
        let ref_val_c = refresh_val_lbl.clone();
        let ref_pop_c = refresh_popover.clone();
        let vrr_c = vrr.clone();
        let hdr_c = hdr_sw.clone();
        let slot_c = refresh_slot.clone();
        let (color_c, rotation_c, rot_card_c) = (color_picker.clone(), rotation.clone(), rot_card.clone());
        let (hdr_row_c, tv_card_c) = (hdr_row.clone(), tv_card.clone());
        let window_c = window.clone();
        Rc::new(move || {
            sync_c.set(true);
            stage_c.refresh();
            let cfg = DisplaysConfig::load();
            if cfg.outputs.is_empty() {
                vrr_row.set_visible(false);
                hdr_row_c.set_visible(false);
                refresh_brightness(None);
                arrange_wrap_c.set_visible(false);
                arrange_c.set_sensitive(false);
                use_as_row_c.set_visible(false);
                use_as_sep_c.set_visible(false);
                sync_c.set(false);
                return;
            }
            let multi = cfg.outputs.len() > 1;
            let idx = sel_c.get().min(cfg.outputs.len().saturating_sub(1));
            sel_c.set(idx);
            let output = &cfg.outputs[idx];

            arrange_wrap_c.set_visible(multi);
            arrange_c.set_sensitive(multi);
            use_as_row_c.set_visible(multi);
            use_as_sep_c.set_visible(multi);

            // 1. «Usar como»: principal, extendida o duplicada de otra
            let mirrored = cfg.outputs.iter().position(|o| Some(o.connector.as_str()) == output.mirror_of.as_deref());
            let copy_of = |i: usize| tf("settings_displays.use_as_mirror", &[("name", &friendly_display_name(&cfg.outputs[i]))]);
            use_as_lbl_c.set_label(&match mirrored {
                Some(source) => copy_of(source),
                None if output.primary => t("settings_displays.main_display").to_string(),
                None => t("settings_displays.tv_extended").to_string(),
            });
            use_as_btn_c.set_sensitive(multi);

            let ua_pop_box = GtkBox::new(Orientation::Vertical, 0);
            let use_as = |label: &str, checked: bool, edit: Rc<dyn Fn(&mut DisplaysConfig)>| {
                let row = button::check_row(label, checked);
                let (pop_c, sl_c) = (use_as_pop_c.clone(), slot_c.clone());
                row.connect_clicked(move |_| {
                    pop_c.popdown();
                    if checked {
                        return;
                    }
                    let mut next = DisplaysConfig::load();
                    if idx < next.outputs.len() {
                        edit(&mut next);
                        save_displays_and_reload(&next);
                    }
                    if let Some(ref rf) = *sl_c.borrow() {
                        rf();
                    }
                });
                ua_pop_box.append(&row);
            };
            use_as(t("settings_displays.main_display"), output.primary, Rc::new(move |next| {
                next.set_mirror(idx, None);
                next.set_primary_output(idx);
            }));
            // Sin otra en el escritorio no hay a quién pasarle el papel de principal.
            let others: Vec<usize> = cfg.desktop_outputs().into_iter().filter(|i| *i != idx).collect();
            if !output.primary || !others.is_empty() {
                use_as(t("settings_displays.tv_extended"), !output.primary && mirrored.is_none(), Rc::new(move |next| {
                    if next.outputs[idx].is_mirror() {
                        next.set_mirror(idx, None);
                    } else if let Some(other) = next.desktop_outputs().into_iter().find(|i| *i != idx) {
                        next.set_primary_output(other);
                    }
                }));
            }
            for source in others {
                use_as(&copy_of(source), mirrored == Some(source), Rc::new(move |next| next.set_mirror(idx, Some(source))));
            }
            popover::set_content(&use_as_pop_c, &ua_pop_box);

            // 2. Modo Miniaturas vs Modo Lista (Avanzado -> show_resolutions_as_list)
            let as_list = cfg.show_resolutions_as_list;
            thumbs_row_c.set_visible(!as_list);
            list_box_c.set_visible(as_list);
            let slot = slot_c.clone();
            displays_scale::fill(&thumbs_row_c, output, Rc::new(move |scale| {
                let mut next = DisplaysConfig::load();
                next.set_output_scale_independent(idx, scale);
                save_displays_and_reload(&next);
                if let Some(refresh) = slot.borrow().clone() {
                    refresh();
                }
            }));

            let (shown_w, shown_h) = output.shown_size();
            let at_scale = move |sc: f64| ((f64::from(shown_w) / sc).round() as i32, (f64::from(shown_h) / sc).round() as i32);
            let rec_scale = DisplayOutputConfig::recommended_scale(output.width, output.height, output.diagonal_inches);

            // Lista de resoluciones (cuando show_resolutions_as_list == true)
            while let Some(ch) = list_rows_c.first_child() {
                list_rows_c.remove(&ch);
            }
            let show_all = show_all_flag_c.get();
            show_all_sw_c.set_active(show_all);

            if show_all && !output.modes.is_empty() {
                let mut unique_modes: Vec<DisplayModeConfig> = Vec::new();
                for m in &output.modes {
                    if !unique_modes
                        .iter()
                        .any(|u| u.width == m.width && u.height == m.height)
                    {
                        unique_modes.push(*m);
                    }
                }
                for m in unique_modes {
                    let active = m.width == output.width && m.height == output.height;
                    let text = format!("{} × {}", m.width, m.height);
                    let r_btn = make_resolution_list_row(&text, active);
                    let (sl_c, window) = (slot_c.clone(), window_c.clone());
                    r_btn.connect_clicked(move |_| {
                        let mut next = DisplaysConfig::load();
                        if active || idx >= next.outputs.len() {
                            return;
                        }
                        next.linked_physical_1to1 = false;
                        next.resize_outputs(|cfg| {
                            let out = &mut cfg.outputs[idx];
                            let old_lw = out.width as f64 / out.scale.max(0.5);
                            out.width = m.width;
                            out.height = m.height;
                            out.refresh_rate = m.refresh_rate;
                            out.scale = (m.width as f64 / old_lw).clamp(0.5, 3.0);
                            if out.primary {
                                cfg.master_scale = cfg.outputs[idx].scale;
                            }
                        });
                        if let Some(rf) = sl_c.borrow().clone() {
                            apply_with_confirmation(&window, &next, rf);
                        }
                    });
                    list_rows_c.append(&r_btn);
                }
            } else {
                for sc in list_scales(output.scale, shown_w) {
                    let (lw, lh) = at_scale(sc);
                    let is_def = (sc - rec_scale).abs() < 0.03;
                    let active = (output.scale - sc).abs() < 0.0005;
                    let text = if is_def {
                        tf(
                            "settings_displays.res_default_fmt",
                            &[("w", &lw.to_string()), ("h", &lh.to_string())],
                        )
                    } else {
                        format!("{} × {}", lw, lh)
                    };
                    let r_btn = make_resolution_list_row(&text, active);
                    let sl_c = slot_c.clone();
                    r_btn.connect_clicked(move |_| {
                        let mut next = DisplaysConfig::load();
                        next.set_output_scale_independent(idx, sc);
                        save_displays_and_reload(&next);
                        if let Some(ref rf) = *sl_c.borrow() {
                            rf();
                        }
                    });
                    list_rows_c.append(&r_btn);
                }
            }

            // 3. Brillo (hardware sysfs o por pantalla en el compositor)
            refresh_brightness(Some(output));

            // 5. Frecuencia de actualización (desde output.modes del DRM)
            let mut rates: Vec<f64> = output
                .modes
                .iter()
                .filter(|m| m.width == output.width && m.height == output.height)
                .map(|m| m.refresh_rate)
                .collect();
            if rates.is_empty() {
                rates.push(output.refresh_rate);
            }
            rates.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
            rates.dedup_by(|a, b| (*a - *b).abs() < 0.5);

            ref_val_c.set_label(&tf(
                "settings_displays.refresh_hz",
                &[("hz", &format!("{:.0}", output.refresh_rate))],
            ));
            let r_pop_box = GtkBox::new(Orientation::Vertical, 0);
            for hz in rates {
                let active = (hz - output.refresh_rate).abs() < 0.5;
                let rb = button::check_row(&tf("settings_displays.refresh_hz", &[("hz", &format!("{hz:.0}"))]), active);
                let pop_c = ref_pop_c.clone();
                let sl_c = slot_c.clone();
                let window = window_c.clone();
                rb.connect_clicked(move |_| {
                    pop_c.popdown();
                    let mut next = DisplaysConfig::load();
                    let Some(out) = next.outputs.get_mut(idx).filter(|_| !active) else { return };
                    out.refresh_rate = hz;
                    if let Some(rf) = sl_c.borrow().clone() {
                        apply_with_confirmation(&window, &next, rf);
                    }
                });
                r_pop_box.append(&rb);
            }
            popover::set_content(&ref_pop_c, &r_pop_box);

            // 6. Color, alto rango dinámico y giro
            color_c.reload(output);
            vrr_row.set_visible(refresh_vrr(&vrr_c, output));
            hdr_row_c.set_visible(output.hdr_capable && !output.is_mirror());
            hdr_c.set_active(output.hdr);
            rotation_c.set_selected_silent(ROTATIONS.iter().position(|d| *d == output.rotation).unwrap_or(0) as u32);
            rot_card_c.set_visible(!is_builtin_connector(&output.connector) || output.rotation != 0);
            // La tele es de todo el equipo: sale una vez, en la pantalla principal.
            tv_card_c.set_visible(output.primary);

            sync_c.set(false);
        })
    };

    *refresh_slot.borrow_mut() = Some(refresh_all.clone());

    // Clic en el escenario superior para cambiar de monitor seleccionado
    {
        let sel_c = selected_idx.clone();
        let ref_c = refresh_all.clone();
        stage.connect_select(move |idx| {
            if sel_c.replace(idx) != idx {
                ref_c();
            }
        });
    }

    {
        let (win, sel, refresh) = (window.clone(), selected_idx.clone(), refresh_all.clone());
        vrr.connect_changed(move |i| {
            let mut next = DisplaysConfig::load();
            let Some(out) = next.outputs.get_mut(sel.get()).filter(|out| !out.is_mirror()) else { return };
            let Some(&mode) = out.vrr_capability.choices().get(i as usize) else { return };
            out.vrr = mode;
            if mode == VrrMode::Always {
                apply_with_confirmation(&win, &next, refresh.clone());
            } else {
                save_displays_and_reload(&next);
            }
        });
    }

    {
        let (win, sel, refresh) = (window.clone(), selected_idx.clone(), refresh_all.clone());
        hdr_sw.connect_state_set(move |_, active| {
            let mut next = DisplaysConfig::load();
            let Some(out) = next.outputs.get_mut(sel.get()).filter(|o| o.hdr_capable && !o.is_mirror()) else {
                return glib::Propagation::Stop;
            };
            out.hdr = active;
            if active {
                apply_with_confirmation(&win, &next, refresh.clone());
            } else {
                save_displays_and_reload(&next);
            }
            glib::Propagation::Proceed
        });
    }

    // Giro: con vuelta atrás, por si se queda ilegible
    {
        let (win_c, sel_c, ref_c) = (window.clone(), selected_idx.clone(), refresh_all.clone());
        rotation.connect_changed(move |i| {
            let mut next = DisplaysConfig::load();
            next.set_rotation(sel_c.get(), ROTATIONS[(i as usize).min(3)]);
            apply_with_confirmation(&win_c, &next, ref_c.clone());
        });
    }

    // Popovers "Usar como" y "Frecuencia de actualización"
    {
        let pop = use_as_popover.clone();
        use_as_btn.connect_clicked(move |_| pop.popup());
    }
    {
        let pop = refresh_popover.clone();
        refresh_menu_btn.connect_clicked(move |_| pop.popup());
    }

    // Switch "Mostrar todas las resoluciones"
    {
        let sync_c = syncing_ui.clone();
        let flag_c = show_all_modes.clone();
        let ref_c = refresh_all.clone();
        show_all_res_sw.connect_state_set(move |_, active| {
            if !sync_c.get() {
                flag_c.set(active);
                ref_c();
            }
            gtk4::glib::Propagation::Proceed
        });
    }

    // Modales: Ordenar..., Avanzado..., Night Shift...
    {
        let win_c = window.clone();
        let sel_c = selected_idx.clone();
        let ref_c = refresh_all.clone();
        arrange_btn.connect_clicked(move |_| {
            crate::displays_arrange::show(&win_c, sel_c.get(), ref_c.clone());
        });
    }
    {
        let win_c = window.clone();
        let sel_c = selected_idx.clone();
        let ref_c = refresh_all.clone();
        adv_btn.connect_clicked(move |_| {
            crate::displays_advanced::show(&win_c, sel_c.get(), ref_c.clone());
        });
    }
    {
        let win_c = window.clone();
        ns_btn.connect_clicked(move |_| {
            crate::displays_night::show(&win_c);
        });
    }

    // Monitorización reactiva de monitores GDK y monitors.toml
    if let Some(display) = gtk4::gdk::Display::default() {
        let ref_mon = refresh_all.clone();
        display.monitors().connect_items_changed(move |_, _, _, _| {
            let r = ref_mon.clone();
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
                r();
            });
        });
    }
    let cfg_monitor_file = gio::File::for_path(
        malus_de_common::config::malus_wallpaper_config_dir().join("monitors.toml"),
    );
    if let Ok(file_mon) =
        cfg_monitor_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
    {
        let ref_file = refresh_all.clone();
        file_mon.connect_changed(move |_, _, _, ev| {
            if matches!(
                ev,
                gio::FileMonitorEvent::Changed
                    | gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::ChangesDoneHint
            ) {
                ref_file();
            }
        });
        Box::leak(Box::new(file_mon));
    }

    refresh_all();
    (pane, refresh_all)
}

/// Las escalas de la lista de resoluciones, de más espacio a texto más grande, con la que haya puesta.
fn list_scales(current: f64, width: u32) -> Vec<f64> {
    let mut out: Vec<f64> = [1.0, 1.125, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0]
        .into_iter()
        // Con menos de 1 024 puntos de ancho no caben ni las ventanas.
        .filter(|sc| f64::from(width) / sc >= 1024.0)
        .collect();
    if !out.iter().any(|sc| (sc - current).abs() < 0.0005) {
        out.push(current);
        out.sort_by(f64::total_cmp);
    }
    out
}

fn show_all_res_flag(flag: &Rc<Cell<bool>>) -> Rc<Cell<bool>> {
    flag.clone()
}

fn make_resolution_list_row(label: &str, active: bool) -> Button {
    let text = Label::builder().label(label).css_classes(["wifi-row-title"]).xalign(0.0).hexpand(true).build();
    let row = Button::builder().child(&text).css_classes(["disp-res-row"]).has_frame(false).hexpand(true).build();
    if active {
        row.add_css_class("disp-res-row-active");
    }
    row.update_state(&[gtk4::accessible::State::Selected(Some(active))]);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_builtin_connectors_and_formats_names() {
        let edp = DisplayOutputConfig {
            connector: "eDP-1".to_string(),
            name: "eDP-1".to_string(),
            width: 2880,
            height: 1800,
            refresh_rate: 120.0,
            modes: vec![],
            x: 0,
            y: 0,
            scale: 2.0,
            primary: true,
            brightness: 100.0,
            diagonal_inches: Some(14.0),
            ..Default::default()
        };
        assert_eq!(friendly_display_name(&edp), "Pantalla integrada");

        let dp = DisplayOutputConfig {
            connector: "DP-1".to_string(),
            name: "Mi Monitor".to_string(),
            ..edp
        };
        assert_eq!(friendly_display_name(&dp), "Mi Monitor");
    }

    #[test]
    fn the_list_always_has_the_current_size() {
        assert!(list_scales(1.5, 3840).len() == 9 && list_scales(1.5, 3840).is_sorted());
        assert!(list_scales(1.53, 3840).contains(&1.53));
        assert_eq!(list_scales(1.0, 1920), [1.0, 1.125, 1.25, 1.5, 1.75]);
    }

    #[test]
    fn brightness_follows_the_panel_without_writing_back() {
        crate::gtk_test::run(|| {
            let slider = Scale::with_range(Orientation::Horizontal, 5.0, 100.0, 1.0);
            let panel = Rc::new(Cell::new(Some(55.0)));
            let writes = Rc::new(RefCell::new(Vec::new()));
            let minimum = 100.0 / 420.0;
            let refresh = bind_brightness(
                &slider,
                minimum,
                {
                    let panel = panel.clone();
                    move || panel.get()
                },
                {
                    let writes = writes.clone();
                    move |level| writes.borrow_mut().push(level)
                },
            );
            let mut output = DisplayOutputConfig {
                connector: "eDP-1".into(),
                brightness: 80.0,
                ..Default::default()
            };
            refresh(Some(&output));
            assert_eq!(slider.value(), 55.0);

            let window = gtk4::Window::builder().child(&slider).build();
            window.present();
            panel.set(Some(32.0));
            let tick = || glib::MainContext::default().block_on(glib::timeout_future(Duration::from_millis(320)));
            tick();
            assert_eq!(slider.value(), 32.0);
            slider.set_visible(false);
            panel.set(Some(42.0));
            tick();
            assert_eq!(slider.value(), 32.0);
            slider.set_visible(true);
            assert_eq!(slider.value(), 42.0);
            assert!(writes.borrow().is_empty());

            slider.set_value(0.0);
            refresh(Some(&output));
            assert_eq!(slider.value(), minimum);
            output.connector = "HDMI-A-1".into();
            refresh(Some(&output));
            tick();
            assert_eq!(slider.value(), 80.0);
            assert_eq!(slider.adjustment().lower(), 5.0);
            assert_eq!(*writes.borrow(), [minimum]);
            window.destroy();
        });
    }

    #[test]
    fn vrr_selection_tracks_the_monitor_without_writing_back() {
        use malus_de_common::config::VrrCapability;
        crate::gtk_test::run(|| {
            let select = Select::new(&[], 0);
            select.connect_changed(|_| panic!("actualizar las opciones no debe guardar"));
            let mut out = DisplayOutputConfig::default();
            assert!(!refresh_vrr(&select, &out));
            out.vrr_capability = VrrCapability::Supported;
            out.vrr = VrrMode::Always;
            assert!(refresh_vrr(&select, &out));
            assert_eq!(select.selected(), 2);
            out.vrr_capability = VrrCapability::RequiresModeset;
            assert!(refresh_vrr(&select, &out));
            assert_eq!(select.selected(), 1);
            out.vrr = VrrMode::Fullscreen;
            assert!(refresh_vrr(&select, &out));
            assert_eq!(select.selected(), 0);
            out.mirror_of = Some("DP-1".into());
            assert!(!refresh_vrr(&select, &out));
        });
    }

    #[test]
    fn displays_pane_builds_under_gtk_init() {
        crate::gtk_test::run(|| {
            let app = gtk4::Application::builder()
                .application_id("org.malus_de.SettingsTestDisplays")
                .build();
            let win = ApplicationWindow::builder().application(&app).build();
            let (pane, refresh) = create_displays_pane(&win);
            refresh();
            assert!(pane.last_child().is_some_and(|c| c.is::<ScrolledWindow>()));
        });
    }

    #[test]
    fn adjust_vertical_offset_moves_display_by_exact_pixels() {
        let out0 = DisplayOutputConfig {
            connector: "eDP-1".to_string(),
            name: "eDP-1".to_string(),
            width: 1920,
            height: 1080,
            refresh_rate: 60.0,
            modes: vec![],
            x: 0,
            y: 0,
            scale: 1.0,
            primary: true,
            brightness: 100.0,
            diagonal_inches: Some(14.0),
            ..Default::default()
        };
        let out1 = DisplayOutputConfig {
            connector: "HDMI-A-1".to_string(),
            name: "HDMI-A-1".to_string(),
            x: 1920,
            primary: false,
            ..out0.clone()
        };
        let mut cfg = DisplaysConfig {
            outputs: vec![out0, out1],
            master_scale: 1.0,
            linked_physical_1to1: false,
            ..Default::default()
        };

        // Bajar pantalla secundaria 50 px
        cfg.adjust_vertical_offset(1, 50);
        assert_eq!(cfg.outputs[0].y, 0);
        assert_eq!(cfg.outputs[1].y, 50);

        // Subir pantalla secundaria 10 px
        cfg.adjust_vertical_offset(1, -10);
        assert_eq!(cfg.outputs[0].y, 0);
        assert_eq!(cfg.outputs[1].y, 40);

        // Subir pantalla primaria cuando ya estaba en y=0 desplaza hacia abajo a la otra
        cfg.adjust_vertical_offset(0, -10);
        assert_eq!(cfg.outputs[0].y, 0);
        assert_eq!(cfg.outputs[1].y, 50);
    }
}
