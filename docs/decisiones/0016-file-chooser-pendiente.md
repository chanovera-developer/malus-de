# ADR 0016 — Panel Abrir/Guardar propio (hoja anclada, como en macOS)

**Fecha:** 2026-12-18
**Estado:** En curso. Este documento es el plan de trabajo: cada fase se marca al terminarla para que otra sesión pueda retomarla.
**Módulos afectados:** `crates/compositor/src/state.rs`, `backend/drm.rs`, `backend/winit.rs`; `crates/branches/src/main.rs`, `file_chooser.rs` (nuevo), `fs_backend.rs`, `folder_pane.rs`; `crates/common/src/file_chooser.rs` (nuevo), `logging.rs`; llamadas a `FileDialog` en settings, top-bar, dialogs y branches; `crates/portal` (nuevo, `malus-de-portal`); `data/`, `scripts/`, `crates/common/src/config.rs`

---

## Contexto
Hoy los diálogos Abrir/Guardar de las apps son los de `xdg-desktop-portal-gtk` (o el `GtkFileChooserDialog` del propio GTK). No se parecen a Branches ni se comportan como una hoja de macOS: aparecen como ventana suelta, sin oscurecer la app que los pidió.

## Decisión
1. El panel lo dibuja **Branches** en un modo propio, `malus-de-branches --file-chooser`, que reutiliza `Sidebar` y `FolderPane`. Corre en un proceso por diálogo, como Quick Look e Información. El app_id es `dev.malus.Branches.FileChooser`.
2. Un **backend de portal** propio (`malus-de-portal`, zbus) implementa `org.freedesktop.impl.portal.FileChooser`. Lanza el proceso anterior, lee la respuesta por stdout (JSON) y la devuelve a `xdg-desktop-portal`.
3. El **compositor** reconoce el app_id `branches.filechooser` y lo presenta como hoja: centrada sobre la ventana que la pidió, que se oscurece y no recibe el foco mientras la hoja exista.

### Protocolo Branches ↔ portal
- Argumentos: `--file-chooser open|save|save-files`, `--fc-title`, `--fc-accept-label`, `--fc-multiple`, `--fc-directory`, `--fc-current-name`, `--fc-current-folder`, `--fc-filters <json>`, `--fc-current-filter <json>`, `--fc-files <json>` (sólo `save-files`).
- Filtros en JSON: `[["Imágenes", [[0, "*.png"], [1, "image/jpeg"]]], …]`, la misma forma `a(sa(us))` del portal (0 = patrón glob, 1 = tipo MIME).
- Salida: en stdout una línea JSON `{"uris": ["file:///…"], "current_filter": <filtro o null>}` y código 0. Si se cancela, código 1 y nada en stdout.

---

## Fases

### Fase 0 — Compositor: hoja anclada ✅ (falta el commit)
- `is_sheet_identifier`, `sheet_parents`, `sheet_parent_for`, `live_sheet_parents` en `state.rs`. El padre es la ventana visible más alta (sin minimizar) en el primer commit de la hoja. Es una heurística hasta la fase 4.
- La hoja se centra sobre el padre por la misma vía que los diálogos con `xdg_toplevel.parent`, y queda fuera del auto-tiling.
- Foco: si se hace clic en el padre, el foco va a la hoja y la hoja se eleva.
- Render (drm y winit): tinte negro squircle al 22 % sobre el padre, dibujado justo antes de la hoja.

### Fase 1 — Branches `--file-chooser` 🟡 (código hecho, falta probar la respuesta)
- [x] Argumentos de la línea de órdenes y modo nuevo en `main.rs` (`Application` NON_UNIQUE con id `dev.malus.Branches.FileChooser`). En este modo los logs van a stderr (`init_logging_stderr`), porque stdout lleva la respuesta.
- [x] `file_chooser.rs`: ventana sin semáforo con la barra lateral de Branches (`Sidebar`, `BranchesSplitBox` y `FrostedHeaderOverlay`), `FolderPane`, barra superior (atrás/adelante, carpeta, cuatro vistas, búsqueda) y barra inferior («Nueva carpeta», filtro, «Cancelar» y el botón de aceptar).
- [x] Modo Guardar: campo «Guardar como:» con el nombre preseleccionado sin la extensión. Al elegir un archivo, su nombre pasa al campo. Si el nombre es una carpeta, se entra en ella.
- [x] Gancho global `fs_backend::set_open_file_hook`: en este modo, abrir un archivo (doble clic o menú) lo elige en vez de lanzarlo.
- [x] Filtros (`FolderPane::set_item_filter`): glob sin distinguir mayúsculas y tipos MIME con comodín `tipo/*`. Las carpetas siempre se ven.
- [x] Selección múltiple y modo carpeta (en modo carpeta sólo se ven carpetas y, sin selección, se acepta la carpeta actual). `save-files` elige una carpeta y devuelve una URI por archivo.
- [x] Confirmar antes de sobrescribir.
- [x] Atajos: Esc cancela, Intro acepta, Cmd/Ctrl+Shift+G «Ir a la carpeta», Cmd/Ctrl+Shift+. ocultos y Cmd/Ctrl+↑ carpeta superior.
- [x] Tests: glob, JSON de filtros y de la respuesta, y modos.
- [ ] **Verificación pendiente:** aceptar y cancelar a mano en los tres modos y comprobar el JSON y el código de salida. Visto en pantalla el 2026-12-18: el modo Guardar se dibuja bien, con el filtro PDF activo.
- Pendiente menor: los diálogos de confirmación y «Nueva carpeta» son ventanas GTK sencillas. Darles el estilo de las alertas de Branches en la fase 5.

### Fase 2 — Backend de portal `malus-de-portal` 🟡 (código y pruebas por D-Bus hechos, falta instalarlo)
- [x] Crate `crates/portal` (zbus 4 y async-process, sin GTK). Implementa `OpenFile`, `SaveFile` y `SaveFiles` (propiedad `version` = 4) y exporta `org.freedesktop.impl.portal.Request` en el `handle` mientras dura el diálogo. `Close` manda SIGTERM al proceso, y eso se responde como cancelado.
- [x] Traducción de `options`: `accept_label`, `multiple`, `directory`, `filters`, `current_filter`, `current_name`, `current_folder`, `current_file` (da la carpeta y el nombre) y `files`. `choices` se devuelve vacío. `app_id` y `parent_window` pasan a Branches en `MALUS_FILE_CHOOSER_APP_ID` y `MALUS_FILE_CHOOSER_PARENT` para la fase 4.
- [x] Termina solo tras 5 minutos sin diálogos (`IDLE_EXIT_SECS`) y D-Bus lo vuelve a lanzar. Sin esto, la versión vieja seguía en memoria después de instalar una nueva, incluso al reiniciar la sesión (visto el 2026-12-18).
- [x] El binario de Branches se busca en `MALUS_BRANCHES_BIN`, después en `/usr/local/bin/malus-de-branches` y por último en el `PATH`.
- [x] `data/malus.portal` y `data/org.freedesktop.impl.portal.desktop.malus.service`.
- [x] `org.freedesktop.impl.portal.FileChooser=malus;gtk;` en `data/malus-portals.conf`, `crates/common/src/config.rs`, `scripts/malus-session` y el instalador.
- [x] El instalador copia el binario, el `.portal` a `/usr/share/xdg-desktop-portal/portals/` (xdg-desktop-portal no mira `/usr/local`) y el `.service` a `/usr/local/share/dbus-1/services/`.
- [x] Tests: bytestrings, opciones → argumentos, `current_file` y respuesta.
- [x] Probado en vivo por D-Bus el 2026-12-18 (desde `target/`, sin instalar). `OpenFile` lanza el panel con los argumentos correctos y `Close` lo cierra (respuesta 1). `SaveFile` y `SaveFiles` con un Branches falso devuelven `uris`, `choices` y `current_filter`.
  - Al probar a mano, usar `busctl --user call …`. `gdbus call` con `<b'/ruta'>` envía bytes basura (visto con `busctl monitor`).
- [ ] **Pendiente:** instalar (`sudo`), reiniciar `xdg-desktop-portal` y probar `org.freedesktop.portal.FileChooser.OpenFile` en `/org/freedesktop/portal/desktop` (el portal público, no el backend).
- Riesgo: si se instala `malus.portal` pero falta el binario, xdg-desktop-portal no recurre a GTK y la llamada falla. El instalador copia ambos a la vez.

### Fase 3 — Que las apps usen el panel 🟡 (hecho lo que depende del código, falta comprobar con apps reales)
- [x] **Apps de Malus:** `malus_de_common::file_chooser::choose(parent, ChooserRequest, done)` lanza la hoja directamente, sin pasar por el portal. Si Branches no arranca o no conoce `--file-chooser` (código ≠ 0/1), recurre a `gtk4::FileDialog` con las mismas opciones. Migrados: foto de fondo y VPN (Ajustes), Malus Link, «Otra carpeta» de Ajustes de Branches, añadir carpeta a la barra lateral, imagen de fondo de iconos (Branches), guardar informe de fallos (dialogs) y AirDrop (barra superior, dos sitios).
- [x] El código común (`ChooserRequest::args`, `parse_output`, `branches_binary`) vive en `crates/common/src/file_chooser.rs` y lo usan el portal y las apps.
- [x] **Selectores propios sin ventana padre** (AirDrop desde la barra superior) → `--fc-standalone`: app_id `dev.malus.Branches.Panel`, ventana suelta y no hoja. El compositor la excluye del auto-tiling.
- [x] **Portal con `parent_window` vacío** (p. ej. ZapFast): sigue siendo hoja, anclada por la heurística a la ventana de delante. Al principio se abría suelta y ZapFast no la veía anclada (corregido el 2026-12-18 tras probarlo).
- [x] **Firefox:** `widget.use-xdg-desktop-portal.file-picker = 1` en `/etc/firefox/policies/policies.json` (instalador).
- [ ] **Chromium/Brave/Electron:** usan el portal `FileChooser` cuando existe. Hay que comprobarlo tras instalar la fase 2.
- **Apps GTK3/GTK4 de terceros: decidido no forzarlas por ahora.** Harían falta `GTK_USE_PORTAL=1` (GTK3) o `GDK_DEBUG=portals` (GTK4) globales. Esas variables también hacen que GTK lea los ajustes del portal, que es lo que contaminaba el tema con el GNOME anfitrión (DEVLOG, retirada de `GTK_USE_PORTAL`). Opción futura: activarlo sólo en las apps elegidas desde su `.desktop`.
- **Qt:** sólo con `QT_QPA_PLATFORMTHEME=xdgdesktopportal`. Sin evaluar.

### Fase 4 — Anclaje exacto con xdg-foreign 🟡 (código hecho, falta probar con el compositor nuevo)
- [x] Compositor: global `zxdg_exporter_v2`/`zxdg_importer_v2` (`XdgForeignState` de smithay 0.7). En `set_parent_of`, smithay fija `xdg_toplevel.parent`, así que la hoja entra por el camino de los diálogos con padre que ya existía.
- [x] `sheet_parent_for` prefiere ese padre exacto y sólo si no hay usa la heurística. `parent_changed` olvida el padre y la posición de una hoja ya colocada para volver a centrarla sobre la ventana correcta en el siguiente commit.
- [x] Portal → panel: `parent_window` (`wayland:<handle>`) llega en `MALUS_FILE_CHOOSER_PARENT`. El panel se realiza y llama a `gdk_wayland_toplevel_set_transient_for_exported` antes de mostrarse.
- [x] Apps de Malus: `choose(Some(ventana), …)` exporta la ventana (`gdk_wayland_toplevel_export_handle`), pasa el handle al panel y lo libera al terminar (`…_drop_exported_handle`).
- Las tres funciones de GDK se declaran por FFI en `crates/common/src/file_chooser.rs` (`wayland_foreign`), sin el crate `gdk4-wayland`.
- [x] Comprobado con el compositor antiguo: si el handle no se puede importar, el panel lo registra, se abre igual y la heurística sigue funcionando.
- [ ] **Pendiente:** con el compositor nuevo instalado, comprobar que la hoja se ancla a la ventana que la pide aunque no sea la de delante (p. ej. «Agregar foto…» en Ajustes con otra ventana encima).
- [ ] `x11:<xid>` (apps de XWayland): sin hacer. Branches no puede declararse hijo de una ventana X11, así que el compositor tendría que recibir el XID por otro canal (p. ej. el IPC de Malus) y buscar la `X11Surface`. Hasta entonces se usa la heurística.

### Ajustes tras probarlo (2026-12-18)
- La hoja queda **centrada** sobre la ventana: decidido así, no bajo la barra de título.
- Barra lateral sin el hueco del semáforo: `.branches-file-chooser .branches-sidebar { padding-top: 6px }`.
- Botones del pie como los de Ajustes (squircle de 22 px), con `hexpand(false)` en su contenedor para que no se repartan el ancho del pie.
- **Pie acrílico superpuesto:** flota sobre los archivos (pasan por debajo desenfocados por `FrostedHeaderOverlay`) con `alpha(@window_bg_color, 0.72)` como la barra lateral; el relleno va en CSS, no en márgenes. Se probó ponerlo debajo del contenido con desenfoque de la hoja entera en el compositor y se descartó: tiene que ir superpuesto.
- `FrostedHeaderOverlay`: el filete y la banda de desenfoque del pie usaban `height()`, que en GTK4 excluye el relleno CSS. Con el pie de la hoja (relleno de 11 px) la línea caía a media barra, sobre los botones (medido: pie de 44 px, `height()` = 22). Ahora se usa la altura asignada en `size_allocate`.

### Fase 5 — Pulido y documentación ⬜
- [x] Animación del cambio compacto ↔ expandido (compositor, 2026-12-18).
  - Cuando una hoja ya colocada cambia de tamaño, el compositor crea una `SnapTransition::sheet_resize` (`centered_reveal`, 280 ms, ease-out cúbico).
  - El búfer nuevo se queda quieto en su posición final y centrada. Lo que se anima es el rectángulo visible (recorte, esquinas squircle y sombra), del tamaño anterior al nuevo y alrededor del centro.
  - Al expandir, el panel grande se va descubriendo desde el centro. Al contraer, el rectángulo encoge hasta el panel pequeño y el hueco lo rellena el respaldo de transición que ya usan los ajustes de ventana.
  - Va en `snap_transitions`, así que hereda el redibujado y la limpieza. Arrastrar la hoja o su ventana padre cancela la transición.
  - Redimensionar a mano una hoja o un diálogo transitorio (estado `Resizing`) no recentra ni anima: antes el recentrado y la transición peleaban en cada commit con el agarre del borde, y la ventana temblaba o parpadeaba. Al soltar el borde (primer commit sin `Resizing`) vuelve al centro de la ventana padre con un desplazamiento animado (`SnapTransition` del mismo tamaño, 220 ms; `recenter_after_resize`).
  - Coordenadas: la posición de un elemento del `Space` es la esquina de su geometría visible; el búfer se dibuja en `loc - geometry().loc`.
    - Las transiciones de hoja sumaban ese margen de sombra CSD (unos 12 px). El panel quedaba desplazado durante la animación y, al limpiarse la transición, saltaba a su sitio (visto en vídeo el 2026-12-18).
    - El centrado de transitorios que ya existía tenía el error contrario: restaba el margen de la hoja y sumaba el del padre, así que hojas y diálogos quedaban descentrados. Ya está corregido.
- [x] Animación de aparición (2026-12-19). Descartado «bajar desde la barra de título», porque la hoja va centrada.
  - El panel (la hoja y el suelto) y sus diálogos usan el zoom de Quick Look sin icono de origen: crecen desde el 86 % alrededor de su centro mientras aparecen (300 ms, ease-out).
  - Entran en `quicklook_zooms` por app_id (`is_file_chooser_identifier`). El render DRM ya no limita el zoom a las ventanas translúcidas completas, porque en ese mapa solo están estas.
  - El tinte sobre la ventana padre sube a la vez (`0.22 × alfa`).
  - Si la hoja está en una `SnapTransition`, manda la transición.
  - Solo en DRM: winit no tiene el zoom de Quick Look.
- [ ] Animación de cierre: haría falta conservar la última imagen de la hoja cuando se destruye la superficie (como `cached_close_snapshots` del agujero negro).
- [x] Diálogos con el diseño de macOS (`crates/branches/src/sheet_dialogs.rs`, 2026-12-18):
  - **Nueva carpeta:** título, «Nombre de la nueva carpeta dentro de “X”:», campo squircle con «carpeta sin título» seleccionado, y [Cancelar] [Crear].
  - **¿Reemplazar?:** icono de aviso, título y texto, y dos cápsulas anchas: Cancelar (por omisión) y Reemplazar en rojo.
  - **Ir a la carpeta** (⇧⌘G):
    - Campo grande con icono de carpeta. Debajo, las sugerencias se completan al escribir (carpetas primero; los ocultos solo si se escribe el punto). Al abrir se ven las recientes (`go-to-folder-recent`).
    - ↑/↓ eligen, Tab completa, Intro va y Esc cierra. Si la ruta es un archivo, va a su carpeta y lo selecciona.
    - Lo usan el panel y la ventana de Branches (Ir → Ir a la carpeta).
  - Cada diálogo es una ventana modal hija de quien lo pide. En el panel comparte su app_id de hoja, así que el compositor lo centra sobre el panel y lo oscurece. Por eso cabe aunque el panel esté compacto.
- [x] El selector de tipo de archivo del pie usa el mismo `MacSelect` de 22 px que «Ubicación», con menú de ✓ y la opción elegida sobre el botón. Antes era un `DropDown` de GTK que medía el doble que los botones.
- [x] Apps Qt (VLC): con `XDG_CURRENT_DESKTOP=Malus:GNOME`, Qt tomaba su tema `gtk3` y abría el diálogo de GTK sin pasar por el portal. La sesión exporta `QT_QPA_PLATFORMTHEME=xdgdesktopportal`: el tema del portal conserva el aspecto de `gtk3` y solo cambia el diálogo de archivos.
- [ ] `choices` del portal (casillas y desplegables en la barra inferior).
- [x] Recordar la última carpeta por app (2026-12-18).
  - Al aceptar, el panel guarda la carpeta (donde se guardó, o de donde se abrió) por `app_id` en `~/.config/malus-de/file-chooser-folders.json`. Las carpetas que ya no existen se descartan.
  - Al abrir manda la carpeta que pida la app (`current_folder`), como en macOS. Si la app no pide ninguna, se abre la última usada con esa app y, la primera vez, la carpeta personal.
  - El `app_id` llega en `MALUS_FILE_CHOOSER_APP_ID`:
    - Desde el portal, el que da xdg-desktop-portal.
    - Si viene vacío (apps sin sandbox como ZapFast), el portal se lo pregunta al compositor con `QueryFocusedWindow`. `WindowGeometry` lleva ahora un `app_id` opcional, compatible con clientes viejos.
    - Desde las apps de Malus, `choose()` pasa el id de la `gio::Application`.
- [x] Modo Guardar compacto/expandido (botón ⌄ como en macOS).
  - El panel compacto muestra «Guardar como», «Ubicación» (carpeta actual con ⌃⌄), el chevrón para expandir y los botones Cancelar/Guardar.
  - En el expandido la barra superior lleva el mismo botón «Ubicación» y un chevrón ⌃ para contraer; no lleva título.
  - El menú «Ubicación» lista la carpeta actual con sus padres y debajo los Favoritos (carpeta personal, Escritorio, Documentos y Descargas).
  - Un `Stack` no homogéneo cambia de vista. El campo del nombre y los botones Cancelar/Guardar son únicos y se mueven entre los dos huecos.
  - En compacto la ventana no es redimensionable y toma el tamaño de su contenido (432×149). En expandido vuelve a `EXPANDED_SIZE`. El compositor recentra la hoja en cada cambio de tamaño.
  - La última vista elegida se recuerda en `~/.config/malus-de/file-chooser-expanded`. La primera vez se abre compacto, como en macOS. En la sesión `XDG_CONFIG_HOME` ya es `~/.config/malus-de`, así que la ruta se resuelve como en `appearance_settings_path`.
  - El botón «Ubicación» usa el diseño del `MacSelect` de Ajustes, a 22 px de alto como los botones del pie: icono, nombre y un círculo con ⌃⌄. El botón ⌄/⌃ también mide 22 px. En la barra del panel expandido, «Ubicación» y ⌃ van en cápsulas de cristal (`GlassPill`) como [< >] y las vistas. El buscador (Abrir y Guardar) es la cápsula squircle de la ventana de Branches (`create_squircle_input_shell`, generalizada desde `create_squircle_search_shell`). Todas miden 28 px, con el contenido a 22 px como el pie, y no 37 px como en Branches (`.branches-fc-toolbar`, que también baja el mínimo de 29 px de `.branches-toolbar-pill`). El campo «Guardar como» es un squircle de 28 px y radio 9, con anillo de foco de acento; lo que se mueve entre los huecos compacto/expandido es su cápsula.
  - El menú tiene el estilo de los menús de Malus (`malus-popover-menu`, opciones de 22 px) y se abre con la carpeta actual (✓) sobre el botón.
  - Contenido del menú: la carpeta actual y sus padres (`/` se muestra como «Este Equipo»); los Favoritos, solo en compacto porque ahí no hay barra lateral; y «Lugares recientes», las 5 últimas carpetas usadas, en `~/.config/malus-de/file-chooser-recent`.
- [x] Anclaje de hojas sin padre explícito (ZapFast pide el panel con `parent_window` vacío).
  - Arrastrar la hoja o su ventana padre ya mueve las dos, también con el padre deducido (`sheet_parents`), no solo con `xdg_toplevel.parent` (`grabs.rs`).
  - Antes el panel Abrir se podía separar arrastrándolo. Guardar compacto parecía anclado solo porque no tiene zona de arrastre.
  - El compositor ya no recuerda ni aplica tamaño por app_id a las hojas: antes forzaba 820×500 o 914×560 sobre el panel.
- [x] Ajustes de visualización que se recuerdan (2026-12-19).
  - `~/.config/malus-de/file-chooser-view.json`: vista, ocultos (⇧⌘.), criterio y sentido de orden, y tamaño del panel expandido. Son del panel, comunes a todas las apps y aparte de los de la ventana de Branches, como en macOS. Se guardan al cambiarlos y al cerrar el panel.
  - Al abrir, `FolderPane::restore_view_settings` aplica ocultos y orden con una sola recarga, sin el efecto de `set_sort` (que pasa la carpeta a colocación automática en la base).
  - Menú del fondo de las vistas: antes no se abría en el panel, porque `background_menu_state_for_widget` solo conocía las `BranchesWindow`. Ahora el panel registra su estado (`set_background_menu_state_provider`) y sus acciones `win.*` (vista, ordenar, agrupar, usar grupos, alinear, opciones, recargar). En el panel no aparece «Criterios de búsqueda».
  - «Opciones de visualización» (⌘J) es la misma ventana de Branches. Los cambios en `branches.toml` se aplican en vivo porque el panel lo vigila. ⌘1…⌘4 cambian la vista.
- [ ] **Cambios en los archivos en tiempo real:** el panel sí vigila la carpeta. Se comprobó el 2026-12-19 que inotify tiene el watch. No se encontró la causa del fallo que se ve. Mientras tanto:
  - el panel relee la carpeta al volver a estar activo;
  - el `FolderPane` registra en debug cada evento de la carpeta vigilada (`journalctl --user | grep "carpeta vigilada"`). Hay que reproducirlo y mirar el journal.
- [ ] Entrada en `docs/DEVLOG.md` y este ADR reescrito con lo implementado y las mejoras futuras.

---

## Riesgos conocidos
- Las apps de XWayland, o las que piden el diálogo sin decir su ventana pero con otra delante, siguen dependiendo de la heurística: la hoja podría anclarse a otra ventana.
- Un proceso por diálogo cuesta unos cientos de ms de arranque de GTK. Si molesta, se puede tener un servicio Branches residente, como `--gapplication-service`.
