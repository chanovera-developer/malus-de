//! La galería de «Editar controles»: barra lateral con las categorías y, a la derecha, los controles
//! que se pueden arrastrar al Centro de Control o a la barra de menús.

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
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::ui::cc_art::Art;
use crate::ui::cc_controls::{self, unavailable_reason};
use crate::ui::cc_dnd::{attach_drag_source_with_preview, capsule_path, squircle_path, DragPayload};
use crate::ui::cc_glyphs::{CcGlyph, Glyph};

const WIDTH: i32 = 736;
/// Alto deseado y lo que se deja libre arriba y abajo en pantallas pequeñas.
const HEIGHT: i32 = 750;
const SCREEN_MARGIN: i32 = 120;
const SIDEBAR_WIDTH: i32 = 245;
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
    refresh_cards: Rc<dyn Fn()>,
}

impl ControlCenterEditorHandle {
    pub fn show(&self) {
        (self.refresh_cards)();
        self.window.present();
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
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
        .css_classes(["cc-editor-window"]);
    if let Some(a) = app {
        win_builder = win_builder.application(a);
    }
    let window = win_builder.build();
    if !malus_de_common::config::is_dark_mode_active() {
        window.add_css_class("light-mode");
    }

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
        .spacing(10)
        .build();

    let search_entry = SearchEntry::builder()
        .placeholder_text(t("cc_editor.search_placeholder"))
        .css_classes(["cc-editor-search"])
        .width_chars(10)
        .max_width_chars(16)
        .hexpand(true)
        .build();
    sidebar.append(&search_entry);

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
        .spacing(2)
        .build();
    cat_scroll.set_child(Some(&cat_list));
    sidebar.append(&cat_scroll);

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
        .spacing(14)
        .build();
    content_scroll.set_child(Some(&content_box));
    right_col.append(&content_scroll);

    // Barra inferior con texto de ayuda y botón azul "Listo"
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-editor-footer"])
        .spacing(14)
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
    apply_squircle_accent_button(&done_btn, 10.0, 5, 18);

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

    // Barra lateral, pie y divisores, recortados al squircle del panel (n = 4.2, r = 34 px) con las
    // coordenadas exactas (`compute_bounds`) de cada sección. El cristal, el filo y la sombra los pone
    // el compositor debajo (`draw_editor_panel`).
    let editor_bg = DrawingArea::new();
    editor_bg.set_can_target(false);
    editor_bg.set_hexpand(true);
    editor_bg.set_vexpand(true);
    let container_weak = squircle_container.downgrade();
    let sidebar_weak = sidebar.downgrade();
    let footer_weak = footer.downgrade();
    editor_bg.set_draw_func(move |_, cr, w, h| {
        let wf = w as f64;
        let hf = h as f64;
        if wf <= 2.0 || hf <= 2.0 {
            return;
        }
        let dark = malus_de_common::config::is_dark_mode_active();
        let _ = cr.save();
        squircle_path(cr, 0.0, 0.0, wf, hf, 34.0);
        cr.clip();

        // Borde derecho exacto del sidebar en coordenadas del contenedor squircle
        let sidebar_w = container_weak
            .upgrade()
            .zip(sidebar_weak.upgrade())
            .and_then(|(cont, sb)| sb.compute_bounds(&cont))
            .map(|b| (b.x() + b.width()) as f64)
            .filter(|&sw| sw > 120.0 && sw < wf - 120.0)
            .unwrap_or(f64::from(SIDEBAR_WIDTH))
            .round();
        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.04);
        } else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.32);
        }
        cr.rectangle(0.0, 0.0, sidebar_w, hf);
        let _ = cr.fill();

        // Divisor vertical alineado exactamente con el borde derecho real del sidebar
        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.11);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.08);
        }
        cr.set_line_width(1.0);
        cr.move_to(sidebar_w + 0.5, 0.0);
        cr.line_to(sidebar_w + 0.5, hf);
        let _ = cr.stroke();

        // Borde superior exacto del pie inferior derecho en coordenadas del contenedor squircle
        let footer_y = container_weak
            .upgrade()
            .zip(footer_weak.upgrade())
            .and_then(|(cont, ft)| ft.compute_bounds(&cont))
            .map(|b| b.y() as f64)
            .filter(|&fy| fy > hf * 0.5 && fy < hf - 20.0)
            .unwrap_or(hf - 58.0)
            .round();
        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.03);
        } else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.28);
        }
        cr.rectangle(sidebar_w, footer_y, wf - sidebar_w, hf - footer_y);
        let _ = cr.fill();

        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.08);
        }
        cr.move_to(sidebar_w, footer_y + 0.5);
        cr.line_to(wf, footer_y + 0.5);
        let _ = cr.stroke();

        let _ = cr.restore();
    });

    let bg_weak = editor_bg.downgrade();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(area) = bg_weak.upgrade() {
            area.queue_draw();
        }
    });

    // Redibujar divisores del fondo justo después del primer layout real al mostrarse la ventana
    {
        let bg_map = editor_bg.clone();
        window.connect_show(move |_| {
            let bg1 = bg_map.clone();
            glib::idle_add_local_once(move || bg1.queue_draw());
            let bg2 = bg_map.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(40), move || {
                bg2.queue_draw();
            });
        });
    }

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

    let rows: Rc<RefCell<Vec<(Option<ControlCategory>, Button)>>> = Rc::default();
    let es = malus_de_common::is_spanish_locale();
    let categories = std::iter::once(None).chain(ControlCategory::ALL.iter().copied().map(Some));
    for category in categories {
        let (glyph, scale, color) =
            category.map_or((Glyph::Art(Art::Grid), 0.62, GRAY), badge_look);
        let name = category.map_or(t("cc_editor.cat_all"), |c| c.display_name(es));
        let row = category_row(glyph, scale, color, name);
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

    // Botón Listo
    {
        let win_c = window.clone();
        let done_c = on_done.clone();
        done_btn.connect_clicked(move |_| {
            win_c.set_visible(false);
            done_c();
        });
    }

    // Tecla Escape cierra el editor y sale del modo edición
    let key_ctrl = EventControllerKey::new();
    {
        let win_c = window.clone();
        let done_c = on_done;
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                win_c.set_visible(false);
                done_c();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    window.add_controller(key_ctrl);

    refresh_cards();

    ControlCenterEditorHandle {
        window,
        refresh_cards,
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

/// Fila de la barra lateral: insignia squircle de color y nombre.
fn category_row(glyph: Glyph, scale: f64, color: Rgb, name: &str) -> Button {
    let badge = Overlay::builder().valign(Align::Center).css_classes(["cc-editor-cat-badge"]).build();
    let face = DrawingArea::builder().content_width(26).content_height(26).build();
    face.set_draw_func(move |_, cr, w, h| {
        let shade = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h as f64);
        let light = |c: f64| c + (1.0 - c) * 0.16;
        shade.add_color_stop_rgb(0.0, light(color.0), light(color.1), light(color.2));
        shade.add_color_stop_rgb(1.0, color.0, color.1, color.2);
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, 7.0);
        if cr.set_source(&shade).is_ok() {
            let _ = cr.fill();
        }
    });
    badge.set_child(Some(&face));
    badge.add_overlay(&CcGlyph::plain(glyph, scale).area);
    let content = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .margin_start(10)
        .margin_end(10)
        .build();
    content.append(&badge);
    content.append(
        &Label::builder()
            .label(name)
            .css_classes(["cc-editor-cat-label"])
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .hexpand(true)
            .build(),
    );
    let row = Button::builder()
        .css_classes(["cc-editor-cat-btn"])
        .has_frame(false)
        .focus_on_click(false)
        .height_request(38)
        .build();
    let back = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    let weak = row.downgrade();
    back.set_draw_func(move |_, cr, w, h| {
        let Some(row) = weak.upgrade() else {
            return;
        };
        let alpha = if row.has_css_class("cc-editor-cat-btn-active") {
            0.15
        } else if row.state_flags().contains(gtk4::StateFlags::PRELIGHT) {
            0.07
        } else {
            return;
        };
        let (ink, alpha) = if is_dark() { (1.0, alpha) } else { (0.0, alpha * 0.62) };
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, 11.0);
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

impl Gallery {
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
        let sections = sections(*selected, query, *suggestions, malus_de_common::is_spanish_locale());
        for (i, (title, kinds)) in sections.iter().enumerate() {
            if i > 0 {
                self.content.append(
                    &GtkBox::builder().css_classes(["cc-editor-separator"]).height_request(1).build(),
                );
            }
            self.content.append(
                &Label::builder().label(*title).css_classes(["cc-editor-section-title"]).xalign(0.0).build(),
            );
            let grid = Grid::builder()
                .column_homogeneous(true)
                .column_spacing(GAP)
                .row_spacing(20)
                .margin_bottom(6)
                .build();
            for (i, &kind) in kinds.iter().enumerate() {
                let card = Card::new(kind, self);
                grid.attach(&card.root, i as i32 % columns, i as i32 / columns, 1, 1);
                cards.push(card);
            }
            // Con menos controles que columnas, las que faltan siguen ocupando su ancho.
            for column in kinds.len() as i32..columns {
                grid.attach(&GtkBox::new(Orientation::Vertical, 0), column, 0, 1, 1);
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

fn whats_new_banner() -> GtkBox {
    let text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(5)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    text.append(
        &Label::builder()
            .label(t("cc_editor.whats_new_title"))
            .css_classes(["cc-editor-banner-title"])
            .xalign(0.0)
            .build(),
    );
    text.append(
        &Label::builder()
            .label(t("cc_editor.whats_new_body"))
            .css_classes(["cc-editor-banner-body"])
            .wrap(true)
            // Con ancho fijo su alto no depende del que le toque, que `Overlay` no tiene en cuenta.
            .width_request(196)
            .xalign(0.0)
            .build(),
    );
    let content = GtkBox::builder().orientation(Orientation::Horizontal).spacing(14).build();
    content.append(&text);
    content.append(&crate::ui::cc_novelties::widget());
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(16);
    content.set_margin_end(12);
    let back = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    back.set_draw_func(|_, cr, w, h| {
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, 22.0);
        cr.set_source_rgba(1.0, 1.0, 1.0, if is_dark() { 0.08 } else { 0.55 });
        let _ = cr.fill();
    });
    let layers = Overlay::builder().hexpand(true).build();
    layers.set_child(Some(&back));
    layers.add_overlay(&content);
    layers.set_measure_overlay(&content, true);
    let banner = GtkBox::new(Orientation::Vertical, 0);
    banner.append(&layers);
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

fn text(label: &str, class: &str) -> Label {
    Label::builder()
        .label(label)
        .css_classes([class])
        .xalign(0.0)
        .max_width_chars(1)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build()
}

fn glyph_circle(glyph: Glyph) -> Overlay {
    let circle = Overlay::builder().valign(Align::Center).halign(Align::Start).build();
    let face = DrawingArea::builder().content_width(36).content_height(36).build();
    face.set_draw_func(|_, cr, w, h| {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.24);
        capsule_path(cr, 0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    circle.set_child(Some(&face));
    let scale = if matches!(glyph, Glyph::Art(_) | Glyph::Mirror | Glyph::StageManager | Glyph::Desktop) { 0.78 } else { 1.0 };
    circle.add_overlay(&CcGlyph::plain(glyph, scale).area);
    circle
}

/// Lo que hay dentro de la tarjeta, según su forma.
fn card_content(kind: ControlWidgetKind, (cols, rows): (u8, u8)) -> gtk4::Widget {
    let glyph = cc_controls::glyph(kind);
    let name = kind.tile_name(malus_de_common::is_spanish_locale());
    let column = || GtkBox::builder().orientation(Orientation::Vertical).margin_start(14).margin_end(14).build();
    if cols == 1 {
        return CcGlyph::plain(glyph, 1.22).area.upcast();
    }
    if kind == ControlWidgetKind::NowPlaying {
        let card = column();
        card.set_margin_top(14);
        let art = DrawingArea::builder().content_width(40).content_height(40).halign(Align::Start).build();
        art.set_draw_func(|_, cr, w, h| {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
            squircle_path(cr, 0.0, 0.0, w as f64, h as f64, 9.0);
            let _ = cr.fill();
        });
        card.append(&art);
        let title = text(t("cc_editor.preview_not_playing"), "cc-editor-preview-title");
        title.set_margin_top(16);
        card.append(&title);
        let controls = GtkBox::builder().spacing(16).halign(Align::Center).margin_top(14).build();
        for glyph in [Glyph::Rewind, Glyph::Play, Glyph::Forward] {
            controls.append(&CcGlyph::plain(glyph, 0.86).area);
        }
        card.append(&controls);
        return card.upcast();
    }
    if rows == 2 {
        let card = column();
        card.set_margin_top(14);
        card.append(&glyph_circle(glyph));
        let title = text(name, "cc-editor-preview-title");
        title.set_ellipsize(gtk4::pango::EllipsizeMode::None);
        title.set_wrap(true);
        title.set_vexpand(true);
        title.set_valign(Align::End);
        title.set_margin_bottom(14);
        card.append(&title);
        return card.upcast();
    }
    if crate::ui::cc_grid::is_slider(kind) {
        let card = column();
        card.set_valign(Align::Center);
        card.set_spacing(9);
        card.append(&text(name, "cc-editor-preview-title"));
        let bar = DrawingArea::builder().content_height(4).hexpand(true).valign(Align::Center).build();
        bar.set_draw_func(|_, cr, w, h| {
            for (part, alpha) in [(1.0, 0.24), (0.62, 0.95)] {
                cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
                capsule_path(cr, 0.0, 0.0, w as f64 * part, h as f64);
                let _ = cr.fill();
            }
        });
        let line = GtkBox::builder().spacing(7).build();
        line.append(&CcGlyph::plain(glyph, 0.72).area);
        line.append(&bar);
        card.append(&line);
        return card.upcast();
    }
    let row = GtkBox::builder().spacing(7).margin_start(11).margin_end(6).build();
    row.append(&glyph_circle(glyph));
    let title = text(name, "cc-editor-preview-title");
    title.set_wrap(true);
    title.set_lines(2);
    title.set_valign(Align::Center);
    row.append(&title);
    row.upcast()
}

impl Card {
    fn new(kind: ControlWidgetKind, gallery: &Rc<Gallery>) -> Self {
        // Las de 4×1 se enseñan como las de 2×1: es lo que cabe en una columna.
        let (cols, rows) = kind.default_span();
        let span = (cols.min(2), rows);
        let side = |cells: u8| i32::from(cells) * (CELL + GAP) - GAP;
        let (width, height) = (side(span.0), side(span.1));

        let face = DrawingArea::builder().content_width(width).content_height(height).build();
        let button = Button::builder()
            .css_classes(["cc-editor-preview-tile"])
            .has_frame(false)
            .focus_on_click(false)
            .halign(Align::Center)
            .build();
        let weak = button.downgrade();
        face.set_draw_func(move |_, cr, w, h| {
            let hot = weak
                .upgrade()
                .is_some_and(|b| b.state_flags().contains(gtk4::StateFlags::PRELIGHT));
            let (w, h) = (w as f64, h as f64);
            let outline = |inset: f64| {
                let (x, y, w, h) = (inset, inset, w - inset * 2.0, h - inset * 2.0);
                if span.1 == 2 {
                    squircle_path(cr, x, y, w, h, 30.0);
                } else {
                    capsule_path(cr, x, y, w, h);
                }
            };
            let (r, g, b, alpha) =
                if is_dark() { (0.47, 0.48, 0.52, 0.42) } else { (0.36, 0.37, 0.42, 0.74) };
            outline(0.0);
            cr.set_source_rgba(r, g, b, if hot { alpha + 0.14 } else { alpha });
            let _ = cr.fill();
            outline(0.5);
            cr.set_source_rgba(1.0, 1.0, 1.0, if hot { 0.34 } else { 0.18 });
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        });
        let content = card_content(kind, span);
        content.set_can_target(false);
        let layers = Overlay::new();
        layers.set_child(Some(&face));
        layers.add_overlay(&content);
        button.set_child(Some(&layers));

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
        let (face_c, badge_c) = (face, badge.clone());
        button.connect_state_flags_changed(move |button, _| {
            badge_c.set_visible(button.state_flags().contains(gtk4::StateFlags::PRELIGHT));
            face_c.queue_draw();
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
                .max_width_chars(17)
                .build(),
        );
        if let Some(reason) = unavailable_reason(kind) {
            root.set_sensitive(false);
            // Además de lo que GTK ya atenúa por estar desactivada.
            root.set_opacity(0.85);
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
