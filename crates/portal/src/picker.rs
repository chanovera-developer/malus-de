//! GTK vive en un proceso aparte para que Request.Close también cierre el selector.
use gtk4::{glib, prelude::*, Button, DropDown, Label, Orientation, SpinButton, Window};
use malus_de_common::screencast::{Selection, Source};

fn choices(sources: &[Source], types: u32) -> Vec<(String, usize, bool)> {
    let mut items = Vec::new();
    for (i, source) in sources.iter().enumerate() {
        let label = source.label.replace(['\n', '\r'], " ");
        match source.monitor {
            Some([w, h]) if types & 1 != 0 => {
                items.push((format!("Pantalla · {label}   {w} × {h}"), i, false));
                items.push((format!("Área de {label}   {w} × {h}"), i, true));
            }
            None if types & 2 != 0 => items.push((format!("Ventana · {label}"), i, false)),
            _ => {}
        }
    }
    items
}

pub fn run() -> anyhow::Result<()> {
    let (app, types, sources): (String, u32, Vec<Source>) = serde_json::from_reader(std::io::stdin())?;
    let items = choices(&sources, types);
    anyhow::ensure!(!items.is_empty(), "No hay fuentes disponibles");
    gtk4::init()?;
    let dialog = Window::builder().title("Compartir pantalla").modal(true)
        .default_width(480).resizable(false).build();
    let body = gtk4::Box::new(Orientation::Vertical, 14);
    dialog.set_child(Some(&body));
    body.set_margin_top(20);
    body.set_margin_bottom(20);
    body.set_margin_start(20);
    body.set_margin_end(20);
    let who = if app.is_empty() { "Una aplicación".to_owned() } else { app };
    let prompt = Label::new(Some(&format!("{who} quiere ver tu pantalla")));
    prompt.add_css_class("title-3");
    body.append(&prompt);
    let names: Vec<_> = items.iter().map(|v| v.0.as_str()).collect();
    let list = DropDown::from_strings(&names);
    body.append(&list);
    let grid = gtk4::Grid::builder().column_spacing(12).row_spacing(8).build();
    let fields = ["X", "Y", "Ancho", "Alto"].map(|name| {
        let spin = SpinButton::with_range(0., 65535., 1.);
        spin.set_tooltip_text(Some(name));
        spin
    });
    for (i, field) in fields.iter().enumerate() {
        grid.attach(&Label::new(field.tooltip_text().as_deref()), i as i32, 0, 1, 1);
        grid.attach(field, i as i32, 1, 1, 1);
    }
    let preview = gtk4::DrawingArea::builder().content_width(400).content_height(180)
        .tooltip_text("Arrastra para marcar un área en la pantalla").build();
    body.append(&preview);
    body.append(&grid);
    let bounds = std::rc::Rc::new(std::cell::Cell::new([1, 1]));
    let dimensions = bounds.clone();
    let controls = fields.clone();
    preview.set_draw_func(move |_, cr, width, height| {
        let [w, h] = dimensions.get();
        cr.scale(width as f64 / w as f64, height as f64 / h as f64);
        cr.set_source_rgb(0.16, 0.18, 0.22);
        let _ = cr.paint();
        let [x, y, w, h] = controls.each_ref().map(|f| f.value());
        cr.rectangle(x, y, w, h);
        cr.set_source_rgb(0.16, 0.50, 0.94);
        let _ = cr.fill();
    });
    for field in &fields {
        let weak = preview.downgrade();
        field.connect_value_changed(move |_| {
            if let Some(area) = weak.upgrade() { area.queue_draw(); }
        });
    }
    let drag = gtk4::GestureDrag::new();
    let controls = fields.clone();
    let dimensions = bounds.clone();
    drag.connect_drag_update(move |gesture, dx, dy| {
        let Some(area) = gesture.widget() else { return };
        let Some((x, y)) = gesture.start_point() else { return };
        let [w, h] = dimensions.get();
        let px = |v: f64| (v / area.width() as f64).clamp(0., 1.) * w as f64;
        let py = |v: f64| (v / area.height() as f64).clamp(0., 1.) * h as f64;
        let (x1, y1, x2, y2) = (px(x).round(), py(y).round(), px(x+dx).round(), py(y+dy).round());
        for (field, value) in controls.iter().zip([x1.min(x2), y1.min(y2), (x1-x2).abs(), (y1-y2).abs()]) {
            field.set_value(value);
        }
    });
    preview.add_controller(drag);
    body.append(&Label::new(Some("Puedes detener la transmisión desde la barra superior.")));
    let dims: Vec<_> = items.iter().map(|(_, i, crop)| {
        sources[*i].monitor.filter(|_| *crop)
    }).collect();
    let inputs = fields.clone();
    let update = move |list: &DropDown| {
        let size = dims[list.selected() as usize];
        grid.set_visible(size.is_some());
        preview.set_visible(size.is_some());
        if let Some([w, h]) = size {
            bounds.set([w, h]);
            preview.set_content_height((420 * h / w.max(1)).clamp(100, 280));
            preview.queue_draw();
            for (field, value) in inputs.iter().zip([0, 0, w / 2, h / 2]) {
                field.set_value(value.into());
            }
        }
    };
    update(&list);
    list.connect_selected_notify(update);
    let actions = gtk4::Box::new(Orientation::Horizontal, 8);
    actions.set_halign(gtk4::Align::End);
    let cancel = Button::with_label("Cancelar");
    let share = Button::with_label("Compartir");
    share.add_css_class("suggested-action");
    actions.append(&cancel);
    actions.append(&share);
    body.append(&actions);
    let main = glib::MainLoop::new(None, false);
    let done = main.clone();
    dialog.connect_close_request(move |_| {
        done.quit();
        glib::Propagation::Proceed
    });
    let done = main.clone();
    cancel.connect_clicked(move |_| done.quit());
    let done = main.clone();
    share.connect_clicked(move |_| {
        let (_, index, crop) = items[list.selected() as usize];
        let area = crop.then(|| fields.each_ref().map(|f| f.value_as_int()));
        let selection = Selection { index, area };
        if sources[index].monitor.is_some_and(|size| selection.region(size).is_none()) {
            prompt.set_label("El área debe quedar dentro de la pantalla");
            return;
        }
        let _ = serde_json::to_writer(std::io::stdout(), &selection);
        done.quit();
    });
    dialog.present();
    cancel.grab_focus();
    main.run();
    Ok(())
}

#[test]
fn respect_requested_types() {
    let sources = [
        Source { label: "DP".into(), monitor: Some([800, 600]) },
        Source { label: "Editor".into(), monitor: None },
    ];
    assert_eq!(choices(&sources, 1).len(), 2);
    assert_eq!(choices(&sources, 2)[0].1, 1);
    assert_eq!(choices(&sources, 3).len(), 3);
    assert!(choices(&sources, 4).is_empty());
}
