//! Botón del Organizador visual: el del Centro de Control y, si se fija, el de la barra de menús.

use gtk4::prelude::*;
use gtk4::{Button, Image};
use malus_de_common::config::{ControlWidgetKind, DesktopDockConfig};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcClient, IpcMessage};
use std::rc::Rc;

pub fn is_enabled() -> bool {
    DesktopDockConfig::load().stage_manager_enabled
}

/// Lo activa o lo desactiva, igual que el interruptor de Ajustes. El compositor avisa después a
/// todos (`ReloadDesktopDockConfig`).
pub fn toggle() {
    let mut config = DesktopDockConfig::load();
    config.stage_manager_enabled = !config.stage_manager_enabled;
    if let Err(e) = config.save() {
        tracing::warn!("No se pudo guardar el Organizador visual: {e}");
        return;
    }
    let _ = IpcClient::send_command(IpcMessage::ReloadDesktopDockConfig);
}

pub fn create_tray_button() -> (Button, Rc<dyn Fn()>) {
    let btn = Button::builder()
        .css_classes(["tiling-pill", "topbar-btn"])
        .tooltip_text(t("control_center.stage_manager_tooltip"))
        .has_frame(false)
        .child(&Image::from_icon_name(ControlWidgetKind::StageManager.icon_name()))
        .build();
    btn.connect_clicked(|_| toggle());
    let shown = btn.clone();
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        if is_enabled() {
            shown.add_css_class("active-pill");
        } else {
            shown.remove_css_class("active-pill");
        }
    });
    (btn, refresh)
}
