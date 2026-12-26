//! Vista Previa (ADR 0007): visor y editor de documentos, imágenes y modelos 3D de Malus DE.

mod app;

fn main() -> glib::ExitCode {
    malus_de_common::logging::init_logging("malus_de_preview");
    let _ = malus_de_common::i18n::init();
    app::run()
}
