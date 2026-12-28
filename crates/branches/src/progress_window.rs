//! Ventana de progreso de copias y demás operaciones, aparte de las ventanas de Branches.
//!
//! Hay una para todo el proceso, con una fila por operación. La pregunta por un elemento repetido
//! sale en la propia fila. Cerrarla no detiene nada: vuelve con «Mostrar ventana de progreso» o si
//! hay algo que preguntar.
//!
//! Existe, aunque no se vea, mientras haya operaciones: `GtkApplication` no termina mientras le
//! queden ventanas, y así una copia no se corta al cerrar la última de Branches.

use crate::fs_backend::{format_size, FileItem};
use crate::jobs::{display_name, ConflictChoice, ConflictDecision, ConflictPrompt, JobProgress, JobRequest};
use gtk4::cairo::{Context, LinearGradient};
use gtk4::prelude::*;
use gtk4::{
    gdk, Align, Box as GtkBox, Button, CheckButton, DrawingArea, Image, Label, Orientation, Overlay, Separator,
    Window, WindowHandle,
};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::button::{self, Look};
use malus_de_ui::lights::{self, Lights};
use malus_de_ui::tokens::Rgba;
use malus_de_ui::{paint, shape};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Propio, para que el compositor sepa que esta ventana se cierra sola.
const APP_ID: &str = "dev.malus.Branches.Progress";
const WIDTH: i32 = 440;
/// Lo que termina antes no llega a enseñar la ventana.
const SHOW_AFTER: Duration = Duration::from_millis(500);
/// Cada cuánto cambia el texto de lo copiado y lo que queda.
const DETAIL_EVERY: Duration = Duration::from_millis(400);

thread_local! {
    static WINDOW: RefCell<Option<Rc<ProgressWindow>>> = const { RefCell::new(None) };
}

struct ProgressWindow {
    window: Window,
    rows_box: GtkBox,
    rows: RefCell<Vec<Rc<JobRow>>>,
    lights: GtkBox,
    lights_asking: GtkBox,
}

/// Si hay operaciones en curso.
pub fn has_jobs() -> bool {
    WINDOW.with_borrow(Option::is_some)
}

/// Si la ventana está a la vista (o minimizada en el Dock).
pub fn is_shown() -> bool {
    WINDOW.with_borrow(|w| w.as_ref().is_some_and(|w| w.window.is_visible()))
}

/// «Ventana › Mostrar ventana de progreso».
pub fn show() {
    if let Some(window) = WINDOW.with_borrow(Clone::clone) {
        window.window.present();
    }
}

/// Añade una operación. La ventana se enseña si sigue en marcha pasado un momento.
pub fn add(request: &JobRequest, cancel: Arc<AtomicBool>) -> Rc<JobRow> {
    let window = WINDOW.with_borrow_mut(|slot| slot.get_or_insert_with(ProgressWindow::new).clone());
    let row = JobRow::new(request, cancel);
    if !window.rows.borrow().is_empty() {
        row.root.prepend(&Separator::builder().css_classes(["branches-progress-separator"]).build());
    }
    window.rows_box.append(&row.root);
    window.rows.borrow_mut().push(row.clone());
    window.sync();
    let waiting = Rc::downgrade(&row);
    glib::timeout_add_local_once(SHOW_AFTER, move || {
        if waiting.upgrade().is_some_and(|row| !row.finished.get()) && !is_shown() {
            show();
        }
    });
    row
}

impl ProgressWindow {
    fn new() -> Rc<Self> {
        let window = Window::builder()
            .resizable(false)
            .default_width(WIDTH)
            .css_classes(["branches-progress-window"])
            .build();
        if let Some(app) = gio::Application::default().and_downcast::<gtk4::Application>() {
            window.set_application(Some(&app));
        }
        crate::quick_look::set_wayland_app_id_on_realize(&window, APP_ID);

        let (lights, lights_asking) =
            (lights::traffic_lights(Lights::NoZoom), lights::traffic_lights(Lights::MinimizeOnly));
        let bar = GtkBox::builder().css_classes(["branches-progress-titlebar"]).build();
        bar.append(&lights);
        bar.append(&lights_asking);
        window.set_titlebar(Some(&WindowHandle::builder().child(&bar).build()));

        let rows_box = GtkBox::builder().orientation(Orientation::Vertical).width_request(WIDTH).build();
        window.set_child(Some(&rows_box));

        let this = Rc::new(Self { window, rows_box, rows: RefCell::default(), lights, lights_asking });
        let weak = Rc::downgrade(&this);
        this.window.connect_close_request(move |window| {
            // Con una pregunta pendiente no se cierra: hay que contestarla.
            if !weak.upgrade().is_some_and(|this| this.is_asking()) {
                window.set_visible(false);
            }
            glib::Propagation::Stop
        });
        let keys = gtk4::EventControllerKey::new();
        let weak = Rc::downgrade(&this);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(this) = weak.upgrade() else { return glib::Propagation::Proceed };
            let close = mods.contains(gdk::ModifierType::CONTROL_MASK) && matches!(key, gdk::Key::w | gdk::Key::W);
            if close {
                this.window.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        this.window.add_controller(keys);
        this
    }

    fn is_asking(&self) -> bool {
        self.rows.borrow().iter().any(|row| row.asking.borrow().is_some())
    }

    /// Título y semáforo, según las filas que haya.
    fn sync(&self) {
        let rows = self.rows.borrow();
        let title = match rows.as_slice() {
            [only] => only.title.label().to_string(),
            many => tf("branches.jobs.several", &[("count", &many.len().to_string())]),
        };
        self.window.set_title(Some(&title));
        drop(rows);
        let asking = self.is_asking();
        self.lights.set_visible(!asking);
        self.lights_asking.set_visible(asking);
    }
}

fn sync_window() {
    if let Some(window) = WINDOW.with_borrow(Clone::clone) {
        window.sync();
    }
}

/// Una operación en la ventana.
pub struct JobRow {
    root: GtkBox,
    progress_page: GtkBox,
    title: Label,
    detail: Label,
    stop: Button,
    bar: Rc<Bar>,
    cancel: Arc<AtomicBool>,
    /// Con varios elementos se puede contestar para todos.
    several: bool,
    asking: RefCell<Option<GtkBox>>,
    pace: RefCell<Pace>,
    detail_at: Cell<Option<Instant>>,
    finished: Cell<bool>,
}

impl JobRow {
    fn new(request: &JobRequest, cancel: Arc<AtomicBool>) -> Rc<Self> {
        let text = |class: &str| {
            Label::builder()
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                .single_line_mode(true)
                .css_classes([class])
                .build()
        };
        let title = text("branches-progress-title");
        title.set_label(&request.title(malus_de_common::is_spanish_locale()));
        let detail = text("branches-progress-detail");
        detail.set_label(t("branches.jobs.preparing"));

        let bar = Bar::new();
        let stop = stop_button();
        let bar_row = GtkBox::new(Orientation::Horizontal, 10);
        bar_row.append(&bar.area);
        bar_row.append(&stop);

        let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(3).hexpand(true).build();
        column.append(&title);
        column.append(&bar_row);
        column.append(&detail);

        let icon = Image::builder().pixel_size(32).valign(Align::Center).build();
        set_icon(&icon, request.sources().first().map(|p| p.as_path()));
        let progress_page = GtkBox::builder().spacing(12).css_classes(["branches-progress-row"]).build();
        progress_page.append(&icon);
        progress_page.append(&column);

        let root = GtkBox::new(Orientation::Vertical, 0);
        root.append(&progress_page);

        let row = Rc::new(Self {
            root,
            progress_page,
            title,
            detail,
            stop,
            bar,
            cancel,
            several: request.sources().len() > 1,
            asking: RefCell::default(),
            pace: RefCell::default(),
            detail_at: Cell::new(None),
            finished: Cell::new(false),
        });
        let weak = Rc::downgrade(&row);
        row.stop.connect_clicked(move |_| {
            if let Some(row) = weak.upgrade() {
                row.stop_job();
            }
        });
        row
    }

    fn stop_job(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.stop.set_sensitive(false);
        self.detail.set_label(t("branches.jobs.stopping"));
    }

    pub fn update(&self, progress: &JobProgress) {
        if self.cancel.load(Ordering::Relaxed) {
            return;
        }
        self.bar.set(fraction(progress));
        let now = Instant::now();
        self.pace.borrow_mut().push(now, progress.done_bytes);
        if self.detail_at.get().is_some_and(|at| now - at < DETAIL_EVERY) {
            return;
        }
        self.detail_at.set(Some(now));
        self.detail.set_label(&self.detail_text(progress));
    }

    fn detail_text(&self, progress: &JobProgress) -> String {
        if progress.total_bytes > 0 {
            let left = self.pace.borrow().seconds_left(progress.total_bytes.saturating_sub(progress.done_bytes));
            return tf(
                "branches.jobs.progress_bytes",
                &[
                    ("done", &format_size(progress.done_bytes)),
                    ("total", &format_size(progress.total_bytes)),
                    ("left", &left.map_or_else(|| t("branches.jobs.calculating").to_string(), left_text)),
                ],
            );
        }
        if progress.total_items > 1 {
            return tf(
                "branches.jobs.progress_items",
                &[("done", &progress.done_items.to_string()), ("total", &progress.total_items.to_string())],
            );
        }
        progress.current_item.clone()
    }

    /// Pregunta qué hacer con un elemento repetido, en el sitio del progreso.
    pub fn ask(self: &Rc<Self>, prompt: ConflictPrompt, reply: mpsc::SyncSender<ConflictDecision>) {
        let name = display_name(&prompt.target);
        let dest = prompt.target.parent().map(display_name).unwrap_or_default();
        let key = if prompt.is_dir { "branches.dialogs.conflict_folder_msg" } else { "branches.dialogs.conflict_file_msg" };
        let message = Label::builder()
            .label(tf(key, &[("name", &name), ("dest", &dest)]))
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["branches-progress-title"])
            .build();

        let icon = Image::builder().pixel_size(32).build();
        set_icon(&icon, Some(&prompt.source));
        let badge = DrawingArea::builder()
            .content_width(18)
            .content_height(16)
            .halign(Align::End)
            .valign(Align::End)
            .margin_end(0)
            .can_target(false)
            .build();
        badge.set_draw_func(|_, cr, w, h| draw_warning(cr, w as f64, h as f64));
        let badged = Overlay::builder().child(&icon).valign(Align::Start).build();
        badged.add_overlay(&badge);

        let top = GtkBox::new(Orientation::Horizontal, 12);
        top.append(&badged);
        top.append(&message);

        let page = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .css_classes(["branches-progress-row"])
            .build();
        page.append(&top);

        let to_all = CheckButton::builder().label(t("branches.dialogs.conflict_apply_all")).build();
        let buttons = GtkBox::builder().spacing(8).halign(Align::End).build();
        if self.several {
            to_all.set_margin_start(32 + 12);
            page.append(&to_all);
        }
        page.append(&buttons);

        let choices = [
            // Con un solo elemento, omitirlo es lo mismo que detener.
            self.several.then_some(("branches.dialogs.conflict_skip", Some(ConflictChoice::Skip))),
            Some(("branches.dialogs.conflict_keep_both", Some(ConflictChoice::KeepBoth))),
            Some(("branches.jobs.stop", None)),
            Some(("branches.dialogs.conflict_replace", Some(ConflictChoice::Replace))),
        ];
        for (key, choice) in choices.into_iter().flatten() {
            let button = Button::with_label(t(key));
            button::style(&button, Look::Soft, 12, 4);
            button.set_size_request(82, -1);
            let (weak, reply, to_all) = (Rc::downgrade(self), reply.clone(), to_all.clone());
            button.connect_clicked(move |_| {
                let Some(row) = weak.upgrade() else { return };
                if choice.is_none() {
                    row.stop_job();
                }
                let _ = reply.send(ConflictDecision {
                    choice: choice.unwrap_or(ConflictChoice::Skip),
                    apply_to_all: choice.is_none() || to_all.is_active(),
                });
                row.answered();
            });
            buttons.append(&button);
        }

        self.progress_page.set_visible(false);
        self.root.append(&page);
        self.asking.replace(Some(page));
        sync_window();
        show();
        // Nada resaltado: con Intro no se debe reemplazar por descuido.
        if let Some(window) = self.root.root().and_downcast::<Window>() {
            GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
        }
    }

    fn answered(&self) {
        if let Some(page) = self.asking.take() {
            self.root.remove(&page);
        }
        self.progress_page.set_visible(true);
        // El tiempo de la pregunta no cuenta para lo que queda.
        self.pace.take();
        sync_window();
    }

    /// La operación ha terminado: quita la fila y, si era la última, la ventana.
    pub fn finish(&self) {
        self.finished.set(true);
        let Some(window) = WINDOW.with_borrow(Clone::clone) else { return };
        window.rows_box.remove(&self.root);
        window.rows.borrow_mut().retain(|row| !std::ptr::eq(&**row, self));
        // La primera fila no lleva raya encima.
        if let Some(separator) =
            window.rows.borrow().first().and_then(|row| row.root.first_child()).and_downcast::<Separator>()
        {
            separator.set_visible(false);
        }
        if window.rows.borrow().is_empty() {
            WINDOW.take();
            window.window.destroy();
        } else {
            window.sync();
        }
    }
}

fn set_icon(image: &Image, path: Option<&Path>) {
    match path.and_then(FileItem::from_path) {
        Some(item) => image.set_from_gicon(&item.gicon),
        None => image.set_icon_name(Some("text-x-generic")),
    }
}

/// Parte hecha, o `None` si no se sabe (aún no hay nada copiado, o lo hace un comando).
fn fraction(progress: &JobProgress) -> Option<f64> {
    let ratio = |done: f64, total: f64| (done > 0.0).then(|| (done / total).min(1.0));
    if progress.total_bytes > 0 {
        ratio(progress.done_bytes as f64, progress.total_bytes as f64)
    } else if progress.total_items > 1 {
        ratio(progress.done_items as f64, progress.total_items as f64)
    } else {
        None
    }
}

/// Ritmo de los últimos segundos, para calcular lo que queda.
#[derive(Default)]
struct Pace {
    samples: VecDeque<(Instant, u64)>,
}

impl Pace {
    const WINDOW: Duration = Duration::from_secs(8);
    const NEEDED: Duration = Duration::from_millis(1500);

    fn push(&mut self, now: Instant, done: u64) {
        // Hasta el primer dato no hay ritmo que medir.
        if done == 0 {
            return;
        }
        self.samples.push_back((now, done));
        while self.samples.front().is_some_and(|(at, _)| now - *at > Self::WINDOW) {
            self.samples.pop_front();
        }
    }

    fn seconds_left(&self, bytes: u64) -> Option<f64> {
        let ((first_at, first), (last_at, last)) = (self.samples.front()?, self.samples.back()?);
        let elapsed = *last_at - *first_at;
        let copied = last.saturating_sub(*first);
        (elapsed >= Self::NEEDED && copied > 0).then(|| bytes as f64 * elapsed.as_secs_f64() / copied as f64)
    }
}

/// «Quedan unos 2 minutos». Redondea: el cálculo no da para más.
fn left_text(seconds: f64) -> String {
    let some = |key: &str, count: f64| tf(key, &[("count", &format!("{count:.0}"))]);
    match seconds {
        s if s < 5.0 => t("branches.jobs.left_moment").to_string(),
        s if s < 57.5 => some("branches.jobs.left_seconds", (s / 5.0).round() * 5.0),
        s if s < 90.0 => t("branches.jobs.left_minute").to_string(),
        s if s < 59.5 * 60.0 => some("branches.jobs.left_minutes", (s / 60.0).round()),
        s if s < 90.0 * 60.0 => t("branches.jobs.left_hour").to_string(),
        s => some("branches.jobs.left_hours", (s / 3600.0).round()),
    }
}

/// Barra de progreso. Sin parte conocida, una franja va y viene, como en macOS.
struct Bar {
    area: DrawingArea,
    target: Cell<Option<f64>>,
    shown: Cell<f64>,
    /// Segundos del vaivén.
    swing: Cell<f64>,
    last_frame: Cell<i64>,
}

/// Lo que tarda la franja en cruzar, y su largo respecto a la barra (medidos en la grabación).
const SWING_SECS: f64 = 0.95;
const SWING_LENGTH: f64 = 0.645;

impl Bar {
    fn new() -> Rc<Self> {
        let area = DrawingArea::builder().content_height(8).hexpand(true).valign(Align::Center).build();
        let bar = Rc::new(Self {
            area,
            target: Cell::new(None),
            shown: Cell::new(0.0),
            swing: Cell::new(0.0),
            last_frame: Cell::new(0),
        });
        paint::repaint_on_accent_change(&bar.area);
        let weak = Rc::downgrade(&bar);
        bar.area.set_draw_func(move |area, cr, w, h| {
            if let Some(bar) = weak.upgrade() {
                bar.draw(area, cr, w as f64, h as f64);
            }
        });
        let weak = Rc::downgrade(&bar);
        bar.area.add_tick_callback(move |_, clock| match weak.upgrade() {
            Some(bar) => {
                bar.step(clock.frame_time());
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        bar
    }

    fn set(&self, target: Option<f64>) {
        self.target.set(target);
    }

    fn step(&self, now: i64) {
        let dt = ((now - self.last_frame.replace(now)) as f64 / 1e6).clamp(0.0, 0.1);
        let animated = self.area.settings().is_gtk_enable_animations();
        match self.target.get() {
            None if animated => {
                self.swing.set((self.swing.get() + dt) % (SWING_SECS * 2.0));
                self.area.queue_draw();
            }
            Some(target) if (target - self.shown.get()).abs() > 0.0005 => {
                let k = if animated { 1.0 - (-dt / 0.12).exp() } else { 1.0 };
                self.shown.set(self.shown.get() + (target - self.shown.get()) * k);
                self.area.queue_draw();
            }
            _ => {}
        }
    }

    fn draw(&self, area: &DrawingArea, cr: &Context, w: f64, h: f64) {
        capsule(cr, 0.0, w, h);
        shape::fill(cr, paint::foreground(area).with_alpha(0.09));
        let accent = paint::theme_accent(area);
        if self.target.get().is_some() {
            let filled = self.shown.get().clamp(0.0, 1.0) * w;
            if filled > 0.5 {
                capsule(cr, 0.0, filled.max(h), h);
                shape::fill(cr, accent);
            }
            return;
        }
        let (tail, head) = swing_ends(self.swing.get());
        let (from, to) = (tail.min(head).max(0.0) * w, tail.max(head).min(1.0) * w);
        if to - from < 0.5 {
            return;
        }
        // La cabeza, con todo el color; la cola se aclara.
        let glow = LinearGradient::new(tail * w, 0.0, head * w, 0.0);
        let Rgba { r, g, b, .. } = accent;
        glow.add_color_stop_rgba(0.0, r, g, b, 0.25);
        glow.add_color_stop_rgba(0.6, r, g, b, 1.0);
        glow.add_color_stop_rgba(1.0, r, g, b, 1.0);
        capsule(cr, from, to - from, h);
        let _ = cr.set_source(&glow);
        let _ = cr.fill();
    }
}

/// Cola y cabeza de la franja (en partes de la barra; fuera de 0–1 no se ven): va a la derecha y vuelve.
fn swing_ends(swing: f64) -> (f64, f64) {
    let back = swing >= SWING_SECS;
    let u = (swing / SWING_SECS).fract();
    let head = u * u * (3.0 - 2.0 * u) * (1.0 + SWING_LENGTH);
    let tail = head - SWING_LENGTH;
    if back {
        (1.0 - tail, 1.0 - head)
    } else {
        (tail, head)
    }
}

fn capsule(cr: &Context, x: f64, w: f64, h: f64) {
    let r = (h / 2.0).min(w / 2.0);
    cr.new_path();
    // Más estrecha que alta: una gota, como al salir por el borde.
    cr.save().ok();
    cr.translate(x + r, h / 2.0);
    cr.scale(r / (h / 2.0), 1.0);
    cr.arc(0.0, 0.0, h / 2.0, std::f64::consts::FRAC_PI_2, 3.0 * std::f64::consts::FRAC_PI_2);
    cr.restore().ok();
    cr.save().ok();
    cr.translate(x + w - r, h / 2.0);
    cr.scale(r / (h / 2.0), 1.0);
    cr.arc(0.0, 0.0, h / 2.0, -std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
    cr.restore().ok();
    cr.close_path();
}

/// El círculo gris con una equis que detiene la operación.
fn stop_button() -> Button {
    let glyph = DrawingArea::builder().content_width(14).content_height(14).build();
    glyph.set_draw_func(|area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let flags = area.parent().map(|p| p.state_flags()).unwrap_or(gtk4::StateFlags::empty());
        let strength = if flags.contains(gtk4::StateFlags::ACTIVE) {
            0.85
        } else if flags.contains(gtk4::StateFlags::PRELIGHT) {
            0.7
        } else {
            0.55
        };
        // La equis se recorta del círculo: se ve el fondo de la ventana, claro u oscuro.
        cr.push_group();
        cr.arc(w / 2.0, h / 2.0, w / 2.0, 0.0, std::f64::consts::TAU);
        shape::fill(cr, paint::foreground(area).with_alpha(strength));
        let arm = w * 0.18;
        cr.set_operator(gtk4::cairo::Operator::Clear);
        cr.set_line_width(1.4);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        for (dx, dy) in [(arm, arm), (arm, -arm)] {
            cr.move_to(w / 2.0 - dx, h / 2.0 - dy);
            cr.line_to(w / 2.0 + dx, h / 2.0 + dy);
        }
        let _ = cr.stroke();
        let _ = cr.pop_group_to_source();
        let _ = cr.paint();
    });
    let button = Button::builder()
        .child(&glyph)
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("branches.jobs.stop"))
        .css_classes(["branches-progress-stop"])
        .build();
    button.connect_state_flags_changed(move |_, _| glyph.queue_draw());
    button
}

/// Triángulo amarillo de aviso, sobre el icono del elemento repetido.
fn draw_warning(cr: &Context, w: f64, h: f64) {
    let m = 1.6;
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    cr.move_to(w / 2.0, m);
    cr.line_to(w - m, h - m);
    cr.line_to(m, h - m);
    cr.close_path();
    let fill = LinearGradient::new(0.0, 0.0, 0.0, h);
    fill.add_color_stop_rgb(0.0, 1.0, 0.84, 0.25);
    fill.add_color_stop_rgb(1.0, 0.96, 0.70, 0.05);
    let _ = cr.set_source(&fill);
    cr.set_line_width(2.4);
    let _ = cr.stroke_preserve();
    let _ = cr.fill();
    shape::fill(cr, Rgba::hex(0xffffff));
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.set_line_width(1.7);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.move_to(w / 2.0, h * 0.36);
    cr.line_to(w / 2.0, h * 0.62);
    let _ = cr.stroke();
    cr.arc(w / 2.0, h * 0.82, 1.0, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(done_items: usize, total_items: usize, done_bytes: u64, total_bytes: u64) -> JobProgress {
        JobProgress { current_item: "a".into(), done_items, total_items, done_bytes, total_bytes }
    }

    #[test]
    fn the_part_done_is_unknown_until_something_is_done() {
        assert_eq!(fraction(&progress(0, 3, 0, 100)), None);
        assert_eq!(fraction(&progress(0, 3, 25, 100)), Some(0.25));
        assert_eq!(fraction(&progress(1, 4, 0, 0)), Some(0.25));
        // Un archivo que crece mientras se copia.
        assert_eq!(fraction(&progress(0, 1, 120, 100)), Some(1.0));
        assert_eq!(fraction(&progress(0, 1, 0, 0)), None);
    }

    #[test]
    fn time_left_follows_the_last_seconds() {
        let mut pace = Pace::default();
        let start = Instant::now();
        assert_eq!(pace.seconds_left(100), None);
        // La espera hasta el primer dato no cuenta.
        pace.push(start, 0);
        pace.push(start + Duration::from_secs(60), 100);
        assert_eq!(pace.seconds_left(100), None);
        let start = start + Duration::from_secs(60);
        pace.push(start + Duration::from_secs(2), 300);
        assert_eq!(pace.seconds_left(1000), Some(10.0));
        // Atascada: no se inventa nada.
        for s in 3..=20 {
            pace.push(start + Duration::from_secs(s), 300);
        }
        assert_eq!(pace.seconds_left(1000), None);
    }

    #[test]
    fn time_left_never_reads_sixty_seconds_or_minutes() {
        for s in 0..20_000 {
            let text = left_text(s as f64);
            assert!(!text.contains("60") && !text.contains(" 0 ") && !text.contains('{'), "{s}: {text}");
        }
    }

    #[test]
    fn the_stripe_crosses_and_comes_back() {
        let (tail, head) = swing_ends(0.0);
        assert!(head == 0.0 && tail < 0.0);
        let (tail, head) = swing_ends(SWING_SECS * 0.5);
        assert!(tail > 0.0 && head < 1.0 && (head - tail - SWING_LENGTH).abs() < 1e-9);
        let (tail, head) = swing_ends(SWING_SECS * 1.5);
        assert!(head < tail && head > 0.0 && tail < 1.0);
    }
}
