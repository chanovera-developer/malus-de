//! Preferencias compartidas por Ajustes y el servicio de energía del shell.
use crate::i18n::t;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LowPowerSchedule {
    Never,
    Always,
    BatteryOnly,
    PowerAdapterOnly,
    LowBattery,
}

impl LowPowerSchedule {
    pub fn active(self, plugged: bool, level: u8) -> bool {
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::BatteryOnly => !plugged,
            Self::PowerAdapterOnly => plugged,
            Self::LowBattery => !plugged && level <= crate::config::PowerConfig::default().low_battery_threshold,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::LowBattery => t("settings_battery.low_power_threshold"),
            Self::Never => t("settings_battery.low_power_never"),
            Self::Always => t("settings_battery.low_power_always"),
            Self::BatteryOnly => t("settings_battery.low_power_battery_only"),
            Self::PowerAdapterOnly => t("settings_battery.low_power_ac_only"),
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Always,
            2 => Self::BatteryOnly,
            3 => Self::PowerAdapterOnly,
            4 => Self::LowBattery,
            _ => Self::Never,
        }
    }

    pub fn to_index(self) -> usize {
        match self {
            Self::Never => 0,
            Self::Always => 1,
            Self::BatteryOnly => 2,
            Self::PowerAdapterOnly => 3,
            Self::LowBattery => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WakeForNetworkPolicy {
    Never,
    PowerAdapterOnly,
    Always,
}

impl WakeForNetworkPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Never => t("settings_battery.low_power_never"),
            Self::PowerAdapterOnly => t("settings_battery.low_power_ac_only"),
            Self::Always => t("settings_battery.low_power_always"),
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::PowerAdapterOnly,
            2 => Self::Always,
            _ => Self::Never,
        }
    }

    pub fn to_index(self) -> usize {
        match self {
            Self::Never => 0,
            Self::PowerAdapterOnly => 1,
            Self::Always => 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BatterySettingsConfig {
    pub low_power: LowPowerSchedule,
    pub charge_limit_pct: u8,
    pub optimized_charging: bool,
    pub low_battery_alerts: bool,
    pub reduce_motion_on_saver: bool,
    pub dim_display_on_battery: bool,
    pub prevent_sleep_on_ac_display_off: bool,
    pub wake_for_network: WakeForNetworkPolicy,
    pub optimize_video_streaming_on_battery: bool,
}

impl Default for BatterySettingsConfig {
    fn default() -> Self {
        Self {
            low_power: LowPowerSchedule::Never,
            charge_limit_pct: 100,
            optimized_charging: true,
            low_battery_alerts: true,
            reduce_motion_on_saver: false,
            dim_display_on_battery: true,
            prevent_sleep_on_ac_display_off: false,
            wake_for_network: WakeForNetworkPolicy::PowerAdapterOnly,
            optimize_video_streaming_on_battery: false,
        }
    }
}

impl BatterySettingsConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/battery-settings.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(raw) = toml::to_string_pretty(self) {
            let _ = crate::config::write_file_atomic_if_changed(&path, &raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules_follow_the_power_source_and_threshold() {
        use LowPowerSchedule::*;
        for (i, schedule) in [Never, Always, BatteryOnly, PowerAdapterOnly, LowBattery].into_iter().enumerate() {
            assert_eq!(LowPowerSchedule::from_index(i), schedule);
            assert_eq!(schedule.to_index(), i);
        }
        assert!(LowBattery.active(false, 20));
        assert!(!LowBattery.active(false, 21));
        assert!(!LowBattery.active(true, 10));
        assert!(BatteryOnly.active(false, 90));
        assert!(!BatteryOnly.active(true, 90));
        assert!(PowerAdapterOnly.active(true, 90));
        let old: BatterySettingsConfig = toml::from_str("low_power = \"Never\"").unwrap();
        assert!(!old.reduce_motion_on_saver);
    }
}
