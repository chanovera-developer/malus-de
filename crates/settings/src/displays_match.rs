//! Igualar dos pantallas a ojo: una ventana de mentira atraviesa las dos y se estiran sus bordes
//! hasta que siguen rectos de una a otra. Con dos marcas salen a la vez la escala y la altura, sin
//! fiarse del tamaño que diga cada monitor.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::cairo::Context;
use gtk4::prelude::*;
use gtk4::{gdk, glib, Align, ApplicationWindow, Box as GtkBox, DrawingArea, EventControllerKey, EventControllerMotion, GestureDrag, Label, Orientation, Overlay, Window};
use gtk4_layer_shell::{Edge as Anchor, KeyboardMode, Layer, LayerShell};
use malus_de_common::config::DisplaysConfig;
use malus_de_common::display_layout::{EyeMatch, Side};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::{button, paint, shape};

use crate::displays_pane::{friendly_display_name, save_displays_and_reload};

/// Lo que ocupa la ventana en cada pantalla desde el borde común, en píxeles lógicos.
const REACH: f64 = 460.0;
/// A qué distancia de un borde se agarra.
const GRIP: f64 = 26.0;
/// Lo menos que pueden separarse las marcas, en píxeles del panel.
const MIN_SPAN: f64 = 120.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Reference,
    Adjusted,
}

/// De qué se tira: de un borde o de la ventana entera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    Start,
    End,
    Both,
}

struct Pair {
    reference: usize,
    adjusted: usize,
    /// En qué lado de la de referencia está la otra.
    side: Side,
    reference_scale: f64,
    /// Lo que mide cada una a lo largo del borde común, en píxeles del panel.
    lengths: (f64, f64),
    marks: Cell<EyeMatch>,
    held: Cell<Hold>,
    areas: RefCell<Vec<DrawingArea>>,
    windows: RefCell<Vec<Window>>,
    readout: Label,
    accept: gtk4::Button,
}

impl Pair {
    fn length(&self, screen: Screen) -> f64 {
        if screen == Screen::Reference { self.lengths.0 } else { self.lengths.1 }
    }

    fn marks(&self, screen: Screen) -> (f64, f64) {
        let marks = self.marks.get();
        if screen == Screen::Reference { marks.reference } else { marks.adjusted }
    }

    fn set(&self, screen: Screen, to: (f64, f64)) {
        let mut marks = self.marks.get();
        if screen == Screen::Reference { marks.reference = to } else { marks.adjusted = to };
        self.marks.set(marks);
        self.show_result();
        for area in self.areas.borrow().iter() {
            area.queue_draw();
        }
    }

    fn show_result(&self) {
        let solved = self.marks.get().solve(self.reference_scale);
        self.accept.set_sensitive(solved.is_some());
        self.readout.set_label(&match solved {
            Some((scale, offset)) => tf(
                if self.side.is_beside() { "settings_displays.match_result" } else { "settings_displays.match_result_stacked" },
                &[("scale", &format!("{:.1}", scale * 100.0)), ("offset", &offset.to_string())],
            ),
            None => t("settings_displays.match_impossible").to_string(),
        });
    }

    fn close(&self) {
        for window in self.windows.take() {
            window.close();
        }
        self.areas.take();
    }
}

/// Qué pantalla se queda como está y cuál se iguala: la principal nunca cambia.
fn choose(cfg: &DisplaysConfig, selected: usize) -> Option<(usize, usize, Side)> {
    let (neighbour, _) = cfg.neighbour_of(selected)?;
    let (reference, adjusted) = if cfg.outputs[selected].primary { (selected, neighbour) } else { (neighbour, selected) };
    Some((reference, adjusted, cfg.outputs[reference].rect().side_of(&cfg.outputs[adjusted].rect())))
}

/// Marcas con las que empieza: donde está ahora la ventana según la configuración.
fn first_marks(cfg: &DisplaysConfig, reference: usize, adjusted: usize, beside: bool) -> EyeMatch {
    let along = |i: usize| {
        let output = &cfg.outputs[i];
        let rect = output.rect();
        let (from, length) = if beside { (rect.y, rect.h) } else { (rect.x, rect.w) };
        (f64::from(from), f64::from(length), output.scale)
    };
    let (a, b) = (along(reference), along(adjusted));
    let (low, high) = (a.0.max(b.0), (a.0 + a.1).min(b.0 + b.1));
    if high - low < 240.0 {
        // Casi no se tocan: cada marca, a la misma altura relativa de su pantalla.
        let part = |of: (f64, f64, f64), p: f64| (of.1 * of.2 * p).round();
        return EyeMatch { reference: (part(a, 0.25), part(a, 0.75)), adjusted: (part(b, 0.25), part(b, 0.75)) };
    }
    let spot = |of: (f64, f64, f64), p: f64| ((low + (high - low) * p - of.0) * of.2).round();
    EyeMatch { reference: (spot(a, 0.18), spot(a, 0.82)), adjusted: (spot(b, 0.18), spot(b, 0.82)) }
}

/// Mueve lo agarrado `by` píxeles sin salirse de la pantalla ni juntar demasiado los bordes.
fn moved((start, end): (f64, f64), hold: Hold, by: f64, length: f64) -> (f64, f64) {
    match hold {
        Hold::Start => ((start + by).clamp(0.0, (end - MIN_SPAN).max(0.0)), end),
        Hold::End => (start, (end + by).clamp((start + MIN_SPAN).min(length), length)),
        Hold::Both => {
            let by = by.clamp(-start, (length - end).max(-start));
            (start + by, end + by)
        }
    }
}

/// Monitor de GDK de un conector.
fn monitor_of(connector: &str) -> Option<gdk::Monitor> {
    let wanted = DisplaysConfig::normalize_connector_name(connector);
    malus_de_ui::monitors::all()
        .into_iter()
        .find(|m| m.connector().is_some_and(|c| DisplaysConfig::normalize_connector_name(&c).eq_ignore_ascii_case(wanted)))
}

/// Abre la ventana atravesada entre `selected` y su vecina. `done` se llama si se cambia algo.
pub(crate) fn show(parent: &ApplicationWindow, selected: usize, done: Rc<dyn Fn()>) {
    let cfg = DisplaysConfig::load();
    let Some((reference, adjusted, side)) = choose(&cfg, selected) else { return };
    let (a, b) = (&cfg.outputs[reference], &cfg.outputs[adjusted]);
    let (Some(monitor_a), Some(monitor_b)) = (monitor_of(&a.connector), monitor_of(&b.connector)) else {
        crate::mac_dialogs::show_mac_alert(parent, t("settings_displays.match_title"), t("settings_displays.match_missing"));
        return;
    };
    let beside = side.is_beside();
    let along = |size: (u32, u32)| f64::from(if beside { size.1 } else { size.0 });
    let (accept_wrap, accept) = button::pill(t("settings_displays.match_use"), Pill::Accent);
    let pair = Rc::new(Pair {
        reference,
        adjusted,
        side,
        reference_scale: a.scale,
        lengths: (along(a.shown_size()), along(b.shown_size())),
        marks: Cell::new(first_marks(&cfg, reference, adjusted, beside)),
        held: Cell::new(Hold::Start),
        areas: RefCell::default(),
        windows: RefCell::default(),
        readout: Label::builder().css_classes(["card-section-sub"]).xalign(0.5).build(),
        accept: accept.clone(),
    });

    let save: Rc<dyn Fn()> = {
        let pair = pair.clone();
        Rc::new(move || {
            let mut cfg = DisplaysConfig::load();
            if cfg.match_by_eye(pair.reference, pair.adjusted, pair.marks.get()) {
                save_displays_and_reload(&cfg);
                pair.close();
                done();
            }
        })
    };
    let app = parent.application();
    for (screen, monitor) in [(Screen::Reference, &monitor_a), (Screen::Adjusted, &monitor_b)] {
        let window = Window::builder().decorated(false).css_classes(["display-match"]).build();
        window.set_application(app.as_ref());
        window.init_layer_shell();
        window.set_namespace("malus-display-match");
        window.set_layer(Layer::Overlay);
        window.set_exclusive_zone(-1);
        window.set_monitor(monitor);
        for edge in [Anchor::Left, Anchor::Right, Anchor::Top, Anchor::Bottom] {
            window.set_anchor(edge, true);
        }
        window.set_keyboard_mode(if screen == Screen::Reference { KeyboardMode::Exclusive } else { KeyboardMode::None });

        let area = drawing(&pair, screen);
        let root = Overlay::builder().child(&area).build();
        if screen == Screen::Reference {
            let (cancel_wrap, cancel) = button::pill(t("common.cancel"), Pill::Soft);
            let closing = pair.clone();
            cancel.connect_clicked(move |_| closing.close());
            let use_it = save.clone();
            accept.connect_clicked(move |_| use_it());
            root.add_overlay(&instructions(&pair, &friendly_display_name(b), &[cancel_wrap, accept_wrap.clone()]));
            window.add_controller(keys(&pair, save.clone()));
        }
        window.set_child(Some(&root));
        pair.areas.borrow_mut().push(area);
        pair.windows.borrow_mut().push(window.clone());
        window.present();
    }
    pair.show_result();
}

fn instructions(pair: &Pair, adjusted: &str, buttons: &[Overlay]) -> Overlay {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).margin_top(20).margin_bottom(16).margin_start(22).margin_end(22).build();
    column.append(&Label::builder().label(t("settings_displays.match_title")).css_classes(["mac-alert-title"]).build());
    let about = if pair.side.is_beside() { "settings_displays.match_about" } else { "settings_displays.match_about_stacked" };
    let text = Label::builder().label(tf(about, &[("name", adjusted)])).css_classes(["mac-alert-body"]).justify(gtk4::Justification::Center).wrap(true).max_width_chars(40).build();
    column.append(&text);
    column.append(&Label::builder().label(t("settings_displays.match_keys")).css_classes(["card-section-sub"]).justify(gtk4::Justification::Center).wrap(true).max_width_chars(44).build());
    pair.readout.set_margin_top(4);
    column.append(&pair.readout);
    let row = GtkBox::builder().spacing(8).homogeneous(true).margin_top(8).build();
    for button in buttons {
        button.set_width_request(130);
        row.append(button);
    }
    column.append(&row);
    let card = surface::backdrop(&column, 20.0, |area| {
        paint::theme_color(area, "window_bg_color").unwrap_or(malus_de_ui::tokens::Rgba::new(0.16, 0.16, 0.17, 1.0))
    })
    .0;
    card.set_halign(Align::Center);
    card.set_valign(Align::Center);
    card
}

fn keys(pair: &Rc<Pair>, save: Rc<dyn Fn()>) -> EventControllerKey {
    let keys = EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let pair = pair.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        let step = if state.contains(gdk::ModifierType::SHIFT_MASK) { 10.0 } else { 1.0 };
        let by = match key {
            gdk::Key::Up | gdk::Key::Left => -step,
            gdk::Key::Down | gdk::Key::Right => step,
            gdk::Key::Tab | gdk::Key::ISO_Left_Tab => {
                pair.held.set(if pair.held.get() == Hold::Start { Hold::End } else { Hold::Start });
                pair.set(Screen::Adjusted, pair.marks(Screen::Adjusted));
                return glib::Propagation::Stop;
            }
            gdk::Key::Escape => {
                pair.close();
                return glib::Propagation::Stop;
            }
            gdk::Key::Return | gdk::Key::KP_Enter => {
                save();
                return glib::Propagation::Stop;
            }
            _ => return glib::Propagation::Proceed,
        };
        let to = moved(pair.marks(Screen::Adjusted), pair.held.get(), by, pair.length(Screen::Adjusted));
        pair.set(Screen::Adjusted, to);
        glib::Propagation::Stop
    });
    keys
}

/// Dónde está el trozo de ventana de una pantalla, en píxeles lógicos: `(x, y, ancho, alto)`.
fn piece(pair: &Pair, screen: Screen, w: f64, h: f64) -> (f64, f64, f64, f64) {
    let beside = pair.side.is_beside();
    let (across, along) = if beside { (w, h) } else { (h, w) };
    let k = along / pair.length(screen).max(1.0);
    let (start, end) = pair.marks(screen);
    let reach = REACH.min(across * 0.34);
    // La otra pantalla está a la derecha (o debajo) de esta: el trozo se pega a ese lado.
    let after = matches!(pair.side, Side::Right | Side::Below) == (screen == Screen::Reference);
    let from = if after { across - reach } else { 0.0 };
    if beside { (from, start * k, reach, (end - start) * k) } else { (start * k, from, (end - start) * k, reach) }
}

fn held_at(pair: &Pair, screen: Screen, w: f64, h: f64, x: f64, y: f64) -> Option<Hold> {
    let (px, py, pw, ph) = piece(pair, screen, w, h);
    let (across, along) = if pair.side.is_beside() { ((x, px, pw), (y, py, ph)) } else { ((y, py, ph), (x, px, pw)) };
    if across.0 < across.1 - GRIP || across.0 > across.1 + across.2 + GRIP {
        return None;
    }
    let (at, start, end) = (along.0, along.1, along.1 + along.2);
    if (at - start).abs() <= GRIP && (at - start).abs() <= (at - end).abs() {
        Some(Hold::Start)
    } else if (at - end).abs() <= GRIP {
        Some(Hold::End)
    } else {
        (at > start && at < end).then_some(Hold::Both)
    }
}

fn drawing(pair: &Rc<Pair>, screen: Screen) -> DrawingArea {
    let area = DrawingArea::builder().hexpand(true).vexpand(true).build();
    let shown = pair.clone();
    area.set_draw_func(move |area, cr, w, h| draw(area, cr, &shown, screen, f64::from(w), f64::from(h)));

    let beside = pair.side.is_beside();
    let drag = GestureDrag::new();
    let from: Rc<Cell<Option<(Hold, (f64, f64))>>> = Rc::default();
    {
        let (pair, from) = (pair.clone(), from.clone());
        drag.connect_drag_begin(move |gesture, x, y| {
            let Some(area) = gesture.widget() else { return };
            let hold = held_at(&pair, screen, f64::from(area.width()), f64::from(area.height()), x, y);
            from.set(hold.map(|hold| (hold, pair.marks(screen))));
            if let Some(hold) = hold {
                pair.held.set(hold);
                pair.set(screen, pair.marks(screen));
            }
        });
    }
    {
        let (pair, from) = (pair.clone(), from.clone());
        drag.connect_drag_update(move |gesture, dx, dy| {
            let (Some(area), Some((hold, start))) = (gesture.widget(), from.get()) else { return };
            let (by, along) = if beside { (dy, area.height()) } else { (dx, area.width()) };
            let length = pair.length(screen);
            pair.set(screen, moved(start, hold, (by * length / f64::from(along.max(1))).round(), length));
        });
    }
    area.add_controller(drag);

    let motion = EventControllerMotion::new();
    let pair = pair.clone();
    motion.connect_motion(move |motion, x, y| {
        let Some(area) = motion.widget() else { return };
        let hold = held_at(&pair, screen, f64::from(area.width()), f64::from(area.height()), x, y);
        area.set_cursor_from_name(match hold {
            Some(Hold::Both) => Some("grab"),
            Some(_) if beside => Some("ns-resize"),
            Some(_) => Some("ew-resize"),
            None => None,
        });
    });
    area.add_controller(motion);
    area
}

fn draw(area: &DrawingArea, cr: &Context, pair: &Pair, screen: Screen, w: f64, h: f64) {
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.55);
    let _ = cr.paint();
    let beside = pair.side.is_beside();
    let (x, y, pw, ph) = piece(pair, screen, w, h);
    let dark = malus_de_ui::glass::widget_is_dark(area);
    let accent = paint::theme_accent(area);
    let (paper, ink) = if dark { (0.17, 1.0) } else { (0.98, 0.0) };
    cr.set_source_rgb(paper, paper, paper);
    cr.rectangle(x, y, pw, ph);
    let _ = cr.fill();

    // Todo lo de dentro va en proporción a la ventana: si los bordes casan, casa lo demás.
    let part = |from: f64, size: f64, shade: f64| {
        cr.set_source_rgba(ink, ink, ink, shade);
        if beside { cr.rectangle(x, y + ph * from, pw, ph * size) } else { cr.rectangle(x + pw * from, y, pw * size, ph) };
        let _ = cr.fill();
    };
    part(0.0, 0.07, 0.07);
    let hair = 1.5 / if beside { ph } else { pw }.max(1.0);
    for line in 1..10 {
        part(0.07 + 0.093 * f64::from(line), hair, if line % 3 == 0 { 0.5 } else { 0.16 });
    }
    // Un bloque de color que cruza de lado a lado.
    if beside { cr.rectangle(x, y + ph * 0.443, pw, ph * 0.093) } else { cr.rectangle(x + pw * 0.443, y, pw * 0.093, ph) };
    shape::fill(cr, accent.with_alpha(0.28));

    // Los dos bordes que hay que casar, con el elegido más marcado.
    let held = pair.held.get();
    for (edge, at) in [(Hold::Start, 0.0), (Hold::End, 1.0)] {
        let active = held == edge || held == Hold::Both;
        let color = accent.with_alpha(if active { 1.0 } else { 0.55 });
        let thick = 2.0;
        let (gx, gy) = if beside { (x + pw / 2.0, y + ph * at) } else { (x + pw * at, y + ph / 2.0) };
        if beside { cr.rectangle(x, gy - thick * at, pw, thick) } else { cr.rectangle(gx - thick * at, y, thick, ph) };
        shape::fill(cr, color);
        let (bw, bh) = if beside { (56.0, 12.0) } else { (12.0, 56.0) };
        shape::squircle(cr, gx - bw / 2.0, gy - bh / 2.0, bw, bh, 6.0);
        shape::fill(cr, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use malus_de_common::config::DisplayOutputConfig;

    fn screens() -> DisplaysConfig {
        let screen = |connector: &str, x, y, scale, primary| DisplayOutputConfig {
            connector: connector.into(),
            width: 3840,
            height: 2160,
            x,
            y,
            scale,
            primary,
            ..Default::default()
        };
        DisplaysConfig { outputs: vec![screen("DP-1", 0, 400, 2.0, true), screen("HDMI-A-1", 1920, 0, 1.5, false)], ..Default::default() }
    }

    #[test]
    fn the_main_screen_is_the_reference() {
        let cfg = screens();
        assert_eq!(choose(&cfg, 0), Some((0, 1, Side::Right)));
        assert_eq!(choose(&cfg, 1), Some((0, 1, Side::Right)));
        let alone = DisplaysConfig { outputs: cfg.outputs[..1].to_vec(), ..Default::default() };
        assert_eq!(choose(&alone, 0), None);
    }

    #[test]
    fn it_starts_where_the_desktop_already_is() {
        let cfg = screens();
        let marks = first_marks(&cfg, 0, 1, true);
        let (scale, offset) = marks.solve(2.0).unwrap();
        assert!((scale - 1.5).abs() < 0.002 && (offset + 400).abs() <= 1, "{scale} {offset}");
        assert!(marks.reference.0 >= 0.0 && marks.adjusted.1 <= 2160.0);
    }

    #[test]
    fn edges_stay_on_screen_and_apart() {
        assert_eq!(moved((100.0, 900.0), Hold::Start, -300.0, 2160.0), (0.0, 900.0));
        assert_eq!(moved((100.0, 900.0), Hold::Start, 5000.0, 2160.0), (780.0, 900.0));
        assert_eq!(moved((100.0, 900.0), Hold::End, 5000.0, 2160.0), (100.0, 2160.0));
        assert_eq!(moved((100.0, 900.0), Hold::Both, -300.0, 2160.0), (0.0, 800.0));
        assert_eq!(moved((100.0, 900.0), Hold::Both, 40.0, 2160.0), (140.0, 940.0));
    }
}
