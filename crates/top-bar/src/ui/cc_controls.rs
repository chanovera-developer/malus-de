//! Los controles de la galería que no tienen tarjeta propia en `control_center`: qué dibujo llevan,
//! si están activos, si este equipo puede usarlos y qué hacen. Sirve igual para su tarjeta, para la
//! galería y para su icono en la barra de menús.

use gtk4::prelude::*;
use gtk4::{gio, Box as GtkBox, Button, GestureClick, Label, Orientation};
use malus_de_common::accessibility::AccessibilityConfig;
use malus_de_common::apps::DesktopAppEntry;
use malus_de_common::config::{ControlCenterConfig, ControlWidgetKind, DockConfig, MenuBarConfig};
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{CaptureStart, IpcClient, IpcMessage, WindowPlace};
use malus_de_common::night_shift::NightShiftConfig;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::services::brightness::BrightnessService;
use crate::services::{background_sounds, clock, keyboard_light, voice_note};
use crate::ui::cc_art::Art;
use crate::ui::cc_glyphs::{CcGlyph, Glyph};
use crate::ui::cc_panel::open_settings;
use crate::ui::cc_tiles::{keyboard_tile, ButtonTile, CircleTile};
use crate::services::battery;
use crate::ui::power_profile::{self, PowerMode};

/// Lo que tarda el Centro de Control en irse: lo que actúa sobre la pantalla espera a que no se vea.
pub const AFTER_CLOSE: Duration = Duration::from_millis(420);

thread_local! {
    static POWER_MODE: Cell<PowerMode> = const { Cell::new(PowerMode::Balanced) };
    /// Tarjetas e iconos que muestran un estado; se retiran solos al destruirse (`false`).
    static VIEWS: RefCell<Vec<(ControlWidgetKind, View)>> = const { RefCell::new(Vec::new()) };
    static CALCULATOR: RefCell<Option<(Instant, Option<PathBuf>)>> = const { RefCell::new(None) };
}

type View = Rc<dyn Fn() -> bool>;

/// Cómo está un control ahora mismo.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub glyph: Glyph,
    /// `None` si no es de activar y desactivar.
    pub on: Option<bool>,
    /// Segunda línea, si dice algo más que «Activado».
    pub detail: Option<String>,
}

/// Dibujo de un control en la galería, sin mirar su estado.
pub fn glyph(kind: ControlWidgetKind) -> Glyph {
    use ControlWidgetKind::*;
    Glyph::Art(match kind {
        Wifi => return Glyph::Wifi(3),
        Bluetooth => return Glyph::Bluetooth,
        AirDrop => return Glyph::AirDrop,
        NowPlaying => return Glyph::Play,
        StageManager => return Glyph::StageManager,
        ScreenMirroring => return Glyph::Mirror,
        DarkMode => return Glyph::DarkMode,
        DesktopFinder => return Glyph::Desktop,
        Focus => return Glyph::Moon,
        Display => return Glyph::SunBig,
        Sound => return Glyph::SpeakerWaves(3),
        Clipboard => return Glyph::Clipboard,
        NightShift => return Glyph::NightShift,
        TrueTone => return Glyph::TrueTone,
        PowerProfile => Art::Gauge(2),
        Battery => Art::Battery(80, false),
        OpenApp => Art::OpenApp,
        RunShortcut => Art::Shortcut,
        MenuBarCollection => Art::MenuBar,
        LockScreen => Art::Padlock,
        ScreenSaver => Art::ScreenSaver,
        SleepDisplays => Art::ScreenSleep,
        FastUserSwitching => Art::Person,
        CaptureToolbar => Art::CaptureToolbar,
        CaptureCustom => Art::CaptureCustom,
        CaptureScreen => Art::CaptureScreen,
        CaptureSelection => Art::CaptureSelection,
        RecordCustom => Art::RecordCustom,
        RecordScreen => Art::RecordScreen,
        RecordSelection => Art::RecordSelection,
        HomeScene | Home => Art::House,
        TileLeftRight => Art::TileHalves,
        TileLeftQuarters => Art::TileLeftQuarters,
        TileQuarters => Art::TileQuarters,
        MissionControl => Art::MissionControl,
        ShowDesktop => Art::ShowDesktop,
        DockAutoHide => Art::HideDock,
        AppWindows => Art::AppWindows,
        QuickNote => Art::Note,
        VoiceNote => Art::Waveform,
        Alarm => Art::Alarm,
        Stopwatch => Art::Stopwatch,
        Timer => Art::Timer,
        IdentifyMusic => Art::MusicNote,
        KeyboardBrightness => Art::KeyboardLight,
        Calculator => Art::Calculator,
        PrintCenter => Art::Printer,
        VoiceShortcuts => Art::SpokenShortcut,
        A11yShortcuts => Art::Accessibility,
        LiveSpeech => Art::SpeechBubble,
        BackgroundSounds => Art::BackgroundWaves,
        Hearing => Art::Ear,
        LiveCaptions => Art::Captions,
        FullKeyboardAccess => Art::Keyboard,
        VoiceControl => Art::Microphone,
        HeadPointer => Art::HeadPointer,
        OnScreenKeyboard => Art::ScreenKeyboard,
        SlowKeys => Art::SlowKeys,
        MouseKeys => Art::MouseKeys,
        StickyKeys => Art::StickyKeys,
        ColorFilters => Art::ColorFilters,
        HoverText => Art::HoverText,
        DimFlashing => Art::DimLights,
        IncreaseContrast => Art::Contrast,
        HoverTyping => Art::HoverTyping,
        SmartInvert => Art::SmartInvert,
        InvertColors => Art::Invert,
        ShowBorders => Art::Borders,
        ReduceMotion => Art::Motion,
        ReduceTransparency => Art::Transparency,
        ScreenReader => Art::ScreenReader,
        Zoom => Art::Zoom,
    })
}

fn has_program(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
}

/// Lanzador de la calculadora que haya. Recorre todos los `.desktop`: se recuerda un rato.
fn calculator() -> Option<PathBuf> {
    let known = CALCULATOR.with_borrow(Clone::clone);
    if let Some((_, app)) = known.filter(|(at, _)| at.elapsed() < Duration::from_secs(30)) {
        return app;
    }
    let is_calculator =
        |app: &DesktopAppEntry| app.categories.split(';').any(|c| c == "Calculator");
    let app = malus_de_common::apps::index_applications()
        .into_iter()
        .find(is_calculator)
        .map(|app| app.desktop_file);
    CALCULATOR.set(Some((Instant::now(), app.clone())));
    app
}

/// Por qué no se puede usar un control, si no se puede.
pub fn unavailable_reason(kind: ControlWidgetKind) -> Option<&'static str> {
    use ControlWidgetKind::*;
    if !kind.is_implemented() {
        return Some(t("cc_editor.card_pending_tooltip"));
    }
    let missing = match kind {
        Battery if battery::latest().battery.is_none() => "cc_editor.card_no_battery",
        KeyboardBrightness if keyboard_light::device().is_none() => "cc_editor.card_no_kbd_light",
        Calculator if calculator().is_none() => "cc_editor.card_no_calculator",
        ScreenReader if !has_program("orca") => "cc_editor.card_no_orca",
        _ => return None,
    };
    Some(t(missing))
}

/// Submenú que abre un control en el Centro de Control.
pub fn panel(kind: ControlWidgetKind) -> Option<&'static str> {
    use ControlWidgetKind::*;
    Some(match kind {
        PowerProfile => "power",
        Battery => "battery",
        Timer => "timer",
        Stopwatch => "stopwatch",
        Alarm => "alarm",
        OpenApp => "open_app",
        _ => return None,
    })
}

/// Si pulsarlo cierra el Centro de Control: lo que se lleva la pantalla o abre otra cosa. Los de
/// activar y desactivar lo dejan abierto, para ver cómo quedan.
pub fn closes_panel(kind: ControlWidgetKind) -> bool {
    state(kind).on.is_none()
}

/// Si el clic abre su submenú. «Abrir app» solo hasta que se elige cuál.
pub fn opens_panel(kind: ControlWidgetKind) -> bool {
    panel(kind).is_some() && (kind != ControlWidgetKind::OpenApp || chosen_app().is_none())
}

fn battery_detail(level: u8, status: &str) -> String {
    let status = match status.to_ascii_lowercase().as_str() {
        "charging" => t("tray.battery_status_charging"),
        "full" => t("tray.battery_status_full"),
        _ => return format!("{level}%"),
    };
    format!("{level}% · {status}")
}

fn chosen_app() -> Option<DesktopAppEntry> {
    let path = ControlCenterConfig::load().open_app?;
    malus_de_common::apps::parse_desktop_file_any(&path)
}

pub fn state(kind: ControlWidgetKind) -> State {
    use ControlWidgetKind::*;
    let accessibility = AccessibilityConfig::load;
    let mut state = State { glyph: glyph(kind), on: None, detail: None };
    state.on = Some(match kind {
        PowerProfile => {
            let mode = POWER_MODE.get();
            state.glyph = power_glyph(mode);
            state.detail = Some(mode.label().to_string());
            mode == PowerMode::Performance
        }
        Battery => {
            if let Some(pack) = battery::latest().battery {
                state.glyph = Glyph::Art(Art::Battery(pack.level, pack.charging()));
                state.detail = Some(battery_detail(pack.level, &pack.status));
            } else {
                state.glyph = Glyph::Art(Art::Battery(0, false));
                state.detail = Some(t("cc_editor.card_no_battery").into());
            }
            false
        }
        Timer => {
            state.detail = clock::timer_left().map(clock::format_secs);
            state.detail.is_some()
        }
        Stopwatch => {
            let elapsed = clock::stopwatch_elapsed();
            state.detail = (!elapsed.is_zero()).then(|| clock::format_secs(elapsed.as_secs()));
            clock::stopwatch_running()
        }
        Alarm => {
            let alarm = clock::alarm();
            state.detail = alarm.enabled.then(|| alarm.label());
            alarm.enabled
        }
        VoiceNote => {
            let on = voice_note::is_recording();
            state.detail = on.then(|| t("control_center.voice_note_recording").to_string());
            on
        }
        NightShift => NightShiftConfig::load().is_active(),
        DockAutoHide => DockConfig::load_or_create_default().auto_hide,
        BackgroundSounds => accessibility().background_sounds,
        IncreaseContrast => accessibility().increase_contrast,
        InvertColors => accessibility().invert_colors,
        ReduceMotion => accessibility().reduce_motion,
        OnScreenKeyboard => accessibility().onscreen_keyboard,
        ScreenReader => accessibility().voiceover_enabled,
        ReduceTransparency => malus_de_common::config::load_reduce_transparency(),
        OpenApp => {
            state.detail = chosen_app().map(|app| app.name);
            return state;
        }
        _ => return state,
    });
    state
}

pub fn power_glyph(mode: PowerMode) -> Glyph {
    Glyph::Art(match mode {
        PowerMode::Performance => Art::Gauge(2),
        PowerMode::Balanced => Art::Gauge(1),
        PowerMode::PowerSaver => Art::Leaf,
    })
}

pub fn power_mode() -> PowerMode {
    POWER_MODE.get()
}

/// Lee de nuevo el modo de rendimiento y lo muestra donde haga falta.
pub fn sync_power_mode() {
    glib::MainContext::default().spawn_local(async {
        if let Some(mode) = power_profile::sync_mode().await {
            if POWER_MODE.replace(mode) != mode {
                refresh();
            }
        }
    });
}

pub fn set_power_mode(mode: PowerMode) {
    POWER_MODE.set(mode);
    refresh();
    glib::MainContext::default().spawn_local(async move {
        power_profile::set_mode(mode).await;
        // El servicio puede negarse (equipo caliente, sin permiso): se muestra lo que quede.
        sync_power_mode();
    });
}

/// Llama a `view` ahora y cada vez que `kind` pueda haber cambiado, hasta que devuelva `false`.
pub fn watch(kind: ControlWidgetKind, view: impl Fn() -> bool + 'static) {
    if view() {
        VIEWS.with_borrow_mut(|views| views.push((kind, Rc::new(view))));
    }
}

/// Pone al día todas las tarjetas e iconos.
pub fn refresh() {
    refresh_only(|_| true);
}

pub fn refresh_battery() {
    refresh_only(|kind| kind == ControlWidgetKind::Battery);
}

fn refresh_only(wanted: impl Fn(ControlWidgetKind) -> bool) {
    let views = VIEWS.with_borrow(Clone::clone);
    for (_, view) in views.into_iter().filter(|(kind, _)| wanted(*kind)) {
        if !view() {
            VIEWS.with_borrow_mut(|views| views.retain(|(_, other)| !Rc::ptr_eq(other, &view)));
        }
    }
}

fn send(message: IpcMessage) {
    if let Err(err) = IpcClient::send_command(message) {
        tracing::error!("El compositor no recibió la orden de un control: {err}");
    }
}

fn spawn(program: &str, args: &[&str]) {
    let mut command = Command::new(malus_de_common::paths::binary(program));
    malus_de_common::config::set_cursor_environment(&mut command);
    match command.args(args).spawn() {
        // Sin `wait` quedaría un proceso zombi al terminar.
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(err) => tracing::error!("No se pudo abrir {program}: {err}"),
    }
}

fn open_app(path: &std::path::Path) {
    if let Err(err) = malus_de_common::apps::spawn_desktop_entry_path(path) {
        tracing::error!("No se pudo abrir {}: {err}", path.display());
    }
}

/// Cambia un ajuste de accesibilidad y devuelve su valor nuevo.
fn flip(field: impl FnOnce(&mut AccessibilityConfig) -> &mut bool) -> bool {
    let mut cfg = AccessibilityConfig::load();
    let value = field(&mut cfg);
    *value = !*value;
    let now = *value;
    cfg.save();
    now
}

/// Los ajustes de escritorio que leen GTK y el compositor. GLib aborta si falta el esquema o la clave.
fn desktop_setting(schema: &str, key: &str) -> Option<gio::Settings> {
    if !gio::SettingsSchemaSource::default()?.lookup(schema, true)?.has_key(key) {
        return None;
    }
    Some(gio::Settings::new(schema))
}

const A11Y_SCHEMA: &str = "org.gnome.desktop.a11y.interface";

/// Hace lo del control; en los de activar y desactivar, lo cambia.
pub fn run(kind: ControlWidgetKind) {
    use ControlWidgetKind::*;
    if unavailable_reason(kind).is_some() {
        return;
    }
    match kind {
        PowerProfile => set_power_mode(POWER_MODE.get().next()),
        Battery => open_settings("battery"),
        Timer => {
            if clock::timer_left().is_some() {
                clock::stop_timer();
            } else {
                clock::start_timer(5 * 60);
            }
        }
        Stopwatch => clock::toggle_stopwatch(),
        Alarm => {
            let alarm = clock::alarm();
            clock::set_alarm(clock::Alarm { enabled: !alarm.enabled, ..alarm });
        }
        OpenApp => match chosen_app() {
            Some(app) => open_app(&app.desktop_file),
            None => send(IpcMessage::ToggleCanopyApps),
        },
        LockScreen => spawn("malus-de-session-lock", &[]),
        SleepDisplays => {
            // Con el ratón aún en movimiento se volverían a encender.
            glib::timeout_add_local_once(AFTER_CLOSE, || send(IpcMessage::SleepDisplays));
        }
        FastUserSwitching => switch_user(),
        CaptureToolbar => send(IpcMessage::OpenCaptureTools { start: CaptureStart::Last }),
        CaptureCustom => send(IpcMessage::OpenCaptureTools { start: CaptureStart::Area }),
        CaptureScreen => spawn("malus-de-screenshot", &["--mode", "full"]),
        CaptureSelection => spawn("malus-de-screenshot", &["--mode", "area"]),
        RecordCustom => send(IpcMessage::OpenCaptureTools { start: CaptureStart::RecordScreen }),
        RecordScreen => spawn("malus-de-screenshot", &["--mode", "record"]),
        RecordSelection => send(IpcMessage::OpenCaptureTools { start: CaptureStart::RecordArea }),
        TileLeftRight => send(IpcMessage::PlaceActiveWindow { to: WindowPlace::LeftAndRight }),
        TileLeftQuarters => {
            send(IpcMessage::PlaceActiveWindow { to: WindowPlace::LeftAndQuarters });
        }
        TileQuarters => send(IpcMessage::PlaceActiveWindow { to: WindowPlace::Quarters }),
        MissionControl => send(IpcMessage::ToggleMissionControl),
        ShowDesktop => send(IpcMessage::ToggleShowDesktop),
        AppWindows => send(IpcMessage::ToggleAppExpose),
        DockAutoHide => {
            let mut dock = DockConfig::load_or_create_default();
            dock.auto_hide = !dock.auto_hide;
            match dock.save() {
                Ok(()) => send(IpcMessage::ReloadDockConfig),
                Err(err) => tracing::error!("No se pudo guardar el Dock: {err}"),
            }
        }
        QuickNote => {
            if let Err(err) = quick_note() {
                tracing::error!("No se pudo crear la nota: {err}");
            }
        }
        VoiceNote => voice_note::toggle(),
        NightShift => BrightnessService::set_night_shift(!NightShiftConfig::load().is_active()),
        Calculator => {
            if let Some(path) = calculator() {
                open_app(&path);
            }
        }
        PrintCenter => open_settings("printers"),
        A11yShortcuts => open_settings("a11y-shortcut"),
        LiveSpeech => open_settings("a11y-live-speech"),
        Hearing => open_settings("a11y-audio"),
        BackgroundSounds => {
            flip(|cfg| &mut cfg.background_sounds);
            background_sounds::sync();
        }
        IncreaseContrast => {
            let on = flip(|cfg| &mut cfg.increase_contrast);
            if let Some(settings) = desktop_setting(A11Y_SCHEMA, "high-contrast") {
                let _ = settings.set_boolean("high-contrast", on);
            }
        }
        InvertColors => {
            flip(|cfg| &mut cfg.invert_colors);
            send(IpcMessage::ReloadDisplayBrightness);
        }
        ReduceMotion => {
            let on = flip(|cfg| &mut cfg.reduce_motion);
            malus_de_common::config::sync_reduce_motion(on);
            if let Some(settings) = desktop_setting(A11Y_SCHEMA, "reduced-motion") {
                let _ = settings.set_string("reduced-motion", if on { "reduce" } else { "no-preference" });
            }
            if let Some(settings) = desktop_setting("org.gnome.desktop.interface", "enable-animations") {
                let _ = settings.set_boolean("enable-animations", !on);
            }
            if let Some(settings) = gtk4::Settings::default() {
                settings.set_gtk_enable_animations(!on);
            }
        }
        ReduceTransparency => {
            let on = !malus_de_common::config::load_reduce_transparency();
            if let Err(err) = malus_de_common::config::save_reduce_transparency(on) {
                tracing::error!("No se pudo guardar «Reducir transparencia»: {err}");
                return;
            }
            malus_de_common::config::sync_system_appearance(
                malus_de_common::config::is_dark_mode_active(),
            );
            send(IpcMessage::LiquidGlassOpacityChanged {
                opacity: malus_de_common::config::load_liquid_glass_opacity(),
            });
        }
        OnScreenKeyboard => {
            let on = flip(|cfg| &mut cfg.onscreen_keyboard);
            if let Some(settings) =
                desktop_setting("org.gnome.desktop.a11y.applications", "screen-keyboard-enabled")
            {
                let _ = settings.set_boolean("screen-keyboard-enabled", on);
            }
            send(IpcMessage::SetOnScreenKeyboard { visible: on });
        }
        ScreenReader => {
            let on = flip(|cfg| &mut cfg.voiceover_enabled);
            if let Some(settings) = desktop_setting("org.gnome.desktop.a11y.applications", "screen-reader-enabled") {
                let _ = settings.set_boolean("screen-reader-enabled", on);
            }
            if on {
                spawn("orca", &[]);
            } else {
                spawn("pkill", &["-x", "orca"]);
            }
        }
        _ => {}
    }
    refresh();
}

/// Abre una nota rápida en la app Notas de Malus DE (con respaldo a `Documentos/Notas` si no está instalada).
fn quick_note() -> std::io::Result<()> {
    let mut cmd = std::process::Command::new("malus-de-notes");
    cmd.arg("--quick");
    malus_de_common::config::apply_isolated_environment(&mut cmd);
    match cmd.spawn() {
        Ok(_) => return Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let dir = glib::user_special_dir(glib::UserDirectory::Documents)
        .unwrap_or_else(glib::home_dir)
        .join(t("control_center.notes_folder"));
    std::fs::create_dir_all(&dir)?;
    let name = malus_de_common::screenshot::dated_file_name(t("control_center.note_name"));
    let path = dir.join(format!("{name}.txt"));
    std::fs::OpenOptions::new().append(true).create(true).open(&path)?;
    let file = gio::File::for_path(&path);
    let editor = gio::AppInfo::default_for_type("text/plain", false);
    let opened = match editor {
        Some(app) => app.launch(&[file], gio::AppLaunchContext::NONE),
        None => gio::AppInfo::launch_default_for_uri(&file.uri(), gio::AppLaunchContext::NONE),
    };
    opened.map_err(std::io::Error::other)
}

/// Bloquea la sesión y lleva a la pantalla de inicio de sesión, si el gestor de acceso lo permite.
fn switch_user() {
    spawn("malus-de-session-lock", &["--user-switch"]);
    glib::MainContext::default().spawn_local(async {
        let Ok(bus) = malus_de_common::dbus::system().await else {
            return;
        };
        // LightDM y SDDM dicen en esta variable cuál es su puesto; GDM no usa esa interfaz.
        let seat = std::env::var("XDG_SEAT_PATH")
            .unwrap_or_else(|_| "/org/freedesktop/DisplayManager/Seat0".to_string());
        let greeter = bus
            .call_method(
                Some("org.freedesktop.DisplayManager"),
                seat.as_str(),
                Some("org.freedesktop.DisplayManager.Seat"),
                "SwitchToGreeter",
                &(),
            )
            .await;
        if greeter.is_ok() {
            return;
        }
        let transient = bus
            .call_method(
                Some("org.gnome.DisplayManager"),
                "/org/gnome/DisplayManager/LocalDisplayFactory",
                Some("org.gnome.DisplayManager.LocalDisplayFactory"),
                "CreateTransientDisplay",
                &(),
            )
            .await;
        if transient.is_err() {
            tracing::info!("Sin gestor de acceso que cambie de usuario: solo se bloquea la sesión");
        }
    });
}

/// Una tarjeta ya montada: su superficie, de dónde se arrastra y qué hacer al cambiar de tamaño.
pub struct Tile {
    pub surface: gtk4::Widget,
    pub drag_from: gtk4::Widget,
    pub on_span: Rc<dyn Fn((u8, u8))>,
}

/// Tarjeta de un control de este módulo. `press` y `menu` son el clic y el clic derecho.
pub fn build_tile(kind: ControlWidgetKind, press: Rc<dyn Fn()>, menu: Rc<dyn Fn()>) -> Tile {
    let es = malus_de_common::is_spanish_locale();
    let (full, short) = (kind.display_name(es), kind.tile_name(es));
    let tile = match kind {
        ControlWidgetKind::KeyboardBrightness => {
            let tile = keyboard_tile(keyboard_light::level());
            tile.scale.connect_value_changed(|scale| keyboard_light::set_level(scale.value()));
            return Tile {
                surface: tile.surface.clone().upcast(),
                drag_from: tile.header.clone().upcast(),
                on_span: Rc::new(move |span| tile.set_span(span)),
            };
        }
        ControlWidgetKind::PowerProfile | ControlWidgetKind::Battery => {
            let tile = ButtonTile::new(glyph(kind), short, "");
            tile.button.set_tooltip_text(Some(full));
            tile.button.connect_clicked(move |_| press());
            let (view, last) = (tile.clone(), Cell::new(None));
            watch(kind, move || {
                let now = state(kind);
                if kind == ControlWidgetKind::Battery {
                    view.button.set_tooltip_text(Some(unavailable_reason(kind).unwrap_or(full)));
                }
                if last.replace(Some(now.glyph)) != Some(now.glyph) {
                    view.set_icon(&CcGlyph::new(now.glyph, 0.8).area, now.on == Some(true), false);
                }
                view.sub.set_label(now.detail.as_deref().unwrap_or_default());
                true
            });
            Tile {
                surface: tile.button.clone().upcast(),
                drag_from: tile.button.clone().upcast(),
                on_span: Rc::new(move |span| tile.set_span(span)),
            }
        }
        _ => {
            let tile = CircleTile::new(glyph(kind), short, full);
            tile.button.connect_clicked(move |_| press());
            let view = tile.clone();
            watch(kind, move || {
                let now = state(kind);
                view.show(now.on, now.detail.as_deref());
                true
            });
            let sized = tile.clone();
            Tile {
                surface: tile.button.clone().upcast(),
                drag_from: tile.button.upcast(),
                on_span: Rc::new(move |span| sized.set_span(span)),
            }
        }
    };
    let click = GestureClick::new();
    click.set_button(3);
    click.connect_released(move |_, _, _, _| menu());
    tile.surface.add_controller(click);
    tile
}

/// Iconos de `MenuBarConfig::pinned_controls` y la función que los pone al día.
pub fn pinned_icons(on_drag: Rc<dyn Fn()>) -> (GtkBox, Rc<dyn Fn()>) {
    let row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(4).build();
    let shown: Rc<RefCell<Vec<ControlWidgetKind>>> = Rc::default();
    let sync = {
        let row = row.clone();
        Rc::new(move || {
            let wanted: Vec<_> = MenuBarConfig::load()
                .pinned_controls
                .into_iter()
                .filter(|&kind| unavailable_reason(kind).is_none())
                .collect();
            if *shown.borrow() == wanted {
                return;
            }
            while let Some(child) = row.first_child() {
                row.remove(&child);
            }
            for &kind in &wanted {
                row.append(&pinned_icon(kind, on_drag.clone()));
            }
            row.set_visible(!wanted.is_empty());
            *shown.borrow_mut() = wanted;
        })
    };
    sync();
    (row, sync)
}

fn pinned_icon(kind: ControlWidgetKind, on_drag: Rc<dyn Fn()>) -> Button {
    let icon = CcGlyph::plain(glyph(kind), 0.72);
    let time = Label::builder().css_classes(["cc-tile-subtitle"]).visible(false).build();
    let content = GtkBox::builder().orientation(Orientation::Horizontal).spacing(4).build();
    content.append(&icon.area);
    content.append(&time);
    let button = Button::builder()
        .css_classes(["network-pill", "topbar-btn"])
        .has_frame(false)
        .child(&content)
        .build();
    button.connect_clicked(move |_| run(kind));
    crate::ui::cc_dnd::attach_drag_source(
        &button,
        crate::ui::cc_dnd::DragPayload::FromTray(kind),
        Some(on_drag),
        None,
    );
    let weak = button.downgrade();
    watch(kind, move || {
        let Some(button) = weak.upgrade() else {
            return false;
        };
        let now = state(kind);
        let name = kind.display_name(malus_de_common::is_spanish_locale());
        let status = now.detail.clone().or_else(|| {
            now.on.map(|on| t(if on { "control_center.on" } else { "control_center.off" }).to_string())
        });
        button.set_tooltip_text(Some(&status.map_or_else(
            || name.to_string(),
            |status| tf("control_center.name_and_state", &[("name", name), ("state", &status)]),
        )));
        // Lo desactivado se atenúa; lo que solo hace algo, no.
        icon.area.set_opacity(if now.on == Some(false) { 0.55 } else { 1.0 });
        let ticking = kind == ControlWidgetKind::Stopwatch && now.on == Some(true);
        time.set_visible(ticking);
        time.set_label(now.detail.as_deref().unwrap_or_default());
        true
    });
    button
}

/// Arranca lo que vive con la barra: el reloj avisa de cada segundo y los sonidos de fondo siguen
/// a los ajustes.
pub fn init() {
    clock::on_change(|| {
        use ControlWidgetKind::{Alarm, Stopwatch, Timer};
        refresh_only(|kind| matches!(kind, Alarm | Stopwatch | Timer));
        true
    });
    background_sounds::watch();
    sync_power_mode();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_offered_does_something() {
        for &kind in ControlWidgetKind::ALL {
            if !kind.is_implemented() {
                assert!(unavailable_reason(kind).is_some(), "{kind:?}");
                assert!(panel(kind).is_none(), "{kind:?}");
            }
        }
    }

    #[test]
    fn the_battery_only_explains_what_is_not_obvious() {
        assert_eq!(battery_detail(80, "Discharging"), "80%");
        assert!(battery_detail(80, "Charging").starts_with("80% · "));
    }
}
