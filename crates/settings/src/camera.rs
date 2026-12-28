//! La cámara, para hacerse una foto. La lee ffmpeg, que en Malus ya hace las grabaciones: aquí solo llegan los
//! fotogramas, ya en espejo.

use gdk_pixbuf::{Colorspace, Pixbuf};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

const WIDTH: i32 = 640;
const HEIGHT: i32 = 480;

/// La primera cámara conectada. Cada una tiene varios nodos; el que da imagen es el 0.
pub(crate) fn device() -> Option<PathBuf> {
    let mut nodes: Vec<PathBuf> = std::fs::read_dir("/sys/class/video4linux").ok()?.flatten().map(|e| e.path()).collect();
    nodes.sort();
    let first = nodes.into_iter().find(|node| std::fs::read_to_string(node.join("index")).is_ok_and(|index| index.trim() == "0"))?;
    Some(PathBuf::from("/dev").join(first.file_name()?)).filter(|device| device.exists())
}

/// Se apaga al soltarla.
pub(crate) struct Camera {
    child: Child,
}

impl Camera {
    /// Enciende la cámara y llama a `frame` con cada imagen; con `None` si se corta.
    pub(crate) fn start(device: &std::path::Path, frame: impl Fn(Option<Pixbuf>) + 'static) -> std::io::Result<Self> {
        let filter = format!("hflip,scale={WIDTH}:{HEIGHT}:force_original_aspect_ratio=increase,crop={WIDTH}:{HEIGHT}");
        let mut child = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-f", "v4l2", "-i"])
            .arg(device)
            .args(["-vf", &filter, "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut pipe = child.stdout.take().expect("salida pedida arriba");
        let (tx, rx) = async_channel::bounded::<Option<Vec<u8>>>(1);
        std::thread::spawn(move || {
            let mut buffer = vec![0u8; (WIDTH * HEIGHT * 3) as usize];
            while pipe.read_exact(&mut buffer).is_ok() {
                // Si la ventana va atrasada se salta el fotograma: importa el último.
                if let Err(async_channel::TrySendError::Closed(_)) = tx.try_send(Some(buffer.clone())) {
                    return;
                }
            }
            let _ = tx.send_blocking(None);
        });
        glib::spawn_future_local(async move {
            while let Ok(bytes) = rx.recv().await {
                let last = bytes.is_none();
                frame(bytes.map(|bytes| Pixbuf::from_bytes(&glib::Bytes::from_owned(bytes), Colorspace::Rgb, false, 8, WIDTH, HEIGHT, WIDTH * 3)));
                if last {
                    return;
                }
            }
        });
        Ok(Self { child })
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
