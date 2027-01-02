//! Ventana principal de Cámara (`dev.malus.Camera`) — diseño sin bordes y minimalista
//! a pantalla completa sobre el visor en vivo.

mod menu;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use camera_core::capture::{CameraSession, CaptureEvent};
use camera_core::devices::{discover_cameras, CameraDevice, Resolution};
use camera_core::filters::ColorFilter;
use camera_core::gallery::{self, MediaItem, MediaKind};
use camera_core::recorder::{detect_video_encoder, VideoRecorder};
use camera_core::store::{self, CameraPrefs};
use gtk4::gdk;
use gtk4::gio::SimpleAction;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, ContentFit, CssProvider,
    DrawingArea, EventControllerKey, EventControllerMotion, Image, Label, Orientation, Overlay,
    Picture, PolicyType, Popover, Revealer, RevealerTransitionType, ScrolledWindow, Separator,
    Spinner, Stack, StackTransitionType, StateFlags, WindowHandle,
};
use libadwaita as adw;
use malus_de_common::alert_sound::{self, Effect};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::about::{self, About};
use malus_de_ui::glass::GlassPill;
use malus_de_ui::toast::Toast;

use self::menu::{MenuExport, MenuState};

pub const APP_ID: &str = "dev.malus.Camera";
const CAMERA_LOGO_SVG: &str = include_str!("../../../../data/icons/camera-logo.svg");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureMode {
    Photo,
    Video,
}

struct CameraApp {
    window: ApplicationWindow,
    prefs: RefCell<CameraPrefs>,
    devices: RefCell<Vec<CameraDevice>>,
    selected_device_idx: Cell<usize>,
    active_resolution: Cell<Resolution>,
    mode: Cell<CaptureMode>,
    session: RefCell<Option<CameraSession>>,
    recorder: RefCell<Option<VideoRecorder>>,
    rec_started_at: RefCell<Option<Instant>>,
    rec_timer_source: RefCell<Option<glib::SourceId>>,
    countdown_remaining: Cell<u8>,
    countdown_source: RefCell<Option<glib::SourceId>>,
    flash_alpha: Cell<f64>,
    flash_source: RefCell<Option<glib::SourceId>>,
    pointer_inside: Cell<bool>,
    generation: Cell<u64>,
    review_item: RefCell<Option<MediaItem>>,
    captures: RefCell<Vec<MediaItem>>,

    // Visor sin bordes y HUD
    stage_stack: Stack,
    live_picture: Picture,
    review_picture: Picture,
    review_video_badge: Label,
    review_copy_btn: Button,
    hud_overlay: DrawingArea,
    status_icon: Image,
    status_spinner: Spinner,
    status_title: Label,
    status_desc: Label,
    status_retry_btn: Button,

    // Controles flotantes minimalistas
    top_chrome: GtkBox,
    bottom_chrome: GtkBox,
    timer_pill: GtkBox,
    timer_badge_btn: Button,
    filter_pill: GtkBox,
    filter_badge_btn: Button,
    switch_cam_btn: Button,
    menu_popover: Popover,
    rec_badge: GtkBox,
    rec_dot: GtkBox,
    rec_time_label: Label,

    // Dock inferior flotante
    photo_mode_btn: Button,
    video_mode_btn: Button,
    shutter_btn: Button,
    shutter_art: DrawingArea,
    thumb_picture: Picture,
    thumb_placeholder: Image,
    filters_revealer: Revealer,
    filter_buttons: RefCell<Vec<(ColorFilter, Button)>>,
    gallery_revealer: Revealer,
    gallery_box: GtkBox,
    toast: Toast,
    menu_export: MenuExport,
}

pub fn run() -> glib::ExitCode {
    let _ = malus_de_common::config::setup_isolated_session_environment();
    if let Err(err) = adw::init() {
        tracing::warn!("Aviso al inicializar libadwaita: {:?}", err);
    }
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);

    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}

fn build_ui(app: &Application) {
    if let Some(win) = app.active_window() {
        win.present();
        return;
    }

    if let Some(display) = gdk::Display::default() {
        let css = CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk4::style_context_add_provider_for_display(
            &display,
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
        );
    }

    let prefs = store::load();
    let window = ApplicationWindow::builder()
        .application(app)
        .title(t("camera.app_name"))
        .default_width(864)
        .default_height(486)
        .width_request(420)
        .height_request(280)
        .css_classes(["malus-camera-window"])
        .build();
    window.set_titlebar(Some(&GtkBox::builder().visible(false).build()));

    // ---- Raíz 100% borde a borde: vídeo de fondo + controles flotantes encima ----
    let root_overlay = Overlay::new();

    let stage_stack = Stack::builder()
        .hexpand(true)
        .vexpand(true)
        .transition_type(StackTransitionType::Crossfade)
        .transition_duration(140)
        .build();

    // Página 1: vídeo en vivo a sangre completa (sin márgenes ni bordes)
    let live_picture = Picture::builder()
        .hexpand(true)
        .vexpand(true)
        .can_shrink(true)
        .content_fit(ContentFit::Cover)
        .build();
    stage_stack.add_named(&live_picture, Some("live"));

    // Página 2: revisión de captura
    let review_overlay = Overlay::builder().hexpand(true).vexpand(true).build();
    let review_picture = Picture::builder()
        .hexpand(true)
        .vexpand(true)
        .can_shrink(true)
        .content_fit(ContentFit::Contain)
        .build();
    let review_video_badge = Label::builder()
        .label(t("camera.video_badge"))
        .halign(Align::End)
        .valign(Align::Start)
        .margin_top(58)
        .margin_end(16)
        .css_classes(["cam-video-pill"])
        .visible(false)
        .build();

    let review_bar = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .halign(Align::Center)
        .valign(Align::End)
        .css_classes(["cam-review-bar"])
        .build();
    let review_back_btn = Button::builder()
        .label(t("camera.back_to_camera"))
        .has_frame(false)
        .css_classes(["cam-review-btn"])
        .build();
    let review_open_btn = Button::builder()
        .label(t("camera.open_external"))
        .has_frame(false)
        .css_classes(["cam-review-btn"])
        .build();
    let review_copy_btn = Button::builder()
        .label(t("camera.copy_photo"))
        .has_frame(false)
        .css_classes(["cam-review-btn"])
        .build();
    let review_delete_btn = Button::builder()
        .label(t("camera.delete_capture"))
        .has_frame(false)
        .css_classes(["cam-review-btn", "destructive"])
        .build();
    review_bar.append(&review_back_btn);
    review_bar.append(&review_open_btn);
    review_bar.append(&review_copy_btn);
    review_bar.append(&review_delete_btn);

    review_overlay.set_child(Some(&review_picture));
    review_overlay.add_overlay(&review_video_badge);
    review_overlay.add_overlay(&review_bar);
    stage_stack.add_named(&review_overlay, Some("review"));

    // Página 3: estado (conectando / sin cámara / error)
    let status_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes(["cam-status-box"])
        .build();
    let status_icon = Image::builder()
        .icon_name("camera-disabled-symbolic")
        .pixel_size(48)
        .css_classes(["cam-status-icon"])
        .build();
    let status_spinner = Spinner::builder()
        .width_request(30)
        .height_request(30)
        .halign(Align::Center)
        .visible(false)
        .build();
    let status_title = Label::builder()
        .label(t("camera.camera_connecting"))
        .css_classes(["cam-status-title"])
        .build();
    let status_desc = Label::builder()
        .wrap(true)
        .max_width_chars(44)
        .justify(gtk4::Justification::Center)
        .css_classes(["cam-status-desc"])
        .build();
    let status_retry_btn = Button::builder()
        .label(t("camera.retry"))
        .has_frame(false)
        .halign(Align::Center)
        .css_classes(["cam-retry-btn"])
        .visible(false)
        .build();
    status_box.append(&status_icon);
    status_box.append(&status_spinner);
    status_box.append(&status_title);
    status_box.append(&status_desc);
    status_box.append(&status_retry_btn);
    stage_stack.add_named(&status_box, Some("status"));
    stage_stack.set_visible_child_name("status");

    // Envolver el escenario en WindowHandle permite arrastrar la ventana desde cualquier punto
    // libre del vídeo sin necesitar barra de título.
    let stage_handle = WindowHandle::builder().child(&stage_stack).build();
    root_overlay.set_child(Some(&stage_handle));

    // HUD Cairo: cuadrícula 3×3, cuenta atrás y destello de disparo
    let hud_overlay = DrawingArea::builder()
        .hexpand(true)
        .vexpand(true)
        .can_target(false)
        .build();
    root_overlay.add_overlay(&hud_overlay);

    // ---- Cabecera flotante mínima: semáforo a la izquierda | squircle concéntrico a la derecha ----
    let top_chrome = malus_de_ui::lights::window_header(6);
    top_chrome.add_css_class("cam-top-bar");
    top_chrome.set_valign(Align::Start);
    top_chrome.set_hexpand(true);
    top_chrome.append(&GtkBox::builder().hexpand(true).build());

    let timer_pill = GlassPill::new_box();
    timer_pill.add_css_class("cam-active-pill-box");
    timer_pill.set_valign(Align::Center);
    timer_pill.set_visible(false);
    let timer_badge_btn = Button::builder()
        .has_frame(false)
        .tooltip_text(t("camera.timer_tooltip"))
        .css_classes(["cam-active-pill"])
        .build();
    timer_pill.append(&timer_badge_btn);

    let filter_pill = GlassPill::new_box();
    filter_pill.add_css_class("cam-active-pill-box");
    filter_pill.set_valign(Align::Center);
    filter_pill.set_visible(false);
    let filter_badge_btn = Button::builder()
        .has_frame(false)
        .tooltip_text(t("camera.filters_tooltip"))
        .css_classes(["cam-active-pill"])
        .build();
    filter_pill.append(&filter_badge_btn);

    let menu_pill = GlassPill::new_box();
    menu_pill.add_css_class("cam-menu-pill");
    menu_pill.set_spacing(2);
    menu_pill.set_valign(Align::Center);

    let switch_cam_btn = Button::builder()
        .icon_name("camera-switch-symbolic")
        .has_frame(false)
        .tooltip_text(t("camera.select_camera"))
        .css_classes(["cam-menu-btn"])
        .visible(false)
        .build();

    let menu_btn = Button::builder()
        .icon_name("view-more-horizontal-symbolic")
        .has_frame(false)
        .tooltip_text(t("camera.settings"))
        .css_classes(["cam-menu-btn"])
        .build();

    menu_pill.append(&switch_cam_btn);
    menu_pill.append(&menu_btn);

    let menu_popover = Popover::builder()
        .autohide(true)
        .halign(Align::End)
        .build();
    menu_popover.set_parent(&menu_btn);

    top_chrome.append(&timer_pill);
    top_chrome.append(&filter_pill);
    top_chrome.append(&menu_pill);
    let top_handle = WindowHandle::builder()
        .valign(Align::Start)
        .hexpand(true)
        .child(&top_chrome)
        .build();
    root_overlay.add_overlay(&top_handle);

    // Indicador flotante de grabación (solo visible grabando)
    let rec_badge = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(7)
        .halign(Align::Center)
        .valign(Align::Start)
        .css_classes(["cam-rec-badge"])
        .visible(false)
        .build();
    let rec_dot = GtkBox::builder()
        .valign(Align::Center)
        .css_classes(["cam-rec-dot"])
        .build();
    let rec_time_label = Label::builder()
        .label("00:00")
        .css_classes(["cam-rec-time"])
        .build();
    rec_badge.append(&rec_dot);
    rec_badge.append(&rec_time_label);
    root_overlay.add_overlay(&rec_badge);

    // ---- Controles inferiores flotantes minimalistas ----
    let bottom_chrome = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .halign(Align::Fill)
        .valign(Align::End)
        .css_classes(["cam-bottom-scrim"])
        .build();

    // Tira plegable de filtros (oculta por defecto)
    let filters_strip = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(3)
        .halign(Align::Center)
        .css_classes(["cam-filter-strip"])
        .build();
    let mut filter_buttons = Vec::new();
    for &f in ColorFilter::ALL {
        let chip_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(5)
            .valign(Align::Center)
            .build();
        let dot = DrawingArea::builder()
            .content_width(8)
            .content_height(8)
            .valign(Align::Center)
            .build();
        let hex = f.swatch_hex();
        dot.set_draw_func(move |_, cr, w, h| {
            let (r, g, b) = parse_hex(hex);
            cr.arc(
                w as f64 / 2.0,
                h as f64 / 2.0,
                (w.min(h) as f64) / 2.0,
                0.0,
                std::f64::consts::TAU,
            );
            cr.set_source_rgb(r, g, b);
            let _ = cr.fill();
        });
        let lbl = Label::new(Some(t(f.i18n_key())));
        chip_box.append(&dot);
        chip_box.append(&lbl);
        let btn = Button::builder()
            .child(&chip_box)
            .has_frame(false)
            .css_classes(["cam-filter-chip"])
            .build();
        filters_strip.append(&btn);
        filter_buttons.push((f, btn));
    }
    let filters_revealer = Revealer::builder()
        .transition_type(RevealerTransitionType::Crossfade)
        .transition_duration(150)
        .halign(Align::Center)
        .reveal_child(false)
        .child(&filters_strip)
        .build();
    bottom_chrome.append(&filters_revealer);

    // Tira plegable de galería flotante (oculta por defecto)
    let gallery_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(7)
        .valign(Align::Center)
        .build();
    let gallery_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Automatic)
        .vscrollbar_policy(PolicyType::Never)
        .propagate_natural_width(true)
        .max_content_width(520)
        .min_content_height(56)
        .max_content_height(60)
        .css_classes(["cam-gallery-floating"])
        .child(&gallery_box)
        .build();
    let gallery_revealer = Revealer::builder()
        .transition_type(RevealerTransitionType::Crossfade)
        .transition_duration(150)
        .halign(Align::Center)
        .reveal_child(false)
        .child(&gallery_scroll)
        .build();
    bottom_chrome.append(&gallery_revealer);

    // Fila única centrada y simétrica: [ Miniatura ]   ( Disparador )   [ 📷 | 🎥 ]
    let dock_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(22)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();

    // Contenedor izquierdo de ancho equilibrado con el selector derecho
    let left_slot = GtkBox::builder()
        .width_request(76)
        .halign(Align::End)
        .valign(Align::Center)
        .build();
    let thumb_stack = Overlay::new();
    let thumb_placeholder = Image::builder()
        .icon_name("folder-pictures-symbolic")
        .pixel_size(17)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    let thumb_picture = Picture::builder()
        .content_fit(ContentFit::Cover)
        .can_shrink(true)
        .width_request(40)
        .height_request(40)
        .visible(false)
        .build();
    thumb_stack.set_child(Some(&thumb_placeholder));
    thumb_stack.add_overlay(&thumb_picture);
    let thumb_btn = Button::builder()
        .child(&thumb_stack)
        .has_frame(false)
        .halign(Align::End)
        .tooltip_text(t("camera.gallery_tooltip"))
        .css_classes(["cam-thumb-btn"])
        .build();
    left_slot.append(&thumb_btn);

    // Disparador central
    let shutter_art = DrawingArea::builder()
        .content_width(62)
        .content_height(62)
        .can_target(false)
        .build();
    let shutter_btn = Button::builder()
        .child(&shutter_art)
        .has_frame(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .tooltip_text(t("camera.take_photo"))
        .css_classes(["cam-shutter-btn"])
        .build();

    // Selector compacto Foto / Vídeo a la derecha
    let right_slot = GtkBox::builder()
        .width_request(76)
        .halign(Align::Start)
        .valign(Align::Center)
        .build();
    let mode_switch = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(2)
        .css_classes(["cam-mode-switch"])
        .build();
    let photo_mode_btn = Button::builder()
        .icon_name("camera-photo-symbolic")
        .has_frame(false)
        .tooltip_text(t("camera.mode_photo"))
        .css_classes(["cam-mode-icon", "active"])
        .build();
    let video_mode_btn = Button::builder()
        .icon_name("camera-video-symbolic")
        .has_frame(false)
        .tooltip_text(t("camera.mode_video"))
        .css_classes(["cam-mode-icon"])
        .build();
    mode_switch.append(&photo_mode_btn);
    mode_switch.append(&video_mode_btn);
    right_slot.append(&mode_switch);

    dock_row.append(&left_slot);
    dock_row.append(&shutter_btn);
    dock_row.append(&right_slot);
    bottom_chrome.append(&dock_row);
    root_overlay.add_overlay(&bottom_chrome);

    let toast = Toast::new();
    root_overlay.add_overlay(toast.widget());
    window.set_child(Some(&root_overlay));

    let state = Rc::new(CameraApp {
        window: window.clone(),
        prefs: RefCell::new(prefs),
        devices: RefCell::new(Vec::new()),
        selected_device_idx: Cell::new(0),
        active_resolution: Cell::new(Resolution::new(1280, 720)),
        mode: Cell::new(CaptureMode::Photo),
        session: RefCell::new(None),
        recorder: RefCell::new(None),
        rec_started_at: RefCell::new(None),
        rec_timer_source: RefCell::new(None),
        countdown_remaining: Cell::new(0),
        countdown_source: RefCell::new(None),
        flash_alpha: Cell::new(0.0),
        flash_source: RefCell::new(None),
        pointer_inside: Cell::new(true),
        generation: Cell::new(0),
        review_item: RefCell::new(None),
        captures: RefCell::new(Vec::new()),
        stage_stack,
        live_picture,
        review_picture,
        review_video_badge,
        review_copy_btn: review_copy_btn.clone(),
        hud_overlay: hud_overlay.clone(),
        status_icon,
        status_spinner,
        status_title,
        status_desc,
        status_retry_btn: status_retry_btn.clone(),
        top_chrome,
        bottom_chrome,
        timer_pill,
        timer_badge_btn: timer_badge_btn.clone(),
        filter_pill,
        filter_badge_btn: filter_badge_btn.clone(),
        switch_cam_btn: switch_cam_btn.clone(),
        menu_popover: menu_popover.clone(),
        rec_badge,
        rec_dot,
        rec_time_label,
        photo_mode_btn: photo_mode_btn.clone(),
        video_mode_btn: video_mode_btn.clone(),
        shutter_btn: shutter_btn.clone(),
        shutter_art: shutter_art.clone(),
        thumb_picture,
        thumb_placeholder,
        filters_revealer,
        filter_buttons: RefCell::new(filter_buttons),
        gallery_revealer,
        gallery_box,
        toast,
        menu_export: MenuExport::new(),
    });

    // ---- Dibujo del disparador minimalista en Cairo ----
    {
        let st = state.clone();
        shutter_art.set_draw_func(move |_, cr, w, h| {
            let cx = w as f64 / 2.0;
            let cy = h as f64 / 2.0;
            let outer_r = (w.min(h) as f64 / 2.0) - 3.0;
            let flags = st.shutter_btn.state_flags();
            let pressed = flags.contains(StateFlags::ACTIVE);
            let hover = flags.contains(StateFlags::PRELIGHT);
            let is_video = st.mode.get() == CaptureMode::Video;
            let recording = st.recorder.borrow().is_some();
            let counting = st.countdown_remaining.get() > 0;

            // Sombra sutil bajo el anillo para contraste sobre fondos claros
            cr.arc(cx, cy + 1.0, outer_r + 1.0, 0.0, std::f64::consts::TAU);
            cr.set_line_width(4.5);
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.28);
            let _ = cr.stroke();

            // Anillo exterior blanco nítido
            cr.arc(cx, cy, outer_r, 0.0, std::f64::consts::TAU);
            cr.set_line_width(2.8);
            cr.set_source_rgba(1.0, 1.0, 1.0, if hover { 1.0 } else { 0.90 });
            let _ = cr.stroke();

            if recording {
                let side = if pressed { 20.0 } else { 22.0 };
                rounded_rect(cr, cx - side / 2.0, cy - side / 2.0, side, side, 6.0);
                cr.set_source_rgba(1.0, 0.231, 0.188, 1.0);
                let _ = cr.fill();
            } else {
                let inner_r = if pressed {
                    outer_r - 8.5
                } else {
                    outer_r - 5.5
                };
                cr.arc(cx, cy, inner_r, 0.0, std::f64::consts::TAU);
                if counting {
                    cr.set_source_rgba(1.0, 0.839, 0.039, 0.96);
                } else if is_video {
                    cr.set_source_rgba(1.0, 0.231, 0.188, 1.0);
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
                }
                let _ = cr.fill();
            }
        });
    }
    {
        let art = shutter_art.clone();
        shutter_btn.connect_state_flags_changed(move |_, _| art.queue_draw());
    }

    // ---- HUD sobre el visor (cuadrícula 3×3 a sangre completa, cuenta atrás y flash) ----
    {
        let st = state.clone();
        hud_overlay.set_draw_func(move |_, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            if wf < 4.0 || hf < 4.0 {
                return;
            }
            let in_live = st.stage_stack.visible_child_name().as_deref() == Some("live");

            if in_live && st.prefs.borrow().show_grid {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.26);
                cr.set_line_width(1.0);
                for i in 1..=2 {
                    let x = wf * (i as f64 / 3.0);
                    cr.move_to(x, 0.0);
                    cr.line_to(x, hf);
                    let y = hf * (i as f64 / 3.0);
                    cr.move_to(0.0, y);
                    cr.line_to(wf, y);
                }
                let _ = cr.stroke();
            }

            let secs = st.countdown_remaining.get();
            if secs > 0 {
                cr.arc(wf / 2.0, hf / 2.0, 56.0, 0.0, std::f64::consts::TAU);
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.42);
                let _ = cr.fill();

                let text = secs.to_string();
                cr.select_font_face(
                    "Sans",
                    gtk4::cairo::FontSlant::Normal,
                    gtk4::cairo::FontWeight::Bold,
                );
                cr.set_font_size(64.0);
                if let Ok(ext) = cr.text_extents(&text) {
                    let tx = wf / 2.0 - (ext.width() / 2.0 + ext.x_bearing());
                    let ty = hf / 2.0 - (ext.height() / 2.0 + ext.y_bearing());
                    cr.move_to(tx, ty);
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
                    let _ = cr.show_text(&text);
                }
            }

            let flash = st.flash_alpha.get();
            if flash > 0.005 {
                cr.rectangle(0.0, 0.0, wf, hf);
                cr.set_source_rgba(1.0, 1.0, 1.0, flash);
                let _ = cr.fill();
            }
        });
    }

    // ---- Ocultación suave de controles flotantes cuando el cursor sale de la ventana ----
    let motion_ctrl = EventControllerMotion::new();
    {
        let st = state.clone();
        motion_ctrl.connect_enter(move |_, _, _| {
            st.pointer_inside.set(true);
            st.update_chrome_visibility();
        });
    }
    {
        let st = state.clone();
        motion_ctrl.connect_motion(move |_, _, _| {
            if !st.pointer_inside.get() {
                st.pointer_inside.set(true);
                st.update_chrome_visibility();
            }
        });
    }
    {
        let st = state.clone();
        motion_ctrl.connect_leave(move |_| {
            st.pointer_inside.set(false);
            st.update_chrome_visibility();
        });
    }
    window.add_controller(motion_ctrl);

    {
        let st = state.clone();
        menu_popover.connect_closed(move |_| st.update_chrome_visibility());
    }

    // ---- Conexión de señales ----
    {
        let st = state.clone();
        photo_mode_btn.connect_clicked(move |_| st.set_mode(CaptureMode::Photo));
    }
    {
        let st = state.clone();
        video_mode_btn.connect_clicked(move |_| st.set_mode(CaptureMode::Video));
    }
    {
        let st = state.clone();
        timer_badge_btn.connect_clicked(move |_| st.cycle_timer());
    }
    {
        let st = state.clone();
        filter_badge_btn.connect_clicked(move |_| st.toggle_filters_bar());
    }
    {
        let st = state.clone();
        menu_btn.connect_clicked(move |_| st.open_menu_popover());
    }
    {
        let st = state.clone();
        shutter_btn.connect_clicked(move |_| st.trigger_shutter());
    }
    {
        let st = state.clone();
        thumb_btn.connect_clicked(move |_| st.toggle_gallery());
    }
    {
        let st = state.clone();
        switch_cam_btn.connect_clicked(move |_| st.cycle_camera());
    }
    {
        let st = state.clone();
        status_retry_btn.connect_clicked(move |_| st.refresh_cameras());
    }
    {
        let st = state.clone();
        review_back_btn.connect_clicked(move |_| st.close_review());
    }
    {
        let st = state.clone();
        review_open_btn.connect_clicked(move |_| st.open_reviewed_external());
    }
    {
        let st = state.clone();
        review_copy_btn.connect_clicked(move |_| st.copy_reviewed_photo());
    }
    {
        let st = state.clone();
        review_delete_btn.connect_clicked(move |_| st.delete_reviewed_item());
    }

    for &(filter, ref btn) in state.filter_buttons.borrow().iter() {
        let st = state.clone();
        btn.connect_clicked(move |_| st.set_filter(filter));
    }

    // ---- Acciones de aplicación y menú global ----
    register_actions(app, &state);
    state.menu_export.start(app);

    // ---- Atajos de teclado ----
    let key_ctrl = EventControllerKey::new();
    {
        let st = state.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            let ctrl_or_super = mods
                .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK);
            if ctrl_or_super {
                match key {
                    gdk::Key::q | gdk::Key::Q | gdk::Key::w | gdk::Key::W => {
                        st.shutdown();
                        st.window.close();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::r | gdk::Key::R => {
                        st.refresh_cameras();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::o | gdk::Key::O => {
                        st.open_captures_folder();
                        return glib::Propagation::Stop;
                    }
                    _ => return glib::Propagation::Proceed,
                }
            }
            match key {
                gdk::Key::space | gdk::Key::Return | gdk::Key::KP_Enter => {
                    if st.stage_stack.visible_child_name().as_deref() == Some("live") {
                        st.trigger_shutter();
                        return glib::Propagation::Stop;
                    }
                }
                gdk::Key::Escape => {
                    if st.countdown_remaining.get() > 0 {
                        st.cancel_countdown();
                        return glib::Propagation::Stop;
                    }
                    if st.stage_stack.visible_child_name().as_deref() == Some("review") {
                        st.close_review();
                        return glib::Propagation::Stop;
                    }
                    if st.filters_revealer.reveals_child() {
                        st.filters_revealer.set_reveal_child(false);
                        st.sync_ui_state();
                        return glib::Propagation::Stop;
                    }
                    if st.gallery_revealer.reveals_child() {
                        st.gallery_revealer.set_reveal_child(false);
                        st.sync_ui_state();
                        return glib::Propagation::Stop;
                    }
                }
                gdk::Key::m | gdk::Key::M => {
                    st.toggle_mirror();
                    return glib::Propagation::Stop;
                }
                gdk::Key::g | gdk::Key::G => {
                    st.toggle_grid();
                    return glib::Propagation::Stop;
                }
                gdk::Key::t | gdk::Key::T => {
                    st.cycle_timer();
                    return glib::Propagation::Stop;
                }
                gdk::Key::f | gdk::Key::F => {
                    st.toggle_filters_bar();
                    return glib::Propagation::Stop;
                }
                gdk::Key::_1 => {
                    st.set_mode(CaptureMode::Photo);
                    return glib::Propagation::Stop;
                }
                gdk::Key::_2 => {
                    st.set_mode(CaptureMode::Video);
                    return glib::Propagation::Stop;
                }
                _ => {}
            }
            glib::Propagation::Proceed
        });
    }
    window.add_controller(key_ctrl);

    {
        let st = state.clone();
        window.connect_close_request(move |_| {
            st.shutdown();
            glib::Propagation::Proceed
        });
    }

    state.sync_ui_state();
    state.reload_gallery();
    window.present();
    state.refresh_cameras();
}

fn register_actions(app: &Application, state: &Rc<CameraApp>) {
    let add = |name: &str, f: Box<dyn Fn()>| {
        let act = SimpleAction::new(name, None);
        act.connect_activate(move |_, _| f());
        app.add_action(&act);
    };

    {
        let st = state.clone();
        add(
            "about",
            Box::new(move || {
                let app_name = t("camera.app_name");
                let title = tf("camera.about_title", &[("app", app_name)]);
                let version = tf("camera.about_version", &[("version", env!("CARGO_PKG_VERSION"))]);
                about::show(
                    st.window.upcast_ref(),
                    &About {
                        app_id: APP_ID,
                        title: &title,
                        name: app_name,
                        version: &version,
                        copyright: t("camera.about_copyright"),
                        logo: CAMERA_LOGO_SVG,
                    },
                );
            }),
        );
    }
    {
        let st = state.clone();
        add(
            "quit",
            Box::new(move || {
                st.shutdown();
                st.window.close();
            }),
        );
    }
    {
        let st = state.clone();
        add(
            "close",
            Box::new(move || {
                st.shutdown();
                st.window.close();
            }),
        );
    }
    {
        let st = state.clone();
        add("minimize", Box::new(move || st.window.minimize()));
    }
    {
        let st = state.clone();
        add(
            "zoom",
            Box::new(move || {
                if st.window.is_maximized() {
                    st.window.unmaximize();
                } else {
                    st.window.maximize();
                }
            }),
        );
    }
    {
        let st = state.clone();
        add("shutter", Box::new(move || st.trigger_shutter()));
    }
    {
        let st = state.clone();
        add("mode-photo", Box::new(move || st.set_mode(CaptureMode::Photo)));
    }
    {
        let st = state.clone();
        add("mode-video", Box::new(move || st.set_mode(CaptureMode::Video)));
    }
    {
        let st = state.clone();
        add("open-folder", Box::new(move || st.open_captures_folder()));
    }
    {
        let st = state.clone();
        add("toggle-mirror", Box::new(move || st.toggle_mirror()));
    }
    {
        let st = state.clone();
        add("toggle-grid", Box::new(move || st.toggle_grid()));
    }
    {
        let st = state.clone();
        add("toggle-filters", Box::new(move || st.toggle_filters_bar()));
    }
    {
        let st = state.clone();
        add("toggle-gallery", Box::new(move || st.toggle_gallery()));
    }
    {
        let st = state.clone();
        add("toggle-mic", Box::new(move || st.toggle_mic()));
    }
    {
        let st = state.clone();
        add("refresh-cameras", Box::new(move || st.refresh_cameras()));
    }
}

impl CameraApp {
    fn update_chrome_visibility(&self) {
        let in_live = self.stage_stack.visible_child_name().as_deref() == Some("live");
        let in_review = self.stage_stack.visible_child_name().as_deref() == Some("review");

        // En modo revisión, ocultamos los controles inferiores del disparador para dejar paso a la barra de revisión.
        self.bottom_chrome.set_visible(!in_review);

        let keep_visible = !in_live
            || self.pointer_inside.get()
            || self.recorder.borrow().is_some()
            || self.countdown_remaining.get() > 0
            || self.menu_popover.is_visible()
            || self.filters_revealer.reveals_child()
            || self.gallery_revealer.reveals_child();

        if keep_visible {
            self.top_chrome.remove_css_class("cam-chrome-idle");
            self.bottom_chrome.remove_css_class("cam-chrome-idle");
        } else {
            self.top_chrome.add_css_class("cam-chrome-idle");
            self.bottom_chrome.add_css_class("cam-chrome-idle");
        }
    }

    fn sync_ui_state(&self) {
        let prefs = self.prefs.borrow();
        let is_video = self.mode.get() == CaptureMode::Video;
        let recording = self.recorder.borrow().is_some();

        if is_video {
            self.photo_mode_btn.remove_css_class("active");
            self.video_mode_btn.add_css_class("active");
        } else {
            self.video_mode_btn.remove_css_class("active");
            self.photo_mode_btn.add_css_class("active");
        }

        if prefs.timer_secs > 0 {
            self.timer_badge_btn
                .set_label(&format!("{}s", prefs.timer_secs));
            self.timer_pill.set_visible(true);
        } else {
            self.timer_pill.set_visible(false);
        }

        if prefs.filter != ColorFilter::Normal {
            self.filter_badge_btn.set_label(t(prefs.filter.i18n_key()));
            self.filter_pill.set_visible(true);
        } else {
            self.filter_pill.set_visible(false);
        }

        for &(f, ref btn) in self.filter_buttons.borrow().iter() {
            if f == prefs.filter {
                btn.add_css_class("active");
            } else {
                btn.remove_css_class("active");
            }
        }

        let tip = if self.countdown_remaining.get() > 0 {
            t("camera.cancel_timer")
        } else if is_video {
            if recording {
                t("camera.stop_recording")
            } else {
                t("camera.start_recording")
            }
        } else {
            t("camera.take_photo")
        };
        self.shutter_btn.set_tooltip_text(Some(tip));
        self.shutter_art.queue_draw();
        self.hud_overlay.queue_draw();
        self.update_chrome_visibility();

        self.menu_export.set_state(MenuState {
            video_mode: is_video,
            recording,
            mirror: prefs.mirror,
            show_grid: prefs.show_grid,
            show_filters: self.filters_revealer.reveals_child(),
            show_gallery: self.gallery_revealer.reveals_child(),
            mic_enabled: prefs.mic_enabled,
        });
    }

    fn show_status(&self, loading: bool, title: &str, desc: &str, can_retry: bool) {
        self.status_icon.set_visible(!loading);
        self.status_spinner.set_visible(loading);
        if loading {
            self.status_spinner.start();
        } else {
            self.status_spinner.stop();
        }
        self.status_title.set_label(title);
        self.status_desc.set_label(desc);
        self.status_desc.set_visible(!desc.is_empty());
        self.status_retry_btn.set_visible(can_retry);
        self.stage_stack.set_visible_child_name("status");
        self.update_chrome_visibility();
    }

    fn refresh_cameras(self: &Rc<Self>) {
        if self.recorder.borrow().is_some() {
            self.stop_recording();
        }
        self.cancel_countdown();
        *self.session.borrow_mut() = None;
        self.show_status(true, t("camera.camera_connecting"), "", false);

        let (tx, rx) = async_channel::bounded::<Vec<CameraDevice>>(1);
        std::thread::spawn(move || {
            let found = discover_cameras();
            let _ = tx.send_blocking(found);
        });

        let st = self.clone();
        glib::spawn_future_local(async move {
            let Ok(found) = rx.recv().await else { return };
            st.switch_cam_btn.set_visible(found.len() > 1);

            if found.is_empty() {
                *st.devices.borrow_mut() = Vec::new();
                st.show_status(
                    false,
                    t("camera.no_camera_title"),
                    t("camera.no_camera_desc"),
                    true,
                );
                return;
            }

            let pref_dev = st.prefs.borrow().preferred_device.clone();
            let chosen_idx = pref_dev
                .as_deref()
                .and_then(|pref| {
                    found
                        .iter()
                        .position(|d| d.path.to_string_lossy() == pref || d.card_name == pref)
                })
                .unwrap_or(0);

            let res = found[chosen_idx].pick_resolution(st.prefs.borrow().preferred_resolution());
            *st.devices.borrow_mut() = found;
            st.selected_device_idx.set(chosen_idx);
            st.active_resolution.set(res);
            st.start_selected_camera();
        });
    }

    fn start_selected_camera(self: &Rc<Self>) {
        if self.recorder.borrow().is_some() {
            self.stop_recording();
        }
        self.cancel_countdown();
        *self.session.borrow_mut() = None;

        let device = {
            let devs = self.devices.borrow();
            devs.get(self.selected_device_idx.get()).cloned()
        };
        let Some(dev) = device else {
            self.show_status(
                false,
                t("camera.no_camera_title"),
                t("camera.no_camera_desc"),
                true,
            );
            return;
        };

        let res = self.active_resolution.get();
        self.show_status(true, t("camera.camera_connecting"), "", false);

        let (mirror, filter) = {
            let p = self.prefs.borrow();
            (p.mirror, p.filter)
        };

        match CameraSession::start(&dev.path, res, mirror, filter) {
            Ok((session, rx)) => {
                let gen = self.generation.get().wrapping_add(1);
                self.generation.set(gen);
                *self.session.borrow_mut() = Some(session);

                let st = self.clone();
                let mut first_frame = true;
                glib::spawn_future_local(async move {
                    while let Ok(event) = rx.recv().await {
                        if st.generation.get() != gen {
                            return;
                        }
                        match event {
                            CaptureEvent::Frame(frame) => {
                                let bytes = glib::Bytes::from_owned(frame.data);
                                let stride = (frame.width * 3) as usize;
                                let texture = gdk::MemoryTexture::new(
                                    frame.width as i32,
                                    frame.height as i32,
                                    gdk::MemoryFormat::R8g8b8,
                                    &bytes,
                                    stride,
                                );
                                st.live_picture.set_paintable(Some(&texture));
                                if first_frame {
                                    first_frame = false;
                                    if st.stage_stack.visible_child_name().as_deref() != Some("review")
                                    {
                                        st.stage_stack.set_visible_child_name("live");
                                    }
                                    st.update_chrome_visibility();
                                    st.hud_overlay.queue_draw();
                                }
                            }
                            CaptureEvent::Error(detail) => {
                                if !detail.is_empty() {
                                    tracing::warn!("Error de captura de cámara: {detail}");
                                }
                                *st.session.borrow_mut() = None;
                                st.show_status(
                                    false,
                                    t("camera.camera_error_title"),
                                    t("camera.camera_error_desc"),
                                    true,
                                );
                                return;
                            }
                        }
                    }
                });
            }
            Err(err) => {
                tracing::warn!("No se pudo arrancar ffmpeg v4l2: {err}");
                self.show_status(
                    false,
                    t("camera.camera_error_title"),
                    t("camera.camera_error_desc"),
                    true,
                );
            }
        }
    }

    fn set_mode(&self, mode: CaptureMode) {
        if self.mode.get() == mode || self.recorder.borrow().is_some() {
            return;
        }
        self.cancel_countdown();
        self.mode.set(mode);
        self.sync_ui_state();
    }

    fn toggle_mirror(&self) {
        let enabled = {
            let mut p = self.prefs.borrow_mut();
            p.mirror = !p.mirror;
            store::save(&p);
            p.mirror
        };
        if let Some(ref session) = *self.session.borrow() {
            session.set_mirror(enabled);
        }
        self.sync_ui_state();
    }

    fn toggle_grid(&self) {
        {
            let mut p = self.prefs.borrow_mut();
            p.show_grid = !p.show_grid;
            store::save(&p);
        }
        self.sync_ui_state();
    }

    fn cycle_timer(&self) {
        self.cancel_countdown();
        {
            let mut p = self.prefs.borrow_mut();
            p.cycle_timer();
            store::save(&p);
        }
        self.sync_ui_state();
    }

    fn toggle_mic(&self) {
        if self.recorder.borrow().is_some() {
            return;
        }
        {
            let mut p = self.prefs.borrow_mut();
            p.mic_enabled = !p.mic_enabled;
            store::save(&p);
        }
        self.sync_ui_state();
    }

    fn set_filter(&self, filter: ColorFilter) {
        {
            let mut p = self.prefs.borrow_mut();
            p.filter = filter;
            store::save(&p);
        }
        if let Some(ref session) = *self.session.borrow() {
            session.set_filter(filter);
        }
        self.sync_ui_state();
    }

    fn toggle_filters_bar(&self) {
        let next = !self.filters_revealer.reveals_child();
        if next {
            self.gallery_revealer.set_reveal_child(false);
        }
        self.filters_revealer.set_reveal_child(next);
        self.sync_ui_state();
    }

    fn toggle_gallery(self: &Rc<Self>) {
        let next = !self.gallery_revealer.reveals_child();
        if next {
            self.filters_revealer.set_reveal_child(false);
            self.reload_gallery();
        }
        self.gallery_revealer.set_reveal_child(next);
        self.sync_ui_state();
    }

    fn cycle_camera(self: &Rc<Self>) {
        let count = self.devices.borrow().len();
        if count <= 1 {
            return;
        }
        let next = (self.selected_device_idx.get() + 1) % count;
        self.select_camera(next);
    }

    fn select_camera(self: &Rc<Self>, idx: usize) {
        let Some(dev) = self.devices.borrow().get(idx).cloned() else {
            return;
        };
        self.selected_device_idx.set(idx);
        let res = dev.pick_resolution(self.prefs.borrow().preferred_resolution());
        self.active_resolution.set(res);
        {
            let mut p = self.prefs.borrow_mut();
            p.preferred_device = Some(dev.path.to_string_lossy().into_owned());
            store::save(&p);
        }
        self.start_selected_camera();
    }

    fn select_resolution(self: &Rc<Self>, res: Resolution) {
        if self.active_resolution.get() == res {
            return;
        }
        self.active_resolution.set(res);
        {
            let mut p = self.prefs.borrow_mut();
            p.set_preferred_resolution(res);
            store::save(&p);
        }
        self.start_selected_camera();
    }

    fn open_menu_popover(self: &Rc<Self>) {
        let menu_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .build();

        let (mirror, grid, timer_secs, mic_enabled) = {
            let p = self.prefs.borrow();
            (p.mirror, p.show_grid, p.timer_secs, p.mic_enabled)
        };
        let filters_open = self.filters_revealer.reveals_child();

        let mk_toggle = |checked: bool, label: String| {
            let prefix = if checked { "✓ " } else { "    " };
            Button::builder()
                .label(format!("{prefix}{label}"))
                .has_frame(false)
                .build()
        };

        // Opciones rápidas
        let mirror_row = mk_toggle(mirror, t("camera.mirror").to_string());
        {
            let st = self.clone();
            let pop = self.menu_popover.clone();
            mirror_row.connect_clicked(move |_| {
                pop.popdown();
                st.toggle_mirror();
            });
        }
        menu_box.append(&mirror_row);

        let grid_row = mk_toggle(grid, t("camera.grid").to_string());
        {
            let st = self.clone();
            let pop = self.menu_popover.clone();
            grid_row.connect_clicked(move |_| {
                pop.popdown();
                st.toggle_grid();
            });
        }
        menu_box.append(&grid_row);

        let timer_text = match timer_secs {
            3 => t("camera.timer_3s"),
            10 => t("camera.timer_10s"),
            _ => t("camera.timer_off"),
        };
        let timer_row = mk_toggle(timer_secs > 0, timer_text.to_string());
        {
            let st = self.clone();
            let pop = self.menu_popover.clone();
            timer_row.connect_clicked(move |_| {
                pop.popdown();
                st.cycle_timer();
            });
        }
        menu_box.append(&timer_row);

        let filters_row = mk_toggle(filters_open, t("camera.filters").to_string());
        {
            let st = self.clone();
            let pop = self.menu_popover.clone();
            filters_row.connect_clicked(move |_| {
                pop.popdown();
                st.toggle_filters_bar();
            });
        }
        menu_box.append(&filters_row);

        let mic_row = mk_toggle(
            mic_enabled,
            if mic_enabled {
                t("camera.mic_on").to_string()
            } else {
                t("camera.mic_off").to_string()
            },
        );
        {
            let st = self.clone();
            let pop = self.menu_popover.clone();
            mic_row.connect_clicked(move |_| {
                pop.popdown();
                st.toggle_mic();
            });
        }
        menu_box.append(&mic_row);

        // Cámaras
        menu_box.append(&Separator::new(Orientation::Horizontal));
        menu_box.append(&malus_de_ui::bubble::heading(t("camera.select_camera")));

        let devices = self.devices.borrow().clone();
        let active_idx = self.selected_device_idx.get();
        for (idx, dev) in devices.iter().enumerate() {
            let btn = mk_toggle(idx == active_idx, dev.display_name.clone());
            let st = self.clone();
            let pop = self.menu_popover.clone();
            btn.connect_clicked(move |_| {
                pop.popdown();
                st.select_camera(idx);
            });
            menu_box.append(&btn);
        }

        let refresh_btn = Button::builder()
            .label(format!("    {}", t("camera.refresh_cameras")))
            .has_frame(false)
            .build();
        {
            let st = self.clone();
            let pop = self.menu_popover.clone();
            refresh_btn.connect_clicked(move |_| {
                pop.popdown();
                st.refresh_cameras();
            });
        }
        menu_box.append(&refresh_btn);

        // Resoluciones de la cámara activa
        if let Some(dev) = devices.get(active_idx) {
            menu_box.append(&Separator::new(Orientation::Horizontal));
            menu_box.append(&malus_de_ui::bubble::heading(t("camera.resolution")));

            let current_res = self.active_resolution.get();
            for &res in dev.resolutions.iter().take(5) {
                let btn = mk_toggle(res == current_res, res.label());
                let st = self.clone();
                let pop = self.menu_popover.clone();
                btn.connect_clicked(move |_| {
                    pop.popdown();
                    st.select_resolution(res);
                });
                menu_box.append(&btn);
            }
        }

        menu_box.append(&Separator::new(Orientation::Horizontal));
        let folder_item = Button::builder()
            .label(format!("    {}", t("camera.open_folder")))
            .has_frame(false)
            .build();
        {
            let st = self.clone();
            let pop = self.menu_popover.clone();
            folder_item.connect_clicked(move |_| {
                pop.popdown();
                st.open_captures_folder();
            });
        }
        menu_box.append(&folder_item);

        malus_de_ui::popover::set_menu_content(&self.menu_popover, &menu_box);
        self.menu_popover.popup();
        self.update_chrome_visibility();
    }

    fn trigger_shutter(self: &Rc<Self>) {
        if self.session.borrow().is_none() {
            return;
        }
        if self.stage_stack.visible_child_name().as_deref() == Some("review") {
            self.close_review();
            return;
        }
        if self.recorder.borrow().is_some() {
            self.stop_recording();
            return;
        }
        if self.countdown_remaining.get() > 0 {
            self.cancel_countdown();
            return;
        }

        let timer_secs = self.prefs.borrow().timer_secs;
        if timer_secs > 0 {
            self.start_countdown(timer_secs);
        } else {
            self.execute_capture_now();
        }
    }

    fn start_countdown(self: &Rc<Self>, secs: u8) {
        self.countdown_remaining.set(secs);
        self.sync_ui_state();

        let st = self.clone();
        let id = glib::timeout_add_seconds_local(1, move || {
            let rem = st.countdown_remaining.get();
            if rem <= 1 {
                st.countdown_remaining.set(0);
                *st.countdown_source.borrow_mut() = None;
                st.sync_ui_state();
                st.execute_capture_now();
                glib::ControlFlow::Break
            } else {
                st.countdown_remaining.set(rem - 1);
                st.hud_overlay.queue_draw();
                glib::ControlFlow::Continue
            }
        });
        *self.countdown_source.borrow_mut() = Some(id);
    }

    fn cancel_countdown(&self) {
        if let Some(id) = self.countdown_source.borrow_mut().take() {
            id.remove();
        }
        if self.countdown_remaining.get() > 0 {
            self.countdown_remaining.set(0);
            self.sync_ui_state();
        }
    }

    fn execute_capture_now(self: &Rc<Self>) {
        match self.mode.get() {
            CaptureMode::Photo => self.capture_photo(),
            CaptureMode::Video => self.start_recording(),
        }
    }

    fn trigger_flash(self: &Rc<Self>) {
        if let Some(id) = self.flash_source.borrow_mut().take() {
            id.remove();
        }
        self.flash_alpha.set(0.78);
        self.hud_overlay.queue_draw();

        let st = self.clone();
        let id = glib::timeout_add_local(Duration::from_millis(16), move || {
            let next = st.flash_alpha.get() - 0.08;
            if next <= 0.0 {
                st.flash_alpha.set(0.0);
                *st.flash_source.borrow_mut() = None;
                st.hud_overlay.queue_draw();
                glib::ControlFlow::Break
            } else {
                st.flash_alpha.set(next);
                st.hud_overlay.queue_draw();
                glib::ControlFlow::Continue
            }
        });
        *self.flash_source.borrow_mut() = Some(id);
    }

    fn capture_photo(self: &Rc<Self>) {
        let frame = self
            .session
            .borrow()
            .as_ref()
            .and_then(|s| s.latest_frame());
        let Some(frame) = frame else {
            self.toast.show(t("camera.photo_error"));
            return;
        };

        self.trigger_flash();
        alert_sound::play_effect(Effect::Screenshot);

        let (tx, rx) = async_channel::bounded::<Result<PathBuf, String>>(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(gallery::save_photo(&frame));
        });

        let st = self.clone();
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok(_path)) => {
                    st.toast.show(t("camera.photo_saved"));
                    st.reload_gallery();
                }
                Ok(Err(err)) => {
                    tracing::warn!("Error guardando foto: {err}");
                    st.toast.show(t("camera.photo_error"));
                }
                Err(_) => {}
            }
        });
    }

    fn start_recording(self: &Rc<Self>) {
        let Some(res) = self.session.borrow().as_ref().map(|s| s.resolution()) else {
            return;
        };
        let encoder = detect_video_encoder();
        let dest = gallery::next_capture_path(MediaKind::Video, encoder);
        let with_audio = self.prefs.borrow().mic_enabled;

        match VideoRecorder::start(dest, res.width, res.height, with_audio) {
            Ok((rec, feed)) => {
                if let Some(ref session) = *self.session.borrow() {
                    session.set_recorder_feed(Some(feed));
                }
                *self.recorder.borrow_mut() = Some(rec);
                *self.rec_started_at.borrow_mut() = Some(Instant::now());
                self.rec_time_label.set_label("00:00");
                self.rec_badge.set_visible(true);
                self.sync_ui_state();

                let st = self.clone();
                let mut blink = false;
                let id = glib::timeout_add_local(Duration::from_millis(500), move || {
                    let Some(started) = *st.rec_started_at.borrow() else {
                        return glib::ControlFlow::Break;
                    };
                    let secs = started.elapsed().as_secs();
                    st.rec_time_label
                        .set_label(&format!("{:02}:{:02}", secs / 60, secs % 60));
                    blink = !blink;
                    if blink {
                        st.rec_dot.add_css_class("dim");
                    } else {
                        st.rec_dot.remove_css_class("dim");
                    }
                    glib::ControlFlow::Continue
                });
                *self.rec_timer_source.borrow_mut() = Some(id);
            }
            Err(err) => {
                tracing::warn!("Error iniciando grabación de vídeo: {err}");
                self.toast.show(t("camera.video_error"));
            }
        }
    }

    fn stop_recording(self: &Rc<Self>) {
        if let Some(id) = self.rec_timer_source.borrow_mut().take() {
            id.remove();
        }
        *self.rec_started_at.borrow_mut() = None;
        self.rec_badge.set_visible(false);
        self.rec_dot.remove_css_class("dim");

        if let Some(ref session) = *self.session.borrow() {
            session.set_recorder_feed(None);
        }

        let Some(rec) = self.recorder.borrow_mut().take() else {
            self.sync_ui_state();
            return;
        };
        self.sync_ui_state();

        let (tx, rx) = async_channel::bounded::<Result<PathBuf, String>>(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(rec.stop());
        });

        let st = self.clone();
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok(_path)) => {
                    st.toast.show(t("camera.video_saved"));
                    st.reload_gallery();
                }
                Ok(Err(err)) => {
                    tracing::warn!("Error cerrando grabación: {err}");
                    st.toast.show(t("camera.video_error"));
                }
                Err(_) => {}
            }
        });
    }

    fn reload_gallery(self: &Rc<Self>) {
        let items = gallery::list_captures(24);
        *self.captures.borrow_mut() = items.clone();

        if let Some(first) = items.first() {
            self.load_thumbnail_into(
                &first.path,
                first.kind,
                &self.thumb_picture,
                Some(&self.thumb_placeholder),
            );
        } else {
            self.thumb_picture.set_visible(false);
            self.thumb_placeholder.set_visible(true);
        }

        while let Some(child) = self.gallery_box.first_child() {
            self.gallery_box.remove(&child);
        }

        if items.is_empty() {
            let empty = Label::builder()
                .label(t("camera.gallery_empty"))
                .hexpand(true)
                .halign(Align::Center)
                .css_classes(["cam-gallery-empty"])
                .build();
            self.gallery_box.append(&empty);
            return;
        }

        let selected_path = self.review_item.borrow().as_ref().map(|i| i.path.clone());
        for item in items {
            let ov = Overlay::new();
            let pic = Picture::builder()
                .width_request(68)
                .height_request(46)
                .can_shrink(true)
                .content_fit(ContentFit::Cover)
                .build();
            ov.set_child(Some(&pic));
            if item.kind == MediaKind::Video {
                let badge = Label::builder()
                    .label(t("camera.video_badge"))
                    .halign(Align::End)
                    .valign(Align::End)
                    .css_classes(["cam-video-pill"])
                    .build();
                ov.add_overlay(&badge);
            }
            self.load_thumbnail_into(&item.path, item.kind, &pic, None);

            let btn = Button::builder()
                .child(&ov)
                .has_frame(false)
                .css_classes(["cam-film-item"])
                .build();
            if selected_path.as_deref() == Some(item.path.as_path()) {
                btn.add_css_class("selected");
            }
            let st = self.clone();
            btn.connect_clicked(move |_| st.open_review(item.clone()));
            self.gallery_box.append(&btn);
        }
    }

    fn load_thumbnail_into(
        &self,
        path: &PathBuf,
        kind: MediaKind,
        picture: &Picture,
        placeholder: Option<&Image>,
    ) {
        if kind == MediaKind::Photo {
            if let Ok(pb) = gdk_pixbuf::Pixbuf::from_file_at_scale(path, 140, 100, true) {
                let tex = gdk::Texture::for_pixbuf(&pb);
                picture.set_paintable(Some(&tex));
                picture.set_visible(true);
                if let Some(ph) = placeholder {
                    ph.set_visible(false);
                }
            }
        } else {
            let video_path = path.clone();
            let pic = picture.downgrade();
            let ph = placeholder.map(|i| i.downgrade());
            let (tx, rx) = async_channel::bounded::<Option<PathBuf>>(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(gallery::video_thumbnail(&video_path));
            });
            glib::spawn_future_local(async move {
                if let Ok(Some(thumb)) = rx.recv().await {
                    if let Ok(pb) = gdk_pixbuf::Pixbuf::from_file_at_scale(&thumb, 140, 100, true)
                    {
                        let tex = gdk::Texture::for_pixbuf(&pb);
                        if let Some(p) = pic.upgrade() {
                            p.set_paintable(Some(&tex));
                            p.set_visible(true);
                        }
                        if let Some(Some(placeholder)) = ph.map(|w| w.upgrade()) {
                            placeholder.set_visible(false);
                        }
                    }
                }
            });
        }
    }

    fn open_review(&self, item: MediaItem) {
        let is_video = item.kind == MediaKind::Video;
        self.review_video_badge.set_visible(is_video);
        self.review_copy_btn.set_visible(!is_video);
        *self.review_item.borrow_mut() = Some(item.clone());
        self.gallery_revealer.set_reveal_child(false);
        self.filters_revealer.set_reveal_child(false);

        if is_video {
            let path = item.path.clone();
            let pic = self.review_picture.downgrade();
            let (tx, rx) = async_channel::bounded::<Option<PathBuf>>(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(gallery::video_thumbnail(&path));
            });
            glib::spawn_future_local(async move {
                if let Ok(Some(thumb)) = rx.recv().await {
                    if let Ok(tex) = gdk::Texture::from_filename(&thumb) {
                        if let Some(p) = pic.upgrade() {
                            p.set_paintable(Some(&tex));
                        }
                    }
                }
            });
        } else if let Ok(tex) = gdk::Texture::from_filename(&item.path) {
            self.review_picture.set_paintable(Some(&tex));
        }
        self.stage_stack.set_visible_child_name("review");
        self.update_chrome_visibility();
        self.hud_overlay.queue_draw();
    }

    fn close_review(&self) {
        *self.review_item.borrow_mut() = None;
        if self.session.borrow().is_some() {
            self.stage_stack.set_visible_child_name("live");
        } else {
            self.stage_stack.set_visible_child_name("status");
        }
        self.update_chrome_visibility();
        self.hud_overlay.queue_draw();
    }

    fn open_reviewed_external(&self) {
        let Some(item) = self.review_item.borrow().clone() else {
            return;
        };
        let uri = gtk4::gio::File::for_path(&item.path).uri();
        let _ = gtk4::gio::AppInfo::launch_default_for_uri(&uri, gtk4::gio::AppLaunchContext::NONE);
    }

    fn copy_reviewed_photo(&self) {
        let Some(item) = self.review_item.borrow().clone() else {
            return;
        };
        if item.kind != MediaKind::Photo {
            return;
        }
        if let Ok(tex) = gdk::Texture::from_filename(&item.path) {
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_texture(&tex);
                self.toast.show(t("camera.copied_clipboard"));
            }
        }
    }

    fn delete_reviewed_item(self: &Rc<Self>) {
        let Some(item) = self.review_item.borrow_mut().take() else {
            return;
        };
        if std::fs::remove_file(&item.path).is_ok() {
            self.toast.show(t("camera.deleted_item"));
        }
        self.close_review();
        self.reload_gallery();
    }

    fn open_captures_folder(&self) {
        let dir = gallery::captures_dir();
        let _ = std::fs::create_dir_all(&dir);
        let uri = gtk4::gio::File::for_path(&dir).uri();
        let _ = gtk4::gio::AppInfo::launch_default_for_uri(&uri, gtk4::gio::AppLaunchContext::NONE);
    }

    fn shutdown(&self) {
        self.cancel_countdown();
        if let Some(id) = self.rec_timer_source.borrow_mut().take() {
            id.remove();
        }
        if let Some(id) = self.flash_source.borrow_mut().take() {
            id.remove();
        }
        if let Some(ref session) = *self.session.borrow() {
            session.set_recorder_feed(None);
        }
        if let Some(rec) = self.recorder.borrow_mut().take() {
            let _ = rec.stop();
        }
        *self.session.borrow_mut() = None;
    }
}

fn rounded_rect(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(
        x + r,
        y + h - r,
        r,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    );
    cr.arc(
        x + r,
        y + r,
        r,
        std::f64::consts::PI,
        3.0 * std::f64::consts::FRAC_PI_2,
    );
    cr.close_path();
}

fn parse_hex(hex: &str) -> (f64, f64, f64) {
    let clean = hex.trim_start_matches('#');
    if clean.len() == 6 {
        let r = u8::from_str_radix(&clean[0..2], 16).unwrap_or(255) as f64 / 255.0;
        let g = u8::from_str_radix(&clean[2..4], 16).unwrap_or(255) as f64 / 255.0;
        let b = u8::from_str_radix(&clean[4..6], 16).unwrap_or(255) as f64 / 255.0;
        return (r, g, b);
    }
    (1.0, 1.0, 1.0)
}
