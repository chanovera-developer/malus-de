use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Label, Orientation};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use tracing::{info, warn};

thread_local! {
    /// Botón de detener grabación y su contador, uno por barra de menús.
    static RECORDING_WIDGETS: RefCell<Vec<(glib::WeakRef<Button>, glib::WeakRef<Label>)>> =
        const { RefCell::new(Vec::new()) };
    static RECORDING_ACTIVE: Cell<bool> = const { Cell::new(false) };
    /// Aviso al Centro de Control, que muestra «Captura de pantalla» mientras se graba.
    static RECORDING_LISTENER: RefCell<Option<Rc<dyn Fn(bool)>>> = const { RefCell::new(None) };
    static RECORDING_ELAPSED: Cell<u64> = const { Cell::new(0) };
    static RECORDING_TIMER_SRC: RefCell<Option<glib::SourceId>> =
        const { RefCell::new(None) };
}

/// Llama a `f` ahora y cada vez que empiece o termine una grabación (un solo oyente).
pub fn on_recording_changed(f: Rc<dyn Fn(bool)>) {
    f(RECORDING_ACTIVE.get());
    RECORDING_LISTENER.with(|c| *c.borrow_mut() = Some(f));
}

/// Pide al compositor que termine la grabación en curso.
pub fn stop_recording() {
    info!("⏹ [TopBar] Usuario pulsó detener grabación de pantalla");
    if let Err(err) = malus_de_common::ipc::send_ipc_message(
        &malus_de_common::ipc::IpcMessage::StopScreenRecording,
    ) {
        warn!("No se pudo enviar StopScreenRecording al compositor: {err}");
    }
    update_recording_status(false, 0);
}

fn live_recording_widgets() -> Vec<(Button, Label)> {
    RECORDING_WIDGETS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, l)| b.upgrade().is_some() && l.upgrade().is_some());
        list.iter()
            .filter_map(|(b, l)| Some((b.upgrade()?, l.upgrade()?)))
            .collect()
    })
}

fn set_recording_labels(text: &str) {
    for (_, lbl) in live_recording_widgets() {
        lbl.set_label(text);
    }
}

fn format_elapsed(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

/// Widget de la barra superior estilo macOS que aparece mientras hay una grabación de pantalla activa.
/// Al pulsarlo detiene inmediatamente la grabación (`IpcMessage::StopScreenRecording`).
pub fn create_recording_indicator_widget() -> Button {
    let tooltip = malus_de_common::i18n::t("top_bar.recording_stop_tooltip");

    let btn = Button::builder()
        .css_classes(["topbar-btn", "recording-stop-pill"])
        .tooltip_text(tooltip)
        .has_frame(false)
        .valign(Align::Center)
        .visible(false)
        .build();

    let hbox = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();

    // Ícono circular rojo con cuadrado blanco de parada estilo macOS Tahoe
    let stop_icon = DrawingArea::builder()
        .content_width(16)
        .content_height(16)
        .valign(Align::Center)
        .build();
    stop_icon.set_draw_func(|_, cr, w, h| {
        let cx = w as f64 / 2.0;
        let cy = h as f64 / 2.0;
        let r = (w.min(h) as f64 / 2.0) - 0.5;
        cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
        cr.set_source_rgba(0.95, 0.24, 0.22, 1.0);
        let _ = cr.fill();

        let sq = 6.0;
        let sx = cx - sq / 2.0;
        let sy = cy - sq / 2.0;
        let _ = cr.new_path();
        cr.rectangle(sx, sy, sq, sq);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.98);
        let _ = cr.fill();
    });
    hbox.append(&stop_icon);

    let timer_label = Label::builder()
        .label("00:00")
        .css_classes(["recording-timer-label"])
        .valign(Align::Center)
        .build();
    hbox.append(&timer_label);

    btn.set_child(Some(&hbox));

    btn.connect_clicked(|_| stop_recording());

    // Una barra creada a mitad de una grabación la muestra ya en curso.
    btn.set_visible(RECORDING_ACTIVE.get());
    timer_label.set_label(&format_elapsed(RECORDING_ELAPSED.get()));
    RECORDING_WIDGETS.with(|cell| {
        cell.borrow_mut()
            .push((btn.downgrade(), timer_label.downgrade()));
    });

    btn
}

/// Actualiza la visibilidad y contador del botón de detener grabación en la top-bar.
pub fn update_recording_status(is_recording: bool, elapsed_secs: u64) {
    let was_recording = RECORDING_ACTIVE.replace(is_recording);
    RECORDING_ELAPSED.set(elapsed_secs);

    for (btn, lbl) in live_recording_widgets() {
        btn.set_visible(is_recording);
        lbl.set_label(&format_elapsed(elapsed_secs));
    }
    if is_recording != was_recording {
        if let Some(f) = RECORDING_LISTENER.with(|c| c.borrow().clone()) {
            f(is_recording);
        }
    }

    if is_recording && !was_recording {
        RECORDING_TIMER_SRC.with(|slot| {
            if let Some(old) = slot.borrow_mut().take() {
                old.remove();
            }
            let id = glib::timeout_add_local(Duration::from_secs(1), || {
                if !RECORDING_ACTIVE.get() {
                    return glib::ControlFlow::Break;
                }
                let next = RECORDING_ELAPSED.get().saturating_add(1);
                RECORDING_ELAPSED.set(next);
                set_recording_labels(&format_elapsed(next));
                glib::ControlFlow::Continue
            });
            *slot.borrow_mut() = Some(id);
        });
    } else if !is_recording {
        RECORDING_TIMER_SRC.with(|slot| {
            if let Some(old) = slot.borrow_mut().take() {
                old.remove();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::format_elapsed;

    #[test]
    fn formats_recording_timer_mm_ss() {
        assert_eq!(format_elapsed(0), "00:00");
        assert_eq!(format_elapsed(9), "00:09");
        assert_eq!(format_elapsed(75), "01:15");
        assert_eq!(format_elapsed(3605), "60:05");
    }
}

thread_local! {
    static CAST_BUTTONS: RefCell<Vec<glib::WeakRef<Button>>> = const { RefCell::new(Vec::new()) };
    static CASTING: Cell<bool> = const { Cell::new(false) };
}

pub fn set_cast(active: bool) {
    CASTING.set(active);
    CAST_BUTTONS.with_borrow_mut(|buttons| {
        buttons.retain(|weak| weak.upgrade().is_some_and(|button| {
            button.set_visible(active);
            true
        }));
    });
}

pub fn cast_button() -> Button {
    let button = Button::builder()
        .css_classes(["topbar-btn", "recording-stop-pill"])
        .label("■ Compartiendo")
        .tooltip_text("Dejar de compartir")
        .valign(Align::Center)
        .visible(CASTING.get())
        .build();
    button.connect_clicked(|_| {
        let _ = malus_de_common::ipc::send_ipc_message(
            &malus_de_common::ipc::IpcMessage::StopScreenCast,
        );
    });
    CAST_BUTTONS.with_borrow_mut(|buttons| buttons.push(button.downgrade()));
    button
}
