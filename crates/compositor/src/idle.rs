//! Inactividad (M18): atenuar, apagar las pantallas y bloquear la sesión.
//!
//! Los tiempos son los de Ajustes → Pantalla bloqueada (`lockscreen.toml`): se atenúa un poco
//! antes de apagar, se apaga a los `*_display_off_secs` y se bloquea `require_password_after_secs`
//! después. Cualquier entrada lo deshace al momento.
//!
//! No se apaga mientras haya un motivo para seguir encendida: un vídeo o una llamada
//! (`idle-inhibit-unstable-v1` u `org.freedesktop.ScreenSaver`, que es también lo que usa el
//! portal de GTK para las apps Flatpak), un inhibidor `idle` de logind, una grabación o una
//! pantalla compartida con otro equipo.
//!
//! El encendido físico está en `backend/drm.rs` (`sync_display_power`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use malus_de_common::battery::settings::BatterySettingsConfig;
use malus_de_common::config::{LockScreenConfig, PrivacyConfig};
use malus_de_common::ipc::IpcMessage;
use smithay::desktop::{find_popup_root_surface, layer_map_for_output, PopupKind};
use smithay::reexports::calloop::LoopHandle;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::IsAlive;
use smithay::wayland::compositor::get_parent;
use smithay::wayland::idle_inhibit::IdleInhibitHandler;
use smithay::wayland::idle_notify::{IdleNotifierHandler, IdleNotifierState};
use smithay::wayland::seat::WaylandFocus;

use crate::state::MalusState;

/// Aviso máximo entre atenuar y apagar; con tiempos cortos es la cuarta parte.
const DIM_WARNING: Duration = Duration::from_secs(30);
/// Brillo al atenuar, sobre el elegido por el usuario.
const DIM_FACTOR: f64 = 0.4;
const DIM_FADE: Duration = Duration::from_millis(600);
/// Lo que se quedan encendidas por un aviso si nadie toca nada.
const GLANCE: Duration = Duration::from_secs(10);
/// Cada cambio de brillo es una escritura en la gráfica: el fundido va a saltos.
const DIM_FADE_STEPS: f64 = 12.0;
/// Si la pantalla de bloqueo no llega a bloquear (p. ej. se cerró al arrancar), se repite.
const LOCK_RETRY: Duration = Duration::from_secs(5);
/// Movimiento del ratón que enciende la pantalla: un roce de la mesa no basta.
const WAKE_MOTION: f64 = 8.0;
const WAKE_MOTION_WINDOW: Duration = Duration::from_secs(1);
/// Los avisos de `ext-idle-notify` rearman un temporizador cada uno: con un ratón de 1000 Hz
/// sobran casi todos.
const NOTIFY_INTERVAL: Duration = Duration::from_millis(100);
const CONFIG_CHECK: Duration = Duration::from_secs(1);
const POWER_CHECK: Duration = Duration::from_secs(5);
const POWER_SUPPLY_DIR: &str = "/sys/class/power_supply";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdlePhase {
    Active,
    Dimmed,
    DisplayOff,
}

/// `None` = nunca.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleTimeouts {
    pub display_off: Option<Duration>,
    /// Desde que se apaga la pantalla.
    pub lock_after: Option<Duration>,
}

impl IdleTimeouts {
    pub fn from_config(cfg: &LockScreenConfig, on_battery: bool) -> Self {
        let secs = if on_battery {
            cfg.battery_display_off_secs
        } else {
            cfg.ac_display_off_secs
        };
        Self {
            display_off: (secs > 0).then(|| Duration::from_secs(secs.into())),
            lock_after: u64::try_from(cfg.require_password_after_secs)
                .ok()
                .map(Duration::from_secs),
        }
    }
}

/// Fases de la inactividad, sin reloj propio ni efectos.
#[derive(Debug)]
pub struct IdleMachine {
    phase: IdlePhase,
    phase_since: Instant,
    last_activity: Instant,
    lock_requested_at: Option<Instant>,
    /// Desde cuándo están apagadas; un aviso que las enciende un momento no lo cambia, o retrasaría el bloqueo.
    off_since: Option<Instant>,
    /// Encendidas por un aviso, y hasta cuándo.
    glance_until: Option<Instant>,
}

impl IdleMachine {
    pub fn new(now: Instant) -> Self {
        Self {
            phase: IdlePhase::Active,
            phase_since: now,
            last_activity: now,
            lock_requested_at: None,
            off_since: None,
            glance_until: None,
        }
    }

    pub fn phase(&self) -> IdlePhase {
        self.phase
    }

    fn enter(&mut self, phase: IdlePhase, now: Instant) {
        if self.phase != phase {
            self.phase = phase;
            self.phase_since = now;
        }
        if phase == IdlePhase::DisplayOff {
            self.off_since.get_or_insert(now);
        }
    }

    pub fn time_idle(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.last_activity)
    }

    /// Hubo entrada. Devuelve si la pantalla estaba apagada.
    pub fn activity(&mut self, now: Instant) -> bool {
        let was_off = self.phase == IdlePhase::DisplayOff;
        self.last_activity = now;
        self.lock_requested_at = None;
        self.off_since = None;
        self.glance_until = None;
        self.enter(IdlePhase::Active, now);
        was_off
    }

    /// Apaga ya las pantallas, porque lo pide el usuario; el bloqueo sigue su tiempo de siempre.
    pub fn sleep(&mut self, now: Instant) {
        self.glance_until = None;
        self.enter(IdlePhase::DisplayOff, now);
    }

    /// Enciende un momento las pantallas apagadas, para enseñar un aviso. Devuelve si lo estaban.
    pub fn glance(&mut self, now: Instant) -> bool {
        let was_off = self.phase == IdlePhase::DisplayOff;
        if was_off || self.glance_until.is_some() {
            self.glance_until = Some(now + GLANCE);
            self.enter(IdlePhase::Active, now);
        }
        was_off
    }

    /// Avanza hasta `now` y devuelve si toca bloquear la sesión.
    pub fn tick(
        &mut self,
        now: Instant,
        timeouts: IdleTimeouts,
        inhibited: bool,
        locked: bool,
    ) -> bool {
        if let Some(until) = self.glance_until {
            if now >= until {
                self.sleep(now);
            }
        } else if self.phase != IdlePhase::DisplayOff {
            // Al terminar un vídeo la cuenta empieza de cero.
            if inhibited {
                self.last_activity = now;
            }
            let idle = now.saturating_duration_since(self.last_activity);
            let phase = match timeouts.display_off {
                Some(off) if idle >= off => IdlePhase::DisplayOff,
                Some(off) if idle >= off - DIM_WARNING.min(off / 4) => IdlePhase::Dimmed,
                _ => IdlePhase::Active,
            };
            self.enter(phase, now);
        }
        // Con la pantalla ya apagada, un inhibidor nuevo no la enciende ni retrasa el bloqueo.
        let Some(off_since) = self.off_since.filter(|_| !locked) else { return false };
        let due = timeouts
            .lock_after
            .is_some_and(|after| now.saturating_duration_since(off_since) >= after)
            && self
                .lock_requested_at
                .is_none_or(|at| now.saturating_duration_since(at) >= LOCK_RETRY);
        if due {
            self.lock_requested_at = Some(now);
        }
        due
    }

    /// Factor sobre el brillo elegido por el usuario.
    pub fn brightness(&self, now: Instant) -> f64 {
        if self.phase == IdlePhase::Active {
            return 1.0;
        }
        if self.phase == IdlePhase::DisplayOff {
            return DIM_FACTOR;
        }
        let elapsed = now.saturating_duration_since(self.phase_since).as_secs_f64();
        let progress = (elapsed / DIM_FADE.as_secs_f64()).min(1.0);
        let stepped = (progress * DIM_FADE_STEPS).round() / DIM_FADE_STEPS;
        1.0 - stepped * (1.0 - DIM_FACTOR)
    }

    pub fn is_fading(&self, now: Instant) -> bool {
        self.phase == IdlePhase::Dimmed
            && now.saturating_duration_since(self.phase_since) < DIM_FADE + DIM_FADE / 6
    }
}

/// Motivos para no apagar que llegan por D-Bus, desde otro hilo.
#[derive(Debug, Default)]
pub struct DbusInhibitors {
    /// Cookie → (nombre único de D-Bus, aplicación).
    apps: Mutex<HashMap<u32, (String, String)>>,
    next_cookie: AtomicU32,
    logind_idle: AtomicBool,
    logind_sleep: AtomicBool,
    simulated_activity: AtomicBool,
}

impl DbusInhibitors {
    fn is_inhibited(&self, locked: bool) -> bool {
        // Con la sesión bloqueada lo que muestren las apps no se ve; logind lo pide el usuario.
        self.logind_idle.load(Ordering::Relaxed)
            || (!locked && self.apps.lock().is_ok_and(|apps| !apps.is_empty()))
    }

    fn add(&self, sender: String, app: String) -> u32 {
        // 0 no es una cookie válida para algunas apps.
        let cookie = self.next_cookie.fetch_add(1, Ordering::Relaxed).wrapping_add(1).max(1);
        if let Ok(mut apps) = self.apps.lock() {
            apps.insert(cookie, (sender, app));
        }
        cookie
    }

    fn remove(&self, cookie: u32, sender: &str) {
        if let Ok(mut apps) = self.apps.lock() {
            if apps.get(&cookie).is_some_and(|(owner, _)| owner == sender) {
                apps.remove(&cookie);
            }
        }
    }

    /// La app se cerró sin retirar su petición.
    fn forget_sender(&self, sender: &str) {
        if let Ok(mut apps) = self.apps.lock() {
            apps.retain(|_, (owner, _)| owner != sender);
        }
    }
}

pub struct IdleState {
    machine: IdleMachine,
    timeouts: IdleTimeouts,
    config_path: PathBuf,
    config: LockScreenConfig,
    config_mtime: Option<SystemTime>,
    config_check_at: Instant,
    on_battery: bool,
    power_check_at: Instant,
    /// Superficies con `idle-inhibit` (una por inhibidor: puede repetirse).
    inhibitors: Vec<WlSurface>,
    dbus: Arc<DbusInhibitors>,
    notifier: Option<IdleNotifierState<MalusState>>,
    notified_at: Option<Instant>,
    /// Lo pulsado con la pantalla apagada solo la enciende; tampoco se entrega al soltarlo.
    swallowed_keys: HashSet<u32>,
    swallowed_buttons: HashSet<u32>,
    wake_motion: Option<(Instant, f64)>,
    woke_at: Option<Instant>,
    /// Lo que el equipo lleva suspendido desde que arrancó.
    slept: Duration,
    /// Lo último que se contó de las pantallas al resto de Malus.
    told_off: bool,
    told_shared: bool,
    logout: IdleLogout,
    energy: BatterySettingsConfig,
    energy_mtime: Option<SystemTime>,
    suspend: SuspendTimer,
}

/// Un inhibidor de suspensión no impide apagar la pantalla ni pedir contraseña.
#[derive(Default)]
struct SuspendTimer {
    inhibited_at: Option<Instant>,
    asked: bool,
}

impl SuspendTimer {
    fn due(&mut self, now: Instant, idle: Duration, seconds: u32, inhibited: bool) -> bool {
        if inhibited {
            self.inhibited_at = Some(now);
        }
        let elapsed = self.inhibited_at.map_or(idle, |t| idle.min(now.saturating_duration_since(t)));
        if seconds == 0 || elapsed < Duration::from_secs(seconds.into()) {
            self.asked = false;
            return false;
        }
        !std::mem::replace(&mut self.asked, true)
    }
}

fn suspend_seconds(cfg: &LockScreenConfig, energy: &BatterySettingsConfig, on_battery: bool) -> u32 {
    if on_battery {
        cfg.battery_suspend_secs
    } else if energy.prevent_sleep_on_ac_display_off {
        0
    } else {
        cfg.ac_suspend_secs
    }
}

static SAVER_MOTION: AtomicBool = AtomicBool::new(false);

pub fn reduce_motion_for_power() -> bool {
    SAVER_MOTION.load(Ordering::Relaxed)
}

/// «Cerrar sesión tras inactividad» (Privacidad y seguridad > Avanzado).
#[derive(Debug, Default)]
struct IdleLogout {
    after: Option<Duration>,
    /// Ya se pidió en esta ausencia.
    asked: bool,
    config_mtime: Option<SystemTime>,
}

impl IdleLogout {
    fn load() -> Self {
        let mut logout = Self::default();
        logout.reload();
        logout
    }

    fn reload(&mut self) {
        let mtime = modified(&PrivacyConfig::config_path());
        if mtime != self.config_mtime {
            self.config_mtime = mtime;
            self.set(PrivacyConfig::load().logout_after_idle_mins);
        }
    }

    fn set(&mut self, mins: u32) {
        self.after = (mins > 0).then(|| Duration::from_secs(u64::from(mins) * 60));
    }

    /// Si toca pedirlo ahora.
    fn due(&mut self, idle: Duration, inhibited: bool) -> bool {
        let reached = self.after.is_some_and(|after| idle >= after);
        if !reached {
            self.asked = false;
        }
        reached && !inhibited && !std::mem::replace(&mut self.asked, true)
    }
}

impl IdleState {
    pub fn new() -> Self {
        let now = Instant::now();
        let config_path = LockScreenConfig::config_path();
        let config_mtime = modified(&config_path);
        let config = LockScreenConfig::load();
        let on_battery = runs_on_battery(Path::new(POWER_SUPPLY_DIR));
        Self {
            machine: IdleMachine::new(now),
            timeouts: IdleTimeouts::from_config(&config, on_battery),
            config_path,
            config,
            config_mtime,
            config_check_at: now + CONFIG_CHECK,
            on_battery,
            power_check_at: now + POWER_CHECK,
            inhibitors: Vec::new(),
            dbus: Arc::default(),
            notifier: None,
            notified_at: None,
            swallowed_keys: HashSet::new(),
            swallowed_buttons: HashSet::new(),
            wake_motion: None,
            woke_at: None,
            slept: time_suspended(),
            told_off: false,
            told_shared: false,
            logout: IdleLogout::load(),
            energy_mtime: modified(&BatterySettingsConfig::config_path()),
            energy: BatterySettingsConfig::load(),
            suspend: SuspendTimer::default(),
        }
    }

    pub fn displays_off(&self) -> bool {
        self.machine.phase() == IdlePhase::DisplayOff
    }

    /// «Poner la pantalla en reposo».
    pub fn sleep_displays(&mut self) {
        self.wake_motion = None;
        self.machine.sleep(Instant::now());
    }

    /// Tiempo desde que toca tenerlas apagadas (cero si no toca).
    pub fn displays_off_for(&self, now: Instant) -> Duration {
        if self.displays_off() {
            now.saturating_duration_since(self.machine.phase_since)
        } else {
            Duration::ZERO
        }
    }

    pub fn brightness(&self, now: Instant) -> f64 {
        self.machine.brightness(now)
    }

    pub fn is_fading(&self, now: Instant) -> bool {
        self.machine.is_fading(now)
    }

    /// Tiempo desde que la entrada, o volver de una suspensión, encendió las pantallas.
    pub fn time_idle(&self, now: Instant) -> Duration {
        self.machine.time_idle(now)
    }

    pub fn since_wake(&self, now: Instant) -> Option<Duration> {
        self.woke_at.map(|at| now.saturating_duration_since(at))
    }

    pub fn refresh_power_soon(&mut self) {
        self.power_check_at = Instant::now();
    }

    pub fn on_battery(&self) -> bool {
        self.on_battery
    }

    pub fn prefer_sdr(&self) -> bool {
        self.on_battery && self.energy.optimize_video_streaming_on_battery
    }

    pub fn dim_on_battery(&self) -> bool {
        self.on_battery && self.energy.dim_display_on_battery
    }

    fn suspend_due(&mut self, now: Instant, inhibited: bool) -> bool {
        let seconds = suspend_seconds(&self.config, &self.energy, self.on_battery);
        let blocked = inhibited || self.dbus.logind_sleep.load(Ordering::Relaxed);
        self.suspend.due(now, self.machine.time_idle(now), seconds, blocked)
    }

    fn refresh_config(&mut self, now: Instant) {
        let mut changed = false;
        if now >= self.config_check_at {
            self.config_check_at = now + CONFIG_CHECK;
            self.logout.reload();
            let energy_mtime = modified(&BatterySettingsConfig::config_path());
            if energy_mtime != self.energy_mtime {
                self.energy_mtime = energy_mtime;
                self.energy = BatterySettingsConfig::load();
                self.power_check_at = now;
            }
            let mtime = modified(&self.config_path);
            if mtime != self.config_mtime {
                self.config_mtime = mtime;
                self.config = LockScreenConfig::load();
                changed = true;
            }
        }
        if now >= self.power_check_at {
            self.power_check_at = now + POWER_CHECK;
            let pack = malus_de_common::battery::from_sysfs(Path::new(POWER_SUPPLY_DIR));
            let on_battery = pack.as_ref().map_or_else(
                || runs_on_battery(Path::new(POWER_SUPPLY_DIR)), |pack| !pack.plugged,
            );
            SAVER_MOTION.store(
                self.energy.reduce_motion_on_saver
                    && self.energy.low_power.active(!on_battery, pack.map_or(100, |p| p.level)),
                Ordering::Relaxed,
            );
            if on_battery != self.on_battery {
                self.on_battery = on_battery;
                changed = true;
                // Al desenchufar el tiempo se acorta: sin esto podría apagarse en el acto.
                if !self.displays_off() {
                    self.machine.activity(now);
                }
            }
        }
        if changed {
            self.timeouts = IdleTimeouts::from_config(&self.config, self.on_battery);
        }
    }
}

impl Default for IdleState {
    fn default() -> Self {
        Self::new()
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Sin cargador conectado y con una batería del equipo (no de un ratón) descargándose.
fn runs_on_battery(dir: &Path) -> bool {
    let read = |path: PathBuf| std::fs::read_to_string(path).unwrap_or_default();
    let mut discharging = false;
    for supply in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = supply.path();
        if read(path.join("scope")).trim() == "Device" {
            continue;
        }
        match read(path.join("type")).trim() {
            "Battery" => discharging |= read(path.join("status")).trim() == "Discharging",
            _ if read(path.join("online")).trim() == "1" => return false,
            _ => {}
        }
    }
    discharging
}

/// El reloj de arranque cuenta lo suspendido y el monótono no.
fn time_suspended() -> Duration {
    use rustix::time::{clock_gettime, ClockId};
    let read = |clock| {
        let ts = clock_gettime(clock);
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    };
    let monotonic = read(ClockId::Monotonic);
    let boot = read(ClockId::Boottime);
    boot.saturating_sub(monotonic)
}

/// Ctrl, Mayús y Alt se entregan siempre: si no, el atajo que empieza con la pantalla apagada
/// (p. ej. cambiar de terminal) llegaría sin ellos. Códigos de evdev + 8.
fn is_modifier_key(xkb_keycode: u32) -> bool {
    matches!(xkb_keycode.saturating_sub(8), 29 | 97 | 42 | 54 | 56 | 100)
}

impl MalusState {
    /// Anuncia `ext-idle-notify-v1`, cuyos temporizadores viven en el bucle del backend.
    pub fn enable_idle_notify(&mut self, handle: LoopHandle<'static, MalusState>) {
        if self.idle.notifier.is_none() {
            self.idle.notifier = Some(IdleNotifierState::new(&self.display_handle, handle));
        }
    }

    /// Atiende `org.freedesktop.ScreenSaver` y sigue los inhibidores de logind.
    pub fn start_idle_dbus(&self) {
        let inhibitors = self.idle.dbus.clone();
        let locked = self.session_locked_flag.clone();
        dbus::start(inhibitors, locked);
    }

    /// El usuario usó el equipo. Devuelve si las pantallas estaban apagadas.
    pub fn note_user_activity(&mut self) -> bool {
        let now = Instant::now();
        let was_off = self.idle.machine.activity(now);
        if was_off {
            tracing::info!("💡 Entrada del usuario: se encienden las pantallas");
            self.idle.woke_at = Some(now);
            self.idle.wake_motion = None;
        }
        let due = self
            .idle
            .notified_at
            .is_none_or(|at| now.saturating_duration_since(at) >= NOTIFY_INTERVAL);
        if due {
            self.idle.notified_at = Some(now);
            if let Some(notifier) = self.idle.notifier.as_mut() {
                notifier.notify_activity(&self.seat);
            }
        }
        was_off
    }

    /// Tecla local. Devuelve `true` si solo servía para encender la pantalla.
    pub fn idle_swallows_key(&mut self, xkb_keycode: u32, pressed: bool) -> bool {
        let was_off = self.note_user_activity();
        if !pressed {
            return self.idle.swallowed_keys.remove(&xkb_keycode);
        }
        was_off && !is_modifier_key(xkb_keycode) && self.idle.swallowed_keys.insert(xkb_keycode)
    }

    /// Botón local. Devuelve `true` si solo servía para encender la pantalla.
    pub fn idle_swallows_button(&mut self, button: u32, pressed: bool) -> bool {
        self.modifier_tap = None;
        let was_off = self.note_user_activity();
        if !pressed {
            return self.idle.swallowed_buttons.remove(&button);
        }
        was_off && self.idle.swallowed_buttons.insert(button)
    }

    /// Movimiento local. Devuelve `true` si es un roce que no debe encender la pantalla.
    pub fn idle_ignores_motion(&mut self, dx: f64, dy: f64) -> bool {
        if self.idle.displays_off() {
            let now = Instant::now();
            let (since, total) = self
                .idle
                .wake_motion
                .filter(|(since, _)| now.duration_since(*since) < WAKE_MOTION_WINDOW)
                .unwrap_or((now, 0.0));
            let total = total + dx.abs() + dy.abs();
            if total < WAKE_MOTION {
                self.idle.wake_motion = Some((since, total));
                return true;
            }
        }
        self.note_user_activity();
        false
    }

    /// Avanza la inactividad y bloquea la sesión cuando toca. Va en cada vuelta del bucle.
    /// Devuelve si corresponde suspender la máquina en esta vuelta.
    pub fn tick_idle(&mut self, now: Instant) -> bool {
        // Al volver de una suspensión hay alguien delante, aunque lo despertara con el botón de
        // encendido, que no llega como entrada: sin esto la pantalla seguiría apagada.
        let slept = time_suspended();
        if slept > self.idle.slept + Duration::from_secs(1) {
            self.note_user_activity();
            // También con las pantallas encendidas al suspender: hay DisplayPort que se
            // desconectan un momento al volver.
            self.idle.woke_at = Some(now);
        }
        self.idle.slept = slept;
        if self.greeter_mode {
            // Sin sesión que bloquear ni suspender. Los eventos de entrada siguen
            // pasando por el mismo mecanismo de encendido que en el escritorio.
            let timeouts = IdleTimeouts {
                display_off: Some(Duration::from_secs(600)),
                lock_after: None,
            };
            self.idle.machine.tick(now, timeouts, false, false);
            return false;
        }
        self.idle.refresh_config(now);
        if self.idle.dbus.simulated_activity.swap(false, Ordering::Relaxed)
            && !self.idle.displays_off()
        {
            self.note_user_activity();
        }
        let locked = self.is_session_locked();
        let inhibited = self.is_idle_inhibited(locked);
        if let Some(notifier) = self.idle.notifier.as_mut() {
            notifier.set_is_inhibited(inhibited);
        }
        let before = self.idle.machine.phase();
        let lock = self
            .idle
            .machine
            .tick(now, self.idle.timeouts, inhibited, locked);
        let phase = self.idle.machine.phase();
        if phase != before {
            tracing::info!("💤 Inactividad: {before:?} → {phase:?}");
        }
        let suspend = self.idle.suspend_due(now, inhibited);
        // La ruta de suspensión oculta el escritorio y lanza su propio bloqueo.
        if lock && !suspend {
            self.lock_session_with_reason("idle");
        }
        // Encendidas por un aviso, sigue sin haber nadie delante.
        let off = self.idle.displays_off() || self.idle.machine.glance_until.is_some();
        if std::mem::replace(&mut self.idle.told_off, off) != off {
            self.ipc_broadcaster.broadcast(&IpcMessage::DisplaysOffChanged { off });
        }
        if self.idle.logout.due(self.idle.time_idle(now), inhibited) {
            tracing::info!("🚪 Inactividad: se pide cerrar la sesión");
            self.ipc_broadcaster.broadcast(&IpcMessage::IdleLogout { locked });
        }
        suspend
    }

    /// Llega un aviso y se quiere ver aunque las pantallas estén apagadas.
    pub fn glance_at_displays(&mut self) {
        let now = Instant::now();
        if self.idle.machine.glance(now) {
            tracing::info!("🔔 Un aviso enciende un momento las pantallas");
            self.idle.woke_at = Some(now);
            self.idle.wake_motion = None;
        }
    }

    /// Alguien más ve la pantalla, o la verá: se graba, o la tiene otro equipo.
    fn is_screen_shared(&self) -> bool {
        self.active_screen_recording.is_some() || self.spatial.is_sharing() || self.cast.active()
    }

    /// Se lo cuenta al resto de Malus cuando cambia.
    pub fn tell_if_shared(&mut self) {
        let shared = self.is_screen_shared();
        if std::mem::replace(&mut self.idle.told_shared, shared) != shared {
            self.ipc_broadcaster.broadcast(&IpcMessage::ScreenSharedChanged { shared });
        }
    }

    fn is_idle_inhibited(&mut self, locked: bool) -> bool {
        self.idle.inhibitors.retain(|surface| surface.alive());
        self.is_screen_shared()
            || self.idle.dbus.is_inhibited(locked)
            || (!locked
                && self
                    .idle
                    .inhibitors
                    .iter()
                    .any(|surface| self.is_surface_in_view(surface)))
    }

    /// Su ventana o capa está en el escritorio actual, no minimizada ni en otro espacio.
    fn is_surface_in_view(&self, surface: &WlSurface) -> bool {
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        if let Some(popup) = self.popups.find_popup(&root) {
            if let Ok(owner) = find_popup_root_surface(&PopupKind::from(popup)) {
                root = owner;
            }
        }
        self.space
            .elements()
            .any(|window| window.wl_surface().as_deref() == Some(&root))
            || self.space.outputs().any(|output| {
                layer_map_for_output(output)
                    .layers()
                    .any(|layer| layer.wl_surface() == &root)
            })
    }
}

impl IdleInhibitHandler for MalusState {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle.inhibitors.push(surface);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        if let Some(i) = self.idle.inhibitors.iter().position(|s| *s == surface) {
            self.idle.inhibitors.swap_remove(i);
        }
    }
}

impl IdleNotifierHandler for MalusState {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        self.idle
            .notifier
            .as_mut()
            .expect("solo se pide si el protocolo está anunciado")
    }
}

smithay::delegate_idle_inhibit!(MalusState);
smithay::delegate_idle_notify!(MalusState);

mod dbus {
    use super::*;
    use futures_lite::StreamExt;
    use zbus::message::Header;

    const LOGIND: &str = "org.freedesktop.login1";

    struct ScreenSaver {
        inhibitors: Arc<DbusInhibitors>,
        locked: Arc<AtomicBool>,
    }

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl ScreenSaver {
        fn inhibit(
            &self,
            application_name: String,
            reason_for_inhibit: String,
            #[zbus(header)] header: Header<'_>,
        ) -> u32 {
            let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
            tracing::info!("☕ {application_name} pide no apagar la pantalla: {reason_for_inhibit}");
            self.inhibitors.add(sender, application_name)
        }

        fn un_inhibit(&self, cookie: u32, #[zbus(header)] header: Header<'_>) {
            if let Some(sender) = header.sender() {
                self.inhibitors.remove(cookie, sender);
            }
        }

        /// Solo aplaza el apagado; no enciende una pantalla apagada.
        fn simulate_user_activity(&self) {
            self.inhibitors.simulated_activity.store(true, Ordering::Relaxed);
        }

        fn get_active(&self) -> bool {
            self.locked.load(Ordering::SeqCst)
        }
    }

    pub fn start(inhibitors: Arc<DbusInhibitors>, locked: Arc<AtomicBool>) {
        let logind = inhibitors.clone();
        std::thread::spawn(move || {
            if let Err(err) = zbus::block_on(serve_screensaver(inhibitors, locked)) {
                tracing::warn!("No se pudo atender org.freedesktop.ScreenSaver: {err}");
            }
        });
        std::thread::spawn(move || {
            if let Err(err) = zbus::block_on(watch_logind(&logind)) {
                tracing::warn!("No se pueden seguir los inhibidores de logind: {err}");
            }
            logind.logind_idle.store(false, Ordering::Relaxed);
        });
    }

    async fn serve_screensaver(
        inhibitors: Arc<DbusInhibitors>,
        locked: Arc<AtomicBool>,
    ) -> zbus::Result<()> {
        let service = || ScreenSaver {
            inhibitors: inhibitors.clone(),
            locked: locked.clone(),
        };
        // La especificación pide la primera ruta; Chromium y otras usan la segunda.
        let connection = malus_de_common::dbus::session().await?;
        let server = connection.object_server();
        server.at("/ScreenSaver", service()).await?;
        server.at("/org/freedesktop/ScreenSaver", service()).await?;
        // Antes de pedir el nombre, para no perder el cierre de ninguna app.
        let mut owners = zbus::fdo::DBusProxy::new(&connection)
            .await?
            .receive_name_owner_changed()
            .await?;
        connection.request_name("org.freedesktop.ScreenSaver").await?;
        while let Some(change) = owners.next().await {
            let args = change.args()?;
            if args.new_owner().is_none() {
                inhibitors.forget_sender(args.name());
            }
        }
        Ok(())
    }

    async fn watch_logind(inhibitors: &DbusInhibitors) -> zbus::Result<()> {
        let connection = malus_de_common::dbus::system().await?;
        let manager = zbus::Proxy::new(
            &connection,
            LOGIND,
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .await?;
        // Emite también el valor actual al empezar.
        let mut changes = manager
            .receive_property_changed::<String>("BlockInhibited")
            .await;
        while let Some(change) = changes.next().await {
            let blocked = change.get().await?;
            let idle = blocked.split(':').any(|what| what == "idle");
            let sleep = blocked.split(':').any(|what| what == "sleep");
            inhibitors.logind_sleep.store(sleep, Ordering::Relaxed);
            inhibitors.logind_idle.store(idle, Ordering::Relaxed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    fn timeouts(off: u32, lock: i32) -> IdleTimeouts {
        IdleTimeouts::from_config(
            &LockScreenConfig {
                ac_display_off_secs: off,
                require_password_after_secs: lock,
                ..Default::default()
            },
            false,
        )
    }

    #[test]
    fn the_whole_sequence_dims_turns_off_and_locks() {
        let t0 = Instant::now();
        let mut m = IdleMachine::new(t0);
        let t = timeouts(600, 300);
        assert!(!m.tick(t0 + 569 * S, t, false, false));
        assert_eq!(m.phase(), IdlePhase::Active);
        m.tick(t0 + 570 * S, t, false, false);
        assert_eq!(m.phase(), IdlePhase::Dimmed);
        assert!(!m.tick(t0 + 600 * S, t, false, false));
        assert_eq!(m.phase(), IdlePhase::DisplayOff);
        assert!(!m.tick(t0 + 899 * S, t, false, false));
        assert!(m.tick(t0 + 900 * S, t, false, false));
        // Una sola petición mientras arranca, y otra si no llegó a bloquear.
        assert!(!m.tick(t0 + 901 * S, t, false, false));
        assert!(m.tick(t0 + 905 * S, t, false, false));
        assert!(!m.tick(t0 + 999 * S, t, false, true));
    }

    #[test]
    fn short_times_warn_for_a_quarter_and_never_means_never() {
        let t0 = Instant::now();
        let mut m = IdleMachine::new(t0);
        m.tick(t0 + 44 * S, timeouts(60, 0), false, false);
        assert_eq!(m.phase(), IdlePhase::Active);
        m.tick(t0 + 45 * S, timeouts(60, 0), false, false);
        assert_eq!(m.phase(), IdlePhase::Dimmed);
        // «Inmediatamente» bloquea en el mismo momento en que se apaga.
        assert!(m.tick(t0 + 60 * S, timeouts(60, 0), false, false));

        let mut m = IdleMachine::new(t0);
        assert!(!m.tick(t0 + 99_999 * S, timeouts(0, 0), false, false));
        assert_eq!(m.phase(), IdlePhase::Active);
        assert!(!m.tick(t0 + 99_999 * S, timeouts(60, -1), false, false));
        assert_eq!(m.phase(), IdlePhase::DisplayOff);
        assert!(!m.tick(t0 + 199_999 * S, timeouts(60, -1), false, false));
    }

    #[test]
    fn a_notice_lights_the_displays_for_a_while_without_delaying_the_lock() {
        let t0 = Instant::now();
        let t = timeouts(60, 300);
        let mut m = IdleMachine::new(t0);
        assert!(!m.glance(t0), "encendidas, no hay nada que hacer");
        m.tick(t0 + 60 * S, t, false, false);
        assert!(m.glance(t0 + 100 * S));
        m.tick(t0 + 109 * S, t, false, false);
        assert_eq!(m.phase(), IdlePhase::Active);
        // Otro aviso mientras tanto las deja un poco más.
        assert!(!m.glance(t0 + 109 * S));
        m.tick(t0 + 118 * S, t, false, false);
        assert_eq!(m.phase(), IdlePhase::Active);
        m.tick(t0 + 119 * S, t, false, false);
        assert_eq!(m.phase(), IdlePhase::DisplayOff);
        // El bloqueo cuenta desde que se apagaron por primera vez, aunque llegue con ellas encendidas.
        m.glance(t0 + 355 * S);
        assert!(!m.tick(t0 + 359 * S, t, false, false));
        assert!(m.tick(t0 + 360 * S, t, false, false));
        // Y si alguien toca algo, se quedan encendidas.
        assert!(!m.activity(t0 + 361 * S));
        assert!(!m.tick(t0 + 372 * S, t, false, false));
        assert_eq!(m.phase(), IdlePhase::Active);
    }

    #[test]
    fn logging_out_is_asked_once_per_absence() {
        let mins = |m: u64| Duration::from_secs(m * 60);
        let mut logout = IdleLogout::default();
        assert!(!logout.due(mins(600), false));
        logout.set(30);
        assert!(!logout.due(mins(29), false));
        // Un vídeo lo retrasa, pero no lo olvida.
        assert!(!logout.due(mins(31), true));
        assert!(logout.due(mins(40), false));
        assert!(!logout.due(mins(41), false));
        assert!(!logout.due(mins(0), false));
        assert!(logout.due(mins(30), false));
    }

    #[test]
    fn input_restores_everything_at_once() {
        let t0 = Instant::now();
        let t = timeouts(60, 300);
        let mut m = IdleMachine::new(t0);
        m.tick(t0 + 50 * S, t, false, false);
        assert!(m.brightness(t0 + 52 * S) < 0.5);
        assert!(!m.activity(t0 + 52 * S));
        assert_eq!(m.brightness(t0 + 52 * S), 1.0);
        m.tick(t0 + 112 * S, t, false, false);
        assert_eq!(m.phase(), IdlePhase::DisplayOff);
        assert!(m.activity(t0 + 113 * S));
        assert_eq!(m.phase(), IdlePhase::Active);
        // Y el plazo de la contraseña se olvida.
        assert!(!m.tick(t0 + 150 * S, t, false, false));
        assert_eq!(m.phase(), IdlePhase::Active);
    }

    #[test]
    fn sleeping_on_request_ignores_inhibitors_and_locks_on_time() {
        let t0 = Instant::now();
        let t = timeouts(600, 300);
        let mut m = IdleMachine::new(t0);
        m.sleep(t0 + 10 * S);
        assert_eq!(m.phase(), IdlePhase::DisplayOff);
        assert!(!m.tick(t0 + 309 * S, t, true, false));
        assert_eq!(m.phase(), IdlePhase::DisplayOff);
        assert!(m.tick(t0 + 310 * S, t, true, false));
        assert!(m.activity(t0 + 311 * S));
        assert_eq!(m.phase(), IdlePhase::Active);
    }

    #[test]
    fn inhibitors_hold_the_display_but_not_the_lock() {
        let t0 = Instant::now();
        let t = timeouts(60, 300);
        let mut m = IdleMachine::new(t0);
        m.tick(t0 + 50 * S, t, false, false);
        assert_eq!(m.phase(), IdlePhase::Dimmed);
        m.tick(t0 + 51 * S, t, true, false);
        assert_eq!(m.phase(), IdlePhase::Active);
        m.tick(t0 + 5000 * S, t, true, false);
        assert_eq!(m.phase(), IdlePhase::Active);
        // Al terminar, la cuenta empieza de cero.
        m.tick(t0 + 5040 * S, t, false, false);
        assert_eq!(m.phase(), IdlePhase::Active);
        m.tick(t0 + 5060 * S, t, false, false);
        assert_eq!(m.phase(), IdlePhase::DisplayOff);
        assert!(m.tick(t0 + 5360 * S, t, true, false));
        assert_eq!(m.phase(), IdlePhase::DisplayOff);
    }

    #[test]
    fn suspension_is_opt_in_for_each_source_and_respects_ac_prevention() {
        let mut cfg = LockScreenConfig::default();
        let mut power = BatterySettingsConfig::default();
        assert_eq!(suspend_seconds(&cfg, &power, true), 0);
        assert_eq!(suspend_seconds(&cfg, &power, false), 0);
        cfg.battery_suspend_secs = 300;
        cfg.ac_suspend_secs = 1800;
        assert_eq!(suspend_seconds(&cfg, &power, false), 1800);
        power.prevent_sleep_on_ac_display_off = true;
        assert_eq!(suspend_seconds(&cfg, &power, false), 0);
        assert_eq!(suspend_seconds(&cfg, &power, true), 300);
    }

    #[test]
    fn suspension_waits_for_inhibitors_and_only_fires_once_per_absence() {
        let now = Instant::now();
        let mut timer = SuspendTimer::default();
        assert!(!timer.due(now, 601 * S, 0, false));
        assert!(!timer.due(now, 601 * S, 60, true));
        assert!(!timer.due(now + 59 * S, 660 * S, 60, false));
        assert!(timer.due(now + 60 * S, 661 * S, 60, false));
        assert!(!timer.due(now + 90 * S, 691 * S, 60, false));
        assert!(!timer.due(now + 92 * S, S, 60, false));
        assert!(timer.due(now + 151 * S, 60 * S, 60, false));
    }

    #[test]
    fn the_fade_is_gradual_and_ends() {
        let t0 = Instant::now();
        let mut m = IdleMachine::new(t0);
        m.tick(t0 + 45 * S, timeouts(60, 0), false, false);
        let at = |ms| t0 + 45 * S + Duration::from_millis(ms);
        assert_eq!(m.brightness(at(0)), 1.0);
        let mid = m.brightness(at(300));
        assert!(mid < 0.95 && mid > 0.45, "{mid}");
        assert!((m.brightness(at(600)) - DIM_FACTOR).abs() < 1e-9);
        assert!(m.is_fading(at(650)) && !m.is_fading(at(800)));
    }

    #[test]
    fn dbus_requests_belong_to_whoever_made_them() {
        let d = DbusInhibitors::default();
        let a = d.add(":1.1".into(), "Navegador".into());
        let b = d.add(":1.2".into(), "Vídeo".into());
        assert!(a > 0 && a != b);
        d.remove(a, ":1.2");
        d.forget_sender(":1.2");
        assert!(d.is_inhibited(false));
        assert!(!d.is_inhibited(true));
        d.remove(a, ":1.1");
        assert!(!d.is_inhibited(false));
        d.logind_idle.store(true, Ordering::Relaxed);
        assert!(d.is_inhibited(true));
    }

    /// Con un bus de sesión propio y el logind real:
    /// `cargo test -p malus-de-compositor dbus_and_logind -- --ignored`
    #[test]
    #[ignore = "necesita un bus de sesión aislado y logind"]
    fn dbus_and_logind_requests_arrive() {
        let until = |what: &str, f: &dyn Fn() -> bool| {
            let t = Instant::now();
            while !f() {
                assert!(t.elapsed() < 5 * S, "no llegó: {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let d = Arc::new(DbusInhibitors::default());
        let locked = Arc::new(AtomicBool::new(false));
        dbus::start(d.clone(), locked.clone());
        std::thread::sleep(S);
        let call = |conn: &zbus::Connection, path: &str, method: &str, body: &[&str], cookie| {
            zbus::block_on(async {
                let (name, iface) = ("org.freedesktop.ScreenSaver", "org.freedesktop.ScreenSaver");
                match (body, cookie) {
                    ([a, b], _) => conn.call_method(Some(name), path, Some(iface), method, &(a, b)).await,
                    (_, Some(c)) => conn.call_method(Some(name), path, Some(iface), method, &(c,)).await,
                    _ => conn.call_method(Some(name), path, Some(iface), method, &()).await,
                }
            })
            .unwrap()
        };
        let conn = || zbus::block_on(zbus::Connection::session()).unwrap();
        let (a, b) = (conn(), conn());
        let cookie: u32 = call(&a, "/ScreenSaver", "Inhibit", &["Navegador", "vídeo"], None)
            .body().deserialize().unwrap();
        assert!(d.is_inhibited(false));
        call(&b, "/ScreenSaver", "UnInhibit", &[], Some(cookie));
        assert!(d.is_inhibited(false), "otra app retiró la petición");
        call(&a, "/ScreenSaver", "UnInhibit", &[], Some(cookie));
        assert!(!d.is_inhibited(false));
        call(&b, "/org/freedesktop/ScreenSaver", "Inhibit", &["Juego", ""], None);
        assert!(d.is_inhibited(false));
        drop(b);
        until("cierre de la app", &|| !d.is_inhibited(false));
        locked.store(true, Ordering::SeqCst);
        assert!(call(&a, "/ScreenSaver", "GetActive", &[], None).body().deserialize::<bool>().unwrap());
        call(&a, "/ScreenSaver", "SimulateUserActivity", &[], None);
        assert!(d.simulated_activity.load(Ordering::Relaxed));

        let mut inhibit = std::process::Command::new("systemd-inhibit")
            .args(["--what=idle", "--who=Prueba de Malus", "--why=prueba", "--mode=block", "sleep", "2"])
            .spawn()
            .unwrap();
        until("inhibidor de logind", &|| d.logind_idle.load(Ordering::Relaxed));
        inhibit.wait().unwrap();
        until("fin del inhibidor", &|| !d.logind_idle.load(Ordering::Relaxed));
        let mut sleep = std::process::Command::new("systemd-inhibit")
            .args(["--what=sleep", "--who=Prueba de Malus", "--why=prueba", "--mode=block", "sleep", "2"])
            .spawn().unwrap();
        until("inhibidor de suspensión", &|| d.logind_sleep.load(Ordering::Relaxed));
        assert!(!d.logind_idle.load(Ordering::Relaxed));
        sleep.wait().unwrap();
        until("fin del inhibidor de suspensión", &|| !d.logind_sleep.load(Ordering::Relaxed));
    }

    #[test]
    fn hdr_battery_policy_only_forces_sdr_when_unplugged_and_enabled() {
        let mut idle = IdleState::new();
        idle.on_battery = true;
        idle.energy.optimize_video_streaming_on_battery = false;
        assert!(!idle.prefer_sdr());
        idle.energy.optimize_video_streaming_on_battery = true;
        assert!(idle.prefer_sdr());
        idle.on_battery = false;
        assert!(!idle.prefer_sdr());
    }

    #[test]
    fn battery_is_only_the_computers_own_and_unplugged() {
        let dir = std::env::temp_dir().join(format!("malus-idle-{}", std::process::id()));
        let supply = |name: &str, files: &[(&str, &str)]| {
            let path = dir.join(name);
            std::fs::create_dir_all(&path).unwrap();
            for (file, value) in files {
                std::fs::write(path.join(file), format!("{value}\n")).unwrap();
            }
        };
        assert!(!runs_on_battery(&dir));
        supply(
            "hidpp_battery_0",
            &[("type", "Battery"), ("scope", "Device"), ("status", "Discharging")],
        );
        assert!(!runs_on_battery(&dir));
        supply("BAT0", &[("type", "Battery"), ("status", "Discharging")]);
        supply("AC", &[("type", "Mains"), ("online", "0")]);
        assert!(runs_on_battery(&dir));
        supply("AC", &[("online", "1")]);
        assert!(!runs_on_battery(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn shortcut_modifiers_are_never_swallowed() {
        assert!(is_modifier_key(29 + 8) && is_modifier_key(56 + 8));
        assert!(!is_modifier_key(28 + 8) && !is_modifier_key(125 + 8));
    }
}
