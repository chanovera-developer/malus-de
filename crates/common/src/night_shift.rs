//! Night Shift: colores más cálidos (`~/.config/malus-de/night-shift.toml`). Lo aplica el compositor
//! en la curva de gamma de cada pantalla.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Cuándo se enciende solo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NightSchedule {
    #[default]
    Off,
    /// Entre las dos horas elegidas.
    Custom,
    /// Del atardecer al amanecer, según la zona horaria.
    Sunset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightShiftConfig {
    /// Encendido a mano. Vale hasta `until`; sin él, hasta que se apague.
    pub enabled: bool,
    /// Temperatura de color en kelvin.
    pub temperature: u32,
    pub schedule: NightSchedule,
    /// Minutos desde medianoche en que empieza y termina el horario personalizado.
    pub from: u16,
    pub to: u16,
    /// Hasta cuándo manda lo elegido a mano sobre el horario (segundos UTC).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

impl Default for NightShiftConfig {
    fn default() -> Self {
        Self { enabled: false, temperature: 4000, schedule: NightSchedule::Off, from: 22 * 60, to: 7 * 60, until: None }
    }
}

/// Un instante con lo que hace falta saber de él: la hora local y dónde está el equipo.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub unix: i64,
    /// Minutos y segundos desde la medianoche local.
    pub second_of_day: i64,
    pub place: Option<(f64, f64)>,
}

impl Moment {
    pub fn now() -> Self {
        let mut unix: libc::time_t = 0;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe {
            libc::time(&mut unix);
            libc::localtime_r(&unix, &mut tm);
        }
        let second_of_day = i64::from(tm.tm_hour) * 3600 + i64::from(tm.tm_min) * 60 + i64::from(tm.tm_sec);
        Self { unix, second_of_day, place: crate::sun::here() }
    }

    /// Segundos que faltan para el minuto `minute` del día, siempre en el futuro.
    fn until_minute(&self, minute: u16) -> i64 {
        let wait = (i64::from(minute) * 60 - self.second_of_day).rem_euclid(86_400);
        if wait == 0 { 86_400 } else { wait }
    }
}

impl NightShiftConfig {
    /// De «más cálidos» a «menos cálidos».
    pub const MIN_TEMPERATURE: u32 = 2700;
    pub const MAX_TEMPERATURE: u32 = 5500;

    fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/night-shift.toml")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    fn load_from(path: &Path) -> Self {
        let mut cfg: Self = std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| toml::from_str(&raw).ok())
            .unwrap_or_default();
        cfg.temperature = cfg.temperature.clamp(Self::MIN_TEMPERATURE, Self::MAX_TEMPERATURE);
        (cfg.from, cfg.to) = (cfg.from % 1440, cfg.to % 1440);
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let raw = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, raw)
    }

    /// Lo que dice el horario, sin lo elegido a mano.
    fn scheduled(&self, now: &Moment) -> bool {
        match self.schedule {
            NightSchedule::Off => false,
            NightSchedule::Custom => {
                let minute = now.second_of_day / 60;
                let (from, to) = (i64::from(self.from), i64::from(self.to));
                if from <= to { (from..to).contains(&minute) } else { minute >= from || minute < to }
            }
            NightSchedule::Sunset => now.place.is_some_and(|place| crate::sun::is_night(now.unix, place)),
        }
    }

    /// Está encendido en ese momento, a mano o por el horario.
    pub fn is_active_at(&self, now: &Moment) -> bool {
        match self.until {
            Some(until) if now.unix < until => self.enabled,
            None if self.schedule == NightSchedule::Off => self.enabled,
            _ => self.scheduled(now),
        }
    }

    pub fn is_active(&self) -> bool {
        self.is_active_at(&Moment::now())
    }

    /// El próximo cambio del horario; sin horario, el amanecer (o las 7:00 si no se sabe cuándo es).
    fn next_change(&self, now: &Moment) -> i64 {
        let morning = || {
            now.place
                .and_then(|place| {
                    let next = crate::sun::next_change(now.unix, place)?;
                    if crate::sun::is_night(now.unix, place) { Some(next) } else { crate::sun::next_change(next + 1, place) }
                })
                .unwrap_or_else(|| now.unix + now.until_minute(7 * 60))
        };
        match self.schedule {
            NightSchedule::Off => morning(),
            NightSchedule::Custom => now.unix + now.until_minute(self.from).min(now.until_minute(self.to)),
            NightSchedule::Sunset => now
                .place
                .and_then(|place| crate::sun::next_change(now.unix, place))
                .unwrap_or_else(morning),
        }
    }

    /// Lo enciende o lo apaga a mano: con horario, hasta que toque cambiar; sin él, encendido hasta
    /// la mañana siguiente.
    pub fn set_active_at(&mut self, on: bool, now: &Moment) {
        self.enabled = on;
        self.until = (on || self.schedule != NightSchedule::Off).then(|| self.next_change(now));
    }

    pub fn set_active(&mut self, on: bool) {
        self.set_active_at(on, &Moment::now());
    }

    /// Cambia el horario y olvida lo elegido a mano.
    pub fn set_schedule(&mut self, schedule: NightSchedule) {
        (self.schedule, self.enabled, self.until) = (schedule, false, None);
    }

    /// Lo que hay que multiplicar cada canal (rojo, verde, azul); `[1, 1, 1]` si está apagado.
    pub fn channel_gains(&self) -> [f64; 3] {
        if self.is_active() { white_point(self.temperature) } else { [1.0; 3] }
    }
}

/// Blanco de un cuerpo negro a `kelvin`, con el canal mayor a 1 y 6500 K como blanco neutro
/// (aproximación de Tanner Helland).
pub fn white_point(kelvin: u32) -> [f64; 3] {
    let raw = |kelvin: f64| {
        let t = kelvin / 100.0;
        if t > 66.0 {
            let red = 329.698_727_446 * (t - 60.0).powf(-0.133_204_759_2);
            let green = 288.122_169_528_3 * (t - 60.0).powf(-0.075_514_849_2);
            return [red.clamp(0.0, 255.0), green.clamp(0.0, 255.0), 255.0];
        }
        let green = 99.470_802_586_1 * t.ln() - 161.119_568_166_1;
        let blue = if t <= 19.0 { 0.0 } else { 138.517_731_223_1 * (t - 10.0).ln() - 305.044_792_730_7 };
        [255.0, green.clamp(0.0, 255.0), blue.clamp(0.0, 255.0)]
    };
    let (own, neutral) = (raw(f64::from(kelvin)), raw(6500.0));
    let gains: [f64; 3] = std::array::from_fn(|i| own[i] / neutral[i]);
    let most = gains.iter().copied().fold(f64::MIN_POSITIVE, f64::max);
    gains.map(|g| (g / most).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_and_neutral_leave_the_colours_alone() {
        assert_eq!(NightShiftConfig::default().channel_gains(), [1.0; 3]);
        assert!(white_point(6500).iter().all(|g| (g - 1.0).abs() < 1e-9));
    }

    #[test]
    fn warmer_means_less_blue_than_green_and_red_untouched() {
        let mut previous = [0.0; 3];
        for temperature in [2700, 3400, 4000, 5500] {
            let gains = NightShiftConfig { enabled: true, temperature, ..Default::default() }.channel_gains();
            assert_eq!(gains[0], 1.0);
            assert!(gains[1] < 1.0 && gains[2] < gains[1], "{temperature}: {gains:?}");
            assert!(gains[2] > previous[2] && gains[1] > previous[1], "{temperature}: {gains:?}");
            previous = gains;
        }
    }

    #[test]
    fn colder_than_neutral_takes_red_away() {
        let [red, green, blue] = white_point(9300);
        assert!(red < green && green < blue && blue == 1.0);
    }

    /// Un día cualquiera a esa hora local, en un sitio sin coordenadas.
    fn at(hour: i64, minute: i64) -> Moment {
        let second_of_day = hour * 3600 + minute * 60;
        Moment { unix: 1_782_000_000 + second_of_day, second_of_day, place: None }
    }

    #[test]
    fn a_custom_schedule_can_cross_midnight() {
        let night = NightShiftConfig { schedule: NightSchedule::Custom, ..Default::default() };
        assert!(night.is_active_at(&at(22, 0)) && night.is_active_at(&at(3, 0)) && night.is_active_at(&at(6, 59)));
        assert!(!night.is_active_at(&at(7, 0)) && !night.is_active_at(&at(21, 59)));
        let day = NightShiftConfig { from: 9 * 60, to: 18 * 60, ..night };
        assert!(day.is_active_at(&at(12, 0)) && !day.is_active_at(&at(18, 0)) && !day.is_active_at(&at(8, 0)));
    }

    #[test]
    fn a_choice_by_hand_lasts_until_the_schedule_changes() {
        let mut cfg = NightShiftConfig { schedule: NightSchedule::Custom, ..Default::default() };
        let evening = at(23, 0);
        cfg.set_active_at(false, &evening);
        assert!(!cfg.is_active_at(&evening) && !cfg.is_active_at(&at(23, 59)));
        // A las 7 termina el horario; esa noche vuelve a encenderse.
        assert_eq!(cfg.until, Some(evening.unix + 8 * 3600));
        let next_night = Moment { unix: evening.unix + 24 * 3600, ..evening };
        assert!(cfg.is_active_at(&next_night));
        cfg.set_schedule(NightSchedule::Off);
        assert!(!cfg.is_active_at(&evening));
    }

    #[test]
    fn without_a_schedule_it_stays_on_until_the_morning() {
        let mut cfg = NightShiftConfig::default();
        cfg.set_active_at(true, &at(20, 0));
        assert!(cfg.is_active_at(&at(20, 1)));
        assert_eq!(cfg.until, Some(at(20, 0).unix + 11 * 3600));
        let morning = Moment { unix: at(20, 0).unix + 11 * 3600, second_of_day: 7 * 3600, place: None };
        assert!(!cfg.is_active_at(&morning));
        cfg.set_active_at(false, &at(20, 0));
        assert_eq!((cfg.enabled, cfg.until), (false, None));
        // Un archivo de antes, sin fecha, sigue encendido hasta que se apague.
        let old = NightShiftConfig { enabled: true, ..Default::default() };
        assert!(old.is_active_at(&morning));
    }

    #[test]
    fn from_sunset_to_sunrise() {
        let cfg = NightShiftConfig { schedule: NightSchedule::Sunset, ..Default::default() };
        let london = Some((51.5, -0.13));
        let moment = |hours: i64| Moment { unix: 1_782_000_000 + hours * 3600, second_of_day: hours * 3600, place: london };
        assert!(cfg.is_active_at(&moment(1)) && !cfg.is_active_at(&moment(12)) && cfg.is_active_at(&moment(22)));
    }

    #[test]
    fn a_broken_or_out_of_range_file_is_harmless() {
        let path = std::env::temp_dir().join(format!("malus-night-shift-{}.toml", std::process::id()));
        std::fs::write(&path, "enabled = true\ntemperature = 90").unwrap();
        let cfg = NightShiftConfig::load_from(&path);
        assert_eq!(cfg, NightShiftConfig { enabled: true, temperature: 2700, ..Default::default() });
        std::fs::write(&path, "no es toml").unwrap();
        assert_eq!(NightShiftConfig::load_from(&path), NightShiftConfig::default());
        let _ = std::fs::remove_file(&path);
    }
}
