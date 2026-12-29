//! Contenido y privacidad: lo que no se puede hacer y las secciones de Ajustes que no se pueden abrir.

use crate::screentime_code::PANELS;
use crate::screentime_pane::{footer, footnote, header_card, section, switch_row, Page, RED};
use crate::sharing_sheets::{rows, select_row};
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Orientation};
use malus_de_common::i18n::t;
use malus_de_common::screen_time::{Restrictions, ScreenTimeConfig};
use malus_de_ui::select::Select;

type Field = fn(&mut Restrictions) -> &mut bool;

const FUNCTIONS: [(&str, Field); 4] = [
    ("settings_screentime.install", |r| &mut r.no_install),
    ("settings_screentime.remove", |r| &mut r.no_remove),
    ("settings_screentime.capture", |r| &mut r.no_capture),
    ("settings_screentime.sharing", |r| &mut r.no_sharing),
];

/// Cómo se llama una sección en la barra lateral.
fn panel_title(id: &str) -> &'static str {
    t(match id {
        "network" => "settings_screentime.panel_network",
        "bluetooth" => "settings_main.nav_bluetooth",
        "accounts" => "settings_main.nav_accounts",
        "users" => "settings_main.nav_users",
        "biometrics" => "settings_main.nav_biometrics",
        "privacy" => "settings_main.nav_privacy",
        "lockscreen" => "settings_main.nav_lockscreen",
        "notifications" => "settings_main.nav_notifications",
        _ => "settings_main.nav_sound",
    })
}

fn choice(text: &str, options: [&str; 2], denied: bool, change: impl Fn(bool) + 'static) -> GtkBox {
    let select = Select::new(&options.map(t), u32::from(denied));
    select.connect_changed(move |i| change(i == 1));
    select_row(text, &select)
}

pub(crate) fn fill(page: &Page, column: &GtkBox) {
    let restrictions = ScreenTimeConfig::load().restrictions;
    let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(column.spacing()).build();
    body.set_sensitive(restrictions.on);
    let (here, dimmed) = (page.clone(), body.clone());
    let switch = switch_row(t("settings_screentime.all_restrictions"), restrictions.on, move |on| {
        here.change(|config| config.restrictions.on = on);
        dimmed.set_sensitive(on);
    });
    let icon = ("screentime-content-symbolic", RED);
    column.append(&header_card(icon, t("settings_screentime.content_title"), t("settings_screentime.content_about"), &[switch.upcast_ref()]));
    column.append(&body);

    body.append(&section(t("settings_screentime.section_functions"), None));
    let mut now = restrictions.clone();
    let functions = FUNCTIONS.map(|(text, field)| {
        let here = page.clone();
        let options = ["settings_screentime.allowed", "settings_screentime.blocked"];
        choice(t(text), options, *field(&mut now), move |denied| here.change(|config| *field(&mut config.restrictions) = denied))
    });
    body.append(&rows(&functions));

    body.append(&section(t("settings_screentime.section_settings"), None));
    let panels = PANELS.map(|id| {
        let here = page.clone();
        let options = ["settings_screentime.do_allow", "settings_screentime.dont_allow"];
        let locked = restrictions.locked_panels.iter().any(|panel| panel == id);
        choice(panel_title(id), options, locked, move |denied| {
            here.change(|config| {
                let locked = &mut config.restrictions.locked_panels;
                locked.retain(|panel| panel != id);
                if denied {
                    locked.push(id.to_string());
                }
            });
        })
    });
    body.append(&rows(&panels));
    body.append(&footnote(t("settings_screentime.settings_note")));
    column.append(&footer(t("settings_screentime.content_help"), &[]));
}
