use malus_de_common::i18n::{t, tf};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tracing::{info, warn};

pub const EVERYONE_DURATION_SECS: u64 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AirDropMode {
    Off,
    ContactsOnly,
    Everyone,
}

impl AirDropMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            AirDropMode::Off => "off",
            AirDropMode::ContactsOnly => "contacts",
            AirDropMode::Everyone => "everyone",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "everyone" | "todos" | "on" => AirDropMode::Everyone,
            "contacts" | "contactos" => AirDropMode::ContactsOnly,
            _ => AirDropMode::Off,
        }
    }

    #[allow(dead_code)]
    pub fn display_name(&self) -> &'static str {
        match self {
            AirDropMode::Off => t("link.mode_off"),
            AirDropMode::ContactsOnly => t("link.mode_contacts"),
            AirDropMode::Everyone => t("link.mode_everyone"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OwlyMissingItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub say: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OwlyDoctorReport {
    #[serde(default)]
    pub hardware: bool,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub station: Option<String>,
    #[serde(default)]
    pub driver: Option<String>,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub channel: Option<u32>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub issues: Vec<String>,
    #[serde(default)]
    pub missing: Vec<OwlyMissingItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AirDropPeer {
    pub id: String,
    pub name: String,
    pub model: String,
    pub address: String,
    pub via_discover: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AirDropStatusSnapshot {
    pub mode: String,
    pub radio_state: String,
    pub remaining_seconds: u32,
    pub backend_installed: bool,
    pub hardware_ready: bool,
    pub radio_mode: Option<String>,
    pub station: Option<String>,
    pub driver: Option<String>,
    pub device_pci: Option<String>,
    pub channel: Option<u32>,
    pub hardware_status: Option<String>,
    pub device_name: String,
    pub downloads_dir: String,
    pub last_error: Option<String>,
    pub issues: Vec<String>,
    pub missing: Vec<String>,
    pub peers: Vec<AirDropPeer>,
    pub last_received_files: Vec<String>,
}

pub struct AirDropEngine {
    pub mode: AirDropMode,
    pub everyone_until: Option<Instant>,
    pub radio_state: String,
    pub last_error: Option<String>,
    pub discovered_peers: Vec<AirDropPeer>,
    pub last_received_files: Vec<String>,
    pub device_name: String,
    pub downloads_dir: PathBuf,
    generation: u64,
    radio_child: Option<Child>,
    receiver_child: Option<Child>,
    doctor_cache: Option<(Instant, bool, Option<OwlyDoctorReport>)>,
}

impl AirDropEngine {
    pub fn new() -> Self {
        let downloads_dir = resolve_downloads_dir();
        let _ = std::fs::create_dir_all(&downloads_dir);
        let device_name = resolve_computer_name();
        Self {
            mode: AirDropMode::Off,
            everyone_until: None,
            radio_state: "off".to_string(),
            last_error: None,
            discovered_peers: Vec::new(),
            last_received_files: Vec::new(),
            device_name,
            downloads_dir,
            generation: 0,
            radio_child: None,
            receiver_child: None,
            doctor_cache: None,
        }
    }

    pub fn remaining_seconds(&self) -> u32 {
        if self.mode == AirDropMode::Everyone {
            if let Some(until) = self.everyone_until {
                let now = Instant::now();
                if until > now {
                    return until.duration_since(now).as_secs() as u32;
                }
            }
        }
        0
    }

    pub fn refresh_expiration_if_needed(&mut self) -> bool {
        if self.mode == AirDropMode::Everyone {
            if let Some(until) = self.everyone_until {
                if Instant::now() >= until || malus_de_common::privacy::lockdown() {
                    info!("⏳ [AirDrop] Visibilidad temporal 'Todos' (10 min) expirada; desactivando radio AWDL y restaurando Wi-Fi.");
                    self.stop_processes_locked();
                    self.mode = AirDropMode::Off;
                    self.everyone_until = None;
                    self.radio_state = "off".to_string();
                    self.discovered_peers.clear();
                    notify_airdrop(
                        t("link.notif_disabled_title"),
                        t("link.notif_expired_body"),
                    );
                    return true;
                }
            }
        }
        false
    }

    pub fn stop_processes_locked(&mut self) {
        if let Some(mut recv) = self.receiver_child.take() {
            terminate_child_gracefully(&mut recv, Duration::from_millis(1200));
        }
        if let Some(mut radio) = self.radio_child.take() {
            terminate_child_gracefully(&mut radio, Duration::from_millis(3500));
        }
    }

    pub fn doctor_report(&mut self, force: bool) -> (bool, Option<OwlyDoctorReport>) {
        if !force {
            if let Some((ts, installed, ref cached)) = self.doctor_cache {
                if ts.elapsed() < Duration::from_secs(30) {
                    return (installed, cached.clone());
                }
            }
        }
        let installed = find_owly_binary().is_some();
        let report = if installed { run_owly_doctor() } else { None };
        self.doctor_cache = Some((Instant::now(), installed, report.clone()));
        (installed, report)
    }

    pub fn status_snapshot(&mut self, force_doctor: bool) -> AirDropStatusSnapshot {
        self.refresh_expiration_if_needed();
        let (backend_installed, report) = self.doctor_report(force_doctor);
        let (
            hardware_ready,
            radio_mode,
            station,
            driver,
            device_pci,
            channel,
            hardware_status,
            issues,
            missing,
        ) = if let Some(rep) = report {
            let ready = rep.hardware && rep.missing.is_empty();
            (
                ready,
                rep.mode,
                rep.station,
                rep.driver,
                rep.device,
                rep.channel,
                rep.status,
                rep.issues,
                rep.missing.into_iter().map(|m| m.say).collect(),
            )
        } else {
            (
                false,
                None,
                None,
                None,
                None,
                None,
                None,
                Vec::new(),
                if backend_installed {
                    vec![t("link.missing_owlyd").to_string()]
                } else {
                    vec![t("link.missing_owly_bin").to_string()]
                },
            )
        };

        AirDropStatusSnapshot {
            mode: self.mode.as_str().to_string(),
            radio_state: self.radio_state.clone(),
            remaining_seconds: self.remaining_seconds(),
            backend_installed,
            hardware_ready,
            radio_mode,
            station,
            driver,
            device_pci,
            channel,
            hardware_status,
            device_name: self.device_name.clone(),
            downloads_dir: self.downloads_dir.display().to_string(),
            last_error: self.last_error.clone(),
            issues,
            missing,
            peers: self.discovered_peers.clone(),
            last_received_files: self.last_received_files.clone(),
        }
    }
}

impl Drop for AirDropEngine {
    fn drop(&mut self) {
        self.stop_processes_locked();
    }
}

pub fn set_airdrop_mode(engine: &Arc<Mutex<AirDropEngine>>, mode: AirDropMode) -> bool {
    let mode = if malus_de_common::privacy::lockdown() { AirDropMode::Off } else { mode };
    let (generation, was_active, device_name, downloads_dir, radio_mode) = {
        let mut st = engine.lock().unwrap();
        let prev_active = st.mode == AirDropMode::Everyone
            || st.radio_state == "active"
            || st.radio_state == "starting";
        st.generation = st.generation.wrapping_add(1);
        let gen = st.generation;
        st.stop_processes_locked();
        st.last_error = None;
        st.discovered_peers.clear();

        match mode {
            AirDropMode::Off => {
                st.mode = AirDropMode::Off;
                st.everyone_until = None;
                st.radio_state = "off".to_string();
                info!("📡 [AirDrop] Desactivado (radio AWDL detenido)");
                if prev_active {
                    notify_airdrop(
                        t("link.notif_disabled_title"),
                        t("link.notif_stopped_body"),
                    );
                }
                return true;
            }
            AirDropMode::ContactsOnly => {
                st.mode = AirDropMode::ContactsOnly;
                st.everyone_until = None;
                st.radio_state = "contacts_unsupported".to_string();
                st.last_error = Some(t("link.err_contacts_unsupported").to_string());
                info!("📡 [AirDrop] Modo 'Solo contactos' seleccionado (radio AWDL inactivo para conservar Wi-Fi)");
                if prev_active {
                    notify_airdrop(
                        t("link.notif_contacts_title"),
                        t("link.notif_contacts_body"),
                    );
                }
                return true;
            }
            AirDropMode::Everyone => {
                let (installed, report) = st.doctor_report(true);
                if !installed {
                    st.mode = AirDropMode::Off;
                    st.everyone_until = None;
                    st.radio_state = "error".to_string();
                    st.last_error = Some(t("link.err_owly_not_found").to_string());
                    notify_airdrop(
                        t("link.notif_owly_missing_title"),
                        t("link.notif_owly_missing_body"),
                    );
                    return false;
                }
                if let Some(ref rep) = report {
                    if !rep.hardware || !rep.missing.is_empty() {
                        let reason = rep
                            .missing
                            .first()
                            .map(|m| m.say.clone())
                            .unwrap_or_else(|| t("link.err_wifi_no_awdl").to_string());
                        st.mode = AirDropMode::Off;
                        st.everyone_until = None;
                        st.radio_state = "error".to_string();
                        st.last_error = Some(reason.clone());
                        notify_airdrop(t("link.notif_unavailable_title"), &reason);
                        return false;
                    }
                }
                st.mode = AirDropMode::Everyone;
                st.everyone_until =
                    Some(Instant::now() + Duration::from_secs(EVERYONE_DURATION_SECS));
                st.radio_state = "starting".to_string();
                let rmode = report.and_then(|r| r.mode);
                (
                    gen,
                    prev_active,
                    st.device_name.clone(),
                    st.downloads_dir.clone(),
                    rmode,
                )
            }
        }
    };

    let _ = was_active;
    let Some(owly_bin) = find_owly_binary() else {
        return false;
    };

    info!(
        "📡 [AirDrop] Iniciando radio AWDL con {:?} (--for {}s) como '{}'...",
        owly_bin, EVERYONE_DURATION_SECS, device_name
    );

    let radio_child = match Command::new(&owly_bin)
        .args(["radio", "up", "--for", &EVERYONE_DURATION_SECS.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            let msg = tf("link.err_start_radio", &[("error", &err.to_string())]);
            warn!("⚠️ [AirDrop] {}", msg);
            let mut st = engine.lock().unwrap();
            if st.generation == generation {
                st.mode = AirDropMode::Off;
                st.everyone_until = None;
                st.radio_state = "error".to_string();
                st.last_error = Some(msg.clone());
            }
            notify_airdrop(t("link.notif_start_error_title"), &msg);
            return false;
        }
    };

    {
        let mut st = engine.lock().unwrap();
        if st.generation != generation {
            let mut stale = radio_child;
            terminate_child_gracefully(&mut stale, Duration::from_secs(2));
            return false;
        }
        st.radio_child = Some(radio_child);
    }

    // Hilo supervisor que espera awdl0, arranca owly receive, notifica archivos entrantes y vigila expiración
    let engine_sup = Arc::clone(engine);
    let owly_sup = owly_bin.clone();
    std::thread::spawn(move || {
        let ready = wait_for_awdl0_ready(&engine_sup, generation, Duration::from_secs(18));
        if let Err(err_msg) = ready {
            warn!("⚠️ [AirDrop] Fallo al levantar awdl0: {}", err_msg);
            let mut st = engine_sup.lock().unwrap();
            if st.generation == generation {
                st.stop_processes_locked();
                st.mode = AirDropMode::Off;
                st.everyone_until = None;
                st.radio_state = "error".to_string();
                st.last_error = Some(err_msg.clone());
                notify_airdrop(t("link.notif_activate_failed_title"), &err_msg);
            }
            return;
        }

        // Arrancar receptor AirDrop en ~/Descargas (o ~/Downloads)
        let mut recv_cmd = Command::new(&owly_sup);
        recv_cmd
            .args([
                "receive",
                "--dir",
                &downloads_dir.to_string_lossy(),
                "--name",
                &device_name,
                "--accept",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut recv_child = match recv_cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                let msg = tf("link.err_start_receive", &[("error", &err.to_string())]);
                warn!("⚠️ [AirDrop] {}", msg);
                let mut st = engine_sup.lock().unwrap();
                if st.generation == generation {
                    st.stop_processes_locked();
                    st.mode = AirDropMode::Off;
                    st.everyone_until = None;
                    st.radio_state = "error".to_string();
                    st.last_error = Some(msg.clone());
                    notify_airdrop(t("link.notif_receive_error_title"), &msg);
                }
                return;
            }
        };

        let recv_stdout = recv_child.stdout.take();
        let recv_stderr = recv_child.stderr.take();

        {
            let mut st = engine_sup.lock().unwrap();
            if st.generation != generation {
                terminate_child_gracefully(&mut recv_child, Duration::from_secs(1));
                return;
            }
            st.receiver_child = Some(recv_child);
            st.radio_state = "active".to_string();
            st.last_error = None;
        }

        let mode_hint = if radio_mode.as_deref() == Some("exclusive") {
            t("link.mode_hint_exclusive")
        } else {
            ""
        };
        info!(
            "✅ [AirDrop] Activo en awdl0 como '{}', guardando archivos en {:?}{}",
            device_name, downloads_dir, mode_hint
        );
        notify_airdrop(
            t("link.notif_active_title"),
            &tf(
                "link.notif_active_body",
                &[
                    ("name", &device_name),
                    ("hint", mode_hint),
                    ("dir", &downloads_dir.display().to_string()),
                ],
            ),
        );

        // Hilos de lectura de logs de owly receive
        if let Some(stdout) = recv_stdout {
            let eng_out = Arc::clone(&engine_sup);
            let dir_out = downloads_dir.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        info!("📥 [owly receive] {}", trimmed);
                        if let Some(item) = parse_owly_receive_line(trimmed) {
                            record_received_item(&eng_out, generation, &item, &dir_out);
                        }
                    }
                }
            });
        }
        if let Some(stderr) = recv_stderr {
            let eng_err = Arc::clone(&engine_sup);
            let dir_err = downloads_dir.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        info!("📥 [owly receive stderr] {}", trimmed);
                        if let Some(item) = parse_owly_receive_line(trimmed) {
                            record_received_item(&eng_err, generation, &item, &dir_err);
                        }
                    }
                }
            });
        }

        // Búsqueda inicial en segundo plano para descubrir MacBook/iPhone cercanos
        let eng_scan = Arc::clone(&engine_sup);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let active = {
                let st = eng_scan.lock().unwrap();
                st.generation == generation && st.radio_state == "active"
            };
            if active {
                let _ = scan_airdrop_peers(&eng_scan, 6);
            }
        });

        // Vigilancia de archivos nuevos en downloads_dir y estado de los procesos hijos
        let mut known_files = snapshot_dir_files(&downloads_dir);
        loop {
            std::thread::sleep(Duration::from_secs(2));

            let should_continue = {
                let mut st = engine_sup.lock().unwrap();
                if st.generation != generation {
                    false
                } else if st.refresh_expiration_if_needed() {
                    false
                } else {
                    // Verificar si owly radio up finalizó inesperadamente o cumplió su --for
                    let radio_exited = st
                        .radio_child
                        .as_mut()
                        .and_then(|c| c.try_wait().ok().flatten())
                        .is_some();
                    if radio_exited {
                        info!("📡 [AirDrop] Sesión de radio AWDL finalizada; cerrando receptor.");
                        st.stop_processes_locked();
                        st.mode = AirDropMode::Off;
                        st.everyone_until = None;
                        st.radio_state = "off".to_string();
                        st.discovered_peers.clear();
                        notify_airdrop(
                            t("link.notif_finished_title"),
                            t("link.notif_finished_body"),
                        );
                        false
                    } else {
                        true
                    }
                }
            };

            if !should_continue {
                break;
            }

            // Detectar archivos recién guardados en Descargas mientras AirDrop escucha
            let current_files = snapshot_dir_files(&downloads_dir);
            for (name, mtime) in &current_files {
                let is_new = match known_files.get(name) {
                    None => true,
                    Some(prev) => mtime > prev,
                };
                if is_new && !name.starts_with('.') {
                    record_received_item(&engine_sup, generation, name, &downloads_dir);
                }
            }
            known_files = current_files;
        }
    });

    true
}

pub fn scan_airdrop_peers(
    engine: &Arc<Mutex<AirDropEngine>>,
    seconds: u32,
) -> Result<Vec<AirDropPeer>, String> {
    let Some(owly_bin) = find_owly_binary() else {
        return Err(t("link.err_owly_not_installed").to_string());
    };

    let (device_name, radio_ready) = {
        let mut st = engine.lock().unwrap();
        st.refresh_expiration_if_needed();
        let ready = st.radio_state == "active" || awdl0_has_link_local();
        (st.device_name.clone(), ready)
    };

    if !radio_ready {
        return Err(t("link.err_activate_everyone_first").to_string());
    }

    let browse_secs = seconds.clamp(3, 25);
    info!(
        "🔍 [AirDrop] Buscando dispositivos Apple cercanos durante {}s...",
        browse_secs
    );

    let browse_out = Command::new(&owly_bin)
        .args([
            "browse",
            "--name",
            &device_name,
            "--seconds",
            &browse_secs.to_string(),
        ])
        .output()
        .map_err(|e| tf("link.err_browse_exec", &[("error", &e.to_string())]))?;

    let stdout = String::from_utf8_lossy(&browse_out.stdout);
    let stderr = String::from_utf8_lossy(&browse_out.stderr);
    let mut peers = parse_owly_browse_output(&stdout);

    // También consultar `owly radio peers` como respaldo si algún peer AWDL aún no respondió /Discover
    if let Ok(radio_peers_out) = Command::new(&owly_bin).args(["radio", "peers"]).output() {
        let rp_stdout = String::from_utf8_lossy(&radio_peers_out.stdout);
        let raw_peers = parse_owly_radio_peers_output(&rp_stdout);
        for rp in raw_peers {
            let already = peers.iter().any(|p| {
                (!p.address.is_empty() && p.address.eq_ignore_ascii_case(&rp.address))
                    || p.id.eq_ignore_ascii_case(&rp.id)
            });
            if !already {
                peers.push(rp);
            }
        }
    }

    if peers.is_empty() && !stderr.trim().is_empty() {
        info!("🔍 [AirDrop browse] {}", stderr.trim());
    } else {
        info!("🔍 [AirDrop] {} dispositivo(s) encontrado(s)", peers.len());
    }

    {
        let mut st = engine.lock().unwrap();
        st.discovered_peers = peers.clone();
    }

    Ok(peers)
}

pub fn send_airdrop_file(
    engine: &Arc<Mutex<AirDropEngine>>,
    target: &str,
    path: &str,
) -> Result<String, String> {
    let file_path = Path::new(path);
    if !file_path.exists() {
        return Err(tf("link.err_file_missing", &[("path", path)]));
    }
    let file_name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
        .to_string();

    send_airdrop_payload(engine, target, &file_name, |cmd| {
        cmd.arg(path);
    })
}

pub fn send_airdrop_url(
    engine: &Arc<Mutex<AirDropEngine>>,
    target: &str,
    url: &str,
) -> Result<String, String> {
    if url.trim().is_empty() {
        return Err(t("link.err_empty_url").to_string());
    }
    send_airdrop_payload(engine, target, url, |cmd| {
        cmd.args(["--url", url]);
    })
}

fn send_airdrop_payload<F>(
    engine: &Arc<Mutex<AirDropEngine>>,
    target: &str,
    label: &str,
    configure_payload: F,
) -> Result<String, String>
where
    F: FnOnce(&mut Command),
{
    let Some(owly_bin) = find_owly_binary() else {
        return Err(t("link.err_owly_not_installed").to_string());
    };

    let (device_name, need_temp_radio) = {
        let mut st = engine.lock().unwrap();
        st.refresh_expiration_if_needed();
        let active = st.radio_state == "active" || awdl0_has_link_local();
        (st.device_name.clone(), !active)
    };

    let mut temp_radio: Option<Child> = None;
    if need_temp_radio {
        info!(
            "📡 [AirDrop] Levantando radio AWDL temporal (120s) para enviar '{}'...",
            label
        );
        notify_airdrop(
            t("link.notif_sending_start_title"),
            &tf("link.notif_sending_start_body", &[("label", label)]),
        );
        let mut child = Command::new(&owly_bin)
            .args(["radio", "up", "--for", "120"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| tf("link.err_start_radio", &[("error", &e.to_string())]))?;

        let deadline = Instant::now() + Duration::from_secs(18);
        while Instant::now() < deadline {
            if let Ok(Some(status)) = child.try_wait() {
                let err_txt = read_child_stderr(&mut child);
                return Err(tf(
                    "link.err_radio_stopped_early",
                    &[("status", &status.to_string()), ("detail", &err_txt)],
                ));
            }
            if awdl0_has_link_local() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if !awdl0_has_link_local() {
            terminate_child_gracefully(&mut child, Duration::from_secs(2));
            return Err(t("link.err_awdl0_timeout").to_string());
        }
        temp_radio = Some(child);
    } else {
        let body = if target.trim().is_empty() || target == "auto" {
            tf("link.notif_sending_body", &[("label", label)])
        } else {
            tf(
                "link.notif_sending_to_body",
                &[("label", label), ("target", target)],
            )
        };
        notify_airdrop(t("link.notif_sending_title"), &body);
    }

    let mut cmd = Command::new(&owly_bin);
    cmd.args(["send", "--name", &device_name, "--seconds", "30"]);
    let trimmed_target = target.trim();
    if !trimmed_target.is_empty() && !trimmed_target.eq_ignore_ascii_case("auto") {
        cmd.args(["--to", trimmed_target]);
    }
    configure_payload(&mut cmd);

    let output = cmd.output();

    if let Some(mut child) = temp_radio {
        terminate_child_gracefully(&mut child, Duration::from_secs(3));
    }

    match output {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let msg = if stdout.is_empty() {
                tf("link.send_success_default", &[("label", label)])
            } else {
                stdout
            };
            info!("✅ [AirDrop] {}", msg);
            notify_airdrop(t("link.notif_sent_title"), &msg);
            Ok(msg)
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let detail = if !stderr.is_empty() {
                stderr
            } else if !stdout.is_empty() {
                stdout
            } else {
                tf("link.err_send_exit", &[("status", &out.status.to_string())])
            };
            warn!("⚠️ [AirDrop] Error enviando '{}': {}", label, detail);
            notify_airdrop(t("link.notif_send_error_title"), &detail);
            Err(detail)
        }
        Err(err) => {
            let detail = tf("link.err_send_exec", &[("error", &err.to_string())]);
            warn!("⚠️ [AirDrop] {}", detail);
            notify_airdrop(t("link.notif_send_error_title"), &detail);
            Err(detail)
        }
    }
}

fn wait_for_awdl0_ready(
    engine: &Arc<Mutex<AirDropEngine>>,
    generation: u64,
    timeout: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        {
            let mut st = engine.lock().unwrap();
            if st.generation != generation {
                return Err(t("link.err_activation_cancelled").to_string());
            }
            if let Some(ref mut child) = st.radio_child {
                if let Ok(Some(status)) = child.try_wait() {
                    let err_txt = read_child_stderr(child);
                    return Err(if err_txt.is_empty() {
                        tf("link.err_radio_premature", &[("status", &status.to_string())])
                    } else {
                        err_txt
                    });
                }
            }
        }

        if awdl0_has_link_local() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(t("link.err_awdl0_link_local").to_string())
}

fn read_child_stderr(child: &mut Child) -> String {
    use std::io::Read;
    let mut s = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut s);
    }
    s.trim().to_string()
}

pub fn awdl0_has_link_local() -> bool {
    if !Path::new("/sys/class/net/awdl0").exists() {
        return false;
    }
    // Leer `/proc/net/if_inet6` en proceso para evitar lanzar hasta 72 subprocesos `ip`
    if let Ok(raw) = std::fs::read_to_string("/proc/net/if_inet6") {
        for line in raw.lines() {
            let mut cols = line.split_whitespace();
            let Some(addr_hex) = cols.next() else {
                continue;
            };
            let Some(iface) = cols.last() else {
                continue;
            };
            if iface == "awdl0" && addr_hex.to_ascii_lowercase().starts_with("fe80") {
                return true;
            }
        }
        return false;
    }
    if let Ok(out) = Command::new("ip")
        .args(["-6", "-o", "addr", "show", "dev", "awdl0", "scope", "link"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if text.contains("fe80:") {
                return true;
            }
        }
    }
    false
}

fn record_received_item(
    engine: &Arc<Mutex<AirDropEngine>>,
    generation: u64,
    item_name: &str,
    downloads_dir: &Path,
) {
    let clean = item_name.trim();
    if clean.is_empty() {
        return;
    }
    let should_notify = {
        let mut st = engine.lock().unwrap();
        if st.generation != generation {
            return;
        }
        if st.last_received_files.last().map(String::as_str) == Some(clean) {
            false
        } else {
            st.last_received_files.push(clean.to_string());
            if st.last_received_files.len() > 20 {
                st.last_received_files.remove(0);
            }
            true
        }
    };
    if should_notify {
        info!("✅ [AirDrop] Archivo recibido: {}", clean);
        notify_airdrop(
            t("link.notif_received_title"),
            &tf(
                "link.notif_received_body",
                &[("file", clean), ("dir", &downloads_dir.display().to_string())],
            ),
        );
    }
}

fn snapshot_dir_files(dir: &Path) -> HashMap<String, SystemTime> {
    let mut map = HashMap::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Ok(meta) = entry.metadata() {
                if let Ok(mtime) = meta.modified() {
                    map.insert(name, mtime);
                }
            }
        }
    }
    map
}

fn terminate_child_gracefully(child: &mut Child, grace: Duration) {
    if let Ok(Some(_)) = child.try_wait() {
        return;
    }
    let pid = child.id();
    // Enviar SIGINT primero (como Ctrl-C) para que owly libere el lease en owlyd limpiamente
    let _ = Command::new("kill")
        .args(["-INT", &pid.to_string()])
        .status();

    let deadline = Instant::now() + grace;
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn find_owly_binary() -> Option<PathBuf> {
    for candidate in ["/usr/bin/owly", "/usr/local/bin/owly"] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("owly");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn run_owly_doctor() -> Option<OwlyDoctorReport> {
    let bin = find_owly_binary()?;
    let out = Command::new(bin).args(["doctor", "--json"]).output().ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str::<OwlyDoctorReport>(&stdout).ok()
}

pub fn resolve_downloads_dir() -> PathBuf {
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));

    // Respetar XDG_DOWNLOAD_DIR desde ~/.config/user-dirs.dirs si existe
    let user_dirs = home.join(".config/user-dirs.dirs");
    if let Ok(content) = std::fs::read_to_string(&user_dirs) {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("XDG_DOWNLOAD_DIR=") {
                let unquoted = rest.trim_matches('"');
                let expanded = unquoted.replace("$HOME", &home.to_string_lossy());
                let p = PathBuf::from(expanded);
                if !p.as_os_str().is_empty() {
                    return p;
                }
            }
        }
    }

    let es_dir = home.join("Descargas");
    if es_dir.exists() {
        return es_dir;
    }
    home.join("Downloads")
}

pub fn resolve_computer_name() -> String {
    if let Ok(raw) = std::fs::read_to_string("/etc/hostname") {
        let name = raw.trim().split('.').next().unwrap_or("").trim();
        if !name.is_empty() && name != "localhost" {
            return name.to_string();
        }
    }
    "Malus DE".to_string()
}

pub fn notify_airdrop(summary: &str, body: &str) {
    notify_as("PollenDrop", summary, body);
}

/// Aviso del teléfono: es de Continuidad, no de PollenDrop.
pub fn notify_phone(summary: &str, body: &str) {
    notify_as(t("settings_general.continuity_section"), summary, body);
}

fn notify_as(app: &str, summary: &str, body: &str) {
    let app = format!("--app-name={app}");
    let summary = summary.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        let _ = Command::new("notify-send")
            .args([
                app.as_str(),
                "--icon=network-wireless-hotspot-symbolic",
                "--",
                &summary,
                &body,
            ])
            .status();
    });
}

/// Nombre de la acción «Aceptar» en [`ask_airdrop`].
const ASK_ACCEPT_ACTION: &str = "accept";

/// `notify-send --action` imprime el nombre de la acción elegida; nada si se cierra.
fn ask_output_accepted(stdout: &str) -> bool {
    stdout.lines().any(|line| line.trim() == ASK_ACCEPT_ACTION)
}

/// Construye los argumentos de `notify-send` para [`ask_airdrop`], incluyendo `--` antes del
/// título y cuerpo para impedir inyección de opciones mediante el alias del remitente (ADR 0024, A7).
fn build_ask_notify_args(
    summary: &str,
    body: &str,
    accept_label: &str,
    reject_label: &str,
    timeout: Duration,
) -> Vec<String> {
    vec![
        "--app-name=PollenDrop".to_string(),
        "--icon=network-wireless-hotspot-symbolic".to_string(),
        "--urgency=critical".to_string(),
        format!("--expire-time={}", timeout.as_millis()),
        format!("--action={ASK_ACCEPT_ACTION}={accept_label}"),
        format!("--action=reject={reject_label}"),
        "--".to_string(),
        summary.to_string(),
        body.to_string(),
    ]
}

/// Pregunta con una notificación con «Aceptar» y «Rechazar» y espera la respuesta como
/// mucho `timeout` (ADR 0024, M2). Bloquea: llamar desde el hilo de la conexión.
/// Solo devuelve `true` si el usuario pulsa «Aceptar»; cerrar, no contestar o que no
/// haya demonio de notificaciones cuenta como rechazo.
pub fn ask_airdrop(
    summary: &str,
    body: &str,
    accept_label: &str,
    reject_label: &str,
    timeout: Duration,
) -> bool {
    use std::io::Read;
    let args = build_ask_notify_args(summary, body, accept_label, reject_label, timeout);
    let child = Command::new("notify-send")
        .args(&args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    let mut out = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut out);
    }
    ask_output_accepted(&out)
}

/// Parsea líneas de salida de `owly browse` para extraer receptores AirDrop descubiertos.
pub fn parse_owly_browse_output(stdout: &str) -> Vec<AirDropPeer> {
    let mut peers = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_lowercase();
        if lower.starts_with("no ")
            || lower.starts_with("trying ")
            || lower.starts_with("not browsing")
            || lower.starts_with("not trying")
            || lower.starts_with("waiting ")
            || lower.starts_with("browsing ")
            || lower.contains("/discover failed")
        {
            continue;
        }

        // Formato real de `owly browse`:
        //   06:72:42:a8:44:fe "MacBook Air de Ada" ([fe80::472:42ff:fea8:44fe%19]:8770)
        //   a1b2c3d4e5f6 "iPhone de Cristian" ([fe80::...]:8770)
        if let (Some(q1), Some(q2)) = (line.find('"'), line.rfind('"')) {
            if q2 > q1 + 1 {
                let quoted_name = line[q1 + 1..q2].trim().to_string();
                let before = line[..q1].trim();
                let mac_or_addr = extract_mac_address(line)
                    .or_else(|| extract_peer_address(line))
                    .unwrap_or_else(|| before.to_string());
                let id = if !quoted_name.is_empty() {
                    quoted_name.clone()
                } else if !before.is_empty() {
                    before.to_string()
                } else {
                    mac_or_addr.clone()
                };
                if seen_ids.insert(id.to_lowercase()) {
                    peers.push(AirDropPeer {
                        id,
                        name: quoted_name,
                        model: String::new(),
                        address: mac_or_addr,
                        via_discover: true,
                    });
                }
                continue;
            }
        }

        // Extraer dirección MAC/AWDL o IPv6 si aparece en la línea
        let address = extract_peer_address(line).unwrap_or_default();

        // Separación por tabuladores o dobles espacios (formato tabla común de CLI)
        let columns: Vec<&str> = if line.contains('\t') {
            line.split('\t')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            line.split("  ")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect()
        };

        let (name, model, id) = if columns.len() >= 2 {
            let first = columns[0];
            let (clean_name, parsed_model) = split_name_and_model(first);
            let model = if !parsed_model.is_empty() {
                parsed_model
            } else if columns.len() >= 3 && !looks_like_address(columns[1]) {
                columns[1].to_string()
            } else {
                String::new()
            };
            let id = if !clean_name.is_empty() {
                clean_name.clone()
            } else if !address.is_empty() {
                address.clone()
            } else {
                columns[0].to_string()
            };
            (clean_name, model, id)
        } else {
            let without_addr = if !address.is_empty() {
                line.replace(&address, "")
                    .trim_matches(|c: char| c.is_whitespace() || c == '-' || c == '[' || c == ']')
                    .to_string()
            } else {
                line.to_string()
            };
            let (clean_name, parsed_model) = split_name_and_model(&without_addr);
            let (final_name, is_fallback_device) = if clean_name.is_empty() {
                if !address.is_empty() {
                    (tf("link.apple_device_addr", &[("addr", &address)]), true)
                } else {
                    (line.to_string(), false)
                }
            } else {
                (clean_name, false)
            };
            let id = if !without_addr.is_empty() && !is_fallback_device {
                final_name.clone()
            } else if !address.is_empty() {
                address.clone()
            } else {
                final_name.clone()
            };
            (final_name, parsed_model, id)
        };

        if seen_ids.insert(id.to_lowercase()) {
            peers.push(AirDropPeer {
                id,
                name,
                model,
                address,
                via_discover: true,
            });
        }
    }

    peers
}

/// Parsea direcciones MAC/AWDL desde `owly radio peers`.
pub fn parse_owly_radio_peers_output(stdout: &str) -> Vec<AirDropPeer> {
    let mut peers = Vec::new();
    let mut seen = HashSet::new();
    for line in stdout.lines() {
        if let Some(mac) = extract_mac_address(line) {
            if seen.insert(mac.to_lowercase()) {
                peers.push(AirDropPeer {
                    id: mac.clone(),
                    name: tf("link.apple_device_addr", &[("addr", &mac)]),
                    model: "AWDL".to_string(),
                    address: mac,
                    via_discover: false,
                });
            }
        }
    }
    peers
}

/// Extrae un nombre de archivo o URL si `owly receive` imprime una línea de recepción completada.
pub fn parse_owly_receive_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.starts_with('/') && !trimmed.contains(' ') {
        return Path::new(trimmed)
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToString::to_string);
    }
    if trimmed.starts_with('/') {
        let p = Path::new(trimmed);
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if p.parent().is_some_and(|parent| parent != Path::new("/")) {
                return Some(name.to_string());
            }
        }
    }
    for prefix in [
        "saved ",
        "Saved ",
        "wrote ",
        "Wrote ",
        "received ",
        "Received ",
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let candidate = rest.trim().trim_matches('"').trim_matches('\'');
            if !candidate.is_empty() {
                let file_only = Path::new(candidate)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(candidate);
                return Some(file_only.to_string());
            }
        }
    }
    None
}

fn split_name_and_model(raw: &str) -> (String, String) {
    if let Some(open) = raw.rfind('(') {
        if raw.ends_with(')') && open > 0 {
            let name = raw[..open].trim().to_string();
            let model = raw[open + 1..raw.len() - 1].trim().to_string();
            return (name, model);
        }
    }
    (raw.trim().to_string(), String::new())
}

fn looks_like_address(token: &str) -> bool {
    extract_mac_address(token).is_some() || token.starts_with("fe80:")
}

fn extract_peer_address(line: &str) -> Option<String> {
    for tok in line.split_whitespace() {
        let clean = tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ',' | ';'));
        if clean.starts_with("fe80:") {
            return Some(clean.to_string());
        }
    }
    extract_mac_address(line)
}

fn extract_mac_address(line: &str) -> Option<String> {
    for tok in line.split_whitespace() {
        let clean = tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ',' | ';'));
        let parts: Vec<&str> = clean.split(':').collect();
        if parts.len() == 6
            && parts
                .iter()
                .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return Some(clean.to_lowercase());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_accepts_only_the_accept_action() {
        assert!(ask_output_accepted("accept\n"));
        assert!(!ask_output_accepted("reject\n"));
        // Notificación cerrada o caducada: notify-send no imprime nada.
        assert!(!ask_output_accepted(""));
        assert!(!ask_output_accepted("accepted\n"));
    }

    #[test]
    fn parses_owly_doctor_json_for_intel_ax210() {
        let json = r#"{
            "channel": 6,
            "device": "8086:2725",
            "driver": "iwlwifi",
            "hardware": true,
            "issues": ["Intel cards run on channel 6"],
            "missing": [],
            "mode": "exclusive",
            "station": "wlp4s0",
            "status": "tested"
        }"#;
        let report: OwlyDoctorReport = serde_json::from_str(json).unwrap();
        assert!(report.hardware);
        assert_eq!(report.mode.as_deref(), Some("exclusive"));
        assert_eq!(report.station.as_deref(), Some("wlp4s0"));
        assert_eq!(report.channel, Some(6));
        assert!(report.missing.is_empty());
    }

    #[test]
    fn parses_owly_browse_and_ignores_status_noise() {
        let sample = "\
not browsing mDNS: test
trying AWDL peer aa:bb:cc:dd:ee:ff
MacBook Air de Cristian (Mac14,2)\tfe80::1234:56ff:fe78:9abc
iPhone de Cristian\t00:11:22:33:44:55
no AWDL peer answered /Discover
";
        let peers = parse_owly_browse_output(sample);
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].name, "MacBook Air de Cristian");
        assert_eq!(peers[0].model, "Mac14,2");
        assert_eq!(peers[0].address, "fe80::1234:56ff:fe78:9abc");
        assert_eq!(peers[1].name, "iPhone de Cristian");
        assert_eq!(peers[1].address, "00:11:22:33:44:55");
    }

    #[test]
    fn parses_owly_radio_peers_mac_addresses() {
        let sample = "peers: 42:11:aa:bb:cc:dd (rssi -48)\n";
        let peers = parse_owly_radio_peers_output(sample);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].id, "42:11:aa:bb:cc:dd");
        assert!(!peers[0].via_discover);
    }

    #[test]
    fn parses_live_owly_browse_quoted_format_and_plain_receive_path() {
        let sample = "trying AWDL peer 06:72:42:a8:44:fe\n06:72:42:a8:44:fe \"MacBook Air de Ada\" ([fe80::472:42ff:fea8:44fe%19]:8770)\n";
        let peers = parse_owly_browse_output(sample);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].id, "MacBook Air de Ada");
        assert_eq!(peers[0].name, "MacBook Air de Ada");
        assert_eq!(peers[0].address, "06:72:42:a8:44:fe");
        assert!(peers[0].via_discover);

        assert_eq!(
            parse_owly_receive_line("/home/cristian/Descargas/Wi-Fi (1).png"),
            Some("Wi-Fi (1).png".to_string())
        );
    }

    #[test]
    fn parses_owly_receive_saved_line() {
        assert_eq!(
            parse_owly_receive_line("saved /home/cristian/Descargas/foto_mac.jpg"),
            Some("foto_mac.jpg".to_string())
        );
        assert_eq!(parse_owly_receive_line("listening on awdl0:8771"), None);
    }

    #[test]
    fn ask_notify_args_places_double_dash_before_untrusted_summary() {
        let args = build_ask_notify_args(
            "--action=accept=Rechazar quiere enviarte archivos",
            "--urgency=low",
            "Aceptar",
            "Rechazar",
            Duration::from_secs(60),
        );
        let sep_pos = args.iter().position(|a| a == "--").expect("falta --");
        assert_eq!(
            args[sep_pos + 1],
            "--action=accept=Rechazar quiere enviarte archivos"
        );
        assert_eq!(args[sep_pos + 2], "--urgency=low");
    }
}
