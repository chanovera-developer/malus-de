//! Lo que suena en el reproductor activo, y sus controles (MPRIS).

use std::collections::HashMap;

use zbus::blocking::{fdo::DBusProxy, Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    /// Nombre en el bus, para mandarle las órdenes.
    pub player: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Portada, solo si es un archivo del equipo.
    pub art: Option<String>,
}

const PATH: &str = "/org/mpris/MediaPlayer2";
const IFACE: &str = "org.mpris.MediaPlayer2.Player";

pub fn read() -> Option<Media> {
    let bus = Connection::session().ok()?;
    let names = DBusProxy::new(&bus).ok()?.list_names().ok()?;
    let mut paused = None;
    for name in names.iter().filter(|n| n.starts_with("org.mpris.MediaPlayer2.")) {
        if let Some(m) = player(&bus, name) {
            if m.playing {
                return Some(m);
            }
            paused = paused.or(Some(m));
        }
    }
    paused
}

fn player(bus: &Connection, name: &str) -> Option<Media> {
    let proxy = Proxy::new(bus, name.to_string(), PATH, IFACE).ok()?;
    let status: String = proxy.get_property("PlaybackStatus").ok()?;
    let meta: HashMap<String, OwnedValue> = proxy.get_property("Metadata").ok()?;
    let title = text(meta.get("xesam:title"));
    let artist = text(meta.get("xesam:artist"));
    if title.is_empty() && artist.is_empty() {
        return None;
    }
    let art = text(meta.get("mpris:artUrl"));
    let art = art.starts_with("file://").then(|| gio::prelude::FileExt::path(&gio::File::for_uri(&art))).flatten();
    Some(Media {
        player: name.to_string(),
        title,
        artist,
        playing: status == "Playing",
        art: art.map(|p| p.to_string_lossy().into_owned()),
    })
}

/// Un texto, o una lista de ellos separada por comas.
fn text(value: Option<&OwnedValue>) -> String {
    fn of(v: &Value) -> Option<String> {
        match v {
            Value::Str(s) => Some(s.trim().to_string()),
            Value::Value(inner) => of(inner),
            Value::Array(list) => Some(list.iter().filter_map(of).collect::<Vec<_>>().join(", ")),
            _ => None,
        }
    }
    value.and_then(|v| of(v)).unwrap_or_default()
}

/// Manda `method` («PlayPause», «Next», «Previous») a `player`. Bloquea.
pub fn send(player: &str, method: &str) {
    let sent = Connection::session()
        .and_then(|bus| Proxy::new(&bus, player.to_string(), PATH, IFACE)?.call_method(method, &()).map(|_| ()));
    if let Err(err) = sent {
        tracing::warn!("El reproductor no aceptó {method}: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artists_come_as_a_list_or_as_text() {
        let own = |v: Value<'static>| OwnedValue::try_from(v).unwrap();
        assert_eq!(text(Some(&own(Value::from(vec!["Uno", "Dos"])))), "Uno, Dos");
        assert_eq!(text(Some(&own(Value::from(" Solo ")))), "Solo");
        assert_eq!(text(Some(&own(Value::from(3_i64)))), "");
        assert_eq!(text(None), "");
    }
}
