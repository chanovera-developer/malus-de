pub mod canvas;
pub mod menu;
pub mod prefs_window;
pub mod tab_bar;
pub mod window;

use gtk4::gdk::Display;
use gtk4::CssProvider;

pub fn install_app_css() {
    if let Err(err) = libadwaita::init() {
        tracing::warn!("Aviso al inicializar libadwaita en malus-de-terminal: {err}");
    }
    sync_system_color_scheme();

    let Some(display) = Display::default() else {
        return;
    };
    let provider = CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
    );
}

/// Sincroniza `libadwaita::StyleManager` con el modo Claro/Oscuro activo de Malus DE
/// para que `@window_bg_color`, `@window_fg_color`, tarjetas y controles tengan el contraste correcto.
pub fn sync_system_color_scheme() {
    let scheme = if malus_de_common::config::is_dark_mode_active() {
        libadwaita::ColorScheme::ForceDark
    } else {
        libadwaita::ColorScheme::ForceLight
    };
    libadwaita::StyleManager::default().set_color_scheme(scheme);
}
