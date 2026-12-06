use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropTarget, Image, Label, Orientation, PolicyType, ScrolledWindow,
};
use malus_de_common::i18n::t;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub struct PathBar {
    container: ScrolledWindow,
    hbox: GtkBox,
    on_navigate: Rc<dyn Fn(PathBuf)>,
}

impl PathBar {
    pub fn new<F: Fn(PathBuf) + 'static>(on_navigate: F) -> Self {
        let on_navigate = Rc::new(on_navigate);

        let hbox = GtkBox::new(Orientation::Horizontal, 2);
        hbox.set_valign(Align::Center);

        let container = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Automatic)
            .vscrollbar_policy(PolicyType::Never)
            .propagate_natural_height(true)
            .css_classes(["branches-pathbar"])
            .child(&hbox)
            .build();

        Self {
            container,
            hbox,
            on_navigate,
        }
    }

    pub fn widget(&self) -> &ScrolledWindow {
        &self.container
    }

    pub fn update_virtual(&self, title: &str, icon_name: &str) {
        while let Some(child) = self.hbox.first_child() {
            self.hbox.remove(&child);
        }
        let btn_box = GtkBox::new(Orientation::Horizontal, 4);
        let icon = Image::from_icon_name(icon_name);
        icon.set_pixel_size(12);
        btn_box.append(&icon);
        let label = Label::new(Some(title));
        btn_box.append(&label);

        let btn = Button::builder()
            .css_classes(["branches-crumb-btn"])
            .sensitive(false)
            .child(&btn_box)
            .build();
        self.hbox.append(&btn);
    }

    pub fn update_path(&self, path: &Path) {
        // Limpiar crumbs anteriores
        while let Some(child) = self.hbox.first_child() {
            self.hbox.remove(&child);
        }

        // Descomponer ruta en componentes
        let mut ancestors = Vec::new();
        let mut curr = Some(path);
        while let Some(p) = curr {
            ancestors.push(p.to_path_buf());
            curr = p.parent();
        }
        ancestors.reverse();

        for (idx, ancestor) in ancestors.iter().enumerate() {
            if idx > 0 {
                let sep = Label::builder()
                    .label("›")
                    .css_classes(["branches-crumb-separator"])
                    .build();
                self.hbox.append(&sep);
            }

            let name = if ancestor == Path::new("/") {
                t("branches.app.root_disk_name").to_string()
            } else if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
                if ancestor == &home {
                    t("branches.sidebar.home").to_string()
                } else {
                    ancestor
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "/".to_string())
                }
            } else {
                ancestor
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "/".to_string())
            };

            let btn = Button::builder()
                .css_classes(["branches-crumb-btn"])
                .build();

            let btn_box = GtkBox::new(Orientation::Horizontal, 4);

            if idx == 0 {
                let disk_icon = Image::from_icon_name("drive-harddisk-symbolic");
                disk_icon.set_pixel_size(12);
                btn_box.append(&disk_icon);
            } else if idx == ancestors.len() - 1 {
                let folder_icon = Image::from_icon_name("folder-symbolic");
                folder_icon.set_pixel_size(12);
                btn_box.append(&folder_icon);
            }

            let label = Label::new(Some(&name));
            btn_box.append(&label);

            btn.set_child(Some(&btn_box));

            let target = ancestor.clone();
            let cb = self.on_navigate.clone();
            btn.connect_clicked(move |_| {
                cb(target.clone());
            });

            // Menú contextual (clic derecho) sobre cualquier segmento de la barra de ruta
            {
                let rc = gtk4::GestureClick::new();
                rc.set_button(gdk::BUTTON_SECONDARY);
                let seg_path = ancestor.clone();
                let btn_rc = btn.downgrade();
                let nav_rc = self.on_navigate.clone();
                rc.connect_pressed(move |g, _n, x, y| {
                    let Some(anchor) = btn_rc.upgrade() else {
                        return;
                    };
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    let pop = gtk4::Popover::builder()
                        .has_arrow(false)
                        .autohide(true)
                        .css_classes(["malus-popover-menu"])
                        .build();
                    pop.set_parent(&anchor);
                    let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
                    pop.set_pointing_to(Some(&rect));
                    pop.connect_closed(|p| p.unparent());

                    let menu_box = GtkBox::new(Orientation::Vertical, 2);
                    let mk_item = |label: &str| {
                        let lbl = Label::builder()
                            .label(label)
                            .halign(gtk4::Align::Start)
                            .hexpand(true)
                            .build();
                        Button::builder().has_frame(false).child(&lbl).build()
                    };

                    // Abrir en pestaña nueva
                    let b_tab = mk_item(t("branches.menu.open_in_new_tab"));
                    {
                        let p_c = pop.downgrade();
                        let a_c = anchor.downgrade();
                        let target_s = seg_path.to_string_lossy().to_string();
                        b_tab.connect_clicked(move |_| {
                            if let Some(p) = p_c.upgrade() {
                                p.popdown();
                            }
                            if let Some(a) = a_c.upgrade() {
                                let _ = a.activate_action(
                                    "win.open_in_new_tab",
                                    Some(&target_s.to_variant()),
                                );
                            }
                        });
                    }
                    menu_box.append(&b_tab);

                    // Mostrar en la carpeta contenedora
                    if let Some(parent_dir) = seg_path.parent().map(Path::to_path_buf) {
                        let b_parent = mk_item(t("branches.finder_extra.pathbar_show_enclosing"));
                        let p_c = pop.downgrade();
                        let nav_c = nav_rc.clone();
                        b_parent.connect_clicked(move |_| {
                            if let Some(p) = p_c.upgrade() {
                                p.popdown();
                            }
                            nav_c(parent_dir.clone());
                        });
                        menu_box.append(&b_parent);
                    }

                    // Abrir en Terminal
                    let b_term = mk_item(t("branches.finder_extra.pathbar_open_terminal"));
                    {
                        let p_c = pop.downgrade();
                        let seg_c = seg_path.clone();
                        b_term.connect_clicked(move |_| {
                            if let Some(p) = p_c.upgrade() {
                                p.popdown();
                            }
                            crate::fs_backend::open_in_terminal(&seg_c);
                        });
                    }
                    menu_box.append(&b_term);

                    menu_box.append(&gtk4::Separator::new(Orientation::Horizontal));

                    // Copiar ruta
                    let b_copy = mk_item(t("branches.finder_extra.pathbar_copy_path"));
                    {
                        let p_c = pop.downgrade();
                        let seg_s = seg_path.to_string_lossy().to_string();
                        b_copy.connect_clicked(move |_| {
                            if let Some(p) = p_c.upgrade() {
                                p.popdown();
                            }
                            if let Some(display) = gdk::Display::default() {
                                display.clipboard().set_text(&seg_s);
                            }
                        });
                    }
                    menu_box.append(&b_copy);

                    // Obtener información
                    let b_info = mk_item(t("branches.menu.get_info"));
                    {
                        let p_c = pop.downgrade();
                        let a_c = anchor.downgrade();
                        let target_s = seg_path.to_string_lossy().to_string();
                        b_info.connect_clicked(move |_| {
                            if let Some(p) = p_c.upgrade() {
                                p.popdown();
                            }
                            if let Some(a) = a_c.upgrade() {
                                let _ = a.activate_action(
                                    "win.get_info_path",
                                    Some(&target_s.to_variant()),
                                );
                            }
                        });
                    }
                    menu_box.append(&b_info);

                    pop.set_child(Some(&menu_box));
                    pop.popup();
                });
                btn.add_controller(rc);
            }

            // Permitir arrastrar archivos/carpetas hacia cualquier carpeta padre de la barra de ruta
            // (con apertura automática spring-loaded al mantener el arrastre encima)
            let drop_target = DropTarget::new(
                gdk::FileList::static_type(),
                gdk::DragAction::MOVE | gdk::DragAction::COPY,
            );
            let spring = crate::views::SpringLoadedState::new();
            let btn_enter = btn.clone();
            let spring_enter = spring.clone();
            let dest_spring = ancestor.clone();
            let nav_spring = self.on_navigate.clone();
            drop_target.connect_enter(move |_, _, _| {
                btn_enter.add_css_class("folder-drop-hover");
                spring_enter.arm(&btn_enter, dest_spring.clone(), nav_spring.clone());
                gdk::DragAction::MOVE
            });
            drop_target.connect_motion(move |_, _, _| gdk::DragAction::MOVE);
            let btn_leave = btn.clone();
            let spring_leave = spring.clone();
            drop_target.connect_leave(move |_| {
                btn_leave.remove_css_class("folder-drop-hover");
                spring_leave.cancel(&btn_leave);
            });
            let btn_drop = btn.clone();
            let dest_dir = ancestor.clone();
            let nav_drop = self.on_navigate.clone();
            let spring_drop = spring;
            drop_target.connect_drop(move |drop, value, _, _| {
                btn_drop.remove_css_class("folder-drop-hover");
                spring_drop.cancel(&btn_drop);
                if let Ok(file_list) = value.get::<gdk::FileList>() {
                    let paths: Vec<PathBuf> = file_list
                        .files()
                        .into_iter()
                        .filter_map(|f| f.path())
                        .filter(|src| {
                            src != &dest_dir
                                && src.parent() != Some(dest_dir.as_path())
                                && !(src.is_dir() && dest_dir.starts_with(src))
                        })
                        .collect();
                    if paths.is_empty() {
                        return false;
                    }
                    let is_copy = drop
                        .current_drop()
                        .is_some_and(|d| d.actions() == gdk::DragAction::COPY);
                    let action_name = if is_copy {
                        "win.copy_paths_to"
                    } else {
                        "win.move_paths_to"
                    };
                    let dest_str = dest_dir.to_string_lossy().to_string();
                    let path_strs: Vec<String> = paths
                        .iter()
                        .map(|p| p.to_string_lossy().to_string())
                        .collect();
                    if btn_drop
                        .activate_action(action_name, Some(&(dest_str, path_strs).to_variant()))
                        .is_ok()
                    {
                        return true;
                    }
                    if crate::operations::move_paths_into_folder(&paths, &dest_dir) {
                        nav_drop(dest_dir.clone());
                        return true;
                    }
                }
                false
            });
            btn.add_controller(drop_target);

            self.hbox.append(&btn);
        }
    }
}
