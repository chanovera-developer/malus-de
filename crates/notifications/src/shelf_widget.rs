//! Soltar cosas en el widget de la bandeja de paso, y sacarlas arrastrando. Es igual en el escritorio y en
//! el centro de notificaciones: la vista es de todos los widgets, y aquí se mira si debajo hay uno de estos.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, DropTargetAsync};
use malus_de_common::shelf::ShelfItem;
use malus_de_common::widgets::WidgetKind;
use malus_de_shelf::{drag, hub::hub};
use malus_de_widgets::paint::Action;
use malus_de_widgets::WidgetView;

/// Lo que se coge de `view` en ese punto: vacío si ahí no hay nada que sacar.
pub fn grabbed(view: &WidgetView, x: f64, y: f64) -> Vec<ShelfItem> {
    let Some(Action::Shelf { take }) = view.action_at(x, y) else { return Vec::new() };
    hub().items().iter().filter(|i| take.contains(&i.id)).cloned().collect()
}

/// Dónde está sobre `widget` lo que se arrastra.
fn pointer_in(widget: &gtk4::Widget, drop: &gdk::Drop) -> Option<(f64, f64)> {
    let native = widget.native()?;
    let (x, y, _) = drop.surface().device_position(&drop.device())?;
    let (left, top) = native.surface_transform();
    let at = gtk4::graphene::Point::new((x - left) as f32, (y - top) as f32);
    let at = native.compute_point(widget, &at)?;
    Some((f64::from(at.x()), f64::from(at.y())))
}

/// `widget_at` dice qué widget hay en un punto de la vista, y dónde dentro de él; nada si ahora no se
/// puede usar.
pub fn connect(host: &impl IsA<gtk4::Widget>, widget_at: impl Fn(f64, f64) -> Option<(WidgetView, f64, f64)> + 'static) {
    let widget_at = Rc::new(widget_at);
    let find = widget_at.clone();
    host.add_controller(drag::drag_source(move |x, y| find(x, y).map(|(v, x, y)| grabbed(&v, x, y)).unwrap_or_default()));

    let lit: Rc<RefCell<Option<WidgetView>>> = Rc::default();
    let light = {
        let lit = lit.clone();
        move |next: Option<WidgetView>| {
            if let Some(old) = lit.take() {
                old.set_lit(false);
            }
            if let Some(view) = &next {
                view.set_lit(true);
            }
            *lit.borrow_mut() = next;
        }
    };
    let over = move |x: f64, y: f64| widget_at(x, y).map(|w| w.0).filter(|v| v.item().kind == WidgetKind::Shelf);
    let target = DropTargetAsync::new(None, gdk::DragAction::COPY);
    target.connect_accept(|_, drop| drag::accepts(drop));
    let (find, show) = (over.clone(), light.clone());
    let hover = move |x: f64, y: f64| {
        let view = find(x, y);
        let action = if view.is_some() { gdk::DragAction::COPY } else { gdk::DragAction::empty() };
        show(view);
        action
    };
    let enter = hover.clone();
    target.connect_drag_enter(move |target, drop, x, y| {
        // GTK da (0, 0) al entrar en la ventana. Si el puntero entra de un salto y se para, no hay otro aviso.
        let (x, y) = target.widget().and_then(|w| pointer_in(&w, drop)).unwrap_or((x, y));
        enter(x, y)
    });
    target.connect_drag_motion(move |_, _, x, y| hover(x, y));
    let show = light.clone();
    target.connect_drag_leave(move |_, _| show(None));
    target.connect_drop(move |_, drop, x, y| {
        light(None);
        if over(x, y).is_none() {
            return false;
        }
        drag::receive(drop, |_| {});
        true
    });
    host.add_controller(target);
}
