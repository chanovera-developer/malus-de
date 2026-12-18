//! Gestión de teclas multimedia y de hardware (XF86Audio*, XF86MonBrightness*,
//! XF86KbdBrightness*, MPRIS, MicMute, Touchpad, Calculadora, Explorador) y
//! renderizado del HUD OSD estilo macOS con Liquid Glass en el compositor.

use std::f64::consts::FRAC_PI_2;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cairo::{Context, Format, ImageSurface, Operator};
use malus_de_common::i18n::t;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                Kind,
            },
            gles::GlesRenderer,
        },
    },
    input::keyboard::{keysyms, Keysym, ModifiersState},
    utils::{Logical, Physical, Point, Rectangle, Size},
};
use tracing::info;

/// Tiempo total durante el cual el HUD OSD permanece visible tras pulsar una tecla multimedia.
pub const OSD_VISIBLE_DURATION: Duration = Duration::from_millis(1650);
/// Duración de la animación de entrada (fade-in) del HUD OSD.
pub const OSD_FADE_IN_DURATION: Duration = Duration::from_millis(95);
/// Duración de la animación de salida (fade-out) del HUD OSD.
pub const OSD_FADE_OUT_DURATION: Duration = Duration::from_millis(220);

/// Retardo inicial antes de iniciar auto-repetición al mantener pulsada una tecla de volumen/brillo.
pub const REPEAT_INITIAL_DELAY: Duration = Duration::from_millis(280);
/// Intervalo entre pasos sucesivos al mantener pulsada una tecla de volumen/brillo.
pub const REPEAT_INTERVAL: Duration = Duration::from_millis(65);

pub const OSD_WIDTH: i32 = 264;
pub const OSD_HEIGHT: i32 = 56;
pub const OSD_CORNER_RADIUS: f64 = 28.0;
/// Cápsula de extremos semicirculares (`n = 2.0`), como las cápsulas del Centro de Control.
pub const OSD_CORNER_EXPONENT: f64 = 2.0;
pub const NOTIFICATION_CORNER_RADIUS: f64 = 44.0;
pub const NOTIFICATION_CORNER_EXPONENT: f64 = 4.2;
pub const OSD_SEGMENTS: usize = 16;

/// Calcula la posición lógica del pill OSD en la esquina superior derecha, justo debajo del Top Bar.
pub fn compute_osd_logical_rect(
    output_geo: Rectangle<i32, Logical>,
    usable_zone: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    let local_usable_x = usable_zone.loc.x - output_geo.loc.x;
    let local_usable_y = usable_zone.loc.y - output_geo.loc.y;
    let x = (local_usable_x + usable_zone.size.w - OSD_WIDTH - 48).max(local_usable_x + 12);
    let y = local_usable_y.max(malus_de_common::config::TOP_BAR_HEIGHT) + 12;
    Rectangle::new(Point::from((x, y)), Size::from((OSD_WIDTH, OSD_HEIGHT)))
}

/// Acción asociada a una tecla multimedia o de función de hardware.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKeyAction {
    VolumeUp { fine: bool },
    VolumeDown { fine: bool },
    VolumeMute,
    MicMute,
    BrightnessUp { fine: bool },
    BrightnessDown { fine: bool },
    BrightnessCycle,
    KbdBrightnessUp { fine: bool },
    KbdBrightnessDown { fine: bool },
    KbdBrightnessToggle,
    MediaPlayPause,
    MediaPause,
    MediaStop,
    MediaNext,
    MediaPrev,
    Calculator,
    Explorer,
    Search,
    MissionControl,
    ScreenSaver,
    TouchpadToggle,
    TouchpadOn,
    TouchpadOff,
}

impl MediaKeyAction {
    /// Indica si la tecla puede ejecutarse incluso con la pantalla bloqueada (`session-lock`).
    pub fn is_allowed_when_locked(self) -> bool {
        matches!(
            self,
            Self::VolumeUp { .. }
                | Self::VolumeDown { .. }
                | Self::VolumeMute
                | Self::MicMute
                | Self::BrightnessUp { .. }
                | Self::BrightnessDown { .. }
                | Self::BrightnessCycle
                | Self::KbdBrightnessUp { .. }
                | Self::KbdBrightnessDown { .. }
                | Self::KbdBrightnessToggle
                | Self::MediaPlayPause
                | Self::MediaPause
                | Self::MediaStop
                | Self::MediaNext
                | Self::MediaPrev
                | Self::TouchpadToggle
                | Self::TouchpadOn
                | Self::TouchpadOff
        )
    }

    /// Indica si mantener presionada la tecla debe repetir la acción progresivamente.
    pub fn is_repeatable(self) -> bool {
        matches!(
            self,
            Self::VolumeUp { .. }
                | Self::VolumeDown { .. }
                | Self::BrightnessUp { .. }
                | Self::BrightnessDown { .. }
                | Self::KbdBrightnessUp { .. }
                | Self::KbdBrightnessDown { .. }
        )
    }

    /// Indica si la tecla muestra un globo OSD de volumen/brillo en la esquina superior derecha
    /// y por tanto debe cerrar paneles abiertos (Centro de Control y lista de notificaciones).
    pub fn closes_top_right_panels(self) -> bool {
        matches!(
            self,
            Self::VolumeUp { .. }
                | Self::VolumeDown { .. }
                | Self::VolumeMute
                | Self::MicMute
                | Self::BrightnessUp { .. }
                | Self::BrightnessDown { .. }
                | Self::BrightnessCycle
                | Self::KbdBrightnessUp { .. }
                | Self::KbdBrightnessDown { .. }
                | Self::KbdBrightnessToggle
        )
    }
}

/// Detecta si una pulsación de teclado corresponde a una tecla multimedia/hardware.
///
/// Comprueba tanto `modified_sym` como `raw_syms` (para que combinaciones con `Shift` o `Alt`
/// funcionen para ajuste fino de 2% aunque el mapa XKB no defina nivel 2 para `XF86*`)
/// y utiliza los códigos de tecla físicos XKB (evdev + 8) como respaldo directo.
pub fn detect_media_key_action(
    modified_sym: Keysym,
    raw_syms: &[Keysym],
    raw_keycode: u32,
    modifiers: &ModifiersState,
) -> Option<MediaKeyAction> {
    let fine = modifiers.shift || modifiers.alt;
    let has_sym = |target: u32| -> bool {
        let target_sym: Keysym = target.into();
        modified_sym == target_sym || raw_syms.contains(&target_sym)
    };

    // 1. Volumen de salida (PipeWire / WirePlumber)
    if has_sym(keysyms::KEY_XF86AudioRaiseVolume) || raw_keycode == 123 {
        return Some(MediaKeyAction::VolumeUp { fine });
    }
    if has_sym(keysyms::KEY_XF86AudioLowerVolume) || raw_keycode == 122 {
        return Some(MediaKeyAction::VolumeDown { fine });
    }
    if has_sym(keysyms::KEY_XF86AudioMute) || raw_keycode == 121 {
        return Some(MediaKeyAction::VolumeMute);
    }
    if has_sym(keysyms::KEY_XF86AudioMicMute) || raw_keycode == 256 {
        return Some(MediaKeyAction::MicMute);
    }

    // 2. Brillo de pantalla (Backlight sysfs / login1 / DRM CRTC Gamma / Software Dim)
    if has_sym(keysyms::KEY_XF86MonBrightnessUp) || raw_keycode == 233 {
        return Some(MediaKeyAction::BrightnessUp { fine });
    }
    if has_sym(keysyms::KEY_XF86MonBrightnessDown) || raw_keycode == 232 {
        return Some(MediaKeyAction::BrightnessDown { fine });
    }
    if has_sym(keysyms::KEY_XF86BrightnessAdjust) || raw_keycode == 251 {
        return Some(MediaKeyAction::BrightnessCycle);
    }

    // 3. Retroiluminación del teclado (/sys/class/leds/*kbd_backlight*)
    if has_sym(keysyms::KEY_XF86KbdBrightnessUp) || raw_keycode == 238 {
        return Some(MediaKeyAction::KbdBrightnessUp { fine });
    }
    if has_sym(keysyms::KEY_XF86KbdBrightnessDown) || raw_keycode == 237 {
        return Some(MediaKeyAction::KbdBrightnessDown { fine });
    }
    if has_sym(keysyms::KEY_XF86KbdLightOnOff) || raw_keycode == 236 {
        return Some(MediaKeyAction::KbdBrightnessToggle);
    }

    // 4. Control de reproducción multimedia (MPRIS2 D-Bus)
    if has_sym(keysyms::KEY_XF86AudioPlay)
        || raw_keycode == 172
        || raw_keycode == 215
    {
        return Some(MediaKeyAction::MediaPlayPause);
    }
    if has_sym(keysyms::KEY_XF86AudioPause) || raw_keycode == 209 {
        return Some(MediaKeyAction::MediaPause);
    }
    if has_sym(keysyms::KEY_XF86AudioStop) || raw_keycode == 174 {
        return Some(MediaKeyAction::MediaStop);
    }
    if has_sym(keysyms::KEY_XF86AudioNext) || raw_keycode == 171 {
        return Some(MediaKeyAction::MediaNext);
    }
    if has_sym(keysyms::KEY_XF86AudioPrev) || raw_keycode == 173 {
        return Some(MediaKeyAction::MediaPrev);
    }

    // 5. Teclas rápidas de hardware adicionales (Calculadora, Explorador, Canopy, Exposé, Lock, Touchpad)
    if has_sym(keysyms::KEY_XF86Calculator)
        || has_sym(keysyms::KEY_XF86Calculater)
        || raw_keycode == 148
    {
        return Some(MediaKeyAction::Calculator);
    }
    if has_sym(keysyms::KEY_XF86Explorer) || raw_keycode == 152 {
        return Some(MediaKeyAction::Explorer);
    }
    if has_sym(keysyms::KEY_XF86Search) || raw_keycode == 225 {
        return Some(MediaKeyAction::Search);
    }
    if has_sym(keysyms::KEY_XF86LaunchA) || has_sym(keysyms::KEY_XF86LaunchB) {
        return Some(MediaKeyAction::MissionControl);
    }
    if has_sym(keysyms::KEY_XF86ScreenSaver) || has_sym(keysyms::KEY_XF86Sleep) {
        return Some(MediaKeyAction::ScreenSaver);
    }
    if has_sym(keysyms::KEY_XF86TouchpadToggle) || raw_keycode == 199 {
        return Some(MediaKeyAction::TouchpadToggle);
    }
    if has_sym(keysyms::KEY_XF86TouchpadOn) {
        return Some(MediaKeyAction::TouchpadOn);
    }
    if has_sym(keysyms::KEY_XF86TouchpadOff) {
        return Some(MediaKeyAction::TouchpadOff);
    }

    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsdIconKind {
    VolumeHigh,
    VolumeMedium,
    VolumeLow,
    VolumeMuted,
    MicActive,
    MicMuted,
    Brightness,
    KbdBrightness,
    MediaPlayPause,
    MediaNext,
    MediaPrev,
    MediaStop,
    TouchpadOn,
    TouchpadOff,
    Language,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActiveOsd {
    pub output_name: String,
    pub icon: OsdIconKind,
    pub title: String,
    pub subtitle: String,
    /// Nivel normalizado `0.0..=100.0` si el OSD muestra barra de progreso.
    pub level_pct: Option<f64>,
    pub muted_style: bool,
    pub first_shown_at: Instant,
    pub updated_at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct ActiveRepeat {
    raw_keycode: u32,
    action: MediaKeyAction,
    pressed_at: Instant,
    last_repeat_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OsdCacheKey {
    phys_w: i32,
    phys_h: i32,
    scale_milli: i32,
    glass_milli: i32,
    refraction_enabled: bool,
    is_dark: bool,
    icon: OsdIconKind,
    title: String,
    subtitle: String,
    level_permille: Option<i32>,
    muted_style: bool,
    /// Tinte de legibilidad en centésimas (cambia con el brillo del fondo).
    tint_centi: i32,
}

/// Estado compartido para sincronización asíncrona con PipeWire / WirePlumber (`wpctl`).
#[derive(Debug)]
struct SharedAudioSnapshot {
    volume_pct: f64,
    muted: bool,
    mic_muted: bool,
    dirty_for_osd: bool,
}

pub struct MediaKeysState {
    audio_state: Arc<Mutex<SharedAudioSnapshot>>,
    cached_brightness_pct: f64,
    cached_kbd_brightness_pct: f64,
    active_repeat: Option<ActiveRepeat>,
    active_osd: Option<ActiveOsd>,
    last_volume_feedback: Option<Instant>,
    closed_dirty: bool,
    cache_key: Option<OsdCacheKey>,
    render_buffer: Option<MemoryRenderBuffer>,
    render_buffer_size: (i32, i32),
    mask_buffer: Vec<u8>,
    mask_size: (i32, i32),
}

impl Default for MediaKeysState {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaKeysState {
    pub fn new() -> Self {
        let initial_brightness = malus_de_common::config::read_hardware_or_config_brightness();
        let initial_kbd = malus_de_common::config::read_keyboard_backlight_pct().unwrap_or(50.0);
        let audio_state = Arc::new(Mutex::new(SharedAudioSnapshot {
            volume_pct: 75.0,
            muted: false,
            mic_muted: false,
            dirty_for_osd: false,
        }));

        // Consultar el volumen inicial de PipeWire en segundo plano sin bloquear el arranque
        let audio_init = Arc::clone(&audio_state);
        std::thread::spawn(move || {
            if let Some((vol, muted)) = query_wpctl_volume("@DEFAULT_AUDIO_SINK@") {
                if let Ok(mut guard) = audio_init.lock() {
                    guard.volume_pct = vol;
                    guard.muted = muted;
                }
            }
            if let Some((_, mic_muted)) = query_wpctl_volume("@DEFAULT_AUDIO_SOURCE@") {
                if let Ok(mut guard) = audio_init.lock() {
                    guard.mic_muted = mic_muted;
                }
            }
        });

        Self {
            audio_state,
            cached_brightness_pct: initial_brightness,
            cached_kbd_brightness_pct: initial_kbd,
            active_repeat: None,
            active_osd: None,
            last_volume_feedback: None,
            closed_dirty: false,
            cache_key: None,
            render_buffer: None,
            render_buffer_size: (0, 0),
            mask_buffer: Vec::new(),
            mask_size: (0, 0),
        }
    }

    pub fn is_osd_open(&self) -> bool {
        self.active_osd.is_some()
    }

    pub fn has_active_repeat(&self) -> bool {
        self.active_repeat.is_some()
    }

    pub fn should_render_on_output(&self, output_name: &str) -> bool {
        self.active_osd
            .as_ref()
            .is_some_and(|osd| osd.output_name == output_name)
    }

    pub fn take_closed_dirty(&mut self) -> bool {
        std::mem::take(&mut self.closed_dirty)
    }

    /// Registra la liberación de una tecla física para detener cualquier auto-repetición activa.
    pub fn handle_key_release(&mut self, raw_keycode: u32) {
        if self
            .active_repeat
            .is_some_and(|rep| rep.raw_keycode == raw_keycode)
        {
            self.active_repeat = None;
        }
    }

    /// Inicia la acción de una tecla multimedia pulsada y configura su auto-repetición si aplica.
    pub fn register_key_press(
        &mut self,
        raw_keycode: u32,
        action: MediaKeyAction,
        now: Instant,
    ) {
        if action.is_repeatable() {
            self.active_repeat = Some(ActiveRepeat {
                raw_keycode,
                action,
                pressed_at: now,
                last_repeat_at: now,
            });
        } else {
            self.active_repeat = None;
        }
    }

    /// Avanza la auto-repetición de teclas mantenidas y la expiración del HUD OSD.
    /// Devuelve `Some(MediaKeyAction)` si corresponde disparar un paso repetido en este fotograma.
    pub fn tick(&mut self, now: Instant) -> Option<MediaKeyAction> {
        // Sincronizar lectura real de wpctl si terminó un comando de audio en segundo plano
        if let Ok(mut guard) = self.audio_state.lock() {
            if guard.dirty_for_osd {
                guard.dirty_for_osd = false;
                let vol = guard.volume_pct;
                let muted = guard.muted;
                if let Some(ref mut osd) = self.active_osd {
                    if matches!(
                        osd.icon,
                        OsdIconKind::VolumeHigh
                            | OsdIconKind::VolumeMedium
                            | OsdIconKind::VolumeLow
                            | OsdIconKind::VolumeMuted
                    ) {
                        osd.icon = volume_icon_for(vol, muted);
                        osd.subtitle = if muted || vol < 0.5 {
                            t("compositor.osd.muted").to_string()
                        } else {
                            format!("{}%", vol.round() as i32)
                        };
                        osd.level_pct = Some(if muted { 0.0 } else { vol });
                        osd.muted_style = muted || vol < 0.5;
                    }
                }
            }
        }

        if let Some(ref osd) = self.active_osd {
            if now.saturating_duration_since(osd.updated_at) >= OSD_VISIBLE_DURATION {
                self.active_osd = None;
                self.closed_dirty = true;
            }
        }

        if let Some(ref mut rep) = self.active_repeat {
            if now.saturating_duration_since(rep.pressed_at) >= REPEAT_INITIAL_DELAY
                && now.saturating_duration_since(rep.last_repeat_at) >= REPEAT_INTERVAL
            {
                rep.last_repeat_at = now;
                return Some(rep.action);
            }
        }

        None
    }

    pub fn show_osd(
        &mut self,
        output_name: String,
        icon: OsdIconKind,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        level_pct: Option<f64>,
        muted_style: bool,
        now: Instant,
    ) {
        let first_shown_at = self
            .active_osd
            .as_ref()
            .map(|prev| prev.first_shown_at)
            .unwrap_or(now);
        self.active_osd = Some(ActiveOsd {
            output_name,
            icon,
            title: title.into(),
            subtitle: subtitle.into(),
            level_pct: level_pct.map(|v| v.clamp(0.0, 100.0)),
            muted_style,
            first_shown_at,
            updated_at: now,
        });
    }

    /// Ajusta el volumen de salida en `delta_pct` (ej. `+5.0` o `-5.0`) sin bloquear el compositor.
    pub fn step_volume(
        &mut self,
        delta_pct: f64,
        output_name: String,
        now: Instant,
        ipc_broadcaster: malus_de_common::ipc::IpcBroadcaster,
    ) {
        let (next_vol, next_muted) = {
            let mut guard = self.audio_state.lock().unwrap();
            let base = if guard.muted && delta_pct > 0.0 {
                guard.volume_pct
            } else {
                guard.volume_pct
            };
            let updated = (base + delta_pct).clamp(0.0, 100.0);
            let muted = updated < 0.5;
            guard.volume_pct = updated;
            guard.muted = muted;
            (updated, muted)
        };

        let subtitle = if next_muted {
            t("compositor.osd.muted").to_string()
        } else {
            format!("{}%", next_vol.round() as i32)
        };
        self.show_osd(
            output_name,
            volume_icon_for(next_vol, next_muted),
            t("compositor.osd.volume"),
            subtitle,
            Some(if next_muted { 0.0 } else { next_vol }),
            next_muted,
            now,
        );

        let should_play_feedback = !next_muted
            && self
                .last_volume_feedback
                .is_none_or(|prev| now.saturating_duration_since(prev) >= Duration::from_millis(140));
        if should_play_feedback {
            self.last_volume_feedback = Some(now);
        }

        let shared = Arc::clone(&self.audio_state);
        let step_abs = delta_pct.abs();
        let is_up = delta_pct >= 0.0;
        std::thread::spawn(move || {
            if is_up {
                let _ = Command::new("wpctl")
                    .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "0"])
                    .status();
                let arg = format!("{:.0}%+", step_abs.max(1.0));
                let status = Command::new("wpctl")
                    .args(["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &arg])
                    .status();
                if status.is_err() {
                    let _ = Command::new("pactl")
                        .args(["set-sink-mute", "@DEFAULT_SINK@", "0"])
                        .status();
                    let _ = Command::new("pactl")
                        .args([
                            "set-sink-volume",
                            "@DEFAULT_SINK@",
                            &format!("+{}%", step_abs.round() as i32),
                        ])
                        .status();
                }
            } else {
                let arg = format!("{:.0}%-", step_abs.max(1.0));
                let status = Command::new("wpctl")
                    .args(["set-volume", "@DEFAULT_AUDIO_SINK@", &arg])
                    .status();
                if status.is_err() {
                    let _ = Command::new("pactl")
                        .args([
                            "set-sink-volume",
                            "@DEFAULT_SINK@",
                            &format!("-{}%", step_abs.round() as i32),
                        ])
                        .status();
                }
            }

            if let Some((vol, muted)) = query_wpctl_volume("@DEFAULT_AUDIO_SINK@") {
                if let Ok(mut guard) = shared.lock() {
                    guard.volume_pct = vol;
                    guard.muted = muted;
                    guard.dirty_for_osd = true;
                }
            }
            ipc_broadcaster.broadcast(&malus_de_common::ipc::IpcMessage::ReloadMenuBarConfig);

            if should_play_feedback {
                let snd_cfg = malus_de_common::config::SoundConfig::load();
                if snd_cfg.volume_change_feedback {
                    let path = "/usr/share/sounds/freedesktop/stereo/audio-volume-change.oga";
                    if std::path::Path::new(path).exists() {
                        let alert_vol = (snd_cfg.alert_volume.clamp(0.0, 100.0) / 100.0).max(0.25);
                        let pa_vol = (65536.0 * alert_vol).round() as u32;
                        let st = Command::new("paplay")
                            .args(["--volume", &pa_vol.to_string(), path])
                            .status();
                        if st.map(|s| !s.success()).unwrap_or(true) {
                            let _ = Command::new("pw-play")
                                .args(["--volume", &format!("{alert_vol:.2}"), path])
                                .status();
                        }
                    }
                }
            }
        });
    }

    /// Alterna el silencio (mute) de la salida de audio principal.
    pub fn toggle_volume_mute(
        &mut self,
        output_name: String,
        now: Instant,
        ipc_broadcaster: malus_de_common::ipc::IpcBroadcaster,
    ) {
        let (vol, next_muted) = {
            let mut guard = self.audio_state.lock().unwrap();
            guard.muted = !guard.muted;
            (guard.volume_pct, guard.muted)
        };

        let subtitle = if next_muted || vol < 0.5 {
            t("compositor.osd.muted").to_string()
        } else {
            format!("{}%", vol.round() as i32)
        };
        self.show_osd(
            output_name,
            volume_icon_for(vol, next_muted),
            t("compositor.osd.volume"),
            subtitle,
            Some(if next_muted { 0.0 } else { vol }),
            next_muted,
            now,
        );

        let shared = Arc::clone(&self.audio_state);
        std::thread::spawn(move || {
            let status = Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
                .status();
            if status.is_err() {
                let _ = Command::new("pactl")
                    .args(["set-sink-mute", "@DEFAULT_SINK@", "toggle"])
                    .status();
            }
            if let Some((vol, muted)) = query_wpctl_volume("@DEFAULT_AUDIO_SINK@") {
                if let Ok(mut guard) = shared.lock() {
                    guard.volume_pct = vol;
                    guard.muted = muted;
                    guard.dirty_for_osd = true;
                }
            }
            ipc_broadcaster.broadcast(&malus_de_common::ipc::IpcMessage::ReloadMenuBarConfig);
        });
    }

    /// Alterna el silencio (mute) del micrófono principal (`@DEFAULT_AUDIO_SOURCE@`).
    pub fn toggle_mic_mute(&mut self, output_name: String, now: Instant) {
        let next_muted = {
            let mut guard = self.audio_state.lock().unwrap();
            guard.mic_muted = !guard.mic_muted;
            guard.mic_muted
        };

        self.show_osd(
            output_name,
            if next_muted {
                OsdIconKind::MicMuted
            } else {
                OsdIconKind::MicActive
            },
            t("compositor.osd.microphone"),
            if next_muted {
                t("compositor.osd.muted")
            } else {
                t("compositor.osd.active")
            },
            Some(if next_muted { 0.0 } else { 100.0 }),
            next_muted,
            now,
        );

        let shared = Arc::clone(&self.audio_state);
        std::thread::spawn(move || {
            let status = Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"])
                .status();
            if status.is_err() {
                let _ = Command::new("pactl")
                    .args(["set-source-mute", "@DEFAULT_SOURCE@", "toggle"])
                    .status();
            }
            if let Some((_, muted)) = query_wpctl_volume("@DEFAULT_AUDIO_SOURCE@") {
                if let Ok(mut guard) = shared.lock() {
                    guard.mic_muted = muted;
                }
            }
        });
    }

    /// Ajusta el brillo de pantalla (`delta_pct`), persiste en `monitors.toml` y aplica por hardware/logind/DRM.
    pub fn step_brightness(&mut self, delta_pct: f64, output_name: String, now: Instant) -> f64 {
        // Sincronizar con hardware o monitors.toml si no hay OSD reciente activo
        if self.active_osd.is_none() {
            self.cached_brightness_pct =
                malus_de_common::config::read_hardware_or_config_brightness();
        }
        let target = (self.cached_brightness_pct + delta_pct).clamp(5.0, 100.0);
        self.cached_brightness_pct = target;

        malus_de_common::config::set_global_and_outputs_brightness(target);

        self.show_osd(
            output_name,
            OsdIconKind::Brightness,
            t("compositor.osd.brightness"),
            format!("{}%", target.round() as i32),
            Some(target),
            false,
            now,
        );
        target
    }

    /// Cicla el brillo de pantalla en pasos predefinidos (`25% -> 50% -> 75% -> 100% -> 25%`).
    pub fn cycle_brightness(&mut self, output_name: String, now: Instant) -> f64 {
        let cur = self.cached_brightness_pct;
        let next = if cur < 25.0 {
            25.0
        } else if cur < 50.0 {
            50.0
        } else if cur < 75.0 {
            75.0
        } else if cur < 98.0 {
            100.0
        } else {
            25.0
        };
        let delta = next - cur;
        self.step_brightness(delta, output_name, now)
    }

    /// Ajusta el brillo de la retroiluminación del teclado (`/sys/class/leds/*kbd_backlight*`).
    pub fn step_kbd_brightness(&mut self, delta_pct: f64, output_name: String, now: Instant) {
        let next = malus_de_common::config::step_keyboard_backlight_pct(delta_pct)
            .unwrap_or_else(|| (self.cached_kbd_brightness_pct + delta_pct).clamp(0.0, 100.0));
        self.cached_kbd_brightness_pct = next;
        let subtitle = if next < 0.5 {
            t("compositor.osd.off").to_string()
        } else {
            format!("{}%", next.round() as i32)
        };
        self.show_osd(
            output_name,
            OsdIconKind::KbdBrightness,
            t("compositor.osd.keyboard_backlight"),
            subtitle,
            Some(next),
            next < 0.5,
            now,
        );
    }

    /// Alterna el encendido/apagado de la retroiluminación del teclado.
    pub fn toggle_kbd_brightness(&mut self, output_name: String, now: Instant) {
        let next = malus_de_common::config::toggle_keyboard_backlight_pct().unwrap_or_else(|| {
            if self.cached_kbd_brightness_pct > 1.0 {
                0.0
            } else {
                100.0
            }
        });
        self.cached_kbd_brightness_pct = next;
        let subtitle = if next < 0.5 {
            t("compositor.osd.off").to_string()
        } else {
            format!("{}%", next.round() as i32)
        };
        self.show_osd(
            output_name,
            OsdIconKind::KbdBrightness,
            t("compositor.osd.keyboard_backlight"),
            subtitle,
            Some(next),
            next < 0.5,
            now,
        );
    }

    /// Envía un comando MPRIS2 (`PlayPause`, `Pause`, `Stop`, `Next`, `Previous`) al reproductor activo.
    pub fn trigger_mpris_command(
        &mut self,
        method: &'static str,
        icon: OsdIconKind,
        label: &'static str,
        output_name: String,
        now: Instant,
    ) {
        self.show_osd(
            output_name,
            icon,
            t("compositor.osd.media"),
            label,
            None,
            false,
            now,
        );
        std::thread::spawn(move || {
            dispatch_mpris_method(method);
        });
    }

    /// Prepara el buffer Cairo y la máscara squircle del HUD OSD para el monitor indicado.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_frame(
        &mut self,
        output_name: &str,
        output_geo: Rectangle<i32, Logical>,
        usable_zone: Rectangle<i32, Logical>,
        scale: f64,
        is_dark: bool,
        bg_opacity: f32,
        refraction_enabled: bool,
        now: Instant,
    ) -> Option<(Rectangle<i32, Physical>, Option<&[u8]>, (i32, i32), f32)> {
        let osd = self.active_osd.as_ref()?;
        if osd.output_name != output_name {
            return None;
        }

        let elapsed_since_update = now.saturating_duration_since(osd.updated_at);
        if elapsed_since_update >= OSD_VISIBLE_DURATION {
            return None;
        }

        // Fade-in suave al aparecer por primera vez y fade-out en los últimos 220ms
        let elapsed_since_first = now.saturating_duration_since(osd.first_shown_at);
        let fade_in = (elapsed_since_first.as_secs_f32() / OSD_FADE_IN_DURATION.as_secs_f32())
            .clamp(0.0, 1.0);
        let remaining = OSD_VISIBLE_DURATION.saturating_sub(elapsed_since_update);
        let fade_out =
            (remaining.as_secs_f32() / OSD_FADE_OUT_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        let raw_t = fade_in.min(fade_out);
        let alpha = 1.0 - (1.0 - raw_t).powi(3);

        // Posicionar en la esquina superior derecha debajo del Top Bar (estilo macOS Tahoe)
        let local_rect = compute_osd_logical_rect(output_geo, usable_zone);
        let phys_rect: Rectangle<i32, Physical> = local_rect.to_physical_precise_round(scale);
        let phys_w = phys_rect.size.w.max(2);
        let phys_h = phys_rect.size.h.max(2);

        let effective_opacity = if malus_de_common::config::load_reduce_transparency() {
            0.96_f32
        } else {
            bg_opacity.clamp(0.0, 0.95)
        };
        // Tinte de legibilidad según el brillo del fondo, como los widgets del Centro de Control
        // (con «Reducir transparencia» el relleno ya es opaco).
        let legibility_tint = if malus_de_common::config::load_reduce_transparency() {
            0.0
        } else {
            malus_de_common::config::glass_legibility_tint(
                is_dark,
                crate::backdrop_luma::current(crate::backdrop_luma::Glass::Osd),
            )
        };
        let key = OsdCacheKey {
            phys_w,
            phys_h,
            scale_milli: (scale * 1000.0).round() as i32,
            glass_milli: (effective_opacity * 1000.0).round() as i32,
            refraction_enabled,
            is_dark,
            icon: osd.icon,
            title: osd.title.clone(),
            subtitle: osd.subtitle.clone(),
            level_permille: osd.level_pct.map(|v| (v * 10.0).round() as i32),
            muted_style: osd.muted_style,
            tint_centi: (legibility_tint * 100.0).round() as i32,
        };

        let needs_rebuild = self.cache_key.as_ref() != Some(&key)
            || self.render_buffer.is_none()
            || self.mask_size != (phys_w, phys_h);

        if needs_rebuild {
            let osd_clone = osd.clone();
            self.rebuild_buffers(
                phys_w,
                phys_h,
                scale,
                is_dark,
                effective_opacity as f64,
                refraction_enabled,
                legibility_tint,
                &osd_clone,
            )?;
            self.cache_key = Some(key);
        }

        Some((
            phys_rect,
            Some(self.mask_buffer.as_slice()),
            self.mask_size,
            alpha,
        ))
    }

    pub fn create_render_element(
        &self,
        renderer: &mut GlesRenderer,
        loc_phys: Point<i32, Physical>,
        alpha: f32,
    ) -> Option<MemoryRenderBufferRenderElement<GlesRenderer>> {
        let buf = self.render_buffer.as_ref()?;
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            loc_phys.to_f64(),
            buf,
            Some(alpha),
            None,
            None,
            Kind::Unspecified,
        )
        .ok()
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_buffers(
        &mut self,
        phys_w: i32,
        phys_h: i32,
        scale: f64,
        is_dark: bool,
        fill_a: f64,
        refraction_enabled: bool,
        legibility_tint: f64,
        osd: &ActiveOsd,
    ) -> Option<()> {
        let mut surface = ImageSurface::create(Format::ARgb32, phys_w, phys_h).ok()?;
        let mut mask_surface = ImageSurface::create(Format::ARgb32, phys_w, phys_h).ok()?;

        let cw = OSD_WIDTH as f64;
        let ch = OSD_HEIGHT as f64;

        {
            let ctx = Context::new(&surface).ok()?;
            ctx.scale(scale, scale);
            ctx.set_operator(Operator::Source);
            ctx.set_source_rgba(0.0, 0.0, 0.0, 0.0);
            let _ = ctx.paint();
            ctx.set_operator(Operator::Over);

            // Fondo semitransparente aislado (NotificationsConfig::background_opacity)
            if fill_a > 0.001 {
                append_capsule_path(&ctx, 0.0, 0.0, cw, ch);
                if is_dark {
                    ctx.set_source_rgba(30.0 / 255.0, 30.0 / 255.0, 36.0 / 255.0, fill_a);
                } else {
                    ctx.set_source_rgba(244.0 / 255.0, 246.0 / 255.0, 250.0 / 255.0, fill_a);
                }
                let _ = ctx.fill();
            }

            // Tinte oscuro de legibilidad, el mismo de los widgets del Centro de Control.
            if legibility_tint > 0.001 {
                append_capsule_path(&ctx, 0.0, 0.0, cw, ch);
                ctx.set_source_rgba(0.0, 0.0, 0.0, legibility_tint);
                let _ = ctx.fill();
            }

            // Filo de cristal en degradado, el mismo que llevan los widgets del Centro de Control
            draw_crystal_glass_rim(&ctx, cw, ch, is_dark, refraction_enabled);

            // Colores de contenido adaptados al tema claro/oscuro
            let (fg_r, fg_g, fg_b) = if is_dark {
                (1.0, 1.0, 1.0)
            } else {
                (0.11, 0.12, 0.15)
            };
            let (track_r, track_g, track_b, track_a) = if is_dark {
                (1.0, 1.0, 1.0, 0.22)
            } else {
                (0.0, 0.0, 0.0, 0.14)
            };
            let active_a = if is_dark { 0.95 } else { 0.88 };

            // Icono vectorial a la izquierda
            draw_osd_vector_icon(
                &ctx,
                osd.icon,
                36.0,
                ch * 0.5,
                fg_r,
                fg_g,
                fg_b,
                osd.muted_style,
            );

            // Barra horizontal de 16 segmentos estilo macOS (centrada verticalmente con el icono)
            if let Some(pct) = osd.level_pct {
                let bar_x = 64.0;
                let bar_right_pad = 24.0;
                let bar_w = (cw - bar_x - bar_right_pad).max(32.0);
                let bar_h = 3.8;
                let bar_y = (ch - bar_h) * 0.5;
                let seg_gap = 2.2;
                let seg_w =
                    (bar_w - seg_gap * ((OSD_SEGMENTS - 1) as f64)) / (OSD_SEGMENTS as f64);
                let seg_r = 1.6;

                let active_segments = if osd.muted_style {
                    0.0
                } else {
                    (pct.clamp(0.0, 100.0) / 100.0) * (OSD_SEGMENTS as f64)
                };

                for i in 0..OSD_SEGMENTS {
                    let sx = bar_x + (i as f64) * (seg_w + seg_gap);
                    let seg_fill = (active_segments - (i as f64)).clamp(0.0, 1.0);

                    // Pista inactiva del segmento
                    append_rounded_rect_path(&ctx, sx, bar_y, seg_w, bar_h, seg_r);
                    ctx.set_source_rgba(track_r, track_g, track_b, track_a);
                    let _ = ctx.fill();

                    // Relleno activo (completo o fraccional para pasos finos con Shift/Alt)
                    if seg_fill >= 0.99 {
                        append_rounded_rect_path(&ctx, sx, bar_y, seg_w, bar_h, seg_r);
                        ctx.set_source_rgba(fg_r, fg_g, fg_b, active_a);
                        let _ = ctx.fill();
                    } else if seg_fill > 0.04 {
                        let _ = ctx.save();
                        ctx.rectangle(sx, bar_y, seg_w * seg_fill, bar_h);
                        ctx.clip();
                        append_rounded_rect_path(&ctx, sx, bar_y, seg_w, bar_h, seg_r);
                        ctx.set_source_rgba(fg_r, fg_g, fg_b, active_a);
                        let _ = ctx.fill();
                        let _ = ctx.restore();
                    }
                }
            } else {
                // OSD sin barra de nivel (MPRIS Play/Pause/Next, Touchpad, etc.): texto centrado verticalmente
                ctx.select_font_face(
                    "Inter",
                    cairo::FontSlant::Normal,
                    cairo::FontWeight::Bold,
                );
                ctx.set_font_size(13.5);
                ctx.set_source_rgba(fg_r, fg_g, fg_b, if is_dark { 0.94 } else { 0.92 });
                let label = if !osd.subtitle.is_empty() {
                    &osd.subtitle
                } else {
                    &osd.title
                };
                ctx.move_to(64.0, ch * 0.5 + 4.5);
                let _ = ctx.show_text(label);
            }
        }

        {
            let mctx = Context::new(&mask_surface).ok()?;
            mctx.scale(scale, scale);
            mctx.set_operator(Operator::Source);
            mctx.set_source_rgba(0.0, 0.0, 0.0, 0.0);
            let _ = mctx.paint();
            mctx.set_operator(Operator::Over);

            append_capsule_path(&mctx, 0.0, 0.0, cw, ch);
            mctx.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            let _ = mctx.fill();
        }

        surface.flush();
        mask_surface.flush();

        let mask_data = mask_surface.data().ok()?;
        self.mask_buffer = mask_data.to_vec();
        self.mask_size = (phys_w, phys_h);

        let data = surface.data().ok()?;
        if self.render_buffer.is_none() || self.render_buffer_size != (phys_w, phys_h) {
            self.render_buffer = Some(MemoryRenderBuffer::new(
                Fourcc::Argb8888,
                Size::from((phys_w, phys_h)),
                1,
                smithay::utils::Transform::Normal,
                None,
            ));
            self.render_buffer_size = (phys_w, phys_h);
        }
        if let Some(ref mut buf) = self.render_buffer {
            let mut rctx = buf.render();
            let _ = rctx.draw(|dst| {
                if dst.len() == data.len() {
                    dst.copy_from_slice(&data);
                }
                Result::<_, ()>::Ok(vec![Rectangle::from_size((phys_w, phys_h).into())])
            });
        }

        Some(())
    }
}

fn volume_icon_for(vol: f64, muted: bool) -> OsdIconKind {
    if muted || vol < 0.5 {
        OsdIconKind::VolumeMuted
    } else if vol < 34.0 {
        OsdIconKind::VolumeLow
    } else if vol < 68.0 {
        OsdIconKind::VolumeMedium
    } else {
        OsdIconKind::VolumeHigh
    }
}

/// Consulta `wpctl get-volume <target>` y devuelve `(porcentaje_0_a_100, is_muted)`.
pub fn query_wpctl_volume(target: &str) -> Option<(f64, bool)> {
    let out = Command::new("wpctl")
        .args(["get-volume", target])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    parse_wpctl_volume_output(&s)
}

pub fn parse_wpctl_volume_output(output: &str) -> Option<(f64, bool)> {
    let is_muted = output.contains("[MUTED]");
    for part in output.split_whitespace() {
        let cleaned = part.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.');
        if !cleaned.is_empty() {
            if let Ok(v) = cleaned.parse::<f64>() {
                return Some(((v * 100.0).clamp(0.0, 150.0), is_muted));
            }
        }
    }
    None
}

/// Busca reproductores MPRIS2 activos en el bus de sesión D-Bus y ejecuta el método solicitado.
fn dispatch_mpris_method(method: &str) {
    // 1. Si playerctl está disponible, usarlo directamente
    if Command::new("playerctl")
        .arg(match method {
            "PlayPause" => "play-pause",
            "Pause" => "pause",
            "Stop" => "stop",
            "Next" => "next",
            "Previous" => "previous",
            _ => "play-pause",
        })
        .status()
        .is_ok_and(|s| s.success())
    {
        return;
    }

    // 2. Descubrimiento nativo MPRIS2 sobre D-Bus vía zbus
    let _ = zbus::block_on(async move {
        let Ok(conn) = zbus::Connection::session().await else {
            return;
        };
        let Ok(reply) = conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "ListNames",
                &(),
            )
            .await
        else {
            return;
        };
        let Ok(names) = reply.body().deserialize::<Vec<String>>() else {
            return;
        };

        let players: Vec<String> = names
            .into_iter()
            .filter(|n| n.starts_with("org.mpris.MediaPlayer2."))
            .collect();

        // Priorizar el reproductor que esté actualmente en estado "Playing"
        let mut chosen_bus: Option<String> = None;
        for bus in &players {
            let is_playing = conn
                .call_method(
                    Some(bus.as_str()),
                    "/org/mpris/MediaPlayer2",
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.mpris.MediaPlayer2.Player", "PlaybackStatus"),
                )
                .await
                .ok()
                .and_then(|r| r.body().deserialize::<zbus::zvariant::OwnedValue>().ok())
                .is_some_and(|val| {
                    matches!(&*val, zbus::zvariant::Value::Str(s) if s.as_str() == "Playing")
                });
            if is_playing {
                chosen_bus = Some(bus.clone());
                break;
            }
        }
        if chosen_bus.is_none() {
            chosen_bus = players.into_iter().next();
        }

        if let Some(target_bus) = chosen_bus {
            info!("🎵 [MPRIS] Enviando '{}' a {}", method, target_bus);
            let _ = conn
                .call_method(
                    Some(target_bus.as_str()),
                    "/org/mpris/MediaPlayer2",
                    Some("org.mpris.MediaPlayer2.Player"),
                    method,
                    &(),
                )
                .await;
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_osd_vector_icon(
    ctx: &Context,
    icon: OsdIconKind,
    cx: f64,
    cy: f64,
    r: f64,
    g: f64,
    b: f64,
    muted_style: bool,
) {
    let _ = ctx.save();
    if muted_style {
        ctx.set_source_rgba(r, g, b, 0.62);
    } else {
        ctx.set_source_rgba(r, g, b, 0.98);
    }
    ctx.set_line_cap(cairo::LineCap::Round);
    ctx.set_line_join(cairo::LineJoin::Round);

    match icon {
        OsdIconKind::VolumeHigh
        | OsdIconKind::VolumeMedium
        | OsdIconKind::VolumeLow
        | OsdIconKind::VolumeMuted => {
            // Cono de altavoz estilo SF Symbols (speaker.wave.3.fill)
            ctx.new_sub_path();
            ctx.move_to(cx - 11.0, cy - 3.8);
            ctx.line_to(cx - 6.4, cy - 3.8);
            ctx.line_to(cx - 1.2, cy - 8.6);
            ctx.line_to(cx - 1.2, cy + 8.6);
            ctx.line_to(cx - 6.4, cy + 3.8);
            ctx.line_to(cx - 11.0, cy + 3.8);
            ctx.close_path();
            let _ = ctx.fill();

            ctx.set_line_width(2.0);
            if matches!(
                icon,
                OsdIconKind::VolumeLow | OsdIconKind::VolumeMedium | OsdIconKind::VolumeHigh
            ) {
                ctx.new_sub_path();
                ctx.arc(cx - 0.5, cy, 4.6, -0.62, 0.62);
                let _ = ctx.stroke();
            }
            if matches!(icon, OsdIconKind::VolumeMedium | OsdIconKind::VolumeHigh) {
                ctx.new_sub_path();
                ctx.arc(cx - 0.5, cy, 8.2, -0.68, 0.68);
                let _ = ctx.stroke();
            }
            if matches!(icon, OsdIconKind::VolumeHigh) {
                ctx.new_sub_path();
                ctx.arc(cx - 0.5, cy, 11.8, -0.74, 0.74);
                let _ = ctx.stroke();
            }
            if matches!(icon, OsdIconKind::VolumeMuted) {
                ctx.set_line_width(2.0);
                ctx.move_to(cx + 2.5, cy - 4.5);
                ctx.line_to(cx + 9.5, cy + 4.5);
                ctx.move_to(cx + 9.5, cy - 4.5);
                ctx.line_to(cx + 2.5, cy + 4.5);
                let _ = ctx.stroke();
            }
        }
        OsdIconKind::MicActive | OsdIconKind::MicMuted => {
            append_rounded_rect_path(ctx, cx - 3.5, cy - 9.0, 7.0, 11.5, 3.5);
            let _ = ctx.fill();
            ctx.set_line_width(1.8);
            ctx.new_sub_path();
            ctx.arc(cx, cy - 2.0, 6.2, 0.0, std::f64::consts::PI);
            let _ = ctx.stroke();
            ctx.move_to(cx, cy + 4.2);
            ctx.line_to(cx, cy + 8.5);
            ctx.move_to(cx - 4.0, cy + 8.5);
            ctx.line_to(cx + 4.0, cy + 8.5);
            let _ = ctx.stroke();
            if matches!(icon, OsdIconKind::MicMuted) {
                ctx.set_line_width(2.0);
                ctx.move_to(cx - 8.5, cy - 8.5);
                ctx.line_to(cx + 8.5, cy + 8.5);
                let _ = ctx.stroke();
            }
        }
        OsdIconKind::Brightness => {
            // Sol estilo macOS (sun.max.fill)
            ctx.new_sub_path();
            ctx.arc(cx, cy, 5.4, 0.0, std::f64::consts::TAU);
            let _ = ctx.fill();
            ctx.set_line_width(2.2);
            for i in 0..8 {
                let angle = (i as f64) * std::f64::consts::TAU / 8.0;
                let r0 = 8.4;
                let r1 = 11.5;
                ctx.move_to(cx + angle.cos() * r0, cy + angle.sin() * r0);
                ctx.line_to(cx + angle.cos() * r1, cy + angle.sin() * r1);
            }
            let _ = ctx.stroke();
        }
        OsdIconKind::KbdBrightness => {
            // Rayos superiores + base de teclado
            ctx.set_line_width(1.8);
            ctx.move_to(cx - 8.5, cy + 5.5);
            ctx.line_to(cx + 8.5, cy + 5.5);
            let _ = ctx.stroke();
            for offset in [-6.0, 0.0, 6.0] {
                ctx.arc(cx + offset, cy + 2.2, 1.1, 0.0, std::f64::consts::TAU);
                let _ = ctx.fill();
            }
            let ray_angles = [-2.35_f64, -1.85, -1.57, -1.29, -0.79];
            for &ang in &ray_angles {
                ctx.move_to(cx + ang.cos() * 4.5, cy + 1.0 + ang.sin() * 4.5);
                ctx.line_to(cx + ang.cos() * 8.5, cy + 1.0 + ang.sin() * 8.5);
            }
            let _ = ctx.stroke();
        }
        OsdIconKind::MediaPlayPause => {
            ctx.new_sub_path();
            ctx.move_to(cx - 7.0, cy - 7.5);
            ctx.line_to(cx + 2.5, cy);
            ctx.line_to(cx - 7.0, cy + 7.5);
            ctx.close_path();
            let _ = ctx.fill();
            append_rounded_rect_path(ctx, cx + 4.5, cy - 7.0, 2.4, 14.0, 1.0);
            append_rounded_rect_path(ctx, cx + 8.5, cy - 7.0, 2.4, 14.0, 1.0);
            let _ = ctx.fill();
        }
        OsdIconKind::MediaNext => {
            ctx.new_sub_path();
            ctx.move_to(cx - 7.5, cy - 7.0);
            ctx.line_to(cx + 2.0, cy);
            ctx.line_to(cx - 7.5, cy + 7.0);
            ctx.close_path();
            let _ = ctx.fill();
            append_rounded_rect_path(ctx, cx + 4.0, cy - 7.0, 2.8, 14.0, 1.2);
            let _ = ctx.fill();
        }
        OsdIconKind::MediaPrev => {
            append_rounded_rect_path(ctx, cx - 6.8, cy - 7.0, 2.8, 14.0, 1.2);
            let _ = ctx.fill();
            ctx.new_sub_path();
            ctx.move_to(cx + 7.5, cy - 7.0);
            ctx.line_to(cx - 2.0, cy);
            ctx.line_to(cx + 7.5, cy + 7.0);
            ctx.close_path();
            let _ = ctx.fill();
        }
        OsdIconKind::MediaStop => {
            append_rounded_rect_path(ctx, cx - 6.5, cy - 6.5, 13.0, 13.0, 2.5);
            let _ = ctx.fill();
        }
        OsdIconKind::TouchpadOn | OsdIconKind::TouchpadOff => {
            ctx.set_line_width(1.7);
            append_rounded_rect_path(ctx, cx - 8.5, cy - 6.5, 17.0, 13.0, 2.8);
            let _ = ctx.stroke();
            ctx.move_to(cx - 8.0, cy + 2.0);
            ctx.line_to(cx + 8.0, cy + 2.0);
            ctx.move_to(cx, cy + 2.0);
            ctx.line_to(cx, cy + 6.5);
            let _ = ctx.stroke();
            if matches!(icon, OsdIconKind::TouchpadOff) {
                ctx.set_line_width(2.0);
                ctx.move_to(cx - 9.0, cy - 8.0);
                ctx.line_to(cx + 9.0, cy + 8.0);
                let _ = ctx.stroke();
            }
        }
        OsdIconKind::Language => {
            // Globo terráqueo vectorial minimalista estilo macOS (globe)
            let r = 8.6;
            ctx.set_line_width(1.65);
            ctx.new_sub_path();
            ctx.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
            let _ = ctx.stroke();
            // Ecuador y paralelos suaves
            ctx.move_to(cx - r, cy);
            ctx.line_to(cx + r, cy);
            ctx.move_to(cx - r * 0.82, cy - r * 0.45);
            ctx.line_to(cx + r * 0.82, cy - r * 0.45);
            ctx.move_to(cx - r * 0.82, cy + r * 0.45);
            ctx.line_to(cx + r * 0.82, cy + r * 0.45);
            let _ = ctx.stroke();
            // Meridiano elíptico central
            let _ = ctx.save();
            ctx.translate(cx, cy);
            ctx.scale(0.46, 1.0);
            ctx.new_sub_path();
            ctx.arc(0.0, 0.0, r, 0.0, std::f64::consts::TAU);
            let _ = ctx.restore();
            ctx.set_line_width(1.55);
            let _ = ctx.stroke();
        }
    }

    let _ = ctx.restore();
}

/// Cápsula de extremos semicirculares exactos.
fn append_capsule_path(ctx: &Context, x: f64, y: f64, w: f64, h: f64) {
    append_rounded_rect_path(ctx, x, y, w, h, (w * 0.5).min(h * 0.5));
}

/// Reflejo de cristal curvo de los widgets del Centro de Control (`cc_dnd::draw_crystal_glass_rim`)
/// en versión cápsula: capas emplumadas que siguen los bordes superior e inferior y se desvanecen
/// en los laterales, más intensas arriba que abajo.
fn draw_crystal_glass_rim(ctx: &Context, w: f64, h: f64, is_dark: bool, refraction_enabled: bool) {
    if w <= 4.0 || h <= 4.0 {
        return;
    }
    let reduce_transparency = malus_de_common::config::load_reduce_transparency();
    let effective_r = (w * 0.5).min(h * 0.5);
    let curve_span = (effective_r * 0.92).max(16.0).min(h * 0.44);
    let top_stop = (curve_span / h).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    let _ = ctx.save();
    append_capsule_path(ctx, 0.0, 0.0, w, h);
    ctx.clip();

    // 1. Velo interior sutil arriba y abajo (con refracción lo aporta el shader GPU)
    if !reduce_transparency && !refraction_enabled {
        let sheen = cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        let (ts, bs) = if is_dark { (0.055, 0.03) } else { (0.12, 0.06) };
        sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, ts);
        sheen.add_color_stop_rgba((top_stop * 0.68).min(0.45), 1.0, 1.0, 1.0, ts * 0.22);
        sheen.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
        sheen.add_color_stop_rgba((1.0 - top_stop * 0.55).max(0.55), 1.0, 1.0, 1.0, bs * 0.25);
        sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, bs);
        let _ = ctx.set_source(&sheen);
        ctx.rectangle(0.0, 0.0, w, h);
        let _ = ctx.fill();
    }

    // 2. Capas emplumadas + filo exterior
    let (top_peak, bot_peak) = if reduce_transparency {
        if is_dark { (0.14, 0.08) } else { (0.22, 0.14) }
    } else if refraction_enabled {
        if is_dark { (0.15, 0.11) } else { (0.20, 0.16) }
    } else if is_dark {
        (0.24, 0.15)
    } else {
        (0.34, 0.22)
    };
    let feather_layers: &[(f64, f64, f64)] = if refraction_enabled && !reduce_transparency {
        &[(1.10, 2.2, 0.24), (0.55, 0.85, 0.72)]
    } else {
        &[(1.80, 5.2, 0.22), (1.20, 3.0, 0.34), (0.75, 1.3, 0.52), (0.55, 0.9, 0.78)]
    };
    for &(inset, line_width, mult) in feather_layers {
        let iw = w - inset * 2.0;
        let ih = h - inset * 2.0;
        if iw <= 2.0 || ih <= 2.0 {
            continue;
        }
        append_capsule_path(ctx, inset, inset, iw, ih);
        let grad = cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        let tp = (top_peak * mult).min(1.0);
        let bp = (bot_peak * mult).min(1.0);
        grad.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, tp);
        grad.add_color_stop_rgba(top_stop * 0.39, 1.0, 1.0, 1.0, tp * 0.62);
        grad.add_color_stop_rgba(top_stop * 0.78, 1.0, 1.0, 1.0, tp * 0.12);
        grad.add_color_stop_rgba(top_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.28, 1.0, 1.0, 1.0, bp * 0.15);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.65, 1.0, 1.0, 1.0, bp * 0.65);
        grad.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, bp);
        ctx.set_line_width(line_width);
        let _ = ctx.set_source(&grad);
        let _ = ctx.stroke();
    }
    let _ = ctx.restore();
}

fn append_rounded_rect_path(ctx: &Context, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    ctx.new_sub_path();
    ctx.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    ctx.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    ctx.arc(x + r, y + h - r, r, FRAC_PI_2, std::f64::consts::PI);
    ctx.arc(x + r, y + r, r, std::f64::consts::PI, 3.0 * FRAC_PI_2);
    ctx.close_path();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osd_pill_is_top_right_below_menubar_with_stadium_capsule_shape() {
        let output_geo = Rectangle::new(Point::from((0, 0)), Size::from((1920, 1080)));
        let top = malus_de_common::config::TOP_BAR_HEIGHT;
        let usable_zone = Rectangle::new(Point::from((0, top)), Size::from((1920, 1080 - top)));
        let rect = compute_osd_logical_rect(output_geo, usable_zone);

        assert_eq!(rect.size, Size::from((264, 56)));
        assert!((OSD_CORNER_RADIUS - (OSD_HEIGHT as f64 * 0.5)).abs() < 1e-6);
        assert_eq!(OSD_SEGMENTS, 16);
        // Esquina superior derecha debajo del Top Bar (x = 1920 - 264 - 48 = 1608, y = 24 + 12 = 36)
        assert_eq!(rect.loc, Point::from((1608, top + 12)));
    }

    #[test]
    fn detect_volume_and_brightness_keys_by_keysym_and_raw_keycode() {
        let no_mods = ModifiersState::default();
        let shift_mods = ModifiersState {
            shift: true,
            ..Default::default()
        };

        // Por keysym directo
        assert_eq!(
            detect_media_key_action(
                keysyms::KEY_XF86AudioRaiseVolume.into(),
                &[],
                0,
                &no_mods
            ),
            Some(MediaKeyAction::VolumeUp { fine: false })
        );
        assert_eq!(
            detect_media_key_action(
                keysyms::KEY_XF86AudioLowerVolume.into(),
                &[],
                0,
                &shift_mods
            ),
            Some(MediaKeyAction::VolumeDown { fine: true })
        );
        assert_eq!(
            detect_media_key_action(keysyms::KEY_XF86AudioMute.into(), &[], 0, &no_mods),
            Some(MediaKeyAction::VolumeMute)
        );
        assert_eq!(
            detect_media_key_action(
                keysyms::KEY_XF86MonBrightnessUp.into(),
                &[],
                0,
                &no_mods
            ),
            Some(MediaKeyAction::BrightnessUp { fine: false })
        );
        assert_eq!(
            detect_media_key_action(
                keysyms::KEY_XF86MonBrightnessDown.into(),
                &[],
                0,
                &shift_mods
            ),
            Some(MediaKeyAction::BrightnessDown { fine: true })
        );

        // Cuando Shift hace que modified_sym sea NoSymbol pero raw_syms conserva el XF86 keysym
        assert_eq!(
            detect_media_key_action(
                keysyms::KEY_NoSymbol.into(),
                &[keysyms::KEY_XF86MonBrightnessUp.into()],
                0,
                &shift_mods
            ),
            Some(MediaKeyAction::BrightnessUp { fine: true })
        );

        // Por raw_keycode (evdev + 8) incluso sin keysym
        assert_eq!(
            detect_media_key_action(keysyms::KEY_NoSymbol.into(), &[], 123, &no_mods),
            Some(MediaKeyAction::VolumeUp { fine: false })
        );
        assert_eq!(
            detect_media_key_action(keysyms::KEY_NoSymbol.into(), &[], 122, &no_mods),
            Some(MediaKeyAction::VolumeDown { fine: false })
        );
        assert_eq!(
            detect_media_key_action(keysyms::KEY_NoSymbol.into(), &[], 233, &no_mods),
            Some(MediaKeyAction::BrightnessUp { fine: false })
        );
        assert_eq!(
            detect_media_key_action(keysyms::KEY_NoSymbol.into(), &[], 232, &no_mods),
            Some(MediaKeyAction::BrightnessDown { fine: false })
        );
    }

    #[test]
    fn parse_wpctl_volume_handles_normal_and_muted_output() {
        assert_eq!(
            parse_wpctl_volume_output("Volume: 0.65\n"),
            Some((65.0, false))
        );
        assert_eq!(
            parse_wpctl_volume_output("Volume: 0.40 [MUTED]\n"),
            Some((40.0, true))
        );
        assert_eq!(
            parse_wpctl_volume_output("Volume: 0.00 [MUTED]"),
            Some((0.0, true))
        );
    }

    #[test]
    fn key_repeat_fires_after_initial_delay_and_stops_on_release() {
        let mut state = MediaKeysState::new();
        let t0 = Instant::now();
        let action = MediaKeyAction::VolumeUp { fine: false };
        state.register_key_press(123, action, t0);
        assert!(state.has_active_repeat());

        // Antes del retardo inicial no repite
        assert_eq!(state.tick(t0 + Duration::from_millis(100)), None);

        // Tras superar REPEAT_INITIAL_DELAY dispara repetición
        assert_eq!(
            state.tick(t0 + REPEAT_INITIAL_DELAY + Duration::from_millis(5)),
            Some(action)
        );

        // Al soltar la tecla se detiene la repetición
        state.handle_key_release(123);
        assert!(!state.has_active_repeat());
        assert_eq!(
            state.tick(t0 + REPEAT_INITIAL_DELAY + Duration::from_millis(200)),
            None
        );
    }

    #[test]
    fn volume_and_brightness_keys_close_top_right_panels() {
        for action in [
            MediaKeyAction::VolumeUp { fine: false },
            MediaKeyAction::VolumeDown { fine: true },
            MediaKeyAction::VolumeMute,
            MediaKeyAction::MicMute,
            MediaKeyAction::BrightnessUp { fine: false },
            MediaKeyAction::BrightnessDown { fine: true },
            MediaKeyAction::BrightnessCycle,
            MediaKeyAction::KbdBrightnessUp { fine: false },
            MediaKeyAction::KbdBrightnessDown { fine: false },
            MediaKeyAction::KbdBrightnessToggle,
        ] {
            assert!(
                action.closes_top_right_panels(),
                "{action:?} debe cerrar el Centro de Control y la lista de notificaciones"
            );
        }

        for action in [
            MediaKeyAction::MediaPlayPause,
            MediaKeyAction::Calculator,
            MediaKeyAction::Search,
            MediaKeyAction::MissionControl,
        ] {
            assert!(
                !action.closes_top_right_panels(),
                "{action:?} no debe forzar cierre por OSD de volumen/brillo"
            );
        }
    }
}
