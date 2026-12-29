//! El lector y PAM.
//!
//! Con `pam_fprintd` en la pila, comprobar una contraseña se queda parado: antes de mirarla, PAM
//! espera un dedo durante medio minuto. Si el lector ya está reservado, `pam_fprintd` lo encuentra
//! ocupado y pasa enseguida a la contraseña.

use crate::reader;
use malus_de_common::pam_auth;
use std::path::Path;

/// El servicio con el que polkit comprueba a quien autoriza.
pub const POLKIT_SERVICE: &str = "polkit-1";
const DIRS: &[&str] = &["/etc/pam.d", "/usr/lib/pam.d"];

/// Si la autenticación de `service` pide la huella, siguiendo los archivos que incluye.
pub fn uses_reader(service: &str) -> bool {
    uses_reader_in(DIRS, service, 0)
}

fn uses_reader_in(dirs: &[&str], service: &str, depth: u8) -> bool {
    // Un archivo que se incluye a sí mismo no es una pila válida.
    if depth > 8 {
        return false;
    }
    let Some(text) = dirs.iter().find_map(|dir| std::fs::read_to_string(Path::new(dir).join(service)).ok()) else {
        return false;
    };
    text.lines().any(|line| {
        let mut words = line.split('#').next().unwrap_or_default().split_whitespace();
        let Some(kind) = words.next() else { return false };
        if kind == "@include" {
            return words.next().is_some_and(|other| uses_reader_in(dirs, other, depth + 1));
        }
        if kind.trim_start_matches('-') != "auth" {
            return false;
        }
        let rest: Vec<&str> = words.collect();
        match rest.first() {
            Some(&("include" | "substack")) => rest.get(1).is_some_and(|other| uses_reader_in(dirs, other, depth + 1)),
            _ => rest.iter().any(|word| word.ends_with("pam_fprintd.so")),
        }
    })
}

/// La orden de administración que añade la huella a la autenticación del sistema, si la
/// distribución tiene una: `authselect` en Fedora, `pam-auth-update` en Debian y Ubuntu.
pub fn enable_command() -> Option<&'static [&'static str]> {
    let has = |program: &str| ["/usr/bin", "/usr/sbin"].iter().any(|dir| Path::new(dir).join(program).exists());
    if has("authselect") {
        Some(&["authselect", "enable-feature", "with-fingerprint"])
    } else if has("pam-auth-update") && Path::new("/usr/share/pam-configs/fprintd").exists() {
        Some(&["pam-auth-update", "--enable", "fprintd"])
    } else {
        None
    }
}

/// Comprueba una contraseña sin que PAM se quede esperando la huella. Bloquea: hay que llamarla
/// fuera del hilo de la interfaz.
pub fn verify_password(username: &str, password: &str) -> Result<bool, String> {
    let _held = uses_reader(pam_auth::password_service()).then(reader::hold).flatten();
    pam_auth::verify_user_password(username, password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_included_files() {
        let dir = std::env::temp_dir().join(format!("malus-pam-huella-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        let uses = |service: &str| uses_reader_in(&["/no/existe", dir.to_str().unwrap()], service, 0);

        write("system-auth", "auth required pam_env.so\nauth [success=done default=ignore] pam_fprintd.so max-tries=1\nauth required pam_unix.so\n");
        write("polkit-1", "#%PAM-1.0\nauth   include   system-auth\n");
        assert!(uses("system-auth") && uses("polkit-1"));
        // Solo cuenta la autenticación, y no lo que está comentado.
        write("otro", "# auth sufficient pam_fprintd.so\naccount include system-auth\nauth required pam_unix.so\n");
        assert!(!uses("otro"));
        // Debian incluye con «@include» y NixOS pone la ruta entera.
        write("common-auth", "auth [success=2 default=ignore] /nix/store/x/lib/security/pam_fprintd.so\n");
        write("debian", "@include common-auth\n");
        assert!(uses("debian"));
        write("bucle", "auth include bucle\n");
        assert!(!uses("bucle") && !uses("no-existe"));

        for name in ["system-auth", "polkit-1", "otro", "common-auth", "debian", "bucle"] {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
    }
}
