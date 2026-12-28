//! Hoja «Fuentes de entrada»: las elegidas, con el dibujo de su teclado, las ayudas al escribir y, con
//! «+», las del sistema por idioma.

use crate::gesture_pane::{pending, reload_input, Choices, Pane};
use crate::sharing_sheets::{inert_switch, note, rows, separator, ListCard, ListOptions, Sheet};
use crate::sheet_nav::Nav;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation, PolicyType, ScrolledWindow, SearchEntry};
use crate::menubar_pane::save_menubar_and_reload;
use malus_de_common::config::{InputConfig, KeyboardPrefsConfig, MenuBarConfig, QuoteStyle};
use malus_de_common::i18n::{t, Language};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_common::keyboard_layouts::{catalog, languages, sort_key, InputSource, LayoutEntry};
use malus_de_ui::select::Select;
use malus_de_ui::{button, glass, list, paint, shape, surface};
use std::cell::RefCell;
use std::rc::Rc;
use xkbcommon::xkb;

const WIDTH: i32 = 682;
const HEIGHT: i32 = 451;
const SIDEBAR: i32 = 226;

/// Lo que se elige en Ajustes > Teclado: `input.toml`, `keyboard.toml` y si el menú está en la barra.
pub(crate) struct Config {
    pub input: InputConfig,
    pub prefs: KeyboardPrefsConfig,
    pub menu_bar: MenuBarConfig,
}

impl Choices for Config {
    fn load() -> Self {
        Self { input: InputConfig::load(), prefs: KeyboardPrefsConfig::load(), menu_bar: MenuBarConfig::load() }
    }

    fn save(&self) {
        for (file, saved) in [("input.toml", self.input.save()), ("keyboard.toml", self.prefs.save())] {
            if let Err(err) = saved {
                tracing::warn!("no se pudo guardar {file}: {err}");
            }
        }
        reload_input();
        if self.menu_bar != MenuBarConfig::load() {
            save_menubar_and_reload(&self.menu_bar);
        }
    }
}

impl Config {
    pub fn sources(&self) -> Vec<InputSource> {
        self.prefs.input_sources(&self.input)
    }

    fn add(&mut self, source: InputSource) {
        let mut sources = self.sources();
        if sources.contains(&source) {
            return;
        }
        // Con más de una, la tecla Globo pasa a cambiar entre ellas y su menú sale en la barra, como en macOS.
        if sources.len() == 1 {
            self.menu_bar.input_source = true;
            self.prefs.globe_key_action_idx = 0;
        }
        sources.push(source);
        self.prefs.sources = sources;
    }

    /// Quita una fuente, salvo la última. Si era la activa, devuelve la que pasa a serlo.
    fn remove(&mut self, source: &InputSource) -> Option<InputSource> {
        let mut sources = self.sources();
        if sources.len() < 2 {
            return None;
        }
        sources.retain(|other| other != source);
        let next = (self.input.input_source() == *source).then(|| sources[0].clone());
        if let Some(next) = &next {
            self.input.keyboard_layout = next.layout.clone();
            self.input.keyboard_variant = next.variant.clone();
        }
        self.prefs.sources = sources;
        next
    }
}

/// «Latinoamericano y Estadounidense».
pub(crate) fn joined_names(sources: &[InputSource]) -> String {
    let names: Vec<String> = sources.iter().map(InputSource::display_name).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} {} {last}", rest.join(", "), t("settings_keyboard.and")),
        Some((only, _)) => only.clone(),
        None => String::new(),
    }
}

fn source_badge(source: &InputSource) -> Label {
    Label::builder().label(source.badge()).css_classes(["input-source-badge"]).valign(Align::Center).build()
}

struct SourcesSheet {
    window: ApplicationWindow,
    nav: Rc<Nav>,
    remove: Button,
    content: ScrolledWindow,
    aids: GtkBox,
    /// Sostiene los controles de `aids`.
    _pane: Rc<Pane<Config>>,
    drawing: KeyboardDrawing,
    sources: RefCell<Vec<InputSource>>,
    on_change: Rc<dyn Fn()>,
}

/// Abre la hoja. `on_change` se llama con cada cambio de fuentes.
pub(crate) fn open(window: &ApplicationWindow, on_change: Rc<dyn Fn()>) {
    let nav = Nav::new();
    let sidebar = GtkBox::builder().orientation(Orientation::Vertical).build();
    let scroller = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).child(&nav.column).build();
    sidebar.append(&scroller);
    sidebar.append(&separator());
    let tool = |icon: &str, tooltip: &str| {
        let image = Image::builder().icon_name(icon).pixel_size(11).build();
        let tool = Button::builder().child(&image).tooltip_text(tooltip).has_frame(false).width_request(24).height_request(20).build();
        button::style(&tool, button::Look::Icon, 0, 0);
        tool
    };
    let add = tool("list-add-symbolic", t("settings_keyboard.src_add_tooltip"));
    let remove = tool("list-remove-symbolic", t("settings_keyboard.src_remove_tooltip"));
    let bar = GtkBox::builder().margin_top(3).margin_bottom(3).margin_start(8).build();
    bar.append(&add);
    bar.append(&remove);
    sidebar.append(&bar);

    let sheet = Sheet::new(window, t("settings_keyboard.input_sources_title"), WIDTH).with_sidebar(&sidebar, SIDEBAR, HEIGHT);
    for side in ["margin-top", "margin-bottom", "margin-start", "margin-end"] {
        sheet.body.set_property(side, 0);
    }
    let content = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).hexpand(true).build();
    sheet.body.append(&content);
    let done = sheet.closing_button(t("settings_keyboard.done_btn"), surface::Pill::Accent);

    let (aids, pane) = typing_aids();
    pane.sync(&Config::load());
    let me = Rc::new(SourcesSheet {
        window: window.clone(),
        nav,
        remove: remove.clone(),
        content,
        aids,
        _pane: pane,
        drawing: KeyboardDrawing::new(260, 89),
        sources: RefCell::default(),
        on_change,
    });
    let weak = Rc::downgrade(&me);
    me.nav.connect_select(move |index| {
        if let Some(me) = weak.upgrade() {
            me.show(index);
        }
    });
    let weak = Rc::downgrade(&me);
    add.connect_clicked(move |_| {
        if let Some(me) = weak.upgrade() {
            show_add_sheet(&me);
        }
    });
    let weak = Rc::downgrade(&me);
    remove.connect_clicked(move |_| {
        if let Some(me) = weak.upgrade() {
            me.remove_selected();
        }
    });
    me.fill(0);
    sheet.present();
    done.grab_focus();
    let keep = RefCell::new(Some(me));
    sheet.dialog.connect_destroy(move |_| {
        keep.borrow_mut().take();
    });
}

impl SourcesSheet {
    fn fill(&self, selected: usize) {
        let sources = Config::load().sources();
        self.nav.clear();
        self.nav.add(None, t("settings_keyboard.src_all"));
        let line = separator();
        line.set_margin_top(6);
        line.set_margin_bottom(6);
        self.nav.column.append(&line);
        for source in &sources {
            self.nav.add(Some(source_badge(source).upcast_ref()), &source.display_name());
        }
        self.sources.replace(sources);
        self.nav.select(selected);
    }

    fn show(&self, index: usize) {
        let sources = self.sources.borrow();
        let source = index.checked_sub(1).and_then(|i| sources.get(i));
        self.remove.set_sensitive(source.is_some() && sources.len() > 1);
        match source {
            Some(source) => {
                self.drawing.show(Some(source));
                self.drawing.area.set_margin_top(28);
                self.content.set_child(Some(&self.drawing.area));
            }
            None => self.content.set_child(Some(&self.aids)),
        }
    }

    fn remove_selected(&self) {
        let Some(source) = self.nav.selected().checked_sub(1).and_then(|i| self.sources.borrow().get(i).cloned()) else { return };
        let mut config = Config::load();
        if let Some(next) = config.remove(&source) {
            activate(&next);
        }
        config.save();
        (self.on_change)();
        self.fill(1);
    }

    fn add(&self, source: InputSource) {
        let mut config = Config::load();
        config.add(source.clone());
        let index = config.sources().iter().position(|s| *s == source).unwrap_or(0) + 1;
        config.save();
        (self.on_change)();
        self.fill(index);
    }
}

fn activate(source: &InputSource) {
    let message = IpcMessage::SetKeyboardLayout { layout: source.layout.clone(), variant: source.variant.clone() };
    std::thread::spawn(move || {
        let _ = IpcClient::send_command(message);
    });
}

// ---- Todas las fuentes: ayudas al escribir ----

fn quotes(double: bool) -> Vec<String> {
    QuoteStyle::ALL
        .into_iter()
        .map(|style| {
            let (open, close) = style.marks(double);
            format!("{open}abc{close}")
        })
        .collect()
}

fn typing_aids() -> (GtkBox, Rc<Pane<Config>>) {
    let pane = Pane::<Config>::plain();
    let page = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).margin_top(18).margin_bottom(18).margin_start(18).margin_end(18).build();
    let switch = |title: &str, get: fn(&Config) -> bool, set: fn(&mut Config, bool)| pane.switch_row(t(title), None, get, set).0;
    let inert = |title: &str| pending(list::row(t(title), None, inert_switch(false).widget()));
    page.append(&rows(&[switch("settings_keyboard.aid_menu", |c| c.menu_bar.input_source, |c, on| c.menu_bar.input_source = on)]));
    page.append(&rows(&[
        inert("settings_keyboard.aid_spelling"),
        switch("settings_keyboard.aid_capitalize", |c| c.prefs.auto_capitalize, |c, on| c.prefs.auto_capitalize = on),
        inert("settings_keyboard.aid_predictive"),
        inert("settings_keyboard.aid_replies"),
        switch("settings_keyboard.aid_period", |c| c.prefs.period_with_double_space, |c, on| c.prefs.period_with_double_space = on),
    ]));
    let dictionary = Select::new(&[t("settings_keyboard.aid_dictionary_auto")], 0);
    dictionary.set_sensitive(false);
    page.append(&rows(&[pending(list::row(t("settings_keyboard.aid_dictionary"), None, dictionary.widget()))]));
    let quote_row = |title: &str, double: bool, get: fn(&Config) -> QuoteStyle, set: fn(&mut Config, QuoteStyle)| {
        let marks = quotes(double);
        let marks: Vec<&str> = marks.iter().map(String::as_str).collect();
        let select = Select::new(&marks, 0);
        let weak = Rc::downgrade(&pane);
        select.connect_changed(move |index| {
            if let Some(pane) = weak.upgrade() {
                pane.change(|config| set(config, QuoteStyle::ALL[index as usize]));
            }
        });
        let shown = select.clone();
        pane.on_sync(move |config| {
            shown.set_selected_silent(get(config).index() as u32);
            shown.set_sensitive(config.prefs.smart_quotes_and_dashes);
        });
        list::row(t(title), None, select.widget())
    };
    page.append(&rows(&[
        switch("settings_keyboard.aid_quotes", |c| c.prefs.smart_quotes_and_dashes, |c, on| c.prefs.smart_quotes_and_dashes = on),
        quote_row("settings_keyboard.aid_double", true, |c| c.prefs.double_quotes, |c, style| c.prefs.double_quotes = style),
        quote_row("settings_keyboard.aid_single", false, |c| c.prefs.single_quotes, |c, style| c.prefs.single_quotes = style),
    ]));
    let limits = note(t("settings_keyboard.aid_note"));
    limits.set_margin_start(10);
    limits.set_margin_end(10);
    page.append(&limits);
    (page, pane)
}

// ---- Agregar por idioma ----

/// Las distribuciones del idioma `(código, nombre)`.
fn sources_of((language, name): &(String, String), entries: &[LayoutEntry]) -> Vec<InputSource> {
    let mut found: Vec<&LayoutEntry> = entries.iter().filter(|e| e.languages.iter().any(|code| code == language)).collect();
    // Primero las que se llaman como el idioma (la filipina también es para inglés) y las que no son
    // variantes, que son las habituales.
    let name = sort_key(name);
    found.sort_by_key(|e| (!sort_key(&e.name).starts_with(&name), !e.source.variant.is_empty(), sort_key(&e.source.display_name())));
    found.into_iter().map(|e| e.source.clone()).collect()
}

fn show_add_sheet(owner: &Rc<SourcesSheet>) {
    let sheet = Sheet::plain(&owner.window, t("settings_keyboard.input_sources_title"), 520);
    sheet.body.append(&note(t("settings_keyboard.src_add_hint")));
    let options = |accent| ListOptions { header: None, min_height: 150, accent, selectable: true, bar: None };
    let (left, right) = (Rc::new(ListCard::scrolling(options(false))), Rc::new(ListCard::scrolling(options(true))));
    left.root.set_size_request(176, 262);
    right.root.set_vexpand(true);
    let drawing = Rc::new(KeyboardDrawing::new(260, 89));
    let side = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).hexpand(true).build();
    side.append(&right.root);
    side.append(&drawing.area);
    let columns = GtkBox::builder().spacing(10).build();
    columns.append(&left.root);
    columns.append(&side);
    sheet.body.append(&columns);
    let search = SearchEntry::builder().placeholder_text(t("settings_keyboard.src_search")).css_classes(["sharing-search"]).build();
    let shell = glass::input_shell(&search, 26, None);
    shell.set_width_request(176);
    shell.set_halign(Align::Start);
    sheet.left.append(&shell);
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
    let confirm = sheet.button(t("settings_keyboard.add_btn"), surface::Pill::Accent);
    confirm.set_sensitive(false);

    // El idioma del sistema, el primero.
    let mut all = languages();
    let ours = match malus_de_common::i18n::current_language() {
        Language::Es => "spa",
        Language::En => "eng",
    };
    all.sort_by_key(|(code, _)| code != ours);
    let listed: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
    let offered: Rc<RefCell<Vec<InputSource>>> = Rc::default();
    let chosen = owner.sources.borrow().clone();

    let fill = {
        let (left, search, listed) = (left.clone(), search.clone(), listed.clone());
        move || {
            let wanted = sort_key(search.text().trim());
            let mut found: Vec<&(String, String)> = all.iter().filter(|(_, name)| sort_key(name).contains(&wanted)).collect();
            // Si no es un idioma, puede ser una distribución: «dvorak».
            if found.is_empty() {
                let named = |code: &String| catalog().iter().any(|e| e.languages.contains(code) && sort_key(&e.source.display_name()).contains(&wanted));
                found = all.iter().filter(|(code, _)| named(code)).collect();
            }
            listed.replace(found.iter().map(|language| (*language).clone()).collect());
            left.set_rows(found.iter().map(|(_, name)| plain_row(None, name)).collect());
            left.list.select_row(left.list.row_at_index(0).as_ref());
        }
    };
    let (sources, shown) = (right.clone(), offered.clone());
    let names = listed.clone();
    left.list.connect_row_selected(move |_, row| {
        let language = row.and_then(|row| names.borrow().get(row.index() as usize).cloned());
        let found = language.map(|language| sources_of(&language, catalog())).unwrap_or_default();
        shown.replace(found.clone());
        sources.set_rows(found.iter().map(|source| plain_row(Some(source), &source.display_name())).collect());
        let mut first = None;
        for (index, source) in found.iter().enumerate() {
            let Some(row) = sources.list.row_at_index(index as i32) else { continue };
            let free = !chosen.contains(source);
            row.set_selectable(free);
            row.set_activatable(free);
            row.set_sensitive(free);
            if free && first.is_none() {
                first = Some(row);
            }
        }
        sources.list.select_row(first.as_ref());
    });
    let (shown, button, area) = (offered.clone(), confirm.clone(), drawing.clone());
    right.list.connect_selected_rows_changed(move |list| {
        let offered = shown.borrow();
        let source = list.selected_row().and_then(|row| offered.get(row.index() as usize).cloned());
        button.set_sensitive(source.is_some());
        area.show(source.as_ref());
    });
    fill();
    search.connect_search_changed(move |_| fill());
    let accept = {
        let (owner, dialog, list) = (Rc::downgrade(owner), sheet.dialog.clone(), right.list.downgrade());
        Rc::new(move || {
            let row = list.upgrade().and_then(|list| list.selected_row());
            let source = row.and_then(|row| offered.borrow().get(row.index() as usize).cloned());
            if let (Some(owner), Some(source)) = (owner.upgrade(), source) {
                owner.add(source);
                crate::close_attached_modal(&dialog);
            }
        })
    };
    let (on_double, on_enter) = (accept.clone(), accept.clone());
    search.connect_activate(move |_| on_enter());
    confirm.connect_clicked(move |_| accept());
    right.list.set_activate_on_single_click(false);
    right.list.connect_row_activated(move |_, _| on_double());
    sheet.present();
    search.grab_focus();
}

fn plain_row(source: Option<&InputSource>, name: &str) -> GtkBox {
    let row = GtkBox::builder().spacing(7).height_request(23).margin_start(9).margin_end(9).build();
    if let Some(source) = source {
        row.append(&source_badge(source));
    }
    let label = Label::builder().label(name).css_classes(["mui-row-title"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).tooltip_text(name).build();
    row.append(&label);
    row
}

// ---- Dibujo del teclado ----

/// Códigos XKB de cada fila y lo que se mete la primera tecla, en anchos de tecla.
const ROWS: [(f64, &[u32]); 4] = [
    (0.0, &[49, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21]),
    (1.5, &[24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35]),
    (1.75, &[38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 51]),
    (1.25, &[94, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61]),
];
/// Ancho del teclado, en teclas.
const ACROSS: f64 = 15.0;
/// Inicio y ancho de las teclas de la fila del espacio.
const BOTTOM: [(f64, f64); 7] = [(0.0, 1.25), (1.25, 1.25), (2.5, 1.25), (3.75, 6.25), (10.0, 1.25), (11.25, 1.25), (12.5, 2.5)];

/// Lo que escribe cada tecla de `ROWS` sin modificadores.
type Caps = Vec<Vec<String>>;

fn caps_of(source: &InputSource) -> Option<Caps> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_names(&context, "", "", &source.layout, &source.variant, None, xkb::KEYMAP_COMPILE_NO_FLAGS)?;
    let cap = |code: u32| keymap.key_get_syms_by_level(code.into(), 0, 0).first().map(|sym| cap_text(*sym)).unwrap_or_default();
    Some(ROWS.iter().map(|(_, keys)| keys.iter().map(|code| cap(*code)).collect()).collect())
}

fn cap_text(sym: xkb::Keysym) -> String {
    let name = xkb::keysym_get_name(sym);
    if let Some(accent) = name.strip_prefix("dead_") {
        return match accent {
            "acute" => "´",
            "grave" => "`",
            "circumflex" => "^",
            "tilde" => "~",
            "diaeresis" => "¨",
            "cedilla" => "¸",
            "caron" => "ˇ",
            "abovering" => "˚",
            "macron" => "¯",
            _ => "",
        }
        .to_string();
    }
    sym.key_char().filter(|c| !c.is_control()).map(String::from).unwrap_or_default()
}

struct KeyboardDrawing {
    area: DrawingArea,
    caps: Rc<RefCell<Option<Caps>>>,
}

impl KeyboardDrawing {
    fn new(width: i32, height: i32) -> Self {
        let area = DrawingArea::builder().content_width(width).content_height(height).halign(Align::Center).valign(Align::Start).build();
        let caps: Rc<RefCell<Option<Caps>>> = Rc::default();
        let shown = caps.clone();
        area.set_draw_func(move |area, cr, w, h| draw(area, cr, w as f64, h as f64, shown.borrow().as_ref()));
        Self { area, caps }
    }

    fn show(&self, source: Option<&InputSource>) {
        self.caps.replace(source.and_then(caps_of));
        self.area.queue_draw();
    }
}

fn draw(area: &DrawingArea, cr: &gtk4::cairo::Context, w: f64, h: f64, caps: Option<&Caps>) {
    let dark = libadwaita::StyleManager::default().is_dark();
    let fg = paint::foreground(area);
    let accent = paint::theme_accent(area);
    shape::squircle(cr, 0.5, 0.5, w - 1.0, h - 1.0, 9.0);
    shape::fill_preserve(cr, accent.with_alpha(0.07));
    cr.set_line_width(1.0);
    shape::stroke_preserve(cr, fg.with_alpha(0.13));
    cr.new_path();
    let (pad, gap) = (4.0, 1.6);
    let unit = (w - 2.0 * pad) / ACROSS;
    let line = (h - 2.0 * pad) / 5.0;
    let layout = area.create_pango_layout(None);
    let mut font = gtk4::pango::FontDescription::new();
    font.set_weight(gtk4::pango::Weight::Semibold);
    font.set_absolute_size((line * 0.68) * f64::from(gtk4::pango::SCALE));
    layout.set_font_description(Some(&font));
    let key = |x: f64, y: f64, width: f64, text: &str| {
        shape::squircle(cr, x + gap / 2.0, y + gap / 2.0, width - gap, line - gap, 4.0);
        shape::fill(cr, if text.is_empty() { fg.with_alpha(0.03) } else { fg.with_alpha(if dark { 0.10 } else { 0.05 }) });
        if text.is_empty() {
            return;
        }
        layout.set_text(text);
        let (tw, th) = layout.pixel_size();
        cr.move_to(x + (width - f64::from(tw)) / 2.0, y + (line - f64::from(th)) / 2.0);
        // Azul oscuro sobre claro, y claro sobre oscuro.
        let (r, g, b) = if dark { (0.68, 0.77, 0.95) } else { (0.23, 0.31, 0.53) };
        cr.set_source_rgb(r, g, b);
        pangocairo::functions::show_layout(cr, &layout);
    };
    for (row, (indent, keys)) in ROWS.iter().enumerate() {
        let y = pad + line * row as f64;
        if *indent > 0.0 {
            key(pad, y, unit * indent, "");
        }
        for index in 0..keys.len() {
            let text = caps.and_then(|caps| caps.get(row)?.get(index)).map_or("", String::as_str);
            key(pad + unit * (indent + index as f64), y, unit, text);
        }
        let end = indent + keys.len() as f64;
        if end < ACROSS {
            key(pad + unit * end, y, unit * (ACROSS - end), "");
        }
    }
    for (x, width) in BOTTOM {
        key(pad + unit * x, pad + line * 4.0, unit * width, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(layout: &str) -> Config {
        let input = InputConfig { keyboard_layout: layout.into(), keyboard_variant: String::new(), ..InputConfig::default() };
        Config { input, prefs: KeyboardPrefsConfig::default(), menu_bar: MenuBarConfig::default() }
    }

    #[test]
    fn a_second_source_gives_the_globe_key_something_to_do() {
        let mut config = config("latam");
        config.prefs.globe_key_action_idx = 1;
        let us = InputSource::new("us", "");
        config.add(us.clone());
        config.add(us.clone());
        assert_eq!(config.sources(), [InputSource::new("latam", ""), us.clone()]);
        assert_eq!(config.prefs.globe_key_action_idx, 0);
        assert!(config.menu_bar.input_source);
        assert_eq!(joined_names(&config.sources()).split(t("settings_keyboard.and")).count(), 2);

        // Quitar la activa deja puesta la otra, y la última no se puede quitar.
        assert_eq!(config.remove(&InputSource::new("latam", "")), Some(us.clone()));
        assert_eq!(config.input.keyboard_layout, "us");
        assert_eq!(config.remove(&us), None);
        assert_eq!(config.sources(), [us]);
    }

    #[test]
    fn the_drawing_follows_the_layout() {
        let Some(latam) = caps_of(&InputSource::new("latam", "")) else { return };
        assert_eq!(latam[0][1], "1");
        assert_eq!(latam[1][0], "q");
        assert_eq!(latam[2][9], "ñ");
        assert_eq!(latam[1][10], "´");
        let us = caps_of(&InputSource::new("us", "")).unwrap();
        assert_eq!(us[2][9], ";");
        let french = caps_of(&InputSource::new("fr", "")).unwrap();
        assert_eq!(french[1][0], "a");
        assert!(caps_of(&InputSource::new("no-existe", "")).is_none());
    }

    #[test]
    fn languages_offer_their_plain_layout_first() {
        let entry = |layout: &str, variant: &str, name: &str, languages: &[&str]| LayoutEntry {
            source: InputSource::new(layout, variant),
            name: name.into(),
            languages: languages.iter().map(|s| s.to_string()).collect(),
        };
        let entries = [
            entry("ph", "", "Filipino", &["eng"]),
            entry("us", "dvorak", "Inglés (Dvorak)", &["eng"]),
            entry("us", "", "Inglés (EE. UU.)", &["eng"]),
            entry("es", "", "Español", &["spa"]),
        ];
        let english = ("eng".to_string(), "Inglés".to_string());
        assert_eq!(sources_of(&english, &entries), [InputSource::new("us", ""), InputSource::new("us", "dvorak"), InputSource::new("ph", "")]);
    }
}
