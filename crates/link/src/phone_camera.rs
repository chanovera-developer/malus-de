//! Cámara del teléfono Android como webcam (`v4l2loopback` + respaldo PipeWire/GStreamer, ADR 0019 Fase 2b).
//!
//! Usa `scrcpy --video-source=camera` (Android 12+) sin ventana de reproducción, volcando al
//! dispositivo virtual `/dev/videoN` («Cámara del teléfono») o, si el módulo `v4l2loopback` no
//! está cargado/firmado, al pipeline `gst-launch-1.0 ... ! pipewiresink`.

use crate::phone_mirror::command_exists;
use malus_de_common::phone::{
    is_valid_adb_serial, phone_camera_marker_path, PhoneCameraBackend, PhoneCameraFacing,
    PhoneCameraStatus, V4l2LoopbackState,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use tracing::{info, warn};

pub const PHONE_CAMERA_LABELS: &[&str] = &["Cámara del teléfono", "Malus Phone Camera"];

struct ActiveCameraSession {
    serial: String,
    backend: PhoneCameraBackend,
    v4l2_device: Option<String>,
    scrcpy_child: Child,
    gst_child: Option<Child>,
    pulse_null_sink_id: Option<String>,
    pulse_remap_source_id: Option<String>,
}

impl Drop for ActiveCameraSession {
    fn drop(&mut self) {
        if self.backend == PhoneCameraBackend::PipeWire {
            clear_pipewire_camera_marker();
        }
    }
}

fn write_pipewire_camera_marker(pid: u32) {
    if let Some(path) = phone_camera_marker_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, format!("{pid}\n"));
    }
}

fn clear_pipewire_camera_marker() {
    if let Some(path) = phone_camera_marker_path() {
        let _ = fs::remove_file(path);
    }
}

struct CameraInner {
    active: Option<ActiveCameraSession>,
    last_error: Option<String>,
}

pub struct PhoneCameraManager {
    inner: Arc<Mutex<CameraInner>>,
}

impl PhoneCameraManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(Mutex::new(CameraInner {
                active: None,
                last_error: None,
            })),
        })
    }

    pub fn active_serial(&self) -> Option<String> {
        let mut st = self.inner.lock().unwrap();
        reap_exited_camera(&mut st.active);
        st.active.as_ref().map(|a| a.serial.clone())
    }

    pub fn status(&self) -> PhoneCameraStatus {
        let mut st = self.inner.lock().unwrap();
        reap_exited_camera(&mut st.active);
        let (v4l2_state, v4l2_dev) = inspect_v4l2loopback_state(Path::new("/sys/devices/virtual/video4linux"));
        let pw_fallback = command_exists("gst-launch-1.0");
        match st.active.as_ref() {
            Some(active) => PhoneCameraStatus {
                active: true,
                device_serial: Some(active.serial.clone()),
                backend: active.backend,
                v4l2_device: active.v4l2_device.clone().or(v4l2_dev),
                v4l2_state,
                pipewire_fallback_available: pw_fallback,
                mic_active: active.pulse_remap_source_id.is_some(),
                last_error: st.last_error.clone(),
            },
            None => PhoneCameraStatus {
                active: false,
                device_serial: None,
                backend: PhoneCameraBackend::None,
                v4l2_device: v4l2_dev,
                v4l2_state,
                pipewire_fallback_available: pw_fallback,
                mic_active: false,
                last_error: st.last_error.clone(),
            },
        }
    }

    /// Inicia la cámara del teléfono como webcam.
    pub fn start_camera(
        &self,
        serial: &str,
        facing: PhoneCameraFacing,
        width: u32,
        height: u32,
        fps: u32,
        use_mic: bool,
    ) -> Result<PhoneCameraStatus, String> {
        if !command_exists("scrcpy") {
            return Err("No se encontró `scrcpy` en el sistema.".to_string());
        }
        let serial = serial.trim();
        if !is_valid_adb_serial(serial) {
            return Err("Número de serie ADB inválido".to_string());
        }
        let width = width.clamp(640, 3840);
        let height = height.clamp(480, 2160);
        let fps = if fps >= 60 { 60 } else { 30 };

        // Detener sesión previa si estaba activa.
        self.stop_camera();

        let (v4l2_state, v4l2_dev) = inspect_v4l2loopback_state(Path::new("/sys/devices/virtual/video4linux"));
        let (pulse_sink, pulse_src) = if use_mic {
            setup_virtual_phone_mic().unwrap_or((None, None))
        } else {
            (None, None)
        };

        let session = if v4l2_state == V4l2LoopbackState::Ready {
            let dev = v4l2_dev.ok_or_else(|| "Dispositivo v4l2loopback no encontrado".to_string())?;
            let args = build_scrcpy_camera_v4l2_args(serial, facing, width, height, fps, &dev, use_mic);
            let mut cmd = Command::new("scrcpy");
            cmd.args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if use_mic && pulse_sink.is_some() {
                cmd.env("PULSE_SINK", "malus_phone_mic_sink");
            }
            let child = cmd
                .spawn()
                .map_err(|e| format!("No se pudo iniciar cámara scrcpy (V4L2): {}", e))?;
            info!(
                "📷 [PhoneCamera] Cámara '{}' ({}x{}@{}fps, {:?}) activa en {}",
                serial, width, height, fps, facing, dev
            );
            ActiveCameraSession {
                serial: serial.to_string(),
                backend: PhoneCameraBackend::V4l2,
                v4l2_device: Some(dev),
                scrcpy_child: child,
                gst_child: None,
                pulse_null_sink_id: pulse_sink,
                pulse_remap_source_id: pulse_src,
            }
        } else if command_exists("gst-launch-1.0") {
            // Respaldo sin módulo del kernel: scrcpy MKV por stdout -> GStreamer -> pipewiresink.
            let args = build_scrcpy_camera_pipewire_args(serial, facing, width, height, fps, use_mic);
            let mut scrcpy_cmd = Command::new("scrcpy");
            scrcpy_cmd
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if use_mic && pulse_sink.is_some() {
                scrcpy_cmd.env("PULSE_SINK", "malus_phone_mic_sink");
            }
            let mut scrcpy_child = scrcpy_cmd
                .spawn()
                .map_err(|e| format!("No se pudo iniciar cámara scrcpy (PipeWire): {}", e))?;
            let stdout = scrcpy_child
                .stdout
                .take()
                .ok_or_else(|| "No se pudo enlazar stdout de scrcpy".to_string())?;
            let gst_child = Command::new("gst-launch-1.0")
                .args([
                    "-q",
                    "fdsrc",
                    "!",
                    "matroskademux",
                    "!",
                    "decodebin",
                    "!",
                    "videoconvert",
                    "!",
                    "pipewiresink",
                    "stream-properties=p,media.class=Video/Source,malus.camera=phone,node.description=\"Cámara del teléfono\"",
                ])
                .stdin(Stdio::from(stdout))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| {
                    let _ = scrcpy_child.kill();
                    format!("No se pudo iniciar respaldo PipeWire/GStreamer: {}", e)
                })?;
            write_pipewire_camera_marker(gst_child.id());
            info!(
                "📷 [PhoneCamera] Cámara '{}' ({}x{}@{}fps) activa en respaldo PipeWire",
                serial, width, height, fps
            );
            ActiveCameraSession {
                serial: serial.to_string(),
                backend: PhoneCameraBackend::PipeWire,
                v4l2_device: None,
                scrcpy_child,
                gst_child: Some(gst_child),
                pulse_null_sink_id: pulse_sink,
                pulse_remap_source_id: pulse_src,
            }
        } else {
            cleanup_virtual_phone_mic(pulse_sink.as_deref(), pulse_src.as_deref());
            let err = "No se encontró `v4l2loopback` ni `gst-launch-1.0` para crear la cámara virtual.".to_string();
            self.inner.lock().unwrap().last_error = Some(err.clone());
            return Err(err);
        };

        {
            let mut st = self.inner.lock().unwrap();
            st.last_error = None;
            st.active = Some(session);
        }
        Ok(self.status())
    }

    pub fn stop_camera(&self) -> bool {
        let mut st = self.inner.lock().unwrap();
        if let Some(mut active) = st.active.take() {
            let _ = active.scrcpy_child.kill();
            let _ = active.scrcpy_child.wait();
            if let Some(mut gst) = active.gst_child.take() {
                let _ = gst.kill();
                let _ = gst.wait();
            }
            cleanup_virtual_phone_mic(
                active.pulse_null_sink_id.as_deref(),
                active.pulse_remap_source_id.as_deref(),
            );
            info!("📷 [PhoneCamera] Cámara virtual del teléfono detenida");
            true
        } else {
            false
        }
    }

    /// Configura `v4l2loopback` de forma persistente mediante `pkexec` + `malus-de-phone-camera-setup.sh`.
    pub fn setup_v4l2loopback_module(&self) -> Result<String, String> {
        let script = resolve_setup_script()
            .ok_or_else(|| "No se encontró el script malus-de-phone-camera-setup.sh".to_string())?;
        let out = Command::new("pkexec")
            .arg(&script)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("No se pudo lanzar pkexec: {}", e))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                "No se pudo cargar el módulo v4l2loopback (comprueba si está instalado o firmado con Secure Boot).".to_string()
            } else {
                err
            })
        }
    }
}

pub fn build_scrcpy_camera_v4l2_args(
    serial: &str,
    facing: PhoneCameraFacing,
    width: u32,
    height: u32,
    fps: u32,
    v4l2_dev: &str,
    use_mic: bool,
) -> Vec<String> {
    let mut args = vec![
        "-s".to_string(),
        serial.to_string(),
        "--video-source=camera".to_string(),
        format!("--camera-facing={}", facing.as_str()),
        format!("--camera-size={width}x{height}"),
        format!("--camera-fps={fps}"),
        format!("--v4l2-sink={v4l2_dev}"),
        "--no-playback".to_string(),
    ];
    if use_mic {
        args.push("--audio-source=mic".to_string());
    } else {
        args.push("--no-audio".to_string());
    }
    args
}

pub fn build_scrcpy_camera_pipewire_args(
    serial: &str,
    facing: PhoneCameraFacing,
    width: u32,
    height: u32,
    fps: u32,
    use_mic: bool,
) -> Vec<String> {
    let mut args = vec![
        "-s".to_string(),
        serial.to_string(),
        "--video-source=camera".to_string(),
        format!("--camera-facing={}", facing.as_str()),
        format!("--camera-size={width}x{height}"),
        format!("--camera-fps={fps}"),
        "--record-format=mkv".to_string(),
        "--record=-".to_string(),
        "--no-playback".to_string(),
    ];
    if use_mic {
        args.push("--audio-source=mic".to_string());
    } else {
        args.push("--no-audio".to_string());
    }
    args
}

/// Busca el nodo `/dev/videoN` creado por `v4l2loopback` bajo `sysfs_dir`.
pub fn inspect_v4l2loopback_state(sysfs_dir: &Path) -> (V4l2LoopbackState, Option<String>) {
    if let Ok(entries) = fs::read_dir(sysfs_dir) {
        let mut fallback_virtual: Option<String> = None;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("video") {
                continue;
            }
            let dev_path = format!("/dev/{name}");
            let label = fs::read_to_string(entry.path().join("name"))
                .unwrap_or_default()
                .trim()
                .to_string();
            if PHONE_CAMERA_LABELS
                .iter()
                .any(|want| label.eq_ignore_ascii_case(want))
            {
                return (V4l2LoopbackState::Ready, Some(dev_path));
            }
            if fallback_virtual.is_none() && !label.is_empty() {
                fallback_virtual = Some(dev_path);
            }
        }
        if let Some(dev) = fallback_virtual {
            return (V4l2LoopbackState::Ready, Some(dev));
        }
    }

    if is_v4l2loopback_module_loaded() {
        return (V4l2LoopbackState::DeviceMissing, None);
    }
    if is_secure_boot_enabled() && is_v4l2loopback_installed() {
        return (V4l2LoopbackState::SecureBootBlocked, None);
    }
    (V4l2LoopbackState::ModuleMissing, None)
}

fn is_v4l2loopback_module_loaded() -> bool {
    fs::read_to_string("/proc/modules")
        .map(|s| s.lines().any(|l| l.starts_with("v4l2loopback ")))
        .unwrap_or(false)
}

fn is_v4l2loopback_installed() -> bool {
    Command::new("modinfo")
        .arg("v4l2loopback")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn is_secure_boot_enabled() -> bool {
    let Ok(entries) = fs::read_dir("/sys/firmware/efi/efivars") else {
        return false;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("SecureBoot-")
        {
            if let Ok(bytes) = fs::read(entry.path()) {
                return bytes.last().copied() == Some(1);
            }
        }
    }
    false
}

fn setup_virtual_phone_mic() -> Option<(Option<String>, Option<String>)> {
    if !command_exists("pactl") {
        return None;
    }
    let sink_out = Command::new("pactl")
        .args([
            "load-module",
            "module-null-sink",
            "sink_name=malus_phone_mic_sink",
            "sink_properties=device.description=\"Micrófono_del_teléfono_interno\"",
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !sink_out.status.success() {
        return None;
    }
    let sink_id = String::from_utf8_lossy(&sink_out.stdout).trim().to_string();
    let src_out = Command::new("pactl")
        .args([
            "load-module",
            "module-remap-source",
            "master=malus_phone_mic_sink.monitor",
            "source_name=malus_phone_mic",
            "source_properties=device.description=\"Micrófono_del_teléfono\"",
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let src_id = if src_out.status.success() {
        Some(String::from_utf8_lossy(&src_out.stdout).trim().to_string())
    } else {
        None
    };
    Some((Some(sink_id), src_id))
}

fn cleanup_virtual_phone_mic(sink_id: Option<&str>, src_id: Option<&str>) {
    if !command_exists("pactl") {
        return;
    }
    for id in [src_id, sink_id].into_iter().flatten() {
        if !id.is_empty() {
            let _ = Command::new("pactl")
                .args(["unload-module", id])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

fn reap_exited_camera(slot: &mut Option<ActiveCameraSession>) {
    let exited = slot
        .as_mut()
        .is_some_and(|a| !matches!(a.scrcpy_child.try_wait(), Ok(None)));
    if exited {
        if let Some(mut old) = slot.take() {
            if let Some(mut gst) = old.gst_child.take() {
                let _ = gst.kill();
                let _ = gst.wait();
            }
            cleanup_virtual_phone_mic(
                old.pulse_null_sink_id.as_deref(),
                old.pulse_remap_source_id.as_deref(),
            );
            warn!("📷 [PhoneCamera] El proceso de cámara del teléfono terminó");
        }
    }
}

fn resolve_setup_script() -> Option<PathBuf> {
    let candidates = [
        malus_de_common::paths::prefix().join("libexec/malus-de-phone-camera-setup.sh"),
        malus_de_common::paths::bin_dir().join("malus-de-phone-camera-setup.sh"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/malus-de-phone-camera-setup.sh"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_labeled_v4l2loopback_device_in_mock_sysfs() {
        let dir = std::env::temp_dir().join(format!("malus-v4l2-test-{}", std::process::id()));
        let v0 = dir.join("video8");
        let v1 = dir.join("video9");
        fs::create_dir_all(&v0).unwrap();
        fs::create_dir_all(&v1).unwrap();
        fs::write(v0.join("name"), "Dummy Cam\n").unwrap();
        fs::write(v1.join("name"), "Cámara del teléfono\n").unwrap();

        let (state, dev) = inspect_v4l2loopback_state(&dir);
        assert_eq!(state, V4l2LoopbackState::Ready);
        assert_eq!(dev.as_deref(), Some("/dev/video9"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_scrcpy_camera_args_for_v4l2_and_pipewire() {
        let v4l2 = build_scrcpy_camera_v4l2_args(
            "R5CT123",
            PhoneCameraFacing::Back,
            1920,
            1080,
            30,
            "/dev/video9",
            true,
        );
        assert!(v4l2.contains(&"--video-source=camera".to_string()));
        assert!(v4l2.contains(&"--v4l2-sink=/dev/video9".to_string()));
        assert!(v4l2.contains(&"--audio-source=mic".to_string()));

        let pw = build_scrcpy_camera_pipewire_args(
            "R5CT123",
            PhoneCameraFacing::Front,
            1280,
            720,
            60,
            false,
        );
        assert!(pw.contains(&"--camera-facing=front".to_string()));
        assert!(pw.contains(&"--record-format=mkv".to_string()));
        assert!(pw.contains(&"--no-audio".to_string()));
    }
}
