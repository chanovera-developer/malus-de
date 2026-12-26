//! Reproductor de las grabaciones, con los mandos sobre la imagen como el de macOS, y su recorte.
//!
//! `ffmpeg` saca los fotogramas y `ffplay`, el sonido: pausar es pararlos, y seguir, volver a lanzarlos
//! desde ese instante.

use glib::ControlFlow;
use gtk4::cairo;
use gtk4::gdk::{self, MemoryFormat, MemoryTexture, Texture};
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, ContentFit, DrawingArea, EventControllerMotion, GestureDrag, Image, Label,
    MenuButton, Orientation, Overflow, Overlay, Picture, Popover, Scale, ToggleButton,
};
use malus_de_common::i18n::t;
use std::cell::{Cell, RefCell};
use std::f64::consts::{PI, TAU};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tracing::{error, info};

use crate::preview_ui::{decode_png_reader, move_file_to_trash, DecodedRgbaFrame};

const FPS: f64 = 30.0;
/// Más ancho no se nota en la ventana y cuesta mucho más.
const MAX_WIDTH: u32 = 1280;
const SKIP_SECONDS: f64 = 15.0;
const SPEEDS: [f64; 5] = [0.5, 1.0, 1.25, 1.5, 2.0];
/// Los mandos se esconden al rato de no mover el puntero.
const CONTROLS_HIDE_AFTER: Duration = Duration::from_millis(2500);

const STRIP_FRAMES: u32 = 12;
const STRIP_HEIGHT: i32 = 44;
const TRIM_HANDLE: f64 = 12.0;
const MIN_TRIMMED: f64 = 0.5;

#[derive(Clone, Debug, Default, PartialEq)]
struct Metadata {
    duration: f64,
    size: Option<(u32, u32)>,
    has_audio: bool,
    /// Grabado sin pérdidas: el recorte también tiene que serlo.
    lossless: bool,
}

/// Ruta que `ffmpeg` no puede tomar por una opción ni por otro protocolo.
fn input_arg(path: &Path) -> std::ffi::OsString {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut arg = std::ffi::OsString::from("file:");
    arg.push(path);
    arg
}

fn probe(path: &Path) -> Metadata {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration:stream=codec_type,width,height,pix_fmt"])
        .args(["-of", "default=noprint_wrappers=1"])
        .arg(input_arg(path))
        .output();
    match output {
        Ok(output) if output.status.success() => parse_metadata(&String::from_utf8_lossy(&output.stdout)),
        _ => Metadata::default(),
    }
}

fn parse_metadata(text: &str) -> Metadata {
    let mut meta = Metadata::default();
    let (mut width, mut height) = (None, None);
    for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
        let value = value.trim();
        match key.trim() {
            "duration" => meta.duration = value.parse().ok().filter(|v: &f64| v.is_finite()).unwrap_or(0.0),
            "codec_type" => meta.has_audio |= value == "audio",
            "pix_fmt" => meta.lossless |= value.starts_with("gbr"),
            "width" => width = width.or(value.parse().ok().filter(|v| *v > 0)),
            "height" => height = height.or(value.parse().ok().filter(|v| *v > 0)),
            _ => {}
        }
    }
    meta.size = width.zip(height);
    meta
}

/// Medidas a las que se reproduce: pares, y no más de [`MAX_WIDTH`] de ancho.
fn playback_size((w, h): (u32, u32)) -> (u32, u32) {
    let fit = (f64::from(MAX_WIDTH) / f64::from(w.max(1))).min(1.0);
    let even = |v: u32| (((f64::from(v) * fit) / 2.0).round() as u32 * 2).max(2);
    (even(w), even(h))
}

/// `mm:ss`, u `h:mm:ss` si pasa de una hora.
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Un PNG que `ffmpeg` saca por su salida, sin archivos temporales y dentro del aislamiento (ADR 0024, B9).
fn png_from_video(path: &Path, seek: f64, filter: &str) -> Option<Vec<u8>> {
    const MAX_BYTES: u64 = 24 * 1024 * 1024;
    let mut child = malus_de_common::sandbox::decoder_command(
        "ffmpeg",
        path,
        None,
        malus_de_common::sandbox::DecoderLimits::ONE_SHOT,
    )
    .args(["-nostdin", "-loglevel", "error", "-protocol_whitelist", "file,pipe"])
    .args(["-ss", &format!("{:.3}", seek.max(0.0)), "-i"])
    .arg(input_arg(path))
    .args(["-frames:v", "1", "-vf", filter])
    .args(["-f", "image2pipe", "-vcodec", "png", "-compression_level", "1", "pipe:1"])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .spawn()
    .ok()?;
    let mut bytes = Vec::new();
    let read = child.stdout.take()?.take(MAX_BYTES + 1).read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    (child.wait().is_ok_and(|status| status.success()) && !bytes.is_empty()).then_some(bytes)
}

/// El fotograma de ese segundo.
pub fn still_frame(path: &Path, seconds: f64) -> Option<DecodedRgbaFrame> {
    let png = png_from_video(path, seconds, &format!("scale='min({MAX_WIDTH},iw)':-2"))?;
    decode_png_reader(std::io::Cursor::new(png))
}

/// Tira de fotogramas repartidos por todo el vídeo.
fn filmstrip(path: &Path, duration: f64) -> Option<DecodedRgbaFrame> {
    let rate = f64::from(STRIP_FRAMES) / duration.max(0.1);
    let filter = format!("fps={rate:.5},scale=160:-2,tile={STRIP_FRAMES}x1");
    decode_png_reader(std::io::Cursor::new(png_from_video(path, 0.0, &filter)?))
}

/// Hace algo en otro hilo y entrega el resultado en el de la interfaz.
fn in_background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    glib::spawn_future_local(async move {
        if let Ok(result) = gio::spawn_blocking(work).await {
            done(result);
        }
    });
}

fn stop_child(mut child: Child) {
    let _ = child.kill();
    std::thread::spawn(move || child.wait());
}

/// Los procesos y el reloj de una reproducción.
struct Playback {
    children: Vec<Child>,
    frames: mpsc::Receiver<Vec<u8>>,
    /// Segundo del vídeo en que empezó.
    base: f64,
    speed: f64,
    size: (u32, u32),
    /// Cuándo se vio el primero, y cuántos van.
    started: Option<Instant>,
    shown: u64,
    waiting: Option<Vec<u8>>,
}

enum Step {
    Wait,
    Show(Vec<u8>),
    End,
}

impl Playback {
    fn start(path: &Path, meta: &Metadata, from: f64, to: f64, speed: f64, muted: bool) -> Option<Self> {
        let size = playback_size(meta.size?);
        let span = [
            "-ss".to_string(),
            format!("{from:.3}"),
            "-t".to_string(),
            format!("{:.3}", (to - from).max(0.05)),
        ];
        let filter = format!("setpts=PTS/{speed},fps={FPS},scale={}:{}:flags=bilinear", size.0, size.1);
        let mut video = Command::new("ffmpeg")
            .args(["-nostdin", "-loglevel", "error"])
            .args(&span)
            .arg("-i")
            .arg(input_arg(path))
            .args(["-vf", &filter, "-an", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .inspect_err(|error| error!("No se pudo reproducir la grabación: {error}"))
            .ok()?;
        let mut stdout = video.stdout.take()?;
        let mut children = vec![video];
        if meta.has_audio && !muted {
            let audio = Command::new("ffplay")
                .args(["-protocol_whitelist", "file", "-nodisp", "-autoexit", "-loglevel", "quiet", "-vn"])
                .args(&span)
                .args(["-af", &format!("atempo={speed}"), "-i"])
                .arg(input_arg(path))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            children.extend(audio);
        }
        // Con el canal lleno el hilo espera, y `ffmpeg` con él: va al ritmo de la pantalla.
        let (sender, frames) = mpsc::sync_channel(3);
        let bytes = size.0 as usize * size.1 as usize * 4;
        std::thread::spawn(move || loop {
            let mut frame = vec![0; bytes];
            if stdout.read_exact(&mut frame).is_err() || sender.send(frame).is_err() {
                break;
            }
        });
        Some(Self { children, frames, base: from, speed, size, started: None, shown: 0, waiting: None })
    }

    fn position(&self) -> f64 {
        self.base + self.shown as f64 * self.speed / FPS
    }

    /// Lo que toca hacer ahora. Si se ha retrasado, se salta los fotogramas que ya no llegan a tiempo.
    fn step(&mut self, now: Instant) -> Step {
        let mut due = None;
        loop {
            if self.waiting.is_none() {
                match self.frames.try_recv() {
                    Ok(frame) => self.waiting = Some(frame),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) if due.is_none() => return Step::End,
                    Err(mpsc::TryRecvError::Disconnected) => break,
                }
            }
            let started = *self.started.get_or_insert(now);
            if now < started + Duration::from_secs_f64(self.shown as f64 / FPS) {
                break;
            }
            due = self.waiting.take();
            self.shown += 1;
        }
        due.map_or(Step::Wait, Step::Show)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.children.drain(..).for_each(stop_child);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrimGrip {
    Start,
    End,
    Playhead,
}

/// Lo que se agarra en la tira, por la posición de los tiradores.
fn trim_grip(x: f64, start_x: f64, end_x: f64) -> TrimGrip {
    let near = TRIM_HANDLE * 1.5;
    let (to_start, to_end) = ((x - (start_x - TRIM_HANDLE * 0.5)).abs(), (x - (end_x + TRIM_HANDLE * 0.5)).abs());
    if to_start <= near && to_start <= to_end {
        TrimGrip::Start
    } else if to_end <= near {
        TrimGrip::End
    } else {
        TrimGrip::Playhead
    }
}

/// Los mandos van centrados y ocupan siete décimas partes del ancho, si caben: `(x, ancho)`.
fn controls_span(stage: i32, least: i32) -> (i32, i32) {
    let width = (f64::from(stage) * 0.7).round() as i32;
    let width = width.max(480.min(stage - 20)).max(least);
    ((stage - width) / 2, width)
}

fn content_fit(own: f64, (w, h): (i32, i32)) -> ContentFit {
    let place = f64::from(w.max(1)) / f64::from(h.max(1));
    if own > 0.0 && (own / place - 1.0).abs() < 0.01 {
        ContentFit::Fill
    } else {
        ContentFit::Contain
    }
}

struct Inner {
    path: Rc<RefCell<PathBuf>>,
    meta: RefCell<Metadata>,
    position: Cell<f64>,
    speed: Cell<f64>,
    muted: Cell<bool>,
    playback: RefCell<Option<Playback>>,
    /// Lo que queda al recortar.
    range: Cell<(f64, f64)>,
    trimming: Cell<bool>,
    strip: RefCell<Option<cairo::ImageSurface>>,
    strip_requested: Cell<bool>,
    grip: Cell<Option<TrimGrip>>,
    /// Sigue reproduciendo al soltar la barra de tiempo.
    resume: RefCell<Option<glib::SourceId>>,
    /// Hay un fotograma en camino, y otro pedido después.
    still_busy: Cell<bool>,
    still_wanted: Cell<Option<f64>>,
    last_motion: Cell<Instant>,
    picture: Picture,
    play_icon: Image,
    slider: Scale,
    elapsed: Label,
    total: Label,
    mute: Button,
    controls: GtkBox,
    corner: GtkBox,
    trim_area: DrawingArea,
    speed_menu: MenuButton,
    expand: Button,
}

#[derive(Clone)]
pub struct VideoPlayer {
    pub widget: Overlay,
    inner: Rc<Inner>,
}

/// Botón redondo de los mandos.
fn control_button(child: &impl IsA<gtk4::Widget>, tip: &str) -> Button {
    Button::builder()
        .child(child)
        .has_frame(false)
        .can_focus(false)
        .valign(Align::Center)
        .css_classes(["player-btn"])
        .tooltip_text(tip)
        .build()
}

fn theme_icon(name: &str) -> Image {
    Image::builder().icon_name(name).pixel_size(16).build()
}

/// Icono dibujado con el color del texto, en un cuadro de 20 px.
fn drawn_icon(draw: impl Fn(&cairo::Context) + 'static) -> DrawingArea {
    let area = DrawingArea::builder().content_width(20).content_height(20).halign(Align::Center).valign(Align::Center).build();
    area.set_draw_func(move |area, ctx, _, _| {
        let color = area.color();
        ctx.set_source_rgba(color.red().into(), color.green().into(), color.blue().into(), color.alpha().into());
        ctx.set_line_width(1.5);
        ctx.set_line_cap(cairo::LineCap::Round);
        ctx.set_line_join(cairo::LineJoin::Round);
        draw(ctx);
    });
    area
}

/// Vuelta con flecha y los segundos dentro; `side`, -1 hacia atrás y 1 hacia delante.
fn skip_icon(side: f64) -> DrawingArea {
    drawn_icon(move |ctx| {
        let (cx, cy, r) = (10.0, 11.0, 7.6);
        // Abierta por arriba, donde va la flecha.
        let _ = ctx.save();
        ctx.translate(cx, cy);
        ctx.scale(side, 1.0);
        ctx.arc(0.0, 0.0, r, -PI * 0.32, PI * 1.5);
        let _ = ctx.stroke();
        ctx.move_to(-2.6, -r - 3.0);
        ctx.line_to(0.6, -r);
        ctx.line_to(-2.6, -r + 3.0);
        let _ = ctx.stroke();
        let _ = ctx.restore();
        ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        ctx.set_font_size(7.5);
        let text = (SKIP_SECONDS as u32).to_string();
        let width = ctx.text_extents(&text).map_or(8.0, |e| e.x_advance());
        ctx.move_to(cx - width * 0.5, cy + 2.7);
        let _ = ctx.show_text(&text);
    })
}

fn gauge_icon() -> DrawingArea {
    drawn_icon(|ctx| {
        ctx.arc(10.0, 10.0, 7.8, 0.0, TAU);
        let _ = ctx.stroke();
        ctx.move_to(10.0, 11.6);
        ctx.line_to(13.0, 7.2);
        let _ = ctx.stroke();
        for angle in [PI, PI * 1.25, PI * 1.5, TAU] {
            ctx.arc(10.0 + 5.0 * angle.cos(), 11.0 + 5.0 * angle.sin(), 0.8, 0.0, TAU);
            let _ = ctx.fill();
        }
    })
}

/// Un fotograma entre dos topes.
pub fn trim_icon() -> DrawingArea {
    drawn_icon(|ctx| {
        ctx.rectangle(5.8, 4.5, 8.4, 11.0);
        let _ = ctx.stroke();
        for x in [2.6, 17.4] {
            ctx.move_to(x, 7.4);
            ctx.line_to(x, 12.6);
            let _ = ctx.stroke();
        }
    })
}

impl VideoPlayer {
    pub fn new(path: Rc<RefCell<PathBuf>>, poster: Option<Texture>) -> Self {
        let picture = Picture::builder()
            .content_fit(ContentFit::Contain)
            .can_shrink(true)
            .hexpand(true)
            .vexpand(true)
            .build();
        picture.set_paintable(poster.as_ref());
        // La medida la pone la tarjeta: la imagen pediría la suya.
        let stage = DrawingArea::builder().hexpand(true).vexpand(true).build();
        // Si solo faltan los píxeles del redondeo, llena el hueco en vez de asomar una línea negra.
        stage.connect_resize({
            let picture = picture.clone();
            move |_, w, h| {
                let own = picture.paintable().map_or(0.0, |p| p.intrinsic_aspect_ratio());
                picture.set_content_fit(content_fit(own, (w, h)));
            }
        });
        // Las franjas. Debajo de una imagen que llena el hueco, el negro asomaría por el borde.
        stage.set_draw_func({
            let picture = picture.clone();
            move |_, ctx, _, _| {
                if picture.content_fit() == ContentFit::Contain {
                    ctx.set_source_rgb(0.0, 0.0, 0.0);
                    let _ = ctx.paint();
                }
            }
        });
        let widget = Overlay::builder()
            .child(&stage)
            .overflow(Overflow::Hidden)
            .css_classes(["player-stage"])
            .build();
        widget.add_overlay(&picture);

        let play_icon = theme_icon("media-playback-start-symbolic");
        let play = control_button(&play_icon, t("screenshot.video_play_pause"));
        let back = control_button(&skip_icon(-1.0), t("screenshot.video_back"));
        let forward = control_button(&skip_icon(1.0), t("screenshot.video_forward"));
        let time = || Label::builder().label("00:00").css_classes(["player-time"]).build();
        let (elapsed, total) = (time(), time());
        let slider = Scale::with_range(Orientation::Horizontal, 0.0, 1.0, 0.1);
        slider.set_draw_value(false);
        slider.set_hexpand(true);
        slider.set_can_focus(false);
        slider.add_css_class("player-slider");
        let mute = control_button(&theme_icon("audio-volume-high-symbolic"), t("screenshot.video_mute_tooltip"));
        mute.set_visible(false);
        let speed_menu = MenuButton::builder()
            .child(&gauge_icon())
            .has_frame(false)
            .can_focus(false)
            .valign(Align::Center)
            .direction(gtk4::ArrowType::Up)
            .css_classes(["player-btn"])
            .tooltip_text(t("screenshot.video_speed"))
            .build();
        let text = control_button(&theme_icon("preview-text-select-symbolic"), t("screenshot.video_copy_text"));

        let controls = GtkBox::builder()
            .spacing(4)
            .css_classes(["player-controls"])
            .build();
        for child in [back.upcast_ref::<gtk4::Widget>(), play.upcast_ref(), forward.upcast_ref(), elapsed.upcast_ref()] {
            controls.append(child);
        }
        for child in [
            slider.upcast_ref::<gtk4::Widget>(),
            total.upcast_ref(),
            mute.upcast_ref(),
            speed_menu.upcast_ref(),
            text.upcast_ref(),
        ] {
            controls.append(child);
        }
        widget.add_overlay(&controls);
        widget.connect_get_child_position({
            let controls = controls.clone();
            move |stage, child| {
                (child == controls.upcast_ref::<gtk4::Widget>()).then(|| {
                    let least = controls.measure(Orientation::Horizontal, -1).0;
                    let height = controls.measure(Orientation::Vertical, -1).1;
                    let (x, width) = controls_span(stage.width(), least);
                    gdk::Rectangle::new(x, stage.height() - height - 10, width, height)
                })
            }
        });

        let expand = control_button(&theme_icon("view-fullscreen-symbolic"), t("screenshot.preview_expand_tooltip"));
        let corner = GtkBox::builder()
            .halign(Align::Start)
            .valign(Align::Start)
            .margin_start(10)
            .margin_top(10)
            .css_classes(["player-controls"])
            .build();
        corner.append(&expand);
        widget.add_overlay(&corner);

        let trim_area = DrawingArea::builder()
            .content_height(STRIP_HEIGHT)
            .valign(Align::End)
            .margin_start(20)
            .margin_end(20)
            .margin_bottom(12)
            .visible(false)
            .build();
        widget.add_overlay(&trim_area);

        let inner = Rc::new(Inner {
            path,
            meta: RefCell::default(),
            position: Cell::new(0.0),
            speed: Cell::new(1.0),
            muted: Cell::new(false),
            playback: RefCell::new(None),
            range: Cell::new((0.0, 0.0)),
            trimming: Cell::new(false),
            strip: RefCell::new(None),
            strip_requested: Cell::new(false),
            grip: Cell::new(None),
            resume: RefCell::new(None),
            still_busy: Cell::new(false),
            still_wanted: Cell::new(None),
            last_motion: Cell::new(Instant::now()),
            picture,
            play_icon,
            slider,
            elapsed,
            total,
            mute,
            controls,
            corner,
            trim_area,
            speed_menu,
            expand,
        });
        inner.connect(&widget, &play, &back, &forward, &text);
        inner.load();
        Self { widget, inner }
    }

    pub fn connect_expand(&self, run: impl Fn() + 'static) {
        self.inner.expand.connect_clicked(move |_| run());
    }

    pub fn toggle(&self) {
        self.inner.toggle();
    }

    pub fn pause(&self) {
        self.inner.cancel_resume();
        self.inner.pause();
    }

    pub fn skip(&self, seconds: f64) {
        self.inner.seek(self.inner.position.get() + seconds);
    }

    /// Cambia los mandos por la tira para recortar, y al revés.
    pub fn set_trimming(&self, on: bool) {
        self.inner.set_trimming(on);
    }

    /// Desde dónde y hasta dónde dejar el vídeo, si se ha recortado.
    pub fn trimmed(&self) -> Option<(f64, f64)> {
        let (start, end) = self.inner.range.get();
        let duration = self.inner.duration();
        (end > start && (start > 0.05 || end < duration - 0.05)).then_some((start, end))
    }
}

impl Inner {
    fn duration(&self) -> f64 {
        self.meta.borrow().duration
    }

    fn load(self: &Rc<Self>) {
        let path = self.path.borrow().clone();
        let this = Rc::downgrade(self);
        in_background(
            move || probe(&path),
            move |meta| {
                let Some(this) = this.upgrade() else {
                    return;
                };
                let duration = meta.duration;
                this.mute.set_visible(meta.has_audio);
                this.slider.set_range(0.0, duration.max(0.1));
                this.total.set_label(&clock(duration.round()));
                this.range.set((0.0, duration));
                this.meta.replace(meta);
                this.set_trimming(this.trimming.get());
                if this.picture.paintable().is_none() {
                    this.show_still(0.0);
                }
            },
        );
    }

    fn connect(self: &Rc<Self>, stage: &Overlay, play: &Button, back: &Button, forward: &Button, text: &Button) {
        let on_click = |button: &Button, run: fn(&Rc<Self>)| {
            let this = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(this) = this.upgrade() {
                    run(&this);
                }
            });
        };
        on_click(play, Self::toggle);
        on_click(back, |this| this.seek(this.position.get() - SKIP_SECONDS));
        on_click(forward, |this| this.seek(this.position.get() + SKIP_SECONDS));
        on_click(text, Self::copy_text);
        on_click(&self.mute, |this| {
            this.muted.set(!this.muted.get());
            let icon = if this.muted.get() { "audio-volume-muted-symbolic" } else { "audio-volume-high-symbolic" };
            this.mute.set_child(Some(&theme_icon(icon)));
            this.restart_if_playing();
        });

        let this = Rc::downgrade(self);
        self.slider.connect_change_value(move |_, _, value| {
            if let Some(this) = this.upgrade() {
                this.seek(value);
            }
            glib::Propagation::Stop
        });

        let speeds = GtkBox::new(Orientation::Vertical, 0);
        let popover = Popover::builder().child(&speeds).position(gtk4::PositionType::Top).build();
        let mut group: Option<ToggleButton> = None;
        for speed in SPEEDS {
            let button = ToggleButton::builder().label(format!("{speed}×")).has_frame(false).active(speed == 1.0).build();
            button.set_group(group.as_ref());
            let (this, popover) = (Rc::downgrade(self), popover.downgrade());
            button.connect_toggled(move |button| {
                if !button.is_active() {
                    return;
                }
                if let Some(this) = this.upgrade() {
                    this.speed.set(speed);
                    this.restart_if_playing();
                }
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
            });
            speeds.append(&button);
            group.get_or_insert(button);
        }
        self.speed_menu.set_popover(Some(&popover));

        // Un clic en la imagen reproduce o pausa.
        let click = gtk4::GestureClick::new();
        let this = Rc::downgrade(self);
        click.connect_released(move |_, _, _, _| {
            if let Some(this) = this.upgrade() {
                this.toggle();
            }
        });
        self.picture.add_controller(click);

        let motion = EventControllerMotion::new();
        let this = Rc::downgrade(self);
        motion.connect_motion(move |_, _, _| {
            if let Some(this) = this.upgrade() {
                this.last_motion.set(Instant::now());
                this.show_controls(true);
            }
        });
        stage.add_controller(motion);
        let this = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(250), move || {
            let Some(this) = this.upgrade() else {
                return ControlFlow::Break;
            };
            let menu_open = this.speed_menu.popover().is_some_and(|p| p.is_visible());
            if !menu_open && this.last_motion.get().elapsed() >= CONTROLS_HIDE_AFTER {
                this.show_controls(false);
            }
            ControlFlow::Continue
        });

        let this = Rc::downgrade(self);
        self.trim_area.set_draw_func(move |_, ctx, w, h| {
            if let Some(this) = this.upgrade() {
                this.draw_strip(ctx, f64::from(w), f64::from(h));
            }
        });
        let drag = GestureDrag::new();
        let this = Rc::downgrade(self);
        drag.connect_drag_begin(move |_, x, _| {
            if let Some(this) = this.upgrade() {
                this.pause();
                let (start, end) = this.range.get();
                this.grip.set(Some(trim_grip(x, this.strip_x(start), this.strip_x(end))));
                if this.grip.get() == Some(TrimGrip::Playhead) {
                    this.drag_strip(x);
                }
            }
        });
        let this = Rc::downgrade(self);
        drag.connect_drag_update(move |gesture, dx, _| {
            if let (Some(this), Some((x, _))) = (this.upgrade(), gesture.start_point()) {
                this.drag_strip(x + dx);
            }
        });
        self.trim_area.add_controller(drag);
    }

    fn show_controls(&self, on: bool) {
        let class = "player-hidden";
        for widget in [&self.controls, &self.corner] {
            if on {
                widget.remove_css_class(class);
            } else {
                widget.add_css_class(class);
            }
        }
    }

    fn toggle(self: &Rc<Self>) {
        self.cancel_resume();
        if self.playback.borrow().is_some() {
            self.pause();
            return;
        }
        let (start, end) = self.range.get();
        // Al final, o fuera de lo recortado, vuelve a empezar.
        if self.position.get() >= end - 0.05 || self.position.get() < start - 0.05 {
            self.position.set(start);
        }
        self.play();
    }

    fn pause(&self) {
        // Fuera del préstamo: al soltarlo se paran los procesos.
        let playback = self.playback.borrow_mut().take();
        drop(playback);
        self.play_icon.set_icon_name(Some("media-playback-start-symbolic"));
    }

    fn play(self: &Rc<Self>) {
        self.pause();
        let from = self.position.get();
        let playback = Playback::start(
            &self.path.borrow(),
            &self.meta.borrow(),
            from,
            self.range.get().1,
            self.speed.get(),
            self.muted.get(),
        );
        if playback.is_none() {
            return;
        }
        self.playback.replace(playback);
        self.play_icon.set_icon_name(Some("media-playback-pause-symbolic"));
        let this = Rc::downgrade(self);
        // Con cada fotograma de la ventana, mientras siga siendo esta reproducción.
        self.picture.add_tick_callback(move |_, _| match this.upgrade() {
            Some(this) if this.advance() => ControlFlow::Continue,
            _ => ControlFlow::Break,
        });
    }

    /// Enseña el fotograma que toque. Devuelve `false` cuando ya no se reproduce.
    fn advance(&self) -> bool {
        let mut playback = self.playback.borrow_mut();
        let Some(current) = playback.as_mut() else {
            return false;
        };
        match current.step(Instant::now()) {
            Step::Wait => true,
            Step::Show(pixels) => {
                let ((w, h), at) = (current.size, current.position());
                drop(playback);
                let bytes = glib::Bytes::from_owned(pixels);
                let texture =
                    MemoryTexture::new(w as i32, h as i32, MemoryFormat::R8g8b8a8, &bytes, w as usize * 4);
                self.picture.set_paintable(Some(&texture));
                self.set_position(at);
                true
            }
            Step::End => {
                drop(playback);
                self.pause();
                self.set_position(self.range.get().1);
                false
            }
        }
    }

    fn set_position(&self, seconds: f64) {
        let seconds = seconds.clamp(0.0, self.duration());
        self.position.set(seconds);
        self.slider.set_value(seconds);
        self.elapsed.set_label(&clock(seconds + 0.02));
        if self.trimming.get() {
            self.trim_area.queue_draw();
        }
    }

    /// Va a ese segundo. Si se estaba reproduciendo, sigue desde ahí cuando deja de moverse.
    fn seek(self: &Rc<Self>, seconds: f64) {
        self.set_position(seconds);
        let was_waiting = self.resume.borrow_mut().take().map(glib::SourceId::remove).is_some();
        if was_waiting || self.playback.borrow().is_some() {
            self.pause();
            self.play_icon.set_icon_name(Some("media-playback-pause-symbolic"));
            let this = Rc::downgrade(self);
            let source = glib::timeout_add_local_once(Duration::from_millis(180), move || {
                if let Some(this) = this.upgrade() {
                    this.resume.borrow_mut().take();
                    if this.position.get() < this.range.get().1 - 0.05 {
                        this.play();
                    } else {
                        this.pause();
                    }
                }
            });
            self.resume.replace(Some(source));
        }
        self.show_still(self.position.get());
    }

    fn cancel_resume(&self) {
        if let Some(source) = self.resume.borrow_mut().take() {
            source.remove();
        }
    }

    fn restart_if_playing(self: &Rc<Self>) {
        if self.playback.borrow().is_some() {
            self.play();
        }
    }

    /// Enseña el fotograma de ese segundo. Mientras llega uno, solo se guarda el último que se pide.
    fn show_still(self: &Rc<Self>, seconds: f64) {
        if self.still_busy.replace(true) {
            self.still_wanted.set(Some(seconds));
            return;
        }
        // En el último instante ya no hay fotograma.
        let at = seconds.min(self.duration() - 0.08).max(0.0);
        let path = self.path.borrow().clone();
        let this = Rc::downgrade(self);
        in_background(
            move || still_frame(&path, at),
            move |frame| {
                let Some(this) = this.upgrade() else {
                    return;
                };
                this.still_busy.set(false);
                if let Some(frame) = frame.filter(|_| this.playback.borrow().is_none()) {
                    this.picture.set_paintable(Some(&frame.to_texture()));
                }
                if let Some(next) = this.still_wanted.take() {
                    this.show_still(next);
                }
            },
        );
    }

    /// Copia el texto que se lee en el fotograma.
    fn copy_text(self: &Rc<Self>) {
        self.cancel_resume();
        self.pause();
        let path = self.path.borrow().clone();
        let at = self.position.get().min(self.duration() - 0.08).max(0.0);
        in_background(
            move || {
                // Al tamaño real: reducido, el texto pequeño no se lee.
                let png = png_from_video(&path, at, "null").ok_or_else(|| anyhow::anyhow!("sin fotograma"))?;
                let image = crate::destination::handoff_directory()
                    .join(format!("texto-{}.png", std::process::id()));
                std::fs::write(&image, png)?;
                crate::copy_text_of_image(image)
            },
            |result: anyhow::Result<()>| {
                if let Err(error) = result {
                    error!("No se pudo leer el texto del vídeo: {error:#}");
                }
            },
        );
    }

    fn set_trimming(self: &Rc<Self>, on: bool) {
        self.trimming.set(on);
        let ready = on && self.duration() > MIN_TRIMMED;
        self.trim_area.set_visible(ready);
        self.controls.set_visible(!ready);
        if !ready || self.strip_requested.replace(true) {
            return;
        }
        let (path, duration) = (self.path.borrow().clone(), self.duration());
        let this = Rc::downgrade(self);
        in_background(
            move || filmstrip(&path, duration),
            move |strip| {
                if let (Some(this), Some(strip)) = (this.upgrade(), strip) {
                    this.strip.replace(cairo_image(&strip));
                    this.trim_area.queue_draw();
                }
            },
        );
    }

    fn strip_x(&self, seconds: f64) -> f64 {
        let room = f64::from(self.trim_area.width()) - TRIM_HANDLE * 2.0;
        TRIM_HANDLE + room * (seconds / self.duration().max(0.1))
    }

    fn drag_strip(self: &Rc<Self>, x: f64) {
        let duration = self.duration();
        let room = (f64::from(self.trim_area.width()) - TRIM_HANDLE * 2.0).max(1.0);
        let at = ((x - TRIM_HANDLE) / room * duration).clamp(0.0, duration);
        let (start, end) = self.range.get();
        match self.grip.get() {
            Some(TrimGrip::Start) => self.range.set((at.min(end - MIN_TRIMMED).max(0.0), end)),
            Some(TrimGrip::End) => self.range.set((start, at.max(start + MIN_TRIMMED).min(duration))),
            Some(TrimGrip::Playhead) => {}
            None => return,
        }
        let (start, end) = self.range.get();
        self.seek(match self.grip.get() {
            Some(TrimGrip::Start) => start,
            Some(TrimGrip::End) => end,
            _ => at.clamp(start, end),
        });
        self.trim_area.queue_draw();
    }

    fn draw_strip(&self, ctx: &cairo::Context, w: f64, h: f64) {
        const YELLOW: (f64, f64, f64) = (1.0, 0.80, 0.0);
        let rounded = |x: f64, y: f64, w: f64, h: f64, r: f64| malus_de_ui::shape::squircle(ctx, x, y, w, h, r);
        let _ = ctx.save();
        rounded(0.0, 0.0, w, h, 10.0);
        ctx.clip();
        ctx.set_source_rgba(0.12, 0.12, 0.13, 0.92);
        let _ = ctx.paint();
        let inside = (TRIM_HANDLE, w - TRIM_HANDLE * 2.0);
        if let Some(strip) = self.strip.borrow().as_ref() {
            // Cada fotograma llena su hueco, recortado por arriba y por abajo si es más alto.
            let (sw, sh) = (f64::from(strip.width()), f64::from(strip.height()));
            let k = (inside.1 / sw).max(h / sh);
            let count = f64::from(STRIP_FRAMES);
            for i in 0..STRIP_FRAMES {
                let i = f64::from(i);
                let slot = inside.1 / count;
                let _ = ctx.save();
                ctx.rectangle(inside.0 + slot * i, 0.0, slot + 0.5, h);
                ctx.clip();
                ctx.translate(inside.0 + slot * (i + 0.5) - sw * k / count * (i + 0.5), (h - sh * k) * 0.5);
                ctx.scale(k, k);
                let _ = ctx.set_source_surface(strip, 0.0, 0.0);
                let _ = ctx.paint();
                let _ = ctx.restore();
            }
        }
        let (start, end) = self.range.get();
        let (left, right) = (self.strip_x(start), self.strip_x(end));
        ctx.set_source_rgba(0.0, 0.0, 0.0, 0.58);
        ctx.rectangle(0.0, 0.0, left - TRIM_HANDLE, h);
        ctx.rectangle(right + TRIM_HANDLE, 0.0, w - right - TRIM_HANDLE, h);
        let _ = ctx.fill();
        let _ = ctx.restore();

        // El marco amarillo, con el hueco por donde se ve lo que queda.
        ctx.set_fill_rule(cairo::FillRule::EvenOdd);
        rounded(left - TRIM_HANDLE, 0.0, right - left + TRIM_HANDLE * 2.0, h, 10.0);
        ctx.rectangle(left, 3.0, right - left, h - 6.0);
        ctx.set_source_rgb(YELLOW.0, YELLOW.1, YELLOW.2);
        let _ = ctx.fill();
        ctx.set_fill_rule(cairo::FillRule::Winding);
        ctx.set_source_rgba(0.0, 0.0, 0.0, 0.7);
        ctx.set_line_width(2.0);
        ctx.set_line_cap(cairo::LineCap::Round);
        for (x, side) in [(left - TRIM_HANDLE * 0.5, 1.0), (right + TRIM_HANDLE * 0.5, -1.0)] {
            ctx.move_to(x + 1.6 * side, h * 0.5 - 5.0);
            ctx.line_to(x - 1.6 * side, h * 0.5);
            ctx.line_to(x + 1.6 * side, h * 0.5 + 5.0);
            let _ = ctx.stroke();
        }
        let x = self.strip_x(self.position.get()).clamp(left, right);
        ctx.set_source_rgb(1.0, 1.0, 1.0);
        ctx.rectangle(x - 1.0, 0.0, 2.0, h);
        let _ = ctx.fill();
    }
}

fn cairo_image(frame: &DecodedRgbaFrame) -> Option<cairo::ImageSurface> {
    let texture: gdk::Texture = frame.to_texture();
    let mut surface =
        cairo::ImageSurface::create(cairo::Format::ARgb32, texture.width(), texture.height()).ok()?;
    let stride = surface.stride() as usize;
    texture.download(&mut surface.data().ok()?, stride);
    Some(surface)
}

fn trim_args(source: &Path, target: &Path, (start, end): (f64, f64), lossless: bool) -> Vec<std::ffi::OsString> {
    let codec: &[&str] = if lossless {
        &["-c:v", "libx264rgb", "-preset", "ultrafast", "-crf", "0"]
    } else {
        &["-c:v", "libx264", "-preset", "veryfast", "-crf", "15", "-pix_fmt", "yuv420p"]
    };
    let (start, length) = (format!("{start:.3}"), format!("{:.3}", end - start));
    let mut args: Vec<std::ffi::OsString> =
        ["-nostdin", "-n", "-loglevel", "error", "-ss", &start, "-t", &length, "-i"].map(Into::into).to_vec();
    args.push(input_arg(source));
    args.extend(codec.iter().map(Into::into));
    args.extend(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"].map(Into::into));
    args.push(input_arg(target));
    args
}

/// Deja en `path` solo ese trozo del vídeo. El original va a la papelera.
fn trim_file(path: &Path, range: (f64, f64)) -> anyhow::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // Oculto y con la misma extensión, que es la que dice el formato.
    let part = path.with_file_name(format!(".recorte-{}-{name}", std::process::id()));
    let result = Command::new("ffmpeg").args(trim_args(path, &part, range, probe(path).lossless)).output();
    let done = match result {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(anyhow::anyhow!("{}", String::from_utf8_lossy(&output.stderr).trim().to_string())),
        Err(error) => Err(error.into()),
    };
    let done = done
        .and_then(|()| move_file_to_trash(path).map_err(anyhow::Error::msg))
        .and_then(|()| Ok(std::fs::rename(&part, path)?));
    if done.is_err() && path.exists() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// Recorta el vídeo en segundo plano y avisa si no se puede; entonces queda como estaba.
pub fn save_trimmed(path: PathBuf, start: f64, end: f64, done: impl FnOnce() + 'static) {
    in_background(
        move || {
            let result = trim_file(&path, (start, end));
            (path, result)
        },
        move |(path, result)| {
            match result {
                Ok(()) => info!("Grabación recortada: {}", path.display()),
                Err(error) => {
                    error!("No se pudo recortar {}: {error:#}", path.display());
                    crate::send_capture_notification(t("screenshot.video_trim_error"), &error.to_string());
                }
            }
            done();
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controls_stay_centred_and_the_picture_fills_a_matching_stage() {
        assert_eq!(controls_span(1080, 330), (162, 756));
        assert_eq!(controls_span(460, 330), (10, 440));

        assert_eq!(content_fit(3300.0 / 1856.0, (1080, 608)), ContentFit::Fill);
        assert_eq!(content_fit(840.0 / 1060.0, (1080, 675)), ContentFit::Contain);
        assert_eq!(content_fit(0.0, (1080, 675)), ContentFit::Contain);
    }

    #[test]
    fn metadata_comes_from_any_stream_in_any_order() {
        let text = "codec_type=audio\ncodec_type=video\nwidth=840\nheight=1061\npix_fmt=gbrp\nduration=6.250000\n";
        assert_eq!(
            parse_metadata(text),
            Metadata { duration: 6.25, size: Some((840, 1061)), has_audio: true, lossless: true }
        );
        assert_eq!(parse_metadata("duration=N/A\nwidth=0\nheight=10\n"), Metadata::default());
    }

    #[test]
    fn playback_is_even_and_not_wider_than_needed() {
        assert_eq!(playback_size((840, 1061)), (840, 1062));
        assert_eq!(playback_size((3840, 2160)), (1280, 720));
        assert_eq!(playback_size((1, 1)), (2, 2));
    }

    #[test]
    fn the_clock_grows_with_long_recordings() {
        assert_eq!([clock(-1.0), clock(6.9), clock(754.0), clock(3725.0)], ["00:00", "00:06", "12:34", "1:02:05"]);
    }

    #[test]
    fn a_late_frame_is_dropped_instead_of_delaying_the_rest() {
        let (sender, frames) = mpsc::sync_channel(3);
        let mut playback = Playback {
            children: Vec::new(),
            frames,
            base: 10.0,
            speed: 2.0,
            size: (2, 2),
            started: None,
            shown: 0,
            waiting: None,
        };
        let now = Instant::now();
        let at = |frames: f64| now + Duration::from_secs_f64(frames / FPS + 0.001);
        assert!(matches!(playback.step(now), Step::Wait));
        sender.send(vec![1]).unwrap();
        assert!(matches!(playback.step(now), Step::Show(f) if f == [1]));
        sender.send(vec![2]).unwrap();
        assert!(matches!(playback.step(now), Step::Wait), "todavía no le toca");
        sender.send(vec![3]).unwrap();
        assert!(matches!(playback.step(at(2.0)), Step::Show(f) if f == [3]));
        // Tres fotogramas al doble de velocidad.
        assert!((playback.position() - 10.2).abs() < 1e-9);
        drop(sender);
        assert!(matches!(playback.step(at(9.0)), Step::End));
    }

    #[test]
    fn the_nearest_handle_is_grabbed_even_with_a_short_range() {
        assert_eq!(trim_grip(94.0, 100.0, 300.0), TrimGrip::Start);
        assert_eq!(trim_grip(306.0, 100.0, 300.0), TrimGrip::End);
        assert_eq!(trim_grip(200.0, 100.0, 300.0), TrimGrip::Playhead);
        assert_eq!(trim_grip(95.0, 100.0, 104.0), TrimGrip::Start);
        assert_eq!(trim_grip(109.0, 100.0, 104.0), TrimGrip::End);
    }

    #[test]
    fn trimming_reads_and_writes_only_local_files() {
        let args = trim_args(Path::new("/tmp/-a.mp4"), Path::new("/tmp/b.mp4"), (1.5, 4.0), true);
        let args: Vec<_> = args.iter().map(|a| a.to_str().unwrap()).collect();
        let after = |flag: &str| args[args.iter().position(|a| *a == flag).unwrap() + 1];
        assert_eq!((after("-ss"), after("-t"), after("-i")), ("1.500", "2.500", "file:/tmp/-a.mp4"));
        assert_eq!((after("-crf"), *args.last().unwrap()), ("0", "file:/tmp/b.mp4"));
    }

    /// `HOME` tiene que ser una carpeta de usar y tirar: el original va a la papelera.
    #[test]
    #[ignore = "necesita ffmpeg y una carpeta personal de prueba"]
    fn a_trimmed_recording_keeps_its_name_and_its_size() {
        let video = PathBuf::from(std::env::var("HOME").unwrap()).join("Grabación 1.mp4");
        let made = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=s=320x240:d=4:r=30"])
            .args(["-f", "lavfi", "-i", "sine=d=4", "-pix_fmt", "yuv420p"])
            .arg(&video)
            .status();
        assert!(made.unwrap().success());
        assert_eq!(still_frame(&video, 3.9).map(|f| (f.width, f.height)), Some((320, 240)));
        assert_eq!(filmstrip(&video, 4.0).map(|f| (f.width, f.height)), Some((160 * 12, 120)));
        trim_file(&video, (1.0, 2.5)).unwrap();
        let meta = probe(&video);
        assert!((meta.duration - 1.5).abs() < 0.1, "{meta:?}");
        assert_eq!((meta.size, meta.has_audio), (Some((320, 240)), true));
        let left = std::fs::read_dir(video.parent().unwrap()).unwrap().flatten();
        assert!(!left.into_iter().any(|f| f.file_name().to_string_lossy().starts_with(".recorte")));
    }
}
