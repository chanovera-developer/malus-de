//! Ventana «Información del sistema» (Ajustes > General > Información > Reporte del sistema…).
//!
//! Barra lateral con los grupos Hardware, Red y Software y sus secciones. Cada sección se
//! recopila en segundo plano la primera vez que se abre (Ctrl+R la vuelve a recopilar) a partir
//! de `/sys`, `/proc` y de herramientas del sistema (`lspci`, `lsblk`, `nmcli`…).

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Grid, Image, Label, Orientation, Spinner};
use malus_de_common::i18n::{t, tf};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

/// Bloque de contenido de una sección.
#[derive(Debug, Clone)]
enum Block {
    /// Título en negrita («Resumen del hardware:»).
    Heading(String),
    /// Subtítulo en negrita, sangrado (nombre de un dispositivo).
    Sub(String),
    /// Pares clave/valor; el número es la sangría (0, 1 o 2).
    Kv(u8, Vec<(String, String)>),
    /// Tabla con cabecera.
    Table(Vec<String>, Vec<Vec<String>>),
    /// Pares clave/valor anidados en una sola rejilla (`(nivel, clave, valor)`); una clave
    /// sin valor abre un apartado («IPv4:», «Unidad física:») cuyas filas van más sangradas.
    Tree(Vec<(u8, String, String)>),
    /// Texto monoespaciado (registros).
    Mono(String),
    /// Tabla ordenable con una fila elegida y su detalle debajo, separados por un divisor
    /// (Almacenamiento, como en macOS). Ocupa toda la página.
    MasterDetail(MasterDetail),
}

#[derive(Debug, Clone)]
struct MasterDetail {
    headers: Vec<String>,
    rows: Vec<MasterRow>,
    /// Orden inicial: (columna, ascendente).
    sort: (usize, bool),
}

#[derive(Debug, Clone)]
struct MasterRow {
    /// Nombre de la fila: título del detalle y último tramo de la ruta del pie.
    title: String,
    cells: Vec<String>,
    /// Clave de orden de cada columna (los tamaños se ordenan por bytes, no por texto).
    keys: Vec<SortKey>,
    detail: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum SortKey {
    Num(u64),
    Text(String),
}

/// Orden de las filas según la columna y el sentido elegidos (estable).
fn sorted_rows(rows: &[MasterRow], column: usize, ascending: bool) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..rows.len()).collect();
    idx.sort_by(|&a, &b| {
        let o = rows[a].keys.get(column).cmp(&rows[b].keys.get(column));
        if ascending {
            o
        } else {
            o.reverse()
        }
    });
    idx
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Section {
    Hardware,
    Power,
    Storage,
    Audio,
    Bluetooth,
    Camera,
    Input,
    Ethernet,
    Graphics,
    Memory,
    Nvme,
    Pci,
    Cpu,
    Sata,
    Thunderbolt,
    Usb,
    Network,
    Firewall,
    Volumes,
    Wifi,
    Software,
    Apps,
    Developer,
    Startup,
    Locale,
    Installs,
    Modules,
    Logs,
    Fonts,
    Virtualization,
}

/// Grupos de la barra lateral: sección de resumen, título, icono del resumen y secciones
/// (sección, título, icono).
type GroupItems = &'static [(Section, &'static str, &'static str)];
const GROUPS: &[(Section, &str, &str, GroupItems)] = &[
    (
        Section::Hardware,
        "system_report.group_hardware",
        "computer-symbolic",
        &[
            (Section::Power, "system_report.hw_power", "battery-full-symbolic"),
            (Section::Storage, "system_report.hw_storage", "drive-harddisk-symbolic"),
            (Section::Audio, "system_report.hw_audio", "audio-card-symbolic"),
            (Section::Bluetooth, "system_report.hw_bluetooth", "bluetooth-active-symbolic"),
            (Section::Camera, "system_report.hw_camera", "camera-web-symbolic"),
            (Section::Input, "system_report.hw_input", "input-keyboard-symbolic"),
            (Section::Ethernet, "system_report.hw_ethernet", "network-wired-symbolic"),
            (Section::Graphics, "system_report.hw_graphics", "video-display-symbolic"),
            (Section::Memory, "system_report.hw_memory", "media-flash-symbolic"),
            (Section::Nvme, "system_report.hw_nvme", "drive-harddisk-solidstate-symbolic"),
            (Section::Pci, "system_report.hw_pci", "applications-engineering-symbolic"),
            (Section::Cpu, "system_report.hw_cpu", "computer-chip-symbolic"),
            (Section::Sata, "system_report.hw_sata", "drive-harddisk-symbolic"),
            (Section::Thunderbolt, "system_report.hw_thunderbolt", "thunderbolt-symbolic"),
            (Section::Usb, "system_report.hw_usb", "media-removable-symbolic"),
        ],
    ),
    (
        Section::Network,
        "system_report.group_network",
        "network-workgroup-symbolic",
        &[
            (Section::Firewall, "system_report.net_firewall", "security-high-symbolic"),
            (Section::Volumes, "system_report.net_volumes", "folder-remote-symbolic"),
            (Section::Wifi, "system_report.net_wifi", "network-wireless-symbolic"),
        ],
    ),
    (
        Section::Software,
        "system_report.group_software",
        "preferences-system-symbolic",
        &[
            (Section::Apps, "system_report.sw_apps", "view-app-grid-symbolic"),
            (Section::Developer, "system_report.sw_developer", "utilities-terminal-symbolic"),
            (Section::Startup, "system_report.sw_startup", "system-run-symbolic"),
            (Section::Locale, "system_report.sw_locale", "preferences-desktop-locale-symbolic"),
            (Section::Installs, "system_report.sw_installs", "system-software-install-symbolic"),
            (Section::Modules, "system_report.sw_modules", "application-x-addon-symbolic"),
            (Section::Logs, "system_report.sw_logs", "text-x-generic-symbolic"),
            (Section::Fonts, "system_report.sw_fonts", "font-x-generic-symbolic"),
            (Section::Virtualization, "system_report.sw_virtualization", "emblem-system-symbolic"),
        ],
    ),
];

/// Ruta legible de la sección («Hardware › USB»).
fn breadcrumb(section: Section) -> Vec<&'static str> {
    for (group, gkey, _, items) in GROUPS {
        if *group == section {
            return vec![t(gkey)];
        }
        if let Some((_, ikey, _)) = items.iter().find(|(s, _, _)| *s == section) {
            return vec![t(gkey), t(ikey)];
        }
    }
    Vec::new()
}

thread_local! {
    static REPORT_WINDOW: RefCell<Option<glib::WeakRef<gtk4::Window>>> = const { RefCell::new(None) };
}

/// Panel de `--panel` que abre esta ventana en lugar de Ajustes.
pub const SYSTEM_REPORT_PANEL_ID: &str = "system-report";

/// Abre la ventana (o la trae al frente si ya está abierta).
pub fn open_system_report(app: &gtk4::Application) {
    if let Some(win) = REPORT_WINDOW.with(|w| w.borrow().as_ref().and_then(|w| w.upgrade())) {
        crate::bring_to_front(win.upcast_ref());
        return;
    }
    let win = build_window(app);
    REPORT_WINDOW.with(|w| *w.borrow_mut() = Some(win.downgrade()));
    // Al cerrarla se olvida: la próxima vez se construye una nueva en vez de
    // «presentar» una ventana ya destruida (la ventana fantasma).
    win.connect_close_request(|_| {
        REPORT_WINDOW.with(|w| *w.borrow_mut() = None);
        glib::Propagation::Proceed
    });
    win.present();
}

struct ReportUi {
    content: GtkBox,
    footer_path: Label,
    /// Ruta del pie hasta la sección; la tabla de Almacenamiento le añade el volumen elegido.
    footer_base: String,
    cache: HashMap<Section, Vec<Block>>,
    current: Section,
    /// Recopilación en curso: evita pintar una respuesta que ya no corresponde.
    generation: u64,
}

fn build_window(app: &gtk4::Application) -> gtk4::Window {
    use malus_de_ui::sidebar_window::{SidebarWindow, SidebarWindowSpec};

    let win = SidebarWindow::new(
        app,
        &SidebarWindowSpec {
            title: t("system_report.window_title").to_string(),
            width: 1000,
            height: 760,
            navigation: false,
            search_placeholder: None,
            ..Default::default()
        },
    );
    win.window().add_css_class("system-report-window");

    let ids: Rc<HashMap<String, Section>> = Rc::new(
        GROUPS
            .iter()
            .flat_map(|(group, _, _, items)| std::iter::once(*group).chain(items.iter().map(|(s, _, _)| *s)))
            .map(|s| (format!("{s:?}"), s))
            .collect(),
    );
    for (group, gkey, gicon, items) in GROUPS {
        let g = win.add_group(t(gkey));
        win.add_row(Some(g), &format!("{group:?}"), gicon, t("system_report.summary_item"));
        win.set_row_keywords(&format!("{group:?}"), t(gkey));
        for (section, ikey, icon) in items.iter() {
            win.add_row(Some(g), &format!("{section:?}"), icon, t(ikey));
        }
    }

    // Una sola página que se rehace con cada sección.
    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .css_classes(["system-report-content"])
        .build();
    win.add_page("report", &SidebarWindow::scrolled_page(&content));

    let footer = GtkBox::builder().orientation(Orientation::Horizontal).spacing(6).build();
    footer.append(&Image::builder().icon_name("computer-symbolic").pixel_size(14).build());
    let footer_path = Label::builder().xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build();
    footer.append(&footer_path);
    win.set_footer(&footer);

    let ui = Rc::new(RefCell::new(ReportUi {
        content,
        footer_path,
        footer_base: String::new(),
        cache: HashMap::new(),
        current: Section::Hardware,
        generation: 0,
    }));
    {
        let ui = ui.clone();
        let win_c = win.clone();
        let model = model_display_name();
        win.connect_selected(move |id| {
            let Some(section) = ids.get(id).copied() else { return };
            // Título: el equipo; subtítulo: la sección.
            win_c.set_title(&model);
            win_c.set_subtitle(Some(&breadcrumb(section).join(" › ")));
            show_section(&ui, section, false);
        });
    }
    win.select(&format!("{:?}", Section::Hardware));

    // Ctrl+R vuelve a recopilar la sección; Ctrl+W o Escape cierran.
    let window: gtk4::Window = win.window().clone().upcast();
    let keys = gtk4::EventControllerKey::new();
    {
        let ui = ui.clone();
        let win_w = window.downgrade();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let ctrl = mods.contains(gtk4::gdk::ModifierType::CONTROL_MASK);
            if ctrl && matches!(key, gtk4::gdk::Key::r | gtk4::gdk::Key::R) {
                let current = ui.borrow().current;
                show_section(&ui, current, true);
                return glib::Propagation::Stop;
            }
            if (ctrl && matches!(key, gtk4::gdk::Key::w | gtk4::gdk::Key::W))
                || key == gtk4::gdk::Key::Escape
            {
                if let Some(w) = win_w.upgrade() {
                    w.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    window.add_controller(keys);
    window
}

fn show_section(ui: &Rc<RefCell<ReportUi>>, section: Section, force: bool) {
    let (content, generation) = {
        let mut u = ui.borrow_mut();
        u.current = section;
        u.generation += 1;
        let mut path = vec![computer_name()];
        path.extend(breadcrumb(section).into_iter().map(str::to_string));
        u.footer_base = path.join("  ›  ");
        u.footer_path.set_label(&u.footer_base);
        if force {
            u.cache.remove(&section);
        }
        if let Some(blocks) = u.cache.get(&section) {
            render_blocks(&u.content, blocks, Some((&u.footer_path, &u.footer_base)));
            return;
        }
        (u.content.clone(), u.generation)
    };
    clear(&content);
    set_flush(&content, false);
    let loading = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::Center)
        .margin_top(40)
        .build();
    let spinner = Spinner::new();
    spinner.start();
    loading.append(&spinner);
    loading.append(&Label::builder().label(t("system_report.loading")).css_classes(["dim-label"]).build());
    content.append(&loading);

    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let blocks = gtk4::gio::spawn_blocking(move || collect(section))
            .await
            .unwrap_or_default();
        let mut u = ui.borrow_mut();
        u.cache.insert(section, blocks.clone());
        if u.generation == generation {
            render_blocks(&u.content, &blocks, Some((&u.footer_path, &u.footer_base)));
        }
    });
}

fn clear(container: &GtkBox) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// Página a sangre (sin relleno) que ocupa todo el alto: la de la tabla con detalle.
fn set_flush(content: &GtkBox, flush: bool) {
    if flush {
        content.add_css_class("system-report-flush");
    } else {
        content.remove_css_class("system-report-flush");
    }
    content.set_vexpand(flush);
}

/// `footer`: etiqueta del pie y su ruta base, para añadir la fila elegida de una tabla.
fn render_blocks(content: &GtkBox, blocks: &[Block], footer: Option<(&Label, &str)>) {
    clear(content);
    set_flush(content, blocks.iter().any(|b| matches!(b, Block::MasterDetail(_))));
    if blocks.is_empty() {
        content.append(
            &Label::builder()
                .label(t("system_report.none_found"))
                .css_classes(["dim-label"])
                .xalign(0.0)
                .build(),
        );
        return;
    }
    for block in blocks {
        match block {
            Block::MasterDetail(md) => {
                let footer = footer.map(|(l, base)| (l.clone(), base.to_string()));
                content.append(&master_detail(md, footer));
            }
            Block::Heading(text) => content.append(
                &Label::builder()
                    .label(text)
                    .css_classes(["system-report-heading"])
                    .xalign(0.0)
                    .selectable(true)
                    .build(),
            ),
            Block::Sub(text) => content.append(
                &Label::builder()
                    .label(text)
                    .css_classes(["system-report-heading"])
                    .xalign(0.0)
                    .margin_start(14)
                    .selectable(true)
                    .build(),
            ),
            Block::Mono(text) => content.append(
                &Label::builder()
                    .label(text)
                    .css_classes(["system-report-mono"])
                    .xalign(0.0)
                    .wrap(true)
                    .wrap_mode(gtk4::pango::WrapMode::WordChar)
                    .selectable(true)
                    .build(),
            ),
            Block::Kv(indent, rows) => {
                let grid = Grid::builder()
                    .column_spacing(18)
                    .row_spacing(2)
                    .margin_start(12 + *indent as i32 * 22)
                    .build();
                for (i, (k, v)) in rows.iter().enumerate() {
                    grid.attach(
                        &Label::builder().label(k).xalign(0.0).valign(Align::Start).build(),
                        0,
                        i as i32,
                        1,
                        1,
                    );
                    grid.attach(
                        &Label::builder()
                            .label(v)
                            .xalign(0.0)
                            .selectable(true)
                            .wrap(true)
                            .wrap_mode(gtk4::pango::WrapMode::WordChar)
                            .max_width_chars(70)
                            .build(),
                        1,
                        i as i32,
                        1,
                        1,
                    );
                }
                content.append(&grid);
            }
            Block::Tree(rows) => {
                let grid = Grid::builder().column_spacing(18).row_spacing(2).margin_start(12).build();
                for (i, (level, k, v)) in rows.iter().enumerate() {
                    let key = Label::builder()
                        .label(k)
                        .xalign(0.0)
                        .valign(Align::Start)
                        .margin_start(*level as i32 * 22)
                        .build();
                    grid.attach(&key, 0, i as i32, 1, 1);
                    if !v.is_empty() {
                        grid.attach(
                            &Label::builder()
                                .label(v)
                                .xalign(0.0)
                                .selectable(true)
                                .wrap(true)
                                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                                .max_width_chars(70)
                                .build(),
                            1,
                            i as i32,
                            1,
                            1,
                        );
                    }
                }
                content.append(&grid);
            }
            Block::Table(headers, rows) => {
                let grid = Grid::builder()
                    .column_spacing(24)
                    .row_spacing(0)
                    .css_classes(["system-report-table"])
                    .build();
                for (c, h) in headers.iter().enumerate() {
                    grid.attach(
                        &Label::builder()
                            .label(h)
                            .xalign(0.0)
                            .css_classes(["system-report-th"])
                            .build(),
                        c as i32,
                        0,
                        1,
                        1,
                    );
                }
                for (r, row) in rows.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        let mut classes = vec!["system-report-td"];
                        if r % 2 == 1 {
                            classes.push("system-report-td-alt");
                        }
                        grid.attach(
                            &Label::builder()
                                .label(cell)
                                .xalign(0.0)
                                .selectable(true)
                                .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                                .max_width_chars(if c == 0 { 40 } else { 60 })
                                .css_classes(classes)
                                .build(),
                            c as i32,
                            r as i32 + 1,
                            1,
                            1,
                        );
                    }
                }
                content.append(&grid);
            }
        }
    }
}

/// Ancho de cada columna de una tabla con detalle: el texto más ancho de la columna (o de su
/// cabecera, con la flecha del orden) medido con Pango, con un tope para que una columna no
/// se coma la ventana. Se mide una vez y lo comparten la cabecera y las celdas: con miles de
/// filas (Instalaciones) un `SizeGroup` crecería con el cuadrado de las filas.
fn column_widths(md: &MasterDetail) -> Vec<i32> {
    // El contexto de Pango de un widget usa la fuente de la interfaz; se ajusta el tamaño
    // a los 11,5 px de las celdas (`.system-report-content label`).
    let layout = Label::new(None).create_pango_layout(None);
    let mut font = layout
        .context()
        .font_description()
        .unwrap_or_else(gtk4::pango::FontDescription::new);
    font.set_absolute_size(11.5 * gtk4::pango::SCALE as f64);
    let measure = |text: &str, bold: bool| -> i32 {
        let mut f = font.clone();
        if bold {
            f.set_weight(gtk4::pango::Weight::Semibold);
        }
        layout.set_font_description(Some(&f));
        layout.set_text(text);
        layout.pixel_size().0
    };
    let columns = md.headers.len();
    (0..columns)
        .map(|c| {
            // Relleno de 8 px a cada lado; la cabecera suma la flecha y su separación.
            let header = measure(&md.headers[c], true) + 16 + 20;
            let cells = md
                .rows
                .iter()
                .filter_map(|r| r.cells.get(c))
                .map(|v| measure(v.lines().next().unwrap_or(""), false) + 16)
                .max()
                .unwrap_or(0);
            let cap = if c == 0 { 340 } else { 240 };
            header.max(cells.min(cap)).max(48)
        })
        .collect()
}

/// Tabla con cabeceras que ordenan (un clic: ascendente; otro: descendente), franjas
/// alternas hasta el final y, debajo de un divisor, el detalle de la fila elegida.
fn master_detail(md: &MasterDetail, footer: Option<(Label, String)>) -> gtk4::Widget {
    use gtk4::{ListBox, Paned, ScrolledWindow, SelectionMode};

    let rows = Rc::new(md.rows.clone());
    let columns = md.headers.len();
    let last = columns.saturating_sub(1);
    let widths = Rc::new(column_widths(md));

    // Cabecera: un botón por columna, con la flecha del orden en la activa.
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["system-report-md-header"])
        .build();
    let mut arrows = Vec::new();
    let mut header_buttons = Vec::new();
    for (c, h) in md.headers.iter().enumerate() {
        let inner = GtkBox::builder().orientation(Orientation::Horizontal).spacing(6).build();
        inner.append(
            &Label::builder()
                .label(h)
                .xalign(0.0)
                .hexpand(true)
                .max_width_chars(1)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build(),
        );
        let arrow = Label::builder().css_classes(["system-report-md-arrow"]).build();
        inner.append(&arrow);
        let btn = gtk4::Button::builder()
            .child(&inner)
            .has_frame(false)
            .hexpand(c == last)
            .width_request(widths[c])
            .css_classes(["system-report-md-col"])
            .build();
        header.append(&btn);
        arrows.push(arrow);
        header_buttons.push(btn);
    }

    let list = ListBox::builder()
        .selection_mode(SelectionMode::Single)
        .css_classes(["system-report-md-list"])
        .vexpand(true)
        .build();
    let list_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let top = GtkBox::builder().orientation(Orientation::Vertical).build();
    top.append(&header);
    top.append(&list_scroll);

    let detail = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .css_classes(["system-report-content", "system-report-md-detail"])
        .build();
    let detail_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vexpand(true)
        .child(&detail)
        .build();

    let paned = Paned::builder()
        .orientation(Orientation::Vertical)
        .wide_handle(true)
        .start_child(&top)
        .end_child(&detail_scroll)
        .resize_start_child(false)
        .shrink_start_child(false)
        .shrink_end_child(false)
        .position(230)
        .vexpand(true)
        .hexpand(true)
        .css_classes(["system-report-md"])
        .build();

    // Fila mostrada en cada posición de la lista (cambia al ordenar).
    let order: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
    let sort = Rc::new(std::cell::Cell::new((md.sort.0.min(last), md.sort.1)));

    {
        let rows = rows.clone();
        let order = order.clone();
        let detail = detail.clone();
        list.connect_row_selected(move |_, row| {
            let Some(i) = row.and_then(|r| order.borrow().get(r.index().max(0) as usize).copied()) else {
                return;
            };
            let Some(r) = rows.get(i) else { return };
            render_blocks(&detail, &r.detail, None);
            if let Some((label, base)) = &footer {
                label.set_label(&format!("{base}  ›  {}", r.title));
            }
        });
    }

    let populate: Rc<dyn Fn()> = {
        let rows = rows.clone();
        let order = order.clone();
        let sort = sort.clone();
        let list = list.clone();
        Rc::new(move || {
            let (column, ascending) = sort.get();
            for (c, arrow) in arrows.iter().enumerate() {
                arrow.set_label(match (c == column, ascending) {
                    (false, _) => "",
                    (true, true) => "⌃",
                    (true, false) => "⌄",
                });
            }
            // Conserva la fila elegida al reordenar.
            let selected = list
                .selected_row()
                .and_then(|r| order.borrow().get(r.index().max(0) as usize).copied());
            let next = sorted_rows(&rows, column, ascending);
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            *order.borrow_mut() = next.clone();
            for &i in &next {
                let line = GtkBox::builder().orientation(Orientation::Horizontal).build();
                for (c, cell) in rows[i].cells.iter().enumerate().take(columns) {
                    // Primera línea del texto: las filas miden siempre 22 px.
                    let text = cell.lines().next().unwrap_or("");
                    let label = Label::builder()
                        .label(text)
                        .tooltip_text(cell.as_str())
                        .xalign(0.0)
                        .hexpand(c == last)
                        .width_request(widths[c])
                        .max_width_chars(1)
                        .ellipsize(gtk4::pango::EllipsizeMode::End)
                        .css_classes(["system-report-md-cell"])
                        .build();
                    line.append(&label);
                }
                list.append(&line);
            }
            let pos = selected.and_then(|s| next.iter().position(|&i| i == s)).unwrap_or(0);
            if let Some(row) = list.row_at_index(pos as i32) {
                list.select_row(Some(&row));
            }
        })
    };
    for (c, btn) in header_buttons.iter().enumerate() {
        let sort = sort.clone();
        let populate = populate.clone();
        btn.connect_clicked(move |_| {
            let (column, ascending) = sort.get();
            sort.set((c, if column == c { !ascending } else { true }));
            populate();
        });
    }
    populate();
    paned.upcast()
}

// ============================================================================
// Recopilación (en un hilo aparte)
// ============================================================================

fn collect(section: Section) -> Vec<Block> {
    match section {
        Section::Hardware => hardware_summary(),
        Section::Power => power(),
        Section::Storage => storage(),
        Section::Audio => audio(),
        Section::Bluetooth => bluetooth(),
        Section::Camera => camera(),
        Section::Input => input_devices(),
        Section::Ethernet => ethernet(),
        Section::Graphics => graphics(),
        Section::Memory => memory(),
        Section::Nvme => nvme(),
        Section::Pci => pci(),
        Section::Cpu => cpu(),
        Section::Sata => sata(),
        Section::Thunderbolt => thunderbolt(),
        Section::Usb => usb(),
        Section::Network => network_summary(),
        Section::Firewall => firewall(),
        Section::Volumes => network_volumes(),
        Section::Wifi => wifi(),
        Section::Software => software_summary(),
        Section::Apps => apps(),
        Section::Developer => developer(),
        Section::Startup => startup_items(),
        Section::Locale => locale(),
        Section::Installs => installs(),
        Section::Modules => kernel_modules(),
        Section::Logs => logs(),
        Section::Fonts => fonts(),
        Section::Virtualization => virtualization(),
    }
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Ejecuta una orden con un límite de 5 s; `None` si no existe o falla.
fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("timeout")
        .arg("5")
        .arg(cmd)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .or_else(|_| Command::new(cmd).args(args).env("LC_ALL", "C").output())
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).to_string();
    (!s.trim().is_empty()).then_some(s)
}

/// Como [`run`], pero devuelve la salida aunque el código de salida no sea 0: `rpm -qf`
/// termina con 1 en cuanto uno de los archivos no es de ningún paquete.
fn run_any_status(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("timeout")
        .arg("5")
        .arg(cmd)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .or_else(|_| Command::new(cmd).args(args).env("LC_ALL", "C").output())
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).to_string();
    (!s.trim().is_empty()).then_some(s)
}

fn kv(key: &str, value: impl Into<String>) -> (String, String) {
    (t(key).to_string(), value.into())
}

/// Filas de un nivel de [`Block::Tree`].
fn tree_level(level: u8, rows: Vec<(String, String)>) -> Vec<(u8, String, String)> {
    rows.into_iter().map(|(k, v)| (level, k, v)).collect()
}

fn yes_no(v: bool) -> String {
    t(if v { "system_report.v_yes" } else { "system_report.v_no" }).to_string()
}

fn on_off(v: bool) -> String {
    t(if v { "system_report.v_enabled" } else { "system_report.v_disabled" }).to_string()
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1000.0 && unit < UNITS.len() - 1 {
        v /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.2} {}", UNITS[unit]).replace(".00 ", " ")
    }
}

fn dmi(field: &str) -> Option<String> {
    read(format!("/sys/class/dmi/id/{field}")).filter(|v| !is_placeholder(v))
}

/// Textos de relleno que dejan algunos fabricantes en la DMI.
fn is_placeholder(v: &str) -> bool {
    let l = v.to_ascii_lowercase();
    l.is_empty()
        || l.contains("to be filled")
        || l.contains("system product name")
        || l.contains("system version")
        || l.contains("system manufacturer")
        || l.contains("default string")
        || l == "not applicable"
        || l == "none"
        || l == "0"
}

/// Nombre del equipo para el título: el modelo, o la placa base si el modelo es de relleno.
fn model_display_name() -> String {
    if let Some(name) = dmi("product_name") {
        return name;
    }
    match (dmi("sys_vendor").or_else(|| dmi("board_vendor")), dmi("board_name")) {
        (Some(v), Some(b)) => format!("{v} {b}"),
        (None, Some(b)) => b,
        _ => hostname(),
    }
}

fn hostname() -> String {
    read("/etc/hostname")
        .or_else(|| read("/proc/sys/kernel/hostname"))
        .unwrap_or_else(|| "localhost".to_string())
}

/// Nombre del equipo (el «bonito» de `hostnamectl` si lo hay).
fn computer_name() -> String {
    read("/etc/machine-info")
        .and_then(|raw| {
            raw.lines().find_map(|l| {
                l.strip_prefix("PRETTY_HOSTNAME=")
                    .map(|v| v.trim_matches('"').to_string())
            })
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(hostname)
}

fn cpu_info() -> (String, usize, usize, Vec<String>) {
    let raw = read("/proc/cpuinfo").unwrap_or_default();
    let mut model = String::new();
    let mut threads = 0;
    let mut cores = BTreeSet::new();
    let mut flags = Vec::new();
    let mut phys = String::new();
    for line in raw.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "model name" | "Model" if model.is_empty() => model = v.to_string(),
            "processor" => threads += 1,
            "physical id" => phys = v.to_string(),
            "core id" => {
                cores.insert((phys.clone(), v.to_string()));
            }
            "flags" | "Features" if flags.is_empty() => {
                flags = v.split_whitespace().map(str::to_string).collect()
            }
            _ => {}
        }
    }
    let threads = threads.max(1);
    let cores = if cores.is_empty() { threads } else { cores.len() };
    (model, cores, threads, flags)
}

fn mem_total_bytes() -> Option<u64> {
    meminfo().get("MemTotal").copied()
}

fn meminfo() -> HashMap<String, u64> {
    read("/proc/meminfo")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            let kb: u64 = v.trim().trim_end_matches("kB").trim().parse().ok()?;
            Some((k.to_string(), kb * 1024))
        })
        .collect()
}

/// Memoria instalada aproximada: la visible (`MemTotal`) es menor por lo que reservan el
/// firmware y la GPU integrada, así que se sube al tamaño comercial siguiente.
fn memory_label(bytes: u64) -> String {
    const SIZES: [u64; 14] = [1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128];
    let gib = bytes as f64 / 1024f64.powi(3);
    let installed = SIZES
        .iter()
        .copied()
        .find(|s| *s as f64 >= gib)
        .unwrap_or_else(|| gib.ceil() as u64);
    format!("{installed} GB")
}

fn boot_mode() -> String {
    t(if Path::new("/sys/firmware/efi").exists() {
        "system_report.v_uefi"
    } else {
        "system_report.v_legacy"
    })
    .to_string()
}

fn secure_boot() -> String {
    let Ok(dir) = fs::read_dir("/sys/firmware/efi/efivars") else {
        return t("system_report.v_unknown").to_string();
    };
    for entry in dir.flatten() {
        if entry.file_name().to_string_lossy().starts_with("SecureBoot-") {
            if let Ok(bytes) = fs::read(entry.path()) {
                if let Some(last) = bytes.last() {
                    return on_off(*last == 1);
                }
            }
        }
    }
    t("system_report.v_unknown").to_string()
}

fn chassis_name() -> Option<String> {
    let code: u32 = read("/sys/class/dmi/id/chassis_type")?.parse().ok()?;
    let name = match code {
        3 | 4 | 5 | 6 | 7 | 15 | 16 | 35 => "Desktop",
        8 | 9 | 10 | 14 | 31 | 32 => "Laptop",
        11 => "Handheld",
        13 | 36 => "All-in-One",
        17 | 23 | 28 | 29 => "Server",
        30 => "Tablet",
        _ => return None,
    };
    Some(name.to_string())
}

fn hardware_summary() -> Vec<Block> {
    let (cpu_model, cores, threads, _) = cpu_info();
    let mut rows = vec![kv("system_report.k_model_name", model_display_name())];
    if let Some(v) = dmi("sys_vendor").or_else(|| dmi("board_vendor")) {
        rows.push(kv("system_report.k_manufacturer", v));
    }
    match (dmi("board_vendor"), dmi("board_name")) {
        (Some(v), Some(b)) => rows.push(kv("system_report.k_board", format!("{v} {b}"))),
        (None, Some(b)) => rows.push(kv("system_report.k_board", b)),
        _ => {}
    }
    if let Some(c) = chassis_name() {
        rows.push(kv("system_report.k_chassis", c));
    }
    rows.push(kv("system_report.k_processor", cpu_model));
    rows.push(kv(
        "system_report.k_total_cores",
        tf(
            "system_report.k_cores_fmt",
            &[("cores", &cores.to_string()), ("threads", &threads.to_string())],
        ),
    ));
    if let Some(m) = mem_total_bytes() {
        rows.push(kv("system_report.k_memory", memory_label(m)));
    }
    let firmware = [dmi("bios_vendor"), dmi("bios_version"), dmi("bios_date").map(|d| format!("({d})"))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    if !firmware.is_empty() {
        rows.push(kv("system_report.k_firmware", firmware));
    }
    rows.push(kv("system_report.k_boot_mode", boot_mode()));
    rows.push(kv("system_report.k_secure_boot", secure_boot()));
    if let Some(s) = dmi("product_serial") {
        rows.push(kv("system_report.k_serial", s));
    }
    if let Some(u) = dmi("product_uuid") {
        rows.push(kv("system_report.k_hw_uuid", u.to_uppercase()));
    }
    if let Some(id) = read("/etc/machine-id") {
        rows.push(kv("system_report.k_machine_id", id));
    }
    vec![Block::Heading(t("system_report.hw_summary").to_string()), Block::Kv(1, rows)]
}

fn power() -> Vec<Block> {
    let mut blocks = Vec::new();
    let Ok(dir) = fs::read_dir("/sys/class/power_supply") else {
        return blocks;
    };
    let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    entries.sort();
    let mut ac_online = None;
    for p in &entries {
        let kind = read(p.join("type")).unwrap_or_default();
        if kind == "Mains" {
            ac_online = Some(read(p.join("online")).as_deref() == Some("1"));
            continue;
        }
        if kind != "Battery" || read(p.join("scope")).as_deref() == Some("Device") {
            continue;
        }
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let mut rows = Vec::new();
        if let Some(v) = read(p.join("status")) {
            rows.push(kv("system_report.k_battery_status", v));
        }
        if let Some(v) = read(p.join("capacity")) {
            rows.push(kv("system_report.k_charge", format!("{v} %")));
        }
        let full = read(p.join("energy_full")).or_else(|| read(p.join("charge_full")));
        let design = read(p.join("energy_full_design")).or_else(|| read(p.join("charge_full_design")));
        if let (Some(f), Some(d)) = (
            full.and_then(|v| v.parse::<f64>().ok()),
            design.and_then(|v| v.parse::<f64>().ok()),
        ) {
            if d > 0.0 {
                rows.push(kv("system_report.k_health", format!("{:.0} %", (f / d * 100.0).min(100.0))));
            }
        }
        if let Some(v) = read(p.join("cycle_count")).filter(|v| v != "0") {
            rows.push(kv("system_report.k_cycles", v));
        }
        if let Some(v) = read(p.join("technology")) {
            rows.push(kv("system_report.k_technology", v));
        }
        if let Some(v) = read(p.join("manufacturer")) {
            rows.push(kv("system_report.k_vendor", v));
        }
        if let Some(v) = read(p.join("model_name")) {
            rows.push(kv("system_report.k_model", v));
        }
        if let Some(v) = read(p.join("serial_number")) {
            rows.push(kv("system_report.k_serial_short", v));
        }
        blocks.push(Block::Sub(name));
        blocks.push(Block::Kv(2, rows));
    }
    let mut general = Vec::new();
    if let Some(on) = ac_online {
        general.push(kv("system_report.k_ac_connected", yes_no(on)));
    }
    if let Some(profile) = run("powerprofilesctl", &["get"]) {
        general.push(kv("system_report.k_power_profile", profile.trim()));
    }
    if !general.is_empty() {
        blocks.insert(0, Block::Kv(0, general));
    }
    blocks
}

/// `lsblk -P`: una línea por dispositivo con pares `CLAVE="valor"`.
fn lsblk() -> Vec<HashMap<String, String>> {
    let Some(out) = run(
        "lsblk",
        &["-P", "-b", "-o", "NAME,KNAME,PKNAME,SIZE,TYPE,FSTYPE,MOUNTPOINT,MOUNTPOINTS,MODEL,TRAN,ROTA,LABEL,FSAVAIL,FSUSED,FSSIZE,UUID,PTTYPE,RM,REV,SERIAL"],
    ) else {
        return Vec::new();
    };
    out.lines().map(parse_pairs).collect()
}

fn parse_pairs(line: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut rest = line.trim();
    while let Some(eq) = rest.find("=\"") {
        let key = rest[..eq].trim().to_string();
        let after = &rest[eq + 2..];
        let Some(end) = after.find('"') else { break };
        map.insert(key, after[..end].to_string());
        rest = &after[end + 1..];
    }
    map
}

/// `lsblk -P` escapa los saltos de línea y espacios (`MOUNTPOINTS="/home\x0a/"`).
fn unescape_lsblk(v: &str) -> String {
    v.replace("\\x0a", "\n").replace("\\x20", " ").replace("\\x5c", "\\")
}

/// Puntos de montaje montados en escritura (`/proc/mounts`, sin la opción `ro`).
fn writable_mounts() -> HashMap<String, bool> {
    read("/proc/mounts")
        .map(|text| {
            text.lines()
                .filter_map(|line| {
                    let mut f = line.split_whitespace();
                    let mount = f.nth(1)?.replace("\\040", " ");
                    let opts = f.nth(1)?;
                    Some((mount, !opts.split(',').any(|o| o == "ro")))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `175.78 GB (175,783,624,704 bytes)`, con el separador de miles del idioma.
fn bytes_detail(bytes: u64) -> String {
    let sep = if malus_de_common::is_spanish_locale() { '.' } else { ',' };
    let digits = bytes.to_string();
    let mut grouped = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(sep);
        }
        grouped.push(ch);
    }
    tf(
        "system_report.bytes_fmt",
        &[("size", &format_bytes(bytes)), ("bytes", &grouped)],
    )
}

/// Nombre del volumen como en macOS: la etiqueta, o el nombre de la carpeta de montaje. Un
/// sistema de archivos montado en varios sitios (subvolúmenes btrfs `/` y `/home`) da una fila
/// por montaje: «fedora» y «fedora - home».
fn volume_title(dev: &HashMap<String, String>, mount: &str, mounts: usize) -> String {
    let name = dev.get("NAME").cloned().unwrap_or_default();
    let base = Path::new(mount)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match dev.get("LABEL").filter(|l| !l.is_empty()) {
        Some(label) if mounts > 1 && mount != "/" => format!("{label} - {base}"),
        Some(label) => label.clone(),
        None if mount == "/" || base.is_empty() => name,
        None => base,
    }
}

/// Almacenamiento como en macOS: una fila por volumen montado y, debajo, su detalle con la
/// unidad física que lo contiene.
fn storage() -> Vec<Block> {
    let devices = lsblk();
    let by_name: HashMap<&str, &HashMap<String, String>> = devices
        .iter()
        .filter_map(|d| Some((d.get("NAME")?.as_str(), d)))
        .collect();
    let writable = writable_mounts();
    let num = |d: &HashMap<String, String>, k: &str| d.get(k).and_then(|v| v.parse::<u64>().ok());
    let mut rows = Vec::new();

    for dev in &devices {
        let kind = dev.get("TYPE").map(String::as_str).unwrap_or("");
        let fs = dev.get("FSTYPE").cloned().unwrap_or_default();
        if kind == "disk" && dev.get("PKNAME").is_none_or(|p| p.is_empty()) && fs.is_empty() {
            continue;
        }
        if fs == "swap" {
            continue;
        }
        let mut mounts: Vec<String> = unescape_lsblk(dev.get("MOUNTPOINTS").map(String::as_str).unwrap_or(""))
            .lines()
            .map(str::to_string)
            .filter(|m| !m.is_empty() && !m.starts_with('['))
            .collect();
        if mounts.is_empty() {
            continue;
        }
        mounts.sort_by_key(|m| (m.len(), m.clone()));

        // Cadena hasta el disco: partición → (LUKS → …) → disco.
        let mut chain = vec![dev];
        while let Some(parent) = chain
            .last()
            .and_then(|d| d.get("PKNAME"))
            .filter(|p| !p.is_empty())
            .and_then(|p| by_name.get(p.as_str()).copied())
        {
            if chain.len() > 8 {
                break;
            }
            chain.push(parent);
        }
        let disk = chain
            .iter()
            .rev()
            .find(|d| d.get("TYPE").map(String::as_str) == Some("disk"))
            .copied();
        let encrypted = chain.iter().any(|d| d.get("TYPE").map(String::as_str) == Some("crypt"));
        let name = dev.get("NAME").cloned().unwrap_or_default();
        // Nombre corto del núcleo (`dm-0`) para la tabla, como el «Nombre BSD» de macOS; los
        // volúmenes de device-mapper (LUKS, LVM) viven en `/dev/mapper/<nombre>`.
        let kname = dev.get("KNAME").filter(|k| !k.is_empty()).cloned().unwrap_or_else(|| name.clone());
        let node = if kname.starts_with("dm-") {
            format!("/dev/mapper/{name}")
        } else {
            format!("/dev/{kname}")
        };
        let avail = num(dev, "FSAVAIL");
        let capacity = num(dev, "FSSIZE").or_else(|| num(dev, "SIZE"));
        let tran = disk
            .and_then(|d| d.get("TRAN"))
            .filter(|v| !v.is_empty())
            .cloned()
            .unwrap_or_default();

        for mount in &mounts {
            let title = volume_title(dev, mount, mounts.len());
            let fmt = |v: Option<u64>| v.map(format_bytes).unwrap_or_else(|| "—".into());

            let mut vol = Vec::new();
            if let Some(v) = avail {
                vol.push(kv("system_report.k_available", bytes_detail(v)));
            }
            if let Some(v) = capacity {
                vol.push(kv("system_report.k_capacity", bytes_detail(v)));
            }
            vol.push(kv("system_report.k_mount_point", mount.clone()));
            if !fs.is_empty() {
                vol.push(kv("system_report.k_file_system", fs.clone()));
            }
            if let Some(w) = writable.get(mount) {
                vol.push(kv("system_report.k_writable", yes_no(*w)));
            }
            if encrypted {
                vol.push(kv("system_report.k_encrypted", format!("{} (LUKS)", yes_no(true))));
            }
            vol.push(kv("system_report.k_device", node.clone()));
            if let Some(uuid) = dev.get("UUID").filter(|v| !v.is_empty()) {
                vol.push(kv("system_report.k_volume_uuid", uuid.clone()));
            }
            let mut detail = vec![Block::Heading(format!("{title}:"))];
            if let Some(d) = disk {
                vol.push(kv("system_report.k_physical_drive", ""));
                let mut phys = Vec::new();
                let disk_name = d.get("NAME").cloned().unwrap_or_default();
                let model = d.get("MODEL").filter(|m| !m.is_empty()).cloned().unwrap_or_else(|| disk_name.clone());
                phys.push(kv("system_report.k_device_name", model));
                phys.push(kv("system_report.k_device", format!("/dev/{disk_name}")));
                if let Some(size) = num(d, "SIZE") {
                    phys.push(kv("system_report.k_capacity", format_bytes(size)));
                }
                if let Some(rota) = d.get("ROTA") {
                    phys.push(kv(
                        "system_report.k_media_type",
                        t(if rota == "1" { "system_report.v_hdd" } else { "system_report.v_ssd" }),
                    ));
                }
                if !tran.is_empty() {
                    let proto = match tran.as_str() {
                        "nvme" => "NVMe".to_string(),
                        other => other.to_uppercase(),
                    };
                    phys.push(kv("system_report.k_protocol", proto));
                }
                let removable = d.get("RM").map(String::as_str) == Some("1");
                phys.push(kv("system_report.k_internal", yes_no(tran != "usb" && !removable)));
                if let Some(pt) = d.get("PTTYPE").filter(|v| !v.is_empty()) {
                    let label = match pt.as_str() {
                        "gpt" => t("system_report.v_gpt").to_string(),
                        "dos" => t("system_report.v_mbr").to_string(),
                        other => other.to_string(),
                    };
                    phys.push(kv("system_report.k_partition_map", label));
                }
                let mut tree = tree_level(0, vol);
                tree.extend(tree_level(1, phys));
                detail.push(Block::Tree(tree));
            } else {
                detail.push(Block::Tree(tree_level(0, vol)));
            }

            rows.push(MasterRow {
                cells: vec![
                    title.clone(),
                    fmt(avail),
                    fmt(capacity),
                    mount.clone(),
                    fs.clone(),
                    kname.clone(),
                ],
                keys: vec![
                    SortKey::Text(title.to_lowercase()),
                    SortKey::Num(avail.unwrap_or(0)),
                    SortKey::Num(capacity.unwrap_or(0)),
                    SortKey::Text(mount.clone()),
                    SortKey::Text(fs.to_lowercase()),
                    SortKey::Text(kname.clone()),
                ],
                title,
                detail,
            });
        }
    }
    if rows.is_empty() {
        return Vec::new();
    }
    vec![Block::MasterDetail(MasterDetail {
        headers: [
            "system_report.col_volume_name",
            "system_report.col_available",
            "system_report.col_capacity",
            "system_report.col_mount_point",
            "system_report.col_file_system",
            "system_report.col_device",
        ]
        .iter()
        .map(|k| t(k).to_string())
        .collect(),
        rows,
        sort: (0, true),
    })]
}

fn audio() -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut rows = Vec::new();
    if let Some(info) = run("pactl", &["info"]) {
        for line in info.lines() {
            if let Some(v) = line.strip_prefix("Server Name:") {
                rows.push(kv("system_report.k_server", v.trim()));
            } else if let Some(v) = line.strip_prefix("Default Sink:") {
                rows.push(kv("system_report.k_default_output", v.trim()));
            } else if let Some(v) = line.strip_prefix("Default Source:") {
                rows.push(kv("system_report.k_default_input", v.trim()));
            }
        }
    }
    if !rows.is_empty() {
        blocks.push(Block::Kv(0, rows));
    }
    // /proc/asound/cards: « 0 [HDMI ]: HDA-Intel - HDA ATI HDMI» y en la línea siguiente el detalle.
    let cards = read("/proc/asound/cards").unwrap_or_default();
    let mut lines = cards.lines();
    while let Some(line) = lines.next() {
        let Some((head, desc)) = line.split_once("]: ") else { continue };
        let id = head.split('[').nth(1).unwrap_or("").trim().to_string();
        let detail = lines.next().unwrap_or("").trim().to_string();
        let (driver, name) = desc.split_once(" - ").unwrap_or(("", desc));
        blocks.push(Block::Sub(name.trim().to_string()));
        let mut r = vec![kv("system_report.k_device", id)];
        if !driver.is_empty() {
            r.push(kv("system_report.k_driver", driver.trim()));
        }
        if !detail.is_empty() {
            r.push(kv("system_report.k_address", detail));
        }
        blocks.push(Block::Kv(2, r));
    }
    blocks
}

fn bluetooth() -> Vec<Block> {
    let mut blocks = Vec::new();
    let Ok(dir) = fs::read_dir("/sys/class/bluetooth") else {
        return blocks;
    };
    let controllers: Vec<String> = dir
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !n.contains(':'))
        .collect();
    if controllers.is_empty() {
        return blocks;
    }
    let show = run("bluetoothctl", &["show"]).unwrap_or_default();
    let mut rows = Vec::new();
    for line in show.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("Controller ") {
            rows.push(kv("system_report.k_address", v.split_whitespace().next().unwrap_or("")));
        } else if let Some(v) = line.strip_prefix("Name:") {
            rows.push(kv("system_report.k_name", v.trim()));
        } else if let Some(v) = line.strip_prefix("Powered:") {
            rows.push(kv("system_report.k_powered", yes_no(v.trim() == "yes")));
        } else if let Some(v) = line.strip_prefix("Discoverable:") {
            rows.push(kv("system_report.k_discoverable", yes_no(v.trim() == "yes")));
        } else if let Some(v) = line.strip_prefix("Pairable:") {
            rows.push(kv("system_report.k_pairable", yes_no(v.trim() == "yes")));
        }
    }
    for c in &controllers {
        let driver = fs::read_link(format!("/sys/class/bluetooth/{c}/device/driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()));
        blocks.push(Block::Sub(c.clone()));
        let mut r = rows.clone();
        if let Some(d) = driver {
            r.push(kv("system_report.k_driver", d));
        }
        blocks.push(Block::Kv(2, r));
    }
    if let Some(paired) = run("bluetoothctl", &["devices", "Paired"]) {
        let names: Vec<String> = paired
            .lines()
            .filter_map(|l| l.strip_prefix("Device "))
            .map(|l| {
                let mut it = l.splitn(2, ' ');
                let addr = it.next().unwrap_or("");
                let name = it.next().unwrap_or(addr);
                format!("{name} ({addr})")
            })
            .collect();
        if !names.is_empty() {
            blocks.push(Block::Kv(1, vec![kv("system_report.k_paired_devices", names.join("\n"))]));
        }
    }
    blocks
}

fn camera() -> Vec<Block> {
    let mut blocks = Vec::new();
    let Ok(dir) = fs::read_dir("/sys/class/video4linux") else {
        return blocks;
    };
    let mut seen = BTreeSet::new();
    let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let Some(name) = read(p.join("name")) else { continue };
        if !seen.insert(name.clone()) {
            continue;
        }
        let dev = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        blocks.push(Block::Sub(name));
        blocks.push(Block::Kv(2, vec![kv("system_report.k_device", format!("/dev/{dev}"))]));
    }
    blocks
}

fn input_devices() -> Vec<Block> {
    let raw = read("/proc/bus/input/devices").unwrap_or_default();
    let mut rows = Vec::new();
    for dev in raw.split("\n\n") {
        let mut name = String::new();
        let mut phys = String::new();
        let mut handlers = String::new();
        for line in dev.lines() {
            if let Some(v) = line.strip_prefix("N: Name=") {
                name = v.trim_matches('"').to_string();
            } else if let Some(v) = line.strip_prefix("P: Phys=") {
                phys = v.to_string();
            } else if let Some(v) = line.strip_prefix("H: Handlers=") {
                handlers = v.trim().to_string();
            }
        }
        if name.is_empty() {
            continue;
        }
        let kind = if handlers.contains("kbd") && handlers.contains("mouse") {
            "kbd/mouse"
        } else if handlers.contains("mouse") {
            "mouse"
        } else if handlers.contains("kbd") {
            "kbd"
        } else if handlers.contains("js") {
            "joystick"
        } else {
            "event"
        };
        rows.push(vec![name, kind.to_string(), phys]);
    }
    if rows.is_empty() {
        return Vec::new();
    }
    vec![Block::Table(
        vec![
            t("system_report.col_name").to_string(),
            t("system_report.col_kind").to_string(),
            t("system_report.col_location").to_string(),
        ],
        rows,
    )]
}

fn net_driver(iface: &str) -> Option<String> {
    fs::read_link(format!("/sys/class/net/{iface}/device/driver"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
}

/// Direcciones IP por interfaz (`ip -o addr`).
fn ip_addresses() -> HashMap<String, (Vec<String>, Vec<String>)> {
    let mut map: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
    for line in run("ip", &["-o", "addr", "show"]).unwrap_or_default().lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let entry = map.entry(parts[1].to_string()).or_default();
        match parts[2] {
            "inet" => entry.0.push(parts[3].to_string()),
            "inet6" => entry.1.push(parts[3].to_string()),
            _ => {}
        }
    }
    map
}

fn interface_rows(iface: &str, ips: &HashMap<String, (Vec<String>, Vec<String>)>) -> Vec<(String, String)> {
    let base = format!("/sys/class/net/{iface}");
    let mut rows = Vec::new();
    if let Some(v) = read(format!("{base}/operstate")) {
        rows.push(kv("system_report.k_status", v));
    }
    if let Some(v) = read(format!("{base}/address")) {
        rows.push(kv("system_report.k_mac", v));
    }
    if let Some((v4, v6)) = ips.get(iface) {
        if !v4.is_empty() {
            rows.push(kv("system_report.k_ipv4", v4.join("\n")));
        }
        if !v6.is_empty() {
            rows.push(kv("system_report.k_ipv6", v6.join("\n")));
        }
    }
    if let Some(speed) = read(format!("{base}/speed")).and_then(|s| s.parse::<i64>().ok()).filter(|s| *s > 0) {
        rows.push(kv("system_report.k_speed", format!("{speed} Mb/s")));
    }
    if let Some(d) = net_driver(iface) {
        rows.push(kv("system_report.k_driver", d));
    }
    if let Some(v) = read(format!("{base}/mtu")) {
        rows.push(kv("system_report.k_mtu", v));
    }
    rows
}

fn physical_interfaces() -> Vec<(String, bool)> {
    let mut list: Vec<(String, bool)> = fs::read_dir("/sys/class/net")
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| Path::new(&format!("/sys/class/net/{n}/device")).exists())
                .map(|n| {
                    let wireless = Path::new(&format!("/sys/class/net/{n}/wireless")).exists()
                        || Path::new(&format!("/sys/class/net/{n}/phy80211")).exists();
                    (n, wireless)
                })
                .collect()
        })
        .unwrap_or_default();
    list.sort();
    list
}

fn ethernet() -> Vec<Block> {
    let ips = ip_addresses();
    let mut blocks = Vec::new();
    for (iface, wireless) in physical_interfaces() {
        if wireless {
            continue;
        }
        blocks.push(Block::Sub(iface.clone()));
        blocks.push(Block::Kv(2, interface_rows(&iface, &ips)));
    }
    blocks
}

/// Dispositivos de `lspci -vmm -k` (bloques separados por línea en blanco).
fn lspci_devices() -> Vec<BTreeMap<String, String>> {
    run("lspci", &["-vmm", "-k"])
        .unwrap_or_default()
        .split("\n\n")
        .filter_map(|block| {
            let map: BTreeMap<String, String> = block
                .lines()
                .filter_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    Some((k.trim().to_string(), v.trim().to_string()))
                })
                .collect();
            (!map.is_empty()).then_some(map)
        })
        .collect()
}

fn graphics() -> Vec<Block> {
    let mut blocks = Vec::new();
    for dev in lspci_devices().into_iter().filter(|d| {
        d.get("Class")
            .is_some_and(|c| c.contains("VGA") || c.contains("3D") || c.contains("Display"))
    }) {
        let name = dev.get("Device").cloned().unwrap_or_default();
        blocks.push(Block::Sub(name));
        let mut rows = Vec::new();
        if let Some(v) = dev.get("Vendor") {
            rows.push(kv("system_report.k_vendor", v.clone()));
        }
        if let Some(v) = dev.get("Class") {
            rows.push(kv("system_report.k_type", v.clone()));
        }
        if let Some(v) = dev.get("Slot") {
            rows.push(kv("system_report.k_slot", v.clone()));
        }
        if let Some(v) = dev.get("Driver") {
            rows.push(kv("system_report.k_driver", v.clone()));
        }
        if let Some(v) = dev.get("Rev") {
            rows.push(kv("system_report.k_revision", v.clone()));
        }
        blocks.push(Block::Kv(2, rows));
    }
    // Pantallas conectadas según la configuración de Malus DE.
    let displays = malus_de_common::config::DisplaysConfig::load();
    for out in &displays.outputs {
        blocks.push(Block::Sub(if out.name.trim().is_empty() { out.connector.clone() } else { out.name.clone() }));
        let mut rows = vec![
            kv("system_report.k_resolution", format!("{} × {}", out.width, out.height)),
            kv("system_report.k_connector", out.connector.clone()),
        ];
        if out.refresh_rate > 0.0 {
            rows.push(kv(
                "system_report.k_refresh",
                format!("{:.2} Hz", out.refresh_rate).replace(".00 ", " "),
            ));
        }
        rows.push(kv("system_report.k_scale", format!("{}", out.scale)));
        rows.push(kv("system_report.k_main_display", yes_no(out.primary)));
        blocks.push(Block::Kv(3, rows));
    }
    blocks
}

fn memory() -> Vec<Block> {
    let info = meminfo();
    let mut rows = Vec::new();
    if let Some(v) = info.get("MemTotal") {
        rows.push(kv("system_report.k_total_memory", memory_label(*v)));
        rows.push(kv("system_report.k_usable_memory", format_bytes(*v)));
    }
    if let Some(v) = info.get("MemAvailable") {
        rows.push(kv("system_report.k_available_memory", format_bytes(*v)));
    }
    if let (Some(total), Some(free)) = (info.get("SwapTotal"), info.get("SwapFree")) {
        if *total > 0 {
            rows.push(kv(
                "system_report.k_swap",
                format!("{} / {}", format_bytes(total - free), format_bytes(*total)),
            ));
        }
    }
    let zram: u64 = fs::read_dir("/sys/block")
        .map(|d| {
            d.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("zram"))
                .filter_map(|e| read(e.path().join("disksize"))?.parse::<u64>().ok())
                .sum()
        })
        .unwrap_or(0);
    if zram > 0 {
        rows.push(kv("system_report.k_zram", format_bytes(zram)));
    }
    vec![Block::Kv(0, rows)]
}

fn nvme() -> Vec<Block> {
    let mut blocks = Vec::new();
    let Ok(dir) = fs::read_dir("/sys/class/nvme") else {
        return blocks;
    };
    let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let model = read(p.join("model")).unwrap_or_else(|| name.clone());
        let mut rows = vec![kv("system_report.k_device", format!("/dev/{name}"))];
        if let Some(v) = read(p.join("serial")) {
            rows.push(kv("system_report.k_serial_short", v));
        }
        if let Some(v) = read(p.join("firmware_rev")) {
            rows.push(kv("system_report.k_firmware_rev", v));
        }
        if let Some(v) = read(p.join("transport")) {
            rows.push(kv("system_report.k_transport", v.to_uppercase()));
        }
        let namespaces: Vec<String> = fs::read_dir(&p)
            .map(|d| {
                let mut ns: Vec<String> = d
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|n| n.starts_with(&name) && n.contains('n') && n != &name)
                    .filter_map(|n| {
                        let sectors: u64 = read(format!("/sys/block/{n}/size"))?.parse().ok()?;
                        Some(format!("{n} ({})", format_bytes(sectors * 512)))
                    })
                    .collect();
                ns.sort();
                ns
            })
            .unwrap_or_default();
        if !namespaces.is_empty() {
            rows.push(kv("system_report.k_namespaces", namespaces.join("\n")));
        }
        blocks.push(Block::Sub(model));
        blocks.push(Block::Kv(2, rows));
    }
    blocks
}

fn pci() -> Vec<Block> {
    let mut blocks = Vec::new();
    for dev in lspci_devices() {
        let name = dev.get("Device").cloned().unwrap_or_default();
        blocks.push(Block::Sub(name));
        let mut rows = Vec::new();
        for (key, field) in [
            ("system_report.k_vendor", "Vendor"),
            ("system_report.k_class", "Class"),
            ("system_report.k_slot", "Slot"),
            ("system_report.k_driver", "Driver"),
            ("system_report.k_revision", "Rev"),
            ("system_report.k_subsystem", "SDevice"),
        ] {
            if let Some(v) = dev.get(field) {
                rows.push(kv(key, v.clone()));
            }
        }
        blocks.push(Block::Kv(2, rows));
    }
    blocks
}

fn cpu() -> Vec<Block> {
    let (model, cores, threads, flags) = cpu_info();
    let mut rows = vec![
        kv("system_report.k_processor", model),
        kv("system_report.k_total_cores", cores.to_string()),
        kv("system_report.k_threads", threads.to_string()),
        kv("system_report.k_architecture", std::env::consts::ARCH),
    ];
    if let Some(khz) = read("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
        .and_then(|v| v.parse::<f64>().ok())
    {
        rows.push(kv("system_report.k_max_freq", format!("{:.2} GHz", khz / 1_000_000.0)));
    }
    let mut caches = Vec::new();
    for i in 0..8 {
        let base = format!("/sys/devices/system/cpu/cpu0/cache/index{i}");
        let (Some(level), Some(size)) = (read(format!("{base}/level")), read(format!("{base}/size"))) else {
            continue;
        };
        let kind = read(format!("{base}/type")).unwrap_or_default();
        let suffix = match kind.as_str() {
            "Data" => "d",
            "Instruction" => "i",
            _ => "",
        };
        caches.push(format!("L{level}{suffix}: {size}"));
    }
    if !caches.is_empty() {
        rows.push(kv("system_report.k_caches", caches.join(", ")));
    }
    let virt = if flags.iter().any(|f| f == "vmx") {
        "VT-x"
    } else if flags.iter().any(|f| f == "svm") {
        "AMD-V"
    } else {
        ""
    };
    rows.push(kv(
        "system_report.k_virt_ext",
        if virt.is_empty() { t("system_report.v_none").to_string() } else { virt.to_string() },
    ));
    if let Some(mc) = read("/sys/devices/system/cpu/cpu0/microcode/version") {
        rows.push(kv("system_report.k_microcode", mc));
    }
    vec![Block::Kv(0, rows)]
}

fn sata() -> Vec<Block> {
    let mut blocks = Vec::new();
    for disk in lsblk()
        .into_iter()
        .filter(|d| d.get("TYPE").map(String::as_str) == Some("disk"))
        .filter(|d| d.get("TRAN").map(String::as_str) == Some("sata"))
    {
        let name = disk.get("NAME").cloned().unwrap_or_default();
        let mut rows = vec![kv("system_report.k_device", format!("/dev/{name}"))];
        if let Some(size) = disk.get("SIZE").and_then(|s| s.parse().ok()) {
            rows.push(kv("system_report.k_capacity", format_bytes(size)));
        }
        if let Some(v) = disk.get("REV").filter(|v| !v.is_empty()) {
            rows.push(kv("system_report.k_firmware_rev", v.clone()));
        }
        if let Some(v) = disk.get("SERIAL").filter(|v| !v.is_empty()) {
            rows.push(kv("system_report.k_serial_short", v.clone()));
        }
        if let Some(rota) = disk.get("ROTA") {
            rows.push(kv(
                "system_report.k_media_type",
                t(if rota == "1" { "system_report.v_hdd" } else { "system_report.v_ssd" }),
            ));
        }
        blocks.push(Block::Sub(disk.get("MODEL").cloned().unwrap_or(name)));
        blocks.push(Block::Kv(2, rows));
    }
    blocks
}

fn thunderbolt() -> Vec<Block> {
    let mut blocks = Vec::new();
    let Ok(dir) = fs::read_dir("/sys/bus/thunderbolt/devices") else {
        return blocks;
    };
    let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let Some(name) = read(p.join("device_name")) else { continue };
        let mut rows = Vec::new();
        if let Some(v) = read(p.join("vendor_name")) {
            rows.push(kv("system_report.k_vendor", v));
        }
        if let Some(v) = read(p.join("rx_speed")) {
            rows.push(kv("system_report.k_speed", v));
        }
        blocks.push(Block::Sub(name));
        blocks.push(Block::Kv(2, rows));
    }
    blocks
}

fn usb() -> Vec<Block> {
    let mut blocks = Vec::new();
    let Ok(dir) = fs::read_dir("/sys/bus/usb/devices") else {
        return blocks;
    };
    let mut entries: Vec<_> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("idVendor").exists())
        .collect();
    entries.sort();
    for p in entries {
        let product = read(p.join("product"));
        let is_hub = read(p.join("bDeviceClass")).as_deref() == Some("09");
        let name = product.unwrap_or_else(|| {
            format!(
                "{}:{}",
                read(p.join("idVendor")).unwrap_or_default(),
                read(p.join("idProduct")).unwrap_or_default()
            )
        });
        let mut rows = Vec::new();
        if let Some(v) = read(p.join("idProduct")) {
            rows.push(kv("system_report.k_product_id", format!("0x{v}")));
        }
        if let Some(v) = read(p.join("idVendor")) {
            let vendor = read(p.join("manufacturer"));
            rows.push(kv(
                "system_report.k_vendor_id",
                match vendor {
                    Some(m) => format!("0x{v} ({m})"),
                    None => format!("0x{v}"),
                },
            ));
        }
        if let Some(v) = read(p.join("version")) {
            rows.push(kv("system_report.k_usb_version", v));
        }
        if let Some(v) = read(p.join("speed")) {
            rows.push(kv("system_report.k_speed", format!("{v} Mb/s")));
        }
        if let Some(v) = read(p.join("serial")).filter(|_| !is_hub) {
            rows.push(kv("system_report.k_serial_short", v));
        }
        if let Some(v) = read(p.join("busnum")) {
            rows.push(kv("system_report.k_bus", v));
        }
        blocks.push(Block::Sub(name));
        blocks.push(Block::Kv(2, rows));
    }
    blocks
}

/// Un dispositivo de `nmcli -t device show`: claves `GENERAL.DEVICE`, `IP4.ADDRESS[1]`…
/// con los `:` de los valores escapados (`\\:`).
fn nmcli_devices() -> Vec<BTreeMap<String, String>> {
    let Some(out) = run(
        "nmcli",
        &[
            "-t",
            "-f",
            "GENERAL.DEVICE,GENERAL.TYPE,GENERAL.HWADDR,GENERAL.MTU,GENERAL.STATE,GENERAL.CONNECTION,IP4.ADDRESS,IP4.GATEWAY,IP4.DNS,IP6.ADDRESS,IP6.GATEWAY",
            "device",
            "show",
        ],
    ) else {
        return Vec::new();
    };
    parse_nmcli_devices(&out)
}

fn parse_nmcli_devices(out: &str) -> Vec<BTreeMap<String, String>> {
    let mut devices = Vec::new();
    let mut cur: BTreeMap<String, String> = BTreeMap::new();
    for line in out.lines().chain(std::iter::once("")) {
        if line.trim().is_empty() {
            if !cur.is_empty() {
                devices.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            cur.insert(k.to_string(), v.replace("\\:", ":"));
        }
    }
    devices
}

/// Valores de una clave repetida (`IP4.ADDRESS[1]`, `IP4.ADDRESS[2]`…), en orden.
fn nm_list(dev: &BTreeMap<String, String>, key: &str) -> Vec<String> {
    let prefix = format!("{key}[");
    let mut items: Vec<(u32, String)> = dev
        .iter()
        .filter_map(|(k, v)| {
            let n = k.strip_prefix(&prefix)?.strip_suffix(']')?.parse().ok()?;
            (!v.is_empty()).then(|| (n, v.clone()))
        })
        .collect();
    items.sort();
    items.into_iter().map(|(_, v)| v).collect()
}

/// `ipv4.method`, `ipv6.method` y el SSID de un perfil de NetworkManager.
fn nm_connection_settings(name: &str) -> HashMap<String, String> {
    run(
        "nmcli",
        &["-t", "-f", "ipv4.method,ipv6.method,802-11-wireless.ssid", "connection", "show", "id", name],
    )
    .unwrap_or_default()
    .lines()
    .filter_map(|l| l.split_once(':').map(|(k, v)| (k.to_string(), v.replace("\\:", ":"))))
    .collect()
}

fn config_method(method: &str) -> String {
    t(match method {
        "auto" => "system_report.v_dhcp",
        "manual" => "system_report.v_manual",
        "link-local" => "system_report.v_link_local",
        "disabled" | "ignore" => "system_report.v_disabled",
        "dhcp" => "system_report.v_dhcp",
        _ => "system_report.v_automatic",
    })
    .to_string()
}

/// Estado de NetworkManager (`100 (connected)`) en palabras.
fn nm_state(raw: &str) -> String {
    let code: u32 = raw.split_whitespace().next().and_then(|c| c.parse().ok()).unwrap_or(0);
    t(match code {
        100.. => "system_report.v_connected",
        40..=99 => "system_report.v_connecting",
        20 => "system_report.v_unavailable",
        _ => "system_report.v_disconnected",
    })
    .to_string()
}

/// Red como en macOS: una fila por servicio (interfaz) con su tipo y sus IPv4 y, debajo, la
/// configuración IPv4/IPv6 y los datos de la interfaz.
fn network_summary() -> Vec<Block> {
    let devices = nmcli_devices();
    let ips = ip_addresses();
    // Sin NetworkManager: las interfaces físicas de `/sys/class/net`.
    let devices = if devices.is_empty() {
        physical_interfaces()
            .into_iter()
            .map(|(iface, wireless)| {
                let mut d = BTreeMap::new();
                d.insert("GENERAL.DEVICE".to_string(), iface.clone());
                d.insert("GENERAL.TYPE".to_string(), if wireless { "wifi" } else { "ethernet" }.to_string());
                if let Some(mac) = read(format!("/sys/class/net/{iface}/address")) {
                    d.insert("GENERAL.HWADDR".to_string(), mac);
                }
                d
            })
            .collect()
    } else {
        devices
    };

    let mut rows = Vec::new();
    for dev in &devices {
        let iface = dev.get("GENERAL.DEVICE").cloned().unwrap_or_default();
        let kind = dev.get("GENERAL.TYPE").cloned().unwrap_or_default();
        if iface.is_empty() || matches!(kind.as_str(), "loopback" | "wifi-p2p") {
            continue;
        }
        let type_label = t(match kind.as_str() {
            "ethernet" => "system_report.net_type_ethernet",
            "wifi" => "system_report.net_type_wifi",
            "bridge" => "system_report.net_type_bridge",
            "bond" => "system_report.net_type_bond",
            "vlan" => "system_report.net_type_vlan",
            "vpn" | "wireguard" => "system_report.net_type_vpn",
            _ => "system_report.net_type_tun",
        })
        .to_string();
        let physical = Path::new(&format!("/sys/class/net/{iface}/device")).exists();
        let hardware = if physical { type_label.clone() } else { t("system_report.v_virtual").to_string() };
        let wifi_count = devices
            .iter()
            .filter(|d| d.get("GENERAL.TYPE").map(String::as_str) == Some("wifi"))
            .count();
        let service = match kind.as_str() {
            "wifi" if wifi_count <= 1 => type_label.clone(),
            "wifi" => tf("system_report.svc_wifi_fmt", &[("iface", &iface)]),
            "ethernet" => tf("system_report.svc_ethernet_fmt", &[("iface", &iface)]),
            _ => tf("system_report.svc_other_fmt", &[("type", &type_label), ("iface", &iface)]),
        };

        let mut v4: Vec<String> = nm_list(dev, "IP4.ADDRESS");
        let mut v6: Vec<String> = nm_list(dev, "IP6.ADDRESS");
        if v4.is_empty() && v6.is_empty() {
            if let Some((a, b)) = ips.get(&iface) {
                v4 = a.clone();
                v6 = b.clone();
            }
        }
        let strip = |a: &String| a.split('/').next().unwrap_or(a).to_string();
        let v4_plain: Vec<String> = v4.iter().map(strip).collect();

        let connection = dev.get("GENERAL.CONNECTION").filter(|c| !c.is_empty()).cloned();
        let settings = connection.as_deref().map(nm_connection_settings).unwrap_or_default();

        let mut tree = tree_level(
            0,
            vec![
                kv("system_report.k_type", type_label.clone()),
                kv("system_report.k_hardware", hardware.clone()),
                kv("system_report.k_device", iface.clone()),
            ],
        );
        if let Some(state) = dev.get("GENERAL.STATE") {
            tree.push((0, t("system_report.k_status").to_string(), nm_state(state)));
        }
        if let Some(c) = &connection {
            tree.push((0, t("system_report.k_connection").to_string(), c.clone()));
        }
        // IPv4 / IPv6.
        for (section, method_key, addrs, gw_key, dns_key) in [
            ("system_report.k_section_ipv4", "ipv4.method", &v4, "IP4.GATEWAY", "IP4.DNS"),
            ("system_report.k_section_ipv6", "ipv6.method", &v6, "IP6.GATEWAY", "IP6.DNS"),
        ] {
            let mut sub = Vec::new();
            if let Some(m) = settings.get(method_key) {
                let mut label = config_method(m);
                if method_key == "ipv6.method" && m == "auto" {
                    label = t("system_report.v_automatic").to_string();
                }
                sub.push(kv("system_report.k_config_method", label));
            }
            if !addrs.is_empty() {
                sub.push(kv("system_report.k_addresses", addrs.join("\n")));
            }
            if let Some(gw) = dev.get(gw_key).filter(|g| !g.is_empty()) {
                sub.push(kv("system_report.k_gateway", gw.clone()));
            }
            let dns = nm_list(dev, dns_key);
            if !dns.is_empty() {
                sub.push(kv("system_report.k_dns", dns.join("\n")));
            }
            if !sub.is_empty() {
                tree.push((0, t(section).to_string(), String::new()));
                tree.extend(tree_level(1, sub));
            }
        }
        // Datos de la interfaz.
        let base = format!("/sys/class/net/{iface}");
        let mut link = Vec::new();
        if let Some(ssid) = settings.get("802-11-wireless.ssid").filter(|s| !s.is_empty()) {
            link.push(kv("system_report.k_wifi_network", ssid.clone()));
        }
        if let Some(mac) = dev
            .get("GENERAL.HWADDR")
            .filter(|m| !m.is_empty())
            .cloned()
            .or_else(|| read(format!("{base}/address")))
        {
            link.push(kv("system_report.k_mac", mac.to_lowercase()));
        }
        if let Some(speed) = read(format!("{base}/speed")).and_then(|s| s.parse::<i64>().ok()).filter(|s| *s > 0) {
            link.push(kv("system_report.k_speed", format!("{speed} Mb/s")));
        }
        if let Some(d) = net_driver(&iface) {
            link.push(kv("system_report.k_driver", d));
        }
        if let Some(mtu) = dev.get("GENERAL.MTU").filter(|m| !m.is_empty() && *m != "0").cloned().or_else(|| read(format!("{base}/mtu"))) {
            link.push(kv("system_report.k_mtu", mtu));
        }
        if !link.is_empty() {
            let section = if kind == "wifi" { "system_report.k_section_wifi" } else { "system_report.k_section_ethernet" };
            tree.push((0, t(section).to_string(), String::new()));
            tree.extend(tree_level(1, link));
        }

        rows.push(MasterRow {
            cells: vec![
                service.clone(),
                type_label.clone(),
                hardware.clone(),
                iface.clone(),
                v4_plain.join(", "),
            ],
            keys: vec![
                SortKey::Text(service.to_lowercase()),
                SortKey::Text(type_label.to_lowercase()),
                SortKey::Text(hardware.to_lowercase()),
                SortKey::Text(iface.clone()),
                SortKey::Text(v4_plain.join(",")),
            ],
            detail: vec![Block::Heading(format!("{service}:")), Block::Tree(tree)],
            title: service,
        });
    }
    if rows.is_empty() {
        return Vec::new();
    }
    vec![Block::MasterDetail(MasterDetail {
        headers: [
            "system_report.col_active_services",
            "system_report.col_type",
            "system_report.col_hardware",
            "system_report.col_device",
            "system_report.col_ipv4",
        ]
        .iter()
        .map(|k| t(k).to_string())
        .collect(),
        rows,
        sort: (0, true),
    })]
}

fn firewall() -> Vec<Block> {
    // Sin `firewall-cmd`: puede quedarse esperando a polkit. El estado sale de systemd y la
    // configuración de los archivos de firewalld.
    let mut rows = Vec::new();
    let firewalld = run("systemctl", &["is-active", "firewalld"]).map(|s| s.trim().to_string());
    let ufw = run("systemctl", &["is-active", "ufw"]).map(|s| s.trim().to_string());
    if firewalld.as_deref() == Some("active") || Path::new("/etc/firewalld/firewalld.conf").exists() {
        let active = firewalld.as_deref() == Some("active");
        rows.push(kv("system_report.k_firewall_state", format!("firewalld: {}", on_off(active))));
        let zone = read("/etc/firewalld/firewalld.conf")
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.strip_prefix("DefaultZone=").map(|v| v.trim().to_string()))
            .filter(|z| !z.is_empty())
            .unwrap_or_else(|| "public".to_string());
        let services = zone_services(&zone);
        rows.push(kv("system_report.k_default_zone", zone));
        if !services.is_empty() {
            rows.push(kv("system_report.k_services", services.join(", ")));
        }
    } else if ufw.as_deref() == Some("active") {
        rows.push(kv("system_report.k_firewall_state", format!("ufw: {}", on_off(true))));
    } else {
        rows.push(kv("system_report.k_firewall_state", on_off(false)));
    }
    vec![Block::Kv(0, rows)]
}

/// Servicios permitidos en una zona de firewalld (la del usuario o la del sistema).
fn zone_services(zone: &str) -> Vec<String> {
    let xml = read(format!("/etc/firewalld/zones/{zone}.xml"))
        .or_else(|| read(format!("/usr/lib/firewalld/zones/{zone}.xml")))
        .unwrap_or_default();
    xml.split("<service name=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next().map(str::to_string))
        .collect()
}

fn network_volumes() -> Vec<Block> {
    let mut rows = Vec::new();
    for line in read("/proc/mounts").unwrap_or_default().lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let fs_type = parts[2];
        if matches!(fs_type, "nfs" | "nfs4" | "cifs" | "smb3" | "fuse.sshfs" | "davfs" | "fuse.rclone")
        {
            rows.push(vec![parts[0].to_string(), parts[1].to_string(), fs_type.to_string()]);
        }
    }
    let uid = run("id", &["-u"]).map(|s| s.trim().to_string()).unwrap_or_default();
    if let Ok(dir) = fs::read_dir(format!("/run/user/{uid}/gvfs")) {
        for e in dir.flatten() {
            rows.push(vec![
                e.file_name().to_string_lossy().to_string(),
                e.path().to_string_lossy().to_string(),
                "gvfs".to_string(),
            ]);
        }
    }
    if rows.is_empty() {
        return Vec::new();
    }
    vec![Block::Table(
        vec![
            t("system_report.col_name").to_string(),
            t("system_report.col_location").to_string(),
            t("system_report.col_kind").to_string(),
        ],
        rows,
    )]
}

/// Divide una línea de `nmcli -t` respetando los `\:` escapados.
fn nmcli_fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.last_mut().unwrap().push(n);
                }
            }
            ':' => out.push(String::new()),
            _ => out.last_mut().unwrap().push(c),
        }
    }
    out
}

fn wifi() -> Vec<Block> {
    let ips = ip_addresses();
    let mut blocks = Vec::new();
    let wireless: Vec<String> = physical_interfaces().into_iter().filter(|(_, w)| *w).map(|(n, _)| n).collect();
    if wireless.is_empty() {
        return blocks;
    }
    let scan = run(
        "nmcli",
        &["-t", "-f", "IN-USE,SSID,CHAN,RATE,SIGNAL,SECURITY,DEVICE", "device", "wifi", "list", "--rescan", "no"],
    )
    .unwrap_or_default();
    let networks: Vec<Vec<String>> = scan.lines().map(nmcli_fields).filter(|f| f.len() >= 7).collect();
    for iface in wireless {
        blocks.push(Block::Sub(iface.clone()));
        let mut rows = vec![kv("system_report.k_wifi_interface", iface.clone())];
        rows.extend(interface_rows(&iface, &ips));
        if let Some(current) = networks.iter().find(|f| f[0] == "*" && (f[6] == iface || f[6].is_empty())) {
            rows.push(kv("system_report.k_network", current[1].clone()));
            rows.push(kv("system_report.k_channel", current[2].clone()));
            rows.push(kv("system_report.k_rate", current[3].clone()));
            rows.push(kv("system_report.k_signal", format!("{} %", current[4])));
            rows.push(kv("system_report.k_security", current[5].clone()));
        }
        blocks.push(Block::Kv(2, rows));
    }
    let others: Vec<Vec<String>> = networks
        .iter()
        .filter(|f| f[0] != "*" && !f[1].is_empty())
        .map(|f| vec![f[1].clone(), f[2].clone(), format!("{} %", f[4]), f[5].clone()])
        .collect();
    if !others.is_empty() {
        blocks.push(Block::Heading(t("system_report.k_other_networks").to_string()));
        blocks.push(Block::Table(
            vec![
                t("system_report.col_name").to_string(),
                t("system_report.k_channel").trim_end_matches(':').to_string(),
                t("system_report.k_signal").trim_end_matches(':').to_string(),
                t("system_report.k_security").trim_end_matches(':').to_string(),
            ],
            others,
        ));
    }
    blocks
}

fn user_full_name() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let gecos = read("/etc/passwd")
        .unwrap_or_default()
        .lines()
        .find(|l| l.split(':').next() == Some(user.as_str()))
        .and_then(|l| l.split(':').nth(4).map(|g| g.split(',').next().unwrap_or("").to_string()))
        .filter(|g| !g.is_empty());
    match gecos {
        Some(full) => format!("{full} ({user})"),
        None => user,
    }
}

fn uptime() -> Option<String> {
    let secs: f64 = read("/proc/uptime")?.split_whitespace().next()?.parse().ok()?;
    let secs = secs as u64;
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3600;
    let minutes = format!("{:02}", (secs % 3600) / 60);
    Some(if days > 0 {
        tf(
            "system_report.uptime_fmt",
            &[("days", &days.to_string()), ("hours", &hours.to_string()), ("minutes", &minutes)],
        )
    } else {
        tf("system_report.uptime_short_fmt", &[("hours", &hours.to_string()), ("minutes", &minutes)])
    })
}

fn os_pretty_name() -> String {
    read("/etc/os-release")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))
        .unwrap_or_else(|| "Linux".to_string())
}

fn software_summary() -> Vec<Block> {
    let mut rows = vec![
        kv("system_report.k_os_version", os_pretty_name()),
        kv(
            "system_report.k_kernel_version",
            format!("Linux {}", read("/proc/sys/kernel/osrelease").unwrap_or_default()),
        ),
        kv("system_report.k_desktop", format!("Malus DE {}", env!("CARGO_PKG_VERSION"))),
    ];
    if let Ok(session) = std::env::var("XDG_SESSION_TYPE") {
        rows.push(kv("system_report.k_session", session));
    }
    if let Some(src) = run("findmnt", &["-no", "SOURCE", "/"]) {
        rows.push(kv("system_report.k_boot_volume", src.trim()));
    }
    rows.push(kv("system_report.k_boot_mode", boot_mode()));
    rows.push(kv("system_report.k_secure_boot", secure_boot()));
    rows.push(kv("system_report.k_computer_name", computer_name()));
    rows.push(kv("system_report.k_user_name", user_full_name()));
    if let Some(enforce) = read("/sys/fs/selinux/enforce") {
        rows.push(kv(
            "system_report.k_selinux",
            if enforce == "1" { "Enforcing" } else { "Permissive" },
        ));
    }
    if let Some(up) = uptime() {
        rows.push(kv("system_report.k_uptime", up));
    }
    vec![Block::Heading(t("system_report.sw_summary").to_string()), Block::Kv(1, rows)]
}

/// Paquete RPM que contiene un archivo: (nombre, versión, versión-revisión, arquitectura,
/// distribuidor, fecha de instalación).
#[derive(Debug, Clone, PartialEq)]
struct RpmInfo {
    name: String,
    version: String,
    full_version: String,
    arch: String,
    vendor: String,
    install_time: i64,
}

/// `rpm -qf` de varios archivos en una sola llamada. Responde una línea por archivo y en el
/// mismo orden; los que no son de ningún paquete dan un aviso, sin la marca `@@`.
fn rpm_owners(files: &[PathBuf]) -> Vec<Option<RpmInfo>> {
    if files.is_empty() {
        return Vec::new();
    }
    let mut args: Vec<String> = vec![
        "-qf".into(),
        "--qf".into(),
        "@@\t%{NAME}\t%{VERSION}\t%{VERSION}-%{RELEASE}\t%{ARCH}\t%{VENDOR}\t%{INSTALLTIME}\n".into(),
    ];
    args.extend(files.iter().map(|f| f.to_string_lossy().into_owned()));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_any_status("rpm", &refs).unwrap_or_default();
    let mut lines = out.lines().map(parse_rpm_line).collect::<Vec<_>>();
    // Si la salida no cuadra (versión de rpm distinta), no se asigna nada.
    if lines.len() != files.len() {
        lines = vec![None; files.len()];
    }
    lines
}

fn parse_rpm_line(line: &str) -> Option<RpmInfo> {
    let rest = line.strip_prefix("@@\t")?;
    let f: Vec<&str> = rest.split('\t').collect();
    if f.len() < 6 {
        return None;
    }
    let clean = |v: &str| if v == "(none)" { String::new() } else { v.to_string() };
    Some(RpmInfo {
        name: clean(f[0]),
        version: clean(f[1]),
        full_version: clean(f[2]),
        arch: clean(f[3]),
        vendor: clean(f[4]),
        install_time: f[5].trim().parse().unwrap_or(0),
    })
}

/// Ejecutable de la línea `Exec=` de un `.desktop` (sin `env VAR=…` ni los `%U`), buscado
/// en el `PATH` si no es una ruta.
fn resolve_exec(exec: &str) -> Option<PathBuf> {
    let mut words = exec.split_whitespace().map(|w| w.trim_matches('"'));
    let mut cmd = words.next()?;
    if cmd == "env" || cmd.ends_with("/env") {
        cmd = words.find(|w| !w.contains('=') && !w.starts_with('-'))?;
    }
    if cmd.contains('/') {
        let p = PathBuf::from(cmd);
        return p.exists().then_some(p);
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|d| d.join(cmd))
            .find(|p| p.is_file())
    })
}

/// Clase del ejecutable según su cabecera ELF (o `Script` si empieza por `#!`).
fn executable_class(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut head = [0u8; 20];
    let n = fs::File::open(path).and_then(|mut f| f.read(&mut head)).ok()?;
    if n >= 2 && &head[..2] == b"#!" {
        return Some(t("system_report.v_script").to_string());
    }
    if n < 20 || &head[..4] != b"\x7fELF" {
        return None;
    }
    let machine = u16::from_le_bytes([head[18], head[19]]);
    Some(
        match machine {
            0x3e => "x86_64",
            0xb7 => "aarch64",
            0x03 => "i686",
            0x28 => "armv7",
            0xf3 => "riscv64",
            _ => return None,
        }
        .to_string(),
    )
}

/// Fecha corta local como en macOS: `02/12/26, 11:44`.
fn short_datetime(unix: i64) -> String {
    glib::DateTime::from_unix_local(unix)
        .ok()
        .and_then(|d| d.format("%d/%m/%y, %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn mtime(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
}

/// `flatpak list`: versión, origen y arquitectura de cada aplicación por su id.
fn flatpak_apps() -> HashMap<String, (String, String, String)> {
    run("flatpak", &["list", "--app", "--columns=application,version,origin,arch"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 4).then(|| (f[0].to_string(), (f[1].to_string(), f[2].to_string(), f[3].to_string())))
        })
        .collect()
}

/// Aplicaciones como en macOS: una fila por aplicación con versión, origen (paquete de la
/// distribución, Flatpak, AppImage o instalación local), fecha y clase; el detalle debajo.
fn apps() -> Vec<Block> {
    let mut apps = malus_de_common::apps::index_applications();
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps.dedup_by(|a, b| a.desktop_file == b.desktop_file);

    let desktop_files: Vec<PathBuf> = apps.iter().map(|a| a.desktop_file.clone()).collect();
    let mut owners = rpm_owners(&desktop_files);
    // Los `.desktop` que no son de un paquete: el paquete de su ejecutable.
    let execs: Vec<Option<PathBuf>> = apps.iter().map(|a| resolve_exec(&a.exec)).collect();
    let pending: Vec<usize> = (0..apps.len())
        .filter(|&i| owners.get(i).is_none_or(|o| o.is_none()) && execs[i].is_some())
        .collect();
    let exec_paths: Vec<PathBuf> = pending.iter().filter_map(|&i| execs[i].clone()).collect();
    for (i, owner) in pending.iter().zip(rpm_owners(&exec_paths)) {
        if owner.is_some() {
            owners[*i] = owner;
        }
    }
    let flatpaks = flatpak_apps();

    let mut rows = Vec::new();
    for (i, app) in apps.iter().enumerate() {
        let desktop = app.desktop_file.to_string_lossy().into_owned();
        let exec = execs[i].clone();
        let owner = owners.get(i).cloned().flatten();
        let app_id = app
            .desktop_file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();

        let (version, full_version, source, time, class) = if let Some(o) = &owner {
            let source = if o.vendor.is_empty() { "RPM".to_string() } else { o.vendor.clone() };
            (o.version.clone(), o.full_version.clone(), source, Some(o.install_time), o.arch.clone())
        } else if desktop.contains("/flatpak/exports/") {
            let (v, origin, arch) = flatpaks.get(&app_id).cloned().unwrap_or_default();
            let origin = if origin.is_empty() { "flatpak".to_string() } else { origin };
            (
                v.clone(),
                v,
                tf("system_report.v_flatpak_fmt", &[("origin", &origin)]),
                mtime(&app.desktop_file),
                arch,
            )
        } else {
            let appimage = app.exec.to_lowercase().contains(".appimage");
            let source = t(if appimage {
                "system_report.v_appimage"
            } else if desktop.contains("/snapd/") {
                "system_report.v_snap"
            } else {
                "system_report.v_local_install"
            })
            .to_string();
            let target = exec.clone().unwrap_or_else(|| app.desktop_file.clone());
            let class = exec.as_deref().and_then(executable_class).unwrap_or_default();
            (String::new(), String::new(), source, mtime(&target), class)
        };
        let when = time.filter(|t| *t > 0).map(short_datetime).unwrap_or_default();

        let mut tree = Vec::new();
        if !full_version.is_empty() {
            tree.push(kv("system_report.k_version", full_version.clone()));
        }
        tree.push(kv("system_report.k_obtained_from", source.clone()));
        if !when.is_empty() {
            tree.push(kv("system_report.k_last_modified", when.clone()));
        }
        if !class.is_empty() {
            tree.push(kv("system_report.k_class", class.clone()));
        }
        if let Some(o) = &owner {
            tree.push(kv("system_report.k_package", o.name.clone()));
        }
        if !app.comment.is_empty() {
            tree.push(kv("system_report.k_description", app.comment.clone()));
        }
        let categories: Vec<&str> = app.categories.split(';').filter(|c| !c.is_empty()).collect();
        if !categories.is_empty() {
            tree.push(kv("system_report.k_categories", categories.join(", ")));
        }
        if let Some(e) = &exec {
            tree.push(kv("system_report.k_executable", e.to_string_lossy().into_owned()));
        }
        tree.push(kv("system_report.k_location", desktop.clone()));

        rows.push(MasterRow {
            cells: vec![app.name.clone(), version.clone(), source.clone(), when, class.clone()],
            keys: vec![
                SortKey::Text(app.name.to_lowercase()),
                SortKey::Text(version),
                SortKey::Text(source.to_lowercase()),
                SortKey::Num(time.unwrap_or(0).max(0) as u64),
                SortKey::Text(class),
            ],
            detail: vec![Block::Heading(format!("{}:", app.name)), Block::Tree(tree_level(0, tree))],
            title: app.name.clone(),
        });
    }
    if rows.is_empty() {
        return Vec::new();
    }
    vec![Block::MasterDetail(MasterDetail {
        headers: [
            "system_report.col_app_name",
            "system_report.col_version",
            "system_report.col_obtained_from",
            "system_report.col_last_modified",
            "system_report.col_class",
        ]
        .iter()
        .map(|k| t(k).to_string())
        .collect(),
        rows,
        sort: (0, true),
    })]
}

/// Cabeceras de una tabla a partir de sus claves de traducción.
fn headers(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| t(k).trim_end_matches(':').to_string()).collect()
}

/// Bloques de una tabla con detalle (vacío si no hay filas).
fn master(keys: &[&str], rows: Vec<MasterRow>, sort: (usize, bool)) -> Vec<Block> {
    if rows.is_empty() {
        return Vec::new();
    }
    vec![Block::MasterDetail(MasterDetail { headers: headers(keys), rows, sort })]
}

/// Fila de una tabla: título (primera celda), celdas, claves de orden y detalle en árbol.
fn master_row(cells: Vec<String>, keys: Vec<SortKey>, tree: Vec<(String, String)>) -> MasterRow {
    let title = cells.first().cloned().unwrap_or_default();
    MasterRow {
        detail: vec![Block::Heading(format!("{title}:")), Block::Tree(tree_level(0, tree))],
        title,
        cells,
        keys,
    }
}

fn text_key(v: &str) -> SortKey {
    SortKey::Text(v.to_lowercase())
}

/// Número de versión de la primera línea de `--version` (`rustc 1.83.0 (…)` → `1.83.0`).
fn version_token(line: &str) -> String {
    line.split_whitespace()
        .map(|w| w.trim_matches(|c: char| c == ',' || c == '(' || c == ')' || c == '"'))
        .map(|w| w.trim_start_matches("go").trim_start_matches('v'))
        .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()) && w.contains('.'))
        .unwrap_or("")
        .to_string()
}

/// Herramientas de desarrollo instaladas: versión, paquete y ubicación.
fn developer() -> Vec<Block> {
    let tools: &[(&str, &[&str])] = &[
        ("gcc", &["--version"]),
        ("clang", &["--version"]),
        ("rustc", &["--version"]),
        ("cargo", &["--version"]),
        ("python3", &["--version"]),
        ("node", &["--version"]),
        ("go", &["version"]),
        ("java", &["--version"]),
        ("ruby", &["--version"]),
        ("php", &["--version"]),
        ("dotnet", &["--version"]),
        ("git", &["--version"]),
        ("make", &["--version"]),
        ("cmake", &["--version"]),
        ("meson", &["--version"]),
        ("ninja", &["--version"]),
        ("gdb", &["--version"]),
    ];
    let found: Vec<(&str, PathBuf, String)> = tools
        .iter()
        .filter_map(|(cmd, args)| {
            let path = resolve_exec(cmd)?;
            let out = run(cmd, args)?;
            Some((*cmd, path, out.lines().next().unwrap_or("").trim().to_string()))
        })
        .collect();
    let paths: Vec<PathBuf> = found.iter().map(|(_, p, _)| p.clone()).collect();
    let owners = rpm_owners(&paths);
    let rows = found
        .iter()
        .enumerate()
        .map(|(i, (cmd, path, first))| {
            let version = Some(version_token(first)).filter(|v| !v.is_empty()).unwrap_or_else(|| first.clone());
            let owner = owners.get(i).cloned().flatten();
            let package = owner.as_ref().map(|o| o.name.clone()).unwrap_or_default();
            let location = path.to_string_lossy().into_owned();
            let mut tree = vec![kv("system_report.k_version", version.clone())];
            if let Some(o) = &owner {
                tree.push(kv("system_report.k_package", format!("{} {}", o.name, o.full_version)));
                if !o.vendor.is_empty() {
                    tree.push(kv("system_report.k_obtained_from", o.vendor.clone()));
                }
            }
            tree.push(kv("system_report.k_output", first.clone()));
            tree.push(kv("system_report.k_location", location.clone()));
            master_row(
                vec![cmd.to_string(), version.clone(), package.clone(), location.clone()],
                vec![text_key(cmd), text_key(&version), text_key(&package), text_key(&location)],
                tree,
            )
        })
        .collect();
    master(
        &["system_report.col_tool", "system_report.col_version", "system_report.col_package", "system_report.col_location"],
        rows,
        (0, true),
    )
}

/// `systemctl --user show` de varias unidades: un bloque `Clave=valor` por unidad.
fn systemd_user_show(units: &[String]) -> HashMap<String, HashMap<String, String>> {
    if units.is_empty() {
        return HashMap::new();
    }
    let mut args = vec![
        "--user".to_string(),
        "show".to_string(),
        "-p".to_string(),
        "Id,Description,FragmentPath,ActiveState,SubState".to_string(),
    ];
    args.extend(units.iter().cloned());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_any_status("systemctl", &refs).unwrap_or_default();
    let mut map = HashMap::new();
    for block in out.split("\n\n") {
        let fields: HashMap<String, String> = block
            .lines()
            .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
            .collect();
        if let Some(id) = fields.get("Id").cloned() {
            map.insert(id, fields);
        }
    }
    map
}

/// Elementos de arranque: los `.desktop` de autostart y los servicios de usuario activados.
fn startup_items() -> Vec<Block> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    let autostart = t("system_report.v_autostart").to_string();
    let enabled = t("system_report.v_enabled").to_string();
    for dir in [format!("{home}/.config/autostart"), "/etc/xdg/autostart".to_string()] {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            let file = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if !file.ends_with(".desktop") || !seen.insert(file.clone()) {
                continue;
            }
            let raw = read(&p).unwrap_or_default();
            let get = |key: &str| {
                raw.lines()
                    .find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string()))
                    .unwrap_or_default()
            };
            if get("Hidden=") == "true" {
                continue;
            }
            let name = Some(get("Name=")).filter(|n| !n.is_empty()).unwrap_or(file.clone());
            let location = p.to_string_lossy().to_string();
            let mut tree = vec![
                kv("system_report.k_type", autostart.clone()),
                kv("system_report.k_status", enabled.clone()),
                kv("system_report.k_command", get("Exec=")),
            ];
            if !get("Comment=").is_empty() {
                tree.push(kv("system_report.k_description", get("Comment=")));
            }
            let only = get("OnlyShowIn=");
            if !only.is_empty() {
                tree.push(kv("system_report.k_only_in", only.trim_end_matches(';').replace(';', ", ")));
            }
            tree.push(kv("system_report.k_location", location.clone()));
            rows.push(master_row(
                vec![name.clone(), autostart.clone(), enabled.clone(), location.clone()],
                vec![text_key(&name), text_key(&autostart), text_key(&enabled), text_key(&location)],
                tree,
            ));
        }
    }
    let units: Vec<String> = run(
        "systemctl",
        &["--user", "list-unit-files", "--state=enabled", "--no-legend", "--no-pager"],
    )
    .unwrap_or_default()
    .lines()
    .filter_map(|l| l.split_whitespace().next().map(str::to_string))
    .collect();
    let info = systemd_user_show(&units);
    let service = t("system_report.v_user_service").to_string();
    for unit in &units {
        let fields = info.get(unit);
        let get = |k: &str| fields.and_then(|f| f.get(k)).cloned().unwrap_or_default();
        let desc = get("Description");
        let name = if desc.is_empty() { unit.clone() } else { desc.clone() };
        let location = get("FragmentPath");
        let running = match (get("ActiveState").as_str(), get("SubState").as_str()) {
            ("", _) => String::new(),
            (a, "") => a.to_string(),
            (a, sub) => format!("{a} ({sub})"),
        };
        let mut tree = vec![
            kv("system_report.k_type", service.clone()),
            kv("system_report.k_unit", unit.clone()),
            kv("system_report.k_status", enabled.clone()),
        ];
        if !running.is_empty() {
            tree.push(kv("system_report.k_active_state", running));
        }
        if !location.is_empty() {
            tree.push(kv("system_report.k_location", location.clone()));
        }
        rows.push(master_row(
            vec![name.clone(), service.clone(), enabled.clone(), location.clone()],
            vec![text_key(&name), text_key(&service), text_key(&enabled), text_key(&location)],
            tree,
        ));
    }
    master(
        &["system_report.col_name", "system_report.col_type", "system_report.k_status", "system_report.col_location"],
        rows,
        (0, true),
    )
}

fn locale() -> Vec<Block> {
    let mut rows = Vec::new();
    let mut x11_layout = None;
    let mut vc_keymap = None;
    if let Some(status) = run("localectl", &["status"]) {
        for line in status.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("System Locale:") {
                rows.push(kv("system_report.k_system_locale", v.trim()));
            } else if let Some(v) = line.strip_prefix("X11 Layout:") {
                x11_layout = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("VC Keymap:") {
                vc_keymap = Some(v.trim().to_string());
            }
        }
        if let Some(layout) = x11_layout.or(vc_keymap) {
            rows.push(kv("system_report.k_keyboard", layout));
        }
    } else if let Ok(lang) = std::env::var("LANG") {
        rows.push(kv("system_report.k_system_locale", lang));
    }
    let lang = match malus_de_common::i18n::current_language() {
        malus_de_common::i18n::Language::Es => "Español",
        _ => "English",
    };
    rows.push(kv("system_report.k_ui_language", lang));
    if let Some(tz) = fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_string_lossy().split("zoneinfo/").nth(1).map(str::to_string))
    {
        rows.push(kv("system_report.k_timezone", tz));
    }
    if let Ok(now) = glib::DateTime::now_local() {
        if let Ok(s) = now.format("%c") {
            rows.push(kv("system_report.k_date_sample", s.to_string()));
        }
    }
    vec![Block::Kv(0, rows)]
}

/// Paquetes RPM instalados, del más reciente al más antiguo.
fn installs() -> Vec<Block> {
    let Some(out) = run(
        "rpm",
        &[
            "-qa",
            "--qf",
            "%{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\t%{INSTALLTIME}\t%{VENDOR}\t%{SIZE}\t%{SUMMARY}\n",
        ],
    ) else {
        return Vec::new();
    };
    let rows = out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(7, '\t').collect();
            if f.len() < 7 {
                return None;
            }
            let clean = |v: &str| if v == "(none)" { String::new() } else { v.to_string() };
            let when: i64 = f[3].parse().unwrap_or(0);
            let size: u64 = f[5].parse().unwrap_or(0);
            let vendor = clean(f[4]);
            let date = short_datetime(when);
            let mut tree = vec![
                kv("system_report.k_version", f[1]),
                kv("system_report.k_install_date", date.clone()),
            ];
            if !vendor.is_empty() {
                tree.push(kv("system_report.k_obtained_from", vendor.clone()));
            }
            tree.push(kv("system_report.k_architecture", f[2]));
            tree.push(kv("system_report.k_size", bytes_detail(size)));
            tree.push(kv("system_report.k_description", clean(f[6])));
            Some(master_row(
                vec![f[0].to_string(), f[1].to_string(), date, vendor.clone(), format_bytes(size)],
                vec![
                    text_key(f[0]),
                    text_key(f[1]),
                    SortKey::Num(when.max(0) as u64),
                    text_key(&vendor),
                    SortKey::Num(size),
                ],
                tree,
            ))
        })
        .collect();
    master(
        &[
            "system_report.col_package",
            "system_report.col_version",
            "system_report.col_install_date",
            "system_report.col_obtained_from",
            "system_report.col_size",
        ],
        rows,
        (2, false),
    )
}

/// `modinfo` de varios módulos en una llamada, por nombre de módulo.
fn modinfo_all(names: &[String]) -> HashMap<String, BTreeMap<String, Vec<String>>> {
    if names.is_empty() {
        return HashMap::new();
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let out = run_any_status("modinfo", &refs).unwrap_or_default();
    let mut map = HashMap::new();
    let mut cur: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut flush = |cur: &mut BTreeMap<String, Vec<String>>| {
        if let Some(name) = cur.get("name").and_then(|v| v.first()).cloned() {
            map.insert(name.replace('-', "_"), std::mem::take(cur));
        } else {
            cur.clear();
        }
    };
    for line in out.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let k = k.trim().to_string();
        if k == "filename" && !cur.is_empty() {
            flush(&mut cur);
        }
        cur.entry(k).or_default().push(v.trim().to_string());
    }
    flush(&mut cur);
    map
}

/// Módulos del núcleo cargados, con su descripción de `modinfo`.
fn kernel_modules() -> Vec<Block> {
    let loaded: Vec<(String, u64, String)> = read("/proc/modules")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split_whitespace().collect();
            if p.len() < 4 {
                return None;
            }
            let used = p[3].trim_end_matches(',').replace(',', ", ");
            Some((p[0].to_string(), p[1].parse().unwrap_or(0), if used == "-" { String::new() } else { used }))
        })
        .collect();
    let names: Vec<String> = loaded.iter().map(|(n, _, _)| n.clone()).collect();
    let info = modinfo_all(&names);
    let rows = loaded
        .into_iter()
        .map(|(name, size, used)| {
            let m = info.get(&name);
            let first = |k: &str| m.and_then(|m| m.get(k)).and_then(|v| v.first()).cloned().unwrap_or_default();
            let desc = first("description");
            let mut tree = Vec::new();
            if !desc.is_empty() {
                tree.push(kv("system_report.k_description", desc.clone()));
            }
            for (key, field) in [
                ("system_report.k_version", "version"),
                ("system_report.k_author", "author"),
                ("system_report.k_license", "license"),
            ] {
                let v = m.and_then(|m| m.get(field)).map(|v| v.join(", ")).unwrap_or_default();
                if !v.is_empty() {
                    tree.push(kv(key, v));
                }
            }
            tree.push(kv("system_report.k_size", bytes_detail(size)));
            if !used.is_empty() {
                tree.push(kv("system_report.k_used_by", used.clone()));
            }
            let depends = first("depends");
            if !depends.is_empty() {
                tree.push(kv("system_report.k_depends", depends.replace(',', ", ")));
            }
            let file = first("filename");
            if !file.is_empty() {
                tree.push(kv("system_report.k_file", file));
            }
            master_row(
                vec![name.clone(), desc.clone(), format_bytes(size), used.clone()],
                vec![text_key(&name), text_key(&desc), SortKey::Num(size), text_key(&used)],
                tree,
            )
        })
        .collect();
    master(
        &[
            "system_report.col_name",
            "system_report.col_description",
            "system_report.col_size",
            "system_report.col_used_by",
        ],
        rows,
        (0, true),
    )
}

/// Texto de un campo de `journalctl -o json`: cadena, o lista de bytes si no es UTF-8 válido.
fn journal_text(v: Option<&serde_json::Value>) -> String {
    match v {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(bytes)) => String::from_utf8_lossy(
            &bytes.iter().filter_map(|b| b.as_u64().map(|b| b as u8)).collect::<Vec<u8>>(),
        )
        .into_owned(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

/// Errores del arranque actual (`journalctl -p 3`), del más reciente al más antiguo.
fn logs() -> Vec<Block> {
    let out = run("journalctl", &["-b", "-p", "3", "-n", "300", "--no-pager", "-o", "json"]).unwrap_or_default();
    let rows = out
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .map(|e| {
            let field = |k: &str| journal_text(e.get(k));
            let micros: i64 = field("__REALTIME_TIMESTAMP").parse().unwrap_or(0);
            let secs = micros / 1_000_000;
            let process = [field("SYSLOG_IDENTIFIER"), field("_COMM")]
                .into_iter()
                .find(|v| !v.is_empty())
                .unwrap_or_else(|| "?".into());
            let prio: u8 = field("PRIORITY").parse().unwrap_or(3);
            let prio_label = t(&format!("system_report.prio_{}", prio.min(4))).to_string();
            let message = field("MESSAGE");
            let date = short_datetime(secs);
            let long_date = glib::DateTime::from_unix_local(secs)
                .ok()
                .and_then(|d| d.format("%d/%m/%y, %H:%M:%S").ok())
                .map(|s| s.to_string())
                .unwrap_or_default();
            let mut tree = vec![
                kv("system_report.k_date", long_date),
                kv("system_report.k_process", process.clone()),
            ];
            for (key, f) in [
                ("system_report.k_pid", "_PID"),
                ("system_report.k_unit", "_SYSTEMD_UNIT"),
                ("system_report.k_executable", "_EXE"),
            ] {
                let v = field(f);
                if !v.is_empty() {
                    tree.push(kv(key, v));
                }
            }
            tree.push(kv("system_report.k_priority", prio_label.clone()));
            let first_line = message.lines().next().unwrap_or("").to_string();
            let mut row = master_row(
                vec![date, process.clone(), prio_label.clone(), first_line],
                vec![SortKey::Num(micros.max(0) as u64), text_key(&process), SortKey::Num(prio as u64), text_key(&message)],
                tree,
            );
            // El título es el proceso (no la fecha) y el mensaje completo va al final.
            row.title = process.clone();
            row.detail[0] = Block::Heading(format!("{process}:"));
            row.detail.push(Block::Mono(message));
            row
        })
        .collect();
    master(
        &[
            "system_report.col_when",
            "system_report.col_process",
            "system_report.col_priority",
            "system_report.col_message",
        ],
        rows,
        (0, false),
    )
}

/// Familias tipográficas con sus estilos, formatos y archivos.
fn fonts() -> Vec<Block> {
    let Some(out) = run("fc-list", &["--format", "%{family[0]}\t%{style[0]}\t%{fontformat}\t%{file}\n"]) else {
        return Vec::new();
    };
    #[derive(Default)]
    struct Family {
        styles: BTreeSet<String>,
        formats: BTreeSet<String>,
        files: BTreeSet<String>,
    }
    let mut families: BTreeMap<String, Family> = BTreeMap::new();
    for line in out.lines() {
        let f: Vec<&str> = line.splitn(4, '\t').collect();
        let Some(name) = f.first().filter(|n| !n.is_empty()) else { continue };
        let fam = families.entry(name.to_string()).or_default();
        if let Some(s) = f.get(1).filter(|s| !s.is_empty()) {
            fam.styles.insert(s.to_string());
        }
        if let Some(s) = f.get(2).filter(|s| !s.is_empty()) {
            fam.formats.insert(s.to_string());
        }
        if let Some(s) = f.get(3).filter(|s| !s.is_empty()) {
            fam.files.insert(s.to_string());
        }
    }
    let rows = families
        .into_iter()
        .map(|(name, fam)| {
            let styles: Vec<String> = fam.styles.into_iter().collect();
            let formats = fam.formats.into_iter().collect::<Vec<_>>().join(", ");
            let folder = fam
                .files
                .iter()
                .next()
                .and_then(|f| Path::new(f).parent().map(|p| p.to_string_lossy().into_owned()))
                .unwrap_or_default();
            let files: Vec<String> = fam.files.into_iter().collect();
            let tree = vec![
                kv("system_report.k_styles", styles.join(", ")),
                kv("system_report.k_format", formats.clone()),
                kv("system_report.k_files", files.join("\n")),
            ];
            master_row(
                vec![name.clone(), styles.len().to_string(), formats.clone(), folder.clone()],
                vec![text_key(&name), SortKey::Num(styles.len() as u64), text_key(&formats), text_key(&folder)],
                tree,
            )
        })
        .collect();
    master(
        &[
            "system_report.col_family",
            "system_report.col_styles",
            "system_report.col_format",
            "system_report.col_location",
        ],
        rows,
        (0, true),
    )
}

fn virtualization() -> Vec<Block> {
    let detected = run("systemd-detect-virt", &[])
        .map(|s| s.trim().to_string())
        .filter(|s| s != "none")
        .unwrap_or_else(|| t("system_report.v_none").to_string());
    let (_, _, _, flags) = cpu_info();
    let ext = if flags.iter().any(|f| f == "vmx") {
        "VT-x".to_string()
    } else if flags.iter().any(|f| f == "svm") {
        "AMD-V".to_string()
    } else {
        t("system_report.v_none").to_string()
    };
    let tools: Vec<&str> = ["podman", "docker", "virsh", "qemu-system-x86_64", "VBoxManage", "toolbox", "distrobox"]
        .into_iter()
        .filter(|tool| {
            std::env::var("PATH")
                .unwrap_or_default()
                .split(':')
                .any(|dir| Path::new(dir).join(tool).exists())
        })
        .collect();
    let mut rows = vec![
        kv("system_report.k_virt_detected", detected),
        kv("system_report.k_virt_ext", ext),
        kv("system_report.k_kvm", yes_no(Path::new("/dev/kvm").exists())),
    ];
    if !tools.is_empty() {
        rows.push(kv("system_report.k_tools", tools.join(", ")));
    }
    vec![Block::Kv(0, rows)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pairs_reads_lsblk_lines() {
        let m = parse_pairs(r#"NAME="nvme0n1" SIZE="512110190592" TYPE="disk" MODEL="Samsung SSD 980""#);
        assert_eq!(m.get("NAME").map(String::as_str), Some("nvme0n1"));
        assert_eq!(m.get("MODEL").map(String::as_str), Some("Samsung SSD 980"));
        assert_eq!(m.get("TYPE").map(String::as_str), Some("disk"));
    }

    #[test]
    fn nmcli_fields_respect_escapes() {
        let f = nmcli_fields(r"*:Mi\:Red:6:130 Mbit/s:70:WPA2:wlp3s0");
        assert_eq!(f[1], "Mi:Red");
        assert_eq!(f.len(), 7);
    }

    #[test]
    fn storage_helpers() {
        assert_eq!(unescape_lsblk("/home\\x0a/"), "/home\n/");
        assert_eq!(unescape_lsblk("/run/media/Mi\\x20Disco"), "/run/media/Mi Disco");
        let dev: HashMap<String, String> = [("NAME", "nvme0n1p2"), ("LABEL", "fedora")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(volume_title(&dev, "/", 2), "fedora");
        assert_eq!(volume_title(&dev, "/home", 2), "fedora - home");
        assert_eq!(volume_title(&dev, "/boot", 1), "fedora");
        let unlabeled: HashMap<String, String> =
            [("NAME".to_string(), "nvme0n1p1".to_string())].into_iter().collect();
        assert_eq!(volume_title(&unlabeled, "/boot/efi", 1), "efi");
        assert_eq!(volume_title(&unlabeled, "/", 1), "nvme0n1p1");
    }

    #[test]
    fn nmcli_device_blocks() {
        let out = "GENERAL.DEVICE:wlp4s0\nGENERAL.TYPE:wifi\nGENERAL.HWADDR:AA\\:BB\\:CC\\:DD\\:EE\\:FF\n\
                   IP4.ADDRESS[2]:10.0.0.2/24\nIP4.ADDRESS[1]:192.168.1.21/24\n\n\
                   GENERAL.DEVICE:enp6s0\nGENERAL.TYPE:ethernet\nGENERAL.STATE:20 (unavailable)\n";
        let devs = parse_nmcli_devices(out);
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0]["GENERAL.HWADDR"], "AA:BB:CC:DD:EE:FF");
        assert_eq!(nm_list(&devs[0], "IP4.ADDRESS"), vec!["192.168.1.21/24", "10.0.0.2/24"]);
        assert_eq!(devs[1]["GENERAL.DEVICE"], "enp6s0");
    }

    #[test]
    fn version_tokens() {
        assert_eq!(version_token("rustc 1.83.0 (90b35a623 2024-11-26)"), "1.83.0");
        assert_eq!(version_token("go version go1.22.5 linux/amd64"), "1.22.5");
        assert_eq!(version_token("v20.11.1"), "20.11.1");
        assert_eq!(version_token("Python 3.13.1"), "3.13.1");
        assert_eq!(version_token("sin versión"), "");
    }

    #[test]
    fn app_helpers() {
        let line = "@@\tbtop\t1.4.7\t1.4.7-2.fc45\tx86_64\tFedora Project\t1796394804";
        let info = parse_rpm_line(line).unwrap();
        assert_eq!(info.name, "btop");
        assert_eq!(info.full_version, "1.4.7-2.fc45");
        assert_eq!(info.vendor, "Fedora Project");
        assert_eq!(parse_rpm_line("el archivo /x.desktop no es propiedad de ningún paquete"), None);
        assert_eq!(resolve_exec("env FOO=1 sh %U"), Some(PathBuf::from("/usr/bin/sh")).filter(|p| p.exists()).or_else(|| resolve_exec("sh")));
        assert_eq!(executable_class(Path::new("/usr/bin/sh")).as_deref().map(|c| !c.is_empty()), Some(true));
    }

    #[test]
    fn master_detail_sorts_sizes_by_bytes() {
        let row = |name: &str, bytes: u64| MasterRow {
            title: name.into(),
            cells: vec![name.into(), format_bytes(bytes)],
            keys: vec![SortKey::Text(name.into()), SortKey::Num(bytes)],
            detail: Vec::new(),
        };
        // «9 GB» va antes que «10 GB» aunque como texto sería al revés.
        let rows = vec![row("b", 10_000_000_000), row("a", 9_000_000_000), row("c", 512)];
        assert_eq!(sorted_rows(&rows, 0, true), vec![1, 0, 2]);
        assert_eq!(sorted_rows(&rows, 1, true), vec![2, 1, 0]);
        assert_eq!(sorted_rows(&rows, 1, false), vec![0, 1, 2]);
    }

    #[test]
    fn format_bytes_uses_decimal_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2_000_000_000), "2 GB");
        assert_eq!(format_bytes(1_500_000), "1.50 MB");
    }

    #[test]
    fn placeholders_are_detected() {
        assert!(is_placeholder("System Product Name"));
        assert!(is_placeholder("To Be Filled By O.E.M."));
        assert!(!is_placeholder("ThinkPad X1 Carbon"));
    }

    /// Recorre todas las secciones en este equipo (lento: ejecuta `rpm`, `journalctl`…).
    #[test]
    #[ignore]
    fn collect_every_section_on_this_machine() {
        for (group, _, _, items) in GROUPS {
            for section in std::iter::once(*group).chain(items.iter().map(|(s, _, _)| *s)) {
                let start = std::time::Instant::now();
                let blocks = collect(section);
                eprintln!("{section:?}: {} bloques en {:?}", blocks.len(), start.elapsed());
                for b in blocks.iter().take(4) {
                    eprintln!("    {:.160}", format!("{b:?}"));
                }
            }
        }
    }

    #[test]
    fn every_section_has_a_breadcrumb() {
        for (group, _, _, items) in GROUPS {
            assert_eq!(breadcrumb(*group).len(), 1);
            for (s, _, _) in items.iter() {
                assert_eq!(breadcrumb(*s).len(), 2);
            }
        }
    }
}
