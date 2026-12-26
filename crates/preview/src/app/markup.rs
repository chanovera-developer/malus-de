//! Barras de marcado y de formulario, y sus menús: figuras, trazo, colores, letra y firma.

use super::canvas::{Event, Tool};
use super::widgets::{self, Menu};
use super::window::Win;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Orientation, Revealer};
use malus_de_common::i18n::t;
use preview_core::annot::{self, Annot, Color, Dash, Kind, Style};
use preview_core::document::DocKind;
use preview_core::geom::Rect;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    None,
    Markup,
    Form,
}

pub struct Bar {
    pub root: Revealer,
    row: GtkBox,
    pub mode: Cell<Mode>,
    built: Cell<Option<(Mode, DocKind)>>,
    tools: RefCell<Vec<(Tool, Button)>>,
    /// Muestras de color de borde y relleno.
    colors: RefCell<Vec<DrawingArea>>,
}

/// Las figuras del menú, con la acción que las añade.
const SHAPES: [(&str, &str, &str); 10] = [
    ("line", "menu_line", "add-line"),
    ("arrow", "menu_arrow", "add-arrow"),
    ("rectangle", "menu_rectangle", "add-rectangle"),
    ("rounded", "shape_rounded", "add-rounded"),
    ("oval", "menu_oval", "add-oval"),
    ("bubble", "menu_bubble", "add-bubble"),
    ("polygon", "menu_polygon", "add-polygon"),
    ("star", "menu_star", "add-star"),
    ("mask", "menu_mask", "add-mask"),
    ("loupe", "menu_magnify", "add-loupe"),
];

pub fn kind_name(k: Kind) -> &'static str {
    t(match k {
        Kind::Highlight => "preview.menu_highlight",
        Kind::Underline => "preview.menu_underline",
        Kind::Strike => "preview.menu_strike",
        Kind::Rectangle => "preview.menu_rectangle",
        Kind::RoundedRectangle => "preview.shape_rounded",
        Kind::Oval => "preview.menu_oval",
        Kind::Line => "preview.menu_line",
        Kind::Arrow => "preview.menu_arrow",
        Kind::Polygon => "preview.menu_polygon",
        Kind::Star => "preview.menu_star",
        Kind::Text => "preview.menu_text",
        Kind::Bubble => "preview.menu_bubble",
        Kind::Mask => "preview.menu_mask",
        Kind::Loupe => "preview.menu_magnify",
        Kind::Note => "preview.menu_note",
        Kind::Signature => "preview.menu_signature",
        Kind::Sketch => "preview.tool_sketch",
        Kind::Draw => "preview.tool_draw",
        Kind::Redact => "preview.menu_redact",
    })
}

impl Bar {
    pub fn new() -> Self {
        let row = GtkBox::builder().spacing(8).halign(Align::Center).valign(Align::Center).css_classes(["pv-markup-bar"]).build();
        let scroll = gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::External).vscrollbar_policy(gtk4::PolicyType::Never).child(&row).build();
        let root = Revealer::builder().transition_type(gtk4::RevealerTransitionType::SlideDown).transition_duration(160).child(&scroll).build();
        Self { root, row, mode: Cell::default(), built: Cell::default(), tools: RefCell::default(), colors: RefCell::default() }
    }

    pub fn set(&self, win: &Rc<Win>, mode: Mode) {
        self.mode.set(mode);
        self.root.set_reveal_child(mode != Mode::None);
        win.canvas.st().forms = mode == Mode::Form;
        win.canvas.queue_draw();
        if mode == Mode::None {
            win.canvas.set_tool(Tool::Text);
        }
        self.sync(win);
    }

    /// Las piezas dependen del tipo de documento.
    pub fn sync(&self, win: &Rc<Win>) {
        let kind = win.canvas.with_doc(|d| d.kind).unwrap_or(DocKind::Pdf);
        let want = (self.mode.get(), kind);
        if want.0 != Mode::None && self.built.replace(Some(want)) != Some(want) {
            self.build(win, want.0, kind);
        }
        let on = win.canvas.tool();
        for (t, b) in self.tools.borrow().iter() {
            widgets::set_on(b, *t == on);
        }
        self.colors.borrow().iter().for_each(|c| c.queue_draw());
    }

    fn build(&self, win: &Rc<Win>, mode: Mode, kind: DocKind) {
        while let Some(c) = self.row.first_child() {
            self.row.remove(&c);
        }
        self.tools.borrow_mut().clear();
        self.colors.borrow_mut().clear();
        let tool = |icon: &str, key: &str, tool: Tool, action: &str| -> gtk4::Widget {
            let b = widgets::tool(icon, t(&format!("preview.{key}")), Some(action));
            self.tools.borrow_mut().push((tool, b.clone()));
            b.upcast()
        };
        let act = |icon: &str, key: &str, action: &str| -> gtk4::Widget { widgets::tool(icon, t(&format!("preview.{key}")), Some(action)).upcast() };
        let drop = |icon: &str, key: &str, f: fn(&Rc<Win>, &Button)| -> gtk4::Widget {
            let b = widgets::drop_button(icon, t(&format!("preview.{key}")));
            let w = Rc::downgrade(win);
            b.connect_clicked(move |b| {
                if let Some(w) = w.upgrade() {
                    f(&w, b);
                }
            });
            b.upcast()
        };
        let group = |ws: Vec<gtk4::Widget>| {
            let refs: Vec<&gtk4::Widget> = ws.iter().collect();
            self.row.append(&widgets::capsule(&refs));
        };
        if kind == DocKind::Model && mode == Mode::Markup {
            group(vec![tool("move", "menu_move_3d", Tool::Move3d, "tool-move3d"), tool("rotate-left", "menu_rotate_3d", Tool::Rotate3d, "tool-rotate3d"), tool("resize", "menu_scale_3d", Tool::Scale3d, "tool-scale3d")]);
            group(vec![drop("model", "menu_add_scene", scene_menu)]);
        } else {
            let mut select = vec![tool("text-select", "menu_text_selection", Tool::Text, "tool-text"), tool("rect-select", "menu_rect_selection", Tool::Rect, "tool-rect")];
            if kind == DocKind::Image && mode == Mode::Markup {
                select.push(tool("auto-select", "menu_auto_selection", Tool::Auto, "tool-auto"));
            }
            select.push(tool("redact", "menu_redact", Tool::Redact, "tool-redact"));
            if mode == Mode::Form {
                select.push(drop("signature", "menu_signature", signature_menu));
                group(select);
                group(vec![act("text", "menu_text", "add-text"), act("crop", "menu_crop", "crop")]);
            } else {
                group(select);
                group(vec![tool("sketch", "tool_sketch", Tool::Sketch, "tool-sketch"), tool("draw", "tool_draw", Tool::Draw, "tool-draw")]);
                group(vec![drop("shapes", "shapes", shapes_menu), act("text", "menu_text", "add-text"), drop("signature", "menu_signature", signature_menu), act("note", "menu_note", "add-note")]);
                let (stroke, s1) = color_button("border", t("preview.border_color"), win, |s| s.stroke);
                let (fill, s2) = color_button("fill", t("preview.fill_color"), win, |s| s.fill);
                *self.colors.borrow_mut() = vec![s1, s2];
                for (b, border) in [(&stroke, true), (&fill, false)] {
                    let w = Rc::downgrade(win);
                    b.connect_clicked(move |b| {
                        if let Some(w) = w.upgrade() {
                            color_menu(&w, b, border);
                        }
                    });
                }
                group(vec![drop("stroke", "shape_style", stroke_menu), stroke.upcast(), fill.upcast(), drop("font", "text_style", font_menu)]);
                let mut last = vec![act("crop", "menu_crop", "crop")];
                if kind == DocKind::Image {
                    last.push(act("adjust", "menu_adjust_color", "adjust-color"));
                    last.push(act("resize", "menu_adjust_size", "adjust-size"));
                }
                group(last);
            }
        }
        let close = Button::builder().icon_name("window-close-symbolic").has_frame(false).valign(Align::Center).tooltip_text(t("preview.hide_bar")).css_classes(["pv-tool", "pv-close"]).build();
        let w = Rc::downgrade(win);
        close.connect_clicked(move |_| {
            if let Some(w) = w.upgrade() {
                w.set_bar(Mode::None);
            }
        });
        self.row.append(&close);
    }
}

/// Botón cuyo icono lleva debajo una raya con el color de ahora.
fn color_button(icon: &str, tip: &str, win: &Rc<Win>, get: fn(&Style) -> Option<Color>) -> (Button, DrawingArea) {
    let line = DrawingArea::builder().content_width(16).content_height(3).can_target(false).halign(Align::Center).build();
    let w = Rc::downgrade(win);
    line.set_draw_func(move |a, cr, wd, h| {
        let Some(win) = w.upgrade() else { return };
        let c = get(&win.style_now());
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, f64::from(wd), f64::from(h), 1.5);
        match c {
            Some(c) => cr.set_source_rgba(c.0, c.1, c.2, c.3.max(0.25)),
            None => {
                let f = a.color();
                cr.set_source_rgba(f64::from(f.red()), f64::from(f.green()), f64::from(f.blue()), 0.25);
            }
        }
        let _ = cr.fill();
    });
    let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).valign(Align::Center).build();
    col.append(&widgets::image(icon, 15));
    col.append(&line);
    let row = GtkBox::builder().spacing(1).halign(Align::Center).build();
    row.append(&col);
    row.append(&gtk4::Image::builder().icon_name("pan-down-symbolic").pixel_size(10).build());
    let b = Button::builder().child(&row).tooltip_text(tip).has_frame(false).valign(Align::Center).css_classes(["pv-tool", "pv-drop"]).build();
    b.set_focus_on_click(false);
    (b, line)
}

fn shapes_menu(win: &Rc<Win>, anchor: &Button) {
    let m = Menu::new();
    let grid = gtk4::Grid::builder().column_spacing(2).row_spacing(2).build();
    for (i, (icon, key, action)) in SHAPES.iter().enumerate() {
        let b = widgets::tool(icon, t(&format!("preview.{key}")), Some(action));
        let p = m.pop.popover.downgrade();
        b.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
        });
        grid.attach(&b, (i % 5) as i32, (i / 5) as i32, 1, 1);
    }
    m.add(&grid);
    let _ = win;
    m.popup(anchor, None);
}

fn scene_menu(win: &Rc<Win>, anchor: &Button) {
    let m = Menu::new();
    let app = &win.app.gtk;
    m.heading(t("preview.menu_shapes_3d"));
    for (key, a) in [("capsule", "scene-capsule"), ("cone", "scene-cone"), ("cube", "scene-cube"), ("cylinder", "scene-cylinder"), ("plane", "scene-plane"), ("sphere", "scene-sphere")] {
        m.action(app, t(&format!("preview.menu_{key}")), "", a);
    }
    m.sep();
    m.heading(t("preview.menu_lights"));
    for (key, a) in [("light_cylinder", "light-cylinder"), ("light_distant", "light-distant"), ("light_rect", "light-rect"), ("light_sphere", "light-sphere")] {
        m.action(app, t(&format!("preview.menu_{key}")), "", a);
    }
    m.popup(anchor, None);
}

fn preview_line(width: f64, dash: Dash) -> DrawingArea {
    let a = DrawingArea::builder().content_width(96).content_height(18).can_target(false).build();
    a.set_draw_func(move |a, cr, w, h| {
        let c = a.color();
        let style = Style { stroke: Some((f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), 0.9)), width, dash, ..Style::default() };
        let y = f64::from(h) / 2.0;
        let mut an = Annot::new(Kind::Line, Rect::new(4.0, y, f64::from(w) - 8.0, 0.0), &style);
        an.points = vec![(4.0, y), (f64::from(w) - 4.0, y)];
        an.draw(cr, (f64::from(w), f64::from(h)), None);
    });
    a
}

fn stroke_menu(win: &Rc<Win>, anchor: &Button) {
    let m = Menu::new();
    let now = win.style_now();
    let mark = |on: bool, w: &DrawingArea| {
        let row = GtkBox::new(Orientation::Horizontal, 7);
        row.append(&gtk4::Label::builder().label(if on { "✓" } else { "" }).width_request(12).build());
        row.append(w);
        row
    };
    for width in [1.0, 2.0, 3.0, 5.0, 8.0, 12.0] {
        let w = win.clone();
        m.row(&mark((now.width - width).abs() < 0.01, &preview_line(width, Dash::Solid)), move || w.set_style(|s| s.width = width));
    }
    m.sep();
    for dash in [Dash::Solid, Dash::Dashed, Dash::Rough] {
        let w = win.clone();
        m.row(&mark(now.dash == dash, &preview_line(3.0, dash)), move || w.set_style(|s| s.dash = dash));
    }
    m.sep();
    let w = win.clone();
    m.item(t("preview.shadow"), "", now.shadow, move || {
        let on = !w.style_now().shadow;
        w.set_style(|s| s.shadow = on);
    });
    m.popup(anchor, None);
}

fn color_menu(win: &Rc<Win>, anchor: &Button, border: bool) {
    let m = Menu::new();
    let now = win.style_now();
    let w = win.clone();
    let b = widgets::palette_box(
        if border { now.stroke } else { now.fill },
        Some(t("preview.no_color")),
        t("preview.more_colors"),
        win.window.upcast_ref(),
        &m.pop.popover,
        move |c| w.set_style(|s| if border { s.stroke = c } else { s.fill = c }),
    );
    m.add(&b);
    m.popup(anchor, None);
}

fn font_menu(win: &Rc<Win>, anchor: &Button) {
    let pop = malus_de_ui::bubble::Bubble::menu();
    let now = win.style_now().font;
    let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).css_classes(["pv-font-panel"]).build();
    let desc = gtk4::pango::FontDescription::from_string(&now.family);
    let family = gtk4::FontDialogButton::builder().dialog(&gtk4::FontDialog::builder().modal(true).build()).level(gtk4::FontLevel::Family).use_font(true).font_desc(&desc).css_classes(["pv-font-button"]).build();
    let w = win.clone();
    family.connect_font_desc_notify(move |b| {
        if let Some(f) = b.font_desc().and_then(|d| d.family()) {
            w.set_style(|s| s.font.family = f.to_string());
        }
    });
    let size = gtk4::SpinButton::with_range(4.0, 400.0, 1.0);
    size.set_value(now.size);
    size.add_css_class("pv-spin");
    let w = win.clone();
    size.connect_value_changed(move |s| {
        let v = s.value();
        w.set_style(|s| s.font.size = v);
    });
    let top = GtkBox::builder().spacing(6).build();
    family.set_hexpand(true);
    top.append(&family);
    top.append(&size);
    col.append(&top);

    let row = GtkBox::builder().spacing(3).build();
    for (icon, key, on, set) in [
        ("format-text-bold-symbolic", "bold", now.bold, (|f| f.bold = !f.bold) as fn(&mut annot::Font)),
        ("format-text-italic-symbolic", "italic", now.italic, |f| f.italic = !f.italic),
        ("format-text-underline-symbolic", "underline", now.underline, |f| f.underline = !f.underline),
    ] {
        let b = gtk4::ToggleButton::builder().icon_name(icon).active(on).has_frame(false).tooltip_text(t(&format!("preview.{key}"))).css_classes(["pv-tool"]).build();
        let w = win.clone();
        b.connect_toggled(move |_| w.set_style(|s| set(&mut s.font)));
        row.append(&b);
    }
    let sep = gtk4::Separator::new(Orientation::Vertical);
    row.append(&sep);
    let mut first: Option<gtk4::ToggleButton> = None;
    for (icon, key, align) in [
        ("format-justify-left-symbolic", "align_left", annot::Align::Left),
        ("format-justify-center-symbolic", "align_center", annot::Align::Center),
        ("format-justify-right-symbolic", "align_right", annot::Align::Right),
        ("format-justify-fill-symbolic", "align_justify", annot::Align::Justify),
    ] {
        let b = gtk4::ToggleButton::builder().icon_name(icon).active(now.align == align).has_frame(false).tooltip_text(t(&format!("preview.{key}"))).css_classes(["pv-tool"]).build();
        match &first {
            Some(f) => b.set_group(Some(f)),
            None => first = Some(b.clone()),
        }
        let w = win.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                w.set_style(|s| s.font.align = align);
            }
        });
        row.append(&b);
    }
    col.append(&row);
    let w = win.clone();
    col.append(&widgets::palette_box(Some(now.color), None, t("preview.more_colors"), win.window.upcast_ref(), &pop.popover, move |c| {
        if let Some(c) = c {
            w.set_style(|s| s.font.color = c);
        }
    }));
    pop.body.append(&col);
    widgets::popup(&pop.popover, anchor, None);
}

/// Miniatura de una firma, del color del texto.
pub fn signature_picture(s: &preview_core::settings::Signature, w: i32, h: i32) -> DrawingArea {
    let a = DrawingArea::builder().content_width(w).content_height(h).can_target(false).build();
    let s = s.clone();
    a.set_draw_func(move |a, cr, w, h| {
        let (w, h) = (f64::from(w) - 6.0, f64::from(h) - 6.0);
        let (sw, sh) = if w / h > s.aspect { (h * s.aspect, h) } else { (w, w / s.aspect) };
        let c = a.color();
        let style = Style { stroke: Some((f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), 1.0)), width: (sh / 24.0).max(1.0), ..Style::default() };
        let mut an = Annot::new(Kind::Signature, Rect::new(3.0 + (w - sw) / 2.0, 3.0 + (h - sh) / 2.0, sw, sh), &style);
        an.strokes.clone_from(&s.strokes);
        an.draw(cr, (w, h), None);
    });
    a
}

pub fn signature_menu(win: &Rc<Win>, anchor: &Button) {
    let m = Menu::new();
    let list = win.app.settings.borrow().signatures.clone();
    for (i, s) in list.iter().enumerate() {
        let row = GtkBox::builder().spacing(8).build();
        row.append(&signature_picture(s, 150, 44));
        let del = Button::builder().icon_name("window-close-symbolic").has_frame(false).valign(Align::Center).tooltip_text(t("preview.delete_signature")).css_classes(["pv-mini"]).build();
        let (w, p) = (win.clone(), m.pop.popover.downgrade());
        del.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            w.app.set(|s| {
                if i < s.signatures.len() {
                    s.signatures.remove(i);
                }
            });
            w.app.refresh_menu();
        });
        row.append(&del);
        let w = win.clone();
        let b = m.row(&row, move || w.add_signature(i));
        malus_de_ui::button::yield_to_inner(&b);
    }
    if !list.is_empty() {
        m.sep();
    }
    let w = win.clone();
    m.item(t("preview.create_signature"), &widgets::icon_name("add"), false, move || super::signature::show(&w));
    m.popup(anchor, None);
}

pub fn highlight_menu(win: &Rc<Win>, anchor: &impl IsA<gtk4::Widget>) {
    let m = Menu::new();
    let now = win.app.settings.borrow().highlight.clone();
    for (id, c) in annot::HIGHLIGHTS {
        let row = GtkBox::new(Orientation::Horizontal, 7);
        row.append(&gtk4::Label::builder().label(if now == id { "✓" } else { "" }).width_request(12).build());
        row.append(&widgets::swatch(Some(c), 16));
        row.append(&widgets::label(t(&format!("preview.color_{id}")), "pv-menu-label"));
        let w = win.clone();
        m.row(&row, move || w.use_marker(id));
    }
    m.sep();
    for (id, key, icon) in [("underline", "menu_underline", "format-text-underline-symbolic"), ("strike", "menu_strike", "format-text-strikethrough-symbolic")] {
        let w = win.clone();
        m.item(t(&format!("preview.{key}")), icon, now == id, move || w.use_marker(id));
    }
    m.popup(anchor, None);
}

/// Tipo y color de un marcador por su nombre en las preferencias.
pub fn marker(id: &str) -> (Kind, Color) {
    match id {
        "underline" => (Kind::Underline, (0.88, 0.2, 0.2, 1.0)),
        "strike" => (Kind::Strike, (0.88, 0.2, 0.2, 1.0)),
        c => (Kind::Highlight, annot::HIGHLIGHTS.iter().find(|h| h.0 == c).map_or(annot::YELLOW, |h| h.1)),
    }
}

impl Win {
    pub fn set_bar(self: &Rc<Self>, mode: Mode) {
        self.bar.set(self, mode);
        self.tools.update(self);
        self.app.refresh_menu();
    }

    /// Aspecto de lo elegido o, sin nada elegido, el que tendrá lo próximo.
    pub fn style_now(&self) -> Style {
        let sel = self.canvas.selected_annots();
        let one = sel.first().and_then(|id| self.canvas.with_doc(|d| d.pages.iter().find_map(|p| p.annot(*id).map(|a| a.style.clone()))).flatten());
        one.unwrap_or_else(|| self.canvas.st().style.clone())
    }

    pub fn set_style(self: &Rc<Self>, f: impl Fn(&mut Style)) {
        self.canvas.edit_selected(t("preview.undo_style"), |a| {
            f(&mut a.style);
            if a.kind == Kind::Text {
                a.rect.h = a.text_height().max(a.style.font.size * 1.5);
            }
        });
        let mut style = self.canvas.st().style.clone();
        f(&mut style);
        self.canvas.st().style = style.clone();
        self.app.set(|s| s.style = style);
        self.bar.sync(self);
    }

    /// Elige marcador: marca lo que haya seleccionado y lo deja puesto.
    pub fn use_marker(self: &Rc<Self>, id: &str) {
        self.app.set(|s| s.highlight = id.into());
        let (kind, color) = marker(id);
        if !self.canvas.mark_selection(super::canvas::mark_name(kind), kind, color) {
            self.canvas.st().marker = Some((kind, color));
            self.canvas.set_tool(Tool::Text);
        }
        self.tools.update(self);
    }

    pub fn toggle_marker(self: &Rc<Self>) {
        let on = self.canvas.st().marker.take().is_some();
        if on {
            self.tools.update(self);
            return;
        }
        let id = self.app.settings.borrow().highlight.clone();
        self.use_marker(&id);
    }

    pub fn add_shape(self: &Rc<Self>, kind: Kind) {
        let style = self.canvas.st().style.clone();
        let name = format!("{} {}", t("preview.undo_add"), kind_name(kind).to_lowercase());
        let id = self.canvas.insert(&name, |c, u| {
            let (w, h) = match kind {
                Kind::Text => (180.0, 24.0),
                Kind::Line | Kind::Arrow => (130.0, 80.0),
                Kind::Star | Kind::Polygon | Kind::Loupe => (110.0, 110.0),
                Kind::Mask => (240.0, 160.0),
                _ => (140.0, 90.0),
            };
            let (w, h) = (w * u, h * u);
            let mut s = style.clone();
            // Tamaños pensados en puntos: en una imagen densa crecen con ella.
            s.width *= u;
            s.font.size *= u;
            if matches!(kind, Kind::Text) {
                s.stroke = None;
            }
            if kind == Kind::Note {
                (s.stroke, s.fill) = (None, Some(preview_core::annot::YELLOW));
            }
            let mut a = Annot::new(kind, Rect::new(c.0 - w / 2.0, c.1 - h / 2.0, w, h), &s);
            if kind == Kind::Text {
                a.rect.h = a.text_height().max(s.font.size * 1.5);
            }
            a
        });
        self.canvas.set_tool(Tool::Text);
        let Some(id) = id else { return };
        self.canvas.select_annots(vec![id]);
        match kind {
            Kind::Text => self.canvas.edit_annot(id, true),
            Kind::Note => self.on_canvas(Event::Note(id)),
            _ => {}
        }
    }

    pub fn add_signature(self: &Rc<Self>, i: usize) {
        let Some(s) = self.app.settings.borrow().signatures.get(i).cloned() else { return };
        let name = format!("{} {}", t("preview.undo_add"), t("preview.menu_signature").to_lowercase());
        self.canvas.insert(&name, |c, u| {
            let w = 150.0 * u;
            let h = w / s.aspect.max(0.2);
            let style = Style { stroke: Some((0.0, 0.0, 0.0, 1.0)), fill: None, width: h / 24.0, ..Style::default() };
            let mut a = Annot::new(Kind::Signature, Rect::new(c.0 - w / 2.0, c.1 - h / 2.0, w, h), &style);
            a.strokes.clone_from(&s.strokes);
            a
        });
        self.canvas.set_tool(Tool::Text);
    }
}
