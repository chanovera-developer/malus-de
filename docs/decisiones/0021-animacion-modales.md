# ADR 0021 — Animación estándar de apertura y cierre de modales

**Fecha:** 2026-12-20
**Estado:** Aceptado e implementado (fases 0 a 4). Quedan pruebas en pantalla de las fases 3 y 4. Este documento es el plan de trabajo: cada fase se marca al terminarla para que otra sesión pueda retomarla.
**Módulos afectados:**
- `crates/compositor`: `state.rs` (detección de modales, registro de zooms, cierre), `quicklook_zoom.rs` (curvas), `black_hole.rs` (instantánea de cierre), `backend/drm.rs` (render).
- `crates/dialogs`, `crates/passwords`, `crates/top-bar`, `crates/branches`: solo para quitar animaciones propias si alguna aparece; hoy no hay.

---

## Contexto
Cada modal de Malus DE aparece y desaparece de una manera distinta, y la apertura no es simétrica con el cierre.

**Apertura.** El compositor no tiene una animación general: las ventanas y los modales aparecen de golpe. Solo animan casos concretos, con código propio:
- **Quick Look:** zoom desde el icono (`quicklook_zoom.rs`, 300 ms).
- **Panel Abrir/Guardar y sus diálogos:** el mismo zoom, desde su centro (`is_file_chooser_window` en `sync_quicklook_zooms`).
- **Hojas ancladas:** recolocación con `SHEET_RESIZE_DURATION` (280 ms).
- **Burbuja de carpeta del Dock, selector de apps y Snap Layouts:** cada uno con su curva y su duración.

**Cierre.** Lo decide `BlackHoleCloseReason` según cómo se cerró:
- **Botón cerrar, `Esc` o «Cancelar»:** Agujero Negro (680 ms).
- **Botón de confirmación (Aceptar, Guardar…):** desaparece de golpe.

Así, un mismo modal aparece de golpe y se va con un efecto de 680 ms o sin ninguno, según el botón. El Agujero Negro está pensado para ventanas: en un diálogo pequeño es desproporcionado.

**En las apps.** Cada una construye sus modales como ventanas GTK sueltas, sin animación propia: `malus_de_dialogs::show_confirmation`, el editor y «Acerca de» de Contraseñas, «Acerca de Branches» en `top-bar`. Las apps de terceros (GTK, Qt, Electron, X11) tampoco animan de forma uniforme. El único punto que ve todas las ventanas es el compositor.

**Modelo:** en macOS, alertas y paneles aparecen con un zoom breve desde su centro y se van con la inversa. Las hojas bajan desde la barra de título. Ningún modal usa el efecto de cierre de las ventanas.

## Decisión

### 1. La animación la hace el compositor, igual para todos los modales
- **Las apps no animan sus modales.** Ni GTK ni libadwaita: el compositor anima la superficie entera, así que funciona igual con cualquier toolkit y con XWayland.
- **Una sola curva y una sola duración** para todos los modales, definidas en un único sitio.

### 2. Qué es un modal
Solo cuenta lo que el cliente declara, sin heurísticas de tamaño:
- **Wayland:** `xdg_toplevel` con padre (`set_parent`). GTK lo pone con `transient_for`.
- **Wayland:** `xdg_dialog_v1` con `set_modal` (protocolo `xdg-dialog-v1`, anunciado desde la fase 4).
- **XWayland:** `WM_TRANSIENT_FOR` o `_NET_WM_WINDOW_TYPE_DIALOG` (`xwayland::is_dialog_or_transient`, ya existente).
- **Diálogos propios sin padre:** los `app_id` que ya reconoce `is_dialog_or_modal_window` (`malus.dialogs`, `polkit`, `xdg-desktop-portal`, `filechooser`, `malus.branches.share`).

El criterio actual de `is_dialog_or_modal_window` también da por modal cualquier ventana de hasta 680 × 460. Ese criterio no sirve para animar: una ventana normal pequeña se animaría como diálogo. Se separa en una función nueva, `is_modal_window`, con los criterios de arriba. La existente se queda para la zona del botón de cerrar CSD, que es para lo que se escribió.

### 3. Apertura
- **Zoom desde el centro del modal**, de escala 0,96 a 1, con fundido de 0 a 1.
- **180 ms, ease-out** (`1 − (1 − t)³`). La opacidad llega a 1 al 60 % del recorrido, para que el contenido se lea en cuanto se mueve.
- **Arranca con el primer búfer válido** (tamaño > 1 × 1), como ya hace `sync_quicklook_zooms`, para no animar un rectángulo vacío.

### 4. Cierre
- **La inversa de la apertura:** de escala 1 a 0,96, con fundido de 1 a 0, **150 ms, ease-in** (`t³`).
- **Igual se cierre como se cierre:** botón cerrar, `Esc`, «Cancelar», confirmación, `Ctrl+W` o cierre desde la app.
- **Sin Agujero Negro en modales.** `enqueue_black_hole_for_closing_window` lo descarta si `is_modal_window` es cierto, sea cual sea el `BlackHoleCloseReason`. El Agujero Negro y su opción en Ajustes (`black_hole_close_effect`) siguen para las ventanas principales.
- **Sobre una instantánea.** Cuando el cliente destruye la superficie ya no hay búfer. Se reutiliza la captura que el compositor ya hace al quitar el búfer (`cached_close_snapshots`, con `capture_surface_tree_snapshot`) y se anima esa textura.

### 5. Casos que conservan su animación
- **Quick Look:** zoom desde el icono de origen.
- **Hojas ancladas y panel Abrir/Guardar:** su zoom y su recolocación actuales. La hoja es un modal, pero ya tiene animación propia y la conserva.
- **Alerta de vaciar el basurero** (2026-12-26): perfil `ZoomProfile::Alert`, medido en macOS. Rebote desde el centro de 0,2 a 1,19 y a 1 en 300 ms, con fundido de 0,22 a 1, y cierre inmediato, sin animación. El compositor la coloca centrada, con una cuarta parte del espacio vertical libre por encima (`alert_location`), y la reconoce por el título, porque el Dock y la barra la abren sin padre.
- **«Editar controles»** (2026-12-26): es una capa y no un toplevel. Desde el 2026-12-27 tiene su perfil, `ZoomProfile::Gallery`: se abre como un modal y se cierra en 220 ms (`GALLERY_CLOSE_MS`) hasta 0,92, encogiéndose antes de desvanecerse. Con el cierre de los modales, una ventana tan grande ya era transparente cuando empezaba a encogerse. La barra avisa con `ControlGalleryShown` al abrir y al cerrar, y mantiene la ventana hasta que acaba el cierre; por eso no necesita instantánea (`control_gallery_frame`).
- **Popups y menús** (`xdg_popup`): no son toplevels y no entran.
- **Exposé, cambio de escritorio y ventanas minimizadas:** no se anima el modal mientras dure su transición, igual que hoy con Quick Look (`!is_transitioning`).

### 6. Implementación: un solo mecanismo de zoom por ventana
- **`quicklook_zooms` pasa a `window_zooms`**, y `QuickLookZoom` a `WindowZoom`, con un perfil por tipo: `QuickLook` (desde el icono, 300/240 ms), `Sheet` (el actual del panel Abrir/Guardar) y `Modal` (sección 3 y 4).
- **El render ya aplica el zoom** a las ventanas de ese mapa (`ql_zoom` en `backend/drm.rs`): escala alrededor de un centro y opacidad. No hace falta otro pase.
- **El cierre de modales** añade un elemento de render con la instantánea, escalado y con opacidad, que se dibuja hasta acabar y luego se descarta. Es el mismo patrón que `pending_black_holes`, sin la malla ni el shader del Agujero Negro.
- **Damage tracking:** no se toca. Es un efecto por superficie dentro del pase completo actual. Mientras haya un zoom activo se piden fotogramas, igual que ya hace `quicklook_zoom_animating`. Respeta la advertencia de `AGENTS.md` y el ADR 0002.
- **Accesibilidad:** con «Reducir movimiento» activo (ADR 0012), solo fundido, sin escala, en las mismas duraciones.

## Consecuencias
- **Todos los modales se ven iguales,** sean de Malus DE o de terceros, y abrir y cerrar son simétricos.
- **Cerrar un modal es rápido** (150 ms) y ya no depende del botón pulsado.
- **Un único sitio para ajustar curvas y duraciones**, y un solo camino de render para Quick Look, hojas y modales.
- **Las apps no tienen que hacer nada.** Si alguna añade su propia animación de entrada, se vería doble: se documenta en la guía de apps que no lo hagan.
- **Instantánea al cerrar:** si el cliente destruye la superficie sin que llegue a capturarse (caso raro), el modal desaparece de golpe, como hoy.

## Riesgos
- **Modales que no declaran padre:** apps que abren diálogos como ventanas normales no se animarán como modales. Es preferible a animar por tamaño ventanas que no lo son. Si es frecuente en alguna app concreta, se añade su `app_id` a la lista.
- **Diálogos que se reutilizan** (se ocultan y se vuelven a mostrar sobre la misma `wl_surface`): el registro se olvida al desmapear, como ya se hace con los popovers, para que cada aparición tenga su animación.
- **Cierres seguidos** (abrir y cerrar antes de acabar la apertura): el cierre parte del fotograma actual, no del reposo, igual que `begin_close` en Quick Look.

## Fases

### Fase 0 — Detección ✅ (2026-12-20)
- [x] `MalusState::is_modal_window` (`state.rs`) con los criterios de la sección 2, separada de `is_dialog_or_modal_window`. El núcleo es la función pura `is_modal_props` y la lista de `app_id` está en `is_modal_app_id`, que ahora comparten las dos. Aún sin uso: se conecta en la fase 1.
- [x] X11: `xwayland::is_modal` (`is_modal_props`), más estricta que `is_dialog_or_transient`: sin `Utility` ni `Splash`.
- [x] Pruebas unitarias: con padre, X11 transitorio y modal, `app_id` de diálogo, ventana pequeña sin padre (no modal), terminal, override-redirect, paletas y pantallas de bienvenida.

### Fase 1 — Apertura ✅ (2026-12-20)
- [x] Perfil `ZoomProfile::Modal` en `quicklook_zoom.rs` (180 ms de apertura, 150 ms de cierre, escala 0,96), con `modal_open_frame`, `modal_close_frame` y `QuickLookZoom::modal_opening`. **Cambio respecto al plan:** no se renombró `quicklook_zooms` / `QuickLookZoom` a `window_zooms` / `WindowZoom`. El perfil basta y el renombre tocaba unas 30 líneas de `state.rs` y `drm.rs` sin cambiar nada. Queda como limpieza opcional.
- [x] `sync_quicklook_zooms` registra la apertura de los modales (`is_modal_window`) en su primer búfer válido. El render de `drm.rs` ya aplicaba escala y opacidad a todo lo registrado: no hizo falta tocarlo.
- [x] Un modal que deja de estar en el escritorio olvida su registro, para animarse de nuevo si reaparece sobre la misma `wl_surface`.
- [x] **Modales con decoración del servidor (SSD):** al principio quedaron fuera porque la barra SSD no se escalaba con la ventana. Desde el 2026-12-20 se animan también: durante el zoom, `drm.rs` rasteriza la barra a la escala del fotograma (`scale × k`, así que texto y semáforos se reducen en proporción) y con su opacidad (`render_element_for_window_alpha` en `ssd.rs`). La caché de la barra va por tamaño y escala: solo se rasteriza de nuevo mientras dura la apertura. Al cerrar, la captura ya incluye la barra (`uses_ssd` real en `enqueue_modal_close`).
- [x] `winit.rs` (desarrollo) sigue sin zoom, igual que Quick Look.
- [x] Pruebas de las curvas: escala, centro y opacidad al principio, a mitad y al final; duraciones del perfil y cierre desde una apertura a medias.

### Fase 2 — Cierre ✅ (2026-12-20)
- [x] `enqueue_black_hole_for_closing_window` desvía los modales (`is_modal_window`, sin SSD) a `enqueue_modal_close`: nunca Agujero Negro, sea cual sea el `BlackHoleCloseReason` y aunque el Agujero Negro esté activo en Ajustes.
- [x] Efecto de cierre `CloseEffect::ModalZoom` en `black_hole.rs`. Reutiliza la captura offscreen del Agujero Negro (`capture_closing_window_texture`, con el recorte squircle) y se dibuja en `drm.rs`: sombra de ventana (`render_shadow_alpha`) y la captura escalada hacia 0,96 con fundido, 150 ms, sin el pipeline del Agujero Negro.
- [x] La captura viva de los modales (`update_cached_window_snapshot`) se guarda aunque el Agujero Negro esté desactivado.
- [x] Cierre desde una apertura a medias: parte de la escala y opacidad visibles (`from_k`, `from_alpha`).
- [x] **Diálogos de apagar, reiniciar y cerrar sesión:** los abre la barra superior sin padre. Se añadieron a `is_modal_props` por título (`is_power_or_session_modal`), y la prueba `power_and_session_modals_use_black_hole_on_cancel_but_not_on_confirm_or_timeout` pasó a `power_and_session_dialogs_are_modals_so_they_never_get_the_black_hole`.
- [x] Comprobado en pantalla: la captura se dibuja con la orientación correcta (`Transform::Normal`).

### Fase 3 — Revisión en las apps 🟡
- [x] Revisión del código: ningún modal propio se anima por su cuenta. `show_confirmation` y los diálogos de `crates/dialogs`, el agente de polkit, el editor y «Acerca de» de Contraseñas no tienen animaciones de entrada ni de salida. Los `gtk4::AlertDialog` de Branches y del portapapeles son ventanas aparte con padre: los anima el compositor.
- [x] **«Acerca de Branches» y «Acerca de este equipo»** los abre la barra superior sin padre. Como en macOS, son ventanas normales, no modales: aparecen y se cierran como cualquier ventana.
- [x] «Reducir movimiento»: solo fundido, sin escala, en apertura y cierre (`is_reduced_motion` en `state.rs`, `without_motion` en `quicklook_zoom.rs`). El compositor lee `reduced-motion` de `[org/gnome/desktop/a11y/interface]` en el keyfile de GSettings, igual que ya lee el tema.
- [x] **Fallo corregido en Ajustes:** el interruptor «Reducir movimiento» guardaba `reduced-motion` con `set_boolean`, pero la clave es un enum (`'no-preference'` / `'reduce'`), así que la escritura fallaba sin avisar. Ahora usa `set_gsetting_string` (`accessibility_pane.rs`).
- [ ] Probar en pantalla con apps de terceros: GTK 4 con libadwaita, GTK 3, Qt, Electron y X11.
- [ ] Probar «Reducir movimiento» en pantalla.

### Fase 4 — `xdg-dialog-v1` ✅ (2026-12-20)
- [x] El compositor anuncia `xdg_wm_dialog_v1` (`XdgDialogState` de Smithay 0.7, `delegate_xdg_dialog!`, `XdgDialogHandler` en `state.rs`).
- [x] `is_modal_window` usa la marca `modal` de `xdg_dialog_v1.set_modal` (`toplevel_is_modal`) como criterio adicional al padre. El protocolo dice que la marca solo tiene efecto con padre, así que en la práctica coincide con `set_parent`; sirve para clientes que la declaran aunque el padre llegue después.
- [ ] Comprobar en pantalla que el global aparece (`wayland-info | grep xdg_wm_dialog`) y que GTK 4.16 o posterior lo usa en sus diálogos.

---

## Actualización del 2027-01-01 — Apertura de ventanas de aplicaciones y menús/globos
- **Ventanas de aplicaciones (`ZoomProfile::AppOpen`):** el mismo pipeline GPU de `quicklook_zoom.rs` y `drm.rs` anima ahora la apertura de ventanas normales recién mapeadas (`240 ms`, escala `0.88 → 1.0`, elevación `14 px` y fundido en el primer 55 %, excluyendo popups `override_redirect` de X11 y evitando solapamientos con Genie/Snap o falsas reaperturas al cambiar de espacio). El blur Liquid Glass de barras laterales escala en vivo sin caché y las ventanas en fundido no añaden oclusión opaca.
- **Menús y globos (`popup_motion.rs`):** los menús de cristal (ventanas, barra superior, escritorio y Centro de Notificaciones) y los globos/menús normales no-cristal se abren en `170 ms` con escala `0.95 → 1.0` y fundido, conservando sombra, desenfoque y recorte squircle durante el movimiento.
- **Reducir movimiento:** tanto `AppOpen` como la apertura de menús respetan `is_reduced_motion()`, conservando únicamente el fundido de opacidad.
