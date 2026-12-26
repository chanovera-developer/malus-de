//! Diálogos de la ventana. Todos comparten armazón: título, texto, contenido y pie.

use super::markup::Mode;
use super::save::{As, Snapshot};
use super::widgets::{self, Form};
use super::window::Win;
use super::AppRc;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Orientation, Window};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::button;
use malus_de_ui::select::Select;
use malus_de_ui::surface::Pill;
use preview_core::document::{DocKind, Protection, Source};
use preview_core::model::export::ModelFormat;
use preview_core::pdf::{Options, Tone};
use preview_core::poppler::{PERM_ANNOTATE, PERM_ASSEMBLE, PERM_COPY, PERM_FORMS, PERM_MODIFY, PERM_PRINT};
use preview_core::raster::ImageFormat;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

const MARGIN: i32 = 20;

/// Diálogo a medio montar: se llena `body` y se abre con [`Sheet::open`].
pub struct Sheet {
    pub window: Window,
    pub body: GtkBox,
    foot: GtkBox,
    root: GtkBox,
}

impl Sheet {
    pub fn new(win: Option<&Rc<Win>>, app: &AppRc, title: &str, text: &str, width: i32) -> Self {
        let window = Window::builder().modal(true).decorated(false).resizable(false).default_width(width).title(title).css_classes(["pv-dialog"]).build();
        window.set_application(Some(&app.gtk));
        if let Some(w) = win {
            window.set_transient_for(Some(&w.window));
        }
        let root = GtkBox::builder().orientation(Orientation::Vertical).margin_start(MARGIN).margin_end(MARGIN).margin_top(18).margin_bottom(16).build();
        let chars = ((width - MARGIN * 2) / 7).max(24);
        if !title.is_empty() {
            root.append(&widgets::para(title, "pv-dialog-title", chars));
        }
        if !text.is_empty() {
            let l = widgets::para(text, "pv-dialog-text", chars);
            l.set_margin_top(6);
            root.append(&l);
        }
        let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(9).margin_top(12).build();
        root.append(&body);
        let foot = GtkBox::builder().spacing(8).halign(Align::End).margin_top(16).build();
        window.set_child(Some(&root));
        Self { window, body, foot, root }
    }

    /// Botón del pie. `f` dice si se cierra.
    pub fn button(&self, text: &str, look: Pill, f: impl Fn() -> bool + 'static) -> Button {
        let (pill, b) = button::pill(text, look);
        let w = self.window.downgrade();
        b.connect_clicked(move |_| {
            if f() {
                if let Some(w) = w.upgrade() {
                    w.close();
                }
            }
        });
        self.foot.append(&pill);
        b
    }

    pub fn cancel(&self) {
        self.button(t("common.cancel"), Pill::Soft, || true);
    }

    pub fn open(self, win: Option<&Rc<Win>>, default: &Button) {
        if self.body.first_child().is_none() {
            self.body.set_visible(false);
        }
        self.root.append(&self.foot);
        malus_de_ui::modal::keys(&self.window, Some(default));
        match win {
            Some(w) => w.scrim.present(&self.window),
            None => self.window.present(),
        }
        if self.body.first_child().is_none() {
            default.grab_focus();
        }
    }
}

pub fn alert(win: Option<&Rc<Win>>, app: &AppRc, title: &str, text: &str) {
    let win = win.filter(|w| w.window.is_visible());
    // Sin ventana, la app no debe acabar antes de que se lea.
    let hold = RefCell::new(Some(app.gtk.hold()));
    let s = Sheet::new(win, app, title, text, 400);
    let ok = s.button(t("common.ok"), Pill::Accent, || true);
    s.window.connect_close_request(move |_| {
        hold.borrow_mut().take();
        glib::Propagation::Proceed
    });
    s.open(win, &ok);
}

pub fn confirm(win: &Rc<Win>, title: &str, text: &str, yes: &str, destructive: bool, f: impl Fn() + 'static) {
    let s = Sheet::new(Some(win), &win.app, title, text, 420);
    s.cancel();
    let b = s.button(yes, if destructive { Pill::Destructive } else { Pill::Accent }, move || {
        f();
        true
    });
    s.open(Some(win), &b);
}

/// Guardar, no guardar o cancelar (`None`).
pub fn save_changes(win: &Rc<Win>, title: &str, text: &str, f: impl FnOnce(Option<bool>) + 'static) {
    let s = Sheet::new(Some(win), &win.app, title, text, 460);
    let f = Rc::new(RefCell::new(Some(f)));
    let answer = Rc::new(Cell::new(None));
    let set = |v: Option<bool>| {
        let a = answer.clone();
        move || {
            a.set(v);
            true
        }
    };
    s.button(t("preview.dont_save"), Pill::Soft, set(Some(false)));
    s.button(t("common.cancel"), Pill::Soft, set(None));
    let b = s.button(t("common.save"), Pill::Accent, set(Some(true)));
    s.window.connect_close_request(move |_| {
        if let Some(f) = f.borrow_mut().take() {
            let a = answer.get();
            // Con el diálogo ya cerrado: lo siguiente puede abrir otro.
            glib::idle_add_local_once(move || f(a));
        }
        glib::Propagation::Proceed
    });
    s.open(Some(win), &b);
}

/// Pide un texto. `f` devuelve el error que enseñar o `None` si vale.
pub fn ask_text(win: &Rc<Win>, title: &str, now: &str, ok: &str, f: impl Fn(&str) -> Option<String> + 'static) {
    let s = Sheet::new(Some(win), &win.app, title, "", 400);
    let (field, e) = widgets::entry(now, 40);
    let err = widgets::para("", "pv-error", 50);
    err.set_visible(false);
    s.body.append(&field);
    s.body.append(&err);
    s.cancel();
    let entry = e.clone();
    let b = s.button(ok, Pill::Accent, move || match f(entry.text().trim()) {
        None => true,
        Some(m) => {
            err.set_text(&m);
            err.set_visible(true);
            false
        }
    });
    s.open(Some(win), &b);
    e.grab_focus();
    // Solo el nombre, sin la extensión.
    let end = now.rfind('.').filter(|i| *i > 0).map_or(-1, |i| now[..i].chars().count() as i32);
    e.select_region(0, end);
}

/// Contraseña de un documento cifrado. `f(None)` si se cancela.
pub fn password(win: Option<&Rc<Win>>, app: &AppRc, name: &str, wrong: bool, f: impl FnOnce(Option<String>) + 'static) {
    let win = win.filter(|w| w.window.is_visible());
    let s = Sheet::new(win, app, &tf("preview.password_title", &[("name", name)]), t("preview.password_body"), 420);
    let (field, e) = widgets::password_entry();
    s.body.append(&field);
    if wrong {
        s.body.append(&widgets::para(t("preview.password_wrong"), "pv-error", 50));
    }
    s.cancel();
    let answer: Rc<RefCell<Option<String>>> = Rc::default();
    let (a, entry) = (answer.clone(), e.clone());
    let b = s.button(t("preview.unlock"), Pill::Accent, move || {
        *a.borrow_mut() = Some(entry.text().to_string());
        true
    });
    let f = RefCell::new(Some(f));
    s.window.connect_close_request(move |_| {
        if let Some(f) = f.borrow_mut().take() {
            let a = answer.borrow_mut().take();
            glib::idle_add_local_once(move || f(a));
        }
        glib::Propagation::Proceed
    });
    s.open(win, &b);
    e.grab_focus();
}

pub fn redact_warning(win: &Rc<Win>) {
    if win.app.settings.borrow().redact_warning_off {
        return;
    }
    let s = Sheet::new(Some(win), &win.app, t("preview.redact_title"), t("preview.redact_body"), 440);
    let off = widgets::check(t("preview.dont_show_again"), false);
    s.body.append(&off);
    let app = win.app.clone();
    let b = s.button(t("common.ok"), Pill::Accent, move || {
        if off.is_active() {
            app.set(|s| s.redact_warning_off = true);
        }
        true
    });
    s.open(Some(win), &b);
}

pub fn go_to_page(win: &Rc<Win>) {
    let n = win.canvas.with_doc(|d| d.pages.len()).unwrap_or(1);
    let w = win.clone();
    ask_text(win, &tf("preview.go_title", &[("n", &n.to_string())]), "", t("preview.go_ok"), move |s| if w.go_to_label(s) { None } else { Some(t("preview.no_such_page").into()) });
}

pub fn help(win: &Rc<Win>) {
    let s = Sheet::new(Some(win), &win.app, t("preview.help_title"), "", 520);
    let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(3).build();
    for (i, key) in ["add", "markup", "form", "redact", "search", "image", "model", "formats"].iter().enumerate() {
        let h = widgets::label(t(&format!("preview.help_{key}_title")), "pv-help-title");
        if i > 0 {
            h.set_margin_top(10);
        }
        col.append(&h);
        col.append(&widgets::para(t(&format!("preview.help_{key}")), "pv-dialog-text", 70));
    }
    s.body.append(&gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).propagate_natural_height(true).max_content_height(480).child(&col).build());
    let b = s.button(t("common.ok"), Pill::Accent, || true);
    s.open(Some(win), &b);
}

// ---- Tamaño ----

pub fn size(win: &Rc<Win>) {
    let Some(p) = win.canvas.current_page() else { return };
    let Some(img) = p.image().cloned() else { return };
    let s = Sheet::new(Some(win), &win.app, t("preview.size_title"), "", 440);
    let (w0, h0, dpi0) = (img.width as f64, img.height as f64, img.dpi.max(1.0));
    let units = ["px", "%", "cm", "mm", "in"];
    let presets: [(f64, f64); 7] = [(320.0, 240.0), (640.0, 480.0), (1024.0, 768.0), (1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];
    let names: Vec<String> = std::iter::once(t("preview.size_custom").to_string()).chain(presets.iter().map(|p| format!("{} × {}", p.0, p.1))).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let fit = Select::new(&refs, 0);
    let (wf, we) = widgets::entry(&(w0 as i64).to_string(), 8);
    let (hf, he) = widgets::entry(&(h0 as i64).to_string(), 8);
    let (df, de) = widgets::entry(&format!("{}", dpi0.round()), 8);
    let unit = Select::new(&[t("preview.pixels"), t("preview.percent"), "cm", "mm", t("preview.inches")], 0);
    let keep = widgets::check(t("preview.size_keep"), true);
    let resample = widgets::check(t("preview.size_resample"), true);
    let form = Form::new();
    form.add(t("preview.size_fit"), fit.widget());
    let row = GtkBox::builder().spacing(8).build();
    row.append(&wf);
    row.append(unit.widget());
    form.add(t("preview.size_width"), &row);
    form.add(t("preview.size_height"), &hf);
    let row = GtkBox::builder().spacing(8).build();
    row.append(&df);
    row.append(&widgets::label(t("preview.size_ppi"), "pv-dim"));
    form.add(t("preview.size_resolution"), &row);
    form.add("", &keep);
    form.add("", &resample);
    s.body.append(&form.grid);
    let result = widgets::label("", "pv-dim");
    result.set_halign(Align::Center);
    s.body.append(&result);

    // Todo se guarda en píxeles; los campos solo lo enseñan en la unidad elegida.
    let now = Rc::new(Cell::new((w0, h0)));
    let quiet = Rc::new(Cell::new(false));
    let to_unit = {
        let (unit, de) = (unit.clone(), de.clone());
        move |px: f64, full: f64| {
            let inches = px / widgets::number(&de).unwrap_or(dpi0).max(1.0);
            match units[unit.selected() as usize] {
                "%" => px / full * 100.0,
                "cm" => inches * 2.54,
                "mm" => inches * 25.4,
                "in" => inches,
                _ => px,
            }
        }
    };
    let from_unit = {
        let (unit, de) = (unit.clone(), de.clone());
        move |v: f64, full: f64| {
            let dpi = widgets::number(&de).unwrap_or(dpi0).max(1.0);
            match units[unit.selected() as usize] {
                "%" => v / 100.0 * full,
                "cm" => v / 2.54 * dpi,
                "mm" => v / 25.4 * dpi,
                "in" => v * dpi,
                _ => v,
            }
        }
    };
    let tidy = |v: f64| {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    let show = {
        let (now, quiet, we, he, to_unit, result) = (now.clone(), quiet.clone(), we.clone(), he.clone(), to_unit.clone(), result.clone());
        // `skip`: el campo en el que se está escribiendo, que no se toca.
        Rc::new(move |skip: Option<&gtk4::Entry>| {
            let (w, h) = now.get();
            quiet.set(true);
            if skip != Some(&we) {
                we.set_text(&tidy(to_unit(w, w0)));
            }
            if skip != Some(&he) {
                he.set_text(&tidy(to_unit(h, h0)));
            }
            quiet.set(false);
            result.set_text(&tf("preview.size_result", &[("w", &format!("{}", w.round().max(1.0))), ("h", &format!("{}", h.round().max(1.0)))]));
        })
    };
    for (e, is_w) in [(&we, true), (&he, false)] {
        let (now, quiet, keep, show, from_unit) = (now.clone(), quiet.clone(), keep.clone(), show.clone(), from_unit.clone());
        e.connect_changed(move |e| {
            if quiet.get() {
                return;
            }
            let Some(v) = widgets::number(e).filter(|v| *v > 0.0) else { return };
            let px = from_unit(v, if is_w { w0 } else { h0 }).max(1.0);
            let (mut w, mut h) = now.get();
            if is_w { w = px } else { h = px }
            if keep.is_active() {
                if is_w { h = px * h0 / w0 } else { w = px * w0 / h0 }
            }
            now.set((w, h));
            show(Some(e));
        });
    }
    {
        let (now, show, keep) = (now.clone(), show.clone(), keep.clone());
        fit.connect_changed(move |i| {
            let Some((pw, ph)) = (i as usize).checked_sub(1).and_then(|i| presets.get(i)) else { return };
            if keep.is_active() {
                let k = (pw / w0).min(ph / h0);
                now.set((w0 * k, h0 * k));
            } else {
                now.set((*pw, *ph));
            }
            show(None);
        });
    }
    let sh = show.clone();
    unit.connect_changed(move |_| sh(None));
    let (sh, res, nw, q) = (show.clone(), resample.clone(), now.clone(), quiet.clone());
    de.connect_changed(move |e| {
        // Sin remuestrear cambia el tamaño impreso, no los píxeles.
        if !q.get() && widgets::number(e).is_some_and(|d| d >= 1.0) {
            if !res.is_active() {
                nw.set((w0, h0));
            }
            sh(None);
        }
    });
    {
        let (wf, hf, now, show) = (wf.clone(), hf.clone(), now.clone(), show.clone());
        resample.connect_toggled(move |c| {
            wf.set_sensitive(c.is_active());
            hf.set_sensitive(c.is_active());
            if !c.is_active() {
                now.set((w0, h0));
                show(None);
            }
        });
    }
    show(None);
    s.cancel();
    let w = win.clone();
    let b = s.button(t("common.ok"), Pill::Accent, move || {
        let dpi = widgets::number(&de).unwrap_or(dpi0).clamp(1.0, 9600.0);
        let (nw, nh) = now.get();
        let (nw, nh) = (nw.round().max(1.0), nh.round().max(1.0));
        if nw * nh > 400_000_000.0 {
            w.toast.show(t("preview.size_too_big"));
            return false;
        }
        w.edit_pages(t("preview.undo_size"), |p| p.resize(nw as usize, nh as usize, dpi));
        true
    });
    s.open(Some(win), &b);
    we.grab_focus();
}

// ---- Perfil de color ----

pub fn profile(win: &Rc<Win>) {
    let Some(img) = win.canvas.current_page().and_then(|p| p.image().cloned()) else { return };
    let list = win.app.profiles.borrow().clone();
    let now = img.icc.as_ref().and_then(|i| preview_core::icc::name(i));
    let s = Sheet::new(Some(win), &win.app, t("preview.profile_title"), t("preview.profile_body"), 440);
    let names: Vec<&str> = std::iter::once("sRGB").chain(list.iter().map(|p| p.0.as_str())).collect();
    let at = now.as_deref().and_then(|n| names.iter().position(|x| *x == n)).unwrap_or(0);
    let sel = Select::new(&names, at as u32);
    let form = Form::new();
    form.add(t("preview.profile_label"), sel.widget());
    s.body.append(&form.grid);
    s.cancel();
    let w = win.clone();
    let b = s.button(t("common.ok"), Pill::Accent, move || {
        let i = sel.selected() as usize;
        let data = i.checked_sub(1).and_then(|i| list.get(i)).and_then(|p| std::fs::read(&p.1).ok()).map(std::sync::Arc::new);
        w.edit_pages(t("preview.undo_profile"), |p| {
            if let Source::Image(r) = &mut p.source {
                r.icc.clone_from(&data);
            }
        });
        true
    });
    s.open(Some(win), &b);
}

// ---- Permisos ----

const PERMS: [(&str, u32); 5] = [
    ("perm_print", PERM_PRINT),
    ("perm_copy", PERM_COPY),
    ("perm_pages", PERM_ASSEMBLE | PERM_MODIFY),
    ("perm_annotate", PERM_ANNOTATE),
    ("perm_forms", PERM_FORMS),
];

struct Permissions {
    root: GtkBox,
    ask: gtk4::CheckButton,
    user: [gtk4::PasswordEntry; 2],
    owner: [gtk4::PasswordEntry; 2],
    perms: Vec<(gtk4::CheckButton, u32)>,
    error: gtk4::Label,
}

impl Permissions {
    fn new(now: Option<&Protection>) -> Self {
        let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).build();
        let known = now.cloned().unwrap_or_default();
        let ask = widgets::check(t("preview.perm_ask"), known.user.as_deref().is_some_and(|u| !u.is_empty()));
        root.append(&ask);
        let pair = |v: &Option<String>| {
            let form = Form::new();
            let made = ["perm_password", "perm_verify"].map(|k| {
                let (f, e) = widgets::password_entry();
                e.set_text(v.as_deref().unwrap_or(""));
                form.add(t(&format!("preview.{k}")), &f);
                e
            });
            (form.grid, made)
        };
        let (grid, user) = pair(&known.user);
        grid.set_margin_start(24);
        grid.set_sensitive(ask.is_active());
        let g = grid.clone();
        ask.connect_toggled(move |c| g.set_sensitive(c.is_active()));
        root.append(&grid);
        root.append(&widgets::label(t("preview.perm_allow"), "pv-group"));
        let list = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).margin_start(6).build();
        let mut perms = Vec::new();
        for (key, bits) in PERMS {
            let c = widgets::check(t(&format!("preview.{key}")), now.is_none_or(|p| p.permissions & bits == bits));
            list.append(&c);
            perms.push((c, bits));
        }
        root.append(&list);
        root.append(&widgets::label(t("preview.perm_owner"), "pv-group"));
        root.append(&widgets::para(t("preview.perm_owner_body"), "pv-dialog-text", 60));
        let (grid, owner) = pair(&known.owner);
        grid.set_margin_start(24);
        root.append(&grid);
        let error = widgets::para("", "pv-error", 60);
        error.set_visible(false);
        root.append(&error);
        Self { root, ask, user, owner, perms, error }
    }

    /// `Some(None)`: sin protección. `None`: hay algo mal, ya dicho en el diálogo.
    fn read(&self) -> Option<Option<Protection>> {
        let fail = |key: &str| {
            self.error.set_text(t(&format!("preview.{key}")));
            self.error.set_visible(true);
            None
        };
        let ask = self.ask.is_active();
        let (user, owner) = (self.user[0].text().to_string(), self.owner[0].text().to_string());
        let mut permissions = 0;
        self.perms.iter().filter(|p| p.0.is_active()).for_each(|p| permissions |= p.1);
        let all = self.perms.iter().all(|p| p.0.is_active());
        if ask && user.is_empty() {
            return fail("perm_need_user");
        }
        if (ask && user != self.user[1].text()) || owner != self.owner[1].text() {
            return fail("perm_mismatch");
        }
        if !ask && all && owner.is_empty() {
            return Some(None);
        }
        if owner.is_empty() {
            return fail("perm_need_owner");
        }
        // Con la misma, quien la abre podría cambiarlo todo.
        if ask && user == owner && !all {
            return fail("perm_same");
        }
        Some(Some(Protection { user: Some(if ask { user } else { String::new() }), owner: Some(owner), permissions, unlocked: true }))
    }
}

/// Contraseña y permisos del documento abierto; se aplican al guardar.
pub fn permissions(win: &Rc<Win>, _password: bool) {
    let Some((now, title)) = win.canvas.with_doc(|d| (d.protection.clone(), d.title.clone())) else { return };
    if let Some(p) = now.as_ref().filter(|p| !p.unlocked) {
        // Hace falta la del propietario para cambiarlos.
        let old = p.clone();
        let (w, id) = (win.clone(), win.doc_id());
        ask_owner(win, &title, move |pass| {
            let path = w.canvas.with_doc(|d| d.path.clone()).flatten()?;
            match preview_core::document::Document::open(&path, Some(pass)) {
                Ok(d) if d.protection.as_ref().is_some_and(|p| p.unlocked) => {
                    let mut p = old.clone();
                    p.owner = Some(pass.into());
                    p.unlocked = true;
                    w.with(id, |d| d.protection = Some(p));
                    let w = w.clone();
                    glib::idle_add_local_once(move || {
                        w.document_changed();
                        permissions(&w, false);
                    });
                    None
                }
                _ => Some(t("preview.password_wrong").into()),
            }
        });
        return;
    }
    let s = Sheet::new(Some(win), &win.app, t("preview.permissions_title"), t("preview.permissions_body"), 480);
    let form = Rc::new(Permissions::new(now.as_ref()));
    s.body.append(&form.root);
    s.cancel();
    let w = win.clone();
    let b = s.button(t("preview.apply"), Pill::Accent, move || {
        let Some(p) = form.read() else { return false };
        let id = w.doc_id();
        w.with(id, |d| {
            d.protection = p;
            d.touch();
        });
        w.document_changed();
        w.toast.show(t("preview.permissions_pending"));
        true
    });
    s.open(Some(win), &b);
}

fn ask_owner(win: &Rc<Win>, name: &str, f: impl Fn(&str) -> Option<String> + 'static) {
    let s = Sheet::new(Some(win), &win.app, &tf("preview.owner_title", &[("name", name)]), t("preview.owner_body"), 420);
    let (field, e) = widgets::password_entry();
    let err = widgets::para("", "pv-error", 50);
    err.set_visible(false);
    s.body.append(&field);
    s.body.append(&err);
    s.cancel();
    let entry = e.clone();
    let b = s.button(t("preview.unlock"), Pill::Accent, move || match f(&entry.text()) {
        None => true,
        Some(m) => {
            err.set_text(&m);
            err.set_visible(true);
            false
        }
    });
    s.open(Some(win), &b);
    e.grab_focus();
}

// ---- Convertir ----

/// Una imagen solo tiene formulario si pasa a PDF.
pub fn convert(win: &Rc<Win>, then: impl Fn() + 'static) {
    let w = win.clone();
    confirm(win, t("preview.convert_title"), t("preview.convert_body"), t("preview.convert_ok"), false, move || {
        let id = w.doc_id();
        w.with(id, |d| d.edit(t("preview.undo_convert"), |d| d.to_pdf()));
        w.pages_changed();
        then();
    });
}

impl Win {
    pub fn toggle_form(self: &Rc<Self>) {
        if self.bar.mode.get() == Mode::Form {
            self.set_bar(Mode::None);
        } else if self.canvas.with_doc(|d| d.kind == DocKind::Image).unwrap_or(false) {
            let w = self.clone();
            convert(self, move || w.set_bar(Mode::Form));
        } else {
            self.set_bar(Mode::Form);
        }
    }
}

// ---- Exportar ----

fn tone_name(x: Tone) -> &'static str {
    t(match x {
        Tone::None => "preview.tone_none",
        Tone::BlackWhite => "preview.tone_bw",
        Tone::Blue => "preview.tone_blue",
        Tone::Gray => "preview.tone_gray",
        Tone::Darker => "preview.tone_darker",
        Tone::Lighter => "preview.tone_lighter",
        Tone::Sepia => "preview.tone_sepia",
    })
}

pub fn export(win: &Rc<Win>) {
    win.canvas.commit_editor();
    let Some((kind, snap, name, dir, protection)) =
        win.canvas.with_doc(|d| (d.kind, Snapshot::of(d), super::save::stem(d), d.path.as_ref().and_then(|p| p.parent().map(PathBuf::from)), d.protection.clone()))
    else {
        return;
    };
    let model = kind == DocKind::Model;
    let dir = dir.or_else(|| glib::user_special_dir(glib::UserDirectory::Documents)).unwrap_or_else(glib::home_dir);
    let s = Sheet::new(Some(win), &win.app, t("preview.export_title"), "", 470);

    // Los formatos: los de la imagen, PDF y, en un modelo, los 3D.
    let mut kinds: Vec<(String, As)> = Vec::new();
    if model {
        kinds.extend(ModelFormat::ALL.map(|f| (f.label().to_string(), As::Model(f))));
    }
    for f in ImageFormat::ALL {
        if f == ImageFormat::Png {
            kinds.push(("PDF".into(), As::Pdf(Options::default())));
        }
        kinds.push((f.label().into(), As::Image(f, 85)));
    }
    let first = kinds.iter().position(|k| matches!((&k.1, kind), (As::Pdf(_), DocKind::Pdf | DocKind::Converted) | (As::Image(ImageFormat::Png, _), DocKind::Image) | (As::Model(_), DocKind::Model))).unwrap_or(0);
    let labels: Vec<&str> = kinds.iter().map(|k| k.0.as_str()).collect();
    let format = Select::new(&labels, first as u32);
    let (nf, ne) = widgets::entry(&name, 30);
    let folder = Rc::new(RefCell::new(dir));
    let place = Button::builder().has_frame(false).build();
    let shown = |p: &std::path::Path| p.file_name().map_or_else(|| "/".to_string(), |n| n.to_string_lossy().into_owned());
    place.set_label(&shown(&folder.borrow()));
    button::style(&place, button::Look::Soft, 10, 4);
    {
        let (f, w) = (folder.clone(), s.window.downgrade());
        place.connect_clicked(move |b| {
            let (f, b, w) = (f.clone(), b.clone(), w.upgrade());
            let req = malus_de_common::file_chooser::ChooserRequest::open_folder(t("preview.export_where")).folder(Some(f.borrow().clone()));
            malus_de_ui::file_chooser::choose(w.as_ref(), req, move |p| {
                if let Some(p) = p.into_iter().next() {
                    button::set_text(&b, &shown(&p));
                    *f.borrow_mut() = p;
                }
            });
        });
    }
    let form = Form::new();
    form.wide(t("preview.export_as"), &nf);
    form.add(t("preview.export_where"), &place);
    form.add(t("preview.export_format"), format.widget());

    // Imagen: calidad.
    let quality = malus_de_ui::range::new(10.0, 100.0, 1.0);
    quality.set_value(85.0);
    quality.set_width_request(190);
    let ends = GtkBox::builder().spacing(8).build();
    ends.append(&widgets::label(t("preview.quality_low"), "pv-dim"));
    ends.append(&quality);
    ends.append(&widgets::label(t("preview.quality_high"), "pv-dim"));
    let ql = form.add(t("preview.export_quality"), &ends);
    // PDF: tono y casillas.
    let tones: Vec<&str> = Tone::ALL.iter().map(|x| tone_name(*x)).collect();
    let tone = Select::new(&tones, 0);
    let tl = form.add(t("preview.export_tone"), tone.widget());
    s.body.append(&form.grid);
    let boxes = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).margin_start(6).build();
    let embed = widgets::check(t("preview.export_embed"), false);
    embed.set_sensitive(preview_core::ocr::available());
    let shrink = widgets::check(t("preview.export_shrink"), false);
    let jpeg = widgets::check(t("preview.export_jpeg"), false);
    let flat = widgets::check(t("preview.export_flatten"), false);
    for c in [&embed, &shrink, &jpeg, &flat] {
        boxes.append(c);
    }
    let guard: Rc<RefCell<Option<Protection>>> = Rc::new(RefCell::new(protection));
    let perms = Button::builder().label(t("preview.export_permissions")).has_frame(false).halign(Align::Start).margin_top(4).build();
    button::style(&perms, button::Look::Soft, 10, 4);
    {
        let (g, w, over) = (guard.clone(), win.clone(), s.window.downgrade());
        perms.connect_clicked(move |_| {
            let s = Sheet::new(Some(&w), &w.app, t("preview.permissions_title"), "", 480);
            if let Some(o) = over.upgrade() {
                s.window.set_transient_for(Some(&o));
            }
            let form = Rc::new(Permissions::new(g.borrow().as_ref()));
            s.body.append(&form.root);
            s.cancel();
            let g = g.clone();
            let b = s.button(t("preview.apply"), Pill::Accent, move || match form.read() {
                Some(p) => {
                    *g.borrow_mut() = p;
                    true
                }
                None => false,
            });
            s.open(None, &b);
        });
    }
    boxes.append(&perms);
    s.body.append(&boxes);
    // Varias páginas a imagen: todas o solo la de ahora.
    let many = snap.pages.len() > 1;
    let each = widgets::check(&tf("preview.export_all_pages", &[("n", &snap.pages.len().to_string())]), false);
    s.body.append(&each);

    let kinds = Rc::new(kinds);
    let refresh = {
        let (kinds, window) = (kinds.clone(), s.window.downgrade());
        Rc::new(move |i: u32| {
            let k = kinds.get(i as usize).map(|k| k.1.clone());
            let pdf = matches!(k, Some(As::Pdf(_)));
            let q = matches!(k, Some(As::Image(f, _)) if f.has_quality());
            for w in [ql.upcast_ref::<gtk4::Widget>(), ends.upcast_ref()] {
                w.set_visible(q);
            }
            for w in [tl.upcast_ref::<gtk4::Widget>(), tone.widget().upcast_ref(), boxes.upcast_ref()] {
                w.set_visible(pdf);
            }
            each.set_visible(many && matches!(k, Some(As::Image(..))));
            // La ventana encoge con lo que se esconde.
            if let Some(w) = window.upgrade() {
                w.set_default_size(470, -1);
            }
            (tone.clone(), each.clone())
        })
    };
    let (tone, each) = refresh(first as u32);
    let r = refresh.clone();
    format.connect_changed(move |i| drop(r(i)));
    s.cancel();
    let w = win.clone();
    let current = win.canvas.current();
    let ent = ne.clone();
    let b = s.button(t("common.save"), Pill::Accent, move || {
        let Some((_, how)) = kinds.get(format.selected() as usize).cloned() else { return false };
        let ext = how.extension();
        let typed = ent.text().to_string();
        let base = typed.strip_suffix(&format!(".{ext}")).unwrap_or(&typed).to_string();
        let Some(file) = malus_de_common::file_chooser::sanitize_save_filename(&format!("{base}.{ext}")) else {
            w.toast.show(t("preview.bad_name"));
            return false;
        };
        let to = folder.borrow().join(file);
        let how = match how {
            As::Image(f, _) => As::Image(f, quality.value() as u8),
            As::Pdf(_) => As::Pdf(Options {
                protection: guard.borrow().clone(),
                tone: Tone::ALL.get(tone.selected() as usize).copied().unwrap_or_default(),
                shrink_images: shrink.is_active(),
                jpeg_images: jpeg.is_active(),
                embed_text: embed.is_active(),
                flatten: flat.is_active(),
            }),
            m => m,
        };
        let mut snap = snap.clone();
        if matches!(how, As::Image(..)) && many && !each.is_active() {
            snap.pages = snap.pages.get(current).cloned().into_iter().collect();
        }
        if !matches!(how, As::Model(_)) {
            snap = w.printable(snap);
        }
        if to.exists() {
            let (w2, name) = (w.clone(), super::file_name(&to));
            confirm(&w, &tf("preview.replace_title", &[("name", &name)]), t("preview.replace_body"), t("preview.replace_ok"), true, move || w2.export_to(snap.clone(), to.clone(), how.clone()));
        } else {
            w.export_to(snap, to, how);
        }
        true
    });
    s.open(Some(win), &b);
    ne.grab_focus();
}
