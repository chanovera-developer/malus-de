//! Utilidad compartida para tintar dinámicamente los íconos de carpeta SVG del tema activo
//! y soportar personalización por carpeta (color y glifo).
//!
//! Los íconos de carpeta de Colloid/Malus (`places/scalable/folder*.svg`) usan el color base
//! `#60c0f0` junto con capas de sombra/brillo en `#000000` y `#ffffff` con opacidad. Al sustituir
//! `#60c0f0` por el color global o el color personalizado de la carpeta, todas las carpetas
//! conservan sus relieves, transparencias y detalles vectoriales a resolución 2x.

use malus_de_common::apps::resolve_icon_file_path;
use malus_de_common::config::load_folder_tint_hex;
use gtk4::gdk;
use gtk4::gdk_pixbuf;
use gtk4::gio;
use gtk4::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_FOLDER_TEX_CACHE: usize = 512;

/// Personalización visual almacenada por carpeta (color hexadecimal `#rrggbb` y/o glifo SVG).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderCustomStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glyph_icon: Option<String>,
}

impl FolderCustomStyle {
    pub fn is_empty(&self) -> bool {
        self.color_hex.is_none() && self.glyph_icon.is_none()
    }
}

/// Paleta de colores predefinidos para carpetas individuales (hex, etiqueta ES, etiqueta EN).
pub const FOLDER_COLOR_PRESETS: &[(&str, &str, &str)] = &[
    ("#60c0f0", "Azul clásico", "Classic Blue"),
    ("#007aff", "Azul", "Blue"),
    ("#af52de", "Morado", "Purple"),
    ("#ff2d55", "Rosa", "Pink"),
    ("#ff3b30", "Rojo", "Red"),
    ("#ff9500", "Naranja", "Orange"),
    ("#ffcc00", "Amarillo", "Yellow"),
    ("#34c759", "Verde", "Green"),
    ("#8e8e93", "Grafito", "Graphite"),
];

/// Catálogo de glifos vectoriales tintables del tema Malus (`icon_name`, etiqueta ES, etiqueta EN).
pub const FOLDER_GLYPH_CATALOG: &[(&str, &str, &str)] = &[
    ("folder", "Sin glifo", "No Glyph"),
    ("folder-documents", "Documentos", "Documents"),
    ("folder-download", "Descargas", "Downloads"),
    ("folder-pictures", "Imágenes", "Pictures"),
    ("folder-videos", "Vídeos", "Videos"),
    ("folder-music", "Música", "Music"),
    ("folder-favorites", "Favoritos", "Favorites"),
    ("folder-projects", "Proyectos", "Projects"),
    ("folder-code", "Código", "Code"),
    ("folder-git", "Git", "Git"),
    ("folder-design", "Diseño", "Design"),
    ("folder-games", "Juegos", "Games"),
    ("folder-cloud", "Nube", "Cloud"),
    ("folder-book", "Libros", "Books"),
    ("folder-notes", "Notas", "Notes"),
    ("folder-locked", "Privado", "Private"),
    ("folder-network", "Red", "Network"),
    ("folder-database", "Base de datos", "Database"),
    ("folder-home", "Inicio", "Home"),
    ("folder-desktop", "Escritorio", "Desktop"),
    ("folder-mail", "Correo", "Mail"),
    ("folder-build", "Herramientas", "Build"),
    ("folder-script", "Scripts", "Scripts"),
    ("folder-tar", "Comprimidos", "Archives"),
];

pub fn normalize_hex_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_lowercase()))
    } else {
        None
    }
}

pub fn folder_custom_styles_path() -> PathBuf {
    let data_dir = std::env::var_os("XDG_DATA_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            home.join(".local/share")
        });
    data_dir.join("malus-de").join("folder-custom-styles.json")
}

#[derive(Default)]
struct StylesCache {
    path: PathBuf,
    mtime: Option<SystemTime>,
    loaded: bool,
    map: HashMap<String, FolderCustomStyle>,
}

thread_local! {
    static FOLDER_STYLES_CACHE: RefCell<StylesCache> = RefCell::new(StylesCache::default());
}

pub fn invalidate_folder_custom_styles_cache() {
    FOLDER_STYLES_CACHE.with(|cell| {
        cell.borrow_mut().loaded = false;
    });
}

fn canonical_path_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw == "/" {
        "/".to_string()
    } else {
        raw.trim_end_matches('/').to_string()
    }
}

fn load_styles_map_cached() -> HashMap<String, FolderCustomStyle> {
    let file_path = folder_custom_styles_path();
    let disk_mtime = std::fs::metadata(&file_path)
        .ok()
        .and_then(|m| m.modified().ok());

    FOLDER_STYLES_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.loaded && cache.path == file_path && cache.mtime == disk_mtime {
            return cache.map.clone();
        }
        let map: HashMap<String, FolderCustomStyle> = std::fs::read_to_string(&file_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        cache.path = file_path;
        cache.mtime = disk_mtime;
        cache.loaded = true;
        cache.map = map.clone();
        map
    })
}

fn write_styles_map(map: &HashMap<String, FolderCustomStyle>) -> std::io::Result<()> {
    let file_path = folder_custom_styles_path();
    if let Some(parent) = file_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(map)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp_path = file_path.with_extension("json.tmp");
    std::fs::write(&tmp_path, json)?;
    std::fs::rename(&tmp_path, &file_path)?;

    let disk_mtime = std::fs::metadata(&file_path)
        .ok()
        .and_then(|m| m.modified().ok());
    FOLDER_STYLES_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.path = file_path;
        cache.mtime = disk_mtime;
        cache.loaded = true;
        cache.map = map.clone();
    });
    Ok(())
}

/// Obtiene la personalización (color y/o glifo) configurada para una carpeta concreta.
pub fn get_folder_custom_style(path: &Path) -> Option<FolderCustomStyle> {
    let key = canonical_path_key(path);
    load_styles_map_cached()
        .remove(&key)
        .filter(|s| !s.is_empty())
}

/// Guarda o limpia (`None` o estilo vacío) la personalización de color y glifo de una carpeta.
pub fn set_folder_custom_style(
    path: &Path,
    style: Option<FolderCustomStyle>,
) -> std::io::Result<()> {
    let key = canonical_path_key(path);
    let mut map = load_styles_map_cached();
    let cleaned = style.and_then(|mut s| {
        s.color_hex = s.color_hex.as_deref().and_then(normalize_hex_color);
        s.glyph_icon = s
            .glyph_icon
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty() && is_folder_themed_name(g));
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    });
    match cleaned {
        Some(s) => {
            map.insert(key, s);
        }
        None => {
            map.remove(&key);
        }
    }
    write_styles_map(&map)
}

/// Migra las personalizaciones de carpeta (y subcarpetas descendientes) tras renombrar o mover.
pub fn rename_folder_custom_style(old_path: &Path, new_path: &Path) {
    let old_key = canonical_path_key(old_path);
    let new_key = canonical_path_key(new_path);
    if old_key == new_key {
        return;
    }
    let mut map = load_styles_map_cached();
    let prefix = format!("{old_key}/");
    let matching: Vec<(String, FolderCustomStyle)> = map
        .iter()
        .filter(|(k, _)| *k == &old_key || k.starts_with(&prefix))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if matching.is_empty() {
        return;
    }
    for (k, _) in &matching {
        map.remove(k);
    }
    for (k, v) in matching {
        let updated = if k == old_key {
            new_key.clone()
        } else {
            format!("{new_key}{}", &k[old_key.len()..])
        };
        map.insert(updated, v);
    }
    let _ = write_styles_map(&map);
}

fn is_folder_themed_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.contains("trash") {
        return false;
    }
    lower == "folder"
        || lower.starts_with("folder-")
        || lower.starts_with("folder_")
        || lower == "user-desktop"
        || lower == "user-home"
        || lower == "inode-directory"
}

fn load_raw_svg_cached(path: &PathBuf) -> Option<String> {
    thread_local! {
        static RAW_CACHE: RefCell<HashMap<PathBuf, Option<String>>> = RefCell::new(HashMap::new());
    }
    RAW_CACHE.with(|cell| {
        let mut map = cell.borrow_mut();
        if let Some(cached) = map.get(path) {
            return cached.clone();
        }
        let read = std::fs::read_to_string(path).ok();
        map.insert(path.clone(), read.clone());
        read
    })
}

fn render_tinted_folder_by_names(
    names: &[String],
    pixel_size: i32,
    target_hex: String,
) -> Option<gdk::Texture> {
    let primary_folder_name = names
        .iter()
        .find(|n| is_folder_themed_name(n.as_str()))?
        .clone();

    let render_px = (pixel_size.max(16) * 2).clamp(32, 256);

    thread_local! {
        static NAME_TEX_CACHE: RefCell<HashMap<(String, i32, String), Option<gdk::Texture>>> =
            RefCell::new(HashMap::new());
        static TEX_CACHE: RefCell<HashMap<(PathBuf, i32, String), gdk::Texture>> =
            RefCell::new(HashMap::new());
    }

    let fast_key = (primary_folder_name, render_px, target_hex.clone());
    if let Some(hit) = NAME_TEX_CACHE.with(|c| c.borrow().get(&fast_key).cloned()) {
        return hit;
    }

    let mut resolved_path: Option<PathBuf> = None;
    for name in names {
        if !is_folder_themed_name(name.as_str()) {
            continue;
        }
        if let Some(p) = resolve_icon_file_path(name.as_str()) {
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
            {
                resolved_path = Some(p);
                break;
            }
        }
    }
    if resolved_path.is_none() {
        resolved_path = resolve_icon_file_path("folder").filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
        });
    }
    let Some(svg_path) = resolved_path else {
        NAME_TEX_CACHE.with(|c| {
            let mut map = c.borrow_mut();
            if map.len() >= MAX_FOLDER_TEX_CACHE {
                map.clear();
            }
            map.insert(fast_key, None);
        });
        return None;
    };

    let key = (svg_path.clone(), render_px, target_hex.clone());
    if let Some(hit) = TEX_CACHE.with(|c| c.borrow().get(&key).cloned()) {
        NAME_TEX_CACHE.with(|c| {
            let mut map = c.borrow_mut();
            if map.len() >= MAX_FOLDER_TEX_CACHE {
                map.clear();
            }
            map.insert(fast_key, Some(hit.clone()));
        });
        return Some(hit);
    }

    let Some(raw_svg) = load_raw_svg_cached(&svg_path) else {
        return None;
    };
    if !raw_svg.contains("#60c0f0") && !raw_svg.contains("#60C0F0") {
        NAME_TEX_CACHE.with(|c| {
            let mut map = c.borrow_mut();
            if map.len() >= MAX_FOLDER_TEX_CACHE {
                map.clear();
            }
            map.insert(fast_key, None);
        });
        return None;
    }
    let tinted_svg = raw_svg
        .replace("#60c0f0", &target_hex)
        .replace("#60C0F0", &target_hex);

    let loader = gdk_pixbuf::PixbufLoader::with_type("svg").ok()?;
    loader.set_size(render_px, render_px);
    loader.write(tinted_svg.as_bytes()).ok()?;
    loader.close().ok()?;
    let pixbuf = loader.pixbuf()?;
    let texture = gdk::Texture::for_pixbuf(&pixbuf);

    TEX_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= MAX_FOLDER_TEX_CACHE {
            map.clear();
        }
        map.insert(key, texture.clone());
    });
    NAME_TEX_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= MAX_FOLDER_TEX_CACHE {
            map.clear();
        }
        map.insert(fast_key, Some(texture.clone()));
    });
    Some(texture)
}

/// Resuelve y renderiza un ícono de carpeta tintado aplicando color/glifo opcionales.
pub fn tinted_folder_texture_with_overrides(
    gicon: &gio::Icon,
    pixel_size: i32,
    color_override: Option<&str>,
    glyph_override: Option<&str>,
) -> Option<gdk::Texture> {
    let target_hex = color_override
        .and_then(normalize_hex_color)
        .unwrap_or_else(load_folder_tint_hex);

    let mut names: Vec<String> = Vec::new();
    if let Some(glyph) = glyph_override.filter(|g| is_folder_themed_name(g)) {
        names.push(glyph.to_string());
    }
    if let Some(themed) = gicon.downcast_ref::<gio::ThemedIcon>() {
        for n in themed.names() {
            names.push(n.as_str().to_string());
        }
    }
    if names.is_empty() {
        return None;
    }
    render_tinted_folder_by_names(&names, pixel_size, target_hex)
}

/// Renderiza un glifo de carpeta concreto tintado con un color opcional (útil en selectores de glifos).
pub fn tinted_folder_glyph_texture(
    glyph_icon: &str,
    color_override: Option<&str>,
    pixel_size: i32,
) -> Option<gdk::Texture> {
    if !is_folder_themed_name(glyph_icon) {
        return None;
    }
    let target_hex = color_override
        .and_then(normalize_hex_color)
        .unwrap_or_else(load_folder_tint_hex);
    let names = vec![glyph_icon.to_string(), "folder".to_string()];
    render_tinted_folder_by_names(&names, pixel_size, target_hex)
}

fn resolve_standalone_glyph_svg_path(glyph_icon: &str) -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".local/share/icons"));
    }
    roots.push(PathBuf::from("/usr/share/icons"));
    roots.extend(malus_de_common::paths::other_data_dirs().into_iter().map(|dir| dir.join("icons")));

    let themes = ["Colloid-Light", "Colloid", "Colloid-Dark", "Adwaita"];
    let rel_candidates = [
        format!("places/16/{glyph_icon}.svg"),
        format!("places/symbolic/{glyph_icon}-symbolic.svg"),
        format!("symbolic/places/{glyph_icon}-symbolic.svg"),
    ];

    for rel in &rel_candidates {
        for root in &roots {
            for theme in &themes {
                let p = root.join(theme).join(rel);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Renderiza únicamente el glifo monocromo de carpeta (sin la silueta de carpeta)
/// tintado con `color_hex`, ideal para el selector visual de «Personalizar carpeta».
pub fn standalone_folder_glyph_texture(
    glyph_icon: &str,
    color_hex: &str,
    pixel_size: i32,
) -> Option<gdk::Texture> {
    let target_hex = normalize_hex_color(color_hex)?;
    let render_px = (pixel_size.max(12) * 2).clamp(24, 128);

    thread_local! {
        static GLYPH_TEX_CACHE: RefCell<HashMap<(String, i32, String), Option<gdk::Texture>>> =
            RefCell::new(HashMap::new());
    }

    let key = (glyph_icon.to_string(), render_px, target_hex.clone());
    if let Some(hit) = GLYPH_TEX_CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }

    let svg_path = resolve_standalone_glyph_svg_path(glyph_icon);
    let rendered = svg_path.and_then(|p| {
        let raw = load_raw_svg_cached(&p)?;
        let tinted = raw
            .replace("currentColor", &target_hex)
            .replace("#363636", &target_hex)
            .replace("#333333", &target_hex)
            .replace("#dedede", &target_hex)
            .replace("#222222", &target_hex)
            .replace("#2e3436", &target_hex)
            .replace("\"#000\"", &format!("\"{target_hex}\""))
            .replace("#000000", &target_hex);
        let loader = gdk_pixbuf::PixbufLoader::with_type("svg").ok()?;
        loader.set_size(render_px, render_px);
        loader.write(tinted.as_bytes()).ok()?;
        loader.close().ok()?;
        let pixbuf = loader.pixbuf()?;
        Some(gdk::Texture::for_pixbuf(&pixbuf))
    });

    GLYPH_TEX_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= MAX_FOLDER_TEX_CACHE {
            map.clear();
        }
        map.insert(key, rendered.clone());
    });
    rendered
}

/// Resuelve y renderiza un ícono de carpeta tintado según `folder_color_idx` y `accent_color_idx`.
pub fn tinted_folder_texture(gicon: &gio::Icon, pixel_size: i32) -> Option<gdk::Texture> {
    tinted_folder_texture_with_overrides(gicon, pixel_size, None, None)
}

/// Resuelve y renderiza el ícono de carpeta considerando la personalización guardada para `path`.
pub fn tinted_folder_texture_for_path(
    path: &Path,
    gicon: &gio::Icon,
    pixel_size: i32,
) -> Option<gdk::Texture> {
    let custom = get_folder_custom_style(path);
    tinted_folder_texture_with_overrides(
        gicon,
        pixel_size,
        custom.as_ref().and_then(|s| s.color_hex.as_deref()),
        custom.as_ref().and_then(|s| s.glyph_icon.as_deref()),
    )
}

/// Aplica el ícono de carpeta tintado dinámicamente a un `gtk4::Image` si corresponde.
pub fn apply_tinted_folder_icon(img: &gtk4::Image, gicon: &gio::Icon, pixel_size: i32) -> bool {
    if let Some(tex) = tinted_folder_texture(gicon, pixel_size) {
        img.set_paintable(Some(&tex));
        img.set_pixel_size(pixel_size);
        true
    } else {
        false
    }
}

/// Aplica el ícono de carpeta tintado y con glifo personalizado por ruta a un `gtk4::Image`.
pub fn apply_tinted_folder_icon_for_path(
    img: &gtk4::Image,
    path: &Path,
    gicon: &gio::Icon,
    pixel_size: i32,
) -> bool {
    if let Some(tex) = tinted_folder_texture_for_path(path, gicon, pixel_size) {
        img.set_paintable(Some(&tex));
        img.set_pixel_size(pixel_size);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_themed_name_filter_includes_folders_and_excludes_trash() {
        assert!(is_folder_themed_name("folder"));
        assert!(is_folder_themed_name("folder-documents"));
        assert!(is_folder_themed_name("user-desktop"));
        assert!(!is_folder_themed_name("user-trash"));
        assert!(!is_folder_themed_name("application-x-executable"));
    }

    #[test]
    fn standalone_glyph_svg_exists_for_catalog_entries() {
        for &(glyph_name, _, _) in FOLDER_GLYPH_CATALOG {
            assert!(
                resolve_standalone_glyph_svg_path(glyph_name).is_some(),
                "falta SVG de glifo independiente para '{glyph_name}'"
            );
        }
    }

    #[test]
    fn folder_custom_style_persists_renames_and_clears_cleanly() {
        let tmp_data = std::env::temp_dir().join("malus_common_folder_style_test");
        let _ = std::fs::remove_dir_all(&tmp_data);
        std::fs::create_dir_all(&tmp_data).unwrap();
        let prev = std::env::var_os("XDG_DATA_HOME");
        std::env::set_var("XDG_DATA_HOME", &tmp_data);
        invalidate_folder_custom_styles_cache();

        let folder = Path::new("/tmp/mi-carpeta-test");
        let child = Path::new("/tmp/mi-carpeta-test/sub");
        let renamed = Path::new("/tmp/mi-carpeta-renombrada");
        let renamed_child = Path::new("/tmp/mi-carpeta-renombrada/sub");

        assert_eq!(get_folder_custom_style(folder), None);
        set_folder_custom_style(
            folder,
            Some(FolderCustomStyle {
                color_hex: Some("#FF3B30".to_string()),
                glyph_icon: Some("folder-code".to_string()),
            }),
        )
        .unwrap();
        set_folder_custom_style(
            child,
            Some(FolderCustomStyle {
                color_hex: Some("#34c759".to_string()),
                glyph_icon: None,
            }),
        )
        .unwrap();

        assert_eq!(
            get_folder_custom_style(folder),
            Some(FolderCustomStyle {
                color_hex: Some("#ff3b30".to_string()),
                glyph_icon: Some("folder-code".to_string()),
            })
        );

        rename_folder_custom_style(folder, renamed);
        assert_eq!(get_folder_custom_style(folder), None);
        assert_eq!(
            get_folder_custom_style(renamed),
            Some(FolderCustomStyle {
                color_hex: Some("#ff3b30".to_string()),
                glyph_icon: Some("folder-code".to_string()),
            })
        );
        assert_eq!(
            get_folder_custom_style(renamed_child),
            Some(FolderCustomStyle {
                color_hex: Some("#34c759".to_string()),
                glyph_icon: None,
            })
        );

        set_folder_custom_style(renamed, None).unwrap();
        assert_eq!(get_folder_custom_style(renamed), None);

        match prev {
            Some(v) => std::env::set_var("XDG_DATA_HOME", v),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
        invalidate_folder_custom_styles_cache();
        let _ = std::fs::remove_dir_all(&tmp_data);
    }
}
