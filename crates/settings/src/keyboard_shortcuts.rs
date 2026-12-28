//! Hoja «Atajos de teclado…»: los del entorno por apartados, los de las apps, las teclas de función y las
//! modificadoras. Cada cambio se guarda y lo aplica el compositor al momento.

use crate::dock_pane::{mission_key_label, save_desktop_dock_and_reload};
use crate::gesture_pane::reload_input;
use crate::keys_field::KeysField;
use crate::sharing_sheets::{note, select_row, title, ListCard, ListOptions, Sheet};
use crate::sheet_nav::Nav;
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, Entry, Image, Label, Orientation, Overlay, PolicyType, ScrolledWindow};
use malus_de_common::config::{DesktopDockConfig, DockConfig, InputConfig, KeyboardPrefsConfig, MissionKey, ModifierMap, ModifierRole};
use malus_de_common::file_chooser::{ChooserRequest, APPLICATIONS_FOLDER};
use malus_de_common::i18n::{t, tf};
use malus_de_common::shortcuts::{AppShortcut, Category, Combo, Group, ShortcutAction, ShortcutsConfig};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{badge, button, field, list, surface, tokens};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

const WIDTH: i32 = 664;
const HEIGHT: i32 = 416;
const SIDEBAR: i32 = 208;

type Rgb = (f64, f64, f64);
const BLACK: [Rgb; 2] = [(0.24, 0.24, 0.26), (0.10, 0.10, 0.11)];
const GRAY: [Rgb; 2] = [(0.62, 0.62, 0.65), (0.50, 0.50, 0.53)];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Actions(Category),
    Apps,
    FunctionKeys,
    ModifierKeys,
}

fn pages() -> Vec<Page> {
    let actions = Category::ALL.into_iter().map(Page::Actions);
    actions.chain([Page::Apps, Page::FunctionKeys, Page::ModifierKeys]).collect()
}

impl Page {
    fn name(self) -> &'static str {
        t(match self {
            Self::Actions(Category::Dock) => "settings_keyboard.sc_dock",
            Self::Actions(Category::Display) => "settings_keyboard.sc_display",
            Self::Actions(Category::MissionControl) => "settings_keyboard.sc_mission_control",
            Self::Actions(Category::Windows) => "settings_keyboard.sc_windows",
            Self::Actions(Category::Keyboard) => "settings_keyboard.sc_keyboard",
            Self::Actions(Category::InputSources) => "settings_keyboard.input_sources_title",
            Self::Actions(Category::Screenshots) => "settings_keyboard.sc_screenshots",
            Self::Actions(Category::Canopy) => "settings_keyboard.sc_canopy",
            Self::Actions(Category::Accessibility) => "settings_keyboard.sc_accessibility",
            Self::Apps => "settings_keyboard.sc_apps",
            Self::FunctionKeys => "settings_keyboard.sc_function_keys",
            Self::ModifierKeys => "settings_keyboard.sc_modifier_keys",
        })
    }

    fn badge(self) -> Overlay {
        let blue = [(0.259, 0.565, 0.976), (0.235, 0.518, 0.949)];
        let (icon, [top, bottom]) = match self {
            Self::Actions(Category::Dock) => ("user-desktop-symbolic", BLACK),
            Self::Actions(Category::Display) => ("weather-clear-symbolic", blue),
            Self::Actions(Category::MissionControl) => ("view-app-grid-symbolic", BLACK),
            Self::Actions(Category::Windows) => ("menu-window-symbolic", BLACK),
            Self::Actions(Category::Keyboard | Category::InputSources) => ("input-keyboard-symbolic", GRAY),
            Self::Actions(Category::Screenshots) => ("applets-screenshooter-symbolic", GRAY),
            Self::Actions(Category::Canopy) => ("edit-find-symbolic", GRAY),
            Self::Actions(Category::Accessibility) => ("preferences-desktop-accessibility-symbolic", blue),
            Self::Apps => ("system-software-install-symbolic", blue),
            Self::FunctionKeys => {
                let badge = badge::drawn(18, 8.0, GRAY[0], GRAY[1], |_, _| {});
                badge.add_overlay(&Label::builder().label("F1").css_classes(["mui-badge-glyph", "shortcut-f1"]).build());
                return badge;
            }
            Self::ModifierKeys => ("preferences-desktop-keyboard-shortcuts-symbolic", GRAY),
        };
        badge::badge(18, icon, 12, 8.0, top, bottom)
    }
}

/// La tecla que Escritorio y Dock puede dar a una de sus vistas en vez de la combinación.
fn mission_key(dock: &mut DesktopDockConfig, action: ShortcutAction) -> Option<&mut MissionKey> {
    Some(match action {
        ShortcutAction::MissionControl => &mut dock.mission_control_key,
        ShortcutAction::AppWindows => &mut dock.app_windows_key,
        ShortcutAction::ShowDesktop => &mut dock.show_desktop_key,
        _ => return None,
    })
}

/// Lo guardado, tal como se usa ahora mismo.
struct Saved {
    shortcuts: ShortcutsConfig,
    dock: DesktopDockConfig,
    use_super: bool,
}

impl Saved {
    fn load() -> Self {
        Self { shortcuts: ShortcutsConfig::load(), dock: DesktopDockConfig::load(), use_super: InputConfig::load().use_super_as_command }
    }

    fn mission_key(&self, action: ShortcutAction) -> MissionKey {
        mission_key(&mut self.dock.clone(), action).map_or(MissionKey::Default, |key| *key)
    }

    fn is_enabled(&self, action: ShortcutAction) -> bool {
        match self.mission_key(action) {
            MissionKey::Default => self.shortcuts.is_enabled(action, self.use_super),
            key => key != MissionKey::None,
        }
    }

    /// Otra acción que se queda con la combinación, o que la comparte.
    fn conflict(&self, action: ShortcutAction) -> Option<ShortcutAction> {
        if self.mission_key(action) != MissionKey::Default {
            return None;
        }
        self.shortcuts.conflicts(action, self.use_super).into_iter().find(|other| self.mission_key(*other) == MissionKey::Default)
    }

    fn set_enabled(&mut self, action: ShortcutAction, on: bool) {
        if let Some(key) = mission_key(&mut self.dock, action) {
            match (*key, on) {
                (MissionKey::Default, _) => {}
                (_, false) => return *key = MissionKey::None,
                (MissionKey::None, true) => *key = MissionKey::Default,
                (_, true) => return,
            }
        }
        self.shortcuts.set_enabled(action, on);
    }

    fn set_combo(&mut self, action: ShortcutAction, combo: Combo) {
        if let Some(key) = mission_key(&mut self.dock, action) {
            *key = MissionKey::Default;
        }
        self.shortcuts.set_combo(action, combo, self.use_super);
    }

    fn restore(&mut self, category: Category) {
        self.shortcuts.restore(category);
        for action in ShortcutAction::ALL.iter().filter(|action| action.category() == category) {
            if let Some(key) = mission_key(&mut self.dock, *action) {
                *key = MissionKey::Default;
            }
        }
    }
}

/// Pone un control como está guardado.
type Sync = Box<dyn Fn(&Saved)>;

struct Pane {
    window: ApplicationWindow,
    nav: Rc<Nav>,
    content: ScrolledWindow,
    restore: Button,
    controls: RefCell<Vec<Sync>>,
    syncing: Cell<bool>,
    collapsed: RefCell<HashSet<Option<Group>>>,
    keyboard: RefCell<String>,
}

pub(crate) fn open(window: &ApplicationWindow) {
    let nav = Nav::new();
    let sheet = Sheet::new(window, t("settings_keyboard.shortcuts_modal_title"), WIDTH).with_sidebar(&nav.column, SIDEBAR, HEIGHT);
    let content = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).hexpand(true).build();
    for side in ["margin-top", "margin-bottom", "margin-start", "margin-end"] {
        sheet.body.set_property(side, 0);
    }
    sheet.body.append(&content);
    let restore = sheet.left_button(t("settings_keyboard.sc_restore"));
    let done = sheet.closing_button(t("settings_keyboard.done_btn"), surface::Pill::Accent);
    let pane = Rc::new(Pane {
        window: window.clone(),
        nav,
        content,
        restore: restore.clone(),
        controls: RefCell::default(),
        syncing: Cell::new(false),
        collapsed: RefCell::default(),
        keyboard: RefCell::default(),
    });
    for page in pages() {
        pane.nav.add(Some(page.badge().upcast_ref()), page.name());
    }
    let weak = Rc::downgrade(&pane);
    pane.nav.connect_select(move |_| {
        if let Some(pane) = weak.upgrade() {
            pane.show();
        }
    });
    let weak = Rc::downgrade(&pane);
    restore.connect_clicked(move |_| {
        if let Some(pane) = weak.upgrade() {
            pane.restore_defaults();
        }
    });
    pane.nav.select(0);
    sheet.present();
    done.grab_focus();
    // La hoja mantiene viva su lógica hasta que se cierra.
    let keep = RefCell::new(Some(pane));
    sheet.dialog.connect_destroy(move |_| {
        keep.borrow_mut().take();
    });
}

impl Pane {
    fn page(&self) -> Page {
        pages()[self.nav.selected()]
    }

    fn show(self: &Rc<Self>) {
        self.controls.borrow_mut().clear();
        let page = self.page();
        let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).margin_top(18).margin_bottom(18).margin_start(18).margin_end(18).build();
        match page {
            Page::Actions(category) => body.append(&self.actions(category)),
            Page::Apps => body.append(&self.apps()),
            Page::FunctionKeys => body.append(&function_keys()),
            Page::ModifierKeys => self.modifier_keys(&body),
        }
        self.content.set_child(Some(&body));
        // La cápsula del botón, no solo el botón.
        if let Some(wrap) = self.restore.parent() {
            wrap.set_visible(matches!(page, Page::Actions(_) | Page::ModifierKeys));
        }
        self.sync(&Saved::load());
    }

    fn sync(&self, saved: &Saved) {
        self.syncing.set(true);
        for control in self.controls.borrow().iter() {
            control(saved);
        }
        self.syncing.set(false);
    }

    fn change(&self, edit: impl FnOnce(&mut Saved)) {
        if self.syncing.get() {
            return;
        }
        let mut saved = Saved::load();
        let dock = saved.dock.clone();
        edit(&mut saved);
        if let Err(err) = saved.shortcuts.save() {
            tracing::warn!("no se pudo guardar shortcuts.toml: {err}");
        }
        if saved.dock != dock {
            save_desktop_dock_and_reload(&saved.dock);
        }
        reload_input();
        self.sync(&saved);
    }

    fn restore_defaults(self: &Rc<Self>) {
        match self.page() {
            Page::Actions(category) => self.change(|saved| saved.restore(category)),
            Page::ModifierKeys => {
                let mut prefs = KeyboardPrefsConfig::load();
                prefs.set_modifier_map(ModifierMap::for_keyboard(&self.keyboard.borrow()));
                save_prefs(&prefs);
                self.show();
            }
            Page::Apps | Page::FunctionKeys => {}
        }
    }

    // ---- Atajos del entorno ----

    fn actions(self: &Rc<Self>, category: Category) -> Overlay {
        let actions: Vec<ShortcutAction> = ShortcutAction::ALL.iter().copied().filter(|a| a.category() == category).collect();
        let grouped = actions.iter().any(|a| a.group().is_some());
        let mut rows = Vec::new();
        let mut current = None;
        for action in &actions {
            let group = action.group();
            if group != current {
                current = group;
                if let Some(group) = group {
                    let members: Vec<_> = actions.iter().copied().filter(|a| a.group() == Some(group)).collect();
                    rows.push(self.group_row(Some(group), t(group.label_key()), Some(members)));
                }
            }
            if group.is_none() || !self.collapsed.borrow().contains(&group) {
                rows.push(self.action_row(*action, if group.is_some() { 38 } else if grouped { 22 } else { 0 }));
            }
        }
        striped_card(rows, None)
    }

    fn action_row(self: &Rc<Self>, action: ShortcutAction, indent: i32) -> GtkBox {
        let name = t(action.label_key());
        let check = CheckButton::builder().css_classes(["menubar-check"]).valign(Align::Center).tooltip_text(name).build();
        let pane = Rc::downgrade(self);
        let keys = KeysField::new(false, move |combo| {
            if let Some(pane) = pane.upgrade() {
                pane.change(|saved| saved.set_combo(action, combo));
            }
        });
        let warning = warning();
        let row = shortcut_row(indent, &check, name, &warning, &keys);
        let (pane, field) = (Rc::downgrade(self), Rc::downgrade(&keys));
        check.connect_toggled(move |check| {
            let Some(pane) = pane.upgrade().filter(|p| !p.syncing.get()) else { return };
            let on = check.is_active();
            pane.change(|saved| saved.set_enabled(action, on));
            // Sin combinación no hay nada que activar: se pide una.
            if on && !Saved::load().is_enabled(action) {
                if let Some(field) = field.upgrade() {
                    field.record();
                }
            }
        });
        self.controls.borrow_mut().push(Box::new(move |saved| {
            check.set_active(saved.is_enabled(action));
            let none = t("settings_keyboard.sc_none");
            match saved.mission_key(action) {
                MissionKey::Default => match saved.shortcuts.combo(action, saved.use_super) {
                    Some(combo) => keys.show(&combo.symbols(), true, Some(&combo.spelled_out())),
                    None => keys.show(none, false, None),
                },
                MissionKey::None => keys.show(none, false, None),
                key => keys.show(&mission_key_label(key, ""), true, None),
            }
            let other = saved.conflict(action);
            warning.set_visible(other.is_some());
            if let Some(other) = other {
                warning.set_tooltip_text(Some(&tf("settings_keyboard.sc_conflict", &[("name", t(other.label_key()))])));
            }
        }));
        row
    }

    /// Fila desplegable. Con `members`, su casilla los activa o desactiva a todos.
    fn group_row(self: &Rc<Self>, group: Option<Group>, name: &str, members: Option<Vec<ShortcutAction>>) -> GtkBox {
        let row = GtkBox::builder().spacing(6).css_classes(["shortcut-row"]).build();
        let open = !self.collapsed.borrow().contains(&group);
        let arrow = Image::builder().icon_name(if open { "pan-down-symbolic" } else { "pan-end-symbolic" }).pixel_size(11).build();
        let toggle = Button::builder().child(&arrow).has_frame(false).tooltip_text(name).valign(Align::Center).build();
        button::style(&toggle, button::Look::Icon, 0, 0);
        toggle.set_size_request(16, 16);
        let pane = Rc::downgrade(self);
        toggle.connect_clicked(move |_| {
            let Some(pane) = pane.upgrade() else { return };
            {
                let mut collapsed = pane.collapsed.borrow_mut();
                if !collapsed.remove(&group) {
                    collapsed.insert(group);
                }
            }
            pane.show();
        });
        row.append(&toggle);
        if let Some(members) = members {
            let check = CheckButton::builder().css_classes(["menubar-check"]).valign(Align::Center).tooltip_text(name).build();
            let (pane, all) = (Rc::downgrade(self), members.clone());
            check.connect_toggled(move |check| {
                if let Some(pane) = pane.upgrade() {
                    let on = check.is_active();
                    pane.change(|saved| all.iter().for_each(|action| saved.set_enabled(*action, on)));
                }
            });
            row.append(&check);
            self.controls.borrow_mut().push(Box::new(move |saved| {
                // Las que no tienen combinación no cuentan: no se pueden activar.
                let usable: Vec<_> =
                    members.iter().filter(|a| saved.shortcuts.combo(**a, saved.use_super).is_some()).map(|a| saved.is_enabled(*a)).collect();
                let on = usable.iter().filter(|on| **on).count();
                check.set_sensitive(!usable.is_empty());
                check.set_inconsistent(on > 0 && on < usable.len());
                check.set_active(on > 0 && on == usable.len());
            }));
        }
        row.append(&title(name));
        row
    }

    // ---- Atajos de app ----

    fn apps(self: &Rc<Self>) -> Overlay {
        let shortcuts = ShortcutsConfig::load().apps;
        let mut apps: Vec<String> = shortcuts.iter().map(|s| s.app.clone()).filter(|app| !app.is_empty()).collect();
        apps.sort_by_key(|app| app_name(app).to_lowercase());
        apps.dedup();
        apps.insert(0, String::new());
        let mut rows = Vec::new();
        // A qué atajo corresponde cada fila.
        let mut of_row = Vec::new();
        for app in &apps {
            let heading = GtkBox::builder().css_classes(["shortcut-row"]).build();
            heading.append(&title(&app_name(app)));
            rows.push(heading);
            of_row.push(None);
            for (index, shortcut) in shortcuts.iter().enumerate().filter(|(_, s)| s.app == *app) {
                rows.push(self.app_row(index, shortcut));
                of_row.push(Some(index));
            }
        }
        let card = Rc::new(ListCard::new(ListOptions { header: Some(&hint()), min_height: 0, accent: false, selectable: true, bar: Some(false) }));
        card.set_rows(rows);
        for (row, shortcut) in of_row.iter().enumerate() {
            if let Some(row) = card.list.row_at_index(row as i32).filter(|_| shortcut.is_none()) {
                row.set_selectable(false);
                row.set_activatable(false);
            }
        }
        let remove = card.remove.clone();
        card.list.connect_selected_rows_changed(move |list| remove.set_sensitive(list.selected_row().is_some()));
        let (pane, list) = (Rc::downgrade(self), card.list.downgrade());
        card.remove.connect_clicked(move |_| {
            let row = list.upgrade().and_then(|list| list.selected_row()).map(|row| row.index() as usize);
            if let (Some(pane), Some(index)) = (pane.upgrade(), row.and_then(|row| of_row.get(row).copied().flatten())) {
                pane.change(|saved| {
                    if index < saved.shortcuts.apps.len() {
                        saved.shortcuts.apps.remove(index);
                    }
                });
                pane.show();
            }
        });
        let pane = Rc::downgrade(self);
        card.add.connect_clicked(move |_| {
            if let Some(pane) = pane.upgrade() {
                pane.add_app_shortcut();
            }
        });
        card.root.clone()
    }

    fn app_row(self: &Rc<Self>, index: usize, shortcut: &AppShortcut) -> GtkBox {
        let check = CheckButton::builder().css_classes(["menubar-check"]).valign(Align::Center).tooltip_text(&shortcut.menu_title).build();
        let edit = {
            let pane = Rc::downgrade(self);
            move |edit: &dyn Fn(&mut AppShortcut)| {
                if let Some(pane) = pane.upgrade() {
                    pane.change(|saved| {
                        if let Some(shortcut) = saved.shortcuts.apps.get_mut(index) {
                            edit(shortcut);
                        }
                    });
                }
            }
        };
        let set_keys = edit.clone();
        let keys = KeysField::new(false, move |combo| {
            set_keys(&|shortcut| {
                shortcut.keys = combo.clone();
                shortcut.enabled = true;
            });
        });
        let warning = warning();
        let row = shortcut_row(22, &check, &shortcut.menu_title, &warning, &keys);
        check.connect_toggled(move |check| {
            let on = check.is_active();
            edit(&|shortcut| shortcut.enabled = on);
        });
        self.controls.borrow_mut().push(Box::new(move |saved| {
            let Some(shortcut) = saved.shortcuts.apps.get(index) else { return };
            check.set_active(shortcut.enabled);
            keys.show(&shortcut.keys.symbols(), true, Some(&shortcut.keys.spelled_out()));
            // Los del entorno van primero.
            let other = ShortcutAction::ALL.iter().find(|a| saved.shortcuts.active_combo(**a, saved.use_super).as_ref() == Some(&shortcut.keys));
            warning.set_visible(shortcut.enabled && other.is_some());
            if let Some(other) = other {
                warning.set_tooltip_text(Some(&tf("settings_keyboard.sc_conflict", &[("name", t(other.label_key()))])));
            }
        }));
        row
    }

    fn add_app_shortcut(self: &Rc<Self>) {
        let sheet = Sheet::plain(&self.window, t("settings_keyboard.sc_apps"), 440);
        // Las del Dock son las que más se usan; las demás, con «Otra…».
        let mut apps = vec![(String::new(), t("settings_keyboard.sc_all_apps").to_string())];
        let launcher = DockConfig::load_or_create_default().apps.into_iter().filter(|app| !app.opens_canopy());
        apps.extend(launcher.filter_map(|app| Some((app.matchers.first()?.clone(), app.name))));
        let names: Vec<&str> = apps.iter().map(|(_, name)| name.as_str()).collect();
        let app = Select::wide(&names, 0);
        let apps = Rc::new(RefCell::new(apps));
        let (weak, listed, window) = (Rc::downgrade(&app), apps.clone(), self.window.clone());
        app.set_actions(vec![malus_de_ui::select::SelectAction {
            label: t("settings_keyboard.sc_other_app").to_string(),
            enabled: true,
            on_activate: Rc::new(move || {
                let request = ChooserRequest::open(t("settings_keyboard.sc_other_app_title")).folder(Some(PathBuf::from(APPLICATIONS_FOLDER)));
                let (weak, listed) = (weak.clone(), listed.clone());
                malus_de_ui::file_chooser::choose(Some(window.upcast_ref()), request, move |paths| {
                    let entry = paths.first().and_then(|path| malus_de_common::apps::parse_desktop_file_any(path));
                    let (Some(select), Some(entry)) = (weak.upgrade(), entry) else { return };
                    let Some(id) = entry.matchers.first().cloned() else { return };
                    let mut apps = listed.borrow_mut();
                    let index = apps.iter().position(|(known, _)| *known == id).unwrap_or(apps.len());
                    if index == apps.len() {
                        apps.push((id, entry.name));
                    }
                    let names = apps.iter().map(|(_, name)| name.clone()).collect();
                    select.set_items(names, index as u32);
                });
            }),
        }]);
        let menu_title = Entry::builder().css_classes(["sharing-entry"]).hexpand(true).build();
        let add = Rc::new(RefCell::new(None::<Button>));
        let chosen = Rc::new(RefCell::new(None::<Combo>));
        let ready = {
            let (add, chosen, menu_title) = (add.clone(), chosen.clone(), menu_title.clone());
            Rc::new(move || {
                if let Some(add) = add.borrow().as_ref() {
                    add.set_sensitive(chosen.borrow().is_some() && !menu_title.text().trim().is_empty());
                }
            })
        };
        let slot: Rc<RefCell<std::rc::Weak<KeysField>>> = Rc::default();
        let keys = {
            let (slot, chosen, ready) = (slot.clone(), chosen.clone(), ready.clone());
            KeysField::new(true, move |combo| {
                if let Some(field) = slot.borrow().upgrade() {
                    field.show(&combo.symbols(), true, Some(&combo.spelled_out()));
                }
                chosen.replace(Some(combo));
                ready();
            })
        };
        slot.replace(Rc::downgrade(&keys));
        keys.show(t("settings_keyboard.sc_press_here"), false, None);
        let keys_line = GtkBox::builder().hexpand(true).build();
        keys_line.append(&keys.root);

        let form = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).build();
        form.append(&form_line(t("settings_keyboard.sc_app"), app.widget()));
        form.append(&form_line(t("settings_keyboard.sc_menu_title"), &field::wrap(&menu_title, Some(tokens::radius::BUTTON))));
        let explained = note(t("settings_keyboard.sc_menu_title_hint"));
        explained.set_margin_start(FORM_LABEL + 8);
        form.append(&explained);
        form.append(&form_line(t("settings_keyboard.sc_keys"), &keys_line));
        sheet.body.append(&form);

        sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
        let confirm = sheet.button(t("settings_keyboard.done_btn"), surface::Pill::Accent);
        confirm.set_sensitive(false);
        add.replace(Some(confirm.clone()));
        let changed = ready.clone();
        menu_title.connect_changed(move |_| changed());
        let (pane, dialog, name) = (Rc::downgrade(self), sheet.dialog.clone(), menu_title.clone());
        confirm.connect_clicked(move |_| {
            // `keys` vive lo que la hoja.
            let _ = &keys;
            let Some(combo) = chosen.borrow().clone() else { return };
            let app = apps.borrow().get(app.selected() as usize).map(|(id, _)| id.clone()).unwrap_or_default();
            let shortcut = AppShortcut { app, menu_title: name.text().trim().to_string(), keys: combo, enabled: true };
            if let Some(pane) = pane.upgrade() {
                pane.change(|saved| saved.shortcuts.apps.push(shortcut));
                pane.show();
            }
            crate::close_attached_modal(&dialog);
        });
        sheet.present();
        menu_title.grab_focus();
    }

    // ---- Teclas modificadoras ----

    fn modifier_keys(self: &Rc<Self>, body: &GtkBox) {
        let keyboards = keyboards();
        if self.keyboard.borrow().is_empty() {
            self.keyboard.replace(keyboards.first().cloned().unwrap_or_default());
        }
        let names: Vec<&str> = keyboards.iter().map(String::as_str).collect();
        let at = keyboards.iter().position(|name| *name == *self.keyboard.borrow()).unwrap_or(0);
        let which = Select::new(&names, at as u32);
        let pane = Rc::downgrade(self);
        which.connect_changed(move |index| {
            if let Some(pane) = pane.upgrade() {
                pane.keyboard.replace(keyboards.get(index as usize).cloned().unwrap_or_default());
                pane.show();
            }
        });
        body.append(&select_row(t("settings_keyboard.mod_select"), &which));
        let hint = note(t("settings_keyboard.mod_hint"));
        hint.set_margin_start(10);
        hint.set_margin_end(10);
        body.append(&hint);
        let map = KeyboardPrefsConfig::load().modifier_map(&self.keyboard.borrow());
        let keys: [(&str, fn(&mut ModifierMap) -> &mut ModifierRole); 5] = [
            ("settings_keyboard.mod_key_caps", |m| &mut m.caps_lock),
            ("settings_keyboard.mod_key_control", |m| &mut m.control),
            ("settings_keyboard.mod_key_option", |m| &mut m.option),
            ("settings_keyboard.mod_key_command", |m| &mut m.command),
            ("settings_keyboard.mod_key_globe", |m| &mut m.globe),
        ];
        let roles: Vec<&str> = ModifierRole::ALL.into_iter().map(role_name).collect();
        let group = GtkBox::builder().orientation(Orientation::Vertical).build();
        for (label, role) in keys {
            let mut map = map.clone();
            let chosen = *role(&mut map);
            let at = ModifierRole::ALL.iter().position(|r| *r == chosen).unwrap_or(0);
            let select = Select::new(&roles, at as u32);
            let pane = Rc::downgrade(self);
            select.connect_changed(move |index| {
                let Some(pane) = pane.upgrade() else { return };
                let mut prefs = KeyboardPrefsConfig::load();
                let mut map = prefs.modifier_map(&pane.keyboard.borrow());
                *role(&mut map) = ModifierRole::ALL[index as usize];
                prefs.set_modifier_map(map);
                save_prefs(&prefs);
            });
            let row = select_row(t(label), &select);
            if let Some(name) = row.first_child().and_then(|text| text.first_child()).and_downcast::<Label>() {
                name.set_wrap(false);
            }
            group.append(&row);
        }
        body.append(&group);
    }
}

fn save_prefs(prefs: &KeyboardPrefsConfig) {
    if let Err(err) = prefs.save() {
        tracing::warn!("no se pudo guardar keyboard.toml: {err}");
    }
    reload_input();
}

fn role_name(role: ModifierRole) -> &'static str {
    t(match role {
        ModifierRole::CapsLock => "settings_keyboard.mod_caps",
        ModifierRole::Control => "settings_keyboard.mod_control",
        ModifierRole::Option => "settings_keyboard.mod_option",
        ModifierRole::Command => "settings_keyboard.mod_command",
        ModifierRole::Escape => "settings_keyboard.mod_escape",
        ModifierRole::Globe => "settings_keyboard.mod_globe",
        ModifierRole::Nothing => "settings_keyboard.mod_nothing",
    })
}

fn app_name(id: &str) -> String {
    if id.is_empty() {
        return t("settings_keyboard.sc_all_apps").to_string();
    }
    malus_de_common::apps::application_for_window(id).map_or_else(|| id.to_string(), |app| app.name)
}

/// Cómo cambiar un atajo, sobre la lista.
fn hint() -> GtkBox {
    let holder = GtkBox::builder().css_classes(["shortcut-hint"]).build();
    holder.append(&note(t("settings_keyboard.sc_hint")));
    holder
}

fn striped_card(rows: Vec<GtkBox>, bar: Option<bool>) -> Overlay {
    let card = ListCard::new(ListOptions { header: Some(&hint()), min_height: 0, accent: false, selectable: false, bar });
    card.set_rows(rows);
    card.root
}

fn warning() -> Image {
    Image::builder().icon_name("dialog-warning-symbolic").pixel_size(14).css_classes(["shortcut-conflict"]).visible(false).build()
}

fn shortcut_row(indent: i32, check: &CheckButton, name: &str, warning: &Image, keys: &KeysField) -> GtkBox {
    let row = GtkBox::builder().spacing(8).css_classes(["shortcut-row"]).build();
    check.set_margin_start(indent);
    row.append(check);
    let name = title(name);
    name.set_hexpand(true);
    row.append(&name);
    row.append(warning);
    row.append(&keys.root);
    row
}

const FORM_LABEL: i32 = 126;

/// Línea de un formulario: la etiqueta a la derecha de su columna y el control a lo ancho.
fn form_line(text: &str, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let line = GtkBox::builder().spacing(8).build();
    let label = title(&tf("settings_keyboard.form_label", &[("name", text)]));
    label.set_width_request(FORM_LABEL);
    label.set_xalign(1.0);
    label.set_wrap(false);
    line.append(&label);
    control.set_hexpand(true);
    line.append(control);
    line
}

fn function_keys() -> Overlay {
    let prefs = KeyboardPrefsConfig::load();
    // Sin elegir: en un teclado de Apple mandan los dibujos, y en los demás F1 es F1.
    let apple = keyboards().first().is_some_and(|name| name.contains("Apple") || name.contains("Magic Keyboard"));
    let switch = MacSwitch::new(prefs.standard_function_keys.unwrap_or(!apple));
    switch.connect_state_set(|_, on| {
        let mut prefs = KeyboardPrefsConfig::load();
        prefs.standard_function_keys = Some(on);
        save_prefs(&prefs);
        glib::Propagation::Proceed
    });
    let row = list::row(t("settings_keyboard.fn_title"), Some(t("settings_keyboard.fn_sub")), switch.widget());
    list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[row])
}

// ---- Teclados ----

/// Los teclados conectados, por el nombre con el que se presentan.
fn keyboards() -> Vec<String> {
    keyboards_in(&std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default())
}

/// `devices` es `/proc/bus/input/devices`. Los botones de un ratón o de encendido también dicen ser
/// teclados: cuentan los que tienen letras.
fn keyboards_in(devices: &str) -> Vec<String> {
    /// De la Q a la P y de la A a la L (`KEY_Q`..=`KEY_P`, `KEY_A`..=`KEY_L`).
    const LETTERS: u64 = (0x3ff << 16) | (0x1ff << 30);
    let mut names: Vec<String> = Vec::new();
    for device in devices.split("\n\n") {
        let field = |prefix: &str| device.lines().find_map(|line| line.strip_prefix(prefix)).map(str::trim);
        let letters = field("B: KEY=").and_then(|keys| keys.split_whitespace().last()).and_then(|low| u64::from_str_radix(low, 16).ok());
        if letters.is_none_or(|keys| keys & LETTERS != LETTERS) {
            continue;
        }
        let name = field("N: Name=").map(|name| name.trim_matches('"').to_string()).unwrap_or_default();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_devices_with_letters_are_keyboards() {
        let devices = "\
I: Bus=0003\nN: Name=\"Teclado USB\"\nH: Handlers=sysrq kbd leds event3 \nB: EV=120013\nB: KEY=1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe\n
I: Bus=0003\nN: Name=\"Teclado USB\"\nB: KEY=1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe\n
I: Bus=0003\nN: Name=\"Mouse USB\"\nH: Handlers=mouse0 event4 \nB: KEY=ff0000 0 0 0 0\n
I: Bus=0019\nN: Name=\"Power Button\"\nH: Handlers=kbd event0 \nB: KEY=10000000000000 0\n";
        assert_eq!(keyboards_in(devices), ["Teclado USB"]);
        assert!(keyboards_in("").is_empty());
    }

    fn saved() -> Saved {
        Saved { shortcuts: ShortcutsConfig::default(), dock: DesktopDockConfig::default(), use_super: true }
    }

    #[test]
    fn choosing_keys_takes_over_from_the_dock_section() {
        let mut saved = saved();
        let action = ShortcutAction::MissionControl;
        saved.dock.mission_control_key = MissionKey::F3;
        assert!(saved.is_enabled(action));
        saved.set_enabled(action, false);
        assert_eq!(saved.dock.mission_control_key, MissionKey::None);
        assert!(!saved.is_enabled(action));
        saved.set_enabled(action, true);
        assert_eq!(saved.dock.mission_control_key, MissionKey::Default);
        assert!(saved.is_enabled(action));
        saved.dock.mission_control_key = MissionKey::F3;
        saved.set_combo(action, "ctrl+super+m".parse().unwrap());
        assert_eq!(saved.dock.mission_control_key, MissionKey::Default);
        assert_eq!(saved.shortcuts.combo(action, true).unwrap().to_string(), "ctrl+super+m");
        saved.restore(Category::MissionControl);
        assert_eq!(saved.shortcuts, ShortcutsConfig::default());
    }

    #[test]
    fn a_view_with_its_own_key_does_not_clash() {
        let mut saved = saved();
        let (taken, action) = (ShortcutAction::MissionControl, ShortcutAction::Center);
        saved.set_combo(action, "ctrl+Up".parse().unwrap());
        assert_eq!(saved.conflict(action), Some(taken));
        saved.dock.mission_control_key = MissionKey::F3;
        assert_eq!(saved.conflict(action), None);
    }
}
