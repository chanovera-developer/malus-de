//! Grabación de vídeo MP4/WebM desde fotogramas RGB24 recibidos por tubería (`ffmpeg`),
//! manteniendo la vista previa de la cámara activa sin abrir dos veces `/dev/videoN`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, SyncSender};
use std::sync::OnceLock;
use std::thread::JoinHandle;

/// Codificador de vídeo disponible en el `ffmpeg` del sistema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoEncoder {
    Libx264,
    Libopenh264,
    Mpeg4,
    Libvpx,
}

impl VideoEncoder {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Libvpx => "webm",
            Self::Libx264 | Self::Libopenh264 | Self::Mpeg4 => "mp4",
        }
    }
}

static DETECTED_ENCODER: OnceLock<VideoEncoder> = OnceLock::new();

/// Detecta una vez por proceso el mejor codificador de vídeo disponible en `ffmpeg`.
pub fn detect_video_encoder() -> VideoEncoder {
    *DETECTED_ENCODER.get_or_init(|| {
        let out = Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output();
        let text = out
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        choose_encoder_from_list(&text)
    })
}

pub fn choose_encoder_from_list(encoders_output: &str) -> VideoEncoder {
    let has = |name: &str| {
        encoders_output
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(name))
    };
    if has("libx264") {
        VideoEncoder::Libx264
    } else if has("libopenh264") {
        VideoEncoder::Libopenh264
    } else if has("mpeg4") {
        VideoEncoder::Mpeg4
    } else {
        VideoEncoder::Libvpx
    }
}

/// Comprueba si hay un servidor PulseAudio / PipeWire-Pulse accesible para capturar micrófono.
fn pulse_audio_available() -> bool {
    if std::env::var_os("PULSE_SERVER").is_some_and(|v| !v.is_empty()) {
        return true;
    }
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
        if Path::new(&runtime).join("pulse/native").exists() {
            return true;
        }
    }
    false
}

/// Construye los argumentos de `ffmpeg` para grabar vídeo RGB24 con timestamps de reloj real.
pub fn build_recorder_args(
    destination: &Path,
    width: u32,
    height: u32,
    with_audio: bool,
    encoder: VideoEncoder,
) -> Vec<String> {
    let mut args = vec![
        "-y".to_string(),
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-thread_queue_size".to_string(),
        "64".to_string(),
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "rgb24".to_string(),
        "-video_size".to_string(),
        format!("{width}x{height}"),
        "-use_wallclock_as_timestamps".to_string(),
        "1".to_string(),
        "-i".to_string(),
        "-".to_string(),
    ];

    if with_audio {
        args.extend([
            "-thread_queue_size".to_string(),
            "1024".to_string(),
            "-f".to_string(),
            "pulse".to_string(),
            "-i".to_string(),
            "default".to_string(),
        ]);
    }

    match encoder {
        VideoEncoder::Libx264 => {
            args.extend([
                "-c:v".to_string(),
                "libx264".to_string(),
                "-preset".to_string(),
                "veryfast".to_string(),
                "-crf".to_string(),
                "20".to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
            ]);
        }
        VideoEncoder::Libopenh264 => {
            args.extend([
                "-c:v".to_string(),
                "libopenh264".to_string(),
                "-b:v".to_string(),
                "6M".to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
            ]);
        }
        VideoEncoder::Mpeg4 => {
            args.extend([
                "-c:v".to_string(),
                "mpeg4".to_string(),
                "-q:v".to_string(),
                "4".to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
            ]);
        }
        VideoEncoder::Libvpx => {
            args.extend([
                "-c:v".to_string(),
                "libvpx".to_string(),
                "-deadline".to_string(),
                "realtime".to_string(),
                "-cpu-used".to_string(),
                "5".to_string(),
                "-b:v".to_string(),
                "4M".to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
            ]);
        }
    }

    args.extend(["-vsync".to_string(), "vfr".to_string()]);

    if with_audio {
        match encoder {
            VideoEncoder::Libvpx => {
                args.extend([
                    "-c:a".to_string(),
                    "libopus".to_string(),
                    "-b:a".to_string(),
                    "128k".to_string(),
                ]);
            }
            _ => {
                args.extend([
                    "-c:a".to_string(),
                    "aac".to_string(),
                    "-b:a".to_string(),
                    "128k".to_string(),
                ]);
            }
        }
    }

    if encoder != VideoEncoder::Libvpx {
        args.extend(["-movflags".to_string(), "+faststart".to_string()]);
    }

    args.push(destination.to_string_lossy().into_owned());
    args
}

/// Sesión activa de grabación de vídeo.
pub struct VideoRecorder {
    destination: PathBuf,
    frame_tx: Option<SyncSender<Vec<u8>>>,
    writer_thread: Option<JoinHandle<()>>,
    child: Child,
}

impl VideoRecorder {
    /// Arranca una grabación y devuelve el grabador y el canal donde el lector de cámara envía
    /// cada fotograma RGB24 procesado.
    pub fn start(
        destination: PathBuf,
        width: u32,
        height: u32,
        request_audio: bool,
    ) -> Result<(Self, SyncSender<Vec<u8>>), String> {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let encoder = detect_video_encoder();
        let use_audio = request_audio && pulse_audio_available();
        let args = build_recorder_args(&destination, width, height, use_audio, encoder);

        let mut child = Command::new("ffmpeg")
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg: {e}"))?;

        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "No se pudo abrir stdin de ffmpeg".to_string())?;

        // Cola acotada para no bloquear la vista previa si el codificador tarda un fotograma.
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(4);
        let writer_thread = std::thread::spawn(move || {
            while let Ok(frame) = rx.recv() {
                if stdin.write_all(&frame).is_err() {
                    break;
                }
            }
            let _ = stdin.flush();
        });

        let feed = tx.clone();
        Ok((
            Self {
                destination,
                frame_tx: Some(tx),
                writer_thread: Some(writer_thread),
                child,
            },
            feed,
        ))
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    /// Finaliza la grabación cerrando la tubería de entrada para que `ffmpeg` cierre el archivo
    /// MP4/WebM limpiamente con todos sus metadatos.
    pub fn stop(mut self) -> Result<PathBuf, String> {
        // Cerrar nuestro extremo; el invocador debe haber retirado el feed del lector de cámara.
        drop(self.frame_tx.take());
        if let Some(handle) = self.writer_thread.take() {
            let _ = handle.join();
        }
        let output = self
            .child
            .wait_with_output()
            .map_err(|e| format!("ffmpeg wait: {e}"))?;
        if !output.status.success() && !self.destination.exists() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if err.is_empty() {
                "Error al cerrar la grabación de vídeo".to_string()
            } else {
                err
            });
        }
        if self.destination.exists() {
            Ok(self.destination)
        } else {
            Err("No se generó el archivo de vídeo".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_h264_encoders_in_order() {
        let with_x264 = " V....D libx264  H.264\n V....D libopenh264 OpenH264\n";
        assert_eq!(choose_encoder_from_list(with_x264), VideoEncoder::Libx264);

        let fedora_like = " V....D libopenh264 OpenH264\n V.S..D mpeg4 MPEG-4\n";
        assert_eq!(choose_encoder_from_list(fedora_like), VideoEncoder::Libopenh264);

        let fallback = " V.S..D mpeg4 MPEG-4\n";
        assert_eq!(choose_encoder_from_list(fallback), VideoEncoder::Mpeg4);
    }
}
