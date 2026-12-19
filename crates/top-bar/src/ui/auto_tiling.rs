use gtk4::prelude::*;
use gtk4::{Button, Image};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcClient, IpcMessage};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use tracing::info;

thread_local! {
    /// Botón de mosaico de cada barra de menús, con su estado.
    static TILING_BTNS: RefCell<Vec<(glib::WeakRef<Button>, Rc<Cell<bool>>)>> =
        const { RefCell::new(Vec::new()) };
}

fn live_tiling_buttons() -> Vec<(Button, Rc<Cell<bool>>)> {
    TILING_BTNS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(w, _)| w.upgrade().is_some());
        list.iter()
            .filter_map(|(w, st)| w.upgrade().map(|b| (b, st.clone())))
            .collect()
    })
}

pub fn refresh_auto_tiling_visibility() {
    let visible = malus_de_common::config::MenuBarConfig::load().window_tiling;
    for (btn, _) in live_tiling_buttons() {
        btn.set_visible(visible);
    }
}

pub fn set_auto_tiling_visual(enabled: bool) {
    for (btn, state) in live_tiling_buttons() {
        apply_tiling_visual(&btn, &state, enabled);
    }
}

fn apply_tiling_visual(btn: &Button, state: &Cell<bool>, enabled: bool) {
    state.set(enabled);
    if enabled {
        btn.set_child(Some(&Image::from_icon_name("view-grid-symbolic")));
        btn.add_css_class("active-pill");
        btn.set_tooltip_text(Some(t("top_bar.tiling_active_tooltip")));
    } else {
        btn.set_child(Some(&Image::from_icon_name("view-paged-symbolic")));
        btn.remove_css_class("active-pill");
        btn.set_tooltip_text(Some(t("top_bar.tiling_floating_tooltip")));
    }
}

pub fn create_auto_tiling_widget() -> Button {
    let is_tiling = Rc::new(Cell::new(false));

    let btn = Button::builder()
        .css_classes(["tiling-pill", "topbar-btn"])
        .tooltip_text(t("top_bar.tiling_floating_tooltip"))
        .has_frame(false)
        .build();
    btn.set_visible(malus_de_common::config::MenuBarConfig::load().window_tiling);

    let icon = Image::from_icon_name("view-paged-symbolic");
    btn.set_child(Some(&icon));

    TILING_BTNS.with(|cell| {
        cell.borrow_mut().push((btn.downgrade(), is_tiling.clone()));
    });

    let state_clone = is_tiling;

    btn.connect_clicked(move |_| {
        let next = !state_clone.get();
        set_auto_tiling_visual(next);
        info!("Solicitando ToggleAutoTiling al compositor (activo={next})");
        if let Err(e) = IpcClient::send_command(IpcMessage::ToggleAutoTiling) {
            tracing::warn!("Error al enviar ToggleAutoTiling al compositor: {:?}", e);
        }
    });

    crate::ui::cc_dnd::attach_drag_source(
        &btn,
        crate::ui::cc_dnd::DragPayload::FromTray(
            malus_de_common::config::ControlWidgetKind::StageManager,
        ),
        Some(Rc::new(|| {
            crate::ui::control_center::open_control_center_for_drag();
        })),
        None,
    );

    btn
}
