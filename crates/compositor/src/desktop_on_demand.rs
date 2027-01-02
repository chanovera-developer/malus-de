//! Ventana del escritorio a demanda.
//!
//! El shell no mantiene la capa `malus-desktop-icons` de una pantalla sin iconos: a 4K son dos
//! búferes de ~32 MB para una superficie transparente. Esa capa también recibe el clic derecho,
//! los atajos y los archivos que se sueltan, así que el compositor la pide cuando hace falta:
//!
//! - **Pulsación sobre el escritorio vacío:** se retiene, se pide la ventana y se entrega cuando
//!   está en pantalla. El shell recibe eventos de entrada normales.
//! - **Arrastre:** se pide al empezar, para que esté lista al soltar.

use std::time::{Duration, Instant};

use malus_de_common::ipc::IpcMessage;
use smithay::backend::input::ButtonState;
use smithay::backend::renderer::utils::with_renderer_surface_state;
use smithay::desktop::layer_map_for_output;
use smithay::input::pointer::{ButtonEvent, MotionEvent};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle, Size, SERIAL_COUNTER};

use crate::state::MalusState;

const DESKTOP_ICONS_NAMESPACE: &str = "malus-desktop-icons";
/// Espera máxima a la ventana. Si el shell no responde, la pulsación se descarta.
const SURFACE_WAIT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq)]
struct HeldButton {
    button: u32,
    pressed: bool,
    time: u32,
    location: Point<f64, Logical>,
}

#[derive(Debug)]
struct HeldPress {
    output: String,
    since: Instant,
    events: Vec<HeldButton>,
}

/// El escritorio que tenía el foco del teclado al abrirse una ventana.
#[derive(Debug, Clone)]
pub struct DesktopFocus {
    pub surface: WlSurface,
    pub output: String,
}

#[derive(Debug, Default)]
pub struct DesktopOnDemand {
    /// Pantalla cuyo escritorio recibirá el foco del teclado al aparecer su ventana.
    focus: Option<(String, Instant)>,
    held: Option<HeldPress>,
    /// Hay un arrastre en curso cuyo destino hay que recalcular al aparecer la ventana.
    retarget_drag: bool,
}

impl DesktopOnDemand {
    /// Hay algo pendiente de que aparezca la ventana: el bucle no debe dormirse.
    pub fn is_waiting(&self) -> bool {
        self.held.is_some() || self.focus.is_some()
    }
}

/// Mismo reloj que los eventos de libinput.
pub(crate) fn monotonic_msec() -> u32 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    (now.tv_sec as u64 * 1000 + now.tv_nsec as u64 / 1_000_000) as u32
}

/// Comprueba si la geometría de la capa `malus-desktop-icons` cubre toda la pantalla (en lugar
/// de estar reducida a la caja compacta de sus iconos).
fn layer_covers_output(
    layer_geo: Rectangle<i32, Logical>,
    output_size: Size<i32, Logical>,
) -> bool {
    layer_geo.loc.x <= 1
        && layer_geo.loc.y <= 1
        && layer_geo.size.w >= output_size.w.saturating_sub(2)
        && layer_geo.size.h >= output_size.h.saturating_sub(2)
}

impl MalusState {
    fn output_at(&self, point: Point<f64, Logical>) -> Option<Output> {
        self.space
            .outputs()
            .find(|o| {
                self.space
                    .output_geometry(o)
                    .is_some_and(|geo| geo.to_f64().contains(point))
            })
            .cloned()
    }

    /// Superficie del escritorio de `output`, con contenido ya en pantalla, y su posición global.
    /// Si `require_full` es `true`, exige además que la capa cubra todo `output` (cuando está en
    /// modo compacto solo cubre los iconos y debe expandirse para clics en espacio vacío o DnD).
    fn mapped_desktop_surface(
        &self,
        output: &Output,
        require_full: bool,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let output_geo = self.space.output_geometry(output)?;
        let map = layer_map_for_output(output);
        let layer = map
            .layers()
            .find(|l| l.namespace() == DESKTOP_ICONS_NAMESPACE)?;
        let layer_geo = map.layer_geometry(layer)?;
        if require_full && !layer_covers_output(layer_geo, output_geo.size) {
            return None;
        }
        let surface = layer.wl_surface().clone();
        with_renderer_surface_state(&surface, |s| s.buffer().is_some())
            .unwrap_or(false)
            .then(|| (surface, (output_geo.loc + layer_geo.loc).to_f64()))
    }

    /// Si `surface` es la ventana del escritorio de una pantalla, sus datos.
    pub fn desktop_focus_of(&self, surface: &WlSurface) -> Option<DesktopFocus> {
        self.space
            .outputs()
            .find(|o| {
                layer_map_for_output(o).layers().any(|l| {
                    l.wl_surface() == surface
                        && l.can_receive_keyboard_focus()
                        && l.namespace() == DESKTOP_ICONS_NAMESPACE
                })
            })
            .map(|o| DesktopFocus {
                surface: surface.clone(),
                output: o.name(),
            })
    }

    /// Devuelve el foco del teclado al escritorio de `output`, cuya ventana está oculta.
    pub fn focus_desktop_when_shown(&mut self, output: String) {
        self.request_desktop_surface(Some(output.clone()), true);
        self.desktop_on_demand.focus = Some((output, Instant::now()));
    }

    fn tick_desktop_focus(&mut self) {
        let Some((output, since)) = self.desktop_on_demand.focus.clone() else {
            return;
        };
        let target = self
            .space
            .outputs()
            .find(|o| o.name() == output)
            .and_then(|o| self.mapped_desktop_surface(o, false));
        // Si mientras tanto otra ventana tomó el foco, se le respeta.
        let taken = self
            .seat
            .get_keyboard()
            .is_none_or(|kb| kb.current_focus().is_some());
        if !taken && target.is_none() && since.elapsed() <= SURFACE_WAIT {
            return;
        }
        self.desktop_on_demand.focus = None;
        if let (false, Some((surface, _))) = (taken, target) {
            self.set_keyboard_focus_with_sync(Some(surface), SERIAL_COUNTER.next_serial());
        }
        self.request_desktop_surface(Some(output), false);
    }

    fn request_desktop_surface(&self, output: Option<String>, needed: bool) {
        self.ipc_broadcaster
            .broadcast(&IpcMessage::DesktopSurfaceNeeded {
                output,
                needed,
                compact_supported: true,
            });
    }

    /// Pulsación en un punto sin ninguna superficie debajo. Si es el escritorio sin su ventana
    /// (o con la ventana en modo compacto, sin cubrir el espacio vacío), la retiene, pide la
    /// ventana completa y devuelve `true`: no hay que procesarla más.
    pub fn hold_desktop_press(
        &mut self,
        point: Point<f64, Logical>,
        button: u32,
        time: u32,
    ) -> bool {
        if self.is_session_locked() || self.greeter_mode {
            return false;
        }
        let Some(output) = self.output_at(point) else {
            return false;
        };
        if self.mapped_desktop_surface(&output, true).is_some() {
            return false;
        }
        let output = output.name();
        tracing::debug!("🖥️ [Desktop] Pulsación retenida; pidiendo la ventana de {output}");
        self.request_desktop_surface(Some(output.clone()), true);
        self.notify_active_app(None);
        self.desktop_on_demand.held = Some(HeldPress {
            output,
            since: Instant::now(),
            events: vec![HeldButton {
                button,
                pressed: true,
                time,
                location: point,
            }],
        });
        true
    }

    /// Con una pulsación retenida, los botones que lleguen después esperan su turno.
    pub fn hold_desktop_button(
        &mut self,
        point: Point<f64, Logical>,
        button: u32,
        pressed: bool,
        time: u32,
    ) -> bool {
        let Some(held) = self.desktop_on_demand.held.as_mut() else {
            return false;
        };
        if held.since.elapsed() > SURFACE_WAIT {
            self.drop_held_desktop_press();
            return false;
        }
        held.events.push(HeldButton {
            button,
            pressed,
            time,
            location: point,
        });
        true
    }

    fn drop_held_desktop_press(&mut self) {
        if let Some(held) = self.desktop_on_demand.held.take() {
            tracing::warn!(
                "🖥️ [Desktop] La ventana de {} no apareció; pulsación descartada",
                held.output
            );
            self.request_desktop_surface(Some(held.output), false);
        }
    }

    /// Empieza o termina un arrastre. Smithay lo avisa con el puntero bloqueado: aquí no se toca.
    pub fn desktop_drag_changed(&mut self, active: bool) {
        self.desktop_on_demand.retarget_drag = active;
        self.request_desktop_surface(None, active);
    }

    /// Entrega lo pendiente si la ventana ya está. Se llama en cada vuelta del bucle.
    pub fn tick_desktop_on_demand(&mut self) {
        if self.desktop_on_demand.retarget_drag {
            self.retarget_drag_over_desktop();
        }
        self.tick_desktop_focus();
        let Some(held) = self.desktop_on_demand.held.as_ref() else {
            return;
        };
        let target = self
            .space
            .outputs()
            .find(|o| o.name() == held.output)
            .cloned()
            .and_then(|o| self.mapped_desktop_surface(&o, true));
        let expired = held.since.elapsed() > SURFACE_WAIT;
        if self.is_session_locked() || (target.is_none() && expired) {
            self.drop_held_desktop_press();
            return;
        }
        let (Some((surface, loc)), Some(pointer)) = (target, self.seat.get_pointer()) else {
            return;
        };
        let Some(held) = self.desktop_on_demand.held.take() else {
            return;
        };
        tracing::debug!(
            "🖥️ [Desktop] Ventana de {} lista en {:?}; entregando {} eventos",
            held.output,
            held.since.elapsed(),
            held.events.len()
        );

        let resume_at = pointer.current_location();
        let mut last_time = 0;
        for ev in &held.events {
            last_time = ev.time;
            pointer.motion(
                self,
                Some((surface.clone(), loc)),
                &MotionEvent {
                    location: ev.location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time: ev.time,
                },
            );
            pointer.frame(self);
            if ev.pressed {
                self.set_keyboard_focus_with_sync(
                    Some(surface.clone()),
                    SERIAL_COUNTER.next_serial(),
                );
            }
            let serial = SERIAL_COUNTER.next_serial();
            pointer.button(
                self,
                &ButtonEvent {
                    button: ev.button,
                    state: if ev.pressed {
                        ButtonState::Pressed
                    } else {
                        ButtonState::Released
                    },
                    serial,
                    time: ev.time,
                },
            );
            if ev.pressed {
                self.rearm_popup_pointer_grab(serial);
            }
            pointer.frame(self);
        }
        // El cursor siguió moviéndose mientras tanto: el ratón parte siempre de esta posición.
        let (under, ..) = crate::backend::drm::resolve_target_under(self, resume_at);
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location: resume_at,
                serial: SERIAL_COUNTER.next_serial(),
                time: last_time,
            },
        );
        pointer.frame(self);
        self.request_desktop_surface(Some(held.output), false);
    }

    /// Con el puntero quieto no llega ningún movimiento que avise a la ventana recién aparecida
    /// de que tiene el arrastre encima, y soltar no haría nada.
    fn retarget_drag_over_desktop(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let location = pointer.current_location();
        let Some(output) = self.output_at(location) else {
            return;
        };
        if self.mapped_desktop_surface(&output, true).is_none() {
            return;
        }
        self.desktop_on_demand.retarget_drag = false;
        let (under, ..) = crate::backend::drm::resolve_target_under(self, location);
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time: monotonic_msec(),
            },
        );
        pointer.frame(self);
    }
}

#[cfg(test)]
mod tests {
    //! Prueba completa con el shell real y sin pantalla. Necesita un entorno aislado (`HOME`,
    //! `XDG_RUNTIME_DIR`) y los binarios, así que no corre por defecto:
    //!
    //! ```sh
    //! MALUS_DE_BIN_DIR=$PWD/target/debug HOME=<vacío> XDG_RUNTIME_DIR=<0700> \
    //!   cargo test -p malus-de-compositor desktop_on_demand -- --ignored --nocapture
    //! ```
    //! Con `MALUS_TEST_DRAG_SOURCE` (cliente que arrastra un archivo) prueba también a soltarlo.

    use super::*;
    use smithay::output::{Mode, PhysicalProperties, Scale, Subpixel};
    use smithay::reexports::wayland_server::backend::GlobalId;
    use smithay::reexports::wayland_server::{Display, DisplayHandle, ListeningSocket};
    use smithay::utils::{Rectangle, Transform};
    use std::path::Path;
    use std::process::{Child, Command};

    const LEFT: u32 = 0x110;
    const RIGHT: u32 = 0x111;

    struct Killed(Child);
    impl Drop for Killed {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    struct Rig {
        display: Display<MalusState>,
        socket: ListeningSocket,
        state: MalusState,
        started: Instant,
    }

    /// Conecta una pantalla 4K al 175 %.
    fn plug(
        display: &DisplayHandle,
        state: &mut MalusState,
        name: &str,
        x: i32,
    ) -> (Output, GlobalId) {
        let output = Output::new(
            name.to_string(),
            PhysicalProperties {
                size: (600, 340).into(),
                subpixel: Subpixel::Unknown,
                make: "Malus".into(),
                model: name.to_string(),
            },
        );
        let mode = Mode {
            size: (3840, 2160).into(),
            refresh: 60_000,
        };
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Fractional(1.75)),
            Some((x, 0).into()),
        );
        output.set_preferred(mode);
        let global = output.create_global::<MalusState>(display);
        state.space.map_output(&output, (x, 0));
        (output, global)
    }

    impl Rig {
        fn new(outputs: &[(&str, i32)]) -> Self {
            let display: Display<MalusState> = Display::new().unwrap();
            let mut state = MalusState::new(&display);
            // En las pruebas no arranca solo; aquí el directorio de ejecución es temporal.
            state.ipc_broadcaster.start_server().unwrap();
            state.seat.add_keyboard(Default::default(), 200, 200).unwrap();
            state.seat.add_pointer();
            for (name, x) in outputs {
                plug(&display.handle(), &mut state, name, *x);
            }
            let socket = ListeningSocket::bind_auto("wayland", 1..33).unwrap();
            state.socket_name = socket.socket_name().unwrap().to_string_lossy().into();
            Self {
                display,
                socket,
                state,
                started: Instant::now(),
            }
        }

        fn spawn(&self, program: &Path) -> Killed {
            Killed(
                Command::new(program)
                    .env("WAYLAND_DISPLAY", &self.state.socket_name)
                    .env_remove("DISPLAY")
                    .env("GDK_BACKEND", "wayland")
                    .env("GSK_RENDERER", "cairo")
                    .spawn()
                    .unwrap(),
            )
        }

        fn step(&mut self) {
            while let Ok(Some(stream)) = self.socket.accept() {
                let data = crate::client_trust::client_state_for_stream(&stream);
                self.display
                    .handle()
                    .insert_client(stream, std::sync::Arc::new(data))
                    .unwrap();
            }
            self.display.dispatch_clients(&mut self.state).unwrap();
            self.state.process_ipc_messages();
            self.state.tick_show_desktop(Instant::now());
            self.state.tick_stage(Instant::now());
            self.state.tick_gallery_windows(Instant::now());
            self.state.tick_snap_refit(Instant::now());
            self.state.update_snap_transitions(Instant::now());
            self.state.space.refresh();
            self.state.popups.cleanup();
            self.state.active_popups.retain(|p| p.alive());
            for o in self.state.space.outputs() {
                layer_map_for_output(o).cleanup();
            }
            let now = self.started.elapsed().as_millis() as u32;
            let mut roots: Vec<WlSurface> = self
                .state
                .space
                .elements()
                .filter_map(|w| w.toplevel().map(|t| t.wl_surface().clone()))
                .collect();
            for o in self.state.space.outputs() {
                roots.extend(layer_map_for_output(o).layers().map(|l| l.wl_surface().clone()));
            }
            roots.extend(self.state.active_popups.iter().map(|p| p.wl_surface().clone()));
            for r in roots {
                crate::backend::winit::send_frames_surface_tree(&r, now);
            }
            self.display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }

        fn run(&mut self, d: Duration) {
            let t = Instant::now();
            while t.elapsed() < d {
                self.step();
            }
        }

        /// Tiempo que tarda en cumplirse `cond`; falla pasado `max`.
        fn until(&mut self, what: &str, max: u64, cond: impl Fn(&MalusState) -> bool) -> Duration {
            let t = Instant::now();
            while !cond(&self.state) {
                assert!(t.elapsed() < Duration::from_secs(max), "no ocurrió: {what}");
                self.step();
            }
            println!("  {what}: {} ms", t.elapsed().as_millis());
            t.elapsed()
        }

        fn move_to(&mut self, p: (f64, f64)) {
            let p = Point::from(p);
            self.state.last_pointer_location = Some(p);
            let (under, ..) = crate::backend::drm::resolve_target_under(&self.state, p);
            let pointer = self.state.seat.get_pointer().unwrap();
            pointer.motion(
                &mut self.state,
                under,
                &MotionEvent {
                    location: p,
                    serial: SERIAL_COUNTER.next_serial(),
                    time: monotonic_msec(),
                },
            );
            pointer.frame(&mut self.state);
        }

        /// Lo que hacen los backends con un botón. Devuelve si quedó retenido.
        fn button(&mut self, button: u32, pressed: bool) -> bool {
            let pointer = self.state.seat.get_pointer().unwrap();
            let p = pointer.current_location();
            let time = monotonic_msec();
            if self.state.hold_desktop_button(p, button, pressed, time) {
                return true;
            }
            let (under, layer, win, _) = crate::backend::drm::resolve_target_under(&self.state, p);
            if pressed && under.is_none() && layer.is_none() && win.is_none() {
                return self.state.hold_desktop_press(p, button, time);
            }
            if pressed {
                if let Some((s, ..)) = layer {
                    self.state
                        .set_keyboard_focus_with_sync(Some(s), SERIAL_COUNTER.next_serial());
                }
            }
            let serial = SERIAL_COUNTER.next_serial();
            pointer.button(
                &mut self.state,
                &ButtonEvent {
                    button,
                    state: if pressed { ButtonState::Pressed } else { ButtonState::Released },
                    serial,
                    time,
                },
            );
            if pressed {
                self.state.rearm_popup_pointer_grab(serial);
            }
            pointer.frame(&mut self.state);
            false
        }

        fn unfocus(&mut self) {
            let serial = SERIAL_COUNTER.next_serial();
            self.state.prepare_pointer_press_grabs(false, serial, monotonic_msec());
            self.state.set_keyboard_focus_with_sync(None, serial);
        }
    }

    fn shown(state: &MalusState, output: &str) -> bool {
        state
            .space
            .outputs()
            .find(|o| o.name() == output)
            .is_some_and(|o| state.mapped_desktop_surface(o, false).is_some())
    }

    #[test]
    fn layer_covers_output_distinguishes_compact_from_fullscreen() {
        let out = Size::from((1280, 800));
        assert!(layer_covers_output(Rectangle::new((0, 0).into(), (1280, 800).into()), out));
        assert!(layer_covers_output(Rectangle::new((0, 0).into(), (1279, 800).into()), out));
        assert!(!layer_covers_output(Rectangle::new((1140, 36).into(), (132, 148).into()), out));
        assert!(!layer_covers_output(Rectangle::new((0, 0).into(), (400, 300).into()), out));
    }

    fn desktop_focused(state: &MalusState, output: &str) -> bool {
        let focus = state.seat.get_keyboard().and_then(|k| k.current_focus());
        focus.is_some_and(|s| {
            state.desktop_focus_of(&s).is_some_and(|d| d.output == output) && shown(state, output)
        })
    }

    fn popup_rect(state: &MalusState) -> Option<Rectangle<i32, Logical>> {
        let popup = state.active_popups.iter().find(|p| {
            with_renderer_surface_state(p.wl_surface(), |s| s.buffer().is_some()).unwrap_or(false)
        })?;
        Some(popup.with_pending_state(|s| s.geometry))
    }

    /// MB de búferes Wayland y memoria anónima del proceso.
    fn memory(pid: u32) -> (f64, f64) {
        let smaps = std::fs::read_to_string(format!("/proc/{pid}/smaps")).unwrap();
        let (mut buffers, mut anon, mut is_buffer) = (0.0, 0.0, false);
        for line in smaps.lines() {
            let kb = || line.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap() / 1024.0;
            if line.starts_with("Rss:") && is_buffer {
                buffers += kb();
            } else if line.starts_with("Anonymous:") {
                anon += kb();
            } else if line.split_whitespace().next().is_some_and(|w| w.contains('-')) {
                is_buffer = line.contains("gdk-wayland");
            }
        }
        (buffers, anon)
    }

    #[test]
    #[ignore = "necesita un entorno aislado y el binario del shell"]
    fn empty_desktop_has_no_window_until_needed() {
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        let desktop = home.join("Escritorio");
        assert_eq!(
            std::fs::read_dir(&desktop).expect("falta ~/Escritorio").count(),
            0,
            "HOME no es el de pruebas"
        );
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let mut rig = Rig::new(&[("DP-1", 0), ("HDMI-A-1", 2194)]);
        let shell = rig.spawn(&bin.join("malus-de-shell"));
        let pid = shell.0.id();
        let report = |what: &str| {
            let (buffers, anon) = memory(pid);
            println!("[{what}] búferes {buffers:.1} MB, anónima {anon:.1} MB");
            buffers
        };

        println!("1. Arranque con el escritorio vacío");
        rig.until("barra visible", 30, |s| !s.topbar_layer_surfaces.is_empty());
        rig.run(Duration::from_secs(5));
        assert!(!shown(&rig.state, "DP-1") && !shown(&rig.state, "HDMI-A-1"));
        let empty = report("vacío");

        for round in 1..=2 {
            println!("2.{round} Clic derecho sobre el escritorio vacío");
            rig.move_to((700.0, 600.0));
            assert!(rig.button(RIGHT, true), "la pulsación no se retuvo");
            rig.button(RIGHT, false);
            rig.until("ventana", 2, |s| shown(s, "DP-1"));
            rig.until("menú", 2, |s| popup_rect(s).is_some());
            let rect = popup_rect(&rig.state).unwrap();
            println!("  menú en {rect:?}");
            assert!((rect.loc.x..rect.loc.x + rect.size.w).contains(&700));
            assert!((rect.loc.y - 600).abs() < 20, "el menú sale donde se pulsó");
            assert!(!shown(&rig.state, "HDMI-A-1"), "solo la pantalla pulsada");
            rig.run(Duration::from_secs(if round == 1 { 7 } else { 1 }));
            assert!(popup_rect(&rig.state).is_some(), "el menú abierto la mantiene");
            report("menú abierto");
            rig.unfocus();
            rig.until("se oculta", 9, |s| !shown(s, "DP-1"));
            rig.run(Duration::from_millis(300));
            assert!(report("oculta de nuevo") < empty + 8.0, "búferes sin liberar");
        }

        println!("3. Aparece y desaparece un archivo");
        std::fs::write(desktop.join("nota.txt"), "hola").unwrap();
        rig.until("ventana", 3, |s| shown(s, "DP-1"));
        rig.run(Duration::from_secs(7));
        assert!(shown(&rig.state, "DP-1") && !shown(&rig.state, "HDMI-A-1"));
        report("con un icono");
        std::fs::remove_file(desktop.join("nota.txt")).unwrap();
        rig.until("se oculta", 9, |s| !shown(s, "DP-1"));

        if let Some(source) = std::env::var_os("MALUS_TEST_DRAG_SOURCE") {
            println!("4. Soltar un archivo en la segunda pantalla");
            let _source = rig.spawn(Path::new(&source));
            rig.until("ventana de origen", 5, |s| s.space.elements().next().is_some());
            rig.run(Duration::from_millis(500));
            let win = rig.state.space.elements().next().unwrap().clone();
            let loc = rig.state.space.element_location(&win).unwrap();
            let from = (loc.x as f64 + 60.0, loc.y as f64 + 100.0);
            rig.move_to(from);
            assert!(!rig.button(LEFT, true));
            for i in 1..=10 {
                rig.move_to((from.0 + i as f64 * 6.0, from.1));
                rig.run(Duration::from_millis(16));
            }
            rig.until("ventanas para el arrastre", 2, |s| {
                shown(s, "DP-1") && shown(s, "HDMI-A-1")
            });
            for i in 1..=5 {
                rig.move_to((3000.0 + i as f64, 500.0));
                rig.run(Duration::from_millis(16));
            }
            rig.button(LEFT, false);
            let dropped = desktop.join("arrastrado.txt");
            rig.until("archivo en el escritorio", 5, |_| dropped.exists());
            rig.run(Duration::from_secs(7));
            println!(
                "  ventanas: DP-1={} HDMI-A-1={}",
                shown(&rig.state, "DP-1"),
                shown(&rig.state, "HDMI-A-1")
            );
            assert!(shown(&rig.state, "DP-1") || shown(&rig.state, "HDMI-A-1"));
            std::fs::remove_file(dropped).unwrap();
            drop(_source);
            rig.until("se ocultan", 12, |s| {
                !shown(s, "DP-1") && !shown(s, "HDMI-A-1") && s.space.elements().next().is_none()
            });

            println!("5. El foco vuelve al escritorio al cerrar la ventana abierta desde él");
            rig.move_to((1800.0, 1000.0));
            assert!(rig.button(LEFT, true));
            rig.button(LEFT, false);
            rig.until("foco en el escritorio", 2, |s| desktop_focused(s, "DP-1"));
            rig.run(Duration::from_secs(7));
            assert!(shown(&rig.state, "DP-1"), "con el foco se mantiene");
            let other = rig.spawn(Path::new(&source));
            rig.until("otra ventana", 5, |s| s.space.elements().next().is_some());
            rig.run(Duration::from_millis(500));
            let win = rig.state.space.elements().next().unwrap().clone();
            let loc = rig.state.space.element_location(&win).unwrap();
            rig.move_to((loc.x as f64 + 60.0, loc.y as f64 + 100.0));
            assert!(!rig.button(LEFT, true));
            rig.until("se oculta", 9, |s| !shown(s, "DP-1"));
            let pointer = rig.state.seat.get_pointer().unwrap();
            assert!(pointer.is_grabbed(), "ocultarse cortó un gesto de otra ventana");
            rig.button(LEFT, false);
            drop(other);
            rig.until("foco de vuelta", 3, |s| desktop_focused(s, "DP-1"));
            rig.run(Duration::from_secs(7));
            assert!(desktop_focused(&rig.state, "DP-1"));
        }
    }

    /// Inactividad completa (M18) con la pantalla de bloqueo real. Con `MALUS_TEST_INHIBITOR`
    /// (cliente que pide no apagar la pantalla) prueba también que se le respeta.
    #[test]
    #[ignore = "necesita un entorno aislado y el binario de la pantalla de bloqueo"]
    fn inactivity_turns_the_display_off_and_locks() {
        let mut rig = Rig::new(&[("DP-1", 0)]);
        let secs = Duration::from_secs;
        // Incluso en el escritorio virtual la fuente de alimentación es la del equipo.
        let cfg = malus_de_common::config::LockScreenConfig::load();
        let off = u64::from(if rig.state.idle.on_battery() {
            cfg.battery_display_off_secs
        } else {
            cfg.ac_display_off_secs
        });
        if let Some(path) = std::env::var_os("MALUS_TEST_INHIBITOR") {
            println!("1. Una ventana pide no apagar la pantalla");
            let app = rig.spawn(Path::new(&path));
            rig.until("ventana", 10, |s| s.space.elements().next().is_some());
            rig.run(secs(1));
            rig.state.tick_idle(Instant::now() + secs(5000));
            assert!(!rig.state.idle.displays_off(), "se ignoró a la aplicación");
            println!("2. Minimizada deja de contar");
            let win = rig.state.space.elements().next().unwrap().clone();
            rig.state.space.unmap_elem(&win);
            rig.state.note_user_activity();
            rig.state.tick_idle(Instant::now() + secs(off + 1));
            assert!(rig.state.idle.displays_off());
            rig.state.note_user_activity();
            println!("3. Y cerrada también");
            rig.state.space.map_element(win, (0, 0), true);
            drop(app);
            rig.until("ventana cerrada", 5, |s| s.space.elements().next().is_none());
        }

        println!("4. Apagar, y encender con una tecla que no llega a las apps");
        const ENTER: u32 = 28 + 8;
        rig.state.note_user_activity();
        rig.state.tick_idle(Instant::now() + secs(off - 29));
        assert!(!rig.state.idle.displays_off());
        rig.state.tick_idle(Instant::now() + secs(off + 1));
        assert!(rig.state.idle.displays_off());
        assert!(rig.state.idle_ignores_motion(1.0, 0.0));
        assert!(rig.state.idle.displays_off(), "un roce encendió la pantalla");
        assert!(rig.state.idle_swallows_key(ENTER, true));
        assert!(!rig.state.idle.displays_off());
        assert!(rig.state.idle_swallows_key(ENTER, false));
        assert!(!rig.state.idle_swallows_key(ENTER, true));
        assert!(!rig.state.idle_swallows_key(ENTER, false));

        println!("5. Bloquear cinco minutos después de apagar");
        rig.state.tick_idle(Instant::now() + secs(off + 1));
        rig.state.tick_idle(Instant::now() + secs(off + 290));
        rig.run(Duration::from_millis(500));
        assert!(!rig.state.is_session_locked());
        rig.state.tick_idle(Instant::now() + secs(off + 302));
        rig.until("sesión bloqueada", 15, |s| s.is_session_locked());
        rig.until("pantalla de bloqueo", 10, |s| s.lock_focus_surface().is_some());
    }

    /// Colores distintos en una muestra de lo que dibujó un cliente.
    fn distinct_colors(surface: &WlSurface) -> usize {
        with_renderer_surface_state(surface, |state| {
            let buffer = state.buffer().expect("sin contenido");
            smithay::wayland::shm::with_buffer_contents(buffer, |data, len, info| {
                let data = unsafe { std::slice::from_raw_parts(data, len) };
                let mut seen = std::collections::HashSet::new();
                for y in (0..info.height).step_by(40) {
                    for x in (0..info.width).step_by(40) {
                        let at = (info.offset + y * info.stride + x * 4) as usize;
                        seen.insert([data[at], data[at + 1], data[at + 2]]);
                    }
                }
                seen.len()
            })
            .unwrap()
        })
        .unwrap()
    }

    /// Una app restaurada al iniciar sesión se maximiza antes de que la barra y el Dock reserven
    /// su sitio. `MALUS_TEST_MAXIMIZED`: cliente con una ventana maximizada.
    #[test]
    #[ignore = "necesita un entorno aislado y el binario del shell"]
    fn maximized_window_makes_room_for_the_bar_and_the_dock() {
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let app = std::path::PathBuf::from(std::env::var_os("MALUS_TEST_MAXIMIZED").unwrap());
        let mut rig = Rig::new(&[("DP-1", 0)]);
        let output = rig.state.space.outputs().next().unwrap().clone();
        let covers = |s: &MalusState| {
            let Some(window) = s.space.elements().next() else { return false };
            let zone = s.usable_zone_for_output(s.space.outputs().next().unwrap());
            s.space.element_location(window) == Some(zone.loc) && window.geometry().size == zone.size
        };
        let _app = rig.spawn(&app);
        rig.until("maximizada sin barra ni Dock", 10, covers);
        let before = rig.state.usable_zone_for_output(&output);
        let _shell = rig.spawn(&bin.join("malus-de-shell"));
        rig.until("la barra y el Dock reservan su sitio", 20, |s| {
            s.usable_zone_for_output(&output).size.h < before.size.h
        });
        rig.run(Duration::from_secs(4));
        let zone = rig.state.usable_zone_for_output(&output);
        println!("  de {before:?} a {zone:?}");
        assert!(covers(&rig.state), "la ventana quedó debajo de la barra o del Dock");
    }

    /// Abrir una foto en Vista Previa, con la barra lateral y sin ella. Clasificar su ventana lee la
    /// región opaca de la superficie: hacerlo con ella ya bloqueada congelaba la sesión entera.
    /// `MALUS_TEST_PHOTO`: la foto.
    #[test]
    #[ignore = "necesita un entorno aislado y el binario de Vista Previa"]
    fn opening_a_photo_in_preview_does_not_freeze_the_session() {
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let photo = std::env::var_os("MALUS_TEST_PHOTO").unwrap();
        for sidebar_hidden in [false, true] {
            println!("Barra lateral oculta: {sidebar_hidden}");
            let conf = std::env::temp_dir().join(format!("malus-preview-{}-{sidebar_hidden}", std::process::id()));
            std::fs::create_dir_all(conf.join("malus-de")).unwrap();
            std::fs::write(
                conf.join("malus-de/preview.json"),
                format!("{{\"sidebar_hidden\": {sidebar_hidden}}}"),
            )
            .unwrap();
            let mut rig = Rig::new(&[("DP-1", 0)]);
            let _app = Killed(
                Command::new(bin.join("malus-de-preview"))
                    .arg(&photo)
                    .env("WAYLAND_DISPLAY", &rig.state.socket_name)
                    .env("XDG_CONFIG_HOME", &conf)
                    .env_remove("DISPLAY")
                    .env("GDK_BACKEND", "wayland")
                    .env("GSK_RENDERER", "cairo")
                    .spawn()
                    .unwrap(),
            );
            let glass = |s: &MalusState| {
                let window = s.space.elements().next()?;
                let surface = window.toplevel()?.wl_surface().clone();
                let flags = crate::state::WindowRenderFlags::from_window(window, &surface);
                assert_eq!(flags.is_translucent, crate::state::is_translucent_window(window));
                (window.geometry().size.w > 100).then_some(flags.is_translucent)
            };
            rig.until("la ventana, con su cristal o sin él", 10, |s| glass(s) == Some(!sidebar_hidden));
            rig.run(Duration::from_secs(1));
            assert_eq!(glass(&rig.state), Some(!sidebar_hidden));
            let _ = std::fs::remove_dir_all(&conf);
        }
    }

    /// La gráfica con el fondo de pantalla cargado, para dibujar lo que se captura.
    struct Gpu {
        renderer: smithay::backend::renderer::gles::GlesRenderer,
        blur: crate::blur::GaussianBlur,
        shader: Option<crate::window_corners::WindowSquircleShader>,
        wallpaper: crate::wallpaper::CompositorWallpaper,
        geometry: Rectangle<i32, Logical>,
        screen: smithay::utils::Size<i32, smithay::utils::Physical>,
        scale: f64,
    }

    impl Gpu {
        fn new(rig: &Rig) -> Self {
            use smithay::backend::allocator::gbm::GbmDevice;
            use smithay::backend::egl::{EGLContext, EGLDisplay};
            use smithay::backend::renderer::gles::GlesRenderer;

            let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
            let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
            let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();
            let blur = renderer.with_context(crate::blur::GaussianBlur::new).unwrap().unwrap();
            let shader = crate::window_corners::WindowSquircleShader::new(&mut renderer);
            let output = rig.state.space.outputs().next().cloned().unwrap();
            let geometry = rig.state.space.output_geometry(&output).unwrap();
            let screen = output.current_mode().unwrap().size;
            let scale = output.current_scale().fractional_scale();
            let mut wallpaper = crate::wallpaper::CompositorWallpaper::new();
            let since = Instant::now();
            while !wallpaper.sync(&mut renderer, 1, false, 0, &[screen]) {
                assert!(since.elapsed() < Duration::from_secs(20), "no se cargó el fondo");
                std::thread::sleep(Duration::from_millis(20));
            }
            Self { renderer, blur, shader, wallpaper, geometry, screen, scale }
        }
    }

    /// Captura una ventana de Branches, que está sobre otra de Vista Previa, como se ve en pantalla: con
    /// el cristal de su barra lateral ya mezclado con lo de detrás y sin nada fuera de sus bordes. La
    /// deja en `MALUS_TEST_OUT`, junto con el fondo solo. `MALUS_TEST_PHOTO`: el fondo y la foto.
    #[test]
    #[ignore = "necesita un entorno aislado, una gráfica y los binarios de Branches y Vista Previa"]
    fn capturing_a_window_bakes_its_glass() {
        use crate::screenshot_session::PendingWindowCapture;

        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let photo = std::env::var("MALUS_TEST_PHOTO").unwrap();
        let out = std::path::PathBuf::from(std::env::var("MALUS_TEST_OUT").unwrap());
        let runtime = std::path::PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap());
        let conf = crate::wallpaper::malus_config_dir();
        std::fs::create_dir_all(&conf).unwrap();
        std::fs::write(conf.join("wallpaper.toml"), format!("mode = \"image\"\nimage_path = {photo:?}\n")).unwrap();

        let mut rig = Rig::new(&[("DP-1", 0)]);
        let start = |rig: &Rig, name: &str, args: &[&str]| {
            Killed(
                Command::new(bin.join(name))
                    .args(args)
                    .env("WAYLAND_DISPLAY", &rig.state.socket_name)
                    .env_remove("DISPLAY")
                    .env("GDK_BACKEND", "wayland")
                    .env("GSK_RENDERER", "cairo")
                    .spawn()
                    .unwrap(),
            )
        };
        let ready = |count: usize| {
            move |s: &MalusState| s.space.elements().filter(|w| w.geometry().size.w > 100).count() == count
        };
        let _below = start(&rig, "malus-de-preview", &[&photo]);
        rig.until("la ventana de debajo", 10, ready(1));
        let home = std::env::var("HOME").unwrap();
        let _above = start(&rig, "malus-de-branches", &[&home]);
        rig.until("la ventana de encima", 10, ready(2));
        rig.run(Duration::from_secs(2));

        let windows: Vec<smithay::desktop::Window> = rig.state.space.elements().cloned().collect();
        rig.state.space.map_element(windows[0].clone(), (60, 60), false);
        rig.state.space.map_element(windows[1].clone(), (200, 150), true);
        rig.run(Duration::from_millis(300));
        let above = &windows[1];
        let id = rig.state.window_ids[above.toplevel().unwrap().wl_surface()];
        let size = above.geometry().size;

        let Gpu { mut renderer, mut blur, shader, wallpaper, geometry, screen, scale } = Gpu::new(&rig);

        for (name, window_id) in [("window", Some(id)), ("desktop", None)] {
            let destination = runtime.join(format!("malus-screenshot-{name}.png"));
            rig.state.pending_window_screenshot_requests.push_back(PendingWindowCapture {
                destination: destination.clone(),
                window_id,
                output_name: None,
            });
            let since = Instant::now();
            crate::capture::process_window_captures(
                &mut rig.state, &mut renderer, shader.as_ref(), Some(&mut blur), &wallpaper, "DP-1", geometry,
                screen, scale, Some(20), false,
            );
            println!("  {name}: {} ms", since.elapsed().as_millis());
            let error = std::fs::read_to_string(destination.with_extension("error"));
            assert!(destination.is_file(), "{name}: {error:?}");
            std::fs::copy(&destination, out.join(format!("capture-{name}.png"))).unwrap();

            let mut reader = png::Decoder::new(std::fs::File::open(&destination).unwrap()).read_info().unwrap();
            let mut pixels = vec![0; reader.output_buffer_size()];
            let info = reader.next_frame(&mut pixels).unwrap();
            let (w, h) = (info.width as usize, info.height as usize);
            let alpha = |x: usize, y: usize| pixels[(y * w + x) * 4 + 3];
            if window_id.is_none() {
                assert_eq!((w as i32, h as i32), (screen.w, screen.h));
                assert_eq!(alpha(0, 0), 255);
                continue;
            }
            let expected = size.to_f64().to_physical(scale).to_i32_round::<i32>();
            assert!((w as i32 - expected.w).abs() <= 1 && (h as i32 - expected.h).abs() <= 1, "{w}×{h}, {expected:?}");
            assert_eq!([alpha(0, 0), alpha(w - 1, h - 1)], [0, 0], "las esquinas son transparentes");
            // Ni la barra lateral, que en pantalla deja ver el fondo, ni el contenido.
            assert_eq!([alpha(60, h / 2), alpha(w - 60, h / 2)], [255, 255], "por dentro es opaca");
        }

        // Y el recorrido entero, con el programa: pide la captura, la guarda y enseña la miniatura, que
        // al pulsarla abre la vista previa.
        let saved = out.join("saved");
        let _ = std::fs::remove_dir_all(&saved);
        let (id_text, scale_text) = (id.to_string(), scale.to_string());
        let _tool = start(&rig, "malus-de-screenshot", &[
            "--mode", "window", "--window-id", &id_text, "--scale", &scale_text, "--save-dir", saved.to_str().unwrap(),
        ]);
        let thumbnail = |s: &MalusState| {
            let map = layer_map_for_output(s.space.outputs().next()?);
            let layer = map.layers().find(|l| l.namespace() == "malus-screenshot-thumbnail")?;
            let surface = layer.wl_surface().clone();
            with_renderer_surface_state(&surface, |state| state.buffer().is_some())?.then_some(())?;
            Some((surface, map.layer_geometry(layer)?))
        };
        let since = Instant::now();
        while thumbnail(&rig.state).is_none() {
            assert!(since.elapsed() < Duration::from_secs(20), "no salió la miniatura");
            rig.step();
            crate::capture::process_window_captures(
                &mut rig.state, &mut renderer, shader.as_ref(), Some(&mut blur), &wallpaper, "DP-1", geometry,
                screen, scale, Some(20), false,
            );
        }
        println!("  miniatura: {} ms", since.elapsed().as_millis());
        let files: Vec<_> = std::fs::read_dir(&saved).unwrap().map(|f| f.unwrap().file_name()).collect();
        println!("  guardado: {files:?}");
        assert_eq!(files.len(), 1);
        rig.run(Duration::from_millis(900));
        let (surface, place) = thumbnail(&rig.state).unwrap();
        println!("  miniatura en {place:?} de {:?}", geometry.size);
        crate::capture::paint_surface_to_png(
            &mut renderer, &surface, place.size.to_f64().to_physical(scale).to_i32_round(), scale,
            &runtime.join("malus-screenshot-thumbnail.png"),
        );
        std::fs::copy(runtime.join("malus-screenshot-thumbnail.png"), out.join("thumbnail.png")).unwrap();
        let corner = place.loc + place.size;
        // El margen, el marco y, dentro, la captura entera.
        assert!(place.size.w <= 28 + 4 + 144 && place.size.h <= 28 + 4 + 106);
        // Con escala fraccionaria el redondeo puede dejar un punto.
        assert!(geometry.size.w - corner.x <= 1 && geometry.size.h - corner.y <= 1);
        rig.move_to((f64::from(place.loc.x + place.size.w / 2), f64::from(place.loc.y + place.size.h / 2)));
        rig.button(0x110, true);
        rig.button(0x110, false);
        rig.until("la vista previa", 10, ready(3));
        rig.run(Duration::from_secs(1));
        let editor = rig.state.space.elements().find(|w| !windows.contains(w)).cloned().unwrap();
        let id = rig.state.window_ids[editor.toplevel().unwrap().wl_surface()];
        let destination = runtime.join("malus-screenshot-editor.png");
        rig.state.pending_window_screenshot_requests.push_back(PendingWindowCapture {
            destination: destination.clone(),
            window_id: Some(id),
            output_name: None,
        });
        crate::capture::process_window_captures(
            &mut rig.state, &mut renderer, shader.as_ref(), Some(&mut blur), &wallpaper, "DP-1", geometry,
            screen, scale, Some(20), false,
        );
        std::fs::copy(&destination, out.join("editor.png")).unwrap();
    }

    /// Graba una ventana de Vista Previa medio tapada por otra de Branches, que luego se sale de la
    /// pantalla: en el vídeo solo está ella, con el puntero. Después abre la miniatura y el reproductor.
    /// Deja las imágenes en `MALUS_TEST_OUT`. Los binarios tienen que estar junto al de la prueba, o se
    /// abre el `malus-de-screenshot` instalado.
    #[test]
    #[ignore = "necesita un entorno aislado, una gráfica, ffmpeg y los binarios"]
    fn recording_a_window_leaves_out_what_covers_it() {
        use crate::recording::RecordedArea;
        use smithay::backend::renderer::Color32F;

        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let photo = std::env::var("MALUS_TEST_PHOTO").unwrap();
        let out = std::path::PathBuf::from(std::env::var("MALUS_TEST_OUT").unwrap());
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        let runtime = std::path::PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap());
        let conf = crate::wallpaper::malus_config_dir();
        std::fs::create_dir_all(&conf).unwrap();
        std::fs::write(conf.join("wallpaper.toml"), format!("mode = \"image\"\nimage_path = {photo:?}\n")).unwrap();

        let mut rig = Rig::new(&[("DP-1", 0)]);
        let start = |rig: &Rig, name: &str, arg: &str| {
            Killed(
                Command::new(bin.join(name))
                    .arg(arg)
                    .env("WAYLAND_DISPLAY", &rig.state.socket_name)
                    .env_remove("DISPLAY")
                    .env("GDK_BACKEND", "wayland")
                    .env("GSK_RENDERER", "cairo")
                    .spawn()
                    .unwrap(),
            )
        };
        let ready = |count: usize| {
            move |s: &MalusState| s.space.elements().filter(|w| w.geometry().size.w > 100).count() == count
        };
        let _below = start(&rig, "malus-de-preview", &photo);
        rig.until("la ventana de debajo", 10, ready(1));
        let _above = start(&rig, "malus-de-branches", home.to_str().unwrap());
        rig.until("la ventana de encima", 10, ready(2));
        rig.run(Duration::from_secs(1));
        let windows: Vec<smithay::desktop::Window> = rig.state.space.elements().cloned().collect();
        rig.state.space.map_element(windows[0].clone(), (60, 60), false);
        rig.state.space.map_element(windows[1].clone(), (400, 250), true);
        rig.run(Duration::from_millis(300));
        let id_of = |rig: &Rig, w: &smithay::desktop::Window| rig.state.window_ids[w.toplevel().unwrap().wl_surface()];
        let (below, above) = (id_of(&rig, &windows[0]), id_of(&rig, &windows[1]));
        let output = rig.state.space.outputs().next().cloned().unwrap();
        assert_eq!(rig.state.recorded_window_on_screen(&output, below), None, "está tapada");
        assert!(rig.state.recorded_window_on_screen(&output, above).is_some());

        let Gpu { mut renderer, mut blur, shader, wallpaper, geometry, screen, scale } = Gpu::new(&rig);
        let video = home.join("Grabación de prueba.mp4");
        rig.state.start_screen_recording_on_output(
            video.clone(), Some("DP-1".into()), RecordedArea::Window(below), false, 30, false,
        );
        let expected: smithay::utils::Size<i32, smithay::utils::Physical> =
            windows[0].geometry().size.to_f64().to_physical(scale).to_i32_round();
        let since = Instant::now();
        let mut costs = Vec::new();
        let mut moved = false;
        while since.elapsed() < Duration::from_millis(3500) {
            if !moved && since.elapsed() > Duration::from_millis(1800) {
                rig.state.space.map_element(windows[0].clone(), (-300, 60), false);
                moved = true;
            }
            rig.step();
            let now = Instant::now();
            if !rig.state.active_screen_recording.as_ref().unwrap().frame_due(now) {
                continue;
            }
            crate::capture::record_window_frame(
                &mut rig.state, &mut renderer, shader.as_ref(), Some(&mut blur), &wallpaper, below, geometry,
                screen, scale, Some(20), false,
                |frame| {
                    let dot = Rectangle::new((400, 400).into(), (24, 24).into());
                    let _ = frame.draw_solid(dot, &[Rectangle::from_size(dot.size)], Color32F::new(1.0, 0.0, 0.0, 1.0));
                },
                now,
            )
            .unwrap();
            costs.push(now.elapsed().as_secs_f64() * 1000.0);
        }
        costs.sort_by(f64::total_cmp);
        println!("  {} fotogramas, mediana {:.1} ms", costs.len(), costs[costs.len() / 2]);
        rig.state.stop_screen_recording();
        rig.until("el vídeo", 20, |_| video.is_file());

        let thumbnail = |s: &MalusState| {
            let map = layer_map_for_output(s.space.outputs().next()?);
            let layer = map.layers().find(|l| l.namespace() == "malus-screenshot-thumbnail")?;
            let surface = layer.wl_surface().clone();
            with_renderer_surface_state(&surface, |state| state.buffer().is_some())?.then_some(())?;
            Some((surface, map.layer_geometry(layer)?))
        };
        rig.until("la miniatura", 20, |s| thumbnail(s).is_some());
        for (name, at) in [("covered", "0.8"), ("outside", "2.8")] {
            let frame = out.join(format!("rec-{name}.png"));
            let done = Command::new("ffmpeg")
                .args(["-y", "-loglevel", "error", "-ss", at, "-i"]).arg(&video)
                .args(["-frames:v", "1"]).arg(&frame).status().unwrap();
            assert!(done.success());
            let reader = png::Decoder::new(std::fs::File::open(&frame).unwrap()).read_info().unwrap();
            assert_eq!((reader.info().width as i32, reader.info().height as i32), (expected.w & !1, expected.h & !1));
        }
        rig.run(Duration::from_millis(900));
        let (surface, place) = thumbnail(&rig.state).unwrap();
        println!("  miniatura en {place:?}");
        let shot = runtime.join("malus-screenshot-thumbnail.png");
        crate::capture::paint_surface_to_png(
            &mut renderer, &surface, place.size.to_f64().to_physical(scale).to_i32_round(), scale, &shot,
        );
        std::fs::copy(&shot, out.join("rec-thumbnail.png")).unwrap();

        rig.move_to((f64::from(place.loc.x + place.size.w / 2), f64::from(place.loc.y + place.size.h / 2)));
        rig.button(0x110, true);
        rig.button(0x110, false);
        rig.until("el reproductor", 10, ready(3));
        rig.run(Duration::from_millis(1500));
        let player = rig.state.space.elements().find(|w| !windows.contains(w)).cloned().unwrap();
        let id = id_of(&rig, &player);
        let origin = rig.state.space.element_location(&player).unwrap();
        let size = player.geometry().size;
        println!("  reproductor de {size:?}");
        let mut shoot = |rig: &mut Rig, name: &str| {
            let destination = runtime.join(format!("malus-screenshot-{name}.png"));
            rig.state.pending_window_screenshot_requests.push_back(crate::screenshot_session::PendingWindowCapture {
                destination: destination.clone(),
                window_id: Some(id),
                output_name: None,
            });
            crate::capture::process_window_captures(
                &mut rig.state, &mut renderer, shader.as_ref(), Some(&mut blur), &wallpaper, "DP-1", geometry,
                screen, scale, Some(20), false,
            );
            std::fs::copy(&destination, out.join(format!("{name}.png"))).unwrap();
        };
        let click = |rig: &mut Rig, x: i32, y: i32| {
            rig.move_to((f64::from(origin.x + x), f64::from(origin.y + y)));
            rig.button(0x110, true);
            rig.button(0x110, false);
        };
        shoot(&mut rig, "rec-player");
        // Un clic en la imagen la reproduce, y al acabar vuelve a quedarse parada.
        click(&mut rig, size.w / 2, size.h / 2);
        rig.run(Duration::from_millis(1500));
        shoot(&mut rig, "rec-playing");
        rig.run(Duration::from_millis(3000));
        shoot(&mut rig, "rec-ended");
        click(&mut rig, size.w - 146, 21);
        rig.run(Duration::from_millis(1200));
        shoot(&mut rig, "rec-trim");
    }

    /// Un monitor que se desconecta y vuelve con la sesión bloqueada (lo hacen muchos DisplayPort
    /// al despertar): queda una sola pantalla de bloqueo por monitor, con el teclado en la
    /// principal, y en ningún momento lo recibe una ventana del escritorio. Con
    /// `MALUS_TEST_WINDOW` (cliente con una ventana) comprueba también esto último.
    #[test]
    #[ignore = "necesita un entorno aislado y el binario de la pantalla de bloqueo"]
    fn lock_screen_survives_a_monitor_that_drops_and_returns() {
        let mut rig = Rig::new(&[("HDMI-A-1", 2194)]);
        let dh = rig.display.handle();
        let (mut output, mut global) = plug(&dh, &mut rig.state, "DP-1", 0);
        let app = std::env::var_os("MALUS_TEST_WINDOW").map(|path| {
            let app = rig.spawn(Path::new(&path));
            rig.until("ventana", 10, |s| s.space.elements().next().is_some());
            app
        });
        rig.state.lock_session_with_reason("prueba");
        let ready = |s: &MalusState, screens: usize| {
            let focus = s.seat.get_keyboard().and_then(|k| k.current_focus());
            s.malus_lock_layers.len() == screens
                && focus.is_some()
                && focus == s.lock_focus_surface()
        };
        rig.until("dos pantallas de bloqueo", 20, |s| ready(s, 2));

        let app_has_keyboard = |s: &MalusState| {
            let focus = s.seat.get_keyboard().and_then(|k| k.current_focus());
            focus.is_some_and(|f| s.window_for_surface(&f).is_some())
        };
        for round in 1..=2 {
            println!("{round}. Se desconecta DP-1 y vuelve");
            for layer in layer_map_for_output(&output).layers() {
                layer.layer_surface().send_close();
            }
            rig.state.space.unmap_output(&output);
            dh.remove_global::<MalusState>(global);
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(600) {
                rig.step();
                assert!(!app_has_keyboard(&rig.state), "el escritorio recibió el teclado");
            }
            (output, global) = plug(&dh, &mut rig.state, "DP-1", 0);
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(4) {
                rig.step();
                assert!(!app_has_keyboard(&rig.state), "el escritorio recibió el teclado");
            }
            assert!(rig.state.is_session_locked());
            assert_eq!(rig.state.malus_lock_layers.len(), 2, "pantallas de bloqueo de más");
            assert!(ready(&rig.state, 2), "el teclado no está en la pantalla de bloqueo");
            for (output, layer) in &rig.state.malus_lock_layers {
                let shades = distinct_colors(layer.wl_surface());
                assert!(shades > 50, "{} es de un color liso ({shades})", output.name());
            }
        }

        println!("3. El programa de bloqueo se cae");
        let pid = rig.state.ext_lock_client_pid.unwrap();
        assert!(Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap().success());
        rig.until("sin pantallas de bloqueo", 5, |s| s.malus_lock_layers.is_empty());
        rig.run(Duration::from_millis(200));
        assert!(rig.state.is_session_locked());
        assert!(!app_has_keyboard(&rig.state), "el escritorio recibió el teclado");
        drop(app);
    }

    /// logind de mentira: cada inhibidor es un extremo de un socket y aquí queda el otro, que da
    /// fin de archivo cuando se cierran todas las copias.
    struct FakeLogind(std::sync::Arc<std::sync::Mutex<Vec<std::os::unix::net::UnixStream>>>);

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl FakeLogind {
        fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> zbus::zvariant::OwnedFd {
            assert_eq!((what, mode), ("sleep", "delay"));
            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            ours.set_nonblocking(true).unwrap();
            self.0.lock().unwrap().push(ours);
            std::os::fd::OwnedFd::from(theirs).into()
        }
    }

    /// Suspender con un logind de mentira y la pantalla de bloqueo real. Necesita
    /// `DBUS_SYSTEM_BUS_ADDRESS` en un bus de pruebas, y `MALUS_TEST_WINDOW` (cliente con una
    /// ventana).
    #[test]
    #[ignore = "necesita un entorno aislado y el binario de la pantalla de bloqueo"]
    fn sleep_waits_until_the_desktop_is_hidden() {
        let bus = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").expect("usaría el logind real");
        assert_eq!(bus, std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap(), "bus de pruebas");
        let held = std::sync::Arc::<std::sync::Mutex<Vec<_>>>::default();
        let logind = zbus::blocking::connection::Builder::system()
            .unwrap()
            .serve_at("/org/freedesktop/login1", FakeLogind(held.clone()))
            .unwrap()
            .name("org.freedesktop.login1")
            .unwrap()
            .build()
            .unwrap();
        let prepare_for_sleep = |going: bool| {
            let path = "/org/freedesktop/login1";
            let interface = "org.freedesktop.login1.Manager";
            logind.emit_signal(None::<&str>, path, interface, "PrepareForSleep", &going).unwrap();
        };
        // Si logind ya puede suspender: nadie conserva el último inhibidor.
        let released = || {
            let mut byte = [0];
            let mut held = held.lock().unwrap();
            std::io::Read::read(held.last_mut().unwrap(), &mut byte).is_ok_and(|n| n == 0)
        };
        let inhibitors = || held.lock().unwrap().len();
        let has_keyboard = |s: &MalusState| {
            let focus = s.seat.get_keyboard().and_then(|k| k.current_focus());
            focus.is_some_and(|f| s.window_for_surface(&f).is_some())
        };

        let mut rig = Rig::new(&[("DP-1", 0), ("HDMI-A-1", 2194)]);
        let mut events = smithay::reexports::calloop::EventLoop::try_new().unwrap();
        rig.state.enable_lock_on_sleep(&events.handle());
        let _app = rig.spawn(Path::new(&std::env::var_os("MALUS_TEST_WINDOW").unwrap()));
        rig.until("ventana", 10, |s| s.space.elements().next().is_some());
        rig.until("inhibidor", 5, |_| inhibitors() == 1);
        let window = rig.state.space.elements().next().unwrap().toplevel().unwrap().wl_surface().clone();
        rig.state.set_keyboard_focus_with_sync(Some(window), SERIAL_COUNTER.next_serial());
        assert!(has_keyboard(&rig.state) && !released());

        println!("1. Va a suspenderse: el escritorio se oculta sin esperar al programa de bloqueo");
        prepare_for_sleep(true);
        let t = Instant::now();
        while !rig.state.sleep.is_waiting() {
            assert!(t.elapsed() < Duration::from_secs(3), "no llegó el aviso");
            events.dispatch(Duration::from_millis(5), &mut rig.state).unwrap();
        }
        assert!(rig.state.is_session_locked() && rig.state.lock_focus_surface().is_none());
        assert!(!has_keyboard(&rig.state), "el escritorio recibe el teclado");
        rig.state.tick_sleep(Instant::now(), true);
        assert!(!released(), "se suspendería sin la pantalla de bloqueo");

        println!("2. Espera a que ninguna pantalla muestre el escritorio");
        rig.until("pantallas de bloqueo", 10, |s| {
            s.malus_lock_layers.len() == 2 && s.lock_focus_surface().is_some()
        });
        rig.state.tick_sleep(Instant::now(), false);
        rig.run(Duration::from_millis(100));
        assert!(!released(), "se suspendería con el escritorio a la vista");
        rig.state.tick_sleep(Instant::now(), true);
        // Con el programa de bloqueo vivo: comprueba también que no heredó el inhibidor.
        rig.until("puede suspenderse", 1, |_| released());

        println!("3. Despierta bloqueado y vuelve a estar listo");
        prepare_for_sleep(false);
        rig.until("inhibidor nuevo", 3, |_| inhibitors() == 2);
        rig.run(Duration::from_millis(300));
        rig.state.check_session_lock_liveness();
        assert!(rig.state.is_session_locked() && !released());
        events.dispatch(Duration::from_millis(50), &mut rig.state).unwrap();

        println!("4. Ya bloqueada, y el programa de bloqueo no responde");
        let pid = rig.state.ext_lock_client_pid.unwrap();
        assert!(Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap().success());
        rig.until("sin pantallas de bloqueo", 5, |s| s.malus_lock_layers.is_empty());
        prepare_for_sleep(true);
        let t = Instant::now();
        while !rig.state.sleep.is_waiting() {
            assert!(t.elapsed() < Duration::from_secs(3), "no llegó el aviso");
            events.dispatch(Duration::from_millis(5), &mut rig.state).unwrap();
        }
        rig.state.tick_sleep(Instant::now() + Duration::from_secs(3), true);
        assert!(!released());
        rig.state.tick_sleep(Instant::now() + Duration::from_secs(5), true);
        rig.until("no retiene la suspensión para siempre", 1, |_| released());
        assert!(rig.state.is_session_locked() && !has_keyboard(&rig.state));
    }

    /// Sacar un elemento del menú del portapapeles de la barra: el menú se cierra al empezar y el
    /// arrastre sigue. Necesita `clipboard = true` en `menubar.toml` y un historial con un texto.
    /// Con `MALUS_TEST_DROP_TARGET` (cliente que guarda en `$MALUS_TEST_DROP_FILE` el texto que le
    /// sueltan) prueba también a soltarlo.
    #[test]
    #[ignore = "necesita un entorno aislado y el binario del shell"]
    fn dragging_out_of_the_clipboard_menu_survives_its_closing() {
        let history = malus_de_common::clipboard::read_history(1);
        let text = history.first().expect("falta el historial").preview.clone();
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let mut rig = Rig::new(&[("DP-1", 0)]);
        let _shell = rig.spawn(&bin.join("malus-de-shell"));
        rig.until("barra visible", 30, |s| !s.topbar_layer_surfaces.is_empty());
        rig.run(Duration::from_secs(3));
        let target = std::env::var_os("MALUS_TEST_DROP_TARGET").map(|p| rig.spawn(Path::new(&p)));
        if target.is_some() {
            rig.until("ventana de destino", 10, |s| {
                s.space.elements().next().is_some_and(|w| w.geometry().size.w > 100)
            });
            let win = rig.state.space.elements().next().unwrap().clone();
            rig.state.space.map_element(win, (400, 500), true);
        }

        println!("1. Abrir el menú");
        let open_at = |rig: &mut Rig, x: f64| {
            rig.move_to((x, 14.0));
            rig.button(LEFT, true);
            rig.run(Duration::from_millis(60));
            rig.button(LEFT, false);
            rig.run(Duration::from_millis(300));
            popup_rect(&rig.state).filter(|r| (300..360).contains(&r.size.w))
        };
        let (icon, menu) = (0..24)
            .map(|i| 2180.0 - 20.0 * i as f64)
            .find_map(|x| open_at(&mut rig, x).map(|menu| (x, menu)))
            .expect("no se abre el menú del portapapeles");
        println!("  menú en {menu:?}");
        assert!(rig.state.popup_grab_active());

        println!("2. Arrastrar su primera fila");
        let from = (menu.loc.x as f64 + 120.0, menu.loc.y as f64 + 72.0);
        rig.move_to(from);
        rig.run(Duration::from_millis(100));
        assert!(!rig.button(LEFT, true));
        for i in 1..=10 {
            rig.move_to((from.0 - 4.0 * i as f64, from.1 + 4.0 * i as f64));
            rig.run(Duration::from_millis(8));
        }
        rig.until("arrastre", 2, |s| s.dnd_icon.is_some());
        rig.until("menú cerrado", 3, |s| popup_rect(s).is_none());
        rig.run(Duration::from_millis(500));
        let pointer = rig.state.seat.get_pointer().unwrap();
        assert!(pointer.is_grabbed(), "cerrar el menú cortó el arrastre");
        assert!(rig.state.dnd_icon.is_some());
        assert!(!rig.state.popup_grab_active());

        println!("3. Soltar");
        for i in 0..=10 {
            rig.move_to((600.0 + i as f64, 650.0));
            rig.run(Duration::from_millis(16));
        }
        rig.button(LEFT, false);
        assert!(!pointer.is_grabbed());
        if target.is_some() {
            let file = std::path::PathBuf::from(std::env::var("MALUS_TEST_DROP_FILE").unwrap());
            rig.until("texto recibido", 5, |_| file.exists());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        }
        rig.until("sin icono", 2, |s| s.dnd_icon.is_none() || s.dnd_drop_hold.is_some());

        println!("4. El menú se puede volver a abrir");
        rig.run(Duration::from_millis(500));
        assert!(popup_rect(&rig.state).is_none());
        assert_eq!(open_at(&mut rig, icon), Some(menu));
        assert!(rig.state.popup_grab_active());
    }

    /// Clic en el fondo: las ventanas se apartan y otro clic las devuelve. Necesita además
    /// `desktop-dock.toml` con `click_wallpaper_shows_desktop = 0`.
    #[test]
    #[ignore = "necesita un entorno aislado y los binarios"]
    fn clicking_the_wallpaper_moves_the_windows_aside() {
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        assert_eq!(
            std::fs::read_dir(home.join("Escritorio")).expect("falta ~/Escritorio").count(),
            0,
            "HOME no es el de pruebas"
        );
        assert_eq!(malus_de_common::config::DesktopDockConfig::load().click_wallpaper_shows_desktop, 0);
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let mut rig = Rig::new(&[("DP-1", 0), ("HDMI-A-1", 2194)]);
        let _shell = rig.spawn(&bin.join("malus-de-shell"));
        rig.until("barra visible", 30, |s| !s.topbar_layer_surfaces.is_empty());
        rig.run(Duration::from_secs(3));
        let _app = rig.spawn(&bin.join("malus-de-ui-gallery"));
        rig.until("ventana", 20, |s| {
            s.space.elements().next().is_some_and(|w| w.geometry().size.w > 100)
        });
        rig.run(Duration::from_millis(500));

        let win = rig.state.space.elements().next().unwrap().clone();
        let surface = win.toplevel().unwrap().wl_surface().clone();
        let home_loc: Point<i32, Logical> = (600, 200).into();
        rig.state.space.map_element(win.clone(), home_loc, true);
        rig.state.set_keyboard_focus_with_sync(Some(surface.clone()), SERIAL_COUNTER.next_serial());
        let id = rig.state.window_ids[&surface];
        let size = win.geometry().size;
        let over_window = Point::from((600.0 + size.w as f64 / 2.0, 200.0 + size.h as f64 / 2.0));
        let click = |rig: &mut Rig, p: (f64, f64)| {
            rig.move_to(p);
            rig.button(LEFT, true);
            rig.run(Duration::from_millis(60));
            rig.button(LEFT, false);
        };
        let at_rest = |s: &MalusState| s.show_desktop.is_open() && !s.show_desktop.is_animating();

        println!("1. Clic en el fondo, fuera de la ventana");
        assert!(rig.state.window_under(over_window).is_some());
        click(&mut rig, (300.0, 700.0));
        rig.until("se aparta", 4, at_rest);
        assert!(rig.state.show_desktop.moves(id));
        assert!(rig.state.window_under(over_window).is_none(), "donde estaba, se ve el escritorio");
        assert_eq!(rig.state.space.element_location(&win), Some(home_loc), "no se ha movido");
        assert!(rig.state.minimized_windows.is_empty());
        rig.run(Duration::from_secs(1));
        assert!(rig.state.show_desktop.is_open(), "se queda a la vista");

        println!("2. Clic en el fondo, justo donde estaba la ventana");
        click(&mut rig, (over_window.x, over_window.y));
        rig.until("vuelve", 4, |s| !s.show_desktop.is_active());
        assert!(rig.state.window_under(over_window).is_some());

        println!("3. Con un atajo: el teclado deja la ventana y vuelve a ella");
        let focus = |s: &MalusState| s.seat.get_keyboard().and_then(|k| k.current_focus());
        rig.state.set_keyboard_focus_with_sync(Some(surface.clone()), SERIAL_COUNTER.next_serial());
        rig.state.toggle_show_desktop();
        assert_ne!(focus(&rig.state), Some(surface.clone()));
        rig.until("se aparta", 2, at_rest);
        rig.state.toggle_show_desktop();
        assert_eq!(focus(&rig.state), Some(surface.clone()));
        rig.until("vuelve", 2, |s| !s.show_desktop.is_active());

        println!("4. Activarla desde el Dock las devuelve");
        rig.state.toggle_show_desktop();
        rig.until("se aparta", 2, at_rest);
        rig.state.switch_to_window(id);
        rig.until("vuelve", 2, |s| !s.show_desktop.is_active());

        println!("5. Clic en la tira que asoma");
        rig.state.toggle_show_desktop();
        rig.until("se aparta", 2, at_rest);
        assert!(!rig.state.handle_show_desktop_press((1000.0, 600.0).into()));
        let strips = [(4.0, over_window.y), (2190.0, over_window.y), (over_window.x, 1230.0)];
        assert_eq!(
            strips.iter().filter(|p| rig.state.handle_show_desktop_press(Point::from(**p))).count(),
            1,
            "asoma por un solo lado"
        );
        rig.until("vuelve", 2, |s| !s.show_desktop.is_active());

        println!("6. Cuatro dedos: siguen a la mano, y a medias vuelven atrás");
        rig.state.input_cfg.show_desktop_gesture = true;
        assert!(rig.state.handle_gesture_pinch_begin(4));
        rig.state.handle_gesture_pinch_update(1.12);
        rig.step();
        assert!(rig.state.show_desktop.is_active() && !rig.state.show_desktop.is_open());
        rig.state.handle_gesture_pinch_end(false);
        rig.until("vuelve", 2, |s| !s.show_desktop.is_active());
        rig.state.handle_gesture_pinch_begin(4);
        rig.state.handle_gesture_pinch_update(1.15);
        rig.step();
        rig.state.handle_gesture_pinch_update(1.4);
        rig.state.handle_gesture_pinch_end(false);
        rig.until("se aparta", 2, at_rest);
        rig.state.handle_gesture_pinch_begin(4);
        rig.state.handle_gesture_pinch_update(0.7);
        assert!(!rig.state.canopy.is_open(), "juntar los dedos aquí no abre Apps");
        rig.state.handle_gesture_pinch_end(false);
        rig.until("vuelve", 2, |s| !s.show_desktop.is_active());
    }

    /// El icono de Aplicaciones del Dock abre la lista de Canopy, y otro clic en él la cierra.
    #[test]
    #[ignore = "necesita un entorno aislado y los binarios"]
    fn the_dock_icon_opens_and_closes_the_app_list() {
        use crate::canopy_visual::CanopyMode;

        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        assert!(home.starts_with(std::env::temp_dir()), "HOME no es el de pruebas");
        let conf = home.join(".config/malus-de");
        std::fs::create_dir_all(&conf).unwrap();
        // Sin ampliación, para que el icono no se mueva entre un clic y otro.
        std::fs::write(
            conf.join("dock.toml"),
            "magnification_enabled = false\nfolders = []\n\n[[apps]]\nname = \"Aplicaciones\"\n\
             icon = \"dev.malus.Apps\"\ncommand = \"malus-de-canopy --apps\"\nmatchers = [\"dev.malus.Apps\"]\n",
        )
        .unwrap();

        let mut rig = Rig::new(&[("DP-1", 0)]);
        let _shell = rig.spawn(&bin.join("malus-de-shell"));
        let dock = |s: &MalusState| {
            let map = layer_map_for_output(s.space.outputs().next()?);
            let layer = map.layers().find(|l| l.namespace().contains("dock"))?;
            map.layer_geometry(layer).filter(|place| place.size.h > 40)
        };
        rig.until("el Dock", 30, |s| dock(s).is_some());
        rig.run(Duration::from_secs(3));
        let place = dock(&rig.state).unwrap();
        println!("  Dock en {place:?}");

        let shows_apps = |s: &MalusState| s.canopy.is_open() && s.canopy.mode == CanopyMode::Applications;
        // Solo están el icono, el separador y la papelera: el icono queda a la izquierda del centro.
        let y = f64::from(place.loc.y + place.size.h) - 32.0;
        let middle = f64::from(place.loc.x) + f64::from(place.size.w) / 2.0;
        let click = |rig: &mut Rig, x: f64| {
            rig.move_to((x, y));
            rig.run(Duration::from_millis(250));
            // Como en el equipo: Canopy ve la pulsación antes que nadie.
            if let Some(screen) = rig.state.canopy_output_geometry() {
                rig.state.canopy.handle_pointer_button(screen, (x, y).into(), LEFT);
            }
            rig.button(LEFT, true);
            rig.run(Duration::from_millis(60));
            rig.button(LEFT, false);
            rig.run(Duration::from_millis(900));
        };
        click(&mut rig, middle - 40.0);
        assert!(shows_apps(&rig.state), "el icono no abre la lista");
        click(&mut rig, middle - 40.0);
        assert!(!rig.state.canopy.is_open(), "otro clic no la cierra");
        click(&mut rig, middle - 40.0);
        assert!(shows_apps(&rig.state), "no se vuelve a abrir");

        // Juntar cuatro dedos hace lo mismo, una sola vez por gesto.
        rig.state.input_cfg.trackpad_apps_gesture = true;
        for open in [false, true] {
            assert!(rig.state.handle_gesture_pinch_begin(4));
            for scale in [0.9, 0.7, 0.6] {
                rig.state.handle_gesture_pinch_update(scale);
                rig.step();
            }
            rig.state.handle_gesture_pinch_end(false);
            assert_eq!(shows_apps(&rig.state), open, "al juntar los dedos");
        }
    }

    /// El telón del Centro de Control no se mueve ni cambia de fuerza al abrir el panel de una tarjeta
    /// y volver a la rejilla.
    #[test]
    #[ignore = "necesita un entorno aislado y los binarios"]
    fn the_control_center_veil_stays_put_while_a_panel_opens() {
        use crate::cc_glass::Scene;

        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let mut rig = Rig::new(&[("DP-1", 0)]);
        let _shell = rig.spawn(&bin.join("malus-de-shell"));
        let layer = |s: &MalusState, name: &str| {
            let map = layer_map_for_output(s.space.outputs().next()?);
            let layer = map.layers().find(|l| l.namespace() == name)?;
            with_renderer_surface_state(layer.wl_surface(), |s| s.buffer().is_some())?.then_some(())?;
            map.layer_geometry(layer)
        };
        let veil = |s: &MalusState| {
            let base = layer(s, "malus-control-center")?.to_physical_precise_round(1.75);
            let scene = Scene::build(
                base, &s.control_center_glass_regions, s.control_center_reveal, 1.0, 1.75, 1.0,
            )?;
            Some((scene.anchor, scene.veil))
        };
        let panel = |s: &MalusState| s.control_center_glass_regions.iter().map(|r| r.panel).fold(0.0, f32::max);
        let click = |rig: &mut Rig, x: f64, y: f64| {
            rig.move_to((x, y));
            rig.run(Duration::from_millis(120));
            rig.button(LEFT, true);
            rig.run(Duration::from_millis(60));
            rig.button(LEFT, false);
        };
        rig.run(Duration::from_secs(4));

        // El icono está hacia la derecha de la barra; dónde exactamente depende del reloj.
        let width = f64::from(rig.state.space.output_geometry(rig.state.space.outputs().next().unwrap()).unwrap().size.w);
        let mut x = width - 12.0;
        while layer(&rig.state, "malus-control-center").is_none() {
            assert!(x > width - 420.0, "no se encuentra el icono del Centro de Control");
            click(&mut rig, x, 12.0);
            rig.run(Duration::from_millis(500));
            x -= 14.0;
        }
        rig.run(Duration::from_millis(800));
        let base = layer(&rig.state, "malus-control-center").unwrap();
        let still = veil(&rig.state).unwrap();
        println!("  rejilla: capa {base:?}, telón {still:?}");
        assert_eq!(still.1, 1.0);

        let tile = *rig.state.control_center_glass_regions.iter()
            .filter(|r| r.is_plain_glass() && r.width > 100 && r.height < 80)
            .min_by_key(|r| (r.y, r.x))
            .unwrap();
        let at = |x: i32, y: i32| (f64::from(base.loc.x + x), f64::from(base.loc.y + y));
        let (tx, ty) = at(tile.x + tile.width - 24, tile.y + tile.height / 2);
        for closing in [false, true] {
            if closing {
                let (x, y) = (x + 14.0, 12.0);
                click(&mut rig, x, y);
            } else {
                click(&mut rig, tx, ty);
            }
            let (since, mut frames, mut moving) = (Instant::now(), 0, 0);
            while since.elapsed() < Duration::from_millis(900) {
                rig.step();
                let now = veil(&rig.state).expect("el Centro de Control sigue abierto");
                // La tarjeta crece un punto al pulsarla.
                let near = |a: i32, b: i32| (a - b).abs() <= 4;
                assert!(
                    now.1 == still.1
                        && near(now.0.loc.x, still.0.loc.x) && near(now.0.loc.y, still.0.loc.y)
                        && near(now.0.size.w, still.0.size.w) && near(now.0.size.h, still.0.size.h),
                    "a los {:?}, panel {}: {now:?}, antes {still:?}", since.elapsed(), panel(&rig.state),
                );
                frames += 1;
                moving += i32::from((0.01..0.99).contains(&panel(&rig.state)));
            }
            println!("  cerrando={closing}: {frames} vueltas, {moving} a medio camino, capa {:?}", layer(&rig.state, "malus-control-center"));
            assert!(moving > 3, "el panel no se ha movido");
            assert_eq!(panel(&rig.state), if closing { 0.0 } else { 1.0 });
            assert_eq!(veil(&rig.state), Some(still));
        }
    }

    /// «Vaciar basurero» en el menú del Dock pregunta antes. Cancelar no borra nada y confirmar sí. Con
    /// `MALUS_TEST_PHOTO` (el fondo) y `MALUS_TEST_OUT` deja ahí el aviso como se ve en pantalla.
    #[test]
    #[ignore = "necesita un entorno aislado y los binarios"]
    fn emptying_the_trash_from_the_dock_asks_first() {
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        // Esta prueba vacía el basurero: solo el de un HOME temporal y sin llegar a GVfs.
        assert!(home.starts_with(std::env::temp_dir()), "HOME no es el de pruebas");
        assert!(std::env::var_os("XDG_DATA_HOME").is_none(), "XDG_DATA_HOME apunta a otro basurero");
        assert_eq!(std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap(), "unix:path=/nonexistent");
        let files = home.join(".local/share/Trash/files");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::create_dir_all(home.join(".local/share/Trash/info")).unwrap();
        std::fs::write(files.join("nota.txt"), "x").unwrap();
        let conf = home.join(".config/malus-de");
        std::fs::create_dir_all(&conf).unwrap();
        std::fs::write(conf.join("dock.toml"), "magnification_enabled = false\nfolders = []\napps = []\n").unwrap();
        let photo = std::env::var("MALUS_TEST_PHOTO").ok();
        if let Some(photo) = &photo {
            let conf = crate::wallpaper::malus_config_dir();
            std::fs::create_dir_all(&conf).unwrap();
            std::fs::write(conf.join("wallpaper.toml"), format!("mode = \"image\"\nimage_path = {photo:?}\n")).unwrap();
        }

        let mut rig = Rig::new(&[("DP-1", 0)]);
        let _shell = rig.spawn(&bin.join("malus-de-shell"));
        let dock = |s: &MalusState| {
            let map = layer_map_for_output(s.space.outputs().next()?);
            let layer = map.layers().find(|l| l.namespace().contains("dock"))?;
            map.layer_geometry(layer).filter(|place| place.size.h > 40)
        };
        rig.until("el Dock", 30, |s| dock(s).is_some());
        rig.run(Duration::from_secs(3));
        let place = dock(&rig.state).unwrap();
        println!("  Dock en {place:?}");
        let click = |rig: &mut Rig, at: (f64, f64), button: u32| {
            rig.move_to(at);
            rig.run(Duration::from_millis(200));
            rig.button(button, true);
            rig.run(Duration::from_millis(60));
            rig.button(button, false);
            rig.run(Duration::from_millis(500));
        };
        let dialog = |s: &MalusState| {
            let window = s.space.elements().find(|w| w.geometry().size.w > 100)?;
            Some((window.clone(), Rectangle::new(s.space.element_location(window)?, window.geometry().size)))
        };
        // En el Dock solo están los que siempre salen; la papelera es la última.
        let y = f64::from(place.loc.y + place.size.h) - 32.0;
        let ask = |rig: &mut Rig| {
            let mut x = f64::from(place.loc.x + place.size.w) - 36.0;
            while popup_rect(&rig.state).is_none() {
                assert!(x > f64::from(place.loc.x), "no se encuentra la papelera");
                click(rig, (x, y), RIGHT);
                x -= 12.0;
            }
            let menu = popup_rect(&rig.state).unwrap();
            // Relativo al Dock. Con el pico y los márgenes de la sombra, «Vaciar» queda a media altura.
            let at = (
                f64::from(place.loc.x + menu.loc.x + menu.size.w / 2),
                f64::from(place.loc.y + menu.loc.y + menu.size.h / 2),
            );
            println!("  menú {menu:?}, clic en {at:?}");
            click(rig, at, LEFT);
            rig.until("el aviso", 5, |s| dialog(s).is_some());
            rig.run(Duration::from_millis(600));
        };

        ask(&mut rig);
        let (window, rect) = dialog(&rig.state).unwrap();
        println!("  aviso en {rect:?}");
        assert!(files.join("nota.txt").exists(), "se ha borrado sin preguntar");
        assert_eq!(rect.size.w, 304);
        assert!((rect.loc.x + rect.size.w / 2 - 1097).abs() <= 1, "centrado a lo ancho");
        assert!(rect.loc.y + rect.size.h / 2 < 1234 / 2 - 60, "por encima del centro");
        if photo.is_some() {
            let out = std::path::PathBuf::from(std::env::var("MALUS_TEST_OUT").unwrap());
            let Gpu { mut renderer, mut blur, shader, wallpaper, geometry, screen, scale } = Gpu::new(&rig);
            let destination = std::path::PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap())
                .join("malus-screenshot-trash.png");
            let id = rig.state.window_ids[window.toplevel().unwrap().wl_surface()];
            rig.state.pending_window_screenshot_requests.push_back(crate::screenshot_session::PendingWindowCapture {
                destination: destination.clone(),
                window_id: Some(id),
                output_name: None,
            });
            crate::capture::process_window_captures(
                &mut rig.state, &mut renderer, shader.as_ref(), Some(&mut blur), &wallpaper, "DP-1", geometry,
                screen, scale, Some(20), false,
            );
            std::fs::copy(&destination, out.join("empty-trash.png")).unwrap();
        }

        let bottom = f64::from(rect.loc.y + rect.size.h) - 30.0;
        let gone = |s: &MalusState| dialog(s).is_none();
        click(&mut rig, (f64::from(rect.loc.x) + 80.0, bottom), LEFT);
        rig.until("se cierra al cancelar", 2, gone);
        assert!(files.join("nota.txt").exists(), "cancelar ha borrado");

        ask(&mut rig);
        click(&mut rig, (f64::from(rect.loc.x + rect.size.w) - 80.0, bottom), LEFT);
        rig.until("se cierra al vaciar", 2, gone);
        let since = Instant::now();
        while files.join("nota.txt").exists() {
            assert!(since.elapsed() < Duration::from_secs(10), "no se ha vaciado");
            rig.step();
        }
    }

    /// El Organizador visual con ventanas de verdad: qué queda a la vista y qué va a la franja.
    #[test]
    #[ignore = "necesita un entorno aislado y los binarios"]
    fn the_stage_keeps_one_app_in_view() {
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let mut rig = Rig::new(&[("DP-1", 0)]);
        rig.state.desktop_dock_cfg = Default::default();
        rig.state.desktop_dock_cfg.stage_manager_recent_apps = true;
        let mut apps = Vec::new();
        let mut open = |rig: &mut Rig, name: &str| -> u64 {
            let before: Vec<u64> = rig.state.window_ids.values().copied().collect();
            apps.push(rig.spawn(&bin.join(name)));
            let ready = |s: &MalusState| {
                s.space.elements().find_map(|w| {
                    let id = *s.window_ids.get(w.toplevel()?.wl_surface())?;
                    (w.geometry().size.w > 100 && !before.contains(&id)).then_some(id)
                })
            };
            rig.until(name, 20, |s| ready(s).is_some());
            let id = ready(&rig.state).unwrap();
            rig.run(Duration::from_millis(700));
            id
        };
        let in_view = |s: &MalusState| -> Vec<u64> {
            let mut ids: Vec<u64> = s
                .space
                .elements()
                .filter_map(|w| s.window_ids.get(w.toplevel()?.wl_surface()).copied())
                .collect();
            ids.sort_unstable();
            ids
        };
        let strip = |s: &MalusState| s.stage.items("DP-1");
        let focus = |s: &MalusState| {
            let focused = s.seat.get_keyboard().and_then(|k| k.current_focus())?;
            s.window_ids.get(&focused).copied()
        };
        let window = |s: &MalusState, id: u64| {
            let surface = s.window_ids.iter().find(|(_, i)| **i == id).unwrap().0.clone();
            s.window_for_surface(&surface).unwrap()
        };
        let place = |rig: &mut Rig, id: u64, at: (i32, i32)| {
            let w = window(&rig.state, id);
            rig.state.space.map_element(w, at, false);
        };
        let press = |rig: &mut Rig, p: Point<f64, Logical>, down: bool| {
            rig.state.last_pointer_location = Some(p);
            rig.move_to((p.x, p.y));
            assert!(rig.state.handle_stage_button(p, LEFT, down));
        };

        let gallery = open(&mut rig, "malus-de-ui-gallery");
        let gallery2 = open(&mut rig, "malus-de-ui-gallery");
        let terminal = open(&mut rig, "malus-de-terminal");
        let settings = open(&mut rig, "malus-de-settings");
        for (i, id) in [gallery, gallery2, terminal, settings].into_iter().enumerate() {
            place(&mut rig, id, (420 + 60 * i as i32, 120 + 40 * i as i32));
        }

        println!("1. Al activarlo queda la activa, y las del mismo tipo se apilan");
        rig.state.switch_to_window(settings);
        rig.state.desktop_dock_cfg.stage_manager_enabled = true;
        rig.step();
        assert_eq!(in_view(&rig.state), [settings]);
        let mut piles = strip(&rig.state);
        piles.iter_mut().for_each(|p| p.sort_unstable());
        piles.sort();
        assert_eq!(piles, [vec![gallery, gallery2], vec![terminal]]);
        rig.until("en la franja", 3, |s| !s.stage.is_animating());

        println!("2. Clic en la Terminal: cambia el sitio con la que estaba");
        let slot = strip(&rig.state).iter().position(|p| p.contains(&terminal)).unwrap();
        let home = rig.state.minimized_windows.values().map(|(w, loc)| (w.clone(), *loc)).collect::<Vec<_>>();
        let at = rig.state.stage.thumb_center(terminal).unwrap();
        assert!(rig.state.handle_stage_motion(at), "el puntero está sobre la miniatura");
        rig.run(Duration::from_millis(300));
        press(&mut rig, at, true);
        press(&mut rig, at, false);
        assert_eq!(in_view(&rig.state), [terminal]);
        assert_eq!(strip(&rig.state)[slot], [settings]);
        assert_eq!(focus(&rig.state), Some(terminal));
        rig.until("cambiadas", 3, |s| !s.stage.is_animating());
        let shown = window(&rig.state, terminal);
        let expected = home.iter().find(|(w, _)| *w == shown).unwrap().1;
        assert_eq!(rig.state.space.element_location(&shown), Some(expected), "vuelve a su sitio");

        println!("3. Una pila trae todas sus ventanas");
        rig.state.switch_to_window(gallery);
        assert_eq!(in_view(&rig.state), [gallery, gallery2]);
        assert_eq!(focus(&rig.state), Some(gallery));
        rig.until("juntas", 3, |s| !s.stage.is_animating());

        println!("4. Minimizar lleva a la franja, no al Dock");
        let surface = window(&rig.state, gallery).toplevel().unwrap().clone();
        rig.state.minimize_toplevel(&surface);
        assert!(rig.state.active_animations.is_empty(), "sin el efecto del Dock");
        assert_eq!(in_view(&rig.state), [gallery2]);
        assert!(strip(&rig.state).contains(&vec![gallery]));
        assert_eq!(focus(&rig.state), Some(gallery2));
        rig.until("minimizada", 3, |s| !s.stage.is_animating());
        rig.state.switch_to_window(gallery);
        assert_eq!(in_view(&rig.state), [gallery, gallery2], "se une a la suya");

        println!("5. Una aplicación nueva se queda con la pantalla");
        let branches = open(&mut rig, "malus-de-branches");
        assert_eq!(in_view(&rig.state), [branches]);
        rig.until("abierta", 3, |s| !s.stage.is_animating());
        assert_eq!(strip(&rig.state).len(), 3);

        println!("6. Arrastrar una miniatura al centro la une a lo que hay");
        let at = rig.state.stage.thumb_center(terminal).unwrap();
        press(&mut rig, at, true);
        for x in [60.0, 150.0, 260.0, 700.0] {
            assert!(rig.state.handle_stage_motion((at.x.max(x), at.y).into()));
            rig.run(Duration::from_millis(90));
        }
        // Quieta en la mano, no se escapa a la franja.
        rig.run(Duration::from_millis(1200));
        assert_eq!(rig.state.stage.sprite(terminal).map(|s| s.far.x), Some(1.0), "sigue en la mano");
        press(&mut rig, (700.0, 500.0).into(), false);
        let mut both = [terminal, branches];
        both.sort_unstable();
        assert_eq!(in_view(&rig.state), both);
        rig.until("unida", 3, |s| !s.stage.is_animating());

        println!("7. Arrastrar una ventana al borde la guarda, y vuelve a donde estaba");
        let dragged = window(&rig.state, terminal);
        let home = rig.state.space.element_location(&dragged).unwrap();
        for x in [600.0, 300.0, 200.0, 60.0] {
            rig.state.space.map_element(dragged.clone(), (x as i32 - 200, 400), false);
            assert_eq!(rig.state.stage_drag_window(&dragged, (x, 410.0).into()), x < 357.0);
            rig.run(Duration::from_millis(120));
        }
        // De vuelta a su tamaño se ve la ventana de verdad, no su foto.
        rig.state.stage_drag_window(&dragged, (600.0, 410.0).into());
        rig.run(Duration::from_millis(1200));
        assert!(!rig.state.stage.draws(Some(terminal)));
        rig.state.stage_drag_window(&dragged, (60.0, 410.0).into());
        rig.run(Duration::from_millis(300));
        assert!(rig.state.stage_drop_window(&dragged, (60.0, 410.0).into(), home));
        assert_eq!(in_view(&rig.state), [branches]);
        rig.until("guardada", 3, |s| !s.stage.is_animating());
        rig.state.switch_to_window(terminal);
        assert_eq!(rig.state.space.element_location(&dragged), Some(home));
        rig.until("fuera", 3, |s| !s.stage.is_animating());
        assert!(!rig.state.stage_drag_window(&dragged, (60.0, 410.0).into()), "la única no encoge");

        println!("7b. Lo mismo con el ratón de verdad, que tiene el puntero bloqueado al soltar");
        rig.state.switch_to_window(gallery);
        assert_eq!(in_view(&rig.state), [gallery, gallery2]);
        rig.until("juntas", 3, |s| !s.stage.is_animating());
        let dragged = window(&rig.state, gallery2);
        place(&mut rig, gallery2, (600, 300));
        rig.state.space.raise_element(&dragged, false);
        // Un bloqueo no falla: se queda esperando para siempre.
        let (done, waiting) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            if waiting.recv_timeout(Duration::from_secs(20)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                eprintln!("el compositor se ha bloqueado al soltar la ventana");
                std::process::abort();
            }
        });
        rig.move_to((800.0, 320.0));
        assert!(!rig.button(LEFT, true));
        let pointer = rig.state.seat.get_pointer().unwrap();
        let grab = crate::grabs::MoveSurfaceGrab {
            start_data: pointer.grab_start_data().unwrap(),
            window: dragged.clone(),
            initial_window_location: (600, 300).into(),
            is_snapped: false,
            has_dragged: false,
            left_from: None,
        };
        pointer.set_grab(
            &mut rig.state,
            grab,
            SERIAL_COUNTER.next_serial(),
            smithay::input::pointer::Focus::Clear,
        );
        for x in [600.0, 300.0, 150.0, 60.0] {
            rig.move_to((x, 420.0));
            rig.run(Duration::from_millis(60));
        }
        rig.button(LEFT, false);
        done.send(()).unwrap();
        assert!(!pointer.is_grabbed());
        assert_eq!(in_view(&rig.state), [gallery]);
        assert!(strip(&rig.state).contains(&vec![gallery2]));
        rig.until("guardada", 3, |s| !s.stage.is_animating());

        println!("8. Una a la vez");
        rig.state.desktop_dock_cfg.stage_manager_app_windows = 1;
        rig.state.switch_to_window(gallery2);
        assert_eq!(in_view(&rig.state), [gallery2]);
        rig.state.switch_to_window(gallery);
        assert_eq!(in_view(&rig.state), [gallery]);
        assert!(strip(&rig.state).contains(&vec![gallery2]));
        rig.until("cambiadas", 3, |s| !s.stage.is_animating());

        println!("9. Una ventana encima esconde la franja, y el borde la saca");
        let at = rig.state.stage.thumb_center(gallery2).unwrap();
        place(&mut rig, gallery, (40, 200));
        rig.state.last_pointer_location = Some((900.0, 600.0).into());
        rig.run(Duration::from_millis(600));
        assert!(!rig.state.handle_stage_motion(at));
        rig.state.last_pointer_location = Some((0.0, 600.0).into());
        rig.run(Duration::from_millis(600));
        rig.state.last_pointer_location = Some(at);
        rig.run(Duration::from_millis(100));
        assert!(rig.state.handle_stage_motion(at));

        println!("10. Mission Control las enseña todas");
        rig.state.open_expose(crate::expose::ExposeMode::Global);
        assert_eq!(rig.state.expose.slots.len(), 5);
        let index = rig.state.expose.slots.iter().position(|s| s.window_id == settings).unwrap();
        rig.state.close_expose(Some(index));
        assert_eq!(in_view(&rig.state), [settings]);
        rig.state.expose.close_immediately();
        rig.run(Duration::from_millis(600));

        println!("11. Cerrar una de la franja, y al desactivarlo vuelven las demás");
        rig.state.close_window_by_id(branches);
        rig.until("cerrada", 5, |s| !s.window_ids.values().any(|id| *id == branches));
        rig.run(Duration::from_millis(300));
        assert!(!strip(&rig.state).concat().contains(&branches));
        rig.state.desktop_dock_cfg.stage_manager_enabled = false;
        rig.step();
        let mut all = [gallery, gallery2, terminal, settings];
        all.sort_unstable();
        assert_eq!(in_view(&rig.state), all);
        assert!(rig.state.minimized_windows.is_empty());
        assert_eq!(focus(&rig.state), Some(settings));
        rig.until("en su sitio", 3, |s| !s.stage.is_animating());
        assert!(all.iter().all(|id| !rig.state.stage.draws(Some(*id))));

        println!("12. Una pila de cuatro enseña tres y se queda quieta");
        let mut pile = vec![gallery, gallery2];
        for _ in 0..2 {
            pile.push(open(&mut rig, "malus-de-ui-gallery"));
        }
        pile.sort_unstable();
        rig.state.desktop_dock_cfg.stage_manager_app_windows = 0;
        rig.state.switch_to_window(settings);
        rig.state.desktop_dock_cfg.stage_manager_enabled = true;
        rig.step();
        assert!(strip(&rig.state).iter().any(|p| p.len() == 4));
        rig.until("apiladas", 3, |s| !s.stage.is_animating());
        for _ in 0..30 {
            rig.run(Duration::from_millis(30));
            assert!(!rig.state.stage.is_animating(), "la pila parpadea");
            assert_eq!(pile.iter().filter(|id| rig.state.stage.sprite(**id).is_some()).count(), 3);
        }
        rig.state.switch_to_window(gallery);
        assert_eq!(in_view(&rig.state), pile, "vuelven las cuatro");
        rig.until("fuera de la pila", 3, |s| !s.stage.is_animating());
    }

    /// «Editar controles» solo esconde las ventanas de su pantalla.
    #[test]
    #[ignore = "necesita un entorno aislado y los binarios"]
    fn the_control_gallery_only_clears_its_own_screen() {
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let mut rig = Rig::new(&[("DP-1", 0), ("HDMI-A-1", 2194)]);
        let program = bin.join("malus-de-ui-gallery");
        let _apps = [rig.spawn(&program), rig.spawn(&program)];
        rig.until("dos ventanas", 20, |s| {
            s.space.elements().filter(|w| w.geometry().size.w > 100).count() == 2
        });
        rig.run(Duration::from_millis(700));
        let windows: Vec<_> = rig.state.space.elements().cloned().collect();
        let surface = |i: usize| windows[i].toplevel().unwrap().wl_surface().clone();
        for (window, x) in windows.iter().zip([200, 2400]) {
            rig.state.space.map_element(window.clone(), (x, 200), false);
        }
        let points: [Point<f64, Logical>; 2] = [(400.0, 400.0).into(), (2600.0, 400.0).into()];
        let alphas = |s: &MalusState| [0, 1].map(|i| s.gallery_windows.window_alpha(&surface(i), Instant::now()));
        let reachable = |s: &MalusState| points.map(|p| s.window_under(p).is_some());
        let focus = |rig: &mut Rig, i: usize| {
            rig.state.set_keyboard_focus_with_sync(Some(surface(i)), SERIAL_COUNTER.next_serial());
            rig.run(Duration::from_millis(50));
        };
        let open = |rig: &mut Rig| {
            rig.state.set_keyboard_focus_with_sync(None, SERIAL_COUNTER.next_serial());
            rig.state.hide_windows_for_gallery("DP-1", Instant::now());
            rig.run(Duration::from_millis(300));
            assert_eq!(alphas(&rig.state), [0.0, 1.0]);
            assert_eq!(reachable(&rig.state), [false, true]);
        };

        println!("1. Usar la de la otra pantalla no la cierra");
        assert_eq!(reachable(&rig.state), [true, true]);
        open(&mut rig);
        focus(&mut rig, 1);
        assert_eq!(alphas(&rig.state), [0.0, 1.0]);

        println!("2. Activar una escondida, sí");
        focus(&mut rig, 0);
        rig.until("de vuelta", 2, |s| !s.gallery_windows.is_active());
        assert_eq!((alphas(&rig.state), reachable(&rig.state)), ([1.0, 1.0], [true, true]));

        println!("3. Y abrir una nueva");
        open(&mut rig);
        let _late = rig.spawn(&program);
        rig.until("de vuelta", 20, |s| !s.gallery_windows.is_active());
        assert_eq!(alphas(&rig.state), [1.0, 1.0]);
    }

    /// Cerrar escritorios desde Mission Control no pierde ventanas, ni siquiera las minimizadas.
    #[test]
    #[ignore = "necesita un entorno aislado y los binarios"]
    fn closing_spaces_keeps_their_windows() {
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let mut rig = Rig::new(&[("DP-1", 0)]);
        let gallery = bin.join("malus-de-ui-gallery");
        let _apps = [rig.spawn(&gallery), rig.spawn(&gallery), rig.spawn(&gallery)];
        rig.until("tres ventanas", 20, |s| {
            s.space.elements().filter(|w| w.geometry().size.w > 100).count() == 3
        });
        let windows: Vec<_> = rig.state.space.elements().cloned().collect();
        let surface = |i: usize| windows[i].toplevel().unwrap().wl_surface().clone();
        let place = |i: i32| Point::<i32, Logical>::from((100 + 200 * i, 100 + 50 * i));
        for (i, window) in windows.iter().enumerate() {
            rig.state.space.map_element(window.clone(), place(i as i32), false);
        }
        let shown = |s: &MalusState| windows.iter().filter(|w| s.space.elements().any(|e| e == *w)).count();
        let open = |rig: &mut Rig| {
            rig.state.open_expose(crate::expose::ExposeMode::Global);
            rig.state.expose.progress = 1.0;
        };
        // Pasa por la miniatura y pulsa su botón, como con el ratón.
        let close = |rig: &mut Rig, idx: usize| {
            let thumb = rig.state.expose.spaces_bar_hitboxes[idx].rect.to_f64();
            rig.state.handle_expose_pointer_motion(thumb.loc + Point::from((60.0, 40.0)));
            assert_eq!(rig.state.expose.hovered_space_close, None);
            let button = thumb.loc + Point::from((-1.0, 4.0));
            rig.state.handle_expose_pointer_motion(button);
            assert_eq!(rig.state.expose.hovered_space_close, Some(idx));
            assert!(rig.state.handle_expose_pointer_button(button, LEFT, true));
            assert!(rig.state.handle_expose_pointer_button(button, LEFT, false));
        };

        println!("1. Uno solo no se cierra");
        assert_eq!(rig.state.workspaces.count(), 1);
        open(&mut rig);
        let corner = rig.state.expose.spaces_bar_hitboxes[0].rect.to_f64().loc + Point::from((2.0, 2.0));
        assert_eq!(rig.state.expose.hit_test_space_close(corner), None);
        rig.state.close_workspace(0);
        assert_eq!((rig.state.workspaces.count(), shown(&rig.state)), (1, 3));

        println!("2. Cerrar otro: sus ventanas vienen aquí, debajo");
        rig.state.workspaces.add_workspace().unwrap();
        rig.state.workspaces.add_workspace().unwrap();
        rig.state.move_window_to_workspace(windows[2].clone(), place(2), 1);
        assert_eq!(shown(&rig.state), 2);
        close(&mut rig, 1);
        assert_eq!((rig.state.workspaces.count(), rig.state.workspaces.active_index), (2, 0));
        assert_eq!(rig.state.space.elements().next(), Some(&windows[2]));
        assert_eq!(rig.state.space.element_location(&windows[2]), Some(place(2)));
        assert_eq!(rig.state.expose.slots.len(), 3);
        assert!(rig.state.expose.active, "Mission Control sigue abierto");

        println!("3. Cerrar el activo: se pasa al de al lado, con todas y una minimizada");
        rig.state.move_window_to_workspace(windows[1].clone(), place(1), 1);
        rig.state.expose.close_immediately();
        rig.state.apply_workspace_switch(1);
        assert_eq!(shown(&rig.state), 1);
        rig.state.minimized_windows.insert(surface(1), (windows[1].clone(), place(1)));
        rig.state.minimized_window_workspaces.insert(surface(1), 1);
        rig.state.space.unmap_elem(&windows[1]);
        open(&mut rig);
        close(&mut rig, 1);
        assert_eq!((rig.state.workspaces.count(), rig.state.workspaces.active_index), (1, 0));
        assert_eq!(shown(&rig.state), 2);
        assert_eq!(rig.state.minimized_window_workspaces[&surface(1)], 0);
        assert!(rig.state.workspaces.workspaces[0].hidden_windows.is_empty());

        rig.run(Duration::from_millis(300));
        assert!(windows.iter().all(smithay::utils::IsAlive::alive), "siguen vivas");
    }

    /// El Dock no se mueve mientras se cambia su ampliación: su fondo de cristal, que coloca el
    /// compositor, va siempre donde lo dibuja el Dock, y las ventanas no pierden ni ganan sitio.
    #[test]
    #[ignore = "necesita un entorno aislado y los binarios"]
    fn the_dock_stays_put_while_its_magnification_changes() {
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        assert!(home.starts_with(std::env::temp_dir()), "HOME no es el de pruebas");
        let conf = home.join(".config/malus-de");
        std::fs::create_dir_all(&conf).unwrap();
        let write = |max: u32| {
            let text = format!("icon_size = 48\nmagnification_enabled = true\nmagnification_max_size = {max}\nfolders = []\napps = []\n");
            std::fs::write(conf.join("dock.toml"), text).unwrap();
        };
        write(60);
        let mut rig = Rig::new(&[("DP-1", 0)]);
        let _shell = rig.spawn(&bin.join("malus-de-shell"));
        // Borde de arriba del cristal, alto del cristal y fin de la zona útil.
        let place = |s: &MalusState| {
            let output = s.space.outputs().next()?;
            let map = layer_map_for_output(output);
            let layer = map.layers().find(|l| l.namespace().contains("dock"))?;
            let rect = map.layer_geometry(layer).filter(|rect| rect.size.h > 40)?;
            let usable = s.usable_zone_from_layer_map(output, &map);
            Some((rect.loc.y + s.dock_blur_headroom, rect.size.h - s.dock_blur_headroom, usable.loc.y + usable.size.h))
        };
        rig.until("el Dock", 30, |s| place(s).is_some());
        rig.run(Duration::from_secs(3));
        let rest = place(&rig.state).unwrap();
        let mut off = Vec::new();
        for max in (48..=96).step_by(4).chain((48..=96).rev().step_by(4)) {
            write(max);
            malus_de_common::ipc::IpcClient::send_command(IpcMessage::ReloadDockConfig).unwrap();
            for _ in 0..12 {
                rig.step();
                off.push(place(&rig.state).unwrap());
            }
        }
        let jumps: Vec<_> = off.iter().filter(|now| **now != rest).collect();
        let farthest = jumps.iter().map(|now| (now.0 - rest.0).abs()).max().unwrap_or(0);
        println!("  reposo {rest:?}; fuera de sitio en {} de {} pasos, hasta {farthest} px", jumps.len(), off.len());
        assert!(jumps.is_empty());
    }

    /// Activar una app cuyas ventanas están en otro espacio lleva a él, y lo deja al lado.
    #[test]
    #[ignore = "necesita un entorno aislado y los binarios"]
    fn activating_an_app_goes_to_its_space() {
        let bin = std::path::PathBuf::from(std::env::var("MALUS_DE_BIN_DIR").unwrap());
        let mut rig = Rig::new(&[("DP-1", 0)]);
        rig.state.desktop_dock_cfg = Default::default();
        let gallery = bin.join("malus-de-ui-gallery");
        let _apps = [rig.spawn(&gallery), rig.spawn(&gallery)];
        rig.until("dos ventanas", 20, |s| s.space.elements().filter(|w| w.geometry().size.w > 100).count() == 2);
        let windows: Vec<_> = rig.state.space.elements().cloned().collect();
        let surface = |i: usize| windows[i].toplevel().unwrap().wl_surface().clone();
        let id = |s: &MalusState, i: usize| s.window_ids[&surface(i)];
        let app = crate::state::toplevel_info(&surface(0)).0.unwrap();
        // Las dos en el tercero de cuatro, con una minimizada en el cuarto.
        (0..3).for_each(|_| assert!(rig.state.workspaces.add_workspace().is_some()));
        for window in &windows {
            rig.state.move_window_to_workspace(window.clone(), (100, 100).into(), 2);
        }
        let last = rig.state.workspaces.workspaces[3].id;
        let ids = |s: &MalusState| s.workspaces.workspaces.iter().map(|w| w.id).collect::<Vec<_>>();
        let before = ids(&rig.state);
        let arrive = |s: &mut MalusState| s.commit_pending_workspace_switch(false);

        println!("1. Sin la opción, no se va a ninguna parte");
        rig.state.desktop_dock_cfg.mc_switch_to_space_with_app = false;
        assert!(!rig.state.activate_or_restore_app(&app));
        assert!(!arrive(&mut rig.state));

        println!("2. Con ella y sin reordenar: al tercero");
        rig.state.desktop_dock_cfg.mc_switch_to_space_with_app = true;
        rig.state.desktop_dock_cfg.mc_auto_rearrange_spaces = false;
        assert!(rig.state.activate_or_restore_app(&app));
        assert!(arrive(&mut rig.state));
        assert_eq!((rig.state.workspaces.active_index, ids(&rig.state)), (2, before.clone()));
        assert_eq!(rig.state.space.elements().count(), 2);

        println!("3. Reordenando: queda a la derecha, y la ventana pedida delante");
        rig.state.apply_workspace_switch(0);
        rig.state.minimized_window_workspaces.insert(surface(1), 3);
        rig.state.desktop_dock_cfg.mc_auto_rearrange_spaces = true;
        let wanted = id(&rig.state, 0);
        rig.state.switch_to_window(wanted);
        assert!(arrive(&mut rig.state));
        assert_eq!(rig.state.workspaces.active_index, 1);
        assert_eq!(ids(&rig.state), [before[0], before[2], before[1], before[3]]);
        assert_eq!(rig.state.space.elements().last(), Some(&windows[0]));
        assert_eq!(rig.state.seat.get_keyboard().unwrap().current_focus(), Some(surface(0)));
        let space = rig.state.minimized_window_workspaces[&surface(1)];
        assert_eq!(rig.state.workspaces.workspaces[space].id, last);
        rig.run(Duration::from_millis(200));
        assert!(windows.iter().all(smithay::utils::IsAlive::alive));
    }
}
