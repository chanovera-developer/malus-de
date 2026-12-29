//! Ventana del historial del portapapeles, hecha con la plantilla `SidebarWindow`.
//!
//! - Barra lateral: el buscador filtra el historial; las filas eligen qué se ve (todo, fijados o
//!   un tipo de contenido), la bandeja de paso y la página de ajustes.
//! - Contenido: lista de elementos con miniatura, vista previa y estrella para fijar. Doble clic
//!   o Intro copia; Supr quita; el clic derecho abre el menú del elemento.
//! - Cerrar la ventana solo la oculta: el gestor sigue en marcha y se abre desde la barra de
//!   menús, el Centro de Control o el lanzador.

use gtk4::prelude::*;
use gtk4::{
    gdk, gio, glib, Align, Box as GtkBox, Button, EventControllerKey, GestureClick, Image, Label,
    ListBox, ListBoxRow, Orientation, Popover, SelectionMode, Stack,
};
use malus_de_common::clipboard::ClipKind;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::Round;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::tokens::radius;
use malus_de_ui::sidebar_window::{SidebarWindow, SidebarWindowSpec};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use tracing::error;

use crate::shelf_page::{self, ShelfPage};
use crate::{load_full_history, load_settings, ClipboardClient, ClipboardItem, ClipboardSettings};

pub const APP_ID: &str = "dev.malus.Clipboard";

const CSS: &str = include_str!("window.css");

/// Qué elementos muestra la lista (fila elegida en la barra lateral).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Pinned,
    Kind(ClipKind),
}

const KIND_ROWS: &[(&str, ClipKind)] = &[
    ("text", ClipKind::Text),
    ("link", ClipKind::Link),
    ("image", ClipKind::Image),
    ("files", ClipKind::Files),
    ("other", ClipKind::Other),
];

fn filter_for_id(id: &str) -> Option<Filter> {
    match id {
        "all" => Some(Filter::All),
        "pinned" => Some(Filter::Pinned),
        _ => KIND_ROWS.iter().find(|(k, _)| *k == id).map(|(_, kind)| Filter::Kind(*kind)),
    }
}

/// Miniaturas ya decodificadas por id, con el tamaño original de la imagen.
type ThumbCache = std::collections::HashMap<u64, Option<(gdk::Texture, i32, i32)>>;

/// Elemento ya preparado para la lista.
struct Entry {
    id: u64,
    pinned: bool,
    kind: ClipKind,
    title: String,
    size: usize,
    image: Option<gdk::Texture>,
}

/// Lado de la miniatura en píxeles lógicos (se decodifica al doble para pantallas HiDPI).
const THUMB_SIZE: i32 = 40;

/// Miniatura de una imagen copiada y su tamaño original. Solo decodifica formatos rasterizados
/// seguros (nunca SVG/XML) acotando dimensiones antes de asignar el búfer (ADR 0024, M8).
fn thumbnail(data: &[u8]) -> Option<(gdk::Texture, i32, i32)> {
    use gtk4::gdk_pixbuf::InterpType;
    use malus_de_ui::image_decode::{decode_untrusted_image_bytes, ThumbnailFit};

    let side = THUMB_SIZE * 2;
    let (pixbuf, ow, oh) = decode_untrusted_image_bytes(data, side, ThumbnailFit::CoverShortSide)?;
    let (w, h) = (pixbuf.width(), pixbuf.height());
    let s = w.min(h);
    if s <= 0 {
        return None;
    }
    let square = pixbuf.new_subpixbuf((w - s) / 2, (h - s) / 2, s, s);
    let square = if s > side {
        square.scale_simple(side, side, InterpType::Bilinear)?
    } else {
        square
    };
    #[allow(deprecated)]
    Some((gdk::Texture::for_pixbuf(&square), ow, oh))
}

impl Entry {
    fn from_item(item: &ClipboardItem, thumbs: &mut ThumbCache) -> Self {
        let kind = ClipKind::classify(&item.mime_type, &item.data);
        let title = match kind {
            // Dos líneas de texto real, con los saltos convertidos en espacios.
            ClipKind::Text | ClipKind::Link => {
                let head = String::from_utf8_lossy(&item.data[..item.data.len().min(2048)]).into_owned();
                let flat: String = head.split_whitespace().collect::<Vec<_>>().join(" ");
                if flat.is_empty() {
                    malus_de_common::clipboard::preview(&item.mime_type, &item.data)
                } else {
                    flat.chars().take(400).collect()
                }
            }
            _ => malus_de_common::clipboard::preview(&item.mime_type, &item.data),
        };
        let thumb = if kind == ClipKind::Image {
            thumbs.entry(item.id).or_insert_with(|| thumbnail(&item.data)).clone()
        } else {
            None
        };
        let (image, title) = match thumb {
            Some((texture, w, h)) => {
                let format = item.mime_type.trim_start_matches("image/").to_uppercase();
                let title = tf(
                    "clipboard.image_title",
                    &[("format", &format), ("width", &w.to_string()), ("height", &h.to_string())],
                );
                (Some(texture), title)
            }
            None => (None, title),
        };
        Self { id: item.id, pinned: item.pinned, kind, title, size: item.data.len(), image }
    }

    fn matches(&self, filter: Filter, query: &str) -> bool {
        let by_filter = match filter {
            Filter::All => true,
            Filter::Pinned => self.pinned,
            Filter::Kind(kind) => self.kind == kind,
        };
        by_filter && (query.is_empty() || self.title.to_lowercase().contains(query))
    }
}

struct Inner {
    sw: SidebarWindow,
    shelf: ShelfPage,
    feet: Stack,
    /// La cápsula de borrar el historial.
    clear: gtk4::Widget,
    client: ClipboardClient,
    filter: Cell<Filter>,
    list: ListBox,
    list_stack: Stack,
    empty_title: Label,
    empty_detail: Label,
    status: Label,
    count: Label,
    /// Id del elemento de cada fila de la lista, en orden.
    row_ids: RefCell<Vec<u64>>,
    /// Miniaturas ya decodificadas, por id (decodificar 10 MB de PNG en cada cambio es lento).
    thumbs: RefCell<ThumbCache>,
    status_timer: RefCell<Option<glib::SourceId>>,
}

/// La ventana se lanza bajo demanda y sale al cerrarse (ADR 0026).
#[derive(Clone)]
pub struct HistoryWindow {
    inner: Rc<Inner>,
}

/// Margen lateral de la lista y los ajustes: el de la barra de herramientas
/// (`.content-header-toolbar`), para que las filas acaben donde la cápsula de borrar. El relleno
/// de la fila (`box.clip-row`) pone la miniatura bajo el título y la estrella bajo la papelera.
const CONTENT_INSET: i32 = 8;

impl HistoryWindow {
    pub fn new(app: &gtk4::Application, client: ClipboardClient) -> Self {
        install_css();
        let sw = SidebarWindow::new(
            app,
            &SidebarWindowSpec {
                title: t("clipboard.window_title").to_string(),
                width: 880,
                height: 600,
                search_placeholder: Some(t("clipboard.search_placeholder").to_string()),
                navigation: false,
                search_filters_rows: false,
            },
        );
        sw.window().add_css_class("malus-clipboard-window");

        // ---- Barra lateral ----
        let history = sw.add_group(t("clipboard.group_history"));
        sw.add_row(Some(history), "all", "edit-paste-symbolic", t("clipboard.filter_all"));
        sw.add_row(Some(history), "pinned", "starred-symbolic", t("clipboard.filter_pinned"));
        let kinds = sw.add_group(t("clipboard.group_kinds"));
        for (id, kind) in KIND_ROWS {
            sw.add_row(Some(kinds), id, kind.icon_name(), kind.label());
        }
        let manage = sw.add_group(t("clipboard.group_manager"));
        sw.add_row(Some(manage), "shelf", malus_de_shelf::ICON, t("shelf.title"));
        sw.add_row(Some(manage), "settings", "emblem-system-symbolic", t("clipboard.settings_title"));

        // ---- Lista ----
        let list = ListBox::builder()
            .selection_mode(SelectionMode::Single)
            .css_classes(["clip-list"])
            .build();
        malus_de_ui::list::style(&list);
        let (empty, empty_title, empty_detail) = empty_state();
        let list_stack = Stack::builder().vexpand(true).build();
        list_stack.add_named(&list, Some("items"));
        list_stack.add_named(&empty, Some("empty"));
        let list_page = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .margin_start(CONTENT_INSET)
            .margin_end(CONTENT_INSET)
            .margin_bottom(16)
            .build();
        list_page.append(&list_stack);
        sw.add_page("list", &SidebarWindow::scrolled_page(&list_page));
        sw.add_page("settings", &SidebarWindow::scrolled_page(&settings_page(&client)));
        let shelf = ShelfPage::new();
        sw.add_page("shelf", shelf.widget());

        // ---- Pie: número de elementos y avisos ----
        let footer = GtkBox::builder().orientation(Orientation::Horizontal).spacing(12).build();
        let count = Label::builder().xalign(0.0).css_classes(["clip-footer-label"]).build();
        let status = Label::builder()
            .xalign(1.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["clip-footer-label"])
            .build();
        footer.append(&count);
        footer.append(&status);
        // La bandeja lleva el suyo, con sus acciones.
        let feet = Stack::builder().vhomogeneous(false).build();
        feet.add_named(&footer, Some("history"));
        feet.add_named(shelf.foot(), Some("shelf"));
        feet.add_css_class("malus-sw-footer-wide");
        sw.set_footer(&feet);

        // ---- Barra de herramientas: borrar el historial ----
        let pill = malus_de_ui::glass::GlassPill::new_box();
        pill.add_css_class("branches-nav-group");
        let clear_icon = Image::from_icon_name("user-trash-symbolic");
        clear_icon.set_pixel_size(17);
        let clear = Button::builder()
            .child(&clear_icon)
            .tooltip_text(t("clipboard.clear_history"))
            .css_classes(["branches-nav-btn"])
            .has_frame(false)
            .valign(Align::Center)
            .build();
        pill.append(&clear);
        sw.toolbar_end().append(&pill);

        let this = Self {
            inner: Rc::new(Inner {
                sw,
                shelf,
                feet,
                clear: pill.upcast(),
                client,
                filter: Cell::new(Filter::All),
                list,
                list_stack,
                empty_title,
                empty_detail,
                status,
                count,
                row_ids: RefCell::new(Vec::new()),
                thumbs: RefCell::new(std::collections::HashMap::new()),
                status_timer: RefCell::new(None),
            }),
        };
        this.install_actions();
        this.wire(&clear);
        this.inner.sw.select("all");
        this.refresh();
        this
    }

    pub fn show(&self) {
        self.refresh();
        let win = self.inner.sw.window();
        win.present();
        if let Some(entry) = self.inner.sw.search_entry() {
            entry.grab_focus();
        }
    }

    /// Aviso en el pie durante unos segundos.
    pub fn set_status(&self, text: &str) {
        let inner = &self.inner;
        inner.status.set_label(text);
        if let Some(id) = inner.status_timer.borrow_mut().take() {
            id.remove();
        }
        let weak = Rc::downgrade(inner);
        let id = glib::timeout_add_local_once(std::time::Duration::from_secs(4), move || {
            if let Some(inner) = weak.upgrade() {
                inner.status_timer.borrow_mut().take();
                inner.status.set_label("");
            }
        });
        *inner.status_timer.borrow_mut() = Some(id);
    }

    fn query(&self) -> String {
        self.inner
            .sw
            .search_entry()
            .map(|e| e.text().trim().to_lowercase())
            .unwrap_or_default()
    }

    /// Rehace la lista con el historial, el filtro y la búsqueda actuales.
    pub fn refresh(&self) {
        let inner = &self.inner;
        let selected = self.selected_id();
        let items = load_full_history();
        let entries: Vec<Entry> = {
            let mut thumbs = inner.thumbs.borrow_mut();
            thumbs.retain(|id, _| items.iter().any(|it| it.id == *id));
            items.iter().map(|it| Entry::from_item(it, &mut thumbs)).collect()
        };
        let total = entries.len();
        let pinned = entries.iter().filter(|e| e.pinned).count();
        let query = self.query();
        let filter = inner.filter.get();

        while let Some(child) = inner.list.first_child() {
            inner.list.remove(&child);
        }
        let mut ids = Vec::new();
        for entry in entries.iter().filter(|e| e.matches(filter, &query)) {
            let row = self.build_row(entry);
            inner.list.append(&row);
            if selected == Some(entry.id) {
                inner.list.select_row(Some(&row));
            }
            ids.push(entry.id);
        }
        let shown = ids.len();
        *inner.row_ids.borrow_mut() = ids;

        if shown == 0 {
            let (title, detail) = if total == 0 {
                (t("clipboard.empty_title"), t("clipboard.empty_state"))
            } else if !query.is_empty() {
                (t("clipboard.no_results_title"), t("clipboard.no_results_detail"))
            } else {
                (t("clipboard.empty_filter_title"), t("clipboard.empty_filter_detail"))
            };
            inner.empty_title.set_label(title);
            inner.empty_detail.set_label(detail);
            inner.list_stack.set_visible_child_name("empty");
        } else {
            inner.list_stack.set_visible_child_name("items");
        }

        let mut count = tf("clipboard.count_items", &[("count", &total.to_string())]);
        if pinned > 0 {
            count.push_str(" · ");
            count.push_str(&tf("clipboard.count_pinned", &[("count", &pinned.to_string())]));
        }
        inner.count.set_label(&count);
        if !matches!(inner.sw.current().as_deref(), Some("settings" | "shelf")) {
            self.update_subtitle(shown, total);
        }
    }

    fn update_subtitle(&self, shown: usize, total: usize) {
        let text = if shown == total {
            None
        } else {
            Some(tf("clipboard.count_shown", &[("shown", &shown.to_string()), ("total", &total.to_string())]))
        };
        self.inner.sw.set_subtitle(text.as_deref());
    }

    /// Se está viendo la bandeja de paso.
    fn on_shelf(&self) -> bool {
        self.inner.sw.current().as_deref() == Some("shelf")
    }

    fn selected_id(&self) -> Option<u64> {
        let row = self.inner.list.selected_row()?;
        self.inner.row_ids.borrow().get(row.index() as usize).copied()
    }

    fn build_row(&self, entry: &Entry) -> ListBoxRow {
        let row_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            // Sin esto, el Overlay de la fila le da la altura del título en dos líneas aunque
            // quepa en una, y el contenido queda más abajo que su fondo.
            .valign(Align::Start)
            .css_classes(["clip-row"])
            .build();

        let thumb = GtkBox::builder()
            .css_classes(["clip-thumb", kind_class(entry.kind)])
            .width_request(THUMB_SIZE)
            .height_request(THUMB_SIZE)
            .hexpand(false)
            .halign(Align::Start)
            .valign(Align::Center)
            .build();
        match &entry.image {
            Some(texture) => {
                thumb.append(&malus_de_ui::surface::picture(texture, THUMB_SIZE, radius::BUTTON));
            }
            None => {
                let icon = Image::builder()
                    .icon_name(entry.kind.icon_name())
                    .pixel_size(18)
                    .hexpand(true)
                    .halign(Align::Center)
                    .valign(Align::Center)
                    .build();
                thumb.append(&icon);
            }
        }
        if entry.image.is_some() {
            row_box.append(&thumb);
        } else {
            // Fondo squircle teñido con el color del tipo (el icono toma el suyo del CSS).
            let kind = entry.kind;
            let (tinted, _) = malus_de_ui::surface::backdrop(&thumb, radius::BUTTON, move |area| kind_tint(area, kind));
            tinted.set_halign(Align::Start);
            tinted.set_valign(Align::Center);
            row_box.append(&tinted);
        }

        let text = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(Align::Center)
            .build();
        let title = Label::builder()
            .label(&entry.title)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .width_chars(10)
            .max_width_chars(80)
            .css_classes(["clip-title"])
            .build();
        let meta = Label::builder()
            .label(if entry.image.is_some() {
                glib::format_size(entry.size as u64).to_string()
            } else {
                format!("{} · {}", entry.kind.label(), glib::format_size(entry.size as u64))
            })
            .xalign(0.0)
            .css_classes(["clip-meta"])
            .build();
        text.append(&title);
        text.append(&meta);
        row_box.append(&text);

        let star = Image::from_icon_name(if entry.pinned { "starred-symbolic" } else { "non-starred-symbolic" });
        star.set_pixel_size(15);
        let pin = Button::builder()
            .child(&star)
            .has_frame(false)
            .valign(Align::Center)
            .tooltip_text(if entry.pinned { t("clipboard.unpin") } else { t("clipboard.pin") })
            .css_classes(["clip-pin"])
            .build();
        if entry.pinned {
            pin.add_css_class("pinned");
        }
        pin.set_action_name(Some("clip.pin"));
        pin.set_action_target_value(Some(&entry.id.to_variant()));
        row_box.append(&malus_de_ui::surface::round(&pin, 26, Round::Subtle));

        let row = malus_de_ui::list::selectable_row(&row_box);
        row.set_tooltip_text(Some(&entry.title.chars().take(600).collect::<String>()));
        // Arrastrar la fila la suelta en otra app (texto, imagen o archivos).
        malus_de_ui::clipboard_drag::attach(&row, entry.id, None);

        // Menú del elemento con el clic derecho.
        let menu_click = GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        {
            let this = self.clone();
            let row_w = row.downgrade();
            let (id, pinned) = (entry.id, entry.pinned);
            menu_click.connect_pressed(move |gesture, _, x, y| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                if let Some(row) = row_w.upgrade() {
                    this.inner.list.select_row(Some(&row));
                    show_item_menu(&row, id, pinned, x, y);
                }
            });
        }
        row.add_controller(menu_click);
        row
    }

    fn install_actions(&self) {
        let group = gio::SimpleActionGroup::new();
        let add = |name: &str, f: Rc<dyn Fn(&HistoryWindow, u64) -> anyhow::Result<()>>| {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::UINT64));
            let this = self.clone();
            action.connect_activate(move |_, param| {
                let Some(id) = param.and_then(|p| p.get::<u64>()) else { return };
                if let Err(err) = f(&this, id) {
                    error!("Acción del historial: {err:#}");
                    this.set_status(&tf("clipboard.error_action", &[("error", &format!("{err:#}"))]));
                }
            });
            group.add_action(&action);
        };
        add("copy", Rc::new(|w, id| {
            w.inner.client.restore(id)?;
            w.set_status(t("clipboard.status_copied"));
            w.refresh();
            Ok(())
        }));
        add("pin", Rc::new(|w, id| {
            w.inner.client.toggle_pin(id)?;
            w.refresh();
            Ok(())
        }));
        add("remove", Rc::new(|w, id| {
            w.inner.client.remove(id)?;
            w.refresh();
            Ok(())
        }));
        self.inner.sw.window().insert_action_group("clip", Some(&group));
    }

    fn wire(&self, clear: &Button) {
        let inner = &self.inner;

        {
            let this = self.clone();
            inner.sw.connect_selected(move |id| {
                let page = if matches!(id, "settings" | "shelf") { id } else { "list" };
                this.inner.sw.stack().set_visible_child_name(page);
                this.inner.clear.set_visible(page == "list");
                this.inner.feet.set_visible_child_name(if page == "shelf" { "shelf" } else { "history" });
                if let Some(filter) = filter_for_id(id) {
                    this.inner.filter.set(filter);
                    this.refresh();
                } else {
                    this.inner.sw.set_subtitle(None);
                }
            });
        }

        if let Some(entry) = inner.sw.search_entry() {
            let this = self.clone();
            entry.connect_search_changed(move |_| {
                this.inner.shelf.set_query(&this.query());
                if this.on_shelf() {
                    return;
                }
                // Buscar desde los ajustes vuelve a la lista.
                if this.inner.sw.current().as_deref() == Some("settings") {
                    this.inner.sw.select("all");
                }
                this.refresh();
            });
            let this = self.clone();
            entry.connect_activate(move |_| {
                if this.on_shelf() {
                    return;
                }
                if let Some(id) = this.inner.row_ids.borrow().first().copied() {
                    this.copy(id);
                }
            });
        }

        {
            let this = self.clone();
            inner.list.connect_row_activated(move |_, row| {
                let id = this.inner.row_ids.borrow().get(row.index() as usize).copied();
                if let Some(id) = id {
                    this.copy(id);
                }
            });
        }

        {
            let this = self.clone();
            clear.connect_clicked(move |_| this.confirm_clear());
        }

        let keys = EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let this = self.clone();
            keys.connect_key_pressed(move |_, key, _, state| {
                let cmd = state.intersects(
                    gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::SUPER_MASK,
                );
                let search = this.inner.sw.search_entry().cloned();
                let in_search = search.as_ref().is_some_and(|s| s.has_focus() || s.focus_child().is_some());
                match key {
                    gdk::Key::f if cmd => {
                        if let Some(s) = search {
                            s.grab_focus();
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::w if cmd => {
                        this.inner.sw.window().close();
                        glib::Propagation::Stop
                    }
                    gdk::Key::Escape => {
                        match search.filter(|s| !s.text().is_empty()) {
                            Some(s) => s.set_text(""),
                            None => this.inner.sw.window().close(),
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Delete | gdk::Key::KP_Delete if !in_search && this.on_shelf() => {
                        this.inner.shelf.remove_selected();
                        glib::Propagation::Stop
                    }
                    gdk::Key::Delete | gdk::Key::KP_Delete if !in_search => {
                        if let Some(id) = this.selected_id() {
                            if this.inner.client.remove(id).is_ok() {
                                this.refresh();
                            }
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Down if in_search && !this.on_shelf() => {
                        if let Some(row) = this.inner.list.row_at_index(0) {
                            this.inner.list.select_row(Some(&row));
                            row.grab_focus();
                        }
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
        }
        inner.sw.window().add_controller(keys);
    }

    fn copy(&self, id: u64) {
        match self.inner.client.restore(id) {
            Ok(()) => {
                self.set_status(t("clipboard.status_copied"));
                self.refresh();
            }
            Err(err) => {
                error!("No se pudo copiar un elemento del historial: {err:#}");
                self.set_status(&tf("clipboard.error_copy", &[("error", &format!("{err:#}"))]));
            }
        }
    }

    fn confirm_clear(&self) {
        let window = self.inner.sw.window();
        let Some(app) = window.application() else { return };
        let this = self.clone();
        malus_de_dialogs::show_confirmation(
            &app,
            Some(window.upcast_ref()),
            t("clipboard.clear_confirm_title"),
            t("clipboard.clear_confirm_detail"),
            t("clipboard.clear_confirm_button"),
            move || match this.inner.client.clear() {
                Ok(()) => {
                    this.set_status(t("clipboard.status_cleared"));
                    this.refresh();
                }
                Err(err) => {
                    error!("No se pudo persistir el borrado del historial: {err:#}");
                    this.set_status(&tf("clipboard.error_save_empty", &[("error", &format!("{err:#}"))]));
                }
            },
            || {},
        );
    }
}

fn kind_class(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Text => "clip-kind-text",
        ClipKind::Link => "clip-kind-link",
        ClipKind::Image => "clip-kind-image",
        ClipKind::Files => "clip-kind-files",
        ClipKind::Other => "clip-kind-other",
    }
}

/// Fondo de la miniatura sin imagen: gris para el texto y el color del tipo para los demás.
fn kind_tint(area: &gtk4::DrawingArea, kind: ClipKind) -> malus_de_ui::tokens::Rgba {
    use malus_de_ui::tokens::Rgba;
    match kind {
        ClipKind::Text => malus_de_ui::paint::foreground(area).with_alpha(0.07),
        ClipKind::Link => Rgba::new(0.039, 0.518, 1.0, 0.16),
        ClipKind::Files => Rgba::new(0.353, 0.784, 0.980, 0.18),
        ClipKind::Image => Rgba::new(0.749, 0.353, 0.949, 0.14),
        ClipKind::Other => Rgba::new(1.0, 0.624, 0.039, 0.16),
    }
}

/// Menú de cristal del elemento (clic derecho): Copiar, Fijar o Desfijar y Quitar.
fn show_item_menu(row: &ListBoxRow, id: u64, pinned: bool, x: f64, y: f64) {
    let popover = Popover::new();
    let body = GtkBox::new(Orientation::Vertical, 0);
    let item = |label: &str, action: &str| {
        let b = malus_de_ui::button::menu_row(label);
        b.set_action_name(Some(action));
        b.set_action_target_value(Some(&id.to_variant()));
        let pop = popover.downgrade();
        b.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
        });
        b
    };
    body.append(&item(t("clipboard.copy_button"), "clip.copy"));
    body.append(&item(if pinned { t("clipboard.unpin") } else { t("clipboard.pin") }, "clip.pin"));
    body.append(&malus_de_ui::bubble::separator());
    body.append(&item(t("clipboard.remove"), "clip.remove"));
    malus_de_ui::popover::set_content(&popover, &body);
    popover.set_halign(Align::Start);
    popover.set_parent(row);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

fn empty_state() -> (GtkBox, Label, Label) {
    let page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .valign(Align::Center)
        .halign(Align::Center)
        .vexpand(true)
        .margin_top(60)
        .css_classes(["clip-empty"])
        .build();
    let icon = Image::from_icon_name("edit-paste-symbolic");
    icon.set_pixel_size(48);
    icon.add_css_class("clip-empty-icon");
    let title = Label::builder().css_classes(["clip-empty-title"]).build();
    let detail = Label::builder()
        .css_classes(["clip-empty-detail"])
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .max_width_chars(46)
        .build();
    page.append(&icon);
    page.append(&title);
    page.append(&detail);
    (page, title, detail)
}

fn settings_page(client: &ClipboardClient) -> GtkBox {
    let page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .margin_start(CONTENT_INSET)
        .margin_end(CONTENT_INSET)
        .margin_top(16)
        .margin_bottom(20)
        .build();
    let state = Rc::new(RefCell::new(load_settings()));

    let filter_switch = MacSwitch::new(state.borrow().filter_sensitive_content);
    {
        let state = state.clone();
        let client = client.clone();
        filter_switch.connect_state_set(move |_, active| {
            let mut s: ClipboardSettings = state.borrow().clone();
            s.filter_sensitive_content = active;
            *state.borrow_mut() = s.clone();
            if let Err(err) = client.update_settings(&s) {
                error!("No se pudo guardar la preferencia del portapapeles: {err:#}");
            }
            glib::Propagation::Proceed
        });
    }
    let sync_switch = MacSwitch::new(state.borrow().sync_primary_selection);
    {
        let state = state.clone();
        let client = client.clone();
        sync_switch.connect_state_set(move |_, active| {
            let mut s: ClipboardSettings = state.borrow().clone();
            s.sync_primary_selection = active;
            *state.borrow_mut() = s.clone();
            if let Err(err) = client.update_settings(&s) {
                error!("No se pudo guardar la preferencia del portapapeles: {err:#}");
            }
            glib::Propagation::Proceed
        });
    }
    let card = malus_de_ui::list::section(
        radius::CARD,
        &[
            malus_de_ui::list::row(
                t("clipboard.filter_sensitive"),
                Some(t("clipboard.filter_sensitive_detail")),
                filter_switch.widget(),
            ),
            malus_de_ui::list::row(
                t("clipboard.sync_primary"),
                Some(t("clipboard.sync_primary_detail")),
                sync_switch.widget(),
            ),
        ],
    );
    page.append(&card);
    page.append(&shelf_page::settings_card());
    page.append(
        &Label::builder()
            .label(t("clipboard.privacy_note"))
            .xalign(0.0)
            .wrap(true)
            .css_classes(["clip-settings-note"])
            .build(),
    );
    page.append(
        &Label::builder()
            .label(t("clipboard.tray_note"))
            .xalign(0.0)
            .wrap(true)
            .css_classes(["clip-settings-note"])
            .build(),
    );
    page
}

fn install_css() {
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
