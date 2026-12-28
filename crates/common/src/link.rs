//! Cómo llamar a `malus-de-link` (PollenDrop y Continuidad).
//!
//! Arranca a demanda: una llamada normal por D-Bus lo pone en marcha si no lo estaba. Lo que solo
//! sirve si ya está en marcha (contar en qué carpeta se está, publicar lo copiado) usa
//! [`call_if_running`], que ni lo arranca ni lo mantiene despierto.

pub const BUS_NAME: &str = "org.malus_de.Link";
pub const OBJECT_PATH: &str = "/org/malus_de/Link";

/// Llama a un método sin arrancar el servicio. `None` si no está en marcha o la llamada falla.
#[cfg(feature = "dbus")]
pub async fn call_if_running<B, R>(conn: &zbus::Connection, method: &str, body: &B) -> Option<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let proxy = zbus::Proxy::new(conn, BUS_NAME, OBJECT_PATH, BUS_NAME).await.ok()?;
    proxy
        .call_with_flags(method, zbus::proxy::MethodFlags::NoAutoStart.into(), body)
        .await
        .ok()?
}

/// Como [`call_if_running`], para llamar desde un hilo.
#[cfg(feature = "dbus")]
pub fn call_if_running_blocking<B, R>(method: &str, body: &B) -> Option<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    zbus::block_on(async {
        let conn = zbus::Connection::session().await.ok()?;
        call_if_running(&conn, method, body).await
    })
}
