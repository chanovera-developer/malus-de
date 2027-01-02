//! Historial local compartido por la barra (escritura) y Ajustes (lectura).
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub ts_secs: i64,
    pub level_pct: u8,
    pub charging: bool,
    pub screen_on_mins: f64,
    /// Las muestras antiguas solo distinguían si cargaba, sin indicar el adaptador.
    pub plugged: Option<bool>,
}

impl Sample {
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split(',');
        let sample = Self {
            ts_secs: fields.next()?.parse().ok()?,
            level_pct: fields.next()?.parse().ok()?,
            charging: fields.next()?.parse::<u8>().ok()? != 0,
            screen_on_mins: fields.next()?.parse().ok()?,
            plugged: match fields.next() {
                Some("1") => Some(true),
                Some("0") => Some(false),
                _ => None,
            },
        };
        (sample.level_pct <= 100 && (0.0..=60.0).contains(&sample.screen_on_mins)).then_some(sample)
    }

    fn line(&self) -> String {
        let mut line = format!("{},{},{},{:.2}", self.ts_secs, self.level_pct,
            u8::from(self.charging), self.screen_on_mins);
        if let Some(plugged) = self.plugged {
            line.push_str(if plugged { ",1" } else { ",0" });
        }
        line.push('\n');
        line
    }
}

fn path() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()))
        .join(".local/share/malus-de/battery-history.csv")
}

fn recent(raw: &str, now: i64) -> Vec<Sample> {
    raw.lines().filter_map(Sample::parse)
        .filter(|s| (now - 10 * 86400..=now).contains(&s.ts_secs))
        .collect()
}

pub fn load(now: i64) -> Vec<Sample> {
    fs::read_to_string(path()).map(|raw| recent(&raw, now)).unwrap_or_default()
}

/// Una única instancia en el shell. Solo lee al iniciar y al rotar el archivo.
#[derive(Default)]
pub struct Recorder {
    samples: Vec<Sample>,
    day: Option<i64>,
}

impl Recorder {
    pub fn record(&mut self, sample: Sample) -> io::Result<&[Sample]> {
        self.record_at(&path(), sample)
    }

    fn record_at(&mut self, path: &Path, sample: Sample) -> io::Result<&[Sample]> {
        let day = sample.ts_secs / 86400;
        if self.day != Some(day) || self.samples.last().is_some_and(|s| s.ts_secs > sample.ts_secs) {
            let raw = match fs::read_to_string(path) {
                Ok(text) => text,
                Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(e),
            };
            self.samples = recent(&raw, sample.ts_secs);
            let mut text: String = self.samples.iter().map(Sample::line).collect();
            text.push_str(&sample.line());
            crate::config::write_file_atomic_if_changed(path, &text)?;
            self.day = Some(day);
        } else {
            OpenOptions::new().create(true).append(true).open(path)?
                .write_all(sample.line().as_bytes())?;
        }
        self.samples.push(sample);
        Ok(&self.samples)
    }
}

/// Puntos de carga gastados. Las recargas no restan consumo y los huecos largos
/// (p. ej. equipo apagado) no se atribuyen al intervalo siguiente.
pub fn used(samples: &[Sample], start: i64, end: i64) -> u32 {
    samples.windows(2).filter_map(|pair| {
        let (a, b) = (&pair[0], &pair[1]);
        (b.ts_secs >= start && b.ts_secs < end && (1..=600).contains(&(b.ts_secs - a.ts_secs)))
            .then(|| u32::from(a.level_pct.saturating_sub(b.level_pct)))
    }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_usage_counts_drops_across_recharges_but_not_long_gaps() {
        let samples = recent("1,80,0,0\n61,55,0,1\n121,95,1,1\n181,85,0,1\n3000,5,0,0", 3000);
        assert_eq!(used(&samples, 0, 3001), 35);
        assert_eq!(used(&samples, 181, 3001), 10);
    }

    #[test]
    fn battery_history_rotates_and_ignores_incomplete_or_invalid_data() {
        let file = std::env::temp_dir().join(format!("malus-history-{}.csv", std::process::id()));
        fs::write(&file, "1,99,0,5\n999990,75,1,0.5\n999991,200,0,NaN\n999992,").unwrap();
        let sample = Sample::parse("1000000,78,1,0.25").unwrap();
        let mut recorder = Recorder::default();
        recorder.record_at(&file, sample).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "999990,75,1,0.50\n1000000,78,1,0.25\n");
        let next = Sample::parse("1000060,79,1,1").unwrap();
        let cached = recorder.record_at(&file, next).unwrap();
        assert_eq!(cached, recent(&fs::read_to_string(&file).unwrap(), 1000060));
        fs::remove_file(file).unwrap();
    }
}
