//! Conexiones D-Bus compartidas por proceso (`session` y `system`, ADR 0030 Fase 3).
//!
//! `zbus::Connection` es `Clone + Send + Sync` y multiplexa proxies, señales y `object_server`
//! sobre un único hilo `zbus::Connection` y un único socket Unix. Reutilizar la misma conexión
//! evita multiplicar hilos, pilas (especialmente costosas con páginas de 16 KiB) y handshakes SASL.

use std::sync::{Mutex, OnceLock};

struct SharedBus {
    conn: Mutex<Option<zbus::Connection>>,
    /// Semáforo de 1 permiso para serializar la inicialización concurrente sin mantener un
    /// `std::sync::Mutex` cruzando `.await`.
    init_tx: async_channel::Sender<()>,
    init_rx: async_channel::Receiver<()>,
}

struct Permit<'a>(&'a async_channel::Sender<()>);

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let _ = self.0.try_send(());
    }
}

impl SharedBus {
    fn new() -> Self {
        let (init_tx, init_rx) = async_channel::bounded(1);
        let _ = init_tx.try_send(());
        Self {
            conn: Mutex::new(None),
            init_tx,
            init_rx,
        }
    }

    fn cached(&self) -> Option<zbus::Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn store_or_existing(&self, fresh: zbus::Connection) -> zbus::Connection {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.as_ref() {
            return existing.clone();
        }
        *guard = Some(fresh.clone());
        fresh
    }

    fn invalidate(&self) {
        *self.conn.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    async fn get_or_connect<F, Fut>(&self, connect: F) -> zbus::Result<zbus::Connection>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = zbus::Result<zbus::Connection>>,
    {
        if let Some(conn) = self.cached() {
            return Ok(conn);
        }
        let _ = self.init_rx.recv().await;
        let _permit = Permit(&self.init_tx);
        if let Some(conn) = self.cached() {
            return Ok(conn);
        }
        let fresh = connect().await?;
        Ok(self.store_or_existing(fresh))
    }

    fn get_or_connect_blocking<F, Fut>(
        &self,
        connect: F,
    ) -> zbus::Result<zbus::blocking::Connection>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = zbus::Result<zbus::Connection>>,
    {
        if let Some(conn) = self.cached() {
            return Ok(zbus::blocking::Connection::from(conn));
        }
        let _ = self.init_rx.recv_blocking();
        let _permit = Permit(&self.init_tx);
        if let Some(conn) = self.cached() {
            return Ok(zbus::blocking::Connection::from(conn));
        }
        let fresh = zbus::block_on(connect())?;
        Ok(zbus::blocking::Connection::from(
            self.store_or_existing(fresh),
        ))
    }
}

static SESSION_BUS: OnceLock<SharedBus> = OnceLock::new();
static SYSTEM_BUS: OnceLock<SharedBus> = OnceLock::new();

fn session_bus() -> &'static SharedBus {
    SESSION_BUS.get_or_init(SharedBus::new)
}

fn system_bus() -> &'static SharedBus {
    SYSTEM_BUS.get_or_init(SharedBus::new)
}

/// Conexión D-Bus de sesión compartida para el proceso actual (asíncrona).
pub async fn session() -> zbus::Result<zbus::Connection> {
    session_bus().get_or_connect(zbus::Connection::session).await
}

/// Conexión D-Bus de sistema compartida para el proceso actual (asíncrona).
pub async fn system() -> zbus::Result<zbus::Connection> {
    system_bus().get_or_connect(zbus::Connection::system).await
}

/// Conexión D-Bus de sesión compartida para llamadas bloqueantes (reutiliza el mismo socket/hilo).
pub fn session_blocking() -> zbus::Result<zbus::blocking::Connection> {
    session_bus().get_or_connect_blocking(zbus::Connection::session)
}

/// Conexión D-Bus de sistema compartida para llamadas bloqueantes (reutiliza el mismo socket/hilo).
pub fn system_blocking() -> zbus::Result<zbus::blocking::Connection> {
    system_bus().get_or_connect_blocking(zbus::Connection::system)
}

/// Descarta la conexión de sesión cacheada para forzar reconexión en la siguiente llamada.
pub fn invalidate_session() {
    session_bus().invalidate();
}

/// Descarta la conexión de sistema cacheada para forzar reconexión en la siguiente llamada.
pub fn invalidate_system() {
    system_bus().invalidate();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_bus_semaphore_releases_permit_after_error() {
        let bus = SharedBus::new();
        assert!(bus.cached().is_none());
        let res = bus.get_or_connect_blocking(|| async {
            Err(zbus::Error::Failure("simulated".to_string()))
        });
        assert!(res.is_err());
        // El permiso debe haberse liberado pese al error: una segunda llamada no puede bloquearse.
        let res2 = bus.get_or_connect_blocking(|| async {
            Err(zbus::Error::Failure("simulated-2".to_string()))
        });
        assert!(res2.is_err());
    }
}
