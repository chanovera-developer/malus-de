//! Glifos de los controles de la galería. Van aparte de [`super::cc_glyphs`] solo por su número;
//! se dibujan en una caja de 24 × 24 con el origen en el centro.

use gtk4::cairo::{Context, Operator};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Art {
    /// Velocímetro con la aguja en el centro (1) o a la derecha (2).
    Gauge(u8),
    Leaf,
    /// Carga de 0 a 100 y si está enchufada.
    Battery(u8, bool),
    OpenApp,
    Shortcut,
    MenuBar,
    Padlock,
    ScreenSaver,
    ScreenSleep,
    Person,
    CaptureToolbar,
    CaptureCustom,
    CaptureScreen,
    CaptureSelection,
    RecordCustom,
    RecordScreen,
    RecordSelection,
    House,
    TileHalves,
    TileLeftQuarters,
    TileQuarters,
    MissionControl,
    ShowDesktop,
    HideDock,
    AppWindows,
    Note,
    Waveform,
    Alarm,
    Stopwatch,
    Timer,
    MusicNote,
    KeyboardLight,
    Calculator,
    Printer,
    Accessibility,
    SpokenShortcut,
    SpeechBubble,
    BackgroundWaves,
    Ear,
    Captions,
    Keyboard,
    Microphone,
    HeadPointer,
    ScreenKeyboard,
    SlowKeys,
    MouseKeys,
    StickyKeys,
    ColorFilters,
    HoverText,
    DimLights,
    Contrast,
    HoverTyping,
    SmartInvert,
    Invert,
    Borders,
    Motion,
    Transparency,
    ScreenReader,
    Zoom,
    Hand,
    Eye,
    Grid,
}

const LINE: f64 = 1.8;

struct Pen<'a> {
    cr: &'a Context,
    main: &'a dyn Fn(&Context),
    dim: &'a dyn Fn(&Context),
}

impl Pen<'_> {
    fn faint(&self, f: impl FnOnce(&Self)) {
        (self.dim)(self.cr);
        f(self);
        (self.main)(self.cr);
    }

    fn fill(&self) {
        let _ = self.cr.fill();
    }

    fn stroke(&self, width: f64) {
        self.cr.set_line_width(width);
        let _ = self.cr.stroke();
    }

    fn path(&self, pts: &[(f64, f64)]) {
        for (i, &(x, y)) in pts.iter().enumerate() {
            if i == 0 {
                self.cr.move_to(x, y);
            } else {
                self.cr.line_to(x, y);
            }
        }
    }

    fn line(&self, pts: &[(f64, f64)], width: f64) {
        self.path(pts);
        self.stroke(width);
    }

    /// Polígono relleno con las puntas suavizadas.
    fn shape(&self, pts: &[(f64, f64)], soft: f64) {
        self.path(pts);
        self.cr.close_path();
        self.cr.set_line_width(soft * 2.0);
        let _ = self.cr.fill_preserve();
        let _ = self.cr.stroke();
    }

    fn arc(&self, x: f64, y: f64, r: f64, from: f64, to: f64) {
        self.cr.new_sub_path();
        self.cr.arc(x, y, r, from, to);
    }

    fn disc(&self, x: f64, y: f64, r: f64) {
        self.arc(x, y, r, 0.0, TAU);
        self.fill();
    }

    fn ring(&self, x: f64, y: f64, r: f64, width: f64) {
        self.arc(x, y, r, 0.0, TAU);
        self.stroke(width);
    }

    fn rect(&self, x: f64, y: f64, w: f64, h: f64, r: f64) {
        let (r, cr) = (r.min(w * 0.5).min(h * 0.5), self.cr);
        cr.new_sub_path();
        cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
        cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
        cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
        cr.arc(x + r, y + r, r, PI, PI + FRAC_PI_2);
        cr.close_path();
    }

    fn bar(&self, x: f64, y: f64, w: f64, h: f64, r: f64) {
        self.rect(x, y, w, h, r);
        self.fill();
    }

    fn frame(&self, x: f64, y: f64, w: f64, h: f64, r: f64, width: f64) {
        self.rect(x, y, w, h, r);
        self.stroke(width);
    }

    /// Dibuja `under` sin lo que cubra `hole`.
    fn cut(&self, under: impl FnOnce(&Self), hole: impl FnOnce(&Self)) {
        self.cr.push_group();
        (self.main)(self.cr);
        under(self);
        self.cr.set_operator(Operator::DestOut);
        self.cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
        hole(self);
        self.cr.set_operator(Operator::Over);
        if self.cr.pop_group_to_source().is_ok() {
            let _ = self.cr.paint();
        }
        (self.main)(self.cr);
    }

    /// Las cuatro esquinas de un visor.
    fn viewfinder(&self, hw: f64, hh: f64) {
        let (r, arm) = (2.6, 5.4);
        for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let _ = self.cr.save();
            self.cr.scale(sx, sy);
            self.cr.move_to(hw - arm, hh);
            self.cr.line_to(hw - r, hh);
            self.cr.curve_to(hw - r * 0.4, hh, hw, hh - r * 0.4, hw, hh - r);
            self.cr.line_to(hw, hh - arm);
            let _ = self.cr.restore();
            self.stroke(LINE);
        }
    }

    fn dashed(&self, x: f64, y: f64, w: f64, h: f64, r: f64) {
        self.cr.set_dash(&[2.7, 2.9], 1.0);
        self.frame(x, y, w, h, r, LINE);
        self.cr.set_dash(&[], 0.0);
    }

    /// Punto de grabación en la esquina, con su hueco alrededor.
    fn record_mark(&self, under: impl FnOnce(&Self)) {
        self.cut(under, |p| p.disc(7.4, 6.4, 5.6));
        self.disc(7.4, 6.4, 3.9);
    }

    fn screen(&self) {
        self.frame(-10.4, -8.6, 20.8, 14.2, 2.8, LINE);
        self.bar(-4.6, 7.6, 9.2, 1.7, 0.85);
    }

    /// Persona de pie con los brazos abiertos.
    fn figure(&self) {
        self.disc(0.0, -5.0, 1.7);
        self.line(&[(-5.0, -1.9), (0.0, -1.1), (5.0, -1.9)], 1.7);
        self.line(&[(-2.7, 6.0), (0.0, 0.8), (2.7, 6.0)], 1.7);
        self.line(&[(0.0, -1.1), (0.0, 1.2)], 2.4);
    }

    fn magnifier(&self) {
        self.ring(-1.8, -1.8, 7.4, LINE);
        self.line(&[(3.7, 3.7), (9.2, 9.2)], 2.5);
    }

    fn keys(&self, y: f64, scale: f64) {
        for row in 0..2 {
            for col in 0..5 {
                let (x, y) = (-7.0 + f64::from(col) * 3.5, y + f64::from(row) * 3.3);
                self.bar((x - 0.85) * scale, y * scale, 1.7 * scale, 1.7 * scale, 0.5);
            }
        }
        self.bar(-4.3 * scale, (y + 6.6) * scale, 8.6 * scale, 1.7 * scale, 0.5);
    }

    fn pointer(&self, x: f64, y: f64, k: f64) {
        let at = |a: f64, b: f64| (x + a * k, y + b * k);
        self.shape(
            &[at(0.0, 0.0), at(0.0, 11.0), at(2.9, 8.3), at(5.0, 12.4), at(6.8, 11.5), at(4.8, 7.6), at(8.4, 7.4)],
            0.5,
        );
    }

    fn sound_arcs(&self, x: f64, y: f64, radii: &[f64], spread: f64, width: f64) {
        for &r in radii {
            self.arc(x, y, r, -spread, spread);
            self.stroke(width);
        }
    }

    fn bubble(&self) {
        self.frame(-10.0, -8.8, 20.0, 14.4, 4.6, LINE);
        self.shape(&[(-5.6, 6.0), (-1.4, 6.0), (-6.0, 9.6)], 0.6);
    }
}

pub fn draw(cr: &Context, art: Art, main: &dyn Fn(&Context), dim: &dyn Fn(&Context)) {
    let p = Pen { cr, main, dim };
    let _ = cr.save();
    match art {
        Art::Gauge(level) => {
            let (open, y) = (0.72, 1.6);
            p.faint(|p| {
                p.arc(0.0, y, 9.6, FRAC_PI_2 + open, FRAC_PI_2 - open + TAU);
                p.stroke(2.0);
            });
            let (from, to) = (FRAC_PI_2 + open, FRAC_PI_2 - open + TAU);
            let at = from + (to - from) * if level >= 2 { 0.84 } else { 0.5 };
            p.arc(0.0, y, 9.6, from, at);
            p.stroke(2.0);
            p.line(&[(0.0, y), (at.cos() * 6.0, y + at.sin() * 6.0)], 2.1);
            p.disc(0.0, y, 2.0);
        }
        Art::Leaf => {
            p.cut(
                |p| {
                    p.cr.move_to(-7.6, 6.2);
                    p.cr.curve_to(-11.0, -3.6, -3.0, -9.2, 9.0, -8.4);
                    p.cr.curve_to(10.6, 3.4, 3.4, 10.6, -7.6, 6.2);
                    p.fill();
                },
                |p| {
                    p.cr.move_to(-7.0, 5.6);
                    p.cr.curve_to(-3.6, 1.0, 0.6, -1.8, 5.0, -3.8);
                    p.stroke(1.5);
                },
            );
            p.line(&[(-7.2, 5.8), (-9.8, 9.4)], 1.9);
        }
        Art::Battery(level, charging) => {
            p.faint(|p| {
                p.frame(-11.6, -5.9, 20.6, 11.8, 3.6, 1.5);
                p.bar(10.6, -2.0, 1.5, 4.0, 0.75);
            });
            let width = (16.4 * f64::from(level.min(100)) / 100.0).max(1.6);
            let bolt = [(0.9, -8.2), (-5.0, 1.2), (-1.5, 1.2), (-3.3, 8.2), (2.6, -1.2), (-0.9, -1.2)];
            if charging {
                p.cut(|p| p.bar(-9.5, -3.8, width, 7.6, 1.9), |p| p.shape(&bolt, 1.6));
                p.shape(&bolt, 0.4);
            } else {
                p.bar(-9.5, -3.8, width, 7.6, 1.9);
            }
        }
        Art::OpenApp => {
            p.frame(-9.0, -9.0, 18.0, 18.0, 5.2, LINE);
            p.line(&[(-3.6, 3.6), (3.6, -3.6)], 2.0);
            p.line(&[(-1.8, -3.8), (3.8, -3.8), (3.8, 1.8)], 2.0);
        }
        Art::Shortcut => {
            let layer = |y: f64| [(0.0, y - 5.4), (8.8, y), (0.0, y + 5.4), (-8.8, y)];
            p.faint(|p| p.shape(&layer(4.0), 1.3));
            p.shape(&layer(-3.2), 1.3);
        }
        Art::MenuBar => {
            p.frame(-10.4, -8.4, 20.8, 16.8, 3.6, LINE);
            p.bar(-10.0, -8.0, 20.0, 4.8, 2.0);
            p.faint(|p| p.bar(1.0, -0.4, 6.4, 5.8, 1.4));
        }
        Art::Padlock => {
            p.bar(-6.8, -1.2, 13.6, 10.8, 2.4);
            p.cr.move_to(-4.1, -1.0);
            p.cr.line_to(-4.1, -5.0);
            p.cr.arc(0.0, -5.0, 4.1, PI, TAU);
            p.cr.line_to(4.1, -1.0);
            p.stroke(1.9);
        }
        Art::ScreenSaver => {
            p.screen();
            p.shape(&[(0.0, -5.4), (1.1, -2.6), (3.9, -1.5), (1.1, -0.4), (0.0, 2.4), (-1.1, -0.4), (-3.9, -1.5), (-1.1, -2.6)], 0.3);
        }
        Art::ScreenSleep => {
            p.screen();
            p.cut(|p| p.disc(0.0, -1.5, 4.2), |p| p.disc(2.0, -3.4, 3.5));
        }
        Art::Person => {
            p.ring(0.0, 0.0, 9.8, LINE);
            p.disc(0.0, -2.6, 3.3);
            let _ = cr.save();
            p.arc(0.0, 0.0, 8.9, 0.0, TAU);
            cr.clip();
            cr.translate(0.0, 8.4);
            cr.scale(6.2, 5.6);
            p.disc(0.0, 0.0, 1.0);
            let _ = cr.restore();
        }
        Art::CaptureToolbar => {
            p.viewfinder(10.4, 8.6);
            p.bar(-6.0, 0.8, 12.0, 4.4, 2.2);
            p.faint(|p| p.disc(0.0, -3.4, 1.6));
        }
        Art::CaptureCustom => {
            p.viewfinder(10.4, 8.6);
            for x in [-4.4, 0.0, 4.4] {
                p.disc(x, 0.0, 1.5);
            }
        }
        Art::CaptureScreen => {
            p.viewfinder(10.4, 8.6);
            p.bar(-6.4, -4.6, 12.8, 9.2, 1.9);
        }
        Art::CaptureSelection => p.dashed(-10.0, -8.2, 20.0, 16.4, 3.2),
        Art::RecordCustom => p.record_mark(|p| {
            p.viewfinder(10.4, 8.6);
            for x in [-4.6, -0.4] {
                p.disc(x, -1.0, 1.5);
            }
        }),
        Art::RecordScreen => p.record_mark(|p| {
            p.viewfinder(10.4, 8.6);
            p.bar(-6.4, -4.6, 12.8, 9.2, 1.9);
        }),
        Art::RecordSelection => p.record_mark(|p| p.dashed(-10.0, -8.2, 20.0, 16.4, 3.2)),
        Art::House => {
            p.cut(
                |p| {
                    p.shape(&[(0.0, -8.4), (10.0, 0.0), (-10.0, 0.0)], 1.1);
                    p.bar(-6.8, -1.6, 13.6, 10.8, 1.8);
                },
                |p| p.bar(-2.1, 2.8, 4.2, 8.0, 1.0),
            );
        }
        Art::TileHalves => {
            p.bar(-10.6, -8.0, 9.8, 16.0, 2.2);
            p.faint(|p| p.bar(0.8, -8.0, 9.8, 16.0, 2.2));
        }
        Art::TileLeftQuarters => {
            p.bar(-10.6, -8.0, 9.8, 16.0, 2.2);
            p.faint(|p| {
                p.bar(0.8, -8.0, 9.8, 7.2, 2.0);
                p.bar(0.8, 0.8, 9.8, 7.2, 2.0);
            });
        }
        Art::TileQuarters => {
            p.bar(-10.6, -8.0, 9.8, 7.2, 2.0);
            p.faint(|p| {
                p.bar(0.8, -8.0, 9.8, 7.2, 2.0);
                p.bar(-10.6, 0.8, 9.8, 7.2, 2.0);
                p.bar(0.8, 0.8, 9.8, 7.2, 2.0);
            });
        }
        Art::MissionControl => {
            p.bar(-10.6, -6.6, 11.8, 9.0, 1.9);
            p.bar(3.2, -8.4, 7.4, 6.4, 1.6);
            p.bar(3.2, 0.4, 7.4, 8.0, 1.6);
            p.faint(|p| p.bar(-7.4, 4.6, 8.6, 3.8, 1.3));
        }
        Art::ShowDesktop => {
            p.faint(|p| p.frame(-10.6, -8.2, 21.2, 16.4, 3.4, LINE));
            p.bar(-6.2, 3.2, 12.4, 2.8, 1.0);
            p.line(&[(-3.6, -3.2), (0.0, 0.0), (3.6, -3.2)], 1.7);
        }
        Art::HideDock => {
            p.faint(|p| p.frame(-10.6, -8.2, 21.2, 16.4, 3.4, LINE));
            p.line(&[(0.0, -5.0), (0.0, 1.6)], 1.7);
            p.line(&[(-2.8, -1.0), (0.0, 1.8), (2.8, -1.0)], 1.7);
            p.bar(-6.0, 4.0, 12.0, 1.8, 0.9);
        }
        Art::AppWindows => {
            let window = |p: &Pen, x: f64, y: f64| {
                p.frame(x, y, 14.6, 11.4, 2.6, 1.7);
                p.bar(x, y, 14.6, 3.6, 1.8);
            };
            p.cut(|p| window(p, -10.4, -8.4), |p| p.bar(-5.8, -4.6, 18.0, 15.0, 3.6));
            window(&p, -4.2, -3.0);
        }
        Art::Note => {
            p.cut(
                |p| p.frame(-8.6, -8.8, 16.0, 17.6, 3.4, LINE),
                |p| p.line(&[(-0.2, 4.4), (10.4, -7.0)], 5.6),
            );
            p.shape(&[(0.0, 2.4), (8.3, -6.6), (10.2, -4.8), (1.9, 4.2), (-0.8, 5.0)], 0.4);
            for (y, w) in [(-4.4, 6.0), (-0.6, 4.0)] {
                p.line(&[(-5.2, y), (-5.2 + w, y)], 1.5);
            }
        }
        Art::Waveform => {
            for (i, h) in [3.0, 9.0, 16.0, 6.6, 12.4, 18.0, 8.6, 3.4].into_iter().enumerate() {
                let x = -10.0 + i as f64 * 2.86;
                p.line(&[(x, -h / 2.0), (x, h / 2.0)], 1.6);
            }
        }
        Art::Alarm => {
            p.ring(0.0, 1.0, 8.0, LINE);
            p.line(&[(0.0, -3.8), (0.0, 1.4), (3.4, 3.2)], 1.7);
            for s in [-1.0, 1.0] {
                p.line(&[(6.4 * s, -9.4), (9.6 * s, -6.6)], 2.3);
                p.line(&[(5.6 * s, 7.4), (7.4 * s, 9.6)], 1.7);
            }
        }
        Art::Stopwatch => {
            p.ring(0.0, 1.6, 8.2, LINE);
            p.line(&[(0.0, 1.6), (0.0, -3.0)], 1.8);
            p.line(&[(-2.4, -9.8), (2.4, -9.8)], 2.0);
            p.line(&[(0.0, -9.6), (0.0, -7.0)], 1.8);
            p.line(&[(6.4, -5.6), (7.8, -7.0)], 1.9);
        }
        Art::Timer => {
            p.arc(0.0, 0.0, 9.6, -FRAC_PI_2, FRAC_PI_2 * 2.52);
            p.stroke(LINE);
            p.line(&[(0.0, -9.6), (0.0, -6.0)], LINE);
            p.disc(0.0, 0.0, 1.9);
            p.line(&[(0.0, 0.0), (-4.6, -4.6)], 1.9);
        }
        Art::MusicNote => {
            p.disc(-5.6, 6.0, 3.3);
            p.disc(5.0, 4.2, 3.3);
            p.line(&[(-3.2, 5.6), (-3.2, -6.0), (7.4, -8.0), (7.4, 3.6)], 1.8);
            p.shape(&[(-3.2, -6.0), (7.4, -8.0), (7.4, -5.4), (-3.2, -3.4)], 0.5);
        }
        Art::KeyboardLight => {
            p.line(&[(-7.6, 7.0), (7.6, 7.0)], 2.0);
            p.arc(0.0, 2.6, 3.8, PI, TAU);
            cr.close_path();
            p.fill();
            for i in 0..5 {
                let a = PI + PI * f64::from(i) / 4.0;
                p.line(&[(a.cos() * 6.4, 2.4 + a.sin() * 6.4), (a.cos() * 9.0, 2.4 + a.sin() * 9.0)], 1.6);
            }
        }
        Art::Calculator => {
            p.frame(-7.6, -9.8, 15.2, 19.6, 3.4, LINE);
            p.bar(-4.7, -6.8, 9.4, 3.6, 1.0);
            for row in 0..3 {
                for col in 0..3 {
                    p.disc(-3.7 + f64::from(col) * 3.7, 0.0 + f64::from(row) * 3.3, 1.05);
                }
            }
        }
        Art::Printer => {
            p.frame(-5.4, -9.4, 10.8, 5.4, 1.2, 1.7);
            p.cut(|p| p.bar(-10.2, -4.2, 20.4, 10.2, 2.6), |p| p.bar(-6.3, 1.2, 12.6, 9.0, 1.4));
            p.frame(-4.9, 2.6, 9.8, 6.6, 1.0, 1.6);
        }
        Art::Accessibility => {
            p.ring(0.0, 0.0, 10.0, LINE);
            p.figure();
        }
        Art::SpokenShortcut => {
            p.bubble();
            for (x, h) in [(-4.8, 3.4), (-1.6, 7.0), (1.6, 4.6), (4.8, 2.4)] {
                p.line(&[(x, -1.6 - h / 2.0), (x, -1.6 + h / 2.0)], 1.6);
            }
        }
        Art::SpeechBubble => {
            p.bubble();
            p.line(&[(-5.6, -3.6), (5.6, -3.6)], 1.6);
            p.line(&[(-5.6, 0.4), (2.2, 0.4)], 1.6);
        }
        Art::BackgroundWaves => {
            for (y, faint) in [(-5.6, true), (0.0, false), (5.6, true)] {
                let wave = |p: &Pen| {
                    p.cr.move_to(-10.0, y + 1.6);
                    for i in 0..2 {
                        let x = -10.0 + f64::from(i) * 10.0;
                        p.cr.curve_to(x + 3.0, y - 4.6, x + 4.6, y - 2.6, x + 5.0, y);
                        p.cr.curve_to(x + 5.6, y + 3.4, x + 7.6, y + 4.4, x + 10.0, y + 1.6);
                    }
                    p.stroke(1.9);
                };
                if faint {
                    p.faint(wave);
                } else {
                    wave(&p);
                }
            }
        }
        Art::Ear => {
            cr.move_to(-6.4, -2.2);
            cr.curve_to(-6.4, -12.2, 7.6, -12.0, 7.4, -2.6);
            cr.curve_to(7.2, 2.0, 2.8, 2.6, 2.4, 6.0);
            cr.curve_to(1.9, 11.2, -5.2, 10.8, -5.4, 5.8);
            p.stroke(1.9);
            cr.move_to(-2.9, -2.4);
            cr.curve_to(-2.8, -7.0, 3.8, -7.0, 3.7, -2.6);
            cr.curve_to(3.6, -0.2, 0.6, 0.0, -0.4, 2.2);
            p.stroke(1.7);
        }
        Art::Captions => {
            p.frame(-10.6, -7.8, 21.2, 15.6, 3.6, LINE);
            p.line(&[(-6.6, 0.0), (-1.4, 0.0)], 1.7);
            p.line(&[(2.0, 0.0), (6.6, 0.0)], 1.7);
            p.line(&[(-6.6, 3.8), (1.6, 3.8)], 1.7);
            p.line(&[(5.0, 3.8), (6.6, 3.8)], 1.7);
        }
        Art::Keyboard => {
            p.frame(-11.0, -7.0, 22.0, 14.0, 3.2, 1.7);
            p.keys(-4.2, 1.0);
        }
        Art::Microphone => {
            p.bar(-3.4, -10.0, 6.8, 12.6, 3.4);
            p.arc(0.0, -0.8, 6.4, 0.0, PI);
            p.stroke(1.8);
            p.line(&[(0.0, 5.8), (0.0, 9.0)], 1.8);
            p.line(&[(-3.4, 9.4), (3.4, 9.4)], 1.8);
        }
        Art::HeadPointer => {
            p.cut(|p| p.ring(-2.0, -1.4, 8.0, LINE), |p| p.pointer(1.0, 0.0, 1.0));
            p.disc(-4.8, -3.0, 1.2);
            p.disc(0.8, -3.0, 1.2);
            p.pointer(2.6, 1.0, 0.72);
        }
        Art::ScreenKeyboard => {
            p.faint(|p| p.frame(-10.8, -9.0, 21.6, 18.0, 3.6, 1.7));
            p.keys(-0.2, 0.86);
        }
        Art::SlowKeys => {
            p.cut(|p| p.frame(-9.8, -9.4, 16.6, 16.6, 4.0, LINE), |p| p.disc(5.4, 5.0, 6.4));
            p.line(&[(-4.6, 2.6), (-1.4, -5.0), (0.8, 0.0)], 1.7);
            p.ring(5.4, 5.0, 4.4, 1.6);
            p.line(&[(5.4, 2.6), (5.4, 5.2), (7.0, 5.9)], 1.3);
        }
        Art::MouseKeys => {
            p.pointer(-9.0, -9.6, 1.05);
            for (x, y) in [(5.4, -7.4), (5.4, 1.4), (0.9, -3.0), (9.9, -3.0)] {
                p.faint(|p| p.bar(x - 1.9, y - 1.9, 3.8, 3.8, 1.0));
            }
        }
        Art::StickyKeys => {
            p.faint(|p| p.frame(-6.4, -10.0, 16.4, 14.4, 3.6, 1.7));
            p.frame(-10.0, -4.6, 16.4, 14.4, 3.6, LINE);
            p.shape(&[(-1.8, -1.6), (1.8, 2.4), (-0.1, 2.4), (-0.1, 6.0), (-3.5, 6.0), (-3.5, 2.4), (-5.4, 2.4)], 0.3);
        }
        Art::ColorFilters => {
            for i in 0..3 {
                let a = -FRAC_PI_2 + f64::from(i) * TAU / 3.0;
                let (x, y) = (a.cos() * 4.5, 0.8 + a.sin() * 4.5);
                p.faint(|p| p.disc(x, y, 5.5));
                p.ring(x, y, 5.5, 1.5);
            }
        }
        Art::HoverText => {
            p.magnifier();
            p.line(&[(-4.7, -4.8), (1.1, -4.8)], 1.6);
            p.line(&[(-1.8, -4.8), (-1.8, 1.4)], 1.6);
        }
        Art::DimLights => {
            p.cut(
                |p| {
                    p.disc(0.0, 0.0, 4.1);
                    for i in 0..8 {
                        let a = f64::from(i) * TAU / 8.0;
                        p.line(&[(a.cos() * 6.9, a.sin() * 6.9), (a.cos() * 9.4, a.sin() * 9.4)], 1.7);
                    }
                },
                |p| p.line(&[(-9.6, -9.6), (9.6, 9.6)], 4.8),
            );
            p.line(&[(-9.2, -9.2), (9.2, 9.2)], 1.8);
        }
        Art::Contrast => {
            p.ring(0.0, 0.0, 9.6, LINE);
            p.arc(0.0, 0.0, 9.6, -FRAC_PI_2, FRAC_PI_2);
            cr.close_path();
            p.fill();
        }
        Art::HoverTyping => {
            p.bubble();
            p.line(&[(-3.8, -5.2), (3.8, -5.2)], 1.7);
            p.line(&[(0.0, -5.2), (0.0, 2.0)], 1.7);
        }
        Art::SmartInvert | Art::Invert => {
            p.cut(
                |p| {
                    p.frame(-9.2, -9.2, 18.4, 18.4, 4.4, LINE);
                    // La mitad de abajo a la derecha, recortada al marco.
                    let _ = cr.save();
                    p.rect(-9.2, -9.2, 18.4, 18.4, 4.4);
                    cr.clip();
                    p.path(&[(9.2, -9.2), (9.2, 9.2), (-9.2, 9.2)]);
                    cr.close_path();
                    p.fill();
                    let _ = cr.restore();
                },
                |p| {
                    if art == Art::SmartInvert {
                        p.disc(4.0, 4.0, 2.7);
                    }
                },
            );
            if art == Art::SmartInvert {
                p.disc(-4.0, -4.0, 2.7);
            }
        }
        Art::Borders => {
            p.frame(-9.6, -6.4, 19.2, 12.8, 4.0, 2.6);
            p.faint(|p| p.line(&[(-4.4, 0.0), (4.4, 0.0)], 1.9));
        }
        Art::Motion => {
            p.disc(4.4, 0.0, 5.6);
            p.faint(|p| {
                p.arc(-0.6, 0.0, 6.2, FRAC_PI_2 * 1.28, FRAC_PI_2 * 2.72);
                p.stroke(1.8);
                p.arc(-4.4, 0.0, 6.2, FRAC_PI_2 * 1.36, FRAC_PI_2 * 2.64);
                p.stroke(1.6);
            });
        }
        Art::Transparency => {
            p.cut(|p| p.frame(-9.8, -9.8, 13.2, 13.2, 3.4, LINE), |p| p.bar(-5.2, -5.2, 17.0, 17.0, 4.4));
            p.bar(-3.4, -3.4, 13.2, 13.2, 3.4);
        }
        Art::ScreenReader => {
            cr.translate(-4.0, 0.0);
            p.figure();
            cr.translate(4.0, 0.0);
            p.sound_arcs(-0.6, 0.0, &[6.6, 10.4], 0.62, 1.7);
        }
        Art::Zoom => {
            p.magnifier();
            p.line(&[(-5.2, -1.8), (1.6, -1.8)], 1.7);
            p.line(&[(-1.8, -5.2), (-1.8, 1.6)], 1.7);
        }
        Art::Hand => {
            p.bar(-5.6, -0.6, 11.2, 9.8, 3.6);
            for (x, y) in [(-4.5, -6.2), (-1.5, -8.6), (1.5, -8.2), (4.5, -5.8)] {
                p.line(&[(x, y), (x, 3.0)], 2.4);
            }
            p.line(&[(-8.6, 0.6), (-4.6, 5.4)], 2.5);
        }
        Art::Eye => {
            cr.move_to(-10.6, 0.0);
            cr.curve_to(-6.0, -8.6, 6.0, -8.6, 10.6, 0.0);
            cr.curve_to(6.0, 8.6, -6.0, 8.6, -10.6, 0.0);
            p.stroke(LINE);
            p.disc(0.0, 0.0, 3.5);
        }
        Art::Grid => {
            for (x, y) in [(-8.2, -8.2), (1.4, -8.2), (-8.2, 1.4), (1.4, 1.4)] {
                p.bar(x, y, 6.8, 6.8, 2.1);
            }
        }
    }
    let _ = cr.restore();
}
