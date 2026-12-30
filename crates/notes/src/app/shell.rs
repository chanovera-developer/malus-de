//! La ventana: carpetas (cristal), lista de notas y editor.
//!
//! ```text
//! ┌ carpetas (cristal) ┬ lista ───────────────┬ editor ──────────────────────────┐
//! │ ● ● ●     [+▭][▯]  │ Notas            (…) │ (✎)  (Aa ☑ ▦ 📎 ✏ ✦)  (⇪ …)  (🔍) │
//! │ En este equipo     │ 2 notas              │      29 de diciembre de 2026…    │
//! │ ▭ Notas          2 │ Hoy                  │ Título                           │
//! └────────────────────┴──────────────────────┴──────────────────────────────────┘
//! ```
//!
//! Sin la barra lateral, el semáforo y su botón pasan a la cabecera de la lista.

use super::editor::NoteView;
use super::widgets::{self, tool};
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Label, ListBox, Orientation, PackType, PolicyType, Revealer, RevealerTransitionType,
    ScrolledWindow, SearchEntry, Stack, WindowControls, WindowHandle,
};
use malus_de_common::i18n::t;
use malus_de_ui::frosted_header::{FrostedHeaderKind, FrostedHeaderOverlay};

const SIDEBAR_WIDTH: i32 = malus_de_common::config::GLASS_SIDEBAR_WIDTH;
const LIST_WIDTH: i32 = 282;
const INSET: i32 = 8;
const HEADER: i32 = 53;

/// Botones de la barra que dependen de la nota.
pub struct Tools {
    pub format: Button,
    pub check: Button,
    pub table: Button,
    pub attach: Button,
    pub draw: Button,
    pub write: Button,
    pub share: Button,
    pub more: Button,
    pub search: Button,
}

pub struct Shell {
    pub window: ApplicationWindow,
    pub scrim: malus_de_ui::modal::Scrim,
    pub toast: malus_de_ui::toast::Toast,
    pub sidebar: Revealer,
    collapsed: GtkBox,
    pub folders: ListBox,
    pub title: Label,
    pub subtitle: Label,
    pub list_more: Button,
    pub list: ListBox,
    pub list_scroll: ScrolledWindow,
    pub list_stack: Stack,
    pub list_note: Label,
    pub list_box: GtkBox,
    pub list_sep: gtk4::Separator,
    pub view: NoteView,
    pub editor: Stack,
    pub editor_overlay: gtk4::Overlay,
    pub tools: Tools,
    /// Lo que deja sitio al buscador abierto.
    pub search_box: gtk4::Overlay,
    pub search: SearchEntry,
    pub search_pill: GtkBox,
    /// Entre la barra y la nota: buscar y reemplazar.
    pub under_bar: GtkBox,
}

fn controls() -> WindowControls {
    WindowControls::builder().side(PackType::Start).valign(Align::Center).build()
}

fn spacer() -> GtkBox {
    GtkBox::builder().hexpand(true).build()
}

fn frosted(content: &impl IsA<gtk4::Widget>, header: &impl IsA<gtk4::Widget>) -> FrostedHeaderOverlay {
    let f = FrostedHeaderOverlay::new(content, header, 24.0, 6.0, FrostedHeaderKind::Content);
    f.add_css_class("nt-frosted");
    f.set_uniform(true);
    f
}

impl Shell {
    pub fn new(app: &gtk4::Application) -> Self {
        malus_de_ui::sidebar_window::install_css();
        let window = ApplicationWindow::builder()
            .application(app)
            .title(t("notes.app_name"))
            .default_width(1000)
            .default_height(660)
            .width_request(700)
            .height_request(400)
            .css_classes(["malus-sidebar-window", "malus-notes-window"])
            .build();
        window.set_titlebar(Some(&GtkBox::builder().visible(false).build()));

        // ---- Carpetas ----
        let side = GtkBox::builder().orientation(Orientation::Vertical).vexpand(true).css_classes(["macos-sidebar", "malus-sw-sidebar", "nt-sidebar"]).build();
        side.set_overflow(gtk4::Overflow::Hidden);
        side.set_layout_manager(Some(malus_de_ui::fixed_width::FixedWidthLayout::new(SIDEBAR_WIDTH)));
        let head = GtkBox::builder().spacing(8).margin_start(INSET).margin_end(INSET).css_classes(["nt-side-header"]).build();
        head.append(&controls());
        head.append(&spacer());
        head.append(&widgets::capsule(&[
            &tool("new-folder", t("notes.menu_new_folder"), Some("new-folder")),
            &tool("sidebar", t("notes.menu_hide_sidebar"), Some("toggle-sidebar")),
        ]));
        let folders = ListBox::builder().css_classes(["nt-folders"]).build();
        malus_de_ui::list::style(&folders);
        let body = GtkBox::new(Orientation::Vertical, 0);
        body.append(&widgets::label(t("notes.on_this_device"), "nt-side-title"));
        body.append(&folders);
        side.append(&WindowHandle::builder().child(&head).build());
        side.append(&ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).child(&body).build());
        let sidebar = Revealer::builder()
            .hexpand(false)
            .transition_type(RevealerTransitionType::SlideRight)
            .transition_duration(220)
            .reveal_child(true)
            .child(&side)
            .build();
        // Al terminar de cerrarse, fuera del todo: el Revealer seguía pidiendo ancho.
        sidebar.connect_child_revealed_notify(|r| {
            if !r.is_child_revealed() && !r.reveals_child() {
                r.set_visible(false);
            }
        });

        // ---- Lista ----
        // Al ocultar la barra lateral, en macOS (`09:30`) pasan tanto Nueva carpeta como Mostrar barra.
        let collapsed = GtkBox::builder().spacing(8).visible(false).build();
        collapsed.append(&controls());
        collapsed.append(&widgets::capsule(&[
            &tool("new-folder", t("notes.menu_new_folder"), Some("new-folder")),
            &tool("sidebar", t("notes.menu_show_sidebar"), Some("toggle-sidebar")),
        ]));
        let titles = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Center).hexpand(true).margin_start(4).build();
        let title = widgets::line("", "nt-title");
        let subtitle = widgets::line("", "nt-subtitle");
        titles.append(&title);
        titles.append(&subtitle);
        let list_more = tool("more", t("notes.list_options"), None);
        let list_head = GtkBox::builder().spacing(8).css_classes(["nt-header"]).build();
        list_head.append(&collapsed);
        list_head.append(&titles);
        list_head.append(&widgets::capsule(&[&list_more]));

        let list = ListBox::builder().css_classes(["nt-list"]).build();
        malus_de_ui::list::style(&list);
        let list_note = widgets::para("", "nt-list-note", 32);
        list_note.set_visible(false);
        let inside = GtkBox::builder().orientation(Orientation::Vertical).margin_top(HEADER).build();
        inside.append(&list_note);
        inside.append(&list);
        let list_scroll = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).child(&inside).build();
        let list_stack = Stack::builder().vexpand(true).css_classes(["nt-content"]).build();
        list_stack.add_named(&list_scroll, Some("list"));
        list_stack.add_named(&widgets::label(t("notes.none"), "nt-none"), Some("none"));
        list_stack.add_named(&widgets::label(t("notes.no_results"), "nt-none"), Some("no-results"));
        for name in ["none", "no-results"] {
            if let Some(l) = list_stack.child_by_name(name) {
                l.set_halign(Align::Center);
                l.set_valign(Align::Center);
            }
        }
        let list_col = frosted(&list_stack, &WindowHandle::builder().child(&list_head).build());
        let list_box = GtkBox::builder().orientation(Orientation::Vertical).hexpand(false).build();
        list_box.set_layout_manager(Some(malus_de_ui::fixed_width::FixedWidthLayout::new(LIST_WIDTH)));
        list_col.set_vexpand(true);
        list_box.append(&list_col);

        // ---- Editor ----
        let view = NoteView::new();
        view.set_header(HEADER);
        // `External`: con `Never`, una tabla ancha ensancharía la ventana.
        let scroll = ScrolledWindow::builder().hscrollbar_policy(PolicyType::External).child(&view).css_classes(["nt-scroll"]).build();
        let editor = Stack::builder().hexpand(true).vexpand(true).css_classes(["nt-content"]).build();
        editor.add_named(&scroll, Some("note"));
        editor.add_named(&GtkBox::new(Orientation::Vertical, 0), Some("nothing"));
        let editor_overlay = gtk4::Overlay::new();
        editor_overlay.set_child(Some(&editor));

        let tools = Tools {
            format: tool("format", t("notes.tool_format"), None),
            check: tool("checklist", t("notes.tool_check"), Some("style-check")),
            table: tool("table", t("notes.tool_table"), Some("table")),
            attach: tool("attach", t("notes.tool_attach"), None),
            draw: tool("draw", t("notes.tool_draw"), Some("draw")),
            write: tool("write", t("notes.tool_write"), None),
            share: tool("share", t("notes.tool_share"), None),
            more: tool("more", t("notes.tool_more"), None),
            search: tool("search", t("notes.tool_search"), Some("find-list")),
        };
        let search = SearchEntry::builder().placeholder_text(t("common.search")).hexpand(true).css_classes(["nt-search"]).build();
        let search_box = malus_de_ui::glass::input_shell(&search, 37, None);
        search_box.set_visible(false);
        search_box.set_width_request(190);
        let search_pill = widgets::capsule(&[&tools.search]);
        let bar = GtkBox::builder().spacing(8).css_classes(["nt-header"]).build();
        bar.append(&widgets::capsule(&[&tool("new", t("notes.menu_new"), Some("new"))]));
        bar.append(&spacer());
        bar.append(&widgets::capsule(&[&tools.format, &tools.check, &tools.table, &tools.attach, &tools.draw, &tools.write]));
        bar.append(&spacer());
        bar.append(&widgets::capsule(&[&tools.share, &tools.more]));
        bar.append(&search_pill);
        bar.append(&search_box);
        let under_bar = GtkBox::new(Orientation::Vertical, 0);
        let head = GtkBox::new(Orientation::Vertical, 0);
        head.append(&WindowHandle::builder().child(&bar).build());
        head.append(&under_bar);
        let editor_col = frosted(&editor_overlay, &head);
        {
            let (view, scroll) = (view.downgrade(), scroll.downgrade());
            editor_col.connect_header_height_changed(move |h| {
                if let (Some(v), Some(s)) = (view.upgrade(), scroll.upgrade()) {
                    v.set_header(h);
                    s.vscrollbar().set_margin_top(h);
                }
            });
        }

        let list_sep = gtk4::Separator::builder().orientation(Orientation::Vertical).css_classes(["nt-col-sep"]).build();
        let row = GtkBox::new(Orientation::Horizontal, 0);
        row.append(&sidebar);
        row.append(&list_box);
        row.append(&list_sep);
        row.append(&editor_col);
        let toast = malus_de_ui::toast::Toast::new();
        let scrim = malus_de_ui::modal::Scrim::new();
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&row));
        overlay.add_overlay(toast.widget());
        overlay.add_overlay(scrim.widget());
        window.set_child(Some(&overlay));

        Self {
            window,
            scrim,
            toast,
            sidebar,
            collapsed,
            folders,
            title,
            subtitle,
            list_more,
            list,
            list_scroll,
            list_stack,
            list_note,
            list_box,
            list_sep,
            view,
            editor,
            editor_overlay,
            tools,
            search_box,
            search,
            search_pill,
            under_bar,
        }
    }

    pub fn parent(&self) -> super::sheets::Parent {
        super::sheets::Parent { window: self.window.clone(), scrim: self.scrim.clone() }
    }

    pub fn set_sidebar(&self, on: bool) {
        if on {
            self.sidebar.set_visible(true);
        } else if !self.sidebar.is_mapped() {
            // Sin ventana a la vista no hay animación que esperar.
            self.sidebar.set_visible(false);
        }
        self.sidebar.set_reveal_child(on);
        self.collapsed.set_visible(!on);
        // Sin barra lateral sobra espacio en la barra de herramientas: el buscador se abre entero (`09:30`).
        if !on {
            self.set_search(true);
        } else if self.search.text().is_empty() {
            self.set_search(false);
        }
    }

    /// Abre o cierra el buscador, que ocupa el sitio de su botón.
    pub fn set_search(&self, on: bool) {
        self.search_box.set_visible(on);
        self.search_pill.set_visible(!on);
        // En una ventana estrecha, además, el de compartir.
        let narrow = self.editor.width() < 620;
        if let Some(pill) = self.tools.share.parent() {
            pill.set_visible(!(on && narrow));
        }
    }
}
