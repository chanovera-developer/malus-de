//! Armazón de la ventana (diseño de Contraseñas de macOS):
//!
//! ```text
//! ┌ barra lateral (cristal) ┬ lista ───────────────────┬ detalle ─────────────────┐
//! │ ● ● ●            [▯]    │ Todo           (↑↓  +)   │ [🔍 Buscar             ] │
//! │ [Todo] [Llaves]         │ 119 elementos            │                          │
//! │ [Códigos] [Wi-Fi]       │ A  Adobe                 │   Sin elementos          │
//! │ [Seguridad] [Eliminado] │    ana@example.com       │   seleccionados          │
//! │ Grupos compartidos      │ …                        │                          │
//! └─────────────────────────┴──────────────────────────┴──────────────────────────┘
//! ```
//!
//! Con la barra lateral oculta, los semáforos y el botón [▯] pasan a la cabecera de la lista.
//! En la cabecera de la lista, «+» (nueva contraseña) siempre; ordenar (↑↓), solo si la lista
//! tiene dos elementos o más.

use super::glyphs::{self, Glyph};
use super::widgets::{self, Empty, Tile};
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Grid, Label, ListBox, Orientation,
    PackType, PolicyType, Revealer, RevealerTransitionType, ScrolledWindow, SearchEntry, SelectionMode, Stack,
    WindowControls, WindowHandle,
};
use malus_de_common::i18n::t;
use passwords_core::vault::Category;

/// El ancho que esmerila el compositor (`GLASS_SIDEBAR_WIDTH`): ni un píxel más.
pub const SIDEBAR_WIDTH: i32 = malus_de_common::config::GLASS_SIDEBAR_WIDTH;
pub const LIST_WIDTH: i32 = 310;
const SEARCH_WIDTH: i32 = 220;
/// Separación del contenido de la barra lateral con sus bordes: la misma que queda arriba y
/// abajo de la cápsula de 37 px en la cabecera de 53 (`(53 − 37) / 2`), para que el hueco se
/// vea igual por los cuatro lados. La columna del detalle usa la misma (`style.css`).
pub(super) const SIDEBAR_INSET: i32 = 8;

pub struct Shell {
    pub window: ApplicationWindow,
    /// Contenido normal de la ventana (se cambia por la pantalla de bloqueo).
    pub root: gtk4::Widget,
    /// Velo oscuro sobre la ventana mientras hay un modal abierto ([`Shell::set_dimmed`]).
    scrim: Revealer,
    pub sidebar: Revealer,
    /// Semáforos y botón de la barra lateral en la cabecera de la lista (barra oculta).
    pub collapsed_controls: GtkBox,
    pub sidebar_buttons: [Button; 2],
    /// Ordenar (↑↓): visible solo con algo que ordenar (`refresh_list`).
    pub sort_button: gtk4::MenuButton,
    /// Marca de cada orden del menú de ordenar, por su id (`sort_id`).
    pub sort_checks: Vec<(&'static str, gtk4::Image)>,
    pub tiles: Vec<(Category, Tile)>,
    tile_grid: Grid,
    pub share_section: GtkBox,
    pub share_close_slot: GtkBox,
    pub title: Label,
    pub subtitle: Label,
    pub security_banner: gtk4::Overlay,
    /// En Seguridad, mientras «Detectar contraseñas vulneradas» esté apagado.
    pub breach_banner: gtk4::Overlay,
    pub list: ListBox,
    pub list_stack: Stack,
    pub list_empty: Empty,
    pub search: SearchEntry,
    pub detail_stack: Stack,
    /// Botones de la vista abierta, a la izquierda del buscador (Compartir y Olvidar en Wi-Fi).
    pub detail_actions: GtkBox,
    pub detail_holder: GtkBox,
    pub detail_empty: Empty,
    pub toast: Revealer,
    pub toast_label: Label,
}

/// Botón de mostrar/ocultar la barra lateral, igual que los de la barra de herramientas de
/// Branches: cápsula de cristal propia (`GlassPill`, con su brillo Liquid Glass) de 46 × 37
/// (botón de 38 × 29 y 4 px de relleno) y glifo de barra lateral propio (`glyphs::sidebar_toggle`;
/// el `sidebar-show-symbolic` del tema es un chevron) en 18 px, del color del botón.
/// Devuelve la cápsula (para colocarla) y el botón (para conectarlo).
fn sidebar_button() -> (gtk4::Widget, Button) {
    let icon = gtk4::DrawingArea::builder().content_width(20).content_height(18).can_target(false).build();
    icon.set_draw_func(|area, cr, w, h| {
        let c = area.color();
        glyphs::sidebar_toggle(cr, w as f64, h as f64, (c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64));
    });
    let button = Button::builder()
        .child(&icon)
        .tooltip_text(t("passwords.menu_hide_sidebar"))
        .has_frame(false)
        .css_classes(["pw-tool-btn"])
        .valign(Align::Center)
        .build();
    let pill = malus_de_common::glass_pill::GlassPill::new_box();
    pill.add_css_class("pw-tool-pill");
    pill.append(&button);
    (pill.upcast(), button)
}

/// Glifo de Cairo del color del widget (sigue el `color` del CSS, también en `:hover`).
fn glyph_icon(draw: glyphs::DrawGlyph) -> gtk4::DrawingArea {
    let icon = gtk4::DrawingArea::builder().content_width(18).content_height(18).can_target(false).build();
    icon.set_draw_func(move |area, cr, w, h| {
        let c = area.color();
        draw(cr, w as f64, h as f64, (c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64));
    });
    icon
}

/// Botón de ordenar con su menú de órdenes (cada fila activa `app.sort-<id>`) y las marcas.
fn sort_button() -> (gtk4::MenuButton, Vec<(&'static str, gtk4::Image)>) {
    let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();
    col.append(&Label::builder().label(t("passwords.sort_by")).xalign(0.0).css_classes(["pw-menu-title"]).build());
    let pop = gtk4::Popover::builder().has_arrow(false).child(&col).build();
    widgets::squircle_popover(&pop);
    let mut checks = Vec::new();
    for (id, key) in [
        ("title", "passwords.sort_title"),
        ("username", "passwords.sort_username"),
        ("website", "passwords.sort_website"),
        ("created", "passwords.sort_created"),
        ("modified", "passwords.sort_modified"),
    ] {
        let check = gtk4::Image::from_icon_name("object-select-symbolic");
        check.set_opacity(0.0);
        let row = GtkBox::builder().spacing(6).build();
        row.append(&check);
        row.append(&Label::builder().label(t(key)).xalign(0.0).build());
        let b = Button::builder().child(&row).has_frame(false).css_classes(["pw-menu-row"]).build();
        widgets::squircle_button(&b, widgets::ButtonLook::MenuRow, 10, 4);
        row.set_halign(Align::Start);
        b.set_action_name(Some(&format!("app.sort-{id}")));
        let p = pop.clone();
        b.connect_clicked(move |_| p.popdown());
        col.append(&b);
        checks.push((id, check));
    }
    let button = gtk4::MenuButton::builder()
        .child(&glyph_icon(glyphs::sort_arrows))
        .popover(&pop)
        .tooltip_text(t("passwords.sort_by"))
        .valign(Align::Center)
        .visible(false)
        .css_classes(["pw-tool-btn"])
        .build();
    (button, checks)
}

fn controls() -> WindowControls {
    WindowControls::builder().side(PackType::Start).valign(Align::Center).build()
}

pub fn category_label(c: Category) -> &'static str {
    match c {
        Category::All => t("passwords.cat_all"),
        Category::Passkeys => t("passwords.cat_passkeys"),
        Category::Codes => t("passwords.cat_codes"),
        Category::WiFi => t("passwords.cat_wifi"),
        Category::Security => t("passwords.cat_security"),
        Category::Deleted => t("passwords.cat_deleted"),
    }
}

/// Glifo, color del glifo y relleno del mosaico seleccionado (los de macOS).
fn category_style(c: Category) -> (Glyph, u32, u32) {
    match c {
        Category::All => (Glyph::Key, 0x0a84ff, 0x0a84ff),
        Category::Passkeys => (Glyph::PersonKey, 0x34c759, 0x34c759),
        Category::Codes => (Glyph::LockClock, 0xf5c400, 0xe8b800),
        Category::WiFi => (Glyph::Wifi, 0x5ac8fa, 0x4fb8e8),
        Category::Security => (Glyph::Exclamation, 0xff3b30, 0xff3b30),
        Category::Deleted => (Glyph::Trash, 0xff9500, 0xff9500),
    }
}

impl Shell {
    /// Oscurece la ventana detrás de un modal (o la aclara al cerrarlo).
    pub fn set_dimmed(&self, dimmed: bool) {
        self.scrim.set_reveal_child(dimmed);
    }

    pub fn new(app: &gtk4::Application) -> Self {
        malus_de_common::sidebar_window::install_css();
        let window = ApplicationWindow::builder()
            .application(app)
            .title(t("passwords.app_name"))
            .default_width(1040)
            .default_height(660)
            .width_request(640)
            .height_request(420)
            .css_classes(["malus-sidebar-window", "malus-passwords-window"])
            .build();
        window.set_titlebar(Some(&GtkBox::builder().visible(false).build()));

        // ---- Barra lateral ----
        let side = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .hexpand(false)
            .vexpand(true)
            .css_classes(["macos-sidebar", "malus-sw-sidebar", "pw-sidebar"])
            .build();
        side.set_overflow(gtk4::Overflow::Hidden);
        // Ancho fijo pase lo que pase dentro: si un mosaico o la tarjeta piden más, se ajustan
        // ellos; la barra no puede salirse del cristal.
        side.set_layout_manager(Some(super::fixed_width::FixedWidthLayout::new(SIDEBAR_WIDTH)));
        let (side_toggle_pill, side_toggle) = sidebar_button();
        let side_header = GtkBox::builder()
            .spacing(8)
            .margin_start(SIDEBAR_INSET)
            .margin_end(SIDEBAR_INSET)
            .css_classes(["pw-side-header"])
            .build();
        side_header.append(&controls());
        side_header.append(&GtkBox::builder().hexpand(true).build());
        side_header.append(&side_toggle_pill);
        side.append(&WindowHandle::builder().child(&side_header).build());

        let grid = Grid::builder()
            .column_spacing(9)
            .row_spacing(9)
            .column_homogeneous(true)
            .css_classes(["pw-tiles"])
            .build();
        // Se colocan en `layout_tiles`: solo los que tienen algo, en el orden de siempre.
        let mut tiles = Vec::new();
        for category in Category::ALL {
            let (glyph, color, fill) = category_style(category);
            let tile = Tile::new(category_label(category), glyph, glyphs::hex(color), glyphs::hex(fill));
            tiles.push((category, tile));
        }
        // Márgenes y no `padding` en CSS: la hoja común (`.malus-sw-sidebar { padding: 0 }`) va
        // con prioridad de usuario y lo anularía.
        let side_body = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .margin_start(SIDEBAR_INSET)
            .margin_end(SIDEBAR_INSET)
            .margin_bottom(SIDEBAR_INSET)
            .build();
        side_body.append(&grid);
        let share_section = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).css_classes(["pw-share-section"]).build();
        share_section.append(
            &Label::builder().label(t("passwords.shared_groups")).xalign(0.0).css_classes(["pw-side-section-title"]).build(),
        );
        let share_close_slot = GtkBox::builder().orientation(Orientation::Vertical).build();
        share_section.append(&share_close_slot);
        side_body.append(&share_section);
        side.append(
            &ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Never)
                .child(&side_body)
                .vexpand(true)
                .build(),
        );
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
        let (list_toggle_pill, list_toggle) = sidebar_button();
        let collapsed_controls = GtkBox::builder().spacing(10).visible(false).margin_end(8).build();
        collapsed_controls.append(&controls());
        collapsed_controls.append(&list_toggle_pill);
        let titles = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Center).hexpand(true).build();
        let title = Label::builder().xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).css_classes(["pw-list-title"]).build();
        let subtitle = Label::builder().xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).css_classes(["pw-list-subtitle"]).build();
        titles.append(&title);
        titles.append(&subtitle);

        let list_header = GtkBox::builder().spacing(8).css_classes(["pw-list-header"]).build();
        list_header.append(&collapsed_controls);
        list_header.append(&titles);
        let (sort_button, sort_checks) = sort_button();
        let add_button = Button::builder()
            .child(&glyph_icon(glyphs::plus))
            .action_name("app.new")
            .tooltip_text(t("passwords.menu_new"))
            .has_frame(false)
            .valign(Align::Center)
            .css_classes(["pw-tool-btn"])
            .build();
        // Cápsula de cristal como la del botón de la barra lateral (`GlassPill`, 37 px de alto);
        // con ordenar oculto se queda solo con «+».
        let list_actions = malus_de_common::glass_pill::GlassPill::new_box();
        list_actions.add_css_class("pw-tool-pill");
        list_actions.set_valign(Align::Center);
        list_actions.append(&sort_button);
        list_actions.append(&add_button);
        list_header.append(&list_actions);

        let security_box = GtkBox::builder().css_classes(["pw-banner"]).build();
        security_box.append(
            &Label::builder().label(t("passwords.security_banner")).xalign(0.0).wrap(true).hexpand(true).css_classes(["pw-banner-text"]).build(),
        );

        let breach_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(8)
            .css_classes(["pw-banner"])
            .build();
        breach_box.append(
            &Label::builder().label(t("passwords.breach_banner_title")).xalign(0.0).wrap(true).css_classes(["pw-banner-title"]).build(),
        );
        breach_box.append(
            &Label::builder().label(t("passwords.breach_banner_body")).xalign(0.0).wrap(true).css_classes(["pw-banner-text"]).build(),
        );
        breach_box.append(
            &gtk4::Button::builder()
                .label(t("passwords.breach_enable"))
                .halign(Align::Start)
                .action_name("app.detect-breaches")
                .css_classes(["pw-pill-button"])
                .build(),
        );

        // Avisos en tarjeta squircle, con el margen por fuera del fondo.
        let banner = |content: &GtkBox| {
            let b = widgets::squircle_card(content, 12.0, 0.045, 0.0);
            b.set_margin_start(12);
            b.set_margin_end(12);
            b.set_margin_top(6);
            b.set_margin_bottom(14);
            b.set_visible(false);
            b
        };
        let security_banner = banner(&security_box);
        let breach_banner = banner(&breach_box);

        let list = ListBox::builder().selection_mode(SelectionMode::Single).css_classes(["pw-list"]).build();
        let list_scroll = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).build();
        let list_col_inner = GtkBox::builder().orientation(Orientation::Vertical).build();
        list_col_inner.append(&breach_banner);
        list_col_inner.append(&security_banner);
        list_col_inner.append(&list);
        list_scroll.set_child(Some(&list_col_inner));
        let list_empty = widgets::empty_state(false);
        let list_stack = Stack::builder().vexpand(true).build();
        list_stack.add_named(&list_scroll, Some("list"));
        list_stack.add_named(&list_empty.root, Some("empty"));

        let list_col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .width_request(LIST_WIDTH)
            .css_classes(["pw-list-column"])
            .build();
        list_col.append(&WindowHandle::builder().child(&list_header).build());
        list_col.append(&list_stack);

        // ---- Detalle ----
        let search = SearchEntry::builder()
            .placeholder_text(t("passwords.search"))
            .width_request(SEARCH_WIDTH)
            .valign(Align::Center)
            .css_classes(["pw-search"])
            .build();
        // El alto (37 px, el de la cápsula del botón de la barra lateral) va en CSS
        // (`entry.pw-search`). Antes un `SizeGroup` igualaba el campo *con* sus márgenes del
        // anillo de foco, y el campo visible quedaba 6 px más bajo que la cápsula.
        let search_field = widgets::squircle_field(&search, None);
        search_field.set_hexpand(true);
        search_field.set_halign(Align::End);
        let detail_header = GtkBox::builder().spacing(8).css_classes(["pw-detail-header"]).build();
        let detail_actions = GtkBox::builder().spacing(8).valign(Align::Center).build();
        detail_header.append(&detail_actions);
        detail_header.append(&search_field);
        let detail_empty = widgets::empty_state(true);
        let detail_holder = GtkBox::builder().orientation(Orientation::Vertical).build();
        let detail_stack = Stack::builder()
            .hexpand(true)
            .vexpand(true)
            .transition_type(gtk4::StackTransitionType::Crossfade)
            .transition_duration(120)
            .build();
        detail_stack.add_named(&detail_empty.root, Some("none"));
        detail_stack.add_named(
            &ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).child(&detail_holder).build(),
            Some("item"),
        );
        let detail_col = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).css_classes(["pw-detail-column"]).build();
        detail_col.append(&WindowHandle::builder().child(&detail_header).build());
        detail_col.append(&detail_stack);

        let content = GtkBox::builder().orientation(Orientation::Horizontal).hexpand(true).css_classes(["pw-content"]).build();
        content.append(&list_col);
        content.append(&gtk4::Separator::builder().orientation(Orientation::Vertical).css_classes(["pw-col-sep"]).build());
        content.append(&detail_col);

        let row = GtkBox::builder().orientation(Orientation::Horizontal).build();
        row.append(&sidebar);
        row.append(&content);

        // Aviso breve («Copiado») sobre el contenido.
        let toast_label = Label::builder().css_classes(["pw-toast-label"]).build();
        let toast = Revealer::builder()
            .transition_type(RevealerTransitionType::Crossfade)
            .transition_duration(160)
            .halign(Align::Center)
            .valign(Align::End)
            .margin_bottom(18)
            .can_target(false)
            .child(&GtkBox::builder().css_classes(["pw-toast"]).build())
            .build();
        if let Some(b) = toast.child().and_downcast::<GtkBox>() {
            b.append(&toast_label);
        }
        let scrim = Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::Crossfade)
            .transition_duration(150)
            .can_target(false)
            .child(&GtkBox::builder().hexpand(true).vexpand(true).css_classes(["pw-scrim"]).build())
            .build();
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&row));
        overlay.add_overlay(&toast);
        overlay.add_overlay(&scrim);
        window.set_child(Some(&overlay));

        Self {
            window,
            root: overlay.upcast(),
            scrim,
            sidebar,
            collapsed_controls,
            sidebar_buttons: [side_toggle, list_toggle],
            sort_button,
            sort_checks,
            tiles,
            tile_grid: grid,
            share_section,
            share_close_slot,
            title,
            subtitle,
            security_banner,
            breach_banner,
            list,
            list_stack,
            list_empty,
            search,
            detail_stack,
            detail_actions,
            detail_holder,
            detail_empty,
            toast,
            toast_label,
        }
    }

    /// Recoloca los mosaicos visibles de dos en dos, sin huecos de los ocultos; si sobra uno,
    /// ocupa toda la fila.
    pub fn layout_tiles(&self, show: impl Fn(Category) -> bool) {
        let wanted: Vec<bool> = self.tiles.iter().map(|(c, _)| show(*c)).collect();
        let placed: Vec<bool> = self.tiles.iter().map(|(_, t)| t.root.parent().is_some()).collect();
        if wanted == placed {
            return;
        }
        for (_, tile) in &self.tiles {
            if tile.root.parent().is_some() {
                self.tile_grid.remove(&tile.root);
            }
        }
        let visible: Vec<&Tile> = self.tiles.iter().zip(&wanted).filter(|(_, w)| **w).map(|((_, t), _)| t).collect();
        let n = visible.len();
        for (i, tile) in visible.into_iter().enumerate() {
            // El que queda solo en la última fila ocupa todo el ancho.
            let span = if i + 1 == n && n % 2 == 1 { 2 } else { 1 };
            self.tile_grid.attach(&tile.root, (i % 2) as i32, (i / 2) as i32, span, 1);
        }
    }

    pub fn sidebar_visible(&self) -> bool {
        self.sidebar.reveals_child()
    }

    pub fn set_sidebar_visible(&self, visible: bool) {
        if visible {
            self.sidebar.set_visible(true);
        } else if !self.sidebar.is_mapped() {
            // Sin ventana visible no hay animación que esperar.
            self.sidebar.set_visible(false);
        }
        self.sidebar.set_reveal_child(visible);
        self.collapsed_controls.set_visible(!visible);
        let tip = if visible { t("passwords.menu_hide_sidebar") } else { t("passwords.menu_show_sidebar") };
        for b in &self.sidebar_buttons {
            b.set_tooltip_text(Some(tip));
        }
    }
}
