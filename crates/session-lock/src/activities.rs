//! Las actividades en vivo de la pantalla bloqueada: lo que suena, con sus controles, y lo que avanza (una
//! descarga, una instalación), con su barra. Lo segundo lo cuenta cada app con la misma señal que pinta la
//! barra de su icono en el Dock.

use crate::{blur_bg, glass_card, squircle_path};
use gio::prelude::*;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation, Overlay, ProgressBar};
use malus_de_common::apps::{application_dirs, parse_desktop_file_any};
use malus_de_common::i18n::t;
use malus_de_common::media::{self, Media};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const WIDTH: i32 = 344;
const RADIUS: f64 = 18.0;
const ART: i32 = 42;

/// Lo que avanza una app.
struct Progress {
    app: String,
    /// Quién lo cuenta: si se va del bus sin despedirse, la tarjeta también.
    sender: String,
    card: Overlay,
    bar: ProgressBar,
    percent: Label,
}

struct Panel {
    column: GtkBox,
    root: glib::WeakRef<Overlay>,
    assets: Option<blur_bg::LockWallpaperAssets>,
    playing: RefCell<Option<(Media, Overlay)>>,
    /// Algo ha sonado con la pantalla bloqueada: aunque se pause, su tarjeta sigue.
    heard: Cell<bool>,
    progress: RefCell<Vec<Progress>>,
}

/// La columna con las tarjetas, vacía hasta que haya algo que enseñar.
pub fn build(root: &Overlay, assets: Option<blur_bg::LockWallpaperAssets>) -> GtkBox {
    let column = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .halign(Align::Center)
        .valign(Align::End)
        .spacing(8)
        .css_classes(["lock-activities"])
        .visible(false)
        .build();
    let panel = Rc::new(Panel {
        column: column.clone(),
        root: root.downgrade(),
        assets,
        playing: RefCell::default(),
        heard: Cell::new(false),
        progress: RefCell::default(),
    });
    let weak = column.downgrade();
    glib::spawn_future_local(async move {
        match gio::bus_get_future(gio::BusType::Session).await {
            Ok(bus) if weak.upgrade().is_some() => listen(&bus, &panel),
            Ok(_) => {}
            Err(err) => tracing::warn!("Sin actividades en vivo: {err}"),
        }
    });
    column
}

fn listen(bus: &gio::DBusConnection, panel: &Rc<Panel>) {
    let flags = gio::DBusSignalFlags::NONE;
    let here = panel.clone();
    let players = bus.signal_subscribe(
        None,
        Some("org.freedesktop.DBus.Properties"),
        Some("PropertiesChanged"),
        Some("/org/mpris/MediaPlayer2"),
        None,
        flags,
        move |_, _, _, _, _, _| here.refresh_media(),
    );
    let here = panel.clone();
    let owners = bus.signal_subscribe(
        Some("org.freedesktop.DBus"),
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        None,
        None,
        flags,
        move |_, _, _, _, _, args| {
            let Some((name, _, new)) = args.get::<(String, String, String)>() else { return };
            if name.starts_with("org.mpris.MediaPlayer2.") {
                here.refresh_media();
            } else if new.is_empty() {
                here.forget(|p| p.sender == name);
            }
        },
    );
    let here = panel.clone();
    let launchers = bus.signal_subscribe(
        None,
        Some("com.canonical.Unity.LauncherEntry"),
        Some("Update"),
        None,
        None,
        flags,
        move |_, sender, _, _, _, args| {
            if let Some((app, step)) = parse_update(args) {
                here.show_progress(&app, sender, step);
            }
        },
    );
    let (bus, ids) = (bus.clone(), RefCell::new(vec![players, owners, launchers]));
    panel.column.connect_destroy(move |_| ids.take().into_iter().for_each(|id| bus.signal_unsubscribe(id)));
    panel.refresh_media();
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    At(f64),
    Over,
}

/// Lo que dice la señal del progreso; `None` si habla de otra cosa (el número del icono).
fn parse_update(args: &glib::Variant) -> Option<(String, Step)> {
    let app = args.try_child_value(0)?.str()?.trim().trim_start_matches("application://").trim_end_matches(".desktop").to_string();
    let props = glib::VariantDict::new(Some(&args.try_child_value(1)?));
    let value = props.lookup::<f64>("progress").ok().flatten();
    let shown = props.lookup::<bool>("progress-visible").ok().flatten();
    let step = match (shown, value) {
        (Some(false), _) => Step::Over,
        (_, Some(value)) if value >= 1.0 => Step::Over,
        (_, Some(value)) => Step::At(value.max(0.0)),
        _ => return None,
    };
    (!app.is_empty() && !app.contains('/')).then_some((app, step))
}

impl Panel {
    fn refresh_media(self: &Rc<Self>) {
        let panel = self.clone();
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(media::read).await.ok().flatten();
            panel.show_media(found);
        });
    }

    fn show_media(self: &Rc<Self>, found: Option<Media>) {
        if found.as_ref().is_some_and(|m| m.playing) {
            self.heard.set(true);
        }
        let found = found.filter(|_| self.heard.get());
        if self.playing.borrow().as_ref().map(|(media, _)| media) == found.as_ref() {
            return;
        }
        if let Some((_, card)) = self.playing.take() {
            self.column.remove(&card);
        }
        if let Some(media) = found {
            let card = self.media_card(&media);
            self.column.prepend(&card);
            self.playing.replace(Some((media, card)));
        }
        self.settle();
    }

    fn show_progress(self: &Rc<Self>, app: &str, sender: &str, step: Step) {
        let Step::At(value) = step else { return self.forget(|p| p.app == app) };
        let percent = format!("{:.0} %", value * 100.0);
        if let Some(known) = self.progress.borrow().iter().find(|p| p.app == app) {
            known.bar.set_fraction(value);
            known.percent.set_text(&percent);
            return;
        }
        let entry = application_dirs()
            .iter()
            .map(|dir| dir.join(format!("{app}.desktop")))
            .find(|path| path.is_file())
            .and_then(|path| parse_desktop_file_any(&path));
        let Some(entry) = entry else { return };
        let icon = if entry.icon.starts_with('/') { Image::from_file(&entry.icon) } else { Image::from_icon_name(&entry.icon) };
        icon.set_pixel_size(36);
        let percent = Label::builder().label(&percent).css_classes(["lock-activity-note", "numeric"]).build();
        let name = title(&entry.name);
        name.set_hexpand(true);
        let top = GtkBox::builder().spacing(8).build();
        top.append(&name);
        top.append(&percent);
        let bar = ProgressBar::builder().fraction(value).css_classes(["lock-activity-bar"]).build();
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(7).hexpand(true).valign(Align::Center).build();
        texts.append(&top);
        texts.append(&bar);
        let row = GtkBox::builder().spacing(11).build();
        row.append(&icon);
        row.append(&texts);
        let card = self.card(&row);
        self.column.append(&card);
        self.progress.borrow_mut().push(Progress { app: app.into(), sender: sender.into(), card, bar, percent });
        self.settle();
    }

    fn forget(&self, gone: impl Fn(&Progress) -> bool) {
        self.progress.borrow_mut().retain(|p| {
            let keep = !gone(p);
            if !keep {
                self.column.remove(&p.card);
            }
            keep
        });
        self.settle();
    }

    fn settle(&self) {
        self.column.set_visible(self.column.first_child().is_some());
    }

    fn media_card(self: &Rc<Self>, media: &Media) -> Overlay {
        let row = GtkBox::builder().spacing(11).build();
        row.append(&cover(media.art.as_deref()));
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
        texts.append(&title(if media.title.is_empty() { &media.artist } else { &media.title }));
        if !media.artist.is_empty() && !media.title.is_empty() {
            let artist = title(&media.artist);
            artist.set_css_classes(&["lock-activity-note"]);
            texts.append(&artist);
        }
        row.append(&texts);
        let toggle = if media.playing {
            ("media-playback-pause-symbolic", "session_lock.media_pause")
        } else {
            ("media-playback-start-symbolic", "session_lock.media_play")
        };
        for ((icon, name), method) in [
            (("media-skip-backward-symbolic", "session_lock.media_previous"), "Previous"),
            (toggle, "PlayPause"),
            (("media-skip-forward-symbolic", "session_lock.media_next"), "Next"),
        ] {
            let button = Button::builder()
                .icon_name(icon)
                .tooltip_text(t(name))
                .has_frame(false)
                .can_focus(false)
                .valign(Align::Center)
                .css_classes(["lock-activity-button"])
                .build();
            let (panel, player) = (self.clone(), media.player.clone());
            button.connect_clicked(move |_| {
                let (panel, player) = (panel.clone(), player.clone());
                glib::spawn_future_local(async move {
                    let _ = gio::spawn_blocking(move || media::send(&player, method)).await;
                    panel.refresh_media();
                });
            });
            row.append(&button);
        }
        row.set_spacing(8);
        self.card(&row)
    }

    /// Tarjeta esmerilada con el fondo de pantalla, como los demás controles.
    fn card(self: &Rc<Self>, content: &GtkBox) -> Overlay {
        content.set_css_classes(&["lock-activity"]);
        let card = glass_card(content, RADIUS, self.root.clone(), self.assets.clone());
        card.set_width_request(WIDTH);
        card
    }
}

/// Si en ese punto de la ventana hay una tarjeta: un clic en ella es suyo y no saca el campo de la contraseña.
pub fn at(window: &impl IsA<gtk4::Widget>, x: f64, y: f64) -> bool {
    let mut hit = window.pick(x, y, gtk4::PickFlags::DEFAULT);
    while let Some(widget) = hit {
        if widget.has_css_class("lock-activities") {
            return true;
        }
        hit = widget.parent();
    }
    false
}

fn title(text: &str) -> Label {
    Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["lock-activity-title"])
        .build()
}

/// La portada, o una nota si no la hay.
fn cover(path: Option<&str>) -> DrawingArea {
    let art = path.and_then(|p| crate::load_avatar_pixbuf(std::path::Path::new(p), ART * 2));
    let area = DrawingArea::builder().content_width(ART).content_height(ART).valign(Align::Center).build();
    area.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        squircle_path(cr, w, h, 10.0);
        cr.clip();
        let Some(art) = &art else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
            let _ = cr.paint();
            let icon = gtk4::IconTheme::for_display(&area.display()).lookup_icon(
                "audio-x-generic-symbolic",
                &[],
                22,
                area.scale_factor(),
                gtk4::TextDirection::None,
                gtk4::IconLookupFlags::FORCE_SYMBOLIC,
            );
            let pixbuf = icon.file().and_then(|f| f.path()).and_then(|p| gdk_pixbuf::Pixbuf::from_file_at_size(p, 44, 44).ok());
            if let Some(pixbuf) = pixbuf {
                let _ = cr.save();
                cr.translate((w - 22.0) / 2.0, (h - 22.0) / 2.0);
                cr.scale(0.5, 0.5);
                cr.push_group();
                cr.set_source_pixbuf(&pixbuf, 0.0, 0.0);
                let _ = cr.paint();
                if let Ok(mask) = cr.pop_group() {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.85);
                    let _ = cr.mask(&mask);
                }
                let _ = cr.restore();
            }
            return;
        };
        cr.scale(w / art.width().max(1) as f64, h / art.height().max(1) as f64);
        cr.set_source_pixbuf(art, 0.0, 0.0);
        let _ = cr.paint();
    });
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(uri: &str, props: &[(&str, glib::Variant)]) -> glib::Variant {
        let dict = glib::VariantDict::new(None);
        for (key, value) in props {
            dict.insert_value(key, value);
        }
        glib::Variant::tuple_from_iter([uri.to_variant(), dict.end()])
    }

    #[test]
    fn understands_the_signal_that_paints_the_dock() {
        let at = update("application://malus-de-store.desktop", &[("progress", 0.25.to_variant()), ("progress-visible", true.to_variant())]);
        assert_eq!(parse_update(&at), Some(("malus-de-store".into(), Step::At(0.25))));
        let hidden = update("application://a.desktop", &[("progress", 0.25.to_variant()), ("progress-visible", false.to_variant())]);
        assert_eq!(parse_update(&hidden), Some(("a".into(), Step::Over)));
        let done = update("application://a.desktop", &[("progress", 1.0.to_variant())]);
        assert_eq!(parse_update(&done), Some(("a".into(), Step::Over)));
        // El número de un icono no es un progreso, y el nombre no puede llevar a otra carpeta.
        assert_eq!(parse_update(&update("application://a.desktop", &[("count", 3i64.to_variant())])), None);
        assert_eq!(parse_update(&update("application://../a.desktop", &[("progress", 0.5.to_variant())])), None);
    }
}
