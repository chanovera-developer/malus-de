//! Pestaña «Reloj mundial»: mapa mundial con terminador solar día/noche en vivo, pines de
//! ciudades, tarjetas con esferas analógicas (día blanco / noche oscuro + segundero naranja)
//! con amanecer/atardecer y modal «Selecciona una ciudad».

use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::Rc;

use clock_core::astro::{city_now, subsolar, terminator_lat};
use clock_core::model::{ClockData, WorldCity};
use clock_core::world_map::land_polygons;
use gtk4::cairo;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerMotion, FlowBox, Label, ListBox,
    ListBoxRow, Orientation, Overlay, PolicyType, ScrolledWindow, SearchEntry, SelectionMode,
    Window,
};
use malus_de_common::config::{DisplaysConfig, MenuBarConfig};
use malus_de_common::i18n::t;
use malus_de_common::is_spanish_locale;
use malus_de_ui::frosted_header::{FrostedHeaderKind, FrostedHeaderOverlay};
use malus_de_ui::tokens::concentric_radius;

use super::ModalParent;

const ORANGE: (f64, f64, f64) = (1.0, 0.584, 0.0);
const SECOND_TICK_SETTLE_SECS: f64 = 0.26;
const SECOND_TICK_ZETA: f64 = 0.40;
const SECOND_TICK_PEAK_SECS: f64 = 0.072;

/// Avance escalonado con rebote mecánico amortiguado en cada salto de segundo.
fn stepped_second_progress(subsec: f64) -> f64 {
    let t = subsec.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= SECOND_TICK_SETTLE_SECS {
        return 1.0;
    }
    let sqrt_term = (1.0 - SECOND_TICK_ZETA * SECOND_TICK_ZETA).sqrt();
    let omega_d = std::f64::consts::PI / SECOND_TICK_PEAK_SECS;
    let omega_n = omega_d / sqrt_term;
    let decay = (-SECOND_TICK_ZETA * omega_n * t).exp();
    let raw = 1.0
        - decay
            * ((omega_d * t).cos() + (SECOND_TICK_ZETA / sqrt_term) * (omega_d * t).sin());
    let tail_start = SECOND_TICK_SETTLE_SECS - 0.03;
    if t > tail_start {
        let u = (t - tail_start) / 0.03;
        let smooth = u * u * (3.0 - 2.0 * u);
        raw + (1.0 - raw) * smooth
    } else {
        raw
    }
}

pub struct WorldClockView {
    pub root: GtkBox,
    map: DrawingArea,
    cards_box: FlowBox,
    data: Rc<RefCell<ClockData>>,
    on_save: Rc<dyn Fn()>,
    card_clocks: Rc<RefCell<Vec<CardSlot>>>,
    last_second: Cell<Option<i32>>,
    settled: Cell<bool>,
}

struct CardSlot {
    city: WorldCity,
    bg: DrawingArea,
    dial: DrawingArea,
    title: Label,
    offset: Label,
    sun: Label,
}

impl WorldClockView {
    pub fn new(data: Rc<RefCell<ClockData>>, on_save: Rc<dyn Fn()>) -> Rc<Self> {
        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .vexpand(true)
            .hexpand(true)
            .build();

        let map = DrawingArea::builder()
            .hexpand(true)
            .vexpand(false)
            .content_height(368)
            .build();

        let cards_box = FlowBox::builder()
            .selection_mode(SelectionMode::None)
            .column_spacing(12)
            .row_spacing(12)
            .homogeneous(true)
            .max_children_per_line(8)
            .min_children_per_line(1)
            .valign(Align::Start)
            .halign(Align::Start)
            .build();

        let cards_wrap = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["clk-world-cards"])
            .build();
        cards_wrap.append(&cards_box);

        let scroller = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .min_content_height(198)
            .vexpand(true)
            .child(&cards_wrap)
            .build();

        root.append(&map);
        root.append(&scroller);

        let card_clocks = Rc::new(RefCell::new(Vec::new()));
        let view = Rc::new(Self {
            root,
            map,
            cards_box,
            data,
            on_save,
            card_clocks,
            last_second: Cell::new(None),
            settled: Cell::new(false),
        });

        {
            let data = view.data.clone();
            let last_target_h = std::cell::Cell::new(368i32);
            view.map.set_draw_func(move |area, cr, w, h| {
                // Ajustar la altura del mapa al ancho actual (360:170) hasta 385 px para que
                // llene de orilla a orilla en tamaños normales y solo muestre márgenes/degradado
                // cuando la ventana sea más ancha que el mapa.
                let desired_h = ((w as f64 * 170.0 / 360.0).round() as i32).clamp(220, 385);
                if (desired_h - last_target_h.get()).abs() >= 2 && (desired_h - h).abs() >= 2 {
                    last_target_h.set(desired_h);
                    let area_w = area.downgrade();
                    glib::idle_add_local_once(move || {
                        if let Some(a) = area_w.upgrade() {
                            a.set_content_height(desired_h);
                        }
                    });
                }
                let dark = malus_de_ui::glass::widget_is_dark(area);
                let cities = data.borrow().cities.clone();
                draw_world_map(cr, w as f64, h as f64, dark, &cities);
            });
        }

        view.rebuild_cards();
        view
    }

    pub fn queue_redraw_cards(&self) {
        for slot in self.card_clocks.borrow().iter() {
            slot.bg.queue_draw();
        }
    }

    pub fn tick(&self) {
        let Ok(local_now) = glib::DateTime::now_local() else {
            return;
        };
        let sec = local_now.second();
        let subsec = (local_now.microsecond().max(0) as f64 / 1_000_000.0).clamp(0.0, 0.999_999);
        let second_changed = self.last_second.get() != Some(sec);
        let bouncing = subsec <= SECOND_TICK_SETTLE_SECS;

        if second_changed {
            self.last_second.set(Some(sec));
            let clock_24h = MenuBarConfig::load().clock_24h;
            let spanish = is_spanish_locale();
            for slot in self.card_clocks.borrow().iter() {
                let info = city_now(&slot.city, &local_now);
                slot.title.set_label(&format!(
                    "{}, {}",
                    slot.city.display_name(),
                    info.time_text(clock_24h)
                ));
                slot.offset.set_label(&info.offset_text(spanish));
                if let Some((rise, set)) = info.sun_text(clock_24h) {
                    slot.sun.set_label(&format!("☀↑ {rise}   ☀↓ {set}"));
                } else {
                    slot.sun.set_label("");
                }
            }
            self.map.queue_draw();
        }

        if second_changed || bouncing || !self.settled.get() {
            for slot in self.card_clocks.borrow().iter() {
                slot.dial.queue_draw();
            }
            self.settled.set(!bouncing);
        }
    }

    pub fn rebuild_cards(self: &Rc<Self>) {
        while let Some(child) = self.cards_box.first_child() {
            self.cards_box.remove(&child);
        }
        self.card_clocks.borrow_mut().clear();

        let cities = self.data.borrow().cities.clone();
        let Ok(local_now) = glib::DateTime::now_local() else {
            return;
        };
        let clock_24h = MenuBarConfig::load().clock_24h;
        let spanish = is_spanish_locale();

        for (idx, city) in cities.into_iter().enumerate() {
            let info = city_now(&city, &local_now);

            let card = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(3)
                .halign(Align::Fill)
                .css_classes(["clk-card"])
                .build();

            let dial = DrawingArea::builder()
                .content_width(102)
                .content_height(102)
                .halign(Align::Center)
                .margin_bottom(6)
                .build();
            {
                let city_c = city.clone();
                dial.set_draw_func(move |_, cr, w, h| {
                    if let Ok(now) = glib::DateTime::now_local() {
                        let st = city_now(&city_c, &now);
                        draw_analog_face(
                            cr,
                            w as f64,
                            h as f64,
                            st.hour,
                            st.minute,
                            st.second,
                            st.subsecond,
                            st.is_night,
                        );
                    }
                });
            }

            let title = Label::builder()
                .label(format!("{}, {}", city.display_name(), info.time_text(clock_24h)))
                .halign(Align::Center)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .max_width_chars(20)
                .css_classes(["clk-world-city"])
                .build();
            let offset = Label::builder()
                .label(info.offset_text(spanish))
                .halign(Align::Center)
                .css_classes(["clk-world-offset"])
                .build();
            let sun_str = info
                .sun_text(clock_24h)
                .map(|(r, s)| format!("☀↑ {r}   ☀↓ {s}"))
                .unwrap_or_default();
            let sun = Label::builder()
                .label(sun_str)
                .halign(Align::Center)
                .css_classes(["clk-world-sun"])
                .build();

            card.append(&dial);
            card.append(&title);
            card.append(&offset);
            card.append(&sun);

            let del = Button::builder()
                .label("×")
                .has_frame(false)
                .halign(Align::Start)
                .valign(Align::Start)
                .tooltip_text(t("clock.delete_city"))
                .css_classes(["clk-card-del"])
                .visible(false)
                .build();
            {
                let view = Rc::downgrade(self);
                del.connect_clicked(move |_| {
                    if let Some(v) = view.upgrade() {
                        let mut d = v.data.borrow_mut();
                        if idx < d.cities.len() {
                            d.cities.remove(idx);
                        }
                        drop(d);
                        (v.on_save)();
                        v.rebuild_cards();
                    }
                });
            }

            let bg = DrawingArea::builder()
                .can_target(false)
                .hexpand(true)
                .vexpand(true)
                .build();
            bg.set_draw_func(|area, cr, w, h| {
                let (wf, hf) = (w as f64, h as f64);
                if wf < 2.0 || hf < 2.0 {
                    return;
                }
                let dark = malus_de_ui::glass::widget_is_dark(area);
                let win_r = DisplaysConfig::current_window_corner_radius();
                let r = concentric_radius(win_r, 16.0, hf);
                malus_de_ui::shape::squircle(cr, 0.0, 0.0, wf, hf, r);
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.06);
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.055);
                }
                let _ = cr.fill();
                malus_de_ui::shape::squircle(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, (r - 0.5).max(0.0));
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.075);
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.07);
                }
                cr.set_line_width(1.0);
                let _ = cr.stroke();
            });

            let overlay = Overlay::new();
            overlay.set_child(Some(&bg));
            overlay.add_overlay(&card);
            overlay.set_measure_overlay(&card, true);
            overlay.add_overlay(&del);

            let motion = EventControllerMotion::new();
            let del_e = del.clone();
            motion.connect_enter(move |_, _, _| del_e.set_visible(true));
            let del_l = del.clone();
            motion.connect_leave(move |_| del_l.set_visible(false));
            overlay.add_controller(motion);

            self.cards_box.insert(&overlay, -1);
            self.card_clocks.borrow_mut().push(CardSlot {
                city,
                bg,
                dial,
                title,
                offset,
                sun,
            });
        }
        self.map.queue_draw();
    }

    /// Abre el modal nativo «Selecciona una ciudad» con la animación y recorte squircle del
    /// compositor (`modal::Scrim`), buscador Liquid Glass con blur (`GlassPill`) y cabecera
    /// flotante con desenfoque progresivo + degradado lineal (`FrostedHeaderOverlay`).
    pub fn open_city_picker(self: &Rc<Self>, parent: &ModalParent) {
        const SEARCH_HEIGHT: i32 = 32;

        let dialog = Window::builder()
            .modal(true)
            .decorated(false)
            .resizable(false)
            .default_width(390)
            .default_height(440)
            .title(t("clock.select_city"))
            .transient_for(&parent.window)
            .css_classes(["clk-dialog", "clk-city-modal"])
            .build();

        // Cabecera flotante: botón × + título + buscador Liquid Glass squircle con blur
        let top_header = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .hexpand(true)
            .css_classes(["clk-city-modal-header"])
            .build();

        let head = Overlay::new();
        let close = Button::builder()
            .icon_name("window-close-symbolic")
            .has_frame(false)
            .halign(Align::Start)
            .valign(Align::Center)
            .css_classes(["clk-circle-close"])
            .build();
        let title = Label::builder()
            .label(t("clock.select_city"))
            .halign(Align::Center)
            .valign(Align::Center)
            .css_classes(["clk-modal-title"])
            .build();
        head.set_child(Some(&title));
        head.add_overlay(&close);

        let search = SearchEntry::builder()
            .placeholder_text(t("common.search"))
            .hexpand(true)
            .css_classes(["mui-glass-input", "clk-city-search"])
            .build();
        let search_pill = malus_de_ui::glass::GlassPill::new_box();
        search_pill.add_css_class("clk-city-search-pill");
        search_pill.set_hexpand(true);
        search_pill.set_height_request(SEARCH_HEIGHT);
        search_pill.append(&search);

        // Anillo squircle de foco sobre la cápsula de cristal al escribir en el buscador.
        let search_shell = Overlay::builder()
            .hexpand(true)
            .height_request(SEARCH_HEIGHT)
            .valign(Align::Center)
            .build();
        let focus_ring = DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .can_target(false)
            .build();
        let search_focus = gtk4::EventControllerFocus::new();
        {
            let ring = focus_ring.clone();
            search_focus.connect_enter(move |_| ring.queue_draw());
            let ring2 = focus_ring.clone();
            search_focus.connect_leave(move |_| ring2.queue_draw());
        }
        search.add_controller(search_focus.clone());
        focus_ring.set_draw_func(move |area, cr, w, h| {
            if !search_focus.contains_focus() {
                return;
            }
            let (wf, hf) = (w as f64, h as f64);
            if wf <= 2.0 || hf <= 2.0 {
                return;
            }
            let dark = malus_de_ui::glass::widget_is_dark(area);
            let r = malus_de_ui::glass::toolbar_pill_radius(hf);
            malus_de_ui::glass::paint_glass_input_outline(cr, wf, hf, r, dark, true);
        });
        search_shell.set_child(Some(&search_pill));
        search_shell.add_overlay(&focus_ring);

        top_header.append(&head);
        top_header.append(&search_shell);

        // Lista desplazable que pasa por debajo de la cabecera con desenfoque + degradado lineal
        let list = ListBox::builder()
            .selection_mode(SelectionMode::None)
            .margin_top(96)
            .margin_start(14)
            .margin_end(14)
            .margin_bottom(12)
            .css_classes(["clk-city-list"])
            .build();
        let scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .overlay_scrolling(true)
            .propagate_natural_height(false)
            .hexpand(true)
            .vexpand(true)
            .child(&list)
            .build();

        let frosted = FrostedHeaderOverlay::new(
            &scroll,
            &top_header,
            24.0,
            6.0,
            FrostedHeaderKind::Sidebar,
        );
        {
            let list_m = list.clone();
            frosted.connect_header_height_changed(move |hh| {
                if hh > 0 && list_m.margin_top() != hh {
                    list_m.set_margin_top(hh);
                }
            });
        }

        dialog.set_child(Some(&frosted));

        let dlg_w = dialog.downgrade();
        let dismiss: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(d) = dlg_w.upgrade() {
                d.close();
            }
        });
        {
            let dismiss = dismiss.clone();
            close.connect_clicked(move |_| dismiss());
        }
        malus_de_ui::modal::keys(&dialog, None);

        let populate: Rc<dyn Fn(&str)> = {
            let list = list.clone();
            let view = Rc::downgrade(self);
            let dismiss = dismiss.clone();
            Rc::new(move |query: &str| {
                while let Some(c) = list.first_child() {
                    list.remove(&c);
                }
                let q = query.trim();
                let mut found = malus_de_widgets::cities::search(q);
                if !q.is_empty() && found.len() < 12 {
                    let extra = malus_de_widgets::cities::search_world(q);
                    for c in extra {
                        if !found.iter().any(|e| e.name == c.name && e.zone == c.zone) {
                            found.push(c);
                        }
                    }
                }
                for city in found {
                    let row = ListBoxRow::new();
                    let lbl = Label::builder()
                        .label(&city.name)
                        .xalign(0.0)
                        .ellipsize(gtk4::pango::EllipsizeMode::End)
                        .build();
                    row.set_child(Some(&lbl));
                    let gesture = gtk4::GestureClick::new();
                    let view = view.clone();
                    let dismiss = dismiss.clone();
                    let chosen = WorldCity {
                        name: city.name,
                        zone: city.zone,
                        lat: city.lat,
                        lon: city.lon,
                    };
                    gesture.connect_released(move |_, _, _, _| {
                        if let Some(v) = view.upgrade() {
                            let mut d = v.data.borrow_mut();
                            if !d.cities.iter().any(|c| c.name == chosen.name && c.zone == chosen.zone) {
                                d.cities.push(chosen.clone());
                            }
                            drop(d);
                            (v.on_save)();
                            v.rebuild_cards();
                        }
                        dismiss();
                    });
                    row.add_controller(gesture);
                    list.append(&row);
                }
            })
        };

        populate("");
        {
            let populate = populate.clone();
            search.connect_search_changed(move |entry| {
                populate(&entry.text());
            });
        }
        parent.scrim.present(&dialog);
        search.grab_focus();
    }
}

/// Dibuja el mapa equirrectangular con franjas de huso horario, terminador solar día/noche
/// y pines naranjas con nombre y hora de cada ciudad.
fn draw_world_map(cr: &cairo::Context, w: f64, h: f64, dark: bool, cities: &[WorldCity]) {
    if w < 10.0 || h < 10.0 {
        return;
    }

    // Proyección equirrectangular estrictamente proporcional (360° × 170°) centrada,
    // sin deformarse al cambiar el tamaño de la ventana.
    let ppd = (w / 360.0).min(h / 170.0);
    let mw = ppd * 360.0;
    let mh = ppd * 170.0;
    let ox = (w - mw) * 0.5;
    let oy = (h - mh) * 0.5;
    let to_xy = |lon: f64, lat: f64| -> (f64, f64) {
        let x = ox + ((lon + 180.0) / 360.0) * mw;
        let y = oy + ((85.0 - lat.clamp(-85.0, 85.0)) / 170.0) * mh;
        (x, y)
    };

    let win_bg = if dark { (0.110, 0.110, 0.118) } else { (0.96, 0.96, 0.97) };

    // 0. Fondo de ventana en los laterales cuando el mapa no llega a las orillas
    cr.set_source_rgb(win_bg.0, win_bg.1, win_bg.2);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    // 1. Océano (base de día) dentro del rectángulo del mapa
    if dark {
        cr.set_source_rgb(0.055, 0.055, 0.062);
    } else {
        cr.set_source_rgb(0.89, 0.90, 0.92);
    }
    cr.rectangle(ox, oy, mw, mh);
    let _ = cr.fill();

    // 2. Continentes e islas (Natural Earth 50m, Dominio Público)
    let draw_land = |cr: &cairo::Context| {
        for poly in land_polygons() {
            if let Some(&(lon0, lat0)) = poly.first() {
                let (x0, y0) = to_xy(lon0, lat0);
                cr.move_to(x0, y0);
                for &(lon, lat) in &poly[1..] {
                    let (x, y) = to_xy(lon, lat);
                    cr.line_to(x, y);
                }
                cr.close_path();
            }
        }
    };

    draw_land(cr);
    if dark {
        cr.set_source_rgb(0.24, 0.24, 0.255);
    } else {
        cr.set_source_rgb(0.75, 0.77, 0.80);
    }
    let _ = cr.fill();

    // 3. Región nocturna real calculada por el terminador solar
    let now = glib::DateTime::now_local().ok();
    let unix = now.as_ref().map(|d| d.to_unix()).unwrap_or(0);
    let (decl, sub_lon) = subsolar(unix);

    let trace_terminator = |cr: &cairo::Context| {
        const STEPS: usize = 180;
        for i in 0..=STEPS {
            let lon = -180.0 + 360.0 * (i as f64 / STEPS as f64);
            let lat = terminator_lat(lon, decl, sub_lon);
            let (x, y) = to_xy(lon, lat);
            if i == 0 {
                cr.move_to(x, y);
            } else {
                cr.line_to(x, y);
            }
        }
    };

    if cr.save().is_ok() {
        trace_terminator(cr);
        // Si la declinación es positiva (verano boreal), el polo sur es noche; si es negativa, el norte es noche.
        let night_pole_y = if decl >= 0.0 { oy + mh } else { oy };
        cr.line_to(ox + mw, night_pole_y);
        cr.line_to(ox, night_pole_y);
        cr.close_path();
        if dark {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.48);
        } else {
            cr.set_source_rgba(0.07, 0.09, 0.14, 0.24);
        }
        let _ = cr.fill();
        let _ = cr.restore();
    }

    // 4. Línea fina del terminador
    trace_terminator(cr);
    if dark {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.28);
    } else {
        cr.set_source_rgba(0.2, 0.24, 0.32, 0.30);
    }
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    // 5. Franjas verticales de meridianos (12 líneas sutiles)
    if dark {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.045);
    } else {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.055);
    }
    cr.set_line_width(1.0);
    for i in 1..12 {
        let x = (ox + mw * i as f64 / 12.0).round() + 0.5;
        cr.move_to(x, oy);
        cr.line_to(x, oy + mh);
    }
    let _ = cr.stroke();

    // 5b. Degradado lineal suave a izquierda y derecha cuando el mapa no llega a los bordes de la ventana
    if ox > 1.0 {
        let fade = (mw * 0.10).clamp(28.0, 76.0).min(mw * 0.25);

        let left = cairo::LinearGradient::new(ox, 0.0, ox + fade, 0.0);
        left.add_color_stop_rgba(0.0, win_bg.0, win_bg.1, win_bg.2, 1.0);
        left.add_color_stop_rgba(0.45, win_bg.0, win_bg.1, win_bg.2, 0.55);
        left.add_color_stop_rgba(1.0, win_bg.0, win_bg.1, win_bg.2, 0.0);
        let _ = cr.set_source(&left);
        cr.rectangle(ox, oy, fade, mh);
        let _ = cr.fill();

        let rx = ox + mw - fade;
        let right = cairo::LinearGradient::new(rx, 0.0, ox + mw, 0.0);
        right.add_color_stop_rgba(0.0, win_bg.0, win_bg.1, win_bg.2, 0.0);
        right.add_color_stop_rgba(0.55, win_bg.0, win_bg.1, win_bg.2, 0.55);
        right.add_color_stop_rgba(1.0, win_bg.0, win_bg.1, win_bg.2, 1.0);
        let _ = cr.set_source(&right);
        cr.rectangle(rx, oy, fade, mh);
        let _ = cr.fill();
    }

    // 6. Pines naranjas y etiquetas de cada ciudad
    let Some(local_now) = now else { return };
    let clock_24h = MenuBarConfig::load().clock_24h;
    let mut placed_labels: Vec<(f64, f64, f64, f64)> = Vec::new();

    for city in cities {
        let (px, py) = to_xy(city.lon, city.lat);
        let info = city_now(city, &local_now);
        let name = city.display_name();
        let time = info.time_text(clock_24h);

        // Halo y punto naranja
        cr.set_source_rgba(ORANGE.0, ORANGE.1, ORANGE.2, 0.26);
        cr.arc(px, py, 6.0, 0.0, TAU);
        let _ = cr.fill();
        cr.set_source_rgb(ORANGE.0, ORANGE.1, ORANGE.2);
        cr.arc(px, py, 3.2, 0.0, TAU);
        let _ = cr.fill();

        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(11.0);
        let ext_name = cr.text_extents(name).ok();
        let nw = ext_name.map(|e| e.width()).unwrap_or(60.0);

        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
        cr.set_font_size(10.0);
        let ext_time = cr.text_extents(&time).ok();
        let tw = ext_time.map(|e| e.width()).unwrap_or(42.0);
        let bw = nw.max(tw) + 4.0;
        let bh = 24.0;

        // Colocar a la derecha o izquierda evitando choques con etiquetas ya colocadas.
        let candidates = [
            (px + 8.0, py - 4.0, false),
            (px - bw - 8.0, py - 4.0, true),
            (px + 8.0, py + 12.0, false),
            (px - bw - 8.0, py - 24.0, true),
        ];
        let (mut lx, mut ly, right_align) = candidates
            .into_iter()
            .find(|&(cx, cy, _)| {
                cx >= 4.0
                    && cx + bw <= w - 4.0
                    && cy >= 12.0
                    && cy + bh <= h - 4.0
                    && !placed_labels.iter().any(|&(ox, oy, ow, oh)| {
                        cx < ox + ow && cx + bw > ox && cy - 10.0 < oy + oh && cy + bh > oy - 10.0
                    })
            })
            .unwrap_or((
                (px + 8.0).clamp(4.0, (w - bw - 4.0).max(4.0)),
                py.clamp(14.0, (h - bh).max(14.0)),
                false,
            ));
        lx = lx.clamp(4.0, (w - bw - 4.0).max(4.0));
        ly = ly.clamp(14.0, (h - bh).max(14.0));
        placed_labels.push((lx, ly, bw, bh));

        let name_x = if right_align { lx + bw - nw } else { lx };
        let time_x = if right_align { lx + bw - tw } else { lx };

        let text_rgb = if dark { (0.96, 0.96, 0.98) } else { (0.10, 0.11, 0.13) };
        let sub_rgb = if dark { (0.72, 0.72, 0.76) } else { (0.34, 0.36, 0.40) };

        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(11.0);
        cr.set_source_rgb(text_rgb.0, text_rgb.1, text_rgb.2);
        cr.move_to(name_x, ly);
        let _ = cr.show_text(name);

        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
        cr.set_font_size(10.0);
        cr.set_source_rgb(sub_rgb.0, sub_rgb.1, sub_rgb.2);
        cr.move_to(time_x, ly + 12.0);
        let _ = cr.show_text(&time);
    }
}

/// Esfera analógica clásica de macOS Reloj: blanca de día, oscura de noche, con segundero naranja.
#[allow(clippy::too_many_arguments)]
fn draw_analog_face(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    hour: u8,
    minute: u8,
    second: u8,
    subsecond: f64,
    is_night: bool,
) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let r = (w.min(h) * 0.5 - 2.0).max(10.0);

    // Disco de la esfera
    if is_night {
        cr.set_source_rgb(0.11, 0.11, 0.12);
    } else {
        cr.set_source_rgb(0.985, 0.985, 0.99);
    }
    cr.arc(cx, cy, r, 0.0, TAU);
    let _ = cr.fill();

    // Borde fino
    if is_night {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
    } else {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.10);
    }
    cr.set_line_width(1.0);
    cr.arc(cx, cy, r - 0.5, 0.0, TAU);
    let _ = cr.stroke();

    let ink = if is_night { (0.95, 0.95, 0.97) } else { (0.10, 0.10, 0.11) };

    // Marcas de minutos y números 1..12
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(r * 0.22);
    for i in 0..60 {
        let ang = f64::from(i) * TAU / 60.0;
        let (s, c) = ang.sin_cos();
        let is_hour = i % 5 == 0;
        let r0 = r * if is_hour { 0.89 } else { 0.92 };
        let r1 = r * 0.96;
        cr.set_source_rgba(ink.0, ink.1, ink.2, if is_hour { 0.65 } else { 0.28 });
        cr.set_line_width(if is_hour { 1.3 } else { 0.8 });
        cr.move_to(cx + s * r0, cy - c * r0);
        cr.line_to(cx + s * r1, cy - c * r1);
        let _ = cr.stroke();

        if is_hour {
            let n = if i == 0 { 12 } else { i / 5 };
            let txt = n.to_string();
            if let Ok(ext) = cr.text_extents(&txt) {
                let nr = r * 0.74;
                let tx = cx + s * nr - ext.width() * 0.5 - ext.x_bearing();
                let ty = cy - c * nr + ext.height() * 0.5;
                cr.set_source_rgb(ink.0, ink.1, ink.2);
                cr.move_to(tx, ty);
                let _ = cr.show_text(&txt);
            }
        }
    }

    let sec_linear = f64::from(second) + subsecond;
    let sec_stepped = (f64::from(second) - 1.0 + stepped_second_progress(subsecond)).rem_euclid(60.0);
    let min_f = f64::from(minute) + sec_linear / 60.0;
    let hour_f = f64::from(hour % 12) + min_f / 60.0;

    // Aguja de horas
    let h_ang = hour_f * TAU / 12.0;
    draw_hand(cr, cx, cy, h_ang, r * 0.52, -r * 0.08, r * 0.068, ink);
    // Aguja de minutos
    let m_ang = min_f * TAU / 60.0;
    draw_hand(cr, cx, cy, m_ang, r * 0.76, -r * 0.10, r * 0.050, ink);
    // Segundero naranja escalonado con rebote mecánico
    let s_ang = sec_stepped * TAU / 60.0;
    draw_hand(cr, cx, cy, s_ang, r * 0.84, -r * 0.18, r * 0.024, ORANGE);

    // Eje central
    cr.set_source_rgb(ORANGE.0, ORANGE.1, ORANGE.2);
    cr.arc(cx, cy, r * 0.055, 0.0, TAU);
    let _ = cr.fill();
    cr.set_source_rgb(if is_night { 0.11 } else { 0.99 }, if is_night { 0.11 } else { 0.99 }, if is_night { 0.12 } else { 0.99 });
    cr.arc(cx, cy, r * 0.022, 0.0, TAU);
    let _ = cr.fill();
}

#[allow(clippy::too_many_arguments)]
fn draw_hand(
    cr: &cairo::Context,
    cx: f64,
    cy: f64,
    angle: f64,
    len: f64,
    tail: f64,
    width: f64,
    rgb: (f64, f64, f64),
) {
    let (s, c) = angle.sin_cos();
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_width(width);
    cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
    cr.move_to(cx + s * tail, cy - c * tail);
    cr.line_to(cx + s * len, cy - c * len);
    let _ = cr.stroke();
}
