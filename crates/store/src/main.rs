mod app;

fn main() -> glib::ExitCode {
    malus_de_common::logging::init_logging("malus-de-store");
    malus_de_common::i18n::init();
    app::run()
}
