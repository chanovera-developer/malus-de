//! Firmas: dibujarlas con el ratón, el panel táctil o el lápiz, y ordenarlas.

use super::dialogs::Sheet;
use super::markup::signature_picture;
use super::widgets;
use super::window::Win;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, DrawingArea, Orientation};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::Pill;
use preview_core::annot::{Annot, Kind, Style};
use preview_core::geom::Rect;
use preview_core::settings::Signature;
use std::cell::RefCell;
use std::rc::Rc;

type Strokes = Vec<Vec<(f64, f64, f64)>>;

const W: i32 = 440;
const H: i32 = 170;

/// De puntos del recuadro a una firma con su marco justo.
fn build(name: String, strokes: &Strokes) -> Option<Signature> {
    let b = Rect::bounding(strokes.iter().flatten().map(|p| (p.0, p.1)))?;
    if b.w < 12.0 && b.h < 12.0 {
        return None;
    }
    let (w, h) = (b.w.max(4.0), b.h.max(4.0));
    let strokes = strokes.iter().map(|s| s.iter().map(|p| ((p.0 - b.x) / w, (p.1 - b.y) / h, p.2)).collect()).collect();
    Some(Signature { name, strokes, aspect: w / h })
}

pub fn show(win: &Rc<Win>) {
    let s = Sheet::new(Some(win), &win.app, t("preview.signature_title"), t("preview.signature_body"), W + 40);
    let strokes: Rc<RefCell<Strokes>> = Rc::default();
    let area = DrawingArea::builder().content_width(W).content_height(H).css_classes(["pv-sign-area"]).build();
    area.set_cursor_from_name(Some("crosshair"));
    let st = strokes.clone();
    area.set_draw_func(move |a, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, 12.0);
        // Papel blanco también en modo oscuro: la firma va en negro.
        cr.set_source_rgb(0.99, 0.99, 0.985);
        let _ = cr.fill();
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.22);
        cr.set_line_width(1.0);
        cr.move_to(28.0, h * 0.74);
        cr.line_to(w - 28.0, h * 0.74);
        let _ = cr.stroke();
        let _ = a;
        if let Some(sig) = build(String::new(), &st.borrow()) {
            let b = Rect::bounding(st.borrow().iter().flatten().map(|p| (p.0, p.1))).unwrap_or_default();
            let style = Style { stroke: Some((0.0, 0.0, 0.0, 1.0)), width: 3.0, ..Style::default() };
            let mut an = Annot::new(Kind::Draw, Rect::new(b.x, b.y, b.w.max(4.0), b.h.max(4.0)), &style);
            an.strokes = sig.strokes;
            an.draw(cr, (w, h), None);
        }
    });
    let pen: Rc<std::cell::Cell<f64>> = Rc::new(std::cell::Cell::new(-1.0));
    let stylus = gtk4::GestureStylus::new();
    let p = pen.clone();
    stylus.connect_motion(move |g, _, _| p.set(g.axis(gtk4::gdk::AxisUse::Pressure).unwrap_or(-1.0)));
    area.add_controller(stylus);
    let drag = gtk4::GestureDrag::new();
    let last = Rc::new(std::cell::Cell::new((0.0, 0.0, 0i64, 1.0)));
    let (st, ar, la) = (strokes.clone(), area.clone(), last.clone());
    drag.connect_drag_begin(move |_, x, y| {
        st.borrow_mut().push(vec![(x, y, 0.8)]);
        la.set((x, y, glib::monotonic_time(), 0.8));
        ar.queue_draw();
    });
    let (st, ar) = (strokes.clone(), area.clone());
    drag.connect_drag_update(move |g, dx, dy| {
        let Some((x0, y0)) = g.start_point() else { return };
        let (x, y) = ((x0 + dx).clamp(2.0, f64::from(W) - 2.0), (y0 + dy).clamp(2.0, f64::from(H) - 2.0));
        let (lx, ly, lt, lw) = last.get();
        let now = glib::monotonic_time();
        let d = (x - lx).hypot(y - ly);
        if d < 1.2 {
            return;
        }
        // Rápido, fino; despacio, grueso. Con lápiz manda la presión.
        let speed = d / ((now - lt).max(1000) as f64 / 1000.0);
        let want = if pen.get() >= 0.0 { 0.35 + pen.get() * 1.1 } else { (1.35 - speed * 0.35).clamp(0.45, 1.3) };
        let w = lw + (want - lw) * 0.3;
        last.set((x, y, now, w));
        if let Some(s) = st.borrow_mut().last_mut() {
            s.push((x, y, w));
        }
        ar.queue_draw();
    });
    area.add_controller(drag);
    s.body.append(&area);
    let (st, ar) = (strokes.clone(), area.clone());
    s.button(t("preview.signature_clear"), Pill::Soft, move || {
        st.borrow_mut().clear();
        ar.queue_draw();
        false
    });
    s.cancel();
    let w = win.clone();
    let b = s.button(t("preview.signature_done"), Pill::Accent, move || {
        let n = w.app.settings.borrow().signatures.len() + 1;
        let Some(sig) = build(tf("preview.signature_n", &[("n", &n.to_string())]), &strokes.borrow()) else {
            w.toast.show(t("preview.signature_empty"));
            return false;
        };
        w.app.set(|s| s.signatures.push(sig));
        w.app.refresh_menu();
        // Quien crea una firma quiere ponerla.
        if w.canvas.with_doc(|d| d.allows(preview_core::poppler::PERM_ANNOTATE)).unwrap_or(false) && !w.canvas.is_model() {
            w.add_signature(n - 1);
        }
        true
    });
    s.open(Some(win), &b);
}

/// «Gestionar firmas…».
pub fn manage(win: &Rc<Win>) {
    let s = Sheet::new(Some(win), &win.app, t("preview.signatures_title"), t("preview.signatures_body"), 420);
    let list = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).build();
    fill(win, &list);
    s.body.append(&list);
    let w = win.clone();
    s.button(t("preview.create_signature"), Pill::Soft, move || {
        let w = w.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(180), move || show(&w));
        true
    });
    let b = s.button(t("common.ok"), Pill::Accent, || true);
    s.open(Some(win), &b);
}

fn fill(win: &Rc<Win>, list: &GtkBox) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    let sigs = win.app.settings.borrow().signatures.clone();
    if sigs.is_empty() {
        list.append(&widgets::para(t("preview.no_signatures"), "pv-empty", 50));
    }
    for (i, sig) in sigs.iter().enumerate() {
        let row = GtkBox::builder().spacing(10).css_classes(["pv-sign-row"]).build();
        row.append(&signature_picture(sig, 130, 46));
        let (field, e) = widgets::entry(&sig.name, 18);
        field.set_valign(gtk4::Align::Center);
        field.set_hexpand(true);
        let app = win.app.clone();
        e.connect_changed(move |e| {
            let n = e.text().to_string();
            app.set(|s| {
                if let Some(x) = s.signatures.get_mut(i) {
                    x.name = n;
                }
            });
            app.refresh_menu();
        });
        row.append(&field);
        let del = Button::builder().icon_name("user-trash-symbolic").has_frame(false).valign(gtk4::Align::Center).tooltip_text(t("preview.delete_signature")).css_classes(["pv-mini"]).build();
        let (w, l) = (win.clone(), list.downgrade());
        del.connect_clicked(move |_| {
            w.app.set(|s| {
                if i < s.signatures.len() {
                    s.signatures.remove(i);
                }
            });
            w.app.refresh_menu();
            let (w, l) = (w.clone(), l.clone());
            glib::idle_add_local_once(move || {
                if let Some(l) = l.upgrade() {
                    fill(&w, &l);
                }
            });
        });
        row.append(&del);
        list.append(&row);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_signature_is_stored_relative_to_its_frame() {
        let s = super::build("a".into(), &vec![vec![(10.0, 20.0, 1.0), (110.0, 70.0, 1.0)]]).unwrap();
        assert_eq!((s.strokes[0][0].0, s.strokes[0][1].1, s.aspect), (0.0, 1.0, 2.0));
        assert!(super::build("a".into(), &vec![vec![(1.0, 1.0, 1.0), (2.0, 2.0, 1.0)]]).is_none(), "un punto no es una firma");
    }
}
