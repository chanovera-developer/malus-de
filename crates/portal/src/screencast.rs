//! Backend ScreenCast. Cada autorización sirve para una fuente y una sola sesión.
use super::{opt, ActiveDialog, Options, Results};
use malus_de_common::screencast::{socket, Selection, Source};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::{io::{AsRawFd, OwnedFd}, net::UnixStream, process::CommandExt},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};
use zbus::{Connection, message::Header, zvariant::{OwnedObjectPath, OwnedValue, Value}};

type Reply = (u32, Results);
type Stop = Arc<AtomicBool>;

#[derive(Default)]
pub struct ScreenCast;

#[derive(Default)]
enum Phase {
    #[default]
    New,
    Selected(u32),
    Started,
}

struct Session {
    owner: String,
    app: String,
    phase: Mutex<Phase>,
    stop: Stop,
    _guard: ActiveDialog,
}

struct Cancel(Stop);

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Cancel {
    fn close(&self) {
        self.0.store(true, Ordering::Release);
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl Session {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 { 1 }

    fn close(&self) {
        self.stop.store(true, Ordering::Release);
    }

    #[zbus(signal)]
    async fn closed(ctx: &zbus::SignalContext<'_>) -> zbus::Result<()>;
}

async fn owner(conn: &Connection) -> Option<String> {
    zbus::fdo::DBusProxy::new(conn).await.ok()?
        .get_name_owner("org.freedesktop.portal.Desktop".try_into().ok()?)
        .await.ok().map(|v| v.to_string())
}

fn failed() -> Reply { (2, Results::new()) }

fn options(opts: &Options<'_>) -> Option<u32> {
    let types = if opts.contains_key("types") { opt::<u32>(opts, "types")? } else { 1 };
    let cursor = if opts.contains_key("cursor_mode") { opt::<u32>(opts, "cursor_mode")? } else { 1 };
    (types & 3 != 0 && cursor == 1).then_some(types & 3)
}

#[zbus::interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl ScreenCast {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 { 3 }
    #[zbus(property)]
    fn available_source_types(&self) -> u32 { 3 }
    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 { 1 }

    async fn create_session(&self, _handle: OwnedObjectPath, session_handle: OwnedObjectPath,
        app_id: String, _options: Options<'_>, #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>) -> (u32, Results) {
        let Some(sender) = owner(conn).await else { return failed() };
        if header.sender().is_none_or(|s| s.as_str() != sender)
            || !session_handle.as_str().starts_with("/org/freedesktop/portal/desktop/session/") {
            return failed();
        }
        let stop = Stop::default();
        let session = Session { owner: sender.clone(), app: app_id,
            phase: Mutex::default(), stop: stop.clone(), _guard: ActiveDialog::start() };
        let path = session_handle.as_str();
        if !conn.object_server().at(path, session).await.unwrap_or(false) {
            return failed();
        }
        let mut result = Results::new();
        result.insert("session_id".into(), OwnedValue::try_from(Value::from(path)).unwrap());
        let bus = conn.clone();
        conn.executor().spawn(async move {
            let mut check = Instant::now();
            while !stop.load(Ordering::Acquire) {
                async_io::Timer::after(Duration::from_millis(100)).await;
                if check.elapsed() >= Duration::from_secs(1) {
                    if owner(&bus).await.as_deref() != Some(&sender) {
                        stop.store(true, Ordering::Release);
                    }
                    check = Instant::now();
                }
            }
            let path = session_handle.as_str();
            if let Ok(ctx) = zbus::SignalContext::new(&bus, path) {
                let _ = Session::closed(&ctx).await;
            }
            let _ = bus.object_server().remove::<Session, _>(path).await;
        }, "malus-cast").detach();
        (0, result)
    }

    async fn select_sources(&self, _handle: OwnedObjectPath, session_handle: OwnedObjectPath,
        app_id: String, options_in: Options<'_>, #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>) -> (u32, Results) {
        let Ok(object) = conn.object_server().interface::<_, Session>(session_handle.as_str()).await
            else { return failed() };
        let session = object.get().await;
        if app_id != session.app || header.sender().is_none_or(|v| v.as_str() != session.owner) {
            return failed();
        }
        let mut phase = session.phase.lock().unwrap();
        if let (Phase::New, Some(types)) = (&*phase, options(&options_in)) {
            *phase = Phase::Selected(types);
            (0, Results::new())
        } else {
            session.stop.store(true, Ordering::Release);
            failed()
        }
    }

    async fn start(&self, handle: OwnedObjectPath, session_handle: OwnedObjectPath,
        app_id: String, _parent_window: String, _options: Options<'_>,
        #[zbus(connection)] conn: &Connection, #[zbus(header)] header: Header<'_>) -> (u32, Results) {
        let Ok(object) = conn.object_server().interface::<_, Session>(session_handle.as_str()).await
            else { return failed() };
        let (types, stop) = {
            let session = object.get().await;
            if app_id != session.app || header.sender().is_none_or(|v| v.as_str() != session.owner)
                || session.stop.load(Ordering::Acquire) {
                return failed();
            }
            let mut phase = session.phase.lock().unwrap();
            let Phase::Selected(types) = *phase else { return failed() };
            *phase = Phase::Started;
            (types, session.stop.clone())
        };
        let path = handle.as_str();
        if !conn.object_server().at(path, Cancel(stop.clone())).await.unwrap_or(false) {
            stop.store(true, Ordering::Release);
            return failed();
        }
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            if let Err(e) = stream(&app_id, types, &stop, &tx) {
                tracing::warn!("ScreenCast: {e:#}");
                let _ = tx.try_send(failed());
            }
            stop.store(true, Ordering::Release);
        });
        let reply = rx.recv().await.unwrap_or_else(|_| failed());
        let _ = conn.object_server().remove::<Cancel, _>(path).await;
        reply
    }
}

// El proceso que publica los fotogramas conserva un duplicado del socket.
// Si el portal muere de forma abrupta, tampoco puede quedar vivo el publicador.
fn child(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    let parent = std::process::id();
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() as u32 != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    command
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn disconnected(stream: &UnixStream, stop: &Stop) -> bool {
    let mut fd = libc::pollfd { fd: stream.as_raw_fd(), events: libc::POLLRDHUP, revents: 0 };
    stop.load(Ordering::Acquire) || unsafe { libc::poll(&mut fd, 1, 0) } > 0
}

fn stream(app: &str, types: u32, stop: &Stop, tx: &async_channel::Sender<Reply>) -> anyhow::Result<()> {
    let mut socket = UnixStream::connect(socket())?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = String::new();
    BufReader::new(&socket).read_line(&mut line)?;
    let sources: Vec<Source> = serde_json::from_str(&line)?;
    let mut picker = Process(child(std::env::current_exe()?).arg("--pick-source")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?);
    serde_json::to_writer(picker.0.stdin.take().unwrap(), &(app, types, &sources))?;
    while picker.0.try_wait()?.is_none() {
        if disconnected(&socket, stop) {
            let _ = tx.try_send((1, Results::new()));
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut answer = String::new();
    picker.0.stdout.take().unwrap().read_to_string(&mut answer)?;
    if answer.is_empty() || disconnected(&socket, stop) {
        let _ = tx.try_send((1, Results::new()));
        return Ok(());
    }
    let choice: Selection = serde_json::from_str(&answer)?;
    let source = sources.get(choice.index).ok_or_else(|| anyhow::anyhow!("Fuente inválida"))?;
    let kind = if source.monitor.is_some() { 1u32 } else { 2 };
    anyhow::ensure!(types & kind != 0);
    writeln!(socket, "{answer}")?;
    let mut header = [0; 8];
    socket.read_exact(&mut header)?;
    let w = u32::from_le_bytes(header[..4].try_into()?);
    let h = u32::from_le_bytes(header[4..].try_into()?);
    socket.set_read_timeout(None)?;
    let name = format!("malus-cast-{}-{}", std::process::id(), picker.0.id());
    if disconnected(&socket, stop) {
        let _ = tx.try_send((1, Results::new()));
        return Ok(());
    }
    let mut gst = pipeline(&socket, &name, w, h)?;
    let started = Instant::now();
    let mut ready = false;
    while !disconnected(&socket, stop) && gst.0.try_wait()?.is_none() {
        std::thread::sleep(Duration::from_millis(100));
        if !ready {
            anyhow::ensure!(started.elapsed().as_secs() < 6, "PipeWire no publicó la fuente");
            let dump = Command::new("pw-dump").output()?;
            if let Some(id) = node(&dump.stdout, &name) {
                if disconnected(&socket, stop) {
                    return Ok(());
                }
                tx.send_blocking((0, streams(id, kind, w, h)?))?;
                ready = true;
            }
        }
    }
    Ok(())
}

fn pipeline(socket: &UnixStream, name: &str, w: u32, h: u32) -> anyhow::Result<Process> {
    let input = OwnedFd::from(socket.try_clone()?);
    Ok(Process(child("gst-launch-1.0")
        .args(["-q", "fdsrc", "fd=0", "blocksize=262144", "!", "rawvideoparse",
            "format=rgba", &format!("width={w}"), &format!("height={h}"), "framerate=30/1",
            "!", "videoconvert", "!", "video/x-raw,format=BGRx", "!", "pipewiresink",
            "mode=provide", "sync=false", "client-name=Malus",
            &format!("stream-properties=props,node.name={name},media.class=Video/Source")])
        .stdin(Stdio::from(input)).spawn()?))
}

fn node(bytes: &[u8], name: &str) -> Option<u32> {
    let objects: Vec<serde_json::Value> = serde_json::from_slice(bytes).ok()?;
    objects.iter().find(|o| o["type"] == "PipeWire:Interface:Node"
        && o["info"]["props"]["node.name"] == name)
        .and_then(|o| o["id"].as_u64()?.try_into().ok())
}

fn streams(id: u32, kind: u32, w: u32, h: u32) -> zbus::zvariant::Result<Results> {
    let mut props = Results::new();
    props.insert("source_type".into(), kind.into());
    props.insert("size".into(), OwnedValue::try_from(Value::from((w as i32, h as i32)))?);
    let mut result = Results::new();
    result.insert("streams".into(), OwnedValue::try_from(Value::from(vec![(id, props)]))?);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_options_and_stream_signature() {
        let mut opts = Options::new();
        assert_eq!(options(&opts), Some(1));
        opts.insert("types".into(), 4u32.into());
        assert_eq!(options(&opts), None);
        opts.insert("types".into(), 3u32.into());
        opts.insert("cursor_mode".into(), 4u32.into());
        assert_eq!(options(&opts), None);
        let result = streams(33, 2, 640, 480).unwrap();
        assert_eq!(result["streams"].value_signature().as_str(), "a(ua{sv})");
    }

    #[test]
    fn ignore_ports_and_unrelated_nodes() {
        let json = br#"[{"id":1,"type":"PipeWire:Interface:Port","info":{"props":{"node.name":"cast"}}},
            {"id":2,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"cast"}}}]"#;
        assert_eq!(node(json, "cast"), Some(2));
        assert_eq!(node(json, "other"), None);
    }

    #[test]
    #[ignore = "Requiere un servidor PipeWire privado sin gestor de sesión"]
    fn pipewire_roundtrip() {
        let (mut writer, reader) = UnixStream::pair().unwrap();
        let mut producer = pipeline(&reader, "malus-test", 320, 240).unwrap();
        let feeder = std::thread::spawn(move || {
            let frame = [10, 21, 32, 255].repeat(320 * 240);
            while writer.write_all(&frame).is_ok() {
                std::thread::sleep(Duration::from_millis(33));
            }
        });
        std::thread::sleep(Duration::from_millis(600));
        assert!(node(&Command::new("pw-dump").output().unwrap().stdout, "malus-test").is_some());
        let mut consumer = Process(Command::new("gst-launch-1.0").args(["-q", "pipewiresrc",
            "stream-properties=props,node.name=malus-consumer", "num-buffers=3", "!", "fdsink", "fd=1"])
            .stdout(Stdio::piped()).spawn().unwrap());
        std::thread::sleep(Duration::from_millis(500));
        assert!(Command::new("pw-link").args(["malus-test:capture_0", "malus-consumer:input_0"])
            .status().unwrap().success());
        let mut bytes = Vec::new();
        consumer.0.stdout.take().unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len(), 320 * 240 * 4 * 3);
        assert_eq!(&bytes[..3], &[32, 21, 10]);
        producer.0.kill().unwrap();
        drop(reader);
        feeder.join().unwrap();
    }
}
