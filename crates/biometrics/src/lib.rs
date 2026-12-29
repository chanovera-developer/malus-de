//! Biometría de Malus DE.
//!
//! Quien quiere aceptar una huella llama a [`watch`] y recibe lo que pasa: el lector escucha, no
//! ha leído bien, la huella no es, la huella es. Nadie más habla con `fprintd`, así que el día que
//! haya un lector de caras bastará con que [`watch`] lo escuche también: quien la usa no cambia.
//!
//! La huella se comprueba con `fprintd` por D-Bus, no con PAM, y por eso funciona igual en todas
//! las distribuciones. La excepción es polkit: allí decide un ayudante de administración, que solo
//! entiende de PAM (`pam_fprintd`).

mod pam;
mod reader;
mod watch;

pub use pam::{enable_command, uses_reader, verify_password, POLKIT_SERVICE};
pub use reader::{fingers, hold, Enrolling, Held, Hint, Progress, Reader, Trouble, FINGERS};
pub use watch::{watch, Event, Watch};

use malus_de_common::config::BiometricsConfig;

/// Para qué se pide la huella. Cada uso tiene su interruptor en «Biometría y contraseña».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// La pantalla de bloqueo.
    Unlock,
    /// La pantalla de bloqueo, si se bloqueó para cambiar de usuario.
    UserSwitch,
    /// Las tarjetas de Wallet.
    Wallet,
    /// Instalar apps y autorizar cambios del sistema.
    Authorize,
    /// La app Contraseñas.
    Passwords,
}

impl Purpose {
    pub fn allowed(self) -> bool {
        self.allowed_by(&BiometricsConfig::load())
    }

    pub fn allowed_by(self, config: &BiometricsConfig) -> bool {
        match self {
            Self::Unlock => config.unlock_with_biometrics,
            Self::UserSwitch => config.unlock_with_biometrics && config.biometrics_for_fast_user_switch,
            Self::Wallet => config.biometrics_for_payments,
            Self::Authorize => config.biometrics_for_store_purchases,
            Self::Passwords => config.biometrics_for_autofill,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_use_has_its_switch() {
        let mut config = BiometricsConfig::default();
        assert!(Purpose::UserSwitch.allowed_by(&config));
        config.biometrics_for_fast_user_switch = false;
        assert!(Purpose::Unlock.allowed_by(&config) && !Purpose::UserSwitch.allowed_by(&config));
        config = BiometricsConfig { unlock_with_biometrics: false, ..Default::default() };
        // Sin desbloqueo por huella tampoco se vuelve con ella de un cambio de usuario.
        assert!(!Purpose::Unlock.allowed_by(&config) && !Purpose::UserSwitch.allowed_by(&config));
        assert!(Purpose::Wallet.allowed_by(&config) && Purpose::Passwords.allowed_by(&config));
    }
}
