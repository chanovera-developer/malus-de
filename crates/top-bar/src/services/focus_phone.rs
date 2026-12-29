//! El Enfoque y No molestar en el teléfono: lo que se activa en un lado se activa en el otro.
//!
//! Habla con el servidor de `adb` que ya usa Continuidad para duplicar la pantalla. Si no está en marcha no se
//! arranca: sin teléfono conectado no hay nada que hacer.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use malus_de_common::focus::FocusConfig;

const ADB: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 5037);
const EVERY: Duration = Duration::from_secs(10);
const PATIENCE: Duration = Duration::from_secs(3);
/// Lo más que se lee de una respuesta: no hace falta ni una línea.
const LONGEST: u64 = 64 * 1024;

/// Lo que hay que hacer con un teléfono al ver si tiene puesto No molestar.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    /// Ponérselo o quitárselo.
    Set(bool),
    /// Lo han cambiado allí: que cambie aquí.
    Tell(bool),
}

/// `here` es si hay un enfoque en este equipo y `known` lo último que se vio en el teléfono.
fn step(here: bool, there: bool, known: Option<bool>) -> Step {
    match known {
        None if here && !there => Step::Set(true),
        Some(known) if known != there && there != here => Step::Tell(there),
        _ => Step::Nothing,
    }
}

/// Un hilo que atiende a los teléfonos. Por el primer canal se le dice si hay un enfoque y por el segundo
/// cuenta lo que cambia en ellos.
pub fn start() -> (async_channel::Sender<bool>, async_channel::Receiver<bool>) {
    let (to_phone, orders) = async_channel::unbounded();
    let (tell, from_phone) = async_channel::unbounded();
    let work = move || {
        let mut here = false;
        let mut known: BTreeMap<String, bool> = BTreeMap::new();
        loop {
            let mut fresh = false;
            while let Ok(order) = orders.try_recv() {
                fresh = true;
                here = order;
            }
            if orders.is_closed() {
                return;
            }
            if FocusConfig::load().share_across_devices {
                attend(here, fresh, &mut known, |silent| {
                    let _ = tell.send_blocking(silent);
                });
            } else {
                known.clear();
            }
            // Una espera corta deja que lo que se active aquí llegue pronto.
            for _ in 0..EVERY.as_secs() * 2 {
                if !orders.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    };
    if let Err(err) = std::thread::Builder::new().name("malus-focus-phone".into()).spawn(work) {
        tracing::warn!("No se compartirá el enfoque con el teléfono: {err}");
    }
    (to_phone, from_phone)
}

fn attend(here: bool, fresh: bool, known: &mut BTreeMap<String, bool>, mut tell: impl FnMut(bool)) {
    let phones = phones().unwrap_or_default();
    known.retain(|serial, _| phones.contains(serial));
    for serial in phones {
        if fresh && known.get(&serial) != Some(&here) {
            if silence(&serial, here).is_ok() {
                known.insert(serial, here);
            }
            continue;
        }
        let Ok(there) = is_silent(&serial) else { continue };
        let there = match step(here, there, known.get(&serial).copied()) {
            Step::Nothing => there,
            Step::Set(on) => {
                if silence(&serial, on).is_err() {
                    continue;
                }
                on
            }
            Step::Tell(on) => {
                tell(on);
                on
            }
        };
        known.insert(serial, there);
    }
}

fn ask(stream: &mut TcpStream, what: &str) -> io::Result<()> {
    stream.write_all(format!("{:04x}{what}", what.len()).as_bytes())?;
    let mut answer = [0; 4];
    stream.read_exact(&mut answer)?;
    if &answer == b"OKAY" { Ok(()) } else { Err(io::Error::other(format!("adb no aceptó «{what}»"))) }
}

fn connect() -> io::Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&ADB, Duration::from_millis(300))?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    Ok(stream)
}

fn rest(stream: TcpStream) -> io::Result<String> {
    let mut text = Vec::new();
    stream.take(LONGEST).read_to_end(&mut text)?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

fn phones() -> io::Result<Vec<String>> {
    let mut stream = connect()?;
    ask(&mut stream, "host:devices")?;
    Ok(ready_phones(&rest(stream)?))
}

/// Los que ya están autorizados. Delante de la lista va su longitud, en cuatro cifras.
fn ready_phones(answer: &str) -> Vec<String> {
    let list = answer.get(4..).unwrap_or_default();
    list.lines().filter_map(|line| line.split_once('\t')).filter(|(_, state)| state.trim() == "device").map(|(serial, _)| serial.to_string()).collect()
}

fn shell(serial: &str, command: &str) -> io::Result<String> {
    let mut stream = connect()?;
    ask(&mut stream, &format!("host:transport:{serial}"))?;
    ask(&mut stream, &format!("shell:{command}"))?;
    rest(stream)
}

fn is_silent(serial: &str) -> io::Result<bool> {
    let mode = shell(serial, "settings get global zen_mode")?;
    mode.trim().parse::<u8>().map(|mode| mode != 0).map_err(io::Error::other)
}

fn silence(serial: &str, on: bool) -> io::Result<()> {
    // «priority» deja pasar lo que se haya permitido en el teléfono.
    shell(serial, if on { "cmd notification set_dnd priority" } else { "cmd notification set_dnd off" }).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_that_connects_follows_this_computer() {
        assert_eq!(step(true, false, None), Step::Set(true));
        assert_eq!(step(false, true, None), Step::Nothing);
        assert_eq!(step(true, true, None), Step::Nothing);
    }

    #[test]
    fn what_changes_there_changes_here() {
        assert_eq!(step(false, true, Some(false)), Step::Tell(true));
        assert_eq!(step(true, false, Some(true)), Step::Tell(false));
        assert_eq!(step(true, true, Some(false)), Step::Nothing);
        assert_eq!(step(false, true, Some(true)), Step::Nothing);
    }

    #[test]
    fn only_authorized_phones_count() {
        let answer = "0036ABC123\tdevice\nDEF456\tunauthorized\n10.0.0.2:5555\tdevice\n";
        assert_eq!(ready_phones(answer), ["ABC123", "10.0.0.2:5555"]);
        assert!(ready_phones("0000").is_empty());
    }
}
