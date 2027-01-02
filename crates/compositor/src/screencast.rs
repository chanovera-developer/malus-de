//! Canal privado del portal. El hilo de render nunca espera al consumidor de vídeo.
use crate::state::{window_title_for_ssd, MalusState};
use malus_de_common::{ipc::IpcMessage, screencast::{socket, Selection, Source}};
use smithay::{
    backend::{allocator::Fourcc, renderer::{gles::GlesRenderer, ExportMem}},
    desktop::Window, output::Output, utils::{Buffer, Rectangle},
};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{io::AsRawFd, net::{UnixListener, UnixStream}},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

pub fn listen() -> io::Result<UnixListener> {
    let path = socket();
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(path)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

fn trusted(stream: &UnixStream) -> bool {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of_val(&cred) as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(), &mut len)
    };
    rc == 0 && cred.uid == unsafe { libc::geteuid() }
        && std::fs::read_link(format!("/proc/{}/exe", cred.pid))
            .is_ok_and(|path| path == std::path::Path::new("/usr/local/bin/malus-de-portal"))
}

#[derive(Clone)]
enum Target {
    Monitor(Output, [i32; 2]),
    Window(Window),
}

struct Connection {
    stream: UnixStream,
    targets: Vec<Target>,
    selection: Receiver<Selection>,
    frames: SyncSender<Vec<u8>>,
    selected: Option<(Target, Selection)>,
    dimensions: Option<[u32; 2]>,
    last: Option<Instant>,
    announced: Instant,
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

#[derive(Default)]
pub struct Cast(Option<Connection>);

impl Cast {
    pub fn active(&self) -> bool {
        self.0.as_ref().is_some_and(|c| c.selected.is_some())
    }

    pub fn due(&self, output: &str) -> bool {
        self.0.as_ref().is_some_and(|c| {
            c.last.is_none_or(|t| t.elapsed() >= Duration::from_millis(33))
                && match &c.selected {
                    Some((Target::Monitor(out, _), _)) => out.name() == output,
                    Some((Target::Window(_), _)) => true,
                    None => false,
                }
        })
    }

    fn send(&mut self, w: u32, h: u32, rgba: Vec<u8>) -> bool {
        let Some(c) = self.0.as_mut() else { return false };
        if rgba.len() != w as usize * h as usize * 4 {
            return false;
        }
        if let Some(size) = c.dimensions {
            if size != [w, h] {
                return false;
            }
        } else {
            c.dimensions = Some([w, h]);
            if c.frames.try_send([w.to_le_bytes(), h.to_le_bytes()].concat()).is_err() {
                return false;
            }
        }
        c.last = Some(Instant::now());
        !matches!(c.frames.try_send(rgba), Err(mpsc::TrySendError::Disconnected(_)))
    }

    pub fn monitor<R: ExportMem>(&mut self, out: &Output, size: [i32; 2],
        renderer: &mut R, target: &R::Framebuffer<'_>) -> bool {
        if !self.due(&out.name()) {
            return true;
        }
        let Some((Target::Monitor(selected, original), choice)) =
            self.0.as_ref().and_then(|c| c.selected.as_ref()) else { return true };
        if selected != out || size != *original {
            return false;
        }
        let Some([x, y, w, h]) = choice.region(size) else { return false };
        let rect = Rectangle::<i32, Buffer>::new((x, y).into(), (w, h).into());
        let Ok(mapping) = renderer.copy_framebuffer(target, rect, Fourcc::Abgr8888) else {
            return false;
        };
        let Ok(pixels) = renderer.map_texture(&mapping) else { return false };
        self.send(w as u32, h as u32, pixels.to_vec())
    }
}

impl MalusState {
    fn offer(&self, stream: UnixStream) -> io::Result<Connection> {
        let mut targets = Vec::new();
        let mut sources = Vec::new();
        for out in self.space.outputs() {
            if let Some(mode) = out.current_mode() {
                let size = [mode.size.w, mode.size.h];
                sources.push(Source { label: out.name(), monitor: Some(size) });
                targets.push(Target::Monitor(out.clone(), size));
            }
        }
        for win in self.space.elements() {
            let label = window_title_for_ssd(win);
            sources.push(Source { label: label.chars().take(120).collect(), monitor: None });
            targets.push(Target::Window(win.clone()));
        }
        let mut writer = stream.try_clone()?;
        writer.set_write_timeout(Some(Duration::from_secs(8)))?;
        writer.set_read_timeout(Some(Duration::from_secs(300)))?;
        let (tx, selection) = mpsc::channel();
        let (frames, rx) = mpsc::sync_channel::<Vec<u8>>(2);
        std::thread::spawn(move || {
            let run = || -> io::Result<()> {
                serde_json::to_writer(&mut writer, &sources)?;
                writer.write_all(b"\n")?;
                let mut line = String::new();
                BufReader::new((&writer).take(1024)).read_line(&mut line)?;
                let _ = tx.send(serde_json::from_str(&line)?);
                for bytes in rx {
                    writer.write_all(&bytes)?;
                }
                Ok(())
            };
            if run().is_err() {
                let _ = writer.shutdown(std::net::Shutdown::Both);
            }
        });
        Ok(Connection { stream, targets, selection, frames, selected: None,
            dimensions: None, last: None, announced: Instant::now() })
    }

    pub fn stop_cast(&mut self) {
        let active = self.cast.active();
        self.cast.0 = None;
        if active {
            self.ipc_broadcaster.broadcast(&IpcMessage::ScreenCastStatus { active: false });
            self.tell_if_shared();
        }
    }

    pub fn poll_cast(&mut self, listener: &UnixListener) {
        if let Ok((stream, _)) = listener.accept() {
            if self.cast.0.is_none() && !self.is_session_locked() && trusted(&stream) {
                self.cast.0 = self.offer(stream).ok();
            }
        }
        if self.is_session_locked() || self.greeter_mode {
            self.stop_cast();
            return;
        }
        let Some(c) = self.cast.0.as_mut() else { return };
        let mut fd = libc::pollfd { fd: c.stream.as_raw_fd(), events: libc::POLLRDHUP, revents: 0 };
        if unsafe { libc::poll(&mut fd, 1, 0) } > 0 {
            self.stop_cast();
            return;
        }
        if let Some((target, _)) = &c.selected {
            let live = match target {
                Target::Window(w) => self.space.element_location(w).is_some(),
                Target::Monitor(o, size) => self.space.outputs().any(|v| v == o)
                    && o.current_mode().is_some_and(|m| [m.size.w, m.size.h] == *size),
            };
            if !live {
                self.stop_cast();
            } else if c.announced.elapsed() >= Duration::from_secs(2) {
                c.announced = Instant::now();
                self.ipc_broadcaster.broadcast(&IpcMessage::ScreenCastStatus { active: true });
            }
            return;
        }
        match c.selection.try_recv() {
            Ok(choice) => {
                let Some(target) = c.targets.get(choice.index).cloned() else {
                    return self.stop_cast();
                };
                c.targets.clear();
                c.selected = Some((target, choice));
                self.ipc_broadcaster.broadcast(&IpcMessage::ScreenCastStatus { active: true });
                self.tell_if_shared();
            }
            Err(mpsc::TryRecvError::Disconnected) => self.stop_cast(),
            _ => {}
        }
    }

    pub fn cast_window(&mut self, renderer: &mut GlesRenderer,
        shader: Option<&crate::window_corners::WindowSquircleShader>, dark: bool) {
        if !self.cast.due("") { return }
        let Some((Target::Window(win), _)) = self.cast.0.as_ref()
            .and_then(|c| c.selected.as_ref()) else { return };
        let Some(loc) = self.space.element_location(win) else { return self.stop_cast() };
        let size = win.bbox().size;
        let frame = crate::capture::capture_isolated_window_rgba(renderer, &mut self.ssd,
            shader, win, loc, loc, ((size.w + 256).max(640), (size.h + 256).max(480)).into(),
            1.0, None, dark);
        let Ok((w, h, bytes)) = frame else { return self.stop_cast() };
        let size = self.cast.0.as_ref().and_then(|c| c.dimensions).unwrap_or([w, h]);
        let bytes = fit_window(bytes, [w, h], size);
        if !self.cast.send(size[0], size[1], bytes) {
            self.stop_cast();
        }
    }
}

/// PipeWire mantiene el tamaño negociado aunque la aplicación cambie el de su ventana.
fn fit_window(bytes: Vec<u8>, [w, h]: [u32; 2], [width, height]: [u32; 2]) -> Vec<u8> {
    if [w, h] == [width, height] {
        return bytes;
    }
    let scale = (width as f64 / w as f64).min(height as f64 / h as f64);
    let dw = ((w as f64 * scale) as u32).max(1);
    let dh = ((h as f64 * scale) as u32).max(1);
    let mut result = vec![0; width as usize * height as usize * 4];
    for y in 0..dh {
        let row = (y + (height - dh) / 2) * width + (width - dw) / 2;
        let source = (y * h / dh) * w;
        for x in 0..dw {
            let dest = (row + x) as usize * 4;
            let start = (source + x * w / dw) as usize * 4;
            result[dest..dest + 4].copy_from_slice(&bytes[start..start + 4]);
        }
    }
    result
}

#[test]
fn resize_adds_black_bars() {
    let frame = fit_window(vec![255; 8], [2, 1], [4, 4]);
    assert_eq!(&frame[..16], &[0; 16]);
    assert_eq!(&frame[16..48], &[255; 32]);
    assert_eq!(&frame[48..], &[0; 16]);
}
