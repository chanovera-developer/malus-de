# ADR 0014 — Pendientes del Dock para considerar versión Beta

**Fecha:** 2026-12-02 (actualizado 2026-12-06)  
**Estado:** En progreso (`5/6` completados — resta únicamente el punto #1, ADR 0013)  
**Módulos afectados:** `crates/dock/src/main.rs`, `crates/dock/src/folders.rs`, `crates/dock/src/progress.rs`, `crates/common/src/config.rs`, `crates/common/src/ipc.rs`, `crates/compositor/src/state.rs`, `crates/compositor/src/backend/drm.rs`, `crates/settings/src/dock_pane.rs`  
**Relacionado con:** [`0013-dock-progreso-descargas-chromium-pendiente.md`](0013-dock-progreso-descargas-chromium-pendiente.md)

---

## 1. Estado base ya implementado
- Barra flotante Tahoe Liquid Glass en `Bottom` / `Left` / `Right` con desenfoque acrílico / refracción GPU y sombras squircle difusas en menús contextuales y pilas.
- Magnificación gaussiana, animación de rebote al lanzar aplicaciones (`animate_opening`), indicadores de ejecución (`show_indicators`), aplicaciones recientes no ancladas (`show_recent_apps`) y recarga en caliente de `dock.toml` sincronizada en vivo con `Ajustes → Escritorio y Dock`.
- Minimización con efectos Genie / Scale hacia miniaturas vivas con emblema de aplicación o hacia el icono de la app (`minimize_to_app_icon`).
- Reordenación de aplicaciones y carpetas por arrastre, desanclado con efecto *poof*, anclado por Drag & Drop de archivos `.desktop` y carpetas, apertura de archivos soltándolos sobre apps y mover/copiar soltándolos sobre carpetas fijadas.
- Pilas / Carpetas ancladas estilo macOS Tahoe (`Automatic`, `Abanico` curvo flotante sin caja exterior, `Cuadrícula` adaptativa 4–7 columnas con radio `56 px`, y `Lista` compacta con navegación por subcarpetas), vista Pila vs Carpeta, `GFileMonitor` vivo con *debounce*, submenú `Opciones ›` con blur/sombras GPU y animación simétrica apertura/cierre en un solo pase GPU en el compositor.
- Menú contextual en los separadores del Dock (con área de acierto ampliada en `Bottom`, `Left` y `Right`, alternancia de ocultación y ampliación, submenús `Posición en la pantalla ›` y `Minimizar usando ›`, y acceso directo a `Configuración del Dock…`).
- Papelera reactiva (`trash:///`) con Drag & Drop y menú contextual.
- Globos de notificaciones push + D-Bus `com.canonical.Unity.LauncherEntry` y anillo de progreso de descargas funcional en Firefox / LibreWolf / Zen.

---

## 2. Los 6 puntos para Beta

- [ ] **1. Progreso de descargas en vivo para navegadores Chromium / Brave**
  - **Referencia:** [`0013-dock-progreso-descargas-chromium-pendiente.md`](0013-dock-progreso-descargas-chromium-pendiente.md)
  - **Archivos:** `crates/dock/src/progress.rs`, `crates/dock/libunity-shim/malus_libunity.c`
  - **Objetivo:** Resolver por qué Brave / Chromium no reportan el porcentaje de descarga al anillo del Dock (verificar carga de `libunity.so.9` bajo `XDG_CURRENT_DESKTOP="Malus:GNOME"` y/o bloqueo de `History` SQLite).

- [x] **2. Drag & Drop completo sobre apps y carpetas ancladas** *(completado 2026-12-06)*
  - **Archivos:** `crates/dock/src/main.rs` (`create_dock_item`, `open_files_with_dock_app`), `crates/dock/src/folders.rs` (`transfer_dropped_paths_into_folder`, `setup_dock_folders_drag_controller`), `crates/dock/src/styles/dock.css`
  - **Implementado:**
    - Soltar archivos o carpetas sobre un icono de **aplicación** los abre con esa app (dejando pasar archivos `.desktop` al `DropTarget` de la barra para anclar lanzadores).
    - Soltar archivos o subcarpetas sobre una **carpeta anclada** los mueve (o copia en acción `COPY`) dentro del directorio, con resolución segura de colisiones (`archivo (2).ext`), soporte entre sistemas de archivos y protección contra auto-anidamiento.
    - Reordenación de carpetas ancladas por arrastre dentro de `folders_box` y desanclado al arrastrar fuera del Dock.

- [x] **3. Menú contextual completo para aplicaciones** *(completado 2026-12-06)*
  - **Archivos:** `crates/common/src/ipc.rs` (`QuitApp`, `OpenWindowsChanged`), `crates/compositor/src/state.rs` (`quit_app_windows`, `notify_running_apps`), `crates/dock/src/main.rs` (`populate_dock_app_menu_box`, `populate_branches_dock_menu_box`), `crates/common/locales/{es,en}/dock.toml`
  - **Implementado:**
    - **Salir** limpio (`IpcMessage::QuitApp` → `toplevel.send_close()` / `x11.close()` en ventanas mapeadas y minimizadas) además de *Forzar salida*.
    - **Ocultar** (`IpcMessage::HideApp`) y listado en vivo de **ventanas abiertas y minimizadas** (`IpcMessage::OpenWindowsChanged`, marcando `✓` en la ventana enfocada y `◇` en minimizadas) para cualquier aplicación y Branches.
    - Submenú flotante **`Opciones ›`** con blur y sombra difusa GPU (*Mantener en el Dock / Eliminar del Dock*, *Abrir al iniciar sesión* vía `~/.config/autostart/malus-dock-*.desktop`, *Mostrar en Branches* y *Mover a la izquierda / derecha* si está fijada).

- [x] **4. Refresco en vivo de carpetas y pilas con `GFileMonitor`** *(completado 2026-12-06)*
  - **Archivos:** `crates/dock/src/folders.rs` (`create_folder_dock_item`, `build_folder_closed_visual_widgets`, `invalidate_folder_thumb_caches`)
  - **Implementado:** Cada carpeta fijada vigila su directorio con `gio::File::monitor_directory` y *debounce* de `220 ms` (cancelado limpiamente en `unrealize`), invalidando la caché de miniaturas y actualizando en vivo tanto la vista previa de pila en el Dock como el popover si está abierto.

- [x] **5. Configuración por defecto alineada a Malus DE** *(completado 2026-12-06)*
  - **Archivos:** `crates/common/src/config.rs` (`DockConfig::default`, `default_dock_downloads_folder`)
  - **Implementado:** Reemplazado `org.gnome.Nautilus` por **Branches** (`dev.malus.Branches` / `malus-de-branches`) como primera app fijada y anclada por defecto la carpeta **Descargas** (`XDG_DOWNLOAD_DIR` / `~/Descargas` / `~/Downloads`) en modo Pila / Automático.

- [x] **6. Ocultar y mostrar el Dock automáticamente con animación suave** *(completado 2026-12-06)*
  - **Archivos:** `crates/dock/src/main.rs` (`set_dock_auto_hide_visibility`, `ensure_dock_auto_hide_animation_loop`, `schedule_auto_hide_check`), `crates/compositor/src/state.rs` (`is_pointer_on_dock_auto_hide_zone`, `update_dock_auto_hide_edge`, `reload_dock_config_fields`)
  - **Implementado:**
    - Animación amortiguada de deslizamiento por margen `layer-shell` en `Bottom`, `Left` y `Right` (reemplazando el corte instantáneo `1×1`), manteniendo opacidad sólida durante el recorrido visible y sincronizando blur, refracción y sombra GPU sin parpadeo; reversible en medio de la transición y colapsado a `1×1` con región de entrada vacía una vez oculto.
    - Detección de borde acotada al monitor donde vive el Dock en configuraciones multimonitor, **auto-ocultación inteligente restringida únicamente cuando existe al menos una ventana maximizada en ese monitor** (manteniendo el Dock visible sobre el escritorio libre o con ventanas flotantes), recorte del `headroom` transparente, protección mientras hay menús contextuales o pilas abiertas (`DOCK_CONTEXT_MENU_OPEN`) y despertar automático al arrastrar archivos hacia el borde.

---

## 3. Notas de pulido adicionales (deseables para Beta / Post-Beta)
- [x] Menú contextual en el separador del Dock (accesos rápidos a Ampliación, Ocultar automáticamente, Posición en pantalla sincronizada con Ajustes, Minimizar usando y Configuración del Dock…). *(completado 2026-12-06)*
- [x] Ocultado inteligente (*dodge windows*) y navegación completa por teclado en la barra del Dock (`Ctrl+F3`), pilas (`Cuadrícula`, `Lista`, `Abanico`) y menús contextuales + submenús (`↑/↓/←/→/Tab/Home/End/Enter/Espacio/Backspace/Esc` y salto por iniciales *type-ahead*). *(completado 2026-12-12)*
- [ ] Soporte multimonitor dinámico (seguir al puntero en borde de pantallas secundarias).
- [x] Adaptación de la animación GPU de pilas (`dock_stack_anim_state` en `crates/compositor/src/backend/drm.rs`) en posiciones `Left` y `Right`. *(está en el código; falta verla en pantalla)*
