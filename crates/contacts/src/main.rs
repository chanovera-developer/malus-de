//! Punto de entrada de la aplicación Contactos (`dev.malus.Contacts`).

mod app;

fn main() -> gtk4::glib::ExitCode {
    malus_de_common::logging::init_logging("malus_de_contacts");
    let _ = malus_de_common::i18n::init();
    app::run()
}
