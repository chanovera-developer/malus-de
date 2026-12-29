//! Las apps en Tiempo en pantalla: Apps y sitios, Permitir siempre y las categorías.

use crate::mac_dialogs::{show_mac_confirm, show_name_prompt};
use crate::screentime_code as code;
use crate::screentime_pane::{app_image, apps_text, card_of, category_badge, chevron, footer, footnote, header_card, row_button, Page, BLUE, GREEN};
use crate::screentime_report::{category_head, show_app_time, week_averages};
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{list_row, note, select_row, separator, title, ListCard, ListOptions, Sheet, INSET};
use crate::users_sheets::show_failure;
use crate::web_filter::{self, Access, Filter};
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Image, Label, Orientation, Overlay, PolicyType, ScrolledWindow, SearchEntry, SelectionMode};
use malus_de_common::i18n::{t, tf};
use malus_de_common::screen_time::{is_exempt, Category, Group, ScreenTimeConfig, ALL};
use malus_de_common::usage::{duration, App, Log};
use malus_de_ui::select::{Menu, Select};
use malus_de_ui::surface::Pill;
use malus_de_ui::{badge, button, glass, list, segmented};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// Las edades de la Tienda; 0 es sin límite.
const AGES: [u8; 5] = [0, 15, 12, 9, 3];
const ROW: i32 = 36;

/// «Todas las edades y Acceso completo a Internet».
pub(crate) fn summary(config: &ScreenTimeConfig, web: &Filter) -> String {
    tf("settings_screentime.summary", &[("age", &age_text(config.restrictions.max_age)), ("web", web_text(web.access))])
}

fn age_text(age: u8) -> String {
    match age {
        0 => t("settings_screentime.age_any").to_string(),
        n => tf("settings_screentime.age_up_to", &[("n", &n.to_string())]),
    }
}

fn web_text(access: Access) -> &'static str {
    t(match access {
        Access::Full => "settings_screentime.web_full",
        Access::Adults => "settings_screentime.web_adults",
        Access::Only => "settings_screentime.web_only",
    })
}

/// Cambia el filtro de sitios, que pide la contraseña de administrador, y rehace la página.
fn change_web(page: &Page, edit: impl FnOnce(&mut Filter)) {
    let mut filter = Filter::load();
    let before = filter.clone();
    edit(&mut filter);
    if filter == before {
        return;
    }
    let page = page.clone();
    in_background(move || filter.apply(), move |outcome| {
        page.refresh();
        if let Err(failure) = outcome {
            show_failure(&page.window, t("settings_screentime.web_error"), failure);
        }
    });
}

// ---- Apps y sitios -------------------------------------------------------------------------

#[derive(Clone)]
enum Entry {
    App(App),
    Site(String),
}

impl Entry {
    fn name(&self) -> &str {
        match self {
            Self::App(app) => &app.name,
            Self::Site(site) => site,
        }
    }
}

/// Las apps que se pueden bloquear o limitar.
fn apps() -> Vec<App> {
    App::all().into_iter().filter(|app| !is_exempt(&app.key)).collect()
}

thread_local!(static BLOCKED_TAB: Cell<bool> = const { Cell::new(false) });

/// Lo que va en cada pestaña.
fn entries(config: &ScreenTimeConfig, web: &Filter, blocked: bool) -> Vec<Entry> {
    let sites = match (blocked, web.access) {
        (true, _) => web.blocked.as_slice(),
        (false, Access::Only) => web.allowed.as_slice(),
        (false, _) => &[],
    };
    let apps = apps().into_iter().filter(|app| config.blocked.contains(&app.key) == blocked);
    sites.iter().cloned().map(Entry::Site).chain(apps.map(Entry::App)).collect()
}

pub(crate) fn fill(page: &Page, column: &GtkBox) {
    let config = ScreenTimeConfig::load();
    let web = Filter::load();
    let blocked = BLOCKED_TAB.get();

    let row = GtkBox::builder().spacing(8).build();
    row.append(&Label::builder().label(t("settings_screentime.restrictions")).css_classes(["mui-row-title"]).xalign(0.0).hexpand(true).build());
    row.append(&Label::builder().label(summary(&config, &web)).css_classes(["mui-row-value"]).build());
    row.append(&chevron());
    let here = page.clone();
    let restrictions = row_button(&row, move || show_restrictions(&here));
    let icon = ("screentime-apps-symbolic", BLUE);
    column.append(&header_card(icon, t("settings_screentime.apps_title"), t("settings_screentime.apps_about"), &[restrictions.upcast_ref()]));

    let top = GtkBox::builder().orientation(Orientation::Vertical).build();
    let here = page.clone();
    let tabs = segmented::new(&[t("settings_screentime.tab_allowed"), t("settings_screentime.tab_blocked")], usize::from(blocked), move |tab| {
        BLOCKED_TAB.set(tab == 1);
        here.refresh();
    });
    tabs.set_margin_start(INSET);
    tabs.set_margin_end(INSET);
    tabs.set_margin_top(10);
    tabs.set_margin_bottom(10);
    top.append(&tabs);
    top.append(&separator());
    let tools = GtkBox::builder().spacing(8).margin_start(INSET).margin_end(INSET).margin_top(9).margin_bottom(9).build();
    let search = SearchEntry::builder().placeholder_text(t("settings_screentime.search")).css_classes(["sharing-search"]).hexpand(true).build();
    let shell = glass::input_shell(&search, 26, None);
    shell.set_hexpand(true);
    tools.append(&shell);
    if blocked || web.access == Access::Only {
        let (wrap, add) = button::pill(t("settings_screentime.add_site"), Pill::Soft);
        tools.append(&wrap);
        let here = page.clone();
        add.connect_clicked(move |_| add_site(&here, blocked));
    }
    let (wrap, act) = button::pill(t(if blocked { "settings_screentime.allow" } else { "settings_screentime.block" }), Pill::Soft);
    act.set_sensitive(false);
    tools.append(&wrap);
    top.append(&tools);

    let all = Rc::new(entries(&config, &web, blocked));
    if all.is_empty() {
        top.append(&separator());
        let empty = GtkBox::builder().orientation(Orientation::Vertical).spacing(3).margin_top(46).margin_bottom(50).halign(Align::Center).build();
        empty.append(&Label::builder().label(t("settings_screentime.blocked_empty_title")).css_classes(["mui-row-title"]).build());
        empty.append(&Label::builder().label(t("settings_screentime.blocked_empty_body")).css_classes(["mui-row-subtitle"]).build());
        top.append(&empty);
        column.append(&crate::sharing_sheets::card(&top));
    } else {
        let card = ListCard::new(ListOptions { header: Some(&top), min_height: 0, accent: true, selectable: true, bar: None });
        card.list.set_selection_mode(SelectionMode::Multiple);
        let shown: Rc<RefCell<Vec<Entry>>> = Rc::default();
        let (selected, button) = (shown.clone(), act.clone());
        card.list.connect_selected_rows_changed(move |list| button.set_sensitive(!list.selected_rows().is_empty()));
        let (here, list) = (page.clone(), card.list.downgrade());
        act.connect_clicked(move |_| {
            let Some(list) = list.upgrade() else { return };
            let shown = selected.borrow();
            let picked: Vec<Entry> = list.selected_rows().iter().filter_map(|row| shown.get(row.index() as usize).cloned()).collect();
            move_entries(&here, &picked, !blocked);
        });
        let root = card.root.clone();
        let here = page.clone();
        let show = move |wanted: &str| {
            let wanted = wanted.trim().to_lowercase();
            let found: Vec<Entry> = all.iter().filter(|entry| entry.name().to_lowercase().contains(&wanted)).cloned().collect();
            card.set_rows(found.iter().map(|entry| entry_row(&here, entry)).collect());
            shown.replace(found);
        };
        show("");
        search.connect_search_changed(move |search| show(&search.text()));
        column.append(&root);
    }
    if web != Filter::default() || blocked {
        column.append(&footnote(t("settings_screentime.site_note")));
    }
}

fn entry_row(page: &Page, entry: &Entry) -> GtkBox {
    match entry {
        Entry::App(app) => {
            let row = list_row(Some(&app_image(&app.icon, 24)), &app.name, ROW);
            let info = button::info(&app.name);
            let (page, app) = (page.clone(), app.clone());
            info.connect_clicked(move |_| show_app_time(&page, &app));
            row.append(&info);
            row
        }
        Entry::Site(site) => {
            let icon = Image::builder().icon_name("store-perm-network-symbolic").pixel_size(20).margin_start(2).margin_end(2).build();
            list_row(Some(&icon), site, ROW)
        }
    }
}

/// Pasa a la otra pestaña lo elegido; un sitio sale de su lista.
fn move_entries(page: &Page, picked: &[Entry], block: bool) {
    let apps: Vec<App> = picked.iter().filter_map(|e| if let Entry::App(app) = e { Some(app.clone()) } else { None }).collect();
    let sites: Vec<String> = picked.iter().filter_map(|e| if let Entry::Site(site) = e { Some(site.clone()) } else { None }).collect();
    if !apps.is_empty() {
        set_blocked(page, &apps, block, || {});
    }
    let Some(first) = sites.first() else { return };
    let title = tf("settings_screentime.site_remove_title", &[("site", first)]);
    let (here, sites) = (page.clone(), sites.clone());
    show_mac_confirm(&page.window, &title, "", t("settings_screentime.site_remove"), Pill::Accent, move || {
        change_web(&here, |web| {
            let list = if block { &mut web.allowed } else { &mut web.blocked };
            list.retain(|site| !sites.contains(site));
        });
    });
}

/// Bloquea unas apps, preguntando antes, o las vuelve a permitir.
pub(crate) fn set_blocked(page: &Page, apps: &[App], block: bool, done: impl Fn() + 'static) {
    let (here, keys) = (page.clone(), apps.iter().map(|app| app.key.clone()).collect::<Vec<_>>());
    let set = move || {
        here.update(|config| {
            config.blocked.retain(|key| !keys.contains(key));
            if block {
                config.blocked.extend(keys.iter().cloned());
                config.always_allowed.retain(|key| !keys.contains(key));
            }
        });
        done();
    };
    if !block {
        return set();
    }
    let title = match apps {
        [app] => tf("settings_screentime.block_title", &[("app", &app.name)]),
        _ => tf("settings_screentime.block_title_many", &[("n", &apps.len().to_string())]),
    };
    show_mac_confirm(&page.window, &title, t("settings_screentime.block_body"), t("settings_screentime.block_ok"), Pill::Accent, set);
}

fn add_site(page: &Page, blocked: bool) {
    let here = page.clone();
    let accept = |text: &str| web_filter::site(text).is_some();
    show_name_prompt(&page.window, t("settings_screentime.site_prompt"), "", accept, move |text| {
        let Some(site) = web_filter::site(&text) else { return };
        change_web(&here, |web| {
            let list = if blocked { &mut web.blocked } else { &mut web.allowed };
            if !list.contains(&site) {
                list.push(site);
                list.sort();
            }
        });
    });
}

fn show_restrictions(page: &Page) {
    let (config, web) = (ScreenTimeConfig::load(), Filter::load());
    let sheet = Sheet::new(&page.window, t("settings_screentime.restrictions"), 550);
    sheet.body.append(&title(t("settings_screentime.restrictions")));
    let ages: Vec<String> = AGES.iter().map(|age| age_text(*age)).collect();
    let age = Select::new(&ages.iter().map(String::as_str).collect::<Vec<_>>(), AGES.iter().position(|a| *a == config.restrictions.max_age).unwrap_or(0) as u32);
    sheet.body.append(&card_of(&[select_row(t("settings_screentime.restrictions_age"), &age).upcast_ref()]));
    sheet.body.append(&footnote(t("settings_screentime.restrictions_age_about")));

    let modes = [Access::Full, Access::Adults, Access::Only];
    let access = Select::new(&modes.map(web_text), modes.iter().position(|m| *m == web.access).unwrap_or(0) as u32);
    let row = card_of(&[select_row(t("settings_screentime.restrictions_web"), &access).upcast_ref()]);
    row.set_margin_top(8);
    sheet.body.append(&row);
    let about = |mode: Access| {
        t(match mode {
            Access::Full => "settings_screentime.restrictions_web_about_full",
            Access::Adults => "settings_screentime.restrictions_web_about_adults",
            Access::Only => "settings_screentime.restrictions_web_about_only",
        })
    };
    let explained = footnote(about(web.access));
    sheet.body.append(&explained);
    sheet.body.append(&footnote(t("settings_screentime.site_note")));
    access.connect_changed(move |i| explained.set_label(about(modes[i as usize])));

    sheet.closing_button(t("common.cancel"), Pill::Soft);
    let ok = sheet.button(t("settings_wifi.ok_short"), Pill::Accent);
    let (here, dialog) = (page.clone(), sheet.dialog.clone());
    ok.connect_clicked(move |_| {
        here.update(|config| config.restrictions.max_age = AGES[age.selected() as usize]);
        change_web(&here, |web| web.access = modes[access.selected() as usize]);
        crate::close_attached_modal(&dialog);
    });
    sheet.present();
}

// ---- Permitir siempre ----------------------------------------------------------------------

/// Las que se permiten siempre y siguen instaladas.
pub(crate) fn always(config: &ScreenTimeConfig) -> Vec<App> {
    apps().into_iter().filter(|app| config.is_always(&app.key)).collect()
}

pub(crate) fn fill_always(page: &Page, column: &GtkBox) {
    let config = ScreenTimeConfig::load();
    let icon = ("screentime-always-symbolic", GREEN);
    column.append(&header_card(icon, t("settings_screentime.always_title"), t("settings_screentime.always_about"), &[]));
    let apps = always(&config);
    if apps.is_empty() {
        let row = list::empty_row();
        row.append(&Label::builder().label(t("settings_screentime.apps_none")).css_classes(["mui-row-title"]).xalign(0.0).build());
        column.append(&card_of(&[row.upcast_ref()]));
    } else {
        let card = ListCard::lined(ListOptions { header: None, min_height: 0, accent: false, selectable: false, bar: None });
        let row = |app: &App| {
            let row = list_row(Some(&app_image(&app.icon, 20)), &app.name, ROW);
            let remove = button::icon("list-remove-symbolic", t("settings_screentime.site_remove"));
            remove.set_valign(Align::Center);
            let (page, key) = (page.clone(), app.key.clone());
            remove.connect_clicked(move |_| page.update(|config| config.always_allowed.retain(|k| *k != key)));
            row.append(&remove);
            row
        };
        card.set_rows(apps.iter().map(row).collect());
        column.append(&card.root);
    }
    let (wrap, add) = button::pill(t("settings_screentime.always_add"), Pill::Soft);
    let here = page.clone();
    add.connect_clicked(move |_| {
        let page = here.clone();
        let chosen = ScreenTimeConfig::load().always_allowed;
        pick_apps(&here.window, self::apps(), &chosen, move |keys| {
            page.update(|config| {
                config.blocked.retain(|key| !keys.contains(key));
                config.always_allowed = keys;
            });
        });
    });
    column.append(&footer(t("settings_screentime.always_help"), &[wrap.upcast_ref()]));
}

/// Hoja para elegir apps, por orden alfabético. Las de `chosen` ya salen marcadas.
pub(crate) fn pick_apps(window: &ApplicationWindow, apps: Vec<App>, chosen: &[String], done: impl Fn(Vec<String>) + 'static) {
    let sheet = Sheet::new(window, t("settings_screentime.pick_title"), 550);
    let picked: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(chosen.iter().cloned().collect()));
    let marks: Rc<RefCell<Vec<(String, Image)>>> = Rc::default();
    let column = GtkBox::builder().orientation(Orientation::Vertical).build();
    let mut letter = String::new();
    for app in &apps {
        let first = initial(&app.name);
        if first != letter {
            column.append(&Label::builder().label(&first).css_classes(["screentime-letter"]).xalign(0.0).margin_start(INSET).margin_top(if letter.is_empty() { 7 } else { 14 }).margin_bottom(5).build());
            letter = first;
        }
        let row = GtkBox::builder().spacing(11).build();
        row.append(&app_image(&app.icon, 24));
        row.append(&Label::builder().label(&app.name).css_classes(["mui-row-title"]).xalign(0.0).hexpand(true).ellipsize(gtk4::pango::EllipsizeMode::End).build());
        let mark = Image::builder().icon_name("object-select-symbolic").pixel_size(14).css_classes(["screentime-check"]).build();
        mark.set_opacity(if picked.borrow().contains(&app.key) { 1.0 } else { 0.0 });
        row.append(&mark);
        marks.borrow_mut().push((app.key.clone(), mark.clone()));
        let (picked, key) = (picked.clone(), app.key.clone());
        let line = gtk4::Separator::builder().css_classes(["mui-separator"]).margin_start(45).margin_end(INSET).build();
        column.append(&line);
        column.append(&row_button(&row, move || {
            let mut picked = picked.borrow_mut();
            let on = !picked.remove(&key);
            if on {
                picked.insert(key.clone());
            }
            mark.set_opacity(if on { 1.0 } else { 0.0 });
        }));
    }
    let scroller = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).child(&column).height_request(430).build();
    sheet.body.append(&title(t("settings_screentime.pick_title")));
    sheet.body.append(&crate::sharing_sheets::card(&scroller));

    let everything = sheet.left_button(t("settings_screentime.select_all"));
    let set = picked.clone();
    everything.connect_clicked(move |button| {
        let marks = marks.borrow();
        let mut picked = set.borrow_mut();
        let all = picked.len() < marks.len();
        picked.clear();
        for (key, mark) in marks.iter() {
            if all {
                picked.insert(key.clone());
            }
            mark.set_opacity(if all { 1.0 } else { 0.0 });
        }
        button.set_label(t(if all { "settings_screentime.select_none" } else { "settings_screentime.select_all" }));
    });
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    let ok = sheet.button(t("settings_wifi.ok_short"), Pill::Accent);
    let dialog = sheet.dialog.clone();
    ok.connect_clicked(move |_| {
        let picked = picked.borrow();
        done(apps.iter().filter(|app| picked.contains(&app.key)).map(|app| app.key.clone()).collect());
        crate::close_attached_modal(&dialog);
    });
    sheet.present();
}

/// La letra de un nombre en la lista: sin acento, y `#` si no empieza por una.
fn initial(name: &str) -> String {
    let first = name.chars().next().unwrap_or('#').to_lowercase().next().unwrap_or('#');
    let plain = match first {
        'á' | 'à' | 'â' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        other => other,
    };
    if plain.is_alphabetic() { plain.to_uppercase().to_string() } else { "#".into() }
}

// ---- Categorías ------------------------------------------------------------------------------

/// Las apps de una categoría, de la que más se usa a la que menos, con sus segundos al día.
fn apps_in(config: &ScreenTimeConfig, category: &str) -> Vec<(App, u32)> {
    let averages = week_averages(&Log::load());
    let of = |app: &App| averages.get(&app.key).copied().unwrap_or(0);
    let belongs = |app: &App| config.category_of(&app.key) == category && !config.is_always(&app.key);
    let mut apps: Vec<(App, u32)> = apps().into_iter().filter(belongs).map(|app| (of(&app), app)).map(|(n, app)| (app, n)).collect();
    apps.sort_by_key(|app| std::cmp::Reverse(app.1));
    apps
}

/// Los iconos de tres apps de la categoría, para reconocerla.
pub(crate) fn app_stack(config: &ScreenTimeConfig, category: &str) -> GtkBox {
    let row = GtkBox::builder().valign(Align::Center).build();
    apps_in(config, category).iter().take(3).for_each(|(app, _)| row.append(&app_image(&app.icon, 20)));
    row
}

fn category_row(config: &ScreenTimeConfig, category: &Category) -> GtkBox {
    let row = GtkBox::builder().spacing(9).build();
    row.append(&category_badge(category, 28));
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
    texts.append(&Label::builder().label(category.title()).css_classes(["mui-row-title"]).xalign(0.0).build());
    texts.append(&Label::builder().label(apps_text(apps_in(config, &category.id).len())).css_classes(["mui-row-subtitle"]).xalign(0.0).build());
    row.append(&texts);
    row.append(&app_stack(config, &category.id));
    row
}

/// «Agregar nueva ⌄»: las que trae Malus y aún no están, o una con nombre propio.
fn add_button(page: &Page, taken: impl Fn() -> Vec<Group> + 'static, add: impl Fn(Group, &str) + 'static) -> Overlay {
    let text = Label::new(Some(t("settings_screentime.add_new")));
    let content = GtkBox::builder().spacing(8).build();
    content.append(&text);
    content.append(&Image::builder().icon_name("pan-down-symbolic").pixel_size(12).build());
    let button = Button::builder().child(&content).has_frame(false).css_classes(["sharing-popup"]).build();
    let wrap = malus_de_ui::surface::pill(&button, Pill::Soft);
    wrap.set_halign(Align::End);
    let (window, add) = (page.window.clone(), Rc::new(add));
    button.connect_clicked(move |button| {
        let menu = Menu::new(false);
        let known = taken();
        for (group, name) in [(Group::Entertainment, "usage.entertainment"), (Group::Games, "usage.games"), (Group::Social, "usage.social")] {
            if !known.contains(&group) {
                let add = add.clone();
                menu.append_action(t(name), true, move || add(group, ""));
            }
        }
        let (window, add) = (window.clone(), add.clone());
        menu.append_action(t("settings_screentime.custom"), true, move || {
            let add = add.clone();
            show_name_prompt(&window, t("settings_screentime.category_name"), t("settings_screentime.category_name_new"), |name| !name.trim().is_empty(), move |name| {
                add(Group::Custom, &name);
            });
        });
        menu.popup(button, &text);
    });
    wrap
}

/// «Transferir a»: elige la categoría de una app, y puede crearla.
pub(crate) fn show_transfer(page: &Page, app: &App, done: impl Fn() + 'static) {
    let sheet = Sheet::new(&page.window, t("settings_screentime.transfer_title"), 550);
    sheet.body.append(&title(t("settings_screentime.transfer_title")));
    let config = ScreenTimeConfig::load();
    let chosen = Rc::new(RefCell::new(config.category_of(&app.key).to_string()));
    let draft = Rc::new(RefCell::new(config));
    let holder = GtkBox::builder().orientation(Orientation::Vertical).build();
    sheet.body.append(&holder);
    let show: Rc<dyn Fn()> = {
        let (draft, chosen, holder) = (draft.clone(), chosen.clone(), holder.clone());
        Rc::new(move || {
            while let Some(child) = holder.first_child() {
                holder.remove(&child);
            }
            let config = draft.borrow();
            let marks: Rc<RefCell<Vec<(String, Image)>>> = Rc::default();
            let rows: Vec<Button> = config
                .all_categories()
                .iter()
                .map(|category| {
                    let row = category_row(&config, category);
                    let mark = Image::builder().icon_name("object-select-symbolic").pixel_size(14).css_classes(["screentime-check"]).build();
                    mark.set_opacity(if *chosen.borrow() == category.id { 1.0 } else { 0.0 });
                    row.append(&mark);
                    marks.borrow_mut().push((category.id.clone(), mark));
                    let (marks, chosen, id) = (marks.clone(), chosen.clone(), category.id.clone());
                    let button = row_button(&row, move || {
                        chosen.replace(id.clone());
                        marks.borrow().iter().for_each(|(other, mark)| mark.set_opacity(if *other == id { 1.0 } else { 0.0 }));
                    });
                    button.add_css_class("tall-row");
                    button
                })
                .collect();
            holder.append(&card_of(&rows.iter().map(|row| row.upcast_ref()).collect::<Vec<_>>()));
        })
    };
    show();
    let known = draft.clone();
    let taken = move || known.borrow().categories.iter().map(|c| c.group).collect();
    let (adding, chosen_new) = (draft.clone(), chosen.clone());
    sheet.body.append(&add_button(page, taken, move |group, name| {
        let id = adding.borrow_mut().add_category(group, name);
        chosen_new.replace(id);
        show();
    }));
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    let ok = sheet.button(t("settings_wifi.ok_short"), Pill::Accent);
    let (here, dialog, key) = (page.clone(), sheet.dialog.clone(), app.key.clone());
    ok.connect_clicked(move |_| {
        let mut config = draft.borrow().clone();
        config.move_to(&key, &chosen.borrow());
        here.update(|now| {
            // Solo lo que se toca en esta hoja.
            now.categories = config.categories;
            now.schedules = config.schedules;
        });
        crate::close_attached_modal(&dialog);
        done();
    });
    sheet.present();
}

/// Todas las categorías, para crearlas y repartir las apps.
pub(crate) fn show_categories(page: &Page) {
    let config = ScreenTimeConfig::load();
    let sheet = Sheet::new(&page.window, t("settings_screentime.categories"), 550);
    sheet.body.append(&title(t("settings_screentime.categories")));
    sheet.body.append(&note(t("settings_screentime.categories_about")));
    let rows: Vec<Button> = config
        .all_categories()
        .iter()
        .map(|category| {
            let row = category_row(&config, category);
            row.append(&chevron());
            let (page, id, dialog) = (page.clone(), category.id.clone(), sheet.dialog.clone());
            let button = row_button(&row, move || {
                crate::close_attached_modal(&dialog);
                show_category(&page, &id);
            });
            button.add_css_class("tall-row");
            button
        })
        .collect();
    sheet.body.append(&card_of(&rows.iter().map(|row| row.upcast_ref()).collect::<Vec<_>>()));
    let taken = || ScreenTimeConfig::load().categories.iter().map(|c| c.group).collect();
    let (here, dialog) = (page.clone(), sheet.dialog.clone());
    sheet.body.append(&add_button(page, taken, move |group, name| {
        here.update(|config| drop(config.add_category(group, name)));
        crate::close_attached_modal(&dialog);
        show_categories(&here);
    }));
    sheet.closing_button(t("settings_wifi.ok_short"), Pill::Accent);
    sheet.present();
}

/// Una lista de apps con lo que se usan al día.
fn averages_list(sheet: &Sheet, apps: &[(App, u32)]) {
    let total: u32 = apps.iter().map(|(_, n)| n).sum();
    let average = list::value_row(t("settings_screentime.category_average"), &duration(total)).0;
    sheet.body.append(&card_of(&[average.upcast_ref()]));
    sheet.body.append(&crate::screentime_pane::section(t("settings_screentime.category_apps"), None));
    if apps.is_empty() {
        let empty = Label::builder().label(t("settings_screentime.category_empty")).css_classes(["mui-row-subtitle"]).height_request(80).hexpand(true).build();
        let holder = GtkBox::builder().build();
        holder.append(&empty);
        sheet.body.append(&crate::sharing_sheets::card(&holder));
    } else {
        let card = ListCard::scrolling(ListOptions { header: None, min_height: 230, accent: false, selectable: false, bar: None });
        let row = |(app, seconds): &(App, u32)| {
            let row = list_row(Some(&app_image(&app.icon, 24)), &app.name, ROW);
            row.append(&Label::builder().label(duration(*seconds)).css_classes(["mui-row-title"]).build());
            row
        };
        card.set_rows(apps.iter().map(row).collect());
        sheet.body.append(&card.root);
    }
    sheet.body.append(&footnote(t("settings_screentime.category_note")));
}

/// Las apps que se permiten siempre, desde un intervalo del horario.
pub(crate) fn show_always(page: &Page) {
    let config = ScreenTimeConfig::load();
    let averages = week_averages(&Log::load());
    let of = |app: App| (averages.get(&app.key).copied().unwrap_or(0), app);
    let apps: Vec<(App, u32)> = always(&config).into_iter().map(of).map(|(n, app)| (app, n)).collect();
    let sheet = Sheet::new(&page.window, t("settings_screentime.always_title"), 470);
    let [top, bottom] = GREEN;
    let icon = badge::badge(30, "screentime-always-symbolic", 18, 13.0, top, bottom);
    sheet.body.append(&category_head(&icon, t("settings_screentime.always_title"), t("settings_screentime.always_about")));
    averages_list(&sheet, &apps);
    sheet.closing_button(t("settings_wifi.ok_short"), Pill::Accent);
    sheet.present();
}

/// Una categoría: lo que se usa y qué apps lleva.
pub(crate) fn show_category(page: &Page, id: &str) {
    let config = ScreenTimeConfig::load();
    let Some(category) = config.all_categories().into_iter().find(|c| c.id == id) else { return };
    let sheet = Sheet::new(&page.window, &category.title(), 470);
    sheet.body.append(&category_head(&category_badge(&category, 30), &category.title(), t("settings_screentime.category_about")));
    averages_list(&sheet, &apps_in(&config, id));

    // Cada acción cierra la hoja y, si queda algo que enseñar, la vuelve a abrir como haya quedado.
    let act = |button: &Button, action: Rc<dyn Fn(&Page)>| {
        let (page, dialog) = (page.clone(), sheet.dialog.clone());
        button.connect_clicked(move |_| {
            let (here, dialog, action) = (page.clone(), dialog.clone(), action.clone());
            code::unlocked(&page.window, move || {
                crate::close_attached_modal(&dialog);
                action(&here);
            });
        });
    };
    if id == ALL {
        act(&sheet.left_button(t("settings_screentime.categories")), Rc::new(show_categories));
    } else {
        let (own, name) = (id.to_string(), category.title());
        let remove = Rc::new(move |page: &Page| {
            let title = tf("settings_screentime.category_delete_title", &[("category", &name)]);
            let (here, own) = (page.clone(), own.clone());
            show_mac_confirm(&page.window, &title, t("settings_screentime.category_delete_body"), t("settings_screentime.delete"), Pill::Destructive, move || {
                here.update(|config| config.remove_category(&own));
            });
        });
        act(&sheet.left_button(t("settings_screentime.delete")), remove);
        if category.group == Group::Custom {
            let (own, name) = (id.to_string(), category.name.clone());
            let rename = Rc::new(move |page: &Page| {
                let (here, own) = (page.clone(), own.clone());
                show_name_prompt(&page.window, t("settings_screentime.category_name"), &name, |name| !name.trim().is_empty(), move |name| {
                    here.update(|config| config.categories.iter_mut().filter(|c| c.id == own).for_each(|c| c.name = name.trim().to_string()));
                });
            });
            act(&sheet.left_button(t("settings_screentime.category_rename")), rename);
        }
        let (own, apps) = (id.to_string(), category.apps.clone());
        let choose = Rc::new(move |page: &Page| {
            let (here, own) = (page.clone(), own.clone());
            pick_apps(&page.window, self::apps(), &apps, move |keys| {
                here.update(|config| {
                    config.categories.iter_mut().filter(|c| c.id == own).for_each(|c| c.apps.clear());
                    keys.iter().for_each(|key| config.move_to(key, &own));
                });
            });
        });
        act(&sheet.button(t("settings_screentime.category_apps_choose"), Pill::Soft), choose);
    }
    sheet.closing_button(t("settings_wifi.ok_short"), Pill::Accent);
    sheet.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_go_under_their_plain_letter() {
        assert_eq!(["Ábaco", "evince", "1Password", "Ñandú", ""].map(initial), ["A", "E", "#", "Ñ", "#"]);
    }

    #[test]
    fn a_site_is_listed_only_where_it_counts() {
        let config = ScreenTimeConfig::default();
        let web = Filter { access: Access::Full, blocked: vec!["a.com".into()], allowed: vec!["b.com".into()] };
        let sites = |web: &Filter, blocked| entries(&config, web, blocked).iter().filter(|e| matches!(e, Entry::Site(_))).count();
        assert_eq!((sites(&web, true), sites(&web, false)), (1, 0));
        assert_eq!(sites(&Filter { access: Access::Only, ..web }, false), 1);
    }
}
