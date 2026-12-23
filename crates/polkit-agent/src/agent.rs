//! Lado D-Bus del agente: se registra en `org.freedesktop.PolicyKit1.Authority` para la sesión
//! actual y atiende `BeginAuthentication` / `CancelAuthentication`, que reenvía a la interfaz GTK.

use std::collections::HashMap;
use std::ffi::CStr;

use serde::{Deserialize, Serialize};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub const AGENT_PATH: &str = "/org/malusde/PolkitAgent";

/// Cuenta que puede autorizar la acción (polkit acepta usuarios concretos o miembros de grupos).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub uid: u32,
    pub username: String,
    pub full_name: String,
    pub home: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthRequest {
    pub message: String,
    pub cookie: String,
    pub identities: Vec<Identity>,
}

pub enum AgentEvent {
    Begin {
        request: AuthRequest,
        /// `true` si la autenticación terminó con éxito.
        reply: async_channel::Sender<bool>,
    },
    Cancel {
        cookie: String,
    },
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
pub enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Cancelled(String),
    Failed(String),
}

struct Agent {
    tx: async_channel::Sender<AgentEvent>,
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        action_id: &str,
        message: &str,
        _icon_name: &str,
        _details: HashMap<String, String>,
        cookie: &str,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
    ) -> Result<(), AgentError> {
        tracing::info!("🛡️ [Polkit] Autenticación solicitada para {action_id}");
        let identities = resolve_identities(&identities);
        if identities.is_empty() {
            return Err(AgentError::Failed("No hay cuentas que puedan autorizar".into()));
        }
        let (reply, result) = async_channel::bounded(1);
        let request = AuthRequest {
            message: message.to_string(),
            cookie: cookie.to_string(),
            identities,
        };
        self.tx
            .send(AgentEvent::Begin { request, reply })
            .await
            .map_err(|e| AgentError::Failed(e.to_string()))?;
        match result.recv().await {
            Ok(true) => Ok(()),
            _ => Err(AgentError::Cancelled("Autenticación cancelada".into())),
        }
    }

    async fn cancel_authentication(&self, cookie: &str) {
        let _ = self
            .tx
            .send(AgentEvent::Cancel {
                cookie: cookie.to_string(),
            })
            .await;
    }
}

/// Registra el agente en un hilo propio. Si polkit lo rechaza (p. ej. ya hay otro agente para
/// esta sesión) el proceso termina con error para que el script de sesión use uno alternativo.
pub fn spawn(tx: async_channel::Sender<AgentEvent>) {
    std::thread::spawn(move || {
        let res: zbus::Result<()> = zbus::block_on(async move {
            let conn = zbus::connection::Builder::system()?
                .serve_at(AGENT_PATH, Agent { tx })?
                .build()
                .await?;
            let session_id = current_session_id(&conn).await?;
            let mut subject_details: HashMap<&str, Value> = HashMap::new();
            subject_details.insert("session-id", Value::from(session_id.clone()));
            let locale = std::env::var("LC_ALL")
                .or_else(|_| std::env::var("LC_MESSAGES"))
                .or_else(|_| std::env::var("LANG"))
                .unwrap_or_else(|_| "C.UTF-8".to_string());
            conn.call_method(
                Some("org.freedesktop.PolicyKit1"),
                "/org/freedesktop/PolicyKit1/Authority",
                Some("org.freedesktop.PolicyKit1.Authority"),
                "RegisterAuthenticationAgent",
                &(("unix-session", subject_details), locale.as_str(), AGENT_PATH),
            )
            .await?;
            tracing::info!("🛡️ [Polkit] Agente registrado para la sesión {session_id}");
            std::future::pending::<()>().await;
            Ok(())
        });
        if let Err(err) = res {
            tracing::error!("🛡️ [Polkit] No se pudo registrar el agente: {err}");
            std::process::exit(1);
        }
    });
}

async fn current_session_id(conn: &zbus::Connection) -> zbus::Result<String> {
    if let Ok(id) = std::env::var("XDG_SESSION_ID") {
        if !id.trim().is_empty() {
            return Ok(id);
        }
    }
    let reply = conn
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "GetSessionByPID",
            &(std::process::id(),),
        )
        .await?;
    let path: OwnedObjectPath = reply.body().deserialize()?;
    let reply = conn
        .call_method(
            Some("org.freedesktop.login1"),
            path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.Session", "Id"),
        )
        .await?;
    let value: OwnedValue = reply.body().deserialize()?;
    String::try_from(value).map_err(|e| zbus::Error::Variant(e))
}

/// Convierte las identidades de polkit en cuentas concretas, con la del usuario actual primero.
fn resolve_identities(raw: &[(String, HashMap<String, OwnedValue>)]) -> Vec<Identity> {
    let mut out: Vec<Identity> = Vec::new();
    let mut push = |id: Identity| {
        if !out.iter().any(|o| o.uid == id.uid) {
            out.push(id);
        }
    };
    for (kind, details) in raw {
        match kind.as_str() {
            "unix-user" => {
                if let Some(uid) = details.get("uid").and_then(|v| u32::try_from(v).ok()) {
                    if let Some(id) = identity_for_uid(uid) {
                        push(id);
                    }
                }
            }
            "unix-group" => {
                if let Some(gid) = details.get("gid").and_then(|v| u32::try_from(v).ok()) {
                    for name in group_members(gid) {
                        if let Some(id) = identity_for_name(&name) {
                            push(id);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let me = unsafe { libc::getuid() };
    out.sort_by_key(|id| id.uid != me);
    out
}

fn passwd_to_identity(pw: &libc::passwd) -> Identity {
    let cstr = |p: *const libc::c_char| {
        if p.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    };
    let username = cstr(pw.pw_name);
    let gecos = cstr(pw.pw_gecos);
    let full_name = gecos.split(',').next().unwrap_or("").trim().to_string();
    Identity {
        uid: pw.pw_uid,
        username,
        full_name,
        home: cstr(pw.pw_dir),
    }
}

fn identity_for_uid(uid: u32) -> Option<Identity> {
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe { libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr(), buf.len(), &mut result) };
    (rc == 0 && !result.is_null()).then(|| passwd_to_identity(&pw))
}

fn identity_for_name(name: &str) -> Option<Identity> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe {
        libc::getpwnam_r(cname.as_ptr(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut result)
    };
    (rc == 0 && !result.is_null()).then(|| passwd_to_identity(&pw))
}

fn group_members(gid: u32) -> Vec<String> {
    let mut gr: libc::group = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 64 * 1024];
    let mut result: *mut libc::group = std::ptr::null_mut();
    let rc = unsafe { libc::getgrgid_r(gid, &mut gr, buf.as_mut_ptr(), buf.len(), &mut result) };
    if rc != 0 || result.is_null() || gr.gr_mem.is_null() {
        return Vec::new();
    }
    let mut members = Vec::new();
    let mut p = gr.gr_mem;
    unsafe {
        while !(*p).is_null() {
            members.push(CStr::from_ptr(*p).to_string_lossy().into_owned());
            p = p.add(1);
        }
    }
    members
}

/// Busca la cuenta que el usuario escribió (nombre de usuario o nombre completo, sin distinguir
/// mayúsculas) entre las que pueden autorizar la acción.
#[allow(dead_code)]
pub fn find_identity<'a>(identities: &'a [Identity], typed: &str) -> Option<&'a Identity> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    identities.iter().find(|id| {
        id.username.eq_ignore_ascii_case(typed)
            || (!id.full_name.is_empty() && id.full_name.to_lowercase() == typed.to_lowercase())
    })
}

/// Nombre que se muestra en el campo de usuario: el nombre completo si existe, como en macOS.
#[allow(dead_code)]
pub fn display_name(id: &Identity) -> String {
    if id.full_name.is_empty() {
        id.username.clone()
    } else {
        id.full_name.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_identity_by_username_or_full_name() {
        let ids = vec![
            Identity {
                uid: 1000,
                username: "cristian".into(),
                full_name: "Cristian Vera".into(),
                home: "/home/cristian".into(),
            },
            Identity {
                uid: 1001,
                username: "admin".into(),
                full_name: String::new(),
                home: "/home/admin".into(),
            },
        ];
        assert_eq!(find_identity(&ids, "Cristian").map(|i| i.uid), Some(1000));
        assert_eq!(find_identity(&ids, "cristian vera").map(|i| i.uid), Some(1000));
        assert_eq!(find_identity(&ids, " admin ").map(|i| i.uid), Some(1001));
        assert_eq!(find_identity(&ids, "otro"), None);
        assert_eq!(find_identity(&ids, ""), None);
        assert_eq!(display_name(&ids[0]), "Cristian Vera");
        assert_eq!(display_name(&ids[1]), "admin");
    }
}
