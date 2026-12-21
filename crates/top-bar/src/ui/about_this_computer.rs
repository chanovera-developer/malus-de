//! Ventana «Acerca de este equipo» del menú principal.
//!
//! Replica la composición del panel equivalente de macOS: ilustración del equipo, nombre del
//! modelo en grande, tabla de dos columnas (etiqueta a la derecha / valor a la izquierda), botón
//! «Más información…» y pie con licencia y copyright. Todos los datos se leen del sistema real.

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, ContentFit, EventControllerKey, Grid, Justification, Label,
    Orientation, PackType, Picture, Window, WindowControls, WindowHandle,
};
use libadwaita as adw;
use malus_de_common::i18n::t;
use std::cell::RefCell;
use std::fs;
use std::process::Command;

const LAPTOP_SVG: &str = include_str!("../../../../data/icons/about-laptop.svg");
const DESKTOP_SVG: &str = include_str!("../../../../data/icons/about-desktop.svg");
const LICENSE_URL: &str = "https://www.gnu.org/licenses/gpl-3.0.html";
const DMI_DIR: &str = "/sys/class/dmi/id";

thread_local! {
    static ABOUT_WINDOW: RefCell<Option<glib::WeakRef<Window>>> = const { RefCell::new(None) };
}

/// Datos mostrados en la ventana, ya formateados.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ComputerInfo {
    model: String,
    is_laptop: bool,
    chip: String,
    memory: String,
    startup_disk: String,
    serial: String,
    os: String,
}

// ---------------------------------------------------------------------------
// Lectura del sistema
// ---------------------------------------------------------------------------

fn read_trimmed(path: &str) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_dmi(field: &str) -> Option<String> {
    read_trimmed(&format!("{DMI_DIR}/{field}")).filter(|v| !is_dmi_placeholder(v))
}

/// Valores de relleno que los fabricantes dejan en la tabla DMI cuando no la personalizan.
fn is_dmi_placeholder(value: &str) -> bool {
    let v = value.trim().to_ascii_lowercase();
    v.is_empty()
        || v.contains("to be filled")
        || v.contains("system product name")
        || v.contains("system version")
        || v.contains("system serial number")
        || v.contains("default string")
        || v.contains("not specified")
        || v.contains("not applicable")
        || v == "none"
        || v == "o.e.m."
        || v == "oem"
        || v.chars().all(|c| c == '0' || c == ' ')
}

/// `chassis_type` de SMBIOS: portátiles, notebooks, convertibles, desmontables y tabletas.
fn chassis_is_laptop(chassis_type: &str) -> bool {
    matches!(
        chassis_type.trim().parse::<u32>().unwrap_or(0),
        8 | 9 | 10 | 11 | 14 | 30 | 31 | 32
    )
}

/// Nombre comercial del equipo; si el producto no está definido, usa la placa base.
fn resolve_model_name() -> String {
    let vendor = read_dmi("sys_vendor");
    // Lenovo guarda el nombre comercial en product_version (p. ej. «ThinkPad X1 Carbon»).
    let product = read_dmi("product_version")
        .filter(|_| vendor.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("LENOVO")))
        .or_else(|| read_dmi("product_name"));
    compose_model_name(
        vendor.as_deref(),
        product.as_deref(),
        read_dmi("board_vendor").as_deref(),
        read_dmi("board_name").as_deref(),
    )
    .or_else(|| read_trimmed("/etc/hostname"))
    .unwrap_or_else(|| t("apple_menu.about_default_model").to_string())
}

fn compose_model_name(
    vendor: Option<&str>,
    product: Option<&str>,
    board_vendor: Option<&str>,
    board_name: Option<&str>,
) -> Option<String> {
    let join = |brand: Option<&str>, name: &str| -> String {
        let brand = brand.map(short_vendor_name).unwrap_or_default();
        if brand.is_empty() || name.to_ascii_lowercase().starts_with(&brand.to_ascii_lowercase()) {
            name.to_string()
        } else {
            format!("{brand} {name}")
        }
    };
    if let Some(p) = product {
        return Some(join(vendor, p));
    }
    board_name.map(|b| join(board_vendor.or(vendor), b))
}

fn short_vendor_name(vendor: &str) -> String {
    let lower = vendor.to_ascii_lowercase();
    if lower.starts_with("asustek") {
        "ASUS".to_string()
    } else if lower.starts_with("micro-star") {
        "MSI".to_string()
    } else if lower.starts_with("hewlett") {
        "HP".to_string()
    } else if lower.starts_with("gigabyte") {
        "Gigabyte".to_string()
    } else if lower == "lenovo" {
        "Lenovo".to_string()
    } else {
        vendor
            .trim_end_matches(" Inc.")
            .trim_end_matches(" Inc")
            .trim_end_matches(" Corporation")
            .trim_end_matches(" Co., Ltd.")
            .trim()
            .to_string()
    }
}

/// Simplifica el nombre de la CPU a su forma comercial corta.
fn clean_cpu_name(raw: &str) -> String {
    let mut s = raw
        .replace("(R)", "")
        .replace("(r)", "")
        .replace("(TM)", "")
        .replace("(tm)", "")
        .replace(" CPU", "");
    for cut in [" with ", " @ ", " w/ "] {
        if let Some(idx) = s.find(cut) {
            s.truncate(idx);
        }
    }
    // «… 8-Core Processor» / «… Processor»
    let words: Vec<&str> = s.split_whitespace().collect();
    let keep: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| {
            let lw = w.to_ascii_lowercase();
            lw != "processor" && !lw.ends_with("-core")
        })
        .collect();
    keep.join(" ")
}

fn parse_cpu_model(cpuinfo: &str) -> Option<String> {
    cpuinfo.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        let k = k.trim();
        // x86 usa «model name»; algunas placas ARM sólo exponen «Hardware» o «Model».
        if k == "model name" || k == "Hardware" || k == "Model" {
            let v = clean_cpu_name(v.trim());
            (!v.is_empty()).then_some(v)
        } else {
            None
        }
    })
}

fn parse_mem_total(meminfo: &str) -> Option<String> {
    let kb: f64 = meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    // MemTotal descuenta la memoria reservada por el kernel/GPU: redondear a la capacidad
    // instalada típica (potencia de dos o múltiplo de 4 GB).
    let gib = kb / (1024.0 * 1024.0);
    let installed = [2u64, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512]
        .into_iter()
        .find(|&c| gib <= c as f64)
        .unwrap_or_else(|| gib.ceil() as u64);
    Some(format!("{installed} GB"))
}

fn parse_os_release(raw: &str) -> Option<String> {
    let get = |key: &str| {
        raw.lines().find_map(|l| {
            l.strip_prefix(key)
                .and_then(|r| r.strip_prefix('='))
                .map(|v| v.trim().trim_matches('"').trim_matches('\'').to_string())
                .filter(|v| !v.is_empty())
        })
    };
    match (get("NAME"), get("VERSION_ID")) {
        (Some(name), Some(ver)) => Some(format!("{name} {ver}")),
        _ => get("PRETTY_NAME").or_else(|| get("NAME")),
    }
}

/// Etiqueta del volumen raíz (como «Macintosh HD»); si no tiene, el nombre del dispositivo.
fn resolve_startup_disk() -> String {
    let output = Command::new("findmnt")
        .args(["-n", "-o", "LABEL,SOURCE", "/"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    output
        .as_deref()
        .and_then(parse_findmnt_label_source)
        .unwrap_or_else(|| t("apple_menu.about_unknown").to_string())
}

fn parse_findmnt_label_source(line: &str) -> Option<String> {
    let mut cols = line.split_whitespace();
    let first = cols.next()?;
    let second = cols.next();
    let source = match second {
        // Hay etiqueta y dispositivo.
        Some(src) => return Some(first.to_string()).filter(|_| !src.is_empty()),
        None => first,
    };
    // Sin etiqueta: «/dev/nvme0n1p3[/root]» → «nvme0n1p3».
    let dev = source.split('[').next()?.rsplit('/').next()?;
    (!dev.is_empty()).then(|| dev.to_string())
}

fn resolve_serial() -> String {
    // product_serial suele requerir root; probar las fuentes legibles y caer al machine-id.
    read_dmi("product_serial")
        .or_else(|| read_dmi("board_serial"))
        .or_else(|| {
            read_trimmed("/etc/machine-id")
                .map(|id| id.chars().take(12).collect::<String>().to_uppercase())
        })
        .unwrap_or_else(|| t("apple_menu.about_unknown").to_string())
}

fn collect_computer_info() -> ComputerInfo {
    let unknown = || t("apple_menu.about_unknown").to_string();
    ComputerInfo {
        model: resolve_model_name(),
        is_laptop: read_trimmed(&format!("{DMI_DIR}/chassis_type"))
            .is_some_and(|c| chassis_is_laptop(&c)),
        chip: fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|r| parse_cpu_model(&r))
            .unwrap_or_else(unknown),
        memory: fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|r| parse_mem_total(&r))
            .unwrap_or_else(unknown),
        startup_disk: resolve_startup_disk(),
        serial: resolve_serial(),
        os: fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|r| parse_os_release(&r))
            .unwrap_or_else(|| "Linux".to_string()),
    }
}

// ---------------------------------------------------------------------------
// Interfaz
// ---------------------------------------------------------------------------

fn build_device_picture(is_laptop: bool) -> Picture {
    let svg = if is_laptop { LAPTOP_SVG } else { DESKTOP_SVG };
    let (w, h) = if is_laptop { (164, 103) } else { (150, 103) };
    let picture = Picture::builder()
        .can_shrink(true)
        .content_fit(ContentFit::Contain)
        .halign(Align::Center)
        .css_classes(["about-computer-device"])
        .build();
    picture.set_size_request(w, h);
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(svg.as_bytes()));
    // Rasterizar a 3× para que quede nítido en pantallas HiDPI.
    if let Ok(pixbuf) = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        w * 3,
        h * 3,
        true,
        gio::Cancellable::NONE,
    ) {
        picture.set_paintable(Some(&gdk::Texture::for_pixbuf(&pixbuf)));
    }
    picture
}

/// Barra de título CSD transparente: sólo «cerrar» es funcional; minimizar y maximizar se
/// dibujan como círculos grises deshabilitados, igual que en el panel de macOS.
fn build_titlebar() -> WindowHandle {
    let buttons_right = malus_de_common::config::load_window_buttons_right();

    let disabled_dot = || {
        GtkBox::builder()
            .css_classes(["branches-about-btn-disabled"])
            .valign(Align::Center)
            .sensitive(false)
            .build()
    };
    let disabled = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    disabled.append(&disabled_dot()); // minimizar
    disabled.append(&disabled_dot()); // maximizar

    // Forzar que el control nativo muestre únicamente «cerrar», respetando el lado elegido.
    let controls = WindowControls::builder()
        .side(if buttons_right { PackType::End } else { PackType::Start })
        .decoration_layout(if buttons_right { ":close" } else { "close:" })
        .valign(Align::Center)
        .build();

    let group = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .valign(Align::Center)
        .css_classes([if buttons_right { "about-computer-controls-end" } else { "about-computer-controls-start" }])
        .build();
    if buttons_right {
        group.append(&disabled);
        group.append(&controls);
    } else {
        group.append(&controls);
        group.append(&disabled);
    }

    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["about-computer-titlebar"])
        .hexpand(true)
        .build();
    let spacer = GtkBox::builder().hexpand(true).build();
    if buttons_right {
        row.append(&spacer);
        row.append(&group);
    } else {
        row.append(&group);
        row.append(&spacer);
    }

    WindowHandle::builder().child(&row).hexpand(true).build()
}

fn build_info_grid(info: &ComputerInfo) -> Grid {
    let grid = Grid::builder()
        .column_spacing(10)
        .row_spacing(3)
        .halign(Align::Center)
        .css_classes(["about-computer-specs"])
        .build();
    let rows = [
        (t("apple_menu.about_chip"), info.chip.as_str()),
        (t("apple_menu.about_memory"), info.memory.as_str()),
        (t("apple_menu.about_startup_disk"), info.startup_disk.as_str()),
        (t("apple_menu.about_serial"), info.serial.as_str()),
        ("Malus DE", env!("CARGO_PKG_VERSION")),
        (t("apple_menu.about_system"), info.os.as_str()),
    ];
    for (i, (key, value)) in rows.into_iter().enumerate() {
        let key_lbl = Label::builder()
            .label(key)
            .halign(Align::End)
            .xalign(1.0)
            .valign(Align::Start)
            .css_classes(["about-computer-key"])
            .build();
        let val_lbl = Label::builder()
            .label(value)
            .halign(Align::Start)
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(22)
            .selectable(true)
            .css_classes(["about-computer-value"])
            .build();
        grid.attach(&key_lbl, 0, i as i32, 1, 1);
        grid.attach(&val_lbl, 1, i as i32, 1, 1);
    }
    grid
}

fn sync_theme(win: &Window) {
    if malus_de_common::config::is_dark_mode_active() {
        win.remove_css_class("light-mode");
    } else {
        win.add_css_class("light-mode");
    }
}

/// Muestra (o trae al frente) la ventana «Acerca de este equipo».
pub fn show_about_this_computer() {
    if let Some(win) = ABOUT_WINDOW.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade())) {
        win.present();
        return;
    }

    let info = collect_computer_info();

    let win = Window::builder()
        .title(t("apple_menu.about"))
        .default_width(330)
        .resizable(false)
        .decorated(true)
        .css_classes(["about-computer-window"])
        .build();
    sync_theme(&win);
    {
        let weak = win.downgrade();
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(w) = weak.upgrade() {
                sync_theme(&w);
            }
        });
    }
    win.set_titlebar(Some(&build_titlebar()));

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["about-computer-content"])
        .build();

    content.append(&build_device_picture(info.is_laptop));

    content.append(
        &Label::builder()
            .label(&info.model)
            .halign(Align::Center)
            .justify(Justification::Center)
            .wrap(true)
            .max_width_chars(24)
            .css_classes(["about-computer-model"])
            .build(),
    );

    content.append(&build_info_grid(&info));

    let (more_pill, more_btn) =
        malus_de_ui::button::pill(t("apple_menu.about_more_info"), malus_de_ui::surface::Pill::Soft);
    more_btn.add_css_class("about-computer-more");
    more_pill.set_margin_top(26);
    {
        let weak = win.downgrade();
        more_btn.connect_clicked(move |_| {
            crate::ui::branches_menu::spawn_settings_panel("general-info");
            if let Some(w) = weak.upgrade() {
                w.close();
            }
        });
    }
    content.append(&more_pill);

    content.append(
        &Label::builder()
            .use_markup(true)
            .label(format!(
                "<a href=\"{LICENSE_URL}\">{}</a>",
                glib::markup_escape_text(t("apple_menu.about_license"))
            ))
            .halign(Align::Center)
            .css_classes(["about-computer-license"])
            .build(),
    );

    content.append(
        &Label::builder()
            .label(t("apple_menu.about_copyright"))
            .halign(Align::Center)
            .justify(Justification::Center)
            .css_classes(["about-computer-copyright"])
            .build(),
    );

    win.set_child(Some(
        &WindowHandle::builder()
            .child(&content)
            .hexpand(true)
            .vexpand(true)
            .build(),
    ));

    let keys = EventControllerKey::new();
    {
        let weak = win.downgrade();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let ctrl_w = mods.contains(gdk::ModifierType::CONTROL_MASK)
                && matches!(key, gdk::Key::w | gdk::Key::W);
            if key == gdk::Key::Escape || ctrl_w {
                if let Some(w) = weak.upgrade() {
                    w.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(keys);

    win.connect_close_request(|_| {
        ABOUT_WINDOW.with(|c| *c.borrow_mut() = None);
        glib::Propagation::Proceed
    });

    ABOUT_WINDOW.with(|c| *c.borrow_mut() = Some(win.downgrade()));
    win.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_dmi_placeholders() {
        assert!(is_dmi_placeholder("System Product Name"));
        assert!(is_dmi_placeholder("To be filled by O.E.M."));
        assert!(is_dmi_placeholder("Default string"));
        assert!(is_dmi_placeholder("0000000000"));
        assert!(!is_dmi_placeholder("PRIME A520M-A II"));
        assert!(!is_dmi_placeholder("XPS 13 9310"));
    }

    #[test]
    fn composes_model_falling_back_to_board() {
        assert_eq!(
            compose_model_name(Some("ASUS"), None, Some("ASUSTeK COMPUTER INC."), Some("PRIME A520M-A II")),
            Some("ASUS PRIME A520M-A II".to_string())
        );
        assert_eq!(
            compose_model_name(Some("Dell Inc."), Some("XPS 13 9310"), None, None),
            Some("Dell XPS 13 9310".to_string())
        );
        assert_eq!(
            compose_model_name(Some("LENOVO"), Some("ThinkPad X1 Carbon Gen 9"), None, None),
            Some("Lenovo ThinkPad X1 Carbon Gen 9".to_string())
        );
        assert_eq!(compose_model_name(None, None, None, None), None);
    }

    #[test]
    fn cleans_cpu_names() {
        assert_eq!(clean_cpu_name("AMD Ryzen 5 5600G with Radeon Graphics"), "AMD Ryzen 5 5600G");
        assert_eq!(
            clean_cpu_name("Intel(R) Core(TM) i7-8550U CPU @ 1.80GHz"),
            "Intel Core i7-8550U"
        );
        assert_eq!(clean_cpu_name("AMD Ryzen 9 5900X 12-Core Processor"), "AMD Ryzen 9 5900X");
    }

    #[test]
    fn parses_memory_as_installed_capacity() {
        assert_eq!(parse_mem_total("MemTotal:       7864320 kB\n"), Some("8 GB".into()));
        assert_eq!(parse_mem_total("MemTotal:       15728640 kB\n"), Some("16 GB".into()));
        assert_eq!(parse_mem_total("MemFree: 1 kB\n"), None);
    }

    #[test]
    fn parses_os_release_name_and_version() {
        let raw = "NAME=\"Fedora Linux\"\nVERSION=\"45 (Forty Five)\"\nVERSION_ID=45\nPRETTY_NAME=\"Fedora Linux 45 (Forty Five)\"\n";
        assert_eq!(parse_os_release(raw), Some("Fedora Linux 45".into()));
        assert_eq!(parse_os_release("PRETTY_NAME=\"Arch Linux\"\n"), Some("Arch Linux".into()));
    }

    #[test]
    fn parses_startup_disk_label_or_device() {
        assert_eq!(
            parse_findmnt_label_source("fedora_fedora /dev/mapper/luks-da97[/root]"),
            Some("fedora_fedora".into())
        );
        assert_eq!(
            parse_findmnt_label_source("/dev/nvme0n1p3[/root]"),
            Some("nvme0n1p3".into())
        );
    }

    #[test]
    fn laptop_chassis_types() {
        assert!(chassis_is_laptop("10"));
        assert!(chassis_is_laptop("31\n"));
        assert!(!chassis_is_laptop("3"));
        assert!(!chassis_is_laptop(""));
    }
}
