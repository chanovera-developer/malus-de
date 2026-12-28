//! Baterías, rendimiento y tiempo en pantalla.

use gtk4::pango::Weight;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::shape;
use malus_de_ui::tokens::Rgba;

use super::{Action, Scene};
use crate::data::battery::{Device, Power};
use crate::draw::{Type, WHITE, YELLOW};

const GREEN: Rgba = Rgba::hex(0x30d158);
const RED: Rgba = Rgba::hex(0xff453a);

fn level_color(p: &Power) -> Rgba {
    if p.level <= 20 && !p.charging { RED } else { GREEN }
}

/// «1 h 5 min» o «12 min».
fn duration(minutes: u32) -> String {
    let (h, m) = (minutes / 60, minutes % 60);
    if h == 0 {
        return tf("widgets.format.minutes", &[("minutes", &m.to_string())]);
    }
    tf("widgets.format.activity", &[("hours", &h.to_string()), ("minutes", &m.to_string())])
}

impl Scene<'_> {
    pub(super) fn battery(&self) {
        self.hit_all(Action::Settings("battery"));
        let all = &self.data.battery;
        let track = WHITE.with_alpha(0.13);
        if self.small() {
            let Some(p) = all.first() else {
                self.p.ring(46.0, 46.0, 29.0, 6.0, 0.0, GREEN, track);
                self.device(Device::Computer, 46.0, 46.0, 30.0, WHITE.with_alpha(0.7));
                self.p.text(t("widgets.no_battery"), 16.0, 126.0, Type::semibold(13.0, WHITE.with_alpha(0.7)));
                return;
            };
            self.power_ring(p, 46.0, 46.0);
            self.p.text(&format!("{}%", p.level), 15.0, 104.0, Type::new(40.0, Weight::Light, WHITE));
            return;
        }
        if !self.large() {
            for i in 0..4 {
                let cx = 50.5 + 81.0 * i as f64;
                match all.get(i) {
                    Some(p) => {
                        self.power_ring(p, cx, 66.0);
                        self.p.text_mid(&format!("{}%", p.level), cx, 122.0, Type::regular(17.0, WHITE).center());
                    }
                    None if i == 0 => {
                        self.p.ring(cx, 66.0, 29.0, 6.0, 0.0, GREEN, track);
                        self.device(Device::Computer, cx, 66.0, 30.0, WHITE.with_alpha(0.7));
                        self.p.text_mid("—", cx, 122.0, Type::regular(17.0, WHITE.with_alpha(0.7)).center());
                    }
                    None => self.p.ring(cx, 66.0, 29.0, 6.0, 0.0, GREEN, track),
                }
            }
            return;
        }
        let step = 41.0;
        for i in 0..8 {
            let y = 28.0 + step * i as f64;
            if i > 0 {
                self.p.hline(20.0, y - step / 2.0, self.w - 40.0, WHITE.with_alpha(0.07));
            }
            let Some(p) = all.get(i) else {
                if i == 0 {
                    let style = Type::semibold(13.0, WHITE.with_alpha(0.7));
                    self.p.text_mid(t("widgets.no_battery"), 20.0, y, style);
                }
                continue;
            };
            self.device(p.device, 31.0, y, 20.0, WHITE);
            self.p.text_mid(&p.name, 52.0, y, Type::semibold(13.0, WHITE).within(170.0));
            self.p.text_mid(&format!("{}%", p.level), 284.0, y, Type::regular(13.0, WHITE.with_alpha(0.8)).right());
            self.battery_sign(296.0, y, p);
        }
    }

    fn power_ring(&self, p: &Power, cx: f64, cy: f64) {
        let track = WHITE.with_alpha(0.13);
        self.p.ring(cx, cy, 29.0, 6.0, f64::from(p.level) / 100.0, level_color(p), track);
        self.device(p.device, cx, cy, 30.0, WHITE);
        if p.charging {
            self.bolt(cx, cy - 29.0, 13.0, WHITE);
        }
    }

    fn bolt(&self, cx: f64, cy: f64, size: f64, color: Rgba) {
        let (cr, u) = (self.p.cr, size / 10.0);
        cr.new_path();
        for (x, y) in [(1.2, -5.0), (-3.2, 0.8), (-0.4, 0.8), (-1.2, 5.0), (3.2, -0.8), (0.4, -0.8)] {
            cr.line_to(cx + x * u, cy + y * u);
        }
        cr.close_path();
        self.p.set(color);
        let _ = cr.fill();
    }

    /// Dibujo de un aparato, de `size` de ancho.
    fn device(&self, device: Device, cx: f64, cy: f64, size: f64, color: Rgba) {
        let u = size / 20.0;
        let line = 1.4 * u;
        match device {
            Device::Computer => self.p.laptop(cx, cy, size, color),
            Device::Mouse => {
                self.stroke_box(cx - 4.6 * u, cy - 7.5 * u, 9.2 * u, 15.0 * u, 4.6 * u, line, color);
                self.p.segment((cx, cy - 4.5 * u), (cx, cy - 1.8 * u), line, color);
            }
            Device::Keyboard => {
                self.stroke_box(cx - 9.0 * u, cy - 5.0 * u, 18.0 * u, 10.0 * u, 2.4 * u, line, color);
                for i in 0..5 {
                    self.p.disc(cx + (f64::from(i) - 2.0) * 3.0 * u, cy - 1.8 * u, 0.9 * u, color);
                }
                self.p.segment((cx - 4.0 * u, cy + 1.9 * u), (cx + 4.0 * u, cy + 1.9 * u), line, color);
            }
            Device::Phone => {
                self.stroke_box(cx - 4.8 * u, cy - 8.0 * u, 9.6 * u, 16.0 * u, 2.4 * u, line, color);
                self.p.segment((cx - 1.4 * u, cy + 5.8 * u), (cx + 1.4 * u, cy + 5.8 * u), 1.2 * u, color);
            }
            Device::Headphones => {
                let cr = self.p.cr;
                cr.new_path();
                cr.arc(cx, cy + 0.5 * u, 7.2 * u, std::f64::consts::PI, std::f64::consts::TAU);
                self.p.set(color);
                cr.set_line_width(line);
                let _ = cr.stroke();
                for k in [-1.0, 1.0] {
                    self.p.fill_box(cx + k * 6.8 * u - 1.9 * u, cy + 0.4 * u, 3.8 * u, 6.8 * u, 1.8 * u, color);
                }
            }
            Device::Other => {
                self.stroke_box(cx - 4.4 * u, cy - 6.4 * u, 8.8 * u, 13.6 * u, 2.0 * u, line, color);
                self.p.segment((cx - 1.4 * u, cy - 8.0 * u), (cx + 1.4 * u, cy - 8.0 * u), line, color);
            }
        }
    }

    fn battery_sign(&self, x: f64, cy: f64, p: &Power) {
        self.stroke_box(x, cy - 5.5, 24.0, 11.0, 3.4, 1.0, WHITE.with_alpha(0.5));
        let w = (20.0 * f64::from(p.level) / 100.0).max(2.0);
        self.p.fill_box(x + 2.0, cy - 3.5, w, 7.0, 1.8, level_color(p));
        self.p.fill_box(x + 25.2, cy - 2.0, 1.6, 4.0, 0.8, WHITE.with_alpha(0.5));
        if p.charging {
            self.bolt(x + 12.0, cy, 10.0, WHITE);
        }
    }

    pub(super) fn performance(&self) {
        let l = &self.data.system;
        self.hit_all(Action::App(&["org.gnome.SystemMonitor", "io.missioncenter.MissionCenter", "org.kde.plasma-systemmonitor"]));
        let bytes = |(used, total): (u64, u64)| {
            let gb = |n: u64| n as f64 / f64::from(1 << 30);
            format!("{:.0} / {:.0} GB", gb(used), gb(total))
        };
        let all = [
            (t("widgets.cpu"), l.cpu, Rgba::hex(0x64d2ff), String::new()),
            (t("widgets.memory"), l.memory, GREEN, bytes(l.memory_bytes)),
            (t("widgets.disk"), l.disk, YELLOW, bytes(l.disk_bytes)),
        ];
        for (i, (name, part, color, detail)) in all.iter().enumerate() {
            let color = if *part > 0.9 { RED } else { *color };
            let percent = format!("{:.0}%", part * 100.0);
            if self.small() {
                let (x, y, w) = (18.0, 18.0 + 45.0 * i as f64, self.w - 36.0);
                self.p.text(name, x, y, Type::semibold(12.5, WHITE).within(82.0));
                self.p.text(&percent, x + w, y, Type::regular(12.5, WHITE.with_alpha(0.75)).right().tabular());
                self.p.fill_box(x, y + 21.0, w, 6.0, 3.0, WHITE.with_alpha(0.15));
                self.p.fill_box(x, y + 21.0, (w * part).max(6.0), 6.0, 3.0, color);
            } else {
                let cx = 66.0 + 106.0 * i as f64;
                self.p.ring(cx, 62.0, 34.0, 7.0, *part, color, WHITE.with_alpha(0.13));
                self.p.text_mid(&percent, cx, 62.0, Type::semibold(15.0, WHITE).center().tabular());
                self.p.text(name, cx, 111.0, Type::semibold(12.5, WHITE).center().within(100.0));
                self.p.text(detail, cx, 128.0, Type::regular(11.0, WHITE.with_alpha(0.6)).center().within(100.0));
            }
        }
    }

    pub(super) fn daily_activity(&self) {
        self.hit_all(Action::Settings("screentime"));
        let u = &self.data.usage;
        if !u.enabled || u.minutes == 0 {
            let key = if u.enabled { "widgets.no_activity" } else { "widgets.activity_off" };
            return self.message("hourglass", t(key), self.p.ink2());
        }
        self.p.text(&duration(u.minutes), 17.0, 14.0, Type::semibold(18.0, self.p.ink()).within(200.0));
        if self.small() {
            return self.chart(17.0, 48.0, 110.0, 84.0, 24.0);
        }
        if !self.large() {
            let side = 96.0;
            self.p.set(self.panel());
            self.p.cr.rectangle(self.w - side, 0.0, side, self.h);
            let _ = self.p.cr.fill();
            for (i, (name, icon, minutes)) in u.apps.iter().take(4).enumerate() {
                let y = 14.0 + 35.5 * i as f64;
                self.app_icon(name, icon, self.w - side + 11.0, y, 28.0);
                let style = Type::regular(11.0, self.p.ink2()).within(side - 48.0);
                self.p.text_mid(&short(*minutes), self.w - side + 44.0, y + 14.0, style);
            }
            return self.chart(17.0, 48.0, 184.0, 84.0, 24.0);
        }
        self.chart(17.0, 50.0, 276.0, 146.0, 24.0);
        let top = 238.0;
        self.p.set(self.panel());
        self.p.cr.rectangle(0.0, top, self.w, self.h - top);
        let _ = self.p.cr.fill();
        for (i, (name, icon, minutes)) in u.apps.iter().take(4).enumerate() {
            let (x, y) = (17.0 + 160.0 * (i % 2) as f64, top + 14.0 + 42.0 * (i / 2) as f64);
            self.app_icon(name, icon, x, y, 32.0);
            self.p.text(name, x + 41.0, y + 1.0, Type::semibold(12.0, self.p.ink()).within(110.0));
            self.p.text(&short(*minutes), x + 41.0, y + 16.0, Type::regular(11.0, self.p.ink2()));
        }
    }

    fn app_icon(&self, name: &str, icon: &str, x: f64, y: f64, size: f64) {
        if !self.p.icon(icon, x, y, size) {
            self.initial(name, x, y, size);
        }
    }

    /// Barras de las horas del día, con las rayas de 0, 30 y 60 minutos.
    fn chart(&self, x: f64, y: f64, w: f64, h: f64, hours: f64) {
        for (part, n) in [(0.0, 60), (0.5, 30), (1.0, 0)] {
            let at = y + h * part;
            self.p.hline(x, at, w, self.p.line_color());
            self.p.text_mid(&n.to_string(), x + w + 5.0, at, Type::regular(9.5, self.p.ink2()));
        }
        let slot = w / hours;
        for quarter in 0..4 {
            let cx = x + slot * 6.0 * f64::from(quarter);
            self.p.vline(cx, y, h + 6.0, self.p.line_color());
            if !(self.small() && quarter % 2 == 1) {
                let label = self.at.hour(quarter * 6);
                self.p.text(&label, cx + 3.0, y + h + 4.0, Type::regular(9.5, self.p.ink2()));
            }
        }
        for (i, minutes) in self.data.usage.hours.iter().enumerate().filter(|(_, m)| **m > 0) {
            let bar = (h * f64::from((*minutes).min(60)) / 60.0).max(2.0);
            shape::squircle_corners(
                self.p.cr,
                x + slot * (i as f64 + 0.18),
                y + h - bar,
                slot * 0.64,
                bar,
                slot * 0.2,
                shape::Corners::TOP,
            );
            self.p.set(self.p.accent);
            let _ = self.p.cr.fill();
        }
    }
}

/// En los huecos estrechos: «3 h» en cuanto pasa de una hora con minutos.
fn short(minutes: u32) -> String {
    if minutes >= 60 { format!("{}:{:02} h", minutes / 60, minutes % 60) } else { duration(minutes) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_skip_the_hours_when_there_are_none() {
        assert_eq!(duration(12), "12 min");
        assert!(duration(199).starts_with("3 h") && duration(199).contains("19"));
        assert_eq!(short(65), "1:05 h");
    }

    #[test]
    fn a_low_battery_is_red_unless_it_is_charging() {
        let p = |level, charging| Power { name: String::new(), device: Device::Computer, level, charging };
        assert_eq!(level_color(&p(15, false)), RED);
        assert_eq!(level_color(&p(15, true)), GREEN);
        assert_eq!(level_color(&p(60, false)), GREEN);
    }
}
