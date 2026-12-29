//! El teclado en pantalla: escribe en el campo que tenga el foco con la distribución de teclado elegida, que
//! se le pregunta a GDK tecla a tecla.

use gtk4::prelude::*;
use gtk4::{gdk, Align, Box as GtkBox, Button, Orientation};
use malus_de_common::i18n::t;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Códigos evdev de las teclas que escriben, por filas.
const ROWS: [&[u32]; 4] = [
    &[41, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13],
    &[16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27],
    &[30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 43],
    &[86, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53],
];
const KEY: i32 = 36;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Shifts {
    shift: bool,
    caps: bool,
    third: bool,
}

/// Las letras de una tecla en sus cuatro niveles: sola, con Mayúsculas, con AltGr y con los dos.
type Levels = [Option<gdk::Key>; 4];

struct Keyboard {
    shifts: Cell<Shifts>,
    /// Un acento a la espera de su letra.
    accent: Cell<Option<gdk::Key>>,
    keys: RefCell<Vec<(Button, u32)>>,
    modifiers: RefCell<Vec<(Button, fn(&Shifts) -> bool)>>,
    window: glib::WeakRef<gtk4::ApplicationWindow>,
}

/// El teclado de `window`.
pub fn build(window: &gtk4::ApplicationWindow) -> GtkBox {
    let board = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .halign(Align::Center)
        .valign(Align::End)
        .spacing(5)
        .css_classes(["lock-keyboard"])
        .build();
    let keyboard = Rc::new(Keyboard {
        shifts: Cell::default(),
        accent: Cell::default(),
        keys: RefCell::default(),
        modifiers: RefCell::default(),
        window: window.downgrade(),
    });
    for (index, codes) in ROWS.iter().enumerate() {
        let row = GtkBox::builder().spacing(5).build();
        match index {
            2 => row.append(&keyboard.modifier("⇪", "session_lock.key_caps", 48, |s| s.caps, |s| s.caps = !s.caps)),
            3 => row.append(&keyboard.modifier("⇧", "session_lock.key_shift", 66, |s| s.shift, |s| s.shift = !s.shift)),
            _ => {}
        }
        for code in codes.iter() {
            let button = key("", KEY);
            let (here, code) = (keyboard.clone(), *code);
            button.connect_clicked(move |_| here.press(code));
            row.append(&button);
            keyboard.keys.borrow_mut().push((button, code));
        }
        match index {
            0 => row.append(&keyboard.action("⌫", "session_lock.key_delete", 60, |text| {
                if !text.selection_bounds().is_some_and(|(from, to)| from != to) {
                    let at = text.position();
                    text.select_region((at - 1).max(0), at);
                }
                text.delete_selection();
            })),
            2 => row.append(&keyboard.action("↵", "session_lock.key_enter", 48, |text| text.emit_by_name::<()>("activate", &[]))),
            _ => {}
        }
        if let Some(last) = row.last_child() {
            last.set_hexpand(true);
        }
        board.append(&row);
    }
    let row = GtkBox::builder().spacing(5).halign(Align::Center).build();
    row.append(&keyboard.modifier("AltGr", "session_lock.key_third", 60, |s| s.third, |s| s.third = !s.third));
    let space = key(" ", 280);
    space.set_tooltip_text(Some(t("session_lock.key_space")));
    let here = keyboard.clone();
    space.connect_clicked(move |_| here.write(' '));
    row.append(&space);
    board.append(&row);
    // Cada vez que aparece, por si se ha cambiado la distribución.
    board.connect_map(move |_| keyboard.label());
    board
}

fn key(text: &str, width: i32) -> Button {
    Button::builder().label(text).width_request(width).height_request(KEY).can_focus(false).css_classes(["lock-key"]).build()
}

impl Keyboard {
    fn modifier(self: &Rc<Self>, text: &str, name: &str, width: i32, on: fn(&Shifts) -> bool, flip: fn(&mut Shifts)) -> Button {
        let button = key(text, width);
        button.set_tooltip_text(Some(t(name)));
        let here = self.clone();
        button.connect_clicked(move |_| {
            let mut shifts = here.shifts.get();
            flip(&mut shifts);
            here.shifts.set(shifts);
            here.label();
        });
        self.modifiers.borrow_mut().push((button.clone(), on));
        button
    }

    fn action(self: &Rc<Self>, text: &str, name: &str, width: i32, act: fn(&gtk4::Text)) -> Button {
        let button = key(text, width);
        button.set_tooltip_text(Some(t(name)));
        let here = self.clone();
        button.connect_clicked(move |_| {
            here.accent.set(None);
            if let Some(text) = here.field() {
                act(&text);
            }
        });
        button
    }

    /// El campo que tiene el foco.
    fn field(&self) -> Option<gtk4::Text> {
        gtk4::prelude::GtkWindowExt::focus(&self.window.upgrade()?)?.downcast().ok()
    }

    fn label(&self) {
        let shifts = self.shifts.get();
        for (button, code) in self.keys.borrow().iter() {
            let shown = levels(&button.display(), *code).and_then(|l| pick(&l, shifts)).and_then(face);
            button.set_label(&shown.unwrap_or_default().to_string());
            button.set_sensitive(shown.is_some());
        }
        for (button, on) in self.modifiers.borrow().iter() {
            if on(&shifts) {
                button.add_css_class("lock-key-on");
            } else {
                button.remove_css_class("lock-key-on");
            }
        }
    }

    fn press(&self, code: u32) {
        let shifts = self.shifts.get();
        let Some(display) = self.window.upgrade().map(|w| WidgetExt::display(&w)) else { return };
        let Some(key) = levels(&display, code).and_then(|l| pick(&l, shifts)) else { return };
        // Mayúsculas y AltGr valen para una tecla; el bloqueo se queda.
        self.shifts.set(Shifts { shift: false, third: false, ..shifts });
        self.label();
        if mark(key).is_some() && self.accent.get().is_none() {
            return self.accent.set(Some(key));
        }
        let Some(letter) = face(key) else { return };
        match self.accent.take().and_then(mark) {
            Some(mark) => match compose(letter, mark) {
                Some(both) => self.write(both),
                None => {
                    self.write(mark.0);
                    self.write(letter);
                }
            },
            None => self.write(letter),
        }
    }

    fn write(&self, letter: char) {
        let Some(text) = self.field() else { return };
        text.delete_selection();
        let mut at = text.position();
        text.insert_text(&letter.to_string(), &mut at);
        text.set_position(at);
    }
}

/// Lo que da una tecla con la distribución de ahora.
fn levels(display: &gdk::Display, code: u32) -> Option<Levels> {
    let mut found: Levels = [None; 4];
    for (at, key) in display.map_keycode(code + 8)? {
        if at.group() == 0 {
            if let Some(slot) = found.get_mut(at.level() as usize) {
                *slot = Some(key);
            }
        }
    }
    Some(found)
}

fn pick(levels: &Levels, shifts: Shifts) -> Option<gdk::Key> {
    // El bloqueo de mayúsculas solo cambia las letras.
    let letter = levels[0].and_then(|k| k.to_unicode()).is_some_and(char::is_alphabetic);
    let shift = shifts.shift != (shifts.caps && letter);
    levels[usize::from(shift) + if shifts.third { 2 } else { 0 }]
}

/// El acento que pone una tecla muerta: cómo se ve suelto y cómo se combina.
fn mark(key: gdk::Key) -> Option<(char, char)> {
    Some(match key {
        gdk::Key::dead_acute => ('´', '\u{301}'),
        gdk::Key::dead_grave => ('`', '\u{300}'),
        gdk::Key::dead_circumflex => ('^', '\u{302}'),
        gdk::Key::dead_tilde => ('~', '\u{303}'),
        gdk::Key::dead_diaeresis => ('¨', '\u{308}'),
        gdk::Key::dead_abovering => ('°', '\u{30a}'),
        gdk::Key::dead_cedilla => ('¸', '\u{327}'),
        gdk::Key::dead_caron => ('ˇ', '\u{30c}'),
        _ => return None,
    })
}

fn face(key: gdk::Key) -> Option<char> {
    mark(key).map(|(alone, _)| alone).or_else(|| key.to_unicode()).filter(|c| !c.is_control())
}

/// Una letra con su acento en un solo carácter, que es como se guardan las contraseñas al teclearlas.
fn compose(letter: char, (alone, combining): (char, char)) -> Option<char> {
    if letter == ' ' || letter == alone {
        return Some(alone);
    }
    let mut out = 0;
    let done = unsafe { glib::ffi::g_unichar_compose(letter as u32, combining as u32, &mut out) };
    (done != 0).then(|| char::from_u32(out)).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_join_their_letter() {
        let acute = mark(gdk::Key::dead_acute).unwrap();
        assert_eq!(compose('a', acute), Some('á'));
        assert_eq!(compose('N', mark(gdk::Key::dead_tilde).unwrap()), Some('Ñ'));
        assert_eq!(compose(' ', acute), Some('´'));
        assert_eq!(compose('x', acute), None);
    }

    #[test]
    fn caps_lock_only_changes_letters() {
        let of = |a, b| [Some(a), Some(b), None, None];
        let caps = Shifts { caps: true, ..Default::default() };
        assert_eq!(pick(&of(gdk::Key::a, gdk::Key::A), caps), Some(gdk::Key::A));
        assert_eq!(pick(&of(gdk::Key::_1, gdk::Key::exclam), caps), Some(gdk::Key::_1));
        let both = Shifts { caps: true, shift: true, ..Default::default() };
        assert_eq!(pick(&of(gdk::Key::a, gdk::Key::A), both), Some(gdk::Key::a));
        assert_eq!(pick(&of(gdk::Key::a, gdk::Key::A), Shifts { third: true, ..Default::default() }), None);
    }
}
