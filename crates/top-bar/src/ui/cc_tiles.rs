//! Tarjetas de la rejilla del Centro de Control, con las medidas y el reparto de macOS Tahoe
//! (celdas de 64 pt con 12 de separación). El cristal lo pone el compositor.

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, Image, Label, Orientation, Overlay, Scale,
};
use malus_de_common::config::ControlWidgetKind;
use malus_de_common::i18n::t;
use malus_de_ui::range::bounce_ends_with;
use malus_de_ui::range_bar::RangeBar;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use crate::ui::cc_dnd::{
    apply_glass_fill_button, glass_anim, wrap_glass_container, GlassShape, CC_SLIDER_GRIP_GROW,
};
use crate::ui::cc_art::Art;
use crate::ui::cc_glyphs::{CcGlyph, Glyph};
use crate::ui::cc_controls;
use crate::ui::cc_grid::{tile_shape, TileBody};
use crate::ui::cc_panel::circle;
use crate::ui::control_center::disable_scale_scroll;

/// Lado de los círculos de las tarjetas.
const TILE_CIRCLE: i32 = 36;

mod nav_text_imp {
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use gtk4::{gdk, glib, graphene, gsk};
    use std::cell::{Cell, RefCell};

    /// Texto de una tarjeta que se desvanece por la derecha para dejar sitio a la flecha.
    #[derive(Default)]
    pub struct NavText {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub fade: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NavText {
        const NAME: &'static str = "MalusCcNavText";
        type Type = super::NavText;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk4::BinLayout>();
        }
    }

    impl ObjectImpl for NavText {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for NavText {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            let (w, h) = (widget.width() as f32, widget.height() as f32);
            let fade = self.fade.get() as f32;
            if fade < 0.004 || w < 40.0 {
                widget.snapshot_child(&child, snapshot);
                return;
            }
            // La flecha ocupa los últimos 14 px; el texto se apaga en los 20 anteriores.
            let stop = |x: f32, a: f32| {
                gsk::ColorStop::new(x / w, gdk::RGBA::new(1.0, 1.0, 1.0, a))
            };
            let end = 1.0 - fade;
            snapshot.push_mask(gsk::MaskMode::Alpha);
            snapshot.append_linear_gradient(
                &graphene::Rect::new(0.0, 0.0, w, h),
                &graphene::Point::new(0.0, 0.0),
                &graphene::Point::new(w, 0.0),
                &[stop(0.0, 1.0), stop(w - 34.0, 1.0), stop(w - 14.0, end), stop(w, end)],
            );
            snapshot.pop();
            widget.snapshot_child(&child, snapshot);
            snapshot.pop();
        }
    }
}

gtk4::glib::wrapper! {
    pub struct NavText(ObjectSubclass<nav_text_imp::NavText>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl NavText {
    fn new(child: &impl IsA<gtk4::Widget>) -> Self {
        use gtk4::subclass::prelude::ObjectSubclassIsExt;
        let obj: Self = gtk4::glib::Object::new();
        child.set_parent(&obj);
        *obj.imp().child.borrow_mut() = Some(child.clone().upcast());
        obj.set_hexpand(true);
        obj
    }

    fn set_fade(&self, fade: f64) {
        use gtk4::subclass::prelude::ObjectSubclassIsExt;
        self.imp().fade.set(fade);
        self.queue_draw();
    }
}

/// Título y subtítulo de una tarjeta, con la flecha que aparece al pasar el ratón.
struct TileText {
    widget: Overlay,
    text: NavText,
    chevron: CcGlyph,
    title: Label,
    sub: Label,
}

fn tile_text(title: &str, sub: &str) -> TileText {
    let label = |text: &str, class: &str| {
        Label::builder()
            .label(text)
            .css_classes([class])
            .xalign(0.0)
            .hexpand(true)
            .max_width_chars(1)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build()
    };
    let title = label(title, "cct-title");
    let sub = label(sub, "cct-sub");
    let col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .valign(Align::Center)
        .css_classes(["cct-tile-text"])
        .build();
    col.append(&title);
    col.append(&sub);
    let text = NavText::new(&col);
    let chevron = CcGlyph::new(Glyph::Chevron, 1.0);
    chevron.area.set_halign(Align::End);
    chevron.area.add_css_class("cct-chevron");
    chevron.area.set_opacity(0.0);
    let widget = Overlay::builder().hexpand(true).build();
    widget.set_child(Some(&text));
    widget.add_overlay(&chevron.area);
    TileText { widget, text, chevron, title, sub }
}

/// La flecha aparece y el texto se aparta con el mismo fundido que el brillo del cristal.
fn follow_hover(surface: &impl IsA<gtk4::Widget>, chevron: &CcGlyph, text: Option<&NavText>) {
    let (area, text) = (chevron.area.clone(), text.cloned());
    if let Some(anim) = glass_anim(surface.upcast_ref()) {
        anim.on_hover(move |v| {
            area.set_opacity(v);
            if let Some(text) = &text {
                text.set_fade(v);
            }
        });
    }
}

/// Tarjeta con interruptor (el círculo) y submenú (el resto): Wi-Fi, Bluetooth, AirDrop. En 1×1
/// solo queda el interruptor.
#[derive(Clone)]
pub struct ConnTile {
    pub body: TileBody,
    pub surface: Overlay,
    pub power: Button,
    pub nav: Button,
    pub sub: Label,
}

impl ConnTile {
    pub fn new(glyph: Glyph, title: &str, sub: &str) -> Self {
        let power = Button::builder()
            .css_classes(["cct-plain", "cct-circle", "cct-circle-btn"])
            .has_frame(false)
            .focus_on_click(false)
            .tooltip_text(title)
            .child(&CcGlyph::new(glyph, 1.0).area)
            .build();
        let text = tile_text(title, sub);
        // Todo lo que no es el círculo abre el submenú; el texto va encima y no recibe clics.
        let nav = Button::builder()
            .css_classes(["cct-plain"])
            .has_frame(false)
            .focus_on_click(false)
            .build();
        let body = TileBody::icon(Some(nav.upcast_ref()), &power, &text.widget);
        let surface = wrap_glass_container(&body, GlassShape::CAPSULE);
        follow_hover(&surface, &text.chevron, Some(&text.text));
        Self { body, surface, power, nav, sub: text.sub }
    }

    pub fn set_state(&self, on: bool, sub: &str) {
        if on {
            self.power.add_css_class("cct-circle-on");
        } else {
            self.power.remove_css_class("cct-circle-on");
        }
        self.sub.set_label(sub);
    }
}

/// Tarjeta que es toda un botón: Enfoque y Portapapeles.
#[derive(Clone)]
pub struct ButtonTile {
    pub body: TileBody,
    pub button: Button,
    pub title: Label,
    pub sub: Label,
    circle: GtkBox,
}

impl ButtonTile {
    pub fn new(glyph: Glyph, title: &str, sub: &str) -> Self {
        let icon = circle(&CcGlyph::new(glyph, 1.0).area, TILE_CIRCLE, false);
        let text = tile_text(title, sub);
        let body = TileBody::icon(None, &icon, &text.widget);
        let button = Button::builder()
            .css_classes(["cct-plain"])
            .has_frame(false)
            .focus_on_click(false)
            .child(&body)
            .build();
        apply_glass_fill_button(&button, GlassShape::CAPSULE);
        follow_hover(&button, &text.chevron, Some(&text.text));
        Self { body, button, title: text.title, sub: text.sub, circle: icon }
    }

    /// Cambia el icono del círculo; `indigo` es el color de Enfoque.
    pub fn set_icon(&self, icon: &impl IsA<gtk4::Widget>, on: bool, indigo: bool) {
        while let Some(child) = self.circle.first_child() {
            self.circle.remove(&child);
        }
        icon.set_hexpand(true);
        icon.set_vexpand(true);
        self.circle.append(icon);
        for (class, set) in [("cct-circle-on", on), ("cct-indigo", indigo)] {
            if set {
                self.circle.add_css_class(class);
            } else {
                self.circle.remove_css_class(class);
            }
        }
    }

    /// Título en dos líneas («No / molestar»), con el interlineado más junto.
    pub fn set_title(&self, title: &str) {
        let two = title.contains('\n');
        self.title.set_label(title);
        self.title.set_lines(if two { 2 } else { 1 });
        if let Some(col) = self.title.parent() {
            if two {
                col.add_css_class("cct-three-lines");
            } else {
                col.remove_css_class("cct-three-lines");
            }
        }
    }
}

/// Botón de activar y desactivar. En 1×1 es solo el glifo y, activo, todo el cristal se vuelve
/// blanco; en 2×1 lleva su nombre al lado, y lo que se vuelve blanco es el círculo.
#[derive(Clone)]
pub struct CircleTile {
    pub body: TileBody,
    pub button: Button,
    circle: GtkBox,
    sub: Label,
    active: Rc<Cell<bool>>,
    /// Solo hace algo, sin activarse: al lado del nombre va el glifo suelto, sin círculo.
    bare: Rc<Cell<bool>>,
}

impl CircleTile {
    pub fn new(glyph: Glyph, title: &str, tooltip: &str) -> Self {
        let icon = circle(&CcGlyph::new(glyph, 1.0).area, TILE_CIRCLE, false);
        let text = tile_text(title, "");
        text.chevron.area.set_visible(false);
        text.title.set_wrap(true);
        text.title.set_lines(2);
        text.sub.set_visible(false);
        let body = TileBody::icon(None, &icon, &text.widget);
        body.add_css_class("cct-toggle");
        let button = Button::builder()
            .css_classes(["cct-plain", "cct-round"])
            .has_frame(false)
            .focus_on_click(false)
            .tooltip_text(tooltip)
            .child(&body)
            .build();
        apply_glass_fill_button(&button, GlassShape::CAPSULE);
        Self { body, button, circle: icon, sub: text.sub, active: Rc::default(), bare: Rc::default() }
    }

    pub fn set_active(&self, on: bool) {
        self.show(Some(on), None);
    }

    /// Estado (`None` si no es de activar y desactivar) y, si dice algo más, su segunda línea.
    pub fn show(&self, on: Option<bool>, detail: Option<&str>) {
        self.active.set(on == Some(true));
        self.bare.set(on.is_none());
        let state = on.map(|on| t(if on { "control_center.on" } else { "control_center.off" }));
        let sub = detail.or(state);
        self.sub.set_label(sub.unwrap_or_default());
        self.sub.set_visible(sub.is_some());
        self.sync();
    }

    pub fn set_span(&self, span: (u8, u8)) {
        self.body.set_span(span);
        self.sync();
    }

    fn sync(&self) {
        let (on, compact) = (self.active.get(), self.body.has_css_class("cct-compact"));
        let set = |w: &gtk4::Widget, class: &str, on: bool| {
            if on {
                w.add_css_class(class);
            } else {
                w.remove_css_class(class);
            }
        };
        set(self.button.upcast_ref(), "cc-glass-circle-active", on && compact);
        set(self.circle.upcast_ref(), "cct-circle-on", on && !compact);
        set(self.body.upcast_ref(), "cct-bare", self.bare.get() && !compact);
    }
}

/// Lo que dura el salto del icono de un extremo; el de la animación `cct-bump`.
const ICON_BUMP: Duration = Duration::from_millis(650);

/// Barra fina de macOS: 4 pt, relleno blanco y sin tirador hasta pasar el ratón. La dibuja el
/// `RangeBar` que la envuelve ([`slider_bar`]).
pub fn slider(min: f64, max: f64, value: f64) -> Scale {
    let scale = Scale::with_range(Orientation::Horizontal, min, max, 1.0);
    disable_scale_scroll(&scale);
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.set_valign(Align::Center);
    scale.add_css_class("cct-slider");
    scale.set_value(value.clamp(min, max));
    scale
}

/// Lo que dibuja la barra `scale`, entre sus iconos, que saltan al llegar a su extremo.
pub fn slider_bar(scale: &Scale, low: &CcGlyph, high: &CcGlyph) -> RangeBar {
    let bar = RangeBar::new(scale);
    bar.add_css_class("cct-bar");
    bounce_ends_with(scale, &low.area, &high.area, "cct-bump", ICON_BUMP);
    bar
}

/// Tarjeta con una barra, de 4×1 o 2×1: Pantalla y Sonido.
#[derive(Clone)]
pub struct SliderTile {
    pub surface: Overlay,
    body: TileBody,
    /// Título: abre el panel y es de donde se arrastra la tarjeta.
    pub header: GtkBox,
    pub scale: Scale,
}

fn slider_tile(title: &str, row: &GtkBox, scale: &Scale, bar: &RangeBar) -> SliderTile {
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .height_request(21)
        .margin_start(16)
        .margin_end(18)
        .margin_top(8)
        .build();
    header.append(
        &Label::builder()
            .label(title)
            .css_classes(["cct-title", "cct-strong"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let chevron = CcGlyph::new(Glyph::Chevron, 1.0);
    chevron.area.add_css_class("cct-chevron");
    chevron.area.set_opacity(0.0);
    header.append(&chevron.area);
    row.set_height_request(26);
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .build();
    card.append(&header);
    card.append(row);
    let body = TileBody::fill(&card);
    let surface = wrap_glass_container(&body, GlassShape::SLIDER);
    surface.add_css_class("cct-slider-tile");
    follow_hover(&surface, &chevron, None);
    if let Some(anim) = glass_anim(surface.upcast_ref()) {
        let bar = bar.clone();
        anim.on_hover(move |v| bar.show_knob(v));
        let body = body.clone();
        anim.set_slider(move |grip| body.set_grow(CC_SLIDER_GRIP_GROW * grip));
    }
    SliderTile { surface, body, header, scale: scale.clone() }
}

pub fn slider_icon(glyph: Glyph) -> CcGlyph {
    let g = CcGlyph::new(glyph, 1.0);
    g.area.add_css_class("cct-slider-icon");
    g
}

pub fn display_tile(brightness: f64) -> SliderTile {
    let scale = slider(5.0, 100.0, brightness);
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .margin_start(15)
        .margin_end(15)
        .spacing(5)
        .build();
    let (low, high) = (slider_icon(Glyph::SunSmall), slider_icon(Glyph::SunBig));
    let bar = slider_bar(&scale, &low, &high);
    row.append(&low.area);
    row.append(&bar);
    row.append(&high.area);
    slider_tile(t("control_center.display_title"), &row, &scale, &bar)
}

/// Brillo del teclado.
pub fn keyboard_tile(level: f64) -> SliderTile {
    let scale = slider(0.0, 100.0, level);
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .margin_start(12)
        .margin_end(12)
        .spacing(5)
        .build();
    let glyph = |size| CcGlyph::new(Glyph::Art(Art::KeyboardLight), size);
    let (low, high) = (glyph(0.62), glyph(0.84));
    let bar = slider_bar(&scale, &low, &high);
    row.append(&low.area);
    row.append(&bar);
    row.append(&high.area);
    slider_tile(t("config_ui.widget_keyboard_brightness"), &row, &scale, &bar)
}

/// Sonido lleva además el botón de silenciar (el altavoz) y el de salidas (AirPlay).
#[derive(Clone)]
pub struct SoundTile {
    pub tile: SliderTile,
    pub mute: Button,
    pub low: CcGlyph,
    pub high: CcGlyph,
    pub output: Button,
}

pub fn sound_tile() -> SoundTile {
    let scale = slider(0.0, 100.0, 75.0);
    let row = GtkBox::builder().orientation(Orientation::Horizontal).margin_end(14).build();
    let low = slider_icon(Glyph::Speaker);
    low.area.set_halign(Align::End);
    let mute = Button::builder()
        .css_classes(["cct-plain"])
        .has_frame(false)
        .focus_on_click(false)
        .width_request(26)
        .halign(Align::Start)
        .tooltip_text(t("control_center.sound_mute_tooltip"))
        .child(&low.area)
        .build();
    let high = slider_icon(Glyph::SpeakerWaves(3));
    high.area.set_margin_start(6);
    high.area.set_margin_end(10);
    let output = Button::builder()
        .css_classes(["cct-plain", "cct-circle", "cct-output"])
        .has_frame(false)
        .focus_on_click(false)
        .width_request(26)
        .height_request(26)
        .valign(Align::Center)
        .tooltip_text(t("control_center.sound_outputs_tooltip"))
        .child(&CcGlyph::new(Glyph::AirPlayAudio, 1.0).area)
        .build();
    let bar = slider_bar(&scale, &low, &high);
    bar.set_margin_start(8);
    row.append(&mute);
    row.append(&bar);
    row.append(&high.area);
    row.append(&output);
    let tile = slider_tile(t("control_center.sound_title"), &row, &scale, &bar);
    SoundTile { tile, mute, low, high, output }
}

impl SoundTile {
    /// En 2×1 no queda sitio para el botón de salidas: se llega a ellas desde el título.
    pub fn set_span(&self, (cols, _): (u8, u8)) {
        self.output.set_visible(cols >= 4);
        self.high.area.set_margin_end(if cols >= 4 { 10 } else { 2 });
    }

    /// Tacha el altavoz si está silenciado. Con el volumen a cero no: como en macOS, los iconos no
    /// cambian al mover la barra.
    pub fn show_muted(&self, muted: bool) {
        self.low.set(if muted { Glyph::SpeakerMuted } else { Glyph::Speaker });
    }
}

/// Píldora que encabeza el Centro de Control mientras se graba la pantalla.
pub fn recording_pill() -> Button {
    let icon = gtk4::DrawingArea::builder()
        .content_width(16)
        .content_height(16)
        .valign(Align::Center)
        .build();
    icon.set_draw_func(|_, cr, w, h| {
        use std::f64::consts::{PI, TAU};
        cr.translate(w as f64 / 2.0, h as f64 / 2.0);
        let indigo = |cr: &gtk4::cairo::Context| cr.set_source_rgb(0.376, 0.427, 1.0);
        let person = |cr: &gtk4::cairo::Context, grow: f64| {
            cr.new_path();
            cr.arc(3.0, 0.2, 1.3 + grow, 0.0, TAU);
            let _ = cr.fill();
            cr.arc(3.0, 3.8, 2.3 + grow, PI, TAU);
            cr.close_path();
            let _ = cr.fill();
        };
        indigo(cr);
        cr.arc(0.0, 0.0, 7.6, 0.0, TAU);
        let _ = cr.fill();
        // Pantalla con marco y, delante, una persona recortada sobre ella.
        cr.set_source_rgb(1.0, 1.0, 1.0);
        crate::ui::cc_dnd::squircle_path(cr, -4.9, -3.4, 8.6, 6.8, 1.1);
        let _ = cr.fill();
        indigo(cr);
        cr.set_line_width(0.45);
        crate::ui::cc_dnd::squircle_path(cr, -4.3, -2.8, 7.4, 5.6, 0.7);
        let _ = cr.stroke();
        person(cr, 0.6);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        person(cr, 0.0);
    });
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .halign(Align::Center)
        .margin_start(10)
        .margin_end(10)
        .build();
    row.append(&icon);
    row.append(
        &Label::builder()
            .label(t("control_center.panel_screen_capture"))
            .css_classes(["cct-title"])
            .build(),
    );
    let button = Button::builder()
        .css_classes(["cct-plain"])
        .has_frame(false)
        .focus_on_click(false)
        .halign(Align::Center)
        .width_request(156)
        .height_request(24)
        .margin_bottom(6)
        .visible(false)
        .tooltip_text(t("top_bar.recording_stop_tooltip"))
        .child(&row)
        .build();
    apply_glass_fill_button(&button, GlassShape::CAPSULE);
    button
}

/// Tarjeta de reproducción, de 2×2 o 4×2.
pub struct MediaTile {
    pub surface: Overlay,
    body: TileBody,
    pub art: Image,
    pub title: Label,
    pub artist: Label,
    pub prev: Button,
    pub play: Button,
    pub play_glyph: CcGlyph,
    pub next: Button,
}

pub fn media_tile() -> MediaTile {
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .build();
    // Portada de 40 pt (un `Picture` pediría el tamaño de la imagen y ensancharía la tarjeta).
    let art_box = GtkBox::builder()
        .css_classes(["cct-art"])
        .width_request(40)
        .height_request(40)
        .halign(Align::Start)
        .margin_start(14)
        .margin_top(14)
        .overflow(gtk4::Overflow::Hidden)
        .build();
    let art = Image::builder().pixel_size(40).visible(false).build();
    art_box.append(&art);
    card.append(&art_box);

    let label = |class: &str| {
        Label::builder()
            .css_classes([class])
            .xalign(0.0)
            .max_width_chars(1)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build()
    };
    let title = label("cct-title");
    title.add_css_class("cct-strong");
    title.set_label(t("control_center.not_playing"));
    let artist = label("cct-sub");
    artist.set_visible(false);
    let info = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .valign(Align::Center)
        .vexpand(true)
        .build();
    info.append(&title);
    info.append(&artist);
    let info_slot = GtkBox::builder()
        .height_request(39)
        .vexpand(false)
        .margin_top(7)
        .margin_start(14)
        .margin_end(12)
        .build();
    info_slot.append(&info);
    card.append(&info_slot);

    let transport = |glyph: Glyph, class: &str, tip: &str| {
        let g = CcGlyph::new(glyph, 1.0);
        let btn = Button::builder()
            .css_classes(["cct-plain", "cct-transport", class])
            .has_frame(false)
            .focus_on_click(false)
            .width_request(41)
            .height_request(22)
            .tooltip_text(tip)
            .child(&g.area)
            .build();
        (btn, g)
    };
    let (prev, _) = transport(Glyph::Rewind, "cct-skip", t("control_center.prev_track"));
    let (play, play_glyph) = transport(Glyph::Play, "cct-play", t("control_center.play_pause"));
    let (next, _) = transport(Glyph::Forward, "cct-skip", t("control_center.next_track"));
    let controls = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(Align::Center)
        .build();
    for b in [&prev, &play, &next] {
        controls.append(b);
    }
    card.append(&controls);
    let body = TileBody::fill(&card);
    let surface = wrap_glass_container(&body, GlassShape::MEDIA);
    MediaTile { surface, body, art, title, artist, prev, play, play_glyph, next }
}

/// Muestra de un control en la galería: la misma tarjeta que en el Centro de Control, pero toda ella
/// es un botón, y lo de dentro no se toca.
pub fn gallery_tile(kind: ControlWidgetKind, span: (u8, u8), (width, height): (i32, i32)) -> Button {
    use ControlWidgetKind::*;
    // Las que no son un botón cambian su cristal por el del botón que las envuelve.
    let wrap = |surface: &Overlay, body: &TileBody| {
        surface.remove_overlay(body);
        let button = Button::builder()
            .css_classes(["cct-plain"])
            .has_frame(false)
            .focus_on_click(false)
            .child(body)
            .build();
        apply_glass_fill_button(&button, GlassShape::CAPSULE);
        button
    };
    let glyph = cc_controls::glyph(kind);
    let name = kind.tile_name(malus_de_common::is_spanish_locale());
    let button = match kind {
        NowPlaying => {
            let tile = media_tile();
            wrap(&tile.surface, &tile.body)
        }
        Display | KeyboardBrightness => {
            let tile = if kind == Display { display_tile(70.0) } else { keyboard_tile(60.0) };
            wrap(&tile.surface, &tile.body)
        }
        Sound => {
            let tile = sound_tile();
            tile.set_span(span);
            wrap(&tile.tile.surface, &tile.tile.body)
        }
        Wifi | Bluetooth | AirDrop | Focus | Clipboard | PowerProfile | Battery => {
            let linked = matches!(kind, Wifi | Bluetooth | AirDrop);
            let tile = ButtonTile::new(glyph, name, if linked { t("control_center.on") } else { "" });
            let scale = if matches!(kind, PowerProfile | Battery) { 0.8 } else { 1.0 };
            tile.set_icon(&CcGlyph::new(glyph, scale).area, linked, false);
            tile.sub.set_visible(linked);
            tile.body.set_span(span);
            tile.button
        }
        _ => {
            let tile = CircleTile::new(glyph, name, "");
            tile.show(cc_controls::state(kind).on.map(|_| false), None);
            tile.sub.set_visible(false);
            tile.set_span(span);
            tile.button
        }
    };
    if let Some(inside) = button.child() {
        inside.set_can_target(false);
        inside.set_can_focus(false);
    }
    if let Some(anim) = glass_anim(button.upcast_ref()) {
        anim.set_shape(tile_shape(kind, height as f64));
    }
    button.set_size_request(width, height);
    button
}
