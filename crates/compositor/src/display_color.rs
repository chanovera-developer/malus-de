//! Color de las pantallas: el perfil de cada una, Night Shift, el tono de la sala e «Invertir
//! colores», aplicados con el brillo en las curvas y la matriz de la gráfica. No cuestan nada por
//! fotograma y no salen en las capturas.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use malus_de_common::accessibility::AccessibilityConfig;
use malus_de_common::icc::{self, Curve, Matrix, Profile};
use malus_de_common::night_shift::NightShiftConfig;
use smithay::backend::drm::DrmDevice;
use smithay::reexports::drm::control::{crtc, property, Device as ControlDevice};

/// Lo que tarda Night Shift en llegar a su tono cuando lo cambia el horario.
const FADE: Duration = Duration::from_secs(4);
/// Cada cuánto se mira si el horario pide otra cosa.
const SCHEDULE_CHECK: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayColor {
    /// Factor de cada canal: rojo, verde y azul.
    pub gains: [f64; 3],
    pub invert: bool,
}

/// Lo elegido por el usuario; `None` hasta que se lee por primera vez. El fundido al atenuar por
/// inactividad reescribe la curva varias veces y no debe volver al disco en cada una.
static CURRENT: Mutex<Option<DisplayColor>> = Mutex::new(None);

impl DisplayColor {
    fn load() -> Self {
        Self {
            gains: NightShiftConfig::load().channel_gains(),
            invert: AccessibilityConfig::load().invert_colors,
        }
    }

    pub fn current() -> Self {
        let mut current = CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *current.get_or_insert_with(Self::load)
    }

    /// Vuelve a leer los ajustes.
    pub fn reload() {
        Self::set(Self::load());
    }

    fn set(color: Self) {
        *CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(color);
    }

    /// Curvas de `len` puntos para rojo, verde y azul, con el brillo (`0..=1`) ya aplicado.
    /// `inverted` es falso si los colores ya llegan invertidos.
    fn gamma_ramps(self, len: usize, brightness: f64, inverted: bool, correct: impl Fn(usize, f64) -> f64) -> [Vec<u16>; 3] {
        let last = len.saturating_sub(1).max(1) as f64;
        std::array::from_fn(|channel| {
            (0..len)
                .map(|i| {
                    let level = i as f64 / last;
                    let level = correct(channel, if inverted { 1.0 - level } else { level });
                    to_u16(level * self.gains[channel] * brightness)
                })
                .collect()
        })
    }

    /// Todo lo que hay que mandar a la gráfica. `sizes` son los puntos de la primera curva (0 si la
    /// gráfica no tiene matriz) y de la última.
    pub fn pipeline(self, profile: Option<&Profile>, sizes: (usize, usize), brightness: f64) -> Pipeline {
        let (first, last) = sizes;
        let Some(profile) = profile else {
            return Pipeline { to_light: None, matrix: None, ramps: self.gamma_ramps(last, brightness, self.invert, |_, v| v) };
        };
        let calibrated = |channel: usize, value: f64| match &profile.calibration {
            Some(points) => lookup(&points[channel], value),
            None => value,
        };
        let matrix = profile.colorants.as_ref().and_then(content_to_panel);
        match matrix.filter(|_| first > 1) {
            Some(matrix) => {
                let to_light = (0..first)
                    .map(|i| i as f64 / (first - 1) as f64)
                    .map(|v| to_u16(Curve::SRGB.light(if self.invert { 1.0 - v } else { v })))
                    .collect();
                let ramps = self.gamma_ramps(last, brightness, false, |channel, light| {
                    calibrated(channel, profile.curves[channel].value(light))
                });
                Pipeline { to_light: Some(to_light), matrix: Some(matrix), ramps }
            }
            // Sin matriz no se pueden mezclar canales: se corrige el tono de cada uno.
            None => {
                let ramps = self.gamma_ramps(last, brightness, self.invert, |channel, value| {
                    let value = match matrix {
                        Some(_) => profile.curves[channel].value(Curve::SRGB.light(value)),
                        None => value,
                    };
                    calibrated(channel, value)
                });
                Pipeline { to_light: None, matrix: None, ramps }
            }
        }
    }
}

/// Lo que recibe la gráfica, por el orden en que lo aplica.
#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    /// De valores a luz, igual en los tres canales.
    pub to_light: Option<Vec<u16>>,
    pub matrix: Option<Matrix>,
    pub ramps: [Vec<u16>; 3],
}

fn to_u16(value: f64) -> u16 {
    (value * 65_535.0).round().clamp(0.0, 65_535.0) as u16
}

fn lookup(points: &[u16], at: f64) -> f64 {
    let Some(last) = points.len().checked_sub(1) else { return at };
    let spot = at.clamp(0.0, 1.0) * last as f64;
    let i = spot.floor() as usize;
    let (a, b) = (f64::from(points[i]), f64::from(points[(i + 1).min(last)]));
    (a + (b - a) * spot.fract()) / 65_535.0
}

/// De los colores de las aplicaciones (sRGB) a los de un panel con esos canales.
fn content_to_panel(panel: &Matrix) -> Option<Matrix> {
    let srgb = Profile::load("srgb")?.colorants?;
    Some(icc::multiply(&icc::invert(panel)?, &srgb))
}

// ---------------------------------------------------------------- Night Shift

/// Vigila el horario de Night Shift y lleva el tono al que toca, poco a poco.
#[derive(Default)]
pub struct Tone {
    checked: Option<Instant>,
    fade: Option<([f64; 3], [f64; 3], Instant)>,
    /// Lo que añade el sensor de color de la sala.
    room: Option<[f64; 3]>,
}

impl Tone {
    /// Devuelve si hay que volver a escribir las curvas.
    pub fn tick(&mut self, now: Instant) -> bool {
        if let Some((from, to, started)) = self.fade {
            let part = (now.duration_since(started).as_secs_f64() / FADE.as_secs_f64()).min(1.0);
            let gains = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part);
            DisplayColor::set(DisplayColor { gains, ..DisplayColor::current() });
            if part >= 1.0 {
                self.fade = None;
            }
            return true;
        }
        if self.checked.is_some_and(|at| now.duration_since(at) < SCHEDULE_CHECK) {
            return false;
        }
        self.checked = Some(now);
        self.aim(now);
        false
    }

    fn aim(&mut self, now: Instant) {
        let night = NightShiftConfig::load().channel_gains();
        let room = self.room.unwrap_or([1.0; 3]);
        let wanted: [f64; 3] = std::array::from_fn(|i| night[i] * room[i]);
        let gains = DisplayColor::current().gains;
        if wanted.iter().zip(gains).any(|(a, b)| (a - b).abs() > 0.004) {
            self.fade = Some((gains, wanted, now));
        }
    }

    /// El tono que pide la luz de la sala.
    pub fn set_room(&mut self, room: Option<[f64; 3]>, now: Instant) {
        if self.room != room {
            self.room = room;
            self.aim(now);
        }
    }

    pub fn is_fading(&self) -> bool {
        self.fade.is_some()
    }

    /// Al volver a leer los ajustes el tono salta al nuevo: se está moviendo el control.
    pub fn reload(&mut self) {
        self.fade = None;
        DisplayColor::reload();
        if let Some(room) = self.room {
            let color = DisplayColor::current();
            DisplayColor::set(DisplayColor { gains: std::array::from_fn(|i| color.gains[i] * room[i]), ..color });
        }
    }
}

// ---------------------------------------------------------------- gráfica

/// Un punto de una curva, como lo espera el núcleo.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct LutPoint {
    red: u16,
    green: u16,
    blue: u16,
    reserved: u16,
}

fn lut(channels: [&[u16]; 3]) -> Vec<LutPoint> {
    let [r, g, b] = channels;
    r.iter().zip(g).zip(b).map(|((&red, &green), &blue)| LutPoint { red, green, blue, reserved: 0 }).collect()
}

/// Matriz en coma fija S31.32 con signo aparte, como la pide el núcleo.
fn fixed_matrix(m: &Matrix) -> [u64; 9] {
    std::array::from_fn(|i| {
        let v = m[i / 3][i % 3];
        let magnitude = (v.abs() * (1u64 << 32) as f64).round() as u64;
        if v < 0.0 { magnitude | 1 << 63 } else { magnitude }
    })
}

/// Las propiedades de color de una salida de la gráfica.
struct ColorProps {
    degamma: property::Handle,
    degamma_len: usize,
    matrix: property::Handle,
    gamma: property::Handle,
    gamma_len: usize,
}

fn color_props(device: &DrmDevice, crtc: crtc::Handle) -> Option<ColorProps> {
    let mut handles = std::collections::HashMap::new();
    let props = device.get_properties(crtc).ok()?;
    for (&handle, &value) in props.iter() {
        let info = device.get_property(handle).ok()?;
        handles.insert(info.name().to_string_lossy().into_owned(), (handle, value));
    }
    let len = |name: &str| handles.get(name).map(|p| p.1 as usize).filter(|n| (2..=65_536).contains(n));
    Some(ColorProps {
        degamma: handles.get("DEGAMMA_LUT")?.0,
        degamma_len: len("DEGAMMA_LUT_SIZE")?,
        matrix: handles.get("CTM")?.0,
        gamma: handles.get("GAMMA_LUT")?.0,
        gamma_len: len("GAMMA_LUT_SIZE")?,
    })
}

/// Un bloque de datos del núcleo, que se suelta al terminar: la salida guarda su propia referencia.
struct Blob<'a>(&'a DrmDevice, u64);

impl<'a> Blob<'a> {
    fn new<T: Copy>(device: &'a DrmDevice, data: &[T]) -> std::io::Result<Self> {
        use std::os::fd::{AsFd, AsRawFd};
        #[repr(C)]
        struct CreateBlob {
            data: u64,
            length: u32,
            id: u32,
        }
        /// `DRM_IOCTL_MODE_CREATEPROPBLOB`
        const CREATE: libc::c_ulong = 0xc010_64bd;
        let mut request = CreateBlob { data: data.as_ptr() as u64, length: std::mem::size_of_val(data) as u32, id: 0 };
        // SAFETY: `data` vive durante la llamada, el núcleo copia `length` bytes y solo escribe `id`.
        let result = unsafe { libc::ioctl(device.as_fd().as_raw_fd(), CREATE as _, &mut request) };
        if result == 0 { Ok(Self(device, u64::from(request.id))) } else { Err(std::io::Error::last_os_error()) }
    }
}

impl Drop for Blob<'_> {
    fn drop(&mut self) {
        let _ = self.0.destroy_property_blob(self.1);
    }
}

/// Escribe los colores de una salida. Sin perfil usa la llamada de siempre, que además quita la matriz.
/// Devuelve `false` si la gráfica no puede: el brillo se pinta entonces en el fotograma.
pub fn write(device: &DrmDevice, crtc: crtc::Handle, profile: Option<&Profile>, brightness: f64) -> bool {
    let color = DisplayColor::current();
    if let Some(profile) = profile {
        match write_profile(device, crtc, color, profile, brightness) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(err) => tracing::warn!("No se pudo aplicar el perfil «{}»: {err}", profile.name),
        }
    }
    let Ok(info) = device.get_crtc(crtc) else { return false };
    let len = info.gamma_length() as usize;
    if len <= 1 {
        return false;
    }
    let [red, green, blue] = color.pipeline(profile, (0, len), brightness).ramps;
    device.set_gamma(crtc, &red, &green, &blue).is_ok()
}

/// `Ok(false)` si la gráfica no tiene matriz de color.
fn write_profile(device: &DrmDevice, crtc: crtc::Handle, color: DisplayColor, profile: &Profile, brightness: f64) -> std::io::Result<bool> {
    let Some(props) = color_props(device, crtc) else { return Ok(false) };
    let pipeline = color.pipeline(Some(profile), (props.degamma_len, props.gamma_len), brightness);
    let (Some(to_light), Some(matrix)) = (&pipeline.to_light, &pipeline.matrix) else { return Ok(false) };
    let [red, green, blue] = &pipeline.ramps;
    let first = Blob::new(device, &lut([to_light, to_light, to_light]))?;
    let middle = Blob::new(device, &fixed_matrix(matrix))?;
    let last = Blob::new(device, &lut([red, green, blue]))?;
    let written = device
        .set_property(crtc, props.degamma, first.1)
        .and_then(|()| device.set_property(crtc, props.matrix, middle.1))
        .and_then(|()| device.set_property(crtc, props.gamma, last.1));
    // A medias se vería peor que sin perfil: `write` sigue con la curva de siempre, que lo limpia.
    written.map(|()| true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: DisplayColor = DisplayColor { gains: [1.0; 3], invert: false };

    fn ramps(color: DisplayColor, len: usize, brightness: f64) -> [Vec<u16>; 3] {
        color.pipeline(None, (4096, len), brightness).ramps
    }

    #[test]
    fn plain_colour_is_the_brightness_ramp() {
        let [r, g, b] = ramps(PLAIN, 256, 1.0);
        assert_eq!((r[0], r[255]), (0, 65535));
        assert_eq!(r[128], 128 * 257);
        assert!(r == g && g == b);
        assert_eq!(ramps(PLAIN, 256, 0.4)[0][255], 26214);
        assert_eq!(PLAIN.pipeline(None, (4096, 256), 1.0).matrix, None);
    }

    #[test]
    fn night_shift_only_lowers_green_and_blue() {
        let warm = DisplayColor { gains: [1.0, 0.8, 0.5], ..PLAIN };
        let [r, g, b] = ramps(warm, 1024, 1.0);
        assert_eq!((r[1023], g[1023], b[1023]), (65535, 52428, 32768));
        assert!([r, g, b].iter().all(|ramp| ramp[0] == 0 && ramp.is_sorted()));
    }

    #[test]
    fn inverting_swaps_black_and_white_and_keeps_the_brightness() {
        let inverted = DisplayColor { invert: true, ..PLAIN };
        let [r, ..] = ramps(inverted, 256, 0.5);
        assert_eq!((r[0], r[255]), (32768, 0));
    }

    /// Lo que saldría por el cable, como lo calcula la gráfica.
    fn shown(pipeline: &Pipeline, rgb: [f64; 3]) -> [f64; 3] {
        let light = rgb.map(|v| pipeline.to_light.as_ref().map_or(v, |points| lookup(points, v)));
        let mixed = match &pipeline.matrix {
            Some(m) => std::array::from_fn(|r| (0..3).map(|c| m[r][c] * light[c]).sum::<f64>().clamp(0.0, 1.0)),
            None => light,
        };
        std::array::from_fn(|c| lookup(&pipeline.ramps[c], mixed[c]))
    }

    fn near(a: [f64; 3], b: [f64; 3], within: f64) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < within)
    }

    #[test]
    fn an_srgb_panel_is_left_as_it_was() {
        let pipeline = PLAIN.pipeline(Profile::load("srgb").as_ref(), (4096, 4096), 1.0);
        for rgb in [[0.0; 3], [1.0; 3], [0.5; 3], [1.0, 0.0, 0.0], [0.2, 0.6, 0.9]] {
            assert!(near(shown(&pipeline, rgb), rgb, 0.004), "{rgb:?} {:?}", shown(&pipeline, rgb));
        }
    }

    #[test]
    fn a_wide_panel_shows_srgb_colours_less_saturated() {
        let pipeline = PLAIN.pipeline(Profile::load("display-p3").as_ref(), (4096, 4096), 1.0);
        // El rojo de sRGB en coordenadas de Display P3.
        assert!(near(shown(&pipeline, [1.0, 0.0, 0.0]), [0.9175, 0.2003, 0.1386], 0.004), "{:?}", shown(&pipeline, [1.0, 0.0, 0.0]));
        assert!(near(shown(&pipeline, [1.0; 3]), [1.0; 3], 0.003));
        assert!(near(shown(&pipeline, [0.5; 3]), [0.5; 3], 0.004));
    }

    #[test]
    fn a_profile_adds_up_with_inverting_night_shift_and_brightness() {
        let color = DisplayColor { gains: [1.0, 0.8, 0.5], invert: true };
        let pipeline = color.pipeline(Profile::load("srgb").as_ref(), (4096, 4096), 0.5);
        assert!(near(shown(&pipeline, [0.0; 3]), [0.5, 0.4, 0.25], 0.004));
        assert!(near(shown(&pipeline, [1.0; 3]), [0.0; 3], 0.004));
    }

    #[test]
    fn without_a_matrix_only_the_tone_of_each_channel_changes() {
        let mut profile = Profile::load("display-p3").unwrap();
        profile.calibration = Some(std::array::from_fn(|c| vec![0, if c == 2 { 32768 } else { 65535 }]));
        let pipeline = PLAIN.pipeline(Some(&profile), (0, 1024), 1.0);
        assert!(pipeline.matrix.is_none() && pipeline.to_light.is_none());
        assert!(near(shown(&pipeline, [1.0; 3]), [1.0, 1.0, 0.5], 0.002));
        assert!(near(shown(&pipeline, [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0], 0.002));
    }

    #[test]
    fn the_matrix_travels_with_its_sign_apart() {
        let fixed = fixed_matrix(&[[1.0, -0.5, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 2.0]]);
        assert_eq!((fixed[0], fixed[1], fixed[8]), (1 << 32, 1 << 63 | 1 << 31, 2 << 32));
    }

    #[test]
    fn the_tone_fades_towards_what_the_room_asks() {
        let started = Instant::now();
        let mut tone = Tone { checked: Some(started), fade: Some(([1.0; 3], [1.0, 0.8, 0.6], started)), room: None };
        assert!(tone.tick(started + FADE / 2));
        assert!(near(DisplayColor::current().gains, [1.0, 0.9, 0.8], 0.001));
        assert!(tone.tick(started + FADE) && !tone.is_fading());
        assert!(near(DisplayColor::current().gains, [1.0, 0.8, 0.6], 0.001));
    }
}
