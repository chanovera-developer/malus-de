//! Cámara: app nativa de webcam (fotos y vídeo) para Malus DE.

mod app;

fn main() -> glib::ExitCode {
    malus_de_common::logging::init_logging("malus_de_camera");
    let _ = malus_de_common::i18n::init();
    app::run()
}
