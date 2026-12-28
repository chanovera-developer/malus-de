//! Lo que hace cada acción de los menús sobre la ventana, y cuáles se pueden usar ahora.

use super::canvas::{mark_name, Tool, ZoomMode};
use super::markup::{marker, Mode};
use super::menu::MenuState;
use super::side::Pane;
use super::window::Win;
use super::{adjust, customize, dialogs, print, share, signature, slideshow, widgets, work};
use gtk4::prelude::*;
use gtk4::{gdk, gio};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcMessage, WindowPlace};
use preview_core::annot::{next_id, Annot, Kind};
use preview_core::document::{DocKind, Document, Page, Renderer, Source, Values};
use preview_core::geom::Rect;
use preview_core::model::{add, primitive, Env, Light, LightKind, Mat4, Material, Object, Primitive, Scene, V3};
use preview_core::poppler::{PERM_ANNOTATE, PERM_ASSEMBLE, PERM_COPY, PERM_FORMS, PERM_PRINT};
use preview_core::raster::Raster;
use preview_core::settings::{Engine, PageLayout};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// Acciones que no están en los menús pero sí en las barras.
pub const EXTRA: [&str; 5] = ["form", "highlight", "tool-sketch", "tool-draw", "add-rounded"];

/// Lo copiado desde Vista Previa, para pegarlo tal cual y no como imagen.
#[derive(Default)]
struct Clip {
    token: String,
    annots: Vec<Annot>,
    pages: Vec<Arc<Page>>,
    values: Values,
}

const CLIP_MIME: &str = "application/x-malus-preview";

thread_local! {
    static CLIP: RefCell<Clip> = RefCell::default();
}

const DEVICES: [(&str, &[&str]); 2] = [("import-phone", &["mtp", "afc"]), ("import-camera", &["gphoto2"])];

/// Carpeta de un teléfono o una cámara montados por GVfs.
fn device(schemes: &[&str]) -> Option<PathBuf> {
    gio::VolumeMonitor::get().mounts().iter().map(|m| m.root()).find(|r| schemes.iter().any(|s| r.has_uri_scheme(s))).and_then(|r| r.path())
}

fn shape(action: &str) -> Option<Kind> {
    Some(match action.strip_prefix("add-")? {
        "rectangle" => Kind::Rectangle,
        "rounded" => Kind::RoundedRectangle,
        "oval" => Kind::Oval,
        "line" => Kind::Line,
        "arrow" => Kind::Arrow,
        "polygon" => Kind::Polygon,
        "star" => Kind::Star,
        "text" => Kind::Text,
        "bubble" => Kind::Bubble,
        "mask" => Kind::Mask,
        "loupe" => Kind::Loupe,
        "note" => Kind::Note,
        _ => return None,
    })
}

fn tool(action: &str) -> Option<Tool> {
    Some(match action.strip_prefix("tool-")? {
        "text" => Tool::Text,
        "rect" => Tool::Rect,
        "auto" => Tool::Auto,
        "redact" => Tool::Redact,
        "sketch" => Tool::Sketch,
        "draw" => Tool::Draw,
        "move3d" => Tool::Move3d,
        "rotate3d" => Tool::Rotate3d,
        "scale3d" => Tool::Scale3d,
        _ => return None,
    })
}

const LAYOUTS: [(&str, PageLayout); 3] = [("layout-continuous", PageLayout::Continuous), ("layout-single", PageLayout::Single), ("layout-two", PageLayout::Two)];
const ENGINES: [(&str, Engine); 3] = [("engine-standard", Engine::Standard), ("engine-fast", Engine::Fast), ("engine-rays", Engine::RayTracer)];
const PANES: [(&str, Pane); 4] = [("side-thumbnails", Pane::Thumbnails), ("side-outline", Pane::Outline), ("side-notes", Pane::Notes), ("side-bookmarks", Pane::Bookmarks)];

/// Campo de texto con el foco, si lo hay: cortar, copiar y pegar son suyos.
fn text_focus(win: &Win) -> Option<gtk4::Widget> {
    let f = GtkWindowExt::focus(&win.window)?;
    (f.is::<gtk4::Text>() || f.is::<gtk4::TextView>()).then_some(f)
}

impl Win {
    pub fn run(self: &Rc<Self>, name: &str) {
        let index = |prefix: &str| name.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok());
        if let Some(f) = text_focus(self) {
            // `Text` y `TextView` tienen las mismas acciones de portapapeles.
            let own = match name {
                "cut" => Some("clipboard.cut"),
                "copy" => Some("clipboard.copy"),
                "paste" => Some("clipboard.paste"),
                "delete" => Some("selection.delete"),
                "select-all" => Some("selection.select-all"),
                "undo" => Some("text.undo"),
                "redo" => Some("text.redo"),
                "emoji" => Some("misc.insert-emoji"),
                _ => None,
            };
            if let Some(a) = own {
                let _ = f.activate_action(a, None);
                return;
            }
        }
        // Lo que se estaba escribiendo se da por bueno antes de tocar otra cosa: un texto vacío
        // se retira deshaciendo el último paso, y ese paso tiene que seguir siendo el suyo.
        if !["zoom", "font", "text-", "side-", "show", "inspector", "actual"].iter().any(|p| name.starts_with(p)) {
            self.canvas.commit_editor();
        }
        if let Some((_, l)) = LAYOUTS.iter().find(|l| l.0 == name) {
            self.set_sheet(false);
            self.canvas.set_layout(*l);
            self.app.refresh_menu();
            return;
        }
        if let Some((_, e)) = ENGINES.iter().find(|e| e.0 == name) {
            self.canvas.edit_view(|_, v| v.engine = *e);
            self.app.refresh_menu();
            return;
        }
        if let Some((_, p)) = PANES.iter().find(|p| p.0 == name) {
            self.show_pane(*p);
            return;
        }
        if let Some(k) = shape(name) {
            self.add_shape(k);
            return;
        }
        if let Some(t) = tool(name) {
            if self.bar.mode.get() == Mode::None && !matches!(t, Tool::Text | Tool::Rect) {
                self.set_bar(Mode::Markup);
            }
            // Pulsar la que está puesta vuelve a la de siempre.
            let t = if self.canvas.tool() == t { Tool::Text } else { t };
            if t == Tool::Redact {
                dialogs::redact_warning(self);
            }
            self.canvas.st().marker = None;
            self.canvas.set_tool(t);
            return;
        }
        if name.starts_with("scene-") || name.starts_with("light-") || name.starts_with("pivot-") {
            self.scene_action(name);
            return;
        }
        match name {
            "close" => self.close(|_| {}),
            "close-document" => self.close_document(self.doc_id()),
            "save" => self.save(self.doc_id(), |_| {}),
            "duplicate" => self.duplicate(),
            "rename" => self.rename(),
            "move-to" => self.move_to(),
            "revert" => self.revert(),
            "password" => dialogs::permissions(self, true),
            "permissions" => dialogs::permissions(self, false),
            "import-scanner" => self.scan(),
            "export" => dialogs::export(self),
            "export-pdf" => self.export_pdf(),
            "share" => share::show(self),
            "print" => print::run(self),
            "undo" | "redo" => {
                self.canvas.commit_editor();
                let id = self.doc_id();
                self.with(id, |d| if name == "undo" { d.undo() } else { d.redo() });
                self.canvas.select_annots(Vec::new());
                self.pages_changed();
            }
            "cut" => {
                self.copy();
                self.delete();
            }
            "copy" => self.copy(),
            "paste" => self.paste(),
            "delete" => self.delete(),
            "deselect" => self.canvas.clear_selection(),
            "select-all" => {
                if self.is_sheet() || self.thumbs.has_focus() {
                    self.sheet.select_all();
                    self.thumbs.select_all();
                } else {
                    self.canvas.select_all();
                }
            }
            "invert-selection" => self.canvas.invert_selection(),
            "insert-file" => self.insert_files(),
            "insert-blank" => {
                let (id, at) = (self.doc_id(), self.canvas.current() + 1);
                let page = self.with(id, |d| d.edit(t("preview.undo_insert_pages"), |d| d.insert_blank(at)));
                self.pages_changed();
                self.show_document(id, page);
            }
            "trash" => self.trash(),
            "find" => {
                if !self.tools.root.is_visible() {
                    self.tools.root.set_visible(true);
                }
                self.tools.search.grab_focus();
            }
            "find-next" => self.step_hit(true),
            "find-previous" => self.step_hit(false),
            "find-selection" => {
                let q: String = self.canvas.selected_text().split_whitespace().collect::<Vec<_>>().join(" ");
                self.tools.search.set_text(&q);
            }
            "find-reveal" => {
                let ids = self.canvas.selected_annots();
                let at = self.canvas.text_selection().first().and_then(|(p, r, i)| Some((*p, *i.text.range_rects(r.clone()).first()?)));
                let at = at.or_else(|| self.canvas.with_doc(|d| d.pages.iter().find_map(|p| Some((p.id, p.annots.iter().find(|a| ids.contains(&a.id))?.bounds())))).flatten());
                if let Some((i, r)) = at.and_then(|(p, r)| Some((self.canvas.with_doc(|d| d.index_of(p)).flatten()?, r))) {
                    self.canvas.reveal(i, r);
                }
            }
            "speak" => self.speak(),
            "stop-speaking" => self.stop_speaking(),
            "autofill" => self.autofill(),
            "sidebar" => self.set_sidebar(!self.sidebar_shown()),
            "contact-sheet" => self.set_sheet(!self.is_sheet()),
            "proof-none" => self.set_proof(None),
            "image-background" => {
                let on = !self.canvas.st().checker;
                self.canvas.st().checker = on;
                self.canvas.edit_view(|_, v| v.background = !on);
                self.canvas.queue_draw();
                self.app.refresh_menu();
            }
            "zoom-actual" => self.canvas.set_zoom(ZoomMode::Fixed(1.0), None),
            "zoom-fit" => self.canvas.set_zoom(ZoomMode::Fit, None),
            "zoom-in" | "zoom-out" => {
                let k = if name == "zoom-in" { 1.25 } else { 0.8 };
                if self.is_sheet() {
                    self.sheet.set_size((self.sheet.size() * k).clamp(70.0, 460.0));
                } else {
                    self.canvas.zoom_by(k, None);
                }
            }
            "zoom-selection" => {
                let at = self.canvas.rect_selection().or_else(|| {
                    let (p, r, i) = self.canvas.text_selection().into_iter().next()?;
                    let rects = i.text.range_rects(r);
                    Some((p, rects.iter().skip(1).fold(*rects.first()?, |a, b| a.union(b))))
                });
                if let Some((p, r)) = at {
                    self.canvas.zoom_to_rect(p, r);
                }
            }
            "markup" => self.set_bar(if self.bar.mode.get() == Mode::Markup { Mode::None } else { Mode::Markup }),
            "form" => self.toggle_form(),
            "highlight" => self.toggle_marker(),
            "toolbar" => {
                let on = !self.tools.root.is_visible();
                self.tools.root.set_visible(on);
                self.app.set(|s| s.toolbar_hidden = !on);
                self.app.refresh_menu();
            }
            "customize-toolbar" => customize::show(self),
            "slideshow" => slideshow::show(self),
            "fullscreen" => {
                if self.window.is_fullscreen() {
                    self.window.unfullscreen();
                } else {
                    self.window.fullscreen();
                }
            }
            "go-up" | "go-down" => {
                if let Some(a) = self.canvas.vadjustment() {
                    let d = self.canvas.screenful();
                    a.set_value(a.value() + if name == "go-up" { -d } else { d });
                }
            }
            "go-previous" | "go-next" => self.step(name == "go-next"),
            "go-to-page" => dialogs::go_to_page(self),
            "go-back" => self.canvas.travel(false),
            "go-forward" => self.canvas.travel(true),
            "inspector" => {
                self.inspector.toggle(self);
                self.tools.update(self);
                self.app.refresh_menu();
            }
            "loupe" => {
                let on = !self.canvas.st().loupe;
                self.canvas.st().loupe = on;
                self.canvas.queue_draw();
                self.tools.update(self);
                self.app.refresh_menu();
            }
            "adjust-color" => adjust::show(self),
            "adjust-size" => dialogs::size(self),
            "mark-highlight" | "mark-underline" | "mark-strike" => {
                let id = match name {
                    "mark-underline" => "underline".to_string(),
                    "mark-strike" => "strike".to_string(),
                    _ => self.app.settings.borrow().highlight.clone(),
                };
                let (kind, color) = marker(if name == "mark-highlight" && matches!(id.as_str(), "underline" | "strike") { "yellow" } else { &id });
                self.canvas.mark_selection(mark_name(kind), kind, color);
            }
            "signatures" => signature::manage(self),
            "bookmark" => self.toggle_bookmark(),
            "rotate-left" => self.edit_pages(t("preview.undo_rotate"), |p| p.rotate(3)),
            "rotate-right" => self.edit_pages(t("preview.undo_rotate"), |p| p.rotate(1)),
            "flip-horizontal" => self.edit_pages(t("preview.undo_flip"), |p| p.flip(true)),
            "flip-vertical" => self.edit_pages(t("preview.undo_flip"), |p| p.flip(false)),
            "crop" => self.crop(),
            "remove-background" => self.remove_background(),
            "assign-profile" => dialogs::profile(self),
            "location" => {
                self.inspector.show_location(self);
                self.app.refresh_menu();
            }
            "object-properties" => {
                self.inspector.show_object(self);
                self.app.refresh_menu();
            }
            "minimize" => self.window.minimize(),
            "maximize" => widgets::tell_compositor(IpcMessage::PlaceActiveWindow { to: WindowPlace::Fill }),
            _ => {
                if let Some(i) = index("proof-") {
                    self.set_proof(Some(i));
                } else if let Some(i) = index("signature-") {
                    self.add_signature(i);
                } else if let Some(i) = index("env-") {
                    if let Some(e) = Env::ALL.get(i) {
                        self.canvas.edit_view(|_, v| v.env = *e);
                        self.app.refresh_menu();
                    }
                } else if let Some((_, s)) = DEVICES.iter().find(|d| d.0 == name) {
                    let Some(dir) = device(s) else { return };
                    let w = self.clone();
                    let req = super::open_request(t("preview.open_title")).multiple(true).folder(Some(dir));
                    malus_de_ui::file_chooser::choose(Some(self.window.upcast_ref()), req, move |p| {
                        if !p.is_empty() {
                            w.app.open(p, Some(w.clone()));
                        }
                    });
                } else {
                    tracing::debug!("Acción sin efecto: {name}");
                }
            }
        }
    }

    /// Página anterior o siguiente; al final de un documento, el de al lado.
    fn step(self: &Rc<Self>, forward: bool) {
        let n = self.canvas.with_doc(|d| d.pages.len()).unwrap_or(0);
        let c = self.canvas.current();
        if (forward && c + 1 < n) || (!forward && c > 0) {
            self.canvas.step_page(forward);
            return;
        }
        let id = self.doc_id();
        let next = {
            let docs = self.docs.borrow();
            let i = docs.iter().position(|d| d.id == id).unwrap_or(0);
            let j = if forward { i + 1 } else { i.wrapping_sub(1) };
            docs.get(j).map(|d| (d.id, if forward { d.pages.first() } else { d.pages.last() }.map(|p| p.id)))
        };
        if let Some((d, p)) = next {
            self.show_document(d, p);
        }
    }

    /// Cambia las páginas elegidas, un paso atrás por documento.
    pub fn edit_pages(self: &Rc<Self>, name: &str, f: impl Fn(&mut Page)) {
        let targets = self.target_pages();
        let mut docs: Vec<u64> = targets.iter().map(|x| x.0).collect();
        docs.dedup();
        for doc in docs {
            self.with(doc, |d| {
                d.edit(name, |d| {
                    for (_, p) in targets.iter().filter(|x| x.0 == doc) {
                        if let Some(p) = d.page_mut(*p) {
                            f(p);
                        }
                    }
                })
            });
        }
        self.canvas.clear_selection();
        self.pages_changed();
    }

    fn crop(self: &Rc<Self>) {
        let rect = self.canvas.rect_selection();
        let mask = self.canvas.mask_selection();
        if let Some((page, r)) = rect {
            let id = self.doc_id();
            let (w, h) = self.canvas.page_arc(page).map_or((0.0, 0.0), |p| p.size());
            let Some(r) = r.intersect(&Rect::new(0.0, 0.0, w, h)).filter(|r| r.w >= 1.0 && r.h >= 1.0) else { return };
            // Con varias páginas elegidas, el mismo recorte en todas.
            let targets = self.target_pages();
            self.with(id, |d| {
                d.edit(t("preview.undo_crop"), |d| {
                    for (_, p) in targets.iter().filter(|x| x.0 == id) {
                        if let Some(p) = d.page_mut(*p) {
                            p.crop_to(r);
                        }
                    }
                })
            });
        } else if let Some((page, m)) = mask {
            let Some(img) = self.canvas.page_arc(page).and_then(|p| p.image().cloned()) else { return };
            let alpha: Vec<u8> = m.iter().map(|v| if *v { 255 } else { 0 }).collect();
            let at = |f: &dyn Fn(usize) -> usize| m.iter().enumerate().filter(|(_, v)| **v).map(|(i, _)| f(i)).fold((usize::MAX, 0), |a, v| (a.0.min(v), a.1.max(v)));
            let ((x0, x1), (y0, y1)) = (at(&|i| i % img.width), at(&|i| i / img.width));
            let k = img.density.max(0.001);
            let r = Rect::new(x0 as f64 / k, y0 as f64 / k, (x1 + 1 - x0) as f64 / k, (y1 + 1 - y0) as f64 / k);
            let new = img.masked(&alpha);
            let id = self.doc_id();
            self.with(id, |d| {
                d.edit(t("preview.undo_crop"), |d| {
                    if let Some(p) = d.page_mut(page) {
                        p.source = Source::Image(new);
                        p.crop_to(r);
                    }
                })
            });
        } else {
            // Sin nada elegido, primero hay que elegir.
            if self.bar.mode.get() == Mode::None {
                self.set_bar(Mode::Markup);
            }
            self.canvas.set_tool(Tool::Rect);
            self.toast.show(t("preview.crop_hint"));
            return;
        }
        self.canvas.clear_selection();
        self.canvas.set_tool(Tool::Text);
        self.pages_changed();
    }

    fn remove_background(self: &Rc<Self>) {
        let Some(p) = self.canvas.current_page() else { return };
        let Some(img) = p.image().cloned() else { return };
        self.toast.show(t("preview.removing_background"));
        let (id, page) = (self.doc_id(), p.id);
        let w = Rc::downgrade(self);
        work::background(
            move || preview_core::segment::subject(&img).map(|m| img.masked(&m)),
            move |new| {
                let Some(w) = w.upgrade() else { return };
                match new {
                    Some(new) => {
                        w.with(id, |d| {
                            d.edit(t("preview.undo_background"), |d| {
                                if let Some(p) = d.page_mut(page) {
                                    p.source = Source::Image(new);
                                }
                            })
                        });
                        w.toast.hide();
                        w.pages_changed();
                    }
                    None => w.toast.show(t("preview.no_subject")),
                }
            },
        );
    }

    fn set_proof(self: &Rc<Self>, i: Option<usize>) {
        let path = i.and_then(|i| self.app.profiles.borrow().get(i).map(|p| p.1.clone()));
        let data = path.and_then(|p| std::fs::read(p).ok()).map(Arc::new);
        self.proof.set(i.filter(|_| data.is_some()));
        self.canvas.st().proof = data;
        self.canvas.sync();
        self.app.refresh_menu();
    }

    // ---- 3D ----

    fn scene_action(self: &Rc<Self>, name: &str) {
        let Some(p) = self.canvas.current_page() else { return };
        let Source::Model(scene, view) = &p.source else { return };
        let (lo, hi) = scene.bounds();
        if let Some(side) = name.strip_prefix("pivot-") {
            // De −1 a 1 dentro de la caja del objeto.
            let to: V3 = match side {
                "top" => [0.0, 1.0, 0.0],
                "bottom" => [0.0, -1.0, 0.0],
                "left" => [-1.0, 0.0, 0.0],
                "right" => [1.0, 0.0, 0.0],
                "front" => [0.0, 0.0, 1.0],
                "back" => [0.0, 0.0, -1.0],
                _ => [0.0; 3],
            };
            self.canvas.st().pivot = to;
            self.canvas.queue_draw();
            return;
        }
        let size = (0..3).map(|i| hi[i] - lo[i]).fold(0.0f32, f32::max).max(0.001);
        let id = next_id();
        let mut new: Scene = (**scene).clone();
        let label = t(&format!("preview.menu_{}", name.trim_start_matches("scene-").replace('-', "_")));
        if let Some(kind) = match name {
            "light-cylinder" => Some(LightKind::Cylinder),
            "light-distant" => Some(LightKind::Distant),
            "light-rect" => Some(LightKind::Rect),
            "light-sphere" => Some(LightKind::Sphere),
            _ => None,
        } {
            let pos = add(view.target, [size * 0.6, size, size * 0.8]);
            new.lights.push(Light { id, kind, pos, color: [1.0, 0.96, 0.9], power: 1.0 });
        } else {
            let shape = match name {
                "scene-capsule" => Primitive::Capsule,
                "scene-cone" => Primitive::Cone,
                "scene-cube" => Primitive::Cube,
                "scene-cylinder" => Primitive::Cylinder,
                "scene-plane" => Primitive::Plane,
                _ => Primitive::Sphere,
            };
            new.materials.push(Material { name: label.into(), ..Material::default() });
            let k = size * 0.3;
            let at = Mat4::translate([hi[0] + k, lo[1] + k * 0.5, view.target[2]]).then(Mat4::scale([k; 3]));
            new.objects.push(Object { id, name: label.into(), mesh: Arc::new(primitive(shape)), material: new.materials.len() - 1, transform: at });
        }
        let undo = format!("{} {}", t("preview.undo_add"), label.to_lowercase());
        let page = p.id;
        self.canvas.edit(&undo, |d| {
            if let Some(Source::Model(s, v)) = d.page_mut(page).map(|p| &mut p.source) {
                *s = Arc::new(new);
                v.selected = id;
            }
        });
        self.canvas.set_tool(Tool::Move3d);
        self.app.refresh_menu();
    }

    // ---- Portapapeles ----

    /// Imagen de lo elegido: rectángulo, zona automática o la página entera.
    fn picture(&self) -> Option<Raster> {
        let mut r = Renderer::new();
        r.set_values(self.canvas.with_doc(|d| d.values.clone())?);
        if let Some((id, m)) = self.canvas.mask_selection() {
            let p = self.canvas.page_arc(id)?;
            let img = p.image()?;
            let alpha: Vec<u8> = m.iter().map(|v| if *v { 255 } else { 0 }).collect();
            let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
            for (i, _) in m.iter().enumerate().filter(|(_, v)| **v) {
                let (x, y) = (i % img.width, i / img.width);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
            // `cropped` trabaja en píxeles.
            return img.masked(&alpha).cropped(Rect::new(x0 as f64, y0 as f64, (x1 + 1 - x0) as f64, (y1 + 1 - y0) as f64));
        }
        let scale = |p: &Page| p.image().map_or(150.0 / 72.0, |r| r.density);
        if let Some((id, rect)) = self.canvas.rect_selection() {
            let p = self.canvas.page_arc(id)?;
            let (w, h) = p.size();
            return r.render(&p, scale(&p), rect.intersect(&Rect::new(0.0, 0.0, w, h))?, true).ok();
        }
        let p = self.canvas.current_page()?;
        r.render_page(&p, scale(&p), true).ok()
    }

    pub fn copy(self: &Rc<Self>) {
        let clip = self.window.clipboard();
        if !self.canvas.with_doc(|d| d.allows(PERM_COPY)).unwrap_or(false) {
            self.toast.show(t("preview.not_allowed"));
            return;
        }
        let text = self.canvas.selected_text();
        let annots = self.canvas.selected_annots();
        if !text.is_empty() {
            clip.set_text(&text);
            return;
        }
        let token = format!("{}", next_id());
        let ours = gdk::ContentProvider::for_bytes(CLIP_MIME, &glib::Bytes::from_owned(token.clone().into_bytes()));
        let mut parts = vec![ours];
        let mut c = Clip { token, ..Clip::default() };
        if !annots.is_empty() {
            c.annots = self.canvas.with_doc(|d| d.pages.iter().flat_map(|p| p.annots.iter().filter(|a| annots.contains(&a.id)).cloned()).collect()).unwrap_or_default();
            let words: Vec<&str> = c.annots.iter().map(|a| a.text.as_str()).filter(|t| !t.is_empty()).collect();
            if !words.is_empty() {
                parts.push(gdk::ContentProvider::for_value(&words.join("\n").to_value()));
            }
        } else {
            if self.canvas.rect_selection().is_none() && self.canvas.mask_selection().is_none() {
                let targets = self.target_pages();
                let docs = self.docs.borrow();
                for (doc, page) in targets {
                    if let Some(d) = docs.iter().find(|d| d.id == doc) {
                        c.pages.extend(d.page(page).cloned());
                        c.values.extend(d.values.clone());
                    }
                }
            } else {
                // Un trozo se pega como imagen, también aquí.
                parts.clear();
            }
            if let Some(img) = self.picture() {
                parts.push(gdk::ContentProvider::for_value(&super::canvas::texture(&img).to_value()));
            }
        }
        CLIP.with(|k| *k.borrow_mut() = c);
        if let Err(e) = clip.set_content(Some(&gdk::ContentProvider::new_union(&parts))) {
            tracing::warn!("No se pudo copiar: {e}");
        }
    }

    pub fn delete(self: &Rc<Self>) {
        if !self.canvas.selected_annots().is_empty() {
            self.canvas.delete_selected();
            return;
        }
        // En una imagen, lo elegido queda transparente.
        let hole = match (self.canvas.mask_selection(), self.canvas.rect_selection()) {
            (Some((p, m)), _) => Some((p, m.iter().map(|v| if *v { 0 } else { 255 }).collect::<Vec<u8>>())),
            (_, Some((p, r))) => self.canvas.page_arc(p).and_then(|a| a.image().map(|i| (p, super::canvas::rect_mask(i, r).into_iter().map(|v| if v { 0 } else { 255 }).collect()))),
            _ => None,
        };
        if let Some((page, alpha)) = hole {
            let new = self.canvas.page_arc(page).and_then(|p| p.image().map(|i| i.masked(&alpha)));
            if let Some(new) = new {
                self.canvas.clear_selection();
                self.canvas.edit(t("preview.undo_delete"), |d| {
                    if let Some(p) = d.page_mut(page) {
                        p.source = Source::Image(new);
                    }
                });
            }
            return;
        }
        if self.canvas.is_model() {
            let Some((id, page)) = self.canvas.selected_object().zip(self.canvas.current_page()) else { return };
            self.canvas.edit(t("preview.undo_delete"), |d| {
                if let Some(Source::Model(s, v)) = d.page_mut(page.id).map(|p| &mut p.source) {
                    let s = Arc::make_mut(s);
                    s.objects.retain(|o| o.id != id);
                    s.lights.retain(|l| l.id != id);
                    v.selected = 0;
                }
            });
            return;
        }
        if self.canvas.with_doc(|d| d.pages.len() > 1).unwrap_or(false) {
            self.delete_pages();
        }
    }

    fn paste(self: &Rc<Self>) {
        let w = self.clone();
        glib::spawn_future_local(async move {
            let clip = w.window.clipboard();
            let formats = clip.formats();
            if formats.contain_mime_type(CLIP_MIME) {
                let token = match clip.read_future(&[CLIP_MIME], glib::Priority::DEFAULT).await {
                    Ok((s, _)) => s.read_bytes_future(64, glib::Priority::DEFAULT).await.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(),
                    Err(_) => String::new(),
                };
                let ours = CLIP.with(|c| {
                    let c = c.borrow();
                    (c.token == token).then(|| (c.annots.clone(), c.pages.clone(), c.values.clone()))
                });
                if let Some((annots, pages, values)) = ours {
                    if !annots.is_empty() {
                        w.paste_annots(annots);
                        return;
                    }
                    if !pages.is_empty() {
                        w.paste_pages(pages, &values);
                        return;
                    }
                }
            }
            if formats.contains_type(gdk::FileList::static_type()) {
                if let Ok(v) = clip.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await {
                    let paths: Vec<PathBuf> = v.get::<gdk::FileList>().map(|l| l.files().iter().filter_map(|f| f.path()).collect()).unwrap_or_default();
                    if !paths.is_empty() {
                        let (doc, at) = (w.doc_id(), w.canvas.current() + 1);
                        w.insert_paths(paths, doc, at);
                        return;
                    }
                }
            }
            if let Ok(Some(tex)) = clip.read_texture_future().await {
                let d = Document::from_image(widgets::raster_of(&tex), "");
                w.paste_pages(d.pages, &Values::new());
                return;
            }
            if let Ok(Some(text)) = clip.read_text_future().await {
                let text = text.trim().to_string();
                if !text.is_empty() {
                    w.paste_text(&text);
                }
            }
        });
    }

    fn paste_annots(self: &Rc<Self>, annots: Vec<Annot>) {
        let Some(page) = self.canvas.current_page() else { return };
        let mut ids = Vec::new();
        self.canvas.edit(t("preview.undo_paste"), |d| {
            // Si está encima del original, un poco más abajo para que se vea.
            let there = d.page(page.id).is_some_and(|p| annots.iter().any(|a| p.annots.iter().any(|b| b.rect == a.rect)));
            let off = if there { 12.0 * page.unit() } else { 0.0 };
            if let Some(p) = d.page_mut(page.id) {
                for mut a in annots {
                    a.id = next_id();
                    a.translate(off, off);
                    ids.push(a.id);
                    p.annots.push(a);
                }
            }
        });
        self.canvas.select_annots(ids);
    }

    fn paste_pages(self: &Rc<Self>, pages: Vec<Arc<Page>>, values: &Values) {
        if !self.can_change_pages() {
            return;
        }
        let (id, at) = (self.doc_id(), self.canvas.current() + 1);
        let first = self.with(id, |d| {
            d.edit(t("preview.undo_paste"), |d| d.insert_pages(at, pages, values));
            d.pages.get(at).map(|p| p.id)
        });
        self.pages_changed();
        self.show_document(id, first.flatten());
    }

    fn paste_text(self: &Rc<Self>, text: &str) {
        let style = self.canvas.st().style.clone();
        self.canvas.insert(t("preview.undo_paste"), |c, u| {
            let mut s = style;
            s.stroke = None;
            s.font.size *= u;
            let mut a = Annot::new(Kind::Text, Rect::new(c.0 - 140.0 * u, c.1 - 20.0 * u, 280.0 * u, 24.0), &s);
            a.text = text.chars().take(5000).collect();
            a.rect.h = a.text_height().max(s.font.size * 1.5);
            a
        });
    }

    // ---- Voz ----

    fn speak(self: &Rc<Self>) {
        self.stop_speaking();
        let text = if self.canvas.has_text_selection() {
            self.canvas.selected_text()
        } else {
            self.canvas.current_page().and_then(|p| self.canvas.info(p.id)).map(|i| i.text.slice(0..i.text.chars.len())).unwrap_or_default()
        };
        if text.trim().is_empty() {
            return;
        }
        // Por la entrada estándar: un documento largo no cabe como argumento.
        let lang = if malus_de_common::i18n::current_language() == malus_de_common::i18n::Language::En { "en" } else { "es" };
        let child = std::process::Command::new("spd-say").args(["-w", "-e", "-l", lang]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
        match child {
            Ok(mut c) => {
                if let Some(mut i) = c.stdin.take() {
                    std::thread::spawn(move || {
                        use std::io::Write;
                        let _ = i.write_all(text.split_whitespace().collect::<Vec<_>>().join(" ").as_bytes());
                    });
                }
                *self.speech.borrow_mut() = Some(c);
                self.app.refresh_menu();
            }
            Err(e) => {
                tracing::warn!("No se pudo leer en voz alta: {e}");
                self.toast.show(t("preview.no_speech"));
            }
        }
    }

    pub fn stop_speaking(&self) {
        let Some(mut c) = self.speech.borrow_mut().take() else { return };
        // `-w` espera al final: cerrarlo no calla lo que ya suena, `-C` sí.
        if matches!(c.try_wait(), Ok(None)) {
            let _ = std::process::Command::new("spd-say").arg("-C").status();
            let _ = c.kill();
        }
        let _ = c.wait();
        self.app.refresh_menu();
    }

    fn scan(self: &Rc<Self>) {
        self.toast.show(t("preview.scanning"));
        let w = Rc::downgrade(self);
        work::background(
            || {
                let out = std::process::Command::new("scanimage").args(["--format=png", "--resolution=300"]).output().ok()?;
                preview_core::raster::decode_bytes(&out.stdout).ok()
            },
            move |img| {
                let Some(w) = w.upgrade() else { return };
                match img {
                    Some(i) => {
                        w.toast.hide();
                        w.add_documents(vec![Document::from_image(i, t("preview.scan_name"))]);
                    }
                    None => w.toast.show(t("preview.scan_failed")),
                }
            },
        );
    }

    // ---- Menús ----

    pub fn menu_state(&self, s: &mut MenuState) {
        let c = &self.canvas;
        let Some((kind, pages, undo, redo, has_path, modified, perms, protected)) = c.with_doc(|d| {
            let perm = |p| d.allows(p);
            (
                d.kind,
                d.pages.len(),
                d.undo_name().map(str::to_owned),
                d.redo_name().map(str::to_owned),
                d.path.is_some(),
                d.is_modified(),
                [perm(PERM_COPY), perm(PERM_ANNOTATE), perm(PERM_ASSEMBLE), perm(PERM_PRINT), perm(PERM_FORMS)],
                d.protection.as_ref().is_some_and(|p| !p.unlocked),
            )
        }) else {
            return;
        };
        let [copy, annotate, assemble, print, forms] = perms;
        let page = c.current_page();
        let image = page.as_ref().is_some_and(|p| p.image().is_some());
        let model = kind == DocKind::Model;
        let flat = !model;
        let typing = text_focus(self).is_some();
        let (annots, text) = (!c.selected_annots().is_empty(), c.has_text_selection());
        let (rect, mask) = (c.rect_selection().is_some(), c.mask_selection().is_some());
        let speaking = self.speech.borrow_mut().as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        let (back, forward) = c.can_go();
        let mut on = |list: &[&str], v: bool| {
            if v {
                s.enabled.extend(list.iter().map(|n| n.to_string()));
            }
        };
        on(&["close", "close-document", "duplicate", "export", "share", "sidebar", "side-thumbnails", "toolbar", "customize-toolbar", "slideshow", "fullscreen", "inspector", "minimize", "maximize", "zoom-fit", "zoom-in", "zoom-out", "contact-sheet", "image-background", "find", "markup"], true);
        on(&["save"], modified || !has_path);
        on(&["rename", "move-to", "trash"], has_path);
        on(&["revert"], has_path && modified);
        on(&["password"], kind == DocKind::Pdf && !protected);
        on(&["permissions"], kind == DocKind::Pdf);
        on(&["export-pdf"], true);
        on(&["print"], print);
        on(&["undo"], undo.is_some() || typing);
        on(&["redo"], redo.is_some() || typing);
        on(&["copy"], copy || typing);
        on(&["cut"], typing || annots || (image && (rect || mask)));
        on(&["paste"], typing || (flat && annotate));
        on(&["delete"], typing || annots || (image && (rect || mask)) || (flat && pages > 1 && assemble) || c.selected_object().is_some());
        on(&["deselect"], annots || text || rect || mask);
        on(&["select-all"], true);
        on(&["invert-selection"], image);
        on(&["insert-file", "insert-blank"], flat && assemble);
        on(&["find-next", "find-previous"], self.has_hits());
        on(&["find-selection"], text);
        on(&["find-reveal"], text || annots);
        on(&["speak"], flat);
        on(&["stop-speaking"], speaking);
        on(&["autofill"], forms && !c.text_fields().is_empty());
        on(&["emoji"], typing);
        on(&["side-outline", "side-notes", "side-bookmarks"], flat);
        on(&["layout-continuous", "layout-single", "layout-two", "go-up", "go-down", "zoom-actual"], flat);
        on(&["proof-none"], flat);
        if flat {
            (0..self.app.profiles.borrow().len().min(40)).for_each(|i| on(&[&format!("proof-{i}")], true));
        }
        on(&["engine-standard", "engine-fast", "engine-rays", "env-0", "env-1", "env-2", "env-3", "env-4", "env-5", "env-6"], model);
        on(&["zoom-selection"], rect || text);
        let docs = self.docs.borrow();
        let di = docs.iter().position(|d| d.id == self.doc_id()).unwrap_or(0);
        on(&["go-previous"], c.current() > 0 || di > 0);
        on(&["go-next"], c.current() + 1 < pages || di + 1 < docs.len());
        on(&["go-to-page"], pages > 1);
        on(&["go-back"], back);
        on(&["go-forward"], forward);
        on(&["loupe", "tool-text", "tool-rect"], flat);
        on(&["adjust-color", "adjust-size", "tool-auto", "remove-background", "assign-profile"], image);
        on(&["form"], flat && forms);
        on(&["tool-redact", "crop", "rotate-left", "rotate-right", "flip-horizontal", "flip-vertical"], flat && assemble);
        on(&["highlight", "tool-sketch", "tool-draw", "add-rectangle", "add-rounded", "add-oval", "add-line", "add-arrow", "add-polygon", "add-star", "add-text", "add-bubble", "add-mask", "add-loupe", "add-note", "signatures"], flat && annotate);
        on(&["mark-highlight", "mark-underline", "mark-strike"], text && annotate);
        if flat && annotate {
            (0..15).for_each(|i| on(&[&format!("signature-{i}")], true));
        }
        for a in super::menu::shortcuts() {
            let n = a.0.as_str();
            if ["scene-", "light-", "pivot-"].iter().any(|p| n.starts_with(p)) || matches!(n, "tool-move3d" | "tool-rotate3d" | "tool-scale3d" | "object-properties") {
                on(&[n], model);
            }
        }
        on(&["bookmark"], flat && has_path);
        on(&["location"], kind == DocKind::Image && has_path);
        for (n, schemes) in DEVICES {
            on(&[n], device(schemes).is_some());
        }
        on(&["import-scanner"], glib::find_program_in_path("scanimage").is_some());

        s.undo = undo;
        s.redo = redo;
        s.sidebar = self.sidebar_shown();
        s.markup = self.bar.mode.get() == Mode::Markup;
        s.toolbar = self.tools.root.is_visible();
        s.inspector = self.inspector.is_shown();
        let st = c.st();
        s.loupe = st.loupe;
        let mut check = |n: &str, v: bool| {
            if v {
                s.checked.insert(n.into());
            }
        };
        LAYOUTS.iter().for_each(|(n, l)| check(n, flat && st.layout == *l));
        check("image-background", st.checker);
        PANES.iter().for_each(|(n, p)| check(n, self.sidebar_shown() && self.side.pane.get() == *p));
        check("contact-sheet", self.is_sheet());
        match self.proof.get() {
            Some(i) => check(&format!("proof-{i}"), true),
            None => check("proof-none", true),
        }
        for (n, tl) in [("tool-auto", Tool::Auto), ("tool-rect", Tool::Rect), ("tool-text", Tool::Text), ("tool-redact", Tool::Redact), ("tool-move3d", Tool::Move3d), ("tool-rotate3d", Tool::Rotate3d), ("tool-scale3d", Tool::Scale3d)] {
            check(n, st.tool == tl);
        }
        if let Some(Source::Model(_, v)) = page.as_ref().map(|p| &p.source) {
            ENGINES.iter().for_each(|(n, e)| check(n, v.engine == *e));
            Env::ALL.iter().enumerate().for_each(|(i, e)| check(&format!("env-{i}"), v.env == *e));
        }
    }
}
