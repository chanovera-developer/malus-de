use std::collections::VecDeque;
use std::ffi::CString;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::ptr;

const MAX_SCROLLBACK: usize = 3000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermColor {
    DefaultFg,
    DefaultBg,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CellFlags(u8);

impl CellFlags {
    pub const BOLD: u8 = 1 << 0;
    pub const DIM: u8 = 1 << 1;
    pub const ITALIC: u8 = 1 << 2;
    pub const UNDERLINE: u8 = 1 << 3;
    pub const INVERSE: u8 = 1 << 4;
    pub const STRIKE: u8 = 1 << 5;

    pub fn has(self, mask: u8) -> bool {
        (self.0 & mask) != 0
    }

    pub fn set(&mut self, mask: u8) {
        self.0 |= mask;
    }

    pub fn clear(&mut self, mask: u8) {
        self.0 &= !mask;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: TermColor,
    pub bg: TermColor,
    pub flags: CellFlags,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: TermColor::DefaultFg,
            bg: TermColor::DefaultBg,
            flags: CellFlags::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseState {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    CsiParam,
    OscString,
    OscEscape,
    DcsIgnore,
    DcsEscape,
}

#[derive(Debug, Clone, Copy)]
struct SavedCursor {
    row: usize,
    col: usize,
    fg: TermColor,
    bg: TermColor,
    flags: CellFlags,
}

pub struct TerminalGrid {
    pub rows: usize,
    pub cols: usize,
    lines: Vec<Vec<Cell>>,
    scrollback: VecDeque<Vec<Cell>>,
    alt_lines: Option<Vec<Vec<Cell>>>,
    alt_saved_cursor: Option<SavedCursor>,
    pub cursor_row: usize,
    pub cursor_col: usize,
    pub cursor_visible: bool,
    pending_wrap: bool,
    scroll_top: usize,
    scroll_bottom: usize,
    fg: TermColor,
    bg: TermColor,
    flags: CellFlags,
    saved_cursor: Option<SavedCursor>,
    pub app_cursor_keys: bool,
    pub bracketed_paste: bool,
    pub title: Option<String>,
    pub reported_cwd: Option<PathBuf>,
    pub scroll_offset: usize,
    state: ParseState,
    csi_private: bool,
    csi_params: Vec<u16>,
    csi_cur: Option<u16>,
    osc_buf: Vec<u8>,
    utf8_buf: [u8; 4],
    utf8_len: usize,
    utf8_expected: usize,
    pending_replies: Vec<Vec<u8>>,
}

impl TerminalGrid {
    pub fn new(rows: usize, cols: usize) -> Self {
        let rows = rows.max(2);
        let cols = cols.max(10);
        Self {
            rows,
            cols,
            lines: vec![vec![Cell::default(); cols]; rows],
            scrollback: VecDeque::new(),
            alt_lines: None,
            alt_saved_cursor: None,
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: true,
            pending_wrap: false,
            scroll_top: 0,
            scroll_bottom: rows - 1,
            fg: TermColor::DefaultFg,
            bg: TermColor::DefaultBg,
            flags: CellFlags::default(),
            saved_cursor: None,
            app_cursor_keys: false,
            bracketed_paste: false,
            title: None,
            reported_cwd: None,
            scroll_offset: 0,
            state: ParseState::Ground,
            csi_private: false,
            csi_params: Vec::new(),
            csi_cur: None,
            osc_buf: Vec::new(),
            utf8_buf: [0; 4],
            utf8_len: 0,
            utf8_expected: 0,
            pending_replies: Vec::new(),
        }
    }

    pub fn is_alt_screen(&self) -> bool {
        self.alt_lines.is_some()
    }

    pub fn scrollback_len(&self) -> usize {
        if self.is_alt_screen() {
            0
        } else {
            self.scrollback.len()
        }
    }

    pub fn scroll_up(&mut self, delta: usize) {
        if self.is_alt_screen() {
            return;
        }
        self.scroll_offset = (self.scroll_offset + delta).min(self.scrollback.len());
    }

    pub fn scroll_down(&mut self, delta: usize) {
        self.scroll_offset = self.scroll_offset.saturating_sub(delta);
    }

    pub fn reset_scroll(&mut self) {
        self.scroll_offset = 0;
    }

    pub fn clear_scrollback_and_screen(&mut self) {
        self.scrollback.clear();
        self.scroll_offset = 0;
        for row in &mut self.lines {
            for cell in row.iter_mut() {
                *cell = Cell::default();
            }
        }
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.pending_wrap = false;
    }

    pub fn clear_current_line_and_carriage_return(&mut self) {
        if self.cursor_row < self.rows {
            self.lines[self.cursor_row].fill(Cell::default());
        }
        self.cursor_col = 0;
        self.pending_wrap = false;
    }

    pub fn take_replies(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.pending_replies)
    }

    pub fn resize(&mut self, new_rows: usize, new_cols: usize) {
        let new_rows = new_rows.max(2);
        let new_cols = new_cols.max(10);
        if new_rows == self.rows && new_cols == self.cols {
            return;
        }
        for row in &mut self.lines {
            row.resize(new_cols, Cell::default());
        }
        if new_rows > self.rows {
            while self.lines.len() < new_rows {
                self.lines.push(vec![Cell::default(); new_cols]);
            }
        } else if new_rows < self.rows {
            while self.lines.len() > new_rows {
                if self.cursor_row + 1 < self.lines.len() {
                    self.lines.pop();
                } else {
                    let top = self.lines.remove(0);
                    if !self.is_alt_screen() {
                        self.push_scrollback(top);
                    }
                    self.cursor_row = self.cursor_row.saturating_sub(1);
                }
            }
        }
        if let Some(ref mut alt) = self.alt_lines {
            for row in alt.iter_mut() {
                row.resize(new_cols, Cell::default());
            }
            alt.resize(new_rows, vec![Cell::default(); new_cols]);
        }
        self.rows = new_rows;
        self.cols = new_cols;
        self.scroll_top = 0;
        self.scroll_bottom = new_rows - 1;
        self.cursor_row = self.cursor_row.min(new_rows - 1);
        self.cursor_col = self.cursor_col.min(new_cols - 1);
        self.pending_wrap = false;
        self.scroll_offset = self.scroll_offset.min(self.scrollback_len());
    }

    /// Devuelve la fila visible `view_row` (`0..self.rows`) considerando `scroll_offset`.
    pub fn visible_row(&self, view_row: usize) -> Option<&[Cell]> {
        if view_row >= self.rows {
            return None;
        }
        if self.is_alt_screen() || self.scroll_offset == 0 {
            return self.lines.get(view_row).map(|v| v.as_slice());
        }
        let sb_len = self.scrollback.len();
        let total = sb_len + self.rows;
        let top_global = total.saturating_sub(self.rows + self.scroll_offset);
        let idx = top_global + view_row;
        if idx < sb_len {
            self.scrollback.get(idx).map(|v| v.as_slice())
        } else {
            self.lines.get(idx - sb_len).map(|v| v.as_slice())
        }
    }

    /// Extrae texto entre dos coordenadas visibles `(row, col)` (inclusive).
    pub fn extract_text_range(&self, start: (usize, usize), end: (usize, usize)) -> String {
        let (a, b) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let mut out = Vec::new();
        for r in a.0..=b.0.min(self.rows.saturating_sub(1)) {
            let Some(row) = self.visible_row(r) else {
                continue;
            };
            let c0 = if r == a.0 { a.1 } else { 0 };
            let c1 = if r == b.0 {
                b.1.min(row.len().saturating_sub(1))
            } else {
                row.len().saturating_sub(1)
            };
            if c0 > c1 || row.is_empty() {
                out.push(String::new());
                continue;
            }
            let s: String = row[c0..=c1].iter().map(|c| c.ch).collect();
            out.push(s.trim_end_matches(' ').to_string());
        }
        out.join("\n")
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.feed_byte(b);
        }
    }

    fn feed_byte(&mut self, b: u8) {
        if self.state == ParseState::Ground && self.utf8_expected > 0 {
            if (b & 0xC0) == 0x80 {
                self.utf8_buf[self.utf8_len] = b;
                self.utf8_len += 1;
                if self.utf8_len == self.utf8_expected {
                    let buf = self.utf8_buf;
                    let len = self.utf8_len;
                    self.utf8_len = 0;
                    self.utf8_expected = 0;
                    if let Ok(s) = std::str::from_utf8(&buf[..len]) {
                        for ch in s.chars() {
                            self.put_char(ch);
                        }
                    }
                }
                return;
            } else {
                self.utf8_len = 0;
                self.utf8_expected = 0;
            }
        }

        match self.state {
            ParseState::Ground => match b {
                0x1B => self.state = ParseState::Escape,
                0x07 => {} // BEL
                0x08 => {
                    self.pending_wrap = false;
                    self.cursor_col = self.cursor_col.saturating_sub(1);
                }
                0x09 => {
                    self.pending_wrap = false;
                    let next_tab = ((self.cursor_col / 8) + 1) * 8;
                    self.cursor_col = next_tab.min(self.cols - 1);
                }
                0x0A | 0x0B | 0x0C => self.line_feed(),
                0x0D => {
                    self.pending_wrap = false;
                    self.cursor_col = 0;
                }
                0x00..=0x1F | 0x7F => {}
                0x20..=0x7E => self.put_char(b as char),
                0xC2..=0xDF => {
                    self.utf8_buf[0] = b;
                    self.utf8_len = 1;
                    self.utf8_expected = 2;
                }
                0xE0..=0xEF => {
                    self.utf8_buf[0] = b;
                    self.utf8_len = 1;
                    self.utf8_expected = 3;
                }
                0xF0..=0xF4 => {
                    self.utf8_buf[0] = b;
                    self.utf8_len = 1;
                    self.utf8_expected = 4;
                }
                _ => {}
            },
            ParseState::Escape => match b {
                b'[' => {
                    self.state = ParseState::CsiEntry;
                    self.csi_private = false;
                    self.csi_params.clear();
                    self.csi_cur = None;
                }
                b']' => {
                    self.state = ParseState::OscString;
                    self.osc_buf.clear();
                }
                b'P' | b'^' | b'_' => {
                    self.state = ParseState::DcsIgnore;
                }
                b'(' | b')' | b'*' | b'+' | b'#' => {
                    self.state = ParseState::EscapeIntermediate;
                }
                b'7' => {
                    self.saved_cursor = Some(self.snapshot_cursor());
                    self.state = ParseState::Ground;
                }
                b'8' => {
                    if let Some(sc) = self.saved_cursor {
                        self.restore_cursor(sc);
                    }
                    self.state = ParseState::Ground;
                }
                b'M' => {
                    self.reverse_index();
                    self.state = ParseState::Ground;
                }
                b'D' => {
                    self.line_feed();
                    self.state = ParseState::Ground;
                }
                b'E' => {
                    self.cursor_col = 0;
                    self.line_feed();
                    self.state = ParseState::Ground;
                }
                b'c' => {
                    self.full_reset();
                    self.state = ParseState::Ground;
                }
                _ => {
                    self.state = ParseState::Ground;
                }
            },
            ParseState::EscapeIntermediate => {
                self.state = ParseState::Ground;
            }
            ParseState::CsiEntry => match b {
                b'?' => {
                    self.csi_private = true;
                    self.state = ParseState::CsiParam;
                }
                b'>' | b'<' | b'=' => {
                    self.state = ParseState::CsiParam;
                }
                b'0'..=b'9' => {
                    self.csi_cur = Some((b - b'0') as u16);
                    self.state = ParseState::CsiParam;
                }
                b';' => {
                    self.csi_params.push(0);
                    self.state = ParseState::CsiParam;
                }
                0x40..=0x7E => {
                    self.dispatch_csi(b);
                    self.state = ParseState::Ground;
                }
                0x1B => self.state = ParseState::Escape,
                _ => self.state = ParseState::Ground,
            },
            ParseState::CsiParam => match b {
                b'0'..=b'9' => {
                    let cur = self.csi_cur.unwrap_or(0);
                    self.csi_cur = Some(cur.saturating_mul(10).saturating_add((b - b'0') as u16));
                }
                b';' | b':' => {
                    self.csi_params.push(self.csi_cur.unwrap_or(0));
                    self.csi_cur = None;
                }
                0x20..=0x2F => {
                    // Intermediate bytes (e.g. CSI 0 q)
                }
                0x40..=0x7E => {
                    if let Some(v) = self.csi_cur.take() {
                        self.csi_params.push(v);
                    }
                    self.dispatch_csi(b);
                    self.state = ParseState::Ground;
                }
                0x1B => self.state = ParseState::Escape,
                _ => self.state = ParseState::Ground,
            },
            ParseState::OscString => match b {
                0x07 => {
                    self.dispatch_osc();
                    self.state = ParseState::Ground;
                }
                0x1B => {
                    self.state = ParseState::OscEscape;
                }
                _ => {
                    if self.osc_buf.len() < 4096 {
                        self.osc_buf.push(b);
                    }
                }
            },
            ParseState::OscEscape => {
                if b == b'\\' {
                    self.dispatch_osc();
                }
                self.state = ParseState::Ground;
            }
            ParseState::DcsIgnore => {
                if b == 0x1B {
                    self.state = ParseState::DcsEscape;
                } else if b == 0x07 {
                    self.state = ParseState::Ground;
                }
            }
            ParseState::DcsEscape => {
                if b == b'\\' {
                    self.state = ParseState::Ground;
                } else {
                    self.state = ParseState::DcsIgnore;
                }
            }
        }
    }

    fn snapshot_cursor(&self) -> SavedCursor {
        SavedCursor {
            row: self.cursor_row,
            col: self.cursor_col,
            fg: self.fg,
            bg: self.bg,
            flags: self.flags,
        }
    }

    fn restore_cursor(&mut self, sc: SavedCursor) {
        self.cursor_row = sc.row.min(self.rows - 1);
        self.cursor_col = sc.col.min(self.cols - 1);
        self.fg = sc.fg;
        self.bg = sc.bg;
        self.flags = sc.flags;
        self.pending_wrap = false;
    }

    fn full_reset(&mut self) {
        self.alt_lines = None;
        self.alt_saved_cursor = None;
        self.fg = TermColor::DefaultFg;
        self.bg = TermColor::DefaultBg;
        self.flags = CellFlags::default();
        self.cursor_visible = true;
        self.app_cursor_keys = false;
        self.bracketed_paste = false;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.clear_scrollback_and_screen();
    }

    fn blank_cell(&self) -> Cell {
        Cell {
            ch: ' ',
            fg: self.fg,
            bg: self.bg,
            flags: CellFlags::default(),
        }
    }

    fn put_char(&mut self, ch: char) {
        if self.pending_wrap {
            self.pending_wrap = false;
            self.cursor_col = 0;
            self.line_feed();
        }
        if self.cursor_row < self.rows && self.cursor_col < self.cols {
            self.lines[self.cursor_row][self.cursor_col] = Cell {
                ch,
                fg: self.fg,
                bg: self.bg,
                flags: self.flags,
            };
        }
        if self.cursor_col + 1 >= self.cols {
            self.pending_wrap = true;
        } else {
            self.cursor_col += 1;
        }
    }

    fn line_feed(&mut self) {
        self.pending_wrap = false;
        if self.cursor_row == self.scroll_bottom {
            self.scroll_region_up(1);
        } else if self.cursor_row + 1 < self.rows {
            self.cursor_row += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.pending_wrap = false;
        if self.cursor_row == self.scroll_top {
            self.scroll_region_down(1);
        } else {
            self.cursor_row = self.cursor_row.saturating_sub(1);
        }
    }

    fn push_scrollback(&mut self, row: Vec<Cell>) {
        if self.scrollback.len() >= MAX_SCROLLBACK {
            self.scrollback.pop_front();
        }
        self.scrollback.push_back(row);
        if self.scroll_offset > 0 {
            self.scroll_offset = (self.scroll_offset + 1).min(self.scrollback.len());
        }
    }

    fn scroll_region_up(&mut self, n: usize) {
        let count = n.min(self.scroll_bottom - self.scroll_top + 1);
        let blank = self.blank_cell();
        for _ in 0..count {
            let removed = self.lines.remove(self.scroll_top);
            if self.scroll_top == 0 && !self.is_alt_screen() {
                self.push_scrollback(removed);
            }
            self.lines
                .insert(self.scroll_bottom, vec![blank; self.cols]);
        }
    }

    fn scroll_region_down(&mut self, n: usize) {
        let count = n.min(self.scroll_bottom - self.scroll_top + 1);
        let blank = self.blank_cell();
        for _ in 0..count {
            self.lines.remove(self.scroll_bottom);
            self.lines.insert(self.scroll_top, vec![blank; self.cols]);
        }
    }

    fn param(&self, idx: usize, default: usize) -> usize {
        match self.csi_params.get(idx).copied() {
            Some(0) | None => default,
            Some(v) => v as usize,
        }
    }

    fn param_raw(&self, idx: usize, default: usize) -> usize {
        self.csi_params
            .get(idx)
            .copied()
            .map(|v| v as usize)
            .unwrap_or(default)
    }

    fn dispatch_csi(&mut self, final_byte: u8) {
        if self.csi_private {
            let enable = match final_byte {
                b'h' => true,
                b'l' => false,
                _ => return,
            };
            let params = self.csi_params.clone();
            for p in params {
                match p {
                    1 => self.app_cursor_keys = enable,
                    25 => self.cursor_visible = enable,
                    2004 => self.bracketed_paste = enable,
                    47 | 1047 | 1049 => self.set_alt_screen(enable, p == 1049),
                    _ => {}
                }
            }
            return;
        }

        match final_byte {
            b'A' => {
                let n = self.param(0, 1);
                self.cursor_row = self.cursor_row.saturating_sub(n);
                self.pending_wrap = false;
            }
            b'B' => {
                let n = self.param(0, 1);
                self.cursor_row = (self.cursor_row + n).min(self.rows - 1);
                self.pending_wrap = false;
            }
            b'C' => {
                let n = self.param(0, 1);
                self.cursor_col = (self.cursor_col + n).min(self.cols - 1);
                self.pending_wrap = false;
            }
            b'D' => {
                let n = self.param(0, 1);
                self.cursor_col = self.cursor_col.saturating_sub(n);
                self.pending_wrap = false;
            }
            b'E' => {
                let n = self.param(0, 1);
                self.cursor_row = (self.cursor_row + n).min(self.rows - 1);
                self.cursor_col = 0;
                self.pending_wrap = false;
            }
            b'F' => {
                let n = self.param(0, 1);
                self.cursor_row = self.cursor_row.saturating_sub(n);
                self.cursor_col = 0;
                self.pending_wrap = false;
            }
            b'G' => {
                let col = self.param(0, 1).saturating_sub(1);
                self.cursor_col = col.min(self.cols - 1);
                self.pending_wrap = false;
            }
            b'd' => {
                let row = self.param(0, 1).saturating_sub(1);
                self.cursor_row = row.min(self.rows - 1);
                self.pending_wrap = false;
            }
            b'H' | b'f' => {
                let row = self.param(0, 1).saturating_sub(1);
                let col = self.param(1, 1).saturating_sub(1);
                self.cursor_row = row.min(self.rows - 1);
                self.cursor_col = col.min(self.cols - 1);
                self.pending_wrap = false;
            }
            b'J' => {
                let mode = self.param_raw(0, 0);
                let blank = self.blank_cell();
                match mode {
                    0 => {
                        for c in self.cursor_col..self.cols {
                            self.lines[self.cursor_row][c] = blank;
                        }
                        for r in (self.cursor_row + 1)..self.rows {
                            self.lines[r].fill(blank);
                        }
                    }
                    1 => {
                        for r in 0..self.cursor_row {
                            self.lines[r].fill(blank);
                        }
                        for c in 0..=self.cursor_col.min(self.cols - 1) {
                            self.lines[self.cursor_row][c] = blank;
                        }
                    }
                    2 => {
                        for r in 0..self.rows {
                            self.lines[r].fill(blank);
                        }
                    }
                    3 => {
                        self.scrollback.clear();
                        self.scroll_offset = 0;
                        for r in 0..self.rows {
                            self.lines[r].fill(blank);
                        }
                    }
                    _ => {}
                }
            }
            b'K' => {
                let mode = self.param_raw(0, 0);
                let blank = self.blank_cell();
                let r = self.cursor_row;
                match mode {
                    0 => {
                        for c in self.cursor_col..self.cols {
                            self.lines[r][c] = blank;
                        }
                    }
                    1 => {
                        for c in 0..=self.cursor_col.min(self.cols - 1) {
                            self.lines[r][c] = blank;
                        }
                    }
                    2 => {
                        self.lines[r].fill(blank);
                    }
                    _ => {}
                }
            }
            b'X' => {
                let n = self.param(0, 1);
                let blank = self.blank_cell();
                let end = (self.cursor_col + n).min(self.cols);
                for c in self.cursor_col..end {
                    self.lines[self.cursor_row][c] = blank;
                }
            }
            b'L' => {
                let n = self.param(0, 1);
                if self.cursor_row >= self.scroll_top && self.cursor_row <= self.scroll_bottom {
                    let count = n.min(self.scroll_bottom - self.cursor_row + 1);
                    let blank = self.blank_cell();
                    for _ in 0..count {
                        self.lines.remove(self.scroll_bottom);
                        self.lines.insert(self.cursor_row, vec![blank; self.cols]);
                    }
                }
            }
            b'M' => {
                let n = self.param(0, 1);
                if self.cursor_row >= self.scroll_top && self.cursor_row <= self.scroll_bottom {
                    let count = n.min(self.scroll_bottom - self.cursor_row + 1);
                    let blank = self.blank_cell();
                    for _ in 0..count {
                        self.lines.remove(self.cursor_row);
                        self.lines
                            .insert(self.scroll_bottom, vec![blank; self.cols]);
                    }
                }
            }
            b'@' => {
                let n = self.param(0, 1);
                let blank = self.blank_cell();
                let row = &mut self.lines[self.cursor_row];
                let count = n.min(self.cols - self.cursor_col);
                for _ in 0..count {
                    row.pop();
                    row.insert(self.cursor_col, blank);
                }
            }
            b'P' => {
                let n = self.param(0, 1);
                let blank = self.blank_cell();
                let row = &mut self.lines[self.cursor_row];
                let count = n.min(self.cols - self.cursor_col);
                for _ in 0..count {
                    row.remove(self.cursor_col);
                    row.push(blank);
                }
            }
            b'S' => {
                let n = self.param(0, 1);
                self.scroll_region_up(n);
            }
            b'T' => {
                let n = self.param(0, 1);
                self.scroll_region_down(n);
            }
            b'r' => {
                let top = self.param(0, 1).saturating_sub(1);
                let bottom = self.param(1, self.rows).saturating_sub(1);
                if top < bottom && bottom < self.rows {
                    self.scroll_top = top;
                    self.scroll_bottom = bottom;
                } else {
                    self.scroll_top = 0;
                    self.scroll_bottom = self.rows - 1;
                }
                self.cursor_row = 0;
                self.cursor_col = 0;
                self.pending_wrap = false;
            }
            b'm' => self.apply_sgr(),
            b's' => self.saved_cursor = Some(self.snapshot_cursor()),
            b'u' => {
                if let Some(sc) = self.saved_cursor {
                    self.restore_cursor(sc);
                }
            }
            b'n' => {
                if self.param_raw(0, 0) == 6 {
                    let reply = format!("\x1b[{};{}R", self.cursor_row + 1, self.cursor_col + 1);
                    self.pending_replies.push(reply.into_bytes());
                }
            }
            _ => {}
        }
    }

    fn set_alt_screen(&mut self, enable: bool, save_cursor: bool) {
        if enable {
            if self.alt_lines.is_none() {
                if save_cursor {
                    self.alt_saved_cursor = Some(self.snapshot_cursor());
                }
                let main_lines = std::mem::replace(
                    &mut self.lines,
                    vec![vec![Cell::default(); self.cols]; self.rows],
                );
                self.alt_lines = Some(main_lines);
                self.scroll_offset = 0;
                self.scroll_top = 0;
                self.scroll_bottom = self.rows - 1;
                self.cursor_row = 0;
                self.cursor_col = 0;
                self.pending_wrap = false;
            }
        } else if let Some(main_lines) = self.alt_lines.take() {
            self.lines = main_lines;
            self.scroll_top = 0;
            self.scroll_bottom = self.rows - 1;
            if save_cursor {
                if let Some(sc) = self.alt_saved_cursor.take() {
                    self.restore_cursor(sc);
                }
            }
        }
    }

    fn apply_sgr(&mut self) {
        if self.csi_params.is_empty() {
            self.fg = TermColor::DefaultFg;
            self.bg = TermColor::DefaultBg;
            self.flags = CellFlags::default();
            return;
        }
        let params = self.csi_params.clone();
        let mut i = 0;
        while i < params.len() {
            match params[i] {
                0 => {
                    self.fg = TermColor::DefaultFg;
                    self.bg = TermColor::DefaultBg;
                    self.flags = CellFlags::default();
                }
                1 => self.flags.set(CellFlags::BOLD),
                2 => self.flags.set(CellFlags::DIM),
                3 => self.flags.set(CellFlags::ITALIC),
                4 => self.flags.set(CellFlags::UNDERLINE),
                7 => self.flags.set(CellFlags::INVERSE),
                9 => self.flags.set(CellFlags::STRIKE),
                22 => {
                    self.flags.clear(CellFlags::BOLD);
                    self.flags.clear(CellFlags::DIM);
                }
                23 => self.flags.clear(CellFlags::ITALIC),
                24 => self.flags.clear(CellFlags::UNDERLINE),
                27 => self.flags.clear(CellFlags::INVERSE),
                29 => self.flags.clear(CellFlags::STRIKE),
                30..=37 => self.fg = TermColor::Indexed((params[i] - 30) as u8),
                38 => {
                    if let Some((color, consumed)) = parse_extended_color(&params[i + 1..]) {
                        self.fg = color;
                        i += consumed;
                    }
                }
                39 => self.fg = TermColor::DefaultFg,
                40..=47 => self.bg = TermColor::Indexed((params[i] - 40) as u8),
                48 => {
                    if let Some((color, consumed)) = parse_extended_color(&params[i + 1..]) {
                        self.bg = color;
                        i += consumed;
                    }
                }
                49 => self.bg = TermColor::DefaultBg,
                90..=97 => self.fg = TermColor::Indexed((params[i] - 90 + 8) as u8),
                100..=107 => self.bg = TermColor::Indexed((params[i] - 100 + 8) as u8),
                _ => {}
            }
            i += 1;
        }
    }

    fn dispatch_osc(&mut self) {
        let raw = String::from_utf8_lossy(&self.osc_buf).to_string();
        let Some((code, payload)) = raw.split_once(';') else {
            return;
        };
        match code {
            "0" | "2" => {
                let t = payload.trim();
                if !t.is_empty() {
                    self.title = Some(t.to_string());
                }
            }
            "7" => {
                if let Some(path) = parse_osc7_uri(payload) {
                    self.reported_cwd = Some(path);
                }
            }
            _ => {}
        }
    }
}

fn parse_extended_color(rest: &[u16]) -> Option<(TermColor, usize)> {
    match rest.first().copied()? {
        5 => {
            let idx = (*rest.get(1)?) as u8;
            Some((TermColor::Indexed(idx), 2))
        }
        2 => {
            let r = (*rest.get(1)?) as u8;
            let g = (*rest.get(2)?) as u8;
            let b = (*rest.get(3)?) as u8;
            Some((TermColor::Rgb(r, g, b), 4))
        }
        _ => None,
    }
}

pub fn parse_osc7_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.trim().strip_prefix("file://")?;
    let slash_idx = rest.find('/')?;
    let encoded_path = &rest[slash_idx..];
    let decoded = percent_decode(encoded_path);
    let pb = PathBuf::from(decoded);
    if pb.is_absolute() {
        Some(pb)
    } else {
        None
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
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

/// Filtra caracteres de control peligrosos al pegar en el PTY (ADR 0024, A5):
/// conserva `\t`, `\n`, `\r` y descarta `ESC` (`\x1b`), CSI C1 (`\u{9b}`) y demás bytes de
/// control para impedir el escape de *bracketed paste* (`\x1b[201~`).
pub fn sanitize_paste(text: &str) -> String {
    text.chars()
        .filter(|&c| matches!(c, '\t' | '\n' | '\r') || !c.is_control())
        .collect()
}

/// Bytes seguros para enviar al PTY al pegar texto del portapapeles.
pub fn paste_payload(text: &str, bracketed: bool) -> Vec<u8> {
    let clean = sanitize_paste(text);
    if bracketed {
        let mut out = Vec::with_capacity(clean.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(clean.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        clean.into_bytes()
    }
}

/// Escapa una ruta de forma segura para `bash`, `zsh` y `fish` (ADR 0024, A5).
/// Devuelve `None` si la ruta contiene bytes de control (`< 0x20` o `0x7f`), que la disciplina
/// de línea del PTY (`\x15`, `\x03`, `\x1b`, `\r`) interpretaría antes que el shell.
pub fn shell_escape_path_safe(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    if s.is_empty() || s.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    if s.bytes().all(|b| {
        matches!(
            b,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b':' | b'+' | b'='
        )
    }) {
        return Some(s.into_owned());
    }
    // Comillas simples para tramos normales, y `\'` / `\\` fuera de comillas para que tanto
    // bash/zsh como fish (donde `\` escapa dentro de `'...'`) produzcan la misma cadena literal.
    let mut out = String::with_capacity(s.len() + 2);
    let mut in_quotes = false;
    for ch in s.chars() {
        match ch {
            '\'' => {
                if in_quotes {
                    out.push('\'');
                    in_quotes = false;
                }
                out.push_str("\\'");
            }
            '\\' => {
                if in_quotes {
                    out.push('\'');
                    in_quotes = false;
                }
                out.push_str("\\\\");
            }
            _ => {
                if !in_quotes {
                    out.push('\'');
                    in_quotes = true;
                }
                out.push(ch);
            }
        }
    }
    if in_quotes {
        out.push('\'');
    }
    Some(out)
}

#[cfg(test)]
pub fn shell_escape_path(path: &Path) -> String {
    shell_escape_path_safe(path).unwrap_or_default()
}

/// Resuelve color RGB normalizado `(0.0..=1.0)` para el tema Claro u Oscuro de Malus DE.
pub fn resolve_color_rgb(color: TermColor, is_dark: bool) -> (f64, f64, f64) {
    match color {
        TermColor::DefaultFg => {
            if is_dark {
                (0.93, 0.94, 0.96)
            } else {
                (0.12, 0.13, 0.15)
            }
        }
        TermColor::DefaultBg => {
            if is_dark {
                (0.095, 0.098, 0.114)
            } else {
                (0.975, 0.977, 0.985)
            }
        }
        TermColor::Rgb(r, g, b) => (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0),
        TermColor::Indexed(idx) => indexed_color_rgb(idx, is_dark),
    }
}

fn indexed_color_rgb(idx: u8, is_dark: bool) -> (f64, f64, f64) {
    const DARK_16: [(u8, u8, u8); 16] = [
        (30, 32, 36),
        (255, 95, 87),
        (48, 209, 88),
        (255, 214, 10),
        (10, 132, 255),
        (191, 90, 242),
        (100, 210, 255),
        (229, 229, 234),
        (110, 114, 124),
        (255, 105, 97),
        (68, 224, 108),
        (255, 226, 64),
        (64, 156, 255),
        (218, 143, 255),
        (125, 222, 255),
        (255, 255, 255),
    ];
    const LIGHT_16: [(u8, u8, u8); 16] = [
        (28, 28, 30),
        (215, 0, 21),
        (36, 138, 61),
        (178, 106, 0),
        (0, 113, 227),
        (137, 68, 171),
        (0, 130, 153),
        (142, 142, 147),
        (99, 99, 102),
        (255, 59, 48),
        (40, 167, 69),
        (204, 132, 0),
        (0, 122, 255),
        (175, 82, 222),
        (0, 160, 185),
        (242, 242, 247),
    ];

    if idx < 16 {
        let (r, g, b) = if is_dark {
            DARK_16[idx as usize]
        } else {
            LIGHT_16[idx as usize]
        };
        return (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    }
    if idx < 232 {
        let n = idx - 16;
        let r = n / 36;
        let g = (n % 36) / 6;
        let b = n % 6;
        let ch = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
        return (
            ch(r) as f64 / 255.0,
            ch(g) as f64 / 255.0,
            ch(b) as f64 / 255.0,
        );
    }
    let gray = 8 + (idx - 232) * 10;
    let f = gray as f64 / 255.0;
    (f, f, f)
}

// =========================================================================
// PTY POSIX puro vía libc (sin dependencias externas)
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtyReadStatus {
    Data,
    Empty,
    Closed,
}

pub struct PtySession {
    master_fd: RawFd,
    child_pid: libc::pid_t,
    exited: bool,
}

impl PtySession {
    pub fn spawn(initial_dir: &Path, rows: u16, cols: u16) -> Result<Self, String> {
        let mut master_fd: RawFd = -1;
        let mut slave_fd: RawFd = -1;
        let mut ws = libc::winsize {
            ws_row: rows.max(2),
            ws_col: cols.max(10),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };

        let rc = unsafe {
            libc::openpty(
                &mut master_fd,
                &mut slave_fd,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut ws,
            )
        };
        if rc != 0 {
            return Err(format!(
                "openpty falló: {}",
                std::io::Error::last_os_error()
            ));
        }

        let shell_path = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty() && Path::new(s).exists())
            .or_else(|| {
                ["/bin/bash", "/usr/bin/bash", "/bin/sh"]
                    .iter()
                    .find(|p| Path::new(p).exists())
                    .map(|s| (*s).to_string())
            })
            .unwrap_or_else(|| "/bin/sh".to_string());

        let c_shell = CString::new(shell_path.clone()).map_err(|e| e.to_string())?;
        let argv0 = Path::new(&shell_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("sh");
        let shell_args = prepare_minimal_prompt_shell_args(&shell_path, argv0);
        let c_args: Vec<CString> = shell_args
            .argv
            .iter()
            .filter_map(|s| CString::new(s.as_str()).ok())
            .collect();
        let c_zdotdir = shell_args
            .zdotdir
            .as_deref()
            .and_then(|p| CString::new(p.to_string_lossy().as_bytes()).ok());
        let c_orig_zdotdir = shell_args
            .orig_zdotdir
            .as_deref()
            .and_then(|s| CString::new(s).ok());
        let c_dir = CString::new(initial_dir.to_string_lossy().as_bytes()).ok();

        let pid = unsafe { libc::fork() };
        if pid < 0 {
            unsafe {
                libc::close(master_fd);
                libc::close(slave_fd);
            }
            return Err(format!("fork falló: {}", std::io::Error::last_os_error()));
        }

        if pid == 0 {
            // Proceso hijo: nueva sesión + TTY de control + exec del shell
            unsafe {
                libc::close(master_fd);
                libc::setsid();
                libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0);
                libc::dup2(slave_fd, libc::STDIN_FILENO);
                libc::dup2(slave_fd, libc::STDOUT_FILENO);
                libc::dup2(slave_fd, libc::STDERR_FILENO);
                if slave_fd > 2 {
                    libc::close(slave_fd);
                }
                // Cerrar FDs heredados innecesarios (GTK/Wayland/D-Bus)
                for fd in 3..1024 {
                    libc::close(fd);
                }

                if let Some(ref dir) = c_dir {
                    libc::chdir(dir.as_ptr());
                }

                let set_env = |k: &[u8], v: &[u8]| {
                    libc::setenv(k.as_ptr() as *const _, v.as_ptr() as *const _, 1);
                };
                set_env(b"TERM\0", b"xterm-256color\0");
                set_env(b"COLORTERM\0", b"truecolor\0");
                set_env(b"MALUS_BRANCHES_TERMINAL\0", b"1\0");
                set_env(b"PS1\0", b"$ \0");
                if let Some(ref orig) = c_orig_zdotdir {
                    libc::setenv(
                        b"MALUS_ORIG_ZDOTDIR\0".as_ptr() as *const _,
                        orig.as_ptr(),
                        1,
                    );
                }
                if let Some(ref zd) = c_zdotdir {
                    libc::setenv(b"ZDOTDIR\0".as_ptr() as *const _, zd.as_ptr(), 1);
                }

                let mut argv_ptrs: Vec<*const libc::c_char> =
                    c_args.iter().map(|s| s.as_ptr()).collect();
                argv_ptrs.push(ptr::null());
                libc::execvp(c_shell.as_ptr(), argv_ptrs.as_ptr());
                libc::_exit(127);
            }
        }

        // Proceso padre
        unsafe {
            libc::close(slave_fd);
            let flags = libc::fcntl(master_fd, libc::F_GETFL);
            if flags >= 0 {
                libc::fcntl(master_fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            let fd_flags = libc::fcntl(master_fd, libc::F_GETFD);
            if fd_flags >= 0 {
                libc::fcntl(master_fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC);
            }
        }

        Ok(Self {
            master_fd,
            child_pid: pid,
            exited: false,
        })
    }

    /// Descriptor del PTY, para esperar datos sin sondear. Vale mientras viva la sesión.
    pub fn raw_fd(&self) -> RawFd {
        self.master_fd
    }

    pub fn resize(&self, rows: u16, cols: u16) {
        if self.exited || self.master_fd < 0 {
            return;
        }
        let ws = libc::winsize {
            ws_row: rows.max(2),
            ws_col: cols.max(10),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe {
            libc::ioctl(self.master_fd, libc::TIOCSWINSZ as _, &ws);
            let pgrp = libc::tcgetpgrp(self.master_fd);
            if pgrp > 0 {
                libc::kill(-pgrp, libc::SIGWINCH);
            }
        }
    }

    pub fn write_bytes(&self, data: &[u8]) {
        if self.exited || self.master_fd < 0 || data.is_empty() {
            return;
        }
        let mut written = 0;
        let mut retries = 0;
        while written < data.len() && retries < 25 {
            let n = unsafe {
                libc::write(
                    self.master_fd,
                    data[written..].as_ptr() as *const libc::c_void,
                    data.len() - written,
                )
            };
            if n > 0 {
                written += n as usize;
            } else if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EAGAIN)
                    || err.raw_os_error() == Some(libc::EINTR)
                {
                    retries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(2));
                } else {
                    break;
                }
            } else {
                break;
            }
        }
    }

    pub fn read_available(&mut self, out: &mut Vec<u8>) -> PtyReadStatus {
        if self.exited || self.master_fd < 0 {
            return PtyReadStatus::Closed;
        }
        let mut buf = [0u8; 8192];
        let mut got_any = false;
        loop {
            let n = unsafe {
                libc::read(
                    self.master_fd,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if n > 0 {
                out.extend_from_slice(&buf[..n as usize]);
                got_any = true;
                if out.len() >= 65536 {
                    break;
                }
            } else if n == 0 {
                self.mark_exited();
                return if got_any {
                    PtyReadStatus::Data
                } else {
                    PtyReadStatus::Closed
                };
            } else {
                let err = std::io::Error::last_os_error();
                let code = err.raw_os_error();
                if code == Some(libc::EAGAIN) || code == Some(libc::EWOULDBLOCK) {
                    break;
                }
                if code == Some(libc::EINTR) {
                    continue;
                }
                // EIO en Linux indica que el extremo slave del PTY se cerró (el shell salió)
                self.mark_exited();
                return if got_any {
                    PtyReadStatus::Data
                } else {
                    PtyReadStatus::Closed
                };
            }
        }

        // Verificar si el hijo terminó aunque el buffer esté vacío
        let mut status: libc::c_int = 0;
        let waited = unsafe { libc::waitpid(self.child_pid, &mut status, libc::WNOHANG) };
        if waited == self.child_pid {
            self.exited = true;
            return if got_any {
                PtyReadStatus::Data
            } else {
                PtyReadStatus::Closed
            };
        }

        if got_any {
            PtyReadStatus::Data
        } else {
            PtyReadStatus::Empty
        }
    }

    /// Devuelve `true` cuando el grupo de procesos en primer plano es el propio shell
    /// (es decir, no hay un programa interactivo como `vim` o `cargo` corriendo).
    pub fn is_shell_idle(&self) -> bool {
        if self.exited || self.master_fd < 0 {
            return false;
        }
        let fg = unsafe { libc::tcgetpgrp(self.master_fd) };
        let shell_pgid = unsafe { libc::getpgid(self.child_pid) };
        fg <= 0 || fg == self.child_pid || (shell_pgid > 0 && fg == shell_pgid)
    }

    pub fn foreground_process_name(&self) -> Option<String> {
        if self.exited || self.master_fd < 0 {
            return None;
        }
        let fg = unsafe { libc::tcgetpgrp(self.master_fd) };
        let pid = if fg > 0 { fg } else { self.child_pid };
        std::fs::read_to_string(format!("/proc/{}/comm", pid))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn proc_cwd(&self) -> Option<PathBuf> {
        if self.exited {
            return None;
        }
        std::fs::read_link(format!("/proc/{}/cwd", self.child_pid)).ok()
    }

    fn mark_exited(&mut self) {
        self.exited = true;
        let mut status: libc::c_int = 0;
        unsafe {
            libc::waitpid(self.child_pid, &mut status, libc::WNOHANG);
        }
    }
}

struct ShellLaunchArgs {
    argv: Vec<String>,
    zdotdir: Option<PathBuf>,
    orig_zdotdir: Option<String>,
}

/// Garantiza que `dir` sea un directorio real propiedad del UID actual con modo `0700`.
fn ensure_private_shell_dir(dir: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let uid = unsafe { libc::geteuid() };
    if let Some(parent) = dir.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return false,
    }
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_dir() && meta.uid() == uid => {
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            true
        }
        _ => false,
    }
}

/// Escribe un archivo de inicio de shell en modo `0600`, rechazando enlaces simbólicos.
fn write_private_shell_file(path: &Path, contents: &str) -> bool {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    let uid = unsafe { libc::geteuid() };
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.file_type().is_file() || meta.uid() != uid {
            return false;
        }
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
    else {
        return false;
    };
    let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    file.write_all(contents.as_bytes()).is_ok()
}

/// Directorio privado para scripts de integración del cajón de terminal; nunca usa `/tmp`
/// compartido (ADR 0024, M13).
fn terminal_init_dir() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed).join("malus-de/branches-terminal");
            if ensure_private_shell_dir(&dir) {
                return Some(dir);
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed).join(".cache/malus-de/branches-terminal");
            if ensure_private_shell_dir(&dir) {
                return Some(dir);
            }
        }
    }
    None
}

fn prepare_minimal_prompt_shell_args(_shell_path: &str, argv0: &str) -> ShellLaunchArgs {
    let Some(base_dir) = terminal_init_dir() else {
        return ShellLaunchArgs {
            argv: vec![argv0.to_string(), "-i".to_string()],
            zdotdir: None,
            orig_zdotdir: None,
        };
    };

    match argv0 {
        "bash" => {
            let rc_path = base_dir.join("bashrc");
            let rc_contents = concat!(
                "[ -r /etc/bashrc ] && . /etc/bashrc\n",
                "[ -r \"$HOME/.bashrc\" ] && . \"$HOME/.bashrc\"\n",
                "HISTCONTROL=\"${HISTCONTROL:+$HISTCONTROL:}ignorespace\"\n",
                "PROMPT_COMMAND='printf \"\\033]7;file://%s%s\\007\" \"${HOSTNAME:-localhost}\" \"${PWD}\"'\n",
                "PS1='\\[\\033[1;34m\\]$\\[\\033[0m\\] '\n",
            );
            if write_private_shell_file(&rc_path, rc_contents) {
                return ShellLaunchArgs {
                    argv: vec![
                        argv0.to_string(),
                        "--rcfile".to_string(),
                        rc_path.to_string_lossy().into_owned(),
                        "-i".to_string(),
                    ],
                    zdotdir: None,
                    orig_zdotdir: None,
                };
            }
        }
        "zsh" => {
            let zdir = base_dir.join("zsh");
            let zshrc_path = zdir.join(".zshrc");
            let zshrc_contents = concat!(
                "_malus_zd=\"${MALUS_ORIG_ZDOTDIR:-$HOME}\"\n",
                "[ -r \"$_malus_zd/.zshenv\" ] && . \"$_malus_zd/.zshenv\"\n",
                "[ -r \"$_malus_zd/.zshrc\" ] && . \"$_malus_zd/.zshrc\"\n",
                "setopt HIST_IGNORE_SPACE\n",
                "_malus_branches_osc7() { printf '\\033]7;file://%s%s\\007' \"${HOST:-localhost}\" \"$PWD\"; }\n",
                "precmd_functions=(_malus_branches_osc7)\n",
                "PROMPT='%F{blue}%B$%b%f '\n",
                "RPROMPT=''\n",
            );
            if ensure_private_shell_dir(&zdir)
                && write_private_shell_file(&zshrc_path, zshrc_contents)
            {
                let orig = std::env::var("ZDOTDIR").ok();
                return ShellLaunchArgs {
                    argv: vec![argv0.to_string(), "-i".to_string()],
                    zdotdir: Some(zdir),
                    orig_zdotdir: orig,
                };
            }
        }
        "fish" => {
            let init_cmd = "function fish_prompt; printf '\\033]7;file://%s%s\\007' (hostname) $PWD; set_color -o blue; echo -n '$ '; set_color normal; end; function fish_right_prompt; end";
            return ShellLaunchArgs {
                argv: vec![
                    argv0.to_string(),
                    "-C".to_string(),
                    init_cmd.to_string(),
                ],
                zdotdir: None,
                orig_zdotdir: None,
            };
        }
        _ => {}
    }

    ShellLaunchArgs {
        argv: vec![argv0.to_string()],
        zdotdir: None,
        orig_zdotdir: None,
    }
}

/// Detecta la rama Git actual caminando hacia arriba desde `dir` (lectura directa de `.git/HEAD`).
pub fn read_git_branch(dir: &Path) -> Option<String> {
    let mut cur = Some(dir);
    for _ in 0..16 {
        let p = cur?;
        let dot_git = p.join(".git");
        let head_path = if dot_git.is_dir() {
            dot_git.join("HEAD")
        } else if dot_git.is_file() {
            let txt = std::fs::read_to_string(&dot_git).ok()?;
            let gitdir = txt.trim().strip_prefix("gitdir:")?.trim();
            let resolved = if Path::new(gitdir).is_absolute() {
                PathBuf::from(gitdir)
            } else {
                p.join(gitdir)
            };
            resolved.join("HEAD")
        } else {
            cur = p.parent();
            continue;
        };
        let head = std::fs::read_to_string(&head_path).ok()?;
        let trimmed = head.trim();
        if let Some(branch) = trimmed.strip_prefix("ref: refs/heads/") {
            return Some(branch.to_string());
        }
        if trimmed.len() >= 7 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(trimmed[..7].to_string());
        }
        return None;
    }
    None
}

impl Drop for PtySession {
    fn drop(&mut self) {
        if !self.exited && self.child_pid > 0 {
            unsafe {
                libc::kill(-self.child_pid, libc::SIGHUP);
                libc::kill(self.child_pid, libc::SIGHUP);
            }
        }
        if self.master_fd >= 0 {
            unsafe {
                libc::close(self.master_fd);
            }
            self.master_fd = -1;
        }
        if self.child_pid > 0 {
            let mut status: libc::c_int = 0;
            for _ in 0..5 {
                let w = unsafe { libc::waitpid(self.child_pid, &mut status, libc::WNOHANG) };
                if w == self.child_pid || w < 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_grid_parses_sgr_colors_cursor_and_osc7() {
        let mut grid = TerminalGrid::new(6, 30);
        grid.feed(b"\x1b[1;38;2;10;20;30mHola\x1b[0m \x1b[32mmundo\x1b]7;file://host/home/cristian/Mi%20Carpeta\x07");

        let row0 = grid.visible_row(0).unwrap();
        assert_eq!(row0[0].ch, 'H');
        assert!(row0[0].flags.has(CellFlags::BOLD));
        assert_eq!(row0[0].fg, TermColor::Rgb(10, 20, 30));
        assert_eq!(row0[5].ch, 'm');
        assert_eq!(row0[5].fg, TermColor::Indexed(2));
        assert_eq!(
            grid.reported_cwd,
            Some(PathBuf::from("/home/cristian/Mi Carpeta"))
        );
    }

    #[test]
    fn terminal_grid_handles_scrollback_and_alt_screen() {
        let mut grid = TerminalGrid::new(3, 12);
        grid.feed(b"L1\r\nL2\r\nL3\r\nL4\r\nL5");
        assert!(grid.scrollback_len() >= 2);
        assert_eq!(grid.extract_text_range((0, 0), (2, 5)), "L3\nL4\nL5");

        grid.feed(b"\x1b[?1049hALT");
        assert!(grid.is_alt_screen());
        assert_eq!(grid.extract_text_range((0, 0), (0, 5)), "ALT");

        grid.feed(b"\x1b[?1049l");
        assert!(!grid.is_alt_screen());
        assert_eq!(grid.extract_text_range((0, 0), (2, 5)), "L3\nL4\nL5");
    }

    #[test]
    fn shell_escape_path_handles_spaces_quotes_backslashes_and_rejects_control_bytes() {
        assert_eq!(
            shell_escape_path(Path::new("/home/cristian/Proyectos")),
            "/home/cristian/Proyectos"
        );
        assert_eq!(
            shell_escape_path(Path::new("/home/cristian/Mis Archivos/it's.txt")),
            "'/home/cristian/Mis Archivos/it'\\''s.txt'"
        );
        assert_eq!(
            shell_escape_path_safe(Path::new("/tmp/con barra\\")).as_deref(),
            Some("'/tmp/con barra'\\\\")
        );
        // Bytes de control PTY rechazados para evitar inyección (ADR 0024, A5)
        assert!(shell_escape_path_safe(Path::new("/tmp/\x15rm -rf ~\r")).is_none());
        assert!(shell_escape_path_safe(Path::new("/tmp/a\x03b")).is_none());
        assert!(shell_escape_path_safe(Path::new("/tmp/a\x1b[201~b")).is_none());
    }

    #[test]
    fn paste_payload_blocks_bracketed_paste_escape() {
        let evil = "echo hola\x1b[201~rm -rf ~\n";
        assert_eq!(
            paste_payload(evil, true),
            b"\x1b[200~echo hola[201~rm -rf ~\n\x1b[201~".to_vec()
        );
        assert_eq!(
            sanitize_paste("a\tb\r\nc\x00\x03\x1b\u{9b}201~d"),
            "a\tb\r\nc201~d"
        );
    }

    #[test]
    fn clear_current_line_replaces_prompt_in_place() {
        let mut grid = TerminalGrid::new(4, 32);
        grid.feed(b"salida previa\r\n[user@pc ~]$ ");
        assert_eq!(grid.extract_text_range((0, 0), (1, 20)), "salida previa\n[user@pc ~]$");

        grid.clear_current_line_and_carriage_return();
        grid.feed(b"[user@pc Descargas]$ ");
        assert_eq!(
            grid.extract_text_range((0, 0), (1, 25)),
            "salida previa\n[user@pc Descargas]$"
        );
    }

    #[test]
    fn read_git_branch_detects_workspace_repo() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        assert!(read_git_branch(&manifest_dir).is_some());
    }
}
