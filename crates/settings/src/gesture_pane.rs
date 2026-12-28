//! Lo que comparten Ajustes > Teclado, Trackpad y Mouse: filas que guardan y aplican lo elegido al
//! momento. En los dos últimos, además, enseñan su gesto en la vista previa al pasar por ellas
//! ([`crate::gesture_preview`]).

use crate::general_pane::make_pending_badge;
use crate::gesture_preview::{Demo, Preview};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, CenterBox, EventControllerMotion, Label, Orientation, Popover};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch as Switch;
use malus_de_ui::{button, list, popover, range};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Mapeo de los 10 pasos del deslizador «Velocidad del cursor» (0..=9) a velocidad libinput (-1.0..=1.0).
pub(crate) const CURSOR_SPEEDS: [f64; 10] = [-0.75, -0.55, -0.35, -0.18, 0.0, 0.16, 0.34, 0.52, 0.70, 0.88];

pub(crate) fn speed_to_slider_idx(speed: f64) -> f64 {
    CURSOR_SPEEDS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            ((*a - speed).abs())
                .partial_cmp(&((*b - speed).abs()))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i as f64)
        .unwrap_or(4.0)
}

pub(crate) fn slider_idx_to_speed(idx: usize) -> f64 {
    CURSOR_SPEEDS[idx.min(CURSOR_SPEEDS.len() - 1)]
}

pub(crate) fn reload_input() {
    std::thread::spawn(|| {
        let _ = IpcClient::send_command(IpcMessage::ReloadInputConfig);
    });
}

/// Lo que se elige en una sección, con todos sus ficheros.
pub(crate) trait Choices: 'static {
    fn load() -> Self;
    /// Guarda y aplica.
    fn save(&self);
}

/// El gesto que enseña una fila según lo elegido.
pub(crate) type DemoOf<C> = fn(&C) -> Demo;

pub(crate) struct Pane<C> {
    /// Las secciones sin gestos no la tienen.
    preview: Option<Rc<Preview>>,
    /// La fila resaltada: la última por la que pasó el puntero.
    current: RefCell<Option<(GtkBox, DemoOf<C>)>>,
    /// Ponen cada control como está guardado.
    controls: RefCell<Vec<Box<dyn Fn(&C)>>>,
    syncing: Cell<bool>,
}

impl<C: Choices> Pane<C> {
    pub fn new(demo: Demo) -> Rc<Self> {
        Self::build(Some(Preview::new(demo)))
    }

    pub fn plain() -> Rc<Self> {
        Self::build(None)
    }

    fn build(preview: Option<Rc<Preview>>) -> Rc<Self> {
        Rc::new(Self { preview, current: RefCell::default(), controls: RefCell::default(), syncing: Cell::new(false) })
    }

    pub fn preview_area(&self) -> Option<&gtk4::DrawingArea> {
        self.preview.as_ref().map(|preview| &preview.area)
    }

    fn show(&self, demo: Demo) {
        if let Some(preview) = &self.preview {
            preview.show(demo);
        }
    }

    /// Llama a `control` cada vez que hay que poner la sección como está guardada.
    pub fn on_sync(&self, control: impl Fn(&C) + 'static) {
        self.controls.borrow_mut().push(Box::new(control));
    }

    /// Guarda lo que cambie `edit`, lo aplica y pone al día el resto de la sección. Parte siempre de lo que
    /// hay en el disco: `input.toml` lo cambian varias secciones.
    pub fn change(&self, edit: impl FnOnce(&mut C)) {
        if self.syncing.get() {
            return;
        }
        let mut config = C::load();
        edit(&mut config);
        config.save();
        self.sync(&config);
    }

    /// Pone la sección como está guardada.
    pub fn reload(&self) {
        self.sync(&C::load());
    }

    pub fn sync(&self, config: &C) {
        self.syncing.set(true);
        for control in self.controls.borrow().iter() {
            control(config);
        }
        self.syncing.set(false);
        if let Some((_, demo)) = self.current.borrow().as_ref() {
            self.show(demo(config));
        }
    }

    pub fn focus(&self, row: &GtkBox, demo: DemoOf<C>) {
        if let Some((old, _)) = self.current.replace(Some((row.clone(), demo))) {
            old.remove_css_class("trackpad-row-current");
        }
        row.add_css_class("trackpad-row-current");
        self.show(demo(&C::load()));
    }

    /// `row` enseña `demo` al pasar por encima, y se queda resaltada hasta pasar por otra.
    pub fn demo(self: &Rc<Self>, row: GtkBox, demo: DemoOf<C>) -> GtkBox {
        let motion = EventControllerMotion::new();
        let (pane, weak) = (Rc::downgrade(self), row.downgrade());
        motion.connect_enter(move |_, _, _| {
            if let (Some(pane), Some(row)) = (pane.upgrade(), weak.upgrade()) {
                pane.focus(&row, demo);
            }
        });
        row.add_controller(motion);
        row
    }

    pub fn switch_row(self: &Rc<Self>, title: &str, subtitle: Option<&str>, get: fn(&C) -> bool, set: fn(&mut C, bool)) -> (GtkBox, Switch) {
        let switch = Switch::new(false);
        let pane = Rc::downgrade(self);
        switch.connect_state_set(move |_, active| {
            if let Some(pane) = pane.upgrade() {
                pane.change(|config| set(config, active));
            }
            glib::Propagation::Proceed
        });
        let shown = switch.clone();
        self.controls.borrow_mut().push(Box::new(move |config| shown.set_active(get(config))));
        (list::row(title, subtitle, switch.widget()), switch)
    }

    pub fn select_row(self: &Rc<Self>, title: &str, options: &[&str], get: fn(&C) -> u32, set: fn(&mut C, u32)) -> (GtkBox, Rc<Select>) {
        let options: Vec<&str> = options.iter().map(|key| t(key)).collect();
        let select = Select::new(&options, 0);
        let pane = Rc::downgrade(self);
        select.connect_changed(move |index| {
            if let Some(pane) = pane.upgrade() {
                pane.change(|config| set(config, index));
            }
        });
        let shown = select.clone();
        self.controls.borrow_mut().push(Box::new(move |config| shown.set_selected_silent(get(config))));
        (list::row(title, None, select.widget()), select)
    }

    /// Rango con marcas y `labels` repartidas debajo.
    pub fn range_row(self: &Rc<Self>, title: &str, last: usize, labels: &[&str], get: fn(&C) -> f64, set: fn(&mut C, usize)) -> GtkBox {
        let scale = range::new(0.0, last as f64, 1.0);
        scale.set_round_digits(0);
        range::add_marks(&scale, &(0..=last).map(|i| (i as f64, None)).collect::<Vec<_>>());
        let pane = Rc::downgrade(self);
        scale.connect_value_changed(move |scale| {
            if let Some(pane) = pane.upgrade() {
                pane.change(|config| set(config, scale.value().round() as usize));
            }
        });
        let shown = scale.clone();
        self.controls.borrow_mut().push(Box::new(move |config| {
            // Mientras se arrastra ya tiene el valor: tocarlo lo sacaría de debajo del puntero.
            if shown.value().round() != get(config) {
                shown.set_value(get(config));
            }
        }));
        let names = CenterBox::new();
        let label = |text: &&str| Label::builder().label(t(text)).css_classes(["trackpad-range-label"]).build();
        names.set_start_widget(labels.first().map(label).as_ref());
        if labels.len() > 2 {
            names.set_center_widget(Some(&label(&labels[1])));
        }
        names.set_end_widget(labels.last().map(label).as_ref());
        let control = GtkBox::builder().orientation(Orientation::Vertical).width_request(236).build();
        control.append(&scale);
        control.append(&names);
        list::row(title, None, &control)
    }
}

/// Señala en `row` que todavía no hace nada.
pub(crate) fn pending(row: GtkBox) -> GtkBox {
    if let Some(title) = row.first_child() {
        title.set_hexpand(false);
        let badge = make_pending_badge();
        badge.set_hexpand(true);
        badge.set_halign(Align::Start);
        row.insert_child_after(&badge, Some(&title));
    }
    row
}

/// Botón «?» con un texto.
pub(crate) fn help(tooltip: &str, text: &str) -> gtk4::Widget {
    let (wrap, help) = button::help(tooltip);
    let label = Label::builder().label(text).wrap(true).max_width_chars(38).xalign(0.0).margin_top(8).margin_bottom(8).margin_start(10).margin_end(10).build();
    let bubble = Popover::new();
    popover::set_content(&bubble, &label);
    help.set_popover(Some(&bubble));
    wrap.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speed_slider_is_monotonic_and_roundtrips() {
        for idx in 0..CURSOR_SPEEDS.len() {
            let speed = slider_idx_to_speed(idx);
            assert_eq!(speed_to_slider_idx(speed) as usize, idx);
            if idx > 0 {
                assert!(speed > slider_idx_to_speed(idx - 1));
            }
        }
    }
}
