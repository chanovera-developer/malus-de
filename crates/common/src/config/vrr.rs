use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VrrMode {
    #[default]
    Off,
    Fullscreen,
    Always,
}

impl VrrMode {
    pub(super) fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VrrCapability {
    #[default]
    None,
    RequiresModeset,
    Supported,
}

impl VrrCapability {
    pub(super) fn unavailable(&self) -> bool {
        *self == Self::None
    }

    /// No cambiar el modo de vídeo al entrar o salir de pantalla completa.
    pub fn choices(self) -> &'static [VrrMode] {
        use VrrMode::*;
        match self {
            Self::None => &[],
            Self::RequiresModeset => &[Off, Always],
            Self::Supported => &[Off, Fullscreen, Always],
        }
    }

    pub fn effective(self, requested: VrrMode) -> VrrMode {
        if self.choices().contains(&requested) {
            requested
        } else {
            VrrMode::Off
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DisplayOutputConfig, DisplaysConfig};

    #[test]
    fn vrr_legacy_and_profile_round_trip() {
        let output = DisplayOutputConfig {
            connector: "DP-1".into(),
            ..Default::default()
        };
        let legacy = toml::to_string(&output).unwrap();
        assert!(!legacy.contains("vrr"));
        let mut output: DisplayOutputConfig = toml::from_str(&legacy).unwrap();
        assert_eq!(output.vrr, VrrMode::Off);
        assert_eq!(output.vrr_capability, VrrCapability::None);
        output.vrr = VrrMode::Fullscreen;
        output.vrr_capability = VrrCapability::Supported;
        let mut config = DisplaysConfig {
            outputs: vec![output],
            ..Default::default()
        };
        config.snapshot_current_profile();
        let saved: DisplaysConfig = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(saved.outputs[0].vrr_capability, VrrCapability::Supported);
        for out in [&saved.saved_profiles[0].outputs[0], &saved.remembered_outputs[0]] {
            assert_eq!(out.vrr, VrrMode::Fullscreen);
            assert_eq!(out.vrr_capability, VrrCapability::None);
        }
    }

    #[test]
    fn vrr_only_offers_supported_transitions() {
        use VrrMode::*;
        assert!(VrrCapability::None.choices().is_empty());
        assert_eq!(VrrCapability::None.effective(Always), Off);
        assert_eq!(VrrCapability::RequiresModeset.effective(Fullscreen), Off);
        assert_eq!(VrrCapability::RequiresModeset.effective(Always), Always);
        assert_eq!(VrrCapability::Supported.effective(Fullscreen), Fullscreen);
    }
}
