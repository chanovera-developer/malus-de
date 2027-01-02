//! El selector de emojis y símbolos (`malus-de-clipboard-ui --emoji`).
//!
//! Los emojis, sus nombres y las palabras con las que se buscan son los que trae GTK, en inglés y en
//! el idioma del entorno. El elegido lo escribe el compositor en la ventana de la que se venía.

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, Align, Box as GtkBox, Label, Orientation, WindowHandle};
use malus_de_common::i18n::{self, t};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

const APP_ID: &str = "dev.malus.Emoji";
const COLUMNS: u32 = 9;
const MAX_RECENT: usize = 27;

/// Grupo de la tabla de GTK, icono y nombre. El 2 son modificadores sueltos, que no se muestran.
const KAOMOJI: u32 = 10;
const CATEGORIES: [(u32, &str, &str); 10] = [
    (0, "emoji-body-symbolic", "emoji.smileys"),
    (1, "emoji-people-symbolic", "emoji.people"),
    (3, "emoji-nature-symbolic", "emoji.nature"),
    (4, "emoji-food-symbolic", "emoji.food"),
    (5, "emoji-travel-symbolic", "emoji.travel"),
    (6, "emoji-activities-symbolic", "emoji.activities"),
    (7, "emoji-objects-symbolic", "emoji.objects"),
    (8, "emoji-symbols-symbolic", "emoji.symbols"),
    (9, "emoji-flags-symbolic", "emoji.flags"),
    (KAOMOJI, "face-smile-symbolic", "emoji.kaomoji"),
];

const CSS: &str = "
window.emoji-window, window.emoji-window.background { background-color: @view_bg_color; color: @view_fg_color; }
box.emoji-bar { min-height: 32px; padding: 0; background: none; box-shadow: none; }
label.emoji-title { font-size: 13px; font-weight: 700; }
label.emoji-heading { font-size: 11px; font-weight: 600; color: alpha(@view_fg_color, 0.55); }
label.emoji-empty { font-size: 13px; color: alpha(@view_fg_color, 0.55); }
gridview.emoji-grid { background: none; }
gridview.emoji-grid > child { padding: 0; min-width: 34px; min-height: 34px; border-radius: 9px; background: none; }
gridview.emoji-grid > child:hover, gridview.emoji-grid > child:selected { background: alpha(@view_fg_color, 0.1); }
gridview.emoji-grid label { font-size: 21px; }
gridview.emoji-grid label.kaomoji { font-size: 15px; }
button.emoji-tab { min-width: 27px; min-height: 26px; padding: 0; border: none; background: none; box-shadow: none; border-radius: 8px; color: alpha(@view_fg_color, 0.6); }
button.emoji-tab:hover { background: alpha(@view_fg_color, 0.07); }
button.emoji-tab.active { background: alpha(@accent_bg_color, 0.18); color: @accent_color; }
";

#[derive(Debug, Clone, PartialEq)]
struct Emoji {
    text: String,
    name: String,
    /// Nombre y palabras en los dos idiomas, para buscar.
    words: String,
    group: u32,
}

/// Tabla de GTK: códigos, nombre en inglés, nombre, palabras en inglés, palabras y grupo.
fn parse(data: &glib::Variant) -> Vec<Emoji> {
    type Row = (Vec<u32>, String, String, Vec<String>, Vec<String>, u32);
    data.iter()
        .filter_map(|row| row.get::<Row>())
        .filter(|row| row.5 != 2)
        .map(|(codes, english, name, keywords_en, keywords, group)| Emoji {
            // El 0 marca dónde iría el tono de piel.
            text: codes.into_iter().filter(|c| *c != 0).filter_map(char::from_u32).collect(),
            words: search_key(&[vec![english.clone(), name.clone()], keywords_en, keywords].concat().join(" ")),
            name: if name.is_empty() { english } else { name },
            group,
        })
        .collect()
}

fn search_key(text: &str) -> String {
    malus_de_common::keyboard_layouts::sort_key(text)
}

fn symbols() -> Vec<Emoji> {
    let mut result = Vec::new();
    for (group, category, entries) in [
        (8, "matemáticas mathematics math", &[
            ("±", "más menos", "plus minus"), ("×", "multiplicar", "multiply"),
            ("÷", "dividir", "divide"), ("≠", "distinto", "not equal"),
            ("≈", "aproximadamente", "approximately"), ("≤", "menor o igual", "less or equal"),
            ("≥", "mayor o igual", "greater or equal"), ("∞", "infinito", "infinity"),
            ("√", "raíz cuadrada", "square root"), ("π", "pi", "pi"),
            ("∑", "sumatoria", "sum"), ("∫", "integral", "integral"),
            ("∆", "delta", "delta"), ("∂", "derivada parcial", "partial derivative"),
            ("∈", "pertenece", "member of"), ("∅", "conjunto vacío", "empty set"),
            ("²", "cuadrado", "squared"), ("³", "cubo", "cubed"),
        ][..]),
        (8, "flechas arrows", &[
            ("←", "izquierda", "left"), ("→", "derecha", "right"),
            ("↑", "arriba", "up"), ("↓", "abajo", "down"),
            ("↖", "noroeste", "northwest"), ("↗", "noreste", "northeast"),
            ("↘", "sureste", "southeast"), ("↙", "suroeste", "southwest"),
            ("↔", "horizontal", "horizontal"), ("↕", "vertical", "vertical"),
            ("⇒", "implica", "implies"), ("⇔", "equivalencia", "equivalence"),
        ][..]),
        (8, "divisas monedas currency money", &[
            ("$", "peso dólar", "peso dollar"), ("€", "euro", "euro"),
            ("£", "libra", "pound"), ("¥", "yen yuan", "yen yuan"),
            ("¢", "centavo", "cent"), ("₹", "rupia", "rupee"),
            ("₩", "won", "won"), ("₽", "rublo", "ruble"),
            ("₿", "bitcoin", "bitcoin"), ("₺", "lira", "lira"),
        ][..]),
        (KAOMOJI, "kaomoji emoticono emoticon", &[
            ("(＾▽＾)", "alegría", "happy"), ("(╥﹏╥)", "llanto", "cry"),
            ("(づ｡◕‿‿◕｡)づ", "abrazo", "hug"), ("(≧▽≦)", "risa", "laugh"),
            ("(｡♥‿♥｡)", "amor", "love"), ("(¬_¬)", "sospecha", "suspicious"),
            ("(=^･ω･^=)", "gato", "cat"), ("(￣o￣) zZ", "sueño", "sleep"),
            ("(・_・;)", "nervios", "nervous"), ("(｡•̀ᴗ-)✧", "guiño", "wink"),
            (r"¯\_(ツ)_/¯", "encogerse de hombros", "shrug"), ("(╯°□°)╯︵ ┻━┻", "volcar mesa", "table flip"),
        ][..]),
    ] {
        for &(text, es, en) in entries {
            result.push(Emoji {
                text: text.into(),
                name: if i18n::current_language().code() == "es" { es } else { en }.into(),
                words: search_key(&format!("{category} {es} {en}")),
                group,
            });
        }
    }
    result
}

fn load() -> Vec<Emoji> {
    let code = i18n::current_language().code();
    let path = format!("/org/gtk/libgtk/emoji/{code}.data");
    let flags = gio::ResourceLookupFlags::NONE;
    let bytes = gio::Resource::load(format!("/usr/share/gtk-4.0/emoji/{code}.gresource"))
        .and_then(|resource| resource.lookup_data(&path, flags))
        .or_else(|_| gio::resources_lookup_data("/org/gtk/libgtk/emoji/en.data", flags));
    let mut emojis = match bytes {
        Ok(bytes) => {
            let kind = glib::VariantTy::new("a(aussasasu)").expect("tipo fijo");
            parse(&glib::Variant::from_bytes_with_type(&bytes, kind))
        }
        Err(err) => {
            tracing::warn!("GTK no trae la lista de emojis: {err}");
            Vec::new()
        }
    };
    emojis.extend(symbols());
    emojis
}

/// Todas las palabras buscadas tienen que empezar alguna de las del emoji.
fn matches(emoji: &Emoji, query: &str) -> bool {
    emoji.text == query || query
        .split_whitespace()
        .all(|wanted| emoji.words.split(|c: char| !c.is_alphanumeric()).any(|word| word.starts_with(wanted)))
}

fn recent_path() -> PathBuf {
    // `~/.local/share`, como el historial del portapapeles.
    glib::user_data_dir().join("malus-de/emoji-recent")
}

fn load_recent() -> Vec<String> {
    std::fs::read_to_string(recent_path())
        .map(|text| text.lines().filter(|l| !l.is_empty()).take(MAX_RECENT).map(str::to_string).collect())
        .unwrap_or_default()
}

fn remember(emoji: &str) {
    let mut recent = load_recent();
    recent.retain(|e| e != emoji);
    recent.insert(0, emoji.to_string());
    recent.truncate(MAX_RECENT);
    let path = recent_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(err) = std::fs::write(&path, recent.join("\n")) {
        tracing::warn!("no se guardan los emojis recientes: {err}");
    }
}

fn install_css() {
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_USER + 4);
}

pub fn run() {
    let app = gtk4::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            // Volver a pedirlo lo cierra.
            window.close();
            return;
        }
        if let Err(err) = libadwaita::init() {
            tracing::warn!("no se pudo iniciar libadwaita: {err}");
        }
        gtk4::Window::set_default_icon_name("face-smile");
        let app_sig = app.clone();
        glib::unix_signal_add_local(libc::SIGTERM, move || {
            app_sig.quit();
            glib::ControlFlow::Break
        });
        build(app).present();
    });
    app.run_with_args::<&str>(&[]);
}

fn build(app: &gtk4::Application) -> gtk4::ApplicationWindow {
    install_css();
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title(t("emoji.title"))
        .default_width(342)
        .default_height(400)
        .resizable(false)
        .css_classes(["emoji-window"])
        .build();

    let title = Label::builder().label(t("emoji.title")).css_classes(["emoji-title"]).build();
    let bar = gtk4::CenterBox::builder().css_classes(["emoji-bar"]).build();
    bar.set_start_widget(Some(&malus_de_ui::lights::traffic_lights(
        malus_de_ui::lights::Lights::CloseWithDimmed,
    )));
    bar.set_center_widget(Some(&title));
    window.set_titlebar(Some(&WindowHandle::builder().child(&bar).build()));

    let emojis = Rc::new(load());
    let model = gtk4::StringList::new(&[]);
    let selection = gtk4::SingleSelection::builder().model(&model).autoselect(false).can_unselect(true).build();
    let names: Rc<std::collections::HashMap<String, String>> =
        Rc::new(emojis.iter().map(|e| (e.text.clone(), e.name.clone())).collect());
    let wide: Rc<std::collections::HashSet<String>> = Rc::new(emojis.iter()
        .filter(|e| e.group == KAOMOJI).map(|e| e.text.clone()).collect());
    let wide_labels = wide.clone();
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
        item.set_child(Some(&Label::builder().halign(Align::Center).valign(Align::Center).build()));
    });
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
        let text = item.item().and_downcast::<gtk4::StringObject>().map(|s| s.string()).unwrap_or_default();
        if let Some(label) = item.child().and_downcast::<Label>() {
            if wide_labels.contains(text.as_str()) {
                label.add_css_class("kaomoji");
            } else {
                label.remove_css_class("kaomoji");
            }
            label.set_label(&text);
            label.set_tooltip_text(names.get(text.as_str()).map(String::as_str));
        }
    });
    let grid = gtk4::GridView::builder()
        .model(&selection)
        .factory(&factory)
        .min_columns(COLUMNS)
        .max_columns(COLUMNS)
        .single_click_activate(true)
        .css_classes(["emoji-grid"])
        .build();
    let scrolled = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&grid)
        .build();
    let empty = Label::builder().label(t("emoji.nothing_found")).css_classes(["emoji-empty"]).build();
    let stack = gtk4::Stack::builder().vexpand(true).build();
    stack.add_named(&scrolled, Some("grid"));
    stack.add_named(&empty, Some("empty"));

    let search = gtk4::SearchEntry::builder().placeholder_text(t("emoji.search")).hexpand(true).build();
    let heading = Label::builder().xalign(0.0).margin_start(4).css_classes(["emoji-heading"]).build();
    let tabs = GtkBox::builder().orientation(Orientation::Horizontal).homogeneous(true).build();

    let recent = load_recent();
    // Categoría a la vista; `None`, los recientes.
    let category: Rc<Cell<Option<u32>>> = Rc::new(Cell::new((recent.is_empty()).then_some(0)));
    let buttons: Rc<RefCell<Vec<(Option<u32>, gtk4::Button)>>> = Rc::default();

    let refresh: Rc<dyn Fn()> = {
        let (emojis, model, category, buttons) = (emojis.clone(), model.clone(), category.clone(), buttons.clone());
        let (search, heading, stack, scrolled) = (search.clone(), heading.clone(), stack.clone(), scrolled.clone());
        let recent = recent.clone();
        let grid = grid.clone();
        Rc::new(move || {
            let query = search_key(search.text().trim());
            let shown: Vec<&str> = if !query.is_empty() {
                emojis.iter().filter(|e| matches(e, &query)).map(|e| e.text.as_str()).collect()
            } else {
                match category.get() {
                    Some(group) => emojis.iter().filter(|e| e.group == group).map(|e| e.text.as_str()).collect(),
                    None => recent.iter().map(String::as_str).collect(),
                }
            };
            let columns = if shown.iter().any(|s| wide.contains(*s)) { 2 } else { COLUMNS };
            grid.set_min_columns(1);
            grid.set_max_columns(columns);
            grid.set_min_columns(columns);
            model.splice(0, model.n_items(), &shown);
            scrolled.vadjustment().set_value(0.0);
            stack.set_visible_child_name(if shown.is_empty() { "empty" } else { "grid" });
            let name = CATEGORIES.iter().find(|(group, ..)| Some(*group) == category.get()).map(|c| c.2);
            heading.set_label(t(match name {
                _ if !query.is_empty() => "emoji.results",
                Some(name) => name,
                None => "emoji.recent",
            }));
            for (group, button) in buttons.borrow().iter() {
                if *group == category.get() && query.is_empty() {
                    button.add_css_class("active");
                } else {
                    button.remove_css_class("active");
                }
            }
        })
    };

    let entries = (!recent.is_empty())
        .then_some((None, "emoji-recent-symbolic", "emoji.recent"))
        .into_iter()
        .chain(CATEGORIES.iter().map(|(group, icon, name)| (Some(*group), *icon, *name)));
    for (group, icon, name) in entries {
        let image = gtk4::Image::builder().icon_name(icon).pixel_size(16).build();
        let button = gtk4::Button::builder()
            .child(&image)
            .tooltip_text(t(name))
            .css_classes(["emoji-tab"])
            .halign(Align::Center)
            .build();
        let (category, search, refresh) = (category.clone(), search.clone(), refresh.clone());
        button.connect_clicked(move |_| {
            category.set(group);
            if search.text().is_empty() {
                refresh();
            } else {
                search.set_text("");
            }
        });
        tabs.append(&button);
        buttons.borrow_mut().push((group, button));
    }
    {
        let refresh = refresh.clone();
        search.connect_search_changed(move |_| refresh());
    }

    let pick: Rc<dyn Fn(u32)> = {
        let (model, window) = (model.clone(), window.clone());
        Rc::new(move |position| {
            let Some(text) = model.string(position) else { return };
            remember(&text);
            if let Err(err) = IpcClient::send_command(IpcMessage::InsertText { text: text.to_string() }) {
                tracing::warn!("el compositor no recibió el emoji: {err}");
            }
            window.close();
        })
    };
    {
        let pick = pick.clone();
        grid.connect_activate(move |_, position| pick(position));
    }
    {
        // Intro en la búsqueda elige el primero.
        let pick = pick.clone();
        search.connect_activate(move |_| pick(0));
    }
    {
        let window = window.clone();
        search.connect_stop_search(move |_| window.close());
    }
    let keys = gtk4::EventControllerKey::new();
    {
        let grid = grid.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Down {
                grid.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    search.add_controller(keys);
    // Al pinchar fuera desaparece, como el de macOS.
    window.connect_is_active_notify(|window| {
        if window.is_active() { return; }
        // El cierre también quita el foco. Esperar a que GTK termine de retirar
        // la ventana antes de decidir si el clic fuera aún requiere cerrarla.
        let weak = window.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(window) = weak.upgrade().filter(|w| w.is_visible() && !w.is_active()) {
                window.close();
            }
        });
    });
    malus_de_ui::modal::keys(window.upcast_ref::<gtk4::Window>(), None);

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .margin_start(12)
        .margin_end(12)
        .margin_top(4)
        .margin_bottom(10)
        .build();
    content.append(&malus_de_ui::field::wrap(&search, None));
    content.append(&heading);
    content.append(&stack);
    content.append(&tabs);
    window.set_child(Some(&content));
    refresh();
    search.grab_focus();
    window
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_are_searchable_by_name_category_and_literal() {
        let items = symbols();
        for (query, text) in [("raiz", "√"), ("arrow right", "→"), ("divisa yen", "¥"),
            ("kaomoji abrazo", "(づ｡◕‿‿◕｡)づ"), ("∫", "∫")] {
            assert!(items.iter().any(|e| e.text == text && matches(e, &search_key(query))), "{query}");
        }
    }

    fn table() -> glib::Variant {
        let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        vec![
            (vec![0x1F600u32], "grinning face".to_string(), "cara sonriendo".to_string(), words(&["smile"]), words(&["sonrisa"]), 0u32),
            (vec![0x1F44B, 0], "waving hand".to_string(), "mano saludando".to_string(), words(&["wave"]), words(&["adiós"]), 1),
            (vec![0x1F3FB], "light skin tone".to_string(), String::new(), vec![], vec![], 2),
        ]
        .to_variant()
    }

    #[test]
    fn the_gtk_table_is_understood() {
        let emojis = parse(&table());
        assert_eq!(emojis.len(), 2, "los tonos de piel sueltos no salen");
        assert_eq!(emojis[0].text, "😀");
        assert_eq!(emojis[1].text, "👋", "sin el hueco del tono de piel");
        assert_eq!(emojis[1].name, "mano saludando");
    }

    #[test]
    fn search_ignores_accents_and_works_in_both_languages() {
        let emojis = parse(&table());
        let found = |query: &str| emojis.iter().filter(|e| matches(e, &search_key(query))).count();
        assert_eq!(found("adios"), 1);
        assert_eq!(found("ADIÓS mano"), 1);
        assert_eq!(found("smile"), 1);
        assert_eq!(found("riendo"), 0, "solo el principio de las palabras");
    }
}
