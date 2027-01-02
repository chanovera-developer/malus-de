//! Descubrimiento de cámaras V4L2 (`/sys/class/video4linux`) y sondeo de resoluciones.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use malus_de_common::i18n::t;

/// Resolución de captura de cámara.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl Resolution {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub fn label(self) -> String {
        format!("{}×{}", self.width, self.height)
    }

    pub fn ffmpeg_size(self) -> String {
        format!("{}x{}", self.width, self.height)
    }

    pub const fn pixels(self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

/// Dispositivo de cámara V4L2 disponible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraDevice {
    pub path: PathBuf,
    pub card_name: String,
    pub display_name: String,
    pub resolutions: Vec<Resolution>,
}

impl CameraDevice {
    /// Elige la mejor resolución por defecto (prioriza 1280×720 HD, luego la más cercana <= 1080p).
    pub fn default_resolution(&self) -> Resolution {
        if let Some(&hd) = self
            .resolutions
            .iter()
            .find(|r| r.width == 1280 && r.height == 720)
        {
            return hd;
        }
        if let Some(&best_reasonable) = self
            .resolutions
            .iter()
            .find(|r| r.width <= 1920 && r.height <= 1080)
        {
            return best_reasonable;
        }
        self.resolutions
            .first()
            .copied()
            .unwrap_or(Resolution::new(1280, 720))
    }

    /// Selecciona una resolución preferida si está soportada; si no, la resolución por defecto.
    pub fn pick_resolution(&self, preferred: Option<Resolution>) -> Resolution {
        if let Some(pref) = preferred {
            if self.resolutions.contains(&pref) {
                return pref;
            }
        }
        self.default_resolution()
    }
}

/// Enumera todas las cámaras V4L2 utilizables del sistema.
pub fn discover_cameras() -> Vec<CameraDevice> {
    discover_cameras_in(Path::new("/sys/class/video4linux"), Path::new("/dev"), true)
}

pub fn discover_cameras_in(
    sysfs_dir: &Path,
    dev_dir: &Path,
    probe_formats: bool,
) -> Vec<CameraDevice> {
    let Ok(entries) = std::fs::read_dir(sysfs_dir) else {
        return Vec::new();
    };

    let mut nodes: Vec<(u32, PathBuf, String)> = entries
        .flatten()
        .filter_map(|entry| {
            let fname = entry.file_name();
            let name = fname.to_str()?.to_string();
            let num: u32 = name.strip_prefix("video")?.parse().ok()?;
            Some((num, entry.path(), name))
        })
        .collect();
    nodes.sort_by_key(|(num, _, _)| *num);

    let mut devices = Vec::new();
    for (_num, node_path, dev_name) in nodes {
        // Los dispositivos UVC/ISP crean nodos auxiliares de metadatos con index > 0.
        if let Ok(index) = std::fs::read_to_string(node_path.join("index")) {
            if index.trim() != "0" {
                continue;
            }
        }

        let dev_path = dev_dir.join(&dev_name);
        if !dev_path.exists() {
            continue;
        }

        let card_name = std::fs::read_to_string(node_path.join("name"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| dev_name.clone());

        let resolutions = if probe_formats {
            probe_device_resolutions(&dev_path)
        } else {
            default_fallback_resolutions()
        };

        let display_name = friendly_camera_name(&card_name, &dev_name);
        devices.push(CameraDevice {
            path: dev_path,
            card_name,
            display_name,
            resolutions,
        });
    }

    devices
}

/// Convierte el nombre de tarjeta del kernel en una etiqueta limpia para el usuario.
pub fn friendly_camera_name(card_name: &str, fallback: &str) -> String {
    let trimmed = card_name.trim();
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    if trimmed.eq_ignore_ascii_case("apple-isp") {
        return t("camera.builtin_camera").to_string();
    }
    // Muchos dispositivos UVC repiten el nombre tras «: », p. ej. «USB Camera: USB Camera».
    if let Some((left, right)) = trimmed.split_once(':') {
        let l = left.trim();
        let r = right.trim();
        if !l.is_empty() && (l.eq_ignore_ascii_case(r) || l.starts_with(r) || r.starts_with(l)) {
            return l.to_string();
        }
    }
    trimmed.to_string()
}

fn default_fallback_resolutions() -> Vec<Resolution> {
    vec![
        Resolution::new(1280, 720),
        Resolution::new(960, 540),
        Resolution::new(640, 480),
    ]
}

/// Sondea las resoluciones reales soportadas por un dispositivo `/dev/videoN` usando `ffmpeg`.
pub fn probe_device_resolutions(device: &Path) -> Vec<Resolution> {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-f", "v4l2", "-list_formats", "all", "-i"])
        .arg(device)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();

    let Ok(out) = output else {
        return default_fallback_resolutions();
    };
    let stderr = String::from_utf8_lossy(&out.stderr);
    let parsed = parse_ffmpeg_v4l2_resolutions(&stderr);
    if parsed.is_empty() {
        default_fallback_resolutions()
    } else {
        parsed
    }
}

/// Extrae resoluciones `WxH` de la salida de `ffmpeg -f v4l2 -list_formats all -i /dev/videoN`.
pub fn parse_ffmpeg_v4l2_resolutions(text: &str) -> Vec<Resolution> {
    let mut found: BTreeSet<(u32, u32)> = BTreeSet::new();

    for line in text.lines() {
        if !line.contains("Raw") && !line.contains("Compressed") {
            continue;
        }
        // Las resoluciones aparecen tras el último «:» de la línea.
        let tail = line.rsplit(':').next().unwrap_or("");
        for token in tail.split_whitespace() {
            let clean = token.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            if let Some((w_str, h_str)) = clean.split_once('x') {
                if let (Ok(w), Ok(h)) = (w_str.parse::<u32>(), h_str.parse::<u32>()) {
                    if (320..=3840).contains(&w) && (180..=2160).contains(&h) {
                        found.insert((w, h));
                    }
                }
            }
        }
    }

    let mut list: Vec<Resolution> = found
        .into_iter()
        .map(|(w, h)| Resolution::new(w, h))
        .collect();
    // De mayor a menor área; a igual área, mayor anchura primero.
    list.sort_by(|a, b| b.pixels().cmp(&a.pixels()).then_with(|| b.width.cmp(&a.width)));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_apple_isp_and_uvc_formats() {
        let sample = "\
[video4linux2,v4l2 @ 0x1] Raw       :        nv12 :           Y/UV 4:2:0 : 1280x720 960x720 960x540 640x480 640x360 320x180
[video4linux2,v4l2 @ 0x1] Compressed:       mjpeg :          Motion-JPEG : 1920x1080 1280x720 640x480
";
        let res = parse_ffmpeg_v4l2_resolutions(sample);
        assert_eq!(res[0], Resolution::new(1920, 1080));
        assert_eq!(res[1], Resolution::new(1280, 720));
        assert!(res.contains(&Resolution::new(960, 720)));
        assert!(res.contains(&Resolution::new(640, 480)));
        assert_eq!(res.last().copied(), Some(Resolution::new(320, 180)));
    }

    #[test]
    fn cleans_duplicate_uvc_names() {
        assert_eq!(
            friendly_camera_name("Integrated Camera: Integrated C", "video0"),
            "Integrated Camera"
        );
        assert_eq!(
            friendly_camera_name("Cámara del teléfono", "video2"),
            "Cámara del teléfono"
        );
    }

    #[test]
    fn discovers_only_index_zero_nodes_in_mock_sysfs() {
        let base = std::env::temp_dir().join(format!("malus-cam-dev-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sys = base.join("sys");
        let dev = base.join("dev");
        std::fs::create_dir_all(sys.join("video0")).unwrap();
        std::fs::create_dir_all(sys.join("video1")).unwrap();
        std::fs::create_dir_all(sys.join("video2")).unwrap();
        std::fs::create_dir_all(&dev).unwrap();

        std::fs::write(sys.join("video0/index"), "0\n").unwrap();
        std::fs::write(sys.join("video0/name"), "HD Webcam: HD Webcam\n").unwrap();
        std::fs::write(dev.join("video0"), b"").unwrap();

        std::fs::write(sys.join("video1/index"), "1\n").unwrap();
        std::fs::write(sys.join("video1/name"), "HD Webcam: HD Webcam\n").unwrap();
        std::fs::write(dev.join("video1"), b"").unwrap();

        std::fs::write(sys.join("video2/index"), "0\n").unwrap();
        std::fs::write(sys.join("video2/name"), "Cámara del teléfono\n").unwrap();
        std::fs::write(dev.join("video2"), b"").unwrap();

        let found = discover_cameras_in(&sys, &dev, false);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].display_name, "HD Webcam");
        assert_eq!(found[1].display_name, "Cámara del teléfono");

        let _ = std::fs::remove_dir_all(&base);
    }
}
