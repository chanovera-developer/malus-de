//! Lector de huellas por `fprintd` (D-Bus del sistema).
//!
//! La huella la valida `pam_fprintd` dentro de la pila PAM del ayudante de polkit. El agente sólo
//! necesita saber si el usuario tiene huellas registradas (para ofrecer primero la biometría) y,
//! al elegir «Usar contraseña…», reservar el lector: `pam_fprintd` lo encuentra ocupado y pasa
//! enseguida a pedir la contraseña.

use zbus::blocking::Connection;
use zbus::zvariant::OwnedObjectPath;

const FPRINT_BUS: &str = "net.reactivated.Fprint";

fn default_device(conn: &Connection) -> Option<OwnedObjectPath> {
    conn.call_method(
        Some(FPRINT_BUS),
        "/net/reactivated/Fprint/Manager",
        Some("net.reactivated.Fprint.Manager"),
        "GetDefaultDevice",
        &(),
    )
    .ok()?
    .body()
    .deserialize::<OwnedObjectPath>()
    .ok()
}

/// `true` si hay lector y el usuario tiene al menos una huella registrada.
pub fn has_enrolled_fingerprint(user: &str) -> bool {
    let Ok(conn) = Connection::system() else {
        return false;
    };
    let Some(device) = default_device(&conn) else {
        return false;
    };
    conn.call_method(
        Some(FPRINT_BUS),
        device.as_str(),
        Some("net.reactivated.Fprint.Device"),
        "ListEnrolledFingers",
        &(user,),
    )
    .ok()
    .and_then(|reply| reply.body().deserialize::<Vec<String>>().ok())
    .is_some_and(|fingers| !fingers.is_empty())
}

/// Reserva del lector mientras dura la petición de contraseña; se libera al soltarla (y en
/// cualquier caso fprintd la libera si se cierra la conexión).
pub struct FprintClaim {
    conn: Connection,
    device: OwnedObjectPath,
}

pub fn claim(user: &str) -> Option<FprintClaim> {
    let conn = Connection::system().ok()?;
    let device = default_device(&conn)?;
    conn.call_method(
        Some(FPRINT_BUS),
        device.as_str(),
        Some("net.reactivated.Fprint.Device"),
        "Claim",
        &(user,),
    )
    .ok()?;
    Some(FprintClaim { conn, device })
}

impl Drop for FprintClaim {
    fn drop(&mut self) {
        let _ = self.conn.call_method(
            Some(FPRINT_BUS),
            self.device.as_str(),
            Some("net.reactivated.Fprint.Device"),
            "Release",
            &(),
        );
    }
}
