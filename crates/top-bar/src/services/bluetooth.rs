//! Servicio Bluetooth de la barra superior y Centro de Control de Malus DE.
//!
//! Delega la comunicación D-Bus con BlueZ (`org.bluez`), el agente persistente
//! `org.bluez.Agent1` y la activación de perfiles A2DP/PipeWire en `malus_de_common::bluetooth`.

pub use malus_de_common::bluetooth::{BluetoothSnapshot, BtAdapterInfo, BtDeviceInfo};

pub struct BluetoothService;

impl BluetoothService {
    /// Registra el agente D-Bus `org.bluez.Agent1` de Malus DE para toda la sesión.
    pub async fn ensure_agent_registered() {
        if let Err(err) = malus_de_common::bluetooth::ensure_default_agent_registered().await {
            tracing::warn!("🔵 [TopBar BT] No se pudo registrar el agente BlueZ: {err}");
        }
    }

    /// Obtiene el estado completo del adaptador, dispositivos vinculados y cercanos.
    pub async fn get_snapshot() -> BluetoothSnapshot {
        malus_de_common::bluetooth::collect_bluetooth_snapshot().await
    }

    /// Consulta si el adaptador Bluetooth está encendido vía D-Bus.
    pub async fn is_powered() -> bool {
        Self::get_snapshot()
            .await
            .adapter
            .is_some_and(|a| a.powered)
    }

    /// Enciende o apaga el adaptador Bluetooth vía D-Bus.
    pub async fn set_powered(powered: bool) -> bool {
        malus_de_common::bluetooth::set_adapter_powered(None, powered)
            .await
            .is_ok()
    }

    /// Inicia o detiene el escaneo de dispositivos cercanos.
    pub async fn set_discovering(enable: bool) -> Result<(), String> {
        malus_de_common::bluetooth::set_adapter_discovering(enable, false).await
    }

    /// Obtiene el nombre del primer dispositivo conectado (para el subtítulo del tile).
    pub async fn get_active_device_name() -> Option<String> {
        let snap = Self::get_snapshot().await;
        snap.my_devices
            .into_iter()
            .find(|d| d.connected && !d.name.is_empty())
            .map(|d| d.name)
    }

    /// Obtiene la lista de dispositivos emparejados/conectados.
    pub async fn get_paired_devices() -> Vec<BtDeviceInfo> {
        Self::get_snapshot().await.my_devices
    }

    /// Devuelve los dispositivos Bluetooth de audio vinculados (o conectados sin perfil de audio)
    /// que todavía no aparecen como un sink PipeWire activo, para mostrarlos en el menú de Sonido.
    pub async fn get_linked_audio_devices_without_sink() -> Vec<BtDeviceInfo> {
        let snap = Self::get_snapshot().await;
        if !snap.adapter.as_ref().is_some_and(|a| a.powered) {
            return Vec::new();
        }
        snap.my_devices
            .into_iter()
            .filter(|d| d.is_audio && d.audio_sink_name.is_none())
            .collect()
    }

    /// Conecta un dispositivo ya emparejado, lo marca como confiable y activa audio A2DP si aplica.
    pub async fn connect_device(path: &str, address: &str, is_audio: bool) -> Result<(), String> {
        malus_de_common::bluetooth::connect_device_and_ensure_audio(path, address, is_audio).await
    }

    /// Empareja, confía y conecta un dispositivo cercano desde la barra de menús o Centro de Control.
    pub async fn pair_and_connect_device(
        path: &str,
        address: &str,
        is_audio: bool,
    ) -> Result<(), String> {
        malus_de_common::bluetooth::pair_and_connect_device(path, address, is_audio).await
    }

    /// Recupera el audio de un dispositivo conectado «en apariencia pero sin audio».
    pub async fn reconnect_audio_device(path: &str, address: &str) -> Result<(), String> {
        malus_de_common::bluetooth::reconnect_audio_device(path, address).await
    }

    /// Asegura que un dispositivo de audio recién reconectado tenga perfil A2DP y salida activa.
    pub async fn ensure_bt_audio_ready(path: &str, address: &str) -> Option<String> {
        malus_de_common::bluetooth::ensure_bt_audio_ready(path, address).await
    }

    /// Desconecta un dispositivo vía D-Bus.
    pub async fn disconnect_device(path: &str) -> Result<(), String> {
        malus_de_common::bluetooth::disconnect_device(path).await
    }
}
