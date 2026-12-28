//! Duplicación de pantalla Android mediante `adb` y `scrcpy` (ADR 0019, Fase 1).
//!
//! - Detecta teléfonos en vivo (`adb track-devices` con fallback a `adb devices -l`).
//! - Soporta emparejamiento inalámbrico (Android 11+) por código QR (`WIFI:T:ADB;S:...;P:...;;`)
//!   descubriendo `_adb-tls-pairing._tcp` vía `avahi-browse`, o por código de 6 dígitos.
//! - Lanza y vigila `scrcpy` sin interpolación de shell y validando estrictamente cada serial.

use malus_de_common::phone::{
    is_valid_adb_host_port, is_valid_adb_serial, AdbTransport, AndroidAdbDevice,
    AndroidMirrorStatus,
};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{info, warn};

struct WirelessPairingSession {
    service_name: String,
    _password: String,
    expires_at: Instant,
    cancelled: Arc<AtomicBool>,
}

struct MirrorInner {
    devices: Vec<AndroidAdbDevice>,
    active_mirrors: HashMap<String, Child>,
    wireless_pairing: Option<WirelessPairingSession>,
    last_error: Option<String>,
}

pub struct PhoneMirrorManager {
    inner: Arc<Mutex<MirrorInner>>,
    running: Arc<AtomicBool>,
}

impl PhoneMirrorManager {
    pub fn start(running: Arc<AtomicBool>) -> Arc<Self> {
        let inner = Arc::new(Mutex::new(MirrorInner {
            devices: Vec::new(),
            active_mirrors: HashMap::new(),
            wireless_pairing: None,
            last_error: None,
        }));
        let mgr = Arc::new(Self {
            inner: Arc::clone(&inner),
            running: Arc::clone(&running),
        });

        // Hilo de seguimiento ligero de dispositivos ADB.
        let inner_bg = Arc::clone(&inner);
        let run_bg = Arc::clone(&running);
        std::thread::spawn(move || {
            while run_bg.load(Ordering::SeqCst) {
                if command_exists("adb") {
                    if let Ok(list) = poll_adb_devices() {
                        let mut st = inner_bg.lock().unwrap();
                        reap_exited_mirrors(&mut st.active_mirrors);
                        st.devices = list
                            .into_iter()
                            .map(|mut d| {
                                d.mirroring_active = st.active_mirrors.contains_key(&d.serial);
                                d
                            })
                            .collect();
                    }
                } else {
                    let mut st = inner_bg.lock().unwrap();
                    reap_exited_mirrors(&mut st.active_mirrors);
                    st.devices.clear();
                }
                for _ in 0..20 {
                    if !run_bg.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
            }
        });

        mgr
    }

    pub fn status(&self, camera_serial: Option<&str>) -> AndroidMirrorStatus {
        let adb_ok = command_exists("adb");
        let scrcpy_ok = command_exists("scrcpy");
        let mut st = self.inner.lock().unwrap();
        reap_exited_mirrors(&mut st.active_mirrors);
        if st
            .wireless_pairing
            .as_ref()
            .is_some_and(|w| Instant::now() >= w.expires_at)
        {
            if let Some(old) = st.wireless_pairing.take() {
                old.cancelled.store(true, Ordering::SeqCst);
            }
        }
        let devices = st
            .devices
            .iter()
            .cloned()
            .map(|mut d| {
                d.mirroring_active = st.active_mirrors.contains_key(&d.serial);
                d.camera_active = camera_serial.is_some_and(|cs| cs == d.serial);
                d
            })
            .collect();
        AndroidMirrorStatus {
            adb_available: adb_ok,
            scrcpy_available: scrcpy_ok,
            devices,
            wireless_pairing_active: st.wireless_pairing.is_some(),
            last_error: st.last_error.clone(),
        }
    }

    /// Si hay una pantalla duplicada o un emparejamiento a medias.
    pub fn is_busy(&self) -> bool {
        let mut st = self.inner.lock().unwrap();
        reap_exited_mirrors(&mut st.active_mirrors);
        !st.active_mirrors.is_empty()
            || st.wireless_pairing.as_ref().is_some_and(|w| Instant::now() < w.expires_at)
    }

    pub fn first_ready_serial(&self) -> Option<String> {
        let st = self.inner.lock().unwrap();
        st.devices
            .iter()
            .find(|d| d.state == "device")
            .map(|d| d.serial.clone())
    }

    /// Genera una sesión de emparejamiento inalámbrico ADB por código QR (Android 11+).
    /// Devuelve `(qr_payload, remaining_secs)` con formato `WIFI:T:ADB;S:<nombre>;P:<clave>;;`.
    pub fn start_wireless_qr_pairing(&self) -> Result<(String, u32), String> {
        if !command_exists("adb") {
            return Err("No se encontró `adb` (instala `android-tools`).".to_string());
        }
        let service_name = format!("malus-adb-{}", random_token(8));
        let password = random_token(10);
        let qr_payload = build_adb_wifi_qr_payload(&service_name, &password);
        let cancelled = Arc::new(AtomicBool::new(false));
        let ttl_secs = 180u32;

        {
            let mut st = self.inner.lock().unwrap();
            if let Some(old) = st.wireless_pairing.take() {
                old.cancelled.store(true, Ordering::SeqCst);
            }
            st.last_error = None;
            st.wireless_pairing = Some(WirelessPairingSession {
                service_name: service_name.clone(),
                _password: password.clone(),
                expires_at: Instant::now() + Duration::from_secs(ttl_secs as u64),
                cancelled: Arc::clone(&cancelled),
            });
        }

        // Hilo en segundo plano esperando el servicio mDNS `_adb-tls-pairing._tcp` con `service_name`.
        let inner_bg = Arc::clone(&self.inner);
        let run_bg = Arc::clone(&self.running);
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(ttl_secs as u64);
            while run_bg.load(Ordering::SeqCst)
                && !cancelled.load(Ordering::SeqCst)
                && Instant::now() < deadline
            {
                if let Some(addr) = discover_adb_mdns_service("_adb-tls-pairing._tcp", &service_name)
                {
                    info!(
                        "📱 [PhoneMirror] Teléfono detectado por mDNS en {} — emparejando con ADB...",
                        addr
                    );
                    match run_adb_pair(&addr, &password) {
                        Ok(()) => {
                            info!("✅ [PhoneMirror] Emparejamiento ADB Wi-Fi completado ({})", addr);
                            // Intentar descubrir puerto de conexión inalámbrica activo y conectar.
                            std::thread::sleep(Duration::from_millis(600));
                            if let Some(conn_addr) =
                                discover_any_adb_connect_service_for_host(&addr)
                            {
                                let _ = Command::new("adb")
                                    .args(["connect", &conn_addr])
                                    .stdin(Stdio::null())
                                    .stdout(Stdio::null())
                                    .stderr(Stdio::null())
                                    .status();
                            }
                            let mut st = inner_bg.lock().unwrap();
                            st.wireless_pairing = None;
                            st.last_error = None;
                            return;
                        }
                        Err(err) => {
                            warn!("⚠️ [PhoneMirror] Fallo en adb pair ({}): {}", addr, err);
                            let mut st = inner_bg.lock().unwrap();
                            st.last_error = Some(err);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(900));
            }
            let mut st = inner_bg.lock().unwrap();
            if st
                .wireless_pairing
                .as_ref()
                .is_some_and(|w| w.service_name == service_name)
            {
                st.wireless_pairing = None;
            }
        });

        Ok((qr_payload, ttl_secs))
    }

    pub fn cancel_wireless_pairing(&self) -> bool {
        let mut st = self.inner.lock().unwrap();
        if let Some(old) = st.wireless_pairing.take() {
            old.cancelled.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    /// Empareja un teléfono Android por código de 6 dígitos («Vincular con código de sincronización»).
    pub fn pair_with_code(&self, host_port: &str, code: &str) -> Result<String, String> {
        if !command_exists("adb") {
            return Err("No se encontró `adb` (instala `android-tools`).".to_string());
        }
        let addr = host_port.trim();
        if !is_valid_adb_host_port(addr) {
            return Err("Dirección IP:puerto inválida (ej. 192.168.1.42:37421)".to_string());
        }
        let clean_code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        if clean_code.len() != 6 {
            return Err("El código de sincronización debe tener 6 dígitos".to_string());
        }
        run_adb_pair(addr, &clean_code)?;
        // Conectar automáticamente si anuncia `_adb-tls-connect._tcp` en el mismo host.
        if let Some(conn_addr) = discover_any_adb_connect_service_for_host(addr) {
            let _ = Command::new("adb")
                .args(["connect", &conn_addr])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        Ok(format!("Emparejado con {addr}"))
    }

    /// Abre la ventana de duplicación `scrcpy` para el dispositivo `serial` (o el primero listo si vacío).
    pub fn mirror_device(&self, serial: &str, turn_off_screen: bool) -> Result<String, String> {
        if !command_exists("scrcpy") {
            return Err("No se encontró `scrcpy`. Instálalo para duplicar la pantalla del teléfono.".to_string());
        }
        let target_serial = if serial.trim().is_empty() {
            self.first_ready_serial()
                .ok_or_else(|| "No hay ningún teléfono Android autorizado conectado.".to_string())?
        } else {
            let s = serial.trim();
            if !is_valid_adb_serial(s) {
                return Err("Número de serie ADB inválido".to_string());
            }
            s.to_string()
        };

        let mut st = self.inner.lock().unwrap();
        reap_exited_mirrors(&mut st.active_mirrors);
        if st.active_mirrors.contains_key(&target_serial) {
            return Ok(format!("La duplicación ya está abierta para {target_serial}"));
        }
        let model = st
            .devices
            .iter()
            .find(|d| d.serial == target_serial)
            .map(|d| d.model.clone())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "Android".to_string());

        let args = build_scrcpy_mirror_args(&target_serial, &model, turn_off_screen);
        let child = Command::new("scrcpy")
            .args(&args)
            .env("SDL_VIDEO_WAYLAND_WMCLASS", "dev.malus.PhoneMirror")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("No se pudo iniciar scrcpy: {}", e))?;

        st.active_mirrors.insert(target_serial.clone(), child);
        info!("📱 [PhoneMirror] Duplicación iniciada para '{}' ({})", model, target_serial);
        Ok(format!("Duplicando {model}"))
    }

    pub fn stop_mirror(&self, serial: &str) -> bool {
        let mut st = self.inner.lock().unwrap();
        if serial.trim().is_empty() {
            let had = !st.active_mirrors.is_empty();
            for (_, mut child) in st.active_mirrors.drain() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return had;
        }
        if let Some(mut child) = st.active_mirrors.remove(serial.trim()) {
            let _ = child.kill();
            let _ = child.wait();
            true
        } else {
            false
        }
    }

    pub fn forget_device(&self, serial: &str) -> Result<bool, String> {
        let s = serial.trim();
        if !is_valid_adb_serial(s) {
            return Err("Número de serie ADB inválido".to_string());
        }
        self.stop_mirror(s);
        if command_exists("adb") && s.contains(':') {
            let _ = Command::new("adb")
                .args(["disconnect", s])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let mut st = self.inner.lock().unwrap();
        let before = st.devices.len();
        st.devices.retain(|d| d.serial != s);
        Ok(st.devices.len() != before)
    }
}

pub fn build_adb_wifi_qr_payload(service_name: &str, password: &str) -> String {
    format!("WIFI:T:ADB;S:{service_name};P:{password};;")
}

pub fn build_scrcpy_mirror_args(
    serial: &str,
    model: &str,
    turn_off_screen: bool,
) -> Vec<String> {
    let mut args = vec![
        "-s".to_string(),
        serial.to_string(),
        format!("--window-title=Teléfono — {model}"),
        "--keyboard=uhid".to_string(),
        "--mouse=uhid".to_string(),
        "--stay-awake".to_string(),
    ];
    if turn_off_screen {
        args.push("--turn-screen-off".to_string());
    }
    args
}

/// Parsea la salida de `adb devices -l`.
pub fn parse_adb_devices_output(raw: &str) -> Vec<AndroidAdbDevice> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("List of devices")
            || trimmed.starts_with('*')
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let Some(state) = parts.next() else {
            continue;
        };
        if !is_valid_adb_serial(serial) {
            continue;
        }
        let mut model = String::new();
        for tok in parts {
            if let Some(val) = tok.strip_prefix("model:") {
                model = val.replace('_', " ");
            }
        }
        if model.is_empty() {
            model = serial.to_string();
        }
        let transport = if serial.contains(':') || serial.contains("_adb-tls-") {
            AdbTransport::Wifi
        } else {
            AdbTransport::Usb
        };
        out.push(AndroidAdbDevice {
            serial: serial.to_string(),
            state: state.to_string(),
            model,
            transport,
            mirroring_active: false,
            camera_active: false,
        });
    }
    out
}

fn poll_adb_devices() -> Result<Vec<AndroidAdbDevice>, String> {
    let out = Command::new("adb")
        .args(["devices", "-l"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(parse_adb_devices_output(&String::from_utf8_lossy(
        &out.stdout,
    )))
}

fn run_adb_pair(host_port: &str, password: &str) -> Result<(), String> {
    let out = Command::new("adb")
        .args(["pair", host_port, password])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Error ejecutando adb pair: {}", e))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.success() && stdout.to_ascii_lowercase().contains("successfully paired") {
        Ok(())
    } else {
        let msg = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else if !stdout.trim().is_empty() {
            stdout.trim().to_string()
        } else {
            "adb pair falló".to_string()
        };
        Err(msg)
    }
}

fn discover_adb_mdns_service(service_type: &str, expected_name: &str) -> Option<String> {
    if !command_exists("avahi-browse") {
        return None;
    }
    let out = Command::new("avahi-browse")
        .args(["-r", "-p", "-t", service_type])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let reader = BufReader::new(&out.stdout[..]);
    for line in reader.lines().map_while(Result::ok) {
        // Formato parseable de avahi-browse: `=;iface;IPv4;name;type;domain;host;ip;port;txt`
        let cols: Vec<&str> = line.split(';').collect();
        if cols.len() >= 9 && cols[0] == "=" && cols[3] == expected_name {
            let ip = cols[7].trim();
            let port = cols[8].trim();
            let candidate = format!("{ip}:{port}");
            if is_valid_adb_host_port(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn discover_any_adb_connect_service_for_host(pair_addr: &str) -> Option<String> {
    let pair_ip = pair_addr.rsplit_once(':')?.0;
    if !command_exists("avahi-browse") {
        return None;
    }
    let out = Command::new("avahi-browse")
        .args(["-r", "-p", "-t", "_adb-tls-connect._tcp"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let reader = BufReader::new(&out.stdout[..]);
    for line in reader.lines().map_while(Result::ok) {
        let cols: Vec<&str> = line.split(';').collect();
        if cols.len() >= 9 && cols[0] == "=" && cols[7].trim() == pair_ip {
            let candidate = format!("{}:{}", cols[7].trim(), cols[8].trim());
            if is_valid_adb_host_port(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn reap_exited_mirrors(map: &mut HashMap<String, Child>) {
    map.retain(|_, child| matches!(child.try_wait(), Ok(None)));
}

pub(crate) fn command_exists(bin: &str) -> bool {
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return true;
            }
        }
    }
    false
}

fn random_token(len: usize) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut raw = vec![0u8; len];
    let _ = getrandom::getrandom(&mut raw);
    raw.into_iter()
        .map(|b| ALPHABET[(b as usize) % ALPHABET.len()] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_adb_devices_usb_and_wifi_and_ignores_invalid() {
        let sample = "\
List of devices attached
R5CT123456A            device usb:1-2 product:panther model:Pixel_7 device:panther transport_id:1
192.168.1.44:41235     device product:caiman model:Pixel_9_Pro transport_id:2
--evil-flag            device model:Bad
FAKESERIAL             unauthorized transport_id:3
";
        let list = parse_adb_devices_output(sample);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].serial, "R5CT123456A");
        assert_eq!(list[0].model, "Pixel 7");
        assert_eq!(list[0].transport, AdbTransport::Usb);
        assert_eq!(list[1].serial, "192.168.1.44:41235");
        assert_eq!(list[1].model, "Pixel 9 Pro");
        assert_eq!(list[1].transport, AdbTransport::Wifi);
        assert_eq!(list[2].state, "unauthorized");
    }

    #[test]
    fn qr_payload_and_scrcpy_args_match_android_studio_and_adr_0019() {
        assert_eq!(
            build_adb_wifi_qr_payload("malus-adb-1234", "PASS99"),
            "WIFI:T:ADB;S:malus-adb-1234;P:PASS99;;"
        );
        let args = build_scrcpy_mirror_args("R5CT123456A", "Pixel 7", true);
        assert!(args.contains(&"--keyboard=uhid".to_string()));
        assert!(args.contains(&"--mouse=uhid".to_string()));
        assert!(args.contains(&"--turn-screen-off".to_string()));
    }
}
