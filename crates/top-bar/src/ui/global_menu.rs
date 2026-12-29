use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Label, MenuButton, Orientation, Popover, Separator};
use malus_de_common::i18n::{t, tf};
use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use tracing::{info, warn};

use crate::services::dbusmenu::{
    ActiveWindowKeys, DbusMenuCategory, DbusMenuService,
};
use crate::services::gtk_menu::GtkMenu;
use crate::ui::dbus_rows::{self, Target};
use malus_de_common::ipc::GtkMenuAddress;

#[derive(Clone)]
pub struct GlobalMenuHandles {
    pub container: GtkBox,
    pub app_title_label: Label,
    pub app_menu_popover: Popover,
    pub app_menu_content: GtkBox,
    pub app_menu_submenus: Rc<RefCell<Vec<Popover>>>,
    pub app_menu_is_branches: Rc<Cell<bool>>,
    /// App cuyo menú con nombre viene de su dbusmenu (`x-malus-app-menu`).
    pub app_menu_dbus_app: Rc<RefCell<Option<String>>>,
    pub hide_btn: Rc<RefCell<Option<Button>>>,
    pub quit_btn: Rc<RefCell<Option<Button>>>,
    pub menus_container: GtkBox,
    pub dbus_menu_service: Arc<DbusMenuService>,
    pub current_active: Rc<RefCell<(Option<String>, Option<String>, ActiveWindowKeys)>>,
    /// Menú que publica por D-Bus la app GTK activa.
    pub gtk_menu: Rc<RefCell<GtkMenuState>>,
}

/// Lo que se sabe del menú GTK de la ventana activa.
#[derive(Default)]
pub struct GtkMenuState {
    address: Option<GtkMenuAddress>,
    /// Ya leído (o leyéndose, si `menu` está vacío). Se conserva al cambiar de app para no volver
    /// a leerlo si se regresa a la misma.
    opened: Option<GtkMenuAddress>,
    menu: Option<Rc<GtkMenu>>,
    /// Los títulos de la barra son los de `menu`.
    shown: bool,
}

impl GtkMenuState {
    /// El menú cuyos títulos están en la barra.
    pub fn visible_menu(&self) -> Option<Rc<GtkMenu>> {
        self.menu.clone().filter(|_| self.shown)
    }
}

/// Activa el elemento de menú que se llama `title` en la app activa.
pub fn activate_menu_item(handles: &GlobalMenuHandles, title: &str) {
    super::menu_shortcuts::activate(handles, title);
}

#[derive(Clone, Copy)]
pub enum MenuAction {
    HideActiveWindow,
    CloseActiveWindow,
    Command(&'static [&'static str]),
    None,
}

pub struct MenuItemDef {
    pub label: &'static str,
    pub shortcut: Option<&'static str>,
    pub action: MenuAction,
    pub is_separator: bool,
}

impl MenuItemDef {
    pub const fn item(
        label: &'static str,
        shortcut: Option<&'static str>,
        action: MenuAction,
    ) -> Self {
        Self {
            label,
            shortcut,
            action,
            is_separator: false,
        }
    }

    pub const fn separator() -> Self {
        Self {
            label: "",
            shortcut: None,
            action: MenuAction::None,
            is_separator: true,
        }
    }
}

pub struct MenuCategoryDef {
    pub title: &'static str,
    pub items: &'static [MenuItemDef],
}

// =========================================================================
// Definiciones auténticas de Menú Global para aplicaciones comunes y macOS
// =========================================================================

// --- 1. Firefox ---
const FIREFOX_MENUS: &[MenuCategoryDef] = &[
    MenuCategoryDef {
        title: "global_menu.cat_file",
        items: &[
            MenuItemDef::item(
                "global_menu.new_tab",
                Some("⌘T"),
                MenuAction::Command(&["firefox", "--new-tab", "about:blank"]),
            ),
            MenuItemDef::item(
                "global_menu.new_window",
                Some("⌘N"),
                MenuAction::Command(&["firefox", "--new-window"]),
            ),
            MenuItemDef::item(
                "global_menu.new_private_window",
                Some("⇧⌘P"),
                MenuAction::Command(&["firefox", "--private-window"]),
            ),
            MenuItemDef::item("global_menu.open_file", Some("⌘O"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.close_tab", Some("⌘W"), MenuAction::None),
            MenuItemDef::item(
                "global_menu.close_window",
                Some("⇧⌘W"),
                MenuAction::CloseActiveWindow,
            ),
            MenuItemDef::item("global_menu.save_page_as", Some("⌘S"), MenuAction::None),
            MenuItemDef::item("global_menu.print_ellipsis", Some("⌘P"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_edit",
        items: &[
            MenuItemDef::item("global_menu.undo", Some("⌘Z"), MenuAction::None),
            MenuItemDef::item("global_menu.redo", Some("⇧⌘Z"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.cut", Some("⌘X"), MenuAction::None),
            MenuItemDef::item("global_menu.copy", Some("⌘C"), MenuAction::None),
            MenuItemDef::item("global_menu.paste", Some("⌘V"), MenuAction::None),
            MenuItemDef::item("global_menu.select_all", Some("⌘A"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.find_in_page", Some("⌘F"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_view",
        items: &[
            MenuItemDef::item("global_menu.zoom_in", Some("⌘+"), MenuAction::None),
            MenuItemDef::item("global_menu.zoom_out", Some("⌘-"), MenuAction::None),
            MenuItemDef::item("global_menu.actual_size", Some("⌘0"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.full_screen", Some("F11"), MenuAction::None),
            MenuItemDef::item("global_menu.bookmarks_sidebar", Some("⌘B"), MenuAction::None),
            MenuItemDef::item("global_menu.history_sidebar", Some("⌘H"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_history",
        items: &[
            MenuItemDef::item("global_menu.back", Some("⌘["), MenuAction::None),
            MenuItemDef::item("global_menu.forward", Some("⌘]"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item(
                "global_menu.recently_closed_tabs",
                Some("⇧⌘T"),
                MenuAction::None,
            ),
            MenuItemDef::item("global_menu.show_all_history", Some("⇧⌘H"), MenuAction::None),
            MenuItemDef::item(
                "global_menu.clear_recent_history",
                Some("global_menu.shortcut_clear_history"),
                MenuAction::None,
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_bookmarks",
        items: &[
            MenuItemDef::item("global_menu.add_bookmark", Some("⌘D"), MenuAction::None),
            MenuItemDef::item(
                "global_menu.show_all_bookmarks",
                Some("⌥⌘B"),
                MenuAction::None,
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_tools",
        items: &[
            MenuItemDef::item("global_menu.downloads", Some("⌘J"), MenuAction::None),
            MenuItemDef::item(
                "global_menu.addons_and_themes",
                Some("⇧⌘A"),
                MenuAction::Command(&["firefox", "about:addons"]),
            ),
            MenuItemDef::item(
                "global_menu.developer_tools",
                Some("F12"),
                MenuAction::None,
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_window",
        items: &[
            MenuItemDef::item("global_menu.minimize", Some("⌘M"), MenuAction::HideActiveWindow),
            MenuItemDef::item("global_menu.zoom", None, MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.next_tab", Some("⌃⇥"), MenuAction::None),
            MenuItemDef::item("global_menu.previous_tab", Some("⌃⇧⇥"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_help",
        items: &[
            MenuItemDef::item(
                "global_menu.firefox_help",
                Some("F1"),
                MenuAction::Command(&["firefox", "https://support.mozilla.org"]),
            ),
            MenuItemDef::item(
                "global_menu.troubleshooting_info",
                None,
                MenuAction::Command(&["firefox", "about:support"]),
            ),
            MenuItemDef::separator(),
            MenuItemDef::item(
                "global_menu.about_firefox",
                None,
                MenuAction::Command(&["firefox", "about:about"]),
            ),
        ],
    },
];

// --- 2. Archivos / Nautilus ---
const NAUTILUS_MENUS: &[MenuCategoryDef] = &[
    MenuCategoryDef {
        title: "global_menu.cat_file",
        items: &[
            MenuItemDef::item(
                "global_menu.new_window",
                Some("⌘N"),
                MenuAction::Command(&["nautilus", "--new-window"]),
            ),
            MenuItemDef::item("global_menu.new_tab", Some("⌘T"), MenuAction::None),
            MenuItemDef::item("global_menu.new_folder", Some("⇧⌘N"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.properties", Some("⌘I"), MenuAction::None),
            MenuItemDef::item(
                "global_menu.close_window",
                Some("⌘W"),
                MenuAction::CloseActiveWindow,
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_edit",
        items: &[
            MenuItemDef::item("global_menu.cut", Some("⌘X"), MenuAction::None),
            MenuItemDef::item("global_menu.copy", Some("⌘C"), MenuAction::None),
            MenuItemDef::item("global_menu.paste", Some("⌘V"), MenuAction::None),
            MenuItemDef::item("global_menu.select_all", Some("⌘A"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_view",
        items: &[
            MenuItemDef::item("global_menu.icon_grid", Some("⌘1"), MenuAction::None),
            MenuItemDef::item("global_menu.detailed_list", Some("⌘2"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.show_hidden_files", Some("⌘H"), MenuAction::None),
            MenuItemDef::item("global_menu.reload", Some("⌘R"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_go",
        items: &[
            MenuItemDef::item(
                "global_menu.home_folder",
                Some("⌥⌘H"),
                MenuAction::Command(&["nautilus"]),
            ),
            MenuItemDef::item(
                "global_menu.downloads",
                Some("⌥⌘L"),
                MenuAction::Command(&["nautilus", "Downloads"]),
            ),
            MenuItemDef::item(
                "global_menu.documents",
                Some("⌥⌘D"),
                MenuAction::Command(&["nautilus", "Documents"]),
            ),
            MenuItemDef::item(
                "global_menu.trash",
                Some("⌥⌘T"),
                MenuAction::Command(&["nautilus", "trash:///"]),
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_window",
        items: &[
            MenuItemDef::item("global_menu.minimize", Some("⌘M"), MenuAction::HideActiveWindow),
            MenuItemDef::item("global_menu.close", Some("⌘W"), MenuAction::CloseActiveWindow),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_help",
        items: &[
            MenuItemDef::item("global_menu.files_help", Some("F1"), MenuAction::None),
            MenuItemDef::item("global_menu.about_files", None, MenuAction::None),
        ],
    },
];

// --- 2.1 LibreOffice (Writer / Calc / Impress) ---
const LIBREOFFICE_MENUS: &[MenuCategoryDef] = &[
    MenuCategoryDef {
        title: "global_menu.cat_file",
        items: &[
            MenuItemDef::item(
                "global_menu.new_item",
                Some("⌘N"),
                MenuAction::Command(&["libreoffice", "--writer"]),
            ),
            MenuItemDef::item("global_menu.open_ellipsis", Some("⌘O"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.save", Some("⌘S"), MenuAction::None),
            MenuItemDef::item("global_menu.save_as", Some("⇧⌘S"), MenuAction::None),
            MenuItemDef::item("global_menu.export_pdf", None, MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.print_ellipsis", Some("⌘P"), MenuAction::None),
            MenuItemDef::item(
                "global_menu.close_window",
                Some("⌘W"),
                MenuAction::CloseActiveWindow,
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_edit_alt",
        items: &[
            MenuItemDef::item("global_menu.undo", Some("⌘Z"), MenuAction::None),
            MenuItemDef::item("global_menu.redo", Some("⇧⌘Z"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.cut", Some("⌘X"), MenuAction::None),
            MenuItemDef::item("global_menu.copy", Some("⌘C"), MenuAction::None),
            MenuItemDef::item("global_menu.paste", Some("⌘V"), MenuAction::None),
            MenuItemDef::item("global_menu.paste_plain_text", Some("⌥⇧⌘V"), MenuAction::None),
            MenuItemDef::item("global_menu.select_all", Some("⌘A"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.find_ellipsis", Some("⌘F"), MenuAction::None),
            MenuItemDef::item(
                "global_menu.find_and_replace_ellipsis",
                Some("⌥⌘F"),
                MenuAction::None,
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_view",
        items: &[
            MenuItemDef::item("global_menu.normal_layout", None, MenuAction::None),
            MenuItemDef::item("global_menu.web_layout", None, MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.sidebar", Some("⌘F13"), MenuAction::None),
            MenuItemDef::item("global_menu.rulers", Some("⇧⌘R"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.full_screen", Some("⇧⌘J"), MenuAction::None),
            MenuItemDef::item("global_menu.zoom_ellipsis", None, MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_insert",
        items: &[
            MenuItemDef::item(
                "global_menu.page_break",
                Some("global_menu.shortcut_page_break"),
                MenuAction::None,
            ),
            MenuItemDef::item("global_menu.image_ellipsis", None, MenuAction::None),
            MenuItemDef::item("global_menu.table_ellipsis", Some("⌘F12"), MenuAction::None),
            MenuItemDef::item("global_menu.chart_ellipsis", None, MenuAction::None),
            MenuItemDef::item("global_menu.hyperlink_ellipsis", Some("⌘K"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.header_and_footer", None, MenuAction::None),
            MenuItemDef::item("global_menu.page_number", None, MenuAction::None),
            MenuItemDef::item("global_menu.comment", Some("⌥⌘C"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_format",
        items: &[
            MenuItemDef::item("global_menu.text_formatting", None, MenuAction::None),
            MenuItemDef::item("global_menu.spacing_and_indent", None, MenuAction::None),
            MenuItemDef::item("global_menu.alignment", None, MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.paragraph_ellipsis", None, MenuAction::None),
            MenuItemDef::item("global_menu.character_ellipsis", None, MenuAction::None),
            MenuItemDef::item("global_menu.page_ellipsis", None, MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.clear_direct_formatting", Some("⌘M"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_tools",
        items: &[
            MenuItemDef::item("global_menu.spelling_ellipsis", Some("F7"), MenuAction::None),
            MenuItemDef::item("global_menu.word_count", None, MenuAction::None),
            MenuItemDef::item("global_menu.language", None, MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.customize_ellipsis", None, MenuAction::None),
            MenuItemDef::item("global_menu.options_ellipsis", Some("⌥F12"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_window",
        items: &[
            MenuItemDef::item("global_menu.new_window", None, MenuAction::None),
            MenuItemDef::item("global_menu.minimize", Some("⌘M"), MenuAction::HideActiveWindow),
            MenuItemDef::item("global_menu.close", Some("⌘W"), MenuAction::CloseActiveWindow),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_help",
        items: &[
            MenuItemDef::item("global_menu.libreoffice_help", Some("F1"), MenuAction::None),
            MenuItemDef::item("global_menu.about_libreoffice", None, MenuAction::None),
        ],
    },
];

// --- 3. Terminal / Ptyxis ---
const TERMINAL_MENUS: &[MenuCategoryDef] = &[
    MenuCategoryDef {
        title: "global_menu.cat_terminal",
        items: &[
            MenuItemDef::item(
                "global_menu.new_window",
                Some("⇧⌘N"),
                MenuAction::Command(&["ptyxis", "--new-window"]),
            ),
            MenuItemDef::item(
                "global_menu.new_tab",
                Some("⇧⌘T"),
                MenuAction::Command(&["ptyxis", "--tab"]),
            ),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.close_tab", Some("⇧⌘W"), MenuAction::None),
            MenuItemDef::item(
                "global_menu.close_window",
                Some("⇧⌘Q"),
                MenuAction::CloseActiveWindow,
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_edit_alt",
        items: &[
            MenuItemDef::item("global_menu.copy", Some("⇧⌘C"), MenuAction::None),
            MenuItemDef::item("global_menu.paste", Some("⇧⌘V"), MenuAction::None),
            MenuItemDef::item("global_menu.select_all", Some("⇧⌘A"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.find_ellipsis", Some("⇧⌘F"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_view",
        items: &[
            MenuItemDef::item("global_menu.zoom_in", Some("⌘+"), MenuAction::None),
            MenuItemDef::item("global_menu.zoom_out", Some("⌘-"), MenuAction::None),
            MenuItemDef::item("global_menu.normal_size", Some("⌘0"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.full_screen", Some("F11"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_window",
        items: &[MenuItemDef::item(
            "global_menu.minimize",
            Some("⌘M"),
            MenuAction::HideActiveWindow,
        )],
    },
    MenuCategoryDef {
        title: "global_menu.cat_help",
        items: &[
            MenuItemDef::item("global_menu.keyboard_shortcuts", Some("F1"), MenuAction::None),
            MenuItemDef::item("global_menu.about_terminal", None, MenuAction::None),
        ],
    },
];

// --- 4. Editor de Texto ---
const TEXT_EDITOR_MENUS: &[MenuCategoryDef] = &[
    MenuCategoryDef {
        title: "global_menu.cat_file",
        items: &[
            MenuItemDef::item(
                "global_menu.new_document",
                Some("⌘N"),
                MenuAction::Command(&["gnome-text-editor"]),
            ),
            MenuItemDef::item("global_menu.open_ellipsis", Some("⌘O"), MenuAction::None),
            MenuItemDef::item("global_menu.save", Some("⌘S"), MenuAction::None),
            MenuItemDef::item("global_menu.save_as", Some("⇧⌘S"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.close", Some("⌘W"), MenuAction::CloseActiveWindow),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_edit_alt",
        items: &[
            MenuItemDef::item("global_menu.undo", Some("⌘Z"), MenuAction::None),
            MenuItemDef::item("global_menu.redo", Some("⇧⌘Z"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.cut", Some("⌘X"), MenuAction::None),
            MenuItemDef::item("global_menu.copy", Some("⌘C"), MenuAction::None),
            MenuItemDef::item("global_menu.paste", Some("⌘V"), MenuAction::None),
            MenuItemDef::item("global_menu.select_all", Some("⌘A"), MenuAction::None),
            MenuItemDef::separator(),
            MenuItemDef::item("global_menu.find_and_replace", Some("⌘F"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_view",
        items: &[
            MenuItemDef::item("global_menu.line_numbers", None, MenuAction::None),
            MenuItemDef::item("global_menu.word_wrap", None, MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_window",
        items: &[MenuItemDef::item(
            "global_menu.minimize",
            Some("⌘M"),
            MenuAction::HideActiveWindow,
        )],
    },
    MenuCategoryDef {
        title: "global_menu.cat_help",
        items: &[MenuItemDef::item(
            "global_menu.about_text_editor",
            None,
            MenuAction::None,
        )],
    },
];

// --- 5. Calculadora ---
const CALCULATOR_MENUS: &[MenuCategoryDef] = &[
    MenuCategoryDef {
        title: "global_menu.cat_mode",
        items: &[
            MenuItemDef::item("global_menu.calc_basic_mode", Some("⌘1"), MenuAction::None),
            MenuItemDef::item("global_menu.calc_advanced_mode", Some("⌘2"), MenuAction::None),
            MenuItemDef::item("global_menu.calc_financial_mode", Some("⌘3"), MenuAction::None),
            MenuItemDef::item("global_menu.calc_programming_mode", Some("⌘4"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_edit_alt",
        items: &[
            MenuItemDef::item("global_menu.copy_result", Some("⌘C"), MenuAction::None),
            MenuItemDef::item("global_menu.paste_value", Some("⌘V"), MenuAction::None),
            MenuItemDef::item("global_menu.undo", Some("⌘Z"), MenuAction::None),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_view",
        items: &[MenuItemDef::item(
            "global_menu.calculation_history",
            Some("⌘H"),
            MenuAction::None,
        )],
    },
    MenuCategoryDef {
        title: "global_menu.cat_window",
        items: &[
            MenuItemDef::item("global_menu.minimize", Some("⌘M"), MenuAction::HideActiveWindow),
            MenuItemDef::item("global_menu.close", Some("⌘W"), MenuAction::CloseActiveWindow),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_help",
        items: &[MenuItemDef::item(
            "global_menu.about_calculator",
            None,
            MenuAction::None,
        )],
    },
];

// --- 6. Menú General por defecto (Malus DE) ---
const DEFAULT_MENUS: &[MenuCategoryDef] = &[
    MenuCategoryDef {
        title: "global_menu.cat_file",
        items: &[
            MenuItemDef::item(
                "global_menu.canopy_search",
                Some("global_menu.shortcut_canopy"),
                MenuAction::Command(&["malus-de-canopy"]),
            ),
            MenuItemDef::item(
                "global_menu.lock_screen",
                Some("⌘L"),
                MenuAction::Command(&["malus-de-session-lock"]),
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_edit",
        items: &[MenuItemDef::item(
            "global_menu.system_preferences",
            Some("⌘,"),
            MenuAction::Command(&["gnome-control-center"]),
        )],
    },
    MenuCategoryDef {
        title: "global_menu.cat_view",
        items: &[MenuItemDef::item(
            "global_menu.toggle_dark_mode",
            None,
            MenuAction::None,
        )],
    },
    MenuCategoryDef {
        title: "global_menu.cat_window",
        items: &[
            MenuItemDef::item(
                "global_menu.minimize_active_window",
                Some("⌘M"),
                MenuAction::HideActiveWindow,
            ),
            MenuItemDef::item(
                "global_menu.close_active_window",
                Some("⌘W"),
                MenuAction::CloseActiveWindow,
            ),
        ],
    },
    MenuCategoryDef {
        title: "global_menu.cat_help",
        items: &[
            MenuItemDef::item("global_menu.malus_guide", None, MenuAction::None),
            MenuItemDef::item("global_menu.keyboard_shortcuts", None, MenuAction::None),
        ],
    },
];

// =========================================================================
// Construcción de la interfaz de Menú Global
// =========================================================================

pub fn create_global_menu_widget(dbus_menu_service: Arc<DbusMenuService>) -> GlobalMenuHandles {
    let container = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(2)
        .build();

    // 1. Menú de la Aplicación activa (ej. "Firefox" o "Malus DE")
    let app_title_btn = MenuButton::builder()
        .css_classes(["app-title-btn", "topbar-btn"])
        .has_frame(false)
        .always_show_arrow(false)
        .build();
    let app_title_label = Label::builder()
        .label("Malus DE")
        .css_classes(["active-app-name"])
        .build();
    app_title_btn.set_child(Some(&app_title_label));

    let popover = Popover::builder()
        .css_classes(["malus-popover-menu"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(gtk4::Align::Start)
        .build();
    popover.set_offset(0, 4);
    crate::ui::theme::register_popover(&popover);

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .margin_top(2)
        .margin_bottom(2)
        .margin_start(0)
        .margin_end(0)
        .build();

    malus_de_ui::popover::set_content(&popover, &content);

    popover.set_offset(0, 4);
    app_title_btn.set_popover(Some(&popover));

    container.append(&app_title_btn);

    // 2. Contenedor dinámico para los menús de la aplicación
    let menus_container = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(2)
        .build();
    container.append(&menus_container);

    let current_active = Rc::new(RefCell::new((None, None, ActiveWindowKeys::default())));

    let handles = GlobalMenuHandles {
        container,
        app_title_label,
        app_menu_popover: popover,
        app_menu_content: content,
        app_menu_submenus: Rc::new(RefCell::new(Vec::new())),
        app_menu_is_branches: Rc::new(Cell::new(false)),
        app_menu_dbus_app: Rc::new(RefCell::new(None)),
        hide_btn: Rc::new(RefCell::new(None)),
        quit_btn: Rc::new(RefCell::new(None)),
        menus_container,
        dbus_menu_service,
        current_active,
        gtk_menu: Rc::default(),
    };

    populate_generic_app_menu(&handles, "Malus DE");

    // Inicializar con el menú por defecto
    update_global_menu(&handles, None, None, ActiveWindowKeys::default());

    handles
}

fn clear_app_menu_contents(handles: &GlobalMenuHandles) {
    for sub in handles.app_menu_submenus.borrow_mut().drain(..) {
        if sub.is_visible() {
            sub.popdown();
        }
        if sub.parent().is_some() {
            sub.unparent();
        }
    }
    while let Some(child) = handles.app_menu_content.first_child() {
        handles.app_menu_content.remove(&child);
    }
    *handles.hide_btn.borrow_mut() = None;
    *handles.quit_btn.borrow_mut() = None;
}

fn populate_generic_app_menu(handles: &GlobalMenuHandles, display_name: &str) {
    clear_app_menu_contents(handles);
    handles.app_menu_content.set_width_request(-1);

    let hide_txt = tf("global_menu.hide_app", &[("app", display_name)]);
    let quit_txt = tf("global_menu.quit_app", &[("app", display_name)]);

    let hide_btn = create_menu_row(&hide_txt, Some("⌘H"));
    let popover_hide = handles.app_menu_popover.clone();
    hide_btn.connect_clicked(move |_| {
        popover_hide.popdown();
        let _ = malus_de_common::ipc::send_ipc_message(
            &malus_de_common::ipc::IpcMessage::HideActiveWindow,
        );
    });

    let quit_btn = create_menu_row(&quit_txt, Some("⌘Q"));
    let popover_quit = handles.app_menu_popover.clone();
    quit_btn.connect_clicked(move |_| {
        popover_quit.popdown();
        let _ = malus_de_common::ipc::send_ipc_message(
            &malus_de_common::ipc::IpcMessage::QuitActiveApp,
        );
    });

    handles.app_menu_content.append(&hide_btn);
    handles.app_menu_content.append(&create_divider());
    handles.app_menu_content.append(&quit_btn);
    *handles.hide_btn.borrow_mut() = Some(hide_btn);
    *handles.quit_btn.borrow_mut() = Some(quit_btn);
    handles.app_menu_is_branches.set(false);
    *handles.app_menu_dbus_app.borrow_mut() = None;
    crate::ui::theme::apply_theme_to_popover(
        &handles.app_menu_popover,
        crate::ui::theme::is_dark_mode_enabled(),
    );
}

/// Actualiza el menú desplegable del nombre de la aplicación en la barra superior.
/// Para Branches renderiza el menú estilo Finder (`Finder1.png`); para otras apps, Ocultar / Salir.
pub fn update_active_app_menu(
    handles: &GlobalMenuHandles,
    app_id: Option<&str>,
    title: Option<&str>,
    display_name: &str,
) {
    // El menú lo puso la propia app por D-Bus: no pisarlo mientras siga activa.
    if app_id.is_some() && handles.app_menu_dbus_app.borrow().as_deref() == app_id {
        return;
    }
    if crate::ui::branches_menu::is_branches_app(app_id, title) {
        *handles.app_menu_dbus_app.borrow_mut() = None;
        if !handles.app_menu_is_branches.get() {
            clear_app_menu_contents(handles);
            crate::ui::branches_menu::populate_branches_app_menu(
                &handles.app_menu_popover,
                &handles.app_menu_content,
                &handles.app_menu_submenus,
            );
            handles.app_menu_is_branches.set(true);
            crate::ui::theme::apply_theme_to_popover(
                &handles.app_menu_popover,
                crate::ui::theme::is_dark_mode_enabled(),
            );
        }
        return;
    }

    if handles.app_menu_is_branches.get() || handles.hide_btn.borrow().is_none() {
        populate_generic_app_menu(handles, display_name);
        return;
    }

    let hide_txt = tf("global_menu.hide_app", &[("app", display_name)]);
    let quit_txt = tf("global_menu.quit_app", &[("app", display_name)]);
    if let Some(ref btn) = *handles.hide_btn.borrow() {
        update_menu_row_label(btn, &hide_txt);
    }
    if let Some(ref btn) = *handles.quit_btn.borrow() {
        update_menu_row_label(btn, &quit_txt);
    }
}

pub fn update_global_menu(
    handles: &GlobalMenuHandles,
    app_id: Option<&str>,
    title: Option<&str>,
    window_id: ActiveWindowKeys,
) {
    // Actualizar estado activo en handles
    *handles.current_active.borrow_mut() =
        (app_id.map(String::from), title.map(String::from), window_id);

    // Intentar buscar menú D-Bus registrado dinámico
    if let Some((service, path)) = handles.dbus_menu_service.find_menu(window_id, app_id) {
        info!(
            "🔍 Menú D-Bus encontrado para {:?} ({:?}): {}:{}",
            app_id, window_id, service, path
        );
        let h_clone = handles.clone();
        let srv = service.clone();
        let pth = path.clone();
        let a_id = app_id.map(String::from);
        let t_id = title.map(String::from);

        glib::MainContext::default().spawn_local(async move {
            match DbusMenuService::fetch_layout(&srv, &pth).await {
                Ok(categories) if !categories.is_empty() => {
                    if !is_current_menu(&h_clone, &a_id, &t_id, window_id, &srv, &pth) {
                        return;
                    }
                    info!(
                        "✨ Menú dinámico D-Bus renderizado para {} ({} categorías)",
                        srv,
                        categories.len()
                    );
                    render_dbus_categories(&h_clone, categories, &srv, &pth);
                }
                Err(err) => {
                    warn!("No se pudo obtener el menú D-Bus de {srv}:{pth}: {err}");
                    if is_current_menu(&h_clone, &a_id, &t_id, window_id, &srv, &pth) {
                        render_static_or_clear(&h_clone, a_id.as_deref(), t_id.as_deref());
                    }
                }
                Ok(_) => {
                    if is_current_menu(&h_clone, &a_id, &t_id, window_id, &srv, &pth) {
                        render_static_or_clear(&h_clone, a_id.as_deref(), t_id.as_deref());
                    }
                }
            }
        });
        return;
    }

    let gtk_address = handles.gtk_menu.borrow().address.clone();
    if let Some(address) = gtk_address {
        show_gtk_menu(handles, address);
        return;
    }

    render_static_or_clear(handles, app_id, title);
}

/// Menú GTK de la ventana que pasa a estar activa. Se llama antes de [`update_global_menu`].
pub fn set_gtk_menu(handles: &GlobalMenuHandles, address: Option<GtkMenuAddress>) {
    handles.gtk_menu.borrow_mut().address = address;
}

fn show_gtk_menu(handles: &GlobalMenuHandles, address: GtkMenuAddress) {
    let menu = {
        let mut state = handles.gtk_menu.borrow_mut();
        if state.opened.as_ref() == Some(&address) {
            // GIMP cambia el título con cada edición: no hay que rehacer la barra.
            if state.shown {
                return;
            }
            state.menu.clone()
        } else {
            state.opened = Some(address.clone());
            state.menu = None;
            state.shown = false;
            None
        }
    };
    if let Some(menu) = menu {
        render_gtk_titles(handles, &menu);
        return;
    }
    // Mientras se lee no se dejan a la vista los menús de la app anterior.
    clear_app_menus(handles);
    let handles = handles.clone();
    glib::spawn_future_local(async move {
        let for_titles = handles.clone();
        let opened = GtkMenu::open(address.clone(), move |menu| {
            let shown = for_titles.gtk_menu.borrow().shown;
            if shown {
                render_gtk_titles(&for_titles, menu);
            }
        })
        .await;
        if handles.gtk_menu.borrow().opened.as_ref() != Some(&address) {
            return;
        }
        match opened {
            Ok(menu) => {
                info!("✨ Menú GTK de {} leído ({} menús)", address.bus, menu.titles().len());
                let active = handles.gtk_menu.borrow().address.as_ref() == Some(&address);
                handles.gtk_menu.borrow_mut().menu = Some(menu.clone());
                if active {
                    render_gtk_titles(&handles, &menu);
                }
            }
            Err(err) => {
                warn!("No se pudo leer el menú GTK de {}: {err}", address.bus);
                handles.gtk_menu.borrow_mut().opened = None;
            }
        }
    });
}

/// Pone en la barra los menús de una app GTK. Cada uno se llena al abrirlo.
fn render_gtk_titles(handles: &GlobalMenuHandles, menu: &Rc<GtkMenu>) {
    clear_app_menus(handles);
    if handles.app_menu_dbus_app.borrow().is_some() {
        let name = handles.app_title_label.label().to_string();
        populate_generic_app_menu(handles, &name);
    }
    let target = Rc::new(Target::Gtk(menu.clone()));
    for (title, entries) in menu.titles() {
        let menu_btn = append_title(handles, &title);
        let (menu, target) = (menu.clone(), target.clone());
        let filled = Cell::new(None);
        menu_btn.set_create_popup_func(move |button| {
            if filled.replace(Some(menu.generation())) == Some(menu.generation()) {
                return;
            }
            if let Some(old) = button.popover() {
                unparent_submenus(old.upcast_ref());
            }
            let menu_box = new_menu_box();
            let popover = new_menu(&menu_box);
            dbus_rows::append_items(&menu_box, &menu.items(entries), &target, &popover);
            button.set_popover(Some(&popover));
            crate::ui::theme::apply_theme_to_popover(&popover, crate::ui::theme::is_dark_mode_enabled());
        });
    }
    handles.gtk_menu.borrow_mut().shown = true;
}

/// Los submenús cuelgan de la caja de su menú con `set_parent`, y GTK no los suelta solo.
fn unparent_submenus(widget: &gtk4::Widget) {
    let mut child = widget.first_child();
    while let Some(current) = child {
        child = current.next_sibling();
        unparent_submenus(&current);
        if current.is::<Popover>() {
            current.unparent();
        }
    }
}

fn new_menu_box() -> GtkBox {
    GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .margin_top(0)
        .margin_bottom(0)
        .margin_start(0)
        .margin_end(0)
        .build()
}

/// Un título de la barra con su menú, aún vacío.
fn append_menu_button(handles: &GlobalMenuHandles, title: &str) -> (Popover, GtkBox) {
    let menu_box = new_menu_box();
    let popover = new_menu(&menu_box);
    append_title(handles, title).set_popover(Some(&popover));
    (popover, menu_box)
}

fn append_title(handles: &GlobalMenuHandles, title: &str) -> MenuButton {
    let label = Label::builder()
        .label(title)
        .css_classes(["global-menu-item"])
        .build();
    let menu_btn = MenuButton::builder()
        .css_classes(["topbar-btn"])
        .has_frame(false)
        .always_show_arrow(false)
        .child(&label)
        .build();
    handles.menus_container.append(&menu_btn);
    menu_btn
}

fn new_menu(menu_box: &GtkBox) -> Popover {
    let popover = Popover::builder()
        .css_classes(["malus-popover-menu"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(gtk4::Align::Start)
        .build();
    popover.set_offset(0, 4);
    crate::ui::theme::register_popover(&popover);
    malus_de_ui::popover::set_content(&popover, menu_box);
    popover.set_offset(0, 4);
    popover
}

fn is_current_menu(
    handles: &GlobalMenuHandles,
    app_id: &Option<String>,
    title: &Option<String>,
    window_id: ActiveWindowKeys,
    service: &str,
    path: &str,
) -> bool {
    let active = handles.current_active.borrow();
    if active.0.as_ref() != app_id.as_ref()
        || active.1.as_ref() != title.as_ref()
        || active.2 != window_id
    {
        return false;
    }

    handles
        .dbus_menu_service
        .find_menu(window_id, app_id.as_deref())
        .is_some_and(|menu| menu.0 == service && menu.1 == path)
}

thread_local! {
    static LAST_STATIC_MENU_PTR: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn clear_app_menus(handles: &GlobalMenuHandles) {
    LAST_STATIC_MENU_PTR.with(|c| c.set(0));
    remove_titles(handles);
}

/// Quita los títulos de la barra, sean de quien sean.
fn remove_titles(handles: &GlobalMenuHandles) {
    handles.gtk_menu.borrow_mut().shown = false;
    while let Some(child) = handles.menus_container.first_child() {
        handles.menus_container.remove(&child);
    }
}

fn render_dbus_categories(
    handles: &GlobalMenuHandles,
    categories: Vec<DbusMenuCategory>,
    service: &str,
    path: &str,
) {
    LAST_STATIC_MENU_PTR.with(|c| c.set(0));
    // Limpiar menús previos
    remove_titles(handles);

    let target = Target::dbusmenu(service, path);
    // El buscador de Ayuda mira en todos.
    let all = Rc::new(categories.clone());
    let mut categories = categories;
    if let Some(pos) = categories.iter().position(|c| c.is_app_menu) {
        let cat = categories.remove(pos);
        render_dbus_app_menu(handles, &cat, &target);
    } else if handles.app_menu_dbus_app.borrow().is_some() {
        // Ya no lo manda: volver al menú genérico.
        let name = handles.app_title_label.label().to_string();
        populate_generic_app_menu(handles, &name);
    }

    for cat in categories {
        let (popover, menu_box) = append_menu_button(handles, &cat.title);
        if cat.is_help_menu {
            dbus_rows::append_help(&menu_box, &cat.items, all.clone(), &target, &popover);
        } else {
            dbus_rows::append_items(&menu_box, &cat.items, &target, &popover);
        }

        let (cat_id, target) = (cat.id, target.clone());
        popover.connect_show(move |_| target.about_to_show(cat_id));
    }
}

/// Pone en el menú con el nombre de la app las entradas que la app marcó con `x-malus-app-menu`.
fn render_dbus_app_menu(handles: &GlobalMenuHandles, cat: &DbusMenuCategory, target: &Rc<Target>) {
    clear_app_menu_contents(handles);
    handles.app_menu_content.set_width_request(-1);
    dbus_rows::append_items(&handles.app_menu_content, &cat.items, target, &handles.app_menu_popover);
    handles.app_menu_is_branches.set(false);
    *handles.app_menu_dbus_app.borrow_mut() = handles.current_active.borrow().0.clone();
    crate::ui::theme::apply_theme_to_popover(
        &handles.app_menu_popover,
        crate::ui::theme::is_dark_mode_enabled(),
    );
}

fn get_static_categories(
    app_id: Option<&str>,
    title: Option<&str>,
) -> Option<&'static [MenuCategoryDef]> {
    if let Some(id) = app_id {
        let lower = id.to_lowercase();
        if lower.contains("firefox") || lower.contains("mozilla") {
            return Some(FIREFOX_MENUS);
        } else if lower.contains("libreoffice")
            || lower.contains("soffice")
            || lower.contains("writer")
            || lower.contains("calc")
            || lower.contains("impress")
        {
            return Some(LIBREOFFICE_MENUS);
        } else if lower.contains("nautilus") || lower.contains("archivos") {
            return Some(NAUTILUS_MENUS);
        } else if lower.contains("ptyxis") || lower.contains("terminal") {
            return Some(TERMINAL_MENUS);
        } else if lower.contains("texteditor")
            || lower.contains("text-editor")
            || lower.contains("gedit")
        {
            return Some(TEXT_EDITOR_MENUS);
        } else if lower.contains("calculator") || lower.contains("calculadora") {
            return Some(CALCULATOR_MENUS);
        }
    }

    if let Some(t) = title {
        let lower = t.to_lowercase();
        if lower.contains("firefox") {
            return Some(FIREFOX_MENUS);
        } else if lower.contains("libreoffice")
            || lower.contains("writer")
            || lower.contains("calc")
            || lower.contains("impress")
            || lower.contains("documento")
            || lower.contains("sin título")
            || lower.contains("untitled")
        {
            return Some(LIBREOFFICE_MENUS);
        } else if lower.contains("archivos")
            || lower.contains("nautilus")
            || lower == "files"
        {
            return Some(NAUTILUS_MENUS);
        } else if lower.contains("terminal") || lower.contains("ptyxis") {
            return Some(TERMINAL_MENUS);
        } else if lower.contains("editor") {
            return Some(TEXT_EDITOR_MENUS);
        } else if lower.contains("calculadora") || lower.contains("calculator") {
            return Some(CALCULATOR_MENUS);
        }
    }

    None
}

const BRANCHES_MENU_SENTINEL: usize = 1;

fn render_static_or_clear(handles: &GlobalMenuHandles, app_id: Option<&str>, title: Option<&str>) {
    if crate::ui::branches_menu::is_branches_app(app_id, title) {
        let already_rendered = LAST_STATIC_MENU_PTR.with(|c| c.get() == BRANCHES_MENU_SENTINEL)
            && handles.menus_container.first_child().is_some();
        if already_rendered {
            return;
        }
        LAST_STATIC_MENU_PTR.with(|c| c.set(BRANCHES_MENU_SENTINEL));
        remove_titles(handles);
        crate::ui::branches_menu::render_branches_category_menus(&handles.menus_container);
    } else if let Some(categories) = get_static_categories(app_id, title) {
        render_static_categories(handles, categories);
    } else if app_id.is_none() && title.is_none() {
        render_static_categories(handles, DEFAULT_MENUS);
    } else {
        clear_app_menus(handles);
    }
}

fn render_static_categories(handles: &GlobalMenuHandles, categories: &[MenuCategoryDef]) {
    let ptr = categories.as_ptr() as usize;
    let already_rendered = LAST_STATIC_MENU_PTR.with(|c| c.get() == ptr)
        && handles.menus_container.first_child().is_some();
    if already_rendered {
        return;
    }
    LAST_STATIC_MENU_PTR.with(|c| c.set(ptr));

    // Limpiar menús previos
    remove_titles(handles);

    // Construir menús dinámicos correspondientes a la app activa
    for cat in categories {
        let label = Label::builder()
            .label(t(cat.title))
            .css_classes(["global-menu-item"])
            .build();

        let menu_btn = MenuButton::builder()
            .css_classes(["topbar-btn"])
            .has_frame(false)
            .always_show_arrow(false)
            .child(&label)
            .build();

        let popover = Popover::builder()
            .css_classes(["malus-popover-menu"])
            .has_arrow(false)
            .position(gtk4::PositionType::Bottom)
            .halign(gtk4::Align::Start)
            .build();
        popover.set_offset(0, 4);
        crate::ui::theme::register_popover(&popover);

        let menu_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(1)
            .margin_top(0)
            .margin_bottom(0)
            .margin_start(0)
            .margin_end(0)
            .build();

        for item in cat.items {
            if item.is_separator {
                menu_box.append(&create_divider());
                continue;
            }

            let shortcut_resolved = item.shortcut.map(|sc| {
                if sc.starts_with("global_menu.") {
                    t(sc)
                } else {
                    sc
                }
            });
            let btn = create_menu_row(t(item.label), shortcut_resolved);
            if matches!(item.action, MenuAction::None) {
                btn.add_css_class(super::menu_shortcuts::INERT);
            }
            let pop_clone = popover.clone();
            let action = item.action;

            btn.connect_clicked(move |_| {
                pop_clone.popdown();
                match action {
                    MenuAction::HideActiveWindow => {
                        let _ = malus_de_common::ipc::send_ipc_message(
                            &malus_de_common::ipc::IpcMessage::HideActiveWindow,
                        );
                    }
                    MenuAction::CloseActiveWindow => {
                        let _ = malus_de_common::ipc::send_ipc_message(
                            &malus_de_common::ipc::IpcMessage::CloseActiveWindow,
                        );
                    }
                    MenuAction::Command(args) => {
                        if !args.is_empty() {
                            info!("Ejecutando acción de menú global: {:?}", args);
                            let mut command = Command::new(args[0]);
                            malus_de_common::config::set_cursor_environment(&mut command);
                            if let Ok(mut child) = command.args(&args[1..]).spawn() {
                                std::thread::spawn(move || {
                                    let _ = child.wait();
                                });
                            }
                        }
                    }
                    MenuAction::None => {}
                }
            });

            menu_box.append(&btn);
        }

        malus_de_ui::popover::set_content(&popover, &menu_box);

        popover.set_offset(0, 4);
        menu_btn.set_popover(Some(&popover));
        handles.menus_container.append(&menu_btn);
    }
}

pub fn create_menu_row(label_text: &str, shortcut: Option<&str>) -> Button {
    let btn = Button::builder()
        .css_classes(["popover-menu-item"])
        .has_frame(false)
        .build();

    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .build();

    let label = Label::builder()
        .label(label_text)
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["menu-row-label"])
        .build();
    row.append(&label);

    if let Some(sc) = shortcut {
        let sc_label = Label::builder()
            .label(sc)
            .xalign(1.0)
            .halign(gtk4::Align::End)
            .css_classes(["menu-shortcut-hint"])
            .build();
        row.append(&sc_label);
    }

    btn.set_child(Some(&row));
    malus_de_ui::button::style_menu_row(&btn, 10, 4);
    btn
}

pub fn update_menu_row_label(btn: &Button, new_label: &str) {
    if let Some(child) = btn.child() {
        let row_opt = child.clone().downcast::<GtkBox>().ok().or_else(|| {
            child
                .downcast::<gtk4::Overlay>()
                .ok()
                .and_then(|ov| ov.last_child())
                .and_then(|c| c.downcast::<GtkBox>().ok())
        });
        if let Some(row) = row_opt {
            if let Some(first) = row.first_child() {
                if let Some(label) = first.downcast_ref::<Label>() {
                    label.set_label(new_label);
                }
            }
        }
    }
}

fn create_divider() -> Separator {
    let sep = Separator::new(Orientation::Horizontal);
    sep.add_css_class("menu-separator");
    sep
}
