//! Reloj: reloj mundial, alarmas, cronómetro y temporizadores de Malus DE.

mod app;

fn main() -> glib::ExitCode {
    malus_de_common::logging::init_logging("malus_de_clock");
    let _ = malus_de_common::i18n::init();
    app::run()
}
