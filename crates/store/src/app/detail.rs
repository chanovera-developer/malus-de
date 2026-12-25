//! La ficha de una app: cabecera, datos, complementos, novedades, capturas, descripción, reseñas,
//! permisos, ficha técnica y otras que se le parecen.

use super::cards::{self, label, line, lines, section, stars};
use super::{account, ago, date, get_button, lang, review, size, UiRc, PADDING};
use gtk4::prelude::*;
use gtk4::{gio, glib, Align, Box as GtkBox, Orientation};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::button;
use malus_de_ui::select::Select;
use malus_de_ui::shelf::Shelf;
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::tokens::{alpha, radius, Rgba};
use std::rc::Rc;
use std::sync::Arc;
use store_core::appstream::{Block, UrlKind};
use store_core::catalog::{App, Offer, Package};
use store_core::permissions::{self, Permission, Risk};
use store_core::{flatpak, system};

const ICON: i32 = 96;

pub fn blocks_text(blocks: &[Block]) -> String {
    blocks.iter().map(|b| match b { Block::Text(s) | Block::Item(s) => s.as_str() }).collect::<Vec<_>>().join("\n")
}

/// Párrafos separados y listas juntas.
fn body_text(blocks: &[Block]) -> String {
    let mut out = String::new();
    let mut item = false;
    for b in blocks {
        let (text, is_item) = match b {
            Block::Text(s) => (s, false),
            Block::Item(s) => (s, true),
        };
        if !out.is_empty() {
            out.push_str(if item && is_item { "\n" } else { "\n\n" });
        }
        out.push_str(text);
        item = is_item;
    }
    out
}

/// Rellena la página con la ficha de `id` y devuelve su título.
pub fn fill(ui: &UiRc, page: &GtkBox, id: &str) -> String {
    let data = ui.data.borrow().clone();
    let Some(app) = data.catalog.get(id).cloned() else {
        page.append(&cards::page_title(t("store.not_found"), None));
        let body = lines(&tf("store.not_found_body", &[("id", id)]), "store-note", 3);
        body.set_margin_start(PADDING);
        page.append(&body);
        return t("store.not_found").into();
    };

    let slot = |page: &GtkBox| {
        let b = cards::column();
        page.append(&b);
        b
    };
    page.append(&header(ui, &app));
    let strip = slot(page);
    fill_strip(ui, &strip, &app, &Facts::default());
    addons(ui, page, &app);
    whats_new(ui, page, &app);
    preview(ui, page, &app);
    description(ui, page, &app);
    review::section(ui, page, &app);
    let privacy_slot = slot(page);
    let info_slot = slot(page);
    fill_info(ui, &info_slot, &app, &Facts::default());
    part_of(ui, page, &app);
    more_apps(ui, page, &app);

    // Lo que hay que preguntar fuera llega después.
    let offer = ui.offer(&app).clone();
    let (weak, a) = (Rc::downgrade(ui), app.clone());
    let (strip, info_slot, privacy) = (strip.downgrade(), info_slot.downgrade(), privacy_slot.downgrade());
    glib::spawn_future_local(async move {
        let (id, o) = (a.id().to_string(), offer.clone());
        let facts = gio::spawn_blocking(move || Facts::read(&id, &o)).await.unwrap_or_default();
        let (Some(ui), Some(strip), Some(info), Some(privacy)) = (weak.upgrade(), strip.upgrade(), info_slot.upgrade(), privacy.upgrade()) else { return };
        clear(&strip);
        fill_strip(&ui, &strip, &a, &facts);
        clear(&info);
        fill_info(&ui, &info, &a, &facts);
        fill_privacy(&ui, &privacy, &a, &offer, facts.permissions.as_deref());
    });
    app.info.name.clone()
}

/// Las colecciones de la portada en las que sale.
fn part_of(ui: &UiRc, page: &GtkBox, app: &App) {
    let stories = cards::stories_with(app);
    if stories.is_empty() {
        return;
    }
    let data = ui.data.borrow().clone();
    page.append(&section(ui, t("store.part_of"), None));
    let shelf = Shelf::new(1, 360);
    for story in stories {
        let apps = data.catalog.select(&data.charts.installs, |a| a.is_any(story.any) && !a.is_any(story.none));
        shelf.append(&cards::story_picture(ui, story, &apps[..apps.len().min(4)]));
    }
    page.append(&shelf);
}

/// La franja del final: otras de quien la desarrolla y las que se le parecen.
fn more_apps(ui: &UiRc, page: &GtkBox, app: &App) {
    let data = ui.data.borrow().clone();
    let dev = &app.info.developer;
    let more = if dev.is_empty() { Vec::new() } else { data.catalog.select(&data.charts.installs, |a| a.info.developer == *dev && a.id() != app.id()) };
    let mut alike = similar(ui, app);
    alike.retain(|a| more.iter().all(|b| b.id() != a.id()));
    if more.is_empty() && alike.is_empty() {
        page.set_margin_bottom(36);
        return;
    }
    let (band, body) = cards::band();
    if !more.is_empty() {
        let all = (more.len() > 4).then(|| cards::link_to(ui, t("store.see_all"), format!("list:dev:{dev}")));
        body.append(&cards::heading(&tf("store.more_from", &[("dev", dev)]), all.as_ref()));
        body.append(&cards::tile_shelf(ui, &more));
    }
    if !alike.is_empty() {
        let title = t("store.also_like");
        body.append(&if more.is_empty() { cards::heading(title, None) } else { section(ui, title, None) });
        body.append(&cards::tile_shelf(ui, &alike));
    }
    page.append(&band);
}

fn clear(b: &GtkBox) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}

/// Lo que no viene en el catálogo.
#[derive(Default)]
pub struct Facts {
    pub download: Option<u64>,
    installed: Option<u64>,
    version: Option<String>,
    permissions: Option<Vec<Permission>>,
}

impl Facts {
    pub fn read(id: &str, offer: &Offer) -> Self {
        match &offer.package {
            Package::System { name } => system::info(name).map_or_else(Self::default, |p| Self {
                download: Some(p.download),
                installed: Some(p.installed),
                version: Some(p.version),
                permissions: None,
            }),
            Package::Flatpak { remote, system, reference } => {
                let local = flatpak::available().then(|| {
                    let sizes = flatpak::remote_sizes(remote, *system, reference);
                    let permissions = flatpak::metadata(remote, *system, reference).and_then(|m| permissions::from_metadata(&m));
                    (sizes, permissions)
                });
                if let Some((Some((d, i)), permissions @ Some(_))) = local {
                    return Self { download: Some(d), installed: Some(i), version: None, permissions };
                }
                if remote != "flathub" {
                    return Self::default();
                }
                permissions::flathub_summary(id).map_or_else(Self::default, |(d, i, p)| Self {
                    download: Some(d),
                    installed: Some(i),
                    version: None,
                    permissions: p,
                })
            }
        }
    }
}

fn header(ui: &UiRc, app: &Arc<App>) -> GtkBox {
    let row = GtkBox::builder().spacing(38).margin_start(PADDING + 8).margin_end(PADDING).margin_top(16).margin_bottom(22).build();
    row.append(&ui.images.icon(&app.icon, ICON));
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
    let name = lines(&app.info.name, "store-detail-name", 2);
    name.set_accessible_role(gtk4::AccessibleRole::Heading);
    texts.append(&name);
    if !app.info.developer.is_empty() {
        let dev = GtkBox::builder().spacing(5).build();
        let b = cards::link_to(ui, &app.info.developer, format!("list:dev:{}", app.info.developer));
        b.add_css_class("store-detail-dev");
        dev.append(&b);
        if app.info.verified {
            let check = gtk4::Image::builder().icon_name("store-verified-symbolic").pixel_size(15).css_classes(["store-verified"]).build();
            check.set_tooltip_text(Some(t("store.verified")));
            dev.append(&check);
        }
        texts.append(&dev);
    }

    let actions = GtkBox::builder().spacing(10).margin_top(16).build();
    let get = get_button::new(ui, app, Pill::Accent);
    get.add_css_class("store-detail-get");
    actions.append(&get);
    if ui.is_installed(app) {
        let (pill, b) = button::pill(t("store.remove"), Pill::Soft);
        b.add_css_class("store-side-pill");
        let (weak, a) = (Rc::downgrade(ui), app.clone());
        b.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.uninstall(&a);
            }
        });
        actions.append(&pill);
        actions.append(&line(&tf("store.installed_from", &[("origin", &ui.offer(app).origin)]), "store-note"));
    } else if app.offers.len() > 1 {
        // La misma app, de varios orígenes: se elige de cuál.
        let names: Vec<String> = app.offers.iter().map(offer_name).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let current = ui.offer(app);
        let at = app.offers.iter().position(|o| o == current).unwrap_or(0);
        let select = Select::new(&names, at as u32);
        select.widget().set_tooltip_text(Some(t("store.source")));
        let (weak, id) = (Rc::downgrade(ui), app.id().to_string());
        select.connect_changed(move |i| {
            let Some(ui) = weak.upgrade() else { return };
            ui.chosen.borrow_mut().insert(id.clone(), i as usize);
            ui.rebuild(&format!("app:{id}"));
        });
        actions.append(select.widget());
    } else {
        actions.append(&line(&offer_name(&app.offers[0]), "store-note"));
    }
    texts.append(&actions);
    row.append(&texts);
    row
}

fn offer_name(o: &Offer) -> String {
    match o.package {
        Package::Flatpak { .. } => format!("{} (Flatpak)", o.origin),
        Package::System { .. } => format!("{} ({})", o.origin, system::format()),
    }
}

/// Un dato de la tira: rótulo pequeño, valor grande y aclaración.
fn fact(title: &str, value: &gtk4::Widget, note: &gtk4::Widget) -> GtkBox {
    let b = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).hexpand(true).valign(Align::Center).build();
    let title = line(&title.to_uppercase(), "store-fact-title");
    title.set_xalign(0.5);
    b.append(&title);
    value.set_halign(Align::Center);
    note.set_halign(Align::Center);
    b.append(value);
    b.append(note);
    b
}

fn fill_strip(ui: &UiRc, slot: &GtkBox, app: &Arc<App>, facts: &Facts) {
    slot.append(&cards::separator());
    let row = GtkBox::builder().homogeneous(true).margin_start(PADDING).margin_end(PADDING).margin_top(14).margin_bottom(4).build();
    let data = ui.data.borrow().clone();
    let big = |text: &str| line(text, "store-fact-value").upcast::<gtk4::Widget>();
    let small = |text: &str| line(text, "store-fact-note").upcast::<gtk4::Widget>();

    let rating = ui.rating(app);
    if rating.total() > 0 {
        row.append(&fact(&review::count(&rating), &big(&format!("{:.1}", rating.average())), stars(rating.average(), 12).upcast_ref()));
    }
    if let Some(age) = app.info.age {
        let text = if age < 3 { t("store.everyone").to_string() } else { format!("{age}+") };
        row.append(&fact(t("store.age"), &big(&text), &small(t(if age < 3 { "store.all_ages" } else { "store.years" }))));
    }
    if let Some((n, category)) = data.catalog.rank(app, &data.charts.installs).filter(|n| *n < 1000).zip(app.category()) {
        row.append(&fact(t("store.rank"), &big(&format!("# {n}")), &small(t(&format!("store.cat_{category}")))));
    } else if let Some(category) = app.category() {
        let icon = store_core::catalog::CATEGORIES.iter().find(|c| c.0 == category).map_or("", |c| c.1);
        row.append(&fact(t("store.category"), &glyph(icon), &small(t(&format!("store.cat_{category}")))));
    }
    if !app.info.developer.is_empty() {
        row.append(&fact(t("store.developer"), &glyph("store-developer-symbolic"), &small(&app.info.developer)));
    }
    let others = language_codes(app).len() - 1;
    if others > 0 {
        let main = main_language(app);
        row.append(&fact(t("store.language"), &big(&main.to_uppercase()), &small(&tf("store.and_n_more", &[("n", &others.to_string())]))));
    }
    if let Some(download) = facts.download.filter(|n| *n > 0) {
        let text = size(download);
        let (n, unit) = text.split_once(' ').unwrap_or((&text, ""));
        row.append(&fact(t("store.size"), &big(n), &small(unit)));
    }
    if row.first_child().is_none() {
        clear(slot);
        return;
    }
    slot.append(&row);
}

fn glyph(icon: &str) -> gtk4::Widget {
    gtk4::Image::builder().icon_name(icon).pixel_size(22).css_classes(["store-fact-icon"]).build().upcast()
}

/// Los idiomas de una app, sin variantes regionales, con el inglés (en el que están todas).
fn language_codes(app: &App) -> Vec<String> {
    let mut codes: Vec<String> = app.info.languages.iter().filter_map(|l| l.split(['_', '-', '@']).next()).map(str::to_lowercase).collect();
    codes.push("en".into());
    codes.sort();
    codes.dedup();
    codes
}

/// El del usuario, si está traducida, o inglés.
fn main_language(app: &App) -> &'static str {
    if app.info.languages.iter().any(|l| l.starts_with(lang())) { lang() } else { "en" }
}

fn language_name(code: &str) -> Option<&'static str> {
    t("store.language_names").split(',').find_map(|pair| pair.split_once('=').filter(|(c, _)| *c == code).map(|(_, n)| n))
}

fn preview(ui: &UiRc, page: &GtkBox, app: &Arc<App>) {
    if app.info.screenshots.is_empty() {
        return;
    }
    page.append(&section(ui, t("store.preview"), None));
    let width = cards::column_width(ui);
    let shelf = Shelf::new(1, 360);
    for (i, shot) in app.info.screenshots.iter().enumerate() {
        let Some(content) = cards::shot(ui, app, shot, width, width * 5 / 8) else { continue };
        if !shot.caption.is_empty() {
            content.set_tooltip_text(Some(&shot.caption));
        }
        let b = gtk4::Button::builder().child(&content).has_frame(false).css_classes(["mui-button"]).build();
        let (weak, app) = (Rc::downgrade(ui), app.clone());
        b.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                account::view_shots(&ui, &app, i);
            }
        });
        shelf.append(&b);
    }
    page.append(&shelf);
}

/// Lo que ocupa la columna de la derecha, junto a un texto largo.
const SIDE: i32 = 170;

/// Texto recortado a `shown` líneas a la izquierda, que se abre en el sitio, y `side` a la derecha.
fn beside(ui: &UiRc, text: &str, shown: i32, side: &GtkBox) -> GtkBox {
    let row = GtkBox::builder().spacing(24).build();
    cards::margins(&row);
    let full = text.to_string();
    // Recortado, sin líneas en blanco: cabe más.
    row.append(&cards::clipped(&text.replace("\n\n", "\n"), "store-body", ui.content_width() - 2 * PADDING - 24 - SIDE, shown, move |body, more| {
        body.set_lines(-1);
        body.set_ellipsize(gtk4::pango::EllipsizeMode::None);
        body.set_label(&full);
        more.set_visible(false);
    }));
    side.set_width_request(SIDE);
    side.set_hexpand(false);
    row.append(side);
    row
}

fn side_column() -> GtkBox {
    GtkBox::builder().orientation(Orientation::Vertical).spacing(5).valign(Align::Start).build()
}

fn description(ui: &UiRc, page: &GtkBox, app: &App) {
    let mut text = body_text(&app.info.description);
    if !text.starts_with(app.info.summary.trim_end_matches('.')) {
        text = if text.is_empty() { app.info.summary.clone() } else { format!("{}\n\n{text}", app.info.summary) };
    }
    let side = side_column();
    if !app.info.developer.is_empty() {
        let b = cards::link_to(ui, &app.info.developer, format!("list:dev:{}", app.info.developer));
        b.add_css_class("store-side-dev");
        if let Some(l) = b.child().and_downcast::<gtk4::Label>() {
            l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        }
        b.set_halign(Align::End);
        side.append(&b);
    }
    for (kind, key, icon) in [(UrlKind::Homepage, "store.link_website", "store-site-symbolic"), (UrlKind::Help, "store.support", "store-support-symbolic")] {
        let Some(url) = web(app, kind) else { continue };
        let content = GtkBox::builder().spacing(9).build();
        content.append(&label(t(key), "store-side-link"));
        content.append(&gtk4::Image::builder().icon_name(icon).pixel_size(18).css_classes(["store-side-icon"]).build());
        let b = gtk4::Button::builder().child(&content).has_frame(false).css_classes(["mui-button"]).halign(Align::End).tooltip_text(&url).build();
        let weak = Rc::downgrade(ui);
        b.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.open_link(&url);
            }
        });
        side.append(&b);
    }
    if text.is_empty() && side.first_child().is_none() {
        return;
    }
    let row = beside(ui, &text, 5, &side);
    row.set_margin_top(28);
    if app.info.screenshots.is_empty() {
        // Sin capturas encima, necesita su separador.
        let sep = cards::separator();
        sep.set_margin_top(26);
        page.append(&sep);
        row.set_margin_top(18);
    }
    page.append(&row);
}

fn web(app: &App, kind: UrlKind) -> Option<String> {
    app.url(kind).filter(|u| u.starts_with("https://") || u.starts_with("http://")).map(String::from)
}

fn whats_new(ui: &UiRc, page: &GtkBox, app: &Arc<App>) {
    let Some(release) = app.info.releases.first().filter(|r| !r.version.is_empty()) else { return };
    let weak = Rc::downgrade(ui);
    let a = app.clone();
    let history = cards::link(t("store.version_history"), move || {
        if let Some(ui) = weak.upgrade() {
            version_history(&ui, &a);
        }
    });
    page.append(&cards::section_with(t("store.whats_new"), (app.info.releases.len() > 1).then_some(&history)));
    let side = side_column();
    let add = |text: String| {
        let l = line(&text, "store-note");
        l.set_xalign(1.0);
        side.append(&l);
    };
    if release.timestamp > 0 {
        add(ago(release.timestamp));
    }
    add(tf("store.version", &[("v", &release.version)]));
    let text = body_text(&release.notes);
    page.append(&beside(ui, if text.is_empty() { t("store.no_notes") } else { &text }, 5, &side));
}

/// Las últimas versiones, con lo que trajo cada una.
fn version_history(ui: &UiRc, app: &App) {
    let list = cards::column();
    for (i, r) in app.info.releases.iter().enumerate() {
        if i > 0 {
            list.append(&malus_de_ui::bubble::separator());
        }
        let head = GtkBox::builder().spacing(10).margin_top(6).margin_bottom(3).build();
        let version = line(&r.version, "store-review-title");
        version.set_hexpand(true);
        head.append(&version);
        if r.timestamp > 0 {
            head.append(&label(&date(r.timestamp), "store-note"));
        }
        list.append(&head);
        let text = body_text(&r.notes);
        let notes = label(if text.is_empty() { t("store.no_notes") } else { &text }, if text.is_empty() { "store-note" } else { "store-body" });
        notes.set_wrap(true);
        notes.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        notes.set_margin_bottom(8);
        list.append(&notes);
    }
    account::sheet(ui, t("store.version_history"), &list);
}

/// Los permisos, en una tarjeta por gravedad.
fn fill_privacy(ui: &UiRc, slot: &GtkBox, app: &App, offer: &Offer, permissions: Option<&[Permission]>) {
    const PACKAGE: [Permission; 1] = [Permission { key: "system_package", risk: Risk::Some }];
    let package = matches!(offer.package, Package::System { .. });
    let list = match permissions {
        _ if package => &PACKAGE[..],
        Some(p) => p,
        None => return,
    };
    let sandboxed = list.iter().all(|p| p.key == "sandboxed");
    let (weak, all) = (Rc::downgrade(ui), list.to_vec());
    let details = cards::link(t("store.see_details"), move || {
        if let Some(ui) = weak.upgrade() {
            account::sheet(&ui, t("store.privacy"), &permission_list(&all));
        }
    });
    slot.append(&cards::section_with(t("store.privacy"), (!package && !sandboxed).then_some(&details)));
    let intro = if package { "store.privacy_intro_package" } else if sandboxed { "store.privacy_intro_none" } else { "store.privacy_intro" };
    let intro = lines(&tf(intro, &[("app", &app.info.name)]), "store-note", 3);
    cards::margins(&intro);
    intro.set_margin_bottom(16);
    slot.append(&intro);

    let shelf = Shelf::new(1, 360);
    let (high, some): (Vec<&Permission>, Vec<&Permission>) = list.iter().partition(|p| p.risk == Risk::High);
    if package {
        shelf.append(&risk_card("risk_package", "store-perm-system-package-symbolic", 0xff9500, &[]));
    } else if sandboxed {
        shelf.append(&risk_card("risk_none", "store-safe-symbolic", 0x34c759, &[]));
    } else {
        for (key, icon, color, list) in [("risk_high", "store-unsafe-symbolic", 0xff9500, high), ("risk_some", "store-safe-symbolic", 0, some)] {
            if !list.is_empty() {
                shelf.append(&risk_card(key, icon, color, &list));
            }
        }
    }
    slot.append(&shelf);
    if !package {
        let note = lines(t("store.privacy_note"), "store-note", 2);
        cards::margins(&note);
        note.set_margin_top(16);
        slot.append(&note);
    }
}

fn permission_icon(key: &str) -> String {
    format!("store-perm-{}-symbolic", key.replace('_', "-"))
}

/// `color` 0: el de acento.
fn risk_card(key: &str, icon: &str, color: u32, list: &[&Permission]) -> gtk4::Overlay {
    let b = GtkBox::builder().orientation(Orientation::Vertical).margin_start(20).margin_end(20).margin_top(22).margin_bottom(22).build();
    b.append(&cards::badge(icon, 36, move |area| if color == 0 { malus_de_ui::paint::theme_accent(area) } else { Rgba::hex(color) }));
    let title = lines(t(&format!("store.{key}")), "store-risk-title", 2);
    title.set_margin_top(10);
    b.append(&title);
    let text = lines(t(&format!("store.{key}_text")), "store-note", 3);
    text.set_margin_top(4);
    b.append(&text);
    for l in [&title, &text] {
        l.set_xalign(0.5);
        l.set_justify(gtk4::Justification::Center);
    }
    if !list.is_empty() {
        let grid = gtk4::Grid::builder().column_homogeneous(true).row_spacing(12).column_spacing(12).margin_top(18).build();
        for (i, p) in list.iter().enumerate() {
            let item = GtkBox::builder().spacing(9).build();
            item.append(&gtk4::Image::builder().icon_name(permission_icon(p.key)).pixel_size(17).css_classes(["store-perm-icon"]).build());
            item.append(&line(t(&format!("store.perm_{}_short", p.key)), "store-perm"));
            grid.attach(&item, (i % 2) as i32, (i / 2) as i32, 1, 1);
        }
        b.append(&grid);
    }
    surface::card(&b, radius::CARD + 8.0, alpha::CARD, 0.0)
}

/// Cada permiso con su explicación.
fn permission_list(list: &[Permission]) -> GtkBox {
    let body = cards::column();
    for p in list {
        let class = match p.risk {
            Risk::High => "store-risk-high",
            Risk::Some => "store-risk-some",
            Risk::None => "store-risk-none",
        };
        let row = GtkBox::builder().spacing(14).margin_top(9).margin_bottom(9).build();
        row.append(&gtk4::Image::builder().icon_name(permission_icon(p.key)).pixel_size(22).css_classes([class]).valign(Align::Center).build());
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).build();
        texts.append(&label(t(&format!("store.perm_{}", p.key)), "store-app-name"));
        let text = lines(t(&format!("store.perm_{}_text", p.key)), "store-app-summary", 4);
        texts.append(&text);
        row.append(&texts);
        body.append(&row);
    }
    body
}

fn addons(ui: &UiRc, page: &GtkBox, app: &Arc<App>) {
    let data = ui.data.borrow().clone();
    let list = data.catalog.addons(app);
    // Cada complemento, como una app: así su botón es el mismo.
    let list: Vec<Arc<App>> = list
        .into_iter()
        .filter(|a| {
            let mine = &ui.offer(app).package;
            matches!((&a.offer.package, mine), (Package::Flatpak { .. }, Package::Flatpak { .. }) | (Package::System { .. }, Package::System { .. }))
        })
        .take(30)
        .map(|a| Arc::new(App::from_addon(a)))
        .collect();
    if list.is_empty() {
        return;
    }
    page.append(&section(ui, t("store.addons"), None));
    let shelf = Shelf::new(if list.len() > 2 { 2 } else { 1 }, 360);
    for a in &list {
        let row = GtkBox::builder().spacing(12).height_request(56).build();
        row.append(&gtk4::Image::builder().icon_name("store-addon-symbolic").pixel_size(22).css_classes(["store-category-icon"]).build());
        let texts = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).valign(Align::Center).build();
        texts.append(&line(&a.info.name, "store-app-name"));
        if !a.info.summary.is_empty() {
            texts.append(&line(&a.info.summary, "store-app-summary"));
        }
        row.append(&texts);
        row.append(&get_button::new(ui, a, Pill::Get));
        shelf.append(&row);
    }
    page.append(&shelf);
}

fn fill_info(ui: &UiRc, slot: &GtkBox, app: &Arc<App>, facts: &Facts) {
    slot.append(&section(ui, t("store.information"), None));
    let offer = ui.offer(app);
    // Rótulo, valor y lo que se abre con la flecha.
    let mut list: Vec<(&str, String, String)> = Vec::new();
    let mut add = |key: &'static str, value: String, more: String| {
        if !value.is_empty() {
            list.push((key, value, more));
        }
    };
    let none = String::new;
    add("developer", app.info.developer.clone(), none());
    if let Some((d, i)) = facts.download.zip(facts.installed) {
        add("size", size(d), tf("store.sizes", &[("d", &size(d)), ("i", &size(i))]));
    }
    add("category", app.category().map_or_else(none, |c| t(&format!("store.cat_{c}")).to_string()), none());
    add("origin", offer_name(offer), none());
    let codes = language_codes(app);
    if codes.len() > 1 {
        let main = main_language(app);
        let name = language_name(main).unwrap_or(main);
        let mut names: Vec<&str> = codes.iter().filter_map(|c| language_name(c)).collect();
        names.sort_by_key(|n| store_core::text::fold(n));
        add("languages", tf("store.lang_and_more", &[("lang", name), ("n", &(codes.len() - 1).to_string())]), names.join(", "));
    }
    if let Some(age) = app.info.age {
        add("age", if age < 3 { t("store.everyone").into() } else { format!("{age}+") }, none());
    }
    add("version_label", facts.version.clone().unwrap_or_else(|| offer.version.clone()), none());
    add("license", license(&app.info.license), none());
    let id = match &offer.package {
        Package::System { name } => name.clone(),
        _ => app.id().to_string(),
    };
    add("identifier", id, none());
    if let Some(n) = ui.data.borrow().charts.installs.get(app.id()).filter(|n| **n > 0) {
        add("installs", format!("{} {}", cards::compact(*n), t("store.per_month")), none());
    }
    let grid = gtk4::Grid::builder().column_homogeneous(true).column_spacing(super::GAP).row_spacing(30).margin_top(8).build();
    cards::margins(&grid);
    for (i, (key, value, more)) in list.iter().enumerate() {
        grid.attach(&info_cell(t(&format!("store.{key}")), value, more), (i % 2) as i32, (i / 2) as i32, 1, 1);
    }
    slot.append(&grid);

    let mut links: Vec<(&str, &str, String)> = Vec::new();
    for (kind, key, icon) in [
        (UrlKind::Homepage, "website", "store-site-symbolic"),
        (UrlKind::Help, "help", "store-support-symbolic"),
        (UrlKind::Bugs, "report", "store-report-symbolic"),
        (UrlKind::Source, "code", "store-code-symbolic"),
        (UrlKind::Translate, "translate", "store-language-symbolic"),
        (UrlKind::Donation, "donate", "store-donate-symbolic"),
    ] {
        if let Some(url) = web(app, kind) {
            links.push((key, icon, url));
        }
    }
    if let Some(url) = license_url(&app.info.license) {
        links.push(("license", "store-license-symbolic", url));
    }
    let grid = gtk4::Grid::builder().column_homogeneous(true).column_spacing(super::GAP).margin_top(28).build();
    cards::margins(&grid);
    for (i, (key, icon, url)) in links.into_iter().enumerate() {
        let cell = cards::column();
        cell.append(&gtk4::Separator::builder().css_classes(["mui-separator"]).build());
        let weak = Rc::downgrade(ui);
        let b = cards::icon_link(icon, t(&format!("store.link_{key}")), move || {
            if let Some(ui) = weak.upgrade() {
                ui.open_link(&url);
            }
        });
        b.set_halign(Align::Start);
        b.set_height_request(46);
        cell.append(&b);
        grid.attach(&cell, (i % 2) as i32, (i / 2) as i32, 1, 1);
    }
    slot.append(&grid);
}

/// Un dato de la ficha técnica. Con `more`, una flecha lo despliega.
fn info_cell(title: &str, value: &str, more: &str) -> GtkBox {
    let b = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).valign(Align::Start).build();
    let v = lines(value, "store-info-value", 2);
    if more.is_empty() {
        b.append(&label(title, "store-info-title"));
        v.set_tooltip_text(Some(value));
        b.append(&v);
        return b;
    }
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).build();
    texts.append(&label(title, "store-info-title"));
    texts.append(&v);
    let head = GtkBox::builder().build();
    head.append(&texts);
    let arrow = gtk4::Image::builder().icon_name("pan-down-symbolic").pixel_size(14).valign(Align::Start).css_classes(["store-info-arrow"]).build();
    head.append(&arrow);
    let button = gtk4::Button::builder().child(&head).has_frame(false).css_classes(["mui-button", "store-row"]).build();
    let detail = lines(more, "store-app-summary", 12);
    detail.set_margin_top(4);
    let revealer = gtk4::Revealer::builder().child(&detail).transition_duration(180).build();
    let r = revealer.downgrade();
    button.connect_clicked(move |_| {
        if let Some(r) = r.upgrade() {
            r.set_reveal_child(!r.reveals_child());
            arrow.set_icon_name(Some(if r.reveals_child() { "pan-up-symbolic" } else { "pan-down-symbolic" }));
        }
    });
    b.append(&button);
    b.append(&revealer);
    b
}

/// El texto de una licencia, si es una sola y conocida.
fn license_url(spdx: &str) -> Option<String> {
    let id = spdx.trim();
    let plain = !id.is_empty() && !id.starts_with("LicenseRef") && id.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)) && id.contains('-');
    plain.then(|| format!("https://spdx.org/licenses/{id}.html"))
}

/// La licencia sin la jerga de SPDX.
fn license(spdx: &str) -> String {
    if spdx.starts_with("LicenseRef-proprietary") || spdx.starts_with("LicenseRef-Proprietary") {
        return t("store.proprietary").into();
    }
    spdx.replace("-or-later", "+").replace("-only", "").replace("LicenseRef-", "").replace(" AND ", ", ").replace(" OR ", " / ")
}

/// Otras apps con más categorías en común, las más instaladas primero.
fn similar(ui: &UiRc, app: &App) -> Vec<Arc<App>> {
    const PLAIN: [&str; 6] = ["GTK", "GNOME", "Qt", "KDE", "Java", "Electron"];
    let mine: Vec<&str> = app.info.categories.iter().map(String::as_str).filter(|c| !PLAIN.contains(c)).collect();
    if mine.is_empty() {
        return Vec::new();
    }
    let data = ui.data.borrow().clone();
    let shared = |a: &App| a.info.categories.iter().filter(|c| mine.contains(&c.as_str())).count();
    let need = mine.len().min(2);
    let mut list = data.catalog.select(&data.charts.installs, |a| a.id() != app.id() && shared(a) >= need);
    list.truncate(60);
    list.sort_by_key(|a| std::cmp::Reverse(shared(a)));
    list.truncate(12);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn license_page_only_for_known_licenses() {
        assert_eq!(license_url("GPL-3.0-or-later").as_deref(), Some("https://spdx.org/licenses/GPL-3.0-or-later.html"));
        for other in ["", "LicenseRef-proprietary", "MIT AND GPL-2.0-only", "GPLv2+", "../x"] {
            assert_eq!(license_url(other), None, "{other}");
        }
    }

    #[test]
    fn languages_are_counted_once() {
        let mut app = App::default();
        app.info.languages = ["es", "es_MX", "pt_BR", "ca@valencia"].map(String::from).to_vec();
        assert_eq!(language_codes(&app), ["ca", "en", "es", "pt"]);
        assert!(language_codes(&app).iter().all(|c| language_name(c).is_some()));
    }
}
