//! El inspector, a la derecha: documento, datos de la imagen o del modelo, palabras clave y
//! anotaciones.

use super::markup::kind_name;
use super::save::size_text;
use super::widgets;
use super::window::Win;
use super::work;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Orientation, Revealer, Stack};
use malus_de_common::i18n::t;
use preview_core::annot::{Annot, Kind};
use preview_core::document::{DocKind, Source};
use preview_core::formats::Format;
use preview_core::meta::Metadata;
use preview_core::poppler::{PERM_ANNOTATE, PERM_ASSEMBLE, PERM_COPY, PERM_FORMS, PERM_PRINT};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const WIDTH: i32 = 268;
const TABS: [(&str, &str); 4] = [("document", "document"), ("info", "inspector"), ("keywords", "keywords"), ("annotations", "annotations")];

pub struct Inspector {
    pub root: Revealer,
    stack: Stack,
    tabs: RefCell<Vec<Button>>,
    pages: Vec<GtkBox>,
    /// Metadatos leídos y de qué documento son.
    meta: RefCell<Option<(u64, Rc<Metadata>)>>,
    loading: Cell<u64>,
    /// Grupos que se dejaron cerrados.
    closed: RefCell<Vec<String>>,
}

type Rows = Vec<(String, String)>;

pub fn format_name(f: Format, ext: &str) -> String {
    let up = ext.to_uppercase();
    match f {
        Format::Pdf => t("preview.type_pdf").into(),
        Format::PostScript => "PostScript".into(),
        Format::Image | Format::Icns | Format::Svg => malus_de_common::i18n::tf("preview.type_image", &[("ext", &up)]),
        Format::Raw => malus_de_common::i18n::tf("preview.type_raw", &[("ext", &up)]),
        Format::Model => malus_de_common::i18n::tf("preview.type_model", &[("ext", &up)]),
        Format::Text | Format::Markdown | Format::Csv | Format::Html | Format::Rtf => malus_de_common::i18n::tf("preview.type_text", &[("ext", &up)]),
        _ => malus_de_common::i18n::tf("preview.type_office", &[("ext", &up)]),
    }
}

fn clear(b: &GtkBox) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

fn row(name: &str, value: &str) -> GtkBox {
    let r = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["pv-insp-row"]).build();
    r.append(&widgets::label(name, "pv-insp-name"));
    let v = widgets::para(value, "pv-insp-value", 34);
    v.set_selectable(true);
    v.set_focusable(false);
    r.append(&v);
    r
}

impl Inspector {
    pub fn new() -> Self {
        let col = GtkBox::builder().orientation(Orientation::Vertical).width_request(WIDTH).css_classes(["pv-inspector"]).build();
        let bar = GtkBox::builder().homogeneous(true).halign(Align::Fill).css_classes(["pv-insp-tabs"]).build();
        let stack = Stack::builder().vexpand(true).build();
        let mut tabs = Vec::new();
        let mut pages = Vec::new();
        for (id, icon) in TABS {
            let b = widgets::tool(icon, t(&format!("preview.insp_{id}")), None);
            bar.append(&b);
            tabs.push(b);
            let page = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["pv-insp-page"]).build();
            stack.add_named(&gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).child(&page).build(), Some(id));
            pages.push(page);
        }
        let pill = widgets::capsule(&[bar.upcast_ref()]);
        pill.set_halign(Align::Center);
        pill.set_margin_top(8);
        pill.set_margin_bottom(6);
        col.append(&pill);
        col.append(&stack);
        let root = Revealer::builder().transition_type(gtk4::RevealerTransitionType::SlideLeft).transition_duration(200).child(&col).build();
        root.set_visible(false);
        root.connect_child_revealed_notify(|r| {
            if !r.is_child_revealed() && !r.reveals_child() {
                r.set_visible(false);
            }
        });
        Self { root, stack, tabs: RefCell::new(tabs), pages, meta: RefCell::default(), loading: Cell::new(0), closed: RefCell::default() }
    }

    pub fn connect(&self, win: &Rc<Win>) {
        for (b, (id, _)) in self.tabs.borrow().iter().zip(TABS) {
            let w = Rc::downgrade(win);
            b.connect_clicked(move |_| {
                if let Some(w) = w.upgrade() {
                    w.inspector.select(&w, id);
                }
            });
        }
        self.mark("document");
    }

    fn mark(&self, id: &str) {
        self.tabs.borrow().iter().zip(TABS).for_each(|(b, (i, _))| widgets::set_on(b, i == id));
    }

    fn select(&self, win: &Rc<Win>, id: &str) {
        self.stack.set_visible_child_name(id);
        self.mark(id);
        self.sync(win);
    }

    pub fn is_shown(&self) -> bool {
        self.root.reveals_child()
    }

    pub fn toggle(&self, win: &Rc<Win>) {
        let on = !self.is_shown();
        if on {
            self.root.set_visible(true);
        }
        self.root.set_reveal_child(on);
        self.sync(win);
    }

    fn open_at(&self, win: &Rc<Win>, id: &str) {
        if !self.is_shown() {
            self.toggle(win);
        }
        self.select(win, id);
        win.tools.update(win);
    }

    pub fn show_location(&self, win: &Rc<Win>) {
        self.open_at(win, "info");
        let found = self.meta.borrow().as_ref().is_some_and(|m| m.1.gps.is_some());
        if !found && self.meta.borrow().is_some() {
            win.toast.show(t("preview.no_location"));
        }
    }

    pub fn show_object(&self, win: &Rc<Win>) {
        self.open_at(win, "info");
    }

    /// Cambió lo seleccionado: solo importa en la lista de anotaciones y en un modelo.
    pub fn selection(&self, win: &Rc<Win>) {
        if self.is_shown() && (win.canvas.is_model() || self.stack.visible_child_name().as_deref() == Some("annotations")) {
            self.sync(win);
        }
    }

    pub fn sync(&self, win: &Rc<Win>) {
        if !self.is_shown() {
            return;
        }
        match self.stack.visible_child_name().as_deref() {
            Some("info") => self.fill_info(win),
            Some("keywords") => self.fill_keywords(win),
            Some("annotations") => self.fill_annotations(win),
            _ => self.fill_document(win),
        }
    }

    /// Lee los metadatos una vez por documento, en otro hilo.
    fn metadata(&self, win: &Rc<Win>) -> Option<Rc<Metadata>> {
        let doc = win.doc_id();
        if let Some((id, m)) = self.meta.borrow().as_ref() {
            if *id == doc {
                return Some(m.clone());
            }
        }
        let path = win.canvas.with_doc(|d| d.path.clone().filter(|_| matches!(d.format, Format::Image | Format::Raw))).flatten();
        let Some(path) = path else {
            *self.meta.borrow_mut() = Some((doc, Rc::new(Metadata::default())));
            return self.meta.borrow().as_ref().map(|m| m.1.clone());
        };
        if self.loading.replace(doc) != doc {
            let w = Rc::downgrade(win);
            work::background(
                move || preview_core::meta::read(&path),
                move |m| {
                    let Some(w) = w.upgrade() else { return };
                    let i = &w.inspector;
                    i.loading.set(0);
                    *i.meta.borrow_mut() = Some((doc, Rc::new(m)));
                    i.sync(&w);
                },
            );
        }
        None
    }

    fn fill_document(&self, win: &Rc<Win>) {
        let page = &self.pages[0];
        clear(page);
        let cur = win.canvas.current_page();
        let rows = win.canvas.with_doc(|d| {
            let ext = d.path.as_ref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
            let mut v: Rows = vec![(t("preview.insp_file").into(), d.title.clone()), (t("preview.insp_type").into(), format_name(d.format, &ext))];
            let mut add = |k: &str, x: String| {
                if !x.trim().is_empty() {
                    v.push((t(&format!("preview.insp_{k}")).into(), x));
                }
            };
            if d.path.is_some() {
                add("size", size_text(d.file_size));
            }
            add("created", d.created.map(widgets::date).unwrap_or_default());
            add("modified", d.changed.map(widgets::date).unwrap_or_default());
            if let Some(img) = cur.as_ref().and_then(|p| p.image()) {
                add("image_size", format!("{} × {}", img.width, img.height));
                add("ppi", format!("{}", img.dpi.round()));
            } else if d.kind != DocKind::Model {
                add("pages", d.pages.len().to_string());
                if let Some(p) = &cur {
                    let (w, h) = p.size();
                    add("page_size", format!("{:.1} × {:.1} cm", w * p.points() / 72.0 * 2.54, h * p.points() / 72.0 * 2.54));
                }
                let i = &d.info;
                add("doc_title", i.title.clone());
                add("author", i.author.clone());
                add("subject", i.subject.clone());
                add("creator", i.creator.clone());
                add("producer", i.producer.clone());
                add("version", i.version.clone());
                add("doc_created", i.created.map(widgets::date).unwrap_or_default());
                add("doc_modified", i.modified.map(widgets::date).unwrap_or_default());
                add("security", t(if d.protection.is_some() { "preview.encrypted" } else { "preview.not_encrypted" }).into());
                if let Some(p) = d.protection.as_ref() {
                    for (k, bit) in [("perm_print", PERM_PRINT), ("perm_copy", PERM_COPY), ("perm_pages", PERM_ASSEMBLE), ("perm_annotate", PERM_ANNOTATE), ("perm_forms", PERM_FORMS)] {
                        let ok = p.permissions & bit != 0;
                        v.push((t(&format!("preview.{k}")).into(), t(if ok { "preview.allowed" } else { "preview.not_permitted" }).into()));
                    }
                }
            }
            v
        });
        for (k, v) in rows.unwrap_or_default() {
            page.append(&row(&k, &v));
        }
    }

    /// Grupo que se abre y se cierra y se queda como se dejó.
    fn group(&self, win: &Rc<Win>, title: &str, rows: &Rows) -> GtkBox {
        let col = GtkBox::new(Orientation::Vertical, 0);
        let list = GtkBox::new(Orientation::Vertical, 0);
        rows.iter().filter(|r| !r.1.trim().is_empty()).for_each(|(k, v)| {
            // Un campo binario o una lista enorme no se lee: se corta.
            let short: String = if v.chars().count() > 400 { v.chars().take(400).chain(['…']).collect() } else { v.clone() };
            list.append(&row(k, &short));
        });
        let open = !self.closed.borrow().iter().any(|c| c == title);
        let head = GtkBox::builder().spacing(5).build();
        let arrow = gtk4::Image::builder().icon_name(if open { "pan-down-symbolic" } else { "pan-end-symbolic" }).pixel_size(12).build();
        head.append(&arrow);
        head.append(&widgets::label(title, "pv-insp-group"));
        let b = Button::builder().child(&head).has_frame(false).css_classes(["pv-insp-head"]).build();
        list.set_visible(open);
        let (l, w, title) = (list.clone(), Rc::downgrade(win), title.to_string());
        b.connect_clicked(move |_| {
            let on = !l.is_visible();
            l.set_visible(on);
            arrow.set_icon_name(Some(if on { "pan-down-symbolic" } else { "pan-end-symbolic" }));
            if let Some(w) = w.upgrade() {
                let mut c = w.inspector.closed.borrow_mut();
                c.retain(|x| *x != title);
                if !on {
                    c.push(title.clone());
                }
            }
        });
        col.append(&b);
        col.append(&list);
        col
    }

    fn fill_info(&self, win: &Rc<Win>) {
        let page = &self.pages[1];
        let meta = self.metadata(win);
        clear(page);
        let Some(p) = win.canvas.current_page() else { return };
        let key = |k: &str| t(&format!("preview.insp_{k}")).to_string();
        if let Some(r) = p.image() {
            let g: Rows = vec![
                (key("color_model"), "RGB".into()),
                (key("depth"), "8".into()),
                (key("dpi_height"), format!("{}", r.dpi.round())),
                (key("dpi_width"), format!("{}", r.dpi.round())),
                (key("alpha"), t(if r.has_alpha { "preview.yes" } else { "preview.no" }).into()),
                (key("pixel_height"), widgets::grouped(r.height as u64)),
                (key("pixel_width"), widgets::grouped(r.width as u64)),
                (key("profile"), r.icc.as_ref().and_then(|i| preview_core::icc::name(i)).unwrap_or_else(|| "sRGB".into())),
            ];
            page.append(&self.group(win, t("preview.insp_general"), &g));
            if let Some(m) = meta {
                for (name, rows) in &m.groups {
                    page.append(&self.group(win, name, rows));
                }
                if let Some((lat, lon, alt)) = m.gps {
                    let g: Rows = vec![(key("latitude"), format!("{lat:.6}")), (key("longitude"), format!("{lon:.6}")), (key("altitude"), format!("{alt:.0} m"))];
                    page.append(&self.group(win, t("preview.insp_gps"), &g));
                    // El mapa va fuera, y solo si se pide: las coordenadas no salen solas.
                    let b = Button::builder().label(t("preview.open_map")).has_frame(false).halign(Align::Start).margin_top(6).margin_start(8).build();
                    malus_de_ui::button::style(&b, malus_de_ui::button::Look::Soft, 10, 4);
                    let w = Rc::downgrade(win);
                    b.connect_clicked(move |_| {
                        if let Some(w) = w.upgrade() {
                            w.open_uri(&format!("https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=15/{lat:.6}/{lon:.6}"));
                        }
                    });
                    page.append(&b);
                }
            }
        } else if let Source::Model(s, v) = &p.source {
            let (verts, tris) = s.counts();
            let (lo, hi) = s.bounds();
            let mut g: Rows = vec![
                (key("objects"), s.objects.len().to_string()),
                (key("triangles"), widgets::grouped(tris as u64)),
                (key("vertices"), widgets::grouped(verts as u64)),
                (key("materials"), s.used_materials().to_string()),
                (key("textures"), s.textures.len().to_string()),
                (key("lights"), s.lights.len().to_string()),
                (key("dimensions"), format!("{:.3} × {:.3} × {:.3}", hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2])),
            ];
            if !s.splats.is_empty() {
                g.push((key("splats"), widgets::grouped(s.splats.len() as u64)));
            }
            // Lo que ya está arriba con su nombre no se repite.
            let known = ["objects", "vertices", "triangles", "splats", "materials", "textures", "size"];
            g.extend(s.info.iter().filter(|(k, _)| !known.contains(&k.as_str())).map(|(k, v)| (if matches!(k.as_str(), "unit" | "grid") { key(k) } else { k.clone() }, v.clone())));
            page.append(&self.group(win, t("preview.insp_scene"), &g));
            if let Some(o) = s.objects.iter().find(|o| o.id == v.selected) {
                let m = s.materials.get(o.material);
                let mut g: Rows = vec![
                    (key("name"), o.name.clone()),
                    (key("triangles"), widgets::grouped(o.mesh.tris.len() as u64)),
                    (key("position"), format!("{:.3}, {:.3}, {:.3}", o.transform.0[0][3], o.transform.0[1][3], o.transform.0[2][3])),
                ];
                if let Some(m) = m {
                    g.push((key("material"), m.name.clone()));
                    g.push((key("metallic"), format!("{:.2}", m.metallic)));
                    g.push((key("roughness"), format!("{:.2}", m.roughness)));
                }
                page.append(&self.group(win, t("preview.insp_object"), &g));
            } else {
                page.append(&widgets::para(t("preview.insp_pick_object"), "pv-empty", 32));
            }
        } else {
            let sheets = win.canvas.with_doc(|d| {
                let (mut links, mut fields) = (0, 0);
                for p in &d.pages {
                    if let Some(i) = win.canvas.st().info.get(&p.id) {
                        links += i.1.links.len();
                        fields += i.1.fields.len();
                    }
                }
                (links, fields)
            });
            let (w, h) = p.size();
            let mut g: Rows = vec![(key("page_points"), format!("{w:.0} × {h:.0} pt")), (key("rotation"), format!("{}°", u32::from(p.rotation) * 90))];
            if let Some((l, f)) = sheets {
                g.push((key("links"), l.to_string()));
                g.push((key("fields"), f.to_string()));
            }
            page.append(&self.group(win, t("preview.insp_page"), &g));
        }
    }

    fn fill_keywords(&self, win: &Rc<Win>) {
        let page = &self.pages[2];
        let meta = self.metadata(win);
        clear(page);
        let mut words: Vec<String> = win.canvas.with_doc(|d| split_words(&d.info.keywords)).unwrap_or_default();
        if let Some(m) = meta {
            for (_, rows) in &m.groups {
                for (k, v) in rows.iter().filter(|r| ["keyword", "subject", "palabra"].iter().any(|w| r.0.to_lowercase().contains(w))) {
                    let _ = k;
                    words.extend(split_words(v));
                }
            }
        }
        words.sort();
        words.dedup();
        if words.is_empty() {
            page.append(&widgets::para(t("preview.no_keywords"), "pv-empty", 32));
            return;
        }
        for k in words {
            // Pulsar una palabra la busca en el documento.
            let b = malus_de_ui::button::menu_row(&k);
            let w = Rc::downgrade(win);
            b.connect_clicked(move |_| {
                if let Some(w) = w.upgrade() {
                    w.tools.search.set_text(&k);
                }
            });
            page.append(&b);
        }
    }

    fn fill_annotations(&self, win: &Rc<Win>) {
        let page = &self.pages[3];
        clear(page);
        let sel = win.canvas.selected_annots();
        let rows: Vec<(usize, Annot)> = win.canvas.with_doc(|d| d.pages.iter().enumerate().flat_map(|(i, p)| p.annots.iter().map(move |a| (i, a.clone()))).collect()).unwrap_or_default();
        if rows.is_empty() {
            page.append(&widgets::para(t("preview.no_notes"), "pv-empty", 32));
            return;
        }
        let grid = GtkBox::new(Orientation::Vertical, 0);
        let line = |cells: [&str; 4], class: &str| {
            let r = GtkBox::builder().spacing(6).css_classes([class]).build();
            for (c, chars) in cells.into_iter().zip([3, 10, 8, 10]) {
                let l = widgets::label(c, "pv-cell");
                l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                l.set_width_chars(chars);
                l.set_max_width_chars(chars);
                r.append(&l);
            }
            r
        };
        grid.append(&line([t("preview.col_page"), t("preview.col_type"), t("preview.col_author"), t("preview.col_date")], "pv-table-head"));
        for (i, a) in rows.into_iter().take(400) {
            let date = widgets::date(a.modified);
            let b = Button::builder().child(&line([&(i + 1).to_string(), kind_name(a.kind), &a.author, &date], "pv-table-row")).has_frame(false).tooltip_text(if a.text.is_empty() { date.clone() } else { a.text.clone() }).build();
            malus_de_ui::button::style_menu_row(&b, 4, 3);
            if sel.contains(&a.id) {
                b.add_css_class("pv-chosen");
            }
            let w = Rc::downgrade(win);
            b.connect_clicked(move |_| {
                if let Some(w) = w.upgrade() {
                    w.canvas.reveal(i, a.bounds());
                    // Rehace esta lista: después de atender el clic.
                    let id = a.id;
                    glib::idle_add_local_once(move || w.canvas.select_annots(vec![id]));
                }
            });
            grid.append(&b);
        }
        page.append(&grid);
        self.shape_options(win, page, &sel);
    }

    /// Lados, puntas o aumento de la figura elegida.
    fn shape_options(&self, win: &Rc<Win>, page: &GtkBox, sel: &[u64]) {
        let [id] = sel else { return };
        let Some(a) = win.canvas.with_doc(|d| d.pages.iter().find_map(|p| p.annot(*id).cloned())).flatten() else { return };
        let (key, lo, hi, step, now) = match a.kind {
            Kind::Polygon => ("sides", 3.0, 12.0, 1.0, f64::from(a.sides)),
            Kind::Star => ("points", 3.0, 24.0, 1.0, f64::from(a.sides)),
            Kind::Loupe => ("zoom", 1.0, 8.0, 0.25, a.amount),
            _ => return,
        };
        let r = GtkBox::builder().spacing(8).css_classes(["pv-insp-row"]).margin_top(8).build();
        let l = widgets::label(t(&format!("preview.shape_{key}")), "pv-insp-name");
        let s = malus_de_ui::range::new(lo, hi, step);
        s.set_value(now);
        s.set_hexpand(true);
        r.append(&l);
        r.append(&s);
        let w = Rc::downgrade(win);
        let kind = a.kind;
        s.connect_value_changed(move |s| {
            let (Some(w), v) = (w.upgrade(), s.value()) else { return };
            // Sin reconstruir esta barra mientras se arrastra.
            let w2 = w.clone();
            glib::idle_add_local_once(move || {
                w2.canvas.edit_selected(t("preview.undo_style"), |a| if kind == Kind::Loupe { a.amount = v } else { a.sides = v as u32 });
            });
        });
        page.append(&r);
    }
}

fn split_words(s: &str) -> Vec<String> {
    s.split([',', ';']).map(str::trim).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}
