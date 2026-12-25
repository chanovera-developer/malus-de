//! El buscador: propuestas mientras se escribe, y la página de resultados con sus filtros.

use super::cards::{self, result};
use super::pages::{empty, long_list};
use super::UiRc;
use gtk4::prelude::*;
use gtk4::{gdk, glib, Box as GtkBox, Button, Orientation, Popover, StateFlags};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::bubble::{self, Bubble};
use malus_de_ui::{button, segmented};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use store_core::catalog::{App, Package, Suggestion, CATEGORIES};
use store_core::text::fold;

const MAX_SUGGESTIONS: usize = 9;

/// El menú de propuestas, bajo el campo.
struct Menu {
    popover: Popover,
    body: GtkBox,
    rows: RefCell<Vec<(Button, String)>>,
    /// Fila elegida con las flechas.
    at: Cell<Option<usize>>,
}

/// Página de los resultados de `query`.
pub fn route(query: &str) -> String {
    format!("search:{query}")
}

pub fn wire(ui: &UiRc) {
    let Some(entry) = ui.win.search_entry().cloned() else { return };
    entry.set_search_delay(90);
    let Bubble { popover, body } = Bubble::menu();
    // El campo conserva el foco mientras el menú está abierto.
    popover.set_autohide(false);
    popover.set_can_focus(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_halign(gtk4::Align::Start);
    popover.set_parent(&entry);
    let menu = Rc::new(Menu { popover, body, rows: RefCell::default(), at: Cell::new(None) });
    {
        let popover = menu.popover.downgrade();
        ui.win.window().connect_destroy(move |_| {
            if let Some(p) = popover.upgrade() {
                p.unparent();
            }
        });
    }

    let (weak, m) = (Rc::downgrade(ui), menu.clone());
    entry.connect_search_changed(move |entry| {
        let Some(ui) = weak.upgrade().filter(|ui| ui.ready.get() && !ui.syncing.get()) else { return };
        let (text, current) = (entry.text().trim().to_string(), ui.win.current().unwrap_or_default());
        let searching = current.strip_prefix("search:");
        if text.is_empty() {
            m.close();
            if searching.is_some() {
                let back = ui.before_search.borrow().clone();
                ui.go(&back);
            }
        } else if searching == Some(text.as_str()) || !entry.state_flags().contains(StateFlags::FOCUS_WITHIN) {
            m.close();
        } else {
            m.fill(&ui, &text);
            m.popover.popup();
        }
    });
    let (weak, m) = (Rc::downgrade(ui), menu.clone());
    entry.connect_activate(move |entry| {
        let Some(ui) = weak.upgrade() else { return };
        let picked = m.at.get().and_then(|i| m.rows.borrow().get(i).map(|r| r.1.clone()));
        let text = entry.text().trim().to_string();
        m.close();
        match picked {
            Some(route) => ui.go(&route),
            None if !text.is_empty() => ui.go(&route(&text)),
            None => {}
        }
    });
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let m = menu.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if !m.popover.is_visible() {
            return glib::Propagation::Proceed;
        }
        match key {
            gdk::Key::Down => m.step(1),
            gdk::Key::Up => m.step(-1),
            gdk::Key::Escape => m.close(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);
    {
        // Un clic en otra parte de la ventana, o irse a otra, también lo cierra.
        let window = ui.win.window();
        let click = gtk4::GestureClick::builder().button(0).propagation_phase(gtk4::PropagationPhase::Capture).build();
        let (m, field) = (menu.clone(), entry.downgrade());
        click.connect_pressed(move |click, _, x, y| {
            let Some(window) = click.widget() else { return };
            // Los clics del propio menú llegan de otra superficie.
            let here = click.current_event().and_then(|e| e.surface()) == window.native().and_then(|n| n.surface());
            let in_field = field.upgrade().and_then(|f| f.compute_bounds(&window)).is_some_and(|b| b.contains_point(&gtk4::graphene::Point::new(x as f32, y as f32)));
            if here && !in_field {
                m.close();
            }
        });
        window.add_controller(click);
        let m = menu.clone();
        window.connect_is_active_notify(move |w| {
            if !w.is_active() {
                m.close();
            }
        });
    }
    let focus = gtk4::EventControllerFocus::new();
    focus.connect_leave(move |_| {
        // Después del clic que quizá haya quitado el foco.
        let m = menu.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || m.close());
    });
    entry.add_controller(focus);
}

impl Menu {
    fn close(&self) {
        self.at.set(None);
        self.popover.popdown();
    }

    fn step(&self, by: isize) {
        let rows = self.rows.borrow();
        if let Some((b, _)) = self.at.get().and_then(|i| rows.get(i)) {
            b.unset_state_flags(StateFlags::PRELIGHT);
        }
        let n = rows.len() as isize;
        let next = match self.at.get() {
            None if by > 0 => 0,
            None => n - 1,
            Some(i) => (i as isize + by).rem_euclid(n.max(1)),
        };
        if let Some((b, _)) = rows.get(next as usize) {
            b.set_state_flags(StateFlags::PRELIGHT, false);
            self.at.set(Some(next as usize));
        }
    }

    fn fill(self: &Rc<Self>, ui: &UiRc, text: &str) {
        while let Some(row) = self.body.first_child() {
            self.body.remove(&row);
        }
        self.at.set(None);
        let data = ui.data.borrow().clone();
        const LENS: &str = "system-search-symbolic";
        let mut list: Vec<(&str, String, String)> = vec![(LENS, text.to_string(), route(text))];
        for s in data.catalog.suggest(text, &data.charts.installs, MAX_SUGGESTIONS - 1) {
            list.push(match s {
                Suggestion::App(name) => (LENS, name.clone(), route(&name)),
                Suggestion::Developer(dev) => ("store-developer-symbolic", tf("store.in_developers", &[("dev", &dev)]), format!("list:dev:{dev}")),
            });
        }
        let folded = fold(text);
        let category = CATEGORIES.iter().find(|(id, ..)| folded.len() > 2 && fold(t(&format!("store.cat_{id}"))).split(' ').any(|w| w.starts_with(&folded)));
        if let Some((id, icon, _)) = category {
            let name = t(&format!("store.cat_{id}"));
            list.push((icon, tf("store.in_categories", &[("cat", name)]), format!("category:{id}")));
        }
        let mut rows = Vec::new();
        for (icon, text, route) in list {
            let content = GtkBox::builder().spacing(9).build();
            content.append(&gtk4::Image::builder().icon_name(icon).pixel_size(14).css_classes(["store-suggestion-icon"]).build());
            let label = cards::line(&text, "store-suggestion");
            label.set_max_width_chars(42);
            content.append(&label);
            let b = Button::builder().child(&content).has_frame(false).focusable(false).build();
            button::style_menu_row(&b, 10, 3);
            let (weak, me, to) = (Rc::downgrade(ui), Rc::downgrade(self), route.clone());
            b.connect_clicked(move |_| {
                if let (Some(ui), Some(me)) = (weak.upgrade(), me.upgrade()) {
                    me.close();
                    ui.go(&to);
                }
            });
            self.body.append(&b);
            rows.push((b, route));
        }
        self.body.set_width_request(230);
        *self.rows.borrow_mut() = rows;
    }
}

/// Lo que se ha pedido ver de una búsqueda.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filters {
    query: String,
    kind: usize,
    sort: usize,
    verified: bool,
}

const SORTS: [&str; 4] = ["sort_relevance", "sort_installs", "sort_rating", "sort_updated"];

fn is_flatpak(app: &App) -> bool {
    app.offers.iter().any(|o| matches!(o.package, Package::Flatpak { .. }))
}

fn is_system(app: &App) -> bool {
    app.offers.iter().any(|o| matches!(o.package, Package::System { .. }))
}

/// Rellena la página y devuelve su título.
pub fn fill(ui: &UiRc, page: &GtkBox, query: &str) -> String {
    let title = tf("store.results", &[("q", query)]);
    page.append(&cards::page_title(&title, None));
    let data = ui.data.borrow().clone();
    let mut found = data.catalog.search(query, &data.charts.installs);
    if found.is_empty() {
        page.append(&empty(t("store.no_results"), &tf("store.no_results_body", &[("q", query)])));
        return title;
    }
    if ui.filters.borrow().query != query {
        *ui.filters.borrow_mut() = Filters { query: query.into(), ..Default::default() };
    }
    let filters = ui.filters.borrow().clone();

    let bar = GtkBox::builder().margin_bottom(10).build();
    cards::margins(&bar);
    if found.iter().any(|a| is_flatpak(a)) && found.iter().any(|a| is_system(a)) {
        let weak = Rc::downgrade(ui);
        let kinds = segmented::new(&[t("store.all_kinds"), "Flatpak", store_core::system::format()], filters.kind, move |i| change(&weak, move |f| f.kind = i));
        kinds.set_width_request(240);
        kinds.set_valign(gtk4::Align::Center);
        bar.append(&kinds);
    }
    bar.append(&GtkBox::builder().hexpand(true).build());
    bar.append(&filter_button(ui, &filters));
    page.append(&bar);
    page.append(&cards::separator());

    found.retain(|a| match filters.kind {
        1 => is_flatpak(a),
        2 => is_system(a),
        _ => true,
    } && (!filters.verified || a.info.verified));
    sort(ui, &mut found, filters.sort);
    if found.is_empty() {
        page.append(&empty(t("store.no_filtered"), t("store.no_filtered_body")));
    } else {
        long_list(ui, page, found, 24, |ui, _, app| result(ui, app).upcast());
    }
    title
}

fn sort(ui: &UiRc, apps: &mut [Arc<App>], by: usize) {
    let data = ui.data.borrow().clone();
    match by {
        1 => apps.sort_by_key(|a| std::cmp::Reverse(data.charts.installs.get(a.id()).copied().unwrap_or(0))),
        // Con pocas calificaciones la media dice poco: tira hacia el 3.
        2 => apps.sort_by_cached_key(|a| {
            let r = ui.rating(a);
            let n = f64::from(r.total());
            std::cmp::Reverse(((r.average() * n + 30.0) / (n + 10.0) * 1000.0) as i64)
        }),
        3 => apps.sort_by_key(|a| std::cmp::Reverse(a.updated)),
        _ => {}
    }
}

/// Cambia los filtros y rehace la página.
fn change(ui: &std::rc::Weak<super::Ui>, f: impl FnOnce(&mut Filters) + 'static) {
    let Some(ui) = ui.upgrade() else { return };
    f(&mut ui.filters.borrow_mut());
    let page = route(&ui.filters.borrow().query);
    // Después de cerrar el menú o de soltar el botón, que están en la página que se rehace.
    glib::idle_add_local_once(move || ui.rebuild(&page));
}

fn filter_button(ui: &UiRc, filters: &Filters) -> Button {
    let content = GtkBox::builder().spacing(6).build();
    content.append(&cards::label(t("store.filters"), "store-filters"));
    content.append(&gtk4::Image::builder().icon_name("pan-down-symbolic").pixel_size(13).build());
    let b = Button::builder().child(&content).has_frame(false).css_classes(["mui-button", "store-link"]).build();
    let (weak, filters) = (Rc::downgrade(ui), filters.clone());
    b.connect_clicked(move |b| {
        let menu = Bubble::menu();
        menu.body.append(&bubble::heading(t("store.sort_by")));
        let add = |text: &str, checked: bool, f: Box<dyn Fn(&mut Filters)>| {
            let row = button::check_row(text, checked);
            let (weak, pop, f) = (weak.clone(), menu.popover.downgrade(), Rc::new(f));
            row.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                let f = f.clone();
                change(&weak, move |filters| f(filters));
            });
            menu.body.append(&row);
        };
        for (i, key) in SORTS.iter().enumerate() {
            add(t(&format!("store.{key}")), filters.sort == i, Box::new(move |f| f.sort = i));
        }
        menu.body.append(&bubble::separator());
        add(t("store.only_verified"), filters.verified, Box::new(|f| f.verified = !f.verified));
        show_menu(&menu.popover, b);
    });
    b
}

/// Abre un menú de usar y tirar bajo `anchor`, y lo suelta al cerrarse.
pub fn show_menu(popover: &Popover, anchor: &Button) {
    popover.set_parent(anchor);
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

/// Fila de menú con icono.
pub fn icon_row(icon: &str, text: &str) -> Button {
    let content = GtkBox::builder().orientation(Orientation::Horizontal).spacing(9).build();
    content.append(&gtk4::Image::builder().icon_name(icon).pixel_size(15).build());
    content.append(&cards::label(text, "store-suggestion"));
    let b = Button::builder().child(&content).has_frame(false).build();
    button::style_menu_row(&b, 10, 4);
    b
}
