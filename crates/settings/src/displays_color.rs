//! Perfil de color de una pantalla: el menú, la hoja «Personalizar» y el asistente de calibración.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gio, glib, Align, ApplicationWindow, Box as GtkBox, DrawingArea, Label, Orientation};
use malus_de_common::config::{DisplayOutputConfig, DisplaysConfig};
use malus_de_common::edid::Edid;
use malus_de_common::i18n::{t, tf};
use malus_de_common::icc::{self, Curve, Profile};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_common::night_shift::white_point;
use malus_de_ui::select::{Select, SelectAction};
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{button, list, range};

use crate::displays_pane::friendly_display_name;
use crate::sharing_sheets::{heading, list_row, note, rows, title, ListCard, ListOptions, Sheet};
use crate::users_sheets::field_row;

/// Cambia el perfil de `connector` y lo aplica.
fn set_profile(connector: &str, id: Option<&str>) {
    let mut cfg = DisplaysConfig::load();
    if let Some(output) = cfg.outputs.iter_mut().find(|o| o.connector == connector) {
        output.color_profile = id.map(str::to_string);
        let _ = cfg.save();
        let _ = IpcClient::send_command(IpcMessage::ReloadDisplayBrightness);
    }
}

fn current(connector: &str) -> Option<String> {
    DisplaysConfig::load().outputs.into_iter().find(|o| o.connector == connector)?.color_profile
}

/// Una opción de la lista: `None` es el color del monitor, sin corregir.
#[derive(Clone)]
struct Choice {
    id: Option<String>,
    name: String,
    own: bool,
}

/// Los de esta pantalla (el suyo y los que se hayan creado o añadido) y todos los demás.
fn choices(own_name: &str) -> (Vec<Choice>, Vec<Choice>) {
    let choice = |p: Profile| Choice { own: icc::is_own(&p), id: Some(p.id), name: p.name };
    let (mine, installed): (Vec<_>, Vec<_>) = icc::installed().into_iter().map(choice).partition(|c| c.own);
    let mut here = vec![Choice { id: None, name: own_name.to_string(), own: false }];
    here.extend(mine);
    let mut others: Vec<Choice> = Profile::standards().into_iter().map(choice).collect();
    others.extend(installed);
    (here, others)
}

/// Selector de la fila «Perfil de color». `reload` lo pone al día con la pantalla elegida.
pub(crate) struct Picker {
    pub select: Rc<Select>,
    window: ApplicationWindow,
    connector: Rc<RefCell<String>>,
    shown: Rc<RefCell<Vec<Choice>>>,
}

impl Picker {
    pub(crate) fn new(window: &ApplicationWindow) -> Rc<Self> {
        let select = Select::new(&[], 0);
        let me = Rc::new(Self { select, window: window.clone(), connector: Rc::default(), shown: Rc::default() });
        let (connector, shown) = (me.connector.clone(), me.shown.clone());
        me.select.connect_changed(move |i| {
            if let Some(choice) = shown.borrow().get(i as usize) {
                set_profile(&connector.borrow(), choice.id.as_deref());
            }
        });
        me
    }

    pub(crate) fn reload(self: &Rc<Self>, output: &DisplayOutputConfig) {
        *self.connector.borrow_mut() = output.connector.clone();
        let (mut all, others) = choices(&friendly_display_name(output));
        all.extend(others);
        let selected = all.iter().position(|c| c.id == output.color_profile).unwrap_or(0);
        self.select.set_items(all.iter().map(|c| c.name.clone()).collect(), selected as u32);
        *self.shown.borrow_mut() = all;
        let (me, output) = (Rc::downgrade(self), output.clone());
        self.select.set_actions(vec![SelectAction {
            label: t("settings_displays.color_customize").to_string(),
            enabled: true,
            on_activate: Rc::new(move || {
                if let Some(me) = me.upgrade() {
                    show_profiles(&me.window, &output, {
                        let (me, output) = (me.clone(), output.clone());
                        Rc::new(move || me.reload(&DisplayOutputConfig { color_profile: current(&output.connector), ..output.clone() }))
                    });
                }
            }),
        }]);
    }
}

// ---------------------------------------------------------------- «Personalizar»

/// La hoja con los perfiles en dos listas; la barra de la primera crea y borra los propios.
fn show_profiles(window: &ApplicationWindow, output: &DisplayOutputConfig, done: Rc<dyn Fn()>) {
    let sheet = Sheet::new(window, t("settings_displays.color_profile"), 460);
    let options = |height, bar| ListOptions { header: None, min_height: height, accent: false, selectable: true, bar };
    let (here, others) = (ListCard::scrolling(options(116, Some(false))), ListCard::scrolling(options(170, None)));
    sheet.body.append(&heading(t("settings_displays.color_for_display")));
    sheet.body.append(&here.root);
    sheet.body.append(&heading(t("settings_displays.color_others")));
    sheet.body.append(&others.root);

    let connector = output.connector.clone();
    let shown: Rc<RefCell<(Vec<Choice>, Vec<Choice>)>> = Rc::default();
    let filling = Rc::new(Cell::new(false));
    let (list_here, list_others, remove) = (here.list.clone(), others.list.clone(), here.remove.clone());
    let (here, others) = (Rc::new(here), Rc::new(others));
    let fill: Rc<dyn Fn()> = {
        let (shown, filling, connector, name) = (shown.clone(), filling.clone(), connector.clone(), friendly_display_name(output));
        let (here, others) = (here.clone(), others.clone());
        Rc::new(move || {
            filling.set(true);
            let (mine, rest) = choices(&name);
            let chosen = current(&connector);
            for (card, choices) in [(&here, &mine), (&others, &rest)] {
                card.set_rows(choices.iter().map(|c| list_row(None, &c.name, 24)).collect());
                let at = choices.iter().position(|c| c.id == chosen);
                card.list.select_row(at.and_then(|i| card.list.row_at_index(i as i32)).as_ref());
            }
            here.remove.set_sensitive(mine.iter().any(|c| c.own && c.id == chosen));
            *shown.borrow_mut() = (mine, rest);
            filling.set(false);
        })
    };
    fill();

    for (list, other, first) in [(&list_here, &list_others, true), (&list_others, &list_here, false)] {
        let (shown, filling, other, connector, remove, done) = (shown.clone(), filling.clone(), other.clone(), connector.clone(), remove.clone(), done.clone());
        list.connect_row_selected(move |_, row| {
            let Some(row) = row.filter(|_| !filling.get()) else { return };
            let picked = {
                let shown = shown.borrow();
                let choices = if first { &shown.0 } else { &shown.1 };
                choices.get(row.index() as usize).cloned()
            };
            let Some(picked) = picked else { return };
            filling.set(true);
            other.unselect_all();
            filling.set(false);
            remove.set_sensitive(picked.own);
            set_profile(&connector, picked.id.as_deref());
            done();
        });
    }
    {
        let (window, output, fill, done) = (window.clone(), output.clone(), fill.clone(), done.clone());
        here.add.set_tooltip_text(Some(t("settings_displays.color_calibrate")));
        here.add.connect_clicked(move |_| {
            let (fill, done) = (fill.clone(), done.clone());
            show_calibration(&window, &output, Rc::new(move || {
                fill();
                done();
            }));
        });
    }
    {
        let (window, connector, fill, done) = (window.clone(), connector.clone(), fill.clone(), done.clone());
        here.remove.connect_clicked(move |_| {
            let Some(id) = current(&connector).filter(|id| Path::new(id).starts_with(icc::user_dir())) else { return };
            let name = Profile::load(&id).map(|p| p.name).unwrap_or_default();
            let (connector, fill, done) = (connector.clone(), fill.clone(), done.clone());
            crate::mac_dialogs::show_mac_confirm(
                &window,
                &tf("settings_displays.color_remove_title", &[("name", &name)]),
                t("settings_displays.color_remove_body"),
                t("settings_displays.color_remove"),
                Pill::Destructive,
                move || {
                    if let Err(err) = gio::File::for_path(&id).trash(gio::Cancellable::NONE) {
                        tracing::warn!("No se pudo mover el perfil a la papelera: {err}");
                        return;
                    }
                    set_profile(&connector, None);
                    fill();
                    done();
                },
            );
        });
    }
    {
        let import = sheet.left_button(t("settings_displays.color_import"));
        let (window, dialog) = (window.clone(), sheet.dialog.clone());
        import.connect_clicked(move |_| {
            let (window, connector, fill, done) = (window.clone(), connector.clone(), fill.clone(), done.clone());
            pick_file(&dialog, move |path| match import_profile(&path) {
                Ok(id) => {
                    set_profile(&connector, Some(&id));
                    fill();
                    done();
                }
                Err(text) => crate::mac_dialogs::show_mac_alert(&window, t("settings_displays.color_import_failed"), text),
            });
        });
    }
    sheet.help(t("settings_displays.color_help"));
    sheet.closing_button(t("settings_displays.done_btn"), Pill::Accent);
    sheet.present();
}

fn pick_file(parent: &gtk4::Window, done: impl Fn(PathBuf) + 'static) {
    let filter = gtk4::FileFilter::new();
    filter.set_name(Some(t("settings_displays.color_files")));
    filter.add_suffix("icc");
    filter.add_suffix("icm");
    let filters = gio::ListStore::new::<gtk4::FileFilter>();
    filters.append(&filter);
    let dialog = gtk4::FileDialog::builder().title(t("settings_displays.color_import")).filters(&filters).build();
    dialog.open(Some(parent), gio::Cancellable::NONE, move |picked| {
        if let Some(path) = picked.ok().and_then(|file| file.path()) {
            done(path);
        }
    });
}

/// Copia un archivo ICC a la carpeta del usuario, si es de una pantalla.
fn import_profile(path: &Path) -> Result<String, &'static str> {
    let profile = Profile::read(path).ok_or_else(|| t("settings_displays.color_not_a_display"))?;
    let dir = icc::user_dir();
    if path.starts_with(&dir) {
        return Ok(profile.id);
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("perfil").to_string();
    let copied = std::fs::create_dir_all(&dir).and_then(|()| {
        let target = (1..1000)
            .map(|n| dir.join(if n == 1 { format!("{stem}.icc") } else { format!("{stem} {n}.icc") }))
            .find(|p| !p.exists())
            .ok_or(std::io::ErrorKind::AlreadyExists)?;
        std::fs::copy(path, &target)?;
        Ok(target)
    });
    match copied {
        Ok(target) => Ok(target.to_string_lossy().into_owned()),
        Err(err) => {
            tracing::warn!("No se pudo copiar el perfil: {err}");
            Err(t("settings_displays.color_copy_failed"))
        }
    }
}

// ---------------------------------------------------------------- calibración

/// La curva a la que se lleva el monitor: la de casi todo lo que se ve en pantalla.
const TARGET_GAMMA: f64 = 2.2;
const NATIVE_WHITE: f64 = 6500.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Measured {
    /// Curva que tiene el monitor de fábrica.
    gamma: f64,
    /// Temperatura del blanco; `None` deja el suyo.
    white: Option<f64>,
    /// Usar los colores que declara el monitor.
    colours: bool,
}

/// El perfil que corrige lo medido.
fn profile_from(measured: Measured, name: &str, edid: Option<&Edid>) -> Profile {
    let gains = measured.white.map_or([1.0; 3], |kelvin| white_point(kelvin.round() as u32));
    let calibration = std::array::from_fn(|channel| {
        (0..256)
            .map(|i| {
                let value = (f64::from(i) / 255.0).powf(TARGET_GAMMA / measured.gamma) * gains[channel];
                (value * 65_535.0).round() as u16
            })
            .collect()
    });
    let colorants = edid
        .filter(|_| measured.colours)
        .and_then(|e| e.chromaticity)
        .and_then(|[red, green, blue, white]| icc::colorants([red, green, blue], white));
    Profile {
        id: String::new(),
        name: name.to_string(),
        colorants,
        curves: std::array::from_fn(|_| Curve::Gamma(TARGET_GAMMA)),
        calibration: Some(calibration),
    }
}

/// Lo que se ve mientras se calibra: un archivo que desaparece al apagar, con un nombre distinto
/// cada vez para que el compositor lo vuelva a leer.
struct Draft {
    connector: String,
    before: Option<String>,
    file: RefCell<Option<PathBuf>>,
    count: Cell<u32>,
    pending: RefCell<Option<glib::SourceId>>,
}

impl Draft {
    fn show(self: &Rc<Self>, profile: Profile) {
        if let Some(old) = self.pending.take() {
            old.remove();
        }
        let me = self.clone();
        *self.pending.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(60), move || {
            me.pending.take();
            me.write(&profile);
        }));
    }

    fn write(&self, profile: &Profile) {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        self.count.set(self.count.get() + 1);
        let path = dir.join(format!("malus-calibracion-{}-{}.icc", std::process::id(), self.count.get()));
        if std::fs::write(&path, profile.to_bytes()).is_ok() {
            set_profile(&self.connector, path.to_str());
            self.forget_file();
            *self.file.borrow_mut() = Some(path);
        }
    }

    fn forget_file(&self) {
        if let Some(old) = self.file.take() {
            let _ = std::fs::remove_file(old);
        }
    }

    /// Deja la pantalla con `id`.
    fn end(&self, id: Option<&str>) {
        if let Some(old) = self.pending.take() {
            old.remove();
        }
        set_profile(&self.connector, id);
        self.forget_file();
    }
}

const STEPS: [&str; 5] = [
    "settings_displays.cal_intro",
    "settings_displays.cal_gamma",
    "settings_displays.cal_white",
    "settings_displays.cal_name",
    "settings_displays.cal_end",
];

/// El asistente: respuesta del monitor, punto blanco y nombre. Todo se ve en la pantalla al momento.
fn show_calibration(window: &ApplicationWindow, output: &DisplayOutputConfig, done: Rc<dyn Fn()>) {
    let sidebar = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).margin_top(24).margin_start(16).margin_end(12).build();
    let steps: Vec<(DrawingArea, Label)> = STEPS
        .iter()
        .map(|name| {
            let row = GtkBox::builder().spacing(8).build();
            let dot = DrawingArea::builder().content_width(7).content_height(7).valign(Align::Center).build();
            dot.set_draw_func(|area, cr, w, h| {
                cr.arc(f64::from(w) / 2.0, f64::from(h) / 2.0, 3.0, 0.0, std::f64::consts::TAU);
                malus_de_ui::shape::fill(cr, malus_de_ui::paint::foreground(area));
            });
            let label = Label::builder().label(t(name)).xalign(0.0).wrap(true).css_classes(["mui-row-title"]).build();
            row.append(&dot);
            row.append(&label);
            sidebar.append(&row);
            (dot, label)
        })
        .collect();
    let sheet = Sheet::new(window, t("settings_displays.color_calibrate"), 640).with_sidebar(&sidebar, 180, 400);
    let edid = Edid::of_connector(&output.connector);
    let has_colours = edid.as_ref().is_some_and(|e| e.chromaticity.is_some());
    let first = Measured { gamma: edid.as_ref().and_then(|e| e.gamma).unwrap_or(TARGET_GAMMA).clamp(1.6, 2.8), white: None, colours: has_colours };
    let measured = Rc::new(Cell::new(first));
    let draft = Rc::new(Draft {
        connector: output.connector.clone(),
        before: output.color_profile.clone(),
        file: RefCell::default(),
        count: Cell::new(0),
        pending: RefCell::default(),
    });
    let finished = Rc::new(Cell::new(false));

    let pages = gtk4::Stack::builder().vexpand(true).hhomogeneous(true).vhomogeneous(true).build();
    let page = |index: usize, about: &str| {
        let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).build();
        column.append(&title(t(STEPS[index])));
        column.append(&note(about));
        pages.add_named(&column, Some(&index.to_string()));
        column
    };
    page(0, t("settings_displays.cal_intro_about"));

    // 1. La respuesta del monitor.
    let gamma_page = page(1, t("settings_displays.cal_gamma_about"));
    let pattern = pattern(measured.clone());
    gamma_page.append(&pattern);
    let gamma = range::new(1.6, 2.8, 0.02);
    gamma.set_value(first.gamma);
    gamma_page.append(&gamma);
    {
        let (measured, pattern) = (measured.clone(), pattern.clone());
        gamma.connect_value_changed(move |s| {
            measured.set(Measured { gamma: s.value(), ..measured.get() });
            pattern.queue_draw();
        });
    }

    let preview: Rc<dyn Fn()> = {
        let (measured, draft, edid) = (measured.clone(), draft.clone(), edid.clone());
        Rc::new(move || draft.show(profile_from(measured.get(), "", edid.as_ref())))
    };

    // 2. El punto blanco.
    let white_page = page(2, t("settings_displays.cal_white_about"));
    let native = MacSwitch::new(true);
    let kelvin = range::new(5000.0, 9300.0, 100.0);
    kelvin.set_value(NATIVE_WHITE);
    kelvin.set_sensitive(false);
    let value = Label::builder().css_classes(["mui-row-value"]).xalign(0.5).build();
    white_page.append(&rows(&[list::row(t("settings_displays.cal_white_native"), None, native.widget())]));
    let ends = GtkBox::builder().build();
    for (text, start) in [("settings_displays.cal_white_warm", true), ("settings_displays.cal_white_cold", false)] {
        ends.append(&Label::builder().label(t(text)).css_classes(["res-pct-label"]).hexpand(start).xalign(0.0).build());
    }
    white_page.append(&kelvin);
    white_page.append(&ends);
    white_page.append(&value);
    white_page.append(&swatches());
    let white_changed: Rc<dyn Fn(Option<f64>)> = {
        let (measured, preview, value) = (measured.clone(), preview.clone(), value.clone());
        Rc::new(move |white| {
            measured.set(Measured { white, ..measured.get() });
            value.set_label(&white.map_or_else(|| t("settings_displays.cal_white_own").to_string(), |k| format!("{k:.0} K")));
            preview();
        })
    };
    value.set_label(t("settings_displays.cal_white_own"));
    {
        let (changed, kelvin) = (white_changed.clone(), kelvin.clone());
        native.connect_state_set(move |_, on| {
            kelvin.set_sensitive(!on);
            changed((!on).then(|| kelvin.value()));
            glib::Propagation::Proceed
        });
    }
    kelvin.connect_value_changed(move |s| white_changed(Some(s.value())));

    // 3. El nombre.
    let name_page = page(3, t("settings_displays.cal_name_about"));
    let default_name = tf("settings_displays.cal_name_default", &[("name", &friendly_display_name(output))]);
    let (name_row, name) = field_row(t("settings_displays.cal_name_field"), "", &default_name, false);
    let colours = MacSwitch::new(has_colours);
    let mut fields = vec![name_row];
    if has_colours {
        fields.push(list::row(t("settings_displays.cal_colours"), Some(t("settings_displays.cal_colours_about")), colours.widget()));
        let (measured, preview) = (measured.clone(), preview.clone());
        colours.connect_state_set(move |_, on| {
            measured.set(Measured { colours: on, ..measured.get() });
            preview();
            glib::Propagation::Proceed
        });
    }
    name_page.append(&rows(&fields));

    // 4. El final.
    let end_page = page(4, t("settings_displays.cal_end_about"));
    let summary = GtkBox::builder().orientation(Orientation::Vertical).build();
    end_page.append(&summary);

    sheet.body.append(&pages);
    let cancel = sheet.button(t("common.cancel"), Pill::Soft);
    let back = sheet.button(t("settings_displays.cal_back"), Pill::Soft);
    let next = sheet.button(t("settings_displays.cal_next"), Pill::Accent);
    let at = Rc::new(Cell::new(0usize));
    let go: Rc<dyn Fn(usize)> = {
        let (at, pages, back, next, cancel, draft, preview, measured, name, summary) =
            (at.clone(), pages.clone(), back.clone(), next.clone(), cancel.clone(), draft.clone(), preview.clone(), measured.clone(), name.clone(), summary.clone());
        Rc::new(move |step| {
            at.set(step);
            pages.set_visible_child_name(&step.to_string());
            for (i, (dot, label)) in steps.iter().enumerate() {
                dot.set_opacity(if i == step { 1.0 } else { 0.25 });
                label.set_opacity(if i == step { 1.0 } else { 0.55 });
            }
            back.set_sensitive(step > 0 && step < 4);
            cancel.set_visible(step < 4);
            back.set_visible(step < 4);
            button::set_text(&next, t(if step == 4 { "settings_displays.done_btn" } else { "settings_displays.cal_next" }));
            match step {
                // Para medir la respuesta del monitor no puede haber ninguna corrección puesta.
                0 | 1 => draft.end(None),
                2 => preview(),
                4 => {
                    while let Some(old) = summary.first_child() {
                        summary.remove(&old);
                    }
                    let m = measured.get();
                    let white = m.white.map_or_else(|| t("settings_displays.cal_white_own").to_string(), |k| format!("{k:.0} K"));
                    summary.append(&rows(&[
                        list::value_row(t("settings_displays.cal_name_field"), name.text().trim()).0,
                        list::value_row(t("settings_displays.cal_gamma"), &format!("{:.2} → {TARGET_GAMMA:.1}", m.gamma)).0,
                        list::value_row(t("settings_displays.cal_white"), &white).0,
                    ]));
                }
                _ => {}
            }
        })
    };
    go(0);
    {
        let (at, go) = (at.clone(), go.clone());
        back.connect_clicked(move |_| go(at.get().saturating_sub(1)));
    }
    {
        let (dialog, window, draft, finished, name) = (sheet.dialog.clone(), window.clone(), draft.clone(), finished.clone(), name.clone());
        next.connect_clicked(move |_| match at.get() {
            3 => {
                let text = name.text();
                let text = if text.trim().is_empty() { default_name.as_str() } else { text.trim() };
                match icc::save_new(&profile_from(measured.get(), text, edid.as_ref())) {
                    Ok(id) => {
                        finished.set(true);
                        draft.end(Some(&id));
                        done();
                        go(4);
                    }
                    Err(err) => {
                        tracing::warn!("No se pudo guardar el perfil: {err}");
                        crate::mac_dialogs::show_mac_alert(&window, t("settings_displays.color_copy_failed"), "");
                    }
                }
            }
            4 => crate::close_attached_modal(&dialog),
            step => go(step + 1),
        });
    }
    {
        let dialog = sheet.dialog.clone();
        cancel.connect_clicked(move |_| crate::close_attached_modal(&dialog));
    }
    // Cierre como cierre, si no se terminó vuelve el perfil de antes.
    sheet.dialog.connect_destroy(move |_| {
        if !finished.get() {
            draft.end(draft.before.as_deref());
        }
    });
    sheet.present();
}

/// Mitad rayas blancas y negras de un píxel, que de lejos dan la mitad de la luz del blanco; mitad,
/// el gris que debería dar esa misma luz con la curva elegida. Se igualan cuando la curva es la suya.
fn pattern(measured: Rc<Cell<Measured>>) -> DrawingArea {
    let area = DrawingArea::builder().content_height(130).hexpand(true).build();
    area.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, 14.0);
        cr.clip();
        cr.set_source_rgb(0.0, 0.0, 0.0);
        let _ = cr.paint();
        // Las rayas tienen que caer justo en los píxeles: a medias darían grises que no son.
        let scale = area.native().and_then(|n| n.surface()).map_or(1.0, |s| s.scale());
        let top = area
            .native()
            .and_then(|n| area.compute_point(&n, &gtk4::graphene::Point::new(0.0, 0.0)).map(|p| f64::from(p.y()) + n.surface_transform().1))
            .unwrap_or(0.0);
        let first = (top * scale).ceil() as i64;
        let last = ((top + h) * scale).floor() as i64;
        cr.set_antialias(gtk4::cairo::Antialias::None);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        for row in (first..last).filter(|r| r % 2 == 0) {
            cr.rectangle(0.0, row as f64 / scale - top, w, 1.0 / scale);
        }
        let _ = cr.fill();
        let grey = 0.5f64.powf(1.0 / measured.get().gamma);
        cr.set_source_rgb(grey, grey, grey);
        cr.set_antialias(gtk4::cairo::Antialias::Default);
        malus_de_ui::shape::squircle(cr, w * 0.3, h * 0.2, w * 0.4, h * 0.6, 14.0);
        let _ = cr.fill();
    });
    area
}

/// Unos grises y blancos donde se nota el tono.
fn swatches() -> gtk4::Overlay {
    let area = DrawingArea::builder().content_height(54).hexpand(true).build();
    area.set_draw_func(|_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        for (i, grey) in [1.0, 0.85, 0.7, 0.55, 0.4, 0.25, 0.1].into_iter().enumerate() {
            cr.set_source_rgb(grey, grey, grey);
            cr.rectangle((w / 7.0 * i as f64).floor(), 0.0, (w / 7.0).ceil(), h);
            let _ = cr.fill();
        }
    });
    let card = surface::section_card(&area, 12.0);
    card.set_valign(Align::Start);
    card
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(profile: &Profile, channel: usize, at: usize) -> f64 {
        f64::from(profile.calibration.as_ref().unwrap()[channel][at]) / 65_535.0
    }

    #[test]
    fn a_monitor_that_is_already_right_is_left_alone() {
        let measured = Measured { gamma: TARGET_GAMMA, white: None, colours: true };
        let profile = profile_from(measured, "x", None);
        for at in [0, 64, 128, 255] {
            assert!((value(&profile, 1, at) - at as f64 / 255.0).abs() < 1e-4);
        }
        assert!(profile.colorants.is_none());
    }

    #[test]
    fn the_correction_brings_the_curve_to_the_target() {
        let profile = profile_from(Measured { gamma: 1.8, white: None, colours: false }, "x", None);
        // Lo que se ve en el monitor de 1,8 con la corrección es lo que vería uno de 2,2.
        for at in [40, 128, 220] {
            let shown = value(&profile, 0, at).powf(1.8);
            assert!((shown - (at as f64 / 255.0).powf(2.2)).abs() < 1e-3);
        }
    }

    #[test]
    fn a_warmer_white_lowers_the_blue_and_survives_the_file() {
        let profile = profile_from(Measured { gamma: 2.2, white: Some(5000.0), colours: false }, "Cálido", None);
        assert!(value(&profile, 0, 255) > 0.99 && value(&profile, 2, 255) < 0.95);
        let path = std::env::temp_dir().join(format!("malus-cal-{}.icc", std::process::id()));
        std::fs::write(&path, profile.to_bytes()).unwrap();
        let read = Profile::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read.name, "Cálido");
        assert!((value(&read, 2, 255) - value(&profile, 2, 255)).abs() < 1e-3);
    }
}
