//! La cabecera de Pantallas: los monitores con su fondo de pantalla, el nombre debajo y la muesca
//! que señala el elegido.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::cairo::{Context, LinearGradient};
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::{DrawingArea, GestureClick};
use malus_de_common::config::{is_dark_mode_active, DisplayOutputConfig, DisplaysConfig};

use crate::displays_pane::{friendly_display_name, is_builtin_connector, load_hero_wallpaper_pixbuf};
use crate::squircle_path;

/// Alto de la cabecera bajo la barra de herramientas, con su línea.
const HEIGHT: f64 = 159.0;
/// Donde se apoyan los monitores.
const FLOOR: f64 = 115.0;
const NAME_TOP: f64 = 125.0;
const NAME_SIZE: f64 = 13.0;
const GAP: f64 = 14.0;
/// Lo que se deja a cada lado para «Ordenar...».
const SIDE: f64 = 118.0;
const NOTCH: (f64, f64) = (20.0, 10.0);

/// Un monitor en la cabecera.
struct Slot {
    index: usize,
    center: f64,
    /// Ancho del hueco: el del dibujo o el del nombre, el mayor.
    width: f64,
    size: (f64, f64),
    builtin: bool,
    name: pango::Layout,
}

/// Lo que mide el dibujo de una pantalla. La integrada es mayor cuando está sola.
fn drawn_size(output: &DisplayOutputConfig, alone: bool) -> (f64, f64) {
    if is_builtin_connector(&output.connector) {
        return if alone { (99.0, 65.0) } else { (76.0, 51.0) };
    }
    let (w, h) = output.shown_size();
    let (w, h) = (f64::from(w.max(1)), f64::from(h.max(1)));
    let fit = (120.0 / w).min(if h > w { 88.0 } else { 72.0 } / h);
    (w * fit, h * fit)
}

fn slots(area: &DrawingArea, cfg: &DisplaysConfig, width: f64) -> Vec<Slot> {
    let mut order: Vec<usize> = (0..cfg.outputs.len()).collect();
    order.sort_by_key(|&i| (cfg.outputs[i].x, cfg.outputs[i].y));
    let mut slots: Vec<Slot> = order
        .into_iter()
        .map(|index| {
            let output = &cfg.outputs[index];
            let builtin = is_builtin_connector(&output.connector);
            let size = drawn_size(output, cfg.outputs.len() == 1);
            let name = area.create_pango_layout(Some(&friendly_display_name(output)));
            let mut font = area.pango_context().font_description().unwrap_or_default();
            font.set_absolute_size(NAME_SIZE * f64::from(pango::SCALE));
            font.set_weight(pango::Weight::Bold);
            name.set_font_description(Some(&font));
            // Un nombre largo se corta: no debe separar los monitores.
            name.set_ellipsize(pango::EllipsizeMode::End);
            let shown = size.0 + if builtin { size.0 * 0.28 } else { 0.0 };
            if f64::from(name.pixel_size().0) > shown.max(130.0) {
                name.set_width((shown.max(130.0) * f64::from(pango::SCALE)) as i32);
            }
            let width = shown.max(f64::from(name.pixel_size().0));
            Slot { index, center: 0.0, width, size, builtin, name }
        })
        .collect();

    let gaps = GAP * slots.len().saturating_sub(1) as f64;
    let room = (width - 2.0 * SIDE - gaps).max(120.0);
    let wanted: f64 = slots.iter().map(|s| s.width).sum();
    let fit = (room / wanted.max(1.0)).min(1.0);
    let mut x = (width - wanted * fit - gaps) / 2.0;
    for slot in &mut slots {
        slot.width *= fit;
        slot.size = (slot.size.0 * fit, slot.size.1 * fit);
        slot.center = x + slot.width / 2.0;
        x += slot.width + GAP;
        if f64::from(slot.name.pixel_size().0) > slot.width {
            slot.name.set_width((slot.width * f64::from(pango::SCALE)) as i32);
        }
    }
    slots
}

fn wallpaper(cr: &Context, picture: Option<&gdk_pixbuf::Pixbuf>, (x, y, w, h): (f64, f64, f64, f64)) {
    let _ = cr.save();
    cr.rectangle(x, y, w, h);
    cr.clip();
    if let Some(picture) = picture {
        let (pw, ph) = (f64::from(picture.width().max(1)), f64::from(picture.height().max(1)));
        let fit = (w / pw).max(h / ph);
        cr.translate(x + (w - pw * fit) / 2.0, y + (h - ph * fit) / 2.0);
        cr.scale(fit, fit);
        cr.set_source_pixbuf(picture, 0.0, 0.0);
    } else {
        let sky = LinearGradient::new(x, y, x + w, y + h);
        sky.add_color_stop_rgb(0.0, 0.25, 0.45, 0.72);
        sky.add_color_stop_rgb(1.0, 0.65, 0.45, 0.35);
        let _ = cr.set_source(&sky);
    }
    let _ = cr.paint();
    let _ = cr.restore();
}

/// Sombra blanda de lo que se apoya en el suelo.
fn floor_shadow(cr: &Context, center: f64, y: f64, half: f64) {
    for (grow, alpha) in [(4.0, 0.04), (2.0, 0.06), (0.0, 0.08)] {
        let _ = cr.save();
        cr.translate(center, y);
        cr.scale(half + grow, 1.6 + grow * 0.45);
        cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
        let _ = cr.restore();
        cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
        let _ = cr.fill();
    }
}

fn screen(cr: &Context, picture: Option<&gdk_pixbuf::Pixbuf>, (x, y, w, h): (f64, f64, f64, f64), bezel: f64, radius: f64) {
    let _ = cr.save();
    cr.translate(x, y);
    squircle_path(cr, w, h, radius);
    cr.set_source_rgb(0.07, 0.07, 0.08);
    let _ = cr.fill();
    let _ = cr.restore();
    wallpaper(cr, picture, (x + bezel, y + bezel, w - 2.0 * bezel, h - 2.0 * bezel));
}

fn laptop(cr: &Context, picture: Option<&gdk_pixbuf::Pixbuf>, center: f64, (w, h): (f64, f64)) {
    let base = (w * 1.28, h * 0.085);
    let top = FLOOR - base.1;
    floor_shadow(cr, center, FLOOR, base.0 / 2.0);
    screen(cr, picture, (center - w / 2.0, top - h, w, h + 1.0), 3.0, 5.0);
    // La base se ve de canto: más ancha abajo que en la bisagra.
    cr.move_to(center - w / 2.0 - 1.0, top);
    cr.line_to(center + w / 2.0 + 1.0, top);
    cr.line_to(center + base.0 / 2.0, FLOOR - 1.6);
    cr.line_to(center + base.0 / 2.0 - 2.5, FLOOR);
    cr.line_to(center - base.0 / 2.0 + 2.5, FLOOR);
    cr.line_to(center - base.0 / 2.0, FLOOR - 1.6);
    cr.close_path();
    let metal = LinearGradient::new(0.0, top, 0.0, FLOOR);
    metal.add_color_stop_rgb(0.0, 0.42, 0.43, 0.46);
    metal.add_color_stop_rgb(0.45, 0.74, 0.75, 0.78);
    metal.add_color_stop_rgb(1.0, 0.50, 0.51, 0.54);
    let _ = cr.set_source(&metal);
    let _ = cr.fill();
}

fn monitor(cr: &Context, picture: Option<&gdk_pixbuf::Pixbuf>, center: f64, (w, h): (f64, f64)) {
    let bottom = FLOOR - 4.0;
    floor_shadow(cr, center, FLOOR - 0.5, w.min(h * 1.8) * 0.18);
    // El pie: un aro del que solo asoma la parte de delante.
    let _ = cr.save();
    cr.translate(center, bottom - 0.5);
    cr.scale(w.min(h * 1.8) * 0.165, 4.0);
    cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::PI);
    let _ = cr.restore();
    cr.set_source_rgb(0.45, 0.46, 0.49);
    cr.set_line_width(1.4);
    let _ = cr.stroke();
    screen(cr, picture, (center - w / 2.0, bottom - h, w, h), 3.2, 2.0);
}

pub(crate) struct Stage {
    pub area: DrawingArea,
    picture: Rc<RefCell<Option<gdk_pixbuf::Pixbuf>>>,
}

impl Stage {
    /// `selected` es la pantalla señalada; al pulsar otra se cambia y se llama a `on_select`.
    pub fn new(selected: Rc<Cell<usize>>) -> Self {
        let area = DrawingArea::builder().content_height(HEIGHT as i32).hexpand(true).build();
        let picture = Rc::new(RefCell::new(load_hero_wallpaper_pixbuf()));
        {
            let picture = picture.clone();
            area.set_draw_func(move |area, cr, width, _| {
                let cfg = DisplaysConfig::load();
                draw(area, cr, f64::from(width), &cfg, selected.get(), picture.borrow().as_ref());
            });
        }
        libadwaita::StyleManager::default().connect_dark_notify({
            let area = area.downgrade();
            move |_| {
                if let Some(area) = area.upgrade() {
                    area.queue_draw();
                }
            }
        });
        Self { area, picture }
    }

    pub fn connect_select(&self, on_select: impl Fn(usize) + 'static) {
        let click = GestureClick::new();
        let area = self.area.downgrade();
        click.connect_pressed(move |_, _, x, y| {
            let Some(area) = area.upgrade() else { return };
            let hit = slots(&area, &DisplaysConfig::load(), f64::from(area.width()))
                .into_iter()
                .find(|slot| (x - slot.center).abs() <= slot.width / 2.0 + GAP / 2.0 && y >= FLOOR - slot.size.1 - 12.0 && y < HEIGHT);
            if let Some(slot) = hit {
                on_select(slot.index);
            }
        });
        self.area.add_controller(click);
    }

    /// Vuelve a mirar el fondo de pantalla y la disposición.
    pub fn refresh(&self) {
        *self.picture.borrow_mut() = load_hero_wallpaper_pixbuf();
        self.area.queue_draw();
    }
}

fn draw(area: &DrawingArea, cr: &Context, width: f64, cfg: &DisplaysConfig, selected: usize, picture: Option<&gdk_pixbuf::Pixbuf>) {
    let dark = is_dark_mode_active();
    let ink = if dark { 1.0 } else { 0.0 };
    let slots = slots(area, cfg, width);
    let edge = HEIGHT - 0.5;

    // El degradado, con la muesca recortada bajo la pantalla elegida.
    let pointed = slots.iter().find(|slot| slot.index == selected).filter(|_| slots.len() > 1);
    let bottom_edge = |cr: &Context| {
        cr.line_to(width, edge);
        if let Some(slot) = pointed {
            cr.line_to(slot.center + NOTCH.0 / 2.0, edge);
            cr.line_to(slot.center + 1.0, edge - NOTCH.1 + 0.6);
            cr.curve_to(slot.center + 0.4, edge - NOTCH.1, slot.center - 0.4, edge - NOTCH.1, slot.center - 1.0, edge - NOTCH.1 + 0.6);
            cr.line_to(slot.center - NOTCH.0 / 2.0, edge);
        }
        cr.line_to(0.0, edge);
    };
    cr.move_to(0.0, 0.0);
    cr.line_to(width, 0.0);
    bottom_edge(cr);
    cr.close_path();
    let shade = LinearGradient::new(0.0, 0.0, 0.0, HEIGHT);
    shade.add_color_stop_rgba(0.0, ink, ink, ink, 0.0);
    shade.add_color_stop_rgba(1.0, ink, ink, ink, 0.055);
    let _ = cr.set_source(&shade);
    let _ = cr.fill();
    cr.move_to(width, edge);
    bottom_edge(cr);
    cr.set_source_rgba(ink, ink, ink, 0.11);
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    for slot in &slots {
        if slot.builtin {
            laptop(cr, picture, slot.center, slot.size);
        } else {
            monitor(cr, picture, slot.center, slot.size);
        }
        cr.set_source_rgba(ink, ink, ink, 0.88);
        cr.move_to(slot.center - f64::from(slot.name.pixel_size().0) / 2.0, NAME_TOP);
        pangocairo::functions::show_layout(cr, &slot.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(connector: &str, width: u32, height: u32, rotation: u16) -> DisplayOutputConfig {
        DisplayOutputConfig { connector: connector.into(), width, height, rotation, ..Default::default() }
    }

    #[test]
    fn monitors_keep_their_proportions() {
        let (w, h) = drawn_size(&output("DP-1", 3840, 2160, 0), false);
        assert!((w - 120.0).abs() < 0.01 && (h - 67.5).abs() < 0.01);
        let (w, h) = drawn_size(&output("DP-1", 3840, 2160, 90), false);
        assert!(h > w && h <= 88.0);
        let (w, h) = drawn_size(&output("DP-1", 3440, 1440, 0), false);
        assert!(w <= 120.0 && h < 60.0);
    }

    #[test]
    fn a_lone_laptop_is_larger() {
        let laptop = output("eDP-1", 2880, 1800, 0);
        assert!(drawn_size(&laptop, true).0 > drawn_size(&laptop, false).0);
    }
}
