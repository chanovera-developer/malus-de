//! Las hojas de un perfil de Enfoque: añadirlo, darle nombre y aspecto, y elegir las personas y las apps que
//! pueden avisar.

use crate::focus_pane::{mode_badge, switch_row, texts, thin_line, title_label, Page, COLORS};
use crate::screentime_apps::pick_apps;
use crate::screentime_pane::{app_image, card_of, row_button};
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{heading, note, title, Sheet, INSET};
use crate::users_sheets::field_row;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, EventControllerMotion, FlowBox, Image, Label, Orientation, Overlay, SelectionMode, Widget};
use malus_de_common::focus::{Calls, FocusList, FocusModeConfig, PRESETS, REDUCE_INTERRUPTIONS};
use malus_de_common::i18n::{t, tf};
use malus_de_common::usage::{self, App};
use malus_de_ui::select::Select;
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::{list, paint};
use std::cell::RefCell;
use std::rc::Rc;

/// Los iconos que se ofrecen para uno propio.
const ICONS: [&str; 24] = [
    "focus-star-symbolic",
    "focus-heart-symbolic",
    "focus-home-symbolic",
    "focus-work-symbolic",
    "focus-study-symbolic",
    "focus-reading-symbolic",
    "focus-code-symbolic",
    "focus-music-symbolic",
    "focus-paint-symbolic",
    "focus-camera-symbolic",
    "focus-gaming-symbolic",
    "focus-fitness-symbolic",
    "focus-sleep-symbolic",
    "focus-coffee-symbolic",
    "focus-food-symbolic",
    "focus-travel-symbolic",
    "focus-drive-symbolic",
    "focus-calm-symbolic",
    "focus-personal-symbolic",
    "focus-people-symbolic",
    "focus-energy-symbolic",
    "focus-time-symbolic",
    "focus-place-symbolic",
    "focus-smart-symbolic",
];

const TILE: i32 = 42;

// ---- Agregar enfoque -----------------------------------------------------------------------

pub(crate) fn show_add(page: &Page) {
    let sheet = Sheet::new(&page.window, t("settings_focus.add_title"), 440);
    sheet.body.append(&title(t("settings_focus.add_title")));
    sheet.body.append(&note(t("settings_focus.add_about")));
    let row = |icon: &str, color: &str, name: &str, about: &str, act: Rc<dyn Fn(&Page)>| -> Widget {
        let line = GtkBox::builder().spacing(9).build();
        line.append(&mode_badge(icon, color, 24));
        line.append(&texts(name, about));
        line.append(&crate::screentime_pane::chevron());
        let (here, dialog) = (page.clone(), sheet.dialog.clone());
        let button = row_button(&line, move || {
            crate::close_attached_modal(&dialog);
            act(&here);
        });
        if !about.is_empty() {
            button.add_css_class("focus-tall");
        }
        button.upcast()
    };
    let custom = row("focus-custom-symbolic", "indigo", t("settings_focus.custom"), t("settings_focus.custom_about"), Rc::new(|page| show_custom(page, None)));
    sheet.body.append(&card_of(&[&custom]));

    // Los que ya están no se pueden añadir otra vez.
    let known = page.change(|config| config.modes.iter().map(|m| m.id.clone()).collect::<Vec<_>>());
    let mut rows = Vec::new();
    if !known.iter().any(|id| id == REDUCE_INTERRUPTIONS) {
        let add = |page: &Page| {
            let id = page.change(|config| config.add_reduce_interruptions());
            page.open(&id);
        };
        rows.push(row("starred-symbolic", "pink", t("focus.reduce_interruptions"), "", Rc::new(add)));
    }
    for preset in PRESETS.iter().filter(|preset| !known.iter().any(|id| id == preset.id)) {
        let add = move |page: &Page| {
            let id = page.change(|config| config.add_preset(preset));
            page.open(&id);
        };
        rows.push(row(preset.icon, preset.color, malus_de_common::focus::known_name(preset.id).unwrap_or_default(), "", Rc::new(add)));
    }
    if !rows.is_empty() {
        sheet.body.append(&card_of(&rows.iter().collect::<Vec<_>>()));
    }
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    sheet.present();
}

/// Nombre, color e icono de un perfil propio; sin `known`, uno nuevo.
pub(crate) fn show_custom(page: &Page, known: Option<FocusModeConfig>) {
    let is_new = known.is_none();
    let text = t(if is_new { "settings_focus.new_title" } else { "settings_focus.edit_title" });
    let sheet = Sheet::new(&page.window, text, 440);
    let looks = known.unwrap_or_else(|| FocusModeConfig { icon: ICONS[0].into(), color: "blue".into(), ..FocusModeConfig::default() });
    sheet.body.append(&title(text));

    // Se ve cómo va quedando.
    let preview = GtkBox::builder().halign(Align::Center).margin_top(4).margin_bottom(4).build();
    let chosen = Rc::new(RefCell::new((looks.icon, looks.color)));
    let paint_preview: Rc<dyn Fn()> = {
        let (preview, chosen) = (preview.clone(), chosen.clone());
        Rc::new(move || {
            while let Some(old) = preview.first_child() {
                preview.remove(&old);
            }
            let chosen = chosen.borrow();
            preview.append(&mode_badge(&chosen.0, &chosen.1, 56));
        })
    };
    paint_preview();
    sheet.body.append(&preview);

    let (name_row, name) = field_row(t("settings_focus.name"), t("settings_focus.name_hint"), &looks.name, false);
    name.set_max_length(40);
    sheet.body.append(&card_of(&[name_row.upcast_ref()]));

    let color_row = GtkBox::builder().halign(Align::Center).spacing(9).margin_top(9).margin_bottom(9).build();
    let rings: Rc<RefCell<Vec<(String, Button)>>> = Rc::default();
    let mark: Rc<dyn Fn()> = {
        let (rings, chosen) = (rings.clone(), chosen.clone());
        Rc::new(move || {
            let chosen = chosen.borrow();
            for (id, button) in rings.borrow().iter() {
                if *id == chosen.0 || *id == chosen.1 { button.add_css_class("on") } else { button.remove_css_class("on") }
            }
        })
    };
    let choice = |child: &Widget, id: &str, is_icon: bool| {
        let button = Button::builder().child(child).has_frame(false).css_classes(["focus-choice"]).build();
        rings.borrow_mut().push((id.to_string(), button.clone()));
        let (id, chosen, mark, paint_preview) = (id.to_string(), chosen.clone(), mark.clone(), paint_preview.clone());
        button.connect_clicked(move |_| {
            let mut now = chosen.borrow_mut();
            *(if is_icon { &mut now.0 } else { &mut now.1 }) = id.clone();
            drop(now);
            mark();
            paint_preview();
        });
        button
    };
    for (id, [top, _]) in COLORS {
        let dot = DrawingArea::builder().content_width(20).content_height(20).build();
        dot.set_draw_func(move |_, cr, w, h| {
            cr.arc(f64::from(w) / 2.0, f64::from(h) / 2.0, f64::from(w) / 2.0, 0.0, std::f64::consts::TAU);
            cr.set_source_rgb(top.0, top.1, top.2);
            let _ = cr.fill();
        });
        color_row.append(&choice(dot.upcast_ref(), id, false));
    }
    sheet.body.append(&card_of(&[color_row.upcast_ref()]));

    let icons = FlowBox::builder().selection_mode(SelectionMode::None).homogeneous(true).min_children_per_line(8).max_children_per_line(8).row_spacing(6).margin_start(INSET).margin_end(INSET).margin_top(9).margin_bottom(9).build();
    for id in ICONS {
        let image = Image::builder().icon_name(id).pixel_size(18).build();
        icons.append(&choice(image.upcast_ref(), id, true));
        if let Some(cell) = icons.last_child() {
            cell.set_focusable(false);
        }
    }
    sheet.body.append(&card_of(&[icons.upcast_ref()]));
    mark();

    sheet.closing_button(t("common.cancel"), Pill::Soft);
    let ok = sheet.button(t(if is_new { "settings_focus.add_ok" } else { "settings_wifi.ok_short" }), Pill::Accent);
    let button = ok.clone();
    let check = move |text: &str| button.set_sensitive(!text.trim().is_empty());
    check(&name.text());
    name.connect_changed(move |entry| check(&entry.text()));
    let accept = ok.clone();
    name.connect_activate(move |_| {
        if accept.is_sensitive() {
            accept.emit_clicked();
        }
    });
    let (here, dialog, field) = (page.clone(), sheet.dialog.clone(), name.clone());
    ok.connect_clicked(move |_| {
        let (icon, color) = chosen.borrow().clone();
        crate::close_attached_modal(&dialog);
        if is_new {
            let id = here.change(|config| config.add_custom(&field.text(), &icon, &color));
            here.open(&id);
        } else {
            here.change_mode(|mode| (mode.name, mode.icon, mode.color) = (field.text().trim().to_string(), icon, color));
            here.open(&here.mode().id);
        }
    });
    sheet.present();
    name.grab_focus();
}

// ---- Listas de personas y de apps --------------------------------------------------------------

/// Qué se elige en una hoja.
#[derive(Clone, Copy)]
struct Kind {
    allow: &'static str,
    silence: &'static str,
    allow_about: &'static str,
    silence_about: &'static str,
    list: fn(&mut FocusModeConfig) -> &mut FocusList,
}

const PEOPLE: Kind = Kind {
    allow: "settings_focus.people_allow",
    silence: "settings_focus.people_silence",
    allow_about: "settings_focus.people_allow_about",
    silence_about: "settings_focus.people_silence_about",
    list: |mode| &mut mode.people,
};
const APPS: Kind = Kind {
    allow: "settings_focus.apps_allow",
    silence: "settings_focus.apps_silence",
    allow_about: "settings_focus.apps_allow_about",
    silence_about: "settings_focus.apps_silence_about",
    list: |mode| &mut mode.apps,
};

impl Kind {
    fn read(self, page: &Page) -> FocusList {
        (self.list)(&mut page.mode()).clone()
    }
}

/// La tarjeta «Notificaciones»: si la lista permite o silencia, y los elegidos. `changed` se llama al pasar de una
/// lista a la otra.
fn list_card(page: &Page, kind: Kind, fill: Rc<dyn Fn(&FlowBox)>, changed: impl Fn(bool) + 'static) -> Overlay {
    let name = page.mode().display_name().to_string();
    let silence = kind.read(page).silence;
    let column = GtkBox::builder().orientation(Orientation::Vertical).build();
    let about = move |silence: bool| tf(if silence { kind.silence_about } else { kind.allow_about }, &[("name", &name)]);

    let head = list::empty_row();
    let words = texts(t("settings_focus.notifications"), &about(silence));
    let text = words.last_child().and_downcast::<Label>();
    if let Some(text) = &text {
        text.set_max_width_chars(34);
    }
    head.append(&words);
    let select = Select::new(&[t(kind.allow), t(kind.silence)], u32::from(silence));
    let holder = GtkBox::builder().css_classes(["wifi-compact-dropdown"]).valign(Align::Start).build();
    holder.append(select.widget());
    head.append(&holder);
    column.append(&head);
    column.append(&thin_line());

    let tiles = FlowBox::builder().selection_mode(SelectionMode::None).homogeneous(true).min_children_per_line(5).max_children_per_line(5).row_spacing(8).column_spacing(4).margin_start(6).margin_end(6).margin_top(10).margin_bottom(10).valign(Align::Start).build();
    fill(&tiles);
    column.append(&tiles);
    column.set_size_request(-1, 210);
    let here = page.clone();
    select.connect_changed(move |index| {
        let silence = index == 1;
        here.update_mode(|mode| (kind.list)(mode).silence = silence);
        if let Some(text) = &text {
            text.set_label(&about(silence));
        }
        fill(&tiles);
        changed(silence);
    });
    surface::section_card(&column, crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS)
}

fn clear(tiles: &FlowBox) {
    while let Some(child) = tiles.first_child() {
        tiles.remove(&child);
    }
}

fn put(tiles: &FlowBox, tile: &impl IsA<Widget>) {
    tiles.append(tile);
    // Quien recibe el teclado es el botón, no la casilla en que está.
    if let Some(cell) = tiles.last_child() {
        cell.set_focusable(false);
    }
}

fn caption(text: &str) -> Label {
    Label::builder().label(text).css_classes(["focus-tile-name"]).max_width_chars(11).ellipsize(gtk4::pango::EllipsizeMode::End).build()
}

/// El botón «+» del principio, redondo para las personas.
fn add_tile(round: bool, act: impl Fn() + 'static) -> Button {
    let plus = Image::builder().icon_name("list-add-symbolic").pixel_size(16).width_request(TILE).height_request(TILE).build();
    let radius = if round { f64::from(TILE) / 2.0 } else { 18.0 };
    let shape: Widget = if round {
        let back = Overlay::builder().width_request(TILE).height_request(TILE).build();
        let circle = DrawingArea::builder().content_width(TILE).content_height(TILE).build();
        circle.set_draw_func(move |area, cr, w, h| {
            let color = paint::foreground(area).with_alpha(0.10);
            cr.arc(f64::from(w) / 2.0, f64::from(h) / 2.0, radius, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(color.r, color.g, color.b, color.a);
            let _ = cr.fill();
        });
        back.set_child(Some(&circle));
        back.add_overlay(&plus);
        back.upcast()
    } else {
        surface::backdrop(&plus, radius, |area| paint::foreground(area).with_alpha(0.10)).0.upcast()
    };
    shape.set_halign(Align::Center);
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).build();
    column.append(&shape);
    column.append(&caption(t("settings_focus.add")));
    let button = Button::builder().child(&column).has_frame(false).css_classes(["focus-tile"]).build();
    button.connect_clicked(move |_| act());
    button
}

/// Uno de los elegidos. Con el cursor encima sale un botón para quitarlo.
fn chosen_tile(picture: &impl IsA<Widget>, name: &str, remove: impl Fn() + 'static) -> Overlay {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).css_classes(["focus-tile"]).tooltip_text(name).build();
    let holder = Overlay::builder().child(picture).halign(Align::Center).width_request(TILE).height_request(TILE).build();
    column.append(&holder);
    column.append(&caption(name));
    let tile = Overlay::builder().child(&column).build();
    let cross = Image::builder().icon_name("window-close-symbolic").pixel_size(9).build();
    let button = Button::builder().child(&cross).css_classes(["focus-remove"]).halign(Align::Start).valign(Align::Start).tooltip_text(tf("settings_focus.remove", &[("name", name)])).build();
    button.set_opacity(0.0);
    holder.add_overlay(&button);
    button.connect_clicked(move |_| remove());
    let over = EventControllerMotion::new();
    let (shown, hidden) = (button.clone(), button.clone());
    over.connect_enter(move |_, _, _| shown.set_opacity(1.0));
    over.connect_leave(move |_| hidden.set_opacity(0.0));
    tile.add_controller(over);
    // Con el teclado también se llega.
    button.connect_has_focus_notify(|button| button.set_opacity(if button.has_focus() { 1.0 } else { 0.0 }));
    tile
}

/// Cierra con «Listo» y, si se borra o se añade algo, rehace las casillas.
fn finish(sheet: &Sheet) {
    sheet.closing_button(t("settings_focus.done"), Pill::Accent);
    sheet.present();
}

type Fill = Rc<dyn Fn(&FlowBox)>;

/// Algo que rellena las casillas y puede volver a hacerlo desde uno de sus botones.
fn tiles_filler(fill: impl Fn(&FlowBox, Rc<dyn Fn()>) + 'static) -> Fill {
    let fill = Rc::new(fill);
    Rc::new(move |tiles: &FlowBox| {
        let holder: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
        let (weak, fill, own) = (tiles.downgrade(), fill.clone(), Rc::downgrade(&holder));
        let again: Rc<dyn Fn()> = Rc::new(move || {
            let Some(tiles) = weak.upgrade() else { return };
            clear(&tiles);
            let again = own.upgrade().and_then(|own| own.borrow().clone());
            if let Some(again) = again {
                fill(&tiles, again);
            }
        });
        holder.replace(Some(again.clone()));
        // Vive lo que las casillas.
        let keep = RefCell::new(Some(holder));
        tiles.connect_destroy(move |_| drop(keep.take()));
        again();
    })
}

/// Fuera de la señal: rehacer las casillas destruye el botón que se acaba de pulsar.
fn later(act: &Rc<dyn Fn()>) {
    let act = act.clone();
    glib::idle_add_local_once(move || act());
}

// ---- Apps ----------------------------------------------------------------------------------------

/// La app guardada, o lo que se pueda decir de ella si ya no está.
pub(crate) fn app_of(key: &str) -> App {
    let known = App::all().into_iter().find(|app| app.key == key);
    known.or_else(|| usage::app(key)).unwrap_or(App { name: key.into(), icon: key.into(), key: key.into(), kind: usage::Kind::Other, listed: false })
}

pub(crate) fn show_apps(page: &Page) {
    let sheet = Sheet::new(&page.window, t("settings_focus.apps_allowed"), 470);
    let here = page.clone();
    let fill = tiles_filler(move |tiles, again| {
        let (page, redo) = (here.clone(), again.clone());
        put(tiles, &add_tile(false, move || {
            let (list, page, redo) = (APPS.read(&page), page.clone(), redo.clone());
            let window = page.window.clone();
            pick_apps(&window, App::all(), list.active(), move |keys| {
                page.update_mode(|mode| *mode.apps.active_mut() = keys);
                later(&redo);
            });
        }));
        for key in APPS.read(&here).active() {
            let app = app_of(key);
            let (page, key, again) = (here.clone(), key.clone(), again.clone());
            put(tiles, &chosen_tile(&app_image(&app.icon, TILE), &app.name, move || {
                page.update_mode(|mode| mode.apps.active_mut().retain(|other| *other != key));
                later(&again);
            }));
        }
    });
    let mode = page.mode();
    let here = page.clone();
    let urgent_about = |silence: bool| t(if silence { "settings_focus.urgent_about_silence" } else { "settings_focus.urgent_about_allow" });
    let urgent = switch_row(t("settings_focus.urgent"), Some(urgent_about(mode.apps.silence)), mode.allow_urgent, move |on| here.change_mode(|mode| mode.allow_urgent = on));
    let words = urgent.first_child().and_then(|words| words.last_child()).and_downcast::<Label>();
    sheet.body.append(&list_card(page, APPS, fill, move |silence| {
        if let Some(words) = &words {
            words.set_label(urgent_about(silence));
        }
    }));
    sheet.body.append(&card_of(&[urgent.upcast_ref()]));
    finish(&sheet);
}

// ---- Personas ---------------------------------------------------------------------------------------

/// Las iniciales de un nombre, en un círculo de un color suyo.
fn face(name: &str) -> Overlay {
    let letters: String = name.split_whitespace().filter_map(|word| word.chars().next()).take(2).collect::<String>().to_uppercase();
    let [top, bottom] = COLORS[name.bytes().map(usize::from).sum::<usize>() % COLORS.len()].1;
    let circle = DrawingArea::builder().content_width(TILE).content_height(TILE).build();
    circle.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let shade = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        shade.add_color_stop_rgb(0.0, top.0, top.1, top.2);
        shade.add_color_stop_rgb(1.0, bottom.0, bottom.1, bottom.2);
        cr.arc(w / 2.0, h / 2.0, w / 2.0, 0.0, std::f64::consts::TAU);
        let _ = cr.set_source(&shade);
        let _ = cr.fill();
    });
    let face = Overlay::builder().child(&circle).build();
    face.add_overlay(&Label::builder().label(&letters).css_classes(["focus-face"]).halign(Align::Center).valign(Align::Center).build());
    face
}

pub(crate) fn show_people(page: &Page) {
    let sheet = Sheet::new(&page.window, t("settings_focus.people_allowed"), 470);
    let here = page.clone();
    let fill = tiles_filler(move |tiles, again| {
        let (page, redo) = (here.clone(), again.clone());
        put(tiles, &add_tile(true, move || show_person(&page, redo.clone())));
        for name in PEOPLE.read(&here).active() {
            let (page, own, again) = (here.clone(), name.clone(), again.clone());
            put(tiles, &chosen_tile(&face(name), name, move || {
                page.update_mode(|mode| mode.people.active_mut().retain(|other| *other != own));
                later(&again);
            }));
        }
    });
    let mode = page.mode();
    let everyone = Select::new(&[t("settings_focus.calls_everyone"), t("settings_focus.calls_allowed")], u32::from(mode.calls == Calls::Allowed));
    let holder = GtkBox::builder().css_classes(["wifi-compact-dropdown"]).build();
    holder.append(everyone.widget());
    let here = page.clone();
    everyone.connect_changed(move |index| here.change_mode(|mode| mode.calls = if index == 0 { Calls::Everyone } else { Calls::Allowed }));
    let calls = list::row(t("settings_focus.calls"), Some(t("settings_focus.calls_about")), &holder);
    let here = page.clone();
    let repeated = switch_row(t("settings_focus.repeated"), Some(t("settings_focus.repeated_about")), mode.repeated_calls, move |on| here.change_mode(|mode| mode.repeated_calls = on));
    let calls = card_of(&[calls.upcast_ref(), repeated.upcast_ref()]);
    sheet.body.append(&list_card(page, PEOPLE, fill, |_| {}));
    sheet.body.append(&calls);
    finish(&sheet);
}

/// Quiénes han escrito hace poco. Lo recuerda el servicio de avisos, en memoria.
fn recent_people() -> Vec<String> {
    let name = "org.freedesktop.Notifications";
    let ask = || {
        let reply = zbus::blocking::Connection::session()?.call_method(Some(name), "/org/freedesktop/Notifications", Some("dev.malus.Notifications.People"), "Recent", &())?;
        reply.body().deserialize::<Vec<String>>()
    };
    ask().unwrap_or_default()
}

fn show_person(page: &Page, done: Rc<dyn Fn()>) {
    let sheet = Sheet::plain(&page.window, t("settings_focus.person_title"), 400);
    sheet.body.append(&title(t("settings_focus.person_title")));
    sheet.body.append(&note(t("settings_focus.person_about")));
    let (row, field) = field_row(t("settings_focus.person_name"), "", "", false);
    field.set_max_length(60);
    sheet.body.append(&card_of(&[row.upcast_ref()]));
    let recent = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).build();
    sheet.body.append(&recent);

    let (here, dialog) = (page.clone(), sheet.dialog.clone());
    let add: Rc<dyn Fn(&str)> = Rc::new(move |name| {
        let name = name.trim().to_string();
        here.update_mode(|mode| {
            let list = mode.people.active_mut();
            if !list.iter().any(|known| known.to_lowercase() == name.to_lowercase()) {
                list.push(name);
            }
        });
        crate::close_attached_modal(&dialog);
        later(&done);
    });
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    let ok = sheet.button(t("settings_focus.add"), Pill::Accent);
    ok.set_sensitive(false);
    let button = ok.clone();
    // Sin una palabra no se puede reconocer a nadie.
    field.connect_changed(move |field| button.set_sensitive(field.text().chars().any(char::is_alphanumeric)));
    let (field_ok, act) = (field.clone(), add.clone());
    ok.connect_clicked(move |_| act(&field_ok.text()));
    field.connect_activate(move |_| {
        if ok.is_sensitive() {
            ok.emit_clicked();
        }
    });

    let known = PEOPLE.read(page).active().to_vec();
    let column = recent.downgrade();
    in_background(recent_people, move |names| {
        let Some(column) = column.upgrade() else { return };
        let rows: Vec<Widget> = names
            .into_iter()
            .filter(|name| !known.contains(name))
            .take(5)
            .map(|name| {
                let line = GtkBox::builder().build();
                line.append(&title_label(&name));
                let add = add.clone();
                row_button(&line, move || add(&name)).upcast()
            })
            .collect();
        if !rows.is_empty() {
            let title = heading(t("settings_focus.person_recent"));
            title.set_margin_top(6);
            column.append(&title);
            column.append(&card_of(&rows.iter().collect::<Vec<_>>()));
        }
    });
    sheet.present();
    field.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;
    use malus_de_common::focus::Incoming;

    #[test]
    fn a_chosen_app_is_recognised_in_its_notices() {
        let mode = FocusModeConfig { apps: FocusList { allowed: vec!["org.ejemplo.correo".into()], ..FocusList::default() }, ..FocusModeConfig::default() };
        let from = |desktop_entry| Incoming { desktop_entry, urgency: 1, summary: "Hola", ..Incoming::default() };
        assert!(mode.lets_through(&from("org.ejemplo.Correo")));
        assert!(!mode.lets_through(&from("org.ejemplo.Notas")));
    }

    #[test]
    fn every_icon_offered_is_different() {
        let unique: std::collections::BTreeSet<_> = ICONS.iter().collect();
        assert_eq!(unique.len(), ICONS.len());
        assert!(COLORS.iter().all(|(id, _)| PRESETS.iter().all(|p| COLORS.iter().any(|(c, _)| *c == p.color)) && !id.is_empty()));
    }
}
