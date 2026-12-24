//! Recorrido con capturas, para revisar la interfaz sin tocar la sesión de nadie. Solo con
//! `--features shots`:
//!
//! `MALUS_STORE_SHOTS=dir MALUS_STORE_STEPS="wait:3000;shot:inicio;go:updates;…"`
//!
//! Pasos: `go:<página>`, `search:<texto>` (la página), `suggest:<texto>` (el menú del campo), `scroll:<px>`, `click:<texto o aviso del botón>` (o `first:`),
//! `type:<texto>` (en el campo con el foco o el primero que se vea), `field:<texto de ayuda>=<texto>`,
//! `text:<texto>` (en el cuadro grande), `action:<nombre>`, `dark`,
//! `light`, `size:<ancho>x<alto>`, `wait:<ms>`, `shot:<nombre>`, `popover:<nombre>` (el menú abierto),
//! `animate` (con animaciones), `burst:<nombre>=<n>` (n capturas seguidas de lo que está encima) y `main:<nombre>=<n>` (de la
//! ventana principal).

use super::UiRc;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn start(ui: &UiRc) {
    let Some(dir) = std::env::var_os("MALUS_STORE_SHOTS").map(PathBuf::from) else { return };
    let _ = std::fs::create_dir_all(&dir);
    let steps = std::env::var("MALUS_STORE_STEPS").unwrap_or_default();
    let ui = ui.clone();
    if let Some(display) = gdk::Display::default() {
        let css = gtk4::CssProvider::new();
        css.load_from_string("window.malus-store, window.store-dialog:not(.store-install) { background-color: @theme_bg_color; }");
        gtk4::style_context_add_provider_for_display(&display, &css, gtk4::STYLE_PROVIDER_PRIORITY_USER + 20);
    }
    // La pantalla de Broadway es más pequeña que la ventana.
    let side = |k: &str, d: i32| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    ui.win.window().set_size_request(side("MALUS_STORE_W", super::WIDTH), side("MALUS_STORE_H", super::HEIGHT));
    if let Some(s) = gtk4::Settings::default() {
        s.set_gtk_enable_animations(false);
    }
    glib::spawn_future_local(async move {
        for step in steps.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (what, arg) = step.split_once(':').unwrap_or((step, ""));
            // La última ventana abierta es la que está encima.
            let window = gtk4::Window::list_toplevels().into_iter().filter(|w| w.is_mapped()).filter_map(|w| w.downcast::<gtk4::Window>().ok()).max_by_key(|w| w.transient_for().is_some()).unwrap_or_else(|| ui.win.window().clone().upcast());
            // Sin nadie mirando, Broadway no pinta si no se le pide.
            if !window.has_css_class("shots-awake") {
                window.add_css_class("shots-awake");
                window.add_tick_callback(|w, _| {
                    w.queue_draw();
                    glib::ControlFlow::Continue
                });
            }
            let mut settle = 500;
            match what {
                "go" => ui.go(arg),
                "search" => {
                    ui.go(&super::search::route(arg));
                    settle = 1200;
                }
                "suggest" => {
                    if let Some(e) = ui.win.search_entry() {
                        e.grab_focus();
                        e.set_text(arg);
                    }
                    settle = 900;
                }
                "scroll" => {
                    let scroller = all(window.upcast_ref()).into_iter().filter(|w| w.is_mapped()).filter_map(|w| w.downcast::<gtk4::ScrolledWindow>().ok()).max_by_key(|s| s.width() * s.height());
                    if let Some(s) = scroller {
                        s.vadjustment().set_value(arg.parse().unwrap_or(0.0));
                    }
                }
                "click" | "first" => match find_button(window.upcast_ref(), arg, what == "first") {
                    Some(b) => {
                        b.emit_clicked();
                        settle = 20;
                    }
                    None => println!("✗ sin botón «{arg}»"),
                },
                "type" => match all(window.upcast_ref()).into_iter().filter(|w| w.is_mapped()).filter_map(|w| w.downcast::<gtk4::Text>().ok()).next_back() {
                    Some(e) => e.set_text(arg),
                    None => println!("✗ sin campo"),
                },
                "field" | "text" => {
                    let (hint, value) = arg.split_once('=').unwrap_or(("", arg));
                    for w in all(window.upcast_ref()).into_iter().filter(|w| w.is_mapped()) {
                        if let Some(v) = w.downcast_ref::<gtk4::TextView>().filter(|_| what == "text") {
                            v.buffer().set_text(arg);
                        } else if let Some(e) = w.downcast_ref::<gtk4::Entry>().filter(|e| what == "field" && e.placeholder_text().is_some_and(|p| p == hint)) {
                            e.set_text(value);
                        }
                    }
                }
                "action" => gtk4::prelude::ActionGroupExt::activate_action(&ui.app, arg, None),
                "dark" => libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark),
                "light" => libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceLight),
                "size" => {
                    if let Some((w, h)) = arg.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
                        ui.win.window().set_size_request(w, h);
                        ui.win.window().set_default_size(w, h);
                    }
                    settle = 1500;
                }
                "wait" => settle = arg.parse().unwrap_or(0),
                "shot" => {
                    settle = 0;
                    let path = dir.join(format!("{arg}.png"));
                    let mut result = Err(String::new());
                    // Entre dos fotogramas la ventana no tiene qué enseñar.
                    for _ in 0..20 {
                        glib::timeout_future(Duration::from_millis(70)).await;
                        result = capture(window.upcast_ref(), &path);
                        if result.is_ok() {
                            break;
                        }
                    }
                    if let Err(e) = result {
                        println!("✗ {arg}: {e}");
                    }
                }
                "animate" => {
                    if let Some(s) = gtk4::Settings::default() {
                        s.set_gtk_enable_animations(true);
                    }
                }
                "burst" | "main" => {
                    settle = 0;
                    let window: gtk4::Widget = if what == "main" { ui.win.window().clone().upcast() } else { window.clone().upcast() };
                    let (name, n) = arg.split_once('=').unwrap_or((arg, "10"));
                    for i in 0..n.parse().unwrap_or(10) {
                        for _ in 0..12 {
                            glib::timeout_future(Duration::from_millis(5)).await;
                            if capture(&window, &dir.join(format!("{name}{i:03}.png"))).is_ok() {
                                break;
                            }
                        }
                    }
                }
                "popover" => {
                    settle = 0;
                    let mut result = Err(String::new());
                    for _ in 0..20 {
                        glib::timeout_future(Duration::from_millis(70)).await;
                        let open = all(window.upcast_ref()).into_iter().find(|w| w.is::<gtk4::Popover>() && w.is_mapped());
                        result = open.ok_or("no hay ningún menú abierto".to_string()).and_then(|p| capture(&p, &dir.join(format!("{arg}.png"))));
                        if result.is_ok() {
                            break;
                        }
                    }
                    if let Err(e) = result {
                        println!("✗ {arg}: {e}");
                    }
                }
                _ => println!("✗ paso desconocido: {step}"),
            }
            glib::timeout_future(Duration::from_millis(settle)).await;
        }
        std::process::exit(0);
    });
}

fn all(root: &gtk4::Widget) -> Vec<gtk4::Widget> {
    let mut out = vec![root.clone()];
    let mut child = root.first_child();
    while let Some(c) = child {
        out.extend(all(&c));
        child = c.next_sibling();
    }
    out
}

/// El último botón visible con ese texto o ese aviso (lo que está encima va al final), o el primero.
fn find_button(root: &gtk4::Widget, text: &str, first: bool) -> Option<gtk4::Button> {
    // El de más adentro: una fila entera también es un botón y contiene el texto del suyo.
    let inner = |b: &gtk4::Button| !all(b.upcast_ref()).iter().skip(1).any(|w| w.is::<gtk4::Button>());
    let mut found = all(root).into_iter().filter(|w| w.is_mapped() && w.is_sensitive()).filter_map(|w| w.downcast::<gtk4::Button>().ok()).filter(inner).filter(|b| {
        b.tooltip_text().is_some_and(|t| t == text)
            || all(b.upcast_ref()).iter().filter_map(|w| w.downcast_ref::<gtk4::Label>()).any(|l| l.text() == text)
    });
    if first { found.next() } else { found.last() }
}

fn capture(widget: &gtk4::Widget, path: &Path) -> Result<(), String> {
    let (w, h) = (widget.width() as f32, widget.height() as f32);
    let renderer = widget.native().and_then(|n| n.renderer()).ok_or("sin renderizador")?;
    let snapshot = gtk4::Snapshot::new();
    gtk4::WidgetPaintable::new(Some(widget)).snapshot(&snapshot, f64::from(w), f64::from(h));
    let node = snapshot.to_node().ok_or("captura vacía")?;
    renderer.render_texture(node, Some(&gtk4::graphene::Rect::new(0.0, 0.0, w, h))).save_to_png(path).map_err(|e| e.to_string())
}
