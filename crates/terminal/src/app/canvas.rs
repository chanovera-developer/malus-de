//! Lienzo de terminal Pango/Cairo con fondo semitransparente Liquid Glass, resaltado de sintaxis
//! en vivo, texto fantasma del historial, búsqueda `⌘F`, enlaces `⌘+clic`, Drag & Drop y candado `ECHO=off`.

use gtk4::gdk::{self, Key, ModifierType};
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, DropTarget, EventControllerFocus,
    EventControllerKey, EventControllerMotion, EventControllerScroll, EventControllerScrollFlags,
    GestureClick, GestureDrag, Image, Label, Orientation, Overlay, Popover, PositionType,
    Separator,
};
use malus_de_ui::button::{self, Look};
use malus_de_ui::popover;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use terminal_core::emulator::{CommandCompletion, TerminalEmulator};
use terminal_core::history::HistoryStore;
use terminal_core::links::{detect_link_at, DetectedLink, LinkTarget};
use terminal_core::profile::{CursorStyle, ResolvedTheme, TerminalConfig};
use terminal_core::pty::{paste_payload, shell_escape_path, PtyReadStatus, PtySession};
use terminal_core::syntax::{highlight_command_line, SystemCommandResolver, TokenKind};

const PAD_X: f64 = 12.0;
const PAD_Y: f64 = 8.0;
/// Ritmo de lectura del PTY mientras siguen llegando datos.
const PTY_BURST_INTERVAL: std::time::Duration = std::time::Duration::from_millis(12);
/// Cada cuánto se revisan la carpeta y el proceso activo aunque no lleguen datos.
const META_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

/// Resultado de una lectura del PTY.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PtyPump {
    Data,
    Idle,
    Exited,
}

#[link(name = "pangocairo-1.0")]
extern "C" {
    fn pango_cairo_show_layout(cr: *mut libc::c_void, layout: *mut libc::c_void);
}

fn pango_show_layout(cr: &gtk4::cairo::Context, layout: &pango::Layout) {
    use gtk4::glib::object::ObjectType;
    unsafe {
        pango_cairo_show_layout(
            cr.to_raw_none() as *mut libc::c_void,
            layout.as_ptr() as *mut libc::c_void,
        );
    }
}

#[derive(Debug, Clone)]
pub struct PaneMetadata {
    pub cwd: PathBuf,
    pub fg_process: Option<String>,
    pub osc_title: Option<String>,
}

struct PaneState {
    pty: Option<PtySession>,
    emu: TerminalEmulator,
    cwd: PathBuf,
    fg_process: Option<String>,
    osc_title: Option<String>,
    echo_enabled: bool,
    has_active_job: bool,
    selection: Option<((usize, usize), (usize, usize))>,
    selecting: bool,
    char_w: f64,
    line_h: f64,
    focused: bool,
    cursor_blink_on: bool,
    suggestions: Vec<String>,
    suggestion_idx: usize,
    last_suggestion_prefix: String,
    search_query: String,
    search_hits: Vec<(usize, usize, usize, usize)>,
    search_idx: usize,
    hover_link: Option<(usize, DetectedLink)>,
    cmd_held: bool,
    poll_source: Option<glib::SourceId>,
    blink_source: Option<glib::SourceId>,
    meta_source: Option<glib::SourceId>,
}

impl PaneState {
    /// Quita los temporizadores y la espera del PTY. Va siempre antes de cerrarlo.
    fn stop_sources(&mut self) {
        let sources = [
            self.poll_source.take(),
            self.meta_source.take(),
            self.blink_source.take(),
        ];
        for id in sources.into_iter().flatten() {
            id.remove();
        }
    }
}

pub struct TerminalPane {
    root: Overlay,
    canvas: DrawingArea,
    split_close_btn: Button,
    state: Rc<RefCell<PaneState>>,
    config: Rc<RefCell<TerminalConfig>>,
    theme: Rc<RefCell<ResolvedTheme>>,
    history: Rc<RefCell<HistoryStore>>,
    resolver: Rc<SystemCommandResolver>,
    closed: Rc<Cell<bool>>,
    on_meta_changed: Rc<RefCell<Option<Rc<dyn Fn(PaneMetadata)>>>>,
    on_command_finished: Rc<RefCell<Option<Rc<dyn Fn(CommandCompletion)>>>>,
    on_exited: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    on_focused: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    on_close_requested: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
}

impl TerminalPane {
    pub fn new(
        initial_dir: PathBuf,
        config: Rc<RefCell<TerminalConfig>>,
        theme: Rc<RefCell<ResolvedTheme>>,
        history: Rc<RefCell<HistoryStore>>,
        resolver: Rc<SystemCommandResolver>,
    ) -> Rc<Self> {
        let scrollback = config.borrow().scrollback_lines;
        let pty = PtySession::spawn(&initial_dir, 96, 28).ok();
        let emu = TerminalEmulator::new(96, 28, scrollback);

        let canvas = DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .can_focus(true)
            .build();
        canvas.set_cursor_from_name(Some("text"));

        let state = Rc::new(RefCell::new(PaneState {
            pty,
            emu,
            cwd: initial_dir,
            fg_process: None,
            osc_title: None,
            echo_enabled: true,
            has_active_job: false,
            selection: None,
            selecting: false,
            char_w: 8.2,
            line_h: 18.0,
            focused: true,
            cursor_blink_on: true,
            suggestions: Vec::new(),
            suggestion_idx: 0,
            last_suggestion_prefix: String::new(),
            search_query: String::new(),
            search_hits: Vec::new(),
            search_idx: 0,
            hover_link: None,
            cmd_held: false,
            poll_source: None,
            blink_source: None,
            meta_source: None,
        }));

        let close_icon = Image::from_icon_name("window-close-symbolic");
        close_icon.set_pixel_size(12);
        let split_close_btn = Button::builder()
            .child(&close_icon)
            .has_frame(false)
            .can_focus(false)
            .halign(Align::End)
            .valign(Align::Start)
            .margin_top(6)
            .margin_end(8)
            .tooltip_text("Cerrar panel dividido (⌘W)")
            .visible(false)
            .build();
        button::style(&split_close_btn, Look::Soft, 4, 4);

        let root = Overlay::builder()
            .child(&canvas)
            .hexpand(true)
            .vexpand(true)
            .build();
        root.add_overlay(&split_close_btn);

        let on_close_requested: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        {
            let cb_ref = on_close_requested.clone();
            split_close_btn.connect_clicked(move |_| {
                if let Some(cb) = cb_ref.borrow().clone() {
                    cb();
                }
            });
        }

        let pane = Rc::new(Self {
            root,
            canvas,
            split_close_btn,
            state,
            config,
            theme,
            history,
            resolver,
            closed: Rc::new(Cell::new(false)),
            on_meta_changed: Rc::new(RefCell::new(None)),
            on_command_finished: Rc::new(RefCell::new(None)),
            on_exited: Rc::new(RefCell::new(None)),
            on_focused: Rc::new(RefCell::new(None)),
            on_close_requested,
        });

        pane.measure_font();
        pane.setup_draw();
        pane.setup_input();
        pane.setup_drop_target();
        pane.start_timers();
        pane
    }

    pub fn widget(&self) -> &Overlay {
        &self.root
    }

    pub fn set_split_close_visible(&self, visible: bool) {
        self.split_close_btn.set_visible(visible);
    }

    pub fn set_on_close_requested(&self, cb: impl Fn() + 'static) {
        *self.on_close_requested.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn focus(&self) {
        self.canvas.grab_focus();
    }

    pub fn set_on_meta_changed(&self, cb: impl Fn(PaneMetadata) + 'static) {
        *self.on_meta_changed.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn set_on_command_finished(&self, cb: impl Fn(CommandCompletion) + 'static) {
        *self.on_command_finished.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn set_on_exited(&self, cb: impl Fn() + 'static) {
        *self.on_exited.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn set_on_focused(&self, cb: impl Fn() + 'static) {
        *self.on_focused.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn metadata(&self) -> PaneMetadata {
        let st = self.state.borrow();
        PaneMetadata {
            cwd: st.cwd.clone(),
            fg_process: st.fg_process.clone(),
            osc_title: st.osc_title.clone(),
        }
    }

    pub fn cwd(&self) -> PathBuf {
        self.state.borrow().cwd.clone()
    }

    pub fn has_active_job(&self) -> bool {
        self.state.borrow().has_active_job
    }

    pub fn refresh_appearance(&self) {
        self.measure_font();
        self.sync_grid_size();
        self.canvas.queue_draw();
    }

    pub fn write_bytes(&self, bytes: &[u8]) {
        if let Some(ref pty) = self.state.borrow().pty {
            pty.write_all(bytes);
        }
    }

    pub fn clear_screen(&self) {
        self.write_bytes(b"\x0c");
    }

    pub fn jump_prompt(&self, delta: i32) {
        self.state.borrow_mut().emu.jump_prompt(delta);
        self.canvas.queue_draw();
    }

    pub fn has_selection(&self) -> bool {
        let st = self.state.borrow();
        let Some((a, b)) = st.selection else {
            return false;
        };
        !st.emu.extract_selection_text(a, b).is_empty()
    }

    pub fn select_all(&self) {
        let mut st = self.state.borrow_mut();
        let rows = st.emu.rows();
        let cols = st.emu.cols();
        if rows == 0 || cols == 0 {
            return;
        }
        let mut last_non_empty = 0usize;
        for r in 0..rows {
            if !st.emu.viewport_row_text(r).trim_end().is_empty() {
                last_non_empty = r;
            }
        }
        st.selection = Some(((0, 0), (last_non_empty, cols.saturating_sub(1))));
        drop(st);
        self.sync_primary_selection();
        self.canvas.queue_draw();
    }

    fn sync_primary_selection(&self) {
        let text = {
            let st = self.state.borrow();
            let Some((a, b)) = st.selection else {
                return;
            };
            st.emu.extract_selection_text(a, b)
        };
        if !text.is_empty() {
            if let Some(display) = gdk::Display::default() {
                display.primary_clipboard().set_text(&text);
            }
        }
    }

    pub fn copy_selection(&self) -> bool {
        let text = {
            let st = self.state.borrow();
            let Some((a, b)) = st.selection else {
                return false;
            };
            st.emu.extract_selection_text(a, b)
        };
        if text.is_empty() {
            return false;
        }
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&text);
            return true;
        }
        false
    }

    fn paste_from_clipboard(&self, primary: bool) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let state = self.state.clone();
        let cb = if primary {
            display.primary_clipboard()
        } else {
            display.clipboard()
        };
        cb.read_text_async(gio::Cancellable::NONE, move |res| {
            if let Ok(Some(text)) = res {
                let st = state.borrow();
                if let Some(ref pty) = st.pty {
                    pty.write_all(&paste_payload(&text, st.emu.bracketed_paste_enabled()));
                }
            }
        });
    }

    pub fn paste_clipboard(&self) {
        self.paste_from_clipboard(false);
    }

    pub fn set_search_query(&self, query: &str) -> (usize, usize) {
        let mut st = self.state.borrow_mut();
        st.search_query = query.to_string();
        st.search_hits = st.emu.search_scrollback(query);
        st.search_idx = if st.search_hits.is_empty() {
            0
        } else {
            st.search_hits.len() - 1
        };
        if let Some(&(offset, _, _, _)) = st.search_hits.get(st.search_idx) {
            let cur = st.emu.display_offset() as i32;
            st.emu.scroll_display(offset as i32 - cur);
        }
        let total = st.search_hits.len();
        let idx = if total == 0 { 0 } else { st.search_idx + 1 };
        drop(st);
        self.canvas.queue_draw();
        (idx, total)
    }

    pub fn step_search(&self, delta: isize) -> (usize, usize) {
        let mut st = self.state.borrow_mut();
        let total = st.search_hits.len();
        if total == 0 {
            return (0, 0);
        }
        let next = (st.search_idx as isize + delta).rem_euclid(total as isize) as usize;
        st.search_idx = next;
        let (offset, _, _, _) = st.search_hits[next];
        let cur = st.emu.display_offset() as i32;
        st.emu.scroll_display(offset as i32 - cur);
        drop(st);
        self.canvas.queue_draw();
        (next + 1, total)
    }

    pub fn shutdown(&self) {
        self.closed.set(true);
        let mut st = self.state.borrow_mut();
        st.stop_sources();
        st.pty = None;
    }

    fn font_description(&self) -> pango::FontDescription {
        let cfg = self.config.borrow();
        let mut desc = pango::FontDescription::from_string(&format!(
            "{} {}",
            cfg.font_family, cfg.font_size
        ));
        if desc.size() <= 0 {
            desc = pango::FontDescription::from_string("Monospace 13");
        }
        desc
    }

    fn measure_font(&self) {
        let ctx = self.canvas.pango_context();
        let layout = pango::Layout::new(&ctx);
        layout.set_font_description(Some(&self.font_description()));
        layout.set_text("MMMMMMMMMM");
        let (pw, ph) = layout.pixel_size();
        let mut st = self.state.borrow_mut();
        st.char_w = ((pw as f64) / 10.0).max(6.0);
        st.line_h = (ph as f64 * 1.18).max(14.0);
    }

    fn sync_grid_size(&self) {
        let w = self.canvas.width() as f64;
        let h = self.canvas.height() as f64;
        if w < 40.0 || h < 30.0 {
            return;
        }
        let mut st = self.state.borrow_mut();
        let cols = (((w - PAD_X * 2.0) / st.char_w).floor() as usize).max(10);
        let rows = (((h - PAD_Y * 2.0) / st.line_h).floor() as usize).max(2);
        if cols != st.emu.cols() || rows != st.emu.rows() {
            st.emu.resize(cols, rows);
            if let Some(ref pty) = st.pty {
                pty.resize(cols as u16, rows as u16);
            }
        }
    }

    fn refresh_suggestions(
        st: &mut PaneState,
        cfg: &TerminalConfig,
        history: &HistoryStore,
    ) {
        if !cfg.autosuggestions_enabled || !st.echo_enabled || st.emu.is_alt_screen() {
            st.suggestions.clear();
            st.suggestion_idx = 0;
            st.last_suggestion_prefix.clear();
            return;
        }
        let Some(active) = st.emu.active_input_line() else {
            st.suggestions.clear();
            st.suggestion_idx = 0;
            st.last_suggestion_prefix.clear();
            return;
        };
        // Mostrar texto fantasma solo cuando el cursor está al final de lo escrito
        let prefix = active.text_before_cursor;
        if prefix.is_empty() || prefix != active.full_text {
            st.suggestions.clear();
            st.suggestion_idx = 0;
            st.last_suggestion_prefix.clear();
            return;
        }
        if prefix != st.last_suggestion_prefix {
            st.suggestions = history.suggest(&prefix, &st.cwd, 8);
            st.suggestion_idx = 0;
            st.last_suggestion_prefix = prefix;
        }
    }

    /// Espera a que el PTY tenga datos (o se cierre) sin despertar mientras tanto.
    fn watch_pty(self: &Rc<Self>) {
        let Some(fd) = self.state.borrow().pty.as_ref().map(|p| p.raw_fd()) else {
            // No se pudo abrir: la siguiente lectura cierra el panel.
            self.poll_pty_again();
            return;
        };
        let pane_weak = Rc::downgrade(self);
        let ready = glib::IOCondition::IN | glib::IOCondition::HUP | glib::IOCondition::ERR;
        let id = glib::unix_fd_add_local(fd, ready, move |_, _| {
            if let Some(pane) = pane_weak.upgrade() {
                pane.state.borrow_mut().poll_source = None;
                if pane.pump_pty(false) != PtyPump::Exited {
                    pane.poll_pty_again();
                }
            }
            glib::ControlFlow::Break
        });
        self.state.borrow_mut().poll_source = Some(id);
    }

    /// Mientras lleguen datos se lee cada [`PTY_BURST_INTERVAL`], no con cada escritura: así un
    /// programa que escribe sin parar no acapara la ventana. Al agotarse, se vuelve a esperar.
    fn poll_pty_again(self: &Rc<Self>) {
        let pane_weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(PTY_BURST_INTERVAL, move || {
            let Some(pane) = pane_weak.upgrade() else {
                return;
            };
            pane.state.borrow_mut().poll_source = None;
            match pane.pump_pty(false) {
                PtyPump::Data => pane.poll_pty_again(),
                PtyPump::Idle => pane.watch_pty(),
                PtyPump::Exited => {}
            }
        });
        self.state.borrow_mut().poll_source = Some(id);
    }

    /// Lee lo que haya en el PTY (con tope) y actualiza la pantalla y los metadatos.
    fn pump_pty(self: &Rc<Self>, refresh_meta: bool) -> PtyPump {
        if self.closed.get() {
            return PtyPump::Exited;
        }
        let mut got_data = false;
        let mut exited = false;
        let mut buf = [0u8; 16_384];
        let completed_cmds: Vec<CommandCompletion>;
        let mut meta_changed: Option<PaneMetadata> = None;

        {
            let mut st = self.state.borrow_mut();
            for _ in 0..8 {
                let status = match st.pty.as_ref() {
                    Some(p) => p.read_chunk(&mut buf),
                    None => PtyReadStatus::Closed,
                };
                match status {
                    PtyReadStatus::Data(n) => {
                        st.emu.advance(&buf[..n]);
                        got_data = true;
                    }
                    PtyReadStatus::Empty => break,
                    PtyReadStatus::Closed => {
                        exited = true;
                        break;
                    }
                }
            }

            // Actualizar ECHO, proceso en primer plano y CWD al llegar datos y periódicamente.
            if got_data || refresh_meta {
                let mut changed = false;
                if let Some(osc_cwd) = st.emu.osc_cwd().cloned() {
                    if osc_cwd != st.cwd {
                        st.cwd = osc_cwd;
                        changed = true;
                    }
                } else if let Some(pty_cwd) = st.pty.as_ref().and_then(|p| p.current_working_dir()) {
                    if pty_cwd != st.cwd {
                        st.cwd = pty_cwd;
                        changed = true;
                    }
                }
                let fg = st.pty.as_ref().and_then(|p| p.foreground_process_name());
                if fg != st.fg_process {
                    st.fg_process = fg;
                    changed = true;
                }
                let osc_t = st.emu.osc_title();
                if osc_t != st.osc_title {
                    st.osc_title = osc_t;
                    changed = true;
                }
                let echo = st.pty.as_ref().is_none_or(|p| p.is_echo_enabled());
                if echo != st.echo_enabled {
                    st.echo_enabled = echo;
                }
                let active_job = st.pty.as_ref().is_some_and(|p| p.has_active_foreground_job());
                if active_job != st.has_active_job {
                    st.has_active_job = active_job;
                    changed = true;
                }
                if changed {
                    meta_changed = Some(PaneMetadata {
                        cwd: st.cwd.clone(),
                        fg_process: st.fg_process.clone(),
                        osc_title: st.osc_title.clone(),
                    });
                }
            }

            completed_cmds = st.emu.take_completed_commands();
            if !completed_cmds.is_empty() {
                let cwd = st.cwd.clone();
                let echo = st.echo_enabled;
                let mut hist = self.history.borrow_mut();
                for done in &completed_cmds {
                    hist.record(&done.command, &cwd, echo);
                }
            }

            if got_data {
                let cfg = self.config.borrow();
                let hist = self.history.borrow();
                Self::refresh_suggestions(&mut st, &cfg, &hist);
                if !st.search_query.is_empty() {
                    let q = st.search_query.clone();
                    st.search_hits = st.emu.search_scrollback(&q);
                }
            }
        }

        if let Some(meta) = meta_changed {
            if let Some(cb) = self.on_meta_changed.borrow().clone() {
                cb(meta);
            }
        }
        for done in completed_cmds {
            if let Some(cb) = self.on_command_finished.borrow().clone() {
                cb(done);
            }
        }
        if got_data {
            self.canvas.queue_draw();
        }
        if exited {
            self.shutdown();
            if let Some(cb) = self.on_exited.borrow().clone() {
                cb();
            }
            return PtyPump::Exited;
        }
        if got_data {
            PtyPump::Data
        } else {
            PtyPump::Idle
        }
    }

    fn start_timers(self: &Rc<Self>) {
        self.watch_pty();

        let pane_meta = Rc::downgrade(self);
        let meta_id = glib::timeout_add_local(META_REFRESH_INTERVAL, move || {
            let Some(pane) = pane_meta.upgrade() else {
                return glib::ControlFlow::Break;
            };
            match pane.pump_pty(true) {
                PtyPump::Exited => glib::ControlFlow::Break,
                PtyPump::Data | PtyPump::Idle => glib::ControlFlow::Continue,
            }
        });

        let pane_blink = Rc::downgrade(self);
        let blink_id = glib::timeout_add_local(std::time::Duration::from_millis(560), move || {
            let Some(pane) = pane_blink.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if pane.closed.get() {
                return glib::ControlFlow::Break;
            }
            let focused = {
                let mut st = pane.state.borrow_mut();
                if st.focused {
                    st.cursor_blink_on = !st.cursor_blink_on;
                    true
                } else {
                    false
                }
            };
            if focused {
                pane.canvas.queue_draw();
            }
            glib::ControlFlow::Continue
        });

        let mut st = self.state.borrow_mut();
        st.meta_source = Some(meta_id);
        st.blink_source = Some(blink_id);
    }

    fn setup_draw(self: &Rc<Self>) {
        // Sincronizar columnas/filas del PTY inmediatamente al redimensionar la ventana o panel
        {
            let pane_w = Rc::downgrade(self);
            self.canvas.connect_resize(move |_, _, _| {
                if let Some(pane) = pane_w.upgrade() {
                    pane.sync_grid_size();
                    pane.canvas.queue_draw();
                }
            });
        }
        let pane_weak = Rc::downgrade(self);
        self.canvas.set_draw_func(move |area, cr, _w, _h| {
            let Some(pane) = pane_weak.upgrade() else {
                return;
            };
            pane.sync_grid_size();
            let theme = pane.theme.borrow().clone();
            let cfg = pane.config.borrow().clone();
            let pal = &theme.palette;

            // El fondo Liquid Glass unificado se dibuja en el backdrop de TerminalWindow
            // (barra de título + cuerpo sin costura); el lienzo permanece transparente.

            let st = pane.state.borrow();
            let snap = st.emu.snapshot_viewport(pal);
            let char_w = st.char_w;
            let line_h = st.line_h;
            let cursor_pos = st.emu.cursor_viewport_pos();
            let active_input = st.emu.active_input_line();
            let syntax_spans = if cfg.syntax_highlighting_enabled && st.echo_enabled {
                active_input.as_ref().map(|inp| {
                    highlight_command_line(&inp.full_text, &st.cwd, pane.resolver.as_ref())
                })
            } else {
                None
            };

            let font_base = pane.font_description();
            let pango_ctx = area.pango_context();
            let layout = pango::Layout::new(&pango_ctx);

            let sel_norm = st.selection.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
            let cur_offset = st.emu.display_offset();

            for (r, row_cells) in snap.iter().enumerate() {
                let y = PAD_Y + r as f64 * line_h;

                // Resaltado de coincidencias de búsqueda (⌘F)
                for (hit_i, &(hit_off, hit_r, hit_c, hit_len)) in st.search_hits.iter().enumerate()
                {
                    if hit_off == cur_offset && hit_r == r {
                        let hx = PAD_X + hit_c as f64 * char_w;
                        let hw = hit_len as f64 * char_w;
                        if hit_i == st.search_idx {
                            cr.set_source_rgba(1.0, 0.78, 0.16, 0.52);
                        } else {
                            cr.set_source_rgba(1.0, 0.85, 0.30, 0.24);
                        }
                        cr.rectangle(hx, y, hw, line_h);
                        let _ = cr.fill();
                    }
                }

                for (c, cell) in row_cells.iter().enumerate() {
                    if cell.wide_spacer {
                        continue;
                    }
                    let x = PAD_X + c as f64 * char_w;
                    let cw = if cell.wide { char_w * 2.0 } else { char_w };

                    let is_selected = sel_norm.is_some_and(|((r0, c0), (r1, c1))| {
                        (r > r0 || (r == r0 && c >= c0)) && (r < r1 || (r == r1 && c <= c1))
                    });

                    if is_selected {
                        let (sr, sg, sb) = pal.selection_bg.as_f64();
                        cr.set_source_rgba(sr, sg, sb, 0.48);
                        cr.rectangle(x, y, cw, line_h);
                        let _ = cr.fill();
                    } else if let Some(bg_rgb) = cell.style.bg {
                        let (cr_r, cr_g, cr_b) = bg_rgb.as_f64();
                        cr.set_source_rgba(cr_r, cr_g, cr_b, 0.92);
                        cr.rectangle(x, y, cw, line_h);
                        let _ = cr.fill();
                    }

                    // Aplicar color de resaltado de sintaxis solo sobre la línea de entrada activa
                    let mut fg = cell.style.fg;
                    let mut underline = cell.style.underline;
                    if let (Some(ref inp), Some(ref spans)) = (&active_input, &syntax_spans) {
                        if r == inp.viewport_row && c >= inp.start_col {
                            let rel_c = c - inp.start_col;
                            if let Some(span) = spans
                                .iter()
                                .find(|s| rel_c >= s.start_char && rel_c < s.end_char)
                            {
                                match span.kind {
                                    TokenKind::ValidCommand => fg = pal.syntax_valid_cmd,
                                    TokenKind::InvalidCommand => fg = pal.syntax_invalid_cmd,
                                    TokenKind::Flag => fg = pal.syntax_flag,
                                    TokenKind::StringLiteral => fg = pal.syntax_string,
                                    TokenKind::Variable => fg = pal.syntax_variable,
                                    TokenKind::Operator => fg = pal.syntax_operator,
                                    TokenKind::Comment => fg = pal.syntax_comment,
                                    TokenKind::ExistingPath => underline = true,
                                    TokenKind::Plain => {}
                                }
                            }
                        }
                    }

                    // Enlace resaltado bajo ⌘+hover
                    if st.cmd_held {
                        if let Some((hr, ref link)) = st.hover_link {
                            if hr == r && c >= link.start_col && c < link.end_col {
                                underline = true;
                                fg = pal.syntax_flag;
                            }
                        }
                    }

                    if cell.c != ' ' && cell.c != '\0' {
                        let mut fd = font_base.clone();
                        if cell.style.bold {
                            fd.set_weight(pango::Weight::Bold);
                        }
                        if cell.style.italic {
                            fd.set_style(pango::Style::Italic);
                        }
                        layout.set_font_description(Some(&fd));
                        let mut ch_buf = [0u8; 4];
                        layout.set_text(cell.c.encode_utf8(&mut ch_buf));
                        let (fr, fg_c, fb) = fg.as_f64();
                        let alpha = if cell.style.dim { 0.58 } else { 1.0 };
                        cr.set_source_rgba(fr, fg_c, fb, alpha);
                        cr.move_to(x, y);
                        pango_show_layout(cr, &layout);
                    }

                    if underline {
                        let (fr, fg_c, fb) = fg.as_f64();
                        cr.set_source_rgba(fr, fg_c, fb, 0.85);
                        cr.set_line_width(1.0);
                        cr.move_to(x, y + line_h - 2.0);
                        cr.line_to(x + cw, y + line_h - 2.0);
                        let _ = cr.stroke();
                    }
                    if cell.style.strike {
                        let (fr, fg_c, fb) = fg.as_f64();
                        cr.set_source_rgba(fr, fg_c, fb, 0.75);
                        cr.set_line_width(1.0);
                        cr.move_to(x, y + line_h * 0.52);
                        cr.line_to(x + cw, y + line_h * 0.52);
                        let _ = cr.stroke();
                    }
                }
            }

            // 2. Sugerencia fantasma inline (fish-style) tras el cursor
            if let Some(ref inp) = active_input {
                if let Some(full) = st.suggestions.get(st.suggestion_idx) {
                    if let Some(suffix) = HistoryStore::ghost_suffix(&inp.text_before_cursor, full) {
                        let gx = PAD_X + inp.cursor_col as f64 * char_w;
                        let gy = PAD_Y + inp.viewport_row as f64 * line_h;
                        let max_chars = st.emu.cols().saturating_sub(inp.cursor_col);
                        let clipped: String = suffix.chars().take(max_chars).collect();
                        if !clipped.is_empty() {
                            layout.set_font_description(Some(&font_base));
                            layout.set_text(&clipped);
                            let (gr, gg, gb) = pal.ghost_text.as_f64();
                            cr.set_source_rgba(gr, gg, gb, 0.62);
                            cr.move_to(gx, gy);
                            pango_show_layout(cr, &layout);
                        }
                    }
                }
            }

            // 3. Cursor
            if let Some((cr_row, cr_col)) = cursor_pos {
                if !st.focused || st.cursor_blink_on {
                    let cx = PAD_X + cr_col as f64 * char_w;
                    let cy = PAD_Y + cr_row as f64 * line_h;
                    let (kr, kg, kb) = pal.cursor.as_f64();
                    if !st.focused {
                        cr.set_source_rgba(kr, kg, kb, 0.65);
                        cr.set_line_width(1.2);
                        cr.rectangle(cx + 0.6, cy + 0.6, char_w - 1.2, line_h - 1.2);
                        let _ = cr.stroke();
                    } else {
                        match cfg.cursor_style {
                            CursorStyle::Block => {
                                cr.set_source_rgba(kr, kg, kb, 0.42);
                                cr.rectangle(cx, cy, char_w, line_h);
                                let _ = cr.fill();
                            }
                            CursorStyle::Bar => {
                                cr.set_source_rgba(kr, kg, kb, 0.95);
                                cr.rectangle(cx, cy + 1.0, 2.0, line_h - 2.0);
                                let _ = cr.fill();
                            }
                            CursorStyle::Underline => {
                                cr.set_source_rgba(kr, kg, kb, 0.95);
                                cr.rectangle(cx, cy + line_h - 2.5, char_w, 2.2);
                                let _ = cr.fill();
                            }
                        }
                    }
                }
            }
        });
    }

    fn setup_input(self: &Rc<Self>) {
        // Foco
        let focus_ctrl = EventControllerFocus::new();
        {
            let pane_w = Rc::downgrade(self);
            focus_ctrl.connect_enter(move |_| {
                if let Some(p) = pane_w.upgrade() {
                    {
                        let mut st = p.state.borrow_mut();
                        st.focused = true;
                        st.cursor_blink_on = true;
                    }
                    if let Some(cb) = p.on_focused.borrow().clone() {
                        cb();
                    }
                    p.canvas.queue_draw();
                }
            });
        }
        {
            let pane_w = Rc::downgrade(self);
            focus_ctrl.connect_leave(move |_| {
                if let Some(p) = pane_w.upgrade() {
                    p.state.borrow_mut().focused = false;
                    p.canvas.queue_draw();
                }
            });
        }
        self.canvas.add_controller(focus_ctrl);

        // Teclado
        let key_ctrl = EventControllerKey::new();
        {
            let pane_w = Rc::downgrade(self);
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                let Some(pane) = pane_w.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                pane.handle_key_pressed(key, mods)
            });
        }
        {
            let pane_w = Rc::downgrade(self);
            key_ctrl.connect_key_released(move |_, key, _, _| {
                if matches!(key, Key::Super_L | Key::Super_R | Key::Meta_L | Key::Meta_R) {
                    if let Some(pane) = pane_w.upgrade() {
                        pane.state.borrow_mut().cmd_held = false;
                        pane.canvas.set_cursor_from_name(Some("text"));
                        pane.canvas.queue_draw();
                    }
                }
            });
        }
        self.canvas.add_controller(key_ctrl);

        // Scroll
        let scroll_ctrl = EventControllerScroll::new(EventControllerScrollFlags::VERTICAL);
        {
            let pane_w = Rc::downgrade(self);
            scroll_ctrl.connect_scroll(move |_, _, dy| {
                if let Some(pane) = pane_w.upgrade() {
                    let lines = if dy > 0.0 { -3 } else { 3 };
                    pane.state.borrow_mut().emu.scroll_display(lines);
                    pane.canvas.queue_draw();
                }
                glib::Propagation::Stop
            });
        }
        self.canvas.add_controller(scroll_ctrl);

        // Estado compartido entre GestureClick y GestureDrag para que el clic simple no
        // borre el ancla de arrastre (en GTK4 los controladores se invocan en orden inverso).
        let press_anchor = Rc::new(Cell::new(None::<(f64, f64)>));
        let press_cell = Rc::new(Cell::new((0usize, 0usize)));
        let press_count = Rc::new(Cell::new(1i32));
        let link_clicked = Rc::new(Cell::new(false));

        // Clic, doble/triple clic y ⌘+clic en enlaces
        let click = GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        {
            let pane_w = Rc::downgrade(self);
            let p_cell = press_cell.clone();
            let p_count = press_count.clone();
            let l_clicked = link_clicked.clone();
            click.connect_pressed(move |gesture, n_press, x, y| {
                let Some(pane) = pane_w.upgrade() else {
                    return;
                };
                pane.focus();
                p_count.set(n_press);
                l_clicked.set(false);
                let mods = gesture.current_event_state();
                let (row, col) = pane.coords_to_cell(x, y);
                p_cell.set((row, col));
                if mods.intersects(ModifierType::SUPER_MASK | ModifierType::CONTROL_MASK) {
                    let link_opt = {
                        let st = pane.state.borrow();
                        let row_str = st.emu.viewport_row_text(row);
                        detect_link_at(&row_str, col, &st.cwd)
                    };
                    if let Some(link) = link_opt {
                        l_clicked.set(true);
                        open_detected_link(&link.target);
                        return;
                    }
                }
                if n_press == 2 {
                    pane.select_word_at(row, col);
                    pane.sync_primary_selection();
                } else if n_press == 3 {
                    let cols = pane.state.borrow().emu.cols();
                    pane.state.borrow_mut().selection =
                        Some(((row, 0), (row, cols.saturating_sub(1))));
                    pane.sync_primary_selection();
                    pane.canvas.queue_draw();
                } else {
                    let mut st = pane.state.borrow_mut();
                    st.selection = None;
                    st.selecting = false;
                    drop(st);
                    pane.canvas.queue_draw();
                }
            });
        }
        self.canvas.add_controller(click);

        // Selección por arrastre
        let drag = GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        {
            let pane_w = Rc::downgrade(self);
            let anchor = press_anchor.clone();
            let p_cell = press_cell.clone();
            drag.connect_drag_begin(move |_, sx, sy| {
                anchor.set(Some((sx, sy)));
                if let Some(pane) = pane_w.upgrade() {
                    p_cell.set(pane.coords_to_cell(sx, sy));
                }
            });
        }
        {
            let pane_w = Rc::downgrade(self);
            let anchor = press_anchor.clone();
            let p_cell = press_cell;
            let p_count = press_count;
            let l_clicked = link_clicked;
            drag.connect_drag_update(move |_, dx, dy| {
                if l_clicked.get() || p_count.get() != 1 {
                    return;
                }
                let Some((sx, sy)) = anchor.get() else {
                    return;
                };
                if let Some(pane) = pane_w.upgrade() {
                    let start = p_cell.get();
                    let end = pane.coords_to_cell(sx + dx, sy + dy);
                    let mut st = pane.state.borrow_mut();
                    if st.selecting || dx.abs() >= 3.0 || dy.abs() >= 3.0 || end != start {
                        st.selecting = true;
                        st.selection = Some((start, end));
                        drop(st);
                        pane.canvas.queue_draw();
                    }
                }
            });
        }
        {
            let pane_w = Rc::downgrade(self);
            let anchor = press_anchor;
            drag.connect_drag_end(move |_, _, _| {
                anchor.set(None);
                if let Some(pane) = pane_w.upgrade() {
                    let finished_sel = {
                        let mut st = pane.state.borrow_mut();
                        let was = st.selecting;
                        st.selecting = false;
                        was
                    };
                    if finished_sel {
                        pane.sync_primary_selection();
                    }
                }
            });
        }
        self.canvas.add_controller(drag);

        // Pegar selección primaria con clic central (estándar en terminales Linux)
        let middle_click = GestureClick::new();
        middle_click.set_button(gdk::BUTTON_MIDDLE);
        {
            let pane_w = Rc::downgrade(self);
            middle_click.connect_pressed(move |_, _, _, _| {
                if let Some(pane) = pane_w.upgrade() {
                    pane.focus();
                    pane.paste_from_clipboard(true);
                }
            });
        }
        self.canvas.add_controller(middle_click);

        // Menú contextual Liquid Glass con clic derecho (Copiar, Pegar, Seleccionar todo, Limpiar)
        let right_click = GestureClick::new();
        right_click.set_button(gdk::BUTTON_SECONDARY);
        {
            let pane_w = Rc::downgrade(self);
            right_click.connect_pressed(move |_, _, x, y| {
                if let Some(pane) = pane_w.upgrade() {
                    pane.focus();
                    pane.show_context_menu(x, y);
                }
            });
        }
        self.canvas.add_controller(right_click);

        // Hover con ⌘/Ctrl para subrayar enlaces
        let motion = EventControllerMotion::new();
        {
            let pane_w = Rc::downgrade(self);
            motion.connect_motion(move |ctrl, x, y| {
                let Some(pane) = pane_w.upgrade() else {
                    return;
                };
                let mods = ctrl.current_event_state();
                let held = mods.intersects(ModifierType::SUPER_MASK | ModifierType::CONTROL_MASK);
                let (row, col) = pane.coords_to_cell(x, y);
                let mut st = pane.state.borrow_mut();
                st.cmd_held = held;
                if held {
                    let row_str = st.emu.viewport_row_text(row);
                    let link = detect_link_at(&row_str, col, &st.cwd);
                    let is_link = link.is_some();
                    st.hover_link = link.map(|l| (row, l));
                    drop(st);
                    pane.canvas
                        .set_cursor_from_name(Some(if is_link { "pointer" } else { "text" }));
                    pane.canvas.queue_draw();
                } else if st.hover_link.is_some() {
                    st.hover_link = None;
                    drop(st);
                    pane.canvas.set_cursor_from_name(Some("text"));
                    pane.canvas.queue_draw();
                }
            });
        }
        self.canvas.add_controller(motion);
    }

    fn setup_drop_target(self: &Rc<Self>) {
        let drop_target = DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
        let pane_w = Rc::downgrade(self);
        drop_target.connect_drop(move |_, value, _, _| {
            let Some(pane) = pane_w.upgrade() else {
                return false;
            };
            if let Ok(file) = value.get::<gio::File>() {
                if let Some(path) = file.path() {
                    // Sin corchetes: la ruta va entre comillas y no debe ejecutarse sola.
                    let escaped = format!("{} ", shell_escape_path(&path));
                    pane.write_bytes(&paste_payload(&escaped, false));
                    pane.focus();
                    return true;
                }
            }
            false
        });
        self.canvas.add_controller(drop_target);
    }

    fn show_context_menu(self: &Rc<Self>, x: f64, y: f64) {
        let pop = Popover::builder()
            .autohide(true)
            .position(PositionType::Bottom)
            .build();
        pop.set_parent(&self.root);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));

        let list = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .css_classes(["malus-terminal-ctx-menu"])
            .build();

        let make_row = |title: &str, shortcut: &str, enabled: bool| -> Button {
            let row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .hexpand(true)
                .build();
            let lbl = Label::builder()
                .label(title)
                .xalign(0.0)
                .hexpand(true)
                .build();
            let key = Label::builder()
                .label(shortcut)
                .xalign(1.0)
                .css_classes(["malus-terminal-ctx-shortcut"])
                .build();
            row.append(&lbl);
            row.append(&key);
            let btn = Button::builder()
                .child(&row)
                .has_frame(false)
                .sensitive(enabled)
                .build();
            button::style(&btn, Look::MenuRow, 10, 4);
            btn
        };

        let copy_btn = make_row("Copiar", "⌘C", self.has_selection());
        {
            let pane_c = self.clone();
            let pop_c = pop.clone();
            copy_btn.connect_clicked(move |_| {
                pane_c.copy_selection();
                pop_c.popdown();
            });
        }
        list.append(&copy_btn);

        let paste_btn = make_row("Pegar", "⌘V", true);
        {
            let pane_c = self.clone();
            let pop_c = pop.clone();
            paste_btn.connect_clicked(move |_| {
                pane_c.paste_clipboard();
                pop_c.popdown();
            });
        }
        list.append(&paste_btn);

        let select_all_btn = make_row("Seleccionar todo", "⌘A", true);
        {
            let pane_c = self.clone();
            let pop_c = pop.clone();
            select_all_btn.connect_clicked(move |_| {
                pane_c.select_all();
                pop_c.popdown();
            });
        }
        list.append(&select_all_btn);

        list.append(&Separator::new(Orientation::Horizontal));

        let clear_btn = make_row("Limpiar pantalla", "⌘K", true);
        {
            let pane_c = self.clone();
            let pop_c = pop.clone();
            clear_btn.connect_clicked(move |_| {
                pane_c.clear_screen();
                pop_c.popdown();
            });
        }
        list.append(&clear_btn);

        pop.set_child(Some(&list));
        popover::style(&pop);
        pop.set_offset(0, 2);

        let pop_cleanup = pop.clone();
        pop.connect_closed(move |_| {
            let p = pop_cleanup.clone();
            glib::idle_add_local_once(move || {
                p.unparent();
            });
        });
        pop.popup();
    }

    fn coords_to_cell(&self, x: f64, y: f64) -> (usize, usize) {
        let st = self.state.borrow();
        let col = (((x - PAD_X).max(0.0) / st.char_w).floor() as usize)
            .min(st.emu.cols().saturating_sub(1));
        let row = (((y - PAD_Y).max(0.0) / st.line_h).floor() as usize)
            .min(st.emu.rows().saturating_sub(1));
        (row, col)
    }

    fn select_word_at(&self, row: usize, col: usize) {
        let mut st = self.state.borrow_mut();
        let text = st.emu.viewport_row_text(row);
        let chars: Vec<char> = text.chars().collect();
        if col >= chars.len() {
            return;
        }
        let is_word = |c: char| !c.is_whitespace() && !matches!(c, '(' | ')' | '[' | ']' | '"' | '\'');
        let mut s = col;
        while s > 0 && is_word(chars[s - 1]) {
            s -= 1;
        }
        let mut e = col;
        while e + 1 < chars.len() && is_word(chars[e + 1]) {
            e += 1;
        }
        st.selection = Some(((row, s), (row, e)));
        drop(st);
        self.canvas.queue_draw();
    }

    fn handle_key_pressed(&self, key: Key, mods: ModifierType) -> glib::Propagation {
        let ctrl = mods.contains(ModifierType::CONTROL_MASK);
        let shift = mods.contains(ModifierType::SHIFT_MASK);
        let alt = mods.contains(ModifierType::ALT_MASK);
        let super_mod = mods.intersects(ModifierType::SUPER_MASK | ModifierType::META_MASK);

        if matches!(key, Key::Super_L | Key::Super_R | Key::Meta_L | Key::Meta_R) {
            self.state.borrow_mut().cmd_held = true;
            return glib::Propagation::Proceed;
        }

        // Copiar / Pegar / Limpiar / Navegar prompts
        if (ctrl && shift && matches!(key, Key::c | Key::C))
            || (super_mod && !ctrl && matches!(key, Key::c | Key::C))
        {
            if self.copy_selection() {
                return glib::Propagation::Stop;
            }
        }
        if (ctrl && shift && matches!(key, Key::v | Key::V))
            || (super_mod && !ctrl && matches!(key, Key::v | Key::V))
        {
            self.paste_clipboard();
            return glib::Propagation::Stop;
        }
        if (ctrl && shift && matches!(key, Key::a | Key::A))
            || (super_mod && !ctrl && matches!(key, Key::a | Key::A))
        {
            self.select_all();
            return glib::Propagation::Stop;
        }
        if super_mod && !ctrl && matches!(key, Key::k | Key::K) {
            self.clear_screen();
            return glib::Propagation::Stop;
        }
        if super_mod && key == Key::Up {
            self.jump_prompt(-1);
            return glib::Propagation::Stop;
        }
        if super_mod && key == Key::Down {
            self.jump_prompt(1);
            return glib::Propagation::Stop;
        }

        // Dejar pasar atajos de ventana (⌘T, ⌘W, ⌘D, ⌘F, ⌘N, ⌘,, ⌘+/-) hacia TerminalWindow
        if super_mod
            || (ctrl
                && shift
                && matches!(
                    key,
                    Key::t | Key::T | Key::w | Key::W | Key::f | Key::F | Key::n | Key::N | Key::d | Key::D
                ))
        {
            return glib::Propagation::Proceed;
        }

        // Aceptación / ciclado de autosugerencia fantasma inline
        if !ctrl {
            let accept_fragment: Option<String> = {
                let mut st = self.state.borrow_mut();
                if let Some(inp) = st.emu.active_input_line() {
                    if !st.suggestions.is_empty() && inp.text_before_cursor == inp.full_text {
                        if alt && key == Key::Up {
                            st.suggestion_idx = (st.suggestion_idx + 1) % st.suggestions.len();
                            drop(st);
                            self.canvas.queue_draw();
                            return glib::Propagation::Stop;
                        } else if alt && key == Key::Down {
                            let len = st.suggestions.len();
                            st.suggestion_idx = (st.suggestion_idx + len - 1) % len;
                            drop(st);
                            self.canvas.queue_draw();
                            return glib::Propagation::Stop;
                        } else if alt && key == Key::Right {
                            HistoryStore::next_word_fragment(
                                &inp.text_before_cursor,
                                &st.suggestions[st.suggestion_idx],
                            )
                            .map(str::to_string)
                        } else if !alt && !shift && matches!(key, Key::Right | Key::End) {
                            HistoryStore::ghost_suffix(
                                &inp.text_before_cursor,
                                &st.suggestions[st.suggestion_idx],
                            )
                            .map(str::to_string)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(frag) = accept_fragment {
                self.write_bytes(frag.as_bytes());
                return glib::Propagation::Stop;
            }
        }

        // Scroll manual Shift+PageUp/PageDown
        if shift && key == Key::Page_Up {
            let rows = self.state.borrow().emu.rows() as i32;
            self.state.borrow_mut().emu.scroll_display(rows.max(4));
            self.canvas.queue_draw();
            return glib::Propagation::Stop;
        }
        if shift && key == Key::Page_Down {
            let rows = self.state.borrow().emu.rows() as i32;
            self.state.borrow_mut().emu.scroll_display(-(rows.max(4)));
            self.canvas.queue_draw();
            return glib::Propagation::Stop;
        }

        let app_cursor = self.state.borrow().emu.app_cursor_mode();
        if let Some(seq) = encode_key(key, ctrl, shift, alt, app_cursor) {
            {
                let mut st = self.state.borrow_mut();
                st.emu.scroll_to_bottom();
                st.selection = None;
                st.cursor_blink_on = true;
            }
            self.write_bytes(&seq);
            return glib::Propagation::Stop;
        }

        glib::Propagation::Proceed
    }
}

fn encode_key(key: Key, ctrl: bool, shift: bool, alt: bool, app_cursor: bool) -> Option<Vec<u8>> {
    if ctrl && !alt {
        if let Some(ch) = key.to_unicode() {
            let lower = ch.to_ascii_lowercase();
            if lower.is_ascii_lowercase() {
                return Some(vec![(lower as u8) - b'a' + 1]);
            }
            match ch {
                '[' => return Some(vec![0x1b]),
                '\\' => return Some(vec![0x1c]),
                ']' => return Some(vec![0x1d]),
                '^' | '6' => return Some(vec![0x1e]),
                '_' | '-' => return Some(vec![0x1f]),
                ' ' | '@' => return Some(vec![0x00]),
                _ => {}
            }
        }
    }

    let simple: Option<&[u8]> = match key {
        Key::Return | Key::KP_Enter => Some(b"\r"),
        Key::BackSpace => Some(if alt { b"\x1b\x7f" } else { b"\x7f" }),
        Key::Tab => Some(b"\t"),
        Key::ISO_Left_Tab => Some(b"\x1b[Z"),
        Key::Escape => Some(b"\x1b"),
        Key::Up => Some(if app_cursor { b"\x1bOA" } else { b"\x1b[A" }),
        Key::Down => Some(if app_cursor { b"\x1bOB" } else { b"\x1b[B" }),
        Key::Right => Some(if alt {
            b"\x1b[1;3C"
        } else if ctrl {
            b"\x1b[1;5C"
        } else if app_cursor {
            b"\x1bOC"
        } else {
            b"\x1b[C"
        }),
        Key::Left => Some(if alt {
            b"\x1b[1;3D"
        } else if ctrl {
            b"\x1b[1;5D"
        } else if app_cursor {
            b"\x1bOD"
        } else {
            b"\x1b[D"
        }),
        Key::Home => Some(if app_cursor { b"\x1bOH" } else { b"\x1b[H" }),
        Key::End => Some(if app_cursor { b"\x1bOF" } else { b"\x1b[F" }),
        Key::Insert => Some(b"\x1b[2~"),
        Key::Delete => Some(b"\x1b[3~"),
        Key::Page_Up => Some(b"\x1b[5~"),
        Key::Page_Down => Some(b"\x1b[6~"),
        Key::F1 => Some(b"\x1bOP"),
        Key::F2 => Some(b"\x1bOQ"),
        Key::F3 => Some(b"\x1bOR"),
        Key::F4 => Some(b"\x1bOS"),
        Key::F5 => Some(b"\x1b[15~"),
        Key::F6 => Some(b"\x1b[17~"),
        Key::F7 => Some(b"\x1b[18~"),
        Key::F8 => Some(b"\x1b[19~"),
        Key::F9 => Some(b"\x1b[20~"),
        Key::F10 => Some(b"\x1b[21~"),
        Key::F11 => Some(b"\x1b[23~"),
        Key::F12 => Some(b"\x1b[24~"),
        _ => None,
    };
    if let Some(bytes) = simple {
        return Some(bytes.to_vec());
    }

    if let Some(ch) = key.to_unicode() {
        if !ch.is_control() {
            let mut out = Vec::new();
            if alt {
                out.push(0x1b);
            }
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            let _ = shift;
            out.extend_from_slice(s.as_bytes());
            return Some(out);
        }
    }
    None
}

fn open_detected_link(target: &LinkTarget) {
    match target {
        LinkTarget::Url(url) => {
            let _ = std::process::Command::new("xdg-open").arg(url).spawn();
        }
        LinkTarget::FilePath { path, .. } => {
            if path.extension().and_then(|s| s.to_str()) == Some("desktop") {
                // No ejecutar lanzadores `.desktop` sin confianza desde ⌘+clic (ADR 0024, M5).
                if malus_de_ui::desktop_trust::desktop_entry_trust(path)
                    == malus_de_common::apps::DesktopTrust::Untrusted
                {
                    tracing::warn!(
                        "🔒 [SECURITY] Bloqueada la apertura de lanzador .desktop sin confianza desde Terminal: {:?}",
                        path
                    );
                    if let Some(parent) = path.parent() {
                        let _ = std::process::Command::new("malus-de-branches")
                            .arg(parent)
                            .spawn();
                    }
                    return;
                }
                let _ = malus_de_common::apps::spawn_desktop_entry_path(path);
                return;
            }
            if path.is_dir() {
                let _ = std::process::Command::new("malus-de-branches")
                    .arg(path)
                    .spawn()
                    .or_else(|_| std::process::Command::new("xdg-open").arg(path).spawn());
            } else {
                let _ = std::process::Command::new("xdg-open").arg(path).spawn();
            }
        }
    }
}
