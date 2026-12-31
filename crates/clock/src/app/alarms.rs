//! Pestaña «Alarmas»: estado vacío («No hay alarmas»), cuadrícula de tarjetas con interruptor
//! naranja, edición al hacer clic, borrado al pasar el cursor y modal completo de alarma.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use clock_core::model::{
    from_12h, sound_index, sound_label, sound_short_label, to_12h, Alarm, ClockData, Weekday,
    SNOOZE_OPTIONS_MIN, SOUNDS,
};
use clock_core::sound;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, Entry, EventControllerMotion, FlowBox, Grid, Image,
    Label, Orientation, Overlay, PolicyType, ScrolledWindow, SelectionMode, Stack, Window,
};
use malus_de_common::config::{DisplaysConfig, MenuBarConfig};
use malus_de_common::i18n::{t, tf};
use malus_de_common::is_spanish_locale;
use malus_de_ui::select::Select;
use malus_de_ui::surface::Pill;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::tokens::{concentric_radius, radius};

use super::time_input::{TimeInput, TimeMode, TimeSize};
use super::ModalParent;

pub struct AlarmsView {
    pub root: Stack,
    grid: FlowBox,
    card_bgs: RefCell<Vec<DrawingArea>>,
    data: Rc<RefCell<ClockData>>,
    on_save: Rc<dyn Fn()>,
    modal_parent: ModalParent,
}

impl AlarmsView {
    pub fn new(
        data: Rc<RefCell<ClockData>>,
        on_save: Rc<dyn Fn()>,
        modal_parent: ModalParent,
    ) -> Rc<Self> {
        let root = Stack::builder().hexpand(true).vexpand(true).build();

        // Estado vacío idéntico a macOS Reloj
        let empty = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .halign(Align::Center)
            .valign(Align::Center)
            .build();
        let icon = Image::builder()
            .icon_name("alarm-symbolic")
            .pixel_size(34)
            .css_classes(["clk-empty-icon"])
            .build();
        let lbl = Label::builder()
            .label(t("clock.no_alarms"))
            .css_classes(["clk-empty-title"])
            .build();
        empty.append(&icon);
        empty.append(&lbl);
        root.add_named(&empty, Some("empty"));

        let grid = FlowBox::builder()
            .selection_mode(SelectionMode::None)
            .column_spacing(14)
            .row_spacing(14)
            .homogeneous(true)
            .max_children_per_line(6)
            .min_children_per_line(1)
            .halign(Align::Start)
            .valign(Align::Start)
            .margin_start(18)
            .margin_end(18)
            .margin_top(14)
            .margin_bottom(18)
            .build();
        let scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .child(&grid)
            .build();
        root.add_named(&scroll, Some("list"));

        let view = Rc::new(Self {
            root,
            grid,
            card_bgs: RefCell::new(Vec::new()),
            data,
            on_save,
            modal_parent,
        });
        view.rebuild();
        view
    }

    pub fn queue_redraw_cards(&self) {
        for bg in self.card_bgs.borrow().iter() {
            bg.queue_draw();
        }
    }

    pub fn rebuild(self: &Rc<Self>) {
        while let Some(c) = self.grid.first_child() {
            self.grid.remove(&c);
        }
        self.card_bgs.borrow_mut().clear();
        let alarms = self.data.borrow().alarms.clone();
        if alarms.is_empty() {
            self.root.set_visible_child_name("empty");
            return;
        }
        self.root.set_visible_child_name("list");

        let clock_24h = MenuBarConfig::load().clock_24h;
        let spanish = is_spanish_locale();

        for alarm in alarms {
            let alarm_id = alarm.id;
            let card = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(4)
                .css_classes(["clk-alarm-card"])
                .build();
            if !alarm.enabled {
                card.add_css_class("off");
            }

            let time_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(3)
                .valign(Align::Baseline)
                .build();
            if clock_24h {
                time_row.append(
                    &Label::builder()
                        .label(format!("{:02}:{:02}", alarm.hour, alarm.minute))
                        .css_classes(["clk-alarm-time"])
                        .build(),
                );
            } else {
                let (h12, ampm) = to_12h(alarm.hour);
                time_row.append(
                    &Label::builder()
                        .label(format!("{h12}:{:02}", alarm.minute))
                        .css_classes(["clk-alarm-time"])
                        .build(),
                );
                time_row.append(
                    &Label::builder()
                        .label(ampm)
                        .valign(Align::End)
                        .css_classes(["clk-alarm-ampm"])
                        .build(),
                );
            }
            card.append(&time_row);

            let title_text = if alarm.label.trim().is_empty() {
                t("clock.alarm_default_label").to_string()
            } else {
                alarm.label.clone()
            };
            card.append(
                &Label::builder()
                    .label(&title_text)
                    .xalign(0.0)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .css_classes(["clk-alarm-label"])
                    .build(),
            );

            let rep = alarm.repeat_summary(spanish);
            if !rep.is_empty() {
                card.append(
                    &Label::builder()
                        .label(&rep)
                        .xalign(0.0)
                        .ellipsize(gtk4::pango::EllipsizeMode::End)
                        .css_classes(["clk-alarm-repeat"])
                        .build(),
                );
            }

            let sound_text = tf(
                "clock.alarm_sound_line",
                &[("sound", &sound_short_label(&alarm.sound, spanish))],
            );
            card.append(
                &Label::builder()
                    .label(&sound_text)
                    .xalign(0.0)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .css_classes(["clk-alarm-sound"])
                    .build(),
            );

            let sw = MacSwitch::builder()
                .active(alarm.enabled)
                .halign(Align::Start)
                .valign(Align::End)
                .build();
            sw.widget().set_margin_top(6);
            {
                let data = self.data.clone();
                let on_save = self.on_save.clone();
                let card_c = card.clone();
                sw.connect_state_set(move |_, active| {
                    if let Some(a) = data.borrow_mut().alarms.iter_mut().find(|a| a.id == alarm_id) {
                        a.enabled = active;
                    }
                    if active {
                        card_c.remove_css_class("off");
                    } else {
                        card_c.add_css_class("off");
                    }
                    on_save();
                    glib::Propagation::Proceed
                });
            }
            card.append(sw.widget());

            // Clic en la tarjeta (fuera del interruptor) abre la edición.
            {
                let click = gtk4::GestureClick::new();
                let view = Rc::downgrade(self);
                let sw_w = sw.widget().clone();
                let card_c = card.clone();
                click.connect_released(move |_, _, x, y| {
                    if let Some(b) = sw_w.compute_bounds(&card_c) {
                        if x >= f64::from(b.x())
                            && x <= f64::from(b.x() + b.width())
                            && y >= f64::from(b.y())
                            && y <= f64::from(b.y() + b.height())
                        {
                            return;
                        }
                    }
                    if let Some(v) = view.upgrade() {
                        let existing = v.data.borrow().alarms.iter().find(|a| a.id == alarm_id).cloned();
                        if let Some(a) = existing {
                            v.open_editor(Some(a));
                        }
                    }
                });
                card.add_controller(click);
            }

            // Botón × al pasar el cursor
            let del = Button::builder()
                .label("×")
                .has_frame(false)
                .halign(Align::End)
                .valign(Align::Start)
                .tooltip_text(t("clock.delete_alarm"))
                .css_classes(["clk-card-del"])
                .visible(false)
                .build();
            {
                let view = Rc::downgrade(self);
                del.connect_clicked(move |_| {
                    if let Some(v) = view.upgrade() {
                        v.data.borrow_mut().alarms.retain(|a| a.id != alarm_id);
                        (v.on_save)();
                        v.rebuild();
                    }
                });
            }

            let hovered = Rc::new(Cell::new(false));
            let bg = DrawingArea::builder()
                .can_target(false)
                .hexpand(true)
                .vexpand(true)
                .build();
            {
                let hovered = hovered.clone();
                bg.set_draw_func(move |area, cr, w, h| {
                    let (wf, hf) = (w as f64, h as f64);
                    if wf < 2.0 || hf < 2.0 {
                        return;
                    }
                    let dark = malus_de_ui::glass::widget_is_dark(area);
                    let win_r = DisplaysConfig::current_window_corner_radius();
                    let r = concentric_radius(win_r, 18.0, hf);
                    let fill_a = if hovered.get() { 0.09 } else { 0.06 };
                    malus_de_ui::shape::squircle(cr, 0.0, 0.0, wf, hf, r);
                    if dark {
                        cr.set_source_rgba(1.0, 1.0, 1.0, fill_a);
                    } else {
                        cr.set_source_rgba(0.0, 0.0, 0.0, fill_a);
                    }
                    let _ = cr.fill();
                    malus_de_ui::shape::squircle(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, (r - 0.5).max(0.0));
                    if dark {
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.075);
                    } else {
                        cr.set_source_rgba(0.0, 0.0, 0.0, 0.07);
                    }
                    cr.set_line_width(1.0);
                    let _ = cr.stroke();
                });
            }

            let ov = Overlay::new();
            ov.set_child(Some(&bg));
            ov.add_overlay(&card);
            ov.set_measure_overlay(&card, true);
            ov.add_overlay(&del);
            let motion = EventControllerMotion::new();
            let (del_e, bg_e, hov_e) = (del.clone(), bg.clone(), hovered.clone());
            motion.connect_enter(move |_, _, _| {
                del_e.set_visible(true);
                hov_e.set(true);
                bg_e.queue_draw();
            });
            let (del_l, bg_l, hov_l) = (del.clone(), bg.clone(), hovered.clone());
            motion.connect_leave(move |_| {
                del_l.set_visible(false);
                hov_l.set(false);
                bg_l.queue_draw();
            });
            ov.add_controller(motion);

            self.card_bgs.borrow_mut().push(bg);
            self.grid.insert(&ov, -1);
        }
    }

    pub fn open_editor(self: &Rc<Self>, editing: Option<Alarm>) {
        let clock_24h = MenuBarConfig::load().clock_24h;
        let spanish = is_spanish_locale();

        let (init_h, init_m) = match &editing {
            Some(a) => (a.hour, a.minute),
            None => glib::DateTime::now_local()
                .map(|d| (d.hour() as u8, d.minute() as u8))
                .unwrap_or((7, 0)),
        };
        let (h_field, init_pm) = if clock_24h {
            (init_h, false)
        } else {
            let (h12, suf) = to_12h(init_h);
            (h12, suf == "pm")
        };

        let dialog = Window::builder()
            .modal(true)
            .decorated(false)
            .resizable(false)
            .default_width(368)
            .title(t("clock.tab_alarms"))
            .transient_for(&self.modal_parent.window)
            .css_classes(["clk-dialog"])
            .build();

        let modal = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(20)
            .margin_end(20)
            .build();

        // Selector de hora centrado
        let time_input = TimeInput::new(TimeMode::Alarm { clock_24h }, TimeSize::Medium, [h_field, init_m, 0]);
        modal.append(&time_input.widget);

        // am / pm (solo en 12h)
        let is_pm = Rc::new(Cell::new(init_pm));
        if !clock_24h {
            let ampm_box = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .halign(Align::Center)
                .spacing(2)
                .css_classes(["clk-ampm-box"])
                .build();
            let am_btn = Button::builder().label("am").has_frame(false).css_classes(["clk-ampm-btn"]).build();
            let pm_btn = Button::builder().label("pm").has_frame(false).css_classes(["clk-ampm-btn"]).build();
            let sync_ampm = {
                let (am, pm, is_pm) = (am_btn.clone(), pm_btn.clone(), is_pm.clone());
                Rc::new(move || {
                    if is_pm.get() {
                        am.remove_css_class("active");
                        pm.add_css_class("active");
                    } else {
                        pm.remove_css_class("active");
                        am.add_css_class("active");
                    }
                })
            };
            sync_ampm();
            {
                let (is_pm, sync) = (is_pm.clone(), sync_ampm.clone());
                am_btn.connect_clicked(move |_| {
                    is_pm.set(false);
                    sync();
                });
            }
            {
                let (is_pm, sync) = (is_pm.clone(), sync_ampm.clone());
                pm_btn.connect_clicked(move |_| {
                    is_pm.set(true);
                    sync();
                });
            }
            ampm_box.append(&am_btn);
            ampm_box.append(&pm_btn);
            modal.append(&ampm_box);
        }

        // Formulario alineado a 2 columnas (como macOS Reloj)
        let form = Grid::builder()
            .column_spacing(10)
            .row_spacing(10)
            .margin_top(6)
            .build();

        // Fila 0: Repetir (D L M M J V S)
        form.attach(
            &Label::builder()
                .label(t("clock.repeat"))
                .xalign(1.0)
                .css_classes(["clk-field-label"])
                .build(),
            0,
            0,
            1,
            1,
        );
        let repeat_days = Rc::new(RefCell::new(
            editing.as_ref().map(|a| a.repeat.clone()).unwrap_or_default(),
        ));
        let days_row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(5).build();
        for day in Weekday::ALL {
            let b = Button::builder()
                .label(day.letter(spanish))
                .has_frame(false)
                .css_classes(["clk-day-btn"])
                .build();
            if repeat_days.borrow().contains(&day) {
                b.add_css_class("active");
            }
            let days = repeat_days.clone();
            b.connect_clicked(move |btn| {
                let mut d = days.borrow_mut();
                if let Some(pos) = d.iter().position(|x| *x == day) {
                    d.remove(pos);
                    btn.remove_css_class("active");
                } else {
                    d.push(day);
                    btn.add_css_class("active");
                }
            });
            days_row.append(&b);
        }
        form.attach(&days_row, 1, 0, 1, 1);

        // Fila 1: Etiqueta
        form.attach(
            &Label::builder()
                .label(t("clock.label"))
                .xalign(1.0)
                .css_classes(["clk-field-label"])
                .build(),
            0,
            1,
            1,
            1,
        );
        let label_entry = Entry::builder()
            .placeholder_text(t("clock.alarm_default_label"))
            .text(editing.as_ref().map(|a| a.label.as_str()).unwrap_or(""))
            .hexpand(true)
            .css_classes(["clk-field-entry"])
            .build();
        let label_field = malus_de_ui::field::wrap(&label_entry, Some(radius::FIELD));
        form.attach(&label_field, 1, 1, 1, 1);

        // Fila 2: Sonido
        form.attach(
            &Label::builder()
                .label(t("clock.sound"))
                .xalign(1.0)
                .css_classes(["clk-field-label"])
                .build(),
            0,
            2,
            1,
            1,
        );
        let init_sound = editing
            .as_ref()
            .map(|a| a.sound.clone())
            .unwrap_or_else(|| self.data.borrow().last_alarm_sound.clone());
        let chosen_sound = Rc::new(RefCell::new(init_sound.clone()));
        let sound_labels: Vec<&str> = SOUNDS.iter().map(|s| sound_label(s.id, spanish)).collect();
        let sound_select = Select::wide(&sound_labels, sound_index(&init_sound) as u32);
        {
            let chosen = chosen_sound.clone();
            sound_select.connect_changed(move |idx| {
                if let Some(def) = SOUNDS.get(idx as usize) {
                    *chosen.borrow_mut() = def.id.to_string();
                    sound::preview(def.id);
                }
            });
        }
        form.attach(sound_select.widget(), 1, 2, 1, 1);

        // Fila 3: Posponer checkbox
        let snooze_check = malus_de_ui::checkbox::new(
            t("clock.snooze"),
            editing.as_ref().map(|a| a.snooze).unwrap_or(true),
        );
        form.attach(&snooze_check, 1, 3, 1, 1);

        // Fila 4: Posponer por
        let snooze_lbl = Label::builder()
            .label(t("clock.snooze_for"))
            .xalign(1.0)
            .css_classes(["clk-field-label"])
            .build();
        form.attach(&snooze_lbl, 0, 4, 1, 1);
        let init_snooze = editing.as_ref().map(|a| a.snooze_minutes).unwrap_or(9);
        let snooze_idx = SNOOZE_OPTIONS_MIN
            .iter()
            .position(|&m| m == init_snooze)
            .unwrap_or(2);
        let snooze_strs: Vec<String> = SNOOZE_OPTIONS_MIN.iter().map(|m| format!("{m} min")).collect();
        let snooze_refs: Vec<&str> = snooze_strs.iter().map(String::as_str).collect();
        let snooze_select = Select::new(&snooze_refs, snooze_idx as u32);
        let snooze_min = Rc::new(Cell::new(SNOOZE_OPTIONS_MIN[snooze_idx]));
        {
            let snooze_min = snooze_min.clone();
            snooze_select.connect_changed(move |idx| {
                if let Some(&m) = SNOOZE_OPTIONS_MIN.get(idx as usize) {
                    snooze_min.set(m);
                }
            });
        }
        let snooze_wrap = GtkBox::builder().halign(Align::Start).build();
        snooze_wrap.append(snooze_select.widget());
        form.attach(&snooze_wrap, 1, 4, 1, 1);

        {
            let w = snooze_select.widget().clone();
            let l = snooze_lbl.clone();
            let sync = move |on: bool| {
                w.set_sensitive(on);
                l.set_sensitive(on);
            };
            sync(snooze_check.is_active());
            snooze_check.connect_toggled(move |c| sync(c.is_active()));
        }

        modal.append(&form);

        // Botones Cancelar / Guardar
        let foot = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::End)
            .margin_top(10)
            .build();
        let (cancel_pill, cancel_btn) = malus_de_ui::button::pill(t("common.cancel"), Pill::Soft);
        let (save_pill, save_btn) = malus_de_ui::button::pill(t("common.save"), Pill::Accent);
        foot.append(&cancel_pill);
        foot.append(&save_pill);
        modal.append(&foot);
        dialog.set_child(Some(&modal));

        dialog.connect_close_request(|_| {
            sound::stop_all();
            glib::Propagation::Proceed
        });

        let dlg_w = dialog.downgrade();
        let dismiss: Rc<dyn Fn()> = Rc::new(move || {
            sound::stop_all();
            if let Some(d) = dlg_w.upgrade() {
                d.close();
            }
        });
        {
            let dismiss = dismiss.clone();
            cancel_btn.connect_clicked(move |_| dismiss());
        }
        malus_de_ui::modal::keys(&dialog, Some(&save_btn));
        {
            let view = Rc::downgrade(self);
            let dismiss = dismiss.clone();
            let edit_id = editing.map(|a| a.id);
            let ti = time_input.clone();
            save_btn.connect_clicked(move |_| {
                let Some(v) = view.upgrade() else { return };
                let [hv, mv, _] = ti.values();
                let hour24 = if clock_24h {
                    hv.min(23)
                } else {
                    from_12h(hv, is_pm.get())
                };
                let label = label_entry.text().trim().to_string();
                let sound_id = chosen_sound.borrow().clone();
                let mut repeat = repeat_days.borrow().clone();
                repeat.sort();
                repeat.dedup();
                let snooze = snooze_check.is_active();
                let snooze_minutes = snooze_min.get();

                {
                    let mut d = v.data.borrow_mut();
                    d.last_alarm_sound = sound_id.clone();
                    if let Some(id) = edit_id {
                        if let Some(a) = d.alarms.iter_mut().find(|a| a.id == id) {
                            a.hour = hour24;
                            a.minute = mv.min(59);
                            a.enabled = true;
                            a.label = label;
                            a.repeat = repeat;
                            a.sound = sound_id;
                            a.snooze = snooze;
                            a.snooze_minutes = snooze_minutes;
                        }
                    } else {
                        let id = d.alloc_id();
                        d.alarms.push(Alarm {
                            id,
                            hour: hour24,
                            minute: mv.min(59),
                            enabled: true,
                            label,
                            repeat,
                            sound: sound_id,
                            snooze,
                            snooze_minutes,
                        });
                    }
                    d.alarms.sort_by_key(|a| (a.hour, a.minute, a.id));
                }
                (v.on_save)();
                v.rebuild();
                dismiss();
            });
        }
        self.modal_parent.scrim.present(&dialog);
        time_input.widget.grab_focus();
    }
}
