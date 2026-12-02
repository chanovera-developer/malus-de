# ADR 0014 — Pendientes del Dock para considerar versión Beta

**Fecha:** 2026-12-02  
**Estado:** Pendiente  
**Módulos afectados:** `crates/dock/src/main.rs`, `crates/dock/src/folders.rs`, `crates/dock/src/progress.rs`, `crates/common/src/config.rs`, `crates/compositor/src/backend/drm.rs`  
**Relacionado con:** [`0013-dock-progreso-descargas-chromium-pendiente.md`](0013-dock-progreso-descargas-chromium-pendiente.md)

---

## 1. Estado base ya implementado
- Barra flotante Tahoe Liquid Glass en `Bottom` / `Left` / `Right` con desenfoque acrílico GPU y sombras squircle.
- Magnificación gaussiana, animación de rebote al lanzar aplicaciones (`animate_opening`), indicadores de ejecución (`show_indicators`), aplicaciones recientes no ancladas (`show_recent_apps`) y recarga en caliente de `dock.toml`.
- Minimización con efectos Genie / Scale hacia miniaturas vivas con emblema de aplicación o hacia el icono de la app (`minimize_to_app_icon`).
- Reordenación de aplicaciones por arrastre, desanclado con efecto *poof*, y anclado por Drag & Drop de archivos `.desktop` y carpetas.
- Pilas / Carpetas ancladas (`Automatic` / `Abanico` / `Cuadrícula` / `Lista`), vista Pila vs Carpeta, navegación por árbol de directorios, submenú `Opciones ›` con blur y animación simétrica apertura/cierre en un solo pase GPU en el compositor.
- Papelera reactiva (`trash:///`) con Drag & Drop y menú contextual.
- Globos de notificaciones push + D-Bus `com.canonical.Unity.LauncherEntry` y anillo de progreso de descargas funcional en Firefox / LibreWolf / Zen.

---

## 2. Los 5 puntos pendientes para Beta

- [ ] **1. Progreso de descargas en vivo para navegadores Chromium / Brave**
  - **Referencia:** [`0013-dock-progreso-descargas-chromium-pendiente.md`](0013-dock-progreso-descargas-chromium-pendiente.md)
  - **Archivos:** `crates/dock/src/progress.rs`, `crates/dock/libunity-shim/malus_libunity.c`
  - **Objetivo:** Resolver por qué Brave / Chromium no reportan el porcentaje de descarga al anillo del Dock (verificar carga de `libunity.so.9` bajo `XDG_CURRENT_DESKTOP="Malus:GNOME"` y/o bloqueo de `History` SQLite).

- [ ] **2. Drag & Drop completo sobre apps y carpetas ancladas**
  - **Archivos:** `crates/dock/src/main.rs` (`DropTarget` en el Dock), `crates/dock/src/folders.rs`
  - **Objetivo:**
    - Soltar uno o varios archivos sobre el icono de una **aplicación** para abrirlos con ella.
    - Soltar archivos sobre una **carpeta anclada** para moverlos o copiarlos dentro (en lugar de tratar el drop como anclado de carpeta).
    - Permitir **reordenar** carpetas ancladas arrastrándolas dentro de `folders_box` y **desanclarlas** arrastrándolas fuera del Dock (con efecto *poof*, igual que las apps).

- [ ] **3. Menú contextual completo para aplicaciones**
  - **Archivos:** `crates/dock/src/main.rs` (`populate_dock_app_menu_box`)
  - **Objetivo:**
    - Agregar **Salir** limpio (cierre de ventanas / `SIGTERM`) además de *Forzar salida*.
    - Agregar **Ocultar** (*Hide*) y listado de **ventanas abiertas** (no solo las minimizadas) para cualquier aplicación, no únicamente Branches.
    - Agrupar acciones de administración en un submenú **Opciones ›** (*Mantener en el Dock*, *Abrir al iniciar sesión*, *Mostrar en Branches*) coherente con el submenú de carpetas.

- [ ] **4. Refresco en vivo de carpetas y pilas con `GFileMonitor`**
  - **Archivos:** `crates/dock/src/folders.rs` (`create_folder_dock_item`, `create_folder_icon_overlay`)
  - **Objetivo:** Monitorear cada directorio anclado con `gio::File::monitor_directory` (como ya hace `trash:///`) con *debounce* ligero para actualizar automáticamente la miniatura de la pila en el Dock (y el contenido abierto si corresponde) cuando se creen, modifiquen o eliminen archivos (p. ej. al terminar una descarga en `~/Descargas`).

- [ ] **5. Configuración por defecto alineada a Malus DE**
  - **Archivos:** `crates/common/src/config.rs` (`DockConfig::default`)
  - **Objetivo:** Reemplazar `org.gnome.Nautilus` (`nautilus --new-window`) por **Branches** (`malus-de-branches`) como gestor de archivos predeterminado en instalaciones nuevas, y anclar por defecto una carpeta útil (p. ej. `~/Descargas` en modo Pila / Automático).

---

## 3. Notas de pulido adicionales (deseables para Beta / Post-Beta)
- Soporte multimonitor dinámico (seguir al puntero en borde de pantallas secundarias).
- Adaptación de la animación GPU de pilas (`dock_stack_anim_state` en `crates/compositor/src/backend/drm.rs`) y validación de `auto_hide` en posiciones `Left` y `Right`.
- Menú contextual en el separador del Dock (accesos rápidos a Ampliación, Ocultar automáticamente, Posición y Ajustes del Dock).
- Ocultado inteligente (*dodge windows*) y navegación completa por teclado en pilas/menús.
