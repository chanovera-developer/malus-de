use crate::terminal_emu::{
    paste_payload, read_git_branch, resolve_color_rgb, shell_escape_path_safe, CellFlags,
    PtyReadStatus, PtySession, TermColor, TerminalGrid,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, DropTarget, EventControllerFocus,
    EventControllerKey, EventControllerScroll, EventControllerScrollFlags, GestureClick,
    GestureDrag, Image, Label, Orientation, Popover, Revealer, RevealerTransitionType,
};
use malus_de_common::config::{BranchesConfig, InputConfig};
use malus_de_common::i18n::t;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const MIN_DRAWER_HEIGHT: i32 = 120;
const MAX_DRAWER_HEIGHT: i32 = 560;
const PAD_X: f64 = 14.0;
const PAD_Y: f64 = 10.0;
const SILENT_SYNC_SENTINEL: &[u8] = b"\x1b]1337;MalusSyncDone\x07";
const SILENT_SYNC_TIMEOUT_MS: u64 = 450;
/// Ritmo de lectura del PTY mientras siguen llegando datos.
const PTY_BURST_INTERVAL: std::time::Duration = std::time::Duration::from_millis(16);
/// Cada cuánto se revisan la carpeta y el proceso activo aunque no lleguen datos.
const META_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(400);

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

struct TerminalRuntime {
    pty: Option<PtySession>,
    grid: TerminalGrid,
    last_known_cwd: PathBuf,
    branches_cwd: PathBuf,
    pending_sync_cwd: Option<PathBuf>,
    silent_sync_started: Option<std::time::Instant>,
    silent_sync_buf: Vec<u8>,
    selection: Option<((usize, usize), (usize, usize))>,
    selecting: bool,
    char_w: f64,
    line_h: f64,
    ascent: f64,
    cursor_blink_on: bool,
    focused: bool,
    poll_source: Option<glib::SourceId>,
    blink_source: Option<glib::SourceId>,
    meta_source: Option<glib::SourceId>,
}

impl TerminalRuntime {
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

pub struct TerminalDrawer {
    revealer: Revealer,
    drawer_box: GtkBox,
    canvas: DrawingArea,
    cwd_parent_label: Label,
    cwd_name_label: Label,
    git_branch_label: Label,
    proc_label: Label,
    jump_to_shell_btn: Button,
    drawer_height: Rc<Cell<i32>>,
    is_open: Rc<Cell<bool>>,
    runtime: Rc<RefCell<TerminalRuntime>>,
    on_open_changed: Rc<dyn Fn(bool)>,
    on_navigate_branches: Rc<dyn Fn(PathBuf)>,
}

impl TerminalDrawer {
    pub fn new(
        initial_dir: PathBuf,
        on_open_changed: Rc<dyn Fn(bool)>,
        on_navigate_branches: Rc<dyn Fn(PathBuf)>,
    ) -> Rc<Self> {
        let cfg = BranchesConfig::load();
        let initial_height = (cfg.terminal_drawer_height as i32).clamp(MIN_DRAWER_HEIGHT, MAX_DRAWER_HEIGHT);

        let revealer = Revealer::builder()
            .transition_type(RevealerTransitionType::SlideUp)
            .transition_duration(200)
            .reveal_child(false)
            .hexpand(true)
            .vexpand(false)
            .css_classes(["branches-terminal-revealer"])
            .build();

        let drawer_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .hexpand(true)
            .height_request(initial_height)
            .css_classes(["branches-terminal-drawer"])
            .build();

        // 1. Asa superior arrastrable con píldora táctil centrada (estilo macOS Tahoe)
        let resize_handle = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .height_request(7)
            .css_classes(["branches-terminal-resize-handle"])
            .build();
        resize_handle.set_cursor_from_name(Some("ns-resize"));
        let grip_pill = GtkBox::builder()
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(true)
            .width_request(34)
            .height_request(3)
            .css_classes(["branches-terminal-resize-grip"])
            .build();
        resize_handle.append(&grip_pill);
        drawer_box.append(&resize_handle);

        // 2. Cabecera compacta Tahoe (ruta padre atenuada + carpeta activa + rama Git + proceso)
        let header = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .valign(Align::Center)
            .css_classes(["branches-terminal-header"])
            .build();

        let term_icon = Image::from_icon_name("utilities-terminal-symbolic");
        term_icon.set_pixel_size(13);
        term_icon.add_css_class("branches-terminal-header-icon");
        header.append(&term_icon);

        let (init_parent, init_name) = split_display_path(&initial_dir);
        let path_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(0)
            .valign(Align::Center)
            .build();
        let cwd_parent_label = Label::builder()
            .label(&init_parent)
            .visible(!init_parent.is_empty())
            .halign(Align::Start)
            .ellipsize(pango::EllipsizeMode::Start)
            .max_width_chars(36)
            .css_classes(["branches-terminal-cwd-parent"])
            .build();
        let cwd_name_label = Label::builder()
            .label(&init_name)
            .halign(Align::Start)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["branches-terminal-cwd"])
            .build();
        path_box.append(&cwd_parent_label);
        path_box.append(&cwd_name_label);
        header.append(&path_box);

        let init_branch = read_git_branch(&initial_dir);
        let git_branch_label = Label::builder()
            .label(
                init_branch
                    .as_deref()
                    .map(|b| format!("⎇ {}", b))
                    .unwrap_or_default(),
            )
            .visible(init_branch.is_some())
            .halign(Align::Start)
            .css_classes(["branches-terminal-git-pill"])
            .build();
        header.append(&git_branch_label);

        let proc_label = Label::builder()
            .label("shell")
            .halign(Align::Start)
            .css_classes(["branches-terminal-proc-pill"])
            .build();
        header.append(&proc_label);

        let jump_to_shell_btn = Button::builder()
            .label(t("branches.terminal.open_in_branches"))
            .tooltip_text(t("branches.terminal.open_in_branches_tooltip"))
            .has_frame(false)
            .visible(false)
            .css_classes(["branches-terminal-jump-btn"])
            .build();
        header.append(&jump_to_shell_btn);

        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);

        let clear_btn = Button::builder()
            .icon_name("edit-clear-symbolic")
            .tooltip_text(t("branches.terminal.clear_tooltip"))
            .has_frame(false)
            .css_classes(["branches-terminal-header-btn"])
            .build();
        header.append(&clear_btn);

        let external_btn = Button::builder()
            .icon_name("window-new-symbolic")
            .tooltip_text(t("branches.terminal.external_tooltip"))
            .has_frame(false)
            .css_classes(["branches-terminal-header-btn"])
            .build();
        header.append(&external_btn);

        let close_btn = Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(t("branches.terminal.close_tooltip"))
            .has_frame(false)
            .css_classes(["branches-terminal-header-btn"])
            .build();
        header.append(&close_btn);

        drawer_box.append(&header);

        // 3. Lienzo de la terminal (Cairo + Pango)
        let canvas = DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .can_focus(true)
            .css_classes(["branches-terminal-canvas"])
            .build();
        canvas.set_cursor_from_name(Some("text"));
        drawer_box.append(&canvas);

        revealer.set_child(Some(&drawer_box));

        let runtime = Rc::new(RefCell::new(TerminalRuntime {
            pty: None,
            grid: TerminalGrid::new(12, 80),
            last_known_cwd: initial_dir.clone(),
            branches_cwd: initial_dir,
            pending_sync_cwd: None,
            silent_sync_started: None,
            silent_sync_buf: Vec::new(),
            selection: None,
            selecting: false,
            char_w: 8.0,
            line_h: 17.0,
            ascent: 13.0,
            cursor_blink_on: true,
            focused: false,
            poll_source: None,
            blink_source: None,
            meta_source: None,
        }));

        let drawer_height = Rc::new(Cell::new(initial_height));
        let is_open = Rc::new(Cell::new(false));

        let drawer = Rc::new(Self {
            revealer,
            drawer_box,
            canvas,
            cwd_parent_label,
            cwd_name_label,
            git_branch_label,
            proc_label,
            jump_to_shell_btn,
            drawer_height,
            is_open,
            runtime,
            on_open_changed,
            on_navigate_branches,
        });

        drawer.wire_events(&resize_handle, &clear_btn, &external_btn, &close_btn);
        drawer
    }

    pub fn widget(&self) -> &gtk4::Widget {
        self.revealer.upcast_ref()
    }

    pub fn is_focused(&self) -> bool {
        self.canvas.has_focus()
    }

    pub fn set_sidebar_inset(&self, inset: i32) {
        self.revealer.set_margin_start(inset.max(0));
    }

    pub fn toggle(self: &Rc<Self>, active_folder: &Path) {
        if self.is_open.get() {
            self.hide();
        } else {
            self.open(active_folder);
        }
    }

    pub fn open(self: &Rc<Self>, active_folder: &Path) {
        self.is_open.set(true);
        self.revealer.set_reveal_child(true);
        (self.on_open_changed)(true);

        {
            let mut rt = self.runtime.borrow_mut();
            rt.branches_cwd = active_folder.to_path_buf();
        }
        let had_pty = self.runtime.borrow().pty.is_some();
        if !had_pty {
            self.spawn_pty_in(active_folder);
        } else {
            self.sync_to_branches_folder(active_folder);
        }

        let canvas_ref = self.canvas.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
            canvas_ref.grab_focus();
            canvas_ref.queue_draw();
        });
    }

    pub fn hide(&self) {
        if !self.is_open.get() {
            return;
        }
        self.is_open.set(false);
        self.revealer.set_reveal_child(false);
        (self.on_open_changed)(false);
    }

    /// Termina limpiamente el PTY al cerrar la ventana (sin dejar procesos zombis).
    pub fn shutdown(&self) {
        let mut rt = self.runtime.borrow_mut();
        rt.stop_sources();
        rt.pty = None;
    }

    /// Llamado cuando el usuario navega a otra carpeta en Branches.
    pub fn sync_to_branches_folder(&self, target: &Path) {
        if !target.is_dir() {
            return;
        }
        {
            let mut rt = self.runtime.borrow_mut();
            rt.branches_cwd = target.to_path_buf();
            rt.pending_sync_cwd = Some(target.to_path_buf());
        }
        self.try_flush_pending_sync_cwd();
    }

    fn try_flush_pending_sync_cwd(&self) {
        if !self.is_open.get() {
            return;
        }
        let mut rt = self.runtime.borrow_mut();
        if rt.silent_sync_started.is_some() {
            return;
        }
        let Some(target) = rt.pending_sync_cwd.clone() else {
            return;
        };
        if !target.is_dir() || rt.grid.is_alt_screen() {
            return;
        }
        let current_shell_cwd = rt
            .pty
            .as_ref()
            .and_then(|p| p.proc_cwd())
            .or_else(|| rt.grid.reported_cwd.clone())
            .unwrap_or_else(|| rt.last_known_cwd.clone());
        if paths_equivalent(&current_shell_cwd, &target) {
            rt.pending_sync_cwd = None;
            rt.last_known_cwd = target;
            self.jump_to_shell_btn.set_visible(false);
            return;
        }
        let can_send = rt.pty.as_ref().map(|p| p.is_shell_idle()).unwrap_or(false);
        if can_send {
            let Some(escaped_target) = shell_escape_path_safe(&target) else {
                tracing::warn!(
                    "🔒 [SECURITY] Auto-sync de terminal omitido por caracteres de control en ruta: {:?}",
                    target
                );
                rt.pending_sync_cwd = None;
                return;
            };
            let cmd = format!(
                "\x15 cd -- {} 2>/dev/null; printf '\\033]1337;MalusSyncDone\\007'\r",
                escaped_target
            );
            rt.silent_sync_started = Some(std::time::Instant::now());
            rt.silent_sync_buf.clear();
            if let Some(ref pty) = rt.pty {
                pty.write_bytes(cmd.as_bytes());
            }
            rt.pending_sync_cwd = None;
            rt.last_known_cwd = target.clone();
            rt.grid.reported_cwd = Some(target.clone());
            self.update_cwd_header(&target);
            self.jump_to_shell_btn.set_visible(false);
        }
    }

    fn spawn_pty_in(self: &Rc<Self>, dir: &Path) {
        let safe_dir = if dir.is_dir() {
            dir.to_path_buf()
        } else {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/"))
        };

        let (rows, cols) = {
            let rt = self.runtime.borrow();
            let w = self.canvas.width().max(640) as f64;
            let h = self.canvas.height().max(self.drawer_height.get() - 36) as f64;
            let c = (((w - PAD_X * 2.0) / rt.char_w).floor() as usize).max(20);
            let r = (((h - PAD_Y * 2.0) / rt.line_h).floor() as usize).max(4);
            (r, c)
        };

        match PtySession::spawn(&safe_dir, rows as u16, cols as u16) {
            Ok(pty) => {
                {
                    let mut rt = self.runtime.borrow_mut();
                    rt.stop_sources();
                    rt.grid = TerminalGrid::new(rows, cols);
                    rt.last_known_cwd = safe_dir.clone();
                    rt.selection = None;
                    rt.selecting = false;
                    rt.pty = Some(pty);
                }
                self.update_cwd_header(&safe_dir);
                self.jump_to_shell_btn.set_visible(false);
                self.start_timers();
            }
            Err(err) => {
                let mut rt = self.runtime.borrow_mut();
                rt.grid = TerminalGrid::new(rows, cols);
                rt.grid
                    .feed(format!("\x1b[31mError iniciando terminal: {}\x1b[0m\r\n", err).as_bytes());
                self.canvas.queue_draw();
            }
        }
    }

    /// Espera a que el PTY tenga datos (o se cierre) sin despertar mientras tanto.
    fn watch_pty(self: &Rc<Self>) {
        let Some(fd) = self.runtime.borrow().pty.as_ref().map(|p| p.raw_fd()) else {
            return;
        };
        let weak = Rc::downgrade(self);
        let ready = glib::IOCondition::IN | glib::IOCondition::HUP | glib::IOCondition::ERR;
        let id = glib::unix_fd_add_local(fd, ready, move |_, _| {
            if let Some(drawer) = weak.upgrade() {
                drawer.runtime.borrow_mut().poll_source = None;
                if drawer.pump_pty() != PtyPump::Exited {
                    drawer.poll_pty_again();
                }
            }
            glib::ControlFlow::Break
        });
        self.runtime.borrow_mut().poll_source = Some(id);
    }

    /// Mientras lleguen datos se lee cada [`PTY_BURST_INTERVAL`], no con cada escritura: así un
    /// programa que escribe sin parar no acapara la ventana. Al agotarse, se vuelve a esperar.
    fn poll_pty_again(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(PTY_BURST_INTERVAL, move || {
            let Some(drawer) = weak.upgrade() else {
                return;
            };
            drawer.runtime.borrow_mut().poll_source = None;
            match drawer.pump_pty() {
                PtyPump::Data => drawer.poll_pty_again(),
                PtyPump::Idle => drawer.watch_pty(),
                PtyPump::Exited => {}
            }
        });
        self.runtime.borrow_mut().poll_source = Some(id);
    }

    /// Lee lo que haya en el PTY (con tope) y lo lleva a la cuadrícula.
    fn pump_pty(&self) -> PtyPump {
        let mut buf = Vec::new();
        let mut got_data = false;
        let mut closed = false;
        let mut need_redraw = false;

        {
            let mut rt = self.runtime.borrow_mut();
            let status = if let Some(ref mut pty) = rt.pty {
                pty.read_available(&mut buf)
            } else {
                PtyReadStatus::Closed
            };
            match status {
                PtyReadStatus::Data => {
                    got_data = true;
                    if let Some(started) = rt.silent_sync_started {
                        rt.silent_sync_buf.extend_from_slice(&buf);
                        if let Some(pos) =
                            find_subsequence(&rt.silent_sync_buf, SILENT_SYNC_SENTINEL)
                        {
                            let after_idx = pos + SILENT_SYNC_SENTINEL.len();
                            let mut tail = &rt.silent_sync_buf[after_idx..];
                            if let Some(rest) = tail.strip_prefix(b"\r\n") {
                                tail = rest;
                            } else if let Some(rest) = tail.strip_prefix(b"\n") {
                                tail = rest;
                            }
                            let tail_owned = tail.to_vec();
                            rt.silent_sync_started = None;
                            rt.silent_sync_buf.clear();
                            rt.grid.clear_current_line_and_carriage_return();
                            rt.grid.feed(&tail_owned);
                            need_redraw = true;
                        } else if started.elapsed()
                            >= std::time::Duration::from_millis(SILENT_SYNC_TIMEOUT_MS)
                        {
                            rt.silent_sync_started = None;
                            rt.silent_sync_buf.clear();
                            need_redraw = true;
                        }
                    } else {
                        rt.grid.feed(&buf);
                        need_redraw = true;
                    }
                    let replies = rt.grid.take_replies();
                    if !replies.is_empty() {
                        if let Some(ref pty) = rt.pty {
                            for rep in replies {
                                pty.write_bytes(&rep);
                            }
                        }
                    }
                }
                PtyReadStatus::Empty => {
                    if let Some(started) = rt.silent_sync_started {
                        if started.elapsed()
                            >= std::time::Duration::from_millis(SILENT_SYNC_TIMEOUT_MS)
                        {
                            rt.silent_sync_started = None;
                            rt.silent_sync_buf.clear();
                        }
                    }
                }
                PtyReadStatus::Closed => {
                    rt.stop_sources();
                    rt.pty = None;
                    closed = true;
                }
            }
        }

        if closed {
            self.hide();
            return PtyPump::Exited;
        }
        if need_redraw {
            self.canvas.queue_draw();
        }
        if got_data {
            PtyPump::Data
        } else {
            PtyPump::Idle
        }
    }

    fn start_timers(self: &Rc<Self>) {
        self.watch_pty();

        let weak_meta = Rc::downgrade(self);
        let meta_id = glib::timeout_add_local(META_REFRESH_INTERVAL, move || {
            let Some(drawer) = weak_meta.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // También detecta que el shell terminó dejando el PTY abierto en otro proceso.
            if drawer.pump_pty() == PtyPump::Exited {
                return glib::ControlFlow::Break;
            }
            drawer.try_flush_pending_sync_cwd();
            drawer.refresh_header_metadata();
            glib::ControlFlow::Continue
        });

        let weak_blink = Rc::downgrade(self);
        let blink_id = glib::timeout_add_local(std::time::Duration::from_millis(530), move || {
            let Some(drawer) = weak_blink.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let redraw = {
                let mut rt = drawer.runtime.borrow_mut();
                if rt.pty.is_none() {
                    rt.blink_source = None;
                    return glib::ControlFlow::Break;
                }
                if rt.focused && drawer.is_open.get() {
                    rt.cursor_blink_on = !rt.cursor_blink_on;
                    true
                } else {
                    if !rt.cursor_blink_on {
                        rt.cursor_blink_on = true;
                        true
                    } else {
                        false
                    }
                }
            };
            if redraw {
                drawer.canvas.queue_draw();
            }
            glib::ControlFlow::Continue
        });

        let mut rt = self.runtime.borrow_mut();
        rt.meta_source = Some(meta_id);
        rt.blink_source = Some(blink_id);
    }

    fn refresh_header_metadata(&self) {
        let (cwd_opt, proc_opt, branches_cwd) = {
            let mut rt = self.runtime.borrow_mut();
            let cwd = rt
                .pty
                .as_ref()
                .and_then(|p| p.proc_cwd())
                .or_else(|| rt.grid.reported_cwd.clone());
            if let Some(ref c) = cwd {
                rt.last_known_cwd = c.clone();
            }
            let proc_name = rt.pty.as_ref().and_then(|p| p.foreground_process_name());
            (cwd, proc_name, rt.branches_cwd.clone())
        };
        if let Some(cwd) = cwd_opt {
            self.update_cwd_header(&cwd);
            let differs = cwd.is_dir() && !paths_equivalent(&cwd, &branches_cwd);
            self.jump_to_shell_btn.set_visible(differs);
        }
        if let Some(proc_name) = proc_opt {
            self.proc_label.set_label(&proc_name);
        }
    }

    fn update_cwd_header(&self, dir: &Path) {
        let (parent, name) = split_display_path(dir);
        self.cwd_parent_label.set_label(&parent);
        self.cwd_parent_label.set_visible(!parent.is_empty());
        self.cwd_name_label.set_label(&name);
        if let Some(branch) = read_git_branch(dir) {
            self.git_branch_label.set_label(&format!("⎇ {}", branch));
            self.git_branch_label.set_visible(true);
        } else {
            self.git_branch_label.set_visible(false);
        }
    }

    fn write_input(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        {
            let mut rt = self.runtime.borrow_mut();
            rt.grid.reset_scroll();
            rt.selection = None;
            rt.cursor_blink_on = true;
            if let Some(ref pty) = rt.pty {
                pty.write_bytes(bytes);
            }
        }
        self.canvas.queue_draw();
    }

    fn copy_selection(&self) -> bool {
        let text = {
            let rt = self.runtime.borrow();
            rt.selection
                .map(|(a, b)| rt.grid.extract_text_range(a, b))
                .unwrap_or_default()
        };
        if !text.is_empty() {
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&text);
            }
            true
        } else {
            false
        }
    }

    fn paste_from_clipboard(self: &Rc<Self>) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let weak = Rc::downgrade(self);
        display
            .clipboard()
            .read_text_async(gtk4::gio::Cancellable::NONE, move |res| {
                if let Ok(Some(text)) = res {
                    if let Some(drawer) = weak.upgrade() {
                        let bracketed = drawer.runtime.borrow().grid.bracketed_paste;
                        let payload = paste_payload(&text, bracketed);
                        drawer.write_input(&payload);
                    }
                }
            });
    }

    fn clear_terminal(&self) {
        {
            let mut rt = self.runtime.borrow_mut();
            rt.grid.clear_scrollback_and_screen();
            rt.selection = None;
            if let Some(ref pty) = rt.pty {
                pty.write_bytes(b"\x0c");
            }
        }
        self.canvas.queue_draw();
    }

    fn open_external_terminal(&self) {
        let cwd = self.runtime.borrow().last_known_cwd.clone();
        crate::fs_backend::open_in_terminal(&cwd);
    }

    fn wire_events(
        self: &Rc<Self>,
        resize_handle: &GtkBox,
        clear_btn: &Button,
        external_btn: &Button,
        close_btn: &Button,
    ) {
        // 1. Redimensionado vertical del drawer en coordenadas estacionarias de ventana (sin temblor)
        {
            let drag = GestureDrag::new();
            let start_h = Rc::new(Cell::new(self.drawer_height.get()));
            let start_win_y = Rc::new(Cell::new(0.0f64));
            let handle_b = resize_handle.clone();
            let h_cell = self.drawer_height.clone();
            let sh_b = start_h.clone();
            let sy_b = start_win_y.clone();
            drag.connect_drag_begin(move |_, x, y| {
                sh_b.set(h_cell.get());
                if let Some(root) = handle_b.root() {
                    let root_w: gtk4::Widget = root.upcast();
                    if let Some(pt) = handle_b.compute_point(
                        &root_w,
                        &gtk4::graphene::Point::new(x as f32, y as f32),
                    ) {
                        sy_b.set(pt.y() as f64);
                    }
                }
            });
            let handle_u = resize_handle.clone();
            let sh_u = start_h.clone();
            let sy_u = start_win_y.clone();
            let h_u = self.drawer_height.clone();
            let box_u = self.drawer_box.clone();
            drag.connect_drag_update(move |gesture, dx, dy| {
                let Some((sx, sy)) = gesture.start_point() else {
                    return;
                };
                let Some(root) = handle_u.root() else {
                    return;
                };
                let root_w: gtk4::Widget = root.upcast();
                let Some(pt) = handle_u.compute_point(
                    &root_w,
                    &gtk4::graphene::Point::new((sx + dx) as f32, (sy + dy) as f32),
                ) else {
                    return;
                };
                let delta_y = (pt.y() as f64 - sy_u.get()).round() as i32;
                let max_h = ((root_w.height() * 65) / 100)
                    .clamp(MIN_DRAWER_HEIGHT + 40, MAX_DRAWER_HEIGHT);
                let next = (sh_u.get() - delta_y).clamp(MIN_DRAWER_HEIGHT, max_h);
                if next != h_u.get() {
                    h_u.set(next);
                    box_u.set_height_request(next);
                }
            });
            let h_e = self.drawer_height.clone();
            drag.connect_drag_end(move |_, _, _| {
                let final_h = h_e.get() as u32;
                let mut cfg = BranchesConfig::load();
                if cfg.terminal_drawer_height != final_h {
                    cfg.terminal_drawer_height = final_h;
                    let _ = cfg.save();
                }
            });
            resize_handle.add_controller(drag);
        }

        // 2. Botones de la cabecera
        {
            let weak = Rc::downgrade(self);
            self.jump_to_shell_btn.connect_clicked(move |_| {
                if let Some(d) = weak.upgrade() {
                    let cwd = d.runtime.borrow().last_known_cwd.clone();
                    if cwd.is_dir() {
                        (d.on_navigate_branches)(cwd);
                    }
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            clear_btn.connect_clicked(move |_| {
                if let Some(d) = weak.upgrade() {
                    d.clear_terminal();
                    d.canvas.grab_focus();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            external_btn.connect_clicked(move |_| {
                if let Some(d) = weak.upgrade() {
                    d.open_external_terminal();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            close_btn.connect_clicked(move |_| {
                if let Some(d) = weak.upgrade() {
                    d.hide();
                }
            });
        }

        // 3. Renderizado Cairo/Pango del lienzo
        {
            let rt_draw = self.runtime.clone();
            self.canvas.set_draw_func(move |area, cr, width, height| {
                draw_terminal_canvas(area, cr, width as f64, height as f64, &rt_draw);
            });
        }

        // Redibujar al cambiar tema claro/oscuro
        {
            let canvas_weak = self.canvas.downgrade();
            libadwaita::StyleManager::default().connect_dark_notify(move |_| {
                if let Some(c) = canvas_weak.upgrade() {
                    c.queue_draw();
                }
            });
        }

        // 4. Resize del lienzo -> recalcular filas/columnas y enviar TIOCSWINSZ
        {
            let rt_res = self.runtime.clone();
            self.canvas.connect_resize(move |_area, width, height| {
                let mut rt = rt_res.borrow_mut();
                if width <= 20 || height <= 20 {
                    return;
                }
                let cols = (((width as f64 - PAD_X * 2.0) / rt.char_w).floor() as usize).max(10);
                let rows = (((height as f64 - PAD_Y * 2.0) / rt.line_h).floor() as usize).max(2);
                if rows != rt.grid.rows || cols != rt.grid.cols {
                    rt.grid.resize(rows, cols);
                    if let Some(ref pty) = rt.pty {
                        pty.resize(rows as u16, cols as u16);
                    }
                }
            });
        }

        // 5. Foco del lienzo
        {
            let focus_ctrl = EventControllerFocus::new();
            let rt_e = self.runtime.clone();
            let c_e = self.canvas.clone();
            focus_ctrl.connect_enter(move |_| {
                {
                    let mut rt = rt_e.borrow_mut();
                    rt.focused = true;
                    rt.cursor_blink_on = true;
                }
                c_e.queue_draw();
            });
            let rt_l = self.runtime.clone();
            let c_l = self.canvas.clone();
            focus_ctrl.connect_leave(move |_| {
                {
                    let mut rt = rt_l.borrow_mut();
                    rt.focused = false;
                    rt.cursor_blink_on = true;
                }
                c_l.queue_draw();
            });
            self.canvas.add_controller(focus_ctrl);
        }

        // 6. Teclado completo
        {
            let key_ctrl = EventControllerKey::new();
            let weak = Rc::downgrade(self);
            key_ctrl.connect_key_pressed(move |_, keyval, _keycode, state| {
                let Some(d) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
                let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
                let alt = state.contains(gdk::ModifierType::ALT_MASK);
                let command = state.intersects(
                    gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK,
                );
                let use_super_as_command = InputConfig::load().use_super_as_command;

                // Atajo Ctrl+` para ocultar la terminal
                if ctrl && !shift && !alt && matches!(keyval, gdk::Key::grave | gdk::Key::asciitilde) {
                    d.hide();
                    return glib::Propagation::Stop;
                }
                let copy_shortcut = if use_super_as_command {
                    (command
                        && !ctrl
                        && !alt
                        && matches!(keyval, gdk::Key::C | gdk::Key::c))
                        || (ctrl && shift && matches!(keyval, gdk::Key::C | gdk::Key::c))
                } else {
                    ctrl && matches!(keyval, gdk::Key::C | gdk::Key::c)
                };
                if copy_shortcut && d.copy_selection() {
                    return glib::Propagation::Stop;
                }
                let paste_shortcut = if use_super_as_command {
                    (command && !ctrl && !alt)
                        && matches!(keyval, gdk::Key::V | gdk::Key::v)
                        || (ctrl && shift && matches!(keyval, gdk::Key::V | gdk::Key::v))
                } else {
                    ctrl && matches!(keyval, gdk::Key::V | gdk::Key::v)
                };
                if paste_shortcut || (shift && !ctrl && keyval == gdk::Key::Insert) {
                    d.paste_from_clipboard();
                    return glib::Propagation::Stop;
                }
                if shift && !ctrl && keyval == gdk::Key::Page_Up {
                    {
                        let mut rt = d.runtime.borrow_mut();
                        let step = (rt.grid.rows / 2).max(3);
                        rt.grid.scroll_up(step);
                    }
                    d.canvas.queue_draw();
                    return glib::Propagation::Stop;
                }
                if shift && !ctrl && keyval == gdk::Key::Page_Down {
                    {
                        let mut rt = d.runtime.borrow_mut();
                        let step = (rt.grid.rows / 2).max(3);
                        rt.grid.scroll_down(step);
                    }
                    d.canvas.queue_draw();
                    return glib::Propagation::Stop;
                }

                let app_cursor = d.runtime.borrow().grid.app_cursor_keys;
                if let Some(seq) = translate_key_to_pty(keyval, state, app_cursor) {
                    d.write_input(&seq);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            self.canvas.add_controller(key_ctrl);
        }

        // 7. Clic, selección con ratón y menú contextual
        {
            let sel_drag = GestureDrag::new();
            sel_drag.set_button(gdk::BUTTON_PRIMARY);
            sel_drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let anchor = Rc::new(Cell::new((0usize, 0usize)));
            let anchor_b = anchor.clone();
            let weak_b = Rc::downgrade(self);
            sel_drag.connect_drag_begin(move |gesture, x, y| {
                let Some(d) = weak_b.upgrade() else {
                    return;
                };
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                d.canvas.grab_focus();
                let mut rt = d.runtime.borrow_mut();
                let pos = pixel_to_cell(&rt, x, y);
                anchor_b.set(pos);
                rt.selecting = true;
                rt.selection = Some((pos, pos));
                drop(rt);
                d.canvas.queue_draw();
            });
            let anchor_u = anchor.clone();
            let weak_u = Rc::downgrade(self);
            sel_drag.connect_drag_update(move |gesture, dx, dy| {
                let Some(d) = weak_u.upgrade() else {
                    return;
                };
                let Some((sx, sy)) = gesture.start_point() else {
                    return;
                };
                let mut rt = d.runtime.borrow_mut();
                if !rt.selecting {
                    return;
                }
                let head = pixel_to_cell(&rt, sx + dx, sy + dy);
                rt.selection = Some((anchor_u.get(), head));
                drop(rt);
                d.canvas.queue_draw();
            });
            let weak_e = Rc::downgrade(self);
            sel_drag.connect_drag_end(move |_, _, _| {
                if let Some(d) = weak_e.upgrade() {
                    d.runtime.borrow_mut().selecting = false;
                    d.canvas.queue_draw();
                }
            });
            self.canvas.add_controller(sel_drag);
        }
        {
            let rclick = GestureClick::new();
            rclick.set_button(gdk::BUTTON_SECONDARY);
            let weak = Rc::downgrade(self);
            rclick.connect_pressed(move |_, _, x, y| {
                let Some(d) = weak.upgrade() else {
                    return;
                };
                d.show_context_menu(x, y);
            });
            self.canvas.add_controller(rclick);
        }

        // 8. Rueda del ratón -> scrollback o flechas en pantalla alternativa
        {
            let scroll = EventControllerScroll::new(EventControllerScrollFlags::VERTICAL);
            let weak = Rc::downgrade(self);
            scroll.connect_scroll(move |_, _dx, dy| {
                let Some(d) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let is_alt = d.runtime.borrow().grid.is_alt_screen();
                if is_alt {
                    let seq: &[u8] = if dy < 0.0 { b"\x1b[A" } else { b"\x1b[B" };
                    d.write_input(seq);
                    return glib::Propagation::Stop;
                }
                {
                    let mut rt = d.runtime.borrow_mut();
                    let lines = (dy.abs().ceil() as usize * 3).max(1);
                    if dy < 0.0 {
                        rt.grid.scroll_up(lines);
                    } else if dy > 0.0 {
                        rt.grid.scroll_down(lines);
                    }
                }
                d.canvas.queue_draw();
                glib::Propagation::Stop
            });
            self.canvas.add_controller(scroll);
        }

        // 9. Drag & Drop de archivos/carpetas desde Branches -> insertar rutas escapadas
        {
            let drop_target = DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
            let box_e = self.drawer_box.clone();
            drop_target.connect_enter(move |_, _, _| {
                box_e.add_css_class("drop-hover");
                gdk::DragAction::COPY
            });
            let box_l = self.drawer_box.clone();
            drop_target.connect_leave(move |_| {
                box_l.remove_css_class("drop-hover");
            });
            let box_d = self.drawer_box.clone();
            let weak = Rc::downgrade(self);
            drop_target.connect_drop(move |_, value, _, _| {
                box_d.remove_css_class("drop-hover");
                let Some(d) = weak.upgrade() else {
                    return false;
                };
                let Ok(file_list) = value.get::<gdk::FileList>() else {
                    return false;
                };
                let escaped: Vec<String> = file_list
                    .files()
                    .into_iter()
                    .filter_map(|f| f.path())
                    .filter_map(|p| shell_escape_path_safe(&p))
                    .collect();
                if escaped.is_empty() {
                    return false;
                }
                let text = format!("{} ", escaped.join(" "));
                d.write_input(&paste_payload(&text, false));
                d.canvas.grab_focus();
                true
            });
            self.canvas.add_controller(drop_target);
        }
    }

    fn show_context_menu(self: &Rc<Self>, x: f64, y: f64) {
        let pop = Popover::builder()
            .autohide(true)
            .pointing_to(&gdk::Rectangle::new(x as i32, y as i32, 1, 1))
            .css_classes(["malus-popover-menu"])
            .build();
        pop.set_parent(&self.canvas);
        pop.connect_closed(|p| p.unparent());

        let menu = GtkBox::new(Orientation::Vertical, 2);
        let has_sel = self.runtime.borrow().selection.is_some();

        let add_item = |label: &str, sensitive: bool, cb: Box<dyn Fn()>| {
            let btn = Button::builder()
                .label(label)
                .has_frame(false)
                .sensitive(sensitive)
                .css_classes(["malus-menu-item"])
                .build();
            if let Some(child) = btn.child().and_downcast::<Label>() {
                child.set_xalign(0.0);
            }
            let p_ref = pop.clone();
            btn.connect_clicked(move |_| {
                p_ref.popdown();
                cb();
            });
            menu.append(&btn);
        };

        let d_copy = Rc::downgrade(self);
        add_item(
            t("branches.terminal.menu_copy"),
            has_sel,
            Box::new(move || {
                if let Some(d) = d_copy.upgrade() {
                    d.copy_selection();
                }
            }),
        );

        let d_paste = Rc::downgrade(self);
        add_item(
            t("branches.terminal.menu_paste"),
            true,
            Box::new(move || {
                if let Some(d) = d_paste.upgrade() {
                    d.paste_from_clipboard();
                    d.canvas.grab_focus();
                }
            }),
        );

        let d_clear = Rc::downgrade(self);
        add_item(
            t("branches.terminal.menu_clear"),
            true,
            Box::new(move || {
                if let Some(d) = d_clear.upgrade() {
                    d.clear_terminal();
                    d.canvas.grab_focus();
                }
            }),
        );

        let d_ext = Rc::downgrade(self);
        add_item(
            t("branches.terminal.menu_open_external"),
            true,
            Box::new(move || {
                if let Some(d) = d_ext.upgrade() {
                    d.open_external_terminal();
                }
            }),
        );

        malus_de_ui::popover::set_content(&pop, &menu);
        pop.popup();
    }
}

fn draw_terminal_canvas(
    area: &DrawingArea,
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    rt_cell: &Rc<RefCell<TerminalRuntime>>,
) {
    let is_dark = libadwaita::StyleManager::default().is_dark();
    // Fondo esmerilado: sin relleno propio, se ve el desenfoque + velo del pie flotante.
    // Con «Reducir transparencia» se pinta el fondo opaco del tema de la terminal.
    if crate::BRANCHES_REDUCE_TRANSPARENCY.load(std::sync::atomic::Ordering::Relaxed) {
        let (bg_r, bg_g, bg_b) = resolve_color_rgb(TermColor::DefaultBg, is_dark);
        cr.set_source_rgb(bg_r, bg_g, bg_b);
        let _ = cr.paint();
    }

    let pango_ctx = area.pango_context();
    let mut font_desc = pango::FontDescription::from_string(
        "JetBrains Mono, Adwaita Mono, Cascadia Mono, Monospace 10",
    );
    let layout = pango::Layout::new(&pango_ctx);
    layout.set_font_description(Some(&font_desc));
    layout.set_text("M");
    let (ink_w, ink_h) = layout.pixel_size();
    let char_w = (ink_w as f64).max(7.0);
    let line_h = ((ink_h as f64) * 1.28).ceil().max(17.0);
    let ascent = (layout.baseline() as f64 / pango::SCALE as f64).max(12.0);

    {
        let mut rt = rt_cell.borrow_mut();
        if (rt.char_w - char_w).abs() > 0.25 || (rt.line_h - line_h).abs() > 0.25 {
            rt.char_w = char_w;
            rt.line_h = line_h;
            rt.ascent = ascent;
            let cols = (((w - PAD_X * 2.0) / char_w).floor() as usize).max(10);
            let rows = (((h - PAD_Y * 2.0) / line_h).floor() as usize).max(2);
            if rows != rt.grid.rows || cols != rt.grid.cols {
                rt.grid.resize(rows, cols);
                if let Some(ref pty) = rt.pty {
                    pty.resize(rows as u16, cols as u16);
                }
            }
        }
    }

    let rt = rt_cell.borrow();
    let (ar, ag, ab) = malus_de_common::config::load_accent_color();
    let sel_norm = rt
        .selection
        .map(|(a, b)| if a <= b { (a, b) } else { (b, a) });

    // 1. Fondos de celda + selección + texto
    for r in 0..rt.grid.rows {
        let Some(row_cells) = rt.grid.visible_row(r) else {
            continue;
        };
        let y = PAD_Y + r as f64 * line_h;
        if y > h {
            break;
        }

        for (c, cell) in row_cells.iter().enumerate() {
            let x = PAD_X + c as f64 * char_w;
            if x > w {
                break;
            }
            let selected = sel_norm
                .map(|(a, b)| (r, c) >= a && (r, c) <= b)
                .unwrap_or(false);

            let (mut fg_c, mut bg_c) = (cell.fg, cell.bg);
            if cell.flags.has(CellFlags::INVERSE) {
                std::mem::swap(&mut fg_c, &mut bg_c);
            }

            if selected {
                cr.set_source_rgba(ar, ag, ab, if is_dark { 0.36 } else { 0.25 });
                cr.rectangle(x, y, char_w + 0.5, line_h);
                let _ = cr.fill();
            } else if bg_c != TermColor::DefaultBg {
                let (br, bg, bb) = resolve_color_rgb(bg_c, is_dark);
                cr.set_source_rgb(br, bg, bb);
                cr.rectangle(x, y, char_w + 0.5, line_h);
                let _ = cr.fill();
            }

            if cell.ch != ' ' {
                let (fr, fg, fb) = resolve_color_rgb(fg_c, is_dark);
                let alpha = if cell.flags.has(CellFlags::DIM) {
                    0.62
                } else {
                    1.0
                };
                cr.set_source_rgba(fr, fg, fb, alpha);
                font_desc.set_weight(if cell.flags.has(CellFlags::BOLD) {
                    pango::Weight::Bold
                } else {
                    pango::Weight::Normal
                });
                font_desc.set_style(if cell.flags.has(CellFlags::ITALIC) {
                    pango::Style::Italic
                } else {
                    pango::Style::Normal
                });
                layout.set_font_description(Some(&font_desc));
                let mut tmp = [0u8; 4];
                layout.set_text(cell.ch.encode_utf8(&mut tmp));
                cr.move_to(x, y);
                pango_show_layout(cr, &layout);
            }

            if cell.flags.has(CellFlags::UNDERLINE) {
                let (fr, fg, fb) = resolve_color_rgb(fg_c, is_dark);
                cr.set_source_rgba(fr, fg, fb, 0.9);
                cr.set_line_width(1.0);
                cr.move_to(x, y + ascent + 2.0);
                cr.line_to(x + char_w, y + ascent + 2.0);
                let _ = cr.stroke();
            }
            if cell.flags.has(CellFlags::STRIKE) {
                let (fr, fg, fb) = resolve_color_rgb(fg_c, is_dark);
                cr.set_source_rgba(fr, fg, fb, 0.85);
                cr.set_line_width(1.0);
                cr.move_to(x, y + line_h * 0.52);
                cr.line_to(x + char_w, y + line_h * 0.52);
                let _ = cr.stroke();
            }
        }
    }

    // 2. Cursor redondeado (solo cuando estamos al fondo del scrollback)
    if rt.grid.cursor_visible && rt.grid.scroll_offset == 0 {
        let cx = PAD_X + rt.grid.cursor_col as f64 * char_w;
        let cy = PAD_Y + rt.grid.cursor_row as f64 * line_h;
        if rt.focused {
            if rt.cursor_blink_on {
                cr.set_source_rgba(ar, ag, ab, 0.92);
                draw_rounded_rect(cr, cx, cy + 1.5, 2.2, line_h - 3.0, 1.1);
                let _ = cr.fill();
            }
        } else {
            cr.set_source_rgba(ar, ag, ab, 0.50);
            cr.set_line_width(1.0);
            draw_rounded_rect(cr, cx + 0.5, cy + 2.0, char_w - 1.0, line_h - 4.0, 2.0);
            let _ = cr.stroke();
        }
    }

    // 3. Cápsula de desplazamiento redondeada cuando hay scrollback desplazado
    let sb_len = rt.grid.scrollback_len();
    if sb_len > 0 && rt.grid.scroll_offset > 0 {
        let total = (sb_len + rt.grid.rows) as f64;
        let thumb_h = ((rt.grid.rows as f64 / total) * (h - 14.0)).clamp(26.0, h - 18.0);
        let frac = 1.0 - (rt.grid.scroll_offset as f64 / sb_len as f64);
        let thumb_y = 7.0 + frac * (h - 14.0 - thumb_h);
        if is_dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.28);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.22);
        }
        draw_rounded_rect(cr, w - 8.0, thumb_y, 4.5, thumb_h, 2.25);
        let _ = cr.fill();
    }
}

fn draw_rounded_rect(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let rad = r.min(w * 0.5).min(h * 0.5);
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - rad, y + rad, rad, -0.5 * pi, 0.0);
    cr.arc(x + w - rad, y + h - rad, rad, 0.0, 0.5 * pi);
    cr.arc(x + rad, y + h - rad, rad, 0.5 * pi, pi);
    cr.arc(x + rad, y + rad, rad, pi, 1.5 * pi);
    cr.close_path();
}

fn pixel_to_cell(rt: &TerminalRuntime, x: f64, y: f64) -> (usize, usize) {
    let col = (((x - PAD_X).max(0.0) / rt.char_w).floor() as usize)
        .min(rt.grid.cols.saturating_sub(1));
    let row = (((y - PAD_Y).max(0.0) / rt.line_h).floor() as usize)
        .min(rt.grid.rows.saturating_sub(1));
    (row, col)
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn paths_equivalent(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn split_display_path(path: &Path) -> (String, String) {
    let full = shorten_home_path(path);
    if full == "~" || full == "/" {
        return (String::new(), full);
    }
    if let Some((parent, leaf)) = full.rsplit_once('/') {
        if leaf.is_empty() {
            (String::new(), full)
        } else if parent.is_empty() {
            ("/".to_string(), leaf.to_string())
        } else {
            (format!("{}/", parent), leaf.to_string())
        }
    } else {
        (String::new(), full)
    }
}

fn shorten_home_path(path: &Path) -> String {
    if let Ok(home) = std::env::var("HOME") {
        let hp = Path::new(&home);
        if path == hp {
            return "~".to_string();
        }
        if let Ok(rel) = path.strip_prefix(hp) {
            return format!("~/{}", rel.display());
        }
    }
    path.display().to_string()
}

pub(crate) fn translate_key_to_pty(
    keyval: gdk::Key,
    state: gdk::ModifierType,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
    let alt = state.contains(gdk::ModifierType::ALT_MASK);
    let super_key = state.contains(gdk::ModifierType::SUPER_MASK);
    if super_key {
        return None;
    }

    match keyval {
        gdk::Key::Return | gdk::Key::KP_Enter => return Some(b"\r".to_vec()),
        gdk::Key::BackSpace => return Some(if alt { b"\x1b\x7f".to_vec() } else { b"\x7f".to_vec() }),
        gdk::Key::Tab => return Some(b"\t".to_vec()),
        gdk::Key::ISO_Left_Tab => return Some(b"\x1b[Z".to_vec()),
        gdk::Key::Escape => return Some(b"\x1b".to_vec()),
        gdk::Key::Up => {
            return Some(if app_cursor { b"\x1bOA" } else { b"\x1b[A" }.to_vec());
        }
        gdk::Key::Down => {
            return Some(if app_cursor { b"\x1bOB" } else { b"\x1b[B" }.to_vec());
        }
        gdk::Key::Right => {
            return Some(if app_cursor { b"\x1bOC" } else { b"\x1b[C" }.to_vec());
        }
        gdk::Key::Left => {
            return Some(if app_cursor { b"\x1bOD" } else { b"\x1b[D" }.to_vec());
        }
        gdk::Key::Home => return Some(b"\x1b[H".to_vec()),
        gdk::Key::End => return Some(b"\x1b[F".to_vec()),
        gdk::Key::Delete => return Some(b"\x1b[3~".to_vec()),
        gdk::Key::Insert => return Some(b"\x1b[2~".to_vec()),
        gdk::Key::Page_Up => return Some(b"\x1b[5~".to_vec()),
        gdk::Key::Page_Down => return Some(b"\x1b[6~".to_vec()),
        gdk::Key::F1 => return Some(b"\x1bOP".to_vec()),
        gdk::Key::F2 => return Some(b"\x1bOQ".to_vec()),
        gdk::Key::F3 => return Some(b"\x1bOR".to_vec()),
        gdk::Key::F4 => return Some(b"\x1bOS".to_vec()),
        gdk::Key::F5 => return Some(b"\x1b[15~".to_vec()),
        gdk::Key::F6 => return Some(b"\x1b[17~".to_vec()),
        gdk::Key::F7 => return Some(b"\x1b[18~".to_vec()),
        gdk::Key::F8 => return Some(b"\x1b[19~".to_vec()),
        gdk::Key::F9 => return Some(b"\x1b[20~".to_vec()),
        gdk::Key::F10 => return Some(b"\x1b[21~".to_vec()),
        gdk::Key::F11 => return Some(b"\x1b[23~".to_vec()),
        gdk::Key::F12 => return Some(b"\x1b[24~".to_vec()),
        _ => {}
    }

    let ch = keyval.to_unicode()?;
    if ctrl {
        let b = ch as u32;
        let ctrl_byte = match b {
            0x40..=0x5F => Some((b - 0x40) as u8),
            0x61..=0x7A => Some((b - 0x60) as u8),
            0x20 => Some(0x00),
            _ => None,
        }?;
        return if alt {
            Some(vec![0x1b, ctrl_byte])
        } else {
            Some(vec![ctrl_byte])
        };
    }

    let mut out = Vec::with_capacity(5);
    if alt {
        out.push(0x1b);
    }
    let mut utf8 = [0u8; 4];
    out.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
    Some(out)
}
