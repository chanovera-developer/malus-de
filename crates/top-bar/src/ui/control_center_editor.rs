//! La galería de «Editar controles»: barra lateral con las categorías y, a la derecha, los controles
//! que se pueden arrastrar al Centro de Control o a la barra de menús.

use gtk4::cairo::LinearGradient;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerKey, Grid, Label, Orientation, Overlay,
    PolicyType, ScrolledWindow, SearchEntry, Window,
};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};
use malus_de_common::config::{
    ControlCategory, ControlCenterConfig, ControlWidgetKind, MenuBarConfig, SUGGESTED_CONTROLS,
};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcClient, IpcMessage, GALLERY_CLOSE_MS};
use malus_de_ui::frosted_header::{
    glass_bottom_fade_range, scroll_frost_strength, FrostedHeaderKind, FrostedHeaderOverlay, SIDEBAR_SCROLL_RAMP_PX,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::ui::cc_art::Art;
use crate::ui::cc_controls::unavailable_reason;
use crate::ui::cc_canvas::MorphRect;
use crate::ui::cc_dnd::{
    attach_drag_source_with_preview, compositor_glass, glass_anim, on_glass_change,
    register_cc_text_contrast_widget, squircle_path, DragPayload,
};
use crate::ui::control_center::glass_region;
use crate::ui::cc_glyphs::{CcGlyph, Glyph};
use crate::ui::cc_tiles::gallery_tile;

const WIDTH: i32 = 736;
/// Alto deseado y lo que se deja libre arriba y abajo en pantallas pequeñas.
const HEIGHT: i32 = 750;
const SCREEN_MARGIN: i32 = 120;
const SIDEBAR_WIDTH: i32 = 245;
/// Esquina squircle de la ventana; la dibuja el compositor (`draw_editor_panel`).
const RADIUS: f64 = 34.0;
/// Lo que se separan de su borde el buscador y «Listo», y su alto. Su esquina es la de la ventana menos
/// esa separación: así las dos curvas son concéntricas.
const INSET: i32 = 20;
const FIELD_HEIGHT: i32 = 28;
const FOOTER_HEIGHT: i32 = 73;
const FIELD_RADIUS: f64 = RADIUS - INSET as f64;
/// Franjas de arriba y de abajo en las que se desvanecen los controles al desplazar la lista, y lo que baja
/// además la de arriba. Con el desenfoque, son las de las barras laterales de Ajustes y Branches.
const TOP_FADE: i32 = 44;
const BOTTOM_FADE: f32 = 36.0;
const FADE_FEATHER: f32 = 4.0;
const FADE_BLUR: f32 = 24.0;
/// Lo que asoma la marca «+» de la esquina de una tarjeta.
const BADGE_OUTSET: i32 = 4;
/// Lado de una celda y separación, como en el Centro de Control.
const CELL: i32 = 64;
const GAP: i32 = 12;

type Rgb = (f64, f64, f64);

const BLUE: Rgb = (0.17, 0.47, 0.86);
const GRAY: Rgb = (0.42, 0.42, 0.45);
const DARK: Rgb = (0.17, 0.17, 0.19);
const PINK: Rgb = (0.86, 0.27, 0.40);
const INDIGO: Rgb = (0.37, 0.36, 0.78);

/// Glifo, escala y color de la insignia de una categoría.
fn badge_look(category: ControlCategory) -> (Glyph, f64, Rgb) {
    use ControlCategory as C;
    let art = |art, color| (Glyph::Art(art), 0.70, color);
    match category {
        C::NowPlaying => art(Art::MusicNote, PINK),
        C::Shortcuts => art(Art::Shortcut, INDIGO),
        C::Battery => art(Art::Battery(100, false), (0.24, 0.66, 0.36)),
        C::Lock => art(Art::Padlock, GRAY),
        C::FastUser => art(Art::Person, BLUE),
        C::Capture => art(Art::CaptureScreen, GRAY),
        C::Home => art(Art::House, (0.88, 0.55, 0.20)),
        C::Connectivity => (Glyph::Wifi(3), 0.78, BLUE),
        C::Focus => (Glyph::Moon, 0.78, INDIGO),
        C::Desktop => art(Art::AppWindows, BLUE),
        C::Notes => art(Art::Note, (0.85, 0.66, 0.18)),
        C::VoiceNotes => art(Art::Waveform, (0.80, 0.27, 0.27)),
        C::Display => (Glyph::SunBig, 0.86, BLUE),
        C::Clock => art(Art::Stopwatch, DARK),
        C::Performance => art(Art::Gauge(2), (0.13, 0.55, 0.56)),
        C::Sound => (Glyph::SpeakerWaves(3), 0.76, PINK),
        C::Keyboard => art(Art::Keyboard, GRAY),
        C::Utilities => art(Art::Calculator, GRAY),
        C::A11y => art(Art::Accessibility, BLUE),
        C::A11yHearing => art(Art::Ear, BLUE),
        C::A11yMotor => art(Art::Hand, BLUE),
        C::A11yVision => art(Art::Eye, BLUE),
    }
}

pub struct ControlCenterEditorHandle {
    pub window: Window,
    search: SearchEntry,
    refresh_cards: Rc<dyn Fn()>,
    /// Oculta la ventana cuando el compositor termina de animar su cierre.
    closing: Rc<RefCell<Option<glib::SourceId>>>,
}

fn announce(shown: bool) {
    let _ = IpcClient::send_command(IpcMessage::ControlGalleryShown { shown });
}

impl ControlCenterEditorHandle {
    /// Se abre en `monitor`, el del Centro de Control.
    pub fn show(&self, monitor: Option<gtk4::gdk::Monitor>) {
        if let Some(timer) = self.closing.take() {
            timer.remove();
        }
        (self.refresh_cards)();
        announce(true);
        // Ya a la vista, cambiarla de pantalla la volvería a crear.
        if let Some(monitor) = monitor.filter(|_| !self.window.is_visible() && gtk4_layer_shell::is_supported()) {
            self.window.set_monitor(&monitor);
        }
        self.window.present();
        // Listo para escribir: sin esto, el foco iría a la primera categoría.
        self.search.grab_focus();
    }

    pub fn hide(&self) {
        if !self.window.is_visible() || self.closing.borrow().is_some() {
            return;
        }
        announce(false);
        let (window, closing) = (self.window.clone(), self.closing.clone());
        // Un par de fotogramas de más: hasta que se oculta, el compositor la mantiene invisible.
        let wait = std::time::Duration::from_millis(GALLERY_CLOSE_MS + 30);
        self.closing.replace(Some(glib::timeout_add_local_once(wait, move || {
            closing.take();
            window.set_visible(false);
        })));
    }

    pub fn refresh(&self) {
        (self.refresh_cards)();
    }

    pub fn sync_theme(&self, is_dark: bool) {
        if is_dark {
            self.window.remove_css_class("light-mode");
        } else {
            self.window.add_css_class("light-mode");
        }
    }
}

pub fn create_control_center_editor_window(
    app: Option<&gtk4::Application>,
    on_config_changed: Rc<dyn Fn()>,
    on_done: Rc<dyn Fn()>,
) -> ControlCenterEditorHandle {
    let height = window_height();
    let mut win_builder = Window::builder()
        .title(t("cc_editor.window_title"))
        .decorated(false)
        .resizable(false)
        .default_width(WIDTH)
        .default_height(height)
        // Las tarjetas son las del Centro de Control, con su misma hoja de estilo.
        .css_classes(["cc-editor-window", "cc-floating-window"]);
    if let Some(a) = app {
        win_builder = win_builder.application(a);
    }
    let window = win_builder.build();
    if !malus_de_common::config::is_dark_mode_active() {
        window.add_css_class("light-mode");
    }
    register_cc_text_contrast_widget(&window);

    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("malus-control-center-editor");
        window.set_keyboard_mode(KeyboardMode::OnDemand);
    }

    let shell = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-editor-shell"])
        .width_request(WIDTH)
        .height_request(height)
        .build();
    shell.set_overflow(gtk4::Overflow::Hidden);

    // ==========================================
    // Barra lateral izquierda (búsqueda + categorías)
    // ==========================================
    let sidebar = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-editor-sidebar"])
        .width_request(SIDEBAR_WIDTH)
        .hexpand(false)
        .halign(Align::Start)
        .build();

    let search_entry = SearchEntry::builder()
        .placeholder_text(t("cc_editor.search_placeholder"))
        .css_classes(["cc-editor-search"])
        .width_chars(10)
        .max_width_chars(16)
        .height_request(FIELD_HEIGHT)
        .hexpand(true)
        .build();
    let search = Overlay::builder()
        .margin_top(INSET)
        .margin_start(INSET)
        .margin_end(INSET)
        .margin_bottom(9)
        .vexpand(false)
        .build();
    search.set_child(Some(&search_face(&search_entry)));
    search.add_overlay(&search_entry);
    search.set_measure_overlay(&search_entry, true);

    let cat_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .propagate_natural_width(false)
        .vexpand(true)
        .build();
    let cat_list = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .valign(Align::Start)
        .vexpand(false)
        .margin_start(INSET)
        .margin_end(INSET)
        .margin_bottom(INSET)
        .build();
    cat_scroll.set_child(Some(&cat_list));
    // La lista pasa por debajo del buscador, como en las barras laterales de Ajustes y Branches.
    let sidebar_frosted =
        FrostedHeaderOverlay::new(&cat_scroll, &search, FADE_BLUR, FADE_FEATHER, FrostedHeaderKind::GlassSidebar);
    let list = cat_list.clone();
    sidebar_frosted.connect_header_height_changed(move |height| {
        if height > 0 && list.margin_top() != height {
            list.set_margin_top(height);
        }
    });
    // Recorte circular: con poco más de medio radio no asoma por la esquina squircle.
    sidebar_frosted.add_backdrop(&search, FIELD_RADIUS as f32 * 0.52);
    sidebar_frosted.set_clear_top(true);
    sidebar.append(&sidebar_frosted);

    // ==========================================
    // Panel derecho (Novedades + galería + barra inferior)
    // ==========================================
    let right_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-editor-main"])
        .hexpand(true)
        .vexpand(true)
        .build();

    let content_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .build();

    let content_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-editor-content"])
        .build();
    content_scroll.set_child(Some(&content_box));
    // Sin nada encima, la cabecera solo marca hasta dónde llega el degradado.
    let top_edge = GtkBox::builder().height_request(TOP_FADE).can_target(false).build();
    let content_frosted = FrostedHeaderOverlay::new(
        &content_scroll,
        &top_edge,
        FADE_BLUR,
        FADE_FEATHER,
        FrostedHeaderKind::GlassSidebar,
    );
    content_frosted.set_bottom_fade(BOTTOM_FADE);
    content_frosted.set_clear_top(true);
    right_col.append(&content_frosted);

    // Barra inferior con texto de ayuda y botón azul "Listo"
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-editor-footer"])
        .spacing(14)
        .height_request(FOOTER_HEIGHT)
        .halign(Align::Fill)
        .valign(Align::End)
        .hexpand(true)
        .vexpand(false)
        .build();

    let hint_lbl = Label::builder()
        .label(t("cc_editor.footer_hint"))
        .css_classes(["cc-editor-hint"])
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .build();

    let done_lbl = Label::builder()
        .label(t("cc_editor.done"))
        .css_classes(["cc-editor-done-label"])
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    let done_btn = Button::builder()
        .css_classes(["cc-editor-done-btn"])
        .halign(Align::End)
        .valign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .has_frame(false)
        .child(&done_lbl)
        .build();
    done_lbl.set_height_request(FIELD_HEIGHT);
    apply_squircle_accent_button(&done_btn, FIELD_RADIUS, 0, 14);

    footer.append(&hint_lbl);
    footer.append(&done_btn);
    right_col.append(&footer);

    shell.append(&sidebar);
    shell.append(&right_col);

    let squircle_container = Overlay::builder()
        .width_request(WIDTH)
        .height_request(height)
        .halign(Align::Fill)
        .valign(Align::Fill)
        .build();

    // Los divisores: el vertical llega a los bordes y el del pie se queda a la altura del contenido. El
    // cristal, el filo y la sombra los pone el compositor debajo (`draw_editor_panel`).
    let editor_bg = DrawingArea::new();
    editor_bg.set_can_target(false);
    editor_bg.set_hexpand(true);
    editor_bg.set_vexpand(true);
    editor_bg.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let (ink, alpha) = if is_dark() { (1.0, 0.13) } else { (0.0, 0.13) };
        cr.set_source_rgba(ink, ink, ink, alpha);
        let side = f64::from(SIDEBAR_WIDTH);
        cr.rectangle(side, 0.5, 1.0, h - 1.0);
        cr.rectangle(side + 19.0, h - f64::from(FOOTER_HEIGHT), w - side - 39.0, 1.0);
        let _ = cr.fill();
    });

    let bg_weak = editor_bg.downgrade();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(area) = bg_weak.upgrade() {
            area.queue_draw();
        }
    });

    squircle_container.set_child(Some(&editor_bg));
    squircle_container.add_overlay(&shell);
    squircle_container.set_measure_overlay(&shell, true);

    window.set_child(Some(&squircle_container));

    // `None` = todos los controles.
    let selected: Rc<Cell<Option<ControlCategory>>> = Rc::default();
    let query: Rc<RefCell<String>> = Rc::default();
    let gallery = Rc::new(Gallery {
        content: content_box,
        scroll: content_scroll,
        selected: selected.clone(),
        query: query.clone(),
        on_change: on_config_changed,
        shown: RefCell::default(),
        cards: RefCell::default(),
    });
    let refresh_cards: Rc<dyn Fn()> = {
        let gallery = gallery.clone();
        Rc::new(move || gallery.refresh())
    };

    send_glass_while_shown(&window, &gallery);

    let rows: Rc<RefCell<Vec<(Option<ControlCategory>, Button)>>> = Rc::default();
    let es = malus_de_common::is_spanish_locale();
    let categories = std::iter::once(None).chain(ControlCategory::ALL.iter().copied().map(Some));
    for category in categories {
        let look = category.map(badge_look);
        let name = category.map_or(t("cc_editor.cat_all"), |c| c.display_name(es));
        let row = category_row(look, name);
        if category.is_none() {
            row.add_css_class("cc-editor-cat-btn-active");
        }
        let (selected, siblings, refresh) = (selected.clone(), rows.clone(), refresh_cards.clone());
        row.connect_clicked(move |_| {
            selected.set(category);
            for (other, row) in siblings.borrow().iter() {
                if *other == category {
                    row.add_css_class("cc-editor-cat-btn-active");
                } else {
                    row.remove_css_class("cc-editor-cat-btn-active");
                }
            }
            refresh();
        });
        rows.borrow_mut().push((category, row.clone()));
        cat_list.append(&row);
    }

    // Búsqueda reactiva
    {
        let search_c = query;
        let ref_c = refresh_cards.clone();
        search_entry.connect_search_changed(move |entry| {
            *search_c.borrow_mut() = entry.text().to_string();
            ref_c();
        });
    }

    // «Listo» y Escape salen del modo edición, que es quien cierra la ventana.
    {
        let done = on_done.clone();
        done_btn.connect_clicked(move |_| done());
    }
    // En captura: el buscador tiene el foco y se quedaría con Escape. Con algo escrito, primero lo borra.
    let key_ctrl = EventControllerKey::new();
    key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let search = search_entry.clone();
    key_ctrl.connect_key_pressed(move |_, key, _, _| {
        if key == gtk4::gdk::Key::Escape {
            if search.text().is_empty() {
                on_done();
            } else {
                search.set_text("");
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(key_ctrl);

    refresh_cards();

    ControlCenterEditorHandle {
        window,
        search: search_entry,
        refresh_cards,
        closing: Rc::default(),
    }
}

/// Lo que cabe en la pantalla más baja que haya, hasta el alto deseado.
fn window_height() -> i32 {
    let monitors = gtk4::gdk::Display::default().map(|d| d.monitors());
    monitors
        .into_iter()
        .flat_map(|list| list.iter::<gtk4::gdk::Monitor>().flatten().collect::<Vec<_>>())
        .map(|monitor| monitor.geometry().height() - SCREEN_MARGIN)
        .min()
        .map_or(HEIGHT, |free| free.clamp(420, HEIGHT))
}

fn is_dark() -> bool {
    malus_de_common::config::is_dark_mode_active()
}

/// Fondo del buscador: más claro que la ventana, con un filo de luz por dentro y otro oscuro por fuera. Con
/// el foco, en su lugar, el anillo de acento de los demás buscadores.
fn search_face(entry: &SearchEntry) -> DrawingArea {
    let face = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    let redraw = face.downgrade();
    entry.connect_state_flags_changed(move |_, _| {
        if let Some(face) = redraw.upgrade() {
            face.queue_draw();
        }
    });
    let entry = entry.downgrade();
    face.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let (fill, dark, light) = if is_dark() { (0.10, 0.34, 0.20) } else { (0.34, 0.22, 0.55) };
        squircle_path(cr, 0.0, 0.0, w, h, FIELD_RADIUS);
        cr.set_source_rgba(1.0, 1.0, 1.0, fill);
        let _ = cr.fill();
        if entry.upgrade().is_some_and(|e| e.state_flags().contains(gtk4::StateFlags::FOCUS_WITHIN)) {
            malus_de_ui::glass::paint_glass_input_outline(cr, w, h, FIELD_RADIUS, is_dark(), true);
            return;
        }
        cr.set_line_width(0.5);
        squircle_path(cr, 0.25, 0.25, w - 0.5, h - 0.5, FIELD_RADIUS - 0.25);
        cr.set_source_rgba(0.0, 0.0, 0.0, dark);
        let _ = cr.stroke();
        let rim = LinearGradient::new(0.0, 0.0, 0.0, h);
        for (at, k) in [(0.0, 1.0), (0.35, 0.15), (0.65, 0.15), (1.0, 1.0)] {
            rim.add_color_stop_rgba(at, 1.0, 1.0, 1.0, light * k);
        }
        cr.set_line_width(0.75);
        squircle_path(cr, 0.9, 0.9, w - 1.8, h - 1.8, FIELD_RADIUS - 0.9);
        if cr.set_source(&rim).is_ok() {
            let _ = cr.stroke();
        }
    });
    face
}

/// Manda al compositor el cristal de las tarjetas a la vista cada vez que cambia algo: al colocarlas, al
/// desplazar la lista y al pulsarlas.
fn send_glass_while_shown(window: &Window, gallery: &Rc<Gallery>) {
    let last: RefCell<GalleryGlass> = RefCell::default();
    let (win, weak) = (window.downgrade(), Rc::downgrade(gallery));
    let send: Rc<dyn Fn()> = Rc::new(move || {
        let now = win
            .upgrade()
            .zip(weak.upgrade())
            .filter(|(window, _)| window.is_mapped() && compositor_glass())
            .map_or_else(Default::default, |(window, gallery)| gallery.glass(&window));
        if *last.borrow() == now {
            return;
        }
        let (regions, clip, fade) = now.clone();
        last.replace(now);
        let _ = IpcClient::send_command(IpcMessage::SetControlGalleryGlass { regions, clip, fade });
    });
    on_glass_change(send.clone());
    let clock: Rc<RefCell<Option<(gtk4::gdk::FrameClock, glib::SignalHandlerId)>>> = Rc::default();
    let (held, sender) = (clock.clone(), send.clone());
    window.connect_map(move |window| {
        if let Some(clock) = window.frame_clock() {
            // GTK coloca los widgets en esta misma fase, justo antes.
            let sender = sender.clone();
            let id = clock.connect_layout(move |_| sender());
            held.replace(Some((clock, id)));
        }
    });
    window.connect_unmap(move |_| {
        if let Some((clock, id)) = clock.take() {
            clock.disconnect(id);
        }
        send();
    });
}

/// Fila de la barra lateral: insignia squircle de color y nombre. «Todos» lleva solo el glifo.
fn category_row(look: Option<(Glyph, f64, Rgb)>, name: &str) -> Button {
    let badge = Overlay::builder().valign(Align::Center).css_classes(["cc-editor-cat-badge"]).build();
    let face = DrawingArea::builder().content_width(26).content_height(26).build();
    face.set_draw_func(move |_, cr, w, h| {
        let Some((_, _, color)) = look else {
            return;
        };
        let shade = LinearGradient::new(0.0, 0.0, 0.0, h as f64);
        let light = |c: f64| c + (1.0 - c) * 0.16;
        shade.add_color_stop_rgb(0.0, light(color.0), light(color.1), light(color.2));
        shade.add_color_stop_rgb(1.0, color.0, color.1, color.2);
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, 7.0);
        if cr.set_source(&shade).is_ok() {
            let _ = cr.fill();
        }
    });
    badge.set_child(Some(&face));
    let (glyph, scale) = look.map_or((Glyph::Art(Art::Grid), 0.86), |(glyph, scale, _)| (glyph, scale));
    if look.is_none() {
        badge.add_css_class("cc-editor-cat-plain");
    }
    badge.add_overlay(&CcGlyph::plain(glyph, scale).area);
    let content = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(11)
        .margin_start(10)
        .margin_end(8)
        .build();
    content.append(&badge);
    content.append(
        &Label::builder()
            .label(name)
            .css_classes(["cc-editor-cat-label"])
            .xalign(0.0)
            .wrap(true)
            .lines(2)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(1)
            .hexpand(true)
            .build(),
    );
    let row = Button::builder()
        .css_classes(["cc-editor-cat-btn"])
        .has_frame(false)
        .focus_on_click(false)
        .height_request(46)
        .build();
    let back = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    let weak = row.downgrade();
    back.set_draw_func(move |_, cr, w, h| {
        let Some(row) = weak.upgrade() else {
            return;
        };
        let alpha = if row.has_css_class("cc-editor-cat-btn-active") {
            0.14
        } else if row.state_flags().contains(gtk4::StateFlags::PRELIGHT) {
            0.07
        } else {
            return;
        };
        let (ink, alpha) = if is_dark() { (1.0, alpha) } else { (0.0, alpha * 0.62) };
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, 12.0);
        cr.set_source_rgba(ink, ink, ink, alpha);
        let _ = cr.fill();
    });
    let redraw = back.clone();
    row.connect_state_flags_changed(move |_, _| redraw.queue_draw());
    let redraw = back.clone();
    row.connect_css_classes_notify(move |_| redraw.queue_draw());
    let layers = Overlay::new();
    layers.set_child(Some(&back));
    layers.add_overlay(&content);
    layers.set_measure_overlay(&content, true);
    row.set_child(Some(&layers));
    row
}

/// Cristal de las tarjetas a la vista, rectángulo de la lista y lo que se desvanecen junto a sus bordes.
type GalleryGlass = (Vec<malus_de_common::ipc::GlassRegion>, [i32; 4], [f32; 2]);

/// Qué se está enseñando: categoría, búsqueda y si van las sugerencias.
type Shown = (Option<ControlCategory>, String, bool);

/// La parte derecha de la ventana.
struct Gallery {
    content: GtkBox,
    scroll: ScrolledWindow,
    selected: Rc<Cell<Option<ControlCategory>>>,
    query: Rc<RefCell<String>>,
    on_change: Rc<dyn Fn()>,
    shown: RefCell<Option<Shown>>,
    cards: RefCell<Vec<Card>>,
}

/// En minúsculas y sin tildes, para buscar y ordenar.
fn plain(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            _ => c,
        })
        .collect()
}

/// Una sección con su título y sus controles, por orden alfabético.
fn sections(selected: Option<ControlCategory>, query: &str, suggestions: bool, es: bool) -> Vec<(&'static str, Vec<ControlWidgetKind>)> {
    let query = plain(query.trim());
    let mut out = Vec::new();
    if suggestions && selected.is_none() && query.is_empty() {
        out.push((t("cc_editor.suggestions"), SUGGESTED_CONTROLS.to_vec()));
    }
    // Buscar mira en todas las categorías, esté elegida la que esté.
    let wanted = |c: &&ControlCategory| !query.is_empty() || selected.is_none_or(|s| s == **c);
    for category in ControlCategory::ALL.iter().filter(wanted) {
        let title = category.display_name(es);
        let mut kinds: Vec<_> = ControlWidgetKind::ALL
            .iter()
            .copied()
            .filter(|k| k.category() == *category)
            .filter(|k| {
                query.is_empty()
                    || plain(title).contains(&query)
                    || plain(k.display_name(es)).contains(&query)
            })
            .collect();
        kinds.sort_by_key(|k| plain(k.display_name(es)));
        if !kinds.is_empty() {
            out.push((title, kinds));
        }
    }
    out
}

/// Reparte una sección en huecos de una columna. En las sugerencias, dos controles redondos seguidos
/// comparten hueco.
fn slots(kinds: &[ControlWidgetKind], pairs: bool) -> Vec<&[ControlWidgetKind]> {
    let small = |kind: &ControlWidgetKind| kind.default_span() == (1, 1);
    let mut out = Vec::new();
    let mut rest = kinds;
    while !rest.is_empty() {
        let two = pairs && rest.len() > 1 && rest[..2].iter().all(small);
        let (slot, next) = rest.split_at(if two { 2 } else { 1 });
        out.push(slot);
        rest = next;
    }
    out
}

impl Gallery {
    /// Lo que dibuja el compositor, en coordenadas de la ventana.
    fn glass(&self, window: &Window) -> GalleryGlass {
        let bounds = |w: &gtk4::Widget| {
            w.compute_bounds(window).map(|b| MorphRect {
                x: b.x() as f64,
                y: b.y() as f64,
                w: b.width() as f64,
                h: b.height() as f64,
            })
        };
        let Some(list) = bounds(self.scroll.upcast_ref()) else {
            return Default::default();
        };
        let regions = self
            .cards
            .borrow()
            .iter()
            .filter_map(|card| {
                let button = card.button.upcast_ref();
                let rect = bounds(button)?;
                let seen = rect.y < list.y + list.h && rect.y + rect.h > list.y;
                let shape = glass_anim(button)?.shape();
                seen.then(|| glass_region(Some(button), rect, shape, 1.0, 0.0)).flatten()
            })
            .collect();
        // El cristal se desvanece donde lo hace lo que lleva encima (`FrostedHeaderOverlay`).
        let scroll = self.scroll.vadjustment();
        let top = (TOP_FADE as f32 + FADE_FEATHER) * scroll_frost_strength(scroll.value(), SIDEBAR_SCROLL_RAMP_PX);
        let remaining = scroll.upper() - scroll.value() - scroll.page_size();
        let (start, end) = glass_bottom_fade_range(list.h as f32, remaining as f32, BOTTOM_FADE);
        (regions, [list.x, list.y, list.w, list.h].map(|v| v.round() as i32), [top, end - start])
    }

    fn refresh(self: &Rc<Self>) {
        let menubar = MenuBarConfig::load();
        let wanted: Shown = (
            self.selected.get(),
            self.query.borrow().clone(),
            menubar.show_gallery_suggestions,
        );
        if self.shown.borrow().as_ref() != Some(&wanted) {
            self.rebuild(&wanted);
            *self.shown.borrow_mut() = Some(wanted);
        }
        // Rehacerla movería la lista bajo el puntero: solo cambia la marca de cada control.
        let config = ControlCenterConfig::load();
        for card in self.cards.borrow().iter() {
            card.show_state(config.contains(card.kind), menubar.is_widget_in_tray(card.kind));
        }
    }

    fn rebuild(self: &Rc<Self>, (selected, query, suggestions): &Shown) {
        while let Some(child) = self.content.first_child() {
            self.content.remove(&child);
        }
        self.scroll.vadjustment().set_value(0.0);
        let mut cards = Vec::new();
        let everything = selected.is_none() && query.trim().is_empty();
        if everything {
            self.content.append(&whats_new_banner());
        }
        let columns = if everything { 3 } else { 2 };
        let inset = INSET - BADGE_OUTSET;
        let sections = sections(*selected, query, *suggestions, malus_de_common::is_spanish_locale());
        for (i, (title, kinds)) in sections.iter().enumerate() {
            if i > 0 {
                self.content.append(
                    &GtkBox::builder().css_classes(["cc-editor-separator"]).height_request(1).build(),
                );
            }
            self.content.append(
                &Label::builder()
                    .label(*title)
                    .css_classes(["cc-editor-section-title"])
                    .xalign(0.0)
                    .margin_top(if i == 0 && !everything { 0 } else { 9 })
                    .margin_bottom(inset)
                    .build(),
            );
            let grid = Grid::builder()
                .column_homogeneous(true)
                .column_spacing(GAP - 2 * BADGE_OUTSET)
                .row_spacing(18)
                .margin_start(6 - BADGE_OUTSET)
                .margin_end(6 - BADGE_OUTSET)
                .margin_bottom(22)
                // Las tarjetas piden alto y, con pocas, separarían las filas.
                .vexpand(false)
                .build();
            let mut slots = slots(kinds, *title == t("cc_editor.suggestions"));
            // Con menos controles que columnas, las que faltan siguen ocupando su ancho.
            slots.resize(slots.len().max(columns as usize), &[]);
            for (i, slot) in slots.into_iter().enumerate() {
                let stand = GtkBox::builder()
                    .spacing(GAP - 2 * BADGE_OUTSET)
                    .homogeneous(true)
                    .valign(Align::Start)
                    .build();
                for &kind in slot {
                    let card = Card::new(kind, slot.len(), self);
                    stand.append(&card.root);
                    cards.push(card);
                }
                grid.attach(&stand, i as i32 % columns, i as i32 / columns, 1, 1);
            }
            self.content.append(&grid);
        }
        if sections.is_empty() {
            self.content.append(
                &Label::builder()
                    .label(t("cc_editor.empty"))
                    .css_classes(["cc-editor-empty"])
                    .margin_top(40)
                    .build(),
            );
        }
        self.cards.replace(cards);
    }

    /// Añade un control al Centro de Control, quitándolo de la barra si solo puede estar en un sitio.
    fn add(self: &Rc<Self>, kind: ControlWidgetKind) {
        if kind.lives_in_one_place() {
            crate::ui::cc_dnd::unpin_widget_from_tray(kind);
        }
        let mut config = ControlCenterConfig::load();
        if config.add_widget(kind) {
            if let Err(err) = config.save() {
                tracing::error!("No se pudo guardar el Centro de Control: {err}");
            }
        }
        (self.on_change)();
        self.refresh();
    }
}

/// «Novedades»: un velo apenas más oscuro que la ventana, sin borde, con el texto y la animación.
fn whats_new_banner() -> Overlay {
    let label = |text: &str, class: &str| {
        Label::builder()
            .label(text)
            .css_classes([class])
            .wrap(true)
            // Con ancho fijo su alto no depende del que le toque, que `Overlay` no tiene en cuenta.
            .width_request(200)
            .max_width_chars(1)
            .xalign(0.0)
            .build()
    };
    let text = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).valign(Align::Center).build();
    text.append(&label(t("cc_editor.whats_new_title"), "cc-editor-banner-title"));
    text.append(&label(t("cc_editor.whats_new_body"), "cc-editor-banner-body"));
    let content = GtkBox::builder()
        .spacing(16)
        .margin_top(INSET)
        .margin_bottom(INSET)
        .margin_start(INSET)
        .margin_end(INSET)
        .build();
    content.append(&text);
    content.append(&crate::ui::cc_novelties::widget());
    let back = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    back.set_draw_func(|_, cr, w, h| {
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, 9.0);
        let (ink, alpha) = if is_dark() { (1.0, 0.05) } else { (0.0, 0.055) };
        cr.set_source_rgba(ink, ink, ink, alpha);
        let _ = cr.fill();
    });
    let banner = Overlay::new();
    banner.set_child(Some(&back));
    banner.add_overlay(&content);
    banner.set_measure_overlay(&content, true);
    banner
}

/// Un control de la galería: su tarjeta de muestra, con su nombre debajo.
struct Card {
    kind: ControlWidgetKind,
    root: GtkBox,
    button: Button,
    badge: DrawingArea,
    in_center: Rc<Cell<bool>>,
}

impl Card {
    /// `shared` = cuántas tarjetas comparten la columna.
    fn new(kind: ControlWidgetKind, shared: usize, gallery: &Rc<Gallery>) -> Self {
        // Las de 4×1 se enseñan como las de 2×1: es lo que cabe en una columna.
        let (cols, rows) = kind.default_span();
        let span = (cols.min(2), rows);
        let side = |cells: u8| i32::from(cells) * (CELL + GAP) - GAP;
        let button = gallery_tile(kind, span, (side(span.0), side(span.1)));
        button.set_halign(Align::Center);
        for set in [Button::set_margin_top, Button::set_margin_start, Button::set_margin_end] {
            set(&button, BADGE_OUTSET);
        }

        // La marca verde «+» sale al pasar el ratón, arriba a la izquierda.
        let in_center = Rc::new(Cell::new(false));
        let badge = DrawingArea::builder()
            .content_width(20)
            .content_height(20)
            .can_target(false)
            .visible(false)
            .halign(Align::Start)
            .valign(Align::Start)
            .build();
        let there = in_center.clone();
        badge.set_draw_func(move |_, cr, w, h| {
            let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
            let (r, g, b) = if there.get() { GRAY } else { (0.20, 0.70, 0.33) };
            cr.set_source_rgb(r, g, b);
            cr.arc(cx, cy, cx, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.9);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            if there.get() {
                cr.move_to(cx - 4.0, cy + 0.2);
                cr.line_to(cx - 1.2, cy + 3.0);
                cr.line_to(cx + 4.2, cy - 3.2);
            } else {
                cr.move_to(cx - 4.4, cy);
                cr.line_to(cx + 4.4, cy);
                cr.move_to(cx, cy - 4.4);
                cr.line_to(cx, cy + 4.4);
            }
            let _ = cr.stroke();
        });
        let stand = Overlay::builder().halign(Align::Center).build();
        stand.set_child(Some(&button));
        stand.add_overlay(&badge);
        let badge_c = badge.clone();
        button.connect_state_flags_changed(move |button, _| {
            badge_c.set_visible(button.state_flags().contains(gtk4::StateFlags::PRELIGHT));
        });

        let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(7).valign(Align::Start).build();
        root.append(&stand);
        root.append(
            &Label::builder()
                .label(kind.display_name(malus_de_common::is_spanish_locale()))
                .css_classes(["cc-editor-card-caption"])
                .justify(gtk4::Justification::Center)
                .halign(Align::Center)
                .wrap(true)
                .max_width_chars(if shared > 1 { 10 } else { 17 })
                .build(),
        );
        if let Some(reason) = unavailable_reason(kind) {
            // Solo se atenúa lo de dentro: el cristal es el de todas.
            root.set_sensitive(false);
            root.set_tooltip_text(Some(reason));
        } else {
            let weak = Rc::downgrade(gallery);
            button.connect_clicked(move |_| {
                if let Some(gallery) = weak.upgrade() {
                    gallery.add(kind);
                }
            });
            attach_drag_source_with_preview(
                &button,
                &button,
                DragPayload::FromControlCenter(kind),
                None,
                None,
                None,
            );
        }
        Self { kind, root, button, badge, in_center }
    }

    fn show_state(&self, in_center: bool, in_tray: bool) {
        if unavailable_reason(self.kind).is_some() {
            return;
        }
        self.in_center.set(in_center);
        self.badge.queue_draw();
        self.button.set_tooltip_text(Some(t(if in_center {
            "cc_editor.card_in_cc_tooltip"
        } else if in_tray && self.kind.lives_in_one_place() {
            "cc_editor.card_in_tray_tooltip"
        } else {
            "cc_editor.card_add_tooltip"
        })));
    }
}

fn apply_squircle_accent_button(btn: &Button, radius: f64, pad_v: i32, pad_h: i32) {
    let Some(inner) = btn.child() else {
        return;
    };
    btn.set_child(gtk4::Widget::NONE);
    inner.set_margin_top(pad_v);
    inner.set_margin_bottom(pad_v);
    inner.set_margin_start(pad_h);
    inner.set_margin_end(pad_h);
    inner.set_halign(Align::Center);
    inner.set_valign(Align::Center);

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let wf = w as f64;
        let hf = h as f64;
        if wf <= 2.0 || hf <= 2.0 {
            return;
        }
        let (hovered, pressed) = btn_weak
            .upgrade()
            .map(|b| {
                let f = b.state_flags();
                (
                    f.contains(gtk4::StateFlags::PRELIGHT),
                    f.contains(gtk4::StateFlags::ACTIVE),
                )
            })
            .unwrap_or((false, false));

        let (mut r, mut g, mut b_col) = malus_de_common::config::load_accent_color();
        if pressed {
            r *= 0.86;
            g *= 0.86;
            b_col *= 0.86;
        } else if hovered {
            r = (r + 0.08).min(1.0);
            g = (g + 0.08).min(1.0);
            b_col = (b_col + 0.08).min(1.0);
        }

        let _ = cr.save();
        squircle_path(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, radius);
        cr.set_source_rgba(r, g, b_col, 1.0);
        let _ = cr.fill();
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let overlay = Overlay::builder()
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&inner);
    overlay.set_measure_overlay(&inner, true);
    btn.set_child(Some(&overlay));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gallery_offers_every_control_once_per_category() {
        let all: Vec<_> = sections(None, "", false, true).into_iter().flat_map(|(_, kinds)| kinds).collect();
        assert_eq!(all.len(), ControlWidgetKind::ALL.len());
        assert!(ControlWidgetKind::ALL.iter().all(|k| all.contains(k)));
        assert_eq!(sections(None, "", true, true)[0].1, SUGGESTED_CONTROLS);
    }

    #[test]
    fn suggestions_fill_whole_rows_of_three_columns() {
        let slots = slots(SUGGESTED_CONTROLS, true);
        assert_eq!(slots.len() % 3, 0);
        assert!(slots.iter().any(|slot| slot.len() == 2));
        assert_eq!(slots.concat(), SUGGESTED_CONTROLS);
        // Fuera de las sugerencias, uno por columna.
        assert!(super::slots(SUGGESTED_CONTROLS, false).iter().all(|slot| slot.len() == 1));
    }

    #[test]
    fn searching_looks_everywhere_and_by_category_name() {
        let find = |query: &str| -> Vec<_> {
            sections(Some(ControlCategory::Home), query, true, true).into_iter().flat_map(|(_, k)| k).collect()
        };
        assert_eq!(find("  crono "), [ControlWidgetKind::Stopwatch]);
        assert_eq!(find("reloj").len(), 3);
        assert!(find("nada de esto").is_empty());
        assert!(sections(Some(ControlCategory::Home), "", true, true).len() == 1);
    }
}
