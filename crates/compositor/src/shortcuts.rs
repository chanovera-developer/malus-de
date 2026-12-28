use crate::state::MalusState;
use smithay::backend::input::KeyState;
use smithay::input::keyboard::{keysyms, KeyboardHandle, Keycode, Keysym, ModifiersState};
use smithay::utils::{Serial, SERIAL_COUNTER};
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::time::Instant;
use tracing::info;

/// Keycode XKB (`evdev + 8`) de `Control_L` (evdev 29 -> XKB 37).
const XKB_KEYCODE_CONTROL_L: u32 = 29 + 8;
/// Keycode XKB (`evdev + 8`) de `Shift_L` (evdev 42 -> XKB 50).
const XKB_KEYCODE_SHIFT_L: u32 = 42 + 8;
/// Keycode XKB (`evdev + 8`) de `L` (evdev 38 -> XKB 46), usado para `⌘K -> Ctrl+L` en terminal.
const XKB_KEYCODE_L: u32 = 38 + 8;
const XKB_KEYCODE_V: u32 = 47 + 8;

/// Pulsación sintética de pegar (Ctrl+V, o Ctrl+Mayús+V en terminales) hacia la ventana con
/// el foco, sin pasar por los atajos del compositor. Los modificadores físicos se restauran.
pub fn send_synthetic_paste(
    state: &mut MalusState,
    keyboard: &KeyboardHandle<MalusState>,
    terminal: bool,
) {
    let real_mods = keyboard.modifier_state();
    let mut synth = real_mods;
    synth.ctrl = true;
    synth.shift = terminal;
    synth.alt = false;
    synth.logo = false;
    // Mismo reloj que los eventos de libinput (monótono, en ms).
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    let time = (ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000) as u32;
    let key = |state: &mut MalusState, code: u32, key_state: KeyState, mods_changed: bool| {
        keyboard.input_forward(
            state,
            Keycode::new(code),
            key_state,
            SERIAL_COUNTER.next_serial(),
            time,
            mods_changed,
        );
    };
    keyboard.set_modifier_state(synth);
    key(state, XKB_KEYCODE_CONTROL_L, KeyState::Pressed, true);
    if terminal {
        key(state, XKB_KEYCODE_SHIFT_L, KeyState::Pressed, false);
    }
    key(state, XKB_KEYCODE_V, KeyState::Pressed, false);
    key(state, XKB_KEYCODE_V, KeyState::Released, false);
    keyboard.set_modifier_state(real_mods);
    if terminal {
        key(state, XKB_KEYCODE_SHIFT_L, KeyState::Released, false);
    }
    key(state, XKB_KEYCODE_CONTROL_L, KeyState::Released, true);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RemappedPressedKey {
    out_keycode: Keycode,
    added_shift: bool,
}

#[derive(Debug, Default)]
pub struct CommandRemapState {
    suppressed_super_keys: HashSet<Keycode>,
    remapped_pressed_keys: HashMap<Keycode, RemappedPressedKey>,
    synthetic_ctrl_count: usize,
    synthetic_shift_count: usize,
}

impl CommandRemapState {
    pub fn clear(&mut self) {
        self.suppressed_super_keys.clear();
        self.remapped_pressed_keys.clear();
        self.synthetic_ctrl_count = 0;
        self.synthetic_shift_count = 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppCommandRemap {
    pub out_keycode: Keycode,
    pub add_shift: bool,
    pub is_close_hint: bool,
}

enum KeyDecision {
    Intercept,
    ForwardRaw,
    ForwardRemappedPress {
        out_keycode: Keycode,
        add_shift: bool,
        real_mods: ModifiersState,
    },
    ForwardRemappedRelease {
        out_keycode: Keycode,
        sent_shift: bool,
        real_mods: ModifiersState,
    },
}

/// Detecta si el `app_id` / `WM_CLASS` corresponde a un emulador de terminal Linux donde
/// copiar/pegar y pestañas usan `Ctrl+Shift+...` para dejar `Ctrl+C` libre como `SIGINT`.
pub fn is_terminal_app_id(app_id: &str) -> bool {
    let lower = app_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const TERMINALS: &[&str] = &[
        "dev.malus.terminal",
        "malus-de-terminal",
        "ptyxis",
        "gnome-terminal",
        "alacritty",
        "kitty",
        "wezterm",
        "foot",
        "konsole",
        "terminator",
        "tilix",
        "xterm",
        "xfce4-terminal",
        "ghostty",
        "rio",
        "contour",
        "blackbox",
        "mate-terminal",
        "lxterminal",
        "urxvt",
        "st-256color",
    ];
    TERMINALS.iter().any(|term| lower.contains(term))
}

pub fn is_super_keysym(sym: Keysym, raw_syms: &[Keysym]) -> bool {
    matches!(
        sym.raw(),
        keysyms::KEY_Super_L | keysyms::KEY_Super_R | keysyms::KEY_Meta_L | keysyms::KEY_Meta_R
    ) || raw_syms.iter().any(|s| {
        matches!(
            s.raw(),
            keysyms::KEY_Super_L
                | keysyms::KEY_Super_R
                | keysyms::KEY_Meta_L
                | keysyms::KEY_Meta_R
        )
    })
}

fn is_alt_or_super_modifier_sym(sym: Keysym, raw_syms: &[Keysym]) -> bool {
    is_super_keysym(sym, raw_syms)
        || matches!(sym.raw(), keysyms::KEY_Alt_L | keysyms::KEY_Alt_R)
        || raw_syms
            .iter()
            .any(|s| matches!(s.raw(), keysyms::KEY_Alt_L | keysyms::KEY_Alt_R))
}

/// Determina si una pulsación con `Super` (sin `Ctrl` ni `Alt`) debe traducirse a un comando
/// de aplicación Linux (`Ctrl + tecla`, o `Ctrl + Shift + tecla` en terminales).
pub fn resolve_app_command_remap(
    sym: Keysym,
    raw_keycode: Keycode,
    has_shift: bool,
    is_terminal: bool,
) -> Option<AppCommandRemap> {
    let raw = sym.raw();
    if is_terminal {
        return match raw {
            // En terminal: ⌘C / ⌘V / ⌘T / ⌘W / ⌘N / ⌘F -> Ctrl+Shift+... (deja Ctrl+C intacto para SIGINT)
            keysyms::KEY_c
            | keysyms::KEY_C
            | keysyms::KEY_v
            | keysyms::KEY_V
            | keysyms::KEY_t
            | keysyms::KEY_T
            | keysyms::KEY_n
            | keysyms::KEY_N
            | keysyms::KEY_f
            | keysyms::KEY_F => Some(AppCommandRemap {
                out_keycode: raw_keycode,
                add_shift: !has_shift,
                is_close_hint: false,
            }),
            keysyms::KEY_w | keysyms::KEY_W => Some(AppCommandRemap {
                out_keycode: raw_keycode,
                add_shift: !has_shift,
                is_close_hint: true,
            }),
            // ⌘K en terminal -> Ctrl+L (limpiar pantalla estilo macOS Terminal)
            keysyms::KEY_k | keysyms::KEY_K if !has_shift => Some(AppCommandRemap {
                out_keycode: Keycode::new(XKB_KEYCODE_L),
                add_shift: false,
                is_close_hint: false,
            }),
            // Zoom y preferencias en terminal
            keysyms::KEY_plus
            | keysyms::KEY_equal
            | keysyms::KEY_minus
            | keysyms::KEY_underscore
            | keysyms::KEY_KP_Add
            | keysyms::KEY_KP_Subtract
            | keysyms::KEY_0
            | keysyms::KEY_comma => Some(AppCommandRemap {
                out_keycode: raw_keycode,
                add_shift: false,
                is_close_hint: false,
            }),
            _ => None,
        };
    }

    match raw {
        // ⌘W -> Ctrl+W (cierra pestaña o ventana en la app y registra hint para Hoyo Negro si cierra ventana)
        keysyms::KEY_w | keysyms::KEY_W => Some(AppCommandRemap {
            out_keycode: raw_keycode,
            add_shift: false,
            is_close_hint: true,
        }),
        // Atajos estándar de edición, navegación y pestañas estilo macOS
        keysyms::KEY_a
        | keysyms::KEY_A
        | keysyms::KEY_b
        | keysyms::KEY_B
        | keysyms::KEY_c
        | keysyms::KEY_C
        | keysyms::KEY_d
        | keysyms::KEY_D
        | keysyms::KEY_e
        | keysyms::KEY_E
        | keysyms::KEY_f
        | keysyms::KEY_F
        | keysyms::KEY_g
        | keysyms::KEY_G
        | keysyms::KEY_i
        | keysyms::KEY_I
        | keysyms::KEY_j
        | keysyms::KEY_J
        | keysyms::KEY_k
        | keysyms::KEY_K
        | keysyms::KEY_l
        | keysyms::KEY_L
        | keysyms::KEY_n
        | keysyms::KEY_N
        | keysyms::KEY_o
        | keysyms::KEY_O
        | keysyms::KEY_p
        | keysyms::KEY_P
        | keysyms::KEY_r
        | keysyms::KEY_R
        | keysyms::KEY_s
        | keysyms::KEY_S
        | keysyms::KEY_t
        | keysyms::KEY_T
        | keysyms::KEY_u
        | keysyms::KEY_U
        | keysyms::KEY_v
        | keysyms::KEY_V
        | keysyms::KEY_x
        | keysyms::KEY_X
        | keysyms::KEY_z
        | keysyms::KEY_Z
        | keysyms::KEY_0
        | keysyms::KEY_1
        | keysyms::KEY_2
        | keysyms::KEY_3
        | keysyms::KEY_4
        | keysyms::KEY_5
        | keysyms::KEY_6
        | keysyms::KEY_7
        | keysyms::KEY_8
        | keysyms::KEY_9
        | keysyms::KEY_plus
        | keysyms::KEY_equal
        | keysyms::KEY_minus
        | keysyms::KEY_underscore
        | keysyms::KEY_KP_Add
        | keysyms::KEY_KP_Subtract
        | keysyms::KEY_slash
        | keysyms::KEY_question
        | keysyms::KEY_bracketleft
        | keysyms::KEY_bracketright
        | keysyms::KEY_comma
        | keysyms::KEY_period
        | keysyms::KEY_Return
        | keysyms::KEY_KP_Enter
        | keysyms::KEY_BackSpace
        | keysyms::KEY_Delete => Some(AppCommandRemap {
            out_keycode: raw_keycode,
            add_shift: false,
            is_close_hint: false,
        }),
        _ => None,
    }
}

fn spawn_system_settings() {
    let mut cmd = Command::new("malus-de-settings");
    malus_de_common::config::apply_isolated_environment(&mut cmd);
    let _ = cmd.spawn();
}

/// Motor unificado de atajos del compositor (DRM + Winit) con soporte en vivo para:
/// - **Modo Super (`use_super_as_command = true`, por defecto):** estilo macOS estricto + traducción
///   `Super + tecla -> Ctrl + tecla` (`Ctrl+Shift+...` en terminales) hacia aplicaciones Linux.
/// - **Modo Ctrl (`use_super_as_command = false`):** atajos estándar de Linux sin traducción.
pub fn dispatch_keyboard_input<FVt, FExit>(
    state: &mut MalusState,
    keyboard: &KeyboardHandle<MalusState>,
    keycode: Keycode,
    key_state: KeyState,
    serial: Serial,
    time: u32,
    mut on_vt_switch: FVt,
    mut on_emergency_exit: FExit,
) where
    FVt: FnMut(i32),
    FExit: FnMut(&str),
{
    let is_pressed = key_state == KeyState::Pressed;
    let key = keycode.raw();
    let use_super = state.input_cfg.use_super_as_command;

    let (decision, mods_changed) =
        keyboard.input_intercept(state, keycode, key_state, |state, modifiers, keysym_handle| {
            let sym = keysym_handle.modified_sym();
            let raw_syms = keysym_handle.raw_syms();
            let is_super_sym = is_super_keysym(sym, &raw_syms);
            let is_modifier_sym = is_alt_or_super_modifier_sym(sym, &raw_syms);

            let has_super = modifiers.logo;
            let has_shift = modifiers.shift;
            let has_alt = modifiers.alt;
            let has_ctrl = modifiers.ctrl;

            if is_pressed {
                let held = [has_super, has_shift, has_alt, has_ctrl].into_iter().filter(|m| *m).count();
                state.watch_modifier_tap(key, held);

                // 1. RED DE SEGURIDAD CRÍTICA (siempre activa en ambos modos)
                if has_ctrl && has_alt {
                    let is_bksp = sym == keysyms::KEY_BackSpace.into()
                        || sym == keysyms::KEY_Terminate_Server.into()
                        || raw_syms.iter().any(|&s| {
                            s == keysyms::KEY_BackSpace.into()
                                || s == keysyms::KEY_Terminate_Server.into()
                        });
                    if is_bksp {
                        if state.is_session_locked() {
                            tracing::warn!(
                                "🔒 [SECURITY] Ctrl+Alt+BackSpace bloqueado mientras la sesión está bloqueada"
                            );
                            return KeyDecision::Intercept;
                        }
                        state.is_running = false;
                        on_emergency_exit("Ctrl+Alt+BackSpace");
                        return KeyDecision::Intercept;
                    }

                    let vt_target = match sym.raw() {
                        keysyms::KEY_F1 => Some(1),
                        keysyms::KEY_F2 => Some(2),
                        keysyms::KEY_F3 => Some(3),
                        keysyms::KEY_F4 => Some(4),
                        keysyms::KEY_F5 => Some(5),
                        keysyms::KEY_F6 => Some(6),
                        keysyms::KEY_F7 => Some(7),
                        keysyms::KEY_F8 => Some(8),
                        keysyms::KEY_F9 => Some(9),
                        keysyms::KEY_F10 => Some(10),
                        keysyms::KEY_F11 => Some(11),
                        keysyms::KEY_F12 => Some(12),
                        _ => None,
                    };
                    if let Some(vt) = vt_target {
                        on_vt_switch(vt);
                        return KeyDecision::Intercept;
                    }
                }

                // 2. Teclas multimedia y hardware
                if let Some(media_action) =
                    crate::media_keys::detect_media_key_action(sym, &raw_syms, key, modifiers)
                {
                    if !state.is_session_locked() && !state.greeter_mode
                        || media_action.is_allowed_when_locked()
                    {
                        let now = Instant::now();
                        state.media_keys.register_key_press(key, media_action, now);
                        state.execute_media_key_action(media_action, now);
                        return KeyDecision::Intercept;
                    }
                }

                // 3. Sesión bloqueada o modo greeter: no ejecutar atajos del entorno ni remapeo
                if state.is_session_locked() || state.greeter_mode {
                    return KeyDecision::ForwardRaw;
                }

                // En modo Super, suprimir la tecla Super física hacia clientes para que jamás
                // vean un Super suelto ni combinaciones dobles Super+Ctrl al traducir comandos.
                if use_super && is_super_sym {
                    state.command_remap.suppressed_super_keys.insert(keycode);
                    return KeyDecision::Intercept;
                }

                let is_print = sym == keysyms::KEY_Print.into() || key == 99;
                let is_r = matches!(sym.raw(), keysyms::KEY_r | keysyms::KEY_R);
                let is_o = matches!(sym.raw(), keysyms::KEY_o | keysyms::KEY_O);
                let is_3 = sym == keysyms::KEY_3.into() || sym == keysyms::KEY_numbersign.into();
                let is_4 = sym == keysyms::KEY_4.into() || sym == keysyms::KEY_dollar.into();
                let is_5 = sym == keysyms::KEY_5.into() || sym == keysyms::KEY_percent.into();
                let is_esc = sym == keysyms::KEY_Escape.into();

                // 4. Detener grabación de pantalla activa
                if state.active_screen_recording.is_some() {
                    let stop_rec = if use_super {
                        (has_ctrl && has_super && !has_alt && is_esc)
                            || (has_super && has_shift && !has_alt && !has_ctrl && is_r)
                    } else {
                        (has_ctrl && has_alt && !has_super && is_esc)
                            || (has_ctrl && has_shift && !has_alt && !has_super && is_r)
                    };
                    if stop_rec {
                        info!("⏹ Atajo para detener grabación de pantalla detectado");
                        state.stop_screen_recording();
                        return KeyDecision::Intercept;
                    }
                }

                // 5. Overlays activos del compositor (captura / Snap Layouts)
                if state.screenshot_ui.is_open() {
                    state.handle_screenshot_key(sym, *modifiers);
                    return KeyDecision::Intercept;
                }
                if is_esc && state.snap_layouts.handle_escape() {
                    return KeyDecision::Intercept;
                }

                // 6. Enfoque del Dock por teclado (Ctrl+F3 en ambos modos)
                if has_ctrl
                    && !has_alt
                    && !has_super
                    && !has_shift
                    && sym == keysyms::KEY_F3.into()
                {
                    state.focus_dock_keyboard(true);
                    return KeyDecision::Intercept;
                }

                // 7. Extractor OCR en pantalla (Super+Shift+O en modo Super / Ctrl+Alt+O en modo Ctrl)
                let trigger_ocr = if use_super {
                    has_super && has_shift && !has_alt && !has_ctrl && is_o
                } else {
                    has_ctrl && has_alt && !has_super && !has_shift && is_o
                };
                if trigger_ocr {
                    info!("🔤 Atajo de Extractor OCR en pantalla detectado");
                    state.start_ocr_screenshot();
                    return KeyDecision::Intercept;
                }

                // 8. Capturas y grabación de pantalla
                let shot_panel = if use_super {
                    (is_print && has_super)
                        || (has_super && has_shift && !has_alt && !has_ctrl && is_5)
                } else {
                    (is_print && has_ctrl)
                        || (has_ctrl && has_shift && !has_alt && !has_super && is_5)
                };
                if shot_panel {
                    info!("📸 Atajo de barra interactiva de captura detectado");
                    state.start_interactive_screenshot();
                    return KeyDecision::Intercept;
                }

                let shot_area = if use_super {
                    (is_print && has_shift)
                        || (has_super && has_shift && !has_alt && !has_ctrl && is_4)
                } else {
                    (is_print && has_shift)
                        || (has_ctrl && has_shift && !has_alt && !has_super && is_4)
                };
                if shot_area {
                    info!("📸 Atajo de captura de área detectado");
                    state.start_area_screenshot();
                    return KeyDecision::Intercept;
                }

                let shot_full = if use_super {
                    (is_print && !has_shift && !has_super)
                        || (has_super && has_shift && !has_alt && !has_ctrl && is_3)
                } else {
                    (is_print && !has_shift && !has_ctrl)
                        || (has_ctrl && has_shift && !has_alt && !has_super && is_3)
                };
                if shot_full {
                    info!("📸 Atajo de captura completa detectado");
                    state.start_full_screenshot();
                    return KeyDecision::Intercept;
                }

                let is_tab = sym == keysyms::KEY_Tab.into()
                    || sym == keysyms::KEY_ISO_Left_Tab.into()
                    || key == 23;
                let is_return =
                    sym == keysyms::KEY_Return.into() || sym == keysyms::KEY_KP_Enter.into();
                let is_left = sym == keysyms::KEY_Left.into();
                let is_right = sym == keysyms::KEY_Right.into();
                let is_up = sym == keysyms::KEY_Up.into();
                let is_down = sym == keysyms::KEY_Down.into();
                let is_q = matches!(sym.raw(), keysyms::KEY_q | keysyms::KEY_Q);
                let is_h = matches!(sym.raw(), keysyms::KEY_h | keysyms::KEY_H);
                let is_m = matches!(sym.raw(), keysyms::KEY_m | keysyms::KEY_M);
                let is_l = matches!(sym.raw(), keysyms::KEY_l | keysyms::KEY_L);
                let is_y = matches!(sym.raw(), keysyms::KEY_y | keysyms::KEY_Y);
                let is_space = sym == keysyms::KEY_space.into();
                let is_comma = sym == keysyms::KEY_comma.into();
                let is_f4 = sym == keysyms::KEY_F4.into();

                // 9. Navegación activa dentro del App Switcher (HUD / Deck)
                if state.app_switcher.is_active {
                    if is_return {
                        info!("🎯 AppSwitcher commit vía Return/Enter, enfocando ventana");
                        state.commit_app_switcher();
                        return KeyDecision::Intercept;
                    } else if is_tab {
                        state.step_app_switcher(!modifiers.shift);
                        return KeyDecision::Intercept;
                    } else if is_left {
                        state.step_app_switcher(false);
                        return KeyDecision::Intercept;
                    } else if is_right {
                        state.step_app_switcher(true);
                        return KeyDecision::Intercept;
                    } else if is_q {
                        state.close_selected_app_switcher_window();
                        return KeyDecision::Intercept;
                    } else if is_h {
                        state.hide_selected_app_switcher_window();
                        return KeyDecision::Intercept;
                    } else if is_esc {
                        info!("❌ AppSwitcher cancelado con Escape");
                        state.dismiss_app_switcher();
                        return KeyDecision::Intercept;
                    }
                }

                // 10. Invocación de App Switcher (Super+Tab en modo Super / Alt+Tab en modo Ctrl)
                let open_switcher = if use_super {
                    has_super && !has_alt && !has_ctrl && is_tab
                } else {
                    has_alt && !has_super && !has_ctrl && is_tab
                };
                if open_switcher {
                    let pointer_loc = state.seat.get_pointer().map(|p| p.current_location());
                    state.open_app_switcher(modifiers.shift, pointer_loc);
                    if state.app_switcher.is_active {
                        info!(
                            "🔀 AppSwitcher activado con {} ventanas (idx={})",
                            state.app_switcher.items.len(),
                            state.app_switcher.selected_index
                        );
                        return KeyDecision::Intercept;
                    }
                }

                // 11. Canopy (Super+Espacio en modo Super / Ctrl+Espacio en modo Ctrl)
                let toggle_canopy = if use_super {
                    has_super && !has_alt && !has_ctrl && !has_shift && is_space
                } else {
                    has_ctrl && !has_super && !has_alt && !has_shift && is_space
                };
                if toggle_canopy {
                    info!("🔍 Canopy alternado vía atajo de teclado");
                    state.toggle_canopy();
                    return KeyDecision::Intercept;
                }

                // 12. Auto-Tiling (Super+Y en modo Super / Ctrl+Alt+Y en modo Ctrl)
                let toggle_tiling = if use_super {
                    has_super && !has_alt && !has_ctrl && !has_shift && is_y
                } else {
                    has_ctrl && has_alt && !has_super && !has_shift && is_y
                };
                if toggle_tiling {
                    info!("🪟 Auto-Tiling alternado vía atajo de teclado");
                    state.toggle_auto_tiling();
                    return KeyDecision::Intercept;
                }

                // 13. Canopy abierto recibe todas las teclas directamente
                if state.canopy.is_open() {
                    state.canopy.handle_key_press(sym, *modifiers);
                    return KeyDecision::Intercept;
                }

                // 14. Mission Control, ventanas de la app, mostrar escritorio y Espacios virtuales
                if state.mission_key_pressed(sym, modifiers) {
                    return KeyDecision::Intercept;
                }
                // Modo Super (macOS): Ctrl + Flechas
                // Modo Ctrl (Linux): Ctrl + Alt + Flechas
                let workspace_mod = if use_super {
                    has_ctrl && !has_super && !has_alt && !has_shift
                } else {
                    has_ctrl && has_alt && !has_super && !has_shift
                };
                if workspace_mod {
                    if is_left {
                        state.switch_workspace_delta(-1);
                        return KeyDecision::Intercept;
                    }
                    if is_right {
                        state.switch_workspace_delta(1);
                        return KeyDecision::Intercept;
                    }
                }

                if state.handle_expose_key(sym, *modifiers) {
                    return KeyDecision::Intercept;
                }

                // 15. Bloqueo de pantalla (Ctrl+Super+Q en modo macOS / Ctrl+Alt+L en modo Linux)
                let trigger_lock = if use_super {
                    has_ctrl && has_super && !has_alt && is_q
                } else {
                    has_ctrl && has_alt && !has_super && is_l
                };
                if trigger_lock {
                    info!("🔒 Bloqueando pantalla mediante atajo de teclado");
                    state.lock_session_with_reason("shortcut");
                    return KeyDecision::Intercept;
                }

                // 16. Salir de la aplicación (Super+Q en modo macOS) o cerrar su ventana activa (Alt+F4 en
                //     modo Linux, donde ese atajo es de la ventana)
                let trigger_quit = if use_super {
                    has_super && !has_ctrl && !has_alt && !has_shift && is_q
                } else {
                    has_alt && !has_ctrl && !has_super && is_f4
                };
                if trigger_quit {
                    if use_super {
                        state.quit_active_app();
                    } else {
                        state.close_active_window();
                    }
                    return KeyDecision::Intercept;
                }

                // 17. Minimizar / ocultar ventana activa (Super+M / Super+H en modo macOS; Ctrl+Alt+M / H en modo Linux)
                let trigger_minimize = if use_super {
                    has_super && !has_ctrl && !has_alt && !has_shift && (is_m || is_h)
                } else {
                    has_ctrl && has_alt && !has_super && !has_shift && (is_m || is_h)
                };
                if trigger_minimize {
                    state.minimize_active_window();
                    return KeyDecision::Intercept;
                }

                // 18. Ajustes del Sistema en escritorio (Super+, en modo macOS cuando no hay ventana enfocada;
                //     Ctrl+Alt+, en modo Linux siempre)
                let focused_is_regular_window = state.focused_window_app_id().is_some();
                let open_settings = if use_super {
                    has_super
                        && !has_ctrl
                        && !has_alt
                        && !has_shift
                        && is_comma
                        && !focused_is_regular_window
                } else {
                    has_ctrl && has_alt && !has_super && !has_shift && is_comma
                };
                if open_settings {
                    info!("⚙️ Abriendo Ajustes del Sistema mediante atajo de teclado");
                    spawn_system_settings();
                    return KeyDecision::Intercept;
                }

                // 19. Aero Snap / Acoplamiento de ventanas (Super + Flechas en ambos modos;
                //     deja Alt+←/→ libre para atrás/adelante en navegadores)
                if has_super && !has_ctrl && !has_alt && !has_shift
                    && (is_left || is_right || is_up || is_down)
                {
                    if let Some(win) = state.get_active_window() {
                        let target_out = state
                            .space
                            .outputs_for_element(&win)
                            .into_iter()
                            .next()
                            .or_else(|| state.space.outputs().next().cloned());

                        if let Some(output) = target_out {
                            let usable_zone = state.usable_zone_for_output(&output);
                            let snap_mode = if is_left {
                                crate::state::SnapMode::LeftHalf
                            } else if is_right {
                                crate::state::SnapMode::RightHalf
                            } else if is_up {
                                crate::state::SnapMode::Maximize
                            } else {
                                crate::state::SnapMode::CenterRestore
                            };
                            crate::state::snap_window(state, &win, snap_mode, usable_zone);
                            return KeyDecision::Intercept;
                        }
                    }
                }

                // 20. Traducción transparente `Super (⌘) + tecla -> Ctrl + tecla` para apps Linux
                //     (y `Ctrl + Shift + C/V/T/W/N/F` en emuladores de terminal, preservando `Ctrl+C` como SIGINT)
                if use_super && has_super && !has_ctrl && !has_alt {
                    let is_term = state
                        .focused_window_app_id()
                        .is_some_and(|id| is_terminal_app_id(&id));
                    if let Some(remap) = resolve_app_command_remap(sym, keycode, has_shift, is_term)
                    {
                        if remap.is_close_hint {
                            state.record_keyboard_close_hint_for_active_window();
                        }
                        return KeyDecision::ForwardRemappedPress {
                            out_keycode: remap.out_keycode,
                            add_shift: remap.add_shift,
                            real_mods: *modifiers,
                        };
                    }
                }

                // 21. Hints de cierre / confirmación para el efecto Hoyo Negro
                if is_esc && !has_super && !has_alt && !has_ctrl {
                    state.record_escape_cancel_hint();
                } else if has_ctrl
                    && !has_super
                    && !has_alt
                    && matches!(
                        sym.raw(),
                        keysyms::KEY_w | keysyms::KEY_W | keysyms::KEY_q | keysyms::KEY_Q
                    )
                {
                    state.record_keyboard_close_hint_for_active_window();
                } else if (is_return || is_space) && !has_super && !has_alt && !has_ctrl {
                    state.record_action_confirm_key_hint();
                }

                KeyDecision::ForwardRaw
            } else {
                // KeyState::Released
                state.media_keys.handle_key_release(key);
                state.finish_modifier_tap(key);

                // Commit de App Switcher al soltar su modificador principal (Super en modo Super / Alt en modo Ctrl)
                if state.app_switcher.is_active {
                    let mod_released = if use_super {
                        !modifiers.logo || is_super_sym
                    } else {
                        !modifiers.alt || is_modifier_sym
                    };
                    if mod_released {
                        info!(
                            "🎯 AppSwitcher commit: modificador soltado, enfocando ventana"
                        );
                        state.commit_app_switcher();
                        state.command_remap.suppressed_super_keys.remove(&keycode);
                        return KeyDecision::Intercept;
                    }
                }

                // Si esta tecla se envió remapeada como `Ctrl+tecla`, soltarla limpiamente
                if let Some(entry) = state.command_remap.remapped_pressed_keys.remove(&keycode) {
                    return KeyDecision::ForwardRemappedRelease {
                        out_keycode: entry.out_keycode,
                        sent_shift: entry.added_shift,
                        real_mods: *modifiers,
                    };
                }

                // Si la pulsación física de Super fue suprimida, suprimir también su liberación
                if state.command_remap.suppressed_super_keys.remove(&keycode) {
                    return KeyDecision::Intercept;
                }

                KeyDecision::ForwardRaw
            }
        });

    match decision {
        KeyDecision::Intercept => {}
        KeyDecision::ForwardRaw => {
            keyboard.input_forward(state, keycode, key_state, serial, time, mods_changed);
        }
        KeyDecision::ForwardRemappedPress {
            out_keycode,
            add_shift,
            real_mods,
        } => {
            let mut synth_mods = real_mods;
            synth_mods.logo = false;
            synth_mods.ctrl = true;
            if add_shift {
                synth_mods.shift = true;
            }

            let press_ctrl = state.command_remap.synthetic_ctrl_count == 0;
            state.command_remap.synthetic_ctrl_count += 1;
            let press_shift = add_shift && state.command_remap.synthetic_shift_count == 0;
            if add_shift {
                state.command_remap.synthetic_shift_count += 1;
            }
            state.command_remap.remapped_pressed_keys.insert(
                keycode,
                RemappedPressedKey {
                    out_keycode,
                    added_shift: add_shift,
                },
            );

            keyboard.set_modifier_state(synth_mods);
            if press_ctrl {
                keyboard.input_forward(
                    state,
                    Keycode::new(XKB_KEYCODE_CONTROL_L),
                    KeyState::Pressed,
                    SERIAL_COUNTER.next_serial(),
                    time,
                    true,
                );
            }
            if press_shift {
                keyboard.input_forward(
                    state,
                    Keycode::new(XKB_KEYCODE_SHIFT_L),
                    KeyState::Pressed,
                    SERIAL_COUNTER.next_serial(),
                    time,
                    !press_ctrl,
                );
            }
            keyboard.input_forward(state, out_keycode, KeyState::Pressed, serial, time, false);
            // Restaurar el estado interno XKB del compositor a los modificadores físicos reales
            keyboard.set_modifier_state(real_mods);
        }
        KeyDecision::ForwardRemappedRelease {
            out_keycode,
            sent_shift,
            real_mods,
        } => {
            keyboard.input_forward(state, out_keycode, KeyState::Released, serial, time, false);

            let mut release_shift = false;
            if sent_shift {
                state.command_remap.synthetic_shift_count =
                    state.command_remap.synthetic_shift_count.saturating_sub(1);
                release_shift = state.command_remap.synthetic_shift_count == 0;
            }
            state.command_remap.synthetic_ctrl_count =
                state.command_remap.synthetic_ctrl_count.saturating_sub(1);
            let release_ctrl = state.command_remap.synthetic_ctrl_count == 0;

            let mut clean_mods = real_mods;
            if use_super {
                clean_mods.logo = false;
            }
            if state.command_remap.synthetic_ctrl_count > 0 {
                clean_mods.ctrl = true;
            }
            if state.command_remap.synthetic_shift_count > 0 {
                clean_mods.shift = true;
            }

            if release_shift {
                keyboard.set_modifier_state(clean_mods);
                keyboard.input_forward(
                    state,
                    Keycode::new(XKB_KEYCODE_SHIFT_L),
                    KeyState::Released,
                    SERIAL_COUNTER.next_serial(),
                    time,
                    !release_ctrl,
                );
            }
            if release_ctrl {
                keyboard.set_modifier_state(clean_mods);
                keyboard.input_forward(
                    state,
                    Keycode::new(XKB_KEYCODE_CONTROL_L),
                    KeyState::Released,
                    SERIAL_COUNTER.next_serial(),
                    time,
                    true,
                );
            }
            keyboard.set_modifier_state(real_mods);
        }
    }

    // ⌥ cambia dónde se acoplará la ventana que se arrastra, aunque el puntero esté quieto.
    if matches!(key, 64 | 108) && state.moving_window_surface.is_some() {
        if let Some(pointer) = state.seat.get_pointer() {
            let event = smithay::input::pointer::MotionEvent {
                location: pointer.current_location(),
                serial: SERIAL_COUNTER.next_serial(),
                time,
            };
            pointer.motion(state, None, &event);
            pointer.frame(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_linux_terminal_emulators() {
        assert!(is_terminal_app_id("dev.malus.Terminal"));
        assert!(is_terminal_app_id("org.gnome.Ptyxis"));
        assert!(is_terminal_app_id("Alacritty"));
        assert!(is_terminal_app_id("kitty"));
        assert!(is_terminal_app_id("com.mitchellh.ghostty"));
        assert!(!is_terminal_app_id("brave-browser"));
        assert!(!is_terminal_app_id("dev.malus.Branches"));
        assert!(!is_terminal_app_id("code"));
    }

    #[test]
    fn remaps_super_shortcuts_to_ctrl_in_regular_apps() {
        let kc_c = Keycode::new(46 + 8);
        let kc_w = Keycode::new(17 + 8);
        let kc_l = Keycode::new(38 + 8);
        let kc_q = Keycode::new(16 + 8);

        let copy = resolve_app_command_remap(keysyms::KEY_c.into(), kc_c, false, false).unwrap();
        assert_eq!(copy.out_keycode, kc_c);
        assert!(!copy.add_shift);
        assert!(!copy.is_close_hint);

        let close_tab =
            resolve_app_command_remap(keysyms::KEY_w.into(), kc_w, false, false).unwrap();
        assert_eq!(close_tab.out_keycode, kc_w);
        assert!(!close_tab.add_shift);
        assert!(close_tab.is_close_hint);

        let addr = resolve_app_command_remap(keysyms::KEY_l.into(), kc_l, false, false).unwrap();
        assert_eq!(addr.out_keycode, kc_l);
        assert!(!addr.add_shift);

        // Super+Q pertenece al compositor (cerrar aplicación), no se remapea
        assert!(resolve_app_command_remap(keysyms::KEY_q.into(), kc_q, false, false).is_none());
    }

    #[test]
    fn remaps_super_copy_paste_and_clear_for_terminals() {
        let kc_c = Keycode::new(46 + 8);
        let kc_v = Keycode::new(47 + 8);
        let kc_k = Keycode::new(37 + 8);

        let copy = resolve_app_command_remap(keysyms::KEY_c.into(), kc_c, false, true).unwrap();
        assert_eq!(copy.out_keycode, kc_c);
        assert!(copy.add_shift);

        // Si el usuario ya mantiene Shift, no duplicamos Shift sintético
        let copy_shift =
            resolve_app_command_remap(keysyms::KEY_C.into(), kc_c, true, true).unwrap();
        assert!(!copy_shift.add_shift);

        let paste = resolve_app_command_remap(keysyms::KEY_v.into(), kc_v, false, true).unwrap();
        assert!(paste.add_shift);

        // Super+K en terminal limpia pantalla vía Ctrl+L
        let clear = resolve_app_command_remap(keysyms::KEY_k.into(), kc_k, false, true).unwrap();
        assert_eq!(clear.out_keycode, Keycode::new(XKB_KEYCODE_L));
        assert!(!clear.add_shift);
    }
}
