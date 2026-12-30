//! Resultados de los cálculos en línea (Fase 5, ADR 0029):
//! Al escribir «=» tras una cuenta o conversión (p. ej. `120 * 1.16 =` o `12 km a millas =`),
//! inserta o sugiere el resultado usando `malus_de_common::calc`.

use super::settings::{self, MathMode};
use super::{widgets, Ui};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Label};
use malus_de_common::calc::{self, Context};
use malus_de_common::i18n::tf;
use malus_de_ui::surface::Pill;
use notes_core::when;
use std::cell::RefCell;
use std::rc::Weak;

/// Evalúa la expresión antes de `=` en la línea actual, si parece una cuenta o conversión.
pub fn evaluate_line(before_equals: &str) -> Option<String> {
    let expr = before_equals.trim();
    if expr.is_empty() || !calc::looks_like_one(expr) {
        return None;
    }
    let locale = std::env::var("LC_NUMERIC").or_else(|_| std::env::var("LANG")).unwrap_or_else(|_| "es_ES.UTF-8".into());
    let decimal_comma = calc::decimal_comma_of_locale(&locale);
    let local_zone = std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_str().and_then(|s| s.split("zoneinfo/").nth(1)).map(str::to_string))
        .unwrap_or_else(|| "UTC".into());
    let offset = |zone: &str, unix: i64| -> Option<i32> {
        let tz = gtk4::glib::TimeZone::new(Some(zone));
        let dt = gtk4::glib::DateTime::from_unix_utc(unix).ok()?.to_timezone(&tz).ok()?;
        Some(dt.utc_offset().as_seconds() as i32)
    };
    let ctx = Context {
        now: when::now(),
        local_zone: &local_zone,
        offset: &offset,
        rates: None,
        home_currency: calc::currency_of_locale(&locale),
        decimal_comma,
        clock_24h: true,
    };
    let ans = calc::answer(expr, &ctx)?;
    (!ans.text.is_empty()).then_some(ans.text)
}

/// Barra efímera bajo la barra de herramientas para sugerir un resultado (`MathMode::Suggest`).
pub struct MathBar {
    ui: Weak<Ui>,
    root: GtkBox,
    label: Label,
    pending: RefCell<Option<String>>,
}

impl MathBar {
    pub fn new(ui: &Weak<Ui>) -> std::rc::Rc<Self> {
        let root = GtkBox::builder().spacing(8).halign(Align::Center).visible(false).css_classes(["nt-math-bar"]).build();
        let label = widgets::label("", "nt-recorder-text");
        let (ins_pill, ins_btn) = malus_de_ui::button::pill("Insertar", Pill::Accent);
        let (close_pill, close_btn) = malus_de_ui::button::pill("✕", Pill::Soft);
        root.append(&label);
        root.append(&ins_pill);
        root.append(&close_pill);
        let bar = std::rc::Rc::new(Self { ui: ui.clone(), root, label, pending: RefCell::default() });
        let b = std::rc::Rc::downgrade(&bar);
        ins_btn.connect_clicked(move |_| {
            if let Some(bar) = b.upgrade() {
                bar.accept();
            }
        });
        let b = std::rc::Rc::downgrade(&bar);
        close_btn.connect_clicked(move |_| {
            if let Some(bar) = b.upgrade() {
                bar.hide();
            }
        });
        bar
    }

    pub fn widget(&self) -> &GtkBox {
        &self.root
    }

    pub fn hide(&self) {
        self.pending.borrow_mut().take();
        self.root.set_visible(false);
    }

    pub fn accept(&self) -> bool {
        let Some(val) = self.pending.borrow_mut().take() else { return false };
        self.root.set_visible(false);
        if let Some(ui) = self.ui.upgrade() {
            let view = ui.active_view();
            view.checkpoint();
            let buf = view.note();
            let mut it = buf.cursor();
            buf.insert(&mut it, &format!(" {val}"));
            view.grab_focus();
        }
        true
    }

    pub fn on_equals(&self) {
        let mode = settings::get().math_mode;
        if mode == MathMode::Off {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let view = ui.active_view();
        if !view.is_editable() {
            return;
        }
        let buf = view.note();
        let cur = buf.cursor();
        let mut start = cur;
        start.set_line_offset(0);
        let line_text = buf.text(&start, &cur, false).to_string();
        let Some(before) = line_text.strip_suffix('=') else { return };
        let Some(result) = evaluate_line(before) else {
            self.hide();
            return;
        };
        match mode {
            MathMode::Insert => {
                view.checkpoint();
                let mut it = buf.cursor();
                buf.insert(&mut it, &format!(" {result}"));
            }
            MathMode::Suggest => {
                self.label.set_label(&tf("notes.math_suggest", &[("result", &result)]));
                *self.pending.borrow_mut() = Some(result);
                self.root.set_visible(true);
            }
            MathMode::Off => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::evaluate_line;

    #[test]
    fn evaluates_math_and_units() {
        assert_eq!(evaluate_line("120 + 35"), Some("155".into()));
        let km = evaluate_line("10 km a millas").unwrap();
        assert!(km.contains("6") && km.contains("mi"), "got {km}");
        assert!(evaluate_line("hola mundo").is_none());
    }
}
