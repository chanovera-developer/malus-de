//! La barra de herramientas de la ventana: sus piezas, su orden y lo que pasa si no caben.

use super::window::Win;
use super::{markup, widgets};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Orientation};
use malus_de_common::i18n::{t, tf};
use std::cell::RefCell;
use std::rc::Rc;

/// Piezas que se pueden poner, en el orden en que las enseña «Personalizar».
pub const ITEMS: [(&str, &str); 24] = [
    ("zoom", "zoom-in"),
    ("zoom-steps", "zoom-in"),
    ("fit", "zoom-fit"),
    ("actual", "zoom-actual"),
    ("scale", "zoom-actual"),
    ("steps", "next"),
    ("history", "back"),
    ("page", "page"),
    ("slideshow", "slideshow"),
    ("inspector", "inspector"),
    ("loupe", "loupe"),
    ("select", "rect-select"),
    ("print", "print"),
    ("share", "share"),
    ("highlight", "highlight"),
    ("remove-background", "remove-background"),
    ("rotate", "rotate-left"),
    ("markup", "markup"),
    ("form", "form"),
    ("search", "loupe"),
    ("contact-sheet", "contact-sheet"),
    ("bookmark", "bookmark"),
    ("space", ""),
    ("flexible", ""),
];

pub const DEFAULT: [&str; 10] = ["flexible", "zoom", "highlight", "remove-background", "rotate", "form", "markup", "inspector", "share", "search"];

/// Las que se juntan en una cápsula si van seguidas.
fn family(id: &str) -> u8 {
    match id {
        "remove-background" | "rotate" | "form" => 1,
        "inspector" | "share" | "print" => 2,
        "fit" | "actual" | "loupe" | "slideshow" | "contact-sheet" | "bookmark" => 3,
        _ => 0,
    }
}

pub fn name(id: &str) -> &'static str {
    t(&format!("preview.tool_{}", id.replace('-', "_")))
}

mod imp {
    use super::*;

    /// Coloca las piezas en fila; las que no caben se esconden y salen en el último botón, «».
    #[derive(Default)]
    pub struct RowLayout {
        pub hidden: RefCell<Vec<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowLayout {
        const NAME: &'static str = "MalusPreviewRowLayout";
        type Type = super::RowLayout;
        type ParentType = gtk4::LayoutManager;
    }

    impl ObjectImpl for RowLayout {}

    pub const GAP: i32 = 8;
    /// Ancho mínimo y normal del buscador.
    const SEARCH: (i32, i32) = (130, 190);

    fn kids(w: &gtk4::Widget) -> Vec<gtk4::Widget> {
        std::iter::successors(w.first_child(), gtk4::Widget::next_sibling).collect()
    }

    impl LayoutManagerImpl for RowLayout {
        fn measure(&self, w: &gtk4::Widget, o: Orientation, _for: i32) -> (i32, i32, i32, i32) {
            let kids = kids(w);
            if o == Orientation::Vertical {
                let (min, nat) = kids.iter().map(|k| k.measure(o, -1)).fold((0, 0), |a, m| (a.0.max(m.0), a.1.max(m.1)));
                return (min, nat, -1, -1);
            }
            let n = kids.len().saturating_sub(1);
            let nat: i32 = kids[..n].iter().map(|k| if k.widget_name() == "search" { SEARCH.1 } else { k.measure(o, -1).1 } + GAP).sum();
            (120.min(nat), nat, -1, -1)
        }

        fn allocate(&self, w: &gtk4::Widget, width: i32, height: i32, _b: i32) {
            let kids = kids(w);
            let Some((more, items)) = kids.split_last() else { return };
            // El campo de cristal no dice cuánto quiere medir.
            let sizes: Vec<(i32, i32)> = items
                .iter()
                .map(|k| if k.widget_name() == "search" { SEARCH } else { let m = k.measure(Orientation::Horizontal, -1); (m.0, m.1) })
                .collect();
            let flex = |k: &gtk4::Widget| k.widget_name() == "flexible";
            let mut shown = vec![true; items.len()];
            let used = |shown: &[bool]| sizes.iter().zip(shown).filter(|(_, s)| **s).map(|(m, _)| m.0 + GAP).sum::<i32>() - GAP;
            let more_w = more.measure(Orientation::Horizontal, -1).1;
            if used(&shown) > width {
                for i in (0..items.len()).rev() {
                    // El buscador se queda siempre.
                    if items[i].widget_name() == "search" {
                        continue;
                    }
                    shown[i] = false;
                    if used(&shown) + GAP + more_w <= width {
                        break;
                    }
                }
            }
            let hides = shown.iter().any(|s| !s);
            let mut spare = width - used(&shown) - if hides { GAP + more_w } else { 0 };
            // Lo que sobra: primero, lo que cada una quería de más; luego, los espacios flexibles.
            let mut widths: Vec<i32> = sizes.iter().map(|m| m.0).collect();
            for i in 0..items.len() {
                if shown[i] && spare > 0 {
                    let d = (sizes[i].1 - sizes[i].0).min(spare);
                    widths[i] += d;
                    spare -= d;
                }
            }
            let flexes = items.iter().zip(&shown).filter(|(k, s)| **s && flex(k)).count() as i32;
            let mut x = 0;
            let mut hidden = Vec::new();
            for (i, k) in items.iter().enumerate() {
                k.set_child_visible(shown[i]);
                if !shown[i] {
                    hidden.push(k.widget_name().to_string());
                    continue;
                }
                let kw = widths[i] + if flex(k) && flexes > 0 { spare.max(0) / flexes } else { 0 };
                k.size_allocate(&gtk4::Allocation::new(x, 0, kw, height), -1);
                x += kw + GAP;
            }
            more.set_child_visible(hides);
            if hides {
                more.size_allocate(&gtk4::Allocation::new(width - more_w, 0, more_w, height), -1);
            }
            self.hidden.replace(hidden);
        }
    }
}

glib::wrapper! {
    pub struct RowLayout(ObjectSubclass<imp::RowLayout>) @extends gtk4::LayoutManager;
}

pub struct Toolbar {
    pub root: GtkBox,
    layout: RowLayout,
    pub search: gtk4::SearchEntry,
    pub search_menu: Button,
    search_box: gtk4::Overlay,
    pub share: Button,
    /// Botones que se encienden, por nombre.
    toggles: RefCell<Vec<(&'static str, Button)>>,
    scale: gtk4::Entry,
    page: gtk4::Entry,
    page_total: gtk4::Label,
}

impl Toolbar {
    pub fn new() -> Self {
        let layout: RowLayout = glib::Object::new();
        let root = GtkBox::builder().hexpand(true).valign(Align::Center).build();
        root.set_layout_manager(Some(layout.clone()));
        let search = gtk4::SearchEntry::builder().placeholder_text(t("preview.search")).width_request(120).css_classes(["pv-search"]).build();
        search.set_max_width_chars(20);
        search.set_hexpand(true);
        let search_menu = widgets::chevron(t("preview.search_options"));
        let field = GtkBox::builder().css_classes(["pv-search-box"]).build();
        field.append(&search);
        field.append(&search_menu);
        let search_box = malus_de_ui::glass::input_shell(&field, 37, None);
        Self {
            root,
            layout,
            search,
            search_menu,
            search_box,
            share: widgets::tool("share", name("share"), Some("share")),
            toggles: RefCell::default(),
            scale: gtk4::Entry::builder().width_chars(6).max_width_chars(6).xalign(0.5).css_classes(["pv-mini-entry"]).build(),
            page: gtk4::Entry::builder().width_chars(4).max_width_chars(4).xalign(0.5).css_classes(["pv-mini-entry"]).build(),
            page_total: widgets::label("", "pv-dim"),
        }
    }

    /// Los de la barra: los elegidos o los de fábrica.
    pub fn chosen(win: &Win) -> Vec<String> {
        let c = win.app.settings.borrow().toolbar.clone();
        if c.is_empty() { DEFAULT.iter().map(|s| s.to_string()).collect() } else { c }
    }

    pub fn rebuild(&self, win: &Rc<Win>) {
        for w in [self.share.upcast_ref::<gtk4::Widget>(), self.scale.upcast_ref(), self.page.upcast_ref(), self.page_total.upcast_ref()] {
            if w.parent().is_some() {
                if let Some(b) = w.parent().and_downcast::<GtkBox>() {
                    b.remove(w);
                }
            }
        }
        while let Some(c) = self.root.first_child() {
            self.root.remove(&c);
        }
        self.toggles.borrow_mut().clear();
        let mut last: Option<(u8, GtkBox)> = None;
        for id in Self::chosen(win) {
            let fam = family(&id);
            let Some(ws) = self.item(win, &id) else { continue };
            if let Some((f, pill)) = &last {
                if *f == fam && fam != 0 {
                    ws.iter().for_each(|w| pill.append(w));
                    pill.set_widget_name(&format!("{},{id}", pill.widget_name()));
                    continue;
                }
            }
            last = None;
            let w: gtk4::Widget = match id.as_str() {
                "space" => GtkBox::builder().width_request(14).build().upcast(),
                "flexible" => GtkBox::builder().build().upcast(),
                "search" => ws[0].clone(),
                _ => {
                    let refs: Vec<&gtk4::Widget> = ws.iter().collect();
                    let pill = widgets::capsule(&refs);
                    last = Some((fam, pill.clone()));
                    pill.upcast()
                }
            };
            w.set_widget_name(&id);
            self.root.append(&w);
        }
        let more = widgets::chevron(t("preview.more_tools"));
        more.set_child(Some(&gtk4::Label::new(Some("»"))));
        let weak = Rc::downgrade(win);
        more.connect_clicked(move |b| {
            if let Some(w) = weak.upgrade() {
                w.tools.overflow(&w, b);
            }
        });
        self.root.append(&widgets::capsule(&[more.upcast_ref()]));
        self.update(win);
    }

    fn toggle(&self, key: &'static str, icon: &str, action: &str) -> gtk4::Widget {
        let b = widgets::tool(icon, name(key), Some(action));
        self.toggles.borrow_mut().push((key, b.clone()));
        b.upcast()
    }

    fn item(&self, win: &Rc<Win>, id: &str) -> Option<Vec<gtk4::Widget>> {
        let b = |icon: &str, key: &str, action: &str| -> gtk4::Widget { widgets::tool(icon, t(&format!("preview.{key}")), Some(action)).upcast() };
        let weak = Rc::downgrade(win);
        Some(match id {
            "zoom" => vec![b("zoom-out", "menu_zoom_out", "zoom-out"), b("zoom-actual", "menu_actual_size", "zoom-actual"), b("zoom-in", "menu_zoom_in", "zoom-in")],
            "zoom-steps" => vec![b("zoom-out", "menu_zoom_out", "zoom-out"), b("zoom-in", "menu_zoom_in", "zoom-in")],
            "fit" => vec![b("zoom-fit", "menu_zoom_fit", "zoom-fit")],
            "actual" => vec![b("zoom-actual", "menu_actual_size", "zoom-actual")],
            "scale" => {
                self.scale.set_tooltip_text(Some(name("scale")));
                self.scale.connect_activate(move |e| {
                    if let (Some(w), Some(v)) = (weak.upgrade(), widgets::number(e)) {
                        w.canvas.set_zoom(super::canvas::ZoomMode::Fixed(v / 100.0), None);
                        w.canvas.grab_focus();
                    }
                });
                vec![self.scale.clone().upcast()]
            }
            "steps" => vec![b("previous", "menu_previous_item", "go-previous"), b("next", "menu_next_item", "go-next")],
            "history" => vec![b("back", "menu_back", "go-back"), b("forward", "menu_forward", "go-forward")],
            "page" => {
                self.page.set_tooltip_text(Some(name("page")));
                self.page.connect_activate(move |e| {
                    if let Some(w) = weak.upgrade() {
                        w.go_to_label(&e.text());
                        w.canvas.grab_focus();
                    }
                });
                vec![self.page.clone().upcast(), self.page_total.clone().upcast()]
            }
            "slideshow" => vec![b("slideshow", "tool_slideshow", "slideshow")],
            "inspector" => vec![self.toggle("inspector", "inspector", "inspector")],
            "loupe" => vec![self.toggle("loupe", "loupe", "loupe")],
            "select" => vec![self.toggle("text", "text-select", "tool-text"), self.toggle("rect", "rect-select", "tool-rect")],
            "print" => vec![b("print", "tool_print", "print")],
            "share" => vec![self.share.clone().upcast()],
            "highlight" => {
                let main = self.toggle("highlight", "highlight", "highlight");
                let arrow = widgets::chevron(t("preview.highlight_options"));
                arrow.connect_clicked(move |b| {
                    if let Some(w) = weak.upgrade() {
                        markup::highlight_menu(&w, b);
                    }
                });
                vec![main, arrow.upcast()]
            }
            "remove-background" => vec![b("remove-background", "tool_remove_background", "remove-background")],
            "rotate" => vec![b("rotate-left", "tool_rotate", "rotate-left")],
            "markup" => vec![self.toggle("markup", "markup", "markup")],
            "form" => vec![self.toggle("form", "form", "form")],
            "contact-sheet" => vec![self.toggle("contact-sheet", "contact-sheet", "contact-sheet")],
            "bookmark" => vec![self.toggle("bookmark", "bookmark", "bookmark")],
            "search" => {
                vec![self.search_box.clone().upcast()]
            }
            "space" | "flexible" => Vec::new(),
            _ => return None,
        })
    }

    /// Lo que no cupo, en un menú.
    fn overflow(&self, win: &Rc<Win>, anchor: &Button) {
        let m = widgets::Menu::new();
        let app = &win.app.gtk;
        for id in self.layout.imp().hidden.borrow().iter().flat_map(|n| n.split(',')) {
            let icon = ITEMS.iter().find(|i| i.0 == id).map_or("", |i| i.1);
            let icon = widgets::icon_name(icon);
            match id {
                "zoom" | "zoom-steps" => {
                    m.action(app, t("preview.menu_zoom_in"), &widgets::icon_name("zoom-in"), "zoom-in");
                    m.action(app, t("preview.menu_zoom_out"), &widgets::icon_name("zoom-out"), "zoom-out");
                    m.action(app, t("preview.menu_actual_size"), &widgets::icon_name("zoom-actual"), "zoom-actual");
                }
                "steps" => {
                    m.action(app, t("preview.menu_previous_item"), &widgets::icon_name("previous"), "go-previous");
                    m.action(app, t("preview.menu_next_item"), &widgets::icon_name("next"), "go-next");
                }
                "history" => {
                    m.action(app, t("preview.menu_back"), &widgets::icon_name("back"), "go-back");
                    m.action(app, t("preview.menu_forward"), &widgets::icon_name("forward"), "go-forward");
                }
                "page" => m.action(app, t("preview.menu_go_to_page"), &icon, "go-to-page"),
                "select" => {
                    m.action(app, t("preview.menu_text_selection"), &widgets::icon_name("text-select"), "tool-text");
                    m.action(app, t("preview.menu_rect_selection"), &widgets::icon_name("rect-select"), "tool-rect");
                }
                "scale" | "space" | "flexible" => {}
                "fit" => m.action(app, name(id), &icon, "zoom-fit"),
                "actual" => m.action(app, name(id), &icon, "zoom-actual"),
                "rotate" => m.action(app, name(id), &icon, "rotate-left"),
                "slideshow" => m.action(app, name(id), &icon, "slideshow"),
                "inspector" => m.action(app, name(id), &icon, "inspector"),
                "loupe" => m.action(app, name(id), &icon, "loupe"),
                "print" => m.action(app, name(id), &icon, "print"),
                "share" => m.action(app, name(id), &icon, "share"),
                "highlight" => m.action(app, name(id), &icon, "highlight"),
                "remove-background" => m.action(app, name(id), &icon, "remove-background"),
                "markup" => m.action(app, name(id), &icon, "markup"),
                "form" => m.action(app, name(id), &icon, "form"),
                "contact-sheet" => m.action(app, name(id), &icon, "contact-sheet"),
                "bookmark" => m.action(app, name(id), &icon, "bookmark"),
                _ => {}
            }
        }
        m.popup(anchor, None);
    }

    /// Lo encendido y los campos, según el estado de la ventana.
    pub fn update(&self, win: &Win) {
        for (k, b) in self.toggles.borrow().iter() {
            widgets::set_on(b, win.is_on(k));
        }
        if !self.scale.has_focus() {
            self.scale.set_text(&format!("{} %", (win.canvas.zoom() * 100.0).round()));
        }
        let c = win.canvas.current();
        let logical = win.app.settings.borrow().logical_pages;
        let (n, label) = win.canvas.with_doc(|d| (d.pages.len(), d.pages.get(c).and_then(|p| p.label.clone()).filter(|_| logical))).unwrap_or_default();
        if !self.page.has_focus() {
            self.page.set_text(&label.unwrap_or_else(|| (c + 1).to_string()));
        }
        self.page_total.set_text(&tf("preview.of_n", &[("n", &n.to_string())]));
    }
}
