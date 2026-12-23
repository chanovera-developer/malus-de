//! Emparejamiento seguro con código de 6 dígitos (SPAKE2 sobre TLS mutuo) y almacén
//! «Mis equipos» (`my_devices.json`, permisos `0600`) para Graft (ADR 0018, Fase 1).

use hmac::{Hmac, Mac};
use malus_de_common::graft::MyDevice;
use malus_de_common::pam_auth::{zeroize_bytes, zeroize_string};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

pub const MY_DEVICES_FILE: &str = "my_devices.json";
/// Duración de validez de un código de emparejamiento de 6 dígitos (3 minutos).
pub const PAIRING_TTL_SECS: u64 = 180;
/// Intentos máximos fallidos antes de invalidar automáticamente el código.
pub const MAX_PAIRING_ATTEMPTS: u8 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairStartRequest {
    pub msg_b_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairStartResponse {
    pub session_id: String,
    pub msg_a_hex: String,
    pub mac_a_hex: String,
    pub alias: String,
    pub device_model: String,
    pub device_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairFinishRequest {
    pub session_id: String,
    pub mac_b_hex: String,
    pub alias: String,
    pub device_model: String,
    pub device_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairFinishResponse {
    pub paired: bool,
}

struct PendingPairSession {
    client_fp: String,
    expected_mac_b: Vec<u8>,
    created_at: Instant,
}

impl Drop for PendingPairSession {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.expected_mac_b);
    }
}

/// Ventana efímera de emparejamiento activa en el equipo iniciador (Equipo A).
pub struct PairingWindow {
    code: String,
    expires_at: Instant,
    failed_attempts: u8,
    pending: HashMap<String, PendingPairSession>,
}

impl Drop for PairingWindow {
    fn drop(&mut self) {
        zeroize_string(&mut self.code);
        self.pending.clear();
    }
}

impl PairingWindow {
    pub fn start_new() -> Self {
        Self::with_code(generate_six_digit_code(), Duration::from_secs(PAIRING_TTL_SECS))
    }

    pub fn with_code(code: String, ttl: Duration) -> Self {
        Self {
            code: normalize_code(&code),
            expires_at: Instant::now() + ttl,
            failed_attempts: 0,
            pending: HashMap::new(),
        }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn remaining_seconds(&self) -> u32 {
        self.expires_at
            .saturating_duration_since(Instant::now())
            .as_secs() as u32
    }

    pub fn is_active(&self) -> bool {
        self.failed_attempts < MAX_PAIRING_ATTEMPTS && Instant::now() < self.expires_at
    }

    /// Paso 1 en el servidor (Equipo A): recibe `msg_b` sobre mTLS, deriva la clave SPAKE2
    /// atada a `(fp_a, fp_b)` y devuelve `(session_id, msg_a, mac_a)`.
    pub fn handle_start(
        &mut self,
        our_fp: &str,
        client_fp: &str,
        our_alias: &str,
        our_model: &str,
        req: &PairStartRequest,
    ) -> Result<PairStartResponse, String> {
        if !self.is_active() {
            return Err("La ventana de emparejamiento no está activa o caducó".to_string());
        }
        let msg_b = decode_hex(&req.msg_b_hex).ok_or_else(|| "msg_b inválido".to_string())?;
        if msg_b.is_empty() || msg_b.len() > 256 {
            return Err("longitud de msg_b inválida".to_string());
        }

        let (state_a, msg_a) = Spake2::<Ed25519Group>::start_a(
            &Password::new(self.code.as_bytes()),
            &Identity::new(our_fp.as_bytes()),
            &Identity::new(client_fp.as_bytes()),
        );
        let mut shared_key = state_a
            .finish(&msg_b)
            .map_err(|_| "Fallo al completar SPAKE2 en servidor".to_string())?;

        let mac_a = compute_confirmation_mac(&shared_key, b"malus-graft-v1-a", our_fp, client_fp, &msg_a, &msg_b);
        let mac_b = compute_confirmation_mac(&shared_key, b"malus-graft-v1-b", our_fp, client_fp, &msg_a, &msg_b);
        zeroize_bytes(&mut shared_key);

        let session_id = random_hex_bytes(16);
        // Evitar acumulación de sesiones pendientes (máx 4 a la vez).
        self.pending
            .retain(|_, s| s.created_at.elapsed() < Duration::from_secs(60));
        if self.pending.len() >= 4 {
            return Err("Demasiados intentos de emparejamiento simultáneos".to_string());
        }
        self.pending.insert(
            session_id.clone(),
            PendingPairSession {
                client_fp: client_fp.to_string(),
                expected_mac_b: mac_b,
                created_at: Instant::now(),
            },
        );

        Ok(PairStartResponse {
            session_id,
            msg_a_hex: encode_hex(&msg_a),
            mac_a_hex: encode_hex(&mac_a),
            alias: our_alias.to_string(),
            device_model: our_model.to_string(),
            device_type: "desktop".to_string(),
        })
    }

    /// Paso 2 en el servidor (Equipo A): verifica `mac_b` en tiempo constante.
    /// Si falla, incrementa `failed_attempts` (al 3.º invalida el código). Si pasa, devuelve `Ok(MyDevice)`.
    pub fn handle_finish(
        &mut self,
        client_fp: &str,
        req: &PairFinishRequest,
    ) -> Result<MyDevice, String> {
        if !self.is_active() {
            return Err("La ventana de emparejamiento ya no está activa".to_string());
        }
        let Some(pending) = self.pending.remove(&req.session_id) else {
            self.failed_attempts = self.failed_attempts.saturating_add(1);
            return Err("Sesión de emparejamiento desconocida".to_string());
        };
        if !pending.client_fp.eq_ignore_ascii_case(client_fp) {
            self.failed_attempts = self.failed_attempts.saturating_add(1);
            return Err("Certificado de cliente no coincide con la sesión".to_string());
        }
        let Some(provided_mac) = decode_hex(&req.mac_b_hex) else {
            self.failed_attempts = self.failed_attempts.saturating_add(1);
            return Err("Código de confirmación inválido".to_string());
        };
        if !constant_time_eq(&pending.expected_mac_b, &provided_mac) {
            self.failed_attempts = self.failed_attempts.saturating_add(1);
            return Err("Código incorrecto".to_string());
        }

        // Emparejamiento completado: invalidar esta ventana para un solo uso.
        self.failed_attempts = MAX_PAIRING_ATTEMPTS;
        self.pending.clear();

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Ok(MyDevice {
            fingerprint: client_fp.to_string(),
            alias: sanitize_label(&req.alias, 80),
            device_model: sanitize_label(&req.device_model, 80),
            device_type: sanitize_label(&req.device_type, 32),
            added: now,
            group_id: None,
        })
    }

    /// Registra un fallo explícito (p. ej. fallo de verificación en cliente).
    #[allow(dead_code)]
    pub fn record_failure(&mut self) {
        self.failed_attempts = self.failed_attempts.saturating_add(1);
    }
}

/// Estado del cliente (Equipo B) durante SPAKE2.
pub struct ClientPairingState {
    state_b: Spake2<Ed25519Group>,
    msg_b: Vec<u8>,
    server_fp: String,
    our_fp: String,
}

impl ClientPairingState {
    pub fn start(code: &str, server_fp: &str, our_fp: &str) -> (Self, PairStartRequest) {
        let mut norm = normalize_code(code);
        let (state_b, msg_b) = Spake2::<Ed25519Group>::start_b(
            &Password::new(norm.as_bytes()),
            &Identity::new(server_fp.as_bytes()),
            &Identity::new(our_fp.as_bytes()),
        );
        zeroize_string(&mut norm);
        let req = PairStartRequest {
            msg_b_hex: encode_hex(&msg_b),
        };
        (
            Self {
                state_b,
                msg_b,
                server_fp: server_fp.to_string(),
                our_fp: our_fp.to_string(),
            },
            req,
        )
    }

    /// Verifica `mac_a` recibido del Equipo A y genera el `PairFinishRequest` con `mac_b`.
    pub fn verify_and_build_finish(
        self,
        resp: &PairStartResponse,
        our_alias: &str,
        our_model: &str,
    ) -> Result<(PairFinishRequest, MyDevice), String> {
        let msg_a = decode_hex(&resp.msg_a_hex).ok_or_else(|| "msg_a inválido".to_string())?;
        let mac_a = decode_hex(&resp.mac_a_hex).ok_or_else(|| "mac_a inválido".to_string())?;

        let mut shared_key = self
            .state_b
            .finish(&msg_a)
            .map_err(|_| "Fallo al derivar clave SPAKE2".to_string())?;
        let expected_mac_a = compute_confirmation_mac(
            &shared_key,
            b"malus-graft-v1-a",
            &self.server_fp,
            &self.our_fp,
            &msg_a,
            &self.msg_b,
        );
        if !constant_time_eq(&expected_mac_a, &mac_a) {
            zeroize_bytes(&mut shared_key);
            return Err("El código no coincide o la identidad del equipo falló".to_string());
        }
        let mac_b = compute_confirmation_mac(
            &shared_key,
            b"malus-graft-v1-b",
            &self.server_fp,
            &self.our_fp,
            &msg_a,
            &self.msg_b,
        );
        zeroize_bytes(&mut shared_key);

        let finish = PairFinishRequest {
            session_id: resp.session_id.clone(),
            mac_b_hex: encode_hex(&mac_b),
            alias: our_alias.to_string(),
            device_model: our_model.to_string(),
            device_type: "desktop".to_string(),
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let peer_device = MyDevice {
            fingerprint: self.server_fp,
            alias: sanitize_label(&resp.alias, 80),
            device_model: sanitize_label(&resp.device_model, 80),
            device_type: sanitize_label(&resp.device_type, 32),
            added: now,
            group_id: None,
        };
        Ok((finish, peer_device))
    }
}

fn compute_confirmation_mac(
    key: &[u8],
    domain: &[u8],
    fp_a: &str,
    fp_b: &str,
    msg_a: &[u8],
    msg_b: &[u8],
) -> Vec<u8> {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC acepta cualquier clave");
    mac.update(domain);
    mac.update(b"|");
    mac.update(fp_a.as_bytes());
    mac.update(b"|");
    mac.update(fp_b.as_bytes());
    mac.update(b"|");
    mac.update(msg_a);
    mac.update(b"|");
    mac.update(msg_b);
    mac.finalize().into_bytes().to_vec()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn normalize_code(raw: &str) -> String {
    raw.chars().filter(|c| c.is_ascii_digit()).collect()
}

fn generate_six_digit_code() -> String {
    let mut buf = [0u8; 4];
    let _ = getrandom::getrandom(&mut buf);
    let n = u32::from_le_bytes(buf) % 1_000_000;
    format!("{n:06}")
}

fn random_hex_bytes(len: usize) -> String {
    let mut buf = vec![0u8; len];
    let _ = getrandom::getrandom(&mut buf);
    encode_hex(&buf)
}

pub fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    let s = hex.trim();
    if s.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let chunk = std::str::from_utf8(pair).ok()?;
        out.push(u8::from_str_radix(chunk, 16).ok()?);
    }
    Some(out)
}

fn sanitize_label(raw: &str, max_chars: usize) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect()
}

pub fn sorted_my_devices(map: &HashMap<String, MyDevice>) -> Vec<MyDevice> {
    let mut list: Vec<MyDevice> = map.values().cloned().collect();
    list.sort_by_cached_key(|d| (d.alias.is_empty(), d.alias.to_lowercase(), d.fingerprint.clone()));
    list
}

pub fn load_my_devices(data_dir: &Path) -> HashMap<String, MyDevice> {
    fs::read_to_string(data_dir.join(MY_DEVICES_FILE))
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<MyDevice>>(&raw).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|d| (d.fingerprint.clone(), d))
        .collect()
}

/// Guarda `my_devices.json` de forma atómica con permisos estrictos `0600` (ADR 0024).
pub fn save_my_devices(data_dir: &Path, list: &[MyDevice]) -> io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let _ = fs::set_permissions(data_dir, fs::Permissions::from_mode(0o700));
    let json = serde_json::to_string_pretty(list)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let target = data_dir.join(MY_DEVICES_FILE);
    let tmp = data_dir.join(format!(".{MY_DEVICES_FILE}.{}.tmp", random_hex_bytes(6)));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(json.as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, &target)?;
    let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o600));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spake2_pairing_succeeds_with_matching_code_and_blocks_after_three_failures() {
        let fp_a = "AA".repeat(32);
        let fp_b = "BB".repeat(32);
        let mut window = PairingWindow::with_code("482910".to_string(), Duration::from_secs(180));

        // 1. Código equivocado falla en cliente (mac_a no coincide).
        let (bad_client, bad_start) = ClientPairingState::start("000000", &fp_a, &fp_b);
        let start_resp = window
            .handle_start(&fp_a, &fp_b, "Sobremesa", "Malus DE", &bad_start)
            .unwrap();
        assert!(bad_client
            .verify_and_build_finish(&start_resp, "Portátil", "Malus DE")
            .is_err());

        // Intento de finish con MAC falso incrementa contador de fallos.
        let fake_finish = PairFinishRequest {
            session_id: start_resp.session_id.clone(),
            mac_b_hex: "00".repeat(32),
            alias: "Atacante".into(),
            device_model: "X".into(),
            device_type: "desktop".into(),
        };
        assert!(window.handle_finish(&fp_b, &fake_finish).is_err());
        assert!(window.is_active());

        // 2. Código correcto completa el emparejamiento e invalida la ventana (un solo uso).
        let (good_client, good_start) = ClientPairingState::start("482 910", &fp_a, &fp_b);
        let good_resp = window
            .handle_start(&fp_a, &fp_b, "Sobremesa", "Malus DE", &good_start)
            .unwrap();
        let (finish_req, device_a_on_b) = good_client
            .verify_and_build_finish(&good_resp, "Portátil", "Malus DE")
            .unwrap();
        let device_b_on_a = window.handle_finish(&fp_b, &finish_req).unwrap();

        assert_eq!(device_a_on_b.fingerprint, fp_a);
        assert_eq!(device_a_on_b.alias, "Sobremesa");
        assert_eq!(device_b_on_a.fingerprint, fp_b);
        assert_eq!(device_b_on_a.alias, "Portátil");
        assert!(!window.is_active(), "la ventana debe quedar consumida tras emparejar");

        // 3. Tres fallos consecutivos bloquean la ventana.
        let mut w2 = PairingWindow::with_code("111222".to_string(), Duration::from_secs(180));
        for _ in 0..MAX_PAIRING_ATTEMPTS {
            let fake = PairFinishRequest {
                session_id: "inexistente".into(),
                mac_b_hex: "00".repeat(32),
                alias: "X".into(),
                device_model: "X".into(),
                device_type: "desktop".into(),
            };
            assert!(w2.handle_finish(&fp_b, &fake).is_err());
        }
        assert!(!w2.is_active());
    }

    #[test]
    fn my_devices_storage_uses_0600_permissions() {
        let dir = malus_de_common::sandbox::create_staging_dir(&std::env::temp_dir(), "graft_dev")
            .unwrap();
        let dev = MyDevice {
            fingerprint: "CC".repeat(32),
            alias: "Portátil".into(),
            device_model: "Malus DE".into(),
            device_type: "desktop".into(),
            added: 1_700_000_000,
            group_id: None,
        };
        save_my_devices(&dir, std::slice::from_ref(&dev)).unwrap();
        let path = dir.join(MY_DEVICES_FILE);
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let loaded = load_my_devices(&dir);
        assert_eq!(loaded.get(&dev.fingerprint), Some(&dev));
        let _ = fs::remove_dir_all(&dir);
    }
}
