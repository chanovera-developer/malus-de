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
use std::path::Path;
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
    /// Texto monoespaciado (registros).
    Mono(String),
    /// Nota en gris.
    Note(String),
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
        win.present();
        return;
    }
    let win = build_window(app);
    REPORT_WINDOW.with(|w| *w.borrow_mut() = Some(win.downgrade()));
    win.present();
}

struct ReportUi {
    content: GtkBox,
    footer_path: Label,
    cache: HashMap<Section, Vec<Block>>,
    current: Section,
    /// Recopilación en curso: evita pintar una respuesta que ya no corresponde.
    generation: u64,
}

fn build_window(app: &gtk4::Application) -> gtk4::Window {
    use malus_de_common::sidebar_window::{SidebarWindow, SidebarWindowSpec};

    let win = SidebarWindow::new(
        app,
        &SidebarWindowSpec {
            title: t("system_report.window_title").to_string(),
            width: 1000,
            height: 760,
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
        u.footer_path.set_label(&path.join("  ›  "));
        if force {
            u.cache.remove(&section);
        }
        if let Some(blocks) = u.cache.get(&section) {
            render_blocks(&u.content, blocks);
            return;
        }
        (u.content.clone(), u.generation)
    };
    clear(&content);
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
            render_blocks(&u.content, &blocks);
        }
    });
}

fn clear(container: &GtkBox) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn render_blocks(content: &GtkBox, blocks: &[Block]) {
    clear(content);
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
            Block::Note(text) => content.append(
                &Label::builder()
                    .label(text)
                    .css_classes(["dim-label"])
                    .xalign(0.0)
                    .wrap(true)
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

fn kv(key: &str, value: impl Into<String>) -> (String, String) {
    (t(key).to_string(), value.into())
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
        &["-P", "-b", "-o", "NAME,PKNAME,SIZE,TYPE,FSTYPE,MOUNTPOINT,MODEL,TRAN,ROTA,LABEL,FSAVAIL,FSUSED,REV,SERIAL"],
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

fn storage() -> Vec<Block> {
    let devices = lsblk();
    let mut blocks = Vec::new();
    for disk in devices.iter().filter(|d| d.get("TYPE").map(String::as_str) == Some("disk")) {
        let name = disk.get("NAME").cloned().unwrap_or_default();
        if name.starts_with("zram") || name.starts_with("loop") {
            continue;
        }
        let model = disk.get("MODEL").filter(|m| !m.is_empty()).cloned().unwrap_or_else(|| name.clone());
        let mut rows = vec![kv("system_report.k_device", format!("/dev/{name}"))];
        if let Some(size) = disk.get("SIZE").and_then(|s| s.parse().ok()) {
            rows.push(kv("system_report.k_capacity", format_bytes(size)));
        }
        if let Some(tran) = disk.get("TRAN").filter(|v| !v.is_empty()) {
            rows.push(kv("system_report.k_protocol", tran.to_uppercase()));
        }
        if let Some(rota) = disk.get("ROTA") {
            rows.push(kv(
                "system_report.k_media_type",
                t(if rota == "1" { "system_report.v_hdd" } else { "system_report.v_ssd" }),
            ));
        }
        blocks.push(Block::Sub(model));
        blocks.push(Block::Kv(2, rows));
        for part in devices.iter().filter(|d| d.get("PKNAME") == Some(&name)) {
            let mount = part.get("MOUNTPOINT").cloned().unwrap_or_default();
            let mut prows = Vec::new();
            if let Some(size) = part.get("SIZE").and_then(|s| s.parse().ok()) {
                prows.push(kv("system_report.k_capacity", format_bytes(size)));
            }
            if let Some(v) = part.get("FSAVAIL").and_then(|s| s.parse().ok()) {
                prows.push(kv("system_report.k_available", format_bytes(v)));
            }
            if let Some(v) = part.get("FSUSED").and_then(|s| s.parse().ok()) {
                prows.push(kv("system_report.k_used", format_bytes(v)));
            }
            if !mount.is_empty() {
                prows.push(kv("system_report.k_mount_point", mount));
            }
            if let Some(fs) = part.get("FSTYPE").filter(|v| !v.is_empty()) {
                prows.push(kv("system_report.k_file_system", fs.clone()));
            }
            if let Some(l) = part.get("LABEL").filter(|v| !v.is_empty()) {
                prows.push(kv("system_report.k_label", l.clone()));
            }
            prows.insert(
                0,
                kv("system_report.k_device", format!("/dev/{}", part.get("NAME").cloned().unwrap_or_default())),
            );
            blocks.push(Block::Kv(3, prows));
        }
    }
    blocks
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

fn network_summary() -> Vec<Block> {
    let ips = ip_addresses();
    let mut blocks = vec![Block::Heading(t("system_report.net_summary").to_string())];
    for (iface, wireless) in physical_interfaces() {
        blocks.push(Block::Sub(iface.clone()));
        let mut rows = vec![kv("system_report.k_type", if wireless { "Wi-Fi" } else { "Ethernet" })];
        rows.extend(interface_rows(&iface, &ips));
        blocks.push(Block::Kv(2, rows));
    }
    let dns: Vec<String> = read("/etc/resolv.conf")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("nameserver").map(|v| v.trim().to_string()))
        .collect();
    if !dns.is_empty() {
        blocks.push(Block::Kv(1, vec![kv("system_report.k_dns", dns.join("\n"))]));
    }
    blocks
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

fn apps() -> Vec<Block> {
    let mut apps = malus_de_common::apps::index_applications();
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps.dedup_by(|a, b| a.desktop_file == b.desktop_file);
    let rows: Vec<Vec<String>> = apps
        .iter()
        .map(|a| vec![a.name.clone(), a.desktop_file.to_string_lossy().to_string()])
        .collect();
    vec![
        Block::Note(tf("system_report.apps_count_fmt", &[("count", &rows.len().to_string())])),
        Block::Table(
            vec![t("system_report.col_name").to_string(), t("system_report.col_location").to_string()],
            rows,
        ),
    ]
}

fn developer() -> Vec<Block> {
    let tools: &[(&str, &[&str])] = &[
        ("gcc", &["--version"]),
        ("clang", &["--version"]),
        ("rustc", &["--version"]),
        ("cargo", &["--version"]),
        ("python3", &["--version"]),
        ("node", &["--version"]),
        ("go", &["version"]),
        ("java", &["-version"]),
        ("git", &["--version"]),
        ("make", &["--version"]),
        ("cmake", &["--version"]),
        ("meson", &["--version"]),
    ];
    let rows: Vec<Vec<String>> = tools
        .iter()
        .filter_map(|(cmd, args)| {
            let out = run(cmd, args)?;
            Some(vec![cmd.to_string(), out.lines().next().unwrap_or("").trim().to_string()])
        })
        .collect();
    if rows.is_empty() {
        return Vec::new();
    }
    vec![Block::Table(
        vec![t("system_report.col_name").to_string(), t("system_report.col_version").to_string()],
        rows,
    )]
}

fn startup_items() -> Vec<Block> {
    let mut blocks = Vec::new();
    let home = std::env::var("HOME").unwrap_or_default();
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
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
            rows.push(vec![name, get("Exec="), p.to_string_lossy().to_string()]);
        }
    }
    if !rows.is_empty() {
        blocks.push(Block::Heading(t("system_report.startup_autostart").to_string()));
        blocks.push(Block::Table(
            vec![
                t("system_report.col_name").to_string(),
                t("system_report.col_command").to_string(),
                t("system_report.col_location").to_string(),
            ],
            rows,
        ));
    }
    if let Some(units) = run(
        "systemctl",
        &["--user", "list-unit-files", "--state=enabled", "--no-legend", "--no-pager"],
    ) {
        let rows: Vec<Vec<String>> = units
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                Some(vec![it.next()?.to_string(), it.next().unwrap_or("").to_string()])
            })
            .collect();
        if !rows.is_empty() {
            blocks.push(Block::Heading(t("system_report.startup_user_units").to_string()));
            blocks.push(Block::Table(
                vec![t("system_report.col_unit").to_string(), t("system_report.k_status").trim_end_matches(':').to_string()],
                rows,
            ));
        }
    }
    blocks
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

fn installs() -> Vec<Block> {
    let Some(out) = run("rpm", &["-qa", "--last"]) else {
        return Vec::new();
    };
    let rows: Vec<Vec<String>> = out
        .lines()
        .take(500)
        .filter_map(|l| {
            let (pkg, date) = l.split_once(char::is_whitespace)?;
            Some(vec![pkg.to_string(), date.trim().to_string()])
        })
        .collect();
    vec![
        Block::Note(t("system_report.installs_rpm_note").to_string()),
        Block::Table(
            vec![t("system_report.col_package").to_string(), t("system_report.col_date").to_string()],
            rows,
        ),
    ]
}

fn kernel_modules() -> Vec<Block> {
    let mut rows: Vec<Vec<String>> = read("/proc/modules")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split_whitespace().collect();
            if p.len() < 4 {
                return None;
            }
            let size = p[1].parse::<u64>().map(format_bytes).unwrap_or_default();
            let used = p[3].trim_end_matches(',').replace(',', ", ");
            Some(vec![p[0].to_string(), size, if used == "-" { String::new() } else { used }])
        })
        .collect();
    rows.sort();
    vec![
        Block::Note(tf("system_report.modules_count_fmt", &[("count", &rows.len().to_string())])),
        Block::Table(
            vec![
                t("system_report.col_name").to_string(),
                t("system_report.col_size").to_string(),
                t("system_report.col_used_by").to_string(),
            ],
            rows,
        ),
    ]
}

fn logs() -> Vec<Block> {
    let out = run("journalctl", &["-b", "-p", "3", "-n", "150", "--no-pager", "-o", "short"])
        .unwrap_or_default();
    if out.trim().is_empty() {
        return Vec::new();
    }
    vec![Block::Heading(t("system_report.logs_errors_boot").to_string()), Block::Mono(out.trim_end().to_string())]
}

fn fonts() -> Vec<Block> {
    let Some(out) = run("fc-list", &["--format", "%{family[0]}\t%{style[0]}\n"]) else {
        return Vec::new();
    };
    let mut families: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for line in out.lines() {
        let (family, style) = line.split_once('\t').unwrap_or((line, ""));
        if family.is_empty() {
            continue;
        }
        families.entry(family.to_string()).or_default().insert(style.to_string());
    }
    let rows: Vec<Vec<String>> = families
        .into_iter()
        .map(|(f, styles)| {
            let list: Vec<String> = styles.into_iter().filter(|s| !s.is_empty()).collect();
            vec![f, list.join(", ")]
        })
        .collect();
    vec![
        Block::Note(tf("system_report.fonts_count_fmt", &[("count", &rows.len().to_string())])),
        Block::Table(
            vec![t("system_report.col_name").to_string(), t("system_report.col_styles").to_string()],
            rows,
        ),
    ]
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
