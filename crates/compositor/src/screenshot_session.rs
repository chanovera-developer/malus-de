//! Lo que une la interfaz de captura con el escritorio: qué hay bajo el puntero, los ajustes que se
//! recuerdan y las órdenes a `malus-de-screenshot`, que es quien guarda las capturas.

use malus_de_common::{
    config::DockPosition,
    i18n::t,
    screenshot::{dated_file_name, ScreenshotConfig, ScreenshotDestination},
};
use smithay::{
    backend::input::ButtonState,
    desktop::{layer_map_for_output, PopupManager, Window},
    input::{
        keyboard::{Keysym, ModifiersState},
        pointer::CursorImageStatus,
    },
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Physical, Point, Rectangle},
    wayland::{seat::WaylandFocus, shell::wlr_layer::Layer as WlrLayer},
};
use std::time::Duration;

use crate::recording::RecordedArea;
use crate::screenshot_ui::{CaptureTarget, HoveredTarget, ScreenshotPointerResult, ScreenshotUiMode};
use crate::state::{is_dock_namespace, is_top_bar_namespace, MalusState};

const BTN_LEFT: u32 = 0x110;
/// Un Dock más fino está escondido.
const MIN_DOCK_THICKNESS: i32 = 12;

/// Captura que espera al siguiente fotograma: una ventana aislada o, sin `window_id`, el fondo.
#[derive(Debug, Clone)]
pub struct PendingWindowCapture {
    pub destination: std::path::PathBuf,
    pub window_id: Option<u64>,
    pub output_name: Option<String>,
}

/// Captura de una pantalla entera.
#[derive(Debug, Clone)]
pub struct PendingScreenCapture {
    pub destination: std::path::PathBuf,
    pub output_name: Option<String>,
    pub show_pointer: bool,
}

/// Lo que se ve de `rect` en una pantalla, respecto a su esquina.
fn visible_on(rect: Rectangle<i32, Logical>, output: Rectangle<i32, Logical>) -> Option<Rectangle<i32, Logical>> {
    let mut visible = rect.intersection(output).filter(|r| !r.is_empty())?;
    visible.loc -= output.loc;
    Some(visible)
}

/// La barra del Dock, sin el hueco para ampliar los iconos.
fn dock_bar(
    layer: Rectangle<i32, Logical>,
    headroom: i32,
    position: DockPosition,
) -> Option<Rectangle<i32, Logical>> {
    let physical: Rectangle<i32, Physical> =
        Rectangle::new((layer.loc.x, layer.loc.y).into(), (layer.size.w, layer.size.h).into());
    let bar = crate::backend::dock_clip_rect(physical, headroom, 1.0, position);
    (bar.size.w.min(bar.size.h) > MIN_DOCK_THICKNESS)
        .then(|| Rectangle::new((bar.loc.x, bar.loc.y).into(), (bar.size.w, bar.size.h).into()))
}

impl MalusState {
    fn screenshot_command(&self) -> std::process::Command {
        let mut command =
            std::process::Command::new(malus_de_common::paths::binary("malus-de-screenshot"));
        command.env("WAYLAND_DISPLAY", &self.socket_name).env("GDK_BACKEND", "wayland");
        command
    }

    fn spawn_screenshot(&self, mut command: std::process::Command) {
        match command.spawn() {
            // Sin esperarlo quedaría como proceso zombi hasta cerrar la sesión.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(error) => tracing::error!("No se pudo iniciar la captura de pantalla: {error}"),
        }
    }

    /// `copy`: al portapapeles, en vez de donde se guardan las demás.
    pub fn start_full_screenshot(&self, copy: bool) {
        if self.is_session_locked() {
            return;
        }
        let mut command = self.screenshot_command();
        command.args(["--mode", "full"]);
        if copy {
            command.arg("--clipboard-only");
        }
        self.spawn_screenshot(command);
    }

    /// `copy`: al portapapeles, en vez de donde se guardan las demás.
    pub fn start_area_screenshot(&self, copy: bool) {
        if self.is_session_locked() {
            return;
        }
        let mut command = self.screenshot_command();
        command.args(["--mode", "area"]);
        if copy {
            command.arg("--clipboard-only");
        }
        self.spawn_screenshot(command);
    }

    pub fn screenshot_ui_output_geometry(&self) -> Rectangle<i32, Logical> {
        self.screenshot_ui_output()
            .and_then(|output| self.space.output_geometry(&output))
            .unwrap_or_default()
    }

    fn screenshot_ui_output(&self) -> Option<Output> {
        self.screenshot_ui
            .target_output
            .as_deref()
            .and_then(|name| self.space.outputs().find(|o| o.name() == name).cloned())
            .or_else(|| self.primary_output())
            .or_else(|| self.space.outputs().next().cloned())
    }

    /// Lo que captura un clic en `point`: el Dock o la barra superior, una ventana o el fondo.
    fn screenshot_target_at(&self, output: &Output, point: Point<f64, Logical>) -> Option<HoveredTarget> {
        let output_geo = self.space.output_geometry(output)?;
        if !output_geo.to_f64().contains(point) {
            return None;
        }
        if !self.has_fullscreen_window_on_output(output) {
            let position = self.dock_position_for_output(output);
            let layers = layer_map_for_output(output);
            for layer in layers.layers() {
                let Some(mut rect) = layers.layer_geometry(layer) else {
                    continue;
                };
                let is_dock = is_dock_namespace(layer.namespace());
                if is_dock {
                    let Some(bar) = dock_bar(rect, self.dock_blur_headroom, position) else {
                        continue;
                    };
                    rect = bar;
                } else if !is_top_bar_namespace(layer.namespace()) {
                    continue;
                }
                rect.loc += output_geo.loc;
                if !rect.to_f64().contains(point) {
                    continue;
                }
                let radius = if is_dock {
                    f64::from(self.dock_cfg.corner_radius).min(f64::from(rect.size.w.min(rect.size.h)) * 0.5)
                } else {
                    0.0
                };
                return Some(HoveredTarget {
                    target: CaptureTarget::Layer,
                    rect: visible_on(rect, output_geo)?,
                    radius,
                });
            }
        }

        let window = (!self.desktop_shown_at(point))
            .then(|| {
                self.space.elements().rev().find_map(|window| {
                    let rect = self.window_frame_rect(window)?;
                    rect.to_f64().contains(point).then_some((window, rect))
                })
            })
            .flatten();
        let Some((window, rect)) = window else {
            return Some(HoveredTarget {
                target: CaptureTarget::Desktop,
                rect: Rectangle::from_size(output_geo.size),
                radius: 0.0,
            });
        };
        let surface = window.wl_surface()?;
        let id = self.window_ids.get(surface.as_ref()).copied()?;
        let is_fullscreen = window.toplevel().is_some_and(|toplevel| {
            toplevel.current_state().states.contains(
                smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Fullscreen,
            )
        });
        Some(HoveredTarget {
            target: CaptureTarget::Window(id),
            rect: visible_on(rect, output_geo)?,
            radius: if is_fullscreen { 0.0 } else { self.screenshot_ui.window_radius },
        })
    }

    pub fn window_by_id(&self, window_id: u64) -> Option<Window> {
        self.space
            .elements()
            .find(|w| {
                w.wl_surface().and_then(|s| self.window_ids.get(s.as_ref()).copied())
                    == Some(window_id)
            })
            .cloned()
    }

    /// Dónde está en la pantalla la ventana que se graba, si se ve entera y sin nada encima: entonces
    /// basta con copiarla del fotograma. Si no, la dibuja aparte [`crate::capture::record_window_frame`].
    pub fn recorded_window_on_screen(&self, output: &Output, window_id: u64) -> Option<Rectangle<i32, Logical>> {
        let output_geo = self.space.output_geometry(output)?;
        let window = self.window_by_id(window_id)?;
        let rect = self.window_frame_rect(&window)?;
        let moving = self.expose.active
            || self.show_desktop.is_active()
            || self.stage.is_animating()
            || self.workspace_transition.is_some()
            || self.theme_transition_started_at.is_some()
            || !self.snap_transitions.is_empty()
            || !self.active_animations.is_empty();
        let name = output.name();
        let covered = self.canopy.should_render_on_output(&name)
            || self.screenshot_ui.should_render_on_output(&name)
            || self.snap_layouts.should_render_on_output(&name)
            || self.media_keys.should_render_on_output(&name)
            || self.deck_should_render_on_output(&name)
            || self.app_switcher.bar.needs_frame();
        if moving || covered || !output_geo.contains_rect(rect) {
            return None;
        }
        // Sus propios menús sí forman parte de la grabación; los de otras, no.
        let surface = window.wl_surface()?;
        let own_popups = PopupManager::popups_for_surface(surface.as_ref()).count();
        if self.active_popups.iter().filter(|popup| popup.alive()).count() > own_popups {
            return None;
        }
        let window_above = self
            .space
            .elements()
            .skip_while(|other| **other != window)
            .skip(1)
            .filter_map(|other| self.window_frame_rect(other))
            .any(|other| other.overlaps(rect));
        if window_above {
            return None;
        }
        let position = self.dock_position_for_output(output);
        let layers = layer_map_for_output(output);
        let layer_above = layers.layers().any(|layer| {
            if !matches!(layer.layer(), WlrLayer::Top | WlrLayer::Overlay) {
                return false;
            }
            let Some(mut area) = layers.layer_geometry(layer) else {
                return false;
            };
            if is_dock_namespace(layer.namespace()) {
                let Some(bar) = dock_bar(area, self.dock_blur_headroom, position) else {
                    return false;
                };
                area = bar;
            }
            area.loc += output_geo.loc;
            area.overlaps(rect)
        });
        (!layer_above).then_some(Rectangle::new(rect.loc - output_geo.loc, rect.size))
    }

    pub fn start_ocr_screenshot(&mut self) {
        self.open_screenshot_ui(Some(ScreenshotUiMode::OcrArea));
    }

    pub fn start_interactive_screenshot(&mut self) {
        if self.screenshot_ui.is_open() {
            self.screenshot_ui.close();
            self.after_screenshot_input();
            return;
        }
        self.open_screenshot_ui(None);
    }

    /// Abre la barra en la pantalla del puntero; sin `mode`, en el último que se usó.
    pub fn open_screenshot_ui(&mut self, mode: Option<ScreenshotUiMode>) {
        if self.is_session_locked() || malus_de_common::screen_time::capture_refused() {
            return;
        }
        self.snap_layouts.close();
        let pointer = self.seat.get_pointer().map(|p| p.current_location());
        let output = pointer
            .and_then(|point| {
                self.space
                    .outputs()
                    .find(|o| {
                        self.space.output_geometry(o).is_some_and(|g| g.to_f64().contains(point))
                    })
                    .cloned()
            })
            .or_else(|| self.primary_output())
            .or_else(|| self.space.outputs().next().cloned());
        let (geometry, name) = output
            .map(|o| (self.space.output_geometry(&o).unwrap_or_default(), o.name()))
            .unwrap_or_else(|| (Rectangle::from_size((1920, 1080).into()), "default".to_string()));

        // En las pruebas no se leen los ajustes de quien las ejecuta.
        if !cfg!(test) {
            self.screenshot_ui.apply_config(ScreenshotConfig::load());
        }
        self.screenshot_ui.window_radius =
            malus_de_common::config::DisplaysConfig::load().window_corner_radius;
        match mode {
            Some(mode) => self.screenshot_ui.open_with_mode(geometry, name, mode),
            None => self.screenshot_ui.open(geometry, name),
        }
        if let Some(point) = pointer {
            self.handle_screenshot_pointer_motion(point);
        }
        self.after_screenshot_input();
    }

    /// Devuelve `true` si la interfaz de captura está abierta y se queda con el movimiento.
    pub fn handle_screenshot_pointer_motion(&mut self, point: Point<f64, Logical>) -> bool {
        if !self.screenshot_ui.is_open() {
            return false;
        }
        self.update_ssd_hover(point);
        let geometry = self.screenshot_ui_output_geometry();
        let mode = self.screenshot_ui.mode;
        let target = mode
            .picks_window()
            .then(|| self.screenshot_ui_output())
            .flatten()
            .and_then(|output| self.screenshot_target_at(&output, point))
            // Ni el Dock ni el fondo se pueden grabar aparte.
            .filter(|t| !mode.is_video() || matches!(t.target, CaptureTarget::Window(_)));
        self.screenshot_ui.update_pointer_motion(geometry, point, target);
        self.after_screenshot_input();
        true
    }

    /// Devuelve `true` si la interfaz de captura se queda con el clic.
    pub fn handle_screenshot_pointer_button(
        &mut self,
        point: Point<f64, Logical>,
        button: u32,
        state: ButtonState,
    ) -> bool {
        if !self.screenshot_ui.is_open() {
            return false;
        }
        if button != BTN_LEFT {
            return state == ButtonState::Pressed;
        }
        self.handle_screenshot_pointer_motion(point);
        let geometry = self.screenshot_ui_output_geometry();
        let alt = self.seat.get_keyboard().is_some_and(|k| k.modifier_state().alt);
        let result = self.screenshot_ui.handle_pointer_button(geometry, point, state, alt);
        match result {
            // Si el botón ya estaba pulsado al abrir, la aplicación que lo tenía espera que se suelte.
            ScreenshotPointerResult::Ignored => return state == ButtonState::Pressed,
            ScreenshotPointerResult::Consumed => {}
            ScreenshotPointerResult::TriggerAction => self.execute_screenshot_ui_action(),
            ScreenshotPointerResult::StopRecording => {
                self.screenshot_ui.close();
                self.stop_screen_recording();
            }
            ScreenshotPointerResult::ChooseFolder => {
                self.screenshot_ui.close();
                // Guarda la carpeta y vuelve a abrir la barra.
                let mut command = self.screenshot_command();
                command.arg("--choose-folder");
                self.spawn_screenshot(command);
            }
        }
        // El modo puede haber cambiado: hay que volver a mirar qué se señala.
        self.handle_screenshot_pointer_motion(point);
        self.after_screenshot_input();
        true
    }

    pub fn handle_screenshot_key(&mut self, sym: Keysym, modifiers: ModifiersState) {
        if self.screenshot_ui.handle_key_press(sym, modifiers) {
            self.execute_screenshot_ui_action();
        }
        if let Some(point) = self.seat.get_pointer().map(|p| p.current_location()) {
            self.handle_screenshot_pointer_motion(point);
        }
        self.after_screenshot_input();
    }

    /// Guarda los ajustes que hayan cambiado y pone el puntero que toca.
    fn after_screenshot_input(&mut self) {
        if let Some(config) = self.screenshot_ui.take_changed_config().filter(|_| !cfg!(test)) {
            if let Err(error) = config.save() {
                tracing::warn!("No se pudieron guardar los ajustes de captura: {error}");
            }
        }
        self.cursor_status = if self.screenshot_ui.is_open() {
            CursorImageStatus::Named(self.screenshot_ui.cursor(self.screenshot_ui_output_geometry()))
        } else {
            CursorImageStatus::default_named()
        };
    }

    pub fn execute_screenshot_ui_action(&mut self) {
        if !self.screenshot_ui.is_open() {
            return;
        }
        let output_name = self.screenshot_ui.target_output.clone();
        let output = self.screenshot_ui_output();
        let geometry = self.screenshot_ui_output_geometry();
        let scale = output.map_or(1.0, |o| o.current_scale().fractional_scale());
        let config = self.screenshot_ui.config.clone();
        let mode = self.screenshot_ui.mode;
        let destination = self.screenshot_ui.destination();
        let selection = self.screenshot_ui.clamped_selection(geometry);
        let target = self.screenshot_ui.target;
        let without_shadow = self.screenshot_ui.without_shadow;
        self.screenshot_ui.close();

        if mode.is_video() {
            let area = match (mode, target.map(|t| t.target)) {
                (ScreenshotUiMode::RecordArea, _) => RecordedArea::Part(
                    selection.x.round() as i32,
                    selection.y.round() as i32,
                    selection.width.round() as i32,
                    selection.height.round() as i32,
                ),
                (ScreenshotUiMode::RecordWindow, Some(CaptureTarget::Window(id))) => RecordedArea::Window(id),
                (ScreenshotUiMode::RecordWindow, _) => return,
                _ => RecordedArea::Screen,
            };
            self.record_screen_after_timer(&config, destination, output_name, area);
            return;
        }

        let mut command = self.screenshot_command();
        let crop = |x: f64, y: f64, w: f64, h: f64| {
            format!("{x},{y},{w},{h},{},{}", geometry.size.w, geometry.size.h)
        };
        let selected = || {
            crop(
                selection.x.max(0.0),
                selection.y.max(0.0),
                selection.width.max(10.0),
                selection.height.max(10.0),
            )
        };
        match mode {
            ScreenshotUiMode::OcrArea => {
                command.args(["--mode", "ocr", "--crop", &selected()]);
            }
            ScreenshotUiMode::CaptureArea => {
                command.args(["--mode", "area", "--crop", &selected()]);
            }
            ScreenshotUiMode::CaptureWindow => {
                let Some(target) = target else {
                    return;
                };
                command.args(["--mode", "window", "--scale", &scale.to_string()]);
                match target.target {
                    CaptureTarget::Window(id) => {
                        command.args(["--window-id", &id.to_string()]);
                        if without_shadow {
                            command.arg("--no-shadow");
                        }
                    }
                    CaptureTarget::Desktop => {
                        command.arg("--desktop");
                    }
                    CaptureTarget::Layer => {}
                }
                let r = target.rect.to_f64();
                command.args(["--crop", &crop(r.loc.x, r.loc.y, r.size.w, r.size.h)]);
            }
            _ => {
                command.args(["--mode", "full"]);
            }
        }
        if let Some(name) = &output_name {
            command.args(["--output", name]);
        }
        command.args(["--destination", destination.as_str()]);
        if config.timer_seconds > 0 {
            command.args(["--delay", &config.timer_seconds.to_string()]);
        }
        self.spawn_screenshot(command);
    }

    fn record_screen_after_timer(
        &mut self,
        config: &ScreenshotConfig,
        destination: ScreenshotDestination,
        output_name: Option<String>,
        area: RecordedArea,
    ) {
        let Some(directory) = config.directory(destination, true) else {
            return;
        };
        if let Err(error) = std::fs::create_dir_all(&directory) {
            tracing::warn!("No se pudo crear {}: {error}", directory.display());
        }
        let (microphone, lossless) = (config.record_microphone, config.lossless_video);
        let start = move |state: &mut MalusState| {
            let name = dated_file_name(t("screenshot.filename_recording_prefix"));
            let file = directory.join(format!("{name}.mp4"));
            state.start_screen_recording_on_output(file, output_name.clone(), area, microphone, 0, lossless);
        };
        let timer = Timer::from_duration(Duration::from_secs(u64::from(config.timer_seconds)));
        match self.loop_handle.clone().filter(|_| config.timer_seconds > 0) {
            Some(handle) => {
                let added = handle.insert_source(timer, move |_, _, state: &mut MalusState| {
                    if !state.is_session_locked() {
                        start(state);
                    }
                    TimeoutAction::Drop
                });
                if let Err(error) = added {
                    tracing::error!("No se pudo programar la grabación: {error}");
                }
            }
            None => start(self),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dock_is_measured_without_its_headroom_and_not_when_hidden() {
        let layer = Rectangle::new((300, 800).into(), (900, 100).into());
        assert_eq!(
            dock_bar(layer, 30, DockPosition::Bottom),
            Some(Rectangle::new((300, 830).into(), (900, 70).into()))
        );
        let hidden = Rectangle::new((300, 896).into(), (900, 4).into());
        assert_eq!(dock_bar(hidden, 0, DockPosition::Bottom), None);
    }

    #[test]
    fn targets_are_cut_to_their_screen_and_relative_to_it() {
        let output = Rectangle::new((1920, 0).into(), (1000, 800).into());
        let window = Rectangle::new((1900, 700).into(), (200, 300).into());
        assert_eq!(
            visible_on(window, output),
            Some(Rectangle::new((0, 700).into(), (180, 100).into()))
        );
        assert_eq!(visible_on(Rectangle::from_size((100, 100).into()), output), None);
    }
}
