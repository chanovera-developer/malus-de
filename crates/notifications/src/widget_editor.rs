//! «Editar Pronóstico…»: la ficha negra que se funde sobre el widget y su panel «Ubicación», como en macOS.
//! Van en una ventana propia por encima de todo, porque el widget puede estar debajo de la galería.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    cairo, gdk, gio, glib, graphene, gsk, pango, Align, Box as GtkBox, Button, CenterBox, DrawingArea, EventControllerKey,
    GestureClick, Label, Orientation, Overlay, PolicyType, ScrolledWindow, SearchEntry, Window,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::i18n::{t, tf};
use malus_de_common::widgets::{City, WidgetApp, WidgetItem};
use malus_de_ui::shape::squircle;
use malus_de_ui::tokens;
use malus_de_widgets::draw::Pen;
use malus_de_widgets::{cities, data};

use crate::stage::{place, superellipse, Rect, Spring, Stage};
use crate::widget_store;

pub const NAMESPACE: &str = "malus-widget-editor";

/// La ficha es un cuadrado; el panel, más alto que ancho.
const CARD: f64 = 344.0;
const PANEL: (f64, f64) = (525.0, 574.0);
/// Dónde salen, desde la esquina del widget.
const CARD_AT: (f64, f64) = (16.0, 16.0);
const PANEL_AT: (f64, f64) = (24.0, 0.0);
/// Lo que se separan del borde de la pantalla, y de arriba, por la barra de menús.
const EDGE: f64 = 12.0;
const TOP: f64 = 36.0;
const RADIUS: f64 = 44.0;
const EXPONENT: f64 = 4.2;
const FADE_OMEGA: f64 = 30.0;
const FIELD: i32 = 36;
const HEAD: f64 = 109.0;

thread_local! {
    static OPEN: RefCell<Option<Rc<Editor>>> = const { RefCell::new(None) };
}

struct Editor {
    window: Window,
    view: Stage,
    item: WidgetItem,
    /// La ciudad de cada puesto; `None` = «Mi ubicación» en el clima, y la de fábrica en los relojes.
    chosen: RefCell<Vec<Option<City>>>,
    values: Vec<Label>,
    /// Puesto al que se le busca ciudad.
    slot: Cell<usize>,
    card: GtkBox,
    panel: Overlay,
    card_rect: Rect,
    panel_rect: Rect,
    card_alpha: Cell<Spring>,
    panel_alpha: Cell<Spring>,
    search: SearchEntry,
    list: GtkBox,
    scroll: ScrolledWindow,
    /// Cada búsqueda deja sin efecto a la anterior.
    turn: Cell<u32>,
    ticking: Cell<bool>,
    last_us: Cell<i64>,
    closing: Cell<bool>,
}

fn is_weather(item: &WidgetItem) -> bool {
    item.kind.app() == WidgetApp::Weather
}

/// Las del widget, una por puesto.
fn chosen_of(item: &WidgetItem) -> Vec<Option<City>> {
    (0..item.kind.cities()).map(|i| item.cities.get(i).cloned()).collect()
}

/// Lo que se guarda: un widget del clima sin ciudad sigue al equipo; los relojes las guardan todas.
fn cities_to_save(weather: bool, chosen: &[Option<City>]) -> Vec<City> {
    if weather {
        return chosen.iter().flatten().cloned().collect();
    }
    chosen.iter().enumerate().map(|(i, c)| c.clone().unwrap_or_else(|| cities::default_city(i))).collect()
}

/// Coloca un cuadro de `size` a `off` de la esquina del widget, sin salirse de la pantalla.
fn beside(widget: Rect, off: (f64, f64), size: (f64, f64), screen: (f64, f64)) -> Rect {
    let h = size.1.min(screen.1 - TOP - EDGE);
    let x = (widget.x + off.0).min(screen.0 - EDGE - size.0).max(EDGE);
    let y = (widget.y + off.1).min(screen.1 - EDGE - h).max(TOP);
    Rect::new(x, y, size.0, h)
}

/// Edita el widget `id`, que está en `spot` de la pantalla `monitor`.
pub fn open(app: &gtk4::Application, id: u32, monitor: &gdk::Monitor, spot: Rect) {
    if let Some(old) = OPEN.with(|o| o.borrow().clone()) {
        old.finish();
    }
    let Some(item) = widget_store::read(|cfg| cfg.get(id).cloned()) else { return };
    if item.kind.cities() == 0 || !gtk4_layer_shell::is_supported() {
        return;
    }
    let editor = Editor::new(app, item, monitor, spot);
    OPEN.with(|o| *o.borrow_mut() = Some(editor.clone()));
    editor.window.present();
    editor.fade(&editor.card_alpha, 1.0);
}

impl Editor {
    fn new(app: &gtk4::Application, item: WidgetItem, monitor: &gdk::Monitor, spot: Rect) -> Rc<Self> {
        let window = Window::builder()
            .application(app)
            .title(tf("widgets.edit_one", &[("name", item.kind.display_name())]))
            .decorated(false)
            .css_classes(["we-window"])
            .build();
        window.init_layer_shell();
        window.set_monitor(monitor);
        window.set_layer(Layer::Overlay);
        window.set_namespace(NAMESPACE);
        window.set_keyboard_mode(KeyboardMode::OnDemand);
        for edge in [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left] {
            window.set_anchor(edge, true);
        }
        window.set_exclusive_zone(-1);
        let view = Stage::new(0, 0);
        window.set_child(Some(&view));

        let geo = monitor.geometry();
        let screen = (f64::from(geo.width()), f64::from(geo.height()));
        let (card_rect, panel_rect) =
            (beside(spot, CARD_AT, (CARD, CARD), screen), beside(spot, PANEL_AT, PANEL, screen));

        let search = SearchEntry::builder()
            .placeholder_text(t("widgets.search_place"))
            .css_classes(["we-search"])
            .hexpand(true)
            .height_request(FIELD)
            .build();
        let list = GtkBox::new(Orientation::Vertical, 0);
        let scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .child(&list)
            .vexpand(true)
            .margin_top(HEAD as i32)
            .build();
        let editor = Rc::new_cyclic(|weak: &Weak<Self>| {
            let (card, values) = build_card(&item, weak);
            let panel = build_panel(&item, weak, &search, &scroll);
            card.set_parent(&view);
            panel.set_parent(&view);
            Self {
                window,
                view,
                chosen: RefCell::new(chosen_of(&item)),
                values,
                slot: Cell::new(0),
                card,
                panel,
                card_rect,
                panel_rect,
                card_alpha: Cell::new(Spring::at(0.0)),
                panel_alpha: Cell::new(Spring::at(0.0)),
                search,
                list,
                scroll,
                turn: Cell::new(0),
                ticking: Cell::new(false),
                last_us: Cell::new(0),
                closing: Cell::new(false),
                item,
            }
        });
        editor.panel.set_child_visible(false);
        editor.show_values();
        editor.connect(monitor);
        editor
    }

    fn connect(self: &Rc<Self>, monitor: &gdk::Monitor) {
        let weak = Rc::downgrade(self);
        self.view.set_layout(move |_, _| {
            let Some(e) = weak.upgrade() else { return };
            place(&e.card, e.card_rect);
            if e.panel.is_child_visible() {
                place(&e.panel, e.panel_rect);
            }
        });
        let weak = Rc::downgrade(self);
        self.view.set_paint(move |snap| {
            if let Some(e) = weak.upgrade() {
                e.paint(snap);
            }
        });

        // Fuera de la ficha, se da por terminado; fuera del panel, se vuelve a ella.
        let click = GestureClick::builder().button(0).build();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, _, x, y| {
            let Some(e) = weak.upgrade() else { return };
            if e.is_choosing() {
                if !e.panel_rect.contains(x, y) {
                    e.close_panel();
                }
            } else if !e.card_rect.contains(x, y) {
                e.finish();
            }
        });
        self.view.add_controller(click);

        let keys = EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(e) = weak.upgrade().filter(|_| key == gdk::Key::Escape) else { return glib::Propagation::Proceed };
            if e.is_choosing() {
                e.close_panel();
            } else {
                e.finish();
            }
            glib::Propagation::Stop
        });
        self.window.add_controller(keys);

        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |s| {
            if let Some(e) = weak.upgrade() {
                e.find(&s.text());
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_activate(move |_| {
            // Intro elige la primera.
            let Some(e) = weak.upgrade() else { return };
            let mut row = e.list.first_child();
            while let Some(w) = row {
                if let Some(button) = w.downcast_ref::<Button>() {
                    button.emit_clicked();
                    return;
                }
                row = w.next_sibling();
            }
        });

        // Se ha desconectado su pantalla: la superficie se cierra cuando el compositor ya la ha quitado.
        let weak = Rc::downgrade(self);
        monitor.connect_invalidate(move |_| {
            if let Some(e) = weak.upgrade().filter(|e| !e.closing.replace(true)) {
                e.apply();
                e.forget();
                e.window.set_opacity(0.0);
                let window = e.window.clone();
                glib::timeout_add_local_once(Duration::from_secs(2), move || window.destroy());
            }
        });
    }

    fn is_choosing(&self) -> bool {
        self.panel_alpha.get().target > 0.5
    }

    fn show_values(&self) {
        let weather = is_weather(&self.item);
        for (i, (label, city)) in self.values.iter().zip(self.chosen.borrow().iter()).enumerate() {
            let text = match city {
                Some(c) => c.name.clone(),
                None if weather => t("widgets.my_place").to_string(),
                None => cities::default_city(i).name,
            };
            label.set_label(&text);
        }
    }

    // ── Panel «Ubicación» ───────────────────────────────────────────────────────────────────────

    fn choose(self: &Rc<Self>, slot: usize) {
        self.slot.set(slot);
        self.search.set_text("");
        self.find("");
        self.panel.set_child_visible(true);
        self.panel.set_can_target(true);
        self.view.queue_allocate();
        self.fade(&self.panel_alpha, 1.0);
        self.search.grab_focus();
    }

    fn close_panel(self: &Rc<Self>) {
        self.turn.set(self.turn.get().wrapping_add(1));
        self.panel.set_can_target(false);
        gtk4::prelude::GtkWindowExt::set_focus(&self.window, gtk4::Widget::NONE);
        self.fade(&self.panel_alpha, 0.0);
    }

    fn pick(self: &Rc<Self>, city: Option<City>) {
        if let Some(place) = self.chosen.borrow_mut().get_mut(self.slot.get()) {
            *place = city;
        }
        self.show_values();
        self.close_panel();
    }

    fn clear(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        self.scroll.vadjustment().set_value(0.0);
    }

    fn section(self: &Rc<Self>, title: &str, places: Vec<Option<City>>) {
        if places.is_empty() {
            return;
        }
        self.list.append(&Label::builder().label(title).css_classes(["we-section"]).xalign(0.0).build());
        let now = self.chosen.borrow().get(self.slot.get()).cloned().flatten();
        for city in places {
            let name = city.as_ref().map_or(t("widgets.my_place"), |c| c.name.as_str());
            let is_now = city.as_ref().map(|c| &c.name) == now.as_ref().map(|c| &c.name);
            let row = place_row(name, is_now);
            let weak = Rc::downgrade(self);
            row.connect_clicked(move |_| {
                if let Some(e) = weak.upgrade() {
                    e.pick(city.clone());
                }
            });
            self.list.append(&row);
        }
    }

    fn note(&self, text: &str) {
        let note = Label::builder().label(text).css_classes(["we-note"]).wrap(true).xalign(0.0).build();
        self.list.append(&note);
    }

    /// Sin nada escrito, las tuyas. Al escribir, primero las de la lista propia, y cuando se deja de
    /// escribir, también las de fuera.
    fn find(self: &Rc<Self>, query: &str) {
        let turn = self.turn.get().wrapping_add(1);
        self.turn.set(turn);
        self.clear();
        let weather = is_weather(&self.item);
        let query = query.trim().to_string();
        if query.is_empty() {
            let known = widget_store::read(|cfg| cfg.known_places());
            let others: Vec<_> = if weather {
                Vec::new()
            } else {
                cities::search("").into_iter().filter(|c| !known.iter().any(|k| k.name == c.name)).map(Some).collect()
            };
            let mine = weather.then_some(None).into_iter().chain(known.into_iter().map(Some)).collect();
            self.section(t("widgets.your_places"), mine);
            self.section(t("widgets.other_places"), others);
            self.note(t(if weather { "widgets.city_privacy" } else { "widgets.city_privacy_clock" }));
            return;
        }
        let found = cities::search(&query);
        self.section(t("widgets.other_places"), found.iter().cloned().map(Some).collect());
        if query.chars().count() < 3 {
            if found.is_empty() {
                self.note(t("widgets.city_none"));
            }
            return;
        }
        if found.is_empty() {
            self.note(t("widgets.city_searching"));
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let current = |w: &Weak<Self>| w.upgrade().filter(|e| e.turn.get() == turn);
            glib::timeout_future(Duration::from_millis(450)).await;
            if current(&weak).is_none() {
                return;
            }
            let online = gio::spawn_blocking(move || cities::search_online(&query)).await.ok().flatten();
            let Some(e) = current(&weak) else { return };
            let all = merge(found, online.unwrap_or_default());
            e.clear();
            if all.is_empty() {
                e.note(t("widgets.city_none"));
            }
            e.section(t("widgets.other_places"), all.into_iter().map(Some).collect());
        });
    }

    // ── Fin ─────────────────────────────────────────────────────────────────────────────────────

    /// Guarda lo elegido, si ha cambiado.
    fn apply(&self) {
        let chosen = self.chosen.borrow();
        let before = chosen_of(&self.item);
        if *chosen == before {
            return;
        }
        let new = cities_to_save(is_weather(&self.item), &chosen);
        for city in &new {
            // Si se pide otra vez, que no espere al siguiente turno.
            data::expire(&data::Job::Weather(data::city_key(city)));
        }
        widget_store::edit(|cfg| {
            chosen.iter().flatten().filter(|c| !before.iter().flatten().any(|b| b == *c)).for_each(|c| cfg.remember_place(c));
            if let Some(item) = cfg.get_mut(self.item.id) {
                item.cities = new;
            }
        });
    }

    fn finish(self: &Rc<Self>) {
        if self.closing.replace(true) {
            return;
        }
        self.apply();
        self.forget();
        self.window.set_keyboard_mode(KeyboardMode::None);
        self.view.set_can_target(false);
        if let Some(surface) = self.window.surface() {
            // Mientras se desvanece, los clics ya son de lo de debajo.
            surface.set_input_region(&cairo::Region::create());
        }
        self.fade(&self.panel_alpha, 0.0);
        self.fade(&self.card_alpha, 0.0);
    }

    fn forget(self: &Rc<Self>) {
        OPEN.with(|o| {
            let mut open = o.borrow_mut();
            if open.as_ref().is_some_and(|e| Rc::ptr_eq(e, self)) {
                *open = None;
            }
        });
    }

    // ── Fundidos y pintado ──────────────────────────────────────────────────────────────────────

    fn fade(self: &Rc<Self>, alpha: &Cell<Spring>, to: f64) {
        let mut spring = alpha.get();
        spring.target = to;
        alpha.set(spring);
        if self.ticking.replace(true) {
            return;
        }
        self.last_us.set(0);
        // Fuerte: al cerrarse, ya no la guarda nadie más hasta que acaba el fundido.
        let e = self.clone();
        self.view.add_tick_callback(move |view, clock| {
            let now = clock.frame_time();
            let last = e.last_us.replace(now);
            let dt = if last == 0 { 0.008 } else { ((now - last) as f64 / 1e6).clamp(0.0, 0.05) };
            let mut moving = false;
            for alpha in [&e.card_alpha, &e.panel_alpha] {
                let mut spring = alpha.get();
                moving |= spring.step(Some(dt), FADE_OMEGA, 0.004);
                alpha.set(spring);
            }
            view.queue_draw();
            if moving {
                return glib::ControlFlow::Continue;
            }
            e.ticking.set(false);
            if e.panel_alpha.get().target < 0.5 {
                e.panel.set_child_visible(false);
            }
            if e.closing.get() {
                let window = e.window.clone();
                glib::idle_add_local_once(move || window.destroy());
            }
            glib::ControlFlow::Break
        });
    }

    fn paint(&self, snap: &gtk4::Snapshot) {
        let (card, panel) = (self.card_alpha.get().pos, self.panel_alpha.get().pos);
        if card > 0.004 {
            snap.push_opacity(card);
            slab(snap, self.card_rect, 0.0);
            self.view.draw(snap, &self.card, 1.0);
            snap.pop();
        }
        if panel > 0.004 && self.panel.is_child_visible() {
            snap.push_opacity(panel);
            slab(snap, self.panel_rect, 0.103);
            // Al desplazarla, la lista no asoma por las esquinas.
            let r = self.panel_rect.rounded().graphene();
            snap.push_rounded_clip(&gsk::RoundedRect::from_rect(r, 28.0));
            self.view.draw(snap, &self.panel, 1.0);
            snap.pop();
            snap.pop();
        }
    }
}

/// Las de fuera que no están ya entre las propias.
fn merge(own: Vec<City>, online: Vec<City>) -> Vec<City> {
    let near = |a: &City, b: &City| (a.lat - b.lat).abs() < 0.2 && (a.lon - b.lon).abs() < 0.2;
    let new: Vec<City> = online.into_iter().filter(|c| !own.iter().any(|o| near(o, c))).collect();
    own.into_iter().chain(new).collect()
}

/// El fondo opaco, con su sombra y un filo apenas visible.
fn slab(snap: &gtk4::Snapshot, r: Rect, gray: f64) {
    let r = r.rounded();
    let shape = gsk::RoundedRect::from_rect(r.graphene(), 30.0);
    snap.append_outset_shadow(&shape, &gdk::RGBA::new(0.0, 0.0, 0.0, 0.34), 0.0, 8.0, 0.0, 26.0);
    let cr = snap.append_cairo(&graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32));
    superellipse(&cr, r, RADIUS, EXPONENT);
    cr.set_source_rgb(gray, gray, gray);
    let _ = cr.fill();
    superellipse(&cr, Rect::new(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0), RADIUS - 0.5, EXPONENT);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

/// Texto con el color de acento elegido en Ajustes.
fn accent_text(label: &Label) {
    let c = tokens::accent();
    let part = |v: f64| (v.clamp(0.0, 1.0) * 65535.0) as u16;
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrColor::new_foreground(part(c.r), part(c.g), part(c.b)));
    label.set_attributes(Some(&attrs));
}

/// La ficha: qué widget es, para qué sirve y una fila por ciudad. Devuelve también las etiquetas con la
/// ciudad de cada fila.
fn build_card(item: &WidgetItem, editor: &Weak<Editor>) -> (GtkBox, Vec<Label>) {
    let app = item.kind.app();
    let icon = DrawingArea::builder().content_width(29).content_height(29).valign(Align::Start).margin_top(5).build();
    icon.set_draw_func(move |area, cr, _, _| {
        Pen::new(cr, area, true, tokens::accent(), f64::from(area.scale_factor())).icon(app.icon_name(), 0.0, 0.0, 29.0);
    });
    let names = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).margin_top(4).build();
    names.append(&Label::builder().label(item.kind.display_name()).css_classes(["we-title"]).xalign(0.0).build());
    names.append(&Label::builder().label(app.display_name()).css_classes(["we-app"]).xalign(0.0).build());
    let done = Button::builder()
        .label(t("widgets.editor_done"))
        .css_classes(["we-done"])
        .valign(Align::Start)
        .focus_on_click(false)
        .build();
    let weak = editor.clone();
    done.connect_clicked(move |_| {
        if let Some(e) = weak.upgrade() {
            e.finish();
        }
    });
    let head = GtkBox::builder().spacing(13).margin_top(15).margin_start(28).margin_end(26).build();
    head.append(&icon);
    head.append(&names);
    head.append(&done);
    let about = Label::builder()
        .label(item.kind.description())
        .css_classes(["we-about"])
        .wrap(true)
        .lines(2)
        .ellipsize(pango::EllipsizeMode::End)
        .xalign(0.0)
        .yalign(0.0)
        .height_request(32)
        .margin_top(14)
        .margin_start(26)
        .margin_end(26)
        .build();

    let rows = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["we-rows"]).margin_top(12).build();
    rows.set_margin_start(16);
    rows.set_margin_end(16);
    rows.set_overflow(gtk4::Overflow::Hidden);
    let count = item.kind.cities();
    let mut values = Vec::with_capacity(count);
    for slot in 0..count {
        let title = if is_weather(item) {
            t("widgets.place").to_string()
        } else if count == 1 {
            t("widgets.city").to_string()
        } else {
            tf("widgets.choose_city_slot", &[("n", &(slot + 1).to_string())])
        };
        let value = Label::builder()
            .css_classes(["we-value"])
            .ellipsize(pango::EllipsizeMode::End)
            .hexpand(true)
            .halign(Align::End)
            .build();
        accent_text(&value);
        let line = GtkBox::builder().spacing(12).build();
        line.append(&Label::builder().label(&title).css_classes(["we-name"]).build());
        line.append(&value);
        let row = Button::builder().child(&line).css_classes(["we-row"]).has_frame(false).focus_on_click(false).build();
        let weak = editor.clone();
        row.connect_clicked(move |_| {
            if let Some(e) = weak.upgrade() {
                e.choose(slot);
            }
        });
        rows.append(&row);
        values.push(value);
    }
    let card = GtkBox::new(Orientation::Vertical, 0);
    [head.upcast_ref::<gtk4::Widget>(), about.upcast_ref(), rows.upcast_ref()].iter().for_each(|w| card.append(*w));
    (card, values)
}

fn build_panel(item: &WidgetItem, editor: &Weak<Editor>, search: &SearchEntry, scroll: &ScrolledWindow) -> Overlay {
    let cross = DrawingArea::builder().content_width(36).content_height(36).can_target(false).build();
    cross.set_draw_func(|_, cr, w, h| {
        let (x, y, arm) = (f64::from(w) / 2.0, f64::from(h) / 2.0, 6.0);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
        cr.set_line_width(1.75);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        for side in [-1.0, 1.0] {
            cr.move_to(x - arm * side, y - arm);
            cr.line_to(x + arm * side, y + arm);
        }
        let _ = cr.stroke();
    });
    let close = Button::builder()
        .child(&cross)
        .css_classes(["we-close"])
        .focus_on_click(false)
        .build();
    close.update_property(&[gtk4::accessible::Property::Label(t("widgets.place_close"))]);
    let weak = editor.clone();
    close.connect_clicked(move |_| {
        if let Some(e) = weak.upgrade() {
            e.close_panel();
        }
    });
    let title = Label::builder()
        .label(t(if is_weather(item) { "widgets.place" } else { "widgets.city" }))
        .css_classes(["we-title"])
        .build();
    let bar = CenterBox::builder().margin_top(10).margin_start(10).margin_end(10).build();
    bar.set_start_widget(Some(&close));
    bar.set_center_widget(Some(&title));

    let face = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    let weak = face.downgrade();
    search.connect_state_flags_changed(move |_, _| {
        if let Some(face) = weak.upgrade() {
            face.queue_draw();
        }
    });
    let entry = search.downgrade();
    face.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        squircle(cr, 0.0, 0.0, w, h, h / 2.0);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.12);
        let _ = cr.fill();
        let focused = entry.upgrade().is_some_and(|e| e.state_flags().contains(gtk4::StateFlags::FOCUS_WITHIN));
        let (line, c) = if focused { (2.0, tokens::accent().with_alpha(0.75)) } else { (0.75, tokens::Rgba::new(1.0, 1.0, 1.0, 0.16)) };
        squircle(cr, line / 2.0, line / 2.0, w - line, h - line, (h - line) / 2.0);
        cr.set_source_rgba(c.r, c.g, c.b, c.a);
        cr.set_line_width(line);
        let _ = cr.stroke();
    });
    let field = Overlay::builder().height_request(FIELD).margin_top(20).margin_start(8).margin_end(8).build();
    field.set_child(Some(&face));
    field.add_overlay(search);
    field.set_measure_overlay(search, true);

    let head = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Start).build();
    head.append(&bar);
    head.append(&field);
    let panel = Overlay::builder().child(scroll).build();
    panel.add_overlay(&head);
    panel
}

fn place_row(name: &str, checked: bool) -> Button {
    let line = GtkBox::builder().css_classes(["we-place-line"]).build();
    line.append(
        &Label::builder().label(name).ellipsize(pango::EllipsizeMode::End).xalign(0.0).hexpand(true).build(),
    );
    if checked {
        let mark = DrawingArea::builder().content_width(14).content_height(14).valign(Align::Center).margin_end(20).build();
        mark.set_draw_func(|_, cr, _, _| {
            let c = tokens::accent();
            cr.set_source_rgb(c.r, c.g, c.b);
            cr.set_line_width(1.8);
            cr.set_line_cap(cairo::LineCap::Round);
            cr.set_line_join(cairo::LineJoin::Round);
            cr.move_to(1.8, 7.6);
            cr.line_to(5.2, 11.6);
            cr.line_to(12.0, 1.8);
            let _ = cr.stroke();
        });
        line.append(&mark);
    }
    let row = Button::builder().child(&line).css_classes(["we-place"]).has_frame(false).focus_on_click(false).build();
    if checked {
        row.update_state(&[gtk4::accessible::State::Checked(gtk4::AccessibleTristate::True)]);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn city(name: &str, lat: f64) -> City {
        City { name: name.into(), zone: "Europe/Madrid".into(), lat, lon: 0.0 }
    }

    #[test]
    fn they_stay_inside_the_screen() {
        let screen = (1536.0, 864.0);
        let at = |x: f64, y: f64, off, size| beside(Rect::new(x, y, 164.0, 164.0), off, size, screen);
        assert_eq!(at(100.0, 100.0, CARD_AT, (CARD, CARD)), Rect::new(116.0, 116.0, CARD, CARD));
        assert_eq!(at(100.0, 100.0, PANEL_AT, PANEL), Rect::new(124.0, 100.0, PANEL.0, PANEL.1));
        for (x, y) in [(0.0, 0.0), (1500.0, 800.0), (1300.0, 30.0)] {
            for (off, size) in [(CARD_AT, (CARD, CARD)), (PANEL_AT, PANEL)] {
                let r = at(x, y, off, size);
                assert!(r.x >= EDGE && r.y >= TOP && r.x + r.w <= screen.0 && r.y + r.h <= screen.1, "{r:?}");
            }
        }
        // En una pantalla baja, el panel se acorta.
        assert!(beside(Rect::new(0.0, 0.0, 1.0, 1.0), PANEL_AT, PANEL, (1024.0, 500.0)).h < PANEL.1);
    }

    #[test]
    fn my_place_is_saved_as_no_city_and_clocks_keep_all_theirs() {
        assert!(cities_to_save(true, &[None]).is_empty());
        assert_eq!(cities_to_save(true, &[Some(city("Lugo", 43.0))]).len(), 1);
        let saved = cities_to_save(false, &[None, Some(city("Lugo", 43.0)), None, None]);
        assert_eq!((saved.len(), saved[1].name.as_str(), &saved[2]), (4, "Lugo", &cities::default_city(2)));
    }

    #[test]
    fn the_same_city_is_not_listed_twice() {
        let all = merge(vec![city("León", 21.1)], vec![city("León, Guanajuato", 21.12), city("León, Castilla y León", 42.6)]);
        assert_eq!(all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["León", "León, Castilla y León"]);
    }
}
