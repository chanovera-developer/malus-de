//! La galería de widgets, como en macOS: sube desde el borde de abajo de la pantalla y baja al
//! cerrarse. Mientras se arrastra un widget se aparta (se desvanece en su sitio), y vuelve al soltarlo.

use std::time::{Duration, Instant};

use malus_de_common::ipc::{GlassRegion, WIDGET_GALLERY_CLOSE_MS};
use smithay::desktop::layer_map_for_output;
use smithay::utils::{Logical, Point, Rectangle};

use crate::black_hole::{CloseEffect, PendingBlackHoleClose};
use crate::state::MalusState;

/// Frecuencia (1/s) del muelle con el que sube, medida en una grabación: llega en unas 6 décimas.
const OPEN_OMEGA: f64 = 13.0;
const OPEN: Duration = Duration::from_millis(720);
const CLOSE: Duration = Duration::from_millis(WIDGET_GALLERY_CLOSE_MS);
const ASIDE: Duration = Duration::from_millis(200);
/// Lo que tardan en irse y en volver los iconos del escritorio.
const ICONS: Duration = Duration::from_millis(200);
/// Centro del «−» de un widget desde su esquina (`MINUS_AT` de la barra).
const MINUS_AT: f64 = 6.0;

#[derive(Debug, Default)]
pub struct WidgetSheet {
    shown: bool,
    aside: bool,
    /// Desde cuándo sube o baja, y desde dónde (`0` = en su sitio, `1` = fuera).
    slide: Option<(Instant, f64)>,
    /// Desde cuándo se aparta o vuelve, y con qué opacidad.
    fade: Option<(Instant, f64)>,
}

impl WidgetSheet {
    /// Empieza a verse o a cerrarse.
    pub fn set_shown(&mut self, shown: bool, now: Instant) {
        if self.shown == shown {
            return;
        }
        let from = if self.slide.is_none() && shown { 1.0 } else { self.offset(now) };
        self.shown = shown;
        self.slide = Some((now, from));
        if shown {
            (self.aside, self.fade) = (false, None);
        }
    }

    pub fn set_aside(&mut self, aside: bool, now: Instant) {
        if self.aside != aside {
            self.fade = Some((now, self.alpha(now)));
            self.aside = aside;
        }
    }

    /// Su ventana ya no existe.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// Cuánto ha bajado respecto a su sitio, en partes de su alto.
    pub fn offset(&self, now: Instant) -> f64 {
        let Some((start, from)) = self.slide else { return if self.shown { 0.0 } else { 1.0 } };
        let t = now.saturating_duration_since(start);
        if crate::state::is_reduced_motion() {
            return if self.shown { 0.0 } else { 1.0 };
        }
        if self.shown {
            if t >= OPEN {
                return 0.0;
            }
            let x = OPEN_OMEGA * t.as_secs_f64();
            from * (1.0 + x) * (-x).exp()
        } else {
            let k = (t.as_secs_f64() / CLOSE.as_secs_f64()).min(1.0);
            from + (1.0 - from) * k * k * (1.6 - 0.6 * k)
        }
    }

    pub fn alpha(&self, now: Instant) -> f64 {
        let goal = if self.aside { 0.0 } else { 1.0 };
        let Some((start, from)) = self.fade else { return goal };
        let k = (now.saturating_duration_since(start).as_secs_f64() / ASIDE.as_secs_f64()).min(1.0);
        from + (goal - from) * k * k * (3.0 - 2.0 * k)
    }

    /// Opacidad de los iconos del escritorio: al editar los widgets no están.
    pub fn icons_alpha(&self, now: Instant) -> f32 {
        let goal = if self.shown { 0.0 } else { 1.0 };
        let Some((start, _)) = self.slide else { return goal };
        let k = (now.saturating_duration_since(start).as_secs_f32() / ICONS.as_secs_f32()).min(1.0);
        let k = k * k * (3.0 - 2.0 * k);
        if self.shown { 1.0 - k } else { k }
    }

    /// Termina lo que ya ha llegado. `true` si hay que repintar.
    pub fn advance(&mut self, now: Instant) -> bool {
        let moving = self.is_animating();
        let length = if self.shown { OPEN } else { CLOSE };
        self.slide = self.slide.filter(|(at, _)| now.saturating_duration_since(*at) < length);
        self.fade = self.fade.filter(|(at, _)| now.saturating_duration_since(*at) < ASIDE);
        moving
    }

    pub fn is_animating(&self) -> bool {
        self.slide.is_some() || self.fade.is_some()
    }
}

impl MalusState {
    /// El agujero negro se traga por su «−» el widget que ocupa `region` en el Centro de Notificaciones o, con
    /// `desk`, en el escritorio de esa pantalla.
    pub fn swallow_widget(&mut self, region: GlassRegion, desk: Option<String>) {
        let rect: Rectangle<i32, Logical> =
            Rectangle::new((region.x, region.y).into(), (region.width, region.height).into());
        if !self.desktop_dock_cfg.black_hole_close_effect || rect.size.w <= 0 || rect.size.h <= 0 {
            return;
        }
        let namespace = if desk.is_some() { crate::desktop_widgets::NAMESPACE } else { "malus-notification-center" };
        let owner = self.space.outputs().filter(|o| desk.as_ref().is_none_or(|d| o.name() == *d)).find_map(|output| {
            let origin = self.space.output_geometry(output)?.loc;
            let map = layer_map_for_output(output);
            let layer = map.layers().find(|l| l.namespace() == namespace)?;
            Some((layer.wl_surface().clone(), origin + map.layer_geometry(layer)?.loc))
        });
        let Some((surface, at)) = owner else { return };
        let location = at + rect.loc;
        self.pending_black_holes.push(PendingBlackHoleClose {
            effect: CloseEffect::BlackHole,
            surface,
            // Un recorte de la superficie, que sigue viva.
            geometry: rect,
            location,
            origin_logical: location.to_f64() + Point::from((MINUS_AT, MINUS_AT)),
            uses_ssd: false,
            // Se recorta con sus esquinas, no con las de una ventana.
            is_fullscreen: true,
            is_active: true,
            is_firefox: false,
            is_translucent: false,
            is_branches: false,
            is_full_translucent: false,
            is_terminal: false,
            custom_corner_radius: None,
            blur_insets: (0, 0, 0, 0),
            on_screen: Some((region.radius, region.exponent.unwrap_or(4.2))),
            title: "Widget".to_string(),
            cached_layers: Vec::new(),
        });
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn it_comes_up_from_the_bottom_and_goes_back_down() {
        let t0 = Instant::now();
        let mut s = WidgetSheet::default();
        assert_eq!(s.offset(t0), 1.0);
        s.set_shown(true, t0);
        assert_eq!(s.offset(t0), 1.0);
        let steps: Vec<f64> = (0..8).map(|i| s.offset(t0 + ms(i * 100))).collect();
        assert!(steps.windows(2).all(|w| w[1] < w[0]), "{steps:?}");
        assert!(steps[6] < 0.01);
        assert!(s.advance(t0 + OPEN) && !s.is_animating());
        assert_eq!(s.offset(t0 + OPEN), 0.0);

        assert_eq!((s.icons_alpha(t0), s.icons_alpha(t0 + ICONS)), (0.0, 0.0));

        s.set_shown(false, t0 + ms(2000));
        assert_eq!((s.icons_alpha(t0 + ms(2000)), s.icons_alpha(t0 + ms(2000) + ICONS)), (0.0, 1.0));
        assert_eq!(s.offset(t0 + ms(2000)), 0.0);
        assert_eq!(s.offset(t0 + ms(2000) + CLOSE), 1.0);
    }

    #[test]
    fn turning_back_halfway_does_not_jump() {
        let t0 = Instant::now();
        let mut s = WidgetSheet::default();
        s.set_shown(true, t0);
        let half = s.offset(t0 + ms(150));
        s.set_shown(false, t0 + ms(150));
        assert!((s.offset(t0 + ms(150)) - half).abs() < 1e-9);
        let back = s.offset(t0 + ms(250));
        s.set_shown(true, t0 + ms(250));
        assert!((s.offset(t0 + ms(250)) - back).abs() < 1e-9);
    }

    #[test]
    fn it_steps_aside_in_its_place() {
        let t0 = Instant::now();
        let mut s = WidgetSheet::default();
        s.set_shown(true, t0);
        s.advance(t0 + OPEN);
        s.set_aside(true, t0 + OPEN);
        assert_eq!(s.alpha(t0 + OPEN), 1.0);
        assert_eq!((s.alpha(t0 + OPEN + ASIDE), s.offset(t0 + OPEN + ASIDE)), (0.0, 0.0));
        s.set_aside(false, t0 + ms(2000));
        assert_eq!(s.alpha(t0 + ms(2000)), 0.0);
        assert_eq!(s.alpha(t0 + ms(2000) + ASIDE), 1.0);
        // Al abrirla otra vez vuelve a verse aunque se cerrara apartada.
        s.set_aside(true, t0 + ms(3000));
        s.set_shown(false, t0 + ms(3000));
        s.set_shown(true, t0 + ms(5000));
        assert_eq!(s.alpha(t0 + ms(5000)), 1.0);
    }
}
