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
    Align, ApplicationWindow, Box as GtkBox, Button, DrawingArea, Label, ListBox, Orientation, PackType, PolicyType, Revealer, RevealerTransitionType,
    ScrolledWindow, SearchEntry, Stack, WindowControls, WindowHandle,
};
use malus_de_common::i18n::t;
use malus_de_ui::frosted_header::{FrostedHeaderKind, FrostedHeaderOverlay};
use std::cell::Cell;
use std::rc::Rc;

const SIDEBAR_WIDTH: i32 = malus_de_common::config::GLASS_SIDEBAR_WIDTH;
const LIST_WIDTH: i32 = 282;
const INSET: i32 = 8;
const HEADER: i32 = 53;
/// Ancho a partir del cual Nota rápida muestra todas las herramientas en línea sin `»`.
const QUICK_WIDE_THRESHOLD: i32 = 560;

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
    pub overflow: Button,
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
    pub quick_title: Label,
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
    quick: bool,
}

fn controls() -> WindowControls {
    WindowControls::builder().side(PackType::Start).valign(Align::Center).build()
}

fn spacer() -> GtkBox {
    GtkBox::builder().hexpand(true).build()
}

/// Botón `»` de desbordamiento en Nota rápida cuando la ventana es estrecha.
fn overflow_button() -> Button {
    let da = DrawingArea::builder().content_width(16).content_height(16).can_target(false).build();
    da.set_draw_func(|area, cr, w, h| {
        let c = area.color();
        cr.set_source_rgba(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), f64::from(c.alpha()));
        cr.set_line_width(1.55);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.set_line_join(gtk4::cairo::LineJoin::Round);
        let cx = f64::from(w) * 0.5;
        let cy = f64::from(h) * 0.5;
        let dx = 3.3;
        let dy = 3.4;
        for ox in [-2.5, 2.3] {
            let x = cx + ox;
            cr.move_to(x - dx * 0.5, cy - dy);
            cr.line_to(x + dx * 0.5, cy);
            cr.line_to(x - dx * 0.5, cy + dy);
            let _ = cr.stroke();
        }
    });
    let b = Button::builder()
        .child(&da)
        .tooltip_text(t("notes.quick_overflow_tip"))
        .has_frame(false)
        .valign(Align::Center)
        .css_classes(["nt-tool"])
        .build();
    b.set_focus_on_click(false);
    b
}

fn frosted(content: &impl IsA<gtk4::Widget>, header: &impl IsA<gtk4::Widget>) -> FrostedHeaderOverlay {
    let f = FrostedHeaderOverlay::new(content, header, 24.0, 6.0, FrostedHeaderKind::Content);
    f.add_css_class("nt-frosted");
    f.set_uniform(true);
    f
}

impl Shell {
    pub fn new(app: &gtk4::Application, quick: bool) -> Self {
        malus_de_ui::sidebar_window::install_css();
        let mut win_classes = vec!["malus-sidebar-window", "malus-notes-window"];
        if quick {
            win_classes.push("nt-quick-window");
        }
        let window = ApplicationWindow::builder()
            .application(app)
            .title(t(if quick { "notes.quick_note_title" } else { "notes.app_name" }))
            .default_width(if quick { 480 } else { 1000 })
            .default_height(if quick { 450 } else { 660 })
            .width_request(if quick { 440 } else { 700 })
            .height_request(if quick { 340 } else { 400 })
            .css_classes(win_classes)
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
            overflow: overflow_button(),
        };
        let quick_title = widgets::line(t("notes.menu_new"), "nt-quick-title");
        quick_title.set_hexpand(true);
        quick_title.set_valign(Align::Center);
        quick_title.set_margin_start(6);
        let search = SearchEntry::builder().placeholder_text(t("common.search")).hexpand(true).css_classes(["nt-search"]).build();
        let search_box = malus_de_ui::glass::input_shell(&search, 37, None);
        search_box.set_visible(false);
        search_box.set_width_request(190);
        let search_pill = widgets::capsule(&[&tools.search]);
        let under_bar = GtkBox::new(Orientation::Vertical, 0);
        let head = GtkBox::new(Orientation::Vertical, 0);

        if quick {
            let bar = GtkBox::builder().spacing(8).css_classes(["nt-quick-header"]).build();
            bar.append(&controls());
            bar.append(&quick_title);
            let tools_pill = widgets::capsule(&[
                &tools.format,
                &tools.check,
                &tools.table,
                &tools.attach,
                &tools.draw,
                &tools.write,
                &tools.share,
                &tools.more,
            ]);
            let overflow_pill = widgets::capsule(&[&tools.overflow]);
            tools.write.set_visible(false);
            tools.share.set_visible(false);
            tools.more.set_visible(false);
            bar.append(&tools_pill);
            bar.append(&overflow_pill);

            let bar_wrap = gtk4::Overlay::new();
            bar_wrap.set_child(Some(&bar));
            let probe = DrawingArea::builder().can_target(false).build();
            bar_wrap.add_overlay(&probe);
            let (w_btn, s_btn, m_btn, ov_pill) = (
                tools.write.downgrade(),
                tools.share.downgrade(),
                tools.more.downgrade(),
                overflow_pill.downgrade(),
            );
            let last_wide: Rc<Cell<Option<bool>>> = Rc::new(Cell::new(Some(false)));
            probe.connect_resize(move |_, width, _| {
                if width <= 0 {
                    return;
                }
                let wide = width >= QUICK_WIDE_THRESHOLD;
                if last_wide.get() == Some(wide) {
                    return;
                }
                last_wide.set(Some(wide));
                let (w_btn, s_btn, m_btn, ov_pill) = (w_btn.clone(), s_btn.clone(), m_btn.clone(), ov_pill.clone());
                gtk4::glib::idle_add_local_once(move || {
                    if let (Some(w), Some(s), Some(m), Some(ov)) = (w_btn.upgrade(), s_btn.upgrade(), m_btn.upgrade(), ov_pill.upgrade()) {
                        w.set_visible(wide);
                        s.set_visible(wide);
                        m.set_visible(wide);
                        ov.set_visible(!wide);
                    }
                });
            });
            head.append(&WindowHandle::builder().child(&bar_wrap).build());
        } else {
            let bar = GtkBox::builder().spacing(8).css_classes(["nt-header"]).build();
            bar.append(&widgets::capsule(&[&tool("new", t("notes.menu_new"), Some("new"))]));
            bar.append(&spacer());
            bar.append(&widgets::capsule(&[&tools.format, &tools.check, &tools.table, &tools.attach, &tools.draw, &tools.write]));
            bar.append(&spacer());
            bar.append(&widgets::capsule(&[&tools.share, &tools.more]));
            bar.append(&search_pill);
            bar.append(&search_box);
            head.append(&WindowHandle::builder().child(&bar).build());
        }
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
        if quick {
            sidebar.set_visible(false);
            sidebar.set_reveal_child(false);
            list_box.set_visible(false);
            list_sep.set_visible(false);
        }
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
            quick_title,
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
            quick,
        }
    }

    pub fn parent(&self) -> super::sheets::Parent {
        super::sheets::Parent { window: self.window.clone(), scrim: self.scrim.clone() }
    }

    pub fn set_sidebar(&self, on: bool) {
        if self.quick {
            return;
        }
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
        if self.quick {
            return;
        }
        self.search_box.set_visible(on);
        self.search_pill.set_visible(!on);
        // En una ventana estrecha, además, el de compartir.
        let narrow = self.editor.width() < 620;
        if let Some(pill) = self.tools.share.parent() {
            pill.set_visible(!(on && narrow));
        }
    }
}
