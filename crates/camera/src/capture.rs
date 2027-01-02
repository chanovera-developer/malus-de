//! Captura de vídeo en vivo desde un dispositivo V4L2 con `ffmpeg`.
//!
//! Mantiene un único proceso lector sobre `/dev/videoN` y distribuye cada fotograma RGB24:
//! 1. A la interfaz GTK4 (con salto automático de fotogramas atrasados para latencia mínima).
//! 2. Al búfer del último fotograma (para captura instantánea de fotos).
//! 3. Al grabador de vídeo si hay una grabación en curso (sin interrumpir la vista previa).

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};

use crate::devices::Resolution;
use crate::filters::{apply_frame_transforms, ColorFilter};

/// Fotograma RGB24 listo para mostrarse en la interfaz o guardarse como foto.
#[derive(Clone)]
pub struct FrameBuffer {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Evento enviado desde el hilo de captura a la interfaz.
pub enum CaptureEvent {
    Frame(FrameBuffer),
    Error(String),
}

/// Sesión activa de captura sobre un dispositivo V4L2. Al soltarse libera la cámara.
pub struct CameraSession {
    child: Child,
    resolution: Resolution,
    mirror: Arc<AtomicBool>,
    filter: Arc<AtomicU8>,
    latest_frame: Arc<Mutex<Option<FrameBuffer>>>,
    recorder_feed: Arc<Mutex<Option<SyncSender<Vec<u8>>>>>,
    stopped: Arc<AtomicBool>,
}

impl CameraSession {
    pub fn start(
        device: &Path,
        resolution: Resolution,
        initial_mirror: bool,
        initial_filter: ColorFilter,
    ) -> std::io::Result<(Self, async_channel::Receiver<CaptureEvent>)> {
        let size = resolution.ffmpeg_size();
        let scale_filter = format!("scale={}:{}", resolution.width, resolution.height);

        let mut child = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-f",
                "v4l2",
                "-video_size",
                &size,
                "-i",
            ])
            .arg(device)
            .args([
                "-vf",
                &scale_filter,
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("No se pudo abrir stdout de ffmpeg"))?;
        let stderr = child.stderr.take();

        let mirror = Arc::new(AtomicBool::new(initial_mirror));
        let filter = Arc::new(AtomicU8::new(initial_filter as u8));
        let latest_frame: Arc<Mutex<Option<FrameBuffer>>> = Arc::new(Mutex::new(None));
        let recorder_feed: Arc<Mutex<Option<SyncSender<Vec<u8>>>>> = Arc::new(Mutex::new(None));
        let stopped = Arc::new(AtomicBool::new(false));

        let (tx, rx) = async_channel::bounded::<CaptureEvent>(1);

        let mirror_t = mirror.clone();
        let filter_t = filter.clone();
        let latest_t = latest_frame.clone();
        let rec_t = recorder_feed.clone();
        let stopped_t = stopped.clone();
        let width = resolution.width;
        let height = resolution.height;
        let frame_len = (width as usize) * (height as usize) * 3;

        std::thread::spawn(move || {
            let mut raw = vec![0u8; frame_len];
            while stdout.read_exact(&mut raw).is_ok() {
                if stopped_t.load(Ordering::Relaxed) {
                    return;
                }
                let mut processed = raw.clone();
                let do_mirror = mirror_t.load(Ordering::Relaxed);
                let active_filter = ColorFilter::from_u8(filter_t.load(Ordering::Relaxed));
                apply_frame_transforms(
                    &mut processed,
                    width as usize,
                    height as usize,
                    do_mirror,
                    active_filter,
                );

                // Alimentar al grabador de vídeo si está activo.
                if let Ok(guard) = rec_t.lock() {
                    if let Some(ref feed) = *guard {
                        let _ = feed.try_send(processed.clone());
                    }
                }

                let frame = FrameBuffer {
                    width,
                    height,
                    data: processed,
                };
                if let Ok(mut latest) = latest_t.lock() {
                    *latest = Some(frame.clone());
                }

                match tx.try_send(CaptureEvent::Frame(frame)) {
                    Ok(()) => {}
                    Err(async_channel::TrySendError::Full(_)) => {
                        // La interfaz aún dibuja el fotograma anterior: descartamos este para
                        // mantener latencia mínima.
                    }
                    Err(async_channel::TrySendError::Closed(_)) => return,
                }
            }

            if !stopped_t.load(Ordering::Relaxed) {
                let mut err_msg = String::new();
                if let Some(mut err_pipe) = stderr {
                    let _ = err_pipe.read_to_string(&mut err_msg);
                }
                let trimmed = err_msg.trim().to_string();
                let _ = tx.send_blocking(CaptureEvent::Error(trimmed));
            }
        });

        Ok((
            Self {
                child,
                resolution,
                mirror,
                filter,
                latest_frame,
                recorder_feed,
                stopped,
            },
            rx,
        ))
    }

    pub fn resolution(&self) -> Resolution {
        self.resolution
    }

    pub fn set_mirror(&self, enabled: bool) {
        self.mirror.store(enabled, Ordering::Relaxed);
    }

    pub fn set_filter(&self, filter: ColorFilter) {
        self.filter.store(filter as u8, Ordering::Relaxed);
    }

    pub fn latest_frame(&self) -> Option<FrameBuffer> {
        self.latest_frame.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_recorder_feed(&self, feed: Option<SyncSender<Vec<u8>>>) {
        if let Ok(mut guard) = self.recorder_feed.lock() {
            *guard = feed;
        }
    }
}

impl Drop for CameraSession {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.recorder_feed.lock() {
            *guard = None;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
