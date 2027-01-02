//! Gestión de capturas (fotos y vídeos), guardado, miniaturas y carpeta de Cámara.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use gdk_pixbuf::{Colorspace, Pixbuf};
use malus_de_common::i18n::t;

use crate::capture::FrameBuffer;
use crate::recorder::VideoEncoder;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Photo,
    Video,
}

#[derive(Debug, Clone)]
pub struct MediaItem {
    pub path: PathBuf,
    pub kind: MediaKind,
    pub modified: SystemTime,
}

/// Resuelve la carpeta de capturas de Cámara (`~/Imágenes/Cámara` o `~/Pictures/Camera`).
pub fn captures_dir() -> PathBuf {
    let pictures = xdg_pictures_dir();
    pictures.join(t("camera.dir_camera"))
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn xdg_pictures_dir() -> PathBuf {
    let home = home_dir();
    if let Some(env_dir) = std::env::var_os("XDG_PICTURES_DIR") {
        let p = PathBuf::from(env_dir);
        if p.is_absolute() {
            return p;
        }
    }
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    if let Ok(content) = fs::read_to_string(config_dir.join("user-dirs.dirs")) {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("XDG_PICTURES_DIR=") {
                let raw = rest.trim().trim_matches('"');
                if let Some(rel) = raw.strip_prefix("$HOME/") {
                    return home.join(rel);
                }
                if raw == "$HOME" {
                    return home;
                }
                let p = PathBuf::from(raw);
                if p.is_absolute() {
                    return p;
                }
            }
        }
    }
    for candidate in ["Imágenes", "Pictures"] {
        let p = home.join(candidate);
        if p.is_dir() {
            return p;
        }
    }
    home.join("Pictures")
}

/// Genera una ruta única con fecha y hora para una foto o vídeo nuevo.
pub fn next_capture_path(kind: MediaKind, encoder: VideoEncoder) -> PathBuf {
    let dir = captures_dir();
    let (prefix, ext) = match kind {
        MediaKind::Photo => (t("camera.photo_prefix"), "jpg"),
        MediaKind::Video => (t("camera.video_prefix"), encoder.extension()),
    };
    let stem = malus_de_common::screenshot::dated_file_name(prefix);
    let candidate = dir.join(format!("{stem}.{ext}"));
    if !candidate.exists() {
        return candidate;
    }
    for i in 2..=999 {
        let alt = dir.join(format!("{stem} ({i}).{ext}"));
        if !alt.exists() {
            return alt;
        }
    }
    candidate
}

/// Guarda un fotograma RGB24 como JPEG de alta calidad (con respaldo PNG si falta el códec JPEG).
pub fn save_photo(frame: &FrameBuffer) -> Result<PathBuf, String> {
    let dir = captures_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = next_capture_path(MediaKind::Photo, VideoEncoder::Libopenh264);

    let pixbuf = Pixbuf::from_bytes(
        &glib::Bytes::from(&frame.data),
        Colorspace::Rgb,
        false,
        8,
        frame.width as i32,
        frame.height as i32,
        (frame.width * 3) as i32,
    );

    if pixbuf.savev(&path, "jpeg", &[("quality", "94")]).is_ok() {
        return Ok(path);
    }

    // Respaldo PNG sin dependencias externas si gdk-pixbuf no tuviera módulo JPEG.
    let png_path = path.with_extension("png");
    let file = fs::File::create(&png_path).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(file, frame.width, frame.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(&frame.data)
        .map_err(|e| e.to_string())?;
    Ok(png_path)
}

/// Lista las capturas recientes (fotos y vídeos) en la carpeta de Cámara, más nuevas primero.
pub fn list_captures(limit: usize) -> Vec<MediaItem> {
    list_captures_in(&captures_dir(), limit)
}

pub fn list_captures_in(dir: &Path, limit: usize) -> Vec<MediaItem> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<MediaItem> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            let kind = match ext.as_str() {
                "jpg" | "jpeg" | "png" | "webp" => MediaKind::Photo,
                "mp4" | "webm" | "mkv" | "mov" => MediaKind::Video,
                _ => return None,
            };
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some(MediaItem {
                path,
                kind,
                modified,
            })
        })
        .collect();
    items.sort_by(|a, b| b.modified.cmp(&a.modified));
    items.truncate(limit);
    items
}

/// Extrae o recupera de caché una miniatura JPEG de un vídeo usando `ffmpeg`.
pub fn video_thumbnail(video_path: &Path) -> Option<PathBuf> {
    let cache_dir = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".cache"))
        .join("malus-de-camera")
        .join("thumbs");
    let _ = fs::create_dir_all(&cache_dir);

    let stem = video_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("video");
    let thumb = cache_dir.join(format!("{stem}.jpg"));
    if thumb.exists() {
        return Some(thumb);
    }

    let ok = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(video_path)
        .args(["-frames:v", "1", "-vf", "scale=240:-1"])
        .arg(&thumb)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());

    if ok && thumb.exists() {
        Some(thumb)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_photos_and_videos_newest_first() {
        let dir = std::env::temp_dir().join(format!("malus-cam-gal-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.jpg"), b"1").unwrap();
        fs::write(dir.join("ignore.txt"), b"x").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(dir.join("b.mp4"), b"2").unwrap();

        let items = list_captures_in(&dir, 10);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].kind, MediaKind::Video);
        assert_eq!(items[1].kind, MediaKind::Photo);

        let _ = fs::remove_dir_all(&dir);
    }
}
