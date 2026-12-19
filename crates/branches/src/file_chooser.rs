//! Panel Abrir/Guardar de Malus (`malus-de-branches --file-chooser`), plan en
//! `docs/decisiones/0016-file-chooser-pendiente.md`.
//!
//! Corre en un proceso propio por diálogo. El compositor lo reconoce por su app_id
//! (`dev.malus.Branches.FileChooser`) y lo presenta como hoja anclada sobre la ventana que lo
//! pidió. La respuesta va por stdout como una línea JSON (`{"uris": [...], "current_filter": ...}`)
//! y el código de salida es 0; si se cancela, el código es 1 y no se escribe nada.

use crate::folder_pane::{FolderPane, PaneId};
use crate::fs_backend::FileItem;
use crate::sidebar::Sidebar;
use gtk4::prelude::*;
use gtk4::{
    gdk, gio, glib, Align, Application, ApplicationWindow, Box as GtkBox, Button, Entry, Grid,
    Image, Label, Orientation, Popover, SearchEntry, Stack,
};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

/// Hoja anclada a la ventana que lo pidió (el compositor la reconoce por este app_id).
pub const APP_ID: &str = "dev.malus.Branches.FileChooser";
/// Panel sin ventana padre (p. ej. desde la barra superior): ventana suelta.
pub const STANDALONE_APP_ID: &str = "dev.malus.Branches.Panel";

const SIDEBAR_WIDTH: i32 = malus_de_common::config::GLASS_SIDEBAR_WIDTH;
/// Buscador de la barra: mismo alto que las cápsulas de cristal.
/// Alto de las cápsulas de la barra del panel: más bajas que las de Branches (37 px), con el
/// contenido a 22 px como los botones del pie (`.branches-fc-toolbar` en el CSS).
const SEARCH_HEIGHT: i32 = 28;
/// Campo «Guardar como»: squircle de 28 px con el radio de los campos de texto de macOS.
const NAME_FIELD_HEIGHT: i32 = 28;
const NAME_FIELD_RADIUS: f64 = 9.0;
const NAME_FIELD_WIDTH: i32 = 280;
/// Tamaño del panel expandido (el compacto de Guardar toma el de su contenido).
const EXPANDED_SIZE: (i32, i32) = (820, 560);

/// Archivo donde se recuerda si el panel Guardar se usó expandido la última vez, como macOS.
fn expanded_state_path() -> PathBuf {
    malus_config_dir().join("file-chooser-expanded")
}

/// `~/.config/malus-de`. En la sesión `XDG_CONFIG_HOME` ya apunta ahí (aislamiento del
/// tema GTK), como resuelve `appearance_settings_path`.
pub(crate) fn malus_config_dir() -> PathBuf {
    let base = glib::user_config_dir();
    if base.file_name().is_some_and(|n| n == "malus-de") {
        base
    } else {
        base.join("malus-de")
    }
}

fn load_expanded_state() -> bool {
    std::fs::read_to_string(expanded_state_path())
        .map(|s| s.trim() == "1")
        .unwrap_or(false)
}

fn save_expanded_state(expanded: bool) {
    let path = expanded_state_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, if expanded { "1\n" } else { "0\n" });
}

/// Ajustes de visualización del panel, comunes a todas las apps y aparte de los de la ventana
/// de Branches, como en macOS: vista, ocultos, orden y tamaño del panel expandido.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ChooserViewState {
    view_mode: Option<String>,
    show_hidden: bool,
    sort_by: Option<String>,
    sort_order: Option<String>,
    width: Option<i32>,
    height: Option<i32>,
}

impl ChooserViewState {
    /// Tamaño guardado del panel expandido, o el de siempre.
    fn expanded_size(&self) -> (i32, i32) {
        match (self.width, self.height) {
            (Some(w), Some(h)) if w >= 480 && h >= 320 => (w, h),
            _ => EXPANDED_SIZE,
        }
    }
}

fn view_state_path() -> PathBuf {
    malus_config_dir().join("file-chooser-view.json")
}

fn load_view_state(path: &Path) -> ChooserViewState {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_view_state(path: &Path, state: &ChooserViewState) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = std::fs::write(path, json);
    }
}

/// Pasa `widget` al final de `target` (los widgets de GTK sólo tienen un padre).
fn move_to_box(widget: &impl IsA<gtk4::Widget>, target: &GtkBox) {
    let widget = widget.as_ref();
    if widget.parent().as_ref() == Some(target.upcast_ref()) {
        return;
    }
    if let Some(parent) = widget.parent() {
        if let Some(parent_box) = parent.downcast_ref::<GtkBox>() {
            parent_box.remove(widget);
        } else {
            widget.unparent();
        }
    }
    target.append(widget);
}

/// Nombre visible de una carpeta en el menú «Ubicación».
fn folder_display_name(path: &Path) -> String {
    if path.parent().is_none() {
        return malus_de_common::i18n::t("branches.sidebar.this_computer").to_string();
    }
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

/// Icono de una carpeta: las de usuario con el suyo, como en la barra lateral.
fn folder_icon_name(path: &Path) -> &'static str {
    if path.parent().is_none() {
        return "drive-harddisk";
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if home.as_deref() == Some(path) {
        return "user-home";
    }
    let special = [
        (glib::UserDirectory::Desktop, "user-desktop"),
        (glib::UserDirectory::Documents, "folder-documents"),
        (glib::UserDirectory::Downloads, "folder-download"),
        (glib::UserDirectory::Pictures, "folder-pictures"),
        (glib::UserDirectory::Music, "folder-music"),
        (glib::UserDirectory::Videos, "folder-videos"),
    ];
    for (dir, icon) in special {
        if glib::user_special_dir(dir).as_deref() == Some(path) {
            return icon;
        }
    }
    "folder"
}

/// Botón «Ubicación» con el diseño del selector de Ajustes (`MacSelect`): icono y nombre de
/// la carpeta actual y un círculo con ⌃⌄; al pasar el cursor, fondo gris redondeado. Mide
/// 22 px de alto, como los botones del pie.
fn location_button() -> (Button, Image, Label) {
    let icon = Image::builder().icon_name("folder").pixel_size(16).build();
    let label = Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .css_classes(["branches-fc-location-value"])
        .build();
    let chevrons = gtk4::DrawingArea::new();
    chevrons.set_content_width(18);
    chevrons.set_content_height(18);
    chevrons.set_valign(Align::Center);
    chevrons.set_draw_func(|area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let dark = libadwaita::StyleManager::default().is_dark();
        let fg = area.color();
        // Con el cursor encima el fondo lo pone el botón y el círculo desaparece.
        let hovered = area.ancestor(Button::static_type()).is_some_and(|b| {
            b.is_sensitive() && b.state_flags().contains(gtk4::StateFlags::PRELIGHT)
        });
        if !hovered {
            cr.arc(w / 2.0, h / 2.0, w.min(h) / 2.0, 0.0, std::f64::consts::TAU);
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.06);
            }
            let _ = cr.fill();
        }
        cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.85);
        cr.set_line_width(1.5);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.set_line_join(gtk4::cairo::LineJoin::Round);
        let (cx, cy) = (w / 2.0, h / 2.0);
        cr.move_to(cx - 3.0, cy - 1.75);
        cr.line_to(cx, cy - 4.5);
        cr.line_to(cx + 3.0, cy - 1.75);
        cr.move_to(cx - 3.0, cy + 1.75);
        cr.line_to(cx, cy + 4.5);
        cr.line_to(cx + 3.0, cy + 1.75);
        let _ = cr.stroke();
    });
    let content = GtkBox::new(Orientation::Horizontal, 6);
    content.append(&icon);
    content.append(&label);
    content.append(&chevrons);
    let button = Button::builder()
        .child(&content)
        .has_frame(false)
        .css_classes(["branches-fc-location"])
        .valign(Align::Center)
        .build();
    let chev = chevrons.clone();
    button.connect_state_flags_changed(move |_, _| chev.queue_draw());
    (button, icon, label)
}

/// Va a una carpeta o, si es un archivo, a su carpeta con él seleccionado.
pub(crate) fn navigate_to_path(pane: &FolderPane, path: PathBuf) {
    if path.is_dir() {
        pane.navigate_to(path);
    } else if let Some(parent) = path.parent().filter(|p| p.is_dir()) {
        pane.navigate_to(parent.to_path_buf());
        pane.queue_select_name_active(
            &path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
        );
    }
}

/// Última carpeta usada con cada app (`app_id` → ruta), como recuerda macOS por app.
fn app_folders_path() -> PathBuf {
    malus_config_dir().join("file-chooser-folders.json")
}

/// App que pidió el panel: la pasa el portal (o la propia app de Malus) en el entorno.
fn requesting_app_id() -> Option<String> {
    std::env::var(malus_de_common::file_chooser::APP_ID_ENV)
        .ok()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
}

fn read_app_folders(path: &Path) -> std::collections::BTreeMap<String, PathBuf> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn load_app_folder(path: &Path, app_id: &str) -> Option<PathBuf> {
    read_app_folders(path).remove(app_id).filter(|p| p.is_dir())
}

fn remember_app_folder(path: &Path, app_id: &str, folder: &Path) {
    let mut folders = read_app_folders(path);
    // Fuera las carpetas que ya no existen, para que el archivo no crezca sin fin.
    folders.retain(|_, p| p.is_dir());
    folders.insert(app_id.to_string(), folder.to_path_buf());
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(&folders) {
        let _ = std::fs::write(path, json);
    }
}

/// Carpetas donde se guardó o abrió algo hace poco («Lugares recientes» del menú Ubicación).
fn recent_places_path() -> PathBuf {
    malus_config_dir().join("file-chooser-recent")
}

const MAX_RECENT_PLACES: usize = 5;

fn load_recent_places() -> Vec<PathBuf> {
    std::fs::read_to_string(recent_places_path())
        .unwrap_or_default()
        .lines()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .take(MAX_RECENT_PLACES)
        .collect()
}

fn remember_recent_place(folder: &Path) {
    let mut places = load_recent_places();
    places.retain(|p| p != folder);
    places.insert(0, folder.to_path_buf());
    places.truncate(MAX_RECENT_PLACES);
    let path = recent_places_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body: String = places
        .iter()
        .map(|p| format!("{}\n", p.to_string_lossy()))
        .collect();
    let _ = std::fs::write(path, body);
}

/// Botón cuadrado con chevrón para expandir o contraer el panel Guardar.
fn disclosure_button(expand: bool) -> Button {
    let es = malus_de_common::is_spanish_locale();
    Button::builder()
        .icon_name(if expand { "pan-down-symbolic" } else { "pan-up-symbolic" })
        .tooltip_text(match (expand, es) {
            (true, true) => "Mostrar más opciones",
            (true, false) => "Show more options",
            (false, true) => "Mostrar menos opciones",
            (false, false) => "Show fewer options",
        })
        .css_classes(["branches-fc-disclosure"])
        .valign(Align::Center)
        .build()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChooserMode {
    #[default]
    Open,
    Save,
    /// Guardar varios archivos: se elige una carpeta y se devuelve una URI por archivo.
    SaveFiles,
}

impl ChooserMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "open" => Some(Self::Open),
            "save" => Some(Self::Save),
            "save-files" | "save_files" => Some(Self::SaveFiles),
            _ => None,
        }
    }
}

/// Regla de filtro con la forma `(us)` del portal: 0 = patrón glob, 1 = tipo MIME.
pub type FilterRule = (u32, String);

/// Filtro con nombre, misma forma `(sa(us))` que `org.freedesktop.portal.FileChooser`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooserFilter(pub String, pub Vec<FilterRule>);

impl ChooserFilter {
    /// Las carpetas siempre se ven, para poder navegar.
    pub fn accepts(&self, item: &FileItem) -> bool {
        item.is_dir || self.accepts_name(&item.name)
    }

    pub fn accepts_name(&self, name: &str) -> bool {
        self.1.iter().any(|(kind, value)| match kind {
            0 => glob_match(value, name),
            1 => mime_match(value, name),
            _ => false,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct ChooserOptions {
    pub mode: ChooserMode,
    pub title: Option<String>,
    pub accept_label: Option<String>,
    pub multiple: bool,
    pub directory: bool,
    pub current_name: Option<String>,
    pub current_folder: Option<PathBuf>,
    pub filters: Vec<ChooserFilter>,
    pub current_filter: Option<ChooserFilter>,
    /// Archivos que se van a guardar en modo [`ChooserMode::SaveFiles`].
    pub files: Vec<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct ChooserResult {
    pub uris: Vec<String>,
    pub current_filter: Option<ChooserFilter>,
}

/// Lee los filtros en JSON (`[["Imágenes", [[0, "*.png"]]], ...]`). Un JSON inválido no
/// impide abrir el panel: se registra y se ignora.
pub fn parse_filters(raw: Option<&str>) -> Vec<ChooserFilter> {
    let Some(raw) = raw.filter(|s| !s.trim().is_empty()) else {
        return Vec::new();
    };
    serde_json::from_str(raw).unwrap_or_else(|e| {
        tracing::warn!("Filtros del panel Abrir/Guardar no válidos ({e}): {raw}");
        Vec::new()
    })
}

pub fn parse_filter(raw: Option<&str>) -> Option<ChooserFilter> {
    let raw = raw.filter(|s| !s.trim().is_empty())?;
    serde_json::from_str(raw)
        .map_err(|e| tracing::warn!("Filtro actual no válido ({e}): {raw}"))
        .ok()
}

pub fn parse_files(raw: Option<&str>) -> Vec<PathBuf> {
    let Some(raw) = raw.filter(|s| !s.trim().is_empty()) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(raw)
        .map(|v| v.into_iter().map(PathBuf::from).collect())
        .unwrap_or_else(|e| {
            tracing::warn!("Lista de archivos no válida ({e}): {raw}");
            Vec::new()
        })
}

/// Patrón glob como los de GTK/portal: `*`, `?` y `[...]` (con `!`/`^` y rangos). Sin
/// distinguir mayúsculas, porque las apps suelen mandar `*.png` esperando también `.PNG`.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    fn rec(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => {
                let rest = &p[1..];
                if rest.is_empty() {
                    return true;
                }
                (0..=n.len()).any(|i| rec(rest, &n[i..]))
            }
            Some('?') => !n.is_empty() && rec(&p[1..], &n[1..]),
            Some('[') => {
                let Some(close) = p.iter().skip(2).position(|c| *c == ']').map(|i| i + 2) else {
                    return n.first() == Some(&'[') && rec(&p[1..], &n[1..]);
                };
                let Some(&ch) = n.first() else {
                    return false;
                };
                let mut set = &p[1..close];
                let negate = matches!(set.first(), Some('!') | Some('^'));
                if negate {
                    set = &set[1..];
                }
                let mut hit = false;
                let mut i = 0;
                while i < set.len() {
                    if i + 2 < set.len() && set[i + 1] == '-' {
                        hit |= set[i] <= ch && ch <= set[i + 2];
                        i += 3;
                    } else {
                        hit |= set[i] == ch;
                        i += 1;
                    }
                }
                hit != negate && rec(&p[close + 1..], &n[1..])
            }
            Some(c) => n.first() == Some(c) && rec(&p[1..], &n[1..]),
        }
    }
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    rec(&p, &n)
}

/// Tipo MIME por el nombre (sin leer el archivo, para no bloquear con carpetas grandes).
/// Admite comodines del tipo `image/*`.
fn mime_match(mime: &str, name: &str) -> bool {
    let (content_type, _) = gio::content_type_guess(Some(name), &[]);
    let file_mime = gio::content_type_get_mime_type(&content_type)
        .map(|m| m.to_string())
        .unwrap_or_default();
    if let Some(prefix) = mime.strip_suffix("/*") {
        return file_mime
            .split_once('/')
            .is_some_and(|(major, _)| major.eq_ignore_ascii_case(prefix));
    }
    if file_mime.eq_ignore_ascii_case(mime) {
        return true;
    }
    gio::content_type_from_mime_type(mime)
        .is_some_and(|target| gio::content_type_is_a(&content_type, &target))
}

/// Nombre sin la extensión, para preseleccionarlo en «Guardar como» (como en macOS).
fn stem_char_len(name: &str) -> i32 {
    match name.rfind('.') {
        Some(idx) if idx > 0 => name[..idx].chars().count() as i32,
        _ => name.chars().count() as i32,
    }
}

fn path_uri(path: &Path) -> String {
    gio::File::for_path(path).uri().to_string()
}

/// Botón de pie como los de Ajustes (`make_squircle_button`): cápsula squircle de 22 px en
/// gris translúcido o, el principal, en el color de acento.
pub(crate) fn footer_button(label: &str, primary: bool) -> (gtk4::Overlay, Button) {
    let btn = Button::builder()
        .label(label)
        .has_frame(false)
        .halign(Align::Fill)
        .valign(Align::Center)
        .css_classes([if primary {
            "branches-fc-btn-primary"
        } else {
            "branches-fc-btn"
        }])
        .build();
    let bg = gtk4::DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);
    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let (width, height) = (w as f64, h as f64);
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let flags = btn_weak
            .upgrade()
            .map(|b| b.state_flags())
            .unwrap_or(gtk4::StateFlags::empty());
        let hovered = flags.contains(gtk4::StateFlags::PRELIGHT);
        let active = flags.contains(gtk4::StateFlags::ACTIVE);
        let insensitive = flags.contains(gtk4::StateFlags::INSENSITIVE);
        let dark = libadwaita::StyleManager::default().is_dark();
        let _ = cr.save();
        cr.translate(0.5, 0.5);
        let radius = ((height - 1.0) * 0.48).max(11.5);
        crate::app_window::squircle_path(cr, width - 1.0, height - 1.0, radius);
        if primary {
            let alpha = if insensitive { 0.45 } else { 1.0 };
            let (r, g, b) = malus_de_common::config::load_accent_color();
            let k = if active { 0.8 } else { 1.0 };
            let lift = if hovered && !active { 0.08 } else { 0.0 };
            cr.set_source_rgba(
                (r + (1.0 - r) * lift) * k,
                (g + (1.0 - g) * lift) * k,
                (b + (1.0 - b) * lift) * k,
                alpha,
            );
            let _ = cr.fill_preserve();
            cr.set_source_rgba(r * 0.75, g * 0.75, b * 0.75, 0.25 * alpha);
        } else {
            let (base, fill) = if dark {
                (1.0, if active { 0.22 } else if hovered { 0.16 } else { 0.10 })
            } else {
                (0.0, if active { 0.16 } else if hovered { 0.11 } else { 0.075 })
            };
            cr.set_source_rgba(base, base, base, fill);
            let _ = cr.fill_preserve();
            let line = if dark { 0.14 } else if active || hovered { 0.09 } else { 0.065 };
            cr.set_source_rgba(base, base, base, line);
        }
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let _ = cr.restore();
    });
    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| bg_state.queue_draw());
    // Sin `hexpand(false)` el área de dibujo propaga su expansión y cada botón se reparte el
    // espacio sobrante del pie con el espaciador (Cancelar acababa a media barra).
    let overlay = gtk4::Overlay::builder()
        .hexpand(false)
        .vexpand(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&btn);
    overlay.set_measure_overlay(&btn, true);
    (overlay, btn)
}

/// Huecos entre los que se mueven los widgets compartidos al contraer o expandir.
struct CompactParts {
    /// Cápsula del campo del nombre (es la que se mueve, con el campo dentro).
    name_shell: gtk4::Overlay,
    name_slot_compact: GtkBox,
    name_slot_expanded: GtkBox,
    buttons_compact: GtkBox,
    footer: GtkBox,
    cancel: gtk4::Overlay,
    accept: gtk4::Overlay,
}

struct FileChooser {
    window: ApplicationWindow,
    opts: ChooserOptions,
    pane: Rc<FolderPane>,
    sidebar: Rc<Sidebar>,
    title_label: Label,
    back_btn: Button,
    forward_btn: Button,
    accept_btn: Button,
    name_entry: Option<Entry>,
    /// Botones «Ubicación» (compacto y barra del expandido) con su icono y etiqueta.
    locations: Vec<(Button, Image, Label)>,
    /// Sólo en Guardar: vistas «compact» y «expanded».
    stack: Option<Stack>,
    compact: Option<CompactParts>,
    expanded: Cell<bool>,
    active_filter: RefCell<Option<ChooserFilter>>,
    accepted: Rc<Cell<bool>>,
    finished: Cell<bool>,
    /// Tamaño del panel expandido (el guardado, y el último mientras está abierto).
    expanded_size: Cell<(i32, i32)>,
    view_options: RefCell<Option<Rc<crate::view_options::ViewOptionsWindow>>>,
    /// Vigila `branches.toml` para aplicar en vivo las opciones de visualización.
    _config_monitor: Option<gio::FileMonitor>,
    self_ref: RefCell<Weak<FileChooser>>,
}

/// Construye y presenta el panel. `accepted` queda en `true` si se eligió algo; el llamador
/// usa el valor para el código de salida del proceso.
pub fn present(app: &Application, opts: ChooserOptions, accepted: Rc<Cell<bool>>) {
    let es = malus_de_common::is_spanish_locale();
    let is_save = opts.mode != ChooserMode::Open;
    let default_title = match (opts.mode, opts.directory, es) {
        (ChooserMode::Open, true, true) => "Elegir carpeta",
        (ChooserMode::Open, true, false) => "Choose Folder",
        (ChooserMode::Open, false, true) => "Abrir",
        (ChooserMode::Open, false, false) => "Open",
        (_, _, true) => "Guardar",
        (_, _, false) => "Save",
    };
    let title = opts
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| default_title.to_string());

    // Guardar empieza compacto («Guardar como» y «Ubicación») salvo que la última vez se
    // dejara expandido, como en macOS.
    let can_compact = opts.mode == ChooserMode::Save;
    let start_expanded = !can_compact || load_expanded_state();
    let view_state = load_view_state(&view_state_path());
    let expanded_size = match (view_state.width, view_state.height, is_save) {
        (Some(_), Some(_), _) | (_, _, true) => view_state.expanded_size(),
        _ => (EXPANDED_SIZE.0, 500),
    };
    let window = ApplicationWindow::builder()
        .application(app)
        .title(&title)
        .default_width(expanded_size.0)
        .default_height(expanded_size.1)
        .resizable(start_expanded)
        .decorated(true)
        .css_classes(["branches-window", "branches-file-chooser"])
        .build();
    // Las hojas de macOS no tienen barra de título ni semáforo.
    let dummy_titlebar = GtkBox::builder().visible(false).build();
    window.set_titlebar(Some(&dummy_titlebar));

    // Como en macOS: la carpeta que pida la app manda; si no pide ninguna, se abre la última
    // que se usó con esa app y, la primera vez, la carpeta personal.
    let start_folder = opts
        .current_folder
        .clone()
        .filter(|p| p.is_dir())
        .or_else(|| requesting_app_id().and_then(|id| load_app_folder(&app_folders_path(), &id)))
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"));

    let weak_holder: Rc<RefCell<Weak<FileChooser>>> = Rc::new(RefCell::new(Weak::new()));

    let on_path_changed: Rc<dyn Fn(PaneId, PathBuf)> = {
        let w = weak_holder.clone();
        Rc::new(move |_, path| {
            if let Some(fc) = w.borrow().upgrade() {
                fc.on_path_changed(&path);
            }
        })
    };
    let on_selection_changed: Rc<dyn Fn(PaneId, usize, usize, PathBuf)> = {
        let w = weak_holder.clone();
        Rc::new(move |_, _, _, _| {
            if let Some(fc) = w.borrow().upgrade() {
                fc.on_selection_changed();
            }
        })
    };
    let pane = FolderPane::new(
        PaneId::Primary,
        start_folder.clone(),
        Rc::new(|_| {}),
        on_path_changed,
        on_selection_changed,
        None,
    );
    let cfg = malus_de_common::config::BranchesConfig::load();
    pane.apply_branches_config(&cfg);
    pane.set_sidebar_inset(SIDEBAR_WIDTH);
    // Lo último que se dejó en el panel: ocultos, orden y vista.
    {
        let (default_by, default_order) = pane.sort_settings();
        pane.restore_view_settings(
            view_state.show_hidden,
            view_state
                .sort_by
                .as_deref()
                .map(crate::state::SortBy::from_str)
                .unwrap_or(default_by),
            view_state
                .sort_order
                .as_deref()
                .map(crate::state::SortOrder::from_str)
                .unwrap_or(default_order),
        );
        if let Some(mode) = view_state
            .view_mode
            .as_deref()
            .filter(|m| matches!(*m, "icons" | "list" | "columns" | "gallery"))
        {
            pane.set_view_mode(mode);
        }
    }
    // Cambios en las opciones de visualización (desde este panel o desde Branches), en vivo.
    let config_monitor = gio::File::for_path(
        malus_de_common::config::BranchesConfig::config_path(),
    )
    .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
    .ok();
    if let Some(monitor) = config_monitor.as_ref() {
        let pane_weak = Rc::downgrade(&pane);
        monitor.connect_changed(move |_, _, _, event| {
            if !matches!(
                event,
                gio::FileMonitorEvent::ChangesDoneHint | gio::FileMonitorEvent::Created
            ) {
                return;
            }
            if let Some(pane) = pane_weak.upgrade() {
                pane.apply_branches_config(&malus_de_common::config::BranchesConfig::load());
            }
        });
    }

    let sidebar = Rc::new(Sidebar::new(
        {
            let w = weak_holder.clone();
            move |p| {
                if let Some(fc) = w.borrow().upgrade() {
                    fc.pane.navigate_to(p);
                }
            }
        },
        {
            let w = weak_holder.clone();
            move || {
                if let Some(fc) = w.borrow().upgrade() {
                    fc.pane.show_recents();
                    fc.title_label
                        .set_label(if malus_de_common::is_spanish_locale() {
                            "Recientes"
                        } else {
                            "Recents"
                        });
                    fc.sidebar.highlight_virtual("target_recents");
                }
            }
        },
        {
            let w = weak_holder.clone();
            move || {
                if let Some(fc) = w.borrow().upgrade() {
                    fc.pane.show_applications();
                    fc.title_label
                        .set_label(if malus_de_common::is_spanish_locale() {
                            "Aplicaciones"
                        } else {
                            "Applications"
                        });
                }
            }
        },
        {
            let w = weak_holder.clone();
            move |tag: String| {
                if let Some(fc) = w.borrow().upgrade() {
                    fc.pane.show_tag_filter(&tag);
                    fc.title_label.set_label(&tag);
                    fc.sidebar.highlight_tag(&tag);
                }
            }
        },
        {
            let w = weak_holder.clone();
            move || {
                if let Some(fc) = w.borrow().upgrade() {
                    fc.pane.reload();
                }
            }
        },
        {
            let w = weak_holder.clone();
            move || {
                w.borrow()
                    .upgrade()
                    .map(|fc| fc.pane.current_path())
                    .unwrap_or_else(|| PathBuf::from("/"))
            }
        },
    ));

    // ---------- Barra superior: [< >] título · vistas · buscar ----------
    let nav_box = crate::glass_pill::GlassPill::new_box();
    nav_box.add_css_class("linked");
    nav_box.add_css_class("branches-nav-group");
    let back_btn = Button::builder()
        .icon_name("go-previous-symbolic")
        .css_classes(["branches-nav-btn"])
        .sensitive(false)
        .build();
    let forward_btn = Button::builder()
        .icon_name("go-next-symbolic")
        .css_classes(["branches-nav-btn"])
        .sensitive(false)
        .build();
    let nav_divider = GtkBox::new(Orientation::Vertical, 0);
    nav_divider.add_css_class("branches-pill-divider");
    nav_divider.set_valign(Align::Center);
    nav_box.append(&back_btn);
    nav_box.append(&nav_divider);
    nav_box.append(&forward_btn);

    let title_label = Label::builder()
        .css_classes(["branches-header-title"])
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .xalign(0.0)
        .hexpand(true)
        .build();

    let view_box = crate::glass_pill::GlassPill::new_box();
    view_box.add_css_class("linked");
    view_box.add_css_class("branches-nav-group");
    let mut view_buttons: Vec<(String, Button)> = Vec::new();
    for (i, (mode, icon, es_tip, en_tip)) in [
        ("icons", "view-grid-symbolic", "Iconos", "Icons"),
        ("list", "view-list-symbolic", "Lista", "List"),
        ("columns", "view-dual-symbolic", "Columnas", "Columns"),
        ("gallery", "view-paged-symbolic", "Galería", "Gallery"),
    ]
    .into_iter()
    .enumerate()
    {
        if i > 0 {
            let div = GtkBox::new(Orientation::Vertical, 0);
            div.add_css_class("branches-pill-divider");
            div.set_valign(Align::Center);
            view_box.append(&div);
        }
        let btn = Button::builder()
            .icon_name(icon)
            .tooltip_text(if es { es_tip } else { en_tip })
            .css_classes(["branches-nav-btn"])
            .build();
        view_box.append(&btn);
        view_buttons.push((mode.to_string(), btn));
    }

    // Buscador como el de la ventana de Branches, a la altura de las cápsulas del panel.
    let search = SearchEntry::builder()
        .placeholder_text(if es { "Buscar" } else { "Search" })
        .width_chars(1)
        .hexpand(true)
        .halign(Align::Fill)
        .height_request(SEARCH_HEIGHT)
        .valign(Align::Center)
        .css_classes(["branches-search-entry"])
        .build();
    let search_shell =
        crate::app_window::create_squircle_input_shell(&search, SEARCH_HEIGHT, None);
    search_shell.set_width_request(180);

    let header_toolbar = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(7)
        .css_classes(["branches-header-toolbar", "branches-fc-toolbar"])
        .valign(Align::Center)
        .margin_start(SIDEBAR_WIDTH)
        .build();
    header_toolbar.append(&nav_box);
    let mut locations: Vec<(Button, Image, Label)> = Vec::new();
    let collapse_btn = if can_compact {
        // Como en macOS: [< >] vistas · Ubicación ⌃ · buscar, sin título.
        title_label.set_visible(false);
        header_toolbar.append(&view_box);
        let lead = GtkBox::builder().hexpand(true).build();
        let trail = GtkBox::builder().hexpand(true).build();
        // En la barra van en cápsulas de cristal como [< >] y las vistas.
        let (loc_btn, loc_icon, loc_label) = location_button();
        loc_btn.set_width_request(220);
        loc_btn.add_css_class("branches-fc-location-toolbar");
        let loc_pill = crate::glass_pill::GlassPill::new_box();
        loc_pill.add_css_class("branches-nav-group");
        loc_pill.append(&loc_btn);
        let collapse = disclosure_button(false);
        collapse.set_css_classes(&["branches-nav-btn"]);
        let collapse_pill = crate::glass_pill::GlassPill::new_box();
        collapse_pill.add_css_class("branches-nav-group");
        collapse_pill.append(&collapse);
        header_toolbar.append(&lead);
        header_toolbar.append(&loc_pill);
        header_toolbar.append(&collapse_pill);
        header_toolbar.append(&trail);
        header_toolbar.append(&title_label);
        locations.push((loc_btn, loc_icon, loc_label));
        Some(collapse)
    } else {
        header_toolbar.append(&title_label);
        header_toolbar.append(&view_box);
        None
    };
    header_toolbar.append(&search_shell);
    let header_handle = gtk4::WindowHandle::builder()
        .child(&header_toolbar)
        .hexpand(true)
        .build();

    // ---------- «Guardar como» (sólo en modo Guardar) ----------
    let top_chrome = GtkBox::new(Orientation::Vertical, 0);
    let mut name_slot_expanded = None;
    let mut name_shell: Option<gtk4::Overlay> = None;
    let name_entry = if opts.mode == ChooserMode::Save {
        let row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::Center)
            .margin_start(SIDEBAR_WIDTH)
            .margin_top(10)
            .margin_bottom(6)
            .css_classes(["branches-file-chooser-save-row"])
            .build();
        let lbl = Label::new(Some(if es { "Guardar como:" } else { "Save As:" }));
        let entry = Entry::builder()
            .width_chars(1)
            .hexpand(true)
            .text(opts.current_name.clone().unwrap_or_default())
            .activates_default(true)
            .css_classes(["branches-search-entry", "branches-fc-name-entry"])
            .build();
        // Campo squircle con anillo de foco de acento, como el buscador.
        let shell = crate::app_window::create_squircle_input_shell(
            &entry,
            NAME_FIELD_HEIGHT,
            Some(NAME_FIELD_RADIUS),
        );
        shell.set_width_request(NAME_FIELD_WIDTH);
        shell.set_valign(Align::Center);
        // El campo se mueve entre este hueco y el del panel compacto.
        let slot = GtkBox::new(Orientation::Horizontal, 0);
        slot.append(&shell);
        row.append(&lbl);
        row.append(&slot);
        top_chrome.append(&row);
        name_slot_expanded = Some(slot);
        name_shell = Some(shell);
        Some(entry)
    } else {
        None
    };
    top_chrome.append(&header_handle);

    // ---------- Barra inferior: [Nueva carpeta] [filtro] ··· [Cancelar] [Abrir] ----------
    // Flota sobre los archivos, que pasan por debajo desenfocados, con fondo translúcido como
    // la barra lateral (acrílico). El relleno va en el CSS (`.branches-file-chooser-footer`)
    // y no en márgenes, para que el filete del pie quede justo encima de la barra.
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_start(SIDEBAR_WIDTH)
        .css_classes(["branches-file-chooser-footer"])
        .build();
    let (new_folder_wrap, new_folder_btn) =
        footer_button(if es { "Nueva carpeta" } else { "New Folder" }, false);
    new_folder_wrap.set_visible(is_save || opts.directory);
    footer.append(&new_folder_wrap);

    // Tipo de archivo: el selector de Ajustes a 22 px, como los botones del pie (no un
    // `DropDown` de GTK, que medía el doble).
    let filter_select = if opts.filters.len() > 1 {
        let (btn, icon, label) = location_button();
        icon.set_visible(false);
        btn.set_width_request(170);
        btn.set_tooltip_text(Some(if es { "Tipo de archivo" } else { "File type" }));
        footer.append(&btn);
        Some((btn, label))
    } else {
        None
    };

    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    footer.append(&spacer);

    let (cancel_wrap, cancel_btn) = footer_button(if es { "Cancelar" } else { "Cancel" }, false);
    let accept_label = opts
        .accept_label
        .clone()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.replace('_', ""))
        .unwrap_or_else(|| {
            match (is_save, opts.directory, es) {
                (true, _, true) => "Guardar",
                (true, _, false) => "Save",
                (false, true, true) => "Elegir",
                (false, true, false) => "Choose",
                (false, false, true) => "Abrir",
                (false, false, false) => "Open",
            }
            .to_string()
        });
    let (accept_wrap, accept_btn) = footer_button(&accept_label, true);
    accept_btn.set_sensitive(false);
    cancel_wrap.set_width_request(78);
    accept_wrap.set_width_request(78);
    footer.append(&cancel_wrap);
    footer.append(&accept_wrap);
    window.set_default_widget(Some(&accept_btn));

    // ---------- Ensamblaje (mismo esquema que la ventana de Branches) ----------
    let right_frosted = malus_de_common::frosted_header::FrostedHeaderOverlay::new(
        pane.widget(),
        &top_chrome,
        24.0,
        6.0,
        malus_de_common::frosted_header::FrostedHeaderKind::Content,
    );
    right_frosted.set_footer(&footer);
    right_frosted.set_uniform(true);
    right_frosted.set_hairlines(true);
    {
        let p = Rc::downgrade(&pane);
        right_frosted.connect_header_height_changed(move |h| {
            if let Some(p) = p.upgrade() {
                p.set_top_inset(h.max(0));
            }
        });
        let p = Rc::downgrade(&pane);
        right_frosted.connect_footer_height_changed(move |h| {
            if let Some(p) = p.upgrade() {
                p.set_bottom_inset(h.max(0));
            }
        });
    }
    let right_pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["branches-content-pane", "sidebar-visible"])
        .hexpand(true)
        .vexpand(true)
        .build();
    right_pane.append(&right_frosted);

    // La hoja no tiene semáforo: la barra lateral sólo guarda un margen para arrastrar.
    let sidebar_top = gtk4::WindowHandle::builder()
        .child(
            &GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .height_request(12)
                .build(),
        )
        .build();
    sidebar.widget().set_vexpand(true);
    sidebar.widget().set_hexpand(true);
    let sidebar_frosted = malus_de_common::frosted_header::FrostedHeaderOverlay::new(
        sidebar.widget(),
        &sidebar_top,
        24.0,
        4.0,
        malus_de_common::frosted_header::FrostedHeaderKind::Sidebar,
    );
    let left_pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(SIDEBAR_WIDTH)
        .css_classes(["branches-sidebar-pane"])
        .halign(Align::Start)
        .hexpand(false)
        .vexpand(true)
        .build();
    left_pane.append(&sidebar_frosted);

    let split = crate::app_window::frosted_sidebar::BranchesSplitBox::new(&right_pane, &left_pane);

    // ---------- Guardar compacto: «Guardar como», «Ubicación» y los botones ----------
    let mut stack = None;
    let mut compact = None;
    let mut expand_btn = None;
    if let Some(name_slot_expanded) = name_slot_expanded {
        let grid = Grid::builder()
            .row_spacing(10)
            .column_spacing(8)
            .halign(Align::Fill)
            .build();
        let name_lbl = Label::builder()
            .label(if es { "Guardar como:" } else { "Save As:" })
            .xalign(1.0)
            .css_classes(["branches-fc-compact-label"])
            .build();
        let name_slot_compact = GtkBox::builder().hexpand(true).build();
        grid.attach(&name_lbl, 0, 0, 1, 1);
        grid.attach(&name_slot_compact, 1, 0, 2, 1);
        let loc_lbl = Label::builder()
            .label(if es { "Ubicación:" } else { "Where:" })
            .xalign(1.0)
            .css_classes(["branches-fc-compact-label"])
            .build();
        let (loc_btn, loc_icon, loc_label) = location_button();
        loc_btn.set_hexpand(true);
        let expand = disclosure_button(true);
        grid.attach(&loc_lbl, 0, 1, 1, 1);
        grid.attach(&loc_btn, 1, 1, 1, 1);
        grid.attach(&expand, 2, 1, 1, 1);
        locations.push((loc_btn, loc_icon, loc_label));

        let buttons_compact = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::End)
            .margin_top(20)
            .build();
        let compact_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["branches-fc-compact"])
            .build();
        compact_box.append(&grid);
        compact_box.append(&buttons_compact);

        let st = Stack::builder()
            .hhomogeneous(false)
            .vhomogeneous(false)
            .transition_type(gtk4::StackTransitionType::None)
            .build();
        st.add_named(&split, Some("expanded"));
        st.add_named(&compact_box, Some("compact"));
        window.set_child(Some(&st));
        stack = Some(st);
        compact = Some(CompactParts {
            name_shell: name_shell.clone().expect("Guardar tiene campo de nombre"),
            name_slot_compact,
            name_slot_expanded,
            buttons_compact,
            footer: footer.clone(),
            cancel: cancel_wrap.clone(),
            accept: accept_wrap.clone(),
        });
        expand_btn = Some(expand);
    } else {
        window.set_child(Some(&split));
    }

    let fc = Rc::new(FileChooser {
        window: window.clone(),
        active_filter: RefCell::new(
            opts.current_filter
                .clone()
                .or_else(|| opts.filters.first().cloned()),
        ),
        opts,
        pane: pane.clone(),
        sidebar,
        title_label,
        back_btn: back_btn.clone(),
        forward_btn: forward_btn.clone(),
        accept_btn: accept_btn.clone(),
        name_entry,
        locations,
        stack,
        compact,
        expanded: Cell::new(start_expanded),
        accepted,
        finished: Cell::new(false),
        expanded_size: Cell::new(expanded_size),
        view_options: RefCell::new(None),
        _config_monitor: config_monitor,
        self_ref: RefCell::new(Weak::new()),
    });
    *weak_holder.borrow_mut() = Rc::downgrade(&fc);
    *fc.self_ref.borrow_mut() = Rc::downgrade(&fc);

    // ---------- Señales ----------
    for (index, (btn, _, _)) in fc.locations.iter().enumerate() {
        let w = Rc::downgrade(&fc);
        btn.connect_clicked(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.show_location_menu(index);
            }
        });
    }
    for (btn, expand) in [(expand_btn, true), (collapse_btn, false)] {
        if let Some(btn) = btn {
            let w = Rc::downgrade(&fc);
            btn.connect_clicked(move |_| {
                if let Some(fc) = w.upgrade() {
                    fc.set_expanded(expand, true);
                }
            });
        }
    }
    {
        let w = Rc::downgrade(&fc);
        back_btn.connect_clicked(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.pane.go_back();
            }
        });
        let w = Rc::downgrade(&fc);
        forward_btn.connect_clicked(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.pane.go_forward();
            }
        });
    }
    for (mode, btn) in view_buttons {
        let w = Rc::downgrade(&fc);
        btn.connect_clicked(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.set_view_mode(&mode);
            }
        });
    }
    {
        let w = Rc::downgrade(&fc);
        search.connect_search_changed(move |s| {
            if let Some(fc) = w.upgrade() {
                fc.pane.set_search_query(s.text().to_string());
            }
        });
    }
    {
        let w = Rc::downgrade(&fc);
        cancel_btn.connect_clicked(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.finish(None);
            }
        });
        let w = Rc::downgrade(&fc);
        accept_btn.connect_clicked(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.accept();
            }
        });
        let w = Rc::downgrade(&fc);
        new_folder_btn.connect_clicked(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.ask_new_folder();
            }
        });
    }
    if let Some(entry) = fc.name_entry.as_ref() {
        let w = Rc::downgrade(&fc);
        entry.connect_changed(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.refresh_accept_sensitivity();
            }
        });
        let w = Rc::downgrade(&fc);
        entry.connect_activate(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.accept();
            }
        });
    }
    if let Some((btn, label)) = filter_select {
        let initial = fc
            .active_filter
            .borrow()
            .clone()
            .or_else(|| fc.opts.filters.first().cloned());
        label.set_label(initial.as_ref().map(|f| f.0.as_str()).unwrap_or(""));
        let w = Rc::downgrade(&fc);
        btn.connect_clicked(move |b| {
            if let Some(fc) = w.upgrade() {
                fc.show_filter_menu(b, &label);
            }
        });
    }
    {
        let w = Rc::downgrade(&fc);
        window.connect_close_request(move |_| {
            if let Some(fc) = w.upgrade() {
                fc.finish(None);
            }
            glib::Propagation::Proceed
        });
    }

    // Esc cancela, Intro acepta (en fase de captura, antes del renombrado de las vistas),
    // Cmd/Ctrl+Shift+. muestra los ocultos y Cmd/Ctrl+Shift+G va a una carpeta.
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let w = Rc::downgrade(&fc);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(fc) = w.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let cmd = mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            match key {
                gdk::Key::Escape => {
                    fc.finish(None);
                    glib::Propagation::Stop
                }
                gdk::Key::Return | gdk::Key::KP_Enter => {
                    fc.accept();
                    glib::Propagation::Stop
                }
                gdk::Key::period | gdk::Key::greater if cmd && shift => {
                    fc.pane.toggle_hidden();
                    fc.save_view_state();
                    glib::Propagation::Stop
                }
                gdk::Key::j | gdk::Key::J if cmd && !shift => {
                    fc.toggle_view_options();
                    glib::Propagation::Stop
                }
                gdk::Key::_1 | gdk::Key::_2 | gdk::Key::_3 | gdk::Key::_4 if cmd && !shift => {
                    let mode = match key {
                        gdk::Key::_1 => "icons",
                        gdk::Key::_2 => "list",
                        gdk::Key::_3 => "columns",
                        _ => "gallery",
                    };
                    fc.set_view_mode(mode);
                    glib::Propagation::Stop
                }
                gdk::Key::g | gdk::Key::G if cmd && shift => {
                    fc.ask_go_to_folder();
                    glib::Propagation::Stop
                }
                gdk::Key::Up if cmd => {
                    fc.pane.go_up();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
    }
    window.add_controller(keys);

    // Abrir un archivo en cualquier vista (doble clic, menú «Abrir») lo elige.
    {
        let w = Rc::downgrade(&fc);
        crate::fs_backend::set_open_file_hook(Some(Rc::new(move |path: &Path| {
            if let Some(fc) = w.upgrade() {
                fc.on_file_activated(path);
            }
            true
        })));
    }

    fc.install_actions();
    {
        // Menú del fondo de las vistas (Visualización, Agrupar, Ordenar, Opciones…).
        let w = Rc::downgrade(&fc);
        crate::app_window::set_background_menu_state_provider(Some(Rc::new(
            move |root: &gtk4::Widget| {
                let fc = w.upgrade()?;
                if fc.window.upcast_ref::<gtk4::Widget>() != root {
                    return None;
                }
                Some(fc.background_menu_state())
            },
        )));
    }
    // Al volver al panel, se relee la carpeta por si algo cambió mientras tanto.
    {
        let w = Rc::downgrade(&fc);
        window.connect_is_active_notify(move |win| {
            if win.is_active() {
                if let Some(fc) = w.upgrade() {
                    fc.pane.sync_from_filesystem();
                }
            }
        });
    }
    // Tamaño del panel expandido: se recuerda el último.
    for prop in ["default-width", "default-height"] {
        let w = Rc::downgrade(&fc);
        window.connect_notify_local(Some(prop), move |win, _| {
            if let Some(fc) = w.upgrade() {
                if fc.expanded.get() && win.is_resizable() && !win.is_maximized() {
                    let (dw, dh) = win.default_size();
                    if dw > 0 && dh > 0 {
                        fc.expanded_size.set((dw, dh));
                    }
                }
            }
        });
    }

    fc.apply_filter();
    fc.on_path_changed(&start_folder);
    fc.set_expanded(start_expanded, false);

    // Ventana de la app que lo pidió (portal o `file_chooser::choose`). Con xdg-foreign el
    // panel queda como su hijo y el compositor lo ancla a ella; si no, usa su heurística.
    if let Some(parent) = std::env::var(malus_de_common::file_chooser::PARENT_ENV)
        .ok()
        .filter(|p| !p.is_empty())
    {
        WidgetExt::realize(&window);
        if malus_de_common::file_chooser::set_transient_for_exported(
            window.upcast_ref(),
            &parent,
        ) {
            tracing::debug!("Panel Abrir/Guardar anclado a {parent}");
        } else {
            tracing::info!("Ventana padre «{parent}» no importable; se ancla por heurística");
        }
    }
    window.present();

    if let Some(entry) = fc.name_entry.as_ref() {
        entry.grab_focus();
        let name = entry.text();
        entry.select_region(0, stem_char_len(name.as_str()));
    }

    // El panel vive mientras viva la ventana.
    let keep = fc.clone();
    window.connect_destroy(move |_| {
        crate::fs_backend::set_open_file_hook(None);
        crate::app_window::set_background_menu_state_provider(None);
        let _ = &keep;
    });
}

impl FileChooser {
    fn on_path_changed(&self, path: &Path) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        self.title_label.set_label(&name);
        for (_, icon, label) in &self.locations {
            label.set_label(&name);
            icon.set_icon_name(Some(folder_icon_name(path)));
        }
        self.back_btn.set_sensitive(self.pane.can_go_back());
        self.forward_btn.set_sensitive(self.pane.can_go_forward());
        self.sidebar.highlight_path(&path.to_path_buf());
        self.refresh_accept_sensitivity();
        self.refresh_view_options();
    }

    fn set_view_mode(&self, mode: &str) {
        self.pane.set_view_mode(mode);
        self.save_view_state();
        self.refresh_view_options();
    }

    /// Guarda vista, ocultos, orden y tamaño del panel expandido para el próximo panel.
    fn save_view_state(&self) {
        let path = view_state_path();
        let (sort_by, sort_order) = self.pane.sort_settings();
        let (width, height) = self.expanded_size.get();
        let next = ChooserViewState {
            view_mode: Some(self.pane.view_mode()),
            show_hidden: self.pane.show_hidden(),
            sort_by: Some(sort_by.as_str().to_string()),
            sort_order: Some(sort_order.as_str().to_string()),
            width: Some(width),
            height: Some(height),
        };
        if load_view_state(&path) != next {
            save_view_state(&path, &next);
        }
    }

    fn background_menu_state(&self) -> crate::app_window::BackgroundMenuState {
        let view_mode = match self.pane.view_mode().as_str() {
            "list" => "list",
            "columns" => "columns",
            "gallery" => "gallery",
            _ => "icons",
        };
        let (sort_by, _) = self.pane.sort_settings();
        let group_by = self.pane.group_by();
        crate::app_window::BackgroundMenuState {
            view_mode,
            sort_by,
            group_by,
            use_groups: group_by.is_active(),
            search_criteria_visible: false,
            has_search_criteria: false,
            view_options_open: self.view_options.borrow().is_some(),
        }
    }

    /// Ordena como la ventana de Branches: el mismo criterio conserva el sentido; uno nuevo
    /// empieza por el suyo (fechas y tamaño de mayor a menor).
    fn sort_by(&self, by: crate::state::SortBy) {
        use crate::state::{SortBy, SortOrder};
        let (prev_by, prev_order) = self.pane.sort_settings();
        let order = if by == prev_by {
            prev_order
        } else {
            match by {
                SortBy::DateLastOpened
                | SortBy::DateAdded
                | SortBy::DateModified
                | SortBy::DateCreated
                | SortBy::Size => SortOrder::Descending,
                SortBy::Name | SortBy::Kind | SortBy::Tags => SortOrder::Ascending,
            }
        };
        self.pane.set_sort(by, order);
        self.save_view_state();
        self.refresh_view_options();
    }

    /// Acciones `win.*` que usan los menús contextuales de las vistas.
    fn install_actions(&self) {
        let actions = gio::SimpleActionGroup::new();
        let add_str = |name: &str, f: Rc<dyn Fn(&FileChooser, &str)>| {
            let act = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let w = self.self_weak();
            act.connect_activate(move |_, param| {
                if let (Some(fc), Some(v)) = (w.upgrade(), param.and_then(|p| p.str())) {
                    f(&fc, v);
                }
            });
            actions.add_action(&act);
        };
        add_str("set_view_mode", Rc::new(|fc, v| fc.set_view_mode(v)));
        add_str(
            "sort_by",
            Rc::new(|fc, v| fc.sort_by(crate::state::SortBy::from_str(v))),
        );
        add_str(
            "group_by",
            Rc::new(|fc, v| {
                fc.pane.set_group_by(crate::state::GroupBy::from_str(v));
                fc.refresh_view_options();
            }),
        );
        let add = |name: &str, f: Rc<dyn Fn(&FileChooser)>| {
            let act = gio::SimpleAction::new(name, None);
            let w = self.self_weak();
            act.connect_activate(move |_, _| {
                if let Some(fc) = w.upgrade() {
                    f(&fc);
                }
            });
            actions.add_action(&act);
        };
        add(
            "toggle_use_groups",
            Rc::new(|fc| {
                fc.pane.set_use_groups(!fc.pane.use_groups());
                fc.refresh_view_options();
            }),
        );
        add("align_icons", Rc::new(|fc| fc.pane.align_icon_grid()));
        add("show_view_options", Rc::new(|fc| fc.toggle_view_options()));
        add("reload", Rc::new(|fc| fc.pane.reload()));
        self.window.insert_action_group("win", Some(&actions));
    }

    fn view_options_snapshot(&self) -> crate::view_options::ViewOptionsSnapshot {
        let folder_path = self.pane.current_path();
        let folder_name = folder_display_name(&folder_path);
        let (sort_by, _) = self.pane.sort_settings();
        let always_open_view = crate::db::open_db()
            .ok()
            .and_then(|conn| crate::db::get_folder_always_open_view(&conn, &folder_path));
        crate::view_options::ViewOptionsSnapshot {
            folder_name,
            folder_path,
            view_mode: self.pane.view_mode(),
            group_by: self.pane.group_by(),
            sort_by,
            icon_layout_mode: self.pane.icon_layout_mode(),
            always_open_view,
        }
    }

    fn refresh_view_options(&self) {
        let vo = self.view_options.borrow().clone();
        if let Some(vo) = vo {
            vo.refresh(self.view_options_snapshot());
        }
    }

    /// «Opciones de visualización» (⌘J), la misma ventana que en Branches.
    fn toggle_view_options(&self) {
        if let Some(existing) = self.view_options.borrow_mut().take() {
            existing.close();
            return;
        }
        let w = self.self_weak();
        let (w_gb, w_sb, w_prev, w_save, w_closed) =
            (w.clone(), w.clone(), w.clone(), w.clone(), w);
        let callbacks = crate::view_options::ViewOptionsCallbacks {
            on_group_by: Rc::new(move |gb| {
                if let Some(fc) = w_gb.upgrade() {
                    fc.pane.set_group_by(gb);
                }
            }),
            on_sort_by: Rc::new(move |sb| {
                let Some(fc) = w_sb.upgrade() else { return };
                if let Some(sb) = sb {
                    if fc.pane.view_mode() == "icons" {
                        fc.pane.set_icon_layout_mode(crate::db::LayoutMode::Auto);
                    }
                    let (_, order) = fc.pane.sort_settings();
                    fc.pane.set_sort(sb, order);
                    fc.save_view_state();
                } else if fc.pane.view_mode() == "icons" {
                    fc.pane.set_icon_layout_mode(crate::db::LayoutMode::Freeform);
                }
            }),
            on_config_preview: Rc::new(move |cfg| {
                if let Some(fc) = w_prev.upgrade() {
                    fc.pane.apply_branches_config(&cfg);
                }
            }),
            on_config_save_defaults: Rc::new(move |cfg| {
                let _ = cfg.save();
                if let Some(fc) = w_save.upgrade() {
                    fc.pane.apply_branches_config(&cfg);
                }
            }),
            on_always_open_changed: Rc::new(move |folder, mode| {
                if let Ok(conn) = crate::db::open_db() {
                    let _ = crate::db::set_folder_always_open_view(&conn, &folder, mode.as_deref());
                }
            }),
            on_closed: Rc::new(move || {
                if let Some(fc) = w_closed.upgrade() {
                    fc.view_options.borrow_mut().take();
                }
            }),
        };
        let vo = crate::view_options::ViewOptionsWindow::new(
            &self.window,
            self.view_options_snapshot(),
            callbacks,
        );
        *self.view_options.borrow_mut() = Some(vo.clone());
        vo.present();
    }

    /// Cambia entre el panel compacto y el expandido. `user` indica que lo pidió el usuario
    /// (se recuerda para la próxima vez y la ventana cambia de tamaño).
    fn set_expanded(&self, expanded: bool, user: bool) {
        let (Some(stack), Some(parts), Some(entry)) =
            (self.stack.as_ref(), self.compact.as_ref(), self.name_entry.as_ref())
        else {
            return;
        };
        self.expanded.set(expanded);
        let had_focus = entry.has_focus();
        if expanded {
            move_to_box(&parts.name_shell, &parts.name_slot_expanded);
            move_to_box(&parts.cancel, &parts.footer);
            move_to_box(&parts.accept, &parts.footer);
            stack.set_visible_child_name("expanded");
        } else {
            move_to_box(&parts.name_shell, &parts.name_slot_compact);
            move_to_box(&parts.cancel, &parts.buttons_compact);
            move_to_box(&parts.accept, &parts.buttons_compact);
            stack.set_visible_child_name("compact");
        }
        // El compacto se ajusta a su contenido (ventana no redimensionable); el expandido
        // vuelve al tamaño de siempre. El compositor recentra la hoja al cambiar de tamaño.
        self.window.set_resizable(expanded);
        if expanded {
            let (w, h) = self.expanded_size.get();
            self.window.set_default_size(w, h);
        } else {
            self.window.set_default_size(-1, -1);
        }
        if user {
            save_expanded_state(expanded);
        }
        if user || had_focus {
            entry.grab_focus_without_selecting();
        }
    }

    /// Menú del botón «Ubicación», como en macOS: la carpeta actual (✓) y sus padres; en el
    /// panel compacto, los favoritos; y los lugares recientes. Se abre con la carpeta actual
    /// justo encima del botón, igual que el selector de Ajustes.
    fn show_location_menu(&self, index: usize) {
        let Some((anchor, _, value)) = self.locations.get(index) else {
            return;
        };
        let es = malus_de_common::is_spanish_locale();
        let current = self.pane.current_path();
        let menu = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .css_classes(["branches-fc-location-menu"])
            .build();
        let popover = Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .position(gtk4::PositionType::Right)
            .css_classes(["malus-popover-menu"])
            .child(&menu)
            .build();
        let mut current_row: Option<gtk4::Widget> = None;
        let mut add_row = |path: PathBuf, checked: bool| {
            let row = GtkBox::new(Orientation::Horizontal, 6);
            row.append(
                &Label::builder()
                    .label(if checked { "✓" } else { "" })
                    .width_request(14)
                    .xalign(0.5)
                    .build(),
            );
            row.append(&Image::builder().icon_name(folder_icon_name(&path)).pixel_size(16).build());
            row.append(
                &Label::builder()
                    .label(folder_display_name(&path))
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
            );
            let btn = Button::builder()
                .child(&row)
                .has_frame(false)
                .css_classes(["popover-menu-item", "branches-fc-location-item"])
                .build();
            crate::app_window::attach_squircle_menu_hover(&btn);
            let w = self.self_weak();
            let pop = popover.downgrade();
            btn.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                if let Some(fc) = w.upgrade() {
                    fc.pane.navigate_to(path.clone());
                }
            });
            if checked {
                current_row = Some(btn.clone().upcast());
            }
            menu.append(&btn);
        };
        let separator = || GtkBox::builder().css_classes(["branches-fc-location-separator"]).build();
        let header = |text: &str| {
            Label::builder()
                .label(text)
                .xalign(0.0)
                .css_classes(["branches-fc-location-header"])
                .build()
        };

        let ancestors: Vec<PathBuf> = current.ancestors().map(Path::to_path_buf).collect();
        for (i, dir) in ancestors.iter().enumerate() {
            add_row(dir.clone(), i == 0);
        }
        // Sin barra lateral (compacto), los favoritos van en el menú.
        if !self.expanded.get() {
            let mut favorites: Vec<PathBuf> = Vec::new();
            if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
                favorites.push(home);
            }
            for dir in [
                glib::UserDirectory::Desktop,
                glib::UserDirectory::Documents,
                glib::UserDirectory::Downloads,
            ] {
                if let Some(p) = glib::user_special_dir(dir).filter(|p| p.is_dir()) {
                    if !favorites.contains(&p) {
                        favorites.push(p);
                    }
                }
            }
            menu.append(&separator());
            menu.append(&header(if es { "Favoritos" } else { "Favorites" }));
            for dir in favorites {
                add_row(dir, false);
            }
        }
        let recents: Vec<PathBuf> = load_recent_places()
            .into_iter()
            .filter(|p| *p != current)
            .collect();
        if !recents.is_empty() {
            menu.append(&separator());
            menu.append(&header(if es { "Lugares recientes" } else { "Recent Places" }));
            for dir in recents {
                add_row(dir, false);
            }
        }

        popover.set_parent(anchor);
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });

        // Como el `MacSelect` de Ajustes: el texto del menú queda alineado con el del botón
        // y la carpeta actual sobre el botón (el menú se centra en él y se desplaza).
        let bh = anchor.height().max(1);
        let (_, menu_h, _, _) = menu.measure(Orientation::Vertical, -1);
        let mut y_sel = None;
        let mut y = 0;
        let mut child = menu.first_child();
        while let Some(c) = child {
            let (_, h, _, _) = c.measure(Orientation::Vertical, -1);
            if current_row.as_ref() == Some(&c) {
                y_sel = Some(y + h / 2);
            }
            y += h;
            child = c.next_sibling();
        }
        let text_x = value
            .compute_point(anchor, &gtk4::graphene::Point::new(0.0, 0.0))
            .map(|p| p.x() as i32)
            .unwrap_or(0);
        // Relleno del menú (4) + margen del contenido de la fila (8) + ✓ + separación +
        // icono + separación.
        let text_inset = 4 + 8 + 14 + 6 + 16 + 6;
        popover.set_pointing_to(Some(&gdk::Rectangle::new(text_x - text_inset - 1, bh / 2, 1, 1)));
        let dy = y_sel.map(|ys| menu_h / 2 - ys).unwrap_or(0);
        popover.set_offset(0, dy);
        popover.popup();
    }

    /// Menú del selector de tipo de archivo: los filtros de la app con ✓ en el activo, abierto
    /// con la opción elegida sobre el botón (como el `MacSelect` de Ajustes).
    fn show_filter_menu(&self, anchor: &Button, value: &Label) {
        let active = self
            .active_filter
            .borrow()
            .clone()
            .or_else(|| self.opts.filters.first().cloned());
        let menu = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .css_classes(["branches-fc-location-menu"])
            .build();
        let popover = Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .position(gtk4::PositionType::Right)
            .css_classes(["malus-popover-menu"])
            .child(&menu)
            .build();
        let mut current_row: Option<gtk4::Widget> = None;
        for filter in self.opts.filters.iter().cloned() {
            let checked = active.as_ref() == Some(&filter);
            let row = GtkBox::new(Orientation::Horizontal, 6);
            row.append(
                &Label::builder()
                    .label(if checked { "✓" } else { "" })
                    .width_request(14)
                    .xalign(0.5)
                    .build(),
            );
            row.append(
                &Label::builder()
                    .label(&filter.0)
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
            );
            let btn = Button::builder()
                .child(&row)
                .has_frame(false)
                .css_classes(["popover-menu-item", "branches-fc-location-item"])
                .build();
            crate::app_window::attach_squircle_menu_hover(&btn);
            let w = self.self_weak();
            let pop = popover.downgrade();
            let value = value.clone();
            btn.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                if let Some(fc) = w.upgrade() {
                    value.set_label(&filter.0);
                    *fc.active_filter.borrow_mut() = Some(filter.clone());
                    fc.apply_filter();
                }
            });
            if checked {
                current_row = Some(btn.clone().upcast());
            }
            menu.append(&btn);
        }
        popover.set_parent(anchor);
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        let bh = anchor.height().max(1);
        let (_, menu_h, _, _) = menu.measure(Orientation::Vertical, -1);
        let mut y_sel = None;
        let mut y = 0;
        let mut child = menu.first_child();
        while let Some(c) = child {
            let (_, h, _, _) = c.measure(Orientation::Vertical, -1);
            if current_row.as_ref() == Some(&c) {
                y_sel = Some(y + h / 2);
            }
            y += h;
            child = c.next_sibling();
        }
        let text_x = value
            .compute_point(anchor, &gtk4::graphene::Point::new(0.0, 0.0))
            .map(|p| p.x() as i32)
            .unwrap_or(0);
        // Relleno del menú (4) + margen de la fila (8) + ✓ + separación.
        let text_inset = 4 + 8 + 14 + 6;
        popover.set_pointing_to(Some(&gdk::Rectangle::new(text_x - text_inset - 1, bh / 2, 1, 1)));
        popover.set_offset(0, y_sel.map(|ys| menu_h / 2 - ys).unwrap_or(0));
        popover.popup();
    }

    fn on_selection_changed(&self) {
        // En Guardar, elegir un archivo copia su nombre a «Guardar como», como en macOS.
        if let Some(entry) = self.name_entry.as_ref() {
            let sel = self.pane.get_selected_items();
            if let [item] = sel.as_slice() {
                if !item.is_dir {
                    entry.set_text(&item.name);
                }
            }
        }
        self.refresh_accept_sensitivity();
    }

    fn refresh_accept_sensitivity(&self) {
        let ok = match self.opts.mode {
            ChooserMode::Save => self
                .name_entry
                .as_ref()
                .is_some_and(|e| !e.text().trim().is_empty()),
            ChooserMode::SaveFiles => true,
            ChooserMode::Open if self.opts.directory => true,
            ChooserMode::Open => !self.pane.get_selected_items().is_empty(),
        };
        self.accept_btn.set_sensitive(ok);
    }

    fn apply_filter(&self) {
        let directory_only = self.opts.directory || self.opts.mode == ChooserMode::SaveFiles;
        let filter = self.active_filter.borrow().clone();
        let pred: Option<Rc<dyn Fn(&FileItem) -> bool>> = if directory_only {
            // Al elegir carpetas los archivos se ven atenuados en macOS; aquí, sin ellos.
            Some(Rc::new(|item: &FileItem| item.is_dir))
        } else {
            filter.map(|f| Rc::new(move |item: &FileItem| f.accepts(item)) as Rc<dyn Fn(&FileItem) -> bool>)
        };
        self.pane.set_item_filter(pred);
    }

    fn on_file_activated(&self, path: &Path) {
        match self.opts.mode {
            ChooserMode::Save => {
                if let (Some(entry), Some(name)) = (self.name_entry.as_ref(), path.file_name()) {
                    entry.set_text(&name.to_string_lossy());
                    entry.grab_focus();
                }
            }
            ChooserMode::SaveFiles => {}
            ChooserMode::Open if self.opts.directory => {}
            ChooserMode::Open => {
                let selection: Vec<PathBuf> = self
                    .pane
                    .get_selected_items()
                    .into_iter()
                    .filter(|i| !i.is_dir)
                    .map(|i| i.path)
                    .collect();
                let paths = if self.opts.multiple && selection.iter().any(|p| p == path) {
                    selection
                } else {
                    vec![path.to_path_buf()]
                };
                self.finish(Some(paths));
            }
        }
    }

    fn accept(&self) {
        if !self.accept_btn.is_sensitive() {
            return;
        }
        let selection = self.pane.get_selected_items();
        match self.opts.mode {
            ChooserMode::Open if self.opts.directory => {
                let dirs: Vec<PathBuf> = selection
                    .into_iter()
                    .filter(|i| i.is_dir)
                    .map(|i| i.path)
                    .collect();
                if dirs.is_empty() {
                    self.finish(Some(vec![self.pane.current_path()]));
                } else if self.opts.multiple {
                    self.finish(Some(dirs));
                } else {
                    self.finish(Some(vec![dirs[0].clone()]));
                }
            }
            ChooserMode::Open => {
                if let [item] = selection.as_slice() {
                    if item.is_dir {
                        self.pane.navigate_to(item.path.clone());
                        return;
                    }
                }
                let mut files: Vec<PathBuf> = selection
                    .into_iter()
                    .filter(|i| !i.is_dir)
                    .map(|i| i.path)
                    .collect();
                if files.is_empty() {
                    return;
                }
                if !self.opts.multiple {
                    files.truncate(1);
                }
                self.finish(Some(files));
            }
            ChooserMode::Save => {
                let Some(entry) = self.name_entry.as_ref() else {
                    return;
                };
                let name = entry.text().trim().to_string();
                if name.is_empty() {
                    return;
                }
                let folder = self.pane.current_path();
                let target = if name.starts_with('/') {
                    PathBuf::from(&name)
                } else if let Some(rest) = name.strip_prefix("~/") {
                    std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .unwrap_or_default()
                        .join(rest)
                } else {
                    folder.join(&name)
                };
                if target.is_dir() {
                    self.pane.navigate_to(target);
                    entry.set_text(self.opts.current_name.as_deref().unwrap_or(""));
                    return;
                }
                if target.exists() {
                    self.confirm_replace(target);
                } else {
                    self.finish(Some(vec![target]));
                }
            }
            ChooserMode::SaveFiles => {
                let folder = match selection.as_slice() {
                    [item] if item.is_dir => item.path.clone(),
                    _ => self.pane.current_path(),
                };
                let targets: Vec<PathBuf> = self
                    .opts
                    .files
                    .iter()
                    .filter_map(|f| f.file_name().map(|n| folder.join(n)))
                    .collect();
                self.finish(Some(targets));
            }
        }
    }

    /// Escribe la respuesta (si la hay) y cierra el proceso. Sólo la primera llamada cuenta.
    fn finish(&self, paths: Option<Vec<PathBuf>>) {
        if self.finished.replace(true) {
            return;
        }
        self.save_view_state();
        if let Some(vo) = self.view_options.borrow_mut().take() {
            vo.close();
        }
        if let Some(paths) = paths {
            // «Lugares recientes»: la carpeta donde se guardó o de donde se abrió.
            if let Some(first) = paths.first() {
                let folder = if first.is_dir() && self.opts.directory {
                    Some(first.as_path())
                } else {
                    first.parent()
                };
                if let Some(folder) = folder {
                    remember_recent_place(folder);
                    if let Some(app_id) = requesting_app_id() {
                        remember_app_folder(&app_folders_path(), &app_id, folder);
                    }
                }
            }
            let result = ChooserResult {
                uris: paths.iter().map(|p| path_uri(p)).collect(),
                current_filter: self.active_filter.borrow().clone(),
            };
            match serde_json::to_string(&result) {
                Ok(json) => {
                    let mut out = std::io::stdout().lock();
                    let _ = writeln!(out, "{json}");
                    let _ = out.flush();
                    self.accepted.set(true);
                }
                Err(e) => tracing::error!("No se pudo serializar la respuesta del panel: {e}"),
            }
        }
        if let Some(app) = self.window.application() {
            app.quit();
        }
    }

    fn confirm_replace(&self, target: PathBuf) {
        let fc_weak = self.self_weak();
        let t = target.clone();
        crate::sheet_dialogs::confirm_replace(self.window.upcast_ref(), &target, move || {
            if let Some(fc) = fc_weak.upgrade() {
                fc.finish(Some(vec![t.clone()]));
            }
        });
    }

    fn ask_new_folder(&self) {
        let fc_weak = self.self_weak();
        crate::sheet_dialogs::new_folder(
            self.window.upcast_ref(),
            &self.pane.current_path(),
            move |name| {
                let Some(fc) = fc_weak.upgrade() else { return };
                let dir = fc.pane.current_path().join(&name);
                match std::fs::create_dir(&dir) {
                    Ok(()) => fc.pane.navigate_to(dir),
                    Err(e) => crate::app_window::show_branches_alert_modal(
                        Some(fc.window.upcast_ref()),
                        if malus_de_common::is_spanish_locale() {
                            "No se pudo crear la carpeta"
                        } else {
                            "The folder couldn’t be created"
                        },
                        &e.to_string(),
                        e.kind() == std::io::ErrorKind::PermissionDenied,
                    ),
                }
            },
        );
    }

    fn ask_go_to_folder(&self) {
        let fc_weak = self.self_weak();
        crate::sheet_dialogs::go_to_folder(
            self.window.upcast_ref(),
            &self.pane.current_path(),
            move |path| {
                let Some(fc) = fc_weak.upgrade() else { return };
                navigate_to_path(&fc.pane, path);
            },
        );
    }

    fn self_weak(&self) -> Weak<FileChooser> {
        self.self_ref.borrow().clone()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn carpeta_por_app() {
        let tmp = std::env::temp_dir().join(format!("malus-fc-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let store = tmp.join("folders.json");
        let a = tmp.join("a");
        let b = tmp.join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();

        assert_eq!(super::load_app_folder(&store, "zapfast"), None);
        super::remember_app_folder(&store, "zapfast", &a);
        super::remember_app_folder(&store, "com.microsoft.VSCode", &b);
        assert_eq!(super::load_app_folder(&store, "zapfast"), Some(a.clone()));
        assert_eq!(super::load_app_folder(&store, "com.microsoft.VSCode"), Some(b.clone()));

        // Una carpeta borrada no se ofrece y se limpia al guardar otra.
        std::fs::remove_dir(&a).unwrap();
        assert_eq!(super::load_app_folder(&store, "zapfast"), None);
        super::remember_app_folder(&store, "com.microsoft.VSCode", &b);
        assert!(!super::read_app_folders(&store).contains_key("zapfast"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    use super::*;

    #[test]
    fn ajustes_de_visualizacion() {
        let dir = std::env::temp_dir().join(format!("malus-fc-view-{}", std::process::id()));
        let store = dir.join("file-chooser-view.json");
        let _ = std::fs::remove_dir_all(&dir);
        // Sin archivo: valores por omisión y el tamaño de siempre.
        let empty = super::load_view_state(&store);
        assert_eq!(empty, super::ChooserViewState::default());
        assert_eq!(empty.expanded_size(), super::EXPANDED_SIZE);
        let state = super::ChooserViewState {
            view_mode: Some("list".into()),
            show_hidden: true,
            sort_by: Some("date".into()),
            sort_order: Some("desc".into()),
            width: Some(900),
            height: Some(640),
        };
        super::save_view_state(&store, &state);
        let back = super::load_view_state(&store);
        assert_eq!(back, state);
        assert_eq!(back.expanded_size(), (900, 640));
        // Tamaños absurdos o archivos de versiones anteriores sin campos.
        std::fs::write(&store, r#"{"width": 10, "height": 10}"#).unwrap();
        assert_eq!(super::load_view_state(&store).expanded_size(), super::EXPANDED_SIZE);
        std::fs::write(&store, r#"{"view_mode": "columns"}"#).unwrap();
        assert_eq!(
            super::load_view_state(&store).view_mode.as_deref(),
            Some("columns")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn glob_basico() {
        assert!(glob_match("*.png", "foto.png"));
        assert!(glob_match("*.png", "FOTO.PNG"));
        assert!(!glob_match("*.png", "foto.jpg"));
        assert!(glob_match("*.[pP][nN][gG]", "a.Png"));
        assert!(glob_match("informe-??.txt", "informe-01.txt"));
        assert!(!glob_match("informe-??.txt", "informe-1.txt"));
        assert!(glob_match("*", "lo-que-sea"));
        assert!(glob_match("[!a]*", "bcd"));
        assert!(!glob_match("[!a]*", "abc"));
        assert!(glob_match("[a-c]x", "bx"));
    }

    #[test]
    fn filtros_json() {
        let f = parse_filters(Some(r#"[["Imágenes", [[0, "*.png"], [1, "image/jpeg"]]]]"#));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, "Imágenes");
        assert_eq!(f[0].1[1], (1, "image/jpeg".to_string()));
        assert!(f[0].accepts_name("x.png"));
        assert!(parse_filters(Some("no es json")).is_empty());
    }

    #[test]
    fn modo_y_extension() {
        assert_eq!(ChooserMode::parse("save-files"), Some(ChooserMode::SaveFiles));
        assert_eq!(ChooserMode::parse("otro"), None);
        assert_eq!(stem_char_len("informe.final.pdf"), 13);
        assert_eq!(stem_char_len(".bashrc"), 7);
        assert_eq!(stem_char_len("añadir"), 6);
    }

    #[test]
    fn respuesta_json() {
        let r = ChooserResult {
            uris: vec!["file:///tmp/a%20b.txt".into()],
            current_filter: Some(ChooserFilter("Texto".into(), vec![(0, "*.txt".into())])),
        };
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"uris":["file:///tmp/a%20b.txt"],"current_filter":["Texto",[[0,"*.txt"]]]}"#
        );
    }
}
