//! La respuesta del asistente en Canopy: lo que se ha preguntado, lo que contesta según llega, y seguir
//! preguntando. Aquí no hay claves ni conexiones: de eso se encarga `malus-de-assistant`.

use cairo::{Context as Cairo, FontSlant, FontWeight, Format, ImageSurface};
use malus_de_common::assistant::{self, Ask, Failure, Reply, Running, Service, Turn, MAX_QUESTION};
use malus_de_common::i18n::{t, tf};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use crate::canopy_notepad::{advance, draw_note, set, Ink};
use crate::canopy_visual::{path_superellipse_rect, CAPSULE_H, CONTENT_W, SQUIRCLE_EXPONENT};

const FOOTER_H: f64 = 40.0;
const TOP: f64 = CAPSULE_H + 14.0;
const TEXT_LEFT: f64 = 48.0;
const MARGIN: f64 = 24.0;
const LINE_H: f64 = 21.0;
/// Entre un párrafo y otro, entre los elementos de una lista y entre una pregunta y la siguiente.
const PARAGRAPH_GAP: f64 = 7.0;
const ITEM_GAP: f64 = 2.0;
const TURN_GAP: f64 = 16.0;
const FONT_SIZE: f64 = 14.5;
const BULLET: &str = "•  ";
const MAX_VIEW: f64 = 330.0;
/// Lo hablado antes que se manda con cada pregunta.
const REMEMBERED: usize = 6;
/// Por si no parase nunca.
const MAX_ANSWER: usize = 64 * 1024;
const COPIED_FOR: Duration = Duration::from_millis(1100);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Spot {
    Copy,
    Stop,
    Usage,
}

/// Lo que tiene que hacer Canopy tras un clic.
#[derive(Debug, PartialEq)]
pub(crate) enum Click {
    None,
    Copy(String),
    Open(&'static str),
}

struct Exchange {
    question: String,
    answer: String,
    /// Por qué no hay respuesta, o por qué no está entera.
    note: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Style {
    Question,
    Text,
    Code,
    Note,
}

struct Line {
    style: Style,
    /// Hasta el centro de la línea, desde el principio del texto.
    y: f64,
    text: String,
}

/// El texto repartido en líneas. Solo se rehace cuando cambia.
#[derive(Default)]
struct Layout {
    version: u64,
    lines: Vec<Line>,
    height: f64,
    /// Dónde empieza la última pregunta.
    last: f64,
}

pub(crate) struct Assistant {
    service: Service,
    exchanges: Vec<Exchange>,
    running: Option<(Running, Receiver<Reply>)>,
    asked_at: Instant,
    /// Lo que se ha bajado a mano. Hasta entonces, la última pregunta arriba.
    scroll: Option<f64>,
    hovered: Option<Spot>,
    copied: Option<Instant>,
    version: u64,
    layout: RefCell<Layout>,
    /// Dónde ha quedado cada botón en el último dibujo, respecto a la tarjeta.
    spots: RefCell<Vec<(Spot, [f64; 4])>>,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            service: Service::default(),
            exchanges: Vec::new(),
            running: None,
            asked_at: Instant::now(),
            scroll: None,
            hovered: None,
            copied: None,
            version: 1,
            layout: RefCell::default(),
            spots: RefCell::default(),
        }
    }
}

impl Assistant {
    pub fn ask(&mut self, service: Service, model: &str, question: &str) {
        let question: String = question.trim().chars().take(MAX_QUESTION).collect();
        if question.is_empty() || self.is_running() {
            return;
        }
        let before = self.answered().map(|one| Turn { question: one.question.clone(), answer: one.answer.clone() }).collect();
        let ask = Ask { service, model: model.to_string(), before, question: question.clone(), system: None };
        self.begin(service, question);
        match start(ask) {
            Ok(running) => self.running = Some(running),
            Err(err) => self.take(Reply::Failed(Failure::other(err.to_string()))),
        }
    }

    /// Las últimas que tienen respuesta, de la más antigua a la más reciente.
    fn answered(&self) -> impl Iterator<Item = &Exchange> {
        let all: Vec<_> = self.exchanges.iter().filter(|one| !one.answer.is_empty()).collect();
        let skip = all.len().saturating_sub(REMEMBERED);
        all.into_iter().skip(skip)
    }

    fn begin(&mut self, service: Service, question: String) {
        self.service = service;
        self.exchanges.push(Exchange { question, answer: String::new(), note: None });
        self.asked_at = Instant::now();
        self.scroll = None;
        self.copied = None;
        self.version += 1;
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Deja de esperar la respuesta. `false` si no se esperaba ninguna.
    pub fn stop(&mut self) -> bool {
        let stopped = self.running.take().is_some();
        if let Some(last) = self.exchanges.last_mut().filter(|_| stopped) {
            last.note = Some(t("assistant.stopped").to_string());
            self.version += 1;
        }
        stopped
    }

    /// Olvida la conversación. No se guarda en ningún sitio.
    pub fn clear(&mut self) {
        let version = self.version + 1;
        *self = Self { version, ..Self::default() };
    }

    /// Recoge lo que haya llegado, sin esperar.
    pub fn poll(&mut self) -> bool {
        let before = self.version;
        while let Some((_, replies)) = &self.running {
            match replies.try_recv() {
                Ok(reply) => self.take(reply),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.take(Reply::Failed(Failure::other(""))),
            }
        }
        self.version != before
    }

    fn take(&mut self, reply: Reply) {
        let Some(last) = self.exchanges.last_mut() else { return };
        self.version += 1;
        match reply {
            Reply::Text(text) => {
                let clean = text.chars().filter(|ch| *ch == '\n' || !ch.is_control());
                last.answer.extend(clean);
                if last.answer.len() < MAX_ANSWER {
                    return;
                }
                last.note = Some(t("assistant.cut").to_string());
            }
            Reply::Done { cut } => last.note = cut.then(|| t("assistant.cut").to_string()),
            Reply::Failed(failure) => last.note = Some(failure.message(self.service)),
        }
        self.running = None;
    }

    /// La última respuesta, para el portapapeles.
    pub fn copy(&mut self) -> Option<String> {
        let answer = self.exchanges.last()?.answer.trim();
        let answer = (!answer.is_empty()).then(|| answer.to_string())?;
        self.copied = Some(Instant::now());
        Some(answer)
    }

    fn just_copied(&self) -> bool {
        self.copied.is_some_and(|at| at.elapsed() < COPIED_FOR)
    }

    /// Todavía no ha contestado nada.
    fn is_waiting(&self) -> bool {
        self.is_running() && self.exchanges.last().is_some_and(|last| last.answer.trim().is_empty())
    }

    /// Lo que se ve, para saber si hay que volver a dibujar.
    pub fn signature(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        let pulse = if self.is_waiting() { self.asked_at.elapsed().as_millis() / 50 } else { 0 };
        (self.version, pulse, self.hovered, self.just_copied(), self.scroll.map(|at| at as i64)).hash(&mut hasher);
        hasher.finish()
    }

    fn view(&self) -> f64 {
        self.lay_out();
        self.layout.borrow().height.clamp(LINE_H * 3.0, MAX_VIEW)
    }

    pub fn height(&self) -> f64 {
        TOP + self.view() + FOOTER_H
    }

    fn scroll_at(&self) -> f64 {
        let view = self.view();
        let layout = self.layout.borrow();
        self.scroll.unwrap_or(layout.last).clamp(0.0, (layout.height - view).max(0.0))
    }

    pub fn scroll_by(&mut self, delta: f64) {
        self.scroll = Some(self.scroll_at() + delta);
        self.scroll = Some(self.scroll_at());
    }

    pub fn page(&mut self, pages: f64) {
        self.scroll_by(pages * (self.view() - LINE_H));
    }

    fn lay_out(&self) {
        let mut layout = self.layout.borrow_mut();
        if layout.version == self.version {
            return;
        }
        let Ok(ctx) = ImageSurface::create(Format::ARgb32, 1, 1).and_then(|surface| Cairo::new(&surface)) else { return };
        let mut new = Layout { version: self.version, ..Layout::default() };
        let mut y = 0.0;
        for (at, one) in self.exchanges.iter().enumerate() {
            if at > 0 {
                y += TURN_GAP;
            }
            new.last = y;
            let mut paragraphs = vec![(Style::Question, one.question.clone())];
            paragraphs.extend(tidy(&one.answer));
            paragraphs.extend(one.note.clone().map(|note| (Style::Note, note)));
            let mut above: Option<(Style, bool)> = None;
            for (style, text) in paragraphs {
                // Un bloque de código y una lista van juntos.
                let listed = text.starts_with(BULLET);
                y += match above {
                    None => 0.0,
                    Some((Style::Code, _)) if style == Style::Code => 0.0,
                    Some((_, true)) if listed => ITEM_GAP,
                    Some(_) => PARAGRAPH_GAP,
                };
                above = Some((style, listed));
                font(&ctx, style);
                for text in wrap(&text, CONTENT_W - TEXT_LEFT - MARGIN, |text| advance(&ctx, text)) {
                    new.lines.push(Line { style, y: y + LINE_H * 0.5, text });
                    y += LINE_H;
                }
            }
            if at + 1 == self.exchanges.len() && self.is_waiting() {
                y += PARAGRAPH_GAP + LINE_H;
            }
        }
        new.height = y;
        *layout = new;
    }

    pub fn hover(&mut self, at: Option<(f64, f64)>) {
        self.hovered = at.and_then(|(x, y)| self.spot(x, y));
    }

    fn spot(&self, x: f64, y: f64) -> Option<Spot> {
        let inside = |[left, top, w, h]: [f64; 4]| x >= left && x <= left + w && y >= top && y <= top + h;
        self.spots.borrow().iter().find(|(_, area)| inside(*area)).map(|(spot, _)| *spot)
    }

    pub fn click(&mut self, x: f64, y: f64) -> Click {
        match self.spot(x, y) {
            Some(Spot::Copy) => self.copy().map_or(Click::None, Click::Copy),
            Some(Spot::Stop) => {
                self.stop();
                Click::None
            }
            Some(Spot::Usage) => self.service.page().map_or(Click::None, Click::Open),
            None => Click::None,
        }
    }

    /// Dibuja la conversación y el pie en una tarjeta de `w` × `h` que empieza en el origen, ya recortada.
    pub fn draw(&self, ctx: &Cairo, w: f64, h: f64, ink: Ink) {
        let scroll = self.scroll_at();
        let bottom = h - FOOTER_H;
        set(ctx, ink.main, if ink.dark { 0.09 } else { 0.08 } * ink.alpha);
        ctx.set_line_width(1.0);
        ctx.move_to(18.0, CAPSULE_H);
        ctx.line_to(w - 18.0, CAPSULE_H);
        let _ = ctx.stroke();

        ctx.save().ok();
        ctx.rectangle(0.0, CAPSULE_H + 1.0, w, (bottom - CAPSULE_H - 1.0).max(0.0));
        ctx.clip();
        let layout = self.layout.borrow();
        for line in &layout.lines {
            let cy = TOP + line.y - scroll;
            if cy < CAPSULE_H - LINE_H || cy > bottom + LINE_H {
                continue;
            }
            font(ctx, line.style);
            match line.style {
                Style::Question | Style::Note => set(ctx, ink.muted, 0.95 * ink.alpha),
                Style::Text | Style::Code => set(ctx, ink.main, 0.96 * ink.alpha),
            }
            ctx.move_to(TEXT_LEFT, cy + 5.0);
            let _ = ctx.show_text(&line.text);
        }
        if self.is_waiting() {
            let cy = TOP + layout.height - LINE_H * 0.5 - scroll;
            let time = if crate::state::is_reduced_motion() { 0.0 } else { self.asked_at.elapsed().as_secs_f64() };
            for dot in 0..3 {
                let pulse = 0.5 + 0.5 * (time * 5.0 - dot as f64 * 0.9).sin();
                ctx.new_sub_path();
                ctx.arc(TEXT_LEFT + 4.0 + dot as f64 * 11.0, cy, 3.0, 0.0, std::f64::consts::TAU);
                set(ctx, ink.muted, (0.35 + 0.55 * pulse) * ink.alpha);
                let _ = ctx.fill();
            }
        }
        ctx.restore().ok();
        self.draw_footer(ctx, w, h, ink);
    }

    fn draw_footer(&self, ctx: &Cairo, w: f64, h: f64, ink: Ink) {
        let mut spots = Vec::new();
        let cy = h - FOOTER_H * 0.5;
        let mut right = w - MARGIN + 10.0;
        let mut button = |spot: Spot, label: &str| {
            small(ctx);
            let left = right - advance(ctx, label) - 20.0;
            let hovered = self.hovered == Some(spot);
            path_superellipse_rect(ctx, left, cy - 12.0, right - left, 24.0, 8.0, SQUIRCLE_EXPONENT);
            set(ctx, ink.main, if hovered { 0.13 } else { 0.06 } * ink.alpha);
            let _ = ctx.fill();
            set(ctx, ink.main, 0.9 * ink.alpha);
            ctx.move_to(left + 10.0, cy + 4.0);
            let _ = ctx.show_text(label);
            spots.push((spot, [left, cy - 12.0, right - left, 24.0]));
            right = left - 8.0;
        };
        if self.is_running() {
            button(Spot::Stop, t("assistant.stop"));
        } else if self.exchanges.last().is_some_and(|last| !last.answer.trim().is_empty()) {
            button(Spot::Copy, t(if self.just_copied() { "assistant.copied" } else { "assistant.copy" }));
        }
        // OpenAI pide que se pueda ver lo gastado desde donde se usa el plan.
        if self.service == Service::Chatgpt {
            button(Spot::Usage, t("assistant.usage"));
        }
        let plan = matches!(self.service, Service::Claude | Service::Chatgpt);
        let caution = if plan { "assistant.caution_plan" } else { "assistant.caution" };
        draw_note(ctx, &tf(caution, &[("service", self.service.name())]), TEXT_LEFT, cy, right - 8.0, ink);
        *self.spots.borrow_mut() = spots;
    }
}

/// Inicia el programa. Escribirle y leerlo se hace en otro hilo.
fn start(ask: Ask) -> std::io::Result<(Running, Receiver<Reply>)> {
    let (running, mut stdin, stdout) = assistant::spawn(&["ask"])?;
    let (sender, replies) = channel();
    std::thread::Builder::new().name("malus-canopy-ask".into()).spawn(move || {
        let _ = stdin.write_all(serde_json::to_string(&ask).unwrap_or_default().as_bytes());
        drop(stdin);
        read(BufReader::new(stdout), &sender);
    })?;
    Ok((running, replies))
}

fn read(output: impl BufRead, sender: &Sender<Reply>) {
    for line in output.lines().map_while(Result::ok) {
        let Ok(reply) = serde_json::from_str::<Reply>(&line) else { continue };
        if sender.send(reply).is_err() {
            break;
        }
    }
}

/// Los párrafos de una respuesta. Se pide sin Markdown, pero a veces se escapa algo: aquí se quita.
fn tidy(answer: &str) -> Vec<(Style, String)> {
    let mut code = false;
    let mut out = Vec::new();
    for line in answer.lines() {
        if line.trim_start().starts_with("```") {
            code = !code;
        } else if code {
            out.push((Style::Code, line.to_string()));
        } else if !line.trim().is_empty() {
            let trimmed = line.trim();
            let title = trimmed.trim_start_matches('#');
            let text = if title.len() < trimmed.len() && title.starts_with(' ') { title.trim_start() } else { trimmed };
            let item = text.strip_prefix("- ").or(text.strip_prefix("* "));
            let text = item.map_or_else(|| text.to_string(), |item| format!("{BULLET}{item}"));
            out.push((Style::Text, text.replace("**", "").replace('`', "")));
        }
    }
    out
}

/// Reparte `text` en líneas de `width` como mucho, por las palabras si se puede.
fn wrap(text: &str, width: f64, measure: impl Fn(&str) -> f64) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_inclusive(' ') {
        // El espacio del final puede salirse: no se ve.
        if !line.is_empty() && measure(&format!("{line}{}", word.trim_end())) > width {
            lines.push(std::mem::take(&mut line));
        }
        if line.is_empty() && measure(word.trim_end()) > width {
            for ch in word.chars() {
                line.push(ch);
                if line.chars().count() > 1 && measure(line.trim_end()) > width {
                    line.pop();
                    lines.push(std::mem::replace(&mut line, ch.to_string()));
                }
            }
        } else {
            line.push_str(word);
        }
    }
    lines.push(line);
    lines
}

fn font(ctx: &Cairo, style: Style) {
    let (family, slant, weight, size) = match style {
        Style::Question => ("Inter", FontSlant::Normal, FontWeight::Bold, 13.0),
        Style::Text => ("Inter", FontSlant::Normal, FontWeight::Normal, FONT_SIZE),
        Style::Code => ("monospace", FontSlant::Normal, FontWeight::Normal, 13.0),
        Style::Note => ("Inter", FontSlant::Normal, FontWeight::Normal, 13.0),
    };
    ctx.select_font_face(family, slant, weight);
    ctx.set_font_size(size);
}

fn small(ctx: &Cairo) {
    ctx.select_font_face("Inter", FontSlant::Normal, FontWeight::Normal);
    ctx.set_font_size(12.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use malus_de_common::assistant::Problem;

    fn asked(question: &str) -> Assistant {
        let mut assistant = Assistant::default();
        assistant.begin(Service::Gemini, question.into());
        assistant
    }

    #[test]
    fn the_answer_grows_and_can_be_copied() {
        let mut assistant = asked("¿Qué es un squircle?");
        let empty = assistant.height();
        assistant.take(Reply::Text("Una forma\0 entre ".into()));
        assistant.take(Reply::Text("cuadrado y círculo.\n".repeat(8)));
        assert!(assistant.height() > empty);
        assistant.take(Reply::Done { cut: false });
        let copied = assistant.copy().unwrap();
        assert!(copied.starts_with("Una forma entre cuadrado"), "sin lo que rompería el dibujo");
        assert!(assistant.exchanges[0].note.is_none());
        assistant.take(Reply::Text("largo\n".repeat(200)));
        assert_eq!(assistant.height(), TOP + MAX_VIEW + FOOTER_H, "hasta un máximo");
    }

    #[test]
    fn it_remembers_only_what_was_answered() {
        let mut assistant = asked("una");
        assistant.take(Reply::Text("1".into()));
        assistant.begin(Service::Gemini, "dos".into());
        assistant.take(Reply::Failed(Problem::Offline.into()));
        assert!(assistant.exchanges[1].note.as_ref().unwrap().contains("Gemini"));
        assistant.begin(Service::Gemini, "tres".into());
        assert_eq!(assistant.answered().map(|one| one.question.as_str()).collect::<Vec<_>>(), ["una"]);
        assistant.clear();
        assert!(assistant.exchanges.is_empty() && assistant.copy().is_none());
    }

    #[test]
    fn the_last_question_stays_on_top_until_scrolled() {
        let mut assistant = asked("una");
        assistant.take(Reply::Text("a\n".repeat(30)));
        assert_eq!(assistant.scroll_at(), 0.0);
        assistant.begin(Service::Gemini, "dos".into());
        assistant.take(Reply::Text("b\n".repeat(30)));
        let last = assistant.scroll_at();
        assert!(last > 0.0);
        assert_eq!(last, assistant.layout.borrow().last);
        assistant.scroll_by(-10.0);
        assert_eq!(assistant.scroll_at(), last - 10.0);
        assistant.scroll_by(-1e6);
        assert_eq!(assistant.scroll_at(), 0.0);
    }

    #[test]
    fn leftover_markdown_is_removed() {
        let tidied = tidy("## Pasos\n\n- **Abre** `foo`\n```sh\nls -a  *\n```\n#etiqueta");
        let text = |text: &str| (Style::Text, text.to_string());
        assert_eq!(tidied, [text("Pasos"), text("•  Abre foo"), (Style::Code, "ls -a  *".into()), text("#etiqueta")]);
    }

    #[test]
    fn lines_break_at_words_and_long_words_anywhere() {
        let measure = |text: &str| text.chars().count() as f64;
        assert_eq!(wrap("uno dos tres", 7.0, measure), ["uno dos ", "tres"]);
        assert_eq!(wrap("ñandú abcdefghij", 5.0, measure), ["ñandú ", "abcde", "fghij"]);
        assert_eq!(wrap("", 5.0, measure), [""]);
    }

    #[test]
    fn its_output_is_read_until_the_end() {
        let (sender, replies) = channel();
        let output = "{\"text\":\"hola\"}\nbasura\n{\"done\":{\"cut\":true}}\n";
        read(output.as_bytes(), &sender);
        assert_eq!(replies.try_iter().collect::<Vec<_>>(), [Reply::Text("hola".into()), Reply::Done { cut: true }]);
    }
}
