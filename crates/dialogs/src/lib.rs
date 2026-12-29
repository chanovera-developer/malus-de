pub mod alert;
pub mod empty_trash;
pub mod wifi;

use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, DrawingArea,
    Expander, GestureClick, Label, Orientation, PolicyType,
    ScrolledWindow, TextView, Window, WrapMode,
};
use malus_de_common::i18n::{t, t_for, tf, tf_for, Language};
use malus_de_ui::surface::Pill;
use malus_de_ui::switch::MacSwitch;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

thread_local! {
    static CONFIRMATION_CSS_LOADED: Cell<bool> = const { Cell::new(false) };
    static DIALOG_GLASS_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static ACTIVE_POWER_DIALOG: RefCell<Option<glib::WeakRef<ApplicationWindow>>> =
        const { RefCell::new(None) };
}

const CONFIRMATION_CSS: &str = include_str!("styles/confirmation.css");
pub const POWER_DIALOG_COUNTDOWN_SECS: u32 = 60;
const POWER_CARD_BUTTON_INSET_PX: f64 = 20.0;
const POWER_BUTTON_HEIGHT_PX: i32 = 28;

pub fn concentric_power_button_radius(
    window_corner_radius: f64,
    inset: f64,
    button_height: f64,
) -> f64 {
    // El de malus-de-ui, pero nunca por debajo de 6 px: con ventanas casi rectas el botón no
    // se queda en un rectángulo.
    malus_de_ui::tokens::concentric_radius(window_corner_radius.max(inset + 6.0), inset, button_height)
}

/// Botón de pie de los cuadros de confirmación y de fallos: la cápsula de malus-de-ui, a la
/// medida de un cuadro de diálogo (clase `malus-dialog-btn`). Devuelve la cápsula, que es lo
/// que se añade, y el botón.
fn dialog_button(text: &str, look: Pill) -> (gtk4::Overlay, Button) {
    let (pill, button) = malus_de_ui::button::pill(text, look);
    button.add_css_class("malus-dialog-btn");
    (pill, button)
}

fn create_power_squircle_button(
    label_text: &str,
    is_primary: bool,
    dark: bool,
    window_corner_radius: f64,
) -> Button {
    let btn = Button::builder()
        .has_frame(false)
        .height_request(POWER_BUTTON_HEIGHT_PX)
        .css_classes([if is_primary {
            "malus-power-primary"
        } else {
            "malus-power-cancel"
        }])
        .build();

    let label = Label::builder()
        .label(label_text)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .margin_top(4)
        .margin_bottom(4)
        .margin_start(14)
        .margin_end(14)
        .css_classes([
            "malus-power-btn-label",
            if is_primary {
                "malus-power-btn-label-primary"
            } else {
                "malus-power-btn-label-cancel"
            },
        ])
        .build();

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let Some(b) = btn_weak.upgrade() else {
            return;
        };
        let flags = b.state_flags();
        let hovered = flags.contains(gtk4::StateFlags::PRELIGHT);
        let active = flags.contains(gtk4::StateFlags::ACTIVE);
        let focused = flags.contains(gtk4::StateFlags::FOCUS_VISIBLE);

        let r = concentric_power_button_radius(
            window_corner_radius,
            POWER_CARD_BUTTON_INSET_PX,
            height,
        );

        let _ = cr.save();
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, width, height, r);
        if is_primary {
            // El acento del sistema, con los mismos matices que la cápsula de malus-de-ui.
            let accent = malus_de_ui::tokens::accent();
            let fill = if active {
                accent.scaled(0.8)
            } else if hovered {
                accent.toward_white(0.08)
            } else {
                accent
            };
            cr.set_source_rgba(fill.r, fill.g, fill.b, 1.0);
        } else if dark {
            if active {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.25);
            } else if hovered {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.19);
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.13);
            }
        } else if active {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.19);
        } else if hovered {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.14);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.09);
        }
        let _ = cr.fill();

        // Fino bisel interior concéntrico para consistencia con Liquid Glass
        malus_de_ui::shape::squircle(cr, 0.5, 0.5, width - 1.0, height - 1.0, (r - 0.5).max(1.0));
        cr.set_line_width(1.0);
        if focused {
            let accent = malus_de_ui::tokens::accent();
            cr.set_source_rgba(accent.r, accent.g, accent.b, 0.72);
        } else if is_primary {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
        } else if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
        } else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.24);
        }
        let _ = cr.stroke();
        let _ = cr.restore();
    });

    if is_primary {
        malus_de_ui::paint::repaint_on_accent_change(&bg);
    }
    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let overlay = gtk4::Overlay::builder()
        .hexpand(true)
        .height_request(POWER_BUTTON_HEIGHT_PX)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&label);
    overlay.set_measure_overlay(&label, true);
    btn.set_child(Some(&overlay));
    btn
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerDialogKind {
    Shutdown,
    Logout,
    Restart,
}

pub fn load_reopen_windows_pref() -> bool {
    malus_de_common::session_restore::load_reopen_windows_pref()
}

pub fn save_reopen_windows_pref(reopen: bool) {
    malus_de_common::session_restore::save_reopen_windows_pref(reopen);
}

pub fn power_dialog_copy(
    kind: PowerDialogKind,
    remaining_secs: u32,
    spanish: bool,
) -> (&'static str, String, &'static str, &'static str, &'static str) {
    let lang = if spanish { Language::Es } else { Language::En };
    let unit = if remaining_secs == 1 {
        t_for(lang, "dialogs.unit_second")
    } else {
        t_for(lang, "dialogs.unit_seconds")
    };
    let secs_str = remaining_secs.to_string();
    let reopen = t_for(lang, "dialogs.power_reopen_windows");
    let cancel = t_for(lang, "common.cancel");
    match kind {
        PowerDialogKind::Shutdown => (
            t_for(lang, "dialogs.power_shutdown_heading"),
            tf_for(
                lang,
                "dialogs.power_shutdown_body",
                &[("secs", &secs_str), ("unit", unit)],
            ),
            reopen,
            cancel,
            t_for(lang, "dialogs.power_confirm_shutdown"),
        ),
        PowerDialogKind::Logout => (
            t_for(lang, "dialogs.power_logout_heading"),
            tf_for(
                lang,
                "dialogs.power_logout_body",
                &[("secs", &secs_str), ("unit", unit)],
            ),
            reopen,
            cancel,
            t_for(lang, "dialogs.power_confirm_logout"),
        ),
        PowerDialogKind::Restart => (
            t_for(lang, "dialogs.power_restart_heading"),
            tf_for(
                lang,
                "dialogs.power_restart_body",
                &[("secs", &secs_str), ("unit", unit)],
            ),
            reopen,
            cancel,
            t_for(lang, "dialogs.power_confirm_restart"),
        ),
    }
}

fn draw_power_dialog_icon(
    cr: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    kind: PowerDialogKind,
    dark: bool,
) {
    let size = width.min(height);
    if size <= 4.0 {
        return;
    }
    let cx = width * 0.5;
    let cy = height * 0.5;
    let r = size * 0.46875;

    let _ = cr.save();
    // Círculo gris neutro estilo macOS
    cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
    if dark {
        cr.set_source_rgba(0.580, 0.592, 0.616, 0.88);
    } else {
        cr.set_source_rgba(0.553, 0.561, 0.580, 0.92);
    }
    let _ = cr.fill();

    cr.set_source_rgba(1.0, 1.0, 1.0, 0.98);
    let stroke = (size * 0.038).max(1.8);

    match kind {
        PowerDialogKind::Shutdown => {
            cr.set_line_width(stroke);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            let arc_cy = cy + size * 0.022;
            let arc_r = r * 0.485;
            cr.new_sub_path();
            cr.arc(
                cx,
                arc_cy,
                arc_r,
                (-50.0_f64).to_radians(),
                (230.0_f64).to_radians(),
            );
            let _ = cr.stroke();

            cr.move_to(cx, cy - r * 0.55);
            cr.line_to(cx, cy + r * 0.01);
            let _ = cr.stroke();
        }
        PowerDialogKind::Logout => {
            // Silueta blanca de usuario recortada con margen circular gris interior
            let inner_clip_r = r * 0.845;
            cr.arc(cx, cy, inner_clip_r, 0.0, std::f64::consts::TAU);
            cr.clip();

            // Cabeza
            cr.arc(cx, cy - r * 0.25, r * 0.34, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();

            // Hombros / torso
            let _ = cr.save();
            cr.translate(cx, cy + r * 0.82);
            cr.scale(1.0, 0.80);
            cr.arc(0.0, 0.0, r * 0.74, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
            let _ = cr.restore();
        }
        PowerDialogKind::Restart => {
            cr.set_line_width(stroke);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.set_line_join(gtk4::cairo::LineJoin::Round);
            // Triángulo equilátero hueco apuntando a la izquierda, centrado ópticamente
            let left_x = cx - r * 0.50;
            let right_x = cx + r * 0.28;
            let half_h = r * 0.45;
            cr.move_to(left_x, cy);
            cr.line_to(right_x, cy - half_h);
            cr.line_to(right_x, cy + half_h);
            cr.close_path();
            let _ = cr.stroke();
        }
    }
    let _ = cr.restore();
}

fn refresh_dialog_liquid_glass_opacity() {
    let dark = malus_de_common::config::is_dark_mode_active();
    libadwaita::StyleManager::default().set_color_scheme(if dark {
        libadwaita::ColorScheme::ForceDark
    } else {
        libadwaita::ColorScheme::ForceLight
    });
    let opacity = malus_de_common::config::load_liquid_glass_opacity();
    let scale = malus_de_common::config::liquid_glass_scale_for(opacity);
    // Ligero: el compositor pone el cristal y ya acota el brillo de lo que hay detrás.
    let a = malus_de_common::config::sidebar_glass_alpha(scale);
    let power_bg = if dark {
        format!(
            "background-color: rgba(38, 40, 44, {a:.3}); \
             background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.08), rgba(255, 255, 255, 0.02));"
        )
    } else {
        format!(
            "background-color: rgba(246, 246, 248, {a:.3}); \
             background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.26), rgba(255, 255, 255, 0.06));"
        )
    };
    let trash_rgb = if dark { "38, 40, 44" } else { "255, 255, 255" };
    let trash_a = empty_trash::card_alpha(a, dark);
    let css = format!(
        ".malus-confirmation-card {{ background-color: alpha(@window_bg_color, {a:.3}); }}\n\
         .malus-power-card {{ {power_bg} }}\n\
         .malus-empty-trash-card {{ background-color: rgba({trash_rgb}, {trash_a:.3}); }}"
    );
    DIALOG_GLASS_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

fn ensure_dialog_css_loaded() {
    let _ = libadwaita::init();
    CONFIRMATION_CSS_LOADED.with(|loaded| {
        if loaded.get() {
            refresh_dialog_liquid_glass_opacity();
            return;
        }
        if let Some(display) = gtk4::gdk::Display::default() {
            let provider = CssProvider::new();
            provider.load_from_string(CONFIRMATION_CSS);
            let glass_provider = CssProvider::new();
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            gtk4::style_context_add_provider_for_display(
                &display,
                &glass_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
            );
            DIALOG_GLASS_PROVIDER.with(|cell| {
                *cell.borrow_mut() = Some(glass_provider);
            });
            loaded.set(true);
            refresh_dialog_liquid_glass_opacity();
        }
    });
}

pub fn show_confirmation(
    app: &Application,
    parent: Option<&Window>,
    heading: &str,
    body: &str,
    confirm_label: &str,
    on_confirm: impl FnOnce() + 'static,
    on_cancel: impl FnOnce() + 'static,
) {
    ensure_dialog_css_loaded();

    let dialog = ApplicationWindow::builder()
        .application(app)
        .title(t("dialogs.system_action_title"))
        .css_classes(["malus-confirmation-window"])
        .modal(true)
        .decorated(false)
        .build();
    if let Some(parent) = parent {
        dialog.set_transient_for(Some(parent));
    }

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(16)
        .css_classes(["malus-confirmation-card"])
        .build();
    let heading = Label::builder()
        .label(heading)
        .xalign(0.0)
        .wrap(true)
        .css_classes(["malus-confirmation-heading"])
        .build();
    let body = Label::builder()
        .label(body)
        .xalign(0.0)
        .wrap(true)
        .css_classes(["malus-confirmation-body"])
        .build();
    card.append(&heading);
    card.append(&body);

    let buttons = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(gtk4::Align::End)
        .build();
    let (cancel_pill, cancel_button) = dialog_button(t("common.cancel"), Pill::Soft);
    let (confirm_pill, confirm_button) = dialog_button(confirm_label, Pill::Destructive);
    buttons.append(&cancel_pill);
    buttons.append(&confirm_pill);
    card.append(&buttons);
    dialog.set_child(Some(&card));

    let on_cancel = Rc::new(RefCell::new(Some(on_cancel)));
    dialog.connect_close_request({
        let on_cancel = on_cancel.clone();
        move |_| {
            if let Some(callback) = on_cancel.borrow_mut().take() {
                callback();
            }
            glib::Propagation::Proceed
        }
    });

    let dialog_on_cancel = dialog.clone();
    cancel_button.connect_clicked(move |_| dialog_on_cancel.close());

    let dialog_on_confirm = dialog.clone();
    let on_cancel_confirm = on_cancel;
    let on_confirm = RefCell::new(Some(on_confirm));
    confirm_button.connect_clicked(move |_| {
        on_cancel_confirm.borrow_mut().take();
        if let Some(callback) = on_confirm.borrow_mut().take() {
            callback();
        }
        dialog_on_confirm.close();
    });

    // Esc cierra; Intro pulsa el botón con el foco.
    malus_de_ui::modal::keys(&dialog, None);
    dialog.present();
    cancel_button.grab_focus();
}

/// Largo máximo de la orden que se enseña al pedir confianza: lo justo para reconocerla.
const UNTRUSTED_EXEC_PREVIEW_CHARS: usize = 300;

/// Abre un lanzador `.desktop` con `launch` si es de confianza; si no, pregunta antes
/// (ADR 0024, A1). Con «Confiar y abrir» queda marcado y no se vuelve a preguntar.
///
/// Devuelve `true` si se lanzó o se mostró la pregunta, y `false` si no hay aplicación GTK
/// en la que mostrarla: entonces no se ejecuta nada.
pub fn open_desktop_launcher(
    path: &std::path::Path,
    parent: Option<&Window>,
    launch: impl FnOnce() + 'static,
) -> bool {
    use malus_de_ui::desktop_trust::{desktop_entry_trust, mark_desktop_entry_trusted, DesktopTrust};

    if desktop_entry_trust(path) != DesktopTrust::Untrusted {
        launch();
        return true;
    }
    let Some(app) = gtk4::gio::Application::default().and_downcast::<Application>() else {
        tracing::warn!("Lanzador sin confianza {path:?}: no hay ventana para preguntar; no se abre");
        return false;
    };
    let parent = parent.cloned().or_else(|| app.active_window());

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let privacy = malus_de_common::config::PrivacyConfig::load();
    if privacy.installed_apps_only || privacy.lockdown_mode {
        let why = if privacy.lockdown_mode { "dialogs.blocked_launcher_lockdown" } else { "dialogs.blocked_launcher_body" };
        let heading = tf("dialogs.blocked_launcher_heading", &[("name", &name)]);
        let alert = alert::Alert {
            title: t("dialogs.alert_title"),
            icon: "dialog-warning",
            heading: &heading,
            body: t(why),
            confirm: "",
            cancel: None,
        };
        alert::tell(&app, parent.as_ref(), alert);
        return true;
    }
    let exec = malus_de_common::apps::parse_desktop_file_any(path)
        .map(|entry| entry.exec)
        .unwrap_or_default();
    let mut exec_preview: String = exec.chars().take(UNTRUSTED_EXEC_PREVIEW_CHARS).collect();
    if exec.chars().count() > UNTRUSTED_EXEC_PREVIEW_CHARS {
        exec_preview.push('…');
    }

    let target = path.to_path_buf();
    show_confirmation(
        &app,
        parent.as_ref(),
        &tf("dialogs.untrusted_launcher_heading", &[("name", &name)]),
        &tf("dialogs.untrusted_launcher_body", &[("exec", &exec_preview)]),
        t("dialogs.untrusted_launcher_confirm"),
        move || {
            if let Err(err) = mark_desktop_entry_trusted(&target) {
                // Se abre igual porque el usuario lo confirmó; la próxima vez volverá a preguntar.
                tracing::warn!("No se pudo marcar {target:?} como de confianza: {err}");
            }
            launch();
        },
        || {},
    );
    true
}

/// Presenta el cuadro de diálogo de sistema estilo macOS para Apagar, Reiniciar o Cerrar sesión,
/// con icono circular vectorial, cuenta regresiva de 60 segundos, casilla para reabrir ventanas
/// y botones redondeados en píldora.
pub fn show_power_dialog(
    app: &Application,
    parent: Option<&Window>,
    kind: PowerDialogKind,
    on_confirm: impl FnOnce(bool) + 'static,
    on_cancel: impl FnOnce() + 'static,
) {
    ensure_dialog_css_loaded();

    // Reemplazar cualquier diálogo de energía/sesión previo abierto para evitar cuentas duplicadas.
    ACTIVE_POWER_DIALOG.with(|slot| {
        if let Some(existing) = slot.borrow_mut().take().and_then(|w| w.upgrade()) {
            existing.close();
        }
    });

    let spanish = malus_de_common::is_spanish_locale();
    let dark = malus_de_common::config::is_dark_mode_active();
    let (heading_text, initial_body, reopen_text, cancel_text, confirm_text) =
        power_dialog_copy(kind, POWER_DIALOG_COUNTDOWN_SECS, spanish);

    let dialog = ApplicationWindow::builder()
        .application(app)
        .title(confirm_text)
        .css_classes(["malus-confirmation-window", "malus-power-window"])
        .modal(true)
        .decorated(false)
        .resizable(false)
        .build();
    if let Some(parent) = parent {
        dialog.set_transient_for(Some(parent));
    }

    ACTIVE_POWER_DIALOG.with(|slot| {
        *slot.borrow_mut() = Some(dialog.downgrade());
    });

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .css_classes(["malus-power-card"])
        .build();

    let icon_area = DrawingArea::builder()
        .content_width(64)
        .content_height(64)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Start)
        .css_classes(["malus-power-icon"])
        .build();
    icon_area.set_draw_func(move |_, cr, w, h| {
        draw_power_dialog_icon(cr, w as f64, h as f64, kind, dark);
    });

    let heading = Label::builder()
        .label(heading_text)
        .xalign(0.0)
        .wrap(true)
        .max_width_chars(34)
        .css_classes(["malus-power-heading"])
        .build();

    let body = Label::builder()
        .label(&initial_body)
        .xalign(0.0)
        .wrap(true)
        .max_width_chars(38)
        .css_classes(["malus-power-body"])
        .build();

    let reopen_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .hexpand(true)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Center)
        .css_classes(["malus-power-reopen-row"])
        .build();

    let reopen_switch = MacSwitch::builder()
        .active(load_reopen_windows_pref())
        .valign(gtk4::Align::Center)
        .halign(gtk4::Align::Start)
        .build();
    reopen_switch.connect_state_set(|_, active| {
        save_reopen_windows_pref(active);
        glib::Propagation::Proceed
    });

    let reopen_label = Label::builder()
        .label(reopen_text)
        .xalign(0.0)
        .hexpand(true)
        .valign(gtk4::Align::Center)
        .css_classes(["malus-power-reopen-label"])
        .build();

    {
        let label_click = GestureClick::new();
        label_click.set_button(1);
        let sw_click = reopen_switch.clone();
        label_click.connect_released(move |_, _, _, _| {
            let next = !sw_click.is_active();
            sw_click.set_active(next);
            save_reopen_windows_pref(next);
        });
        reopen_label.add_controller(label_click);
    }

    reopen_row.append(reopen_switch.widget());
    reopen_row.append(&reopen_label);

    let buttons = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .homogeneous(true)
        .hexpand(true)
        .css_classes(["malus-power-actions"])
        .build();

    let window_corner_radius = malus_de_common::config::DisplaysConfig::load().window_corner_radius;
    let cancel_button =
        create_power_squircle_button(cancel_text, false, dark, window_corner_radius);
    let confirm_button =
        create_power_squircle_button(confirm_text, true, dark, window_corner_radius);

    buttons.append(&cancel_button);
    buttons.append(&confirm_button);

    card.append(&icon_area);
    card.append(&heading);
    card.append(&body);
    card.append(&reopen_row);
    card.append(&buttons);
    dialog.set_child(Some(&card));

    let finished = Rc::new(Cell::new(false));
    let on_confirm = Rc::new(RefCell::new(Some(on_confirm)));
    let on_cancel = Rc::new(RefCell::new(Some(on_cancel)));

    let trigger_confirm: Rc<dyn Fn()> = {
        let finished = finished.clone();
        let on_confirm = on_confirm.clone();
        let on_cancel = on_cancel.clone();
        let reopen_switch = reopen_switch.clone();
        let dialog_weak = dialog.downgrade();
        Rc::new(move || {
            if finished.replace(true) {
                return;
            }
            on_cancel.borrow_mut().take();
            let reopen = reopen_switch.is_active();
            save_reopen_windows_pref(reopen);
            if let Some(callback) = on_confirm.borrow_mut().take() {
                callback(reopen);
            }
            if let Some(win) = dialog_weak.upgrade() {
                win.close();
            }
        })
    };

    dialog.connect_close_request({
        let finished = finished.clone();
        let on_confirm = on_confirm.clone();
        let on_cancel = on_cancel.clone();
        move |win| {
            ACTIVE_POWER_DIALOG.with(|slot| {
                let mut guard = slot.borrow_mut();
                if guard
                    .as_ref()
                    .and_then(|w| w.upgrade())
                    .is_some_and(|w| w == *win)
                {
                    *guard = None;
                }
            });
            if !finished.replace(true) {
                on_confirm.borrow_mut().take();
                if let Some(callback) = on_cancel.borrow_mut().take() {
                    callback();
                }
            }
            glib::Propagation::Proceed
        }
    });

    {
        let dialog_on_cancel = dialog.clone();
        cancel_button.connect_clicked(move |_| dialog_on_cancel.close());
    }

    {
        let trigger = trigger_confirm.clone();
        confirm_button.connect_clicked(move |_| trigger());
    }

    // Esc cancela; Intro confirma, salvo con el foco en «Cancelar».
    malus_de_ui::modal::keys(&dialog, Some(&confirm_button));

    // Cuenta regresiva automática de 60 segundos (idéntica a macOS)
    let remaining = Cell::new(POWER_DIALOG_COUNTDOWN_SECS);
    let finished_timer = finished.clone();
    let body_weak = body.downgrade();
    let trigger_timer = trigger_confirm.clone();
    glib::timeout_add_seconds_local(1, move || {
        if finished_timer.get() {
            return glib::ControlFlow::Break;
        }
        let next = remaining.get().saturating_sub(1);
        remaining.set(next);
        if next == 0 {
            trigger_timer();
            return glib::ControlFlow::Break;
        }
        if let Some(lbl) = body_weak.upgrade() {
            let (_, updated_body, _, _, _) = power_dialog_copy(kind, next, spanish);
            lbl.set_label(&updated_body);
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });

    dialog.present();
    reopen_switch.widget().grab_focus();
}

/// Presenta un diálogo compacto estilo macOS tras un cierre inesperado, con botón directo
/// para enviar el reporte a `malus-de@chano.dev` y detalles técnicos desplegables opcionales.
pub fn show_crash_report_dialog(
    app: &Application,
    report_path: PathBuf,
    report_text: String,
    _extra_archived_count: usize,
) {
    ensure_dialog_css_loaded();

    let component = extract_report_field(&report_text, "Componente:")
        .or_else(|| extract_report_field(&report_text, "Component:"))
        .unwrap_or_else(|| "Malus DE".to_string());
    let summary = extract_report_summary(&report_text);

    let dialog = ApplicationWindow::builder()
        .application(app)
        .title(t("crash_reporter.window_title"))
        .css_classes(["malus-confirmation-window", "malus-crash-window"])
        .decorated(false)
        .resizable(false)
        .build();

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(14)
        .css_classes(["malus-confirmation-card", "malus-crash-card"])
        .build();

    let heading = Label::builder()
        .label(tf("crash_reporter.heading", &[("component", &component)]))
        .xalign(0.0)
        .wrap(true)
        .css_classes(["malus-confirmation-heading"])
        .build();

    let body = Label::builder()
        .label(t("crash_reporter.body"))
        .xalign(0.0)
        .wrap(true)
        .css_classes(["malus-confirmation-body"])
        .build();

    let text_view = TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(WrapMode::WordChar)
        .css_classes(["malus-crash-text"])
        .build();
    text_view.buffer().set_text(&report_text);

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Automatic)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .css_classes(["malus-crash-scroll"])
        .child(&text_view)
        .build();

    let details_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .build();
    let (save_pill, save_btn) = dialog_button(t("crash_reporter.save_txt"), Pill::Soft);
    save_pill.set_halign(gtk4::Align::Start);
    let scroll_card = malus_de_ui::surface::card(&scroll, malus_de_ui::tokens::radius::FIELD, 0.05, 0.14);
    scroll_card.set_margin_top(8);
    details_box.append(&scroll_card);
    details_box.append(&save_pill);

    let details_expander = Expander::builder()
        .label(t("crash_reporter.view_details"))
        .expanded(false)
        .css_classes(["malus-crash-expander"])
        .child(&details_box)
        .build();

    let status_label = Label::builder()
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .css_classes(["malus-crash-status"])
        .build();

    let buttons = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(gtk4::Align::End)
        .build();

    let (close_pill, close_btn) = dialog_button(t("common.close"), Pill::Soft);
    let (send_pill, send_btn) = dialog_button(t("crash_reporter.send_report"), Pill::Accent);

    buttons.append(&close_pill);
    buttons.append(&send_pill);

    card.append(&heading);
    card.append(&body);
    card.append(&details_expander);
    card.append(&status_label);
    card.append(&buttons);
    dialog.set_child(Some(&card));

    let dialog_close = dialog.clone();
    close_btn.connect_clicked(move |_| dialog_close.close());

    let report_for_save = report_text.clone();
    let default_name = report_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("malus-crash-report.txt")
        .to_string();
    let dialog_for_save = dialog.clone();
    let status_for_save = status_label.clone();
    save_btn.connect_clicked(move |_| {
        let request = malus_de_common::file_chooser::ChooserRequest::save(
            t("crash_reporter.save_dialog_title"),
            default_name.clone(),
        )
        .folder(default_export_folder());
        let text_to_write = report_for_save.clone();
        let status_done = status_for_save.clone();
        let parent = dialog_for_save.clone().upcast::<gtk4::Window>();
        malus_de_ui::file_chooser::choose(Some(&parent), request, move |paths| {
            if let Some(dest_path) = paths.into_iter().next() {
                status_done.set_visible(true);
                match std::fs::write(&dest_path, text_to_write.as_bytes()) {
                    Ok(()) => status_done.set_text(&tf(
                        "crash_reporter.saved_to",
                        &[("path", &dest_path.display().to_string())],
                    )),
                    Err(err) => status_done.set_text(&tf(
                        "crash_reporter.save_failed",
                        &[("err", &err.to_string())],
                    )),
                }
            }
        });
    });

    let report_for_send = report_text;
    let path_for_send = report_path;
    let component_for_send = component;
    let summary_for_send = summary;
    let status_for_send = status_label;
    let send_btn_self = send_btn.clone();
    let expander_on_error = details_expander;
    send_btn.connect_clicked(move |_| {
        send_btn_self.set_sensitive(false);
        send_btn_self.set_label(t("crash_reporter.sending_button"));
        status_for_send.set_visible(true);
        status_for_send.set_text(t("crash_reporter.sending_status"));

        let endpoint = malus_de_common::crash::crash_report_endpoint();
        let component_bg = component_for_send.clone();
        let summary_bg = summary_for_send.clone();
        let path_bg = path_for_send.clone();
        let report_bg = report_for_send.clone();

        let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
        std::thread::spawn(move || {
            let result = malus_de_common::crash::send_report_via_endpoint(
                &endpoint,
                &component_bg,
                &summary_bg,
                &path_bg,
                &report_bg,
            );
            let _ = tx.send(result);
        });

        let btn_ui = send_btn_self.clone();
        let status_ui = status_for_send.clone();
        let exp_ui = expander_on_error.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            match rx.try_recv() {
                Ok(Ok(ok_msg)) => {
                    btn_ui.set_label(t("crash_reporter.sent_button"));
                    btn_ui.set_sensitive(false);
                    status_ui.set_text(&format!("✓ {ok_msg}"));
                    glib::ControlFlow::Break
                }
                Ok(Err(err_msg)) => {
                    btn_ui.set_label(t("crash_reporter.retry_button"));
                    btn_ui.set_sensitive(true);
                    exp_ui.set_expanded(true);
                    status_ui.set_text(&tf(
                        "crash_reporter.send_failed_detail",
                        &[("err", &err_msg)],
                    ));
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    btn_ui.set_label(t("crash_reporter.retry_button"));
                    btn_ui.set_sensitive(true);
                    exp_ui.set_expanded(true);
                    status_ui.set_text(t("crash_reporter.send_failed_generic"));
                    glib::ControlFlow::Break
                }
            }
        });
    });

    // Esc cierra; Intro pulsa el botón con el foco.
    malus_de_ui::modal::keys(&dialog, None);
    dialog.present();
    send_btn.grab_focus();
}

fn default_export_folder() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    for candidate in ["Escritorio", "Desktop", "Descargas", "Downloads"] {
        let p = home.join(candidate);
        if p.is_dir() {
            return Some(p);
        }
    }
    Some(home)
}

fn extract_report_field(report: &str, prefix: &str) -> Option<String> {
    for line in report.lines() {
        if let Some(rest) = line.strip_prefix(prefix) {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_report_summary(report: &str) -> String {
    let mut after_marker = false;
    for line in report.lines() {
        if line.contains("--- MENSAJE DEL ERROR ---") || line.contains("--- ERROR MESSAGE ---") {
            after_marker = true;
            continue;
        }
        if after_marker {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                return trimmed.chars().take(160).collect();
            }
        }
    }
    extract_report_field(report, "Ubicación:")
        .or_else(|| extract_report_field(report, "Location:"))
        .or_else(|| extract_report_field(report, "Señal / Código:"))
        .or_else(|| extract_report_field(report, "Signal / Code:"))
        .unwrap_or_else(|| t("crash_reporter.unexpected_quit").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_report_field_and_summary_parse_dump_text() {
        let dump = "\
Componente:  malus-de-compositor\n\
Ubicación:   state.rs:10:5\n\
\n\
--- MENSAJE DEL ERROR ---\n\
assertion failed: something went wrong\n";
        assert_eq!(
            extract_report_field(dump, "Componente:"),
            Some("malus-de-compositor".to_string())
        );
        assert_eq!(
            extract_report_summary(dump),
            "assertion failed: something went wrong"
        );
    }

    #[test]
    fn crash_window_and_card_have_solid_background_in_css() {
        let win_block = CONFIRMATION_CSS
            .split("window.malus-crash-window.background {")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir regla para window.malus-crash-window");
        assert!(win_block.contains("background-color: @window_bg_color;"));
        assert!(!win_block.contains("transparent"));
        assert!(!win_block.contains("alpha("));

        let card_block = CONFIRMATION_CSS
            .split(".malus-crash-card {")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir regla para .malus-crash-card");
        assert!(card_block.contains("background-color: @window_bg_color;"));
        assert!(!card_block.contains("transparent"));
        assert!(!card_block.contains("alpha("));
    }

    #[test]
    fn power_dialog_copy_matches_spanish_and_english_countdown_variants() {
        let (h_off, b_off, reopen, cancel, confirm) =
            power_dialog_copy(PowerDialogKind::Shutdown, 54, true);
        assert_eq!(h_off, "¿Quieres apagar la computadora?");
        assert_eq!(
            b_off,
            "Si no haces nada, la computadora se apagará automáticamente dentro de 54 segundos."
        );
        assert_eq!(reopen, "Volver a abrir ventanas al iniciar la sesión");
        assert_eq!(cancel, "Cancelar");
        assert_eq!(confirm, "Apagar");

        let (h_out, b_out_1, _, _, confirm_out) =
            power_dialog_copy(PowerDialogKind::Logout, 1, true);
        assert_eq!(
            h_out,
            "¿Quieres salir de todas las aplicaciones y cerrar la sesión?"
        );
        assert_eq!(
            b_out_1,
            "Si no haces nada, la sesión se cerrará automáticamente dentro de 1 segundo."
        );
        assert_eq!(confirm_out, "Cerrar sesión");

        let (h_res, b_res, _, _, confirm_res) =
            power_dialog_copy(PowerDialogKind::Restart, 55, true);
        assert_eq!(h_res, "¿Quieres reiniciar la computadora?");
        assert_eq!(
            b_res,
            "Si no haces nada, la computadora se reiniciará automáticamente dentro de 55 segundos."
        );
        assert_eq!(confirm_res, "Reiniciar");

        let (_, b_en, _, _, confirm_en) = power_dialog_copy(PowerDialogKind::Restart, 1, false);
        assert!(b_en.ends_with("1 second."));
        assert_eq!(confirm_en, "Restart");
    }

    #[test]
    fn concentric_power_button_radius_matches_window_squircle_and_clamps() {
        // Ventana por defecto (32 px) con padding 20 px -> radio concéntrico exacto de 12 px
        assert!((concentric_power_button_radius(32.0, 20.0, 28.0) - 12.0).abs() < 1e-6);
        // Radio de ventana grande se acota a la mitad de la altura del botón (14 px)
        assert!((concentric_power_button_radius(40.0, 20.0, 28.0) - 14.0).abs() < 1e-6);
        // Radio de ventana pequeño mantiene mínimo legible de 6 px
        assert!((concentric_power_button_radius(22.0, 20.0, 28.0) - 6.0).abs() < 1e-6);
    }
}
