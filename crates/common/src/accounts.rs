//! Lo que comparten Ajustes, la pantalla de bloqueo y la de inicio de sesión sobre las cuentas del equipo. Lo
//! escribe `scripts/malus-de-users.sh`.

use std::path::{Path, PathBuf};

/// La cuenta de invitado: entra sin contraseña y su carpeta de inicio vive en memoria.
pub const GUEST: &str = "malus-guest";
/// El grupo de las cuentas que solo entran a las carpetas compartidas.
pub const SHARING_GROUP: &str = "malus-sharing";
/// La imagen de cada cuenta, donde la buscan también GDM y AccountsService.
pub const PICTURES_DIR: &str = "/var/lib/AccountsService/icons";

const HINTS_DIR: &str = "/var/lib/malus-de/password-hints";

/// La pista de la contraseña de una cuenta. La puede leer cualquiera, porque sale antes de entrar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PasswordHint {
    pub shown: bool,
    pub text: String,
}

impl PasswordHint {
    /// `None` si esa cuenta no tiene archivo de pista.
    pub fn load(user: &str) -> Option<Self> {
        Self::load_in(Path::new(HINTS_DIR), user)
    }

    /// Guarda la pista de `user`, si ya tiene archivo y es suyo: crearlo necesita permiso de administrador.
    pub fn save(&self, user: &str) -> bool {
        self.save_in(Path::new(HINTS_DIR), user)
    }

    /// Lo que se enseña al fallar la contraseña.
    pub fn visible(&self) -> Option<&str> {
        Some(self.text.trim()).filter(|text| self.shown && !text.is_empty())
    }

    fn load_in(dir: &Path, user: &str) -> Option<Self> {
        let raw = std::fs::read_to_string(file(dir, user)?).ok()?;
        let mut lines = raw.lines();
        Some(Self { shown: lines.next() == Some("1"), text: lines.next().unwrap_or_default().trim().to_string() })
    }

    fn save_in(&self, dir: &Path, user: &str) -> bool {
        let Some(path) = file(dir, user).filter(|path| path.is_file()) else { return false };
        std::fs::write(path, format!("{}\n{}\n", u8::from(self.shown), one_line(&self.text))).is_ok()
    }
}

fn file(dir: &Path, user: &str) -> Option<PathBuf> {
    (!user.is_empty() && !user.starts_with('.') && !user.contains('/')).then(|| dir.join(user))
}

/// Un texto en una sola línea y sin caracteres de control.
pub fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_only_change_where_the_file_already_exists() {
        let dir = std::env::temp_dir().join(format!("malus-hints-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hint = PasswordHint { shown: true, text: "mi\nperro ".into() };
        assert!(!hint.save_in(&dir, "ana"));
        assert_eq!(PasswordHint::load_in(&dir, "ana"), None);
        std::fs::write(dir.join("ana"), "0\nmi gato\n").unwrap();
        let old = PasswordHint::load_in(&dir, "ana").unwrap();
        assert_eq!(old, PasswordHint { shown: false, text: "mi gato".into() });
        assert_eq!(old.visible(), None);
        assert!(hint.save_in(&dir, "ana"));
        assert_eq!(PasswordHint::load_in(&dir, "ana").unwrap().visible(), Some("mi perro"));
        assert_eq!(PasswordHint::load_in(&dir, "../ana"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
