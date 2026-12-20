//! Contraseñas (ADR 0020): gestor de contraseñas y códigos de verificación de Malus DE.

mod app;

fn main() -> glib::ExitCode {
    malus_de_common::logging::init_logging("malus_de_passwords");
    let _ = malus_de_common::i18n::init();
    app::run()
}
