//! Mezclador por aplicación: lo que suena ahora mismo en PipeWire (`sink-inputs`) y cómo cambiarlo. Lo usan
//! Ajustes, el menú de sonido de la barra y el Centro de Control.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::audio::{is_null_audio_name, is_null_placeholder, pactl_command};
use crate::i18n::t;

/// Una app que suena. Si tiene abiertas varias cosas a la vez, hay una por cada una.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppStream {
    pub index: u32,
    /// Índice de la salida por la que suena.
    pub sink: Option<u32>,
    pub name: String,
    /// Qué suena, si la app lo dice.
    pub media: Option<String>,
    /// Icono del tema o ruta de un archivo.
    pub icon: String,
    pub muted: bool,
    /// Volumen de cada canal, en tanto por ciento y en el orden que espera `pactl`.
    pub channels: Vec<(String, f64)>,
}

impl AppStream {
    /// La media de los canales.
    pub fn volume(&self) -> f64 {
        if self.channels.is_empty() {
            return 100.0;
        }
        self.channels.iter().map(|(_, v)| v).sum::<f64>() / self.channels.len() as f64
    }

    /// Si los canales tienen volúmenes distintos.
    pub fn is_uneven(&self) -> bool {
        let first = self.channels.first().map_or(0.0, |(_, v)| *v);
        self.channels.iter().any(|(_, v)| (v - first).abs() >= 2.0)
    }
}

/// Nombre e icono de la app instalada con ese identificador, si lo hay.
type Lookup = fn(&str) -> Option<(String, String)>;

fn installed(id: &str) -> Option<(String, String)> {
    crate::usage::app(id).filter(|app| app.listed).map(|app| (app.name, app.icon))
}

/// Lo que suena ahora, por orden de nombre. Bloquea mientras responde `pactl`.
pub fn streams() -> Vec<AppStream> {
    let out = pactl_command().args(["--format=json", "list", "sink-inputs"]).output();
    let Ok(out) = out.map_err(|err| tracing::warn!("No se pudo preguntar qué apps suenan: {err}")) else {
        return Vec::new();
    };
    parse(&String::from_utf8_lossy(&out.stdout), installed)
}

fn parse(json: &str, lookup: Lookup) -> Vec<AppStream> {
    let Ok(Value::Array(items)) = serde_json::from_str(json) else { return Vec::new() };
    let mut streams: Vec<AppStream> = items.iter().filter_map(|item| parse_one(item, lookup)).collect();
    streams.sort_by_key(|s| (s.name.to_lowercase(), s.index));
    streams
}

fn parse_one(item: &Value, lookup: Lookup) -> Option<AppStream> {
    let prop = |key: &str| {
        let text = item.get("properties")?.get(key)?.as_str()?.trim();
        (!is_null_placeholder(text)).then(|| text.to_string())
    };
    let index = item.get("index")?.as_u64()? as u32;
    let binary = prop("application.process.binary");
    let node = prop("node.name");
    // Los sonidos del propio sistema y lo que no es una app: filtros, bucles y salidas nulas.
    let is_system = prop("node.virtual").as_deref() == Some("true")
        || prop("media.role").is_some_and(|role| ["event", "test"].contains(&role.to_lowercase().as_str()))
        || binary.as_deref().is_some_and(|b| ["pw-play", "paplay", "pw-cat"].contains(&b))
        || item.get("driver").and_then(Value::as_str).is_some_and(|d| !d.trim().is_empty() && is_null_audio_name(d))
        || node.as_deref().is_some_and(|n| {
            is_null_audio_name(n) || n.to_lowercase().starts_with("loopback") || n.to_lowercase().starts_with("easyeffects_")
        });
    if is_system {
        return None;
    }
    let own_name = prop("application.name").or_else(|| node.clone()).or_else(|| prop("media.name")).filter(|n| !is_null_audio_name(n))?;
    // El ejecutable va antes que el nombre: las apps de Electron se presentan todas como «Chromium».
    let icon = prop("application.icon_name").or_else(|| prop("media.icon_name"));
    let known = [prop("pipewire.access.portal.app_id"), prop("application.id"), icon.clone(), binary, Some(own_name.clone())]
        .iter()
        .flatten()
        .find_map(|id| lookup(id));
    let (name, icon) = known.unwrap_or_else(|| (own_name.clone(), icon.unwrap_or_else(|| generic_icon(&own_name).to_string())));
    let media = prop("media.name").filter(|m| !m.eq_ignore_ascii_case(&name) && !m.eq_ignore_ascii_case(&own_name) && !is_null_audio_name(m));
    Some(AppStream {
        index,
        sink: item.get("sink").and_then(Value::as_u64).map(|n| n as u32),
        name,
        media,
        icon,
        muted: item.get("mute").and_then(Value::as_bool).unwrap_or(false),
        channels: channels(item),
    })
}

/// Los canales de una salida, una entrada o una app, en el orden de su `channel_map`.
pub fn channels(item: &Value) -> Vec<(String, f64)> {
    let Some(volume) = item.get("volume").and_then(Value::as_object) else { return Vec::new() };
    let percent = |channel: &str| {
        let text = volume.get(channel)?.get("value_percent")?.as_str()?;
        text.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|v| (channel.to_string(), v.clamp(0.0, 150.0)))
    };
    let map = item.get("channel_map").and_then(Value::as_str).unwrap_or_default();
    let ordered: Vec<_> = map.split(',').filter_map(|channel| percent(channel.trim())).collect();
    if ordered.len() == volume.len() { ordered } else { volume.keys().filter_map(|channel| percent(channel)).collect() }
}

fn generic_icon(name: &str) -> &'static str {
    let name = name.to_lowercase();
    let is = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if is(&["firefox", "chrom", "brave", "zen", "webkit"]) {
        "web-browser-symbolic"
    } else if is(&["spotify", "vlc", "mpv", "rhythmbox", "music"]) {
        "audio-x-generic-symbolic"
    } else if is(&["discord", "telegram", "slack", "zoom", "meet"]) {
        "chat-symbolic"
    } else if is(&["steam", "wine", "proton"]) {
        "input-gaming-symbolic"
    } else {
        "multimedia-volume-control-symbolic"
    }
}

/// Cómo se llama un canal en la interfaz.
pub fn channel_label(channel: &str) -> String {
    let key = match channel.trim().to_ascii_lowercase().as_str() {
        "front-left" | "left" => "audio.ch_left",
        "front-right" | "right" => "audio.ch_right",
        "front-center" | "center" => "audio.ch_center",
        "mono" => "audio.ch_mono",
        "lfe" | "subwoofer" => "audio.ch_subwoofer",
        "rear-left" => "audio.ch_rear_left",
        "rear-right" => "audio.ch_rear_right",
        "rear-center" => "audio.ch_rear_center",
        "side-left" => "audio.ch_side_left",
        "side-right" => "audio.ch_side_right",
        other => return other.replace('-', " "),
    };
    t(key).to_string()
}

/// Cambia el volumen de una app: un valor para todos los canales, o uno por canal.
pub fn set_volume(index: u32, volumes: &[f64]) {
    let mut args = vec!["set-sink-input-volume".to_string(), index.to_string()];
    args.extend(volumes.iter().map(|v| format!("{}%", v.round().clamp(0.0, 150.0))));
    run_latest(format!("app-{index}"), move || pactl(&args));
}

pub fn set_muted(index: u32, muted: bool) {
    run_latest(format!("app-mute-{index}"), move || {
        pactl(&["set-sink-input-mute".to_string(), index.to_string(), u8::from(muted).to_string()]);
    });
}

/// Manda una app a otra salida. Bloquea mientras responde `pactl`.
pub fn move_to(index: u32, sink_name: &str) {
    pactl(&["move-sink-input".to_string(), index.to_string(), sink_name.to_string()]);
}

fn pactl(args: &[String]) {
    match pactl_command().args(args).status() {
        Ok(status) if status.success() => {}
        // Lo normal: la app ha dejado de sonar entretanto.
        Ok(status) => tracing::debug!("pactl {args:?}: {status}"),
        Err(err) => tracing::warn!("No se pudo ejecutar pactl: {err}"),
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Ejecuta `job` en otro hilo, de uno en uno. Al arrastrar una barra llega uno nuevo a cada paso: los que
/// siguen esperando con la misma `key` se saltan, y el último siempre es el último que se aplica. Entre
/// uno y otro pasa `STEP`: con auriculares Bluetooth, cada cambio de volumen es una orden por el mismo
/// enlace que lleva el audio, y demasiadas seguidas lo cortan.
pub fn run_latest(key: String, job: impl FnOnce() + Send + 'static) {
    /// Sin valor mientras no hay ningún hilo trabajando.
    static WAITING: Mutex<Option<BTreeMap<String, Job>>> = Mutex::new(None);
    const STEP: Duration = Duration::from_millis(100);
    let lock = || WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut waiting = lock();
    if let Some(jobs) = waiting.as_mut() {
        jobs.insert(key, Box::new(job));
        return;
    }
    *waiting = Some(BTreeMap::from([(key, Box::new(job) as Job)]));
    drop(waiting);
    std::thread::spawn(move || loop {
        let next = {
            let mut waiting = lock();
            let next = waiting.as_mut().and_then(BTreeMap::pop_first);
            if next.is_none() {
                *waiting = None;
            }
            next
        };
        let Some((_, job)) = next else { return };
        job();
        std::thread::sleep(STEP);
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioEvent {
    /// Ha aparecido o desaparecido algo, o ha cambiado la salida o la entrada elegida.
    Structural,
    /// Ha cambiado un volumen o un silencio.
    Change,
}

fn classify(line: &str) -> Option<AudioEvent> {
    let on = |target: &str| line.contains(&format!(" on {target} "));
    if on("server") {
        return Some(AudioEvent::Structural);
    }
    if !["sink-input", "sink", "source", "card"].into_iter().any(on) {
        return None;
    }
    if line.contains("'new'") || line.contains("'remove'") {
        Some(AudioEvent::Structural)
    } else {
        line.contains("'change'").then_some(AudioEvent::Change)
    }
}

/// Avisa de lo que cambia en el sonido (`pactl subscribe`) hasta que se suelta.
pub struct AudioWatcher {
    child: Arc<Mutex<Option<Child>>>,
}

impl AudioWatcher {
    /// Llama a `on_event` en otro hilo; si devuelve `false`, deja de vigilar.
    pub fn start(on_event: impl Fn(AudioEvent) -> bool + Send + 'static) -> Self {
        let spawned = pactl_command().arg("subscribe").stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let mut child = spawned.map_err(|err| tracing::warn!("No se pueden vigilar los cambios del sonido: {err}")).ok();
        let stdout = child.as_mut().and_then(|child| child.stdout.take());
        let child = Arc::new(Mutex::new(child));
        if let Some(stdout) = stdout {
            let child = child.clone();
            std::thread::spawn(move || {
                let lines = BufReader::new(stdout).lines().map_while(Result::ok);
                for event in lines.filter_map(|line| classify(&line)) {
                    if !on_event(event) {
                        break;
                    }
                }
                stop(&child);
            });
        }
        Self { child }
    }
}

impl Drop for AudioWatcher {
    fn drop(&mut self) {
        stop(&self.child);
    }
}

fn stop(child: &Mutex<Option<Child>>) {
    let child = child.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nothing(_: &str) -> Option<(String, String)> {
        None
    }

    #[test]
    fn only_apps_are_listed() {
        let json = r#"[
            {"index": 42, "volume": {"front-left": {"value_percent": "80%"}, "front-right": {"value_percent": "80%"}},
             "properties": {"application.name": "Spotify", "media.name": "Lofi", "application.icon_name": "spotify"}},
            {"index": 43, "sink": 52, "mute": true, "channel_map": "front-right,front-left",
             "volume": {"front-left": {"value_percent": "50%"}, "front-right": {"value_percent": "60%"}},
             "properties": {"application.name": "Firefox", "media.name": "Vídeo"}},
            {"index": 44, "properties": {"application.name": "paplay", "application.process.binary": "paplay"}},
            {"index": 45, "properties": {"application.name": "Aviso", "media.role": "event"}},
            {"index": 46, "properties": {"application.name": "(null)", "media.name": "null"}},
            {"index": 47, "properties": {"node.name": "null-sink"}}
        ]"#;
        let streams = parse(json, nothing);
        assert_eq!(streams.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Firefox", "Spotify"]);
        let firefox = &streams[0];
        assert_eq!((firefox.sink, firefox.muted, firefox.volume()), (Some(52), true, 55.0));
        assert_eq!(firefox.channels, [("front-right".to_string(), 60.0), ("front-left".to_string(), 50.0)]);
        assert!(firefox.is_uneven() && !streams[1].is_uneven());
        assert_eq!(firefox.icon, "web-browser-symbolic");
        assert_eq!(streams[1].icon, "spotify");
    }

    #[test]
    fn an_installed_app_gives_its_name_and_icon() {
        fn lookup(id: &str) -> Option<(String, String)> {
            (id == "discord").then(|| ("Discord".to_string(), "com.discordapp.Discord".to_string()))
        }
        let json = r#"[{"index": 1, "properties": {"application.name": "Chromium", "application.process.binary": "discord", "media.name": "Chromium"}}]"#;
        let streams = parse(json, lookup);
        assert_eq!((streams[0].name.as_str(), streams[0].icon.as_str()), ("Discord", "com.discordapp.Discord"));
        assert_eq!(streams[0].media, None);
    }

    #[test]
    fn only_the_last_change_of_a_burst_matters() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (start, wait) = std::sync::mpsc::channel::<()>();
        let (started, running) = std::sync::mpsc::channel();
        run_latest("primero".into(), move || {
            started.send(()).unwrap();
            wait.recv().unwrap();
        });
        // Otra prueba puede tener la cola ocupada: hasta que no empieza, los de la barra irían delante.
        running.recv().unwrap();
        for step in 1..=5 {
            let tx = tx.clone();
            run_latest("barra".into(), move || tx.send(step).unwrap());
        }
        drop(tx);
        start.send(()).unwrap();
        assert_eq!(rx.iter().collect::<Vec<_>>(), [5]);
    }

    #[test]
    fn events_of_clients_are_ignored() {
        assert_eq!(classify("Event 'new' on sink-input #42"), Some(AudioEvent::Structural));
        assert_eq!(classify("Event 'change' on server #-1"), Some(AudioEvent::Structural));
        assert_eq!(classify("Event 'change' on sink #7"), Some(AudioEvent::Change));
        assert_eq!(classify("Event 'new' on client #7"), None);
        assert_eq!(classify("Event 'change' on source-output #7"), None);
    }
}
