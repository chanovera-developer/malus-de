//! Gestor de Espacios de Trabajo Virtuales (*Workspaces*) para Malus DE.
//!
//! Mantiene una lista ordenada de escritorios virtuales (`Escritorio 1`, `Escritorio 2`, ...),
//! conservando en memoria las ventanas de los espacios inactivos con sus ubicaciones
//! para conmutación instantánea o reubicación vía Drag & Drop desde Exposé.

use smithay::{
    desktop::Window,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Logical, Point},
    wayland::seat::WaylandFocus,
};

pub const MAX_WORKSPACES: usize = 8;

#[derive(Debug, Clone)]
pub struct WorkspaceWindow {
    pub window: Window,
    pub location: Point<i32, Logical>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceEntry {
    pub id: usize,
    pub name: String,
    pub hidden_windows: Vec<WorkspaceWindow>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceManager {
    pub active_index: usize,
    pub workspaces: Vec<WorkspaceEntry>,
    next_id: usize,
}

impl Default for WorkspaceManager {
    fn default() -> Self {
        Self {
            active_index: 0,
            workspaces: vec![WorkspaceEntry {
                id: 1,
                name: "Escritorio 1".to_string(),
                hidden_windows: Vec::new(),
            }],
            next_id: 2,
        }
    }
}

impl WorkspaceManager {
    pub fn count(&self) -> usize {
        self.workspaces.len()
    }

    pub fn add_workspace(&mut self) -> Option<usize> {
        if self.workspaces.len() >= MAX_WORKSPACES {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.workspaces.push(WorkspaceEntry {
            id,
            name: format!("Escritorio {}", self.workspaces.len() + 1),
            hidden_windows: Vec::new(),
        });
        Some(self.workspaces.len() - 1)
    }

    /// Quita un espacio, salvo el único que quede. Devuelve las ventanas que pasan a verse: las
    /// suyas o, si era el activo, las del vecino que ocupa su lugar.
    pub fn remove_workspace(&mut self, index: usize) -> Option<Vec<WorkspaceWindow>> {
        if self.workspaces.len() <= 1 || index >= self.workspaces.len() {
            return None;
        }
        let was_active = index == self.active_index;
        let mut shown = self.workspaces.remove(index).hidden_windows;
        if index < self.active_index || (was_active && index > 0) {
            self.active_index -= 1;
        }
        if was_active {
            shown.append(&mut self.workspaces[self.active_index].hidden_windows);
        }
        for (i, ws) in self.workspaces.iter_mut().enumerate() {
            ws.name = format!("Escritorio {}", i + 1);
        }
        Some(shown)
    }

    /// Coloca el espacio `index` a la derecha del activo. Devuelve dónde queda cada uno (`[antes] =
    /// ahora`).
    pub fn move_next_to_active(&mut self, index: usize) -> Vec<usize> {
        let before: Vec<usize> = self.workspaces.iter().map(|ws| ws.id).collect();
        if index != self.active_index && index < self.workspaces.len() {
            let moved = self.workspaces.remove(index);
            if index < self.active_index {
                self.active_index -= 1;
            }
            self.workspaces.insert(self.active_index + 1, moved);
            for (i, ws) in self.workspaces.iter_mut().enumerate() {
                ws.name = format!("Escritorio {}", i + 1);
            }
        }
        before
            .into_iter()
            .map(|id| self.workspaces.iter().position(|ws| ws.id == id).unwrap_or(0))
            .collect()
    }

    /// Espacio inactivo donde está la primera ventana que cumple `wanted`, y cuál es: la de más
    /// arriba de las suyas.
    pub fn find_hidden(&self, wanted: impl Fn(&Window) -> bool) -> Option<(usize, Window)> {
        self.workspaces.iter().enumerate().find_map(|(index, ws)| {
            let entry = ws.hidden_windows.iter().rev().find(|entry| wanted(&entry.window))?;
            Some((index, entry.window.clone()))
        })
    }

    /// Las ventanas de los escritorios que no se ven.
    pub fn hidden_windows(&self) -> impl Iterator<Item = &Window> {
        self.workspaces.iter().flat_map(|ws| ws.hidden_windows.iter().map(|entry| &entry.window))
    }

    pub fn retain_alive(&mut self) {
        for ws in &mut self.workspaces {
            ws.hidden_windows.retain(|entry| entry.window.alive());
        }
    }

    pub fn remove_surface(&mut self, surf: &WlSurface) -> Option<Window> {
        for ws in &mut self.workspaces {
            if let Some(pos) = ws
                .hidden_windows
                .iter()
                .position(|entry| entry.window.wl_surface().as_deref() == Some(surf))
            {
                return Some(ws.hidden_windows.remove(pos).window);
            }
        }
        None
    }

    pub fn window_for_surface(&self, surf: &WlSurface) -> Option<Window> {
        for ws in &self.workspaces {
            for entry in &ws.hidden_windows {
                if entry.window.wl_surface().as_deref() == Some(surf) {
                    return Some(entry.window.clone());
                }
            }
        }
        None
    }
}

impl crate::state::MalusState {
    /// Va al espacio donde está una ventana que cumple `wanted` y la pone delante, si las apps
    /// llevan a su espacio al activarse.
    pub fn go_to_window_in_other_space(&mut self, wanted: impl Fn(&Window) -> bool) -> bool {
        if !self.desktop_dock_cfg.mc_switch_to_space_with_app || self.pending_workspace_switch.is_some() {
            return false;
        }
        let Some((mut index, window)) = self.workspaces.find_hidden(wanted) else {
            return false;
        };
        // La última en entrar queda delante y con el foco.
        let hidden = &mut self.workspaces.workspaces[index].hidden_windows;
        if let Some(at) = hidden.iter().position(|entry| entry.window == window) {
            let entry = hidden.remove(at);
            hidden.push(entry);
        }
        if self.desktop_dock_cfg.mc_auto_rearrange_spaces {
            let places = self.workspaces.move_next_to_active(index);
            index = places[index];
            for space in self.minimized_window_workspaces.values_mut() {
                *space = places.get(*space).copied().unwrap_or(*space);
            }
            self.workspace_revision = self.workspace_revision.wrapping_add(1);
        }
        self.switch_workspace(index);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_manager_starts_with_one_space_and_respects_max() {
        let mut mgr = WorkspaceManager::default();
        assert_eq!(mgr.count(), 1);
        assert_eq!(mgr.active_index, 0);
        assert_eq!(mgr.workspaces[0].name, "Escritorio 1");

        assert_eq!(mgr.add_workspace(), Some(1));
        assert_eq!(mgr.workspaces[1].name, "Escritorio 2");
        while mgr.count() < MAX_WORKSPACES {
            assert!(mgr.add_workspace().is_some());
        }
        assert!(mgr.add_workspace().is_none());
        assert_eq!(mgr.count(), MAX_WORKSPACES);
    }

    #[test]
    fn the_space_of_an_app_moves_next_to_the_active_one() {
        let ids = |mgr: &WorkspaceManager| mgr.workspaces.iter().map(|w| w.id).collect::<Vec<_>>();
        let with = |active_index| {
            let mut mgr = WorkspaceManager::default();
            (0..3).for_each(|_| assert!(mgr.add_workspace().is_some()));
            mgr.active_index = active_index;
            mgr
        };
        let mut mgr = with(0);
        assert_eq!(mgr.move_next_to_active(3), [0, 2, 3, 1]);
        assert_eq!((ids(&mgr), mgr.active_index), (vec![1, 4, 2, 3], 0));
        assert_eq!(mgr.workspaces[1].name, "Escritorio 2");
        // Desde la izquierda: el activo sigue siendo el mismo, un sitio antes.
        let mut mgr = with(2);
        assert_eq!(mgr.move_next_to_active(0), [2, 0, 1, 3]);
        assert_eq!((ids(&mgr), mgr.active_index), (vec![2, 3, 1, 4], 1));
        // El de al lado y el propio activo no se mueven.
        let mut mgr = with(1);
        assert_eq!(mgr.move_next_to_active(2), [0, 1, 2, 3]);
        assert_eq!(mgr.move_next_to_active(1), [0, 1, 2, 3]);
        assert_eq!((ids(&mgr), mgr.active_index), (vec![1, 2, 3, 4], 1));
    }

    #[test]
    fn workspace_manager_remove_adjusts_active_index_and_prevents_empty() {
        let mut mgr = WorkspaceManager::default();
        mgr.add_workspace().unwrap();
        let third = mgr.add_workspace().unwrap();
        assert_eq!(third, 2);
        mgr.active_index = 2;

        // Al borrar el índice 0, el activo baja de 2 a 1
        assert!(mgr.remove_workspace(0).is_some());
        assert_eq!(mgr.active_index, 1);
        assert_eq!(mgr.count(), 2);

        // Al borrar el activo, ocupa su lugar el anterior
        assert!(mgr.remove_workspace(1).is_some());
        assert_eq!((mgr.count(), mgr.active_index), (1, 0));
        // Y si es el primero, el siguiente
        mgr.add_workspace().unwrap();
        assert!(mgr.remove_workspace(0).is_some());
        assert_eq!(mgr.count(), 1);
        assert_eq!(mgr.active_index, 0);
        // No permite quedarse sin espacios
        assert!(mgr.remove_workspace(0).is_none());
    }
}
