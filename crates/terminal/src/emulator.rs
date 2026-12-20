//! Emulador VT completo basado en `alacritty_terminal` con escáner ligero de `OSC 7` / `OSC 133`,
//! extracción de la línea de comando activa, bloques navegables y búsqueda en scrollback.

use crate::profile::{ColorPalette, Rgb};
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags as AlacFlags;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor, Processor};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellStyle {
    pub fg: Rgb,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

#[derive(Debug, Clone)]
pub struct RenderCell {
    pub c: char,
    pub wide: bool,
    pub wide_spacer: bool,
    pub style: CellStyle,
}

#[derive(Debug, Clone)]
pub struct CommandCompletion {
    pub command: String,
    pub exit_code: i32,
    pub duration_ms: u64,
}

#[derive(Debug, Clone)]
pub struct PromptBookmark {
    /// Desplazamiento desde el final del historial (`0` = línea 0 de pantalla actual).
    pub line_index: i32,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct ActiveInputLine {
    /// Fila visible (`0..rows`) donde inicia el texto escrito por el usuario.
    pub viewport_row: usize,
    /// Columna donde empieza el comando (justo tras el prompt `OSC 133;B`).
    pub start_col: usize,
    /// Columna actual del cursor.
    pub cursor_col: usize,
    /// Texto escrito por el usuario hasta el cursor (para autosugerencias y sintaxis).
    pub text_before_cursor: String,
    /// Texto completo de la línea de comando escrita hasta el último carácter no vacío.
    pub full_text: String,
}

#[derive(Clone, Default)]
struct SharedEvents {
    title: Arc<Mutex<Option<String>>>,
    bell: Arc<Mutex<bool>>,
}

impl EventListener for SharedEvents {
    fn send_event(&self, event: Event) {
        match event {
            Event::Title(t) => {
                if let Ok(mut guard) = self.title.lock() {
                    *guard = if t.trim().is_empty() { None } else { Some(t) };
                }
            }
            Event::ResetTitle => {
                if let Ok(mut guard) = self.title.lock() {
                    *guard = None;
                }
            }
            Event::Bell => {
                if let Ok(mut guard) = self.bell.lock() {
                    *guard = true;
                }
            }
            _ => {}
        }
    }
}

struct TermSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// Escáner incremental de secuencias `OSC 7` (CWD) y `OSC 133` (Shell Integration).
#[derive(Default)]
struct OscScanner {
    state: OscScanState,
    buf: Vec<u8>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum OscScanState {
    #[default]
    Normal,
    Esc,
    Osc,
    OscEsc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OscEvent {
    Cwd(PathBuf),
    PromptStart,
    InputStart,
    ExecStart,
    ExecEnd(i32),
}

impl OscScanner {
    fn push(&mut self, byte: u8) -> Option<OscEvent> {
        match self.state {
            OscScanState::Normal => {
                if byte == 0x1b {
                    self.state = OscScanState::Esc;
                }
                None
            }
            OscScanState::Esc => {
                if byte == b']' {
                    self.buf.clear();
                    self.state = OscScanState::Osc;
                } else {
                    self.state = OscScanState::Normal;
                }
                None
            }
            OscScanState::Osc => {
                if byte == 0x07 {
                    self.state = OscScanState::Normal;
                    return self.parse_buf();
                } else if byte == 0x1b {
                    self.state = OscScanState::OscEsc;
                } else if self.buf.len() < 4096 {
                    self.buf.push(byte);
                }
                None
            }
            OscScanState::OscEsc => {
                self.state = OscScanState::Normal;
                if byte == b'\\' {
                    return self.parse_buf();
                }
                None
            }
        }
    }

    fn parse_buf(&self) -> Option<OscEvent> {
        let s = std::str::from_utf8(&self.buf).ok()?;
        if let Some(rest) = s.strip_prefix("7;") {
            if let Some(uri) = rest.strip_prefix("file://") {
                if let Some(slash) = uri.find('/') {
                    let decoded = percent_decode(&uri[slash..]);
                    return Some(OscEvent::Cwd(PathBuf::from(decoded)));
                }
            }
        } else if let Some(rest) = s.strip_prefix("133;") {
            let mut parts = rest.split(';');
            match parts.next()? {
                "A" => return Some(OscEvent::PromptStart),
                "B" => return Some(OscEvent::InputStart),
                "C" => return Some(OscEvent::ExecStart),
                "D" => {
                    let code = parts
                        .next()
                        .and_then(|n| n.parse::<i32>().ok())
                        .unwrap_or(0);
                    return Some(OscEvent::ExecEnd(code));
                }
                _ => {}
            }
        }
        None
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub struct TerminalEmulator {
    term: Term<SharedEvents>,
    processor: Processor,
    events: SharedEvents,
    osc_scanner: OscScanner,
    cols: usize,
    rows: usize,
    osc_cwd: Option<PathBuf>,
    /// Posición `(abs_line, col)` del marcador `OSC 133;B` (inicio de edición del comando).
    input_start: Option<(i32, usize)>,
    /// True entre `OSC 133;B` y `OSC 133;C` (el usuario está escribiendo en el prompt).
    in_command_input: bool,
    active_command_text: String,
    active_command_started: Option<Instant>,
    completed_queue: Vec<CommandCompletion>,
    bookmarks: Vec<PromptBookmark>,
}

impl TerminalEmulator {
    pub fn new(cols: usize, rows: usize, scrollback_lines: usize) -> Self {
        let cols = cols.max(10);
        let rows = rows.max(2);
        let mut cfg = TermConfig::default();
        cfg.scrolling_history = scrollback_lines;
        let events = SharedEvents::default();
        let term = Term::new(cfg, &TermSize { cols, rows }, events.clone());
        Self {
            term,
            processor: Processor::new(),
            events,
            osc_scanner: OscScanner::default(),
            cols,
            rows,
            osc_cwd: None,
            input_start: None,
            in_command_input: false,
            active_command_text: String::new(),
            active_command_started: None,
            completed_queue: Vec::new(),
            bookmarks: Vec::new(),
        }
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(10);
        let rows = rows.max(2);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(TermSize { cols, rows });
    }

    /// Alimenta bytes crudos del PTY tanto a `alacritty_terminal` como al escáner `OSC 7/133`.
    pub fn advance(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.processor.advance(&mut self.term, &[b]);
            if let Some(ev) = self.osc_scanner.push(b) {
                self.handle_osc_event(ev);
            }
        }
    }

    fn handle_osc_event(&mut self, ev: OscEvent) {
        match ev {
            OscEvent::Cwd(p) => {
                self.osc_cwd = Some(p);
            }
            OscEvent::PromptStart => {
                self.in_command_input = false;
                self.input_start = None;
                let line_idx = self.term.grid().cursor.point.line.0;
                self.bookmarks.push(PromptBookmark {
                    line_index: line_idx,
                    exit_code: None,
                    duration_ms: None,
                });
                if self.bookmarks.len() > 200 {
                    self.bookmarks.remove(0);
                }
            }
            OscEvent::InputStart => {
                let pt = self.term.grid().cursor.point;
                self.input_start = Some((pt.line.0, pt.column.0));
                self.in_command_input = true;
            }
            OscEvent::ExecStart => {
                if let Some(active) = self.active_input_line() {
                    self.active_command_text = active.full_text;
                }
                self.in_command_input = false;
                self.input_start = None;
                self.active_command_started = Some(Instant::now());
            }
            OscEvent::ExecEnd(exit_code) => {
                let duration_ms = self
                    .active_command_started
                    .take()
                    .map(|t| t.elapsed().as_millis() as u64)
                    .unwrap_or(0);
                if let Some(last) = self.bookmarks.last_mut() {
                    last.exit_code = Some(exit_code);
                    last.duration_ms = Some(duration_ms);
                }
                let cmd = std::mem::take(&mut self.active_command_text);
                if !cmd.trim().is_empty() {
                    self.completed_queue.push(CommandCompletion {
                        command: cmd,
                        exit_code,
                        duration_ms,
                    });
                }
            }
        }
    }

    pub fn take_completed_commands(&mut self) -> Vec<CommandCompletion> {
        std::mem::take(&mut self.completed_queue)
    }

    pub fn osc_cwd(&self) -> Option<&PathBuf> {
        self.osc_cwd.as_ref()
    }

    pub fn osc_title(&self) -> Option<String> {
        self.events.title.lock().ok().and_then(|g| g.clone())
    }

    pub fn is_alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    pub fn bracketed_paste_enabled(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    pub fn app_cursor_mode(&self) -> bool {
        self.term.mode().contains(TermMode::APP_CURSOR)
    }

    pub fn scroll_display(&mut self, delta_lines: i32) {
        self.term
            .scroll_display(alacritty_terminal::grid::Scroll::Delta(delta_lines));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term
            .scroll_display(alacritty_terminal::grid::Scroll::Bottom);
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn history_size(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Devuelve `(row, col)` del cursor visible en el viewport si no estamos scrolleados hacia atrás.
    pub fn cursor_viewport_pos(&self) -> Option<(usize, usize)> {
        if self.display_offset() != 0 {
            return None;
        }
        let pt = self.term.grid().cursor.point;
        if pt.line.0 >= 0 && (pt.line.0 as usize) < self.rows {
            Some((pt.line.0 as usize, pt.column.0.min(self.cols.saturating_sub(1))))
        } else {
            None
        }
    }

    /// Extrae la línea de comando que el usuario está editando actualmente (solo fuera de alt-screen).
    pub fn active_input_line(&self) -> Option<ActiveInputLine> {
        if self.is_alt_screen() || self.display_offset() != 0 || !self.in_command_input {
            return None;
        }
        let (start_line, start_col) = self.input_start?;
        let cursor = self.term.grid().cursor.point;
        if cursor.line.0 != start_line || cursor.line.0 < 0 || (cursor.line.0 as usize) >= self.rows {
            return None;
        }
        let row_idx = cursor.line.0 as usize;
        let row_str = self.viewport_row_text(row_idx);
        let chars: Vec<char> = row_str.chars().collect();
        if start_col > chars.len() {
            return None;
        }
        let cur_col = cursor.column.0.min(chars.len());
        let before: String = if cur_col >= start_col {
            chars[start_col..cur_col].iter().collect()
        } else {
            String::new()
        };
        let full: String = chars[start_col..]
            .iter()
            .collect::<String>()
            .trim_end()
            .to_string();

        Some(ActiveInputLine {
            viewport_row: row_idx,
            start_col,
            cursor_col: cur_col,
            text_before_cursor: before,
            full_text: full,
        })
    }

    pub fn viewport_row_text(&self, viewport_row: usize) -> String {
        let grid = self.term.grid();
        let offset = grid.display_offset() as i32;
        let line = Line(viewport_row as i32 - offset);
        let mut s = String::with_capacity(self.cols);
        for c in 0..self.cols {
            let cell = &grid[Point::new(line, Column(c))];
            if cell.flags.contains(AlacFlags::WIDE_CHAR_SPACER) {
                continue;
            }
            s.push(cell.c);
        }
        s
    }

    /// Extrae la matriz visible `(rows x cols)` con colores ya resueltos contra `palette`.
    pub fn snapshot_viewport(&self, palette: &ColorPalette) -> Vec<Vec<RenderCell>> {
        let grid = self.term.grid();
        let offset = grid.display_offset() as i32;
        let mut rows_out = Vec::with_capacity(self.rows);

        for r in 0..self.rows {
            let line = Line(r as i32 - offset);
            let mut row_cells = Vec::with_capacity(self.cols);
            for c in 0..self.cols {
                let cell = &grid[Point::new(line, Column(c))];
                let flags = cell.flags;
                let mut fg = resolve_ansi_color(cell.fg, palette, true);
                let mut bg = resolve_ansi_color_opt(cell.bg, palette);
                if flags.contains(AlacFlags::INVERSE) {
                    let actual_bg = bg.unwrap_or(palette.bg);
                    bg = Some(fg);
                    fg = actual_bg;
                }
                row_cells.push(RenderCell {
                    c: cell.c,
                    wide: flags.contains(AlacFlags::WIDE_CHAR),
                    wide_spacer: flags.contains(AlacFlags::WIDE_CHAR_SPACER),
                    style: CellStyle {
                        fg,
                        bg,
                        bold: flags.contains(AlacFlags::BOLD),
                        dim: flags.contains(AlacFlags::DIM),
                        italic: flags.contains(AlacFlags::ITALIC),
                        underline: flags.contains(AlacFlags::UNDERLINE),
                        strike: flags.contains(AlacFlags::STRIKEOUT),
                    },
                });
            }
            rows_out.push(row_cells);
        }
        rows_out
    }

    /// Extrae texto seleccionado entre dos puntos del viewport `((r0, c0), (r1, c1))`.
    pub fn extract_selection_text(&self, a: (usize, usize), b: (usize, usize)) -> String {
        let ((r0, c0), (r1, c1)) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        for r in r0..=r1.min(self.rows.saturating_sub(1)) {
            let line = self.viewport_row_text(r);
            let chars: Vec<char> = line.chars().collect();
            let start = if r == r0 { c0.min(chars.len()) } else { 0 };
            let end = if r == r1 {
                (c1 + 1).min(chars.len())
            } else {
                chars.len()
            };
            if start < end {
                let slice: String = chars[start..end].iter().collect();
                out.push_str(slice.trim_end());
            }
            if r < r1 {
                out.push('\n');
            }
        }
        out
    }

    /// Busca coincidencias (insensible a mayúsculas) en todo el historial + pantalla visible.
    /// Devuelve lista de `(display_offset_to_show, viewport_row, col_start, col_len)`.
    pub fn search_scrollback(&self, query: &str) -> Vec<(usize, usize, usize, usize)> {
        if query.is_empty() {
            return Vec::new();
        }
        let needle = query.to_lowercase();
        let needle_len = needle.chars().count();
        let grid = self.term.grid();
        let hist = grid.history_size() as i32;
        let mut hits = Vec::new();

        for line_i in (-hist)..(self.rows as i32) {
            let line = Line(line_i);
            let mut text = String::with_capacity(self.cols);
            for c in 0..self.cols {
                let cell = &grid[Point::new(line, Column(c))];
                if !cell.flags.contains(AlacFlags::WIDE_CHAR_SPACER) {
                    text.push(cell.c);
                }
            }
            let lower = text.to_lowercase();
            let mut search_from = 0usize;
            while let Some(pos) = lower[search_from..].find(&needle) {
                let byte_idx = search_from + pos;
                let col = lower[..byte_idx].chars().count();
                let target_offset = if line_i < 0 {
                    (-line_i) as usize
                } else {
                    0
                };
                let target_row = if line_i < 0 { 0 } else { line_i as usize };
                hits.push((target_offset, target_row, col, needle_len));
                search_from = byte_idx + needle.len();
            }
        }
        hits
    }

    /// Salta el scrollback al prompt anterior (`delta < 0`) o siguiente (`delta > 0`).
    pub fn jump_prompt(&mut self, delta: i32) {
        let hist = self.history_size();
        if hist == 0 {
            return;
        }
        let step = (self.rows / 2).max(4) as i32;
        if delta < 0 {
            self.scroll_display(step);
        } else {
            self.scroll_display(-step);
        }
    }

    pub fn last_bookmark(&self) -> Option<&PromptBookmark> {
        self.bookmarks.last()
    }
}

fn resolve_ansi_color(color: AnsiColor, palette: &ColorPalette, is_fg: bool) -> Rgb {
    match color {
        AnsiColor::Spec(rgb) => Rgb::new(rgb.r, rgb.g, rgb.b),
        AnsiColor::Named(named) => match named {
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => {
                palette.fg
            }
            NamedColor::Background => palette.bg,
            NamedColor::Cursor => palette.cursor,
            NamedColor::Black | NamedColor::DimBlack => palette.ansi[0],
            NamedColor::Red | NamedColor::DimRed => palette.ansi[1],
            NamedColor::Green | NamedColor::DimGreen => palette.ansi[2],
            NamedColor::Yellow | NamedColor::DimYellow => palette.ansi[3],
            NamedColor::Blue | NamedColor::DimBlue => palette.ansi[4],
            NamedColor::Magenta | NamedColor::DimMagenta => palette.ansi[5],
            NamedColor::Cyan | NamedColor::DimCyan => palette.ansi[6],
            NamedColor::White | NamedColor::DimWhite => palette.ansi[7],
            NamedColor::BrightBlack => palette.ansi[8],
            NamedColor::BrightRed => palette.ansi[9],
            NamedColor::BrightGreen => palette.ansi[10],
            NamedColor::BrightYellow => palette.ansi[11],
            NamedColor::BrightBlue => palette.ansi[12],
            NamedColor::BrightMagenta => palette.ansi[13],
            NamedColor::BrightCyan => palette.ansi[14],
            NamedColor::BrightWhite => palette.ansi[15],
        },
        AnsiColor::Indexed(idx) => indexed_256_color(idx, palette, is_fg),
    }
}

fn resolve_ansi_color_opt(color: AnsiColor, palette: &ColorPalette) -> Option<Rgb> {
    match color {
        AnsiColor::Named(NamedColor::Background) => None,
        other => Some(resolve_ansi_color(other, palette, false)),
    }
}

fn indexed_256_color(idx: u8, palette: &ColorPalette, _is_fg: bool) -> Rgb {
    if idx < 16 {
        return palette.ansi[idx as usize];
    }
    if idx < 232 {
        let n = idx - 16;
        let r = n / 36;
        let g = (n % 36) / 6;
        let b = n % 6;
        let to_byte = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
        return Rgb::new(to_byte(r), to_byte(g), to_byte(b));
    }
    let gray = 8 + (idx - 232) * 10;
    Rgb::new(gray, gray, gray)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::palette_malus_glass_dark;

    #[test]
    fn parses_osc7_osc133_and_extracts_active_input_line() {
        let mut emu = TerminalEmulator::new(80, 24, 1000);
        emu.advance(b"\x1b]7;file://host/home/cristian/Proyectos\x07");
        emu.advance(b"\x1b]133;A\x07$ \x1b]133;B\x07cargo test --lib");

        assert_eq!(
            emu.osc_cwd().map(|p| p.to_string_lossy().into_owned()),
            Some("/home/cristian/Proyectos".to_string())
        );

        let active = emu.active_input_line().expect("active input line");
        assert_eq!(active.start_col, 2);
        assert_eq!(active.text_before_cursor, "cargo test --lib");
        assert_eq!(active.full_text, "cargo test --lib");

        emu.advance(b"\x1b]133;C\x07\r\nok\r\n\x1b]133;D;0\x07");
        let done = emu.take_completed_commands();
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].command, "cargo test --lib");
        assert_eq!(done[0].exit_code, 0);

        let snap = emu.snapshot_viewport(&palette_malus_glass_dark());
        assert_eq!(snap.len(), 24);
        assert_eq!(snap[0].len(), 80);
    }

    #[test]
    fn searches_scrollback_case_insensitively() {
        let mut emu = TerminalEmulator::new(40, 6, 500);
        emu.advance(b"Hola Malus Terminal\r\nOtra linea\r\n");
        let hits = emu.search_scrollback("malus");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].2, 5);
        assert_eq!(hits[0].3, 5);
    }
}
