//! Las cuentas de Canopy: el bloc de varias líneas, cada una con su resultado a la derecha, y lo que
//! necesitan para responder (zona horaria, formato del país y tipos de cambio).

use cairo::{Context as Cairo, FontSlant, FontWeight, Format, ImageSurface};
use malus_de_common::calc::{self, Answer, Context, Rates};
use malus_de_common::i18n::t;
use smithay::input::keyboard::{keysyms, ModifiersState};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::canopy_visual::{path_superellipse_rect, CAPSULE_H, SQUIRCLE_EXPONENT};

const LINE_H: f64 = 38.0;
const FOOTER_H: f64 = 40.0;
/// Líneas que se ven: el bloc nace con sitio para unas cuantas y crece hasta el máximo.
const LINES_SHOWN: (usize, usize) = (4, 10);
const TEXT_LEFT: f64 = 48.0;
const MARGIN: f64 = 24.0;
const FONT_SIZE: f64 = 17.5;
const MAX_LINES: usize = 200;
const MAX_LINE_LEN: usize = 200;
const COPIED_FOR: Duration = Duration::from_millis(1100);
/// Lo que se espera para volver a pedir los tipos de cambio si han fallado.
const RETRY: Duration = Duration::from_secs(60);

enum News {
    Ready { zone: String, clock_24h: bool, rates: Option<Rates>, old: bool },
    Rates(Option<Rates>),
    Pasted(String),
}

/// Responde a lo escrito y recuerda las respuestas: Canopy las pide varias veces por fotograma.
pub(crate) struct Calculator {
    zone: String,
    home_currency: &'static str,
    decimal_comma: bool,
    clock_24h: bool,
    rates: Option<Rates>,
    /// Lo guardado ya se ha leído, y toca descargarlo otra vez.
    old: bool,
    offline: bool,
    downloading: bool,
    asked_at: Option<Instant>,
    /// Hay a la vista un cambio de moneda. Hasta entonces no se descarga nada.
    wanted: Cell<bool>,
    memo: RefCell<(i64, HashMap<String, Option<Answer>>)>,
    sender: Sender<News>,
    news: Receiver<News>,
    version: u64,
}

impl Calculator {
    pub fn new() -> Self {
        let env = |names: [&str; 3]| {
            names.iter().find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty())).unwrap_or_default()
        };
        let (sender, news) = channel();
        Self {
            zone: String::new(),
            home_currency: calc::currency_of_locale(&env(["LC_ALL", "LC_MONETARY", "LANG"])),
            decimal_comma: calc::decimal_comma_of_locale(&env(["LC_ALL", "LC_NUMERIC", "LANG"])),
            clock_24h: true,
            rates: None,
            old: false,
            offline: false,
            downloading: false,
            asked_at: None,
            wanted: Cell::new(false),
            memo: RefCell::default(),
            sender,
            news,
            version: 0,
        }
    }

    /// Lee en otro hilo la zona, el formato de la hora y los tipos de cambio guardados.
    pub fn prepare(&mut self) {
        self.wanted.set(false);
        self.spawn(|| {
            let (rates, old) = Rates::load();
            let zone = std::env::var("TZ").ok().filter(|zone| zone.contains('/')).or_else(|| {
                let link = std::fs::read_link("/etc/localtime").ok()?;
                Some(link.to_str()?.split_once("zoneinfo/")?.1.to_string())
            });
            let zone = zone.map(|zone| zone.trim_start_matches(':').to_string()).unwrap_or_default();
            let clock_24h = malus_de_common::config::MenuBarConfig::load().clock_24h;
            Some(News::Ready { zone, clock_24h, rates, old })
        });
    }

    /// Lo que haya en el portapapeles, por [`Self::poll`].
    pub fn paste(&self) {
        self.spawn(|| {
            let out = Command::new("wl-paste")
                .args(["--no-newline", "--type", "text"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()?;
            Some(News::Pasted(String::from_utf8_lossy(&out.stdout).into_owned()))
        });
    }

    fn spawn(&self, work: impl FnOnce() -> Option<News> + Send + 'static) {
        let sender = self.sender.clone();
        let spawned = std::thread::Builder::new().name("malus-canopy-calc".into()).spawn(move || {
            if let Some(news) = work() {
                let _ = sender.send(news);
            }
        });
        if let Err(err) = spawned {
            tracing::warn!("⚠️ [Canopy] No se pudo iniciar el hilo de cálculo: {err}");
        }
    }

    /// Recoge lo que haya llegado, sin esperar, y pide los tipos de cambio si hacen falta. Devuelve lo
    /// que se haya pegado.
    pub fn poll(&mut self) -> Option<String> {
        let mut pasted = None;
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Ready { zone, clock_24h, rates, old } => {
                    self.zone = zone;
                    self.clock_24h = clock_24h;
                    self.rates = rates.or(self.rates.take());
                    self.old = old;
                }
                News::Rates(rates) => {
                    self.downloading = false;
                    self.offline = rates.is_none();
                    self.old = rates.is_none();
                    self.rates = rates.or(self.rates.take());
                }
                News::Pasted(text) => {
                    pasted = Some(text);
                    continue;
                }
            }
            self.version += 1;
            self.memo.borrow_mut().1.clear();
        }
        let due = self.asked_at.is_none_or(|at| at.elapsed() >= RETRY);
        if self.wanted.get() && self.old && !self.downloading && due {
            self.downloading = true;
            self.asked_at = Some(Instant::now());
            self.spawn(|| Some(News::Rates(Rates::download())));
        }
        pasted
    }

    /// Cambia cuando puede haber cambiado alguna respuesta.
    pub fn version(&self) -> u64 {
        self.version.wrapping_mul(31).wrapping_add(now() as u64 / 60)
    }

    pub fn answer(&self, text: &str) -> Option<Answer> {
        let now = now();
        let mut memo = self.memo.borrow_mut();
        // «Hora en Tokio» cambia cada minuto.
        if memo.0 != now / 60 || memo.1.len() > 512 {
            *memo = (now / 60, HashMap::new());
        }
        if let Some(known) = memo.1.get(text) {
            return known.clone();
        }
        let mut answer = calc::answer(
            text,
            &Context {
                now,
                local_zone: &self.zone,
                offset: &zone_offset,
                rates: self.rates.as_ref(),
                home_currency: self.home_currency,
                decimal_comma: self.decimal_comma,
                clock_24h: self.clock_24h,
            },
        );
        if let Some(answer) = answer.as_mut().filter(|answer| answer.uses_rates) {
            self.wanted.set(true);
            if self.offline && answer.text.is_empty() && self.rates.is_none() {
                answer.detail = t("compositor.canopy.calc_offline").to_string();
            }
        }
        memo.1.insert(text.to_string(), answer.clone());
        answer
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn zone_offset(id: &str, at: i64) -> Option<i32> {
    // GLib da UTC a la que no conoce.
    if id.is_empty() || !std::path::Path::new("/usr/share/zoneinfo").join(id).is_file() {
        return None;
    }
    let zone = glib::TimeZone::new(Some(id));
    Some(zone.offset(zone.find_interval(glib::TimeType::Universal, at)))
}

/// Colores del texto, según el tema.
#[derive(Clone, Copy)]
pub(crate) struct Ink {
    pub main: [f64; 3],
    pub muted: [f64; 3],
    pub dark: bool,
    pub alpha: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Spot {
    /// El resultado de una línea.
    Answer(usize),
    Clear,
}

/// Lo que tiene que hacer Canopy tras una tecla o un clic.
#[derive(Debug, PartialEq)]
pub(crate) enum Task {
    None,
    Copy(String),
    Paste,
}

/// Varias líneas de texto con cursor. Se queda en memoria mientras dure la sesión: no se guarda en disco.
pub(crate) struct Notepad {
    lines: Vec<String>,
    row: usize,
    /// En caracteres.
    col: usize,
    scroll: f64,
    hovered: Option<Spot>,
    copied: Option<(usize, Instant)>,
    /// Lo que se ha corrido la línea del cursor por no caber.
    shift: Cell<f64>,
    /// Dónde ha quedado cada cosa que se puede pulsar en el último dibujo, respecto a la tarjeta.
    spots: RefCell<Vec<(Spot, [f64; 4])>>,
}

impl Default for Notepad {
    fn default() -> Self {
        Self {
            lines: vec![String::new()],
            row: 0,
            col: 0,
            scroll: 0.0,
            hovered: None,
            copied: None,
            shift: Cell::new(0.0),
            spots: RefCell::default(),
        }
    }
}

impl Notepad {
    fn is_blank(&self) -> bool {
        self.lines.iter().all(|line| line.trim().is_empty())
    }

    fn shown(&self) -> usize {
        self.lines.len().clamp(LINES_SHOWN.0, LINES_SHOWN.1)
    }

    pub fn height(&self) -> f64 {
        CAPSULE_H + (self.shown() - 1) as f64 * LINE_H + FOOTER_H
    }

    /// Lo que se ve, para saber si hay que volver a dibujar.
    pub fn signature(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        self.lines.hash(&mut hasher);
        (self.row, self.col, self.scroll as i64, self.hovered, self.just_copied()).hash(&mut hasher);
        hasher.finish()
    }

    fn just_copied(&self) -> Option<usize> {
        self.copied.filter(|(_, at)| at.elapsed() < COPIED_FOR).map(|(row, _)| row)
    }

    /// Añade una línea ya escrita y deja el cursor en la siguiente.
    pub fn append(&mut self, line: &str) {
        self.row = self.lines.len() - 1;
        self.col = self.lines[self.row].chars().count();
        if self.col > 0 {
            self.newline();
        }
        self.insert(line);
        self.newline();
    }

    pub fn insert(&mut self, text: &str) {
        for ch in text.chars() {
            match ch {
                '\n' => self.newline(),
                '\t' => self.push(' '),
                _ if ch.is_control() => {}
                _ => self.push(ch),
            }
        }
        self.follow();
    }

    fn push(&mut self, ch: char) {
        if self.line_len() < MAX_LINE_LEN {
            let at = self.byte();
            self.lines[self.row].insert(at, ch);
            self.col += 1;
        }
    }

    fn newline(&mut self) {
        if self.lines.len() < MAX_LINES {
            let at = self.byte();
            let rest = self.lines[self.row].split_off(at);
            self.row += 1;
            self.lines.insert(self.row, rest);
            self.col = 0;
        }
        self.follow();
    }

    fn line_len(&self) -> usize {
        self.lines[self.row].chars().count()
    }

    fn byte(&self) -> usize {
        byte_at(&self.lines[self.row], self.col)
    }

    fn follow(&mut self) {
        let top = self.row as f64 * LINE_H;
        let span = (self.shown() - 1) as f64 * LINE_H;
        self.scroll = self.scroll.clamp((top - span).max(0.0), top);
    }

    pub fn scroll_by(&mut self, delta: f64) {
        let max = (self.lines.len() - self.shown().min(self.lines.len())) as f64 * LINE_H;
        self.scroll = (self.scroll + delta).clamp(0.0, max);
    }

    fn backspace(&mut self) {
        if self.col > 0 {
            self.col -= 1;
            let at = self.byte();
            self.lines[self.row].remove(at);
        } else if self.row > 0 {
            let rest = self.lines.remove(self.row);
            self.row -= 1;
            self.col = self.line_len();
            self.lines[self.row].push_str(&rest);
        }
    }

    pub fn key(&mut self, raw: u32, modifiers: ModifiersState, calc: &Calculator) -> Task {
        let command = modifiers.logo || modifiers.ctrl;
        match raw {
            keysyms::KEY_c | keysyms::KEY_C if command => return self.copy(self.row, calc),
            keysyms::KEY_v | keysyms::KEY_V if command => return Task::Paste,
            keysyms::KEY_Return | keysyms::KEY_KP_Enter => self.newline(),
            keysyms::KEY_BackSpace if command => {
                let at = self.byte();
                self.lines[self.row].drain(..at);
                self.col = 0;
            }
            keysyms::KEY_BackSpace => self.backspace(),
            keysyms::KEY_Delete => {
                if self.col < self.line_len() {
                    self.col += 1;
                    self.backspace();
                } else if self.row + 1 < self.lines.len() {
                    self.row += 1;
                    self.col = 0;
                    self.backspace();
                }
            }
            keysyms::KEY_Home => self.col = 0,
            keysyms::KEY_Left if command => self.col = 0,
            keysyms::KEY_End => self.col = self.line_len(),
            keysyms::KEY_Right if command => self.col = self.line_len(),
            keysyms::KEY_Left if self.col > 0 => self.col -= 1,
            keysyms::KEY_Left if self.row > 0 => {
                self.row -= 1;
                self.col = self.line_len();
            }
            keysyms::KEY_Right if self.col < self.line_len() => self.col += 1,
            keysyms::KEY_Right if self.row + 1 < self.lines.len() => {
                self.row += 1;
                self.col = 0;
            }
            keysyms::KEY_Up if self.row > 0 => {
                self.row -= 1;
                self.col = self.col.min(self.line_len());
            }
            keysyms::KEY_Up => self.col = 0,
            keysyms::KEY_Down if self.row + 1 < self.lines.len() => {
                self.row += 1;
                self.col = self.col.min(self.line_len());
            }
            keysyms::KEY_Down => self.col = self.line_len(),
            _ => return Task::None,
        }
        self.follow();
        Task::None
    }

    fn copy(&mut self, row: usize, calc: &Calculator) -> Task {
        let answer = self.lines.get(row).and_then(|line| calc.answer(line)).filter(|a| !a.text.is_empty());
        let Some(answer) = answer else { return Task::None };
        self.copied = Some((row, Instant::now()));
        Task::Copy(answer.copy)
    }

    fn spot(&self, x: f64, y: f64) -> Option<Spot> {
        self.spots
            .borrow()
            .iter()
            .find(|(_, [left, top, w, h])| (*left..left + w).contains(&x) && (*top..top + h).contains(&y))
            .map(|(spot, _)| *spot)
    }

    /// `x`, `y` son respecto a la tarjeta.
    pub fn hover(&mut self, at: Option<(f64, f64)>) {
        self.hovered = at.and_then(|(x, y)| self.spot(x, y));
    }

    pub fn click(&mut self, x: f64, y: f64, calc: &Calculator) -> Task {
        match self.spot(x, y) {
            Some(Spot::Answer(row)) => return self.copy(row, calc),
            Some(Spot::Clear) => *self = Self::default(),
            None if y < self.height() - FOOTER_H => {
                let row = ((y - (CAPSULE_H - LINE_H) * 0.5 + self.scroll) / LINE_H).floor().max(0.0) as usize;
                let row = row.min(self.lines.len() - 1);
                let shift = if row == self.row { self.shift.get() } else { 0.0 };
                self.row = row;
                self.col = column_at(&self.lines[row], x - TEXT_LEFT + shift);
            }
            None => {}
        }
        Task::None
    }

    /// Dibuja el bloc en una tarjeta de `w` × `h` que empieza en el origen, ya recortada a su forma.
    pub fn draw(&self, ctx: &Cairo, w: f64, h: f64, calc: &Calculator, ink: Ink) {
        let mut spots = Vec::new();
        let blank = self.is_blank();
        let copied = self.just_copied();
        let bottom = h - FOOTER_H;

        ctx.save().ok();
        ctx.rectangle(0.0, 6.0, w, (bottom - 6.0).max(0.0));
        ctx.clip();
        let center = |row: usize| CAPSULE_H * 0.5 + row as f64 * LINE_H - self.scroll;
        draw_equals(ctx, 27.0, center(0), ink);
        if blank {
            // De muestra, hasta que se escriba algo.
            font(ctx, FontWeight::Normal, FONT_SIZE);
            set(ctx, ink.muted, 0.5 * ink.alpha);
            for (row, example) in t("compositor.canopy.calc_examples").split('|').enumerate() {
                ctx.move_to(TEXT_LEFT, center(row) + 6.0);
                let _ = ctx.show_text(example);
            }
        }
        for (row, line) in self.lines.iter().enumerate() {
            let cy = center(row);
            if cy < -LINE_H || cy > bottom + LINE_H {
                continue;
            }
            let mut right = w - MARGIN;
            if let Some(answer) = calc.answer(line) {
                let spot = Spot::Answer(row);
                let label = (copied == Some(row)).then(|| t("compositor.canopy.calc_copied"));
                let left = draw_answer(ctx, right, cy, &answer, label, self.hovered == Some(spot), ink);
                if !answer.text.is_empty() {
                    spots.push((spot, [left - 10.0, cy - LINE_H * 0.5, right - left + 20.0, LINE_H]));
                }
                right = left - 20.0;
            }
            self.draw_line(ctx, row, cy, right, ink);
        }
        ctx.restore().ok();

        let cy = h - FOOTER_H * 0.5;
        let mut right = w - MARGIN;
        font(ctx, FontWeight::Normal, 12.0);
        if !blank {
            let label = t("compositor.canopy.calc_clear");
            let left = right - advance(ctx, label);
            let spot = Spot::Clear;
            set(ctx, ink.muted, if self.hovered == Some(spot) { 1.0 } else { 0.8 } * ink.alpha);
            ctx.move_to(left, cy + 4.0);
            let _ = ctx.show_text(label);
            spots.push((spot, [left - 10.0, h - FOOTER_H, right - left + 20.0, FOOTER_H]));
            right = left - 16.0;
        }
        let detail = calc.answer(&self.lines[self.row]).map(|answer| answer.detail).filter(|d| !d.is_empty());
        let hint = if blank { "compositor.canopy.calc_hint" } else { "compositor.canopy.calc_hint_copy" };
        draw_note(ctx, detail.as_deref().unwrap_or(t(hint)), TEXT_LEFT, cy, right, ink);
        *self.spots.borrow_mut() = spots;
    }

    /// El texto de una línea hasta `right`, con el cursor si es la suya.
    fn draw_line(&self, ctx: &Cairo, row: usize, cy: f64, right: f64, ink: Ink) {
        let line = &self.lines[row];
        font(ctx, FontWeight::Normal, FONT_SIZE);
        let caret = (row == self.row).then(|| advance(ctx, &line[..byte_at(line, self.col)]));
        // Si no cabe, se corre lo justo para que se vea el cursor.
        let shift = caret.map_or(0.0, |caret| (caret + 4.0 - (right - TEXT_LEFT)).max(0.0));
        ctx.save().ok();
        ctx.rectangle(TEXT_LEFT - 2.0, cy - LINE_H * 0.5, (right - TEXT_LEFT + 2.0).max(0.0), LINE_H);
        ctx.clip();
        set(ctx, ink.main, 0.96 * ink.alpha);
        ctx.move_to(TEXT_LEFT - shift, cy + 6.0);
        let _ = ctx.show_text(line);
        if let Some(caret) = caret {
            self.shift.set(shift);
            draw_caret(ctx, TEXT_LEFT - shift + caret, cy, ink.alpha);
        }
        ctx.restore().ok();
    }
}

fn byte_at(line: &str, col: usize) -> usize {
    line.char_indices().nth(col).map_or(line.len(), |(at, _)| at)
}

/// La posición del cursor más cercana a `x`.
fn column_at(line: &str, x: f64) -> usize {
    let Ok(ctx) = ImageSurface::create(Format::ARgb32, 1, 1).and_then(|surface| Cairo::new(&surface)) else {
        return line.chars().count();
    };
    font(&ctx, FontWeight::Normal, FONT_SIZE);
    let distance = |col: &usize| (advance(&ctx, &line[..byte_at(line, *col)]) - x).abs();
    (0..=line.chars().count())
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .unwrap_or(0)
}

fn font(ctx: &Cairo, weight: FontWeight, size: f64) {
    ctx.select_font_face("Inter", FontSlant::Normal, weight);
    ctx.set_font_size(size);
}

pub(crate) fn set(ctx: &Cairo, [r, g, b]: [f64; 3], alpha: f64) {
    ctx.set_source_rgba(r, g, b, alpha);
}

pub(crate) fn advance(ctx: &Cairo, text: &str) -> f64 {
    ctx.text_extents(text).map_or(0.0, |ext| ext.x_advance())
}

fn draw_caret(ctx: &Cairo, x: f64, cy: f64, alpha: f64) {
    let (red, green, blue) = malus_de_common::config::load_accent_color();
    ctx.set_source_rgba(red, green, blue, 0.92 * alpha);
    ctx.set_line_width(2.0);
    ctx.move_to(x + 1.0, cy - 10.0);
    ctx.line_to(x + 1.0, cy + 10.0);
    let _ = ctx.stroke();
}

/// El «=» que ocupa el sitio de la lupa.
pub(crate) fn draw_equals(ctx: &Cairo, cx: f64, cy: f64, ink: Ink) {
    set(ctx, ink.muted, 0.92 * ink.alpha);
    ctx.set_line_width(1.9);
    ctx.set_line_cap(cairo::LineCap::Round);
    for dy in [-3.2, 3.2] {
        ctx.move_to(cx - 6.5, cy + dy);
        ctx.line_to(cx + 6.5, cy + dy);
    }
    let _ = ctx.stroke();
    ctx.set_line_cap(cairo::LineCap::Butt);
}

/// Una respuesta que acaba en `right`; devuelve dónde empieza. `label` ocupa su sitio si la hay.
pub(crate) fn draw_answer(
    ctx: &Cairo,
    right: f64,
    cy: f64,
    answer: &Answer,
    label: Option<&str>,
    hovered: bool,
    ink: Ink,
) -> f64 {
    font(ctx, FontWeight::Bold, FONT_SIZE);
    let text = match answer.text.as_str() {
        "" if answer.detail == t("compositor.canopy.calc_loading_rates") => "…",
        "" => "—",
        text => text,
    };
    let left = right - advance(ctx, text);
    if hovered && !answer.text.is_empty() {
        path_superellipse_rect(ctx, left - 10.0, cy - 14.0, right - left + 20.0, 28.0, 9.0, SQUIRCLE_EXPONENT);
        set(ctx, ink.main, if ink.dark { 0.12 } else { 0.08 } * ink.alpha);
        let _ = ctx.fill();
    }
    if let Some(label) = label {
        font(ctx, FontWeight::Normal, FONT_SIZE - 2.0);
        set(ctx, ink.muted, 0.95 * ink.alpha);
        ctx.move_to(right - advance(ctx, label), cy + 6.0);
        let _ = ctx.show_text(label);
    } else {
        set(ctx, ink.main, 0.96 * ink.alpha);
        ctx.move_to(left, cy + 6.0);
        let _ = ctx.show_text(text);
    }
    left
}

/// Texto pequeño del pie, que no pasa de `right`.
pub(crate) fn draw_note(ctx: &Cairo, text: &str, x: f64, cy: f64, right: f64, ink: Ink) {
    ctx.save().ok();
    ctx.rectangle(x, cy - 12.0, (right - x).max(0.0), 24.0);
    ctx.clip();
    font(ctx, FontWeight::Normal, 12.0);
    set(ctx, ink.muted, 0.82 * ink.alpha);
    ctx.move_to(x, cy + 4.0);
    let _ = ctx.show_text(text);
    ctx.restore().ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(text: &str) -> Notepad {
        let mut pad = Notepad::default();
        pad.insert(text);
        pad
    }

    fn press(pad: &mut Notepad, calc: &Calculator, keys: &[u32]) {
        for key in keys {
            assert_eq!(pad.key(*key, ModifiersState::default(), calc), Task::None);
        }
    }

    #[test]
    fn it_edits_several_lines() {
        let calc = Calculator::new();
        let mut pad = pad("2 + 3\n4 * añ");
        assert_eq!((pad.row, pad.col), (1, 6));
        press(&mut pad, &calc, &[keysyms::KEY_BackSpace, keysyms::KEY_BackSpace]);
        pad.insert("5");
        assert_eq!(pad.lines, ["2 + 3", "4 * 5"]);

        press(&mut pad, &calc, &[keysyms::KEY_Up, keysyms::KEY_Home, keysyms::KEY_Delete]);
        pad.insert("7");
        assert_eq!(pad.lines[0], "7 + 3");
        // Unir y volver a partir
        press(&mut pad, &calc, &[keysyms::KEY_End, keysyms::KEY_Delete]);
        assert_eq!(pad.lines, ["7 + 34 * 5"]);
        press(&mut pad, &calc, &[keysyms::KEY_Return]);
        assert_eq!((pad.lines.len(), pad.row, pad.col), (2, 1, 0));
    }

    #[test]
    fn it_copies_the_result_of_the_line() {
        let calc = Calculator::new();
        let mut pad = pad("2 + 3\nhola");
        let command = ModifiersState { logo: true, ..Default::default() };
        assert_eq!(pad.key(keysyms::KEY_c, command, &calc), Task::None);
        pad.row = 0;
        assert_eq!(pad.key(keysyms::KEY_c, command, &calc), Task::Copy("5".into()));
        assert_eq!(pad.just_copied(), Some(0));
        assert_eq!(pad.key(keysyms::KEY_v, command, &calc), Task::Paste);
    }

    #[test]
    fn a_sum_from_the_search_goes_on_below() {
        let mut pad = Notepad::default();
        pad.append("1 + 1");
        pad.append("2 + 2");
        assert_eq!(pad.lines, ["1 + 1", "2 + 2", ""]);
        assert_eq!((pad.row, pad.col), (2, 0));
    }

    #[test]
    fn it_grows_and_then_scrolls() {
        let mut pad = Notepad::default();
        let empty = pad.height();
        pad.insert("1\n2\n3\n4");
        assert_eq!(pad.height(), empty);
        pad.insert(&"\n5".repeat(20));
        let full = CAPSULE_H + (LINES_SHOWN.1 - 1) as f64 * LINE_H + FOOTER_H;
        assert_eq!(pad.height(), full);
        assert_eq!(pad.scroll, (24 - LINES_SHOWN.1) as f64 * LINE_H);
        pad.scroll_by(-1e4);
        assert_eq!(pad.scroll, 0.0);
        pad.insert("6");
        assert!(pad.scroll > 0.0);
        pad.insert(&"7".repeat(MAX_LINE_LEN * 2));
        assert_eq!(pad.line_len(), MAX_LINE_LEN);
    }

    #[test]
    fn clicking_finds_the_answer_the_text_and_the_clear_button() {
        let calc = Calculator::new();
        let mut pad = pad("2 + 3\n4 * 5");
        let surface = ImageSurface::create(Format::ARgb32, 650, 300).unwrap();
        let ctx = Cairo::new(&surface).unwrap();
        let ink = Ink { main: [0.0; 3], muted: [0.0; 3], dark: false, alpha: 1.0 };
        let h = pad.height();
        pad.draw(&ctx, 650.0, h, &calc, ink);
        assert_eq!(pad.click(650.0 - MARGIN - 4.0, CAPSULE_H * 0.5 + LINE_H, &calc), Task::Copy("20".into()));
        assert_eq!(pad.click(TEXT_LEFT, CAPSULE_H * 0.5, &calc), Task::None);
        assert_eq!((pad.row, pad.col), (0, 0));
        pad.click(TEXT_LEFT + 200.0, CAPSULE_H * 0.5 + LINE_H, &calc);
        assert_eq!((pad.row, pad.col), (1, 5));
        pad.click(650.0 - MARGIN - 4.0, h - 10.0, &calc);
        assert!(pad.is_blank());
    }

    #[test]
    fn zones_come_from_the_system() {
        // 1 de julio y 29 de diciembre de 2026
        assert_eq!(zone_offset("Europe/Madrid", 1_782_928_800), Some(7200));
        assert_eq!(zone_offset("Europe/Madrid", 1_798_567_200), Some(3600));
        assert_eq!(zone_offset("No/Existe", 0), None);
        assert_eq!(zone_offset("", 0), None);
    }
}
