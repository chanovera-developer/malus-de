//! Piezas de las páginas: títulos, filas de apps, estantes, portada y tarjetas.

use super::{get_button, Ui, UiRc, GAP, PADDING};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Overlay};
use malus_de_common::i18n::t;
use malus_de_ui::shape;
use malus_de_ui::shelf::Shelf;
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::tokens::{alpha, Rgba};
use std::sync::Arc;
use store_core::catalog::App;

/// Ancho mínimo de una columna de filas.
const COLUMN: i32 = 360;
const ROW_ICON: i32 = 52;
const HERO_HEIGHT: i32 = 340;
const FEATURE_HEIGHT: i32 = 276;
const STORY_HEIGHT: i32 = 230;
const CARD_RADIUS: f64 = 26.0;
pub const SHOT_RADIUS: f64 = 14.0;
/// Lo que se mete la captura de un resultado respecto a su columna.
const RESULT_INSET: i32 = 20;

pub fn column() -> GtkBox {
    GtkBox::new(Orientation::Vertical, 0)
}

pub fn label(text: &str, class: &str) -> Label {
    Label::builder().label(text).css_classes([class]).xalign(0.0).build()
}

/// Una línea que se corta con puntos suspensivos.
pub fn line(text: &str, class: &str) -> Label {
    let l = label(text, class);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    l
}

/// [`line`] que ocupa lo que le den, sin pedir más: lo largo que sea no cuenta para las columnas de
/// una rejilla.
pub fn short(text: &str, class: &str) -> Label {
    let l = line(text, class);
    l.set_max_width_chars(12);
    l.set_hexpand(true);
    l
}

/// Varias líneas, hasta `lines`.
pub fn lines(text: &str, class: &str, lines: i32) -> Label {
    let l = line(text, class);
    l.set_wrap(true);
    l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    l.set_lines(lines);
    l
}

pub fn margins(w: &impl IsA<gtk4::Widget>) {
    w.set_margin_start(PADDING);
    w.set_margin_end(PADDING);
}

/// Título grande de página, con algo a la derecha si se quiere.
pub fn page_title(text: &str, end: Option<&gtk4::Widget>) -> GtkBox {
    let row = GtkBox::builder().orientation(Orientation::Horizontal).margin_top(6).margin_bottom(14).build();
    margins(&row);
    let title = line(text, "store-page-title");
    title.set_hexpand(true);
    title.set_accessible_role(gtk4::AccessibleRole::Heading);
    row.append(&title);
    if let Some(end) = end {
        end.set_valign(Align::Center);
        row.append(end);
    }
    row
}

/// Botón de solo texto, en acento («Ver todo»).
pub fn link(text: &str, f: impl Fn() + 'static) -> Button {
    let b = Button::builder().label(text).has_frame(false).css_classes(["mui-button", "store-link"]).valign(Align::Center).build();
    b.connect_clicked(move |_| f());
    b
}

/// [`link`] con un icono delante.
pub fn icon_link(icon: &str, text: &str, f: impl Fn() + 'static) -> Button {
    let row = GtkBox::builder().spacing(8).build();
    row.append(&gtk4::Image::builder().icon_name(icon).pixel_size(17).build());
    row.append(&Label::new(Some(text)));
    let b = Button::builder().child(&row).has_frame(false).css_classes(["mui-button", "store-link"]).valign(Align::Center).build();
    b.connect_clicked(move |_| f());
    b
}

pub fn separator() -> gtk4::Separator {
    let s = gtk4::Separator::builder().css_classes(["mui-separator"]).build();
    margins(&s);
    s
}

/// Enlace a una página («Ver todo», «Ver detalles»).
pub fn link_to(ui: &UiRc, text: &str, route: String) -> Button {
    let b = link(text, || {});
    goes_to(ui, &b, route);
    b
}

/// Título de sección, con algo a la derecha si se quiere.
pub fn heading(title: &str, end: Option<&Button>) -> GtkBox {
    let row = GtkBox::builder().orientation(Orientation::Horizontal).margin_top(12).margin_bottom(8).build();
    margins(&row);
    let title = line(title, "store-section-title");
    title.set_hexpand(true);
    title.set_accessible_role(gtk4::AccessibleRole::Heading);
    row.append(&title);
    if let Some(end) = end {
        row.append(end);
    }
    row
}

/// [`heading`] con un separador encima.
pub fn section_with(title: &str, end: Option<&Button>) -> GtkBox {
    let root = GtkBox::builder().orientation(Orientation::Vertical).margin_top(26).build();
    root.append(&separator());
    root.append(&heading(title, end));
    root
}

/// Cabecera de sección: separador, título y «Ver todo» si hay más.
pub fn section(ui: &UiRc, title: &str, all: Option<String>) -> GtkBox {
    let link = all.map(|route| (link_to(ui, t("store.see_all"), route.clone()), route));
    let root = section_with(title, link.as_ref().map(|(b, _)| b));
    if let Some((_, route)) = link {
        ui.see_all.borrow_mut().push((root.downgrade(), route));
    }
    root
}

/// Texto cortado a `shown` líneas, con «más» al final de la última si no cabe. `width` es lo que va
/// a medir. Al pulsarlo se llama a `on_more` con la etiqueta y el propio «más».
pub fn clipped(text: &str, class: &str, width: i32, shown: i32, on_more: impl Fn(&Label, &Button) + 'static) -> Overlay {
    let body = lines(text, class, shown);
    // Lo que mide lo decide quien lo coloca, no el texto.
    body.set_max_width_chars(24);
    body.set_yalign(0.0);
    body.set_valign(Align::Start);
    let root = Overlay::builder().child(&body).hexpand(true).valign(Align::Start).build();
    let measure = |text: &str| {
        let layout = body.create_pango_layout(Some(text));
        layout.set_width(width * gtk4::pango::SCALE);
        layout.set_wrap(gtk4::pango::WrapMode::WordChar);
        layout
    };
    let layout = measure(text);
    if layout.line_count() <= shown {
        return root;
    }
    let more = link(t("store.more"), || {});
    more.add_css_class("store-more");
    more.set_halign(Align::End);
    more.set_valign(Align::End);
    let room = measure(t("store.more")).pixel_size().0 + 18;
    if let Some(last) = layout.line_readonly(shown - 1) {
        // Hasta donde empieza «más», sin partir la palabra.
        let hit = last.x_to_index((width - room) * gtk4::pango::SCALE);
        let end = if hit.is_inside() { hit.index() } else { last.start_index() + last.length() };
        let mut end = (end as usize).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let start = last.start_index() as usize;
        let kept = match text[start..end].rfind(char::is_whitespace) {
            Some(space) if text[end..].starts_with(|c: char| !c.is_whitespace()) => start + space,
            _ => end,
        };
        body.set_label(text[..kept].trim_end());
    }
    let weak = body.downgrade();
    more.connect_clicked(move |more| {
        if let Some(body) = weak.upgrade() {
            on_more(&body, more);
        }
    });
    root.add_overlay(&more);
    root
}

/// Icono blanco en un círculo de un color.
pub fn badge(icon: &str, size: i32, color: impl Fn(&DrawingArea) -> Rgba + 'static) -> Overlay {
    let bg = DrawingArea::builder().content_width(size).content_height(size).build();
    bg.set_draw_func(move |area, cr, w, h| {
        let r = f64::from(w.min(h)) / 2.0;
        cr.arc(f64::from(w) / 2.0, r, r, 0.0, std::f64::consts::TAU);
        shape::fill(cr, color(area));
    });
    let o = Overlay::builder().child(&bg).halign(Align::Center).valign(Align::Center).build();
    o.add_overlay(&gtk4::Image::builder().icon_name(icon).pixel_size(size * 6 / 10).css_classes(["store-on-dark"]).build());
    o
}

/// Hace que `button` lleve a una página. Si lleva otros botones dentro («Obtener», el anillo),
/// los suyos son los clics que caen en ellos.
pub fn goes_to(ui: &UiRc, button: &Button, route: String) {
    malus_de_ui::button::yield_to_inner(button);
    let weak = std::rc::Rc::downgrade(ui);
    button.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.go(&route);
        }
    });
}

/// Fila de app: icono, nombre, resumen y su botón. Pulsarla abre su ficha.
pub fn app_row(ui: &UiRc, app: &Arc<App>, subtitle: Option<&str>, rank: Option<usize>, separated: bool) -> Button {
    let row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(12).build();
    row.append(&ui.images.icon(&app.icon, ROW_ICON));
    if let Some(n) = rank {
        row.append(&Label::builder().label(n.to_string()).css_classes(["store-rank"]).width_chars(2).xalign(0.5).build());
    }
    // El separador empieza en el texto, como en macOS.
    let right = column();
    right.set_hexpand(true);
    let main = GtkBox::builder().orientation(Orientation::Horizontal).spacing(12).vexpand(true).build();
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).valign(Align::Center).hexpand(true).build();
    texts.append(&short(&app.info.name, "store-app-name"));
    let subtitle = subtitle.unwrap_or(&app.info.summary);
    if !subtitle.is_empty() {
        texts.append(&short(subtitle, "store-app-summary"));
    }
    main.append(&texts);
    main.append(&get_button::new(ui, app, Pill::Get));
    right.append(&main);
    let sep = gtk4::Separator::builder().css_classes(["mui-separator"]).build();
    if !separated {
        sep.set_opacity(0.0);
    }
    right.append(&sep);
    row.append(&right);
    let button = Button::builder().child(&row).has_frame(false).css_classes(["mui-button", "store-row"]).height_request(80).build();
    button.set_tooltip_text(None);
    goes_to(ui, &button, format!("app:{}", app.id()));
    button
}

/// Estante de filas de apps, tres por columna.
pub fn app_shelf(ui: &UiRc, apps: &[Arc<App>], ranked: bool) -> Shelf {
    let shelf = Shelf::new(3, COLUMN);
    let apps = &apps[..apps.len().min(24)];
    for (i, app) in apps.iter().enumerate() {
        let last = i % 3 == 2 || i + 1 == apps.len();
        shelf.append(&app_row(ui, app, None, ranked.then_some(i + 1), !last));
    }
    shelf
}

/// App en grande, para el final de su ficha: el botón va debajo del texto.
pub fn app_tile(ui: &UiRc, app: &Arc<App>, separated: bool) -> Button {
    let row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(16).build();
    let icon = ui.images.icon(&app.icon, 84);
    icon.set_margin_start(4);
    row.append(&icon);
    let right = column();
    right.set_hexpand(true);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).valign(Align::Center).vexpand(true).build();
    texts.append(&line(&app.info.name, "store-tile-name"));
    let summary = line(&app.info.summary, "store-app-summary");
    texts.append(&summary);
    let get = get_button::new(ui, app, Pill::Get);
    get.set_halign(Align::Start);
    get.set_margin_top(14);
    texts.append(&get);
    right.append(&texts);
    let sep = gtk4::Separator::builder().css_classes(["mui-separator"]).build();
    if !separated {
        sep.set_opacity(0.0);
    }
    right.append(&sep);
    row.append(&right);
    let button = Button::builder().child(&row).has_frame(false).css_classes(["mui-button", "store-row"]).height_request(134).build();
    goes_to(ui, &button, format!("app:{}", app.id()));
    button
}

/// Estante de [`app_tile`], dos por columna.
pub fn tile_shelf(ui: &UiRc, apps: &[Arc<App>]) -> Shelf {
    // Con pocas, una sola fila: dos columnas llenas antes que una.
    let rows = if apps.len() <= 2 { 1 } else { 2 };
    let shelf = Shelf::new(rows, COLUMN);
    let apps = &apps[..apps.len().min(16)];
    for (i, app) in apps.iter().enumerate() {
        shelf.append(&app_tile(ui, app, rows == 2 && i % 2 == 0 && i + 1 < apps.len()));
    }
    shelf
}

/// Franja teñida de lado a lado que cierra la ficha. Devuelve lo que se coloca y dónde va el contenido.
pub fn band() -> (Overlay, GtkBox) {
    let bg = DrawingArea::builder().can_target(false).build();
    bg.set_draw_func(|area, cr, _, _| {
        let accent = malus_de_ui::paint::theme_accent(area);
        let _ = cr.paint_with_alpha(0.0);
        for c in [malus_de_ui::paint::foreground(area).with_alpha(0.045), accent.with_alpha(0.05)] {
            cr.set_source_rgba(c.r, c.g, c.b, c.a);
            let _ = cr.paint();
        }
    });
    malus_de_ui::paint::repaint_on_accent_change(&bg);
    let body = column();
    body.set_margin_top(4);
    body.set_margin_bottom(28);
    let root = Overlay::builder().child(&bg).vexpand(true).margin_top(40).build();
    root.add_overlay(&body);
    root.set_measure_overlay(&body, true);
    (root, body)
}

/// Captura en un hueco de `width` × `height`. Las que no lo llenan (ventanas altas, casi siempre) van
/// sobre una tarjeta; si no se puede traer, sale el icono de la app.
pub fn shot(ui: &UiRc, app: &Arc<App>, shot: &store_core::appstream::Screenshot, width: i32, height: i32) -> Option<gtk4::Widget> {
    let image = ui.shot_for(shot, width)?;
    let ratio = f64::from(image.width.max(1)) / f64::from(image.height.max(1));
    if image.width == 0 || (1.5..=1.85).contains(&ratio) {
        let (weak, app) = (std::rc::Rc::downgrade(ui), app.clone());
        return Some(ui.images.fit_or(&image.url, width, height, SHOT_RADIUS, move || Some(icon_card(&weak.upgrade()?, &app, height, true))).upcast());
    }
    let inset = 14;
    let (weak, a) = (std::rc::Rc::downgrade(ui), app.clone());
    let picture = ui.images.fit_or(&image.url, width - 2 * inset, height - 2 * inset, SHOT_RADIUS - 4.0, move || Some(icon_card(&weak.upgrade()?, &a, height - 2 * inset, false)));
    for set in [Overlay::set_margin_top, Overlay::set_margin_bottom, Overlay::set_margin_start, Overlay::set_margin_end] {
        set(&picture, inset);
    }
    Some(surface::card(&picture, SHOT_RADIUS, alpha::CARD, 0.0).upcast())
}

/// El icono de una app en grande, en el hueco de una captura.
fn icon_card(ui: &UiRc, app: &App, height: i32, filled: bool) -> gtk4::Widget {
    let icon = ui.images.icon(&app.icon, 112);
    let room = GtkBox::builder().height_request(height).halign(Align::Center).build();
    room.append(&icon);
    let branded = app.info.branding.light.is_some() || app.info.branding.dark.is_some();
    match (filled, branded) {
        (false, _) => room.upcast(),
        (_, true) => colored(&room, brand(app), SHOT_RADIUS).upcast(),
        _ => surface::card(&room, SHOT_RADIUS, alpha::CARD, 0.0).upcast(),
    }
}

/// Resultado de una búsqueda: la app, su nota y una captura debajo.
pub fn result(ui: &UiRc, app: &Arc<App>) -> Button {
    let row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(12).build();
    row.append(&ui.images.icon(&app.icon, ROW_ICON));
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).valign(Align::Center).hexpand(true).build();
    texts.append(&short(&app.info.name, "store-tile-name"));
    texts.append(&short(&app.info.summary, "store-app-summary"));
    let rating = ui.rating(app);
    if rating.total() > 0 {
        let note = GtkBox::builder().spacing(6).margin_top(2).build();
        note.append(&stars(rating.average(), 11));
        note.append(&label(&compact(rating.total().into()), "store-fact-note"));
        texts.append(&note);
    }
    row.append(&texts);
    row.append(&get_button::new(ui, app, Pill::Get));

    let width = column_width(ui) - 2 * RESULT_INSET;
    let height = width * 5 / 8;
    let picture = app.info.screenshots.first().and_then(|s| shot(ui, app, s, width, height)).unwrap_or_else(|| icon_card(ui, app, height, true));
    picture.set_margin_start(RESULT_INSET);
    picture.set_margin_end(RESULT_INSET);
    let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).margin_top(14).margin_bottom(20).build();
    root.append(&row);
    root.append(&picture);
    let button = Button::builder().child(&root).has_frame(false).css_classes(["mui-button", "store-row"]).valign(Align::Start).build();
    goes_to(ui, &button, format!("app:{}", app.id()));
    button
}

/// Una cantidad en corto: 950, 220 k, 1.4 M.
pub fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{} k", n / 1_000),
        _ => format!("{:.1} M", n as f64 / 1e6),
    }
}

/// Ancho de una columna en la ventana actual, para pedir las imágenes a su tamaño.
pub fn column_width(ui: &Ui) -> i32 {
    Shelf::column_width(ui.content_width(), PADDING, COLUMN)
}

fn color(rgb: u32) -> Rgba {
    Rgba::hex(rgb)
}

/// Si un color pide letra oscura.
fn is_light(c: Rgba) -> bool {
    0.299 * c.r + 0.587 * c.g + 0.114 * c.b > 0.62
}

/// Fondo squircle de un color, con algo más de luz arriba.
fn colored(content: &impl IsA<gtk4::Widget>, c: Rgba, radius: f64) -> Overlay {
    let bg = DrawingArea::builder().can_target(false).build();
    bg.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let g = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        let (top, low) = (c.toward_white(0.10), c.scaled(0.90));
        g.add_color_stop_rgb(0.0, top.r, top.g, top.b);
        g.add_color_stop_rgb(1.0, low.r, low.g, low.b);
        shape::squircle(cr, 0.0, 0.0, w, h, radius);
        let _ = cr.set_source(&g);
        let _ = cr.fill();
    });
    let o = Overlay::builder().child(&bg).build();
    o.add_overlay(content);
    o.set_measure_overlay(content, true);
    o
}

/// El color de marca de una app para el aspecto actual, o uno neutro.
fn brand(app: &App) -> Rgba {
    let b = app.info.branding;
    let dark = libadwaita::StyleManager::default().is_dark();
    let pick = if dark { b.dark.or(b.light) } else { b.light.or(b.dark) };
    pick.map_or(Rgba::new(0.25, 0.27, 0.32, 1.0), color)
}

/// Portada: el color de la app, su texto a la izquierda y una captura a la derecha.
pub fn hero(ui: &UiRc, app: &Arc<App>, eyebrow: &str) -> Button {
    let back = brand(app);
    let ink = if is_light(back) { "store-on-light" } else { "store-on-dark" };
    let width = ui.content_width() - 2 * PADDING;
    let shot_width = width * 58 / 100;

    let text = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).margin_start(44).margin_end(24).valign(Align::Center).hexpand(true).build();
    text.append(&line(eyebrow, "store-eyebrow"));
    text.append(&lines(&app.info.name, "store-hero-title", 2));
    text.append(&lines(&app.info.summary, "store-hero-text", 3));
    let bottom = GtkBox::builder().orientation(Orientation::Horizontal).spacing(12).margin_top(12).halign(Align::Start).build();
    bottom.append(&ui.images.icon(&app.icon, 48));
    bottom.append(&get_button::new(ui, app, Pill::OnColor));
    text.append(&bottom);

    let row = GtkBox::builder().orientation(Orientation::Horizontal).height_request(HERO_HEIGHT).css_classes([ink]).build();
    row.append(&text);
    if let Some(shot) = app.info.screenshots.first().and_then(|s| ui.shot_for(s, shot_width)) {
        let h = HERO_HEIGHT - 48;
        let (iw, ih) = (shot.width.max(1) as f64, shot.height.max(1) as f64);
        let ratio = if shot.width > 0 { iw / ih } else { 1.6 };
        let w = ((f64::from(h) * ratio) as i32).min(shot_width);
        let picture = ui.images.fit(&shot.url, w, h, 14.0);
        picture.set_hexpand(false);
        picture.set_size_request(w, h);
        picture.set_valign(Align::Center);
        picture.set_margin_end(28);
        row.append(&picture);
    }
    let button = Button::builder().child(&colored(&row, back, CARD_RADIUS)).has_frame(false).css_classes(["mui-button"]).build();
    goes_to(ui, &button, format!("app:{}", app.id()));
    button
}

/// Tarjeta de las secciones: rótulo en acento, título, resumen y una captura debajo.
pub fn feature(ui: &UiRc, app: &Arc<App>, eyebrow: &str) -> Button {
    let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(3).build();
    root.append(&line(eyebrow, "store-feature-eyebrow"));
    root.append(&line(&app.info.name, "store-feature-title"));
    root.append(&line(&app.info.summary, "store-feature-text"));
    let width = column_width(ui);
    if let Some(shot) = app.info.screenshots.first().and_then(|s| ui.shot_for(s, width)) {
        let picture = ui.images.fit(&shot.url, width - 56, FEATURE_HEIGHT - 48, 10.0);
        picture.set_margin_top(24);
        picture.set_margin_bottom(24);
        picture.set_margin_start(28);
        picture.set_margin_end(28);
        let frame = colored(&picture, brand(app), CARD_RADIUS);
        frame.set_margin_top(10);
        root.append(&frame);
    }
    let button = Button::builder().child(&root).has_frame(false).css_classes(["mui-button"]).build();
    goes_to(ui, &button, format!("app:{}", app.id()));
    button
}

/// Una colección con nombre: qué apps reúne y sus colores.
pub struct Story {
    pub id: &'static str,
    pub any: &'static [&'static str],
    pub none: &'static [&'static str],
    colors: (u32, u32),
}

pub const STORIES: [Story; 8] = [
    Story { id: "games", any: &["Game"], none: &["Emulator", "PackageManager", "Utility"], colors: (0xffb199, 0xff6a5b) },
    Story { id: "photos", any: &["Photography"], none: &[], colors: (0xffd36b, 0xff9a1f) },
    Story { id: "music", any: &["Midi", "Sequencer", "Mixer", "AudioVideoEditing"], none: &["Game"], colors: (0xd9a7ff, 0x8a4dff) },
    Story { id: "learn", any: &["Education", "Languages", "Astronomy", "Geography"], none: &["Game"], colors: (0x9fe6c8, 0x23a97c) },
    Story { id: "organize", any: &["Calendar", "ProjectManagement", "ContactManagement"], none: &[], colors: (0xa8d3ff, 0x2f7bf0) },
    Story { id: "code", any: &["IDE"], none: &[], colors: (0xb9c3d6, 0x4c5a78) },
    Story { id: "chat", any: &["Chat", "InstantMessaging", "VideoConference"], none: &["Game"], colors: (0xa6ecf2, 0x12a4b8) },
    Story { id: "care", any: &["FileTools", "Archiving", "Monitor", "Security"], none: &["Development"], colors: (0xffc2dc, 0xe84a8a) },
];

/// Tarjeta de una colección, con sus iconos en un círculo de color.
pub fn story(ui: &UiRc, story: &'static Story, apps: &[Arc<App>]) -> Button {
    let text = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).hexpand(true).valign(Align::Start).build();
    text.append(&line(t(&format!("store.story_{}_eyebrow", story.id)), "store-story-eyebrow"));
    text.append(&lines(t(&format!("store.story_{}_title", story.id)), "store-story-title", 3));
    let body = lines(t(&format!("store.story_{}_text", story.id)), "store-story-text", 3);
    body.set_margin_top(4);
    text.append(&body);

    const CIRCLE: i32 = 170;
    let (top, low) = (color(story.colors.0), color(story.colors.1));
    let circle = DrawingArea::builder().content_width(CIRCLE).content_height(CIRCLE).can_target(false).build();
    circle.set_draw_func(move |_, cr, w, h| {
        let r = f64::from(w.min(h)) / 2.0;
        let g = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, 2.0 * r);
        g.add_color_stop_rgb(0.0, top.r, top.g, top.b);
        g.add_color_stop_rgb(1.0, low.r, low.g, low.b);
        cr.arc(r, r, r, 0.0, std::f64::consts::TAU);
        let _ = cr.set_source(&g);
        let _ = cr.fill();
    });
    let collage = Overlay::builder().child(&circle).valign(Align::Center).build();
    let icons = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).halign(Align::Center).valign(Align::Center).build();
    let mut rest = apps.iter();
    for n in [3, 2] {
        let row = GtkBox::builder().spacing(4).halign(Align::Center).build();
        for app in rest.by_ref().take(n) {
            row.append(&ui.images.icon(&app.icon, 44));
        }
        icons.append(&row);
    }
    collage.add_overlay(&icons);

    let row = GtkBox::builder().spacing(16).margin_start(30).margin_end(26).margin_top(26).margin_bottom(26).height_request(STORY_HEIGHT - 52).build();
    row.append(&text);
    row.append(&collage);
    let card = surface::card(&row, CARD_RADIUS, alpha::CARD, 0.0);
    let button = Button::builder().child(&card).has_frame(false).css_classes(["mui-button"]).build();
    goes_to(ui, &button, format!("list:story:{}", story.id));
    button
}

/// Las colecciones en las que sale una app.
pub fn stories_with(app: &App) -> Vec<&'static Story> {
    STORIES.iter().filter(|s| app.is_any(s.any) && !app.is_any(s.none)).collect()
}

/// Colección con su imagen arriba (iconos en abanico sobre sus colores) y el texto debajo.
pub fn story_picture(ui: &UiRc, story: &'static Story, apps: &[Arc<App>]) -> Button {
    const SIDE: i32 = 104;
    const STEP: f32 = 76.0;
    /// Lo que sobresalen las esquinas al girar.
    const MARGIN: f32 = 22.0;
    let width = column_width(ui);
    let fan = gtk4::Fixed::builder().halign(Align::Center).valign(Align::Center).margin_end(MARGIN as i32).margin_bottom(MARGIN as i32).build();
    let count = apps.len().clamp(1, 4);
    let middle = (count - 1) as f32 / 2.0;
    let side = SIDE as f32 + 2.0 * super::images::ICON_PAD as f32;
    for (i, app) in apps.iter().take(count).enumerate() {
        let away = i as f32 - middle;
        let icon = ui.images.icon(&app.icon, SIDE);
        fan.put(&icon, 0.0, 0.0);
        let place = gtk4::gsk::Transform::new()
            .translate(&gtk4::graphene::Point::new(MARGIN + i as f32 * STEP + side / 2.0, MARGIN + 36.0 - away * 24.0 + side / 2.0))
            .rotate(24.0 - i as f32 * 12.0)
            .translate(&gtk4::graphene::Point::new(-side / 2.0, -side / 2.0));
        fan.set_child_transform(&icon, Some(&place));
    }
    let bg = DrawingArea::builder().height_request(width * 9 / 16).build();
    let (light, deep) = (color(story.colors.0), color(story.colors.1));
    bg.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let g = gtk4::cairo::LinearGradient::new(0.0, 0.0, w, h);
        g.add_color_stop_rgb(0.0, light.r, light.g, light.b);
        g.add_color_stop_rgb(1.0, deep.r, deep.g, deep.b);
        shape::squircle(cr, 0.0, 0.0, w, h, SHOT_RADIUS);
        let _ = cr.set_source(&g);
        let _ = cr.fill();
    });
    let picture = Overlay::builder().child(&bg).build();
    picture.add_overlay(&fan);
    let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(3).build();
    root.append(&picture);
    let eyebrow = line(t(&format!("store.story_{}_eyebrow", story.id)), "store-story-eyebrow");
    eyebrow.set_margin_top(12);
    root.append(&eyebrow);
    root.append(&line(t(&format!("store.story_{}_title", story.id)), "store-feature-title"));
    root.append(&line(t(&format!("store.story_{}_text", story.id)), "store-feature-text"));
    let button = Button::builder().child(&root).has_frame(false).css_classes(["mui-button"]).build();
    goes_to(ui, &button, format!("list:story:{}", story.id));
    button
}

/// Cinco estrellas para una nota de 0 a 5.
pub fn stars(value: f64, size: i32) -> GtkBox {
    let row = GtkBox::builder().spacing(1).valign(Align::Center).css_classes(["store-stars"]).build();
    for i in 0..5 {
        let rest = value - f64::from(i);
        let icon = if rest >= 0.75 {
            "starred-symbolic"
        } else if rest >= 0.25 {
            "semi-starred-symbolic"
        } else {
            "non-starred-symbolic"
        };
        row.append(&gtk4::Image::builder().icon_name(icon).pixel_size(size).build());
    }
    row
}

/// Rejilla de columnas que se reparten el ancho, para «Ver todo» y las búsquedas.
pub fn grid() -> gtk4::FlowBox {
    let grid = gtk4::FlowBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(4)
        .column_spacing(GAP as u32)
        .css_classes(["store-grid"])
        .valign(Align::Start)
        .build();
    margins(&grid);
    grid
}

pub fn grid_append(grid: &gtk4::FlowBox, child: &impl IsA<gtk4::Widget>) {
    child.set_width_request(COLUMN);
    let cell = gtk4::FlowBoxChild::builder().child(child).focusable(false).build();
    grid.append(&cell);
}
