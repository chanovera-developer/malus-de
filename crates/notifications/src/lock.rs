//! Los avisos de la pantalla bloqueada. Es otro proceso: los pide por D-Bus, y solo se le dan a él. Cualquier app
//! con permiso para avisar, también una aislada, llega a este mismo servicio.

use std::sync::{Arc, Mutex};

use malus_de_common::trust;
use zbus::zvariant::Type;

/// Lo que se enseña de un aviso, ya sin lo que no se puede leer con la sesión bloqueada.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, Type)]
pub struct Notice {
    pub id: u32,
    pub icon: String,
    pub title: String,
    pub text: String,
    /// Cuántos más hay de su grupo.
    pub more: u32,
}

/// Lo que se ve ahora en la pantalla bloqueada; vacío si no lo está.
pub type Shown = Arc<Mutex<Vec<Notice>>>;

/// Lo que pide quien está delante.
#[derive(Debug, Clone, Copy)]
pub enum Request {
    /// Abrirlo en cuanto se desbloquee.
    Open(u32),
    Dismiss(u32),
}

pub struct LockScreen {
    pub shown: Shown,
    pub ask: async_channel::Sender<crate::NotificationEvent>,
}

impl LockScreen {
    async fn check(&self, header: &zbus::message::Header<'_>, connection: &zbus::Connection) -> zbus::fdo::Result<()> {
        let denied = || zbus::fdo::Error::AccessDenied("solo para la pantalla bloqueada".into());
        let sender = header.sender().ok_or_else(denied)?.to_owned();
        let pid = zbus::fdo::DBusProxy::new(connection).await?.get_connection_unix_process_id(sender.into()).await?;
        match trust::component(i32::try_from(pid).map_err(|_| denied())?).as_deref() {
            Some(trust::SESSION_LOCK_BINARY) => Ok(()),
            _ => Err(denied()),
        }
    }
}

#[zbus::interface(name = "dev.malus.Notifications.LockScreen")]
impl LockScreen {
    async fn list(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> zbus::fdo::Result<Vec<Notice>> {
        self.check(&header, connection).await?;
        Ok(self.shown.lock().map(|list| list.clone()).unwrap_or_default())
    }

    async fn open(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        id: u32,
    ) -> zbus::fdo::Result<()> {
        self.check(&header, connection).await?;
        let _ = self.ask.send(crate::NotificationEvent::FromLock(Request::Open(id))).await;
        Ok(())
    }

    async fn dismiss(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        id: u32,
    ) -> zbus::fdo::Result<()> {
        self.check(&header, connection).await?;
        let _ = self.ask.send(crate::NotificationEvent::FromLock(Request::Dismiss(id))).await;
        Ok(())
    }

    /// Hay algo nuevo que pedir. No dice qué: esta señal la oye cualquiera.
    #[zbus(signal)]
    pub async fn changed(ctxt: &zbus::SignalContext<'_>) -> zbus::Result<()>;
}
