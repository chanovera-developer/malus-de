//! El uso del día tal como lo enseña el widget de actividad. Lo apunta el shell: `malus_de_common::usage`.

use malus_de_common::screen_time::ScreenTimeConfig;
use malus_de_common::usage::{app, sum, Log, Moment};

/// El de hoy, en minutos.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Day {
    /// La actividad está activada en Ajustes.
    pub enabled: bool,
    pub minutes: u32,
    pub hours: [u32; 24],
    /// Nombre, icono y minutos, de la más usada a la menos.
    pub apps: Vec<(String, String, u32)>,
}

pub fn today() -> Day {
    let day = Log::load().on(Moment::now());
    let mut apps: Vec<(&String, u32)> = day.used.iter().map(|(key, hours)| (key, sum(hours) / 60)).filter(|a| a.1 > 0).collect();
    apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    // Solo se busca el nombre de las que caben.
    let named = apps.into_iter().take(6).filter_map(|(key, minutes)| app(key).map(|a| (a.name, a.icon, minutes)));
    Day {
        enabled: ScreenTimeConfig::load().activity_tracking,
        minutes: day.seconds() / 60,
        hours: day.by_hour().map(|seconds| (seconds / 60).min(60)),
        apps: named.collect(),
    }
}
