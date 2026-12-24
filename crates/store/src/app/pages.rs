//! Las páginas, menos la ficha de una app. Cada una tiene una ruta: el nombre de la fila de la
//! barra lateral, `category:…`, `list:…`, `search:…`, `reviews:…` o `app:…`.

use super::cards::{self, app_row, app_shelf, feature, hero, line, lines, section, story, Story, STORIES};
use super::{date, detail, review, search, size, Pending, UiRc, RUNTIMES, SYSTEM};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Orientation};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::button;
use malus_de_ui::progress_ring::{Progress, ProgressRing};
use malus_de_ui::shelf::Shelf;
use malus_de_ui::surface::Pill;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use store_core::catalog::{self, App, Shelf as ShelfSpec};
use store_core::jobs::Status;
use store_core::{history, now_unix};

/// Filas que se añaden de una vez a una lista larga.
const BATCH: usize = 48;

/// Título y contenido de una página.
pub fn build(ui: &UiRc, id: &str) -> (String, GtkBox) {
    let page = cards::column();
    // La ficha acaba en una franja que llega hasta el final.
    page.set_margin_bottom(if id.starts_with("app:") { 0 } else { 36 });
    let title = match id.split_once(':') {
        Some(("app", app)) => detail::fill(ui, &page, app),
        Some(("search", query)) => search::fill(ui, &page, query),
        Some(("reviews", app)) => review::page(ui, &page, app),
        Some(("category", category)) => {
            let (title, apps) = resolve(ui, &format!("cat:{category}"));
            page.append(&cards::page_title(&title, None));
            category_body(ui, &page, category, &apps);
            title
        }
        Some(("list", route)) => {
            let (title, apps) = resolve(ui, route);
            page.append(&cards::page_title(&title, None));
            let ranked = matches!(route, "popular");
            long_list(ui, &page, apps, BATCH, move |ui, i, app| app_row(ui, app, None, ranked.then_some(i + 1), true).upcast());
            title
        }
        _ => {
            let title = t(&format!("store.nav_{id}")).to_string();
            match id {
                "create" => shelves(ui, &page, &title, "create", &catalog::CREATE),
                "work" => shelves(ui, &page, &title, "work", &catalog::WORK),
                "play" => shelves(ui, &page, &title, "play", &catalog::PLAY),
                "develop" => shelves(ui, &page, &title, "develop", &catalog::DEVELOP),
                "categories" => categories(ui, &page, &title),
                "installed" => installed(ui, &page, &title),
                "updates" => updates(ui, &page, &title),
                _ => discover(ui, &page, &title),
            }
            title
        }
    };
    (title, page)
}

/// Las apps de una lista y su nombre.
fn resolve(ui: &UiRc, route: &str) -> (String, Vec<Arc<App>>) {
    let data = ui.data.borrow().clone();
    let known = |ids: &[String]| ids.iter().filter_map(|id| data.catalog.get(id).cloned()).collect::<Vec<_>>();
    let select = |any: &[&str], none: &[&str]| data.catalog.select(&data.charts.installs, |a| a.is_any(any) && !a.is_any(none));
    let mut parts = route.splitn(3, ':');
    match (parts.next().unwrap_or(""), parts.next(), parts.next()) {
        ("popular", ..) => (t("store.popular").into(), known(&data.charts.popular)),
        ("trending", ..) => (t("store.trending").into(), known(&data.charts.trending)),
        ("added", ..) => (t("store.added").into(), known(&data.charts.added)),
        ("updated", ..) => (t("store.updated").into(), known(&data.charts.updated)),
        ("story", Some(id), _) => match STORIES.iter().find(|s| s.id == id) {
            Some(s) => (t(&format!("store.story_{id}_title")).into(), select(s.any, s.none)),
            None => Default::default(),
        },
        ("cat", Some(id), _) => match catalog::CATEGORIES.iter().find(|c| c.0 == id) {
            Some(c) => (t(&format!("store.cat_{id}")).into(), select(c.2, &[])),
            None => Default::default(),
        },
        ("shelf", Some(section), Some(id)) => match specs(section).iter().find(|s| s.0 == id) {
            Some(s) => (t(&format!("store.shelf_{section}_{id}")).into(), select(s.1, s.2)),
            None => Default::default(),
        },
        ("dev", Some(_), _) => {
            let name = route.trim_start_matches("dev:");
            (name.into(), data.catalog.select(&data.charts.installs, |a| a.info.developer == name))
        }
        _ => Default::default(),
    }
}

fn specs(section: &str) -> &'static [ShelfSpec] {
    match section {
        "create" => &catalog::CREATE,
        "work" => &catalog::WORK,
        "play" => &catalog::PLAY,
        "develop" => &catalog::DEVELOP,
        _ => &[],
    }
}

/// Apps con las que se puede hacer una portada: con capturas y color propios.
fn showy(app: &App) -> bool {
    !app.info.screenshots.is_empty() && (app.info.branding.light.is_some() || app.info.branding.dark.is_some())
}

/// Sección con un estante de filas; no pone nada si no hay apps.
fn rows(ui: &UiRc, page: &GtkBox, title: &str, apps: &[Arc<App>], route: &str, ranked: bool) {
    if apps.is_empty() {
        return;
    }
    let all = (apps.len() > 6).then(|| format!("list:{route}"));
    page.append(&section(ui, title, all));
    page.append(&app_shelf(ui, apps, ranked));
}

fn discover(ui: &UiRc, page: &GtkBox, title: &str) {
    page.append(&cards::page_title(title, None));
    let data = ui.data.borrow().clone();
    let get = |id: &String| data.catalog.get(id).cloned();

    let mut featured: Vec<(Arc<App>, &str)> = Vec::new();
    let mut add = |ids: &mut dyn Iterator<Item = &String>, eyebrow: &'static str, max: usize| {
        for app in ids.filter_map(get).filter(|a| showy(a)).take(max) {
            if featured.iter().all(|(a, _)| a.id() != app.id()) {
                featured.push((app, eyebrow));
            }
        }
    };
    add(&mut data.charts.today.iter(), t("store.eyebrow_today"), 1);
    add(&mut data.charts.picks.iter(), t("store.eyebrow_week"), 5);
    add(&mut data.charts.trending.iter(), t("store.eyebrow_trending"), 4);
    if !featured.is_empty() {
        let shelf = Shelf::new(1, 5000);
        for (app, eyebrow) in &featured {
            shelf.append(&hero(ui, app, eyebrow));
        }
        page.append(&shelf);
    }

    let stories: Vec<(&'static Story, Vec<Arc<App>>)> = STORIES
        .iter()
        .map(|s| (s, data.catalog.select(&data.charts.installs, |a| a.is_any(s.any) && !a.is_any(s.none))))
        .filter(|(_, apps)| apps.len() >= 5)
        .collect();
    let shelf = Shelf::new(1, 360);
    shelf.set_margin_top(24);
    for (s, apps) in &stories {
        shelf.append(&story(ui, s, apps));
    }
    page.append(&shelf);

    for (key, route, ranked) in
        [("popular", "popular", true), ("trending", "trending", false), ("added", "added", false), ("updated", "updated", false)]
    {
        let (_, apps) = resolve(ui, route);
        rows(ui, page, t(&format!("store.{key}")), &apps, route, ranked);
    }
    if data.charts.popular.is_empty() {
        // Sin las listas de Flathub queda lo que se sepa del catálogo.
        for (id, _, _) in catalog::CATEGORIES.iter().take(6) {
            let route = format!("cat:{id}");
            let (title, apps) = resolve(ui, &route);
            rows(ui, page, &title, &apps, &route, false);
        }
    }
}

/// Crear, Trabajar, Jugar y Desarrollar: tarjetas con captura y un estante por tema.
fn shelves(ui: &UiRc, page: &GtkBox, title: &str, id: &str, specs: &[ShelfSpec]) {
    page.append(&cards::page_title(title, None));
    let data = ui.data.borrow().clone();
    let lists: Vec<(String, String, Vec<Arc<App>>)> = specs
        .iter()
        .map(|s| {
            let route = format!("shelf:{id}:{}", s.0);
            let (title, apps) = resolve(ui, &route);
            (title, route, apps)
        })
        .collect();

    // Una de cada tema, por turnos, para que no salgan todas del primero.
    let cards_shelf = Shelf::new(1, 360);
    let mut seen: Vec<&str> = Vec::new();
    for turn in 0..2 {
        for (title, _, apps) in &lists {
            if let Some(app) = apps.iter().filter(|a| showy(a) && !seen.contains(&a.id())).nth(turn) {
                seen.push(app.id());
                cards_shelf.append(&feature(ui, app, title));
            }
        }
    }
    if !seen.is_empty() {
        page.append(&cards_shelf);
    }

    let any = |a: &App| specs.iter().any(|s| a.is_any(s.1) && !a.is_any(s.2));
    let fresh: Vec<Arc<App>> = data.charts.added.iter().filter_map(|i| data.catalog.get(i)).filter(|a| any(a)).take(24).cloned().collect();
    if fresh.len() >= 3 {
        page.append(&section(ui, t(&format!("store.new_{id}")), None));
        page.append(&app_shelf(ui, &fresh, false));
    }
    for (title, route, apps) in &lists {
        rows(ui, page, title, apps, route, false);
    }
}

fn categories(ui: &UiRc, page: &GtkBox, title: &str) {
    page.append(&cards::page_title(title, None));
    let grid = cards::grid();
    grid.set_max_children_per_line(3);
    grid.set_min_children_per_line(2);
    for (id, icon, _) in catalog::CATEGORIES {
        let row = GtkBox::builder().spacing(14).height_request(52).build();
        row.append(&gtk4::Image::builder().icon_name(icon).pixel_size(24).css_classes(["store-category-icon"]).build());
        let name = line(t(&format!("store.cat_{id}")), "store-category-name");
        name.set_hexpand(true);
        row.append(&name);
        let cell = cards::column();
        cell.append(&row);
        cell.append(&gtk4::Separator::builder().css_classes(["mui-separator"]).build());
        let b = gtk4::Button::builder().child(&cell).has_frame(false).css_classes(["mui-button"]).build();
        cards::goes_to(ui, &b, format!("category:{id}"));
        let child = gtk4::FlowBoxChild::builder().child(&b).focusable(false).build();
        grid.append(&child);
    }
    page.append(&grid);
    for id in ["utility", "graphics", "game", "development"] {
        let route = format!("cat:{id}");
        let (title, apps) = resolve(ui, &route);
        rows(ui, page, &title, &apps, &route, false);
    }
}

fn category_body(ui: &UiRc, page: &GtkBox, id: &str, apps: &[Arc<App>]) {
    let data = ui.data.borrow().clone();
    let shelf = Shelf::new(1, 360);
    let mut any = false;
    for app in apps.iter().filter(|a| showy(a)).take(8) {
        shelf.append(&feature(ui, app, app.info.developer.as_str()));
        any = true;
    }
    if any {
        page.append(&shelf);
    }
    let route = format!("cat:{id}");
    rows(ui, page, t("store.popular"), apps, &route, true);
    let fresh: Vec<Arc<App>> =
        data.charts.added.iter().filter_map(|i| data.catalog.get(i)).filter(|a| apps.iter().any(|b| b.id() == a.id())).cloned().collect();
    if fresh.len() >= 3 {
        page.append(&section(ui, t("store.added"), None));
        page.append(&app_shelf(ui, &fresh, false));
    }
    let mut verified: Vec<Arc<App>> = apps.iter().filter(|a| a.info.verified).skip(24).cloned().collect();
    verified.sort_by_key(|a| std::cmp::Reverse(a.updated));
    if verified.len() >= 3 {
        page.append(&section(ui, t("store.updated"), None));
        page.append(&app_shelf(ui, &verified, false));
    }
}

/// Lista a dos columnas, con lo que `make` hace de cada app, que crece de `batch` en `batch` al
/// llegar al final.
pub fn long_list(ui: &UiRc, page: &GtkBox, apps: Vec<Arc<App>>, batch: usize, make: impl Fn(&UiRc, usize, &Arc<App>) -> gtk4::Widget + 'static) {
    let grid = cards::grid();
    page.append(&grid);
    let apps = Rc::new(apps);
    let shown = Rc::new(Cell::new(0));
    let weak = Rc::downgrade(ui);
    let more = Rc::new({
        let grid = grid.downgrade();
        move || {
            let (Some(ui), Some(grid)) = (weak.upgrade(), grid.upgrade()) else { return };
            let from = shown.get();
            let to = (from + batch).min(apps.len());
            for (i, app) in apps[from..to].iter().enumerate() {
                cards::grid_append(&grid, &make(&ui, from + i, app));
            }
            shown.set(to);
        }
    });
    more();
    grid.connect_map(move |grid| {
        // Con la página ya puesta: su barra avisa al acercarse al final.
        let Some(adj) = grid.ancestor(gtk4::ScrolledWindow::static_type()).and_downcast::<gtk4::ScrolledWindow>().map(|s| s.vadjustment()) else { return };
        if unsafe { grid.data::<()>("store-more").is_some() } {
            return;
        }
        unsafe { grid.set_data("store-more", ()) };
        let more = more.clone();
        adj.connect_value_changed(move |a| {
            if a.value() + a.page_size() * 2.0 >= a.upper() {
                more();
            }
        });
    });
}

/// Mensaje centrado de una página sin nada.
pub fn empty(title: &str, body: &str) -> GtkBox {
    let b = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).halign(Align::Center).margin_top(150).build();
    let title = cards::label(title, "store-status-title");
    title.set_xalign(0.5);
    b.append(&title);
    let body = lines(body, "store-note", 4);
    body.set_max_width_chars(52);
    body.set_justify(gtk4::Justification::Center);
    b.append(&body);
    b
}

fn installed(ui: &UiRc, page: &GtkBox, title: &str) {
    page.append(&cards::page_title(title, None));
    let data = ui.data.borrow().clone();
    let state = ui.installed.borrow().clone();
    let mut apps: Vec<(Arc<App>, String)> = data
        .catalog
        .apps
        .iter()
        .filter_map(|a| {
            let offer = state.offer(a)?;
            let (_, bytes) = state.find(&offer.package)?;
            Some((a.clone(), format!("{} · {}", offer.origin, size(bytes))))
        })
        .collect();
    apps.sort_by_key(|(a, _)| a.info.name.to_lowercase());
    if apps.is_empty() {
        page.append(&empty(t("store.none_installed"), t("store.none_installed_body")));
        return;
    }
    let grid = cards::grid();
    for (app, subtitle) in &apps {
        let row = app_row(ui, app, Some(subtitle), None, true);
        cards::grid_append(&grid, &row);
    }
    page.append(&grid);
}

fn updates(ui: &UiRc, page: &GtkBox, title: &str) {
    let pending = ui.pending.borrow().clone();
    let several = pending.iter().flatten().filter(|p| p.key != SYSTEM).count() > 0;
    let weak = Rc::downgrade(ui);
    let link = if several {
        cards::link(t("store.update_all"), move || {
            if let Some(ui) = weak.upgrade() {
                ui.update_all();
            }
        })
    } else {
        cards::link(t("store.check_updates"), move || {
            if let Some(ui) = weak.upgrade() {
                *ui.pending.borrow_mut() = None;
                ui.rebuild("updates");
                ui.refresh(true);
            }
        })
    };
    page.append(&cards::page_title(title, Some(link.upcast_ref())));

    let recent: Vec<history::Entry> = history::load().into_iter().filter(|e| now_unix() - e.when < 45 * 86_400).take(20).collect();
    match pending {
        None => {
            let row = GtkBox::builder().spacing(10).margin_start(super::PADDING).margin_top(12).build();
            row.append(&gtk4::Spinner::builder().spinning(true).build());
            row.append(&cards::label(t("store.checking"), "store-note"));
            page.append(&row);
        }
        Some(list) if list.is_empty() && recent.is_empty() => page.append(&empty(t("store.up_to_date"), t("store.up_to_date_body"))),
        Some(list) if list.is_empty() => {
            let note = cards::label(t("store.up_to_date"), "store-note");
            note.set_margin_start(super::PADDING);
            page.append(&note);
        }
        Some(list) => {
            let head = cards::label(t("store.available"), "store-section-title");
            head.set_margin_start(super::PADDING);
            head.set_margin_bottom(10);
            page.append(&head);
            let grid = cards::grid();
            for p in &list {
                cards::grid_append(&grid, &update_card(ui, p));
            }
            page.append(&grid);
        }
    }

    let recent: Vec<_> = recent.iter().filter_map(|e| Some((ui.data.borrow().catalog.get(&e.id)?.clone(), e))).collect();
    if !recent.is_empty() {
        page.append(&section(ui, t("store.recent"), None));
        let grid = cards::grid();
        for (app, entry) in recent {
            let subtitle = if entry.version.is_empty() { date(entry.when) } else { format!("{} · {}", date(entry.when), entry.version) };
            let card = cards::column();
            card.append(&app_row(ui, &app, Some(&subtitle), None, false));
            if let Some(notes) = notes(ui, &app) {
                card.append(&notes);
            }
            cards::grid_append(&grid, &card);
        }
        page.append(&grid);
    }
}

/// Las novedades de la última versión, en dos líneas con «más».
fn notes(ui: &UiRc, app: &Arc<App>) -> Option<GtkBox> {
    let release = app.info.releases.first().filter(|r| !r.notes.is_empty())?;
    let text = detail::blocks_text(&release.notes);
    let row = GtkBox::builder().spacing(8).margin_bottom(18).build();
    let body = lines(&text.replace('\n', " "), "store-body", 2);
    body.set_hexpand(true);
    row.append(&body);
    if text.chars().count() > 110 {
        let (weak, title) = (Rc::downgrade(ui), tf("store.whats_new_in", &[("app", &app.info.name), ("v", &release.version)]));
        let more = cards::link(t("store.more"), move || {
            if let Some(ui) = weak.upgrade() {
                super::account::read(&ui, &title, &text);
            }
        });
        more.set_valign(Align::End);
        row.append(&more);
    }
    Some(row)
}

fn progress(status: &Status) -> Progress {
    if let Status::Running(step) = status { super::get_button::progress(*step) } else { Progress::Waiting }
}

fn update_card(ui: &UiRc, p: &Pending) -> gtk4::Widget {
    let subtitle = [Some(p.version.clone()).filter(|v| !v.is_empty()), (p.size > 0).then(|| size(p.size))];
    let subtitle = subtitle.into_iter().flatten().collect::<Vec<_>>().join(" · ");
    if let Some(app) = &p.app {
        let card = cards::column();
        card.append(&app_row(ui, app, Some(&subtitle), None, false));
        if let Some(notes) = notes(ui, app) {
            card.append(&notes);
        }
        return card.upcast();
    }
    // El sistema, los componentes compartidos y las apps que ya no están en ningún catálogo.
    let row = GtkBox::builder().spacing(15).height_request(80).build();
    let icon = if p.key == SYSTEM { "store-system-symbolic" } else { "store-package-symbolic" };
    let color = if p.key == SYSTEM { (malus_de_ui::Rgba::hex(0x8e8e93), malus_de_ui::Rgba::hex(0x636366)) } else { malus_de_ui::badge::BLUE };
    let badge = malus_de_ui::badge::badge(52, icon, 28, 24.0, color.0, color.1);
    badge.set_valign(Align::Center);
    badge.set_margin_start(3);
    row.append(&badge);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
    texts.append(&line(&p.name, "store-app-name"));
    let count = tf("store.n_packages", &[("n", &p.packages.len().to_string())]);
    let ready = p.key == SYSTEM && ui.system_ready.get();
    let sub = match p.key.as_str() {
        SYSTEM if ready => t("store.system_ready").to_string(),
        SYSTEM | RUNTIMES => format!("{count} · {}", size(p.size)),
        _ => subtitle,
    };
    texts.append(&line(&sub, "store-app-summary"));
    row.append(&texts);

    match ui.jobs.borrow().get(&p.key) {
        Some(status) => {
            let ring = ProgressRing::new(t("store.stop"));
            ring.set(progress(status));
            let (weak, key) = (Rc::downgrade(ui), p.key.clone());
            ring.button().connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.queue.cancel(&key);
                }
            });
            // Estas filas no tienen botón propio que se ponga al día: lo hace el anillo.
            let (weak, key) = (Rc::downgrade(ui), p.key.clone());
            let handle = ring.clone();
            ring.widget().add_tick_callback(move |_, _| {
                let Some(ui) = weak.upgrade() else { return glib::ControlFlow::Break };
                if let Some(status) = ui.jobs.borrow().get(&key) {
                    handle.set(progress(status));
                }
                glib::ControlFlow::Continue
            });
            row.append(ring.widget());
        }
        None => {
            let (pill, b) = button::pill(if ready { t("store.restart") } else { t("store.update") }, Pill::Get);
            let (weak, key) = (Rc::downgrade(ui), p.key.clone());
            b.connect_clicked(move |_| {
                let Some(ui) = weak.upgrade() else { return };
                if ready { super::account::restart_to_update(&ui) } else { ui.update(&key) }
            });
            row.append(&pill);
        }
    }
    row.upcast()
}
