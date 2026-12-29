//! Mezclador por aplicación: lo que suena, cada una con su volumen, su silencio y, al desplegarla, sus
//! canales y su salida. Es el mismo en el menú de sonido de la barra y en el panel Sonido del Centro
//! de Control.

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Image, Label, Orientation, PolicyType, Scale, ScrolledWindow};
use malus_de_common::app_audio::{self, AppStream};
use malus_de_common::i18n::t;
use malus_de_ui::range_bar::RangeBar;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::services::audio::AudioOutputDevice;
use crate::ui::cc_dnd::{wrap_scrolled_with_edge_fade, ScrollEdgeFadeBin};
use crate::ui::control_center::disable_scale_scroll;

const APP_ICON: i32 = 26;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// El menú de la barra, claro u oscuro según el tema.
    Menu,
    /// El cristal del Centro de Control, siempre en blanco.
    Glass,
}

impl Look {
    fn text(self) -> &'static str {
        if self == Look::Glass { "cct-text" } else { "sound-menu-device-name" }
    }

    fn dim(self) -> &'static str {
        if self == Look::Glass { "cct-sub" } else { "sound-mixer-dim" }
    }

    fn button(self) -> &'static str {
        if self == Look::Glass { "sound-mixer-glass-btn" } else { "sound-menu-vol-btn" }
    }

    /// Una barra y lo que hay que poner en la fila.
    fn slider(self) -> (Scale, gtk4::Widget) {
        if self == Look::Glass {
            let scale = super::cc_tiles::slider(0.0, 100.0, 0.0);
            scale.add_css_class("cct-slider-panel");
            let bar = RangeBar::new(&scale);
            bar.add_css_class("cct-bar");
            bar.show_knob(1.0);
            return (scale, bar.upcast());
        }
        let scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
        disable_scale_scroll(&scale);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        scale.set_valign(Align::Center);
        scale.set_css_classes(&["sound-menu-scale"]);
        malus_de_ui::range::style(&scale);
        (scale.clone(), scale.upcast())
    }
}

pub struct AppMixer {
    root: GtkBox,
    look: Look,
    /// Lo que se muestra: con las mismas apps y salidas solo se ponen al día los valores.
    shown: RefCell<(Vec<AppStream>, Vec<AudioOutputDevice>)>,
    strips: RefCell<Vec<Rc<Strip>>>,
    /// Apps desplegadas.
    open: RefCell<HashSet<u32>>,
    last_write: Cell<Option<Instant>>,
}

impl AppMixer {
    pub fn new(look: Look) -> Rc<Self> {
        let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).build();
        let mixer = Rc::new(Self {
            root,
            look,
            shown: RefCell::default(),
            strips: RefCell::default(),
            open: RefCell::default(),
            last_write: Cell::new(None),
        });
        mixer.rebuild();
        mixer
    }

    /// El mezclador, que se desplaza a partir de `max` px de alto.
    pub fn scrolling(&self, max: i32) -> ScrollEdgeFadeBin {
        let scrolled = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            // Sin barra: la suya deja un hueco cuando no suena nada.
            .vscrollbar_policy(PolicyType::External)
            .max_content_height(max)
            .propagate_natural_height(true)
            .child(&self.root)
            .build();
        wrap_scrolled_with_edge_fade(&scrolled, 22.0)
    }

    /// PipeWire avisa también de lo que se cambia desde aquí, y eso no hay que releerlo.
    pub fn is_own_change(&self) -> bool {
        self.last_write.get().is_some_and(|at| at.elapsed() < Duration::from_millis(500))
    }

    fn touch(&self) {
        self.last_write.set(Some(Instant::now()));
    }

    pub fn show(self: &Rc<Self>, streams: Vec<AppStream>, devices: Vec<AudioOutputDevice>) {
        let same = {
            let (old, old_devices) = &*self.shown.borrow();
            *old_devices == devices && old.len() == streams.len() && old.iter().zip(&streams).all(|(a, b)| same_strip(a, b))
        };
        self.shown.replace((streams, devices));
        if !same {
            self.rebuild();
        } else if !self.is_own_change() {
            for (strip, stream) in self.strips.borrow().iter().zip(&self.shown.borrow().0) {
                strip.set(stream);
            }
        }
    }

    fn rebuild(self: &Rc<Self>) {
        while let Some(child) = self.root.first_child() {
            self.root.remove(&child);
        }
        let (streams, devices) = &*self.shown.borrow();
        self.open.borrow_mut().retain(|index| streams.iter().any(|s| s.index == *index));
        let strips: Vec<_> = streams.iter().map(|stream| Strip::new(self, stream, devices)).collect();
        for strip in &strips {
            self.root.append(&strip.root);
        }
        if strips.is_empty() {
            self.root.append(
                &Label::builder()
                    .label(t("control_center.sound_no_apps"))
                    .css_classes([self.look.dim()])
                    .xalign(0.0)
                    .margin_top(2)
                    .margin_bottom(4)
                    .build(),
            );
        }
        self.strips.replace(strips);
    }
}

/// Si lo único que cambia de una a otra son los volúmenes.
fn same_strip(a: &AppStream, b: &AppStream) -> bool {
    let channels = |s: &AppStream| s.channels.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();
    (a.index, a.sink, &a.name, &a.media, &a.icon) == (b.index, b.sink, &b.name, &b.media, &b.icon) && channels(a) == channels(b)
}

/// Una app.
struct Strip {
    root: GtkBox,
    index: u32,
    muted: Cell<bool>,
    percent: Label,
    speaker: Image,
    scale: Scale,
    channels: Vec<Scale>,
    /// Se están poniendo valores que no ha elegido nadie.
    syncing: Cell<bool>,
}

impl Strip {
    fn new(mixer: &Rc<AppMixer>, stream: &AppStream, devices: &[AudioOutputDevice]) -> Rc<Self> {
        let look = mixer.look;
        let root = hbox(9);
        let icon = if stream.icon.starts_with('/') { Image::from_file(&stream.icon) } else { Image::from_icon_name(&stream.icon) };
        icon.set_pixel_size(APP_ICON);
        icon.set_valign(Align::Start);
        icon.set_margin_top(4);
        icon.add_css_class(if look == Look::Glass { "sound-mixer-glass-icon" } else { "sound-menu-device-name" });
        root.append(&icon);

        let column = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).build();
        let head = hbox(5);
        let name = label(&stream.name, look.text());
        head.append(&name);
        let media = label(stream.media.as_deref().unwrap_or_default(), look.dim());
        media.set_hexpand(true);
        head.append(&media);
        if let Some(playing) = &stream.media {
            head.set_tooltip_text(Some(&format!("{} — {playing}", stream.name)));
            // El nombre se ve entero; lo que se recorta es lo que suena.
            name.set_ellipsize(gtk4::pango::EllipsizeMode::None);
        }
        let percent = label("", look.dim());
        percent.set_ellipsize(gtk4::pango::EllipsizeMode::None);
        head.append(&percent);
        column.append(&head);

        let line = hbox(6);
        let speaker = Image::builder().pixel_size(14).build();
        let mute = icon_button(look, &speaker, t("control_center.sound_mute_app"));
        let (scale, bar) = look.slider();
        line.append(&mute);
        line.append(&bar);
        column.append(&line);

        let details = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).margin_top(2).build();
        let mut channels = Vec::new();
        if stream.channels.len() >= 2 {
            for (channel, _) in &stream.channels {
                let line = hbox(6);
                let title = label(&app_audio::channel_label(channel), look.dim());
                title.set_width_request(62);
                let (scale, bar) = look.slider();
                line.append(&title);
                line.append(&bar);
                details.append(&line);
                channels.push(scale);
            }
        }
        // Con una sola salida no hay nada que elegir.
        if devices.len() >= 2 {
            let title = label(t("tray.sound_output"), look.dim());
            title.set_margin_top(4);
            details.append(&title);
            for device in devices {
                let current = stream.sink.is_some_and(|sink| device.index == Some(sink));
                let (mixer, index, sink) = (Rc::downgrade(mixer), stream.index, device.name.clone());
                details.append(&output_row(look, device, current, move || {
                    // Al moverla avisa PipeWire, y entonces se vuelve a leer todo.
                    if let Some(mixer) = mixer.upgrade() {
                        mixer.last_write.set(None);
                    }
                    let sink = sink.clone();
                    std::thread::spawn(move || app_audio::move_to(index, &sink));
                }));
            }
        }
        if details.first_child().is_some() {
            let chevron = Image::builder().pixel_size(12).build();
            let toggle = icon_button(look, &chevron, t("control_center.sound_app_details"));
            let show = move |open: bool, details: &GtkBox| {
                details.set_visible(open);
                chevron.set_icon_name(Some(if open { "pan-up-symbolic" } else { "pan-down-symbolic" }));
            };
            show(mixer.open.borrow().contains(&stream.index), &details);
            let (mixer, index, details_c) = (Rc::downgrade(mixer), stream.index, details.clone());
            toggle.connect_clicked(move |_| {
                let Some(mixer) = mixer.upgrade() else { return };
                let open = !details_c.is_visible();
                show(open, &details_c);
                if open {
                    mixer.open.borrow_mut().insert(index);
                } else {
                    mixer.open.borrow_mut().remove(&index);
                }
            });
            head.append(&toggle);
            column.append(&details);
        }
        root.append(&column);

        let strip = Rc::new(Self {
            root,
            index: stream.index,
            muted: Cell::new(false),
            percent,
            speaker,
            scale,
            channels,
            syncing: Cell::new(false),
        });
        strip.set(stream);
        strip.connect(mixer, &mute);
        strip
    }

    fn connect(self: &Rc<Self>, mixer: &Rc<AppMixer>, mute: &Button) {
        let on_change = |scale: &Scale, change: fn(&Strip)| {
            let (strip, mixer) = (Rc::downgrade(self), Rc::downgrade(mixer));
            scale.connect_value_changed(move |_| {
                let (Some(strip), Some(mixer)) = (strip.upgrade(), mixer.upgrade()) else { return };
                if strip.syncing.get() {
                    return;
                }
                mixer.touch();
                strip.syncing.set(true);
                change(&strip);
                strip.syncing.set(false);
                // Mover la barra de una app en silencio la vuelve a oír.
                if strip.muted.get() && strip.scale.value() > 0.5 {
                    strip.muted.set(false);
                    app_audio::set_muted(strip.index, false);
                }
                strip.refresh();
            });
        };
        on_change(&self.scale, |strip| {
            let volume = strip.scale.value();
            for channel in &strip.channels {
                channel.set_value(volume);
            }
            app_audio::set_volume(strip.index, &[volume]);
        });
        for channel in &self.channels {
            on_change(channel, |strip| {
                let volumes: Vec<f64> = strip.channels.iter().map(Scale::value).collect();
                strip.scale.set_value(volumes.iter().sum::<f64>() / volumes.len() as f64);
                app_audio::set_volume(strip.index, &volumes);
            });
        }
        let (strip, mixer) = (Rc::downgrade(self), Rc::downgrade(mixer));
        mute.connect_clicked(move |_| {
            let (Some(strip), Some(mixer)) = (strip.upgrade(), mixer.upgrade()) else { return };
            mixer.touch();
            strip.muted.set(!strip.muted.get());
            app_audio::set_muted(strip.index, strip.muted.get());
            strip.refresh();
        });
    }

    fn set(&self, stream: &AppStream) {
        self.syncing.set(true);
        self.muted.set(stream.muted);
        self.scale.set_value(stream.volume());
        for (scale, (_, volume)) in self.channels.iter().zip(&stream.channels) {
            scale.set_value(*volume);
        }
        self.syncing.set(false);
        self.refresh();
    }

    fn refresh(&self) {
        let volume = self.scale.value();
        let silent = self.muted.get() || volume < 0.5;
        self.speaker.set_icon_name(Some(match volume {
            _ if silent => "audio-volume-muted-symbolic",
            v if v < 40.0 => "audio-volume-low-symbolic",
            _ => "audio-volume-medium-symbolic",
        }));
        if self.muted.get() {
            self.percent.set_label(t("control_center.sound_muted"));
        } else {
            self.percent.set_label(&format!("{volume:.0}%"));
        }
    }
}

fn hbox(spacing: i32) -> GtkBox {
    GtkBox::builder().orientation(Orientation::Horizontal).spacing(spacing).build()
}

fn label(text: &str, class: &str) -> Label {
    Label::builder().label(text).css_classes([class]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build()
}

fn icon_button(look: Look, icon: &Image, tooltip: &str) -> Button {
    Button::builder()
        .css_classes([look.button()])
        .has_frame(false)
        .focus_on_click(false)
        .valign(Align::Center)
        .tooltip_text(tooltip)
        .child(icon)
        .build()
}

fn output_row(look: Look, device: &AudioOutputDevice, current: bool, on_click: impl Fn() + 'static) -> Button {
    let line = hbox(6);
    let icon = Image::builder().icon_name(device.icon_name).pixel_size(13).css_classes([look.dim()]).build();
    line.append(&icon);
    let name = label(&device.description, look.text());
    name.add_css_class("sound-mixer-output");
    name.set_hexpand(true);
    line.append(&name);
    if current {
        line.append(&Image::builder().icon_name("object-select-symbolic").css_classes([look.text()]).pixel_size(12).build());
    }
    let button = if look == Look::Glass {
        super::cc_panel::highlight_button(&line, 22, 8.0)
    } else {
        let button = Button::builder().css_classes(["sound-menu-device-row"]).has_frame(false).child(&line).build();
        super::system_menu::attach_tray_squircle_button(&button, false, false, 2, 6);
        button
    };
    if look == Look::Glass {
        line.set_margin_start(6);
        line.set_margin_end(6);
    }
    button.connect_clicked(move |_| on_click());
    button
}
