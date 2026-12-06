# ADR 0015 — Pendientes de Branches para considerar versión Beta

**Fecha:** 2026-12-02  
**Estado:** Completado — Branches marcado como Beta (`v0.2.0-beta.1`, 2026-12-06)  
**Módulos afectados:** `crates/branches/src/main.rs`, `crates/branches/src/app_window.rs`, `crates/branches/src/folder_pane.rs`, `crates/branches/src/fs_backend.rs`, `crates/branches/src/jobs.rs`, `crates/branches/src/views/icon_view.rs`, `crates/branches/src/views/list_view.rs`, `scripts/install-session.sh`  
**Relacionado con:** [`0006-branches-pendiente.md`](0006-branches-pendiente.md), [`0007-preview-app-pendiente.md`](0007-preview-app-pendiente.md)

---

## 1. Estado base ya implementado
- 4 vistas operativas (`IconView`, `ListView`, `ColumnView`, `GalleryView`) con selección múltiple homogénea, selección elástica (*marquee*), búsqueda *type-ahead* y `GFileMonitor` en vivo.
- Pestañas (`Ctrl+T`, cierre con clic central), Split View, historial en `<`/`>`, barra de ruta con `DropTarget`, `Ir a la carpeta…` y ventana de Configuración de 4 pestañas.
- Operaciones asíncronas en segundo plano con progreso, cancelación, resolución de conflictos y pila de `Deshacer` (`Ctrl/Cmd+Z`).
- Portapapeles Wayland interoperable (`x-special/gnome-copied-files` y `text/uri-list`), Papelera completa con `.trashinfo`, compresión/extracción segura, `Obtener Información` (`Cmd+I`), Quick Look HUD (`Espacio`), etiquetas con xattr `user.malus.tags`, red (`SMB`/`SFTP`/`NFS`), expulsión de volúmenes y compartir con Malus Link.

---

## 2. Los 5 puntos pendientes para Beta

- [x] **1. Servicio D-Bus `org.freedesktop.FileManager1`** *(Completado)*
  - **Archivos:** `crates/branches/src/file_manager_dbus.rs`, `crates/branches/src/main.rs`, `crates/branches/src/app_window.rs`, `crates/branches/src/folder_pane.rs`, `crates/branches/src/views/icon_view.rs`, `data/org.freedesktop.FileManager1.service`, `scripts/install-session.sh`
  - **Objetivo:** Implementar la interfaz `org.freedesktop.FileManager1` (`ShowFolders`, `ShowItems`, `ShowItemProperties`) y su archivo de activación D-Bus para que *"Mostrar en carpeta"* desde navegadores (Firefox, Brave), VS Code, Telegram u otras apps abra Branches y seleccione el archivo correspondiente en lugar de lanzar Nautilus o fallar.

- [x] **2. Estado visual de error y permisos denegados (`EACCES`)** *(Completado)*
  - **Archivos:** `crates/branches/src/fs_backend.rs`, `crates/branches/src/folder_pane.rs`, `crates/branches/src/views/column_view.rs`, `crates/branches/src/app_window.rs`, `crates/branches/src/styles/macos-branches.css`, `crates/common/locales/{es,en}/branches.toml`
  - **Objetivo:** Distinguir errores de lectura (`ErrorKind::PermissionDenied` y otros fallos de E/S) frente a carpetas vacías reales, mostrando un estado visual claro en el panel (p. ej. al abrir `/root` o directorios restringidos) y feedback explícito cuando una operación falle por permisos.

- [x] **3. Agrupación visual por secciones (`GroupBy`)** *(Completado)*
  - **Referencia:** [`0006-branches-pendiente.md`](0006-branches-pendiente.md)
  - **Archivos:** `crates/branches/src/state.rs`, `crates/branches/src/db.rs`, `crates/branches/src/fs_backend.rs`, `crates/branches/src/folder_pane.rs`, `crates/branches/src/app_window.rs`, `crates/branches/src/views/mod.rs`, `crates/branches/src/views/icon_view.rs`, `crates/branches/src/views/list_view.rs`, `crates/branches/src/styles/macos-branches.css`
  - **Objetivo:** Añadir cabeceras y separadores visuales de grupo (Clase, Fecha, Tamaño, Etiqueta) en Vista de Iconos y Vista de Lista complementando el selector actual de ordenación (`sort_by`).

- [x] **4. Renombrado por lotes (*Batch Rename*) y `Rehacer` (`Redo`)** *(Completado)*
  - **Archivos:** `crates/branches/src/batch_rename.rs`, `crates/branches/src/app_window.rs`, `crates/branches/src/jobs.rs`, `crates/branches/src/job_ui.rs`, `crates/branches/src/views/mod.rs`, `crates/branches/src/styles/macos-branches.css`, `crates/common/locales/{es,en}/branches.toml`
  - **Objetivo:**
    - Incorporar pila `Redo` (`Ctrl/Cmd+Shift+Z`) emparejada con la pila `UndoEntry` existente.
    - Mostrar diálogo de renombrado por lotes (reemplazar texto, añadir prefijo/sufijo, o formato con numeración y vista previa en vivo) al invocar renombrar con múltiples archivos seleccionados.

- [x] **5. Carpetas Inteligentes guardables (*Smart Folders*)** *(Completado)*
  - **Archivos:** `crates/branches/src/app_window.rs` (`open_smart_folder_search`), `crates/branches/src/db.rs`, `crates/branches/src/sidebar.rs`
  - **Objetivo:** Permitir guardar los criterios de búsqueda actuales como carpeta inteligente persistente en SQLite y fijarla en la barra lateral para re-ejecutar el filtro con un clic.

---

## 3. Notas de pulido adicionales (deseables para Beta / Post-Beta)
- Resaltado sintáctico en Quick Look para código fuente y Markdown (`crates/branches/src/quick_look.rs`).
- Búsqueda global acelerada consultando el índice de `malus-de-canopy` junto al recorrido BFS en disco.
- Soporte para desbloqueo de unidades cifradas (LUKS) desde la barra lateral (`MountOperation` / UDisks).
- Migrar cadenas residuales con `if es { ... }` en `crates/branches/src/app_window.rs` al catálogo `i18n`.
- Aplicación dedicada `Preview` (`crates/preview` — ver [`0007-preview-app-pendiente.md`](0007-preview-app-pendiente.md)).
