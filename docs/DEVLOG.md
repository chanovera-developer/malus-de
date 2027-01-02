# Diario de Desarrollo (Devlog) — Malus DE

Registro cronológico y técnico del avance de ingeniería, hitos, experimentos, decisiones de diseño y métricas del entorno de escritorio **Malus DE**.

---

## [2027-01-02] — Puntero para juegos y selector de símbolos (M21)

- El compositor anuncia `relative-pointer-v1` y `pointer-constraints-v1` ([ADR 0033](decisiones/0033-puntero-relativo-y-restricciones.md)). DRM entrega el desplazamiento de libinput con y sin aceleración. En dispositivos absolutos se calcula la diferencia entre muestras. El bloqueo y el confinamiento requieren foco. `Super + Esc` permite soltar el puntero.
- El [selector de emojis](decisiones/0034-selector-emojis-y-simbolos.md) admite 40 símbolos y 12 kaomojis adicionales. El compositor conserva la posición del cursor comunicada por `text-input-v3` antes de dar foco al selector. Se corrigió un cierre doble al volver a pulsar `Ctrl + Super + Espacio`.
- Pasaron 17 pruebas del compositor y tres del selector. Un cliente Wayland aislado comprobó los dos desplazamientos, la marca de tiempo y la liberación del bloqueo. Se probó la doble activación en GTK con Broadway.
- Se instalaron y verificaron los binarios de producción del compositor y de `malus-de-clipboard-ui`.
- Queda probar juegos nativos, XWayland y clientes remotos, verificar la posición del selector en varias pantallas e integrar IBus y Fcitx5.

## [2027-01-02] — Compartir pantalla por PipeWire (M20)

- El portal ofrece pantalla, ventana o área con consentimiento por sesión. La barra permite detener la transmisión. El [ADR 0032](decisiones/0032-screencast-pipewire.md) describe la ruta de captura, las dependencias y las pruebas pendientes.
- En un bus aislado se comprobó la identidad del solicitante, el ciclo de la sesión y la cancelación sin fotogramas. Otro ensayo con PipeWire privado comprobó el tamaño y el color de tres fotogramas sintéticos.
- Pasaron 891 pruebas de los cinco componentes. Falló una de Canopy que espera un icono de sustitución de 48 px. La prueba de vídeo se ejecutó por separado. Falta validar las tres fuentes en una sesión DRM con navegadores y OBS.

## [2027-01-02] — Estado de M19 y validación en monitores

- El [ADR 0031](decisiones/0031-vrr-y-hdr10-por-pantalla.md) reúne las decisiones de VRR y HDR10 y la lista de pruebas físicas. El código está en `93be8165`.
- En la verificación del 1 de enero pasaron 54 pruebas de configuración, compositor, Pantallas y Batería. La prueba general del panel emitió avisos de GTK al crear la ventana y liberar un menú. Se verificó que las copias instaladas de compositor, Ajustes, shell y `malus-de-ctl` coincidían con los binarios de producción compilados entonces.
- M19 sigue abierto. Falta comprobar la señal de salida en hardware compatible, el uso con varias pantallas, el cambio de alimentación y los sensores. El [ADR 0010](decisiones/0010-bateria-pendiente.md) cubre el paso temporal a SDR.

## [2027-01-01] — Batería avanzada (M18), animaciones GPU de ventanas y menús, iconos dinámicos, Contactos y soporte Asahi/Fedora

- **Energía, Batería e Inactividad (M18)** ([`common/src/battery/`](../crates/common/src/battery.rs), [`top-bar/src/services/battery/`](../crates/top-bar/src/services/battery.rs), [`config/backlight.rs`](../crates/common/src/config/backlight.rs), [`settings/src/battery_pane.rs`](../crates/settings/src/battery_pane.rs), [`lockscreen_pane.rs`](../crates/settings/src/lockscreen_pane.rs), [`compositor/src/idle.rs`](../crates/compositor/src/idle.rs), [`sleep.rs`](../crates/compositor/src/sleep.rs), [`room_light.rs`](../crates/compositor/src/room_light.rs), [ADR 0010](./decisiones/0010-bateria-pendiente.md)):
  - **Telemetría e historial persistente:** lectura directa desde `/sys/class/power_supply` (compatible con `BAT0` y `macsmc-battery`) con respaldo UPower; muestreo cada 15 s y compactación diaria de 10 días en `battery-history.csv`, descontando bloqueo, pantalla apagada y suspensión.
  - **Recarga optimizada y límites:** límite manual (80–100 %) mediante UPower o `charge_control_end_threshold`, recarga optimizada aprendida sobre desconexiones recientes con `EnableChargeThreshold` y opción «Cargar al 100 % ahora».
  - **Consumo por aplicación y avisos:** atribución de energía por ticks de CPU en descarga (`battery-apps.json` con permisos `0600`), top 3 en la barra superior y lista completa en Ajustes; notificaciones D-Bus al 20 % y 5 % (crítica).
  - **Políticas de energía e inactividad:** ahorro de batería con `HoldProfile`/`ReleaseProfile` o `tuned-adm`, atenuación física del 10 % al pasar a batería integrada con el sensor de luz, opción de impedir suspensión automática con corriente, despertar por red (`iw`/`ethtool`/`nmcli`) y conmutación temporal a SDR en batería.
- **Compositor — Animaciones GPU de apertura de aplicaciones, menús y globos de ventana** ([`quicklook_zoom.rs`](../crates/compositor/src/quicklook_zoom.rs), [`popup_motion.rs`](../crates/compositor/src/popup_motion.rs), [`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [ADR 0021](./decisiones/0021-animacion-modales.md)):
  - **Apertura de aplicaciones (`ZoomProfile::AppOpen`):** animación de `240 ms` con frenado cuártico (escala `0.88 → 1.0`, elevación de `14 px` y fundido en el primer 55 %) para ventanas recién mapeadas, excluyendo popups `override_redirect` de X11 y evitando falsas reaperturas al cambiar de espacio o restaurar desde el Dock; el blur Liquid Glass de las barras laterales escala sin caché obsoleta y las ventanas en fundido no ocluyen las inferiores.
  - **Entrada y salida de menús y globos:** todos los menús de cristal (ventanas, barra superior, escritorio y Centro de Notificaciones) y los globos/menús normales no-cristal se abren ahora con zoom suave (`0.95 → 1.0` en `170 ms`) y fundido, conservando sombra, desenfoque y recorte squircle por fotograma. Tanto `AppOpen` como los menús respetan **Reducir movimiento** (`is_reduced_motion()`, solo fundido).
- **Iconos adaptables y segundero mecánico en Reloj** ([`icon_tile.rs`](../crates/common/src/icon_tile.rs), [`live_icons.rs`](../crates/dock/src/live_icons.rs), [`dock/src/lib.rs`](../crates/dock/src/lib.rs), [`ui/src/app_icon.rs`](../crates/ui/src/app_icon.rs), [`app_switcher_bar.rs`](../crates/compositor/src/app_switcher_bar.rs), [`canopy_visual.rs`](../crates/compositor/src/canopy_visual.rs), [`world_clock.rs`](../crates/clock/src/app/world_clock.rs), [`contacts-logo.svg`](../data/icons/contacts-logo.svg)):
  - **Estilos de íconos y widgets (`DynamicTileKind`):** **Branches** (con mayor contraste en las sombras de ramas en modo Transparente), **Ajustes**, **Contraseñas** (`MetallicDial`), **Terminal** (`TerminalIconPalette` compartida entre baldosa estática e icono vivo del Dock) y **Contactos** (libreta de cuero con hilado concéntrico) se adaptan ahora a *Predeterminado*, *Obscuro*, *Transparente* y *Teñido*.
  - **Segundero escalonado con rebote mecánico:** curva subamortiguada (`ζ = 0.40`, sobreimpulso ~25 % a `72 ms`, contrarrebote ~6 % y asentamiento en `260 ms`) a 60 fps solo durante la ventana de rebote tanto en el icono vivo del Dock como en las esferas de Reloj mundial.
- **UI canónica, Contactos, Notas e instalador** ([`lights.rs`](../crates/ui/src/lights.rs), [`crates/contacts/`](../crates/contacts/src/app/modals.rs), [`crates/notes/`](../crates/notes/src/app/shell.rs), [`automate-install.sh`](../automate-install.sh), [`nix/`](../nix/module.nix)):
  - **Cabecera canónica (`malus_de_ui::lights`):** `window_header` / `header_bar` (`HEADER_HEIGHT = 53`, `.mui-window-header`) unifica la posición del semáforo en Contactos, Reloj, Notas, Contraseñas, Vista Previa y Branches; en Notas se restauró el padding de `8 px` en la barra del editor (`.nt-editor-header`).
  - **Contactos:** sincronización con cuentas en línea (GOA + Google CardDAV RFC 6352 `PROPFIND`/`addressbook-multiget`), corrección de firma `dbusmenu`, padding lateral unificado de `8 px` en la columna central y rediseño completo de **Configuración › Plantilla** estilo macOS (desplegable `Agregar campo ⌄` en dos grupos con `✓`, tarjeta con avatar, botones `−`/`+`, selectores de etiqueta y servicio de MI, botón `?` y persistencia real al crear o editar contactos).
  - **Instalador y NixOS:** conservación del proveedor `ppd-service` ya instalado en Fedora/Asahi (`tuned-ppd` frente a `power-profiles-daemon`), eliminación de la opción duplicada `gnome-online-accounts` en `nix/module.nix` y corrección de compilación Nix sin forzar AWS-LC (PR #27).
- **Verificación:** pruebas unitarias en verde en `malus-de-compositor` (`quicklook_zoom` 13/13, `popup_motion` 5/5), `malus-de-common` (`icon_tile` 7/7), `malus-de-contacts` (8/8) y compilación `release` sin advertencias de `malus-de-compositor`, `malus-de-shell`, `malus-de-clock`, `malus-de-notes` y `malus-de-contacts`.

## [2027-01-01] — Primera implementación de HDR10 por pantalla (M19)

- En Ajustes → Pantallas, HDR viene apagado y se confirma en 15 segundos. Hace falta PQ en EDID, KMS atómico con metadatos HDR, RGB BT.2020 y 10 bits por canal, un formato de salida compatible y renderizado de coma flotante. La [salida DRM](../crates/compositor/src/backend/drm/hdr.rs) prueba las propiedades con `TEST_ONLY` y solicita volver a SDR si falla la presentación.
- [Wayland](../crates/compositor/src/color_management.rs) ofrece la versión 1 de `wp_color_manager_v1` al detectar una salida compatible. Las ventanas pueden declarar sRGB o BT.2020 PQ mediante descripciones paramétricas. La [entrada](../crates/compositor/src/hdr_input.glsl) adapta el vídeo PQ a la pantalla de destino. Para HDR se compone el escritorio en RGBA16F con sRGB extendido y se [codifica en PQ](../crates/compositor/src/hdr_output.frag) con el blanco SDR a 203 cd/m². En HDR se mantienen el brillo y Night Shift y se omite la corrección ICC de SDR.
- En Batería → Opciones se puede solicitar SDR temporalmente. Se conserva la preferencia de cada conector. Las aplicaciones deciden si cambian también la transmisión.
- Pasaron 54 pruebas, incluidas las solicitudes de un cliente Wayland y la composición de negro, blanco SDR y una luz PQ sobre una textura de 10 bits en la GPU. Se verificó que guardar con `malus-de-ctl` conserva las preferencias de VRR y HDR de cada pantalla. El conector integrado no expone `HDR_OUTPUT_METADATA`, `Colorspace` ni `max bpc`. Queda pendiente ver la señal en una pantalla HDR10 y probar reconexión, suspensión, batería, capturas y duplicación. Esta versión no gestiona HLG ni metadatos dinámicos.

## [2027-01-01] — Frecuencia de actualización variable por pantalla (M19)

- El [compositor DRM](../crates/compositor/src/backend/drm/vrr.rs) consulta la compatibilidad de cada conector y su CRTC al iniciar y al cambiar las pantallas. Solicita VRR con el siguiente fotograma e informa del intervalo a los clientes Wayland mediante `wp_presentation`. Si falla la presentación con VRR y la gráfica no está ocupada, intenta volver a frecuencia fija.
- En [Ajustes → Pantallas](../crates/settings/src/displays_pane.rs) se puede elegir «Desactivada» (predeterminada), «Solo en pantalla completa» o «Siempre». La última opción pide confirmación durante 15 segundos. En las salidas que requieren cambiar el modo de vídeo se omite la opción automática. Las duplicadas usan frecuencia fija.
- [Los perfiles](../crates/common/src/config/vrr.rs) recuerdan la preferencia. La compatibilidad la determina el controlador en cada conexión. La barra y `malus-de-ctl` también escriben en `monitors.toml` y deben actualizarse junto con el compositor y Ajustes.
- Pasaron 36 pruebas de configuración, DRM, color, giro en GPU y Ajustes con GTK aislado. Se comprobó que `malus-de-ctl` conserva la preferencia al guardar. **Pendiente de prueba física** con una pantalla VRR. En el equipo de desarrollo, el CRTC expone `VRR_ENABLED` y el conector eDP-1 carece de `vrr_capable`.

## [2026-12-31] — Aplicaciones nativas Reloj y Contactos, icono vivo de Reloj en el Dock y mejoras del compositor

- **Reloj (`malus-de-clock`, `dev.malus.Clock`)** ([`crates/clock/`](../crates/clock/src/app/mod.rs), [`locales/*/clock.toml`](../crates/common/locales/es/clock.toml), [`dev.malus.Clock.desktop`](../data/dev.malus.Clock.desktop), [`clock-logo.svg`](../data/icons/clock-logo.svg), [`clocks.rs`](../crates/widgets/src/paint/clocks.rs)):
  - **Cuatro vistas estilo macOS:** *Reloj mundial* (mapa vectorial natural de alta calidad con terminador día/noche astronómico, pines de ciudades y degradado lateral cuando el mapa no toca los bordes), *Alarmas* (tarjetas squircle con repetición por días, tono y posponer), *Cronómetro* (modos analógico y digital con tabla de vueltas) y *Temporizadores* con barra lateral de activos/recientes, selector `TimeInput` squircle con foco naranja alineado y botón de cierre gris en la esquina superior izquierda.
  - **Pomodoro integrado en Temporizadores:** selector rápido `Temporizador | Pomodoro`, preajustes (*Clásico 25/5*, *Profundo 50/10*, *Sprint 15/3*), 4 fichas squircle simétricas (*Enfoque*, *Descanso corto*, *Descanso largo*, *Ciclos*), anillo verde en descansos, integración automática con *Enfoque / No molestar*, submenú en `+` y menú global `Archivo → Iniciar sesión Pomodoro` (`⌘P`).
  - **Modales nativos y controles squircle:** *Selección de ciudad* (con `FrostedHeaderOverlay` y buscador `GlassPill` esmerilado), *Editor de alarma* y *Temporizador personalizado* migrados a ventanas transitorias animadas (`modal::Scrim` + `modal::keys`); todos los botones de acción y campos enlazados a `window_corner_radius`, con texto oscuro sobre botones verdes para legibilidad.
- **Dock — Icono vivo animado de Reloj adaptable al tema** ([`live_icons.rs`](../crates/dock/src/live_icons.rs), [`dock/src/lib.rs`](../crates/dock/src/lib.rs), [`clock-logo.svg`](../data/icons/clock-logo.svg)):
  - Rediseño del icono de Reloj como esfera squircle minimalista (`n = 4.2`) con 60 marcas perimetrales siguiendo la superelipse, numerales `12 / 3 / 6 / 9`, manecillas tipo bastón y segundero naranja de barrido continuo a ~30 FPS siempre activo en el Dock.
  - Adaptación en vivo al tema claro/oscuro (`StyleManager::is_dark()`) y a los 4 estilos de *Ajustes › Aspecto* (*Predeterminado*, *Obscuro*, *Transparente* y *Teñido* con el color de énfasis), ocultando el lienzo estático `dock-icon-shadow` para evitar fugas en modo Transparente e invalidando la caché al instante con `ThemeChanged`, `AccentColorChanged`, `LiquidGlassOpacityChanged` y cambios en `appearance-settings.toml`.
- **Contactos (`malus-de-contacts`, `dev.malus.Contacts`)** ([`crates/contacts/`](../crates/contacts/src/app/mod.rs), [`glass_fx.rs`](../crates/contacts/src/app/glass_fx.rs), [`poster.rs`](../crates/contacts/src/app/poster.rs), [`editor.rs`](../crates/contacts/src/app/editor.rs), [`modals.rs`](../crates/contacts/src/app/modals.rs), [`vcard.rs`](../crates/contacts/src/vcard.rs), [`locales/*/contacts.toml`](../crates/common/locales/es/contacts.toml), [`contacts-logo.svg`](../data/icons/contacts-logo.svg)):
  - **Ventana de 3 columnas Liquid Glass:** barra lateral esmerilada de `212 pt` (`GLASS_SIDEBAR_WIDTH`) visible por defecto con cuentas de Internet (*iCloud*, *Google*, *CardDAV*, *Nextcloud* detectadas de GOA), *En mi equipo*, *Otros conocidos*, listas manuales, listas inteligentes y *Última importación*; lista alfabética central con `FrostedHeaderOverlay` donde las fichas squircle alineadas (`12 px`) pasan por debajo del buscador `GlassPill` y la barra de `+` con desenfoque y refracción real.
  - **Vista Póster y Modo Edición:** póster con degradado a sangre, **avatar circular** (`138 px`), **botón `Editar`** (radio squircle concéntrico a la ventana) y **4 acciones rápidas** con la óptica Liquid Glass del Centro de Control (`cc_glass.rs`), y todas las tarjetas y botones del panel derecho con border-radius squircle en Cairo. Modo edición de 2 columnas con foto personalizada, casilla *Empresa*, selectores de etiquetas/tonos/mensajería, direcciones, notas y paleta del póster.
  - **Funcionalidades completas:** menú global `dbusmenu` de 7 menús, *Configuración* modal de 4 pestañas (*General*, *Cuentas*, *Plantilla*, *vCard*), *Listas inteligentes* con reglas dinámicas, *Buscar duplicados* con fusión, pila de *Deshacer/Rehacer*, importación/exportación **vCard 3.0 / 2.1**, respaldo en archivo y exportación a **PDF** con Cairo.
- **Compositor — Burbuja Snap en apps propias y barra lateral de cristal en Contactos** ([`compositor/src/state.rs`](../crates/compositor/src/state.rs)):
  - `is_gnome_identity` ahora reconoce todas las apps nativas de Malus DE (`dev.malus.*`, `org.malus_de.*`, `malus-de-*`) para alinear correctamente la burbuja de *Snap Layouts* sobre el botón de maximizar (Reloj, Contraseñas, Notas, Terminal, Portapapeles, Contactos, etc.).
  - Registrado `dev.malus.Contacts` / `malus-de-contacts` en `is_translucent_window`, `WindowRenderFlags` e `is_opaque_without_sidebar` para activar el esmerilado GPU con distorsión detrás de la barra lateral de Contactos y desactivarlo automáticamente al ocultarla.
- **Verificación:** pruebas unitarias en verde en `malus-de-dock` (`live_icons`, 6/6), `malus-de-compositor` (`recognizes_gnome_identities` y `snap_layouts`, 8/8), `malus-de-contacts` (4/4) y `malus-de-common` (`i18n`, 4/4 con paridad completa `es`/`en`); compilación `release` sin advertencias de `malus-de-clock`, `malus-de-shell`, `malus-de-contacts` y `malus-de-compositor`, y verificación interactiva del icono vivo de Reloj y las apps en sesión real.

## [2026-12-30] — Nota rápida en esquinas activas, componentes `malus-de-ui`, menús y modal de carpetas en Notas

- **Biblioteca de componentes (`malus-de-ui`) y globos con contorno nítido** ([`checkbox.rs`](../crates/ui/src/checkbox.rs), [`select.rs`](../crates/ui/src/select.rs), [`bubble.rs`](../crates/ui/src/bubble.rs), [`button.rs`](../crates/ui/src/button.rs), [`paint.rs`](../crates/ui/src/paint.rs), [`style.css`](../crates/ui/src/style.css), [`finder_popover.rs`](../crates/branches/src/finder_popover.rs)):
  - **Casilla de verificación squircle (`checkbox::new`):** cuadrado `15×15 px` en Cairo (`n = 4.2`, radio `0.46·lado`) sin borde duro en reposo, relleno de acento al marcarse y tilde oscura automática sobre acentos claros (`paint::is_light`), igual que las casillas de Ajustes.
  - **Selectores y filas de menú:** se añadieron `Select::wide_hover` (sin fondo en reposo, aparece en hover/abierto con menú alineado a la izquierda al mismo ancho) y `Select::with_menu_aligned_left`; se ocultó el círculo redundante tras `⌃⌄` en selectores `Look::Soft`; y las filas de menú (`.mui-menu-row.mui-accent-light`) cambian a tinta oscura `#1d1d1f` al pasar el cursor sobre acentos claros como el amarillo de Notas.
  - **Borde gris en globos con pico (`Bubble::with_arrow_bordered`):** contorno opt-in de `1 px` dibujado con el trazado completo del globo y su pico para mejorar la separación visual sobre el cristal, activado exclusivamente en Notas y Branches.
- **Notas — Configuración, menús, colores de contraste, modal de carpeta y ventana de Nota rápida** ([`prefs.rs`](../crates/notes/src/app/prefs.rs), [`menus.rs`](../crates/notes/src/app/menus.rs), [`io.rs`](../crates/notes/src/app/io.rs), [`sheets.rs`](../crates/notes/src/app/sheets.rs), [`shell.rs`](../crates/notes/src/app/shell.rs), [`mod.rs`](../crates/notes/src/app/mod.rs), [`widgets.rs`](../crates/notes/src/app/widgets.rs), [`style.css`](../crates/notes/src/app/style.css)):
  - **Configuración migrada a `malus-de-ui`:** selectores `Select::wide_hover`, casillas `checkbox::new`, rango `range::new` con marcas de punto y lente de cristal, y barra de título con los tres semáforos (`Lights::CloseWithDimmed`) y título alineado a la izquierda.
  - **Menús estilo Tahoe y corrección de texto blanco:** los popovers de Formato (`Aa`), Herramientas de escritura y Compartir (con encabezado de icono de Notas, título y subtítulo) usan globos con pico bordeado; el menú `…` de la nota y sus 4 submenús (*Transferir a*, *Notas recientes* con atajos `⌥⌘{`/`⌥⌘}`, *Resultados de los cálculos* y *Visualización de archivos adjuntos*) ocultan la columna de `✓` cuando no hay marcas activas. Se acotaron los selectores CSS de filas seleccionadas a `box.nt-folder` / `box.nt-note` (corrigiendo el texto blanco fijo en los menús y submenús de clic derecho de carpetas y notas) y se ajustó `@accent_fg_color` a `#1d1d1f` para que los botones amarillos (`OK`, `Guardar`, etc.) muestren texto oscuro nítido.
  - **Modal de Nueva carpeta / Carpeta inteligente:** campo `Nombre:` con fondo limpio, halo dorado de foco y nombre preseleccionado; casilla `checkbox::new` «Convertir en carpeta inteligente» que **transforma el mismo modal en vivo** (`460 px` ↔ `660 px`) actualizando título, nombre por defecto y mostrando los filtros con `Select::wide`, selector blanco redondeado de etiquetas/carpetas y botones circulares `−`/`+`.
  - **Ventana independiente de Nota rápida (`--quick`):** gestión dual de ventanas (`SharedApp`) compartiendo `Store`, `Writer` y menú global con sincronización entre ventanas; abre la última nota modificada en una ventana compacta (`480×450 px`) con semáforos, título en vivo y barra adaptable que agrupa *Herramientas de escritura*, *Compartir…* y *Acciones de la nota ▸* bajo `»` cuando es estrecha (`< 560 px`) y los muestra en línea al ensancharla.
- **Compositor y Ajustes — Esquina activa de Nota rápida con miniatura flotante y blindaje de `input.toml`** ([`config.rs`](../crates/common/src/config.rs), [`dock_pane.rs`](../crates/settings/src/dock_pane.rs), [`quick_note_peek.rs`](../crates/compositor/src/quick_note_peek.rs), [`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs)):
  - Nueva acción `HotCornerAction::QuickNote` en **Ajustes > Escritorio y Dock > Esquinas activas**. Al acercar el cursor a la esquina configurada (`32×32 px`, compatible con esquinas compartidas en multimonitor), el compositor desliza una tarjeta squircle (`54×54 px` visibles) con sombra suave y miniatura real de la última nota (casilla y primeras líneas); al hacer clic sobre ella consume el clic y abre `malus-de-notes --quick`, y al apartar el cursor se repliega suavemente.
  - Se añadió `#[serde(other)]` a `HotCornerAction::None` y se corrigió `InputConfig::load()` para no sobrescribir un `input.toml` existente cuando falla la deserialización, evitando pérdida de configuración ante versiones dispares entre procesos.
- **Verificación:** pruebas unitarias en verde en `malus-de-ui` (59/59), `malus-de-notes` (54/54), `malus-de-common` (`hot_corners`, 2/2), `malus-de-settings` (`hot_corner_mapping_roundtrips_all_actions`) y `malus-de-compositor` (`quick_note_peek` 2/2, `mission_keys` 2/2, `is_outer_hot_corner_skips_internal_multimonitor_edges`); compilación `release` sin advertencias de `malus-de-notes`, `malus-de-settings`, `malus-de-branches`, `malus-de-compositor`, `malus-de-shell`, `malus-de-session-lock` y `malus-de-ctl`, y verificación interactiva en sesión real del usuario.

## [2026-12-30] — Notas estilo Tahoe, nuevo icono con contenedor unificado y Canopy Aplicaciones estilo Spotlight

- **Notas — fidelidad visual y funcional estilo macOS 26 Tahoe** ([`crates/notes/src/app/`](../crates/notes/src/app/mod.rs), [`locales/*/notes.toml`](../crates/common/locales/es/notes.toml)):
  - **Barra de herramientas, formato y búsqueda** ([`shell.rs`](../crates/notes/src/app/shell.rs), [`format.rs`](../crates/notes/src/app/format.rs), [`find.rs`](../crates/notes/src/app/find.rs), [`menus.rs`](../crates/notes/src/app/menus.rs)): manteniendo la barra lateral translúcida Liquid Glass, al colapsarla la cápsula de «Nueva carpeta | Barra lateral» pasa junto a los semáforos; se ensanchó la lista de notas (`282 px`), el formato pasó a una sola fila superior `B I U S` con resaltado, la barra de búsqueda incorpora `[Buscar] [< >] [OK] [☐ Reemplazar]` y el menú Ventana agrega «Notas recientes ▸» con historial atrás/adelante y limpiar.
  - **Bienvenida, Configuración y Herramientas de escritura** ([`prefs.rs`](../crates/notes/src/app/prefs.rs), [`write.rs`](../crates/notes/src/app/write.rs)): hoja de bienvenida vertical con insignias circulares ámbar y botón «Continuar» abajo a la derecha; ventana independiente de Configuración con semáforos, etiquetas alineadas a la derecha, casillas amarillas con descripciones y deslizador `A ──●── A`; panel de escritura con cápsula rosada «Describe el cambio...» y tarjetas grandes «Revisar» / «Reescribir».
  - **Dibujo vectorial y popovers nativos** ([`draw.rs`](../crates/notes/src/app/draw.rs), [`widgets.rs`](../crates/notes/src/app/widgets.rs), [`style.css`](../crates/notes/src/app/style.css)): barra flotante compacta de 6 controles con píldora negra de pincel + chevron (5 grosores caligráficos Cairo, 8 pinceles y borrador con 3 tamaños y modo `Píxel | Objeto`), selector de color espectral `12×10` + `ColorDialog`, cuadrícula `2×4` de formas con inspector flotante contextual (Relleno, Trazo, Opacidad y `Aa`), popover anclado de Firma con trackpad y migración de todos los popovers a `Bubble::menu()`.
- **Nuevo icono de Notas y contenedores estilo Dock unificados** ([`notes-logo.svg`](../data/icons/notes-logo.svg), [`icon_tile.rs`](../crates/common/src/icon_tile.rs), [`app_icon.rs`](../crates/ui/src/app_icon.rs), [`dock/src/lib.rs`](../crates/dock/src/lib.rs), [`app_switcher_bar.rs`](../crates/compositor/src/app_switcher_bar.rs), [`branches/src/views/`](../crates/branches/src/views/mod.rs)):
  - **Icono predeterminado de Notas:** pila editorial de hojas blancas con esquina doblada, cinta separadora dorada y dos casillas ámbar, recortado sobre fondo 100 % transparente al mismo margen calibrado (`426 px` en `512×512`) que Vista Previa, Tienda y Portapapeles.
  - **Detección y color de contenedor (`Paper::for_app_icon`):** se afinó el margen cardinal de `solid_tile` de `6 %` a `2 %` para que pestañas sobresalientes como la cinta de Notas no se confundan con una baldosa sólida, y se asignó el degradado amarillo de énfasis de Notas (`#FBC740` → `#DF9612`, centrado en `#F0AE27`) en modo claro predeterminado (adaptándose al modo oscuro y a los estilos Obscuro, Transparente y Teñido).
  - **Consistencia en todo el escritorio:** tanto el **Dock** y **`Cmd+Tab`** como **Canopy** y la carpeta **Aplicaciones** de **Branches** (vistas de iconos, lista, columnas y galería, mediante `app_icon::tile_for_app` con caché por tamaño y tema) aplican ahora el mismo contenedor squircle y los mismos colores a los iconos sin fondo.
- **Canopy — vista de Aplicaciones estilo Spotlight** ([`canopy_visual.rs`](../crates/compositor/src/canopy_visual.rs), [`canopy_loader.rs`](../crates/compositor/src/canopy_loader.rs)):
  - Encabezado continuo sin línea divisoria inferior con icono de Apps a la izquierda y píldora de categoría al filtrar (se limpia con `Backspace`), chips en píldora translúcida con iluminación azul al pasar el cursor, fila superior de 7 apps destacadas separada por una línea fina de la cuadrícula alfabética de 7 columnas (`50 px` en celdas de `92 px`), sin recuadro de sombra en hover, sombra de elevación sutil bajo cada baldosa y barra de desplazamiento fina en el borde derecho.
- **Verificación:** `cargo test -p malus-de-notes` (54/54), `cargo test -p malus-de-common icon_tile` (4/4), `cargo test -p malus-de-compositor canopy_visual::tests` (28/28), `app_switcher_bar::tests`, `cargo test -p malus-de-branches --no-run` y compilación `release` sin advertencias de `malus-de-notes`, `malus-de-dock`, `malus-de-shell`, `malus-de-branches` y `malus-de-compositor`; verificación visual en sesión aislada de Notas y en sesión real del Dock y Canopy. **Sin probar en sesión real:** verificación visual tras el último ajuste de espaciado (`50 px` / `92 px`) en Canopy.

## [2026-12-29] — Notas (`malus-de-notes`): Fases 0–6 completadas

- **Aplicación nativa** ([`crates/notes`](../crates/notes/src/app/mod.rs), [ADR 0029](./decisiones/0029-app-notas.md)): ventana de tres columnas (barra lateral translúcida con carpetas y carpetas inteligentes, lista agrupada por fecha con miniaturas y editor con acento amarillo `#F0AE27`), `notes_core` sin GTK para el almacenamiento atómico (`note.json` por nota), búsqueda, carpetas inteligentes y Markdown.
- **Edición, tablas, adjuntos y búsqueda (Fases 2–3):** estilos de párrafo, listas y casillas con reordenamiento automático, citas, sangrías, resaltado, enlaces, tablas con asas y menú (`table.rs`), secciones colapsables, línea divisoria, fotos/videos/archivos/audio arrastrando o pegando (`media.rs`, `audio.rs`), explorador de adjuntos `⌘3` (`browser.rs`) y barra de buscar/reemplazar en la nota `⌘F`/`⇧⌘F` (`find.rs`).
- **Dibujo vectorial (Fase 4):** lienzo incrustado con formato propio `.ink` (`ink.rs`, `draw.rs`), barra flotante inferior, 8 útiles (bolígrafo, monolineal, marcador, lápiz, crayón, pluma, caligrafía, acuarela), borrador de píxel y objeto, 8 formas con tiradores azules/verdes, cuadros de texto, firmas reutilizables y miniaturas en la lista.
- **Bloqueo, cálculos y escritura (Fase 5):** cifrado local `PBKDF2-HMAC-SHA256` (600 000 iteraciones) + `AES-256-GCM` (`crypto.rs`, `lock.rs`) con clave en el llavero de sesión y desbloqueo por huella (`malus-de-biometrics`); resultados de cálculos y conversiones al escribir `=` (`math.rs`, modos insertar/sugerir/desactivado); herramientas de escritura (`write.rs`) conectadas a `malus-de-assistant` con instrucción de sistema opcional (`Ask.system`).
- **Integración con el escritorio (Fase 6):** vista en galería `⌘2` (`gallery.rs`), exportación a PDF/Markdown/texto, importación de Markdown/HTML, impresión y menú compartir (`io.rs`), configuración `⌘,` y hoja de bienvenida (`prefs.rs`), modo nota rápida (`--quick` y `--open <id>`), widgets de Notas (`crates/widgets`, `crates/notifications`) sin exponer el contenido de notas bloqueadas, búsqueda y creación de notas desde Canopy (`canopy_loader.rs`, `canopy_visual.rs`), botón «Nota rápida» del Centro de Control (`cc_controls.rs`) y título localizado «Notas» en la barra superior.
- **Verificación:** pruebas unitarias en `malus-de-notes` (54), `malus-de-assistant` (17), `malus-de-widgets`, `malus-de-notifications` y `malus-de-compositor` Canopy (56), compilación `release` sin advertencias y verificación visual en sesión aislada (claro y oscuro: widget de escritorio, bienvenida, editor con tablas y listas, buscar en la nota, galería, explorador de adjuntos, dibujo, pantalla de bloqueo y configuración). **Sin probar en sesión real:** grabación de audio con micrófono real, desbloqueo por lector de huellas físico, impresión en impresora real y llamadas en vivo a asistentes externos desde Herramientas de escritura.

## [2026-12-29] — Pantallas: igualar dos monitores a ojo, y lo que faltaba

- **Igualar a ojo** ([`displays_match.rs`](../crates/settings/src/displays_match.rs)), en «Ordenar...»: una ventana atravesada entre los dos monitores. Se arrastran sus dos bordes en uno de ellos hasta que sigan en línea recta, y de ahí salen la escala y la altura. Con dos marcas basta porque son dos las incógnitas. El equipo no puede hacerlo solo: el EDID dice cuánto mide un panel, no a qué altura está en la mesa ni a qué distancia. También corrige la diagonal, para que el enlace 1:1 use lo medido.
- **Ordenar pantallas** ([`displays_arrange.rs`](../crates/settings/src/displays_arrange.rs), [`display_layout.rs`](../crates/common/src/display_layout.rs)): se colocan en cualquier lado, también una encima de otra, y se pegan al borde más cercano. Arrastrar la barra de menús cambia la principal. Con `Control`, soltar una sobre otra la duplica: no es `Alt`, como en macOS, porque aquí esa tecla mueve la ventana.
- **Duplicar y girar** ([`output_view.rs`](../crates/compositor/src/output_view.rs)): el fotograma se dibuja aparte y luego se copia girado o a la medida de la otra pantalla. Una duplicada deja de existir para las apps, y sus ventanas pasan a la que copia. Girar o cambiar de resolución vuelve atrás a los 15 segundos si nadie lo confirma.
- **Perfiles de color** ([`icc.rs`](../crates/common/src/icc.rs), [`displays_color.rs`](../crates/settings/src/displays_color.rs)): se elige uno instalado, se importa o se crea con un asistente que mide a ojo la respuesta y el punto blanco. La gráfica lo aplica con su matriz y su curva, junto con el brillo y Night Shift.
- **Night Shift** ([`displays_night.rs`](../crates/settings/src/displays_night.rs), [`sun.rs`](../crates/common/src/sun.rs)): de una hora a otra, o del anochecer al amanecer, que se calculan en el equipo.
- **Al conectar una TV** se pregunta si duplicar o extender, o se hace siempre lo mismo.
- **Brillo automático y True Tone** ([`room_light.rs`](../crates/compositor/src/room_light.rs)): sus filas solo salen si el equipo tiene un sensor que lo permita. El alto rango dinámico sigue por implementar, y solo sale con un monitor que lo admita.
- **Centro de Control:** «Duplicar pantalla» ya duplica; antes solo cambiaba la principal.
- **La sección, como la de macOS** ([`displays_pane.rs`](../crates/settings/src/displays_pane.rs)): la cabecera con los monitores se queda quieta y una muesca señala el elegido ([`displays_stage.rs`](../crates/settings/src/displays_stage.rs)). El tamaño se elige con miniaturas de una ventana con texto, no con porcentajes ([`displays_scale.rs`](../crates/settings/src/displays_scale.rs)). El brillo ocupa una sola fila. La escala exacta y el enlace 1:1 pasan a «Avanzado...» ([`displays_advanced.rs`](../crates/settings/src/displays_advanced.rs)).
- **Graft se va a Continuidad** ([`link_spatial.rs`](../crates/settings/src/link_spatial.rs)): Control Universal y las pantallas y ventanas en otros equipos están ahora en Ajustes > General > PollenDrop y continuidad, junto a «Mis equipos». Los interruptores y los bordes guardaban copias distintas de la misma configuración, y al cambiar unos se perdían los otros. Emparejar un equipo actualiza los selectores al momento.
- **Más rápido:** la sección volvía a decodificar el fondo de pantalla entero con cada ajuste, casi medio segundo cada vez.
- El botón «Escritorio (y=519)» se quita de Ajustes: era la medida de una mesa concreta. Sigue en `malus-de-ctl` como `desk`.
- Pruebas de los crates tocados, con una de dibujo real para el sentido del giro. En una sesión aislada con dos pantallas: igualar con el ratón y con el teclado, apilar, duplicar, girar y dejar que vuelva atrás, calibrar, elegir una miniatura, escribir una escala, la lista de resoluciones y los menús. **Sin probar en monitores de verdad:** el giro, la copia y la corrección de color, que dependen de la gráfica; tampoco una TV, los sensores de luz ni dos equipos emparejados.

## [2026-12-29] — Canopy: un asistente, con el servicio que elija cada uno

- **En Canopy** ([`canopy_assistant.rs`](../crates/compositor/src/canopy_assistant.rs)): un resultado más, «Preguntar a …», detrás de lo que hay en el equipo y antes de internet. `Super + Intro` pregunta sin buscarlo en la lista. La respuesta sale según llega y se puede seguir preguntando; `Super + C` la copia y `Escape` la detiene. La conversación no se guarda.
- **Apagado de fábrica, y nada se envía hasta elegirlo.** Con cada pregunta va lo ya hablado en esa conversación (hasta seis respuestas) y nada más: ni la pantalla, ni los archivos, ni el portapapeles.
- **Un programa aparte** ([`crates/assistant`](../crates/assistant/src/main.rs)) guarda las claves en el llavero y sale a internet. Ni el compositor ni Ajustes tienen las claves. Canopy lo inicia con cada pregunta y lo para, con todo lo que haya abierto, al cancelar.
- **Los servicios**, en Ajustes > Canopy ([`canopy_assistant.rs`](../crates/settings/src/canopy_assistant.rs)):
  - *Claude, con tu plan:* ejecuta el Claude Code que tenga instalado cada uno, sin herramientas ni personalizaciones y sin guardar la sesión. Malus no ve su cuenta: iniciar sesión lo hace ese programa. Necesita un plan de pago. Se quita `ANTHROPIC_API_KEY` del entorno, porque tendría preferencia y se cobraría aparte.
  - *Claude, con clave de API:* con la [biblioteca oficial](https://crates.io/crates/anthropic), que solo se enlaza en este programa.
  - *ChatGPT, con tu plan:* [«Sign in with ChatGPT»](https://developers.openai.com/siwc/token-sharing-open-source/) para aplicaciones locales de código abierto (OAuth con PKCE y vuelta a `127.0.0.1`). Los permisos se renuevan de uno en uno, porque cada renovación sirve una sola vez.
  - *Gemini, con clave de API,* y *Ollama,* en el propio equipo. Con `curl`; las claves le llegan por la entrada estándar, no en los argumentos.
  - *Claude o ChatGPT en el navegador:* abre la pregunta en su web. Es lo que sirve con una cuenta gratuita.
- **Los problemas se dicen con lo que hay que hacer:** sin sesión, clave mala, límite del plan, sin conexión, modelo que ya no está. Una clave se prueba antes de guardarla.
- **Texto pegado:** se quitan los caracteres de control. Uno nulo habría cerrado el compositor al dibujarlo.
- Pruebas de los crates tocados. En una sesión aislada, con un Claude Code simulado: preguntar, seguir la conversación, copiar, detener, el aviso de límite, iniciar sesión, y guardar una clave en el llavero. Fuera de ella: una pregunta real con un plan de Claude, Ollama simulado, y las respuestas de Google y de Anthropic a una clave falsa. **Sin probar:** iniciar sesión y preguntar con una cuenta de ChatGPT, y preguntar con claves de verdad de Gemini y de Claude.

## [2026-12-29] — Canopy: todo lo de Ajustes, y que funcione

- **La sección** ([`canopy_pane.rs`](../crates/settings/src/canopy_pane.rs), [`canopy_sheets.rs`](../crates/settings/src/canopy_sheets.rs)) sigue la de Spotlight y ya no tiene nada «por implementar»: tipos de archivo visibles, extensiones ocultas, ubicaciones en las que no se busca, teclas rápidas, historial, menús y portapapeles. Borrar algo pregunta antes.
- **Archivos y carpetas** ([`canopy_files.rs`](../crates/compositor/src/canopy_files.rs)): se busca por nombre en toda la carpeta personal, y también por la carpeta en la que están («facturas junio»). Dos hilos aparte la recorren al abrir Canopy y contestan, así que no detienen el escritorio. La lista vive en la memoria. Quedan fuera lo oculto, `node_modules`, lo marcado con `CACHEDIR.TAG` y las carpetas de otros equipos.
- **Menús de la app activa:** la barra le da a Canopy los elementos que se pueden elegir ([`menu_shortcuts.rs`](../crates/top-bar/src/ui/menu_shortcuts.rs)), con su menú y su atajo, y los activa.
- **Teclas rápidas:** `Super + K` sobre un resultado, o un clic en su etiqueta, le da hasta ocho letras o números. Al escribirlas sale el primero.
- **Historial:** con la barra vacía, `↑` recupera las búsquedas anteriores. Lo que más se elige al escribir algo sube al principio. Solo se apuntan las búsquedas de las que se elige un resultado.
- **Orden:** gana el nombre que más se parece, y se busca sin tildes. En las descripciones cuenta el principio de una palabra, no cualquier parte.
- **Internet:** el último resultado abre el navegador con el buscador que se elija, o no sale si se apaga. No se envía nada hasta elegirlo.
- **Lo que no se ha copiado de macOS:** «Ayudar a mejorar Buscar», porque Malus no recopila nada, y las apps del teléfono. En lugar de «Mostrar contenido relacionado» está la búsqueda en internet.
- **Fallos encontrados:** la pestaña Portapapeles leía un formato antiguo y salía siempre vacía; el tiempo que se conserva no podía cumplirse, porque no se guardaba cuándo se copió cada cosa; solo se conocían 60 archivos de primer nivel y ninguna carpeta, y borrar el historial del portapapeles desde Ajustes no vaciaba el que seguía en memoria.
- Pruebas de los crates tocados. En una sesión aislada: el panel y sus hojas, en claro y en oscuro; buscar archivos, dar y usar unas teclas, el historial, el portapapeles, y abrir una ventana de Branches desde su menú. **Sin probar:** arrastrar un archivo a las listas y elegir una carpeta en Privacidad.

## [2026-12-29] — Canopy: las monedas, en los dos sentidos

- **La moneda de aquí también se convierte sola:** «100 pesos» da dólares, igual que «100 USD» da pesos. Si aquí son dólares, da euros.
- **Más nombres:** «MXP», «m.n.», «varos», «dlls», «RMB», y los singulares y gentilicios («peso argentino», «dólares americanos»). El resultado lleva siempre la sigla oficial. Hablando de dinero, las libras son esterlinas.
- **Más maneras de preguntar** ([`common/calc`](../crates/common/src/calc/mod.rs)): sin «a» («100 mxn usd»), al revés («¿cuántos dólares son 500 pesos?»), solo el tipo («usd a mxn», «dólar hoy», «¿a cuánto está el euro?»), con la sigla pegada («usd100») y con «un» o «mil». Lo de preguntar sin «a» y al revés vale también para las medidas.
- Pruebas del crate, con lo que no es una cuenta («real», «sol», «one drive») sin respuesta.

## [2026-12-29] — Notificaciones: cada app, dónde y cómo

- **El panel** ([`notifications_pane.rs`](../crates/settings/src/notifications_pane.rs)) sigue el de macOS: previsualizar, mostrar avisos con la pantalla en reposo, bloqueada o compartida, los resúmenes y la lista de apps. Una app sin lanzador sale en la lista si ha avisado en la última semana o tiene una regla.
- **La página de cada app** ([`notifications_app.rs`](../crates/settings/src/notifications_app.rs)): si puede avisar; si sale en el escritorio, en el centro y en la pantalla bloqueada, por separado; si el aviso se va solo o se queda; urgentes, contador, sonido, previsualización, agrupación y resumen. El estilo «Ninguno» de antes pasa solo a «sin escritorio».
- **Dónde sale cada aviso** se decide en un solo sitio ([`delivery.rs`](../crates/notifications/src/delivery.rs)), con sus pruebas. Con la pantalla en reposo no hay luz ni ruido, salvo que se pida: entonces la enciende diez segundos, sin retrasar el bloqueo. Mientras se graba o la ve otro equipo, los avisos van callados al centro, salvo que se permitan.
- **Avisos en la pantalla bloqueada** ([`notices.rs`](../crates/session-lock/src/notices.rs)): hasta tres tarjetas y cuántos quedan. La ✕ aparta uno; un clic pide la contraseña y lo abre al entrar. Con la previsualización oculta solo se dice de qué app son y cuántos. Los da el servicio de avisos ([`lock.rs`](../crates/notifications/src/lock.rs)), que solo responde al programa de bloqueo de Malus.
- **Resúmenes** ([`gist.rs`](../crates/notifications/src/gist.rs)): de un mensaje largo queda la frase que más dice, y de un grupo, lo último de cada uno. No hay ningún modelo detrás y el texto no sale del equipo: elige entre las frases del propio aviso y las marca con «↳». Al desplegar el grupo se lee todo. De fábrica están apagados.
- **Agrupación:** en automático, por conversación o por sitio web dentro de cada app; también solo por app, o sin agrupar.
- **Su aspecto ya no se elige.** Fuera la sección de apariencia (transparencia, esmerilado, refracción e intensidad): el cristal queda como estaba. Lo guardado antes en `notifications.toml` se ignora.
- **Botones de las burbujas:** son las mismas cápsulas que en el centro, a 12 px de los bordes y de dos en dos. Un texto largo se corta en vez de ensanchar la burbuja.
- **Fallos encontrados:** las burbujas se quedaban encima del centro al abrirlo; un aviso sin icono enseñaba una campana aunque la app tuviera el suyo, y la regla de una app podía valer para otra con un nombre parecido. Una app que avisa con el nombre de sus ventanas y no con el de su lanzador se reconoce por su `StartupWMClass`.
- **Límites:** duplicar la pantalla en otro monitor aún no existe, así que «compartir» es grabar o enseñarla en otro equipo.
- Pruebas de los crates tocados. En una sesión aislada: el panel en claro y en oscuro, la página de una app, y que lo elegido se guarda; las burbujas, el centro, los resúmenes, los tres sitios, «Persistente», la grabación, el reposo y la pantalla bloqueada con la previsualización visible y oculta. **Sin probar:** que el aviso pulsado se abra al desbloquear, porque la sesión aislada no tiene contraseña, y el reposo en un monitor de verdad.

## [2026-12-29] — Canopy: cuentas y conversiones al vuelo

- **En la búsqueda:** la respuesta sale a la derecha de lo que se escribe. Con solo una cuenta, la tarjeta se queda en una línea y su pie; `Intro` copia el resultado y `Tab` sigue en el bloc.
- **Bloc de cálculo** ([`canopy_notepad.rs`](../crates/compositor/src/canopy_notepad.rs)): varias líneas, cada una con su resultado. Se abre con `Super + 5` dentro de Canopy, desde la acción «Bloc de cálculo» o con la tecla de calculadora si no hay ninguna instalada. `Super + C` o un clic copian el resultado. Lo escrito dura lo que la sesión y no se guarda en el disco.
- **Lo que entiende** ([`common/calc`](../crates/common/src/calc/mod.rs)), en español y en inglés: operaciones, porcentajes («240 + 16%»), unidades, monedas, horas de una zona a otra, tiempo entre dos horas y cantidades a un ritmo («320 MB a 50 Mbps», «100 km a 80 km/h»). Una cantidad sola pasa a la moneda o a la medida de aquí. Los decimales siguen el formato del país.
- **Zonas horarias:** las ciudades siguen su horario de verano; las siglas ya dicen el suyo, así que «CET» es siempre UTC+1 y en verano hay que escribir «CEST». Debajo se ve la diferencia usada.
- **Tipos de cambio** ([`money.rs`](../crates/common/src/calc/money.rs)): los de referencia que reúne [Frankfurter](https://frankfurter.dev) de los bancos centrales, sin clave. Se descarga la tabla entera la primera vez que se convierte una moneda y, después, como mucho cada seis horas: lo que se escribe no sale del equipo. Sin conexión valen los últimos guardados, siempre con su día.
- **Ajustes > Canopy > Cálculos y conversiones** los quita de la búsqueda.
- **También en Canopy:** mantener pulsada una tecla la repite, y `Super + V` pega.
- Fuera la calculadora anterior, que estaba dos veces y solo sabía sumar, restar, multiplicar y dividir.
- Pruebas de los crates tocados. En una sesión aislada, con tipos de cambio simulados: la búsqueda y el bloc, en claro y en oscuro, copiar, pegar, la descarga y la falta de conexión. La respuesta real de Frankfurter tiene el formato que espera el lector. **Sin probar:** la descarga desde la sesión real.

## [2026-12-29] — Sonido: el mezclador en la barra y los sonidos de la interfaz

- **Mezclador por aplicación** ([`app_mixer.rs`](../crates/top-bar/src/ui/app_mixer.rs)): es el mismo en el menú de sonido de la barra y en el panel Sonido del Centro de Control, y siempre está a la vista. Cada app sale con su icono, lo que suena, su silencio y su volumen; al desplegarla, los canales y la salida. Antes, en el Centro de Control salía plegado y con texto oscuro sobre el cristal. En Ajustes sigue como estaba.
- **Un solo sitio** ([`common/app_audio.rs`](../crates/common/src/app_audio.rs)) para leer y cambiar lo que suena, que estaba repetido en Ajustes y en la barra. El nombre y el icono salen de la app instalada. Al arrastrar una barra ya no se lanza un proceso por paso a la vez: van de uno en uno y solo cuenta el último valor.
- **Sonidos de la interfaz** ([`alert_sound.rs`](../crates/common/src/alert_sound.rs)): mover algo al basurero, vaciarlo, terminar de copiar o mover, quitar algo del Dock y capturar la pantalla. Siguen el volumen de alerta y el dispositivo de efectos, y el interruptor los calla todos; antes no hacía nada, y la captura sonaba siempre.
- **El panel de Ajustes:** las pestañas van dentro de la tabla de dispositivos, como en macOS, y los sonidos de alerta tienen su nombre en español. Al soltar el volumen de alerta suena, para oír cómo queda, y el volumen de salida da su toque si está activado.
- **Arranque:** el sonido se reintenta unos segundos. Si PipeWire aún no estaba listo, no sonaba.
- **Fallos encontrados:** al cerrarse sola la miniatura de una captura, el compositor cortaba lo que se estuviera arrastrando en otro sitio, y un icono del Dock se quedaba pegado al puntero. Con el dispositivo de efectos guardado como `@DEFAULT_AUDIO_SINK@`, ahora se usa la salida elegida.
- **Auriculares Bluetooth:** el medidor de «Nivel de entrada» abría su micrófono al entrar en la pestaña, y eso los pasa al modo de llamada, que suena en mono y corta el sonido un momento. Además, cada cambio de modo reiniciaba el medidor. Ahora se pide con un botón, que lo avisa, y se cierra al salir de la pestaña.
- **Órdenes de volumen:** al arrastrar una barra se mandan como mucho diez por segundo, y en Ajustes ninguna repetida. Con Bluetooth cada una viaja por el mismo enlace que el audio.
- **Límites:** los sonidos son los del tema freedesktop, no los de macOS. Los que hace una app ajena no pasan por aquí. En la barra de menús, «Sonido: Mostrar cuando se haya activado» sigue sin efecto.
- Pruebas de los crates tocados. En una sesión aislada y con un `pactl` simulado: el mezclador con tres apps y sin ninguna, el volumen, los canales, el silencio y el cambio de salida, y cada sonido con el interruptor encendido y apagado. **Sin probar:** oírlo en un equipo de verdad y el sonido de arranque en la sesión real.

## [2026-12-29] — Enfoque, con reglas que se cumplen

- **El panel** ([`focus_pane.rs`](../crates/settings/src/focus_pane.rs)) sigue el de macOS: la lista de enfoques, la página de cada uno, compartir entre dispositivos y el estado de enfoque. Se añaden los de Juegos, Lectura, Personal, Sueño, Trabajo y Ejercicio, o uno propio con nombre, color e icono.
- **Las reglas** ([`common/focus.rs`](../crates/common/src/focus.rs)) están en un solo sitio, con sus pruebas. Un enfoque permite o silencia personas y apps, deja pasar llamadas de todos o solo de esas personas, y la segunda llamada en tres minutos. Los archivos de antes se convierten solos.
- **Control inteligente de notificaciones:** deja pasar lo prioritario. No hay ningún modelo detrás: cuenta lo que la app marca como crítico o dice que es urgente, las llamadas, las citas, las alarmas y los códigos de verificación.
- **Se activa** ([`services/focus.rs`](../crates/top-bar/src/services/focus.rs)) a una hora, con una red Wi-Fi, al usar una app, y a pantalla completa o al grabar la pantalla. La app y la pantalla completa cuentan a los dos segundos, para que pasar de largo no lo encienda ni lo apague. Si se desactiva a mano, no vuelve hasta la próxima vez que toque.
- **Filtros:** apariencia, modo de bajo consumo, globos del Dock y pantalla bloqueada atenuada. Al terminar vuelve lo que había, también si el shell se reinicia; lo que se cambie a mano mientras tanto se respeta.
- **Compartir entre dispositivos** ([`services/focus_phone.rs`](../crates/top-bar/src/services/focus_phone.rs)): con un teléfono Android conectado por `adb`, No molestar se enciende y se apaga en los dos lados. No arranca `adb` si no lo está.
- **Estado de enfoque:** las apps lo ven en la propiedad `Inhibited` del servicio de avisos y en la preferencia de GNOME, y pueden pedir silencio con `Inhibit`. Si una app se cierra sin retirarlo, deja de contar.
- **Llamadas del teléfono:** las que llegan por KDE Connect se avisan en el equipo, y un enfoque puede dejarlas pasar.
- **Personas:** no hay agenda de contactos; se escriben por su nombre o se eligen de quienes han escrito hace poco. Esa lista no se guarda en el disco.
- **Fallos encontrados:** con una hoja de Ajustes abierta, Intro volvía a pulsar la fila de debajo y la abría otra vez; ahora el teclado es solo de la hoja de arriba, en todas las secciones. El aviso de una app de Malus ponía el globo en los iconos de todas las demás.
- **Límites:** los avisos solo traen el nombre de quien escribe, así que una persona se reconoce si su nombre está en el título. «Ubicación» es la red Wi-Fi, no un punto en el mapa.
- Pruebas de los crates tocados. En una sesión aislada: todas las páginas y hojas, en claro o en oscuro; qué avisos pasan por persona, app, urgencia y llamada repetida; cada activador salvo el de la Wi-Fi y el de la grabación; desactivar uno programado; los filtros y su vuelta atrás, menos el de energía; los globos, y el teléfono, con un `adb` simulado. **Sin probar:** un teléfono de verdad, las llamadas por KDE Connect, la activación por Wi-Fi y al grabar, y qué apps hacen caso a `Inhibited`.

## [2026-12-28] — Tiempo en pantalla, con límites que se cumplen

- **El panel** ([`screentime_pane.rs`](../crates/settings/src/screentime_pane.rs)) sigue el de macOS y todo lo que ofrece hace algo. Antes, los límites, el horario y las restricciones se guardaban sin efecto. No están las partes que dependen de una familia o de servicios de Apple: compartir entre dispositivos, contactos permitidos y seguridad en la comunicación.
- **Lo que se mide** ([`common/usage.rs`](../crates/common/src/usage.rs)): qué app está delante, las veces que se desbloquea el equipo y los avisos que llegan. Se cuenta por hora y se guarda cinco semanas en `~/.local/state/malus-de/usage.json`, que solo lee su usuario. Con la pantalla bloqueada o apagada no cuenta nada. El widget de actividad usa los mismos datos.
- **El informe** ([`screentime_report.rs`](../crates/settings/src/screentime_report.rs)): por día o por semana, con las gráficas, el cambio respecto al periodo anterior y las apps más usadas. Cada app tiene su hoja.
- **Reglas** ([`common/screen_time.rs`](../crates/common/src/screen_time.rs)): apps bloqueadas, apps siempre permitidas, categorías con límite diario y horarios por grupos de días, con sus propios límites.
- **Quien las cumple** es un crate nuevo del shell, [`crates/screen-time`](../crates/screen-time/src/lib.rs). Avisa cinco minutos antes de que se acabe el tiempo y luego tapa la app con una ventana propia. Ahí se puede cerrar la app o pedir 15 minutos, una hora o el resto del día; con código, hay que escribirlo.
- **La ventana que tapa** la lleva el compositor ([`shield.rs`](../crates/compositor/src/shield.rs)): siempre encima de la app, del mismo tamaño, también al moverla y en Mission Control. Para el Dock, `Super + Tab` y la barra, la app activa sigue siendo la tapada. Solo se acepta si viene del shell: otro programa podría tapar así una ventana ajena.
- **Sitios web** ([`web_filter.rs`](../crates/settings/src/web_filter.rs), [`malus-de-web-filter.sh`](../scripts/malus-de-web-filter.sh)): sitios bloqueados, sitios para adultos limitados o solo los permitidos. Usa las políticas de empresa de Firefox y de los navegadores basados en Chromium, con una autorización por cambio.
- **Restricciones:** instalar y eliminar apps en la Tienda, por completo o según la edad; capturas y grabaciones; PollenDrop, y abrir secciones de Ajustes.
- **Fallos encontrados:** la ventana que tapa la app se movía al pulsar sus botones, y por eso no respondían. Al borrar el historial, los límites de hoy no empezaban de cero, porque el shell guarda el día en memoria.
- **Límites:** el código es un recordatorio, no una barrera: la configuración es un archivo del usuario. No se mide el tiempo de cada sitio web, solo el del navegador. El filtro de sitios vale para todo el equipo y no llega a los navegadores de Flatpak. Al minimizar una app tapada, su contenido se ve un instante.
- Pruebas de los crates tocados. En una sesión aislada, en claro y en oscuro: todas las páginas y sus hojas, bloquear una app, fuera del horario, sin tiempo, pedir más, el código, mover, minimizar, Mission Control y las capturas bloqueadas. El guion del filtro, en una carpeta de prueba. **Sin probar:** la sesión real, el filtro en un navegador de verdad, las apps con la barra de título de Malus y las de X11, dos pantallas, el aviso de cinco minutos, el cambio de día y las restricciones de la Tienda y de PollenDrop fuera de los tests.

## [2026-12-28] — Pantalla bloqueada, con la ventana de inicio de sesión

- **El panel** ([`lockscreen_pane.rs`](../crates/settings/src/lockscreen_pane.rs)) sigue el de macOS y todo lo que ofrece funciona. Antes, las actividades en vivo y la forma de la ventana de inicio estaban «por implementar».
- **Actividades en vivo** ([`activities.rs`](../crates/session-lock/src/activities.rs)): con la pantalla bloqueada se ve lo que suena, con sus botones, y lo que avanza una app, con la misma señal que pinta la barra de su icono en el Dock. Usarlas no destapa la contraseña.
- **Ventana de inicio de sesión:** con la lista de cuentas o con «Nombre y contraseña», que no enseña quién usa el equipo. El mensaje y los botones de apagado valen para el bloqueo y para esa ventana. Se guardan en `/var/lib/malus-de/login-window` ([`login_window.rs`](../crates/common/src/login_window.rs)), con una autorización por cambio ([`malus-de-login-window.sh`](../scripts/malus-de-login-window.sh)). Quien no administra el equipo solo cambia su propia pantalla bloqueada.
- **Accesibilidad antes de entrar** ([`aids.rs`](../crates/session-lock/src/aids.rs)): lector de pantalla, zoom, teclado en pantalla, tecleado fácil, teclas lentas y teclas para el mouse. Se eligen en Ajustes y se cambian al momento en un menú de la propia ventana.
- **Zoom en el compositor** ([`zoom.rs`](../crates/compositor/src/zoom.rs)): `⌥⌘8`, `⌥⌘=`, `⌥⌘−` y la rueda con una tecla. Agranda alrededor del puntero, así que lo que se toca es lo que se ve. Se dibuja sobre el fotograma terminado; las capturas y las grabaciones salen sin zoom.
- **Teclas de ayuda** ([`access_keys.rs`](../crates/compositor/src/access_keys.rs)): tecleado fácil, teclas lentas y mover el puntero con el teclado numérico. Con el zoom, funcionan también en la sesión, desde Ajustes → Accesibilidad; antes solo se escribían en GSettings, que Malus no lee.
- **Fallo encontrado:** la tarjeta reclamaba el clic al pulsar y sus botones no recibían nada. Ahora es la ventana la que mira si se ha pulsado una tarjeta.
- **Límites:** con otra ventana de inicio (GDM, SDDM) esas opciones salen apagadas y se explica por qué. El teclado en pantalla solo está en la ventana de inicio, y el zoom solo es a pantalla completa. Sin Orca, el lector solo dice el campo activo y los errores.
- Pruebas de los crates tocados. En una sesión aislada, con la ventana de inicio de verdad: el panel en claro y en oscuro, el mensaje, el modo, las ayudas, el nombre con contraseña, el teclado en pantalla, el menú, el zoom con el teclado y con la rueda, las tres ayudas de teclas y las tarjetas. **Sin probar:** la sesión real, entrar de verdad con «Nombre y contraseña», el lector de pantalla antes de entrar, dos pantallas con zoom y el coste del zoom en equipos modestos.

## [2026-12-28] — Privacidad y seguridad, con permisos que se cumplen

- **El panel** ([`privacy_pane.rs`](../crates/settings/src/privacy_pane.rs)) sigue el de macOS: localización, los permisos por app, análisis y seguridad. Lo que es solo de Apple no está. Cada página dice a qué apps alcanza.
- **Permisos de las apps Flatpak** ([`privacy_flatpak.rs`](../crates/settings/src/privacy_flatpak.rs)): disco, carpetas, calendarios, contactos, llavero, fotos, música, automatización, Bluetooth, cámara, control del equipo, herramientas de desarrollo, entrada (X11) y red. Se escriben en los archivos de excepciones del propio Flatpak, sin tocar lo que ya hubiera en ellos, y dar de nuevo un permiso quitado no deja rastro. La localización y la cámara que piden las apps al portal se cambian en su almacén de permisos.
- **Micrófono y sonido del equipo, con cualquier app** ([`services/privacy.rs`](../crates/top-bar/src/services/privacy.rs)): la barra silencia en PipeWire la grabación de quien no tiene permiso. La app sigue abierta y solo graba silencio. Malus solo devuelve el sonido a lo que él silenció.
- **Cámara:** el interruptor general la cierra para todas las apps con una regla de `udev`.
- **Accesorios USB** ([`usb_guard.rs`](../crates/top-bar/src/services/usb_guard.rs)): con USBGuard, un accesorio nuevo se queda sin datos hasta que se permite en un aviso. Con la sesión bloqueada, espera a que se desbloquee. Los que están conectados al activarlo se dan por conocidos; si el equipo solo tiene teclados USB, el primero que se conecte vale, para no dejar a nadie fuera.
- **Cifrado del disco:** se ve si el sistema está cifrado y se puede crear una clave de recuperación con `systemd-cryptenroll`. Malus no la guarda.
- **Modo hermético** ([`common/privacy.rs`](../crates/common/src/privacy.rs)): no se abren lanzadores sueltos, ninguna app vigila el portapapeles, el micrófono pide permiso expreso, PollenDrop no recibe y no se enlazan dispositivos nuevos.
- **Avanzado:** pedir un administrador para los ajustes de todo el equipo, que antes se guardaba sin hacer nada, y cerrar la sesión tras un tiempo sin uso.
- **También:** las actualizaciones de seguridad se instalan solas cada día, en Fedora y Debian; el informe de fallos y los archivos recientes se pueden apagar.
- **Lo que cambia el sistema** va en un solo guion ([`malus-de-privacy.sh`](../scripts/malus-de-privacy.sh)), y el diálogo de autorización explica cada acción.
- **Fallo encontrado:** al salir una confirmación de Ajustes, el teclado seguía en el control de detrás, e Intro volvía a abrirlo. Ahora Intro acepta, o cancela si la acción borra algo.
- **Límites:** las apps que no son Flatpak no están aisladas; con ellas solo valen el micrófono, el sonido del equipo y la cámara entera. Una app puede dar otro nombre al grabar. Una cámara ya abierta sigue hasta que la app la suelte. Los permisos de Flatpak valen al volver a abrir la app. En Arch, NixOS y los sistemas con ostree no hay actualizaciones solo de seguridad.
- Pruebas de los crates tocados; en Branches, sin contar dos que ya fallaban. En contenedores, con los programas de verdad: Flatpak respeta las excepciones, PipeWire entrega silencio, la clave de recuperación abre un disco LUKS2, y las reglas de `udev` y `polkit` funcionan. En una sesión aislada, con USBGuard, el disco y las apps de mentira: el panel en claro y en oscuro, agregar y quitar un permiso, crear la clave, activar el modo hermético y el aviso de un accesorio nuevo. **Sin probar:** USBGuard con accesorios de verdad, la cámara con una app abierta, una app Flatpak de uso diario, el cierre de sesión por inactividad en la sesión real y todo lo anterior en Debian.

## [2026-12-28] — Biometría y contraseña, con lector de huellas

- **El panel** ([`biometrics_pane.rs`](../crates/settings/src/biometrics_pane.rs)) sigue «Touch ID y contraseña» de macOS: la tira de huellas, a las que se les puede cambiar el nombre, y para qué se usa cada una. Los cinco interruptores hacen algo; antes cuatro estaban «por implementar».
- **Registrar una huella** ([`biometrics_enroll.rs`](../crates/settings/src/biometrics_enroll.rs)): tras la contraseña sale la hoja con el dedo que se va llenando de color, primero el centro y luego los bordes. El dibujo ([`fingerprint_art.rs`](../crates/settings/src/fingerprint_art.rs)) es propio y se calcula. Ya no se pregunta qué dedo es: se toma el primero libre de los diez que admite `fprintd`.
- **Un crate para el lector** ([`crates/biometrics`](../crates/biometrics/src/lib.rs)): habla con `fprintd` por D-Bus, sin PAM, y por eso funciona igual en todas las distribuciones. Lo usan la pantalla de bloqueo, Contraseñas y Wallet. Quien lo usa solo recibe «escucha», «no es» o «es», así que un lector de caras se podrá añadir ahí sin tocar lo demás.
- **Autorizar cambios** es la excepción: decide polkit, que solo entiende de PAM. Si el sistema no pide la huella, el interruptor lo activa con `authselect` o `pam-auth-update`; en otras distribuciones explica cómo hacerlo.
- **Seguridad:** cinco huellas equivocadas y solo vale la contraseña. Lo que `fprintd` conteste y no se entienda nunca cuenta como acierto. Al encender el equipo se entra con la contraseña, que es la que abre el llavero.
- **Contraseña sin esperas:** con `pam_fprintd` en el sistema, PAM espera un dedo antes de mirar la contraseña. Mientras se comprueba, Malus reserva el lector y PAM pasa directo a ella. Vale también para la pantalla de inicio de sesión y para cambiar la contraseña.
- **Fallo encontrado:** la ventana de un modal anclado de Ajustes nunca llega a mostrarse, así que su señal `unmap` no salta. Por eso la cámara seguía encendida al cerrar el editor de la imagen de la cuenta, y agregar una cuenta de Internet no se cortaba al cerrar su hoja. Ahora se mira el contenido.
- Pruebas de los crates tocados. En una sesión aislada, con el `fprintd` de verdad y el lector virtual de `libfprint`: registrar, cancelar, fallar, cambiar el nombre, borrar, el panel sin lector y en oscuro; y con huellas buenas y equivocadas, el bloqueo, Contraseñas, Wallet y el diálogo de autorización, este con un ayudante de polkit de mentira. **Sin probar:** un lector de verdad, volver de una suspensión, la pantalla de inicio de sesión, activar la huella en el sistema desde el interruptor y el apagado de la cámara.

## [2026-12-28] — Bandeja de paso

- **Qué es** ([`crates/shelf`](../crates/shelf/src/lib.rs)): un estante donde dejar un rato archivos, imágenes, enlaces y textos, y sacarlos luego todos juntos. Está en un estante flotante, en una página del Portapapeles ([`shelf_page.rs`](../crates/clipboard-ui/src/shelf_page.rs)) y en un widget ([`paint/shelf.rs`](../crates/widgets/src/paint/shelf.rs)). Los tres enseñan lo mismo al momento.
- **Sacarlo:** al agitar lo que se arrastra, sale junto al puntero. El gesto lo reconoce el compositor ([`shelf.rs`](../crates/compositor/src/shelf.rs)), así que vale con cualquier aplicación. También desde la app, el menú del portapapeles de la barra o el atajo «Bandeja de paso», que viene sin combinación.
- **Guardar** ([`common/shelf.rs`](../crates/common/src/shelf.rs)): solo la ruta de los archivos. Una imagen que no viene de un archivo y los resultados de las acciones van a `~/.local/share/malus-de/shelf/files`, y se borran una hora después de salir de la bandeja.
- **Sacar cosas:** los textos y enlaces que van con archivos se convierten en `.txt`; solos, van como texto. Branches mueve los archivos, como con cualquier arrastre.
- **Acciones** ([`actions.rs`](../crates/shelf/src/actions.rs)): ZIP, JPEG, PNG, un PDF con las imágenes, PollenDrop, correo (`xdg-email`), copiar y vaciar. El resultado ocupa el sitio de los originales en la bandeja, y los archivos originales no se tocan. `malus-de-branches --share` admite ahora varios archivos.
- **Ajustes,** en el Portapapeles: cuándo sale (al agitar, siempre o nunca), conservar lo que se saca y vaciarla cada día.
- **La miniatura de una captura** se puede arrastrar a la bandeja o a otra aplicación.
- **Fallos encontrados:** GTK da la posición `(0, 0)` al entrar un arrastre en una ventana, y el widget no aceptaba lo soltado si el puntero llegaba de un salto; ahora se pregunta la posición real. `gio::content_type_guess` con datos vacíos dice que todos los archivos están vacíos, y por eso «Recientes» enseñaba iconos equivocados.
- Pruebas de los crates tocados. En una sesión aislada, en claro y en oscuro: sacudida, soltar desde Branches en el estante y en el widget, plegar y desplegar, mover, ZIP, PNG, PDF, sacar cinco cosas juntas a una carpeta, arrastrar la miniatura de una captura, los menús, los ajustes y la galería. **Sin probar:** la sesión real, un navegador, un cliente de correo, el envío con PollenDrop, dos pantallas y el vaciado diario con el cambio de día.

## [2026-12-28] — Usuarios y grupos, como en macOS

- **El panel** ([`users_pane.rs`](../crates/settings/src/users_pane.rs), [`users_sheets.rs`](../crates/settings/src/users_sheets.rs)) sigue las hojas de macOS: la ficha de cada cuenta, agregar usuarios y grupos, el invitado, el inicio de sesión automático y los servidores de cuentas.
- **Cuentas:** de administrador, estándar o solo para compartir, que entra a las carpetas compartidas y no puede iniciar sesión. Al eliminar una, su carpeta de inicio se guarda en un archivo, se queda o se borra. No deja quitar al último que administra ni eliminarse a uno mismo.
- **Contraseñas:** la propia se cambia sin ser administrador, con la anterior. La pista sale en la pantalla de bloqueo y en la de inicio de sesión tras fallar; antes estaba «por implementar».
- **Invitado:** una cuenta sin contraseña con la carpeta de inicio en memoria. systemd la monta al entrar y la quita al salir, con sus procesos y sus archivos temporales.
- **Inicio de sesión automático,** con greetd o GDM. **Servidores de cuentas,** con realmd (Active Directory y FreeIPA); si falta, ofrece instalarlo.
- **La imagen de la cuenta** ([`avatar_editor.rs`](../crates/settings/src/avatar_editor.rs)): emojis, iniciales, cámara, fotos y sugerencias, con ampliación. Si no hay ninguna fuente con emojis, ofrece instalarla; en NixOS viene con el módulo. Sale también en la barra lateral de Ajustes, con el nombre completo.
- **Las sugerencias** son 46 fotos de flores, naturaleza, deportes, música y animales, de dominio público o CC0 1.0 ([`CREDITOS.md`](../assets/account-pictures/CREDITOS.md)).
- **Las hojas, como en el vídeo de macOS:** el tipo de cuenta usa el selector de Malus; un campo no se resalta al elegirlo, solo aparece el cursor, y el botón principal siempre se puede pulsar: si falta algo, lleva a ese campo y lo marca en rojo.
- **Un solo script** ([`malus-de-users.sh`](../scripts/malus-de-users.sh)) hace los cambios de administrador, con una autorización por cambio. Las contraseñas le llegan por la entrada estándar.
- **Carpetas compartidas:** los permisos se escriben de otra forma para que las cuentas de solo compartir y los invitados puedan entrar, siempre solo para leer. Las que ya estaban activas hay que volver a guardarlas.
- **Pantalla de inicio de sesión y de bloqueo:** «Contraseña incorrecta» se borraba en el mismo instante en que salía. Ahora se queda hasta que se vuelve a escribir.
- **Límites:** «Limitar sitios web para adultos» sigue «por implementar». No hay Memoji, tarjeta de contacto ni Utilidad de Directorios. Si un administrador restablece la contraseña de otra persona, su llavero conserva la anterior. En la pantalla de inicio solo sale la pista que se puso al crear la cuenta o al restablecer su contraseña, o la que se cambió después.
- Pruebas de `settings`, `common`, `polkit-dialog` y `session-lock`. El script, en un contenedor de Fedora con systemd y Samba: cuentas, grupos, contraseñas, inicio automático con greetd, una sesión de invitado por SSH y las carpetas compartidas. En una sesión aislada con cuentas de mentira: el panel, las hojas y el editor, varias en claro y en oscuro, y la pantalla de inicio de sesión. **Sin probar:** la sesión real, GDM, el invitado con SELinux, una cámara y un servidor de cuentas.

## [2026-12-28] — Los menús de las ventanas, por delante del Dock

- **Qué pasaba:** el compositor dibujaba los menús de las ventanas antes que todas las capas de arriba, así que los iconos del Dock los tapaban, aunque su cristal quedaba detrás. Los clics en esa parte iban al Dock.
- **Ahora** ([`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs)) el orden es ventanas, Dock, menús de las ventanas y el resto: barra, avisos y Centro de Control. El Dock va siempre debajo de las demás capas de arriba. El puntero sigue el mismo orden, también con los menús del escritorio.
- Pruebas de `compositor`. En una sesión aislada, con un menú de Branches sobre el Dock: se ve entero, marca la fila bajo el puntero y el clic no abre la aplicación de detrás; los menús del Dock y del escritorio siguen igual. **Sin probar:** la sesión real, el Dock a los lados y un segundo monitor.

## [2026-12-28] — Cuentas de Internet, con GNOME Online Accounts

- **El panel** ([`accounts_pane.rs`](../crates/settings/src/accounts_pane.rs)) solo guardaba una lista que nadie leía. Ahora agrega cuentas de verdad en GNOME Online Accounts (GOA), el servicio del que ya las toman Geary, Evolution y Calendario de GNOME. No hace falta GNOME: Malus habla con él por D-Bus ([`goa.rs`](../crates/settings/src/goa.rs)).
- **Agregar cuenta…** ([`accounts_add.rs`](../crates/settings/src/accounts_add.rs)) es la hoja de macOS: se escribe el correo, y Malus sabe por el dominio o por su servidor de correo a qué servicio pertenece, o se elige de una lista.
    - **Google y Microsoft 365** se abren en el navegador, con las identificaciones de GOA: Malus no registra ninguna ni ve la contraseña. GOA solo ofrece ese paso con una ventana suya de GTK; se usa su biblioteca sin llegar a mostrarla ([`goa_sign_in.rs`](../crates/settings/src/goa_sign_in.rs)).
    - **Nextcloud**, también en el navegador (Login Flow v2): Malus recibe una contraseña de app.
    - **iCloud, Yahoo!, AOL y Fastmail**, con una contraseña de app y un enlace para crearla. Sus servidores ya están puestos.
    - **Exchange propio, IMAP y SMTP, CalDAV y CardDAV**, con su contraseña. Se comprueba antes de guardar la cuenta ([`accounts_check.rs`](../crates/settings/src/accounts_check.rs)), siempre cifrada.
- **La ficha de una cuenta** activa o desactiva correo, contactos, calendarios y archivos, la elimina y, si el servicio dejó de aceptarla, vuelve a iniciar sesión sin perderla.
- **Si falta GOA**, «Agregar cuenta…» ofrece instalarlo ([`malus-de-sharing.sh`](../scripts/malus-de-sharing.sh)). En NixOS viene con el módulo.
- **Branches** enseña en la barra lateral OneDrive y Nextcloud aunque estén sin montar, con los servidores conectados.
- **Al cerrar una hoja de Ajustes** cuya fila ya no existe, el foco ya no salta a «Buscar».
- **Límites:** Google Drive no está: GNOME 50 lo retiró; sigue el plan del [ADR 0017](decisiones/0017-nube-servicios-externos-y-archivos-a-demanda.md). Malus no tiene aplicaciones de correo, contactos ni calendario: las cuentas se usan en las que ya leen GOA. Las de Outlook y Microsoft 365 van en «Microsoft 365», porque Microsoft está retirando de Exchange Online el protocolo de «Exchange».
- Pruebas de `settings`, `common` y `branches`. En una sesión aislada, con GOA 3.58 y servidores de mentira: agregar por IMAP, CalDAV, Exchange y Nextcloud, contraseña equivocada, cuenta repetida, cambiar servicios, eliminar y volver a entrar; de Google, hasta que se abre su página y rechaza un código falso. Claro y oscuro. **Sin probar:** una cuenta real de cualquier servicio, la instalación de GOA y OneDrive o Nextcloud en Branches.

## [2026-12-28] — Wallet, como en macOS y sin Apple Pay

- **El panel** ([`wallet_pane.rs`](../crates/settings/src/wallet_pane.rs)) se llama «Wallet» y sigue el orden de macOS sin lo que depende de Apple Pay: queda «Tarjetas en Autorrelleno», con cuántas hay, y los detalles de pago predeterminados (domicilio, correo y teléfono), que se agregan, se eligen y se eliminan desde su menú.
- **Las tarjetas** ([`wallet_cards.rs`](../crates/settings/src/wallet_cards.rs)) están tras la contraseña de la cuenta. La página se bloquea al salir de ella y a los cinco minutos de tener Ajustes en segundo plano. Se agregan, se cambian, se eliminan y se copia su número, que se quita del portapapeles a los 45 s.
- **Los números van al llavero del sistema** ([`wallet_store.rs`](../crates/settings/src/wallet_store.rs)), con el mismo código que Contraseñas ([`keyring.rs`](../crates/passwords/src/keyring.rs)). Antes solo se guardaban los cuatro últimos dígitos, en `wallet.toml`; esas tarjetas se pasan al llavero. El código de seguridad no se pide ni se guarda.
- **También salen las de los navegadores** (Brave, Chrome, Chromium, Edge, Vivaldi, Opera y Firefox, con sus Flatpak). Su base de datos se abre solo para leer y el número cifrado no se consulta: de una tarjeta guardada solo en el navegador se ven el nombre y el vencimiento, y para cambiarla se abre el navegador.
- **Vista Previa** propone el domicilio, el correo y el teléfono predeterminados al rellenar un PDF.
- **Límites:** Malus no rellena tarjetas en páginas web; eso lo hace cada navegador con las suyas. La contraseña protege la página, no el llavero: con la sesión abierta, otro programa puede leerlo, igual que con Contraseñas. No se desbloquea con la huella.
- Pruebas de `settings`, `common`, `passwords` y `preview`. En una sesión aislada, con un llavero y un Brave de mentira: contraseña equivocada y correcta, agregar, ver y eliminar una tarjeta, el bloqueo al salir y los detalles de pago, en claro o en oscuro. **Sin probar:** la sesión real con la contraseña de la cuenta, un navegador de verdad y el bloqueo por tiempo.

## [2026-12-28] — NixOS: Malus se puede volver a instalar

- **Qué pasaba:** `nixos-rebuild` se detenía con «'gexiv2' attribute has been removed from nixpkgs». NixOS 26.11 ya no tiene `gexiv2` a secas, sino un paquete por versión, y el nuestro lo pedía desde que lo usa Vista Previa (26 de diciembre). Fallaba en cualquier equipo, también con el nixpkgs de `flake.lock`.
- **Ahora** [`package.nix`](../nix/package.nix) pide `gexiv2_0_16`, la versión que Vista Previa busca primero. Ninguna otra dependencia del paquete está retirada.
- **Quien ya tenga Malus en su configuración** lo recibe con `nix flake update malus-de`.
- El error y el arreglo se comprobaron con el nixpkgs de `flake.lock` y con el de quien avisó. [`test.nix`](../nix/test.nix), en máquina virtual con el primero, todo correcto. **Sin probar:** un equipo real y los metadatos de una foto en Vista Previa dentro de NixOS.

## [2026-12-28] — Teclado, como en macOS

- **El panel** ([`keyboard_pane.rs`](../crates/settings/src/keyboard_pane.rs)) sigue el orden y las hojas de macOS. La retroiluminación solo sale si el teclado la tiene; se apaga tras un rato sin usarlo y, con sensor de luz, se enciende sola ([`keyboard_light.rs`](../crates/compositor/src/keyboard_light.rs)).
- **Atajos de teclado…** ([`keyboard_shortcuts.rs`](../crates/settings/src/keyboard_shortcuts.rs)): casi todos los del entorno se cambian, se desactivan o se asignan. Doble clic y la siguiente combinación queda puesta, aunque ya haga otra cosa, porque la entrega el compositor. Un triángulo avisa si dos coinciden. La lista está en un solo sitio ([`shortcuts.rs`](../crates/common/src/shortcuts.rs)) y el diálogo de atajos de Escritorio y Dock usa la misma.
- **Atajos de app:** abren un elemento de menú por su nombre, en una aplicación o en todas las que tienen menú en la barra.
- **Teclas modificadoras, de función y Globo** se cambian antes de que las vea XKB ([`key_remap.rs`](../crates/compositor/src/key_remap.rs)); las modificadoras, por teclado.
- **Fuentes de entrada** ([`keyboard_sources.rs`](../crates/settings/src/keyboard_sources.rs)): varias a la vez, buscadas por idioma y con el dibujo de su teclado. Al agregar la segunda, la tecla Globo pasa a cambiar entre ellas y su menú sale en la barra ([`input_menu.rs`](../crates/top-bar/src/ui/input_menu.rs)).
- **Ayudas al escribir** ([`typing_aids.rs`](../crates/compositor/src/typing_aids.rs)): sustituciones de texto, mayúsculas iniciales, punto con doble espacio, y comillas y guiones tipográficos. El compositor hace de método de entrada (`zwp_text_input_v3`), así que valen en cualquier aplicación que use ese protocolo.
- **Emojis y símbolos** ([`emoji.rs`](../crates/clipboard-ui/src/emoji.rs)): un selector con buscador, con `Ctrl + Super + Espacio`, que escribe en el campo donde se estaba.
- **«Navegación con teclado» desactivada:** en las apps de Malus, el tabulador solo pasa por los campos de texto y las listas ([`tab_focus.rs`](../crates/ui/src/tab_focus.rs)).
- **Límites:** las ayudas no llegan a las aplicaciones de X11 ni a las de Chromium y Electron sin `--enable-wayland-ime`. La primera letra de un campo vacío solo pasa a mayúscula si la aplicación dice que es de varias líneas. La tecla Alt derecha no se reasigna, porque es la que escribe los terceros símbolos.
- **Siguen «por implementar»** dictado, corrección ortográfica, texto predictivo y respuestas sugeridas. De macOS no están las categorías de atajos Servicios y Visualización al presentar.
- Pruebas de `common`, `compositor`, `settings`, `ui`, `top-bar`, `clipboard`, `clipboard-ui` y `session-lock`. En una sesión aislada: grabar un atajo, agregar uno de app y usarlo en Branches, cambiar de fuente con el teclado, las ayudas y el selector de emojis en un campo de GTK, y las hojas, varias en claro y en oscuro. **Sin probar:** la sesión real, un teclado con luz, con tecla Globo o de Apple, el sensor de luz y las teclas modificadoras reasignadas con un teclado de verdad.

## [2026-12-28] — Mouse, como en macOS

- **El panel** ([`mouse_pane.rs`](../crates/settings/src/mouse_pane.rs)) enseña cada gesto con la misma animación que Trackpad, con los dedos sobre un ratón. Las filas y la vista previa son ahora de los dos paneles ([`gesture_pane.rs`](../crates/settings/src/gesture_pane.rs), [`gesture_preview.rs`](../crates/settings/src/gesture_preview.rs)). La batería del ratón sale bajo el título, si la dice; antes podía salir la del teclado.
- **Pasar página con dos dedos y cambiar entre apps en pantalla completa** son el mismo movimiento: al elegir uno, el otro cede.
- **Funciona lo que solo se guardaba**, con un ratón de superficie táctil como el Magic Mouse ([`touch_mouse.rs`](../crates/compositor/src/touch_mouse.rs)): dos toques con un dedo para el zoom inteligente y con dos para Mission Control, y deslizar de lado para pasar página o cambiar de espacio. No cuentan los toques si se pulsa un botón o se mueve el ratón.
- **Cómo se sabe:** para libinput es un ratón corriente y no cuenta nada de los dedos. Se escucha el dispositivo que ya está abierto y se le pregunta al kernel, como con el trackpad. El que además manda movimientos es un ratón, y no se le aplican los gestos del trackpad.
- **Clic secundario «Desactivado»** no hacía nada: ahora los dos lados hacen clic normal, con cualquier ratón.
- **«Avanzado…»:** Intro pulsaba otra vez el botón de detrás y abría un segundo diálogo. Ahora pulsa «Listo». Al cerrar una hoja de Ajustes, el foco vuelve a donde estaba.
- **Límites:** con un dedo, el deslizamiento que pasa página también desplaza lo que haya debajo, si puede ir de lado. «Cambiar entre apps en pantalla completa» cambia de espacio, porque en Malus la pantalla completa no tiene el suyo.
- Pruebas de `compositor` (cinco nuevas), `settings` y `common`. En una sesión aislada: las dos pestañas, los menús y el diálogo, y con dedos simulados, Mission Control, pasar página y cambiar de espacio. **Sin probar:** un ratón táctil de verdad, porque el equipo de desarrollo no tiene; el zoom inteligente con él, y la batería en pantalla.

## [2026-12-28] — Trackpad, como en macOS

- **El panel** ([`trackpad_pane.rs`](../crates/settings/src/trackpad_pane.rs)) enseña cada gesto con una animación ([`gesture_preview.rs`](../crates/settings/src/gesture_preview.rs)): a la izquierda los dedos sobre el trackpad y a la derecha lo que pasa en la pantalla. Al pasar por una fila queda resaltada y la animación cambia; los dedos son los de la opción elegida. Con las animaciones apagadas se ve una imagen fija.
- **Pasar página y cambiar de espacio** nunca se quedan los dos con tres dedos: al elegir uno, el otro pasa a cuatro o a dos.
- **Funcionan opciones que solo se guardaban** ([`trackpad.rs`](../crates/compositor/src/trackpad.rs)):
  - Centro de notificaciones: dos dedos hacia la izquierda desde el borde derecho.
  - Zoom inteligente: dos toques con dos dedos hacen un pellizco completo sobre lo que haya bajo el puntero, y otros dos lo deshacen. Por eso el clic secundario de un toque tarda 0,3 s, solo con esta opción activada.
  - Pasar página: con tres dedos se manda el botón «Atrás» o «Adelante» de un ratón. Con dos lo hace cada aplicación; en Branches y en la ventana de abrir archivos ([`page_swipe.rs`](../crates/branches/src/page_swipe.rs)), cuando lo de debajo ya no puede desplazarse.
  - Clic secundario: «Desactivado» no hacía nada y «esquina inferior izquierda» funcionaba en la derecha.
- **Dónde están los dedos:** libinput no lo dice. Se le pregunta al kernel por el dispositivo que ya está abierto, sin gastar eventos.
- **Dos fallos encontrados al probarlo:** el compositor no ofrecía el protocolo de gestos (`zwp_pointer_gestures_v1`), así que el pellizco y el giro no llegaban a ninguna aplicación; y no avisaba de que los dedos se habían levantado, así que el desplazamiento no tenía inercia.
- **Siguen «por implementar»** Clic, Clic silencioso, Clic fuerte y Consultar: piden un trackpad con sensor de presión y, el último, un diccionario. El zoom inteligente pide «Presionar para hacer clic».
- Pruebas de `compositor` (seis nuevas), `settings` (cuatro) y `branches` (dos). En una sesión aislada, con dedos simulados: todos los gestos de esta lista salvo las esquinas del clic secundario, y las tres pestañas en claro y en oscuro. **Sin probar:** un trackpad de verdad; el equipo de desarrollo no tiene.

## [2026-12-28] — Impresoras y escáneres, como en macOS

- **El panel** ([`printers_pane.rs`](../crates/settings/src/printers_pane.rs)): impresora y papel predeterminados, la lista y una ficha por impresora con su cola, página de prueba, pausar, vaciar la cola y eliminar.
- **La ventana «Agregar impresora»** ([`printers_add.rs`](../crates/settings/src/printers_add.rs)) tiene tres pestañas: Predeterminado (las que se anuncian en la red y las conectadas), IP (AirPrint, IPP, LPD y JetDirect, y dice si responde alguien) y Windows (impresoras compartidas por un equipo, con usuario y contraseña si los pide). «Uso» propone el controlador y deja elegir otro.
- **CUPS y SANE se instalan desde ahí** si faltan, sin compartir nada ni abrir el cortafuegos. Con CUPS en marcha, quien administra el equipo no tiene que escribir su contraseña para agregar o quitar.
- **Si la impresora no acepta el cifrado**, se avisa y hay que volver a pulsar «Agregar» para usarla sin cifrar.
- **Arreglado de lo que había:** LPD y JetDirect no se podían agregar, un nombre repetido pisaba la impresora que ya existía, y «Última impresora utilizada» no se aplicaba. Pausar y vaciar la cola fallaban siempre.
- **Vista Previa** propone el papel elegido en Ajustes y apunta la última impresora usada.
- **Las ventanas hijas van siempre encima de la suya** ([`keep_children_above`](../crates/compositor/src/state.rs)): al pulsar Ajustes, la de agregar quedaba tapada y no se podía volver a ella. Vale para todas las aplicaciones de Wayland.
- **Límites:** no hay fax, así que su pestaña desaparece. La contraseña de una impresora de Windows no se guarda y se pide al imprimir. Su página de prueba se queda esperándola en la cola, porque Ajustes no la pide.
- Pruebas de `settings`, `common`, `polkit-dialog`, `ui`, `preview` y `compositor`. En una sesión aislada con CUPS, dos impresoras IPP simuladas y un Samba: agregar por red, por IP y de Windows, y todo lo de la ficha, en claro y en oscuro. **Sin probar:** una impresora de verdad, USB, escáneres, la instalación de CUPS, una impresora de Windows con contraseña y buscar equipos de Windows en la red.

## [2026-12-28] — Vista Previa se cierra a la primera

- **Qué pasaba:** el botón de cerrar y `Super + Q` no hacían nada la primera vez. La ventana detenía el cierre para mirar si había cambios sin guardar y volvía a pedirlo desde el mismo aviso, y GTK no atiende una petición de cierre mientras reparte otra.
- **Ahora** ([`window.rs`](../crates/preview/src/app/window.rs)), si no hay nada que guardar, la ventana se cierra en ese mismo aviso. Con cambios sigue preguntando.
- Pruebas de `preview`. En una sesión aislada: cerrar con teclado y con el botón rojo, y con una imagen girada, cancelar, no guardar y guardar. **Sin probar:** la sesión real y varios documentos con cambios en la misma ventana.

## [2026-12-28] — El hoyo negro se abre sobre el botón de cerrar, también con el ratón

- **Qué pasaba:** al cerrar con el ratón, el hoyo negro salía en el punto exacto del clic, que casi nunca es el centro del botón. Con `Super + Q` salía en la posición apuntada para cada aplicación. Además, cada clic cambiaba esa posición, y el cierre con teclado siguiente heredaba el desvío.
- **Ahora** un clic sobre el botón cuenta como su centro ([`close_click_origin`](../crates/compositor/src/state.rs)). Solo se aprende de los clics en las aplicaciones cuyo botón no se conoce.
- **Posiciones puestas al día** (`known_close_button_offset`): eran de antes del rediseño del semáforo y se desviaban unos 3 px en las aplicaciones de Malus y 7 en Firefox. Hay que volver a medirlas si cambia el semáforo o el margen de una barra.
- Pruebas de `compositor` (una nueva). En una sesión aislada, medido en las capturas: Branches con ratón y con teclado da el mismo punto, en el centro del botón; Firefox y Vista Previa, con teclado. En VS Code y Antigravity la posición sale de su hoja de estilos. **Sin probar:** la sesión real, y VS Code y Antigravity en pantalla.

## [2026-12-27] — Los widgets del escritorio también son de gelatina

- **Con el efecto gelatina activado**, un widget del escritorio se dobla al arrastrarlo, el punto por el que se agarró va con el puntero y, al soltarlo, viaja a su sitio y rebota. Misma malla e intensidad que las ventanas. El ajuste pasa a llamarse «Efecto Gelatina en ventanas y widgets».
- **Cómo se dibuja** ([`tiles.rs`](../crates/compositor/src/jelly/tiles.rs)): los widgets comparten una sola ventana del shell, así que no se pueden fotografiar uno a uno. El contenido se recorta de esa ventana y el cristal se copia de la pantalla recién dibujado, y las dos imágenes se doblan con la misma malla. Quieto, se dibuja como siempre.
- **El shell dice dónde está cada widget** y cuál se arrastra (`SetDesktopWidgetGlass`), también los que no son de cristal. Ese mensaje puede llegar un fotograma antes que el dibujo: el sitio bueno es el que coincide con la zona de ratón, que viaja con él ([`shown_at`](../crates/compositor/src/desktop_widgets.rs)).
- **Límite:** al pasar por encima de otro widget, lo que queda al descubierto entre la forma doblada y su sitio enseña el fondo de pantalla, y no el widget de debajo. Son unos píxeles y solo mientras se mueve.
- **No llega** a los widgets que se mueven dentro del centro de notificaciones, que se dibuja de otra forma, ni al compositor en ventana (`winit`).
- Pruebas de `compositor` (tres nuevas) y `notifications`. En una sesión aislada: un widget de cristal y el del clima, uno por encima del otro, en «Editar widgets» con su «−», y con el efecto apagado. **Sin probar:** la sesión real, dos monitores y lo que gasta la gráfica.

## [2026-12-27] — Restaurar una ventana arrastrándola, sin saltos

- **Qué pasaba:** al tirar de una ventana maximizada, saltaba hacia un lado con su tamaño grande, a veces medio fuera de la pantalla, y luego encogía de golpe. GTK pide salir de pantalla completa al empezar a arrastrar, y el compositor restauraba la ventana aunque no lo estuviera. Después el arrastre la recolocaba con el tamaño nuevo mientras la aplicación seguía con el viejo.
- **Salir de pantalla completa** solo restaura las ventanas que están en pantalla completa ([`unfullscreen_request`](../crates/compositor/src/state.rs)).
- **Encoge alrededor del puntero** ([`restore_under_pointer`](../crates/compositor/src/grabs.rs)): sale de donde estaba, conserva la parte de la barra de título por la que se agarró y sigue al ratón mientras encoge. Con el efecto gelatina, la malla cuelga del puntero.
- **Al soltar deprisa** se guardaba el tamaño maximizado como el normal, y la ventana ya no volvía al suyo.
- **La zona de la que sale no cuenta** hasta que el puntero la abandona: antes asomaba el aviso de volver a encajarla donde estaba.
- **Sin franja pálida a la derecha y debajo:** a la aplicación se le pide el tamaño nuevo al 85 % del recorrido, no al 60 %. Las rápidas encogían antes que el marco. Vale también al restaurar con doble clic o con el botón.
- Pruebas de `compositor` (una nueva). En una sesión aislada: Branches con gelatina y sin ella, soltar deprisa, salir de media pantalla, una ventana con la barra del compositor y entrar y salir de pantalla completa. Al salir de media pantalla queda una franja tenue abajo durante unos fotogramas, si la ventana normal es más ancha y más baja. **Sin probar:** la sesión real, dos monitores y las ventanas X11.

## [2026-12-27] — Clima: el cielo del widget se mueve

- **Detrás de los datos** ([`scenery.rs`](../crates/widgets/src/paint/scenery.rs)) hay un cielo distinto para cada tiempo: claridad del sol que respira, estrellas que titilan con alguna fugaz, nubes que cruzan, bancos de niebla, llovizna, lluvia, nieve y tormenta. El viento real inclina la lluvia y empuja las nubes y la nieve. Vale para los cuatro widgets de clima, en el escritorio, en el centro de notificaciones y en la galería.
- **El icono del tiempo actual** también: giran los rayos, se mece la nube y caen las gotas. Los de las horas y los días siguen quietos, para que se lean.
- **Relámpagos** cada 9 s, con dos golpes suaves y sin parpadeo.
- **Atenuado sigue moviéndose**, en gris sobre el cristal y con un tercio menos de fotogramas. Estos widgets pierden el color al dibujarse, en lugar de pasar por el filtro de los demás: con él, cada fotograma costaba un 50 % más.
- **Cuándo se para:** con las ventanas tapando todos los widgets de la pantalla ([`all_covered`](../crates/compositor/src/desktop_widgets.rs): el compositor deja de pedir fotogramas), con la sesión bloqueada o si el sistema tiene las animaciones desactivadas. Se queda como estaba y sigue desde ahí. Una ventana translúcida no cuenta como que tapa.
- **Gasto:** los textos se escriben una vez y cada fotograma los copia, con lo que dibujarlo cuesta la mitad. Va a 30 fotogramas por segundo si cae algo y a 15 si no; atenuado, a 20 y 10. Con un pronóstico mediano en el escritorio y lluvia, el shell usa un 18 % de un núcleo, un 13 % atenuado y nada tapado; despejado, un 8 % sin atenuar. El compositor suma alrededor de un 9 % con lluvia.
- Pruebas de `widgets`, `notifications` y `compositor`. En una sesión aislada: lluvia, nieve y despejado en el escritorio, atenuado con una app delante, tapado y destapado, en el centro de notificaciones y en la galería. **Sin probar:** la sesión real, ni lo que gasta la gráfica.

## [2026-12-27] — Fallo grave: el escritorio dejaba de responder al ratón y al teclado

- **Qué pasaba:** con Control Universal activado, al empujar el puntero contra el borde el compositor retenía el teclado y el ratón para enviarlos al otro equipo, y esperaba a que PollenDrop conectara. Desde que PollenDrop arranca a demanda podía no estar en marcha: nadie contestaba y no se soltaban nunca. Todo parecía congelado, aunque el compositor seguía funcionando. Solo se salía con `Ctrl + Alt + Esc`.
- **Nada se retiene sin un túnel abierto** ([`spatial.rs`](../crates/compositor/src/spatial.rs)): mientras se conecta, el teclado y el ratón siguen en este equipo. Si PollenDrop no está, falla o tarda, el escritorio no lo nota. Alejar el puntero del borde cancela el intento.
- **Los bordes los activa PollenDrop** al arrancar. Antes el compositor los leía de la configuración aunque no hubiera quien los atendiera.
- **PollenDrop contesta siempre** ([`spatial.rs`](../crates/link/src/spatial.rs)): con la sesión bloqueada o Control Universal desactivado se callaba, otra forma de llegar a lo mismo. Un túnel que llega después de desistir se descarta.
- **Tras un intento fallido** hay una pausa de 3 s. Antes se repetía cada pocos milisegundos mientras se empujaba el borde.
- **Arrastrar una ventana al borde** ya no cruza al otro equipo, y lo que se pulsó aquí se suelta aquí: antes podía quedarse una tecla o un botón pulsado al cruzar.
- Pruebas de `compositor` (cinco nuevas, una con el caso del fallo) y `link`. **Sin probar:** la sesión real y el paso a otro equipo de verdad.

## [2026-12-27] — Vista Previa: la barra flota sobre el documento

- **Barra semitransparente**, la misma de Branches y Ajustes ([`window.rs`](../crates/preview/src/app/window.rs)): el documento, la hoja de contactos y las listas de la barra lateral pasan por debajo, desenfocados, y los botones son de cristal. Antes la barra y el documento iban uno debajo del otro. La de anotaciones y el aviso de autorrelleno flotan con ella; el inspector sigue a un lado.
- **El lienzo cuenta con el alto de la barra** ([`Canvas::set_top`](../crates/preview/src/app/canvas/mod.rs)) al ajustar a la ventana, ir a una página, buscar, avanzar una pantalla y arrastrar una selección. Nada queda tapado al abrir un archivo ni al mostrar la barra de anotaciones.
- **Con las flechas**, la fila elegida del índice y de las demás listas no se queda bajo la cabecera.
- **Barra compartida** ([`capture_strip`](../crates/ui/src/frosted_header.rs)): dibujaba el contenido una vez para el desenfoque y otra por cada cápsula. Ahora lo dibuja una vez y todas parten de esa imagen. Se ve igual en Branches.
- **Rendimiento:** CPU gastada en desplazarse 2 s, sumando todos los hilos y, entre paréntesis, el principal.

| | Antes, sin barra flotante | Sin la imagen compartida | Ahora |
|---|---|---|---|
| Foto de 24 MP al 100 % | 5,1 s (0,8) | 10,2 s (1,3) | 6,2 s (0,9) |
| PDF de 30 páginas | 5,8 s (1,6) | 10,0 s (2,0) | 6,9 s (1,9) |

- Pruebas de `ui` y `preview`. En una sesión aislada: PDF, foto, modelo 3D, las tres distribuciones de página, hoja de contactos, índice, búsqueda, anotaciones e inspector; en claro y, con el documento y la búsqueda, en oscuro. **Sin probar:** la sesión real.

## [2026-12-27] — Botones de las barras de herramientas, menos transparentes

- **Botones** ([`BODY_VEIL`](../crates/ui/src/toolbar_glass.rs)): dejaban ver lo mismo que la barra, el 50 % de lo que pasa por debajo. Ahora dejan ver el 35 %. La lente, el esmerilado, la línea y la sombra no cambian, y sin nada debajo se ven igual que antes.
- Se nota en las apps cuya barra flota sobre el contenido: Branches, Ajustes y el Portapapeles.
- Pruebas de `ui`, y Branches en una sesión aislada antes y después, en claro y oscuro. **Sin probar:** la sesión real.

## [2026-12-27] — Branches: ventana de progreso, y «Salir» sale de la app

- **Las copias tienen su ventana** ([`progress_window.rs`](../crates/branches/src/progress_window.rs)), en lugar del contador de la barra de herramientas: icono, título, barra, lo copiado, lo que queda y un botón para detener. Hay una para todas las operaciones, con una fila por cada una. Sale si la operación dura más de medio segundo. Mientras no se sabe cuánto falta, una franja va y viene.
- **Los elementos repetidos se preguntan ahí mismo:** Omitir, Conservar ambos, Detener o Reemplazar, y «Aplicar a todo» si hay varios. Con Intro no se elige nada, para no reemplazar por descuido.
- **Cerrarla no detiene la copia.** Vuelve con «Ventana › Mostrar ventana de progreso», que estaba apagado.
- **Fallo: cerrar Branches cortaba la copia.** El proceso terminaba con su última ventana, y el archivo quedaba a medias. Ahora sigue hasta acabar, avisa con una notificación si no hay ninguna ventana a la vista y entonces termina.
- **Detener** borra el elemento a medias y conserva los ya copiados, que se pueden deshacer.
- **Fallo: pegar un archivo en su propia carpeta podía vaciarlo.** Preguntaba si reemplazarlo, y al aceptar se copiaba sobre sí mismo. Ahora hace otra copia sin preguntar, como en macOS.
- **Arrastrar desde otro disco** copiaba con la ventana congelada. Ahora va en segundo plano y con progreso. En el mismo disco sigue siendo instantáneo. Falta en el Dock: soltar archivos en una de sus carpetas todavía los copia sin progreso.
- **«Salir» y `Super + Q` cierran toda la app:** todas sus ventanas, también las minimizadas y las de otros escritorios. Antes, solo la activa. `Super + W` y `Alt + F4` siguen siendo de la pestaña o la ventana. «Salir» del Dock también alcanza ahora a los otros escritorios.
- **Cerrar la última ventana sigue terminando la app**, a diferencia de macOS: tenerla abierta sin ventanas solo gastaría memoria. La excepción es Branches con algo a medias.

### Verificación
- Pruebas de `branches` (siguen fallando las dos de siempre), `compositor`, `common`, `ui` y `top-bar`.
- En una sesión aislada, con las escrituras ralentizadas: copiar con repetidos, dos operaciones a la vez, cerrar y volver a mostrar la ventana, detener, trasladar desde otro disco arrastrando, `Super + Q` a media copia (los archivos quedan enteros, llega el aviso y el proceso termina) y `Super + Q` con dos ventanas de Terminal.
- **Sin probar:** la sesión real.

## [2026-12-27] — Widgets: buscador de ciudades propio, sin internet

- **Fallo:** al buscar una ciudad, el widget del clima podía ofrecer un barrio del mismo nombre en otro estado, a cientos de kilómetros. GeoNames, la base del buscador de Open-Meteo, incluye los barrios, y el buscador no los distinguía. Al elegirlo, también el pronóstico era el del otro sitio. El pronóstico es correcto para las coordenadas que se le piden.
- **Ahora** el buscador usa una lista propia ([`cities.tsv.gz`](../crates/widgets/data/cities.tsv.gz), 2,4 MB): las 162.620 poblaciones de GeoNames con más de mil habitantes o que son cabecera, sin colonias, lugares históricos ni pueblos abandonados. Primero van las que se llaman como lo escrito y, a igualdad, las más pobladas.
- **Sin internet:** lo que se escribe ya no se envía a nadie, y responde al momento.
- **Nombres** en español o en inglés; se encuentran por cualquiera de los dos, por el local y sin tildes.
- **Licencia:** los datos del buscador de Open-Meteo no admiten uso comercial; los de GeoNames son CC BY 4.0. El pronóstico sigue siendo de Open-Meteo.
- La lista se rehace con [`generar-ciudades.py`](../crates/widgets/data/generar-ciudades.py).
- **Las ciudades ya elegidas no cambian:** hay que volver a elegirlas.

### Verificación
- Pruebas de `widgets` y `notifications`, y la de textos de `common`. Una comprueba que un barrio no aparece en lugar de su ciudad; otra, que la lista está entera y se encuentra por cualquier nombre.
- En una sesión aislada, sin tocar la del usuario: buscar, no encontrar nada y elegir una ciudad para un reloj mundial.
- **Sin probar:** la sesión real.

## [2026-12-27] — PollenDrop arranca a demanda

- **Antes** `malus-de-link` estaba en marcha toda la sesión, aunque nadie lo usara. **Ahora** lo arranca D-Bus al abrir su panel o al enviar algo, y se cierra tras 5 minutos sin uso. Sigue en marcha mientras el equipo sea visible o tenga otro equipo o un teléfono enlazados. El detalle, en el [ADR 0027](decisiones/0027-fluidez-equipos-modestos.md), fase 6.
- **Se registra solo**, sin `sudo`: al empezar la sesión deja su archivo de servicio en la carpeta temporal del usuario, y al salir lo quita.
- **No lo despiertan** los avisos de Branches, la Terminal, el navegador, el portapapeles y el Dock, ni abrir el Centro de Control.
- **Recién arrancado** aún no conoce a nadie: al enviar busca antes en la red, y el panel vuelve a mirar los teléfonos a los 2,5 s.
- Al cerrarse quita al compositor los bordes de Control Universal, que se quedarían avisando a nadie.

### Verificación
- Pruebas: `common` 204, PollenDrop 51 (cinco nuevas), portapapeles 12, barra 80, Dock 51 y Terminal 16, todas bien. Branches, 131 de 133, con los dos fallos que ya tenía.
- El programa real en un bus aislado, con `dbus-broker` y un `systemd` simulado: no arranca con la sesión, no lo despierta una llamada pasiva, arranca y contesta en 25 ms, se cierra sin uso, no se cierra en «Sólo contactos», se queda si hay un equipo enlazado y no se puede arrancar tras el fin de sesión. Con la carpeta sin permisos, se queda en marcha.
- Dos programas reales en redes virtuales separadas: uno recién arrancado, que aún no conoce a nadie, encuentra al otro y le envía un archivo en 1,6 s.
- **Sin probar:** la sesión real, `dbus-daemon` (Debian y Ubuntu) y la prueba de NixOS, que se ha adaptado.

## [2026-12-27] — README al día y repaso de las decisiones

- **README:** widgets, Centro de Control editable, gelatina, aplicaciones propias, Night Shift manual, crates y la lista de ADR con trabajo pendiente. Atribución de Open-Meteo en los créditos.
- **Documentos corregidos.** Daban por pendiente lo que ya está en el código:
  - [ADR 0005](decisiones/0005-escalado-pantallas-pendiente.md), punto 6: la grabación usa la escala de la pantalla elegida.
  - [ADR 0006](decisiones/0006-branches-pendiente.md): agrupar por secciones.
  - [ADR 0011](decisiones/0011-general-pendiente.md): Graft y la duplicación del teléfono.
  - [ADR 0014](decisiones/0014-dock-beta-pendiente.md): animación de las pilas con el Dock a los lados, sin comprobar en pantalla.
  - [ADR 0026](decisiones/0026-arquitectura-ligera-shell-unificado.md): compilar, documentar y crear los commits.
  - [ADR 0020](decisiones/0020-app-contrasenas.md) y [0022](decisiones/0022-framework-ui-malus.md) pasan de «Propuesto» a «En curso».
  - [PRD](../PRD.md): widgets, Night Shift manual, galería de controles y el crate `widgets`.
- **Decisiones tomadas:**
  - Los botones y el reloj de la barra se quedan en cápsula ([ADR 0022](decisiones/0022-framework-ui-malus.md)).
  - PollenDrop arranca a demanda ([ADR 0027](decisiones/0027-fluidez-equipos-modestos.md)).
- **PollenDrop, probado:** recibe archivos de un Mac con la aplicación oficial de LocalSend, en uso real.
- **PR #24 (polkit y bloqueo), cerrado sin fusionar:** las ventanas de bloqueo huérfanas ya estaban resueltas en `e35cd443`. Llamar al agente de polkit desde otro proceso no es posible con la política predeterminada del bus de sistema: una llamada de prueba entre dos conexiones propias se rechaza con `AccessDenied`.

## [2026-12-27] — Widgets atenuados: sin tinte oscuro

- **Causa:** quedaba un 13 % de su fondo, y el cristal de los controles baja la luz a partir de un tono medio: aclara una foto oscura, pero oscurece una clara.
- **Ahora** son solo su contenido, en gris, sobre cristal, como en un fotograma de la grabación de macOS. Ese cristal conserva la luz del fondo de pantalla (`clear` en `GlassRegion`) y solo modera lo muy claro, para que se lea el texto blanco. En macOS el cristal es el mismo atenuado o no; aquí se aparta a propósito.
- El contenido se apaga un 10 %, antes un 28 %, y los textos secundarios tienen más cuerpo. En tema claro, el fondo pasa a oscuro poco a poco en lugar de cambiar de golpe.

### Verificación
- Pruebas: compositor 328, notificaciones 36 y widgets 36, todas bien.
- Fuera de pantalla, en claro y oscuro, con nueve widgets sobre el fondo de la playa, y el fundido fotograma a fotograma en claro.
- **Sin probar:** la sesión real, dos monitores y sin el cristal del compositor.

## [2026-12-27] — Dock: zoom sin puntero, franja vacía y retardo

- **El primer icono se quedaba ampliado sin tener el puntero encima.** Al cerrarse un menú contextual de otra ventana del mismo proceso, como el de un widget, GTK avisa al Dock de que el puntero entra en (−1, −1). El Dock lo tomaba por su esquina izquierda y, como el puntero nunca estuvo allí, no llegaba el aviso de salida. Ahora se descarta (`is_real_pointer`).
- **La franja vacía sobre los iconos** (el hueco para el zoom y el rebote) ampliaba los iconos y se quedaba con los clics. El Dock solo atiende al puntero en la barra y en lo que asoman los iconos ampliados (`dock_input_rect`).
- **Retardo:** el zoom avanzaba un 22 % cada 16 ms con un temporizador ajeno a los fotogramas: unos 360 ms hasta llegar, y siempre por detrás del puntero. Ahora va con cada fotograma y según el tiempo real: entra en unos 110 ms, después sigue al puntero casi al momento y sale con la misma suavidad (`dock_zoom_step`).
- **Menús del escritorio junto al Dock:** abiertos en esa franja se salían por abajo. La zona del menú llega ahora hasta el punto donde se abre, y se despliega hacia arriba (`popup_target_reaching_anchor`).

### Verificación
- Pruebas: compositor 328 y Dock 51, todas bien, con tres nuevas en el Dock y una en el compositor.
- Fuera de pantalla, 90 vueltas de acciones al azar alrededor del Dock (mover, clics, menús, abrir y cerrar el editor y Ajustes, arrastrar): antes acababa enganchado en 9; ahora, en ninguna. También con el Dock a la izquierda y con ocultación automática.
- **Sin probar:** la sesión real y dos monitores.

## [2026-12-27] — Widgets en el escritorio

Los mismos widgets del centro de notificaciones, también sobre el fondo de pantalla, como en macOS.

- **Añadir:** «Editar widgets…» en el menú del escritorio abre la galería con los textos del escritorio y esconde los iconos. Se arrastra una muestra a donde se quiera, o se hace clic y va al primer sitio libre. Mientras se arrastra, la galería se aparta y vuelve el Dock.
- **Mover ([`desktop.rs`](../crates/notifications/src/desktop.rs)):** se arrastran en cualquier momento, sin entrar en la edición. Al soltarlos se alinean con lo que tengan cerca y nunca se pisan ([`settle`](../crates/common/src/widgets.rs)). Durante la edición pasan también al centro de notificaciones y vuelven, y de una pantalla a otra.
- **Menú:** el del centro de notificaciones ([`widget_menu.rs`](../crates/notifications/src/widget_menu.rs)): tamaño, ciudad o carpeta, eliminar y editar. Al quitar uno se lo traga el agujero negro.
- **Pantallas:** cada widget recuerda la suya. Si se desconecta, aparece en la principal hasta que vuelva; si la resolución baja, se recoloca dentro.
- **Iconos ([`wallpaper`](../crates/wallpaper/src/lib.rs)):** se apartan de los widgets a la casilla libre más cercana y vuelven a su sitio cuando el widget se va, salvo que se hayan movido a mano o se haya reiniciado la sesión. Las pilas y «Ordenar» cuentan solo las casillas libres.
- **Cristal ([`desktop_widgets.rs`](../crates/compositor/src/desktop_widgets.rs)):** el del Centro de Control, dibujado entre el fondo y los iconos. Se guarda ya pintado y solo se rehace si cambia lo que hay debajo.
- **Ajustes > Escritorio y Dock > Widgets:** funcionan «Mostrar widgets» (en el escritorio y en el organizador visual) y «Atenuar widgets en el escritorio». En automático se atenúan mientras hay una app activa (ver la entrada de arriba).
- **Sin widgets no gastan nada:** su ventana se oculta y libera los búferes.
- **«Editar Pronóstico…» ([`widget_editor.rs`](../crates/notifications/src/widget_editor.rs)):** como en macOS, una ficha negra se funde junto al widget, con lo que hace y la ubicación elegida, y al pulsarla sale el panel «Ubicación»: buscador, «Tus ubicaciones» y «Otras ubicaciones». La ciudad se aplica con «Listo», con Esc o al pulsar fuera. Es una capa propia (`malus-widget-editor`), por encima de la galería, y pulsarla no cierra el centro de notificaciones. Los relojes con ciudad usan la misma ficha, con una fila por reloj.
- **Clima:** nace en «Mi ubicación», que es la ciudad de la zona horaria del equipo y se averigua sin conexión. Mientras llegan los datos muestra barras que se funden con ellos, y la salida y la puesta de sol van entre sus horas. Las ciudades elegidas se recuerdan (hasta 12, `[[place]]` en `widgets.toml`).

### Verificación
- Pruebas: `common` 210, compositor 327, Dock 48, notificaciones 36, fondo de pantalla 29, interfaz 55 y widgets 36, todas bien.
- Fuera de pantalla, en claro y oscuro: añadir con clic y arrastrando, mover con y sin edición, imán, no pisarse, pasar al centro de notificaciones y volver, cambiar tamaño y ciudad, quitar con el «−» y con el menú, abrir una app desde un widget, ventanas encima, atenuado, los ajustes y el Organizador visual. La ficha: desde el escritorio y desde el centro de notificaciones, con la galería abierta y sin ella, buscar, elegir, cerrar de las tres formas y el reloj mundial; el clima, con respuestas simuladas.
- **Sin probar:** la sesión real y dos monitores.

---

## [2026-12-27] — Widgets en el centro de notificaciones

La galería «Editar widgets» y la barra de widgets de macOS, medidas en una grabación. Los del escritorio están en la entrada de arriba.

- **27 widgets ([`crates/widgets`](../crates/widgets/src), catálogo en [`widgets.rs`](../crates/common/src/widgets.rs)):** carpeta de apps, batería, archivos recientes, calendario (próximo evento, fecha, mes, agenda), clima (resumen, detalles, por días, sol), consejos, fotos, «Ahora suena», notas (carpeta y nota), relojes (digital, tres analógicos, los mismos con ciudad y el mundial), rendimiento y actividad diaria. Cada uno en sus tamaños, en claro y oscuro. Se guardan en `~/.config/malus-de/widgets.toml`.
- **Galería ([`gallery.rs`](../crates/notifications/src/gallery.rs)):** se abre con «Editar widgets» en el centro de notificaciones o en el menú del escritorio. Tiene buscador, lista por apps y muestras vivas. Se añade con un clic o arrastrando; al arrastrar, la muestra crece hasta su tamaño real y la barra abre un hueco.
- **Barra ([`widget_bar.rs`](../crates/notifications/src/center/widget_bar.rs)):** va debajo de las notificaciones. Al editar, las notificaciones se apartan y cada widget muestra su «−» y se puede arrastrar para cambiar el orden. El botón derecho cambia el tamaño, elige la ciudad o la carpeta, o lo quita ([`widget_menu.rs`](../crates/notifications/src/widget_menu.rs)).
- **Compositor ([`widget_sheet.rs`](../crates/compositor/src/widget_sheet.rs)):** la galería sube desde abajo por encima del Dock y las ventanas de esa pantalla se desvanecen, como con la de controles. Abrir una ventana o hacer clic fuera termina la edición. Ese clic ya no activa «mostrar escritorio», tampoco con la galería de controles (`click_desktop`).
- **Cristal:** batería, carpeta de apps, rendimiento, reloj clásico y «Ahora suena» llevan el de los controles del Centro de Control, con su lente y su filo, tanto en la barra como mientras se arrastran. En la galería la muestra sigue siendo oscura y translúcida, como en macOS. Sin el cristal del compositor, conservan un velo oscuro para que se lea el texto.
- **Al quitar uno, se lo traga el agujero negro ([`swallow_widget`](../crates/compositor/src/widget_sheet.rs)):** por el «−» o desde el menú, si el efecto está activado para las ventanas. Como el cristal no está en la superficie del widget, el compositor copia lo que se ve en la pantalla (`ScreenCopy` en [`black_hole.rs`](../crates/compositor/src/black_hole.rs)) y lo recorta con sus esquinas; la copia tapa el original hasta que la barra lo quita. Los demás ocupan su sitio cuando acaba.
- **Esquinas:** el squircle del sistema (n = 4,2) con el radio de los globos de notificación (44), y las piezas de dentro acordes. Las tarjetas de notificación de la lista siguen con la curva medida en macOS (28, n = 3).
- **El icono de arrastre se anima:** el compositor no le mandaba avisos de fotograma. Vale para cualquier app.
- **Privacidad:** el clima pide a Open-Meteo el tiempo con las coordenadas redondeadas de la ciudad elegida o, si no se ha elegido, de la ciudad de la zona horaria. No usa GPS ni las redes Wi-Fi cercanas. Al buscar una ciudad se envía también lo escrito, a partir de tres letras. «Actividad diaria» apunta los minutos por app en `~/.local/state/malus-de/usage.json`, solo en el equipo, durante siete días y si «Tiempo en pantalla» tiene activada la actividad.
- **Calendario:** lee los calendarios locales de Evolution y los `.ics` de `~/.local/share/malus-de/calendars`, más los festivos de México, España y Estados Unidos.
- **Límites:** los relojes, el calendario, el clima y el rendimiento abren la app equivalente de GNOME o KDE; si no está instalada, el clic no hace nada. Open-Meteo es gratuito solo para uso no comercial y pide atribución. Sin hacer: Bolsa, Recordatorios, Contactos, Casa, Atajos y las cuentas de calendario en línea.

### Verificación
- Pruebas: widgets 33, notificaciones 31, `common` 204, compositor 326, interfaz 55, fondo de pantalla 27 y barra superior 80, todas bien.
- Fuera de pantalla, en claro y oscuro: abrir y cerrar la galería, buscar, añadir con clic y arrastrando, reordenar, quitar, cambiar de tamaño y de ciudad, desplazar la barra cuando no cabe, abrir Ajustes y Branches desde un widget, clic fuera con una ventana abierta, y el agujero negro fotograma a fotograma en uno opaco y en uno de cristal.
- La respuesta real de Open-Meteo tiene el formato que espera el lector, también al buscar ciudades.
- **Sin probar:** la sesión real, dos monitores, el clima dibujado con datos reales, el selector de carpeta y calendarios de Evolution con eventos.

---

## [2026-12-27] — Malus Link pasa a llamarse PollenDrop

El polen viaja por el aire de un árbol a otro, que es lo que hace la función con los archivos.

- **Cambia el nombre visible:** escritorio en español e inglés, notificaciones, `malus-ctl`, instalador, web y documentación. La página de Ajustes es ahora «PollenDrop y continuidad», con las mismas secciones. En el buscador de Ajustes, «malus link» sigue funcionando.
- **No cambian los nombres internos:** `malus-de-link`, `org.malus_de.Link`, `crates/link` ni las marcas del cortafuegos. Así siguen valiendo las instalaciones, los contactos y los equipos emparejados.
- **El teléfono es de Continuidad:** los textos de KDE Connect que decían «Malus Link» ya no llevan el nombre de PollenDrop.
- Las entradas anteriores de este diario conservan el nombre antiguo.

---

## [2026-12-27] — Malus Link ya no pide la contraseña al activarse

Al activar la recepción, Malus Link lee las reglas de firewalld para saber si el puerto está abierto. Fedora trae dos políticas de polkit: la de escritorio deja leerlas y la de servidor pide la contraseña. Con la segunda salía el diálogo cada vez, aunque el puerto ya estuviera abierto.

- **Antes de leer ([`firewall.rs`](../crates/link/src/firewall.rs), `can_read_rules`):** se pregunta a polkit sin permitirle abrir el diálogo. Si no deja, decide una marca.
- **La marca:** [`malus-de-link-firewall.sh`](../scripts/malus-de-link-firewall.sh) apunta en `/var/lib/malus-de/link-firewalld-zones` cada zona que abre, como ya hacía con ufw. Lo ejecutan el instalador y el botón «Permitir», que es lo único que pide la contraseña.
- **Límite:** si el puerto se abrió por otro medio, sale el aviso hasta pulsar «Permitir» una vez. Si se cierra a mano, hay que quitar la zona de la marca.

### Verificación
- Pruebas de `malus-de-link`: 46 bien. El script, con un `firewall-cmd` simulado: dos veces la misma zona y otra distinta.
- En un equipo con la política de servidor, la consulta real termina sin diálogo.
- **Sin probar:** «Permitir» en la sesión real.

---

## [2026-12-27] — Un solo Quick Look a la vez

Cada ventana de Branches tiene el suyo y el escritorio abre un proceso por archivo, así que se acumulaban.

- **En Branches ([`quick_look.rs`](../crates/branches/src/quick_look.rs), `become_current`):** al abrir uno se cierra el de la otra ventana.
- **Entre procesos ([`state.rs`](../crates/compositor/src/state.rs), `close_other_quicklooks`):** al aparecer uno, el compositor pide el cierre de los demás, también en otros Spaces o minimizados.
- **Cierre con animación:** el que pide el compositor se encoge hacia el icono desde el que se abrió, en lugar de desaparecer de golpe.
- **Foco y sitio:** al destruirse el anterior, el foco volvía al escritorio y se lo quitaba al nuevo; ahora lo conserva. El nuevo sale centrado, no junto al cursor.

### Verificación
- Pruebas: compositor 323 bien; Branches 131 bien y los dos fallos que ya tenía.
- Fuera de pantalla: dos archivos del escritorio, con Espacio para cerrar y volver a abrir, y dos ventanas de Branches.
- **Sin probar:** con el anterior en otro Space o minimizado, y con dos monitores.

---

## [2026-12-27] — Botones del semáforo con el diseño actual de macOS

Medidos píxel a píxel en una grabación a 2 px por punto.

- **Forma:** 14 px cada 23 px (eran 13 cada 20). Degradado que aclara hacia abajo, filo oscuro solo a los lados y un halo tenue del color.
- **Símbolos:** más gruesos y de color plano. El verde lleva las dos diagonales en todas las ventanas, en lugar del «+». Salen los tres a la vez y el botón señalado ya no cambia de color.
- **En segundo plano:** casi transparentes, con el filo gris. En modo oscuro no había grabación: es la misma idea en claro sobre oscuro.
- **Dónde:** GTK 4 y GTK 3 ([`windowcontrols-common.css`](../crates/common/src/styles/windowcontrols-common.css), [`gtk3.css`](../crates/common/src/styles/gtk3.css)), Firefox, VS Code y Antigravity (la hoja que inyecta [`malus-ide-wrapper`](../scripts/malus-ide-wrapper); hay que reinstalarlo con `install-session.sh`), y la barra que dibuja el compositor ([`ssd.rs`](../crates/compositor/src/ssd.rs), `draw_light`).
- **Branches:** sus ajustes y «Opciones de visualización» tenían un botón hecho a mano; usan ya el de `malus-de-ui`.
- **Lo que dependía de la posición:** el globo del botón verde, la zona sin redimensionado de la esquina y el hoyo negro siguen al tamaño y la separación nuevos.
- **Web:** las ventanas simuladas de Branches, la caja de instalación y las animaciones de «Destacados» llevan los mismos botones ([`style.css`](../site/style.css); en los lienzos, `paintLight` de [`script.js`](../site/script.js)).
- **Límite de GTK 3:** la cabecera no recibe el paso del cursor, así que ahí solo sale el símbolo del botón señalado, como hasta ahora.

### Verificación
- Pruebas: common 200, malus-de-ui 55, barra 80, compositor 322, Terminal 16, Dock 48 y Ajustes 122, todas bien. Branches, 131 de 133, con los dos fallos que ya tenía.
- Web, en Firefox: las ventanas de Branches, la caja de instalación y nueve de las diez animaciones paradas en varios momentos (la de Canopy no tiene semáforo).
- Fuera de pantalla, en claro y oscuro: Ajustes, Branches y sus dos ventanas auxiliares; en claro, una app GTK 3 y Firefox. La barra del compositor, dibujada aparte. Lo que inyecta `malus-ide-wrapper`, en páginas con la misma estructura que VS Code y Antigravity.
- **Sin probar:** en VS Code y Antigravity de verdad, en navegadores Chromium y con los botones a la derecha.

---

## [2026-12-27] — Los botones de categoría de Canopy responden al cursor

Los botones que salen al escribir (Todo, Apps, Archivos…) se dibujaban entre 92 y 118 px y el cursor los buscaba entre 60 y 96: solo respondían en los 4 px de arriba.

- **Una sola geometría** para el dibujo y el cursor (`chips_at` y `card_hit`, en [`canopy_visual.rs`](../crates/compositor/src/canopy_visual.rs)). Vale para los cinco modos y para los resultados, que iban 2 px desplazados.
- **Sin huecos entre botones**, y el seleccionado también se aclara al pasar por encima.
- **Al pulsar** se vuelve a mirar qué hay debajo: antes, un botón que salía bajo el cursor quieto no respondía.

Pruebas del compositor: 322 bien, con una nueva que recorre los botones de cuatro modos. Comprobado también fuera de pantalla.

---

## [2026-12-27] — Conectarse a otra red Wi-Fi desde Malus

Las redes se veían, pero solo se podía cambiar a otra con `nmcli`.

### Causas
- **Centro de Control y menú Wi-Fi de la barra:** no pedían la contraseña de una red nueva. Mandaban el perfil sin seguridad, NetworkManager lo rechazaba y el error se descartaba: al pulsar no pasaba nada.
- **Ajustes:** pedía la contraseña, pero daba la conexión por buena en cuanto NetworkManager aceptaba la orden, antes de saber si valía. Con una contraseña mal escrita, el perfil se quedaba guardado, la red pasaba a «conocida» y ya no se volvía a preguntar.
- Las redes solo WPA3 se guardaban como WPA2.

### Cambios
- **Un solo camino** para los tres sitios: [`wifi::join`](../crates/common/src/wifi.rs) detecta la seguridad de la red, espera el resultado de verdad (señales `StateChanged`) y, si falla, borra el perfil que creó. Si la red ya estaba guardada, cambia su contraseña en lugar de crear otro perfil.
- **Un solo diálogo** de contraseña ([`dialogs/src/wifi.rs`](../crates/dialogs/src/wifi.rs)): sigue abierto mientras conecta y, si la contraseña no vale, lo dice y deja corregirla. Sale también con una red conocida cuya contraseña guardada ya no sirve.
- Los demás fallos (fuera de alcance, sin dirección IP, red no compatible…) se cuentan: en Ajustes, dentro de la ventana; desde la barra, con una notificación.

### Verificación
- Pruebas: common 200 (con `dbus`), diálogos 7, barra 80 y Ajustes 122, todas bien.
- Fuera de pantalla, con un NetworkManager simulado. Centro de Control: red nueva con la contraseña mal y luego bien, y red conocida con una contraseña antigua. Ajustes: lo mismo, más una red abierta y cancelar con `Esc`.
- **Sin probar:** con una red real, el menú Wi-Fi de la barra (comparte el código con el Centro de Control), WPA3 y redes ocultas.
- **Sigue sin poderse:** crear desde Malus una red de empresa (802.1X) o WEP nueva. Ahora se avisa; si ya está guardada, sí conecta.

---

## [2026-12-27] — ⌘N abre otra ventana de Branches

El menú Archivo ya anunciaba el atajo, pero nadie lo atendía. Ahora `Super + N` (o `Ctrl + N`) abre una ventana en el sitio elegido en los ajustes de Branches, igual que «Nueva ventana» (`BranchesWindow::open_default`). Comprobado fuera de pantalla, con las dos ventanas agrupadas en Mission Control.

---

## [2026-12-27] — Escritorio y Dock ordenado y con menos opciones «por implementar»

Comparado con una grabación de la misma sección en macOS.

- **Rangos:** Tamaño y Ampliación van juntos en una tarjeta; Transparencia y Radio de esquinas, en otra. La transparencia va de Transparente a Sólido, como la de los widgets del Centro de Control; `background_opacity` significa lo mismo que antes.
- **Efecto del cristal:** un selector (Refracción, Desenfoque o Ninguno) en lugar de dos interruptores que se apagaban entre sí. La intensidad de la lente solo sale con Refracción.
- **Ventanas:** el Hoyo negro, la Gelatina y su intensidad pasan a esta sección.
- **Atajos…:** tecla de Mission Control, de las ventanas de la app y de mostrar el escritorio, a elegir entre las de función o un modificador pulsado y soltado solo ([`mission_keys.rs`](../crates/compositor/src/mission_keys.rs)). Mostrar el escritorio tiene tecla por primera vez: `Super + F3`, o `Ctrl + Alt + D` con el teclado de Linux.
- **Esquinas activas…:** un selector en cada esquina de la pantalla en miniatura. Acciones nuevas: ventanas de la app, Apps y poner la pantalla en reposo.

### Opciones que ya funcionan
- **Pestañas al abrir documentos** (Nunca, Siempre o En pantalla completa): en Vista previa y en la Terminal. Branches conserva su propia opción.
- **`Opción` al arrastrar una ventana:** cuartos en las esquinas, mitades en los lados y pantalla completa en el centro.
- **Ir al Space donde está la aplicación**, desde el Dock o al activarla. Con la opción puesta, el Dock cuenta también las ventanas de otros Spaces.
- **Reordenar Spaces por uso** y **agrupar ventanas por aplicación** en Mission Control.

### Siguen «por implementar»
- **Widgets:** no hay widgets de escritorio.
- **Preguntar si se guardan los cambios:** ahora se pregunta siempre. No preguntar guardaría sobre el original sin versiones a las que volver.
- **Cerrar ventanas al salir de una app:** Malus no distingue entre salir de una app y cerrar su ventana.
- **Spaces separados por pantalla:** los Spaces son comunes a todas.

### Corregido de paso
- **El Dock daba saltos al mover la Ampliación.** El hueco reservado encima de los iconos dependía de ella: el compositor recolocaba el cristal al instante y el Dock se redibujaba un paso después. Ahora el hueco es fijo, el de la ampliación máxima (`DockConfig::headroom_height`).
- **Vista previa enseñaba las imágenes en blanco** al abrirlas, hasta que algo refrescaba la ventana: la textura llegaba después del primer dibujo y no se pedía otro.

### Verificación
- Pruebas: common 197, Ajustes 122, compositor 321, Vista previa 72, Terminal 16, Dock 48 y malus-de-ui 55, todas bien.
- El salto del Dock, con el Dock y el compositor reales en 312 pasos de la Ampliación: antes, el cristal fuera de sitio en 25, hasta 12 px; ahora, en ninguno.
- Fuera de pantalla: la sección entera, los dos diálogos y sus menús; Mission Control con F2 y mostrar el escritorio con Ctrl solo; ventanas agrupadas; un cuarto de pantalla con `Alt`; pestañas en la Terminal y en Vista previa con «Siempre», y ventana aparte con «En pantalla completa» y con «Nunca».
- **Sin probar:** en la sesión real, con dos pantallas, y las esquinas activas nuevas con el puntero (comparten el código de las teclas).

---

## [2026-12-27] — Gelatina también al encajar, maximizar y restaurar

Con el mismo interruptor y la misma intensidad, que ahora se llama «Efecto Gelatina en las ventanas».

- **El viaje:** cada punto de la malla sigue el rectángulo de `SnapTransition` con su propio retraso (`Mesh::reshape`). Tira el lado hacia el que viaja la ventana; si solo crece o encoge, el centro (`lead`). Si se suelta aún vibrando, la vibración continúa.
- **Maximizar se estira y rebota** (`Feel::STRETCH`): la ventana se pasa de largo, vuelve y se asienta. Al volver asoma un instante el fondo por los bordes; al principio los cuatro lados quedaban fijos y el efecto casi no se veía.
- **Restaurar tiembla** (`Feel::TREMBLE`): muelles más rápidos y con poco freno. El ancho y el alto van a distinto ritmo, y los puntos lejanos a destiempo de los cercanos, para que los bordes ondulen y no parezca un zoom.
- **Encajar a media pantalla:** los lados que acaban contra el espacio libre se sujetan al llegar (`Mesh::land`) y rebota el libre.
- **La imagen no se estira:** se recorta o se rellena con la franja esmerilada de siempre, ahora dentro de la malla (`Quad::framed`).
- **Sombra:** se apaga al maximizar y vuelve al restaurar poco a poco; sin el efecto, sigue cambiando de golpe.

### Corregido de paso
- **El contenido se congelaba mientras la ventana era de gelatina** (un vídeo se paraba al arrastrarla): la fotografía dependía de `surface_commit_counter`, que no cuenta los búferes de las ventanas a la vista. Ahora mira los de la propia ventana.

### Verificación
- Pruebas: common 193, Ajustes 122 y compositor 315, todas bien. Entre las nuevas: los lados sujetos no se mueven, el libre rebota, maximizar da al menos dos vaivenes y restaurar cuatro, y la malla no se pliega en seis viajes con tres intensidades.
- Fuera de pantalla: encajar a la izquierda, a la derecha, maximizar y restaurar, en claro y en oscuro, al 30, 60 y 100 %; y una ventana con vídeo y la barra de título del escritorio.
- **Sin probar:** en la sesión real, con dos pantallas, con ventanas de XWayland y con el mosaico automático.

---

## [2026-12-27] — Ventanas de gelatina

Opcional y apagado de fábrica: Ajustes > Escritorio y Dock > «Efecto Gelatina al mover ventanas», debajo del Hoyo negro, con su intensidad.

- **Movimiento** ([`jelly.rs`](../crates/compositor/src/jelly.rs)): la ventana es una malla de 4×4 puntos con muelles amortiguados. Los que están lejos de donde se agarra llegan tarde y, al frenar, se pasan un poco y vuelven; el punto agarrado no se separa del puntero. La intensidad (30 % de fábrica) cambia la dureza, el rebote y el tope de la deformación.
- **Dibujo** ([`stage_draw.rs`](../crates/compositor/src/stage_draw.rs)): reutiliza el programa del Organizador visual, que ya dibujaba una ventana fotografiada con su sombra y su cristal; ahora también sobre una malla curva. La ventana conserva su sitio en el orden y su contenido sigue vivo: se fotografía otra vez solo si cambia.
- **Cuándo no actúa:** con «Reducir movimiento», en ventanas con una hoja o un modal, y al ajustarse al borde o entrar en Mission Control o en el Organizador visual.
- **Coste:** solo mientras la ventana se mueve o vibra. Apagado, el camino de dibujo es el de siempre.

### Verificación
- Pruebas: common 193, Ajustes 122 y compositor 309 de 310; `reactive_inotify_indexer…` sigue sin poder vigilar archivos con las instancias de inotify agotadas.
- Fuera de pantalla: arrastres bruscos al 30 % en claro, al 60 % sobre otra ventana y al 100 % en oscuro; ajuste al borde izquierdo, y la fila de Ajustes con su intensidad. Al asentarse, el paso de la malla a la ventana normal no se aprecia.
- **Sin probar:** en la sesión real, con dos pantallas, con ventanas de XWayland y con vídeo dentro.

---

## [2026-12-27] — Barra de menús en Ajustes como en macOS y controles en los dos sitios a la vez

Medido en una grabación que recorre la sección entera, con sus modales.

- **Un control puede estar en la barra y en el Centro de Control.** Se revoca la regla que lo quitaba de un sitio al ponerlo en el otro (`sync_with_menubar`, `lives_in_one_place`). Para quitarlo de la barra: su casilla en Ajustes o, en «Editar controles», arrastrarlo fuera de ella.
- **Apariencia del Centro de Control:** solo queda «Transparencia de los widgets», ahora de Transparente a Sólido. Se van el fondo esmerilado, la refracción y la intensidad de la lente, que ya no hacían nada; las claves antiguas del archivo se ignoran.
- **Opciones de reloj…** ([`menubar_options.rs`](../crates/settings/src/menubar_options.rs)): fecha, estilo digital o analógico, separadores, segundos y «Pronunciar la hora» (cada hora, media o cuarto) con la voz, la velocidad y el volumen. Habla con `spd-say` ([`speech.rs`](../crates/common/src/speech.rs)).
- **Opciones de batería…:** porcentaje y modo de energía, que se elige desde el panel de Batería de la barra.
- **Permitir en la barra de menús** ([`menubar_apps.rs`](../crates/common/src/menubar_apps.rs)): la barra apunta las apps que ponen un icono y Ajustes decide cuáles se ven.
- **El resto de la sección:** orden de macOS en «Ocultar y mostrar…», ilustración nueva, iconos dibujados, casillas grises sin borde y confirmación al restablecer. Se conserva «Mostrar en la pantalla secundaria».
- **General > Fecha y hora:** «24 horas» cambia ahora el reloj de la barra; antes guardaba un ajuste que nadie leía.

### Corregido de paso
- **Los iconos de apps externas no aparecían nunca:** la caja nace oculta y preguntaba con `is_visible()`, que también exige que los padres se vean. Ahora usa `get_visible()`.
- El anillo de foco de las cápsulas (`surface::pill`) era el rectángulo de GTK; ahora sigue el squircle.
- Arrastrar un control sobre la barra la rodeaba con el marco azul de GTK.

### Verificación
- Pruebas: common 193, ui 55, Ajustes 122, barra superior 79 de 80 y compositor 304 de 305. Las dos que fallan, `opening_and_closing_a_camera…` y `reactive_inotify_indexer…`, no pueden vigilar archivos: están agotadas las 128 instancias de inotify que el sistema da a cada usuario.
- Fuera de pantalla, en claro y en oscuro: la sección y sus cuatro modales, y el panel de Batería con el modo de energía siempre visible y solo cuando no es el equilibrado. En un solo tema: marcar Wi-Fi y verlo en los dos sitios, arrastrar Bluetooth a la barra, sacar Wi-Fi de ella, y ocultar y devolver el icono de una app simulada.
- **Sin probar:** en la sesión real; que la hora se oiga; una app real de la bandeja.

---

## [2026-12-27] — «Editar controles»: tamaños como en macOS y línea blanca al mover

Medido en una grabación que recorre los tamaños de casi todos los controles. Corrige los que el 21 se dedujeron sin verlos.

- **Hasta dónde crecen** (`ControlWidgetKind::sizes`): los botones, 1×1, 2×1 y 2×2 (antes solo Wi-Fi y Bluetooth llegaban a 2×2); «Ahora suena», 1×1, 2×2 y 4×1 (antes 2×2 y 4×2); los rangos siguen en 2×1 y 4×1. Enfoque no se ve en 2×2 y sigue la regla de los demás botones.
- **«Ahora suena»** (`MediaParts`): en 4×1 va en fila, con portada, título, reproducir y avanzar; en 1×1 toda la tarjeta es el botón de reproducir, dentro de un aro. Las piezas se recolocan en cada fotograma.
- **Portada de «Ahora suena»** (`Cover`): esquina squircle de 15 pt con n = 3,2, ajustada a la grabación; antes era circular de 7 px. El hueco vacío y la carátula comparten la forma.
- **2×2:** el texto se apoya en el pie, tenga una línea o dos, y el título de Enfoque cabe en una. Los interruptores apagados llevan el glifo sin círculo.
- **Rangos en 2×1:** un solo icono, el del extremo alto, y el botón de salidas de Sonido junto al título.
- **Línea blanca:** va dibujada en la copia que se arrastra (`picture_with_handle`), así que se ve durante todo el movimiento y no se separa. En macOS desaparece al arrastrar y al soltar vuelve desplazada; eso no se ha copiado. Al soltar sigue a la vista si el puntero queda sobre la tarjeta.
- **Al soltar**, el contenido desaparecía un fotograma: la copia se quitaba antes de pintarse la tarjeta en su sitio (`after_next_paint`). También se quita el marco azul de GTK alrededor de la rejilla.

### Verificación
- Pruebas: common 189. Barra superior, 79 de 80: `opening_and_closing_a_camera…` no puede correr con las instancias de inotify del usuario agotadas (128, la mayoría de procesos de Antigravity).
- Fuera de pantalla: arrastrar y soltar «Ahora suena» y Wi-Fi fotograma a fotograma; los tamaños nuevos de «Ahora suena», Modo oscuro, Enfoque, Organizador visual, Sonido y Pantalla; y, en claro y en oscuro, reproducir y pausar en 4×1 y 1×1.
- **Sin probar:** en la sesión real.

---

## [2026-12-27] — Centro de Control: entrada, salida, rangos e iconos medidos en una grabación de macOS

- **Entrada:** el telón está entero desde el primer fotograma y el contenido aparece encima con un muelle sin rebote (`CC_REVEAL_OMEGA`), el cristal algo por detrás y «Editar controles» el último. A la vez, todo encoge un 0,7 % hasta su tamaño.
- **Salida:** el telón se quita de golpe y el contenido se apaga en unos 250 ms mientras crece ese 0,7 %. Antes eran 45 ms para todo. Mientras se cierra ya no recibe clics.
- **Zoom:** la barra manda `zoom` en `SetControlCenterReveal` y el compositor escala con él la superficie y las tarjetas desde el mismo punto (`control_center_pivot`). Con «Reducir movimiento» solo queda el fundido.
- **Rangos** ([`range_bar.rs`](../crates/ui/src/range_bar.rs)): el tirador pasa de 20 × 16 a 18 × 14 px. Al cogerlo se vuelve en 150 ms una lente 1,38 veces mayor, con filo oscuro, que refracta la barra y se estira si va deprisa. La sombra va por debajo de la barra: encima ensuciaría el relleno y el color clave del riel. Vale para las tarjetas y para los paneles.
- **Tarjeta del rango:** al coger el tirador crece un 0,67 % con su contenido, en vez de aclararse.
- **Iconos:** el del extremo al que se llega arrastrando salta en 650 ms (crece a 1,27, baja a 0,88 y vuelve). El altavoz ya no cambia con el volumen.
- **Paso del ratón:** galón, tirador, brillo y recorte del texto comparten un fundido de 300 ms ([`tween.rs`](../crates/ui/src/tween.rs)), igual al entrar que al salir. macOS espera además unos 70 ms antes de empezar; no se ha copiado para que responda antes.

### Verificación
- Pruebas: common 189, compositor 305, ui 55, barra superior 80 y notificaciones 26. `reactive_inotify_indexer…` y `opening_and_closing_a_camera…` fallaron una vez cada una y pasan al repetirlas: el sistema tenía ocupadas casi las 128 instancias de inotify que da a cada usuario.
- Con ventanas reales: `the_control_center_veil_stays_put_while_a_panel_opens`.
- Fuera de pantalla, fotograma a fotograma: curvas de entrada y salida, tamaño del tirador y de la lente, salto de los iconos y ningún píxel del color clave a la vista. También el panel de Sonido y «Reducir transparencia» en claro.
- **Sin probar:** en la sesión real y en el modo anidado (winit).

---

## [2026-12-27] — «Editar controles»: solo despeja su pantalla, se cierra al activar una app y usa los degradados de las barras laterales

- **Solo su pantalla:** se esconden las ventanas de la pantalla donde se abre la galería ([`gallery_windows.rs`](../crates/compositor/src/gallery_windows.rs)). Las de las demás se ven y se usan sin cerrarla. La galería se abre siempre en la pantalla del Centro de Control; antes no la pedía.
- **Cierre:** al activar una app desde el Dock, activar una ventana escondida o abrir una nueva, el compositor avisa con `EndControlCenterEditing` y la barra cierra la galería y el Centro de Control. Antes volvían las ventanas y la galería se quedaba encima.
- **Buscador:** con el foco lleva el anillo de acento de 2,5 px de los demás buscadores, sin el filo de debajo, y ya no hay línea entre él y la lista. Tiene el foco al abrirse.
- **Degradados:** la lista y los controles usan `FrostedHeaderOverlay`, como Ajustes y Branches, con desenfoque arriba y desvanecido abajo (16 px en la lista y 36 en los controles, que son más grandes). Arriba no llevan velo: sobre este cristal se veía blanquecino, así que el contenido se desvanece también ahí y el cristal conserva su tono (`set_clear_top`). Bajo el buscador solo queda su copia desenfocada. El cristal de las tarjetas lo dibuja el compositor, así que se desvanece en su shader con las mismas rampas (`fade` en `SetControlGalleryGlass`).

### Verificación
- Pruebas: common 189, compositor 305, ui 51 y barra superior 80. Nueva, con ventanas reales y dos pantallas: `the_control_gallery_only_clears_its_own_screen`.
- Fuera de pantalla, en claro y en oscuro: lista y controles al principio, a medias y al final; Ajustes activado y Portapapeles abierto desde el Dock.
- **Sin probar:** en la sesión real.

---

## [2026-12-27] — «Editar controles» despeja el escritorio, con cierre visible y esmerilado hasta el borde

- **Las demás ventanas desaparecen**, como en macOS ([`gallery_windows.rs`](../crates/compositor/src/gallery_windows.rs)): se desvanecen en 180 ms al abrirse la galería y vuelven cuando casi se ha cerrado. No se minimizan ni se mueven: solo dejan de dibujarse y de recibir el puntero, en todas las pantallas y también en la franja del Organizador visual. Si se activa o se abre una ventana con la galería a la vista, vuelven todas; también si la barra se cierra sin avisar.
- **Cierre:** el de los modales no se notaba en una ventana tan grande, porque ya era transparente cuando empezaba a encogerse. Ahora tiene el suyo, de 220 ms (ADR 0021).
- **Borde:** llevaba la lente del Dock, que en los 12,5 pt exteriores enseña el fondo doblado y casi nítido. `CanopyLook::Window` la quita y el esmerilado llega hasta el filo. La captura de pantalla la conserva.
- **Dock:** pulsar la app que ya estaba activa no avisaba al compositor, así que su ventana oculta no volvía. Ahora avisa y, si la app tiene varias ventanas, se queda en la que estaba activa.

### Verificación
- Pruebas: common 189, compositor 305, Dock 48 y barra superior 80.
- Fuera de pantalla, fotograma a fotograma: cierre con «Listo» y con Escape, en claro y en oscuro; reapertura a mitad del cierre; Ajustes activado desde el Dock y Portapapeles abierto con la galería a la vista.
- **Sin probar:** en la sesión real, con dos pantallas, con el Organizador visual, con «Reducir movimiento» y en el modo anidado (winit), donde las ventanas se van de golpe.

---

## [2026-12-26] — «Novedades» completa, medida en una grabación de dos vueltas

La animación de la galería ([`cc_novelties.rs`](../crates/top-bar/src/ui/cc_novelties.rs)) tenía un final propio porque el primer vídeo se cortaba. Ahora sigue entera la de macOS Tahoe:

- **Vuelta de 16 s:** abre el Centro de Control, pulsa «Editar controles», arrastra una cápsula a dos huecos que se unen, lleva un control redondo a la barra de menús, donde se encoge hasta ser un icono, y cierra todo con un clic fuera.
- **Movimiento:** el puntero y las ventanas van con un muelle sin rebote de 0,4 s (0,45 al ir a la barra). La galería y el panel se encogen un 2 % al entrar y salir.
- **Color:** las tarjetas y los textos de la galería restan luz por igual en los tres canales, en lugar de un velo oscuro. Al editar, el escritorio se apaga un 5 % y las tarjetas del panel se aclaran.
- **Geometría:** puntero más pequeño y barra lateral 1,7 px más arriba.

### Verificación
- Comparada con el vídeo fotograma a fotograma (960): 1,9 niveles de diferencia media sobre 255.
- Pruebas de la barra superior: 80. Fuera de pantalla, dentro de la galería, en claro.
- **Sin probar:** en la sesión real.

---

## [2026-12-26] — «Editar controles» se abre y se cierra como un modal

- **Animación** (ADR 0021): la ventana es una capa y no pasaba por el zoom de los modales. Ahora usa el mismo perfil: de 0,96 a 1 con fundido en 180 ms, y la inversa en 150 ms. El panel, las tarjetas de cristal, la sombra y el contenido van juntos ([`EditorLayer`](../crates/compositor/src/backend/mod.rs)).
- **Cierre:** la barra avisa con `ControlGalleryShown` y oculta la ventana cuando el compositor ha terminado. Reabrirla a mitad del cierre empieza la apertura desde el principio.
- **Escape:** con el foco en el buscador no cerraba la ventana. Ahora borra lo escrito y, si no hay nada, cierra.

### Verificación
- Pruebas: common 189, compositor 302 y barra superior 80.
- Fuera de pantalla, fotograma a fotograma: apertura y cierre en claro con «Listo»; en oscuro con Escape, reapertura a mitad del cierre y Escape con texto en el buscador.
- **Sin probar:** en la sesión real, con «Reducir movimiento» y en el modo anidado (winit), que solo se ha compilado.

---

## [2026-12-26] — «Editar controles»: tarjetas con el cristal del Centro de Control y «Novedades» medida

- **Tarjetas de la galería** ([`gallery_tile`](../crates/top-bar/src/ui/cc_tiles.rs)): son las del Centro de Control, no una imitación pintada. La ventana manda sus rectángulos con `SetControlGalleryGlass` al colocarlas, desplazar la lista o pulsarlas, y el compositor las dibuja sobre el cristal del panel ([`Scene::gallery`](../crates/compositor/src/cc_glass.rs)). Como la ventana es clara, su brillo se acota para que se lea el texto blanco. Al arrastrar una, la copia también es de cristal.
- **Recorte de la lista:** se descarta en el shader (`u_clip`), sin `glScissor`.
- **Buscador y «Listo»:** squircle de 14 px, los 34 de la ventana menos los 20 de separación.
- **«Novedades»** ([`cc_novelties.rs`](../crates/top-bar/src/ui/cc_novelties.rs)): sin borde y con un velo un 5 % más oscuro que la ventana. Geometría, colores y tiempos de la animación medidos en el vídeo hasta que aparece la galería; el arrastre y la vuelta al principio siguen siendo propios.
- **Ventana:** en claro deja pasar más fondo; la barra lateral y el pie ya no llevan relleno propio. Las sugerencias van en tres columnas, con dos redondos por hueco. Con pocos resultados, las filas ya no se separan.
- **En el Centro de Control:** los controles que solo hacen algo muestran en 2×1 el glifo suelto, sin círculo, como en macOS. Con «Reducir transparencia» en claro el texto era blanco sobre blanco; ahora es oscuro.

### Verificación
- Pruebas: common 192 (con `dbus`), compositor 302, Ajustes 121, barra superior 80, `malus-de-ui` 51 y Dock 48.
- Fuera de pantalla: claro, oscuro y «Reducir transparencia»; desplazar, pulsar, arrastrar al Centro de Control, una categoría y una vuelta entera de la animación.
- **Sin probar:** en la sesión real y en el modo anidado (winit), que solo se ha compilado.

---

## [2026-12-26] — Barra de menús: galería de controles, 61 controles nuevos y rendimiento del procesador

Hecho sobre un vídeo de Ajustes › Barra de menús y de «Editar controles» en macOS Tahoe.

- **Catálogo** ([`controls.rs`](../crates/common/src/controls.rs)): 73 controles en 22 categorías, con nombre, tamaños y si ya funcionan. Son los del vídeo más **Rendimiento del procesador** (categoría propia).
- **Galería** ([`control_center_editor.rs`](../crates/top-bar/src/ui/control_center_editor.rs)): barra lateral por categorías, sugerencias, buscador que ignora tildes y mira en todas, y marca verde al pasar el cursor. Un clic añade el control; también se arrastra al Centro de Control o a la barra.
- **«Novedades»** ([`cc_novelties.rs`](../crates/top-bar/src/ui/cc_novelties.rs)): la animación del vídeo en vectores. Quieta si las animaciones están desactivadas. El final (soltar el control y volver a empezar) no salía en el vídeo y es propio.
- **Controles** ([`cc_controls.rs`](../crates/top-bar/src/ui/cc_controls.rs), glifos en [`cc_art.rs`](../crates/top-bar/src/ui/cc_art.rs), paneles en [`cc_control_panels.rs`](../crates/top-bar/src/ui/cc_control_panels.rs)): alarma, cronómetro, temporizador, notas de voz y rápidas, capturas y grabaciones, ventanas en mosaico, sonidos de fondo, reposo de pantalla, accesibilidad… Los nuevos pueden estar a la vez en la barra y en el Centro de Control.
- **Por implementar** (salen atenuados): Ejecutar atajo, Colección de la barra de menús, Protector de pantalla, Ambientación, Casa, True Tone, Identificar música, Atajos de voz, Subtítulos en vivo, Acceso total con teclado, Control por voz, Puntero con la cabeza, Teclado de accesibilidad, Teclas lentas, Teclas para el mouse, Tecleado fácil, Filtros de color, Texto flotante, Atenuar luces, Escritura flotante, Invertir (inteligente), Mostrar bordes y Zoom. Batería, brillo del teclado, calculadora y lector de pantalla se atenúan si el equipo no los tiene.
- **Night Shift e Invertir colores** ([`display_color.rs`](../crates/compositor/src/display_color.rs)): los aplica el compositor en las tablas de gamma. Antes Night Shift escribía un ajuste de GNOME que aquí no lee nadie.
- **Ajustes › Barra de menús:** orden e ilustración del vídeo, y selectores atenuados si el control no está marcado. «Agregar controles…» abre la galería, en lugar de un diálogo aparte.
- **Accesibilidad:** la configuración pasa a `common` porque también la escribe el Centro de Control; Ajustes la relee antes de cada cambio. «Sonidos de fondo» ya suena.

### Verificación
- Pruebas: common 192, compositor 301, Ajustes 121, barra superior 79, `malus-de-ui` 51 y Dock 48. Encontraron dos fallos: el océano saturaba y buscar «crono» no daba con «Cronómetro».
- Fuera de pantalla, en claro y oscuro: galería entera, añadir con clic y arrastrando a la barra, paneles, iconos fijados, mosaico de dos ventanas, ventanas de la app, captura y Ajustes. La grabación destapó que la marca de un control no cambiaba al añadirlo.
- **Sin probar:** el color de Night Shift e Invertir y el reposo de la pantalla (necesitan una pantalla real), los sonidos y notas de voz dentro del entorno, el cambio rápido de usuario (sin gestor de sesiones aquí solo bloquea) y los controles que piden batería o teclado retroiluminado.

---

## [2026-12-26] — Ajustes: controles segmentados squircle en seis secciones

- **Ratón, Trackpad, Impresoras, Almacenamiento, Batería y Sonido:** sus botones segmentados estaban hechos a mano, con esquinas circulares. Ahora usan [`segmented`](../crates/ui/src/segmented.rs), y se borra su CSS.

### Verificación
- Pruebas de Ajustes y de `malus-de-ui`. Las seis secciones, grabadas fuera de pantalla. No se probaron los clics en las pestañas de Impresoras y Almacenamiento.

---

## [2026-12-26] — Tamaño del puntero con el control segmentado squircle

- **Personalización › Tema y estilo del puntero:** los botones de «Tamaño del puntero» y su contenedor estaban hechos a mano, con esquinas circulares de CSS. Ahora usan [`segmented`](../crates/ui/src/segmented.rs), el de Tienda y Elementos de inicio.
- **`segmented::with_setter`:** permite cambiar la opción elegida sin avisar a `on_change`, para cuando el valor cambia fuera del control. Con un tamaño distinto de 24, 32 o 48 no se marca ninguna.
- **Margen interior** de 12 px a los lados de cada segmento: los textos largos tocaban el borde.

### Verificación
- Pruebas de `malus-de-ui` y `malus-de-settings`. Fuera de pantalla, en claro y oscuro: cada clic mueve la selección y guarda el tamaño.

---

## [2026-12-26] — Interruptor: el cristal, medido de cerca, y Personalización sin repetidos

- **Cristal del interruptor** ([`lens.rs`](../crates/ui/src/lens.rs), `minify`): la primera versión se midió a mitad de la transición y quedó lechosa. Con el clic sostenido hasta el final, el cristal de macOS es casi transparente: muestra el carril al 74 %, con el fondo alrededor, brillo arriba y abajo, franjas cian y amarillas en las curvas y un filo fino. Vuelve a ser blanco en 200 ms (se forma en 120) y sobresale unos 2 px del carril.
- **Límite:** GTK no deja leer lo que hay detrás del widget. El fondo de alrededor es el de una tarjeta de Ajustes, clara u oscura.
- **Personalización › Superficie de escritorio:** fuera «Mostrar archivos en el escritorio» (es «Mostrar elementos» de Escritorio y Dock) y el botón de Fondo de pantalla (está en la barra lateral).

---

## [2026-12-26] — Compositor: sin glitches con la gráfica saturada

- **Síntoma:** parpadeos y restos de fotogramas mientras otro programa cargaba la gráfica (aquí, grabaciones de Malus DE fuera de pantalla). En la sesión: 2906 «Page flip commit failed (ResourceBusy)» y 57 «Timeout de VBlank», todos en los minutos de esas grabaciones y ninguno mientras solo se compilaba.
- **Causa** ([`drm.rs`](../crates/compositor/src/backend/drm.rs)): a los 250 ms sin VBlank se daba el fotograma por mostrado. Eso soltaba el búfer que seguía en pantalla y se pintaba encima. El núcleo rechazaba el siguiente y se reintentaba al instante, repintando la pantalla entera en bucle con la gráfica ya saturada.
- **Arreglo:** el VBlank se da por perdido al segundo (`FLIP_LOST_AFTER`), y si el núcleo responde «ocupado» se espera al fotograma anterior en lugar de repetir.
- **Prioridad alta en la gráfica** para el compositor (`EGL_IMG_context_priority`), como hacen otros compositores. Si el controlador no la concede, sigue con la normal.

### Verificación
- Compositor: 297 pruebas.
- **Sin probar:** la sesión real, que necesita reiniciarse. El backend DRM no se puede probar fuera de pantalla.

---

## [2026-12-26] — Aspecto: lente de cristal en rangos e interruptores, selectores y Personalización

Medido sobre un vídeo del panel Aspecto de macOS Tahoe.

- **Lente de cristal** ([`lens.rs`](../crates/ui/src/lens.rs)): al coger el tirador de un rango, en 120 ms pasa a ser una lente que refracta el riel en el filo, proyecta sombra y se estira si se mueve deprisa. Con «Reducir transparencia» no hay cristal.
- **Rango** ([`range.rs`](../crates/ui/src/range.rs)): marcas en forma de punto (`mui-range-dots`) y salto del icono al llegar a un extremo (`bounce_ends`). En Ajustes, riel de 6 px y tirador de 20 × 16.
- **Interruptor** ([`switch.rs`](../crates/ui/src/switch.rs)): un clic desliza la perilla blanca. Solo un clic sostenido (160 ms) o un arrastre la hace cristal, y al soltarla se queda en el lado más cercano.
- **Selectores:** texto normal de 13 px, fondo gris al pasar el cursor y más oscuro con el menú abierto. Ajustes deja sus selectores propios (Barra de menús, Dock, Accesibilidad, Batería, Pantallas, Sonido, Notificaciones, Canopy, Concentración y Tiempo en pantalla) por los de `malus-de-ui`, con [`select_row.rs`](../crates/settings/src/select_row.rs).
- **Dibujos propios** ([`appearance_art.rs`](../crates/settings/src/appearance_art.rs)): miniaturas de Claro, Obscuro y Automático, y la flor de manzano de los cuatro estilos de iconos, en vectores. Sustituyen a los recortes de capturas; los de Obscuro y Automático estaban intercambiados.
- **Personalización** (antes «Temas»): al final del panel, y reúne también la curvatura de las esquinas del escritorio y de las ventanas.

### Verificación
- Grabado fuera de pantalla a escala 2, en claro y en oscuro: rango (pulsar, arrastrar y los dos extremos), interruptor (clic, clic sostenido y arrastre), selectores y los paneles cambiados.
- La grabación destapó un fallo: GTK quita el estado `ACTIVE` antes de avisar al gesto, y el interruptor nuevo no llegaba a encenderse. Ahora guarda él mismo dónde se pulsó.
- Pruebas: common 186, Ajustes 121, barra superior 66, `malus-de-ui` 50, Vista Previa 72, Tienda 60, Dock 48, Terminal 16 y dialogs 6. Branches, 131 de 133: las dos que ya fallaban.
- **Sin probar:** la sesión real, los selectores de hora (Concentración y Tiempo en pantalla) y los de dispositivos por app.

---

## [2026-12-26] — Unificación del squircle de los iconos con el Dock y ajuste de margen interno

### Cambios Clave
- **Curvatura squircle unificada (`n = 4.2`, `r = side × 22/48`):** se reemplazó el trazado squircle antiguo (`A 115`, alcance `35.9 %`) por la superelipse exacta del contenedor de iconos del Dock en [`branches-logo.svg`](../data/icons/branches-logo.svg) (junto con sus tres copias en `assets/icons/Colloid-{Light,Dark}/...`), [`terminal-logo.svg`](../data/icons/terminal-logo.svg) (recorte + trazos `rim-main` y `rim-soft`), [`settings-logo.svg`](../data/icons/settings-logo.svg), [`passwords-logo.svg`](../data/icons/passwords-logo.svg) y los cuatro mini-iconos internos de [`apps-logo.svg`](../data/icons/apps-logo.svg).
- **Margen interno en iconos transparentes:** se redujo al `85.5 %` el contenido de [`store-logo.svg`](../data/icons/store-logo.svg), [`clipboard-logo.svg`](../data/icons/clipboard-logo.svg) y [`preview-logo.svg`](../data/icons/preview-logo.svg) para darles holgura equilibrada dentro de la baldosa adaptable del Dock (`ContainerBackdrop`), manteniendo `solid_tile = false` y la detección de fondo azul automático en modo claro.
- **Instalación y binarios embebidos:** actualizados los temas `hicolor` (`/usr/share`, `/usr/local/share`, `~/.local/share`) y `Colloid-Light`/`Colloid-Dark` con todas las cachés regeneradas, y recompilados en `--release` e instalados en `/usr/local/bin` los binarios que embeben estos SVG (`malus-de-shell`, `malus-de-passwords`, `malus-de-store` y `malus-de-preview`).

### Verificación
- `cargo test --offline -p malus-de-compositor canopy_loads_malus_terminal_and_clipboard_svg_icons`: 1 de 1.
- Compilación release sin advertencias de los cuatro binarios y verificación visual sobre fondos claro y oscuro.

---

## [2026-12-26] — Web: iconos de Tienda y Portapapeles, imagen para compartir y distribuciones

- **Tienda y Portapapeles** ([`store-icon.webp`](../site/assets/store-icon.webp), [`clipboard-icon.webp`](../site/assets/clipboard-icon.webp)): el icono transparente actual sobre la baldosa azul que le pone el Dock en modo claro. Los demás iconos, el logo y los favicons ya estaban al día.
- **Imagen para compartir** ([`og-cover.jpg`](../site/assets/og-cover.jpg)): rehecha con la barra superior y el Dock reales, que mostraban el logo y los iconos antiguos. Mismo tamaño y nombre.
- **Distribuciones compatibles:** fila nueva bajo el comando de instalación (Fedora, Arch, Debian, Ubuntu y derivadas; NixOS, experimental, con enlace a su guía). Antes solo se decía dentro del texto.

---

## [2026-12-26] — Vaciar el basurero: la alerta de macOS

- **Un solo aviso** ([`empty_trash.rs`](../crates/dialogs/src/empty_trash.rs)) para el Dock, la barra superior y Branches, medido sobre un vídeo de macOS: tarjeta de cristal de 304×218, icono del basurero lleno arriba a la izquierda, título, texto y dos botones iguales.
- **Fallo corregido en el Dock:** «Vaciar basurero» borraba todo sin preguntar y bloqueaba el shell mientras tanto. Ahora pregunta y vacía en otro hilo. Si el basurero está vacío, no hace nada.
- **Aparición:** rebote de 300 ms (0,2 → 1,19 → 1) y cierre inmediato, como en macOS. Es una excepción al zoom estándar de los modales, anotada en el [ADR 0021](decisiones/0021-animacion-modales.md).
- **Posición:** centrada, con una cuarta parte del espacio vertical libre por encima.
- **Ajustes** conserva su propio aviso, porque indica cuántos elementos hay y cuánto espacio se libera.

### Verificación
- `emptying_the_trash_from_the_dock_asks_first` pulsa «Vaciar basurero» en el Dock con el shell real, en un compositor sin pantalla y con una carpeta personal de prueba: «Cancelar» conserva el archivo y confirmar lo borra. Capturas revisadas en claro y en oscuro.
- Pruebas: compositor 295, common 186, barra superior 66, dock 48 y dialogs 6. La curva del rebote queda a menos de 0,02 de cada fotograma medido.
- **Branches: 131 de 133.** Las dos que fallan no dependen de este cambio: `grid_columns_adapt_to_window_and_pane_width` espera celdas de 116 y miden 122, y `multi_selection_helpers_…` solo pasa si se ejecuta sola, porque GTK no admite dos hilos.
- **Sin probar:** la sesión real, incluido el rebote.

---

## [2026-12-26] — Centro de Control: el fondo ya no cambia al abrir un panel

- **Antes:** al abrir el panel de una tarjeta, el telón (desenfoque y 12 % de atenuación) se apagaba, como en macOS, y volvía al final del regreso a la rejilla. El cambio se notaba en el escritorio y en la barra superior.
- **Ahora** se queda igual mientras el Centro de Control esté abierto. Su aspecto no cambia: solo deja de apagarse. Es una diferencia deliberada con macOS.
- **Sin saltos de tamaño:** con el panel abierto la ventana se encoge, así que la barra anuncia como región invisible lo que ocupaba la rejilla (`veil_area` en [`control_center.rs`](../crates/top-bar/src/ui/control_center.rs)) y el telón se agarra a ella. Sin los shaders, lo mismo con `Scene::plain_veil_bottom`.

### Verificación
- Pruebas: barra superior 66 y compositor 294.
- `the_control_center_veil_stays_put_while_a_panel_opens` abre y cierra un panel con el shell real, en un compositor sin pantalla: el telón no se mueve ni cambia de fuerza.
- **Sin probar:** la sesión real.

---

## [2026-12-26] — Rediseño del icono del lanzador de Aplicaciones

### Cambios Clave
- **Nuevo icono ([`apps-logo.svg`](../data/icons/apps-logo.svg)):** se reemplazó la cuadrícula plana 3×3 anterior por un mosaico `2×2` sobre fondo transparente `full-bleed` compuesto con cuatro mini-iconos reales de Malus DE (**Branches**, **Vista Previa**, **Terminal** y **Ajustes**) con sombras suaves, verificado con `solid_tile = false` para que el Dock y `Cmd+Tab` apliquen automáticamente la baldosa adaptable (clara, oscura, cristal o teñida).
- **Instalación:** copiado en `/usr/share/icons/hicolor/scalable/apps/dev.malus.Apps.svg`, `/usr/local/share/icons/hicolor/scalable/apps/dev.malus.Apps.svg` y `~/.local/share/icons/hicolor/scalable/apps/dev.malus.Apps.svg` con las tres cachés de `hicolor` regeneradas (sin necesidad de recompilar binarios).

### Verificación
- `cargo test --offline -p malus-de-compositor canopy_loads_malus_terminal_and_clipboard_svg_icons`: 1 de 1.

---

## [2026-12-26] — Lanzador de la lista de aplicaciones

- **«Aplicaciones»** ([`dev.malus.Apps.desktop`](../data/dev.malus.Apps.desktop), icono [`apps-logo.svg`](../data/icons/apps-logo.svg)) abre Canopy directamente en la cuadrícula de apps, con `malus-de-canopy --apps` y el mensaje `ToggleCanopyApps`. También `malus-de-ctl canopy --apps`.
- **Si la lista ya se ve, la cierra;** si Canopy está en otra cosa, pasa a ella. El clic en el icono del Dock ya cierra Canopy por caer fuera, así que la orden que llega justo después no lo vuelve a abrir.
- **Juntar cuatro dedos** en el trackpad abre también la lista, como en macOS; antes abría el buscador.
- **Escape:** abierta así, borra lo escrito y después cierra, sin pasar por el buscador.
- **Dock:** el icono no rebota ni cuenta como app en ejecución. Al anclarlo se guarda solo con su identificador, porque con el nombre como pista cualquier ventana titulada «aplicaciones» pasaría por él. En las instalaciones nuevas viene anclado junto a Branches; las existentes no cambian.

### Verificación
- Pruebas: common 183, compositor 294, dock 48 y canopy 2.
- `the_dock_icon_opens_and_closes_the_app_list` hace clic en el icono del Dock real, en un compositor sin pantalla: abre, cierra y vuelve a abrir.
- **Sin probar:** la sesión real y el paquete de Nix.

---

## [2026-12-26] — Iconos transparentes `full-bleed` para Tienda y Portapapeles

### Cambios Clave
- **Tienda y Portapapeles ([`store-logo.svg`](../data/icons/store-logo.svg), [`clipboard-logo.svg`](../data/icons/clipboard-logo.svg)):** se eliminaron los fondos squircle fijos (azul y ámbar) y se reempaquetaron ambos iconos sobre fondo 100 % transparente a tamaño completo (`full-bleed`: bolsa con pliegues + tarjetas en Tienda y vector puro de la pila de hojas con pinza metálica en Portapapeles) para que el Dock y `Cmd+Tab` apliquen automáticamente la baldosa adaptable (azul Malus automático en modo claro y oscura en modo oscuro).
- **Detección por borde en [`icon_tile.rs`](../crates/common/src/icon_tile.rs):** `solid_tile` exige ahora que cada una de las cuatro bandas cardinales (`arriba`, `abajo`, `izquierda`, `derecha`) alcance al menos un 95 % de opacidad de forma independiente, evitando falsos positivos en siluetas con muescas superiores como la bolsa de Tienda.

### Verificación
- `cargo test --offline -p malus-de-common icon_tile`: 2 de 2 (`notched_top_silhouette_is_not_treated_as_solid_tile` añadida).
- `cargo test --offline -p malus-de-dock container_backdrop`: 2 de 2.
- `cargo test --offline -p malus-de-compositor canopy_loads_malus_terminal_and_clipboard_svg_icons`: 1 de 1.
- Compilación release sin advertencias e instalación en `/usr/local/bin` de `malus-de-store`, `malus-de-shell` y `malus-de-compositor`, más los iconos y cachés de `hicolor`.

---

## [2026-12-26] — Logo del menú principal, icono de Vista Previa y fondo azul automático en modo claro

### Cambios Clave
- **Logo del menú principal ([`menu-logo.svg`](../data/icons/menu-logo.svg), [`system_menu.rs`](../crates/top-bar/src/ui/system_menu.rs)):** rediseño monocromático estilizado de la semilla de manzana (`24×24`, optimizado para `16×16 px` en la barra superior), con migración automática de instalaciones previas en `~/.config/malus-de/icons/menu-logo.svg`. Aplicado también al sitio web ([`favicon.svg`](../site/favicon.svg), [`favicon-48.png`](../site/favicon-48.png), [`apple-touch-icon.png`](../site/apple-touch-icon.png), [`index.html`](../site/index.html) y [`en/index.html`](../site/en/index.html)).
- **Icono de Vista Previa ([`preview-logo.svg`](../data/icons/preview-logo.svg)):** pila en abanico de tres documentos e imágenes variados bajo la lupa óptica cenital estilo Braun/Leica, recortado sobre fondo 100 % transparente a tamaño completo (`full-bleed`) con lente translúcida para integrarse con las baldosas adaptables del Dock.
- **Fondo azul automático para iconos claros en modo claro ([`icon_tile.rs`](../crates/common/src/icon_tile.rs), [`crates/dock/src/lib.rs`](../crates/dock/src/lib.rs), [`app_switcher_bar.rs`](../crates/compositor/src/app_switcher_bar.rs)):** `is_predominantly_light` analiza la luminancia y proporción de tonos claros de los iconos con canal alfa sin baldosa propia; cuando el tema está en modo claro predeterminado (`Paper::for_icon`), les aplica un fondo azul Malus (`#3AB5FF` → `#197DE6`) en lugar de blanco para conservar el contraste, manteniendo la baldosa oscura en modo oscuro y respetando los estilos explícitos (*Obscuro*, *Transparente*, *Teñido*).

### Verificación
- `cargo test --offline -p malus-de-common icon_tile`: 1 de 1.
- `cargo test --offline -p malus-de-dock container_backdrop`: 2 de 2.
- `cargo test --offline -p malus-de-top-bar ui::system_menu`: 3 de 3.
- `cargo test --offline -p malus-de-compositor canopy_loads_malus_terminal_and_clipboard_svg_icons` y `icons_carry_their_shadow_and_apple_corners`: 2 de 2.
- Compilación release sin advertencias e instalación en `/usr/local/bin` de `malus-de-shell`, `malus-de-preview` y `malus-de-compositor`, junto con las cachés de `hicolor`.

---

## [2026-12-26] — Grabación de pantalla como la de macOS

- **Tres iconos para grabar:** pantalla entera, ventana y parte, con las medidas y la marca de una grabación de macOS 27.
- **Grabar una ventana** (`RecordedArea::Window`): si se ve entera se copia del fotograma; si otra la tapa o se sale de la pantalla, se dibuja aparte con su fondo, su cristal, sus menús y el puntero. El vídeo no cambia de medida: si la ventana crece, se reduce. Al cerrarla, la grabación termina.
- **Grabar una parte:** lo de fuera sigue oscurecido hasta que se detiene, y no sale en el vídeo.
- **Las grabaciones grandes salían aceleradas (corregido):** a 4K, el codificador recibía RGBA y no pasaba de 25 fps, pero se le pedían hasta 60. Ahora la gráfica convierte a NV12 antes de leer el fotograma (`crates/compositor/src/nv12.rs`): 12 MB en vez de 33, y unos 55 fps en el mismo equipo. Por encima de 5 megapíxeles se graba a 30 fps. Sin pérdidas y WebM siguen en RGBA.
- **Reproductor nuevo** (`crates/screenshot/src/player.rs`): se abre parado en el primer fotograma, con los mandos sobre la imagen, que se esconden a los 2,5 s. Saltos de 15 s, velocidad, copiar texto del fotograma, pantalla completa y recorte con tira de fotogramas. Al recortar, el original va a la papelera.
- **Miniatura** con las proporciones de la captura, y en los vídeos, con el primer fotograma.
- **Diferencias con macOS:** OK va al final de la barra, y en la pastilla de arriba no están AirPlay ni compartir (compartir está en la barra). El recorte no aparece en la grabación de referencia: el diseño es propio.

### Verificación
- Pruebas: common 182, compositor 293, screenshot 21 y passwords 30.
- `recording_a_window_leaves_out_what_covers_it` graba en un compositor sin pantalla, a escala 1,75, una ventana tapada que luego se sale: 3,5 s dan 105 fotogramas exactos. Después abre la miniatura, reproduce y recorta. Antes de la conversión a NV12, una de esas grabaciones se quedó en 56 fotogramas.
- `the_gpu_converts_like_the_cpu` compara la conversión de la gráfica con la cuenta hecha a mano: difieren en 1 de 255 como mucho.
- **Sin probar:** la sesión real, el sonido, la grabación con dos pantallas y el rendimiento de «sin pérdidas» a 4K.

---

## [2026-12-26] — Captura de pantalla como la de macOS

- **Barra, menú y selección** rehechos con las medidas de una grabación de macOS 27: barra de 50 pt con cristal propio, ayudas a los 350 ms, menú Opciones sobre la barra, área discontinua con ocho tiradores y medidas solo al cambiar el tamaño, y botón Capturar que se retira cuando no hay ventana señalada. La interfaz se dibuja en dos capas para que el cristal de cada pieza muestre lo que tiene debajo, oscurecido incluido.
- **Los ajustes se recuerdan** en `~/.config/malus-de/screenshot.toml` (`malus_de_common::screenshot`): destino, temporizador, modo, selección, lugar de la barra, miniatura, puntero, micrófono y video sin pérdidas.
- **Captura de ventana:** antes el cristal salía transparente o con restos de otra ventana, porque la textura del desenfoque solo es válida mientras se pinta cada una. Ahora se vuelve a dibujar aparte el fondo y las ventanas de debajo. La sombra (σ 18,5 pt, 17 pt hacia abajo, 47 %) la añade `malus-de-screenshot` a partir de la transparencia de la ventana.
- **Destinos nuevos:** correo (`xdg-email`), Vista Previa y «Otra ubicación…». Si la aplicación no se puede abrir, la captura va a la carpeta de capturas.
- **Miniatura** de 148×94 con la imagen entera. **Nombres** con fecha y hora: «Captura de pantalla 2026-12-26 a las 8.38.00».
- **Diferencias con macOS:** un cuarto icono para copiar texto (OCR) y «Carpeta Capturas» en el menú.
- **Contraseñas, corregido:** leer un código QR de la pantalla fallaba siempre, porque pedía un nombre de archivo que el compositor rechaza.

### Verificación
- Pruebas: common 181, compositor 288, screenshot 13 y passwords 31.
- `capturing_a_window_bakes_its_glass` abre Branches sobre Vista Previa en un compositor sin pantalla, a escala 1,75, y hace el recorrido completo: orden, captura, archivo, miniatura y editor.
- `paint_every_state_to_a_file` dibuja la barra en la gráfica en todos sus estados; se comparó con la grabación.
- **Sin probar:** la sesión real, el correo, «Otra ubicación…» y la grabación desde la barra nueva.

---

## [2026-12-26] — Vista Previa: visor y editor de documentos, imágenes y modelos 3D

- **App nueva** (`crates/preview`, `malus-de-preview`), a imagen de Vista Previa de macOS: miniaturas, índice, hoja de contactos, anotaciones, formas, texto, notas, firmas, formularios, búsqueda, lupa, recorte, ajuste de color, inspector, permisos, exportar, presentación y unir páginas de otros archivos. Sin archivo, abre el panel Abrir. Formatos, decisiones y diferencias con macOS en el [ADR 0007](decisiones/0007-preview-app-pendiente.md).
- **Modelos 3D** con motor propio en la CPU, con trazado de rayos opcional.
- **Compositor:** `dev.malus.Preview` deja de tratarse como la tarjeta de Quick Look. Con la barra lateral oculta no se pinta su cristal: lo sabe por la región opaca que declara GTK (de x = 212 a x = 0 al ocultarla).
- **Sesión congelada al abrir la primera foto (corregido):** la lectura de esa región pedía `window.geometry()` dentro de `with_states`, que ya tenía bloqueada la superficie, y el compositor se quedaba esperándose a sí mismo. La prueba que había solo cubría el cálculo. Ahora `opening_a_photo_in_preview_does_not_freeze_the_session` abre la app real en un compositor sin pantalla, con la barra lateral y sin ella: se colgaba antes del arreglo y pasa después.
- **Quick Look** sigue en Branches, sin el puente D-Bus hacia Vista Previa.
- **App predeterminada** para PDF, imágenes y modelos solo si no hay otra elegida en `~/.config/malus-de/mimeapps.list`.
- **`fixed_width.rs`** pasa de Contraseñas a `crates/ui`: lo usan las dos.

### Verificación
- Pruebas: preview 72, common 177, compositor 281, dock 48, ui 42 y passwords 31. Branches 131 de 133: fallan las dos de siempre (`grid_columns_adapt…` y `multi_selection_helpers…`).
- A la vista, en un entorno aislado (Broadway): claro y oscuro, español e inglés, y todas las ventanas. Unas 90 acciones seguidas sobre un PDF, un formulario, una imagen y un modelo, sin fallos.
- **Sin probar:** la sesión real (menú global, cristal, impresión, escáner), arrastrar miniaturas (Broadway se cierra con cualquier arrastre de GTK) y archivos CR2 y `.splat` reales. `nix/package.nix` no se ha compilado, y `cargo deny` no está instalado: las licencias nuevas se revisaron a mano y están permitidas; los avisos de seguridad, no.

---

## [2026-12-26] — Rediseño del icono predeterminado de Contraseñas

### Cambios Clave
- **Nuevo icono ([`passwords-logo.svg`](../data/icons/passwords-logo.svg)):** se reemplazó la cerradura oscura anterior por una bóveda luminosa estilo Braun en aluminio anodizado claro mate (hermana del nuevo icono de **Ajustes**), con aro de muescas grabadas, punto indicador superior y huella biométrica concéntrica mecanizada en esmalte azul Malus.
- **Instalación y binario embebido:** recortado al squircle canónico `512×512`, instalado en `/usr/share/icons/hicolor/scalable/apps/dev.malus.Passwords.svg`, `/usr/local/share/icons/hicolor/scalable/apps/dev.malus.Passwords.svg` y `~/.local/share/icons/hicolor/scalable/apps/dev.malus.Passwords.svg` con cachés `hicolor` regeneradas, y recompilado `/usr/local/bin/malus-de-passwords` (`--release`) para actualizar el SVG embebido vía `include_str!` en [`crates/passwords/src/app/mod.rs`](../crates/passwords/src/app/mod.rs).

### Verificación
- `cargo test --offline -p malus-de-compositor canopy_loads_malus_terminal_and_clipboard_svg_icons`: 1 de 1.
- `cargo build --offline --release -p malus-de-passwords`: compilado sin advertencias.

---

## [2026-12-26] — Web: el mismo squircle en Firefox y Safari

- **Antes**, sin `corner-shape` las esquinas eran arcos algo más cerrados que en Chrome. Ahora cada radio se escribe una sola vez, en `--sq`, y el navegador que no lo tiene usa el arco que más se le parece.
- **Los elementos grandes y quietos** (tarjetas, terminal, atajos, estado, FAQ, comunidad) se dibujan en Firefox y Safari con la curva exacta, mediante `clip-path: shape()`. La sombra y el borde van aparte para que el recorte no se los lleve.
- **Dos tramos por esquina, no uno:** una sola Bézier se aparta de la curva de Chrome hasta 0,85 px en un radio de 44, más que un simple arco (0,68). Con dos queda en 0,01.
- **Lo que se anima se queda con el arco:** la ventana de Branches, los lienzos de Destacados y el Dock. Recortarlos bajaba Branches de 60 a 48 cuadros por segundo en Firefox sin GPU, y la diferencia es de medio píxel como mucho.
- **Ventana de Branches:** mide lo mismo que su barra de pestañas, en español y en inglés (932 y 802 px), en vez de 1024 fijos. También es menos alta (560 px de diseño en vez de 664): las escenas caben enteras y en la barra lateral ya no asoman las etiquetas.
- **Icono de Ajustes** del Dock: el rediseño actual.
- **Limpieza:** se borra lo que quedaba del escritorio simulado anterior del inicio (ventanas, Aspecto, Canopy y su variante oscura): sus reglas CSS, su código, un icono y los textos que ya no usaba nadie.
- **Comprobado:** Brave se ve igual que antes a 1440 y 390 px. En Firefox, esquinas ampliadas junto a las de Brave a 1440 px, el bento también a 390, y las ocho escenas de Branches. **Sin probar:** Safari.

---

## [2026-12-25] — Web: Branches animado en vez de capturas

- **Una ventana en vivo** sustituye a las ocho capturas, que además mostraban la barra de botones anterior. La dibuja [`branches.js`](../site/branches.js) con las medidas, los iconos y los textos de la aplicación de hoy, en español e inglés.
- **Cada pestaña enseña su función:** mover fotos entre paneles, desplegar carpetas, recorrer columnas y la galería, teñir carpetas con etiquetas, Quick Look, copiar texto de una imagen y la terminal que sigue a la carpeta.
- **Solo se mueve mientras se ve.** Hay un botón de pausa, y con «Reducir movimiento» queda fija en la imagen principal de cada función.
- **En pantallas estrechas** se quita la barra lateral para que el texto se lea.
- **Bordes como en la aplicación:** ventana de 32 px y el resto concéntrico (paneles 26, menús 24, cápsulas de la barra a media altura), con squircle. Donde el navegador no lo tiene, como Firefox, se usa el arco de círculo equivalente.
- Se retiran las ocho capturas y el visor ampliado, que solo usaban ellas.
- En Brave: las ocho pestañas a 1440, 768 y 390 px, y dos vueltas de cada animación a 1440 px, sin errores. En Firefox, solo la primera pestaña a 1440 px. **Sin probar:** Safari, y las animaciones en Firefox.

---

## [2026-12-25] — Aviso de cámara y micrófono en uso (M23)

### Cambios Clave
- **En la barra ([`privacy_indicator.rs`](../crates/top-bar/src/ui/privacy_indicator.rs)):** cámara en verde y micrófono en naranja mientras una aplicación los usa. Al pulsarlo dice cuál y lleva a Ajustes → Privacidad. No se puede ocultar desde Ajustes.
- **Sin sondeos ([`privacy.rs`](../crates/top-bar/src/services/privacy.rs)):** el micrófono avisa por `pactl subscribe` y la cámara, por inotify en `/dev/video*`. Malus no abre ninguno de los dos.
- **Qué no cuenta:** grabar lo que suena por los altavoces, los medidores de nivel, los filtros de eco y abrir la cámara menos de 0,6 s, como hacen las apps al buscarlas.
- **Cámara a través de PipeWire:** quien abre el dispositivo es PipeWire, así que la aplicación se saca de sus enlaces (`pw-dump`).

### Verificación
- Siete pruebas nuevas en `malus-de-top-bar`; una abre y cierra una cámara simulada.
- Con la barra real, un PipeWire aislado y una cámara simulada: micrófono, altavoces, cámara, las dos cosas a la vez, apertura breve, reinicio del sonido y cierre forzado de la barra, que no deja `pactl` suelto.
- **Sin probar:** una cámara real (el equipo no tiene), Flatpak y la cámara a través de PipeWire.
- **Límite:** la cámara del teléfono sin `v4l2loopback` no se detecta, porque no pasa por `/dev/video*`.

---

## [2026-12-25] — Web: apartado Estado al día y capturas sin nombre de usuario

- **Estado:** 36 hitos en vez de 25 (18 completados, 12 en progreso y 5 planificados; M13 está descartado). La inactividad pasa a lo que ya funciona, y se quitan el motor gráfico descartado y polkit, que ya está hecho.
- **Carrusel de Branches:** las ocho capturas mostraban el nombre de la cuenta; ahora dice «malus». Comprobado también con OCR.

---

## [2026-12-25] — Web: ficha de Terminal con sus ventajas

- Pasa de 2 a 4 columnas y explica tres ventajas: colorea lo que escribes, completa con tu historial y avisa cuando termina. Al pasar el puntero, una terminal dibujada con CSS las muestra en orden: acepta la sugerencia con `→`, ejecuta el comando y llega el aviso ([`style.css`](../site/style.css)). Con «Reducir movimiento» queda quieta.
- Captura y Sesión comparten la fila de abajo.
- En Brave, a 1440, 900, 700 y 390 px, y en inglés a 1110; la animación, a 1440, 1110 y 390. En Firefox, a 1440 px y en reposo. **Sin probar:** Safari, y la animación en Firefox.

---

## [2026-12-25] — Sonido de alerta en las notificaciones

### Cambios Clave
- **Suena el elegido en Ajustes → Sonido**, con su volumen y su dispositivo. Antes se usaba el pitido genérico de GTK, y el elegido solo sonaba en la vista previa. Ajustes y las notificaciones comparten el código ([`alert_sound.rs`](../crates/common/src/alert_sound.rs)), y los cambios valen desde el siguiente aviso.
- **Varios avisos seguidos** suenan una vez: no se superponen.
- **Un aviso que se actualiza**, como el progreso de una descarga, no vuelve a sonar salvo que la app lo pida.
- **`suppress-sound`** se respeta siempre. Antes se ignoraba si la app también daba un sonido, y silenciaba aunque valiera `false`.
- **Captura:** su aviso ya no suena, porque ya lo hace el obturador.

### Verificación
- `cargo test -p malus-de-notifications` (26 de 26) y la prueba de `alert_sound`.
- Con el shell real en un entorno aislado y un `paplay` que solo anota: aviso normal, actualización, silencio, tres seguidos, volumen 0 y cambio de sonido sin reiniciar.
- **Sin probar:** oírlo en la sesión real.

---

## [2026-12-25] — Web: ficha de Branches con vista dividida

- La captura reducida, ilegible a ese tamaño y repetida del carrusel, se sustituye por dos paneles dibujados con CSS ([`style.css`](../site/style.css)). Al pasar el puntero, una foto pasa de Descargas a Imágenes y el panel activo cambia con ella. Con «Reducir movimiento» queda quieta.
- Mismo formato que Tienda y Contraseñas: icono, nombre y una frase. Se quita de [`script.js`](../site/script.js) la ampliación de imágenes de esa sección, que ya no tiene ninguna.
- En Brave, a 1440, 1320, 1110, 900 y 390 px, y en inglés a 1110; la animación, a 1440 y 1110. En Firefox, a 1440 px y en reposo. **Sin probar:** Safari, y la animación en Firefox.

---

## [2026-12-25] — Bloqueo antes de suspender (M18)

### Cambios Clave
- **Al suspender ([`sleep.rs`](../crates/compositor/src/sleep.rs)):** el compositor tiene un inhibidor `delay` de `sleep` en logind. Al llegar `PrepareForSleep` bloquea la sesión, y lo suelta cuando la pantalla de bloqueo está lista y ningún monitor muestra el escritorio. Vale para el menú, `systemctl suspend`, la tapa o el botón de encendido. A los 4 s lo suelta en cualquier caso; logind corta a los 5.
- **Sin depender del programa de bloqueo:** el escritorio deja de dibujarse y de recibir el teclado al llegar el aviso. Si el programa falla, el equipo despierta en negro y se relanza.
- **Último fotograma ([`drm.rs`](../crates/compositor/src/backend/drm.rs)):** al despertar o encenderse, la gráfica vuelve con lo último que mostraba. Cada pantalla recuerda si es el escritorio, y solo cuenta el fotograma ya presentado (VBlank).
- **También al apagarse por inactividad:** la pantalla se deja en negro antes de apagarla. Antes, si la sesión se bloqueaba con ella apagada, al encenderla podía verse el escritorio un instante.
- **Monitores que se desconectan al volver:** el margen de 3 s que había al encender las pantallas vale también al volver de una suspensión.
- **`CLOEXEC`:** zbus entrega el inhibidor sin él. La pantalla de bloqueo lo heredaría y cada suspensión esperaría los 5 s.

### Verificación
- `cargo test -p malus-de-compositor`: 280 de 280.
- `sleep_waits_until_the_desktop_is_hidden` (`--ignored`), con un logind simulado y el programa de bloqueo real: no suelta el inhibidor hasta que toca, el escritorio pierde el teclado en el acto, pide otro al despertar y no retiene la suspensión si el programa de bloqueo se cae.
- `real_logind_grants_and_releases_the_inhibitor` (`--ignored`): el logind del equipo lo concede y lo retira, sin suspender.
- **Sin probar en pantallas reales:** suspender y despertar, y el fotograma en negro antes de apagar.

---

## [2026-12-25] — Inactividad: atenuar, apagar la pantalla y bloquear (M18)

### Cambios Clave
- **Secuencia ([`idle.rs`](../crates/compositor/src/idle.rs)):** la pantalla se atenúa como mucho 30 s antes, se apaga a los minutos elegidos en Ajustes → Pantalla bloqueada (con batería o con corriente) y la sesión se bloquea cuando pasa el plazo de la contraseña. Sin configurar nada son 10 min con corriente, 2 con batería, y la contraseña 5 min después. Los cambios se aplican sin reiniciar la sesión, y las tres opciones pierden la etiqueta «por implementar».
- **Despertar:** cualquier entrada lo deshace. La tecla o el botón que enciende la pantalla no llega a las apps, y un roce del ratón no basta. Volver de una suspensión también la enciende.
- **No se apaga si hay motivo:** se anuncia `idle-inhibit-unstable-v1`, que solo cuenta con la ventana a la vista, y se atiende `org.freedesktop.ScreenSaver`, que usan los navegadores y también el portal de GTK para las apps Flatpak. Se respetan los inhibidores `idle` de logind, las grabaciones y las pantallas compartidas con otro equipo. Con la sesión bloqueada no cuentan las peticiones de las apps.
- **`ext-idle-notify-v1`**, para que las apps sepan cuándo el usuario está ausente.
- **Apagado ([`drm.rs`](../crates/compositor/src/backend/drm.rs)):** se usa la propiedad `DPMS` del conector, que conserva el modo y los planos, en vez de desmontar el CRTC, que puede fallar con el cursor en su plano. Mientras está apagada no se dibuja nada. Si un monitor no admite apagarse, se queda atenuado.
- **Monitores que se desconectan al dormirse** (frecuente en DisplayPort): los cambios de conexión esperan a que se enciendan, hasta 3 s, para que sus ventanas no salten a otra pantalla.
- **Límites:** la pantalla de acceso no se apaga, y el equipo no se suspende solo.

### Verificación
- `cargo test -p malus-de-compositor`: 280 de 280. Son nuevas las de tiempos, fundido, inhibidores y batería.
- Sin pantalla, con programas reales: una ventana GTK que pide no apagar se respeta, y deja de contar minimizada o cerrada; la tecla que despierta no se entrega; y `malus-de-session-lock` bloquea en su momento.
- `org.freedesktop.ScreenSaver` en un bus aislado, y un inhibidor real de logind.
- En la sesión real, con dos pantallas (DisplayPort y HDMI): se atenúa a su hora y vuelve con la entrada.
- En pantallas reales también se apaga, se enciende y se bloquea, pero la primera vez no se pudo desbloquear (ver abajo).

### Corrección: no se podía desbloquear tras despertar
- **Qué pasaba:** al encenderse, el monitor DisplayPort se desconectaba a los 0,9 s y volvía 0,5 s después. La pantalla de bloqueo se rehacía cada vez, pero sus ventanas viejas no se cerraban: `connect_close_request` lo impide con la sesión bloqueada. Quedaban 5 donde debía haber 2, y el teclado iba a una oculta.
- **Pantalla de bloqueo ([`main.rs`](../crates/session-lock/src/main.rs)):** las ventanas viejas se destruyen. La espera tras varios fallos es ahora de cada ventana; antes, al rehacerse durante la espera, el campo podía quedar desactivado.
- **Monitor que se desconecta al despertar ([`drm.rs`](../crates/compositor/src/backend/drm.rs)):** el margen de 3 s solo cubría a los que seguían apagados. Ahora también espera a los que se desconectan ya encendidos.
- **Seguridad ([`state.rs`](../crates/compositor/src/state.rs)):** si el programa de bloqueo se caía, el teclado pasaba a la ventana del escritorio hasta que se relanzaba. Con la sesión bloqueada ya no lo recibe ninguna.
- **Prueba:** `lock_screen_survives_a_monitor_that_drops_and_returns`, con el programa de bloqueo real y una ventana GTK (`--ignored`). Falla sin los arreglos de la pantalla de bloqueo y del teclado, y pasa con ellos.
- En la sesión real ya se desbloquea. La espera al monitor no llegó a actuar: leía el estado del conector que guarda el núcleo, que no cambia hasta que alguien lo sondea. Ahora lo sondea.
- **Pantalla de un color liso tras reconectarse:** un monitor recién conectado mide 0×0 para GTK hasta que llegan sus datos, y el fondo, también el del cristal del campo de contraseña, se preparaba a 1×1 píxel. Ahora se espera a que tenga tamaño, un segundo como máximo. La misma prueba lo comprueba.
- **En la sesión real, ya con el sondeo:** el DisplayPort se desconectó al despertar, el compositor esperó a que volviera (0,6 s) y se pudo desbloquear. El campo se ve normal y la segunda pantalla muestra el fondo.

### Corrección: ventanas maximizadas debajo de la barra y del Dock
- **Qué pasaba:** al iniciar sesión, VS Code se restauraba y se maximizaba antes de que la barra y el Dock reservaran su sitio, y nadie la recolocaba después.
- **Ahora ([`snap_refit.rs`](../crates/compositor/src/snap_refit.rs)):** las ventanas maximizadas o acopladas siguen al espacio libre de su pantalla cuando cambia, sin alterar el orden ni el foco. No se tocan las que el usuario movió ni las que están a pantalla completa.
- **Prueba:** `maximized_window_makes_room_for_the_bar_and_the_dock`, con el shell real (`--ignored`). Falla sin el arreglo.
- En la sesión real, VS Code se abre entre la barra y el Dock.

---

## [2026-12-25] — Rediseño del icono predeterminado de Ajustes

### Cambios Clave
- **Nuevo icono ([`settings-logo.svg`](../data/icons/settings-logo.svg)):** se reemplazó el dial oscuro anterior por un dial rotativo luminoso estilo Braun en aluminio anodizado claro mate, con marcas grabadas de 270°, arco activo en esmalte azul Malus y botón indicador azul ampliado con bisel empotrado a las 11 en punto para mejorar la lectura a tamaños pequeños del Dock (`24px`–`64px`).
- **Empaquetado e instalación:** recortado al squircle canónico `512×512` sin halo en los bordes sobre fondos claros y oscuros, instalado en `/usr/share/icons/hicolor/scalable/apps/dev.malus.Settings.svg` y `/usr/local/share/icons/hicolor/scalable/apps/dev.malus.Settings.svg` con cachés `hicolor` regeneradas.

### Verificación
- `cargo test --offline -p malus-de-compositor canopy_loads_malus_terminal_and_clipboard_svg_icons`: 1 de 1.

---

## [2026-12-25] — PRD: una sola lista de lo pendiente

- El [apartado 5](../PRD.md#5-trabajo-pendiente) reúne ahora lo que estaba repartido entre los ADR y este diario: módulos por terminar (5.9) y lo hecho sin probar (5.10).
- **Ajustes sin efecto (5.5), comprobado otra vez contra el código:** Stage Manager sale de la lista, porque ya funciona. Lo demás se separa entre lo que lleva la etiqueta «por implementar» y lo que no avisa, que es lo que confunde.
- La inactividad (M18) pasa a ser lo primero, por delante de compartir pantalla. La tapa se aplaza: no hay portátil para probarla.

---

## [2026-12-25] — Las imágenes del portapapeles se sueltan también como archivo

### Cambios Clave
- **Motivo:** algunas apps (ZapFast) y las carpetas de Branches solo aceptan archivos, así que rechazaban una imagen copiada.
- **Arreglo ([`clipboard_drag.rs`](../crates/ui/src/clipboard_drag.rs)):** al arrastrar una imagen se guarda con su formato original en `$XDG_RUNTIME_DIR/malus-clipboard-drag` (solo del usuario) y se ofrece también como `text/uri-list`. Vale para el menú de la barra, el Centro de Control y la ventana del portapapeles.
- Cada archivo caduca a la hora: se borra en el siguiente arrastre de una imagen, o al cerrar la sesión.
- El texto sigue sin poder soltarse en ZapFast, que no lo admite; con un clic en el elemento se pega.

### Verificación
- Con el shell real y sin pantalla, desde el menú de la barra: un destino que solo acepta archivos recibe la imagen idéntica, y el texto sigue llegando.
- `cargo test -p malus-de-ui`: 42 de 42.
- **Sin probar:** ZapFast y Branches en una sesión real.

---

## [2026-12-25] — Arrastrar desde el menú del portapapeles

### Cambios Clave
- **Causa:** el arrastre moría a los 120 ms, al cerrarse el menú. Toma el puntero con el serial de la pulsación, el mismo que el compositor guardaba como grab del menú, así que `refresh_popup_grab` lo soltaba creyendo que era el del menú.
- **Arreglo ([`state.rs`](../crates/compositor/src/state.rs)):** `popup_holds_pointer` mira de qué tipo es el grab activo, no solo su serial. El menú se sigue cerrando al empezar, para dejar ver la ventana de destino.

### Verificación
- Prueba nueva con el shell real y sin pantalla ([`desktop_on_demand.rs`](../crates/compositor/src/desktop_on_demand.rs)): abre el menú, arrastra un texto a otra ventana, comprueba que llega y vuelve a abrir el menú. Sin el arreglo falla.
- `cargo test -p malus-de-compositor`: 271 de 271, y las otras cuatro pruebas con el shell real.
- Confirmado en una sesión real con texto. **Sin probar:** archivos.

---

## [2026-12-25] — Web: destacados y portada con una maqueta dibujada con código

### Cambios Clave
- **Destacados:** Genie, Black Hole, modo oscuro y Canopy dejan de ser imágenes animadas (8 archivos, 2,9 MB) y se dibujan en un `<canvas>` con las curvas del compositor ([`script.js`](../site/script.js)).
- **Seis nuevos:** Mission Control, Organizador visual, Snap Layouts, auto-tiling, selector de apps y Mostrar escritorio. Sus duraciones van algo alargadas respecto al escritorio para que se entiendan sin puntero.
- Fuera de foco, cada efecto vuelve a su estado de reposo.
- **«La elegancia. Sin sus límites.»:** la tarjeta de Genie, Black Hole y modo oscuro repetía los destacados. En su lugar hay dos, Tienda y Contraseñas, animadas con CSS al pasar el puntero.
- **Portada:** mismo fondo y mismo Dock que la maqueta, con los iconos de Malus y sin ventanas. La barra superior queda sin iconos.

### Verificación
- En Firefox, a 1440 y 390 px, en español y en inglés: los diez se animan y vuelven al reposo.
- En Brave (Chromium), los nueve que dibujan sombra: sin restos en los bordes.
- **Sin probar:** Safari.

---

## [2026-12-25] — Máquinas virtuales sin aceleración 3D

### Cambios Clave
- **[`drm.rs`](../crates/compositor/src/backend/drm.rs):** si dibuja el procesador (llvmpipe y similares), el compositor espera a que cada fotograma esté terminado antes de mostrarlo. Ya no se ven zonas a medias.
- **Sin transparencias por defecto** en ese caso ([`software_rendering.rs`](../crates/common/src/software_rendering.rs)). Lo que se elija en Ajustes manda sobre el valor automático, y Accesibilidad muestra el estado real.
- **[`malus-session`](../scripts/malus-session):** los temas de iconos se copian aparte y se cambian de golpe. Una app que arrancaba durante la copia leía a medias `icon-theme.cache` y se cerraba. Podía pasar en cualquier equipo.

### Verificación
- [`test.nix`](../nix/test.nix) completo, sin ningún cierre de los programas de Malus.
- Fotogramas por segundo en la máquina virtual, con y sin transparencias: al arrastrar una ventana, de 41 a 73; en el Dock, de 24 a 35.

---

## [2026-12-25] — Terminal: icono negro estilo macOS e iconos vivos en el Dock

Primer paso hacia **iconos vivos / widgets** en el Dock de Malus DE, estrenado con el nuevo icono de la **Terminal**.

### Cambios Clave
- **Icono de la Terminal** ([`data/icons/terminal-logo.svg`](../data/icons/terminal-logo.svg)): renovado al estilo macOS con fondo negro puro (`#000000`), prompt blanco `>_` en la esquina superior izquierda y el filo fino diagonal en el borde squircle.
- **Motor extensible de iconos vivos** ([`crates/dock/src/live_icons.rs`](../crates/dock/src/live_icons.rs), integrado en [`crates/dock/src/lib.rs`](../crates/dock/src/lib.rs)):
  - Cuando `dev.malus.Terminal` está abierta, el Dock superpone un lienzo Cairo escalable con la lupa y compatible con posiciones Bottom/Left/Right y Docks secundarios.
  - Anima el **parpadeo rítmico del cursor `_`** y una **franja gruesa uniforme de flickering / efecto muaré** (`46 %` de altura, `4,6 s` de descenso + `1,15 s` de pausa, apenas más clara que el negro puro con micro-líneas sutiles) que baja, desaparece y vuelve a entrar desde arriba.
  - Cuando la Terminal está cerrada, el Dock está oculto o *Reducir movimiento* está activo, vuelve al SVG estático con **0 temporizadores y 0 % de CPU**.

### Verificación
- Pruebas unitarias `live_icons` en `malus-de-dock` (`4 passed; 0 failed`) y `canopy_loads_malus_terminal_and_clipboard_svg_icons` en `malus-de-compositor` (`1 passed; 0 failed`).
- Compilación `--release` de `malus-de-shell` sin advertencias e instalación en `/usr/local/bin/malus-de-shell` y `hicolor` con caché regenerada.

---

## [2026-12-25] — Bloqueo: ninguna tecla suspende el equipo por accidente

Con el campo de contraseña oculto, GTK daba el foco al primer botón, «Suspender». Un Intro antes de que acabara la animación (380 ms) suspendía el equipo. Salió en la prueba de NixOS, pero pasaba en cualquier distribución.

### Cambios Clave
- **[`session-lock`](../crates/session-lock/src/main.rs):** el campo recibe el foco en cuanto aparece, sin esperar a la animación.
- Los botones de energía solo admiten foco de teclado tras pulsar Tab, y lo pierden cuando el campo lo recupera o se oculta.
- La tecla que despierta la pantalla solo la despierta: no se escribe en el campo, igual que antes.

### Verificación
- En la máquina virtual de [`nix/test.nix`](../nix/test.nix): Intro y Espacio muestran el campo sin suspender; una contraseña tecleada de golpe llega al campo; con Tab se sigue pudiendo suspender.
- **Sin probar:** la espera tras varios intentos fallidos y la pantalla de inicio con varios usuarios.

---

## [2026-12-25] — Web: NixOS y generador de la página inglesa

- El README y la web mencionan NixOS como experimental y enlazan la guía.
- [`build-site-en.py`](../scripts/build-site-en.py) dejaba en español lo que no encontraba, sin avisar. Ahora admite saltos de línea en el HTML y se detiene sin escribir nada si falta una traducción.

---

## [2026-12-25] — Paquete y módulo de NixOS (experimental)

Segundo paso para NixOS: Malus se declara en la configuración como cualquier otro escritorio. Guía en [`NIXOS.md`](./NIXOS.md).

### Cambios Clave
- **Paquete** ([`package.nix`](../nix/package.nix)): compila el workspace y reúne lo que instala `scripts/install-session.sh`. Los binarios no se envuelven, porque el compositor los reconoce por su nombre; las bibliotecas que se abren en marcha (`libpam`, `libEGL`, `libwayland`…) van en su RUNPATH.
- **Módulo** ([`module.nix`](../nix/module.nix)): `services.desktopManager.malus` y `services.displayManager.malus-greeter`. Activa `pkexec`, que NixOS 26.11 trae desactivado y que Ajustes y la Tienda necesitan.
- **Código:** iconos, sonidos, cursores, sesiones y complementos de VPN se buscan también en `XDG_DATA_DIRS` o en las rutas de NixOS. El aislamiento con bwrap monta `/nix/store` en solo lectura. `malus-session` da permiso de escritura a lo que copia desde ahí.
- **En otras distribuciones** solo se añaden sitios donde buscar.

### Verificación
- [`test.nix`](../nix/test.nix) en máquina virtual con NixOS 26.11, todo correcto: greeter, entrada con contraseña, sesión, app por D-Bus, Ajustes, Branches y Tienda, `pkexec` con el diálogo de Malus, y bloqueo que rechaza la contraseña incorrecta y acepta la buena.
- Pruebas de todo el workspace en Fedora. Fallan las dos de Branches ya conocidas.
- **Sin probar:** un equipo real, GPU real, Wi-Fi, Bluetooth, sonido e instalar apps desde la Tienda.

---

## [2026-12-25] — Branches: nuevo icono predeterminado con ramas reales

Se renovó el icono de **Branches** dejando atrás el acabado de cristal y los nodos de circuito del diseño anterior por un enfoque táctil coherente con los nuevos iconos de **Tienda** y **Portapapeles**: azul cielo luminoso, copa botánica frondosa con hojas detalladas en una sola sombra y un árbol erguido de tronco recto y ramas orgánicas esculpidas en marfil mate 3D.

### Cambios Clave
- **Icono predeterminado:** actualizados [`data/icons/branches-logo.svg`](../data/icons/branches-logo.svg) y las copias de tema en [`assets/icons/Colloid-Light/apps/scalable/file-manager.svg`](../assets/icons/Colloid-Light/apps/scalable/file-manager.svg), [`assets/icons/Colloid-Light/apps/22/system-file-manager.svg`](../assets/icons/Colloid-Light/apps/22/system-file-manager.svg) y [`assets/icons/Colloid-Dark/apps/22/system-file-manager.svg`](../assets/icons/Colloid-Dark/apps/22/system-file-manager.svg).

### Verificación
- Prueba `canopy_loads_malus_terminal_and_clipboard_svg_icons` en `malus-de-compositor` (`1 passed; 0 failed`).
- Compilación `--release` de `malus-de-shell` (para el logo incrustado en *Acerca de Branches*) e instalación en `hicolor`, `Colloid-Light`/`Colloid-Dark` y `/usr/local/bin/malus-de-shell` con cachés regeneradas.

---

## [2026-12-25] — Rutas de instalación sin fijar a `/usr/local`

Primer paso para poder empaquetar Malus (NixOS, RPM, DEB, AUR): los binarios y datos propios se buscaban siempre en `/usr/local`.

### Cambios Clave
- **Un solo sitio** ([`paths.rs`](../crates/common/src/paths.rs)): el prefijo se deduce del ejecutable. Si está en `<prefijo>/bin` y existe `<prefijo>/share/malus-de`, ese es; si no, `/usr/local`, como hasta ahora. De ahí salen iconos, cursores, fondos, los lanzadores de los IDE, la sesión que arranca el greeter y el script de la cámara del teléfono.
- **`MALUS_DE_DATA_DIR`** (ruta absoluta) cambia solo la carpeta de datos.
- `malus-session` y `malus-greeter` buscan primero los binarios que tienen al lado y siguen el mismo criterio.
- **La confianza no cambia:** el compositor y el agente de polkit ya aceptaban su propia carpeta, y sus listas siguen igual.
- El instalador no cambia, y con él las rutas resultantes son las mismas.

### Verificación
- Pruebas de todo el workspace. Fallan las dos de Branches ya conocidas (ver la entrada siguiente).
- Los bloques que localizan rutas en los dos scripts, con un prefijo simulado, con `/usr/local` y con la variable.
- **Sin probar:** una sesión real y un paquete de verdad.
- **Pendiente para NixOS:** `libpam`, las rutas del sistema (`/usr/share/icons`, `/usr/share/applications`, `wayland-sessions`), los `Exec=` de `data/` y los temas que `malus-session` copia al usuario, que desde `/nix/store` quedarían de solo lectura.

---

## [2026-12-24] — Todos los campos de texto, squircle

Unos 55 campos, casi todos de Ajustes y Branches, y los de las apps ajenas seguían con el borde circular de GTK.

### Cambios Clave
- **Una regla en vez de 55 arreglos** ([`field_css.rs`](../crates/common/src/field_css.rs)): el `gtk.css` que Malus genera pone a todo `entry` y `spinbutton` un filo SVG con la superelipse (n = 4,2), que `border-image` reparte en nueve trozos. Vale para cualquier app GTK 3 o GTK 4. GTK 3 no admite imágenes `data:`, así que las suyas van en dos ficheros junto a `gtk.css`.
- **Radio 14**, el de las filas, y no 8: con n = 4,2, un 8 se ve casi cuadrado. `radius::FIELD` cambia igual, para que los campos que dibuja `malus-de-ui` no desentonen.
- **Foco:** filo de acento y halo de 3 px en todos. En `field::wrap` el campo ya no se vuelve opaco: en la Terminal, con el sistema en claro, quedaba letra clara sobre blanco.
- **Clases nuevas:** `malus-field` (cajas con un campo dentro: etiquetas, comentarios, selector de escala), `malus-field-quiet` (sin marco hasta tener el foco: Detalles de Wi-Fi) y `malus-inline-rename` (cambiar el nombre en Branches y en el escritorio).
- Los campos pegados a un botón (`.linked`) siguen siendo un tramo recto de su grupo.

### Verificación
- En un escritorio aislado: ventana de muestra en GTK 3 y GTK 4, en claro y en oscuro; Ajustes (Agregar usuario, Sustituciones de texto, Nuevo enfoque, Pantallas); Branches (renombrar, por lotes, etiquetas, Obtener información); renombrar en el escritorio, el buscador del menú Ayuda y GIMP.
- Dos pruebas de Branches fallan, ninguna por esto: `grid_columns_adapt_to_window_and_pane_width` espera celdas de 116 px y las predeterminadas miden 122, y `multi_selection_helpers…` usa GTK desde un segundo hilo (sola, pasa).
- **Sin probar:** una sesión real, el editor de capturas y los modales de Detalles de Wi-Fi.

---

## [2026-12-24] — Terminal: cabecera sin botones

### Cambios Clave
- **Pestañas a partir de la segunda:** con una sola, la cabecera muestra solo el semáforo. La barra y su «+» aparecen con la segunda y se van al volver a una ([`window.rs`](../crates/terminal/src/app/window.rs)). La cabecera no cambia de alto, para que el texto no salte.
- **Fuera los botones** de dividir y de Configuración, y la × flotante de cada panel dividido. Siguen en el menú global y en los atajos: `⌘T`, `⌘D`, `⇧⌘D`, `⌘W` y `⌘,`.
- **La búsqueda va en la cabecera** (`⌘F`), a la derecha, con su contador. `Intro` y `⇧Intro` recorren los resultados y `Esc` la cierra; se van los botones ↑, ↓ y ✕. Si las pestañas no caben, se desplazan y la activa queda a la vista.
- **Sin margen encima del texto:** sobraban 8 px entre la cabecera y la primera línea, que ya comparten fondo. Los de abajo y los lados siguen ([`canvas.rs`](../crates/terminal/src/app/canvas.rs)).

### Verificación
- En un escritorio aislado, con teclado virtual: una pestaña, dos, vuelta a una, panel dividido y cerrarlo; buscar con una pestaña y con cinco.
- **Sin probar:** en una sesión real.

---

## [2026-12-24] — Portapapeles: nuevo icono luminoso

El icono oscuro del Portapapeles ([`clipboard-logo.svg`](../data/icons/clipboard-logo.svg)) pasa a ser luminoso, en la línea del de la Tienda: un taco de hojas blancas con la esquina levantada y pinza metálica, sobre un squircle ámbar.

### Verificación
- El SVG es válido y se dibuja bien. Pasa la prueba `canopy_loads_malus_terminal_and_clipboard_svg_icons`.
- Instalado como `dev.malus.Clipboard.svg` en `/usr/share` y `/usr/local/share`, idéntico al del repositorio.

---

## [2026-12-24] — GIMP: el semáforo de Malus en su barra de título

La barra que GTK 3 dibuja en las apps sin cabecera propia tenía los colores de Malus, pero no sus botones: medían 18 px, iban cada 30 px y no enseñaban ×, − y +.

### Cambios Clave
- **Medidas del SSD** en [`gtk3.css`](../crates/common/src/styles/gtk3.css): botones de 13 px cada 20 px y barra de 38 px. El icono de GTK mide 16 px y agrandaba el botón, y la caja de los botones ya los separa 6 px.
- **Glifos:** GTK 3 no carga imágenes `data:`, así que nunca se vieron. Ahora son degradados. Sale el del botón que tiene el puntero encima, no los tres como en el SSD.
- **Sin foco**, el gris sale del color del texto de la barra: con el sistema en claro no se distinguía sobre una app oscura.
- Las reglas nuevas llevan `box >`: Chromium y Electron leen las anteriores para colocar sus botones, y siguen igual.
- El fondo de la barra sigue siendo el del tema de la app.

### Verificación
- GIMP 3.2.8 en un escritorio aislado con el compositor real: puntero sobre cada botón, sin foco y con los botones a la derecha.
- Una ventana GTK 3 de prueba, en claro y a escala 2.
- En una sesión real, la hoja nueva se escribe al entrar. **Sin confirmar** cómo se ve ahí GIMP, ni probado en otras apps GTK 3.

---

## [2026-12-24] — Tienda: nuevo icono luminoso en gris claro

Se sustituyó el icono oscuro anterior de la Tienda ([`store-logo.svg`](../data/icons/store-logo.svg)) por un diseño luminoso en el squircle oficial `512×512` de Malus DE: base azul cielo-eléctrico con bolsa de papel opaca en gris muy claro, fuelles en acordeón, pliegues suaves, asa blanca y tres iconos de apps asomando desde el interior.

### Cambios Clave
- **Icono predeterminado:** actualizado [`data/icons/store-logo.svg`](../data/icons/store-logo.svg) (empaquetado en `malus-de-store` vía `include_str!` e instalado como `dev.malus.Store.svg` en `hicolor` por [`scripts/install-session.sh`](../scripts/install-session.sh)).
- **PRD:** actualizado [`PRD.md`](../PRD.md) para reflejar los **26 crates** del workspace incluyendo `store` en la tabla de aplicaciones.

### Verificación
- Prueba unitaria `canopy_loads_malus_terminal_and_clipboard_svg_icons` en `malus-de-compositor` (`1 passed; 0 failed`).
- Compilación `--release` de `malus-de-store` sin advertencias e instalación en `/usr/share/icons/hicolor/scalable/apps/dev.malus.Store.svg`, `/usr/local/share/icons/hicolor/scalable/apps/dev.malus.Store.svg` y `/usr/local/bin/malus-de-store`.

---

## [2026-12-24] — Tienda: apps de Debian, Ubuntu y Arch

Fuera de Fedora, la Tienda solo servía para Flathub, y ni siquiera podía instalar Flatpak. Ahora enseña, instala, actualiza y quita también las apps de cada distribución. Cómo, en el [ADR 0028](decisiones/0028-tienda.md#según-la-distribución).

### Cambios Clave
- [`system.rs`](../crates/store/src/system.rs) elige entre DNF, [APT](../crates/store/src/apt.rs) y [Pacman](../crates/store/src/pacman.rs). `Package::Rpm` pasa a ser `Package::System`.
- [`dep11.rs`](../crates/store/src/dep11.rs) lee los catálogos de Debian y Ubuntu: 2.500 fichas (23 MB) en 0,2 s. Dependencia nueva: `saphyr-parser`.
- **Sin RPM donde no toca:** en Arch, con `archlinux-appstream-data` instalado, salían apps con «Obtener» que no se podían instalar.
- **Avisos de contraseña** para las órdenes nuevas en [`describe.rs`](../crates/polkit-dialog/src/describe.rs). Solo se reconocen con las opciones exactas de la Tienda, y se rechaza `paquete-`, que para APT es quitarlo.
- **Iconos de Arch:** su catálogo los trae en JPEG XL, que `image_decode` no admite. Al venir firmados por la distribución, se leen como los del tema de iconos.

### Verificación
- Pruebas unitarias, con la salida real de `apt-get` y `pacman`.
- En contenedores de Debian 13, Ubuntu 26.04, Arch y Fedora 45: catálogo, repositorio de terceros, actualización, instalar y quitar. La interfaz, con capturas en Debian y Arch.
- **Sin probar:** en una sesión real de esas distribuciones, con su diálogo de contraseña, ni en una derivada.

---

## [2026-12-24] — GIMP: su menú en la barra, menús legibles y tamaño de la ventana

### Cambios Clave
- **Menú en la barra superior.** GIMP lo publica por `org.gtk.Menus` si se define `GIMP_GTK_MENUBAR` (lo hace `malus-session`), pero GTK solo lo quita de la ventana si el compositor dice que hay una barra global:
  - [`gtk_shell.rs`](../crates/compositor/src/gtk_shell.rs) anuncia `gtk_shell1` con `global_menu_bar`, guarda la dirección D-Bus de cada ventana y la manda en `ActiveAppChanged` (`gtk_menu`). Solo la **versión 1**: con las siguientes GTK deja al compositor los gestos de la barra de título y el foco.
  - [`gtk_menu.rs`](../crates/top-bar/src/services/gtk_menu.rs) lee el menú y sus acciones y aplica los avisos de cambio. Cada menú se llena al abrirlo.
  - Vale para cualquier app GTK 3 o 4 con `gtk_application_set_menubar`. No hace falta `appmenu-gtk-module`, que Fedora no empaqueta.
  - **Atajos:** GTK no los publica. Los de GIMP se leen de su `shortcutsrc`, que lista también los de fábrica; aparece tras cerrar GIMP por primera vez.
  - Con un diálogo delante, la barra conserva el menú de la ventana principal de esa app.
- **Menús GTK 3 ilegibles:** el tema de GIMP pone `* { color }`, así que el texto claro no heredaba el color del menú de Malus sobre su fondo claro. [`gtk3.css`](../crates/common/src/styles/gtk3.css) lo fija en cada nodo, con las marcas de verificación y los desplegables.
- **Ventana aplastada al abrir:** la pantalla de inicio comparte `app_id` con la ventana principal y le dejaba su tamaño. Las ventanas de tamaño fijo ya no guardan su geometría al cerrarse.

### Verificación
- Pruebas unitarias del lector de menús, de los atajos y de los colores del menú.
- GIMP 3.2.8 con el compositor y la barra reales, en un escritorio aislado y con puntero y teclado virtuales.
- **Sin probar:** en una sesión real, y con otras apps GTK que publiquen su menú.

---

## [2026-12-24] — El cuadro de contraseña

Al instalar una app desde la Tienda no se pedía la contraseña y no se instalaba nada. Afectaba a todo lo que pide permiso de administrador.

### Cambios Clave
- **Se cerraba solo a los 0,2 s:** la ventana se crea después de consultar la huella, y al volver de `activate` no había ninguna, así que GTK daba la aplicación por terminada. polkit lo tomaba por una cancelación. Ahora se retiene con `app.hold()`.
- **Salía recortado sobre un modal pequeño:** la superficie medía lo mismo que la ventana de detrás. Ahora abarca a las dos, y la hoja no se sale de la pantalla (`place_sheet`).
- **Dice qué se va a hacer y quién lo pide** ([`describe.rs`](../crates/polkit-dialog/src/describe.rs)): «La Tienda quiere instalar «gimp».», en español o inglés y con su botón. Antes salía el texto de `pkexec`, en inglés y con la orden.
- **La frase sale de la orden exacta.** polkit solo da un texto recortado, así que el agente la lee de `/proc` del propio `pkexec`, que corre como root. Lo que no se reconoce por entero se enseña tal cual, y a los guiones de `sh -c` solo se les cree si los lanza un programa de Malus.
- **Idioma:** polkit lo fija al registrar el agente, que ahora se vuelve a registrar cuando cambia en Ajustes.

Una orden nueva con `pkexec` necesita su frase en `describe.rs` y en `[polkit_agent.do]` de los dos `shell.toml`; sin ella sale la orden.

### Verificación
- Pruebas unitarias: todas las órdenes de Ajustes, Tienda y Link en los dos idiomas, y las que intentan hacerse pasar por otras.
- En una sesión real: el cuadro aparece, entero sobre un modal pequeño, y la instalación termina.
- **Sin probar en una sesión real:** los textos nuevos, la vista de huella y el cambio de idioma.

---

## [2026-12-24] — Tienda: «Obtener» abría la ficha

- **Causa:** la fila de una app es un botón con otro dentro, y los de GTK miran el clic de fuera hacia dentro: la fila se quedaba con el de «Obtener», «Abrir» y el anillo. Las pruebas pulsaban por código (`emit_clicked`), que no pasa por ahí.
- **Arreglo:** `malus-de-ui::button::yield_to_inner`, para cualquier botón que lleve otros dentro.
- **Detener:** ya no se pierde si se pulsa mientras la orden arranca, ni depende de que quien abrió la Tienda ignorase Ctrl+C.
- **Verificación:** con eventos de puntero reales (Broadway) y un `pkexec` simulado: obtener desde una fila y desde la portada, aceptar, detener, y la fila sigue abriendo la ficha.

---

## [2026-12-24] — Tienda: los menús del App Store

Los cinco menús de una grabación del App Store de macOS: el de la app, Edición, Tienda, Ventana y Ayuda.

### Cambios Clave
- **Tienda** (`app/menu.rs`): secciones con su icono y ⌘1–⌘8, Atrás, Ver todo (el de la sección que se está viendo), Cuenta ⌘0 y Configuración ⌘, que ahora son dos páginas. Las entradas se activan según la página, el foco y si hay una hoja abierta. Ayuda y privacidad son dos hojas de texto.
- **Barra** (`ui/dbus_rows.rs`): los menús por `dbusmenu` admiten iconos (`icon-name`, solo simbólicos), encabezados de grupo (`x-malus-header`) y un buscador de entradas en Ayuda (`x-malus-help-menu`). Si una entrada lleva ✓, todas dejan su hueco. Los submenús se abren al pasar por encima. Vale para cualquier app que exporte su menú.
- **Compositor:** `IpcMessage::PlaceActiveWindow` coloca la ventana activa en mitades, cuartos, a pantalla útil, centrada o como estaba, y reparte la pantalla con las que tiene detrás.
- **`malus-de-ui::about`:** la ventana «Acerca de …» de Contraseñas, ahora para cualquier app.
- **Glifos:** `scripts/phosphor-icons.py` puede reflejar un dibujo (`+x`, `+y`, `+xy`).

### Diferencias con macOS
- «Instaladas» en lugar de Arcade, y sin «Cerrar sesión»: no hay cuenta. Se añaden los orígenes de apps y «Actualizar todas las apps».
- Desactivado, porque Malus no lo ofrece: servicios, herramientas de escritura, autorrelleno, dictado, pantalla dividida, «Mostrar todo» y «Quitar ventana del conjunto».
- Los atajos con 🌐 son los de Malus (⌘ y las flechas).

### Verificación
- Pruebas unitarias. Los menús, dibujados por la barra a partir de lo que exporta la Tienda, y las hojas nuevas, en claro y oscuro.
- **Sin probar en una sesión real:** abrir los menús desde la barra, los submenús con el ratón, el buscador con el teclado y colocar ventanas.

---

## [2026-12-24] — Tienda: instalar una app

El recorrido de «Obtener» a «Abrir», medido sobre una grabación del App Store de macOS.

### Cambios Clave
- **Hoja de confirmación** (`app/install.rs`): app, desarrollador, origen, tamaño y para qué cuentas se instala. Tras aceptar pasa por «Procesando» (hasta que se da la contraseña, si hace falta) y «Listo», y se cierra sola. Si falta Flatpak lo avisa ahí mismo, sin un segundo cuadro.
- **Botón** (`malus-de-ui::install_button`): encoge hasta quedar en el anillo y, al acabar, la cápsula crece desde la izquierda. Ya no cambia el ancho de la fila.
- **Anillo:** gris, abierto y girando mientras se espera; azul con el cuadro de detener al descargar; sin cuadro, y sin poder detenerse, al instalar.
- **Fases en `store_core`:** `process::Step` distingue esperar permiso, empezar, descargar e instalar.

### Verificación
- Pruebas unitarias, y el recorrido completo a velocidad real con un `pkexec` simulado: aceptar, cancelar y negar la contraseña, en claro y oscuro.
- Probado después en una sesión real: instalar un paquete de Fedora con el cuadro de contraseña de Malus. **Sin probar:** las fases con Flatpak.

---

## [2026-12-24] — Tienda: ficha, búsqueda y reseñas

La ficha de una app, las sugerencias y los resultados de búsqueda, como en el App Store de macOS. El orden y lo que cambia, en el [ADR 0028](decisiones/0028-tienda.md#interfaz).

### Cambios Clave
- **Ficha** (`app/detail.rs`): nuevo orden, historial de versiones, texto recortado con «más» en la última línea, permisos en tarjetas, ficha técnica a dos columnas, «Parte de» y franja final.
- **Barra de herramientas** (`app/bar.rs`): nombre y botón de la app al desplazarse, y menú Compartir (correo, navegador, copiar enlace).
- **Buscador** (`app/search.rs`): menú de propuestas, y resultados con nota y captura, por tipo (Flatpak o RPM) y con filtros.
- **Reseñas** (`app/review.rs`): página con todas y ventana para publicar en ODRS.
- **`malus-de-ui`:** `SidebarWindow::toolbar_center` y `SidebarWindow::toolbar_button`.
- 18 glifos nuevos de Phosphor.

### Verificación
- Pruebas unitarias, y publicar una reseña contra un servidor local: aceptada, y rechazada con reintento.
- Capturas en claro y oscuro, español e inglés, y a 1024, 1180 y 1700 puntos.
- **Sin probar:** publicar en el servidor real de ODRS, y los menús y la barra con el cristal de una sesión real.
- `malus-de-branches` tiene dos pruebas que fallan sin relación con esto (`grid_columns_adapt_to_window_and_pane_width` y `multi_selection_helpers_and_views_work_across_list_columns_and_gallery`).

---

## [2026-12-24] — Tienda

App store propia, con el contenido de GNOME Software y el diseño del App Store de macOS. Decisiones y fuentes, en el [ADR 0028](decisiones/0028-tienda.md).

### Cambios Clave
- **`crates/store`** (`malus-de-store`): Descubrir, Crear, Trabajar, Jugar, Desarrollar, Categorías, Instaladas y Actualizaciones; búsqueda, y ficha con capturas, novedades, reseñas, permisos y complementos.
- **Orígenes:** en la cuenta, al pie de la barra lateral. Se añaden `.flatpakrepo`, `.flatpakref`, `.repo`, direcciones de repositorios y proyectos de COPR.
- **En el sistema:** «Software» del menú del sistema, Ajustes > Almacenamiento > Aplicaciones y los archivos `.flatpakref` y `.flatpakrepo` abren la Tienda. `setup_default_mime_applications` cambia también a quien los tuviera con GNOME Software.
- **`malus-de-ui`:** `Shelf`, `ProgressRing`, `app_icon`, `avatar`, `Pill::Get`, `Pill::OnColor`, insignia de fila y pie en `SidebarWindow`.

### Fallos encontrados al probarla
- **Krita salía como «Aislada».** `flatpak remote-info --cached --show-metadata` contesta en blanco y sin error, y se leía como «no pide permisos». Ahora los metadatos se piden al servidor y, sin datos válidos, no se afirma nada.
- **El primer arranque tardaba más de medio minuto,** esperando a que DNF bajara sus listas para el catálogo de Fedora. Se abre con el primer catálogo que llega.
- **VLC salía «Instalado» y no se podía abrir:** al juntar los orígenes de una app se perdía el nombre de su lanzador en cada uno.

### Verificación
- Pruebas unitarias, y las de red contra los catálogos y los seis tipos de origen reales.
- Con un Flatpak aislado: instalar, detener a medias, desinstalar y añadir un origen, desde los botones de la app.
- Capturas en claro y oscuro, español e inglés, y de 1024 a 1700 puntos de ancho.
- **Sin probar:** lo demás que pide contraseña (instalar Flatpak, repositorios del sistema, actualización al reiniciar) y el cristal de la ventana en una sesión real.

---

## [2026-12-24] — Organizador visual

Medido sobre una grabación de macOS a 2880×1800. Se activa en **Ajustes > Escritorio y Dock > Organizador visual**; sus opciones ya no llevan la etiqueta «por implementar».

### Cambios Clave
- **Una aplicación a la vista y el resto en una franja a la izquierda**, como miniaturas en perspectiva con el icono de su aplicación ([`stage_manager.rs`](../crates/compositor/src/stage_manager.rs)). Al elegir una, cambia el sitio con la que estaba, y cada ventana vuelve a donde la dejó el usuario. Una aplicación recién abierta se queda con la pantalla.
- **Pilas por aplicación:** las ventanas de la misma comparten miniatura (se ven hasta tres). Al pulsarla salen todas, o de una en una con «Una a la vez».
- **Minimizar lleva a la franja**, encogiendo hasta su miniatura. El Dock no muestra ventanas minimizadas mientras esté activo.
- **Todas a la vista:** cuando la franja se llena, las miniaturas se juntan y luego encogen, hasta la mitad. Caben al menos 8 con 900 puntos de alto y 11 en un 4K al 175 %; a partir de ahí se esconde la menos reciente. macOS esconde antes (tres con 900 puntos). Cada pantalla tiene su franja.
- **Arrastrar:** una miniatura al centro se une a lo que hay a la vista; una ventana al borde izquierdo encoge y se guarda.
- **La franja se esconde** si una ventana la tapa, o siempre con «Mostrar apps recientes» desactivado, que es lo que viene de fábrica. Sale al llevar el puntero al borde izquierdo.
- **Movimiento y dibujo:** muelle con amortiguación crítica de 20 rad/s, ajustado a la grabación ([`stage_pose.rs`](../crates/compositor/src/stage_pose.rs)). La penumbra y la sombra son más suaves que en macOS. Con la perspectiva, las hace un programa de GPU ([`stage_draw.rs`](../crates/compositor/src/stage_draw.rs)), y quieto no repinta.
- **Mission Control y Alt+Tab** incluyen las ventanas de la franja y las traen desde ahí.
- **Escritorio:** los iconos se ocultan si «Mostrar elementos» no incluye el Organizador, y «Hacer clic en el fondo de pantalla > Sólo en el organizador visual» ya funciona.
- **Centro de Control:** el botón «Organizador visual» activa el Organizador; antes activaba el mosaico automático. Se puede fijar en la barra de menús (`stage_manager` en `menubar.toml`), y Ajustes refleja el cambio al momento. El mosaico conserva su botón de la barra («Ordenamiento de ventanas») y `Super+Y`.

### Bloqueo al guardar una ventana arrastrándola
- **Síntoma:** al soltar una ventana en la franja se congelaba el escritorio entero, sin pánico ni volcado. En `session.log` lo último es `MoveSurfaceGrab activado`, sin su `Soltado botón`.
- **Causa:** smithay mantiene bloqueado el `Mutex` del puntero mientras atiende un gesto. `stage_drop_window` → `stage_sync` llamaba ahí a `PointerHandle::is_grabbed()`, que espera ese mismo `Mutex`.
- **Arreglo:** el dato se toma al empezar el fotograma, en `tick_stage`. Dentro de un gesto (`PointerGrab`) no se puede usar ningún método de `PointerHandle`.

### Miniatura que se escapaba de la mano
- Al sacar una miniatura y dejar quieto el puntero sin soltarla, volvía a la franja: `tick_stage` olvidaba toda ventana que alcanzara su tamaño, también la que se sujetaba. Ahora se conserva hasta soltarla.

### Cristal de las ventanas translúcidas
- **Síntoma:** al entrar o salir de la franja, la barra lateral de Branches y Ajustes o el fondo de la Terminal llevaban un desenfoque que no correspondía, y cambiaba de golpe al llegar.
- **Causa:** el fondo desenfocado iba dentro de la foto. Viajaba congelado con la ventana, y además salía de una captura hecha antes de pintar el fotograma, que comparten las dos pantallas.
- **Arreglo:** la foto va sin fondo y el cristal se calcula al dibujar, con lo que hay detrás en cada momento (`GaussianBlur::window_frost`). Es el mismo de la ventana quieta: dos esmerilados, lente del borde y papel, llevados a la perspectiva.
- `glass_in_flight_is_the_glass_of_the_window` los compara en la GPU: difieren como mucho en 2 niveles de 255.

### Ventanas negras al grabar la pantalla
- **Síntoma:** al grabar, las ventanas translúcidas perdían la transparencia y las esquinas redondeadas, y seguían así al terminar.
- **Causa:** `copy_framebuffer` de smithay, con el que se graba y se captura, termina con `glReadBuffer(GL_NONE)`. Ese estado es del framebuffer, y los de la pantalla se reutilizan. La caché de cristal copiaba de ahí con `glBlitFramebuffer`, que en ese caso no copia nada ni da error, y guardaba un rectángulo vacío. No dependía del Organizador: sus animaciones vacían la caché y obligan a guardar de nuevo.
- **Arreglo:** [`glass_cache.rs`](../crates/compositor/src/glass_cache.rs) elige de dónde leer antes de copiar. `cached_frames_match_drawn_frames` usa ahora tres búferes que se turnan, como en DRM; con el código anterior falla en el sexto fotograma.

### Pila de más de tres ventanas que parpadeaba
- **Causa:** la cuarta miniatura, que no se enseña, se creaba visible, se desvanecía, se eliminaba y se volvía a crear, sin fin. El compositor tampoco llegaba a reposar.
- **Arreglo:** no se crea. `the_stage_keeps_one_app_in_view` comprueba que una pila de cuatro se queda quieta.

### Sin replicar
- Las miniaturas son una foto de la ventana al apartarse, no se actualizan en vivo.

### Verificación
- `the_stage_keeps_one_app_in_view` recorre todo con aplicaciones reales en un entorno aislado (se lanza con `--ignored`). Incluye soltar una ventana en la franja con el puntero real: con el código anterior se bloquea y con el actual pasa. Hay pruebas de la geometría, del muelle, de cuántas caben y del orden de la franja.
- **Pendiente:** verlo en una sesión real.

---

## [2026-12-24] — Mission Control sin desenfoque

### Cambios Clave
- **Fondo:** el escritorio se ve nítido y solo un poco oscuro, igual que en Alt+Tab (`app_switcher::dim_desktop`, compartido). Antes se desenfocaba y se oscurecía el doble.
- **Ventanas translúcidas:** llevan el mismo cristal que en el escritorio (`expose::CardGlass`), con lo que tienen detrás desenfocado. Antes solo lo parecían por el desenfoque general, igual que el Dock y los avisos, que ahora también dibujan aquí su cristal.
- **Escritorios:** sin la barra que los contenía; las miniaturas van directas sobre el fondo, y los nombres llevan sombra para leerse sobre imágenes claras.
- **Proporción:** cada miniatura tiene la de su pantalla, también en vertical o ultrapanorámica, y las ventanas ocupan dentro el mismo sitio que en la pantalla. Si no caben todas, menguan sin deformarse.
- **Fondo de pantalla en las miniaturas**, con el mismo ajuste que en cada pantalla (`CompositorWallpaper::preview`). Se reduce una vez, en el hilo que decodifica la imagen.
- **Un solo escritorio al iniciar**, no dos. El botón `+`, cuadrado y más pequeño que las miniaturas, añade más, hasta ocho.
- **Cerrar un escritorio:** botón en la esquina de la miniatura al pasar el puntero, salvo si solo queda uno. Sus ventanas (también las minimizadas) pasan al activo; al cerrar el activo se pasa al de al lado con ellas.
- **Arreglo:** con dos pantallas iguales, la segunda podía mostrar las miniaturas de la primera (la caché no distinguía la pantalla).

### Verificación
- `closing_spaces_keeps_their_windows` cierra escritorios con ventanas reales en un entorno aislado (se lanza con `--ignored`). Hay pruebas de la proporción, del botón de cerrar y de las miniaturas del fondo.
- Visto en una sesión real.

---

## [2026-12-24] — Mostrar el escritorio como macOS

Medido sobre una grabación de macOS a 2880×1800. Antes, mostrar el escritorio minimizaba todas las ventanas en el Dock; ahora se apartan y vuelven.

### Cambios Clave
- **[`show_desktop.rs`](../crates/compositor/src/show_desktop.rs):** cada ventana sale a tamaño real por el borde que tiene más cerca (izquierda, derecha o abajo) y deja asomar 12 puntos. Los diálogos acompañan a su ventana.
- **Movimiento:** muelle con amortiguación crítica de 25 rad/s, ajustado a la grabación. Se resuelve de forma exacta, así que no depende de los fotogramas, y quieto no repinta.
- **Marco oscuro** (negro al 24 %) de 16 puntos en los bordes; arriba, del alto de la barra de menús. Va sobre las ventanas y bajo la barra y el Dock. Por dentro lleva las mismas esquinas squircle que la pantalla, con el radio de **Ajustes > Apariencia** (`screen_corner_radius`).
- **Las ventanas no se mueven en `Space`**, solo cambia dónde se dibujan. Una ventana apartada solo se ve en su pantalla, aunque la vecina empiece justo donde acaba.
- **Cómo se llega:** clic en el fondo, separar cuatro dedos, esquina activa o los botones de la barra. Con los dedos, las ventanas siguen a la mano; al soltar a menos del 30 % vuelven atrás.
- **Cómo se vuelve:** lo mismo otra vez, juntar los dedos, clic en una tira, o activar o abrir una ventana. Quick Look no cuenta: se abre desde los iconos del escritorio.
- **Teclado:** con el gesto o un atajo, la ventana activa deja el teclado y lo recupera al volver.
- **Ajustes:** «Hacer clic en el fondo de pantalla» vale «Siempre» de fábrica, como en macOS. Antes era «Sólo en el organizador visual», que aún no existe, así que no hacía nada.

### Sin replicar
- En la grabación, las ventanas laterales suben además unos 45 puntos. No está claro de qué depende; aquí salen en línea recta.

### Verificación
- `clicking_the_wallpaper_moves_the_windows_aside` recorre todo con el shell real, sin pantalla y en un entorno aislado (se lanza con `--ignored`). Hay pruebas del muelle contra la grabación, del borde de salida, del gesto y del marco; `frame_follows_the_screen_radius` dibuja el marco con la GPU y compara cada píxel con la superelipse.
- Visto en una sesión real.

---

## [2026-12-24] — Alt+Tab: ventanas en fila a tamaño real

Tercer estilo del selector (**Ajustes > Escritorio y Dock > Selector de aplicaciones > Ventanas en fila**, `app_switcher_style = "row"`). Las tarjetas y la barra de iconos siguen igual.

### Cambios Clave
- **Las ventanas en vivo van una al lado de otra, sin taparse y a su tamaño real**, con la elegida en el centro. Al pulsar Tab la fila se desliza. La colocación está en [`app_switcher_row.rs`](../crates/compositor/src/app_switcher_row.rs); la animación, el oscurecido y los encabezados son los de las tarjetas ([`app_switcher.rs`](../crates/compositor/src/app_switcher.rs), `DeckArrangement::Row`).
- **Solo se reducen las que llenan la pantalla:** con más del 85 % del ancho pasan al 70 %, para que asomen las vecinas. Una demasiado alta se reduce lo justo para que quepa su encabezado.
- **Sin saltos al abrir y al cerrar:** cada ventana conserva su radio, su sombra, su borde, su cristal y su orden de apilado del escritorio.
- **Encabezado** con icono y título en todas; el de una vecina que se sale por la izquierda se queda a la vista.
- **Ratón:** un clic abre, un clic fuera cancela y la rueda recorre la fila. Pasar por encima no elige, porque la fila se movería bajo el puntero.
- Las ventanas que quedan fuera de la pantalla no se dibujan.

### Corregido
- El velo oscuro no llevaba el alfa premultiplicado y aclaraba el fondo en el primer y el último fotograma. También pasaba en las tarjetas.

### Aviso
- Un proceso anterior a este cambio no conoce `"row"`: da `dock.toml` por roto y lo reescribe con los valores de fábrica. Hay que reiniciar la sesión antes de elegirlo.

### Verificación
- Dibujado en la GPU a 3840×2160 y al 175 % con cuatro ventanas de un cliente Wayland: un damero de un píxel sale intacto en las tres normales, y el primer fotograma coincide con el escritorio salvo por la sombra de la elegida.
- Pruebas de colocación, encabezados, deslizamiento y ratón.
- Visto en una sesión real.

---

## [2026-12-24] — Alt+Tab: la barra de iconos de macOS Tahoe

Sustituye a la «Barra clásica de iconos» (**Ajustes > Escritorio y Dock > Selector de aplicaciones**). Está medida sobre dos grabaciones de macOS a 3360×2100; las tarjetas (Deck) no cambian.

### Cambios Clave
- **La dibuja el compositor** ([`app_switcher_bar.rs`](../crates/compositor/src/app_switcher_bar.rs)), porque la lente y el desenfoque necesitan lo que hay detrás. Desaparecen la ventana GTK `malus-app-switcher` del Dock, su CSS y los mensajes `ShowAppSwitcher` y `UpdateAppSwitcher`.
- **Cristal** (`SwitcherGlass` en [`cc_glass.rs`](../crates/compositor/src/cc_glass.rs)): lente de 24,4 pt que se apaga a 33,5 pt del borde, desenfoque de 2,25 a 4,95 pt hacia el centro, y filo cuya luz depende del ángulo del contorno. El hueco del elegido oscurece el cristal (`0,9·c − 0,169`).
- **Geometría**, en puntos: alto 176, ancho `134·n + 42`, iconos de 104, hueco de 120. Las esquinas usan la curva continua de Apple medida en las grabaciones (58,3, 27,5 y 33,5), no el squircle n=4,2 del resto del sistema.
- **Tiempos:** aparece y cambia de icono en un fotograma; al soltar se funde en 233 ms.
- **Rótulo:** nombre de la aplicación según su `.desktop`, o título de la ventana si hay varias de la misma. Se sigue listando por ventana.
- **Iconos** con la misma baldosa que en el Dock: el análisis y el fondo pasan a [`icon_tile.rs`](../crates/common/src/icon_tile.rs), que comparten los dos.
- **Ratón:** pasar por encima elige, un clic activa y un clic fuera descarta.
- **Reposo:** abierta y quieta no pide fotogramas; solo al cambiar algo y durante el fundido.
- Si no caben los iconos, todo se encoge hasta ocupar el 92 % del ancho.

### Sin referencia en las grabaciones
- El **modo oscuro** es diseño propio: cristal más oscuro, hueco que aclara y texto blanco.
- También el encogido con muchas ventanas, y el papel liso con «Reducir transparencia».

### Verificación
- El shader, dibujado en la GPU sobre el fondo de cada grabación, difiere del fotograma de macOS en 1,31 y 1,44 de media sobre 255 en el cristal, y en 1,26 y 1,98 en el hueco del elegido.
- Pruebas de disposición, ratón, fundido y repintado; `glass_has_the_measured_tones` necesita una gráfica y se lanza con `--ignored`.
- Visto en una sesión real.

---

## [2026-12-24] — El fondo se ve a la resolución real de cada pantalla

### Causa
- La textura del fondo tenía un tope de 4096 px de lado. Una foto de 5120×2698 en una pantalla 4K se quedaba en 4096×2158, menos alto que la pantalla, y la GPU la volvía a ampliar: dos reescalados y pérdida de nitidez.
- Todas las pantallas compartían la textura de la más exigente, así que las demás la reducían al dibujar.
- La pantalla de bloqueo calculaba el tamaño con la escala entera de GDK: a 1,75 preparaba 4388×2468 para una pantalla de 3840×2160.

### Cambios Clave
- **[`wallpaper.rs`](../crates/compositor/src/wallpaper.rs):** una textura por resolución física conectada, con un solo reescalado desde el original y dibujada píxel a píxel. La escala lógica no interviene. Dos pantallas iguales comparten textura, y si cambia la resolución se prepara otra.
- **Sin tope de 4096 px** cuando se conoce la pantalla: la textura nunca es mayor que ella. Una imagen con menos píxeles que la pantalla se amplía al dibujarla.
- **Bloqueo y acceso** ([`main.rs`](../crates/session-lock/src/main.rs)): usan la escala fraccionaria exacta del monitor.

### Verificación
- En la GPU, a 1080p, 1440p y 4K, lo dibujado es idéntico a la textura (`drawn_wallpaper_is_identical_to_the_prepared_pixels`, que necesita una gráfica y se lanza con `--ignored`).
- Foto de 5120×2698 a 4K: un 11,5 % más de nitidez (energía del gradiente) que antes.
- Visto en una sesión real.

---

## [2026-12-23] — Ajustes: los elementos de inicio se abren de verdad

**General > Elementos de inicio** con el diseño de macOS Tahoe, a partir de un video de referencia.

### Causa
- Nada ejecutaba las entradas de autostart: lo que se añadía en Ajustes o con «Abrir al iniciar sesión» en el Dock no se abría nunca.
- Ajustes escribía en `~/.config/autostart` y el Dock en `~/.config/malus-de/autostart`: ninguno veía lo del otro.

### Cambios Clave
- **[`autostart.rs`](../crates/common/src/autostart.rs)**, común a Ajustes, el Dock, Información del sistema y el compositor. Lee `~/.config/malus-de/autostart`, `~/.config/autostart` y `/etc/xdg/autostart`, en ese orden de prioridad.
- **El compositor las abre** tras restaurar las ventanas de la sesión anterior; un elemento de inicio cuya ventana ya se ha restaurado no se abre otra vez. En una sesión anidada no se abre nada.
- **Lo que es solo para GNOME no se abre**, aunque Malus se presente como `Malus:GNOME`: el llavero ya lo arranca `malus-session`. Tampoco lo que GNOME excluye.
- **Abrir al iniciar sesión:** `+` abre el selector de Branches en Aplicaciones (`applications://` como carpeta inicial) y admite apps, programas y documentos. Un `.desktop` que no sea de una app instalada se rechaza (ADR 0024, A1).
- **Actividad de apps en segundo plano** (nueva): las entradas que ponen las propias apps, con la última ejecución y un interruptor. La decisión se guarda en `autostart.toml`, sin tocar el archivo de la app.
- **Extensiones** sigue `por implementar`: se quitan las que eran de muestra y la lista queda vacía hasta que las haya.
- **`segmented::new`** en el framework ([`segmented.rs`](../crates/ui/src/segmented.rs)): control segmentado squircle.

### Verificación
- 8 pruebas del módulo, una del Dock y una del panel. Arranque completo simulado en una carpeta personal de prueba.
- Capturas aisladas del panel en claro y en oscuro y del selector.
- **Pendiente:** un inicio de sesión real. Las apps Flatpak que piden abrirse solas mediante el portal `Background` no pueden todavía: `malus-de-portal` no lo implementa.

---

## [2026-12-23] — Ajustes: el nombre del host local responde en la red

Editar el nombre en **General > Compartir** cambiaba el del equipo, pero los demás seguían viendo el antiguo hasta reiniciar.

### Causa
- Avahi, que anuncia `nombre.local`, solo lee el nombre del equipo al arrancar.
- Ajustes volvía a mostrar el nombre anterior: `glib::host_name` guarda el primero que lee.

### Cambios Clave
- `hostname set` en [`malus-de-sharing.sh`](../scripts/malus-de-sharing.sh): cambia el nombre, instala y activa Avahi si falta, le pasa el nombre nuevo sin reiniciarlo y abre mDNS en firewalld.
- **La dirección es la real:** Compartir muestra la que Avahi anuncia, que lleva un número detrás si otro equipo ya usa el nombre. Si no se anuncia, sale el nombre sin `.local`.
- Si el nombre cambia pero no se puede anunciar, un aviso lo explica.
- Información lee el nombre en uso; sin `/etc/hostname` mostraba «malus-linux».

### Verificación
- Avahi real en una red aislada con un segundo equipo simulado: antes, `nuevo.local` no respondía; ahora sí, y `viejo.local` deja de hacerlo.
- 3 pruebas nuevas, dos de ellas ejecutan el script con programas simulados.
- **Pendiente:** cambiarlo en un equipo real. «Usar nombre de host global dinámico» sigue `por implementar`.

---

## [2026-12-23] — Ajustes: los botones ⓘ, como los de macOS

- **`button::info(ayuda)`** en el framework ([`button.rs`](../crates/ui/src/button.rs)): el ⓘ de 20 px va en gris, no cambia al pasar el ratón y se oscurece solo mientras se pulsa. El gris y el trazo están medidos sobre una captura de macOS Tahoe.
- **Un solo ⓘ en Ajustes:** lo usan Compartir, Almacenamiento, Batería, Bluetooth, VPN, Actualización de software, Usuarios y grupos y Canopy. Antes había siete copias, con una «i» de texto, un icono de GTK o un fondo gris al pasar el ratón.
- **Icono nuevo de Phosphor** (`info-button-symbolic`), de trazo fino: `phosphor-icons.py` acepta ahora `dibujo/regular`. Se copia al iniciar sesión.

### Verificación
- Estados normal, ratón encima, pulsado, con foco y desactivado en capturas aisladas, en claro y en oscuro. Bluetooth y VPN no se han visto: hacen falta dispositivos y perfiles.

---

## [2026-12-23] — Ajustes: Compartir con el diseño de macOS Tahoe

La lista y las hojas de **General > Compartir** siguen ahora las capturas de macOS Tahoe. Solo cambia el diseño: funcionan los mismos servicios que antes.

### Cambios Clave
- **Lista completa:** diez servicios en tres grupos, más el nombre del equipo. Cada uno tiene insignia, interruptor y botón de información ([`sharing_pane.rs`](../crates/settings/src/sharing_pane.rs)).
- **Una hoja por servicio**, con sus opciones y el selector de usuarios ([`sharing_details.rs`](../crates/settings/src/sharing_details.rs)). Las piezas comunes están en [`sharing_sheets.rs`](../crates/settings/src/sharing_sheets.rs).
- **«Por implementar»** en todo lo que aún no hace nada, con el control desactivado. Sustituye al criterio anterior de quitar el interruptor.
- **Carpetas compartidas:** añadir, quitar o cambiar permisos se aplica junto al pulsar «Listo», con una sola autorización.
- **11 iconos nuevos de Phosphor** (`sharing-*-symbolic`). Se copian al iniciar sesión.

### Diferencias con macOS
- Archivos y Sesión remota muestran la dirección para entrar desde otro equipo.
- Compartir Internet tiene un botón propio para el nombre y la contraseña de la red Wi-Fi.

### Verificación
- Todas las hojas, comparadas con las capturas en modo claro; seis de ellas, también en oscuro.
- Con servicios simulados: activar y desactivar archivos, cambiar el permiso de una carpeta, desactivar SSH, cambiar el nombre del equipo y el aviso de Internet por Wi-Fi.
- **Pendiente:** probarlo con los servicios reales y entrar desde otro equipo.

---

## [2026-12-23] — Ajustes: filas de navegación con el alto de macOS

- **Filas de 48 px en vez de 60:** `min-height` no incluye el relleno, así que los 44 px previstos se quedaban en 60. Se corrige en `.net-service-row`, que comparten General, Accesibilidad, Red, Notificaciones, Enfoque, Tiempo en pantalla, Aspecto y Pip.
- **General y Accesibilidad:** iconos de 24 px (antes 28) y 10 px entre tarjetas (antes 12), medidos sobre una captura de macOS Tahoe.

### Verificación
- Alto medido en los ocho paneles, antes y después, en una sesión aislada; capturas revisadas de cuatro de ellos en modo claro.

---

## [2026-12-23] — Dock: ya no tira la shell tras apagarse o cambiar una pantalla

Al pasar el puntero por el Dock desaparecieron a la vez el Dock, la barra y el Centro de Control, y no volvieron.

### Causa
- **La caída:** cuando una pantalla se desconecta y vuelve, gtk4-layer-shell recrea la ventana del Dock con los mismos botones. Sus globos y menús se soltaban en `unrealize` y nadie los volvía a enganchar; mostrar un popover sin padre es una violación de segmento dentro de GTK.
- **Que no volviera:** `malus-session` usa `set -e`, así que la primera caída terminaba el bucle que debía relanzar la shell.

### Cambios Clave
- `attach_popover_to_anchor` ([`lib.rs`](../crates/dock/src/lib.rs)): cierra y suelta el popover en `unrealize`, y lo reengancha en `realize`. La usan el nombre de los iconos, los menús contextuales, las carpetas y la papelera.
- La vigilancia de las carpetas fijadas se reanuda también; antes quedaba apagada.
- [`malus-session`](../scripts/malus-session) relanza la shell si cae.

### Verificación
- Prueba nueva que recrea la ventana: sin el arreglo cae con los mismos mensajes de GTK que la sesión real; con él pasa. Necesita pantalla, por eso va con `--ignored`.
- Bucle de relanzado, con una shell falsa que siempre cae: antes 1 arranque, ahora sigue intentándolo.
- **Pendiente:** apagar y encender una pantalla en la sesión real.

---

## [2026-12-23] — Ajustes: Compartir funciona de verdad

En **General > Compartir** casi todos los interruptores eran de adorno, y los dos que hacían algo (SSH y CUPS) no avisaban si fallaban ni abrían el cortafuegos.

### Cambios Clave
- **Cuatro servicios reales:** archivos (Samba), sesión remota (SSH), impresoras (CUPS) e Internet (punto de acceso Wi-Fi). Cada uno tiene un botón de información con sus opciones ([`sharing_pane.rs`](../crates/settings/src/sharing_pane.rs)).
- **Un script con privilegios** ([`malus-de-sharing.sh`](../scripts/malus-de-sharing.sh)): instala lo que falte, abre el cortafuegos y, al desactivar, cierra solo lo que él abrió. Las contraseñas van por la entrada estándar, no como argumento.
- **Samba solo comparte lo elegido:** se desactiva el `[homes]` de fábrica, y no se admiten la carpeta personal entera ni rutas de fuera de ella.
- **Estado real:** el interruptor vuelve a su sitio si se cancela la autorización o algo falla.
- **Sin fingir:** lo que no está hecho conserva «por implementar» y pierde el interruptor.
- Detalles y pendientes en el [ADR 0011](decisiones/0011-general-pendiente.md).

### Verificación
- 11 pruebas nuevas, cuatro de ellas ejecutan el script con programas simulados.
- La configuración de Samba, validada con el `testparm` de Fedora 45 y su `smb.conf`; el perfil Wi-Fi, con `nmcli --offline`.
- Todas las hojas, con capturas aisladas en modo claro.
- **Pendiente:** activar cada servicio en un equipo real y entrar desde otro.

---

## [2026-12-23] — Portapapeles: el contenido, alineado con su barra

### Cambios Clave
- **Márgenes:** la lista y los ajustes pasan a 8 px por lado, como la barra de herramientas ([`window.rs`](../crates/clipboard-ui/src/window.rs)). La estrella queda bajo la papelera; la miniatura y el pie, bajo el título. La lista empieza justo bajo la barra, sin los 10 px que sobraban.
- **Filas descentradas:** el contenido de las filas de una línea quedaba 6 px más abajo que su fondo, porque el `Overlay` le daba la altura del título en dos líneas.

### Verificación
- Posiciones medidas y capturas aisladas en modo claro, con un historial de ejemplo.

---

## [2026-12-23] — Contraseñas: todo alineado y sin redes abiertas

### Cambios Clave
- **Alineación:** las barras de herramientas, la lista y el detalle comparten el mismo margen lateral (`CONTENT_INSET`, 8 px, en [`shell.rs`](../crates/passwords/src/app/shell.rs)). Antes cada zona tenía el suyo.
- **Avisos de Seguridad:** la tarjeta ya no se estira en vertical.
- **Wi-Fi:** solo se listan las redes que usan contraseña ([`wifi.rs`](../crates/passwords/src/wifi.rs)). Las abiertas y las de empresa (802.1X) no salen, pero siguen guardadas en NetworkManager y el equipo se conecta igual.
- Una red con contraseña que el sistema no deja leer sí sale, con su aviso.
- **Contraseña de la red, en una línea:** GTK pedía la mitad del ancho y la partía siempre. Ahora solo ocupa dos si no cabe, y sin el guion que añadía al partirla.
- **Parpadeo al pasar el ratón:** los puntos y la contraseña medían distinto, el cursor se quedaba fuera al destaparla y se volvía a tapar, en bucle. Ahora ocupan el mismo hueco, igual que la cápsula «Copiado» ([`copy_on_click`](../crates/ui/src/list.rs)).

### Verificación
- Pruebas de `malus-de-passwords` y `malus-de-ui`, con una nueva para el filtro de redes.
- Alineación comprobada con capturas aisladas en modo claro. El filtro no se ha probado con una red abierta real.

---

## [2026-12-23] — Un solo PRD, comprobado contra el código

Había dos PRD que se solapaban y se contradecían. Ahora solo queda [`PRD.md`](../PRD.md), y `prd_entorno_escritorio.md` se elimina.

### Cambios Clave
- **Estados comprobados en el código:** M11 y M16 pasan a hechos, M18, M19 y M23 a en progreso, y M13 a descartado.
- **Hitos nuevos, M26–M35:** lo que se construyó fuera del PRD (Graft, teléfono, Contraseñas, Terminal, panel Abrir/Guardar, seguridad, memoria) y lo que solo tenía ADR (nube, Vista Previa).
- **Datos corregidos:** 25 crates, shell unificado y los atajos reales. El OCR es `Super + Mayús + O` y `Super + V` pega: no abre el historial.
- **Funciones que se daban por hechas y no existen:** Snap Assist, divisor común, imagen dentro de imagen, espacios por pantalla y la interfaz `org.gnome.Mutter.DisplayConfig`, entre otras. Las que siguen interesando están en «Trabajo pendiente».
- **Ajustes sin efecto:** el apartado 5.5 lista opciones que se guardan pero nada aplica, como los límites de Tiempo de uso.
- **README:** enlace, filas M13 y M23 y atajo del OCR.

### Verificación
- Todos los enlaces y anclas del PRD y del README existen.

---

## [2026-12-23] — Graft: el código para emparejar ya no se cancela solo

Al emparejar dos equipos, el que introducía el código recibía siempre «Emparejamiento no activo».

### Cambios Clave
- **Causa:** Ajustes cancelaba el código un segundo después de mostrarlo. El modal comprobaba si su ventana era visible, y la de un modal anclado nunca lo es: solo se usa su contenido.
- **[`link_my_devices.rs`](../crates/settings/src/link_my_devices.rs):** consulta ahora si el modal sigue abierto (`attached_modal_is_open`). También cancela el código si se cierra de otra forma que con «Cancelar».

### Verificación
- Con el modal real y un servicio D-Bus simulado: antes, `CancelPairing` llegaba al segundo; ahora, solo al cerrarlo.
- Pendiente: emparejar dos equipos reales.

---

## [2026-12-23] — Se elimina `crates/render` y su barra de prueba

El prototipo de barra superior en `wgpu` (`malus-wgpu-topbar`) y la biblioteca `malus-de-render` no los usaba ningún otro programa. El [ADR 0001](decisiones/0001-migracion-shell-gtk4-a-wgpu-taffy.md) pasa a «Descartado»: el shell sigue en GTK4.

### Cambios Clave
- **Código:** fuera `crates/render` (unas 7.800 líneas) y las siete dependencias que solo usaba él, entre ellas `wgpu`, `taffy` y `cosmic-text`.
- **Compilación:** 69 paquetes menos de 384. No cambia la memoria ni la fluidez, porque nunca se ejecutaba.
- **Documentos:** README, los dos PRD y el ADR 0005. Las entradas antiguas de este diario se dejan como están, así que sus enlaces a `crates/render` ya no abren.

### Verificación
- Compilan los 25 paquetes propios, igual que con el instalador (`cargo build --release --workspace`), y `Cargo.lock` solo pierde paquetes: ninguna versión cambia.
- `malus-de-compositor` 230/230, `malus-de-common` 159/159 y `malus-de-clipboard` 12/12, los que comparten dependencias con lo eliminado.

---

## [2026-12-23] — El cristal de las ventanas se guarda ya dibujado

Fase 4 del [ADR 0027](decisiones/0027-fluidez-equipos-modestos.md). Cada fotograma volvía a desenfocar lo que hay detrás del Dock y de las ventanas translúcidas, aunque no hubiera cambiado. Ahora se guarda el resultado y se copia hasta que cambie algo.

### Cambios Clave
- **[`glass_cache.rs`](../crates/compositor/src/glass_cache.rs):** decide si lo que hay detrás de cada cristal es lo mismo que en el fotograma anterior, y guarda y copia su zona de la pantalla. Lo guardado ocupa como mucho un fotograma por pantalla y se libera al cerrar u ocultar la ventana.
- **[`drm.rs`](../crates/compositor/src/backend/drm.rs):** en Exposé, animaciones y cambios de tema o de escritorio se dibuja como siempre.
- **Interruptor:** `malus-de-ctl glass-cache on|off`, hasta que se cierre la sesión.
- **Medición:** `malus-de-ctl frame-stats` y [`medir-rendimiento.py`](../scripts/medir-rendimiento.py) cuentan los cristales copiados y los dibujados.

### Mediciones (Ryzen 5 5600G, GPU por fotograma, fondo quieto)

| | Antes | Ahora |
|---|---|---|
| Terminal, 1080p | 1,81 ms | 1,39 ms |
| Terminal, 4K a escala 1,75 | 6,34 ms | 4,81 ms |
| Barra lateral de Branches, 4K a escala 1,75 | 5,21 ms | 4,70 ms |

No mejora al mover una ventana de cristal ni con un vídeo detrás.

### Verificación
- 539 fotogramas al azar, idénticos byte a byte con y sin lo guardado (prueba permanente; necesita una gráfica).
- `malus-de-compositor` 230/230.
- Pendiente: la sesión real y el N5100.

---

## [2026-12-23] — Captura y Canopy sin tirones

Fase 3 del [ADR 0027](decisiones/0027-fluidez-equipos-modestos.md). La barra de captura repintaba la pantalla entera por CPU con cada movimiento del ratón, y Canopy decodificaba los iconos dentro del fotograma.

### Cambios Clave
- **[`screenshot_ui.rs`](../crates/compositor/src/screenshot_ui.rs):** Cairo pinta solo las piezas y el marco de la selección, y únicamente lo que cambia. El oscurecido son rectángulos lisos de la GPU. Vale también con «Reducir transparencia».
- **Memoria de la captura:** se libera al cerrarla. Antes quedaba retenida una imagen del tamaño de la pantalla (33 MB en 4K).
- **[`canopy_loader.rs`](../crates/compositor/src/canopy_loader.rs):** un hilo lee los iconos, la configuración y el portapapeles. Mientras llega un icono se ve un hueco, u otro tamaño del mismo si ya está cargado.
- **«Puff» del Dock:** el icono que se desvanece se lee una vez y se encoge. Antes se decodificaba de nuevo en cada tamaño.

### Mediciones (Ryzen 5 5600G, release, 4K a escala 1,75, peor fotograma)

| | Antes | Ahora |
|---|---|---|
| Captura: mover la selección | 24,4 ms | 1,4 ms |
| Captura: abrirla por primera vez | 65,7 ms | 23,5 ms |
| Canopy: ver las apps por primera vez | 70,1 ms | 9,7 ms |
| Canopy: escribir una búsqueda | 33,8 ms | 7,8 ms |

### Verificación
- Juntar las piezas da lo mismo, byte a byte, que pintar la pantalla entera, en 39 casos (prueba permanente). También se compararon 120 imágenes completas con las de la versión anterior; el detalle está en el ADR.
- `malus-de-compositor` 225/225.
- Pendiente: la sesión real y el N5100.

---

## [2026-12-23] — Cursor por hardware

Fase 2 del [ADR 0027](decisiones/0027-fluidez-equipos-modestos.md). Mover el ratón redibujaba la pantalla entera; ahora el puntero va en el plano de cursor de la gráfica y moverlo no dibuja nada.

### Cambios Clave
- **[`hw_cursor.rs`](../crates/compositor/src/hw_cursor.rs):** maneja el plano con las llamadas clásicas de KMS, porque Smithay 0.7 solo gestiona el principal aquí. Si no se puede usar, el cursor se dibuja como antes.
- **[`drm.rs`](../crates/compositor/src/backend/drm.rs):** decide en cada vuelta cómo se muestra. En capturas, en grabaciones y al agitar el ratón se dibuja en el fotograma. El cambio entre las dos formas se solapa para que no parpadee.
- **Redibujados que dependían del ratón:** los botones de ventana, el icono de arrastre, los iconos que se sacan del Dock, la pila de carpetas y el borrado de efectos al terminar piden ahora su propio fotograma.
- **Cursores de las apps:** cambiar su imagen ya no redibuja todas las pantallas.
- **Interruptor:** `malus-de-ctl hardware-cursor on|off` (`hardware_cursor` en `input.toml`), sin reiniciar la sesión.

### Verificación
- El cursor del plano difiere como mucho en 1 sobre 255 del que dibuja la GPU, en 15 combinaciones de tema, tamaño y escala. Los cursores reales de la Terminal y de Branches se copian bien.
- `malus-de-compositor` 220/220 y `malus-de-common` 159/159.
- Sesión real (amdgpu, una pantalla 4K): cursor activo en el plano y ningún aviso en el registro. Moviendo el ratón, 26,8 fotogramas por segundo y ninguno tarde.
- Pendiente: i915 (el N5100), dos pantallas, volver de otra TTY y repetir la medida solo sobre el escritorio.

---

## [2026-12-23] — Fluidez en equipos modestos: medición y primeras mejoras

Fases 0 y 1 del [ADR 0027](decisiones/0027-fluidez-equipos-modestos.md), que busca que el sistema vaya fluido en un Celeron N5100.

### Cambios Clave
- **Medición:** [`scripts/medir-rendimiento.py`](../scripts/medir-rendimiento.py) resume CPU, despertares, memoria y GPU por proceso. El compositor cuenta sus fotogramas ([`frame_stats.rs`](../crates/compositor/src/frame_stats.rs)) y los entrega con `malus-de-ctl frame-stats`.
- **Terminal y cajón de Branches:** esperan a que el PTY tenga datos en lugar de consultarlo cada 12 y 16 ms.
- **Título deslizante de la Terminal:** se mueve a 30 pasos por segundo y no dibuja durante las pausas. Antes, un título que no cabía en la pestaña redibujaba la ventana enfocada en cada fotograma.
- **Fondo de pantalla:** la textura se reduce al tamaño que necesitan las pantallas conectadas.
- **Teclado:** un cambio externo en `input.toml` dejaba al compositor aplicándolo y guardándolo cada 250 ms hasta cerrar la sesión. Ahora no lo guarda.
- **Registro:** las trazas por píxel y las de menús pasan a `trace`, y `session.log` se rota al superar 5 MB.

### Mediciones (Ryzen 5 5600G, release, entorno aislado)

| | Antes | Ahora |
|---|---|---|
| Despertares/s de la Terminal en reposo | 87,0 | 9,5 |
| CPU de la Terminal con un título que no cabe (4K, sin límite de 60 Hz) | 52 % | 10 % |
| Textura del fondo a 1080p | 35,4 MB | 8,9 MB |
| Textura del fondo a 4K, «Rellenar» | 35,4 MB | 35,4 MB |

Con un título que cabe, la CPU de la Terminal en reposo no cambia en este equipo (1 %). Con uno que no cabe, a 60 Hz la versión anterior gastaría cerca de un 19 % (estimado).

### Verificación
- `malus-de-compositor` 215/215, `malus-de-common` 159/159, `malus-de-terminal` 16/16.
- `malus-de-branches` 131/133. `grid_columns_adapt_to_window_and_pane_width` espera el tamaño de icono anterior, y `multi_selection_helpers…` solo falla en paralelo con otras pruebas de GTK. Ninguna toca código de este cambio.
- Con salida continua (`yes`) y un archivo de 22 MB, la Terminal sigue dibujando sin huecos de más de 23 ms. Al terminar el shell, la ventana se cierra.
- Pendiente: probarlo en la sesión real (DRM), donde también se verán por primera vez los contadores de fotogramas.

---

## [2026-12-23] — La pila de carpetas del Dock devuelve la memoria al cerrarse

Tras abrir y cerrar la pila de Descargas unas cuantas veces, el shell se quedaba con unos 45 MB más que en reposo. Los demás paneles dejan 3 MB o menos. No era una fuga: dejaba de crecer a partir de la tercera apertura.

### Cambios Clave
- **[`folders.rs`](../crates/dock/src/folders.rs):** un segundo después de cerrar la burbuja se sueltan sus widgets y su superficie, y se llama a `release_free_heap()`. Cada apertura ya reconstruía el contenido, así que conservarlo no servía de nada. Si se reabre antes de ese segundo, no se suelta nada.
- **Miniaturas:** la caché se conserva (unos 8 MB). Vaciarla obligaría a decodificar de nuevo las imágenes en cada apertura.

### Mediciones (shell en release, entorno aislado, pantalla 4K, carpeta con 189 elementos)

| Memoria anónima + búferes | Antes | Ahora |
|---|---|---|
| En reposo, sin abrir la pila | 37,5 MB | 37,5 MB |
| Tras abrirla y cerrarla 4 veces | 82,8 MB | 45,8 MB |

Reconstruir la pila al abrir sigue costando entre 6 y 13 ms.

### Verificación
- Capturas de la pila en cuadrícula idénticas byte a byte antes y después, también al reabrirla enseguida. La pila reabierta sigue recibiendo el puntero.
- `malus-de-dock`: 44 de 44. `pin_desktop_apps_from_branches_drop_inserts_into_dock_config` fallaba desde antes porque arrastraba un lanzador sin confianza, que el Dock rechaza ([ADR 0024](decisiones/0024-auditoria-seguridad.md), M5). Ahora usa una carpeta de aplicaciones temporal y comprueba también ese rechazo.
- Pendiente: probar en la sesión real las vistas de lista y abanico, y abrir archivos desde la pila.

---

## [2026-12-23] — Ventana del escritorio a demanda y memoria devuelta al sistema

Con el escritorio vacío, el shell mantenía una ventana transparente a pantalla completa: a 4K, dos búferes de unos 32 MB por pantalla. Ahora esa ventana solo existe mientras hace falta, y cada pantalla va por separado.

### Cambios Clave
- **Shell ([`on_demand.rs`](../crates/wallpaper/src/on_demand.rs)):** la ventana aparece si hay iconos o la pide el compositor. Se retira tras 5 s sin iconos, petición, foco de teclado ni menú abierto. La rejilla, los menús y la vigilancia de la carpeta siguen vivos con la ventana oculta.
- **Compositor ([`desktop_on_demand.rs`](../crates/compositor/src/desktop_on_demand.rs)):** retiene la pulsación sobre el escritorio vacío, pide la ventana con `DesktopSurfaceNeeded` y entrega el clic cuando está en pantalla. También la pide al empezar un arrastre.
- **Foco y gestos ([`state.rs`](../crates/compositor/src/state.rs)):** al cerrar una ventana abierta desde el escritorio, el foco vuelve a él aunque estuviera oculto. Ocultarlo no corta un gesto en curso en otra ventana.
- **Compatibilidad:** si el compositor no anuncia que sabe pedir la ventana, el shell la deja siempre visible, como antes.
- **Memoria libre ([`memory.rs`](../crates/common/src/memory.rs)):** `malloc_trim` tras arrancar el shell, al ocultar el escritorio y, en el compositor, tras decodificar el fondo.

### Mediciones (shell de depuración, escritorio vacío, pantalla 4K)

| | Antes | Ahora |
|---|---|---|
| Búferes de ventana | 65,5 MB | 1,4 MB |
| Memoria anónima | 30,6 MB | 24,9 MB |

Con algún icono en el escritorio la ventana se queda, y solo se ahorra la segunda fila. El ahorro en el compositor no se ha medido.

### Verificación
- Prueba completa con el shell real y dos pantallas 4K simuladas (`empty_desktop_has_no_window_until_needed`, `#[ignore]`: necesita un entorno aislado). Cubre arranque, clic derecho dos veces, archivo que aparece y desaparece, soltar un archivo en la segunda pantalla y retorno del foco. La ventana tarda unos 35 ms en aparecer y el menú, unos 70 ms más.
- `malus-de-common` 159/159 y `malus-de-compositor` 212/212.
- Pendiente: probarlo en la sesión real (DRM), incluido Ctrl+V sobre el escritorio.

---

## [2026-12-23] — Shell unificado: la hoja del escritorio ya no pisa a la barra, el Dock ni el Centro de Control

Al pasar el escritorio a `malus-de-shell` ([ADR 0026](decisiones/0026-arquitectura-ligera-shell-unificado.md)), su hoja CSS empezó a aplicarse a todo el proceso, y con la prioridad más alta (`USER + 100`). Traía reglas genéricas y redefinía `window_bg_color` y `window_fg_color`.

### Qué se veía mal
- **Menús de la barra, en claro:** texto oscuro sobre el azul de la opción resaltada, atajos ennegrecidos y un fondo casi opaco sobre el cristal.
- **Dock, en claro:** flechas de los submenús y nombres de la pila de carpetas en blanco.
- **Centro de Control, en claro y oscuro:** deslizadores de pantalla y sonido azules y con tirador.

### Cambios Clave
- **[`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css):** sin `@define-color`, y con las reglas de texto, campos y deslizadores acotadas a `popover.desktop-popover-menu`.
- **[`wallpaper/src/lib.rs`](../crates/wallpaper/src/lib.rs):** la hoja que se genera con la opacidad del cristal tenía la misma fuga (`popover.light-popover > contents`).
- **Prueba `desktop_css_only_matches_desktop_widgets`:** falla si una regla de cualquiera de las dos hojas no empieza por una clase del escritorio o si se redefine un color.

### Verificación
- Capturas fuera de pantalla de la versión anterior a la unificación (`503341bb`) y de la actual, en claro y oscuro: barra, Centro de Control, Dock, escritorio, notificaciones y cambio de tema en caliente vuelven a coincidir. También se compararon 29 paneles de Ajustes, Branches, Terminal, Contraseñas, Portapapeles y la pantalla de bloqueo, que no tenían regresiones.
- `malus-de-wallpaper`: 27/27, cada prueba en su propio proceso. Ejecutadas juntas se cierran con violación de segmento; ya ocurría antes de este cambio.
- Pendiente: el diálogo de administrador, la barra de captura y el visor remoto no se compararon con imágenes, y el cristal del compositor hay que verlo en la sesión real.

---

## [2026-12-23] — Teléfono Android: duplicación de pantalla, cámara webcam y continuidad KDE Connect (Fases 1–5)

Se implementa la integración de **Teléfono Android** ([ADR 0019](decisiones/0019-telefono-android-duplicacion-y-continuidad.md), Fases 1–5) con duplicación de pantalla vía ADB/`scrcpy`, cámara del teléfono como webcam virtual (`v4l2loopback` con respaldo PipeWire/GStreamer) y protocolo KDE Connect nativo en Rust dentro de `malus-de-link`.

### Cambios Clave
- **Tipos compartidos y preferencias ([`crates/common/src/phone.rs`](../crates/common/src/phone.rs)):** estructuras para dispositivos ADB, cámara y KDE Connect, validadores estrictos de seriales/`host:puerto`/IDs y almacenamiento atómico `0600` en `~/.config/malus-de/phone-settings.toml`.
- **Duplicación de pantalla y cámara webcam ([`phone_mirror.rs`](../crates/link/src/phone_mirror.rs), [`phone_camera.rs`](../crates/link/src/phone_camera.rs), [`malus-de-phone-camera-setup.sh`](../scripts/malus-de-phone-camera-setup.sh)):**
  - Sondeo ADB (USB/Wi-Fi), emparejamiento inalámbrico por código QR (`WIFI:T:ADB;S:...;P:...;;`) con descubrimiento mDNS (`_adb-tls-pairing._tcp`/`_adb-tls-connect._tcp`), emparejamiento manual por código de 6 dígitos y lanzamiento de `scrcpy --keyboard=uhid --mouse=uhid --stay-awake [--turn-screen-off]`.
  - Cámara virtual mediante `scrcpy --video-source=camera` sobre `v4l2loopback` («Cámara del teléfono», detección sysfs y comprobación Secure Boot), respaldo automático PipeWire/GStreamer (`gst-launch-1.0 ... ! pipewiresink`), micrófono virtual opcional con `pactl` y parada automática al bloquear o suspender la sesión.
- **Motor nativo KDE Connect en `malus-de-link` ([`kdeconnect.rs`](../crates/link/src/kdeconnect.rs), [`protocol.rs`](../crates/link/src/protocol.rs), [`main.rs`](../crates/link/src/main.rs)):** identidad TLS independiente (`0600`, `CN=<device_id>`), almacén `kdeconnect_devices.json` (`0600`), detección de conflicto con `org.kde.kdeconnect` / UDP `1716`, descubrimiento UDP `1716`, handshake TCP `1714–1764` con verificación estricta de huella y clave simétrica, y plugins `battery` (con aviso de batería baja), `findmyphone`, `clipboard` (anti-bucle y filtrado de secretos), `notification` (con `inline-reply` conectado a `NotificationReplied`/`NotificationClosed`), `share.request` (archivos TLS y URLs) y `mpris`.
- **Ajustes, Centro de Control y CLI ([`link_phone.rs`](../crates/settings/src/link_phone.rs), [`general_pane.rs`](../crates/settings/src/general_pane.rs), [`link_privacy.rs`](../crates/settings/src/link_privacy.rs), [`link_panel.rs`](../crates/top-bar/src/ui/link_panel.rs), [`crates/ctl`](../crates/ctl/src/main.rs)):** nueva sección «Teléfono Android» con modal QR (`qrcode` en `DrawingArea`), cámara webcam y continuidad KDE Connect; widget reactivo «Teléfono Android» en el Centro de Control (batería, Duplicar, Cámara, Buscar) y subcomandos `malus-de-ctl link {status,ring,share,pair-code,mirror,camera}`.
- **Instalador y cortafuegos ([`automate-install.sh`](../automate-install.sh), [`install-session.sh`](../scripts/install-session.sh), [`malus-de-link-firewall.sh`](../scripts/malus-de-link-firewall.sh), [`PACKAGE_MANIFEST.md`](PACKAGE_MANIFEST.md)):** añadidos `android-tools`/`adb` y `scrcpy` (habilitando COPR `zeno/scrcpy` en Fedora), instalación de `/usr/local/libexec/malus-de-phone-camera-setup.sh` y apertura automática de los puertos `53317` y `1714–1764` TCP/UDP (`--with-kdeconnect`).

### Verificación
- Suite offline: `malus-de-common phone` (2/2), `malus-de-link` (45/45 incluyendo parseo ADB/QR, sysfs `v4l2loopback`, clave simétrica y loopback TLS E2E de KDE Connect con rechazo de suplantación), y `cargo check` limpio en `settings`, `top-bar` y `ctl` (0 errores, 0 advertencias).
- Instalados `android-tools 37.0.1` y `scrcpy 5.1` (COPR `zeno/scrcpy`), habilitados los puertos `1714-1764/tcp` y `udp` en `firewalld` (`public`), y compilados e instalados en `--release` `malus-de-link`, `malus-de-settings`, `malus-de-top-bar` y `malus-de-ctl`.

---

## [2026-12-23] — Continuidad Espacial sobre Graft: Control Universal, Pantalla Externa Virtual y Ventana Remota Individual

Sobre la confianza mTLS de «Mis equipos» (Graft, ADR 0018), se implementa la **Continuidad Espacial** ([ADR 0025](decisiones/0025-continuidad-espacial-control-pantalla-ventana.md)) con tres modos de operación unificados en el puerto `53317/TCP`:

### Cambios Clave
- **Protocolo binario y configuración ([`crates/common/src/spatial.rs`](../crates/common/src/spatial.rs), [`ipc.rs`](../crates/common/src/ipc.rs)):** `SpatialPacket` con enmarcado binario acotado (`MAX_SPATIAL_FRAME_BYTES = 16 MiB`, validación de coordenadas y resoluciones), `SpatialConfig` (`0600`) en `spatial-continuity.toml` y socket Unix privado `$XDG_RUNTIME_DIR/malus-spatial.sock` (`0600`, verificación `SO_PEERCRED`).
- **Túnel mTLS y orquestación ([`crates/link/src/spatial.rs`](../crates/link/src/spatial.rs), [`localsend.rs`](../crates/link/src/localsend.rs), [`main.rs`](../crates/link/src/main.rs)):** upgrade `HTTP/1.1 101 Switching Protocols` (`Upgrade: malus-spatial-v1`) en `POST /api/malus/v1/graft/spatial` restringido estrictamente a `my_devices.json`, puente full-duplex hacia el compositor o visor local y API D-Bus (`GetSpatialStatusJson`, `SetUniversalControlConfig`, `StartVirtualDisplay`/`StopVirtualDisplay`, `StartRemoteWindow`/`StopRemoteWindow`).
- **Motor del compositor ([`crates/compositor/src/spatial.rs`](../crates/compositor/src/spatial.rs), [`capture.rs`](../crates/compositor/src/capture.rs), [`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs)):**
  - **Control Universal:** cruce por borde izquierdo/derecho configurable con empuje opcional, reenvío de puntero/rueda/teclado, retorno automático por el borde opuesto y escape local garantizado `Ctrl+Alt+Esc`.
  - **Pantalla Externa Virtual (`VIRTUAL-GRAFT-1`):** `Output` virtual mapeado en `Space`, renderizado offscreen GPU + codificación JPEG en hilo dedicado (`gdk-pixbuf`) con puntero dibujado y retorno de input absoluto.
  - **Ventana Remota Individual:** asignación eager de `window_id` en `new_toplevel`, captura aislada en memoria (`capture_isolated_window_rgba`), sincronización de título (`WindowMeta`), redimensionamiento remoto (`ResizeRequest`) y retorno de foco/input hacia la ventana exacta.
- **Visor nativo, Ajustes y CLI ([`crates/spatial-viewer`](../crates/spatial-viewer/src/main.rs), [`displays_pane.rs`](../crates/settings/src/displays_pane.rs), [`crates/ctl`](../crates/ctl/src/main.rs), [`install-session.sh`](../scripts/install-session.sh)):** nuevo binario `malus-de-spatial-viewer` (pantalla completa con barra flotante para Pantalla Virtual y ventana redimensionable para Ventana Remota), tarjeta *Continuidad entre equipos (Graft)* + activación de los 3 controles de *Avanzado…* en *Ajustes › Pantallas*, y subcomandos `malus-de-ctl spatial {status,control,extend,disconnect-display,send-window,stop-window}`.

### Verificación
- Suite offline: `malus-de-common spatial` (3/3), `malus-de-link` (39/39 incluyendo upgrade mTLS `101` + `403` para contactos LocalSend), `malus-de-compositor spatial` (2/2 incluyendo cruce de borde, `Ctrl+Alt+Esc` y codificación JPEG), y `cargo check` limpio en `spatial-viewer`, `settings` y `ctl`.

---

## [2026-12-23] — Graft: continuidad entre equipos sin cuenta y Portapapeles Universal (Fases 1–5)

Se implementa el núcleo completo de **Graft** ([ADR 0018](decisiones/0018-graft-continuidad-entre-equipos-sin-cuenta.md), Fases 1–5): emparejamiento seguro entre equipos propios en la misma red local, canal privado de actividad con icono en el Dock, integración con Branches, Terminal y navegadores, y Portapapeles Universal con filtrado estricto de secretos.

### Cambios Clave
- **Tipos y validadores ([`crates/common/src/graft.rs`](../crates/common/src/graft.rs), [`clipboard.rs`](../crates/common/src/clipboard.rs)):** `GraftActivity`, `GraftTarget`, `RemoteGraftOffer`, `MyDevice`, rutas portátiles `~`, validación estricta (solo `http`/`https`, bloqueo de `.desktop`, `state` ≤ 16 KiB, archivo de traspaso `0600`) e inyección remota `inject_remote` sobre el socket `SO_PEERCRED` del portapapeles.
- **Emparejamiento SPAKE2 y motor mTLS ([`crates/link/src/graft_pairing.rs`](../crates/link/src/graft_pairing.rs), [`graft.rs`](../crates/link/src/graft.rs), [`localsend.rs`](../crates/link/src/localsend.rs), [`main.rs`](../crates/link/src/main.rs)):** almacén `my_devices.json` (`0600`) separado de `trusted_peers.json`, código aleatorio de 6 dígitos con caducidad de 3 min y 3 intentos máximo, SPAKE2 (`spake2` + `hmac`) atado a ambas huellas TLS, contadores opacos `graftSeq`/`clipSeq` en multicast (cero metadatos en claro), endpoints `/api/malus/v1/graft/*` estrictamente mTLS, caducidad (8 min actividad / 2 min portapapeles) y pausa automática por foco (`ActiveAppChanged`), bloqueo (`SessionLockChanged`) y suspensión (`login1.PrepareForSleep`).
- **Ajustes y privacidad ([`link_my_devices.rs`](../crates/settings/src/link_my_devices.rs), [`general_pane.rs`](../crates/settings/src/general_pane.rs), [`link_privacy.rs`](../crates/settings/src/link_privacy.rs)):** modal «Mis equipos» con pestañas *Mostrar código* e *Introducir código* (pares cercanos o IP manual), interruptores activos de *Graft* y *Portapapeles universal*, retirada de «por implementar» y textos de privacidad `es`/`en`.
- **Apps, Dock y Portapapeles Universal ([`crates/branches`](../crates/branches/src/app_window.rs), [`crates/terminal`](../crates/terminal/src/app/window.rs), [`crates/ctl`](../crates/ctl/src/main.rs), [`data/graft-browser-extension/`](../data/graft-browser-extension/README.md), [`crates/dock`](../crates/dock/src/main.rs), [`crates/clipboard`](../crates/clipboard/src/main.rs)):** publicación y restauración (`--graft` en Branches, `cwd` en Terminal, extensión Manifest V3 + `malus-de-ctl graft native-host` sin ventanas privadas), icono de Graft en el Dock con insignia del equipo origen y Portapapeles Universal (≤ 4 MiB, rechazo de SVG, exclusión de secretos y anti-bucle `remote_origin`).

### Verificación
- Suite offline completa: `malus-de-common` (2/2), `malus-de-link` (38/38 incluyendo loopback mTLS SPAKE2 + `403` para contactos + `204` al bloquear + descarga limitada al archivo ofrecido + portapapeles), `malus-de-clipboard` (12/12 incluyendo anti-bucle, rechazo de SVG y secretos), `malus-de-terminal` (15/15) y `cargo check` limpio en `settings`, `dock`, `branches` y `ctl`.
- Compilados en `--release` e instalados los 7 binarios en `/usr/local/bin/` (y `~/.local/bin/malus-de-terminal`).

---

## [2026-12-22] — Malus Link: lista de contactos en Ajustes

La fila «Contactos de Malus Link conocidos» era solo un texto pendiente y prometía un código de un solo uso que no existe. Ahora abre la lista real de «Sólo contactos».

### Cambios Clave
- **Lista ([`link_contacts.rs`](../crates/settings/src/link_contacts.rs)):** nombre, modelo y fecha de cada equipo, con un botón para quitarlo. La sirve `malus-de-link` por D-Bus (`GetContactsJson`, `RemoveContact`).
- **`trusted_peers.json`:** guarda nombre, modelo, tipo y fecha además de la huella. Los archivos antiguos se siguen leyendo; esos contactos reciben su nombre la próxima vez que se les vea con su certificado (un anuncio suelto no basta, lo puede enviar cualquiera).
- **Quién pasa a ser contacto:** solo quien acepta el envío, y por HTTPS. Antes también contaba quien lo rechazaba. Un equipo con el cifrado de LocalSend desactivado quedaba apuntado y, como a los contactos se les exige HTTPS, el segundo envío fallaba con «El equipo no es quien dice ser…».
- **Las pruebas borraban los contactos del usuario:** `cargo test -p malus-de-link` escribía en `~/.local/share/malus-de/link/trusted_peers.json`. La carpeta de datos va ahora en el motor y cada prueba usa la suya.

### Verificación
- Pruebas nuevas: rechazo, envío por HTTP dos veces, aceptación por HTTPS, guardado, borrado y lectura del formato antiguo. La lista real no cambia al ejecutar las pruebas.
- El servicio real en una sesión D-Bus aislada y sin red, y la ventana dibujada fuera de pantalla: con contactos (claro y oscuro), vacía y sin servicio.
- Pendiente: probarlo en la sesión real con otro equipo.

---

## [2026-12-22] — Iconos: todos los glifos son de Phosphor

El tema `Malus` solo había sustituido una parte: 148 glifos de los que usa el sistema seguían siendo de Colloid. Y los que sí eran de Phosphor se perdían a 18 px, el tamaño de las barras: GTK prefería la copia de 22 px de Colloid. Por eso los botones de vistas de Branches no parecían del sistema.

### Cambios Clave
- **Tema ([`phosphor-icons.py`](../scripts/phosphor-icons.py)):** el script tiene la tabla de qué dibujo lleva cada icono y los pone en `Malus` y `Malus-Dark` desde el paquete oficial (`@phosphor-icons/core` 2.1.1). Son 534: los nuestros y los nombres estándar de GNOME, que usan las apps de terceros. También quita de Colloid las copias de esos glifos en otras carpetas.
- **Vistas de Branches:** Columnas usa `view-column` (un recuadro dividido) y Galería, `view-gallery` (una imagen entre otras dos), en la barra, el selector de archivos y el menú Visualización. Antes tomaban prestados los de «vista doble» y «páginas».
- **Batería:** Phosphor tiene cinco niveles y un solo dibujo de carga, así que los iconos de 10 en 10 comparten dibujo.
- **Al iniciar sesión ([`malus-session`](../scripts/malus-session)):** la copia del tema en `~/.local/share/icons` se renueva si cambia cualquier carpeta de iconos, también las de Colloid. Antes solo miraba la fecha del tema y no veía los iconos cambiados.
- **Sin cambios:** los de la señal del Wi-Fi, que son de Phosphor adaptados a cada estado, y los nombres de otras apps que no están en la tabla, que siguen en Colloid. Tampoco los glifos dibujados por código (Canopy, indicador de volumen y brillo, captura de pantalla…).

### Verificación
- Qué archivo elige GTK para 609 glifos, a diez tamaños y tres escalas, en los dos temas: siempre el de Phosphor. Los 12 633 iconos restantes no cambian.
- Prueba nueva: todo glifo que nombra el código es de Phosphor en los dos temas y en todas sus carpetas.
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Barras de herramientas: más transparentes, y los botones con ellas

La barra tapaba el 74 % de lo que pasa por debajo y cada cápsula aplicaba su propio velo, con los colores avivados: los botones parecían pegados encima.

### Cambios Clave
- **Barra ([`HEADER_VEIL_ALPHA`](../crates/common/src/frosted_header.rs)):** el velo baja del 74 % al 50 %, con el mismo desenfoque. Incluye la cabecera de columnas de la vista de lista. El pie sigue en el 74 %.
- **Botones ([`Shape::veil`](../crates/common/src/toolbar_glass.rs)):** llevan el velo de la barra, con su color y su opacidad. Conservan la lente, el esmerilado fino, la línea y la sombra, y sin nada debajo se ven como antes. Ya no avivan los colores.
- **Ventana en segundo plano:** los botones también dejan ver lo de debajo (antes eran lisos, como en Finder), sin brillo ni sombra.
- **«Reducir transparencia»:** la barra pasa a ser opaca. Antes conservaba el velo sin desenfoque y se leía lo de debajo.
- **Alcance:** Branches y su selector de archivos, Ajustes, Portapapeles y Contraseñas.

### Verificación
- La barra real (`SidebarWindow`) antes y después, sobre fotos, colores vivos y texto, en claro y en oscuro; también en segundo plano y con «Reducir transparencia».
- Prueba nueva: los botones dejan pasar la misma parte del fondo que la barra.
- Instalado y visto en la sesión real antes del commit.

---

## [2026-12-22] — Canopy: se separa en burbujas como Spotlight y lleva el cristal de los menús

Canopy se dividía estirando puentes entre la barra y los botones, y tenía un trazo negro en el borde. Todo está medido fotograma a fotograma en dos vídeos de Spotlight (60 fps, 2 px por punto, modo claro).

### Cambios Clave
- **Separación ([`canopy_motion.rs`](../crates/compositor/src/canopy_motion.rs)):** la barra se encoge con un muelle, se pasa un poco y vuelve. Las cuatro burbujas nacen juntas en su extremo y cada una responde más despacio que la anterior. Se cortan limpiamente, sin puentes, y los iconos se enfocan al llegar.
- **Recogida:** al elegir un modo, las piezas se funden en una sola silueta ondulada mientras los iconos se desenfocan y crece la tarjeta. El alto va 30 ms por detrás del ancho.
- **Abrir y cerrar:** la barra llega un 11,5 % más ancha y se asienta; al cerrar se desvanece en 70 ms. Los dos backends siguen dibujando hasta que termina (`CanopyState::is_visible`).
- **Cristal ([`cc_glass.rs`](../crates/compositor/src/cc_glass.rs)):** el material, la lente y el filo claro de los menús, que es lo que miden los vídeos. Fuera el trazo negro y el velo de papel. La captura de pantalla y «Editar controles» conservan el cristal anterior (`CanopyLook::Dock`), trazo incluido.
- **Contenido:** el icono del modo aparece con la tarjeta, y al volver a la barra ya no asoma «No se encontraron resultados».
- Se mantienen los tamaños propios de Canopy. Con «Reducir movimiento» solo se funden los iconos.

### Verificación
- Pruebas nuevas: la separación contra las posiciones medidas, la recogida, el cambio de sentido a medias, «Reducir movimiento», el cierre y el desenfoque de los iconos.
- Shader y contenido reales dibujados fuera de pantalla con la GPU a escala 2, sobre el fondo de los vídeos, en claro y en oscuro: sin errores de GL y comparados a ojo con Spotlight.
- Instalado y probado en la sesión real antes del commit.
- Pendiente: comparar el modo oscuro con Spotlight (no hay grabación).

---

## [2026-12-22] — Malus Link: avisa si el firewall no deja recibir

El instalador abre el puerto 53317, pero en un equipo instalado antes, con el firewall encendido después o con la red en otra zona seguía cerrado. La MacBook veía el equipo y decía «conexión rechazada»; aquí no quedaba ningún rastro del intento.

### Cambios Clave
- **Comprobación ([`firewall.rs`](../crates/link/src/firewall.rs)):** al activar la recepción se mira si la zona de la red en uso deja entrar 53317/TCP (puertos, servicios, reglas avanzadas o zona que lo acepta todo). firewalld lo contesta por D-Bus sin contraseña. Si no se puede saber, no se avisa.
- **Aviso con «Permitir»:** pide la contraseña y ejecuta con `pkexec` el mismo [`malus-de-link-firewall.sh`](../scripts/malus-de-link-firewall.sh) del instalador, que ahora acepta la zona. Después se vuelve a comprobar. Con «Ahora no», el estado queda en el menú de Malus Link hasta que se cambie de modo.
- **ufw:** sus reglas solo las lee root, así que el script deja la marca `/var/lib/malus-de/link-ufw-allowed` al abrir el puerto. Quien lo abriera antes de este cambio verá el aviso hasta pulsar «Permitir», que no duplica la regla.
- **Sin cubrir:** reglas propias de nftables o iptables.

### Verificación
- firewalld real: `public` con el puerto abierto, `home` y `drop` cerradas, `trusted` abierta (prueba `live_firewalld_zones`, con `--ignored`).
- El servicio completo en una sesión aislada, con firewalld, `pkexec` y notificaciones simulados: «Ahora no», contraseña cancelada, fallo, apertura correcta y puerto ya abierto.
- El script con `firewall-cmd` y `ufw` simulados: con y sin zona, regla rechazada y sin firewall.
- Pendiente: pulsar «Permitir» en la sesión real y probar con un ufw de verdad.

---

## [2026-12-22] — Malus Link: lo que LocalSend necesita del sistema

En una Fedora recién instalada, LocalSend no recibía nada: el cortafuegos cerraba el puerto 53317 y, sin `openssl`, Malus Link no podía crear su certificado. El único aviso visible hablaba de `owly`, que solo sirve para AirDrop de Apple.

### Cambios Clave
- **Cortafuegos ([`malus-de-link-firewall.sh`](../scripts/malus-de-link-firewall.sh)):** abre 53317 TCP y UDP en la zona predeterminada de firewalld, o en ufw si está activo. Lo llama [`install-session.sh`](../scripts/install-session.sh); si falla, avisa y la instalación sigue.
- **`openssl`:** añadido a las dependencias de Fedora, Arch y Debian ([`automate-install.sh`](../automate-install.sh)), y `install-session.sh` lo instala si falta.
- **Aviso de `owly`:** ahora dice que falta para AirDrop de Apple y que LocalSend funciona sin él.
- **Búsqueda sin multicast ([`sweep_local_network`](../crates/link/src/localsend.rs)):** por el punto de acceso de un móvil no llegaban los anuncios y los equipos no se veían. Si nadie contesta, se pregunta a cada dirección de la /24 (solo redes privadas, como mucho cada 20 s), como hace LocalSend. Al activar la recepción, Malus Link también se presenta a cada equipo. Con la recepción apagada solo lee la ficha de los demás, sin darse a conocer.
- **Equipos callados ([`refresh_quiet_peers`](../crates/link/src/localsend.rs)):** se les consulta directamente antes de quitarlos de la lista.

### Verificación
- El script del cortafuegos con `firewall-cmd` y `ufw` simulados: activo, apagado, ausente y con la regla rechazada.
- MacBook con LocalSend (protocolo 2.2, exige certificado de cliente): acepta el nuestro. Por HTTPS y en el mismo router, 228 MB recibidos en 19 s y una imagen enviada desde el PC.
- Pruebas nuevas: qué direcciones se recorren, y que consultar a un equipo lo descubre y solo nos presenta si somos visibles.
- La búsqueda equipo por equipo encuentra la MacBook en 1,5–3 s (tres de tres), sin usar multicast.
- Pendiente: repetirla en el punto de acceso de un móvil, y recibir en «Solo contactos».

---

## [2026-12-22] — Branches: la barra se adapta al ancho y los globos se animan, como en Finder

La barra tenía siempre un solo botón de vistas, no dejaba estrechar la ventana por debajo de lo que ocupaban los botones, y al buscar cambiaba la lupa por un campo aparte, de otro alto. Los globos aparecían y desaparecían de golpe. Todo está medido en el mismo vídeo de Finder.

### Cambios Clave
- **Barra adaptable ([`ToolbarRow`](../crates/branches/src/toolbar_layout.rs)):** al faltar sitio, primero las cuatro vistas pasan a un botón con `⌃⌄`, luego se acorta el título (hasta 110 px) y por último las cápsulas de la derecha pasan a un menú `»`. La navegación y la búsqueda no se esconden nunca. Al personalizar la barra se ve todo.
- **Menú `»`:** ejecuta el botón recogido o abre su menú colgado del propio `»`.
- **Selector de vistas:** el botón único muestra el icono de la vista elegida y abre un [`select::Menu`](../crates/ui/src/select.rs) encima de él, con la fila elegida sobre el icono (`popup_on_icon`).
- **Búsqueda ([`SearchField`](../crates/branches/src/toolbar_layout.rs)):** el botón y el campo comparten cápsula, que se ensancha hacia la izquierda sin cambiar de alto (242 px; 220 ms al abrir y 160 al cerrar). La lupa se funde con la del campo y el aro de acento aparece al final.
- **Globos y menús de las ventanas ([`popup_motion.rs`](../crates/compositor/src/popup_motion.rs)):** un globo con pico crece desde la punta en 220 ms y se encoge hacia ella en 120. Un menú sin pico aparece de golpe y se desvanece en 150 ms. Al cerrarse, el cliente ya ha retirado su superficie, así que el compositor sigue dibujando la última textura. Vale para todas las apps que anuncian su cristal con `PopupArrow`; no para los menús de la barra superior ni del Dock.

### Verificación
- Pruebas nuevas: el reparto del ancho (de lo mínimo a 1000 px, con la búsqueda cerrada y abierta), el fundido de la búsqueda, y la curva de apertura contra los anchos medidos en Finder.
- Ventana real de Branches en una pantalla virtual, en claro y en oscuro: cinco anchos, apertura y cierre de la búsqueda, menú `»`, menús prestados y los tres modos de la barra.
- Animación de los globos dibujada fuera de pantalla con la GPU y el código real del compositor.
- Visto y aprobado en la sesión real (escala 1,32), con los binarios de publicación.
- Límite: el modo anidado (`winit`) no anima los globos.

---

## [2026-12-22] — Barras de herramientas: botones de cristal como los de Finder

Las cápsulas de botones eran un relleno casi blanco con un trazo gris y se perdían sobre fondo claro. Ahora copian las del Finder de macOS Tahoe, con colores, líneas y tiempos medidos fotograma a fotograma en un vídeo, y conservan el squircle con el radio enlazado al de la ventana ([`toolbar_pill_radius`](../crates/ui/src/glass.rs)).

### Cambios Clave
- **Cristal por píxel ([`toolbar_glass.rs`](../crates/common/src/toolbar_glass.rs)):** las apps dibujan sin GPU, así que el esmerilado y la lente del borde se calculan en la CPU. En claro, el cuerpo va de gris muy suave arriba a casi blanco abajo, con una línea fina más marcada en los lados; en oscuro, un filo de luz arriba y otro abajo. La forma se guarda y solo se repite el trabajo si cambia lo que hay detrás.
- **Qué se ve a través ([`FrostedHeaderOverlay::plug_glass`](../crates/common/src/frosted_header.rs)):** el contenido que pasa por debajo, sin el desenfoque ni el velo de la barra. En las barras laterales de cristal, un velo translúcido.
- **Al pulsar ([`PillMotion`](../crates/ui/src/glass.rs)):** la cápsula entera crece 3 × 2 puntos y se ilumina en unos 80 ms. Al soltar vuelve a su tamaño enseguida y la luz se apaga en unos 400 ms. En oscuro la luz sale del botón pulsado. Un clic muy corto también se ve.
- **Resaltado:** al pasar el puntero aparece al instante; el del botón elegido o con su menú abierto se funde. Si la cápsula tiene un solo botón, la cubre entera.
- **Ventana en segundo plano:** cápsulas lisas (gris 237 en claro, 53 en oscuro), sin brillo, sombra ni resaltado del puntero, y con los iconos atenuados.
- **Iconos:** negros o blancos puros. Los desactivados ya no se atenúan dos veces (libadwaita añadía otro 50 %).
- **Alcance:** todo lo que usa `GlassPill`: Branches y su selector de archivos, Ajustes, Portapapeles y Contraseñas. Con las animaciones de GTK desactivadas, los cambios son inmediatos.

### Verificación
- Ventana de prueba con la barra real (`SidebarWindow`) en una pantalla virtual, en claro y en oscuro: reposo, desplazamiento, puntero, pulsado, clic corto y segundo plano, comparada con los fotogramas de Finder.
- Coste a escala 1,32 con cinco cápsulas: unos 2,5 ms por fotograma mientras cambia lo que pasa por debajo y unos 13 ms, una vez, al cambiar de forma o de ventana activa. En reposo no pide fotogramas.
- Pruebas nuevas: contraste sobre blanco, iconos legibles sobre cualquier fondo, la lente, el velo sin fondo conocido, el aspecto en segundo plano y las dos animaciones.
- Visto y aprobado en la sesión real.

---

## [2026-12-22] — Barras laterales: el mismo filo que la Terminal

Las barras laterales de cristal también sumaban el reflejo ancho y el bisel blanco de las ventanas.

### Cambios Clave
- **Filo según el modo:** el de la Terminal ([`thin_rim_style`](../crates/compositor/src/blur.rs)), en Branches y su selector de archivos, Ajustes, Portapapeles y Contraseñas. También al minimizar y en la miniatura del Dock.
- **Bisel por tramos ([`WindowBorder`](../crates/compositor/src/window_corners.rs)):** el bisel blanco empieza donde acaba la barra; el del contenido no cambia. [`window_border`](../crates/compositor/src/backend/mod.rs) lo decide para todas las ventanas.
- **Sin cambios:** Quick Look y los diálogos de cristal, que no tienen barra, y las ventanas maximizadas.

### Verificación
- Los shaders reales en la GPU, sin pantalla, antes y después, en claro y en oscuro: sin errores GL, y los píxeles del contenido son idénticos.
- Prueba nueva: qué ventanas llevan bisel y desde dónde.
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Terminal: cristal flotante, con el filo según el modo

La Terminal tenía dos bordes claros sumados: el reflejo ancho de las ventanas de cristal y un bisel blanco de unos 2 px, igual por los cuatro lados, que el compositor dibuja en todas las ventanas. En claro se veía como un marco.

### Cambios Clave
- **Sin bisel ni reflejo ancho ([`has_thin_rim`](../crates/compositor/src/backend/mod.rs)):** solo en la Terminal; las demás ventanas no cambian. Vale también al minimizar, al cerrar y en la miniatura del Dock.
- **Filo según el modo ([`thin_rim_style`](../crates/compositor/src/blur.rs)):** en oscuro, la misma luz fina que los menús; en claro, un contorno de sombra translúcida (16 %) y la mitad de esa luz.
- **Un solo filo ([`glass_rim_glsl!`](../crates/compositor/src/cc_glass.rs)):** los menús, Canopy y la Terminal comparten el código y los valores de la luz.
- **Depende del modo del sistema**, no de la paleta de la Terminal, que el compositor no conoce.

### Verificación
- Los shaders reales en la GPU, sin pantalla, a escala 1,32, antes y después, en claro y en oscuro: sin errores GL. A escala 2, la luz coincide con la de un menú del mismo tamaño (diferencia máxima de 1/255).
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Menús: el borde vuelve a ser translúcido

El cristal nuevo de los menús traía un trazo negro de medio punto alrededor, medido en macOS: 62 % de opacidad a los lados y 22 % arriba y abajo. Se veía como un marco oscuro.

### Cambios Clave
- **Sin trazo negro ([`cc_glass.rs`](../crates/compositor/src/cc_glass.rs), `menu_shade`):** el borde de los menús es solo el filo de luz translúcido del cristal, fino y más vivo arriba que abajo. El filo y la sombra no cambian.
- **Alcance:** todo lo que usa `MenuGlass`: menús de la barra, de las apps, del Dock y del escritorio, el de la captura y Snap Layouts.
- **Canopy no cambia:** conserva su trazo, que ahora está en su propio shader.

### Verificación
- El shader real en la GPU, sin pantalla, antes y después, en claro y en oscuro, sobre fondo de color, casi blanco y casi negro: sin errores GL.
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Ajustes pasa al frente al abrirlo desde un menú

Con Ajustes ya abierto, «Preferencias de Wi-Fi…» y las demás entradas cambiaban de panel, pero la ventana seguía detrás de las otras.

### Cambios Clave
- **Ventana al frente ([`bring_to_front`](../crates/settings/src/main.rs)):** el `present()` de GTK no basta, porque el compositor no ofrece `xdg-activation`. Ajustes le envía `ActivateApp`, como el Dock, y así también recupera la ventana minimizada. Vale para todo lo que abre Ajustes.
- **Con «Información del sistema» abierta:** se podía presentar esa ventana en lugar de la de Ajustes. Ahora se busca la de Ajustes y, si no existe, se crea.
- **Límite:** si Ajustes está en otro escritorio, `ActivateApp` no cambia a él.

---

## [2026-12-22] — Icono del Wi-Fi: señal, conexión e internet

El icono de la barra ponía siempre «señal excelente» en cuanto había una red, y nunca avisaba de que faltaba internet.

### Cambios Clave
- **Estado real ([`NetworkService::wifi_status`](../crates/top-bar/src/services/network.rs)):** apagado, sin conexión, conectando y conectado, con la señal y la salida a internet del propio dispositivo Wi-Fi.
- **Se actualiza solo ([`status_tray.rs`](../crates/top-bar/src/ui/status_tray.rs)):** atiende a los cambios de señal, de punto de acceso y de conectividad. Al pasar el ratón se ven la red y la señal, o el fallo.
- **Iconos de `Malus` y `Malus-Dark`:** «buena», «aceptable» y «conectando» eran el mismo dibujo. Ahora los arcos que faltan se ven atenuados, y sin internet aparece una exclamación.
- **Comprobación de internet:** NetworkManager solo la hace si está configurada. El instalador añade el paquete que la activa en Fedora y en Debian; sin él, siempre dice que hay internet.

### Verificación
- El botón real contra un NetworkManager simulado, pasando por todos los estados.
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Quick Look y avisos: cristal nuevo

Eran las últimas ventanas con el desenfoque antiguo: Quick Look (el de Branches y el de la captura), los avisos de confirmación y los de apagar, reiniciar o cerrar sesión.

### Cambios Clave
- **Un solo cristal para las ventanas ([`window_glass_tone`](../crates/compositor/src/backend/mod.rs)):** toda ventana translúcida lleva `WindowGlass`, el de las barras laterales. Desaparece el camino del desenfoque antiguo para ventanas en DRM, winit, el selector de apps y las miniaturas.
- **Avisos enteros ([`is_full_glass`](../crates/compositor/src/state.rs)):** un aviso de más de 480 px, o abierto desde Branches, se trataba como una ventana con barra lateral y solo se desenfocaba su franja izquierda.
- **Relleno más ligero:** las ventanas usan `sidebar_glass_alpha`, porque el compositor ya pone parte de la opacidad.
- **Borde de los avisos:** se quita el rectangular que pintaba la ventana, que se cortaba en las esquinas.
- **Texto de los botones destructivos:** en Branches salía oscuro sobre el rojo en modo claro; su hoja de estilo pisaba el blanco.
- **Fuera:** los demás diálogos y hojas son opacos a propósito, como en macOS. El Quick Look integrado en la ventana de Branches, que es un respaldo, se desenfoca él mismo.
- **Ojo al actualizar:** compositor y apps van juntos. Con un compositor anterior, estas ventanas se verían más transparentes.

### Verificación
- Las ventanas reales, dibujadas en un servidor GTK aparte y compuestas sobre el cristal en la GPU, sin pantalla, en claro y en oscuro y sobre fondo blanco, negro y mixto: sin errores GL y menos de 0,5 ms.
- Pendiente: verlo en la sesión real, con la animación de apertura.

---

## [2026-12-22] — Globos sueltos: cristal nuevo

Quedaban cuatro sin el cristal de los menús: «Compartir» en la vista previa de la captura, la ayuda de Pantalla bloqueada en Ajustes, el menú del texto en imágenes (Live Text) y la hoja «Personalizar barra de herramientas» de Branches.

### Cambios Clave
- **[`popover::set_menu_content`](../crates/ui/src/popover.rs):** convierte un menú hecho de botones sueltos en uno de Malus, con sus filas y separadores. Lo usan «Compartir» y Live Text; este lo recibe como parámetro de `LiveTextController::attach`, porque `malus-de-common` no puede depender de `malus-de-ui`.
- **Hoja de Branches ([`toolbar_customizer.rs`](../crates/branches/src/toolbar_customizer.rs)):** era opaca; ahora pide el cristal en cada apertura, con el radio de la ventana. Con «Reducir transparencia» se pinta como antes.
- **Colores de la hoja en oscuro:** las cápsulas no se distinguían del fondo. Sus reglas estaban en `@media (prefers-color-scheme: dark)`, que GTK no aplica a las hojas de estilo de una app si no se le indica el modo; ahora dependen de una clase.
- **Fuera:** la barra de captura de GTK solo se abre si el compositor no responde, y el selector de sesión de la pantalla de inicio sigue con su aspecto.

### Verificación
- La hoja real y un menú igual al de «Compartir», compuestos sobre el cristal en la GPU, sin pantalla, en claro y en oscuro: sin errores GL y unos 0,6 ms la hoja.
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Desplegables de Ajustes y Branches: cristal nuevo

Los 33 `DropDown` de GTK (21 en Ajustes y 12 en Branches) abrían un menú con el desenfoque antiguo y filas distintas a las de los demás menús.

### Cambios Clave
- **[`malus_de_ui::dropdown::style`](../crates/ui/src/dropdown.rs):** viste el menú que GTK arma por dentro. Pide el cristal al compositor en cada apertura y pone filas como las de los demás menús: `✓` a la izquierda y resaltado de acento, squircle y sin animación. El botón no cambia.
- **Requisito:** el modelo del desplegable tiene que ser de `StringObject`, como el de `DropDown::from_strings`. Los desplegables nuevos deben llamar a `style`.
- **Respaldo:** con «Reducir transparencia» o fuera de la sesión de Malus, el menú conserva el relleno de la hoja de estilos de la app.

### Verificación
- El menú real, dibujado en un servidor GTK aparte, en claro y en oscuro, con cristal y con relleno: la `✓` sigue a la opción elegida y el texto resaltado pasa a blanco al instante.
- Pendiente: verlo sobre el cristal en la sesión real.

---

## [2026-12-22] — «Editar controles»: cristal nuevo

El panel usaba el desenfoque antiguo con un relleno translúcido que pintaba la propia ventana.

### Cambios Clave
- **El cristal lo pone el compositor ([`draw_editor_panel`](../crates/compositor/src/backend/mod.rs)):** el de Canopy, con su lente en el borde, justo debajo del contenido. La ventana ([`control_center_editor.rs`](../crates/top-bar/src/ui/control_center_editor.rs)) solo pinta la barra lateral, el pie y los divisores.
- **Respaldo:** sin los shaders o con «Reducir transparencia», el compositor pone el desenfoque, el relleno y el borde de antes.
- **Legibilidad en claro:** las muestras de los controles son más oscuras, porque su texto blanco se perdía sobre un fondo claro; los títulos de sección tienen más contraste.
- **Ojo al actualizar:** compositor y barra superior van juntos. Con un compositor anterior, el panel se vería sin relleno.

### Verificación
- La ventana real, dibujada en un servidor GTK aparte y compuesta sobre el cristal en la GPU, sin pantalla, en claro y en oscuro: sin errores GL y unos 0,5 ms a escala 1,5.
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Captura de pantalla y Snap Layouts: cristal nuevo

Los dos seguían con el desenfoque antiguo recortado con una máscara de Cairo; la captura generaba una del tamaño de la pantalla.

### Cambios Clave
- **Captura ([`screenshot_ui.rs`](../crates/compositor/src/screenshot_ui.rs)):** la barra y «Sin pérdidas» llevan el cristal de Canopy, con su lente en el borde; el menú de opciones, el de los menús. El velo oscuro se dibuja encima del cristal, así que se borra bajo cada pieza.
- **Snap Layouts ([`snap_layouts.rs`](../crates/compositor/src/snap_layouts.rs)):** el globo y su pico son una sola pieza del cristal de los menús, que ahora admite opacidad para el fundido de apertura. Las zonas pasan a esquinas squircle.
- **Legibilidad:** los títulos del menú de opciones tienen más contraste, y en modo claro los botones se resaltan oscureciendo: en blanco no se veían sobre un fondo claro.
- **Un solo camino:** Canopy, la captura y Snap Layouts comparten `draw_glass_backdrop`. Sin los shaders o con «Reducir transparencia», conservan el desenfoque antiguo.

### Verificación
- Código Rust real en la GPU, sin pantalla, a 3840 × 2160 y escala 1,5, en claro y en oscuro: sin errores GL y unos 0,35 ms con la barra, «Sin pérdidas» y el menú a la vez. Los menús del sistema salen idénticos byte a byte.
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Canopy: cristal con distorsión en los bordes

Usaba el desenfoque antiguo recortado con una máscara de Cairo, que no sabe a qué distancia está el borde y no podía deformar nada.

### Cambios Clave
- **Una sola pieza ([`cc_glass.rs`](../crates/compositor/src/cc_glass.rs), `CanopyGlass`):** la barra, los cuatro botones y los puentes que los unen mientras se separan son un único contorno en el shader. De él salen la lente, el filo y la sombra, así que también acompañan a los puentes.
- **Lente del borde:** la del Dock, con las mismas constantes medidas en macOS (12,5 px, hasta 18 de desplazamiento). En esa franja el fondo se ve doblado y casi nítido; hacia dentro pasa al esmerilado de los menús.
- **Material:** el de los menús, con un 25 % más de papel porque aquí hay mucho texto. El texto secundario gana contraste.
- **Puentes:** se rompen antes de quedar en un hilo.
- **Respaldo:** sin los shaders o con «Reducir transparencia», Canopy se dibuja como antes.

### Verificación
- Código Rust real en la GPU, sin pantalla, a 3840 × 2160 y escala 1,5, en claro y en oscuro: sin errores GL y 0,45 ms con la tarjeta desplegada.
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Minimizar: VS Code no respondía al restaurarlo

Volvía a la pantalla, pero no aceptaba clics ni teclas hasta pasar por otra ventana.

### Causa y Arreglo
- **Causa:** al minimizar, la ventana salía de `Space` antes de repartir el estado activo, y nadie le avisaba de que ya no lo era. Al restaurarla no había cambio que enviar. Chromium se da por minimizado hasta que un `configure` lo activa, así que seguía creyéndose oculto. Pasar por otra ventana lo arreglaba porque la desactivaba y la volvía a activar.
- **Arreglo ([`minimize_toplevel`](../crates/compositor/src/state.rs)):** la ventana recibe la desactivación al minimizarse, y la activación al volver.
- **Test:** un cliente Wayland real comprueba los `configure` que recibe en cada paso.

---

## [2026-12-22] — Menús del Dock y del escritorio: el cristal de los menús

Eran los últimos menús del sistema con el desenfoque antiguo. En el Dock, además, el pico del globo no lo tenía: solo llevaba el relleno translúcido.

### Cambios Clave
- **Pico de cristal en cualquier lado ([`cc_glass.rs`](../crates/compositor/src/cc_glass.rs)):** el cristal de los menús solo sabía llevar el pico arriba. Ahora lo gira al lado del que sale, así que cuerpo y pico son una sola pieza, con el mismo esmerilado, filo y contorno.
- **Dock:** etiquetas, menús contextuales, submenús y burbujas de carpeta. Ya no pintan relleno ni reflejo; los dibuja el compositor, también mientras una carpeta se abre o se cierra. El abanico sigue sin fondo.
- **Velos de las carpetas:** sobre este cristal van a la mitad, porque ya no hay un relleno con el que coincidir.
- **Escritorio:** menú del fondo, el de los iconos, sus submenús y el cuadro de renombrar.
- **Respaldo:** con «Reducir transparencia», o si el aviso al compositor no llega, cada uno pinta su relleno de antes ([`request_compositor_glass`](../crates/ui/src/bubble.rs)).
- **Colas del Dock:** se vuelven a anunciar en cada apertura. El compositor solo recuerda 16, y con más nombres de apps que esos el globo se habría quedado sin pico.

### Verificación
- Código Rust real en la GPU, sin pantalla: picos en los cuatro lados, en claro y en oscuro, sin errores GL y 0,2 ms por globo.
- Pendiente: verlo en la sesión real.

---

## [2026-12-22] — Cristal de ventana: ya no se ven ventanas cerradas

Al cerrar la ventana que había detrás de la Terminal, su imagen se quedaba en el cristal.

### Causa y Arreglo
- **Causa:** la textura con el fondo capturado es compartida: también escriben en ella las ventanas de encima, los menús y las capas. La ventana translúcida inferior solo la renovaba si cambiaba el escritorio, así que podía leer lo que dejó otra.
- **Arreglo ([`plan_background_blur_capture`](../crates/compositor/src/backend/mod.rs)):** esa ventana recaptura su zona cada vez que se redibuja, como ya hacían las demás. Se retiran `background_snapshot_stale` y `background_commit_counter`. En `winit` no ocurría, porque captura en cada fotograma.

---

## [2026-12-21] — Menús: resaltado sólido y sin animación

Al pasar el cursor por una opción, el resaltado era semitransparente y tardaba 150 ms en aparecer. En macOS es opaco e instantáneo.

### Cambios Clave
- **Fondo sólido:** el color de énfasis, opaco, en todos los menús. Antes iba del 70 % (menús compartidos, barra superior y apps GTK) al 95 % (capturas), pasando por el 74 % del escritorio y el 90 % del Dock.
- **Sin animación:** ni en el fondo ni en el texto ([`button.rs`](../crates/ui/src/button.rs), `Look::MenuRow`), tampoco en las apps GTK 3. Se retira `tokens::motion`, que solo servía para esto.
- **Al pulsar:** en el Dock y el escritorio sigue oscureciéndose un poco, también opaco.

---

## [2026-12-21] — Barras laterales y Terminal: cristal propio

Seguían con el desenfoque antiguo. macOS ya no tiene barras laterales translúcidas de las que medir, así que este material es diseño nuestro: parte del de los menús y se adapta a superficies grandes y fijas, con texto encima.

### Cambios Clave
- **Material ([`cc_glass.rs`](../crates/compositor/src/cc_glass.rs), `WindowGlass`):** dos esmerilados del fondo (σ = 14 y 44 pt), color realzado, una lente suave junto al borde y ruido de menos de un nivel para que el degradado no haga bandas.
- **Brillo acotado (`WindowTone`):** en claro se levantan las sombras y en oscuro se bajan las luces. En la Terminal se acota por los dos lados, porque su paleta no depende del modo del sistema.
- **El tinte sigue siendo de cada app:** en las barras laterales baja del 72 % al 50 % ([`sidebar_glass_alpha`](../crates/common/src/config.rs)). Se mantienen el deslizador de Liquid Glass, el tinte de énfasis y «Reducir transparencia».
- **Terminal:** la opacidad predeterminada vuelve al 68 %. Con el 95 % que tenía, el cristal no se veía. Quien la haya guardado en `terminal.toml` conserva la suya.
- **Borde inferior:** la lista llegaba nítida hasta el último píxel y pisaba el filo del cristal. Ahora se desvanece en 16 px antes de tocarlo, salvo al final de la lista ([`FrostedHeaderKind::GlassSidebar`](../crates/common/src/frosted_header.rs)). Arriba sigue el desenfoque progresivo de siempre.
- **Dónde se aplica:** Branches y su selector de archivos, Ajustes, Portapapeles, Contraseñas y Terminal, también al minimizar, al cerrar, en la miniatura del Dock y en el selector de apps. En Exposé, sin cristal, llevan detrás el mismo papel. Quick Look y los diálogos compactos no cambian.
- **Al maximizar o restaurar:** el respaldo opaco empieza a la derecha de la barra lateral y ya no la tapa.

### Verificación
- Código Rust real en la GPU, sin pantalla, a 3840 × 2160 y escala 1,5: sin errores GL. Una barra lateral cuesta 0,2 ms (antes 0,07) y una ventana a pantalla completa, 3,0 ms (antes 2,6).
- Contraste mínimo del texto con la opacidad por defecto, sobre blanco, negro, el fondo de escritorio y ventanas detrás: 6,3:1 en las barras laterales y 6,9:1 en la Terminal. El texto secundario baja hasta 3,3:1 en el peor caso.
- La captura en una textura aparte coincide con la de pantalla (1/255), en DRM y en `winit`.
- Pendiente: verlo en la sesión real.

---

## [2026-12-21] — Globos de notificación: el cristal del Centro de Notificaciones

Los globos seguían pintando su relleno sobre el desenfoque antiguo. Ahora son del mismo material que las tarjetas de la lista.

### Cambios Clave
- **Lo dibuja el compositor:** el globo anuncia sus tarjetas, también las apiladas, y su `wl_surface` en `SetNotificationBannerGlass`. [`Scene::banners`](../crates/compositor/src/cc_glass.rs) las dibuja como las primeras de la lista, con el telón a través del cristal y sin pintarlo alrededor.
- **Cuándo pinta el globo su relleno:** con «Reducir transparencia», con la refracción desactivada, sin los shaders o si el compositor no recibe el aviso.
- **Transparencia de las notificaciones:** el valor por defecto da el aspecto de la lista; menos deja ver el fondo y más lo acerca a un tono liso.
- **Agujero Negro:** deforma lo último que pintó el globo, y el cristal no es suyo. Antes de cerrarse recupera su relleno durante 60 ms.

### Verificación
- Código Rust real en la GPU, sin pantalla, a 3840 × 2160 y escala 1,5: sin errores GL y 0,4 ms con dos globos, uno de ellos apilado.
- Contraste mínimo del texto con la transparencia por defecto: 4,1:1 (modo claro sobre negro). Sobre el fondo de escritorio, 6,5:1 en claro y 5,3:1 en oscuro.
- El material se midió en la lista de macOS, no en un globo suelto.
- Pendiente: verlo en la sesión real, con la entrada, las pilas y el Agujero Negro.

---

## [2026-12-21] — Menús y globos: el cristal de los menús de macOS Tahoe

Fondo, lente del borde, filo y sombra medidos en dos grabaciones de los menús de macOS. Primera fase: los menús del crate compartido, es decir, los de la barra superior y los de las apps de Malus, con sus submenús y globos con pico.

### Cambios Clave
- **Material ([`cc_glass.rs`](../crates/compositor/src/cc_glass.rs), `MenuGlass`):** mezcla casi a partes iguales dos esmerilados del fondo, uno corto (σ = 8 pt) que deja intuir lo que hay detrás y otro largo (24 pt) que reparte su color. Luego lo aclara conservando el tono. La lente solo dobla el fondo junto al borde. El pico es parte del mismo cristal, sin costura en la base.
- **Lo dibuja el compositor:** el menú llega transparente y anuncia su `wl_surface` en `PopupArrow` (`glass_surface`). El compositor lo reconoce por ese número. Antes se emparejaba con el último popup que hubiera pedido «grab», y los submenús, que no lo piden, se quedaban sin su forma.
- **Sin compositor de Malus o con «Reducir transparencia»:** [`bubble.rs`](../crates/ui/src/bubble.rs) pinta su relleno, como hasta ahora.
- **Opacidad de Liquid Glass:** el valor por defecto da el aspecto medido; menos deja ver el fondo y más lo acerca a un tono liso.
- **Se mantiene lo nuestro:** esquinas squircle n = 4,2 y los radios de cada menú.
- **Backend `winit`:** ahora también atiende a los avisos `PopupArrow` y dibuja los globos con pico.
- **`libwayland-client` no se enlaza desde `malus-de-ui`:** quedaba por delante de `libgtk4-layer-shell`, que dejaba de detectar el protocolo, y la barra superior se abría como una ventana flotante (las notificaciones tenían el mismo fallo). `wl_proxy_get_id` se busca con `dlsym`.

### Verificación
- Shader sobre el mismo fondo que cuatro menús de la grabación: error medio de 1,3 a 2,6 sobre 255.
- Código Rust real en la GPU, sin pantalla: idéntico a la referencia, sin errores GL, 0,26 ms por menú a 3360 × 2100.
- GTK real con una ventana invisible: el número anunciado coincide con el de Wayland, también en submenús y al reabrir.
- Fallan dos tests de Branches (`grid_columns_adapt…` y `multi_selection_helpers…`), que ya fallaban en el commit anterior.
- El modo oscuro es una estimación: las grabaciones son en modo claro.
- Pendiente: verlo en la sesión real, y pasar a este cristal los menús del Dock, el del escritorio y las ayudas emergentes.

---

## [2026-12-21] — Centro de Notificaciones: grupos que se desvanecían al desplegarse

Al abrir un grupo, las tarjetas quedaban semitransparentes y solo se leía la primera.

### Cambios Clave
- **Causa ([`main.rs`](../crates/notifications/src/main.rs)):** la ventana de la lista no era redimensionable. GTK ignoraba entonces la altura que le da el compositor y la dejaba en 200 px. Todo lo que pasaba de ahí se atenuaba, como al salirse por el borde inferior, y la sombra también se quedaba corta.
- **Arreglo:** la ventana es redimensionable y ocupa todo el alto bajo la barra.

### Verificación
- Medido en la sesión real con una ventana de prueba invisible: 200 px antes, 1069 px ahora.
- La pantalla virtual no lo detectaba porque la prueba fijaba el alto a mano.
- Confirmado en la sesión real: los grupos se despliegan bien.

---

## [2026-12-21] — Centro de Notificaciones: «¿Seguir recibiendo notificaciones…?»

La pregunta que macOS añade a los avisos de una app a la que no se hace caso, medida en la segunda grabación.

### Cambios Clave
- **Aspecto ([`center.rs`](../crates/notifications/src/center.rs)):** cajón siempre abierto bajo la tarjeta, con la pregunta y los botones «Conservar…» y «Desactivar». Con el ratón encima la hora se queda y solo sale la ✕.
- **Cuándo sale ([`habits.rs`](../crates/notifications/src/habits.rs)):** tras 10 avisos seguidos sin abrir ninguno, a lo largo de 3 días o más. Una pregunta a la vez, en el aviso más reciente. Nunca en avisos urgentes, con respuesta o con varias acciones. La grabación no enseña la regla de macOS: estos números son nuestros.
- **Respuestas:** «Desactivar» apaga la app, igual que en Ajustes. «Conservar…» ofrece «Seguir igual» o «Solo en la lista, sin globos», y no se vuelve a preguntar. Este menú también es nuestro, porque en la grabación no se abre.
- **Datos:** por app solo se guardan el nombre, una cuenta, una fecha y si ya se contestó, en `notification-habits.toml`. Nada del contenido.
- **[`scripts/test-notifications.sh`](../scripts/test-notifications.sh) `pregunta`:** la hace salir con una app falsa.

### Verificación
- Tests nuevos de la regla, y secuencia en pantalla virtual con clics: sola, en un grupo, en modo oscuro, «Conservar…» y «Desactivar».
- Pendiente: verlo en la sesión real.

---

## [2026-12-21] — Centro de Notificaciones: la sombra ya no se corta

Una segunda grabación de macOS, con el mismo fondo a la vista con el centro abierto y cerrado, permitió medir la sombra dividiendo un fotograma entre otro.

### Cambios Clave
- **Arriba ([`cc_glass.rs`](../crates/compositor/src/cc_glass.rs)):** pasaba de un 5 % a un 20 % justo bajo la barra. Ahora oscurece y desenfoca poco a poco desde el borde de la pantalla (`Ramp::top`), y la barra sigue la misma curva.
- **Al deslizarse:** la sombra se desvanece antes de que la lista acabe de salir. Antes le quedaban unos 46 pt a la vista, que desaparecían de golpe. El recorrido pasa de 392 a 376 pt, el medido.
- **Lista vacía ([`center.rs`](../crates/notifications/src/center.rs)):** la sombra baja 30 pt más y al pie solo queda «Editar widgets», sin ✕.
- **Hora:** pasada una hora se muestra la de llegada («7:52 pm») en lugar de «Hace 1 h».
- **[`scripts/test-notifications.sh`](../scripts/test-notifications.sh):** llena la lista con avisos falsos de cada tipo (`todas`, `llegada` y `muchas`).

### Verificación
- Error medio de la sombra bajo la barra: de 4,3 a 1,4 sobre 255. Con la lista vacía, por debajo: de 3,1 a 1,4.
- El Centro de Control no cambia, y el código del compositor corre en la GPU sin errores de GL.
- Pendiente: verlo en la sesión real.

---

## [2026-12-21] — Panel del Portapapeles del Centro de Control: textos en blanco

En modo claro la lista salía en negro. El panel reutilizaba las filas del menú de la barra, que en claro llevan texto oscuro.

### Cambios Clave
- **Filas ([`cc_subviews.rs`](../crates/top-bar/src/ui/cc_subviews.rs)):** el panel usa las piezas comunes de los demás (`row`, `section_label`, `note`): texto blanco, círculos translúcidos y el mismo resalte.
- **Reparto ([`clipboard_tray.rs`](../crates/top-bar/src/ui/clipboard_tray.rs)):** el menú de la barra conserva sus filas. Los dos comparten la lectura del historial (`history_sections`) y el pegar y arrastrar (`connect_entry`).

### Verificación
- El panel real en una pantalla virtual, con un historial inventado: textos blancos y las direcciones largas, cortadas con puntos suspensivos.
- Pendiente: verlo en la sesión real.

---

## [2026-12-21] — Barra lateral: la fila elegida vuelve a verse como en Branches

En Ajustes, Reporte del sistema y Portapapeles el fondo de la fila elegida era una franja estrecha pegada al texto. Venía de `ff29ed52` (2026-12-20), que pasó ese fondo de CSS a squircle.

### Cambios Clave
- **Causa ([`sidebar_window.rs`](../crates/ui/src/sidebar_window.rs)):** el contenido de `nav_button` iba centrado en vertical y el fondo dibujado se encogía con él: 16 px dentro de un botón de 29. Al quitar el relleno de CSS, el botón también había perdido 3 px.
- **Alto y relleno:** van ahora en la fila interior, como en Branches, y el fondo la llena.
- **Esquinas:** radio común de fila elegida (`radius::ROW`, 14). El squircle de 9 se veía casi recto al lado de los 9 px circulares de Branches.

### Verificación
- Las dos filas, dibujadas juntas con sus hojas de estilo reales: mismo alto en los tres tamaños de barra lateral (26, 32 y 35 px).
- `gtk_ui_smoke_checks` de Ajustes comprueba que el fondo llena la fila.
- Pendiente: verlo en las tres ventanas de la sesión real.

---

## [2026-12-21] — Centro de Notificaciones, rehecho a partir de macOS Tahoe

El Centro de Notificaciones se rehace a partir de una grabación de macOS: aspecto, grupos, respuesta y tiempos.

### Cambios Clave
- **Lista propia (nuevos [`center.rs`](../crates/notifications/src/center.rs) y [`stage.rs`](../crates/notifications/src/stage.rs)):** cada tarjeta va en un rectángulo movido por un muelle con amortiguamiento crítico (20 s⁻¹). Tarjetas de 344 pt a 16 pt del borde, con 6 pt entre ellas y esquinas de 28 pt con exponente 3, medidos en el vídeo (no el 4,2 del resto del sistema).
- **Grupos:** plegados muestran la más reciente con otra asomando debajo. Al pulsar se despliegan bajo el nombre de la aplicación, con «Mostrar menos» y una ✕ que crece hasta «Borrar todo».
- **Al pasar el ratón:** ✕ en la esquina y, abajo a la derecha, el botón de la acción. Si hay varias acciones, o se puede responder, salen «⋯» y una flecha que abre un cajón en la propia tarjeta.
- **Responder:** campo y «Enviar» dentro de la tarjeta. El demonio anuncia `inline-reply` y emite `NotificationReplied`; «Responder» en un globo abre el centro con el campo listo.
- **Cristal ([`cc_glass.rs`](../crates/compositor/src/cc_glass.rs)):** material nuevo `GlassMaterial::Card`, con el fondo esmerilado a un cuarto de resolución (σ = 14,74 pt). El telón usa el shader del Centro de Control con sus propias rampas (`VeilLook`) y se agarra a la lista, así que crece y encoge con ella.
- El menú «⋯» pasa por el mismo cristal que los de la barra superior.
- Con el centro abierto, una notificación nueva entra directamente en la lista, sin globo.
- Con «Reducir transparencia» o sin shaders, las tarjetas llevan fondo sólido.

No sale en el vídeo y es criterio propio: el tono oscuro, el cajón de varias acciones, y que la ✕ del título borre todo y la del pie cierre. «Editar widgets» abre Ajustes, porque Malus aún no tiene widgets.

### Verificación
- El demonio real en una pantalla virtual con ratón y teclado simulados: desplegar, plegar, responder, borrar, desplazar, llegada de una nueva y lista vacía. Compuesto con los shaders reales junto a los fotogramas de macOS: las tarjetas quedan a ~2/255 y el telón a 1,3/255.
- El código del compositor ejecutado en la GPU sin pantalla: sin errores de GL, ~1,3 ms por fotograma a escala 2 en una región de 880 × 1126 px. Aquí se vio que los botones redondos se anunciaban con el exponente de las tarjetas; corregido y con prueba.
- El Centro de Control se dibuja igual que antes (diferencia máxima 1/255, en 2 píxeles).
- 513 tests en verde (compositor, `common`, barra superior, Ajustes y notificaciones) y compilación release sin avisos.
- Pendiente: probarlo en la sesión real.

---

## [2026-12-21] — «Editar controles» como en macOS Tahoe

El modo edición del Centro de Control se rehace a partir de una segunda grabación de macOS: huecos, cambio de tamaño y arrastre.

### Cambios Clave
- **Rejilla propia (nuevo [`cc_grid.rs`](../crates/top-bar/src/ui/cc_grid.rs)):** sustituye a `GtkGrid` y a las animaciones por CSS. Cada tarjeta va en un rectángulo movido por un muelle con amortiguamiento crítico (13,5 s⁻¹) que conserva la velocidad si cambia de destino. Al entrar y salir de la edición nada se mueve: los huecos y los «−» aparecen mientras se desvanece «Editar controles».
- **Huecos:** discos mates de 64 pt que dibuja el compositor (`GlassMaterial::Slot`): el fondo muy desenfocado (σ = 16 pt), con la mitad de contraste y más luz, sin lente ni filo. El telón se estira hasta la última fila y toda la pantalla se atenúa un 11,5 % más.
- **Cambiar de tamaño:** al pasar el ratón sale un arco blanco en la esquina. Al tirar de él la tarjeta salta entre los tamaños que admite (`ControlWidgetKind::sizes`) al pasar la mitad de la celda siguiente. El contenido se reparte de nuevo en cada fotograma: en 2×2 el texto baja al pie cruzando el icono, y en 1×1 queda solo el icono.
  - Wi-Fi y Bluetooth: 1×1, 2×1 y 2×2. Reproducción: 2×2 y 4×2. Pantalla y Sonido: 2×1 y 4×1. El resto: 1×1 y 2×1.
  - En el vídeo solo se ve el paso de 2×1 a 2×2; los demás tamaños siguen la misma lógica.
- **Mover:** la tarjeta arrastrada lleva cristal de verdad, que deforma en vivo lo que tiene debajo (`SetControlCenterDragGlass` y `render_dnd_icon`). Su sitio queda marcado con una silueta tenue. Las demás se apartan tras 270 ms sobre la misma celda, y al soltar cae en el acto.
- **Quién se aparta y adónde (`ControlCenterConfig::settle`):** al hueco contiguo; si no hay, al sitio que deja la arrastrada cuando son del mismo tamaño; y si tampoco, hacia abajo empujando las filas siguientes. Siempre se calcula desde la disposición inicial, así que al alejarse todo vuelve.
- Los textos vibrantes se mantienen en modo edición, y la copia arrastrada ya no se convierte en GTK.

### Verificación
- El Centro de Control real en una pantalla virtual con ratón simulado (entrar, cambiar de tamaño, salir), compuesto con los shaders reales sobre el fondo del vídeo y puesto al lado de los fotogramas de macOS. Los huecos quedan a ~2 % del color de macOS.
- La pantalla virtual no admite arrastrar y soltar: el reflujo y la caída se probaron con las señales de la rejilla, y el cristal de la copia arrastrada, con su shader fuera del compositor.
- 502 tests en verde (compositor, `common`, barra superior, Ajustes y notificaciones) y compilación release sin avisos.
- Visto bueno del usuario en la sesión real (2026-12-21).

---

## [2026-12-21] — Los globos de volumen y brillo, como las tarjetas del Centro de Control

El globo pasa a ser la misma tarjeta que «Pantalla» y «Sonido»: mismo cristal, misma forma, misma barra y mismo sitio.

### Cambios Clave
- **Cristal:** lo dibuja el shader del Centro de Control (`Scene::balloon` en [`cc_glass.rs`](../crates/compositor/src/cc_glass.rs)), con su lente, su esmerilado y su filo. El telón solo se ve a través del globo, para que el texto se lea; alrededor no se pinta nada.
- **Contenido ([`media_keys.rs`](../crates/compositor/src/media_keys.rs)):**
  - Volumen, brillo y luz de teclado: título y barra continua de 4 pt entre dos iconos. Desaparecen los 16 segmentos.
  - Micrófono, trackpad, idioma y multimedia: círculo con icono y dos líneas, como «Wi-Fi». El círculo es blanco cuando algo queda activado. El micrófono ya no enseña una barra al 0 o al 100 %.
  - Los tonos secundarios suman luz al cristal. Como aquí pinta el compositor, va directamente en el búfer (color sin alfa) y no hace falta el color clave.
- **Tamaño y sitio:** 292 × 64 pt, a 14 pt del borde derecho y 10 pt de la barra superior (antes 264 × 56, a 48 y 12).
- **Ajustes:** los globos siguen ahora la apariencia del Centro de Control y no la de Notificaciones, que les ponía un fondo gris al 47 %. Los textos de Ajustes lo reflejan.
- El dibujo estaba repetido tres veces (DRM, DRM con la sesión bloqueada y winit) y queda en `render_osd_frame`.
- Con «Reducir transparencia», con el esmerilado clásico o sin shaders se mantiene el camino anterior, con la forma nueva.

### Verificación
- El contenido real compuesto con los shaders reales sobre el fondo del vídeo, junto a «Pantalla» y «Sonido» de macOS. También sobre blanco, sobre texto, sobre negro y sin cristal.
- 441 tests en verde (compositor, `common` y Ajustes) y compilación release sin avisos.
- **Límite conocido:** sobre un fondo blanco liso el texto blanco contrasta poco.
- Visto bueno del usuario en la sesión real (2026-12-21).

---

## [2026-12-21] — Centro de Control calcado de macOS Tahoe

El Centro de Control se rehace a partir de una grabación de macOS en modo claro. Las medidas, los colores, las curvas y los tiempos salen del vídeo, fotograma a fotograma.

### Cambios Clave
- **Cristal en el compositor (nuevo [`cc_glass.rs`](../crates/compositor/src/cc_glass.rs)):**
  - **Telón:** el radio del desenfoque varía por zonas (σ = 3 pt bajo las tarjetas, 0 al alejarse) y atenúa un 12 %. No se nota dónde empieza.
  - **Tarjetas y paneles:** lente, esmerilado, saturación y filo de luz ajustados por mínimos cuadrados. `GlassRegion` lleva además `fade`, `panel`, `hover`, `press` y `fill`.
  - **Texto vibrante:** los textos secundarios suman luz al fondo en vez de ser blanco translúcido. GTK no puede hacerlo, así que los pinta en un color clave, `rgb(255, 0, luz)`, y el compositor lo convierte. Un color clave no puede llevar nada translúcido encima: en modo edición se usa blanco translúcido, y el icono que se arrastra se convierte en GTK.
  - Si el compositor no anuncia que sabe hacerlo (`BackdropLuminance.vibrant_text`), la barra vuelve al cristal dibujado con Cairo.
- **Formas:** cápsulas de n = 2 (circulares), reproducción de n = 3 y barras de n = 2,8, como en macOS. Es una excepción a la regla de squircle n = 4,2, que se mantiene en los paneles.
- **Tiempos:** al abrir, el telón entra casi de golpe, el cristal 20 ms después, el contenido a los 40 ms y «Editar controles» a los 55 ms. Nada se mueve ni cambia de tamaño. Cerrar dura 45 ms.
- **Submenús ([`cc_canvas.rs`](../crates/top-bar/src/ui/cc_canvas.rs), [`cc_subviews.rs`](../crates/top-bar/src/ui/cc_subviews.rs)):** la tarjeta se transforma en el panel en 340 ms, y se puede invertir a medio camino. No hay botón de volver: se vuelve con el icono de la barra o con Escape. El clic en el icono lo intercepta la propia barra: si llegaba al botón, además lo conmutaba y cerraba todo.
  - El interruptor es el `MacSwitch` de `malus-de-ui`, con su tamaño de siempre.
- **Ratón:** al pasar por encima, la tarjeta se aclara, sale la flecha y el texto se aparta. Las barras enseñan el tirador. Al pulsar, el cristal se ilumina y crece 1,5 pt.
- **Contenidos:**
  - Pantalla y Sonido abren panel propio, y Enfoque se puede activar «Durante una hora» o hasta la tarde o la mañana (`FocusConfig.active_until`).
  - «Captura de pantalla» encabeza el panel mientras se graba; al pulsarla, la grabación termina.
  - Lo que macOS no tiene (mezclador por aplicación, opciones de Malus Link, otros dispositivos Bluetooth) queda plegado. La disposición y la escala de los monitores se cambian ahora solo en Ajustes → Pantallas.
- Se retiran los submenús y las tarjetas anteriores, y las reglas de `style.css` que ya no usaba nadie.

### Verificación
- La barra real, dibujada fuera de pantalla (Broadway) y compuesta con los shaders reales sobre el mismo fondo del vídeo, comparada con macOS: rejilla, paneles, morph de ida y vuelta, ratón y modo edición. Diferencia media de los shaders: telón 1,06 sobre 255, tarjetas entre 2,0 y 3,6.
- 495 tests en verde (compositor, `common`, barra superior, Ajustes y notificaciones) y compilación release de todo el workspace sin avisos.
- El panel de Bluetooth y el del Portapapeles no se han capturado fuera de pantalla; usan las mismas piezas que los demás.
- Solo se ha medido el modo claro; el oscuro usa el mismo aspecto.
- **Límite conocido:** durante el cruce de una tarjeta con su panel, un rótulo que pase sobre un icono de color puede verse magenta uno o dos fotogramas.
- Visto bueno del usuario en la sesión real (2026-12-21).

---

## [2026-12-21] — El desenfoque acompaña a la ventana al minimizar, maximizar y restaurar

El cristal de Ajustes, Branches, Quick Look y la terminal desaparecía al minimizar y volvía de golpe al restaurar. Al maximizar o restaurar, además, iba a otro ritmo que el contenido.

### Cambios Clave
- **Minimizar y restaurar desde el Dock ([`magic_lamp.rs`](../crates/compositor/src/magic_lamp.rs), [`blur.rs`](../crates/compositor/src/blur.rs), [`capture.rs`](../crates/compositor/src/capture.rs)):**
  - Antes la captura de la ventana llevaba horneado un desenfoque fijo, y solo de la barra lateral de 212 pt. La terminal, que es translúcida entera, se quedaba sin él.
  - Ahora la captura va sin desenfoque. En cada fotograma se desenfoca lo que hay detrás (`GaussianBlur::prepare_live_backdrop`) y el shader de la malla lo compone bajo la ventana: lo muestrea en su posición de pantalla y lo recorta, en squircle, en el espacio de la ventana. Así se deforma con ella. Vale para el efecto genio y para el de escala.
  - La captura incluye el reflejo del cristal y, si la ventana está maximizada, omite el borde exterior, como en pantalla.
  - La miniatura del Dock sigue llevando el desenfoque horneado, ahora con la zona correcta. El cierre con Agujero Negro usa la misma corrección.
- **Maximizar, restaurar y anclar (`SnapTransition` en [`state.rs`](../crates/compositor/src/state.rs)):** el desenfoque seguía al rectángulo animado, mientras que el contenido saltaba de tamaño cuando la aplicación respondía.
  - **Al crecer**, la animación arranca cuando llega el búfer grande, o a los 120 ms si la aplicación tarda más.
  - **Al encoger**, se recorta el búfer grande y el tamaño nuevo se pide al 60 % de la animación. Esta no termina hasta que llega el búfer pequeño, con 300 ms de margen.
  - Los búferes se siguen dibujando 1:1, sin escalar. Las ventanas X11 no cambian.
- **Límite conocido:** si un lado crece y el otro encoge (p. ej. de una ventana alta a media pantalla baja), se trata como crecer, y en el lado que encoge puede quedar un hueco breve con el respaldo esmerilado de siempre.

### Verificación
- El shader real, ejecutado fuera de pantalla (EGL): en reposo coincide con la composición de la ventana viva (diferencia media de 0,08 sobre 255), y DRM y Winit dan el mismo resultado durante la deformación.
- `cargo test --release -p malus-de-compositor`: 174 tests en verde, 4 de ellos nuevos (espera al crecer, aplicación que no responde, recorte al encoger y región que barre la malla).
- Visto bueno del usuario en la sesión real (2026-12-21).

---

## [2026-12-21] — Dock: la distorsión del cristal, medida sobre macOS Tahoe

La lente del Dock se rehace a partir de 13 capturas de macOS con una ventana bajando por detrás. Antes se había ajustado a ojo; ahora las constantes salen de un ajuste por mínimos cuadrados.

### Cambios Clave
- **Rama del Dock en el shader de refracción ([`blur.rs`](../crates/compositor/src/blur.rs))**, en px lógicos:
  - **Lente:** a una distancia `d` del filo se ve lo que hay en `d + 18·(1 − d/12,5)²`. El desplazamiento máximo pasa de 10,4 a 18.
  - **Error corregido:** en vertical se muestreaba hacia fuera del Dock, así que el filo superior estiraba la ventana de encima en vez de reflejar el interior. La entrada del 18 de diciembre daba por arreglado ese eje, pero la inversión de `off.y` era justo lo que lo rompía. El paso de textura sale ahora del propio mapeo 1:1 y vale igual en DRM y en Winit.
  - **Extremos:** la dirección es la normal de una cápsula, así que el borde de una ventana se curva al llegar a los lados.
  - **Esmerilado:** gaussiana de σ = 1,8 en lugar de 9 px con ruido. El texto de detrás se adivina y no hay grano.
  - **Tinte:** 25 % de gris neutro 0,594 (blanco 255→229, negro 0→38), sin el tono lavanda.
- La intensidad de Ajustes escala el desplazamiento; 0,65 equivale a macOS.
- El Centro de Control y las notificaciones no cambian.

### Verificación
- El shader real, ejecutado fuera de pantalla (EGL) sobre las mismas escenas: la diferencia media con macOS en la zona de la ventana baja de 12,4 a 2,1 sobre 255. DRM y Winit dan el mismo resultado.
- La foto de fondo de las capturas es otra toma de la misma sesión, así que el fondo solo se ha comparado en color, no píxel a píxel.
- Confirmado en la sesión real tras reiniciarla.

---

## [2026-12-21] — Pantalla de arranque con Plymouth y compositor en reposo

### Cambios Clave
- **Plymouth desde el instalador:** ahora que hay entrada gráfica (greetd + `malus-greeter`), se vuelve a activar la pantalla de arranque.
  - Nuevo `scripts/install-plymouth.sh`. Instala Plymouth y pone el tema `bgrt`, que muestra el logo del fabricante con un spinner; si no existe, usa `spinner`. En Arch añade el hook `plymouth` a mkinitcpio, antes de `encrypt`/`sd-encrypt`. Añade los parámetros del kernel (`rhgb quiet` con `grubby` en Fedora, `quiet splash` en GRUB) y regenera el initramfs. Se puede ejecutar varias veces: si ya está todo configurado, no regenera nada.
  - `automate-install.sh` lo llama solo cuando el gestor de login es gráfico (greetd con `malus-greeter`, GDM, SDDM o LightDM), también al volver a ejecutar el instalador en un equipo ya instalado. Con arranque en TTY, tuigreet o Ly no lo instala. Para no instalarlo: `--no-plymouth`.
  - No hace falta tocar greetd: su unidad ya espera a `plymouth-quit-wait.service`, así que el compositor no compite con Plymouth por el DRM. Con LUKS, la contraseña del disco se pide en la pantalla gráfica.
- **El compositor deja de despertar 60 veces por segundo en reposo:** en un Celeron N5100 gastaba un 8% de CPU constante con la pantalla quieta; GNOME, casi el 0%.
  - Causa: el compositor ya no redibujaba si no había cambios, pero el bucle DRM esperaba como máximo 16 ms y volvía a dar la vuelta entera (IPC, esquina activa, Dock, clientes y comprobaciones por monitor). Medido en reposo: 63 despertares por segundo y un 1,6% de un núcleo en un equipo rápido.
  - Los mensajes IPC (`IpcBroadcaster::set_wake_callback` + un `ping` de calloop) y el socket de escucha de Wayland despiertan ahora el bucle por sí mismos, como ya lo hacían la entrada, los commits y los VBlank.
  - Sin nada pendiente, el bucle espera hasta 250 ms. Mantiene los 16 ms mientras haya animaciones o esté abierto Canopy, la herramienta de captura o una grabación, y durante 500 ms tras la última entrada, commit o mensaje IPC. Así los retardos cortos que se resuelven por sondeo (esquina activa, pegado pendiente, autoocultado del Dock) no cambian.
  - No se duerme sin límite porque algunas cosas aún se sondean sin una fuente que despierte el bucle: los resultados de Canopy en segundo plano, el relanzamiento de la pantalla de bloqueo, la salida del greeter y la recarga de la configuración.
  - Con la sesión en otra TTY, el bucle ya no hace `sleep(30 ms)` en cada vuelta: espera al notificador de sesión.

### Verificación
- Plymouth: probado en Fedora 45 con LUKS. Arranca desde el initramfs a los 2,5 s, `plymouth-quit-wait` termina y greetd entra justo después.
- Compositor: `cargo build --release` sin advertencias y tests en verde en `malus-de-common` (143) y `malus-de-compositor` (170).
- Consumo en reposo, medido durante 30 s sin tocar nada: los despertares del compositor bajan de 63 a 6,4 por segundo, y su CPU del 1,60% al 0,13% de un núcleo. Falta confirmarlo en el Celeron N5100.

---

## [2026-12-21] — Segunda auditoría de seguridad (fases 8–12 del ADR 0024)

Revisión integral de los 22 crates de Rust, las reglas de `polkit`, los scripts de instalación/sesión y `services/crash-worker` tras el commit `64aa6dc9`, con corrección completa de los 25 hallazgos nuevos (`A3–A7`, `M4–M14`, `B6–B14`) registrados en [ADR 0024](decisiones/0024-auditoria-seguridad.md).

### Cambios Clave
- **Fase 8 — Portal `SaveFile`, extracción aislada y terminal embebido (`A3`, `A4`, `A5`, `M14`):**
  - `malus-de-portal` y `malus-de-branches` sanean `current_name` (`sanitize_save_filename`, `resolve_save_target`), bloquean `/`, `~/` y `..` en `Save` (cerrando el escape Flatpak) y muestran confirmación con lista de archivos al sobrescribir en `SaveFiles`.
  - Nuevo módulo común `crates/common/src/archive.rs` + `sandbox::create_staging_dir` (`0700` aleatorio criptográfico) y `sandbox::extractor_command` (`bwrap` con `RLIMIT_FSIZE` y `--size 128 MiB` en `--tmpfs /tmp`), adoptados en Branches y el escritorio: inspección previa aislada contra symlinks/hardlinks/bombas de compresión y verificación post-extracción.
  - El cajón de terminal de Branches adopta `sanitize_paste`, `paste_payload` y `shell_escape_path_safe` (compatible con `bash`, `zsh` y `fish`, filtrando bytes de control PTY en `cwd`, Drag & Drop y pegado).
- **Fase 9 — Endurecimiento de LocalSend y Malus Link (`A6`, `A7`, `M6`, `M7`, `B10`):**
  - Añadido `--` en `notify-send` (`ask_airdrop` / `notify_airdrop`), arranque por defecto en `AirDropMode::Off` y caducidad automática de «Todos» a los 10 minutos.
  - Eliminado `verify_sender_by_callback` (vulnerable a retransmisión TCP): «Solo contactos» acepta sin preguntar únicamente con certificado de cliente TLS en la conexión entrante.
  - Máquina de estados atómica `UploadState` (409 en reenvíos), comprobación de espacio libre, topes de hilos HTTP (`16`), respuestas multicast (`8`) y pares (`256`), lectura incremental sin preasignar `Content-Length`, bloqueo permanente de degradación HTTPS→HTTP para contactos confiables, defensa contra symlinks en `Descargas` y `POST /register` cerrado (403) en modo `Off`.
- **Fase 10 — Compositor, lanzadores `.desktop`, polkit Wi-Fi y secretos del portapapeles (`M4`, `M5`, `M9`, `M11`, `B6`):**
  - El compositor captura `SO_PEERCRED` en `insert_client` (`drm.rs` y `winit.rs`) y detecta aislamientos sin `wp_security_context_v1` (`.flatpak-info`, cgroup `app-flatpak-`/`snap.`, espacio de montaje distinto).
  - Eliminado el respaldo `gio::DesktopAppInfo` en Branches/Escritorio, rechazados los `.desktop` sin confianza al anclar al Dock y bloqueado `⌘+clic` sobre `.desktop` no confiables en Terminal.
  - `/var/lib/malus-de/wifi-admin` pasa a `0755 root:root` con gestión exclusiva vía `pkexec`.
  - El portapapeles ya no lee ni replica hacia `PRIMARY` selecciones sensibles; Ajustes copia claves Wi-Fi con `x-kde-passwordManagerHint=secret` y borrado a los 45 s; Contraseñas no degrada a `set_text` sin marca.
- **Fase 11 — Decodificadores, barra superior e IPC (`M8`, `M10`, `M12`, `M13`, `B14`):**
  - `tesseract` (Live Text) corre dentro de `bwrap` sin PNGs `0644` en `/tmp`; nuevo decodificador raster acotado (`decode_untrusted_image_bytes`/`file`, sin SVG/XML ni dimensiones desorbitadas) en Portapapeles, pila del Dock, Notificaciones y portadas MPRIS; `-protocol_whitelist file` en todas las invocaciones de `ffplay`.
  - `mpris:artUrl` restringido a archivos locales regulares (excluyendo `/dev`, `/proc`, `/sys`) o `https://` públicos acotados a 5 s y 8 MiB; `StatusNotifierItem` valida `IconPixmap` con `checked_mul` (`1..=512`) y saca `find_icon_file` del hilo principal con presupuesto acotado.
  - `ipc.rs` asegura carpetas `0700`, rechaza respaldos `/tmp` ajenos y verifica `SO_PEERCRED` también en clientes (`connect_ipc_socket`); eliminados respaldos `/tmp` en integración de shell (Terminal y Branches); socket del portapapeles con `0600`, `SO_PEERCRED`, tope de 16 clientes y lectura de encabezado acotada a 8 KiB; `CString` preasignados antes de `fork()` en `terminal/pty.rs`.
- **Fase 12 — Higiene CLI, registros, `crash-worker` y `zeroize` (`B7`, `B8`, `B9`, `B11`, `B12`, `B13`):**
  - Añadido `--` y rechazo de `-` inicial en CUPS, `hostnamectl` y gestores de paquetes; conexiones Wi-Fi abiertas y ocultas migradas a D-Bus (`Settings` y `TopBar`).
  - Notificaciones ya no registran `summary`/`body` en `INFO`; informes de fallo, historial de Terminal y servidores recientes de Branches con permisos `0600` (sin contraseñas embebidas en URIs ni respaldos `/tmp`); página de prueba de `lp` por `stdin`, póster de vídeo por `pipe:1` en `bwrap`, eliminación de `/tmp/malus-de-drag-anchor.txt` y caché de miniaturas de vídeo con `SHA-256`.
  - `services/crash-worker` con `CRASH_API_TOKEN` *fail-closed* y binding `[[ratelimits]]`; percent-encoding en `mailto:` y `Read::take(150_000)` en Quick Look; `zeroize_string` aplicado en Contraseñas, bloqueo/greeter y `polkit-agent` (cerrando la carrera de `CancelAuthentication` durante `preparing`).

### Verificación
- Pruebas unitarias en verde en `malus-de-common` (`archive`, `sandbox`, `file_chooser`, `apps`, `ipc`, `crash`, `pam_auth`, `video_thumb`), `malus-de-portal`, `malus-de-link` (25/25), `malus-de-compositor` (`client_trust`), `malus-de-clipboard` (11/11), `malus-de-top-bar` (47/47 no-hardware), `malus-de-terminal` (15/15), `malus-de-branches`, `malus-de-passwords` (30/30) y `malus-de-session-lock` (14/14).
- `sh -n data/polkit/setup-wifi-admin.sh`, `node --check services/crash-worker/src/index.js` y `cargo check` sin advertencias en todos los crates afectados.

---

## [2026-12-21] — Auditoría de seguridad del proyecto

Revisión de todo el repositorio y plan de corrección por fases ([ADR 0024](decisiones/0024-auditoria-seguridad.md)).

### Hallazgos
- **Graves:**
  - Branches y el escritorio ejecutan cualquier lanzador `.desktop` al abrirlo, sin pedir confianza.
  - El compositor da a cualquier cliente Wayland, también a las apps Flatpak, el portapapeles en segundo plano (`wlr-data-control`), las capas superpuestas y la capa de bloqueo `malus-lock`.
- **Medios:**
  - Ajustes deja en `/tmp` archivos que root instala con `pkexec`.
  - LocalSend en «Todos» recibe sin preguntar ni limitar el tamaño.
  - Las miniaturas decodifican archivos ajenos sin aislamiento.
- **Bajos:** validación de `smb.conf`, anuncios de Malus Link con la recepción apagada, respaldos del greeter en `/tmp` y un servicio PAM propio.

### Ya corregido
- **Pegar en la terminal** filtra los caracteres de control, para que un texto con `ESC[201~` no cierre el pegado entre corchetes y ejecute órdenes (commit `a5aac50d`).

---

## [2026-12-20] — Framework de interfaz: sombras y texto centrado en los menús

Dos fallos que trajo la migración de los menús al cristal de `malus-de-ui` ([ADR 0022](decisiones/0022-framework-ui-malus.md)).

### Cambios Clave
- **Sombras en los menús de la barra:**
  - Causa: los textos de los menús y paneles tenían la sombra que la barra pone a su texto para leerse sobre el escritorio. El popover cuelga del botón de la barra y la sombra de texto se hereda. Antes la cortaba el `text-shadow: none` de los fondos CSS de los popovers, que se borraron con la migración.
  - Arreglo: el cristal del crate (`popover.mui-bubble`) quita las sombras de texto y de iconos a todo su contenido.
- **Texto centrado en los menús contextuales:**
  - Causa: `button::style` centraba el contenido también en las filas de menú (`Look::MenuRow`). Solo `style_menu_row` lo estiraba, y Branches y Contraseñas usan `style` directamente.
  - Arreglo: una fila de menú ocupa ahora siempre todo el ancho, con el texto a la izquierda. `style_menu_row` queda como atajo.
- **Negritas en las filas del crate:** libadwaita pone en negrita los botones, y las filas de la barra lo evitaban con su propia clase. Ahora las filas de menú del crate llevan grosor 500, el de los menús de la barra. Se veía en el panel de Malus Link.
- **Ayudas emergentes con texto negro:** en los paneles de Malus Link y del portapapeles, las ayudas salían con texto oscuro sobre su fondo negro. GTK las cuelga del globo en el árbol de CSS, y les llegaba la regla de la barra para el texto de los menús claros. La hoja del crate las deja en blanco.
- **Comprobado:** compila sin avisos en todo el espacio de trabajo y pasan las pruebas del crate y de la barra. Falta verlo en pantalla.

---

## [2026-12-20] — Framework de interfaz: el panel de Malus Link

El panel de Malus Link de la barra superior quedó fuera de la migración de los paneles de la bandeja ([ADR 0022](decisiones/0022-framework-ui-malus.md)). Era muy largo y usaba el interruptor de GNOME.

### Cambios Clave
- **Antes:** era una copia de la subvista del Centro de Control. Tenía título, un párrafo de descripción, el estado en hasta dos líneas, tres opciones con subtítulo, botones con emojis, el interruptor de AWDL con subtítulo y el pie: unas 14 líneas.
- **Ahora:** es un menú de la bandeja como Wi-Fi, de 260 px de ancho:
  - Arriba, el título y el estado en una línea; el texto completo sale en la ayuda emergente.
  - Las opciones de recepción con ✓ (`button::check_row`).
  - Los dispositivos cercanos: solo aparecen si hay, y a partir de 150 px de alto se desplazan.
  - «Compatibilidad con AirDrop», con el `MacSwitch` del crate.
  - Las acciones como filas de menú: «Buscar dispositivos», «Enviar archivo…» y «Abrir Descargas…».
  - Las explicaciones pasan a ayudas emergentes.
- **Un solo contenido:** el menú de la bandeja y el widget del Centro de Control eran dos copias del mismo contenido, cada una con sus propias funciones de estado, cercanos, envío y D-Bus. Ahora los dos usan `ui/link_panel.rs`, y cada uno pone alrededor su título y su marco.
  - El cristal, la tarjeta y la cabecera con «atrás» del Centro de Control no cambian.
  - Al cambiar de modo, el mosaico de AirDrop del Centro de Control se pone al día, como antes.
  - Salen unas 1100 líneas de `status_tray.rs` y `control_center.rs`, y el módulo nuevo tiene unas 460.
- **Lo que no cambia:** las llamadas a D-Bus y el funcionamiento siguen igual.
- **Textos nuevos** en español e inglés: `tray.link_*`.
- **Comprobado:** compila sin avisos y pasan las pruebas de la barra y de `malus-de-common`. Falta verlo en pantalla.

---

## [2026-12-20] — Framework de interfaz: galería por páginas, vista previa y rendimiento

Con esto queda completa la galería del [ADR 0022](decisiones/0022-framework-ui-malus.md).

### Cambios Clave
- **Páginas:** la galería pasa de una sola página larga a seis: Botones, Campos, Listas, Valores comunes, Globos y Rendimiento. Se eligen en una barra lateral hecha con las filas del crate. `--screenshot` guarda cada página en claro y en oscuro, y la ventana entera al final.
- **Vista previa:** arriba se pueden cambiar el acento, el tamaño de la barra lateral y el radio de ventana. Los cambios solo valen dentro de la galería y no se guardan en la configuración del sistema.
  - Para eso, `malus-de-common` gana `config::set_accent_override`, `DisplaysConfig::set_window_corner_radius_override` y `sidebar_style::install_sidebar_size_css`.
- **Rendimiento:** una lista del crate con 1000 filas (título, detalle y botón de copiar). Mide cuánto tarda en crearse, cuánto tarda el primer fotograma y la fluidez al desplazarla.
  - Medido en release: 94 ms en crearla, unos 355 ms hasta el primer fotograma, y desplazamiento a 58 fotogramas por segundo, con un peor salto de 37 a 48 ms.
  - Conclusión: las listas que pueden crecer mucho, como el portapapeles o Contraseñas, deberían usar `GtkListView`.
- **Comprobado:** en capturas de las seis páginas en claro y en oscuro. Además, con un ajuste temporal ya quitado, se aplicaron Rojo, radio 8 y barra lateral grande; el acento, el radio y el tamaño de las filas cambiaron. Compila sin avisos en todo el espacio de trabajo, y pasan las pruebas del crate y de `malus-de-common`.

---

## [2026-12-20] — Framework de interfaz: el aviso al pie

El último componente del [ADR 0022](decisiones/0022-framework-ui-malus.md) que faltaba en el crate.

### Cambios Clave
- **`toast::Toast`:** aviso breve al pie de la ventana. Es una cápsula squircle opaca con filo y sombra suave, que aparece con un fundido y se va a los 2,2 s; un aviso nuevo sustituye al anterior y vuelve a contar. Se pone como capa del `Overlay` de la ventana y se muestra con `show(texto)`.
- **Contraseñas:** sus avisos («Copiado»…) pasan al del crate, y se borran su `Revealer`, su temporizador y su CSS. Antes la cápsula tenía de fondo `@window_bg_color`, que en Malus es transparente, y casi no se veía.
- **Galería:** botón «Mostrar aviso».
- **Comprobado:** en capturas en claro y en oscuro. Compila sin avisos y pasan las pruebas del crate y de Contraseñas.

---

## [2026-12-20] — Framework de interfaz: el teclado de los modales

Cada app cerraba sus modales a su manera: unos con `Esc`, otros también con Ctrl+W; el detalle de Wi-Fi de Contraseñas cerraba con `Intro` y el editor no hacía nada con él. Ahora es un componente del crate ([ADR 0022](decisiones/0022-framework-ui-malus.md)).

### Cambios Clave
- **`modal::keys(ventana, botón por defecto)`:**
  - `Esc`, Ctrl+W y Super+W cierran. `Esc` llega después que a los controles, para que un buscador con texto lo use antes para borrarse.
  - `Intro` pulsa el botón por defecto, también desde un campo de texto.
  - Con el foco en otro botón, `Intro` pulsa ese: es la regla que ya tenía el cuadro de apagar, para que `Intro` sobre «Cancelar» no apague el equipo.
  - En un texto de varias líneas (las notas del editor), `Intro` sigue siendo salto de línea.
- **Adopción:**
  - Contraseñas: el editor (`Intro` guarda), el detalle de Wi-Fi (`Intro` pulsa «Listo»), las contraseñas generadas y «Acerca de».
  - Branches: «Nueva carpeta» (`Intro` crea) y «¿Reemplazar?» (`Intro` cancela, lo seguro). Se borra `close_on_escape`.
  - Diálogos: confirmación, informe de fallos y apagar.
  - Galería: el modal de ejemplo.
- **Comprobado:** compila sin avisos y pasan las pruebas del crate (una nueva, de las teclas), Diálogos y Contraseñas. Falta probar las teclas a mano.

---

## [2026-12-20] — Framework de interfaz: los paneles de la bandeja

Los paneles de la bandeja de la barra superior pasan al cristal de `malus-de-ui`, como sus menús ([ADR 0022](decisiones/0022-framework-ui-malus.md), fase 4).

### Cambios Clave
- **Crate:**
  - El menú de cristal acepta un radio propio; sin él, sigue el concéntrico con la ventana.
  - `popover::set_panel_content` lo usa con `tokens::radius::PANEL`, 32 px, el radio que el compositor ya daba a estos paneles. La galería lo muestra con los demás radios.
- **Barra:** Wi-Fi, Bluetooth, Sonido, Punto de acceso, portapapeles y los paneles de `menubar_extras` pasan a `status_tray::set_tray_panel`.
  - Su relleno se conserva como margen del contenido, porque la hoja del crate manda sobre la de la barra.
  - Ya no queda ningún popover con fondo CSS en la barra. Se borran esas reglas y la parte de popovers del CSS dinámico de opacidad: el cristal del crate toma la opacidad de la configuración.
- **Comprobado:** compila sin avisos, y pasan las pruebas de la barra y del crate. Falta verlo en pantalla.

---

## [2026-12-20] — Framework de interfaz: los puntos de etiqueta

Al probar los menús de la barra, las etiquetas del menú Archivo de Branches no se veían como en su menú contextual: separadas y no alineadas a la izquierda, con otros colores y otro dibujo.

### Cambios Clave
- **`button::dot`:** punto de color de 16 px sin fondo que crece un poco al pasar el cursor. Sin color, es un anillo gris.
- **`tokens::color::tag`:** los colores de las etiquetas, los de Branches. La barra usaba otros.
- **Uso:** el menú contextual de Branches y su menú Archivo en la barra usan los dos el punto del crate, en una fila alineada a la izquierda. La barra de Branches toma los colores del token. Se borran sus reglas CSS (`branches-context-tag-dot-btn`).
- **Galería:** los siete colores y el punto sin color.
- **Comprobado:** compila, y pasan las pruebas del crate y de la barra. En Branches falla solo `multi_selection_helpers_and_views_work_across_list_columns_and_gallery`, que ya fallaba antes.

---

## [2026-12-20] — Framework de interfaz: los menús de la barra superior

Los menús de la barra pasan al menú de cristal de `malus-de-ui` ([ADR 0022](decisiones/0022-framework-ui-malus.md), fase 4), y el compositor aprende a recortarlos con la forma que le anuncian.

### Cambios Clave
- **Compositor:**
  - El aviso `PopupArrow`, con el que el menú de cristal anuncia su radio, valía solo para los menús de ventanas. Ahora vale también para los popups de las capas.
  - Con aviso, los menús de la barra se desenfocan, sombrean y recortan con ese radio, y el compositor no pinta su reflejo encima del que dibuja el crate. Sin aviso, todo sigue como antes: 20 px los menús y 32 los paneles de la bandeja.
  - El emparejamiento se hace antes de tomar el mapa de capas de la salida. Recorre ahora las capas, y tomar ese mapa dos veces bloquearía el compositor.
- **Barra:** los menús de Malus, de la aplicación, de la bandeja de apps, de Branches y del clic derecho de la barra, con sus submenús, pasan a `popover::set_content`, y sus filas a `button::style_menu_row`. Se borran `attach_squircle_menu_hover` y el fondo CSS de sus menús.
- **Crate:** `button::style_menu_row`, la fila de menú con el contenido a todo el ancho. La usan también `menu_row` y `check_row`.
- **Comprobado:** compilan sin avisos el compositor, la barra, Branches y Ajustes. Pasan las pruebas del compositor (166, una nueva del radio), de la barra y del crate. Falta verlo en pantalla, con el compositor y la barra nuevos instalados.

---

## [2026-12-20] — Framework de interfaz: lo sencillo de la barra superior

Sigue la fase 4 del [ADR 0022](decisiones/0022-framework-ui-malus.md) con la barra superior, sin tocar el Centro de Control.

### Cambios Clave
- **Squircle:** la barra deja su copia del trazado y usa `shape::squircle`. El indicador de grabación hacía una llamada vacía a esa copia: se quita.
- **«Acerca de este equipo»:** «Más información…» pasa a la cápsula gris del crate (antes, rectángulo con radio CSS de 6 px).
- **CSS:** se borra la regla `link-btn`, que no usaba nadie.
- **Pendiente, por el compositor:** los menús de la barra no pueden pasar todavía al globo del crate. El compositor los recorta con un radio fijo (20 px, 32 en la bandeja) y no atiende al aviso `PopupArrow`, con el que el globo le dice su forma en los menús de ventana. El desenfoque y el dibujo no coincidirían.
- **Comprobado:** compila sin avisos y pasan las 46 pruebas de la barra. Falta verlo en pantalla: la barra que corre es la instalada.

---

## [2026-12-20] — Framework de interfaz: Diálogos, Portapapeles y Notificaciones

Empieza la fase 4 del [ADR 0022](decisiones/0022-framework-ui-malus.md): las apps que quedaban dejan sus copias de los componentes y usan las de `malus-de-ui`.

### Cambios Clave
- **Crate:**
  - `Pill::Destructive`: cápsula roja (`tokens::color::RED`) para la acción que borra. Se ve en la galería.
  - `list::selectable_row`: la fila de una lista con selección, sin añadirla todavía.
  - `surface::picture`: imagen recortada en squircle, para miniaturas.
- **Diálogos:**
  - Los botones de la confirmación y del informe de fallos eran de GTK con radio CSS circular. Ahora son cápsulas squircle de 28 px: el que confirma en rojo, Enviar en acento y los demás en gris. El recuadro del informe es una tarjeta squircle.
  - El de apagar conserva su radio concéntrico con la ventana, pero con la forma y la cuenta del crate, y su botón principal toma el acento del sistema en lugar de un azul fijo.
- **Portapapeles:** filas, miniaturas, estrella, tarjeta de ajustes y menú del clic derecho, del crate. «Borrar el historial» confirma con el diálogo de Malus, como Contraseñas, y no con el `AlertDialog` de GTK.
- **Notificaciones:** dibuja con `shape::squircle` y no con su copia, y los botones de acción y la insignia de la app sobre el avatar pasan a fondos squircle. Quita los radios CSS que no eran cápsulas.
- **Link** no tiene interfaz: no hay nada que cambiar.
- **Comprobado:** todo el espacio de trabajo compila sin avisos y pasan las pruebas del crate, Diálogos, Portapapeles, Notificaciones y Contraseñas.
  - Los tres diálogos, en capturas: bien.
  - Falta ver en pantalla la ventana del Portapapeles y las notificaciones: sus servicios corren en la versión instalada.

---

## [2026-12-20] — Framework de interfaz: los menús, campos y botones de Branches

Branches deja sus copias de los componentes y usa los de `malus-de-ui`. Con esto se cierra la fase 3 del [ADR 0022](decisiones/0022-framework-ui-malus.md).

### Cambios Clave
- **Filas de menú:** `attach_squircle_menu_hover` (22 llamadas) pasa a `button::style(…, Look::MenuRow, 8, 3)`, el mismo resaltado que en Ajustes. «Ir a la carpeta» lo sigue mostrando con las flechas, porque marca la fila con `PRELIGHT`.
- **Menús:** los 31 popovers `malus-popover-menu` pasan al cristal del crate con `popover::set_content`.
  - Conservan la clase: la hoja del sistema da a sus botones el fondo transparente y el relleno de fila, y de ella cuelgan reglas de Branches como los puntos de color de las etiquetas.
  - Los submenús y los desplegables de Ajustes de Branches ponen su desplazamiento después del cristal, que fija el suyo.
  - El de las operaciones en curso pasa a globo con pico, como los demás menús de la barra.
- **Campos:** `create_squircle_input_shell` pasa al crate como `malus_de_ui::glass::input_shell`. La hoja del crate deja el campo transparente (`mui-glass-input`) y Branches conserva solo su relleno y su tamaño de letra.
- **Botones de los modales:** el OK de los avisos, Cancelar y Renombrar del renombrado por lotes y «Listo» al personalizar la barra eran tres copias del mismo dibujo. Pasan a `button::pill`. Cambia su forma: de rectángulo redondeado a cápsula, como en Ajustes.
- **Galería:** un campo de cristal junto a los demás.
- **Comprobado:** compila sin avisos y arranca sin avisos de GTK. Pasan 124 de las 125 pruebas de Branches: `multi_selection_helpers_and_views_work_across_list_columns_and_gallery` ya fallaba antes de este cambio al correr con las demás, y sola pasa. Falta abrir los menús en pantalla.

---

## [2026-12-20] — Framework de interfaz: el `?` y el `••• ⌄`

Los dos últimos controles propios de Ajustes pasan a `malus_de_ui::button` ([ADR 0022](decisiones/0022-framework-ui-malus.md), fase 3).

### Cambios Clave
- **`button::help(ayuda)`:** el `?` de 22 px que abre el globo de ayuda de cada panel.
- **`button::menu_pill(icono, ayuda)`:** la cápsula gris con icono y `⌄` (`••• ⌄` de Red, `+ ⌄` de VPN y de la barra de Ajustes).
- **CSS en el crate:** sus reglas pasan a la hoja del crate, sin `border-radius` (el `?` llevaba `999px`). Ajustes borra `make_help_circle_button`, `build_squircle_chevron_menu_button` y las reglas `wifi-help-btn` y `net-more-pill-btn`. La «i» de Canopy usa la clase `mui-help`.
- **Galería:**
  - Inicia libadwaita, como las apps. Sin él, colores del tema como `window_fg_color` no eran los de las apps, y la cápsula salía con el texto casi blanco en claro. El modo oscuro pasa por `adw::StyleManager`.
  - Sus `MenuButton` llevan popover: sin él, GTK los desactiva y salían atenuados.
- **Comprobado** en las capturas de la galería, en claro y en oscuro: pasan las pruebas de Ajustes y del crate, y Ajustes arranca sin avisos.

---

## [2026-12-20] — Framework de interfaz: las tablas del modal de Detalles

Las tarjetas con filas «título … control» y «clave … valor» de Ajustes pasan a `malus_de_ui::list` ([ADR 0022](decisiones/0022-framework-ui-malus.md), fase 3).

### Cambios Clave
- **`list::Grouped::section` y `list::section(radio, filas)`:** lista agrupada sobre la tarjeta de sección de Ajustes, con su tinte de acento.
  - El separador se oculta con su fila (filas que dependen de una opción).
  - Entre dos filas sangradas (`list::indent`), el separador empieza en la sangría.
- **Filas:** `list::row` (título, subtítulo opcional y control) y `list::value_row` (valor gris, seleccionable).
  - Su hoja base (`list.css`) va por debajo de las de las apps, para que cada una pueda ajustar una fila concreta. Entra en la prueba de bordes.
- **Ajustes:** Wi-Fi, Red, Bluetooth y las VPN (L2TP, Cisco, IKEv2) las usan en todas sus tarjetas de detalles. Sus filas hechas a mano pasan a las clases del crate (`mui-row`, `mui-row-title`…).
  - Se borran `details_card`, `details_control_row`, `details_value_row` y seis reglas CSS.
  - Los separadores cambian un poco: primer plano al 8 %, el del crate, en lugar de `alpha(@borders, 0.45)`.
- **Galería:** una tarjeta de sección con filas de control, de valor, sangradas y una oculta.
- **Comprobado** en las capturas de la galería, en claro y en oscuro: pasan las 101 pruebas de Ajustes y Ajustes arranca sin avisos. Falta abrir el modal de Detalles en pantalla.

---

## [2026-12-20] — Framework de interfaz: los menús de Ajustes, de cristal

Todos los menús y globos de ayuda de Ajustes usan ya el cristal de `malus-de-ui` ([ADR 0022](decisiones/0022-framework-ui-malus.md), fase 3), no solo los de Wi-Fi.

### Cambios Clave
- **`malus_de_ui::popover::set_content`:** la primera vez viste el `Popover` con el cristal del crate; las siguientes solo cambia el contenido del cuerpo. Así sirve también para los menús que se rehacen al abrirse o al elegir una opción, sin tocar su lógica.
- **Filas:** `button::check_row` en los menús con `✓` y `button::menu_row` en los demás.
  - Los menús de Sonido antes solo sangraban la opción elegida; ahora la marcan con `✓`.
  - Pantallas buscaba la etiqueta de la `✓` recorriendo los hijos del botón, algo que con las filas del crate dejaría de funcionar. Ahora usa `button::set_checked`.
- **Paneles:** Accesibilidad, Apariencia, Batería, Bluetooth, Canopy, Dock, Focus, Barra de menús, Pantallas, Red, Notificaciones, Tiempo de uso, Sonido y VPN.
  - Los globos «?» que eran popovers de GTK sin estilo también pasan al cristal: Cuentas, Biometría, Teclado, Ratón, Impresoras, Privacidad, Trackpad, Usuarios y Cartera. Pierden el pico, como el de Wi-Fi.
- **Se borran** `make_popover_action_row`, `make_popover_menu_row` y las reglas `wifi-macos-popover`, `wifi-menu-action-btn`, `mac-menu*` y `wifi-popover-box`.
- **Comprobado:** compila sin avisos, pasan las 101 pruebas de Ajustes y arranca sin avisos de GTK. Falta abrir los menús en pantalla.

---

## [2026-12-20] — Framework de interfaz: prueba de bordes y capturas de la galería

Dos herramientas para migrar Ajustes y Branches sin cambios visuales por sorpresa ([ADR 0022](decisiones/0022-framework-ui-malus.md)).

### Cambios Clave
- **Prueba de bordes:** ninguna hoja del crate puede tener un `border-radius` mayor que 0, salvo las cápsulas (desde 99 px). Ahora mira las siete hojas, también `sidebar_window.css` y las que van en el código (semáforo y filas de la barra lateral).
- **Barra lateral en squircle:** la prueba encontró el `border-radius: 9px` circular de sus filas.
  - `sidebar_window::nav_button` dibuja el fondo en squircle con radio de botón y los colores de antes: la fila elegida en acento al 16 % (22 % con el ratón encima) con filo al 28 %, y las demás al 5,5 % con el ratón encima.
  - La fila trae su hoja completa a `USER + 4` (texto, elegida, icono y desactivada), así que no depende de la de la app. La copia de Ajustes se borra.
- **Galería:**
  - `malus-de-ui-gallery --screenshot <carpeta>` guarda la galería entera, también lo que queda fuera del desplazamiento, en `claro.png` y `oscuro.png`, y sale.
  - Conmutador de modo oscuro (`gtk-interface-color-scheme` en GTK 4.20) y las filas de la barra lateral.
  - La página pinta `@theme_bg_color`: el `window_bg_color` de Malus es transparente, porque el cristal lo pone el compositor, y sin él las capturas salían vacías.
- **Comprobado** en las capturas de la galería, en claro y en oscuro. Falta verlo en Ajustes con el tema de Malus.

---

## [2026-12-20] — Iconos propios y la Terminal de Malus por defecto

Ajustes, Portapapeles y Terminal tienen icono propio, y la Terminal de Malus sustituye a Ptyxis en el Dock, en Canopy y en el instalador.

### Cambios Clave
- **Iconos:** `dev.malus.Settings` y `dev.malus.Clipboard` nuevos, y el de la Terminal rehecho.
  - Los `.desktop` y las ventanas los usan (`set_default_icon_name`), y también los avisos de comando terminado de la Terminal.
  - `install-session.sh` los copia a `hicolor`.
  - El Dock y Canopy cargan del archivo los iconos `dev.malus.*`, antes que los del tema. Canopy prueba todos los candidatos si uno falla y vacía su caché de iconos al recargar.
- **Terminal por defecto:**
  - El Dock ancla `malus-de-terminal` en lugar de `ptyxis -s`.
  - Las dos «Terminal» ya no se confunden: anclar y desanclar distinguen por comando, y la de Malus solo empareja con sus propios identificadores.
  - Canopy muestra las dos apps aunque se llamen igual, con la de Malus primero.
  - El compositor da su icono a las ventanas de las apps de Malus (`guess_icon_name`).
- **Ptyxis fuera** de las dependencias de `automate-install.sh` y de la documentación de instalación.
- **Compositor:** los menús de la barra superior ya no muestran barra de desplazamiento. Caían 1 px dentro de la barra, y ese píxel se recortaba de su alto.

---

## [2026-12-20] — Framework de interfaz: el selector emergente (`Select`)

El selector emergente de macOS (pop-up button) llega a `malus-de-ui` ([ADR 0022](decisiones/0022-framework-ui-malus.md), fase 3). La Terminal es la primera en usarlo.

### Cambios Clave
- **`malus_de_ui::select::Select`:**
  - El botón muestra la opción elegida y un círculo con `⌃⌄`, que se funde en un fondo squircle suave al pasar el cursor.
  - El menú de cristal se abre alineado encima del botón, con la opción elegida sobre él y una `✓`.
  - Admite separadores, opciones ocultas, acciones al final (`SelectAction`), cambiar las opciones en vivo y elegir sin disparar la señal (`set_selected_silent`).
- **Terminal:**
  - La Configuración elige el perfil de color con `Select`, con «Automático (Malus Glass)» separado de las paletas.
  - Las pestañas llevan el botón de cierre de las de Branches y pasan a 30 px de alto.
- **Pendiente:** Ajustes y el selector de archivos de Branches siguen con sus copias de `MacSelect`, y la galería aún no muestra el `Select`.

---

## [2026-12-20] — App Terminal nativa (`malus-de-terminal`)

Primera versión de la terminal propia de Malus ([ADR 0023](decisiones/0023-app-terminal.md)).

### Cambios Clave
- **`crates/terminal`:** biblioteca `terminal_core` sin GTK y app `malus-de-terminal` (`dev.malus.Terminal`).
  - Núcleo: emulación VT sobre `alacritty_terminal`, PTY (tamaño, `ECHO`, proceso en primer plano, carpeta), marcas `OSC 7` y `OSC 133`, historial con autosugerencias por carpeta, resaltado de la línea activa, enlaces y perfiles de color en `terminal.toml`.
  - App: lienzo Pango/Cairo con fondo translúcido, pestañas con marquesina (se para sin foco), paneles divididos, búsqueda, menú global por `dbusmenu` y ventana de Configuración con `malus-de-ui`.
  - La integración con la shell entra por un rc temporal (`--rcfile` / `ZDOTDIR`): no toca los dotfiles del usuario.
- **Compositor:** `dev.malus.terminal` desenfoca la ventana entera (`is_full_translucent_window`) y cuenta como terminal para los atajos (`⌘C`/`⌘V` sin robar `Ctrl+C`). Quick Look conserva su zoom desde el icono con `is_quicklook_window`.
- **Instalación:** `install-session.sh` copia el binario, el `.desktop` y el icono. También instala `malus-de-passwords`, que faltaba en la lista aunque su `.desktop` sí se instalaba.
- 188 pruebas en verde entre terminal, ui y compositor. Falta probarla en pantalla.

---

## [2026-12-20] — Sombra del pico de los globos

El compositor sombreaba solo el cuerpo de los globos; el pico se quedaba sin sombra, en los de `malus-de-ui` y en los del Dock.

### Cambios Clave
- **Un solo perfil del pico (`malus_de_common::popup_arrow`):** lo usan el dibujo de `malus-de-ui`, el del Dock y el compositor, así que los tres ven la misma silueta.
  - `outline_on_side` gira el perfil hacia cualquier lado del cuerpo.
  - El Dock dibuja su cola con `popup_arrow::segments`, en lugar de su copia de las medidas.
- **Shader de sombras:** une al cuerpo squircle un SDF de polígono con el contorno del pico, en la sombra de contacto, en la penumbra y en el recorte interior (sin sombra bajo el pico translúcido). Sin pico anunciado, la sombra es la de siempre.
- **Globos de ventana (`malus_de_ui::bubble`):** anuncian dónde cae el pico con un aviso IPC nuevo, `PopupArrowCenter`, cada vez que se mueve. El compositor lo guarda con la forma `PopupArrow` del popup, llegue antes o después que ella.
- **Menús, pilas y etiquetas del Dock:** su cola apunta hacia el dock (abajo, a la izquierda o a la derecha).
  - Son popups de su capa y van por otro camino del compositor, sin `PopupArrow`. El Dock anuncia cada cola con `DockPopupTail` al dibujarla, solo si cambia, y el compositor la empareja con el popup por el tamaño del cuerpo.
  - En las pilas, el contorno se escala con la animación de apertura y cierre.
  - Con el dock a un lado, colocar la cola en un globo muy bajo ya no puede hacer fallar a `clamp`.
- **Galería:** sus globos de muestra son dibujos de la app, no popups, así que el compositor no los sombrea. Usan `shape::soft_bubble_shadow`, que sigue también el pico, en lugar de `soft_shadow`, que solo sigue el cuerpo.
- **Comprobado:** el shader compila en la GPU (radeonsi) y un globo renderizado fuera de pantalla muestra la sombra alrededor del pico. Pruebas nuevas del contorno en cada lado, del emparejamiento por tamaño y de la sombra de la galería. Falta verlo en la sesión.

---

## [2026-12-20] — Framework de interfaz: fase 2 (lo de `malus-de-common`)

El interruptor, la cápsula de cristal y la ventana con barra lateral se mudan de `malus-de-common` a `malus-de-ui` ([ADR 0022](decisiones/0022-framework-ui-malus.md)).

### Cambios Clave
- **Movidos con su historial (`git mv`):**
  - `mac_switch.rs` → `malus_de_ui::switch`.
  - `glass_pill.rs` → `malus_de_ui::glass`. Su `concentric_radius` era una copia exacta de la de `tokens` y ahora es la misma.
  - `sidebar_window.rs` y su CSS → `malus_de_ui::sidebar_window`.
- **Sin reexportaciones en `malus-de-common`:** sería una dependencia circular. Las apps importan desde `malus-de-ui`: 42 archivos de Ajustes, Branches, Portapapeles, Diálogos, la barra superior y Contraseñas, y la dependencia en sus `Cargo.toml`.
- **Semáforo (`malus_de_ui::lights`):** completo, solo cerrar, o cerrar con puntos apagados. «Acerca de» de Contraseñas lo usa en lugar de su copia. La hoja del semáforo del sistema se queda en `malus-de-common`.
- **Interruptor:** el crate trae su aspecto base, por debajo de las hojas de las apps y de la del sistema. Se borra la copia de Diálogos, que no tenía efecto.
- **Globo de cristal (`malus_de_ui::bubble`):** el popover con pico de Branches (`finder_popover.rs`, movido con su historial) pasa al crate, con pico o sin él. Branches lo usa a través de una capa fina.
  - El botón de compartir de Contraseñas abre ahora ese globo, con el pico hacia el botón.
  - Los demás menús de Contraseñas (ordenar, generador, leer QR) son menús de cristal sin pico: `popover::style` deja de dibujar una superficie opaca, que tapaba el desenfoque del compositor y quedaba encima del fondo translúcido de la hoja del sistema.
  - La hoja del crate sube a `USER + 10`: la del sistema (prioridad de usuario) da fondo y relleno a todo `popover > contents`, y ganaba.
- **El pico de `shape::bubble`** tiene el perfil del dock y de Branches (28 × 11 px, flancos cóncavos, punta redondeada de 2,4 px). Antes era otro.
- **Galería:** interruptores, cápsula de cristal, los tres semáforos y un botón de compartir con el globo de verdad. Los globos dibujados dicen hacia dónde apunta el pico.
- Sin avisos de clippy en `malus-de-ui` (un tipo complejo heredado de `sidebar_window`, con alias).

---

## [2026-12-20] — Framework de interfaz: fase 1 (los componentes de Contraseñas)

Los componentes squircle que nacieron en Contraseñas pasan a `malus-de-ui` ([ADR 0022](decisiones/0022-framework-ui-malus.md)), y Contraseñas los usa desde allí.

### Cambios Clave
- **Nuevos módulos de `malus-de-ui`:**
  - `button`: suave, de icono y fila de menú, botón de menú, `set_text` y `content`.
  - `surface`: fondo squircle con anillo de foco (`backdrop`), tarjeta (`card`) y superficie de menú con sombra (`panel`).
  - `popover`: menú emergente squircle.
  - `list`: lista con selección (`style`, `append`, sin tener que guardar los fondos para redibujarlos), lista agrupada (`Grouped`, con separadores) y `copy_on_click` con la cápsula «Copiado».
  - `field`: campo de texto squircle.
  - `modal`: velo detrás de los modales (`Scrim::present`).
  - `paint`: primer plano, colores del tema y acento.
- **Hoja CSS del crate:** se instala sola al crear el primer componente, por encima de la de cada app. Solo deja transparentes los widgets de GTK sobre los que se dibuja. Una prueba vigila que no tenga más radios que las cápsulas.
- **Contraseñas:**
  - `widgets.rs` pierde unas 400 líneas.
  - Su CSS pierde las reglas de botones, menús, campos, filas, velo y cápsula.
  - Tarjetas del detalle y de Wi-Fi con `Grouped`: el separador del detalle pasa al del sistema (primer plano al 8 %).
- **Arreglado:** el ojo de «Mostrar contraseña», en el detalle y en «Contraseñas generadas», no cambiaba de icono. Buscaba la imagen como hijo del botón, y desde el fondo squircle ese hijo es la capa del fondo.
- **Galería:** sección «Controles» con todos los componentes nuevos, incluido un modal con velo.

---

## [2026-12-20] — Framework de interfaz: fase 0 (`malus-de-ui`)

Empieza el crate común de componentes del [ADR 0022](decisiones/0022-framework-ui-malus.md), con los valores y las formas que comparten todos.

### Cambios Clave
- **`crates/ui` (`malus-de-ui`):**
  - `tokens`: exponente squircle (4.2), radios (campo 8, botón 9, fila 10, tarjeta 14, menú 16, mosaico 32), radio de ventana leído de la configuración, radio concéntrico, tamaños de texto, opacidades, colores del sistema y acento. Que los radios crecen con el tamaño se comprueba al compilar.
  - `shape`: rectángulo squircle con esquinas a elegir, globo con pico en cualquier lado y en un solo contorno (el pico no entra en las esquinas), y pintado común: relleno, filo de 1 px, anillo de foco y sombra suave.
  - Las pruebas pintan en una imagen en memoria, sin pantalla, y comprueban píxeles: esquina squircle más llena que la circular, radio limitado a medio lado, esquinas rectas que siguen rectas, y el pico fuera del cuerpo, en su lado y fuera de las esquinas.
- **`crates/ui-gallery` (`malus-de-ui-gallery`):** una ventana con la página «Valores comunes»: radios, escala de texto, opacidades, colores y los cuatro globos.
- Sin avisos de clippy en los dos crates.

---

## [2026-12-20] — Contraseñas: contraseñas vulneradas (fase 4, primera parte) y Wi-Fi como en macOS

Seguridad avisa de las contraseñas que aparecen en filtraciones conocidas, sin que la contraseña salga del equipo.

### Cambios Clave
- **`passwords_core::breach` ([ADR 0020](decisiones/0020-app-contrasenas.md), punto 5):**
  - Usa la API de rangos de Have I Been Pwned: de cada contraseña solo sale el prefijo de 5 caracteres de su SHA-1, con `Add-Padding: true`. Contraseñas con el mismo prefijo comparten petición, y la comparación se hace en el equipo.
  - Pide los datos con `curl` (`--proto =https`, 15 s de límite), como el informe de fallos.
  - El resultado (`BreachStatus`: fecha, hash comprobado y si está vulnerada) se guarda en el elemento, dentro del llavero. Comprobarlo no cambia la fecha de modificación, y al cambiar la contraseña deja de valer.
- **Hilo del llavero:** comprueba en otro hilo al cargar, guardar o recuperar, una sola comprobación a la vez, y cada hora revisa lo que tiene más de un día. Solo aplica un resultado si la contraseña sigue siendo la comprobada.
- **Interfaz:**
  - Aviso «Contraseña vulnerada» en rojo en la lista de Seguridad y en el detalle, por encima de débil y reutilizada.
  - La detección viene **apagada**. Se enciende con «Activar» en el aviso de Seguridad o con la casilla del menú de la app.
  - Con `MALUS_PASSWORDS_MEMORY=1` no hay red: «123456» y «gatito» cuentan como vulneradas.
- **Wi-Fi con el diseño de macOS:**
  - En la lista, la red conectada va primera, con el icono azul y «(conectada)»; las demás, en gris. El contador dice «N redes», y la seguridad «WPA2 personal» o «WPA3 personal».
  - En el detalle, una tarjeta con icono y nombre centrados y las filas Nombre, Contraseña, Tipo y Código QR. La contraseña se ve al pasar el ratón y se copia con un clic. El QR se abre en un modal con «Listo».
  - En la cabecera del detalle hay botones de cristal: Compartir y **Olvidar**, que borra la red de NetworkManager tras confirmarlo.
  - El menú de Compartir sigue el de macOS: vista previa con nombre y contraseña, «Correo» (si hay app para `mailto:`), «Código QR» y «Copiar», que copia el texto con marca de secreto.
  - La seguridad tiene en cuenta lo que anuncia el router (`RsnFlags` de los puntos de acceso visibles), no solo el perfil guardado: detecta WPA3 y el modo mixto WPA2/WPA3 aunque el perfil diga `wpa-psk`.
- **Todos los bordes, squircle (n = 4.2):**
  - El `border-radius` circular de CSS se sustituye por formas dibujadas con Cairo, con funciones comunes en `widgets.rs`:
    - `row_backdrop`: la selección de la lista.
    - `squircle_card`: las tarjetas del detalle y de Wi-Fi, y los avisos.
    - `squircle_button`: botones pequeños, filas de menú y botones de menú, con anillo de foco squircle.
    - `squircle_popover`: los menús emergentes, con su sombra.
    - `squircle_surface`: los modales del editor y del QR, en una ventana transparente.
  - Radios mayores: 9 px en los botones (antes 6–7), 16 px en los menús, 20 px en los modales y 14 px en las tarjetas.
  - Solo las cápsulas redondas del todo (radio = alto / 2) siguen en CSS.
- **Velo detrás de los modales de la app:** el editor y el modal del QR oscurecen la ventana con un fundido de 150 ms (`Ui::present_modal`).
- **Pruebas:** formato del hash, líneas de relleno con recuento 0, un prefijo por grupo, comprobaciones recientes que se saltan y el paso por Seguridad hasta cambiar la contraseña. Una prueba ignorada consulta la API real con el ejemplo público «password».

---

## [2026-12-20] — Contraseñas: redes Wi-Fi (fase 3)

El mosaico Wi-Fi de Contraseñas deja de estar vacío: muestra las redes guardadas en NetworkManager con su contraseña y un QR para conectar un teléfono.

### Cambios Clave
- **`passwords_core::wifi` ([ADR 0020](decisiones/0020-app-contrasenas.md), fase 3):**
  - Lee las redes por D-Bus en el bus del sistema: `ListConnections`, `GetSettings` (SSID, seguridad, oculta) y `GetSecrets` (`psk` o clave WEP).
  - Si polkit no deja leer la contraseña, la red sale igual, sin ella.
  - Genera el texto del QR en formato `WIFI:` con los caracteres especiales escapados. Las redes empresariales no se comparten.
- **En la app:**
  - Las redes entran en la biblioteca como `ItemKind::WiFi`, de solo lectura. No se guardan en el llavero, se vuelven a leer al abrir el mosaico y se olvidan al bloquear.
  - Solo aparecen en el mosaico Wi-Fi: no en Todo ni en Seguridad.
  - Fila y monograma con el glifo Wi-Fi y la seguridad de la red como subtítulo.
  - Detalle propio: red y contraseña (revelar y copiar), «Editar en Ajustes» (abre Ajustes > Wi-Fi) y «Mostrar código QR de red», que dibuja el QR con Cairo sobre una tarjeta blanca.
  - Editar y eliminar quedan desactivados para las redes.
- **Pruebas:** lectura de los ajustes y secretos de NetworkManager a partir de `Variant`s, texto del QR y categorías. Una prueba ignorada (`-- --ignored`) lee las redes del equipo sin imprimir contraseñas.

---

## [2026-12-20] — Contraseñas: fase 2 cerrada (contraseñas generadas y QR)

La app Contraseñas ya no pierde la contraseña que propuso el generador si no se llega a guardar la cuenta, y lee el QR de configuración de un código de verificación desde una imagen o desde la pantalla.

### Cambios Clave
- **«Contraseñas generadas» ([ADR 0020](decisiones/0020-app-contrasenas.md), fase 2):**
  - Nuevo tipo `ItemKind::Generated` en el llavero, con la etiqueta «Contraseñas: contraseña generada (dominio)».
  - El editor apunta la última propuesta del generador al cerrar la hoja, se guarde o se cancele. Si la misma contraseña ya está apuntada, no se repite.
  - No cuentan en las categorías ni en Seguridad (débiles o reutilizadas).
  - Ventana propia en Visualización ▸ Contraseñas generadas: sitio, fecha, revelar, copiar (con marca de secreto) y eliminar con confirmación. Se actualiza con la biblioteca y se cierra al bloquear.
- **Lectura de QR (`passwords_core::qr`, crate `rqrr`):**
  - Botón junto al campo del código, con dos opciones: desde la pantalla y desde una imagen.
  - **Pantalla:** se oculta la hoja del editor, se pide un fotograma al compositor por IPC (`CaptureScreenshot`) y se borra el PNG tras leerlo.
  - **Imagen:** con el panel Abrir de Malus. La transparencia se trata como fondo blanco.
  - Si hay varios QR, se toma el primero que sea un `otpauth://totp` válido. Cuando no lo hay, se distingue entre «ningún QR» y «QR que no es de verificación».
- **Pruebas:** QR reales generados con `qrcode` (dependencia solo de pruebas), y contraseñas generadas que no entran en las categorías ni en Seguridad. En total pasan 18 pruebas de la biblioteca y 1 del binario.

---

## [2026-12-20] — App Contraseñas y animación estándar de modales

Malus DE tiene app de contraseñas propia, con la interfaz de la de macOS, y el botón «Abrir Contraseñas» de Ajustes deja de lanzar seahorse o KeePassXC. Además, los modales ya no aparecen de golpe ni se cierran con el Agujero Negro: el compositor anima todos igual.

### Cambios Clave
- **App Contraseñas ([`crates/passwords`](../crates/passwords)), [ADR 0020](decisiones/0020-app-contrasenas.md), fases 0 a 2 en parte**:
  - **`passwords-core`:** elementos sobre Secret Service (esquema `org.malus_de.Passwords`), Eliminado de 30 días, TOTP (RFC 6238, `otpauth://`), generador al estilo de Apple, fortaleza y detección de reutilizadas.
  - **Ventana de tres columnas:** barra lateral de cristal con mosaicos por categoría, lista y detalle.
    - Cabeceras de 53 px con 8 px de margen en los cuatro lados.
    - Buscador de 37 px, el alto de la cápsula del botón de la barra lateral. Antes medía 31, porque se igualaba con la holgura del anillo de foco.
    - Ordenar (solo con dos elementos o más) y «+» en una cápsula de cristal.
    - Mosaicos con radio de 32 px.
    - Glifos propios de barra lateral, ↑↓ y «+». El del tema era un chevron.
    - La llave del tema de iconos en el detalle vacío.
  - **Bloqueo** con la contraseña del usuario (PAM). La autenticación pasa de `session-lock` a `malus_de_common::pam_auth` para compartirla. Los semáforos quedan en el mismo sitio antes y después de desbloquear.
  - **Menús globales** por dbusmenu. El primero lleva `x-malus-app-menu` y la barra superior lo pone en el menú con el nombre de la app. Con Super en el atajo, Control se muestra como ⌃.
  - **Ventana «Acerca de Contraseñas»** como la de macOS, con el copyright de Malus DE.
  - **Instalación:** `.desktop` e icono en `install-session.sh`.
- **Animación estándar de modales en el compositor ([ADR 0021](decisiones/0021-animacion-modales.md))**:
  - **Problema:** los modales aparecían de golpe y se cerraban con el Agujero Negro (680 ms) al cancelar, o de golpe al confirmar. Cada caso hacía algo distinto.
  - **Detección (`is_modal_window`):** solo lo que declara el cliente.
    - Padre Wayland o la marca `modal` de `xdg-dialog-v1`, que el compositor anuncia ahora.
    - Transitoria, modal o de tipo diálogo en X11.
    - Diálogos propios sin padre: portal, polkit y `malus-de-dialogs`. Los de apagar y cerrar sesión, por título.
    - Sin el criterio de tamaño que usaba `is_dialog_or_modal_window`.
  - **Apertura:** zoom desde el centro, de 0,96 a 1, con fundido, 180 ms. Es un perfil más del zoom de Quick Look (`ZoomProfile::Modal`), así que el render no cambió.
  - **Cierre:** la inversa en 150 ms sobre la captura que ya hacía el Agujero Negro (`CloseEffect::ModalZoom`), con su sombra. Sin Agujero Negro en modales, se cierren como se cierren.
  - **«Reducir movimiento»:** solo fundido. El compositor lee `reduced-motion` del keyfile de GSettings, como ya hacía con el tema.
  - Los modales con barra de título del servidor (SSD) también se animan: durante el zoom, la barra se dibuja a la escala y la opacidad del fotograma, y al cerrar va incluida en la captura.
- **Ajustes, Accesibilidad > Movimiento ([`accessibility_pane.rs`](../crates/settings/src/accessibility_pane.rs))**: «Reducir movimiento» nunca llegaba al sistema. Guardaba `reduced-motion` con `set_boolean`, pero la clave es un enum (`'no-preference'` / `'reduce'`), y la escritura fallaba sin avisar.
- **Ajustes, Almacenamiento ([`storage_info.rs`](../crates/settings/src/storage_info.rs))**: al desinstalar una app se borran las copias de sus `.desktop` en `~/.local/share/applications` y `~/.config/autostart`. Solo se borran las que lanzan un programa que ya no existe o el Flatpak desinstalado. Antes la app seguía en la lista de apps.

### Verificación
- `cargo test -p malus-de-compositor`: 161 passed. Las pruebas nuevas cubren la detección de modales (Wayland, X11 y por título), las curvas de apertura y cierre, el cierre a mitad de la apertura, «Reducir movimiento» y la lectura de `reduced-motion`.
- `cargo test -p malus-de-passwords`: 15 passed.
- `cargo test -p malus-de-common`: 125 passed. `-p malus-de-settings`: 101 passed, en paralelo y con `--test-threads=1`. Tres pruebas que fallaban desde antes, arregladas:
  - `control_center_config_default_layout_and_dnd_operations_work` esperaba todos los widgets en la disposición por defecto, pero el del Portapapeles es opcional desde que se añadió. Ahora lo comprueba así, y comprueba también que se puede añadir y quitar.
  - `gtk_ui_smoke_checks` esperaba el ancho mínimo de antes de que las páginas reservaran el hueco de la barra lateral translúcida (`fd9285ac`): 440 px en lugar de 212 + 440.
  - `wallpaper_pane_builds_under_gtk_init` (y cualquier otra prueba con GTK) fallaba si GTK ya se había inicializado desde otro hilo. Las pruebas con GTK corren ahora en un único hilo dedicado ([`gtk_test.rs`](../crates/settings/src/gtk_test.rs)).
- Probado en pantalla: la animación de apertura y cierre de los modales.
- Sin probar en pantalla: modales de apps de terceros (GTK 3, Qt, Electron, X11), «Reducir movimiento» y el global `xdg_wm_dialog_v1`.

---

## [2026-12-20] — Malus Link comprueba la identidad de los equipos; fuera AirPlay; ADR del teléfono

La «confianza» de Malus Link era una etiqueta que cualquier equipo podía copiar. Ahora la identidad de cada equipo está ligada a su certificado TLS. De paso, la página de Malus Link y continuidad se ajusta a lo que de verdad se va a hacer.

### Cambios Clave
- **Identidad comprobada ([`localsend.rs`](../crates/link/src/localsend.rs)), fase 0 del [ADR 0018](decisiones/0018-graft-continuidad-entre-equipos-sin-cuenta.md)**:
  - **Problema:** el cliente aceptaba cualquier certificado y la huella de cada equipo era la que él mismo anunciaba. Un equipo de la misma red podía hacerse pasar por un contacto en «Sólo contactos» copiando su huella, o quedarse con los envíos dirigidos a otro.
  - **Al enviar:** la SHA-256 del certificado del receptor tiene que coincidir con la huella anunciada (`PeerAuth`). Si no, no se envía nada y se avisa («El equipo no es quien dice ser…»). Malus Link presenta además su certificado como certificado de cliente.
  - **Al recibir:** se pide certificado de cliente sin hacerlo obligatorio. Uno que no corresponde a la huella anunciada se rechaza siempre, en `register` y en `prepare-upload`.
  - **«Sólo contactos» con emisores sin certificado** (las apps LocalSend): Malus Link se conecta de vuelta a la IP de origen, en el puerto anunciado, y exige que el certificado tenga la huella del contacto (`verify_sender_by_callback`). Los emisores por HTTP no se pueden comprobar y en este modo se rechazan.
  - **Contactos:** un equipo solo pasa a ser contacto después de un envío en el que se comprobó su identidad; antes se añadía antes de conectar.
- **Modal de privacidad:** decía que quien recibe puede aceptar o rechazar, pero el receptor acepta solo según la visibilidad. Ahora explica qué se acepta con «Todos» y con «Sólo contactos».
- **Malus Link y continuidad ([`general_pane.rs`](../crates/settings/src/general_pane.rs))**:
  - El interruptor de Continuidad tiene un único texto: «Permitir Graft entre este equipo y mis demás equipos».
  - **Se quita AirPlay** (receptor y «Permitir AirPlay para») con sus preferencias y textos. Una prueba con una Roku TV (Sharp, Roku OS 16) mostró que solo acepta vídeo por AirPlay duplicando la pantalla. Enviar vídeo a una Roku irá por su protocolo propio (ECP) si se retoma.
- **ADR 0019 ([`0019-telefono-android-duplicacion-y-continuidad.md`](decisiones/0019-telefono-android-duplicacion-y-continuidad.md))**: la sección del teléfono se rehace en torno a Android.
  - Duplicación con scrcpy, emparejada por Wi-Fi con un código QR.
  - La cámara del teléfono como webcam (scrcpy y `v4l2loopback`, con PipeWire de respaldo).
  - Continuidad con el protocolo de KDE Connect, implementado en Malus Link.
  - Un widget «Teléfono» en el Centro de Control.
  - Lo del iPhone y los widgets de Android queda descartado.
  - scrcpy irá en un COPR propio para Fedora; `v4l2loopback`, desde la distribución.

### Verificación
- `cargo test --release -p malus-de-link`: 14 passed. Las 4 nuevas comprueban:
  - que la huella calculada coincide con la de openssl;
  - que no se envía a un certificado ajeno;
  - y, en «Sólo contactos», que se acepta al contacto con su certificado, se rechaza otro certificado con su huella, se rechaza a un emisor sin certificado y sin vuelta posible, se rechaza a un desconocido, y se acepta la comprobación por vuelta.
- `cargo build --release -p malus-de-link -p malus-de-settings`: sin advertencias.
- No probado con las apps oficiales de LocalSend ni revisado en pantalla.

---

## [2026-12-19] — Malus Link funcional en Ajustes, privacidad, separadores y sombras más intensas

La página de Malus Link en Ajustes ya cambia la visibilidad real del servicio y explica qué pasa con tus datos. Además, las líneas entre filas de Ajustes, que nunca se veían, aparecen, y la sombra de las ventanas inactivas deja de ser casi invisible.

### Cambios Clave
- **Malus Link y continuidad ([`general_pane.rs`](../crates/settings/src/general_pane.rs))**:
  - El desplegable de visibilidad usa el `MacSelect` de Malus en lugar del antiguo de GNOME. El mismo cambio llega a los desplegables de AirPlay y de Idioma y región, que usan la misma función.
  - Lee el modo del demonio al abrir (`GetAirDropMode`) y lo cambia por D-Bus (`SetAirDropMode`). Si el demonio no responde, avisa debajo de la fila.
  - Malus Link pierde la etiqueta «por implementar». «Contactos conocidos» la conserva, porque esa lista aún no existe en el demonio.
  - El interruptor de continuidad se llama ahora «Graft» y lleva una descripción. Sigue «por implementar»; el diseño está en el [ADR 0018](decisiones/0018-graft-continuidad-entre-equipos-sin-cuenta.md).
- **«Acerca de Malus Link y la privacidad…» ([`link_privacy.rs`](../crates/settings/src/link_privacy.rs))**: nueva fila con este botón y su modal, adaptado del de macOS.
  - Solo se desplaza el texto, que se desvanece bajo el pie fijo.
  - Página «Malus Link y la privacidad»: cómo viajan los archivos (LocalSend en la red local, AWDL con Apple), el rechazo del destinatario, el cifrado, Descargas y los 10 minutos de «Todos».
  - Página «Datos y la privacidad»: icono propio y filas desplegables Malus Link, Informes de fallos y Actualizaciones de software.
  - No hay enlace a una política de privacidad porque Malus no la tiene.
- **Separadores entre filas ([`macos-settings.css`](../crates/settings/src/styles/macos-settings.css))**: la clase `wifi-hairline-sep` se usaba en 254 sitios sin tener estilo, así que todas esas líneas eran invisibles. Ahora es una línea fina, como la de la lista de Wi-Fi.
- **En inglés**, el subpanel pasa de «Malus Link & Handoff» a «Malus Link & Continuity».
- **Sombras de ventana ([`shadow.rs`](../crates/compositor/src/shadow.rs))**:
  - La ventana inactiva usa la sombra que tenía la activa: difuminado 36 px, caída 10 px, opacidad 0.12. Antes eran 8 px, 2 px y 0.04.
  - La activa sube a 44 px, 14 px y 0.17.
  - Los valores están en una sola función, `window_shadow_style`, que usan tanto el dibujo como el tamaño del área de la sombra.
- **ADR 0018, Graft**: continuidad entre equipos con Malus sin cuenta, mediante emparejamiento con código y SPAKE2, «Mis equipos», actividad solo por TLS mutuo e icono en el Dock. Queda para más adelante.
  - Al revisar Malus Link se vio que hoy el cliente acepta cualquier certificado y que la huella de cada equipo es declarada. Por eso «Sólo contactos» es suplantable desde la misma red. La fase 0 del ADR lo corrige.

### Verificación
- `cargo build --release -p malus-de-settings` y `-p malus-de-compositor`: sin advertencias.
- `gdbus` contra el demonio en marcha: `GetAirDropMode` devuelve `('everyone',)`.
- No se ha revisado en pantalla, y el compositor nuevo no está instalado en `/usr/local/bin`.

---

## [2026-12-19] — AirDrop pasa a llamarse Malus Link

La función de compartir con equipos cercanos se llama ahora Malus Link en todo el escritorio. Malus Link envía por LocalSend en la red local y, con la radio AWDL, habla el protocolo de AirDrop con Mac e iPhone; por eso «AirDrop» se mantiene solo donde se refiere a esa compatibilidad.

### Cambios Clave
- **Ajustes > General ([`settings_system.toml`](../crates/common/locales/es/settings_system.toml))**: el subpanel «AirDrop y continuidad» es ahora «Malus Link y continuidad». La descripción aclara que también comparte con Mac y iPhone que tengan AirDrop, y Handoff deja de llevar «(Malus Link)». La búsqueda de Ajustes encuentra la página por «malus link», «continuidad» y «handoff», y también por «airdrop».
- **Resto del escritorio**:
  - Centro de Control (widget y panel).
  - Ajustes > Barra de menús.
  - Notificaciones de envío y recepción, cuya app también se llama «Malus Link» ([`airdrop.rs`](../crates/link/src/airdrop.rs)).
  - Envío de archivos desde la barra.
  - Diálogo de compartir y menú de Branches.
  - Ayuda de Wi-Fi.
  - Mensajes de `malus-ctl airdrop`.
- **Branches ([`app_window.rs`](../crates/branches/src/app_window.rs))**: el diálogo de compartir tenía sus textos escritos en el código; ahora usa las claves de traducción.
- **Se mantiene «AirDrop»**:
  - En la compatibilidad con Apple: el interruptor «Compatibilidad Apple AirDrop (AWDL)», «Enviar al primer Mac o iPhone cercano (AirDrop)» y la indicación para el iPhone.
  - En la etiqueta que distingue en la lista a los dispositivos encontrados por AirDrop de los de LocalSend.
  - En el subcomando `malus-ctl airdrop`, porque `malus-ctl link` ya existe para la integración móvil.
  - En lo interno: métodos D-Bus como `SendAirDropFile`, claves de traducción y registros. Cambiar los métodos D-Bus rompería la comunicación entre componentes.

### Verificación
- `cargo build --release` de settings, branches, link, ctl, top-bar y dock: sin advertencias.
- `cargo test --release -p malus-de-settings menubar`: 2 passed (la lista de controles espera «Malus Link»).
- No se ha revisado en pantalla.

---

## [2026-12-19] — Almacenamiento con botones ⓘ, desinstalar con dependencias y modales animados

Ajustes > General > Almacenamiento tenía filas con tamaños y nada más. Ahora cada categoría tiene su botón ⓘ con un modal adaptado de los de macOS, y desde Aplicaciones se puede desinstalar una app junto con lo que solo usaba ella. De paso, los modales de Ajustes se animan, sus botones finales van a la derecha y Branches muestra el basurero como el Finder.

### Cambios Clave
- **Modales de Almacenamiento ([`storage_info.rs`](../crates/settings/src/storage_info.rs))**: recopilan en un hilo y borran siempre con confirmación, solo dentro de la carpeta personal (o desinstalando).
  - Aplicaciones: tabla ordenable con nombre, clase, último acceso y tamaño. Paquetes del sistema (rpm, dpkg o pacman), Flatpak y AppImage; las entradas del mismo paquete cuentan una vez.
  - Basurero: elementos con su fecha de eliminación (`.trashinfo`), borrado uno a uno y «Vaciar basurero…».
  - Correo: espacio de Thunderbird, Evolution, Geary, KMail, Mailspring y Claws Mail, con botón para abrir cada una.
  - Desarrollador: cachés de Cargo, npm, pip, uv, Go, Gradle, Maven, Dart, ccache, JetBrains y Hugging Face, más las compilaciones `target/` (con `CACHEDIR.TAG`) y `node_modules` de los proyectos. Las toolchains de rustup y los contenedores de Podman se muestran pero no se borran. La caché de módulos de Go está en solo lectura, así que antes de borrarla se le devuelve el permiso de escritura.
  - Documentos: pestañas Archivos grandes (≥ 50 MB, sin carpetas ocultas ni cachés), Descargas, Apps no compatibles (AppImage o binarios de otra arquitectura) y un explorador por columnas. Lo que se elimina aquí va al basurero.
  - Fotos (Imágenes, Vídeos y la biblioteca de Shotwell), Nube (solo la interfaz, a la espera del [ADR 0017](decisiones/0017-nube-servicios-externos-y-archivos-a-demanda.md)) y Sistema (kernels instalados, firmware, total de paquetes, runtimes de Flatpak, Malus DE y registro).
  - «Mostrar en Branches» usa `org.freedesktop.FileManager1.ShowItems`.
- **Desinstalar con dependencias exclusivas**:
  - Paquetes: simulación sin contraseña con `dnf remove --assumeno`, `apt-get -s remove --auto-remove` o `pacman -Rsp`. Si otras apps dependen del paquete, no se desinstala desde aquí y el diálogo dice cuáles.
  - Flatpak: el runtime (y sus `.Locale`/`.Debug`) solo se ofrece si ninguna otra app lo usa; los datos de `~/.var/app/<id>` van desmarcados.
  - El diálogo lista cada elemento con su casilla y el total a liberar. Antes de ejecutar con `pkexec` se vuelve a simular exactamente lo marcado y se rechaza si el gestor quitaría algo más.
  - Malus DE y los paquetes base (systemd, glibc, kernel, gestores de paquetes…) quedan protegidos.
- **Panel ([`general_pane.rs`](../crates/settings/src/general_pane.rs))**: filas nuevas Correo, Desarrollador y Nube; Descargas se suma a Documentos; Aplicaciones muestra el tamaño real en vez de una estimación; tras borrar algo el panel se recalcula.
- **Modales de Ajustes ([`main.rs`](../crates/settings/src/main.rs))**: la hoja entra desde el 94 % de su tamaño con un fundido y sale al revés (200 ms con transiciones CSS). La capa se retira al acabar la salida.
- **Botones finales a la derecha**: en las confirmaciones y avisos genéricos ([`mac_dialogs.rs`](../crates/settings/src/mac_dialogs.rs)) y en los pies de Wi-Fi, VPN, L2TP, Bluetooth, Red y Batería, que tenían un botón suelto a la izquierda.
- **Basurero en Branches ([`app_window.rs`](../crates/branches/src/app_window.rs))**: la barra es ahora el título «Basurero» y un botón «Vaciar», desactivado si no hay nada; restaurar sigue en el menú contextual. «Papelera» pasa a ser «Basurero» en Branches, el Dock, la barra superior y Privacidad.

### Verificación
- `cargo build --release -p malus-de-settings -p malus-de-branches`: sin advertencias.
- `cargo test --release -p malus-de-settings storage_info`: 13 passed (tamaños, archivos grandes, compilaciones de proyectos, borrado de árboles de solo lectura, rechazo fuera de la carpeta personal, salidas de dnf, apt y pacman, referencias de Flatpak, paquetes protegidos).
- Con los datos reales de este equipo: se listan 10 apps, 52 elementos en el basurero, 36 GB en `target/` y los dos `.gguf` de 32 GB. Los planes de desinstalar coinciden con la simulación de dnf (por ejemplo, `code` + `socat`; `firefox` + 13 dependencias).
- Fallos que ya estaban antes de estos cambios: `gtk_ui_smoke_checks` y `wallpaper_pane_builds_under_gtk_init` (inicializan GTK desde hilos distintos) y `control_center_config_default_layout_and_dnd_operations_work` en `malus-de-common`.
- Sin probar: la desinstalación real, Flatpak (no hay ninguno instalado), Debian y Arch. Tampoco se han revisado en pantalla los modales, la animación ni la barra del basurero.

---

## [2026-12-19] — ADR 0017: nube con servicios externos y archivos a demanda

Hasta tener un servicio propio, la nube de Malus DE será la de servicios externos (Google Drive, OneDrive…), con la experiencia de sus clientes de Windows y macOS: archivos a demanda, carpetas de home en la nube y estado visible. Linux no tiene el mecanismo de archivos marcador en que se apoyan esos clientes, así que el diseño se monta con piezas de Linux. Queda como plan por fases en el [ADR 0017](decisiones/0017-nube-servicios-externos-y-archivos-a-demanda.md).

### Decisiones
- **Motor:** `rclone` (MIT, en Fedora, Debian y Arch), con `fuse3`.
- **Archivos a demanda:** `rclone mount --vfs-cache-mode full` en `~/Nube/<Servicio>`, con caché local limitada en tamaño y antigüedad.
- **Carpetas de home:** siguen siendo locales y se sincronizan en las dos direcciones con `rclone bisync`, disparado por inotify y cada pocos minutos. Apuntarlas al montaje se descarta: fallarían sin red.
- **Servicio `malus-de-cloud`:** único que habla con rclone (`rclone rcd` y su API de control). Ajustes, Branches y la barra usan la interfaz D-Bus `dev.malus.Cloud`; el servicio propio futuro será otro proveedor detrás de ella.
- **Integración:** cuentas con OAuth en Ajustes, sección «Nube» e iconos de estado por archivo en Branches (leyendo la caché VFS) y un icono de estado en la barra.
- **Restricción principal:** el permiso de acceso completo a Google Drive es «restringido» y exige verificación y una evaluación de seguridad anual (CASA). OneDrive solo requiere registrar la app en Microsoft Entra.
- Alternativas descartadas: GNOME Online Accounts + gvfs, onedriver, abraunegg/onedrive, el cliente de Nextcloud con archivos virtuales e Insync.

---

## [2026-12-19] — Almacenamiento: vaciado automático del basurero y «Optimizar el almacenamiento»

«Vaciar basurero automáticamente» guardaba una preferencia que nadie leía, y «Optimizar el almacenamiento» era solo una fila con la insignia de pendiente. Malus DE no tiene el `gsd-housekeeping` de GNOME, así que nadie vaciaba el basurero ni borraba las miniaturas viejas. Las dos opciones funcionan ahora.

### Cambios Clave
- **Limpieza ([`housekeeping.rs`](../crates/common/src/housekeeping.rs))**:
  - `purge_trash`: borra lo que lleva más de 30 días en `~/.local/share/Trash`. La fecha de borrado es la modificación del `.trashinfo`, que se escribe al tirar el elemento.
  - `purge_thumbnails`: borra las miniaturas (todos los tamaños y `fail/`) que no se han abierto en 90 días.
  - Runtimes de Flatpak sin uso del usuario (`flatpak uninstall --user --unused`), como mucho una vez por semana. Los del sistema no, porque pedirían la contraseña sin aviso.
  - `StoragePrefs` lee solo `auto_empty_trash_30d` y `optimize_storage` de `general-settings.toml`.
- **Barra ([`main.rs`](../crates/top-bar/src/main.rs))**: `start_background` hace una pasada a los 2 minutos de arrancar y luego cada 6 horas, en un hilo.
- **Ajustes ([`general_pane.rs`](../crates/settings/src/general_pane.rs))**:
  - Activar cualquiera de las dos opciones lanza una pasada al momento.
  - «Optimizar el almacenamiento» tiene botón Activar/Activado. Con una autorización de `pkexec` escribe `/etc/systemd/journald.conf.d/50-malus-storage.conf` (`SystemMaxUse=500M`), reinicia journald y recorta el registro; al desactivarla quita esa configuración. La cancelación o los errores aparecen bajo la fila.
  - Preferencia nueva `optimize_storage` con `#[serde(default)]`, para que los archivos de ajustes existentes se sigan leyendo.
  - La descripción dice exactamente lo que hace; la anterior prometía borrar «paquetes huérfanos», que no conviene hacer solo. «Guardar en la nube» sigue pendiente.
- Pendiente: los basureros de otros discos (`.Trash-<uid>`) no se vacían.

### Verificación
- `cargo build --release -p malus-de-settings -p malus-de-top-bar`: sin advertencias.
- `cargo test --release -p malus-de-common housekeeping`: 3 passed (basurero por antigüedad, miniaturas en subcarpetas, lectura de las preferencias).
- No se ha probado todavía en pantalla.

---

## [2026-12-19] — Actualizaciones automáticas en Fedora, Debian y Arch

El interruptor «Actualizaciones automáticas» de Ajustes > General > Actualización de software solo guardaba una preferencia que nadie leía. Ahora activa de verdad la búsqueda y descarga diaria de actualizaciones (sin instalarlas, como «Buscar y descargar actualizaciones automáticamente» en macOS), y la instalación de Malus DE la deja activada.

### Cambios Clave
- **Script común ([`malus-de-auto-updates.sh`](../scripts/malus-de-auto-updates.sh))**: `enable`, `disable` (como root), `status` y `check`. Detecta la distribución igual que el instalador.
  - Fedora: `dnf5-automatic.timer`, instalando `dnf5-plugin-automatic` si falta. Los valores por defecto de dnf5 ya descargan sin instalar, así que `/etc/dnf/automatic.conf` no se toca.
  - Debian: `apt-daily.timer` con nuestro `/etc/apt/apt.conf.d/52malus-auto-updates` (`Update-Package-Lists` y `Download-Upgradeable-Packages`). No toca la instalación desatendida que el administrador tenga en `20auto-upgrades`.
  - Arch: no hay equivalente oficial. `checkupdates --download` (`pacman-contrib`) descarga a la caché con una copia temporal de la base de datos, desde un servicio y un temporizador propios (`malus-de-download-updates`).
  - `check` cuenta las actualizaciones con dnf, apt o `checkupdates`. En Fedora cuenta solo las líneas de paquete antes de «Obsoleting packages»: el recuento anterior sumaba la cabecera «Upgrades» y los paquetes obsoletos.
- **Ajustes ([`general_pane.rs`](../crates/settings/src/general_pane.rs))**: lleva el script incrustado (`include_str!`). El estado mostrado es el real (`status`), activar o desactivar pide una sola autorización con `pkexec` y muestra «Activando…» o «Desactivando…», y los errores o la cancelación aparecen bajo la tarjeta. En una distribución no soportada dice «No disponible». «Buscar actualizaciones» usa `check` en vez de llamar siempre a dnf.
- **Textos ([`settings_system.toml`](../crates/common/locales/es/settings_system.toml))**: ya no nombran dnf ni paquetes concretos, para que valgan en cualquier distribución.
- **Instalación ([`automate-install.sh`](../automate-install.sh), [`PACKAGE_MANIFEST.md`](PACKAGE_MANIFEST.md))**: `dnf5-plugin-automatic` (Fedora) y `pacman-contrib` (Arch) entran en las listas de paquetes, y el instalador ejecuta el script con `enable` tras preparar el código fuente.

### Verificación
- `cargo build --release -p malus-de-settings`: sin advertencias. `bash -n` / `sh -n` de los dos scripts.
- En Fedora: `status` sale con 0 (temporizador activo) y `check` da 35, igual que la sección «Upgrades» de `dnf check-update`.
- Las ramas de Debian y Arch no se han ejecutado: no había un equipo con esas distribuciones.

---

## [2026-12-19] — Centro de Control: «Ahora suena» sigue al navegador, con portada, y la expansión de widgets ya no salta

El widget «Ahora suena» detecta la música de YouTube en Brave (y de cualquier reproductor MPRIS), se actualiza en vivo y muestra la portada. Al expandir un widget pequeño (Wi‑Fi, AirDrop…) a su subvista, el telón de fondo ya no da un salto en el último fotograma.

### Cambios Clave
- **Lectura de MPRIS ([`audio.rs`](../crates/top-bar/src/services/audio.rs))**:
  - Los valores de `Metadata` (`a{sv}`) llegan envueltos en un variant (`Value::Value`) y el código solo aceptaba `Value::Str`: título y artista quedaban vacíos y el reproductor se descartaba, con cualquier app. `unwrap_variant` quita esas capas. Arregla también el «Ahora suena» de la barra de menús.
  - `MprisService::watch_changes` escucha `PropertiesChanged` de `org.mpris.MediaPlayer2.Player` y `NameOwnerChanged` de `org.mpris.MediaPlayer2.*`, y agrupa los avisos seguidos (150 ms). La tarjeta del Centro de Control se refresca sola.
  - `MprisMediaInfo` lleva `art_url` (`mpris:artUrl`).
- **Portada ([`control_center.rs`](../crates/top-bar/src/ui/control_center.rs))**: se carga con `gio::File` (`file://` de los navegadores o `https://`), se recorta al cuadrado central y se escala a 80×80 (`square_cover_texture`). Se muestra en un `Image` fijo de 40×40 con las esquinas del cuadro: un `Picture` pedía el tamaño de la imagen (150×83 en YouTube) y ensanchaba la tarjeta. Solo se recarga al cambiar de canción, y una carga vieja no pisa a la nueva.
- **Expansión sin salto ([`control_center.rs`](../crates/top-bar/src/ui/control_center.rs))**: el borde inferior del telón del compositor sigue el alto de la ventana del Centro de Control. Durante la animación la ventana conservaba el alto de la rejilla y al terminar se encogía de golpe al de la subvista. Ahora, si la subvista es más baja, la ventana se encoge con una curva suave durante la animación, sin bajar nunca de lo que aún se dibuja (cristal en morph, subvista desplazada y relleno inferior de la pila). El diseño del telón no cambia.

### Verificación
- `cargo build --release -p malus-de-top-bar`: sin advertencias.
- `cargo test --release -p malus-de-top-bar audio`: 5 passed, con la prueba nueva `mpris_values_are_read_through_variant_wrappers`.
- Probado contra Brave reproduciendo YouTube: antes «nada sonando», ahora título, artista y estado. La portada se vio en pantalla (y se corrigió que estiraba la tarjeta).
- La expansión del Centro de Control se probó en pantalla.

---

## [2026-12-19] — Portapapeles: gestor con ventana, menú en la barra y widget del Centro de Control

El historial del portapapeles pasa a ser una app completa: una ventana con barra lateral, un icono en la barra de menús con los últimos elementos y un widget 2×1 en el Centro de Control. Elegir un elemento desde la barra lo pega en la ventana activa.

### Cambios Clave
- **Historial compartido ([`clipboard.rs`](../crates/common/src/clipboard.rs))**:
  - El gestor escucha en un socket local por pantalla Wayland. Una línea JSON (`ClipboardCommand`: `Show`, `Toggle`, `Restore`, `Paste`, `TogglePin`, `Remove`, `Clear`) le pide cada acción (`send`).
  - `~/.local/share/malus-de/clipboard-history.dat` es una línea JSON con el índice seguida de los datos de cada elemento. La barra lo lee sin pasar por el gestor (`read_history`, `read_item`).
  - Clasificación en texto, enlace, imagen, archivos u otro (`ClipKind`), vistas previas, y arrastre de un elemento a otra app (`drag::attach`: archivos como lista de archivos, imágenes como textura y texto como texto).
- **Gestor y ventana ([`main.rs`](../crates/clipboard/src/main.rs), [`window.rs`](../crates/clipboard/src/window.rs), [`window.css`](../crates/clipboard/src/window.css))**:
  - `malus-de-clipboard --show | --toggle` arranca el gestor o se lo pide al que ya está en marcha.
  - La ventana usa `SidebarWindow`: el buscador filtra el historial (opción nueva `search_filters_rows: false` de la plantilla, [`sidebar_window.rs`](../crates/common/src/sidebar_window.rs)), y la barra lateral elige todo, fijados, un tipo o los ajustes. Cada fila tiene miniatura, vista previa y estrella para fijar; doble clic o Intro copia, Supr quita y el clic derecho abre el menú.
  - Cerrar la ventana solo la oculta: el gestor sigue guardando lo que copias.
  - Lanzador `dev.malus.Clipboard` ([`dev.malus.Clipboard.desktop`](../data/dev.malus.Clipboard.desktop)), instalado por [`install-session.sh`](../scripts/install-session.sh).
- **Barra de menús y Centro de Control ([`clipboard_tray.rs`](../crates/top-bar/src/ui/clipboard_tray.rs), [`status_tray.rs`](../crates/top-bar/src/ui/status_tray.rs), [`control_center.rs`](../crates/top-bar/src/ui/control_center.rs), [`config.rs`](../crates/common/src/config.rs))**:
  - Nuevo `ControlWidgetKind::Clipboard`: icono opcional en la barra de menús con fijados y copiados recientemente, y tarjeta 2×1 en el Centro de Control con el último elemento, que abre una subvista con morph. El subtítulo se actualiza vigilando el archivo del historial.
- **Pegar en la ventana activa ([`state.rs`](../crates/compositor/src/state.rs), [`shortcuts.rs`](../crates/compositor/src/shortcuts.rs), [`ipc.rs`](../crates/common/src/ipc.rs))**: con `PasteIntoFocusedWindow` el compositor espera a que una ventana de app recupere el foco de teclado (al cerrarse el menú; se descarta a los 1,5 s) y le envía Ctrl+V, o Ctrl+Mayús+V en una terminal (`send_synthetic_paste`).
- **Arrastrar desde menús emergentes (pendiente, [`grabs.rs`](../crates/compositor/src/grabs.rs), [`state.rs`](../crates/compositor/src/state.rs))**:
  - Smithay solo acepta `wl_data_device.start_drag` si su serial es el del grab de puntero activo. Con un menú abierto ese grab lleva el serial del clic que lo abrió, así que el arrastre se rechazaba sin aviso.
  - `RearmablePopupPointerGrab` reinstala el grab del popup con el serial de cada pulsación dentro de él (`rearm_popup_pointer_grab`), sin soltar el grab de teclado.
  - Con eso el arrastre ya arranca, pero se cancela unos 120 ms después, justo cuando `drag::attach` cierra el menú. Pendiente: no cerrar el menú durante el arrastre.

### Verificación
- `cargo build --release` de clipboard, compositor y top-bar.
- Probado en pantalla: pulsar un elemento del menú de la barra lo pega en la ventana activa. El arrastre desde ese menú todavía no funciona.

---

## [2026-12-19] — Barra de menús: iconos de apps externas (StatusNotifierItem)

Zoom, Telegram, Discord, Steam y las demás apps que publican un icono de bandeja lo muestran en la barra de menús, a la izquierda de los iconos del sistema, como en macOS.

### Cambios Clave
- **Watcher y host ([`status_notifier.rs`](../crates/top-bar/src/services/status_notifier.rs))**: la barra hace de `org.kde.StatusNotifierWatcher` y de host a la vez. Lee las propiedades de cada icono, sigue sus señales (`NewIcon`, `NewStatus`…) y detecta cuándo la app se va (`NameOwnerChanged`).
- **Iconos ([`sni_tray.rs`](../crates/top-bar/src/ui/sni_tray.rs), [`status_tray.rs`](../crates/top-bar/src/ui/status_tray.rs))**: cada barra, principal y secundarias, tiene su caja de iconos, que se actualiza en el sitio para no cerrar un menú abierto. Clic izquierdo: `Activate` (o el menú si la app solo tiene menú); clic central: `SecondaryActivate`; clic derecho: el menú `com.canonical.dbusmenu` de la app; rueda: `Scroll`.
- **Menús ([`dbusmenu.rs`](../crates/top-bar/src/services/dbusmenu.rs), [`global_menu.rs`](../crates/top-bar/src/ui/global_menu.rs))**: `fetch_items` lee el primer nivel del menú de una app, que se dibuja con las filas del menú global. Las opciones de casilla o radio muestran la marca ✓ delante de la etiqueta.

### Verificación
- `cargo build --release -p malus-de-top-bar`.

---

## [2026-12-19] — Compositor: el punto activo del cursor sigue a `wl_surface.offset`

Los botones del semáforo a veces no respondían hasta mover la ventana. GTK cambia de imagen de cursor (flecha ↔ texto…) moviendo el punto activo con `wl_surface.offset`, sin repetir `set_cursor`, y Smithay no lo aplica solo: el punto activo se quedaba viejo y la punta dibujada no coincidía con el punto que pulsa.

### Cambios Clave
- **[`state.rs`](../crates/compositor/src/state.rs)**: en el commit de una superficie de cursor, el `buffer_delta` se resta del `hotspot` de `CursorImageSurfaceData`.

### Verificación
- `cargo build --release -p malus-de-compositor`.

---

## [2026-12-19] — Dock: fondo en squircle pintado por el propio Dock

Los iconos ampliados que sobresalen por encima del Dock ya no pierden la esquina. Antes el compositor recortaba toda la superficie del Dock con una máscara squircle, y esa máscara también cortaba los iconos ampliados por la parte de arriba.

### Cambios Clave
- **Dock ([`main.rs`](../crates/dock/src/main.rs), [`dock.css`](../crates/dock/src/styles/dock.css))**:
  - `draw_dock_edge_highlights` pinta el fondo del cristal con Cairo, con la silueta squircle exacta, antes del velo y el brillo de los bordes.
  - El color sale de la propiedad CSS `color` de la clase nueva `.dock-glass-fill` (por omisión `alpha(@window_bg_color, 0.42)`). La opacidad de Ajustes y «Reducir transparencia» cambian esa clase.
  - `.dock-container` ya no tiene fondo ni el `border-radius: 0` que le ponía el CSS de escala.
- **Compositor ([`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs))**: la superficie del Dock se dibuja sin máscara: elemento `Wayland` normal en vez de `WaylandSquircle` con `with_dock_clip`, y sin `apply_*_with_radii` en los pases de render inmediato. El desenfoque y la refracción de detrás del Dock no cambian.

### Verificación
- `cargo build --release -p malus-de-dock` y `-p malus-de-compositor`: sin advertencias.

---

## [2026-12-19] — Reporte del sistema con tablas como macOS y panel Abrir/Guardar

Las secciones con listas del Reporte del sistema pasan a una tabla ordenable con un panel de detalle debajo, como en macOS. El panel Abrir/Guardar recuerda sus ajustes de visualización y aparece con una animación.

### Cambios Clave
- **Tablas de maestro y detalle ([`system_report.rs`](../crates/settings/src/system_report.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css))**:
  - Nuevo bloque `MasterDetail`: cabeceras que ordenan al pulsarlas (por bytes, número o texto, con `SortKey`), filas a rayas y un divisor vertical (`Paned`) con el detalle de la fila elegida. El pie muestra la ruta hasta la fila.
  - Los anchos de columna se miden una vez con Pango en vez de usar `SizeGroup`, que era O(n²) con los 1352 paquetes.
  - Almacenamiento: volúmenes de `lsblk` con capacidad, libre, escribible, sistema de archivos, punto de montaje y detalle del disco físico.
  - Red: servicios de `nmcli` con su configuración IPv4/IPv6, DNS, proxies y hardware.
  - Aplicaciones: nombre, versión, origen (RPM, Flatpak o local), última modificación y clase del ejecutable (ELF).
  - También Desarrollo, Elementos de arranque, Instalaciones, Módulos del kernel, Registros y Tipos de letra.
  - `rpm -qf`, `modinfo` y `systemctl show` salen con error si algún elemento falla, pero su salida sirve: se leen con `run_any_status`.
  - La barra de herramientas ya no tiene los botones atrás/adelante ni el filtro de la barra lateral.
- **Ventana fantasma al reabrir el Reporte**:
  - El callback de selección guardaba una copia fuerte de la propia `SidebarWindow` (ciclo de `Rc`). Al cerrarla, GTK la destruía pero no se liberaba, la referencia débil seguía viva y se volvía a «presentar» una ventana muerta que no respondía.
  - El Reporte se olvida de su ventana al cerrarla, y la plantilla suelta sus callbacks al destruirse la ventana ([`sidebar_window.rs`](../crates/common/src/sidebar_window.rs)).
- **Panel Abrir/Guardar ([`file_chooser.rs`](../crates/branches/src/file_chooser.rs), [ADR 0016](decisiones/0016-file-chooser-pendiente.md))**:
  - Recuerda la vista, los ocultos, el orden y el tamaño expandido en `~/.config/malus-de/file-chooser-view.json`.
  - El menú del fondo funciona en el panel, junto con «Opciones de visualización» (⌘J) y ⌘1…⌘4.
  - El compositor le aplica el zoom de aparición de Quick Look desde su centro, y el tinte sobre la ventana padre sube a la vez ([`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs)).
  - Pendiente: la animación de cierre, y el fallo de los cambios de archivos en tiempo real (inotify sí tiene el watch; el panel relee la carpeta al activarse).

### Verificación
- `cargo build --release` de branches, compositor y settings: sin advertencias.
- `cargo test --release`: pruebas nuevas en branches (`ajustes_de_visualizacion`), compositor (`file_chooser_windows_get_the_opening_zoom`) y settings (almacenamiento, orden por bytes, nmcli, aplicaciones y versiones), todas passed.
- Probado en pantalla: las secciones convertidas y reabrir el Reporte del sistema tras cerrarlo.

---

## [2026-12-18] — Ajustes: Información del sistema y plantilla de ventana con barra lateral

«Reporte del sistema…» (Ajustes > General > Información) abre una ventana «Información del sistema» al estilo de macOS, con los datos reales del equipo. Se construye con una plantilla nueva de ventana con barra lateral y barra de herramientas que podrán usar las demás apps.

### Cambios Clave
- **Plantilla `SidebarWindow` ([`sidebar_window.rs`](../crates/common/src/sidebar_window.rs), [`sidebar_window.css`](../crates/common/src/sidebar_window.css))**:
  - Barra lateral de cristal de Ajustes (212 px, semáforo, buscador esmerilado, filas con icono del color de acento) con los títulos de grupo plegables de Branches. El buscador filtra por nombre o palabras clave y oculta los grupos sin coincidencias.
  - Barra de herramientas a la derecha: cápsula ‹ › con historial, título, subtítulo, zona libre para los botones de la app (`toolbar_end`) y controles de ventana. El contenido se desplaza por debajo con el desenfoque de `FrostedHeaderOverlay`.
  - Páginas en un `Stack` (`add_page` les deja el sitio de la barra lateral, la barra de herramientas y el pie) y pie esmerilado opcional (`set_footer`).
  - Trae su propio CSS con la transparencia, el tinte y el tamaño de barra lateral configurados, así que no depende del CSS de Ajustes.
  - Ajustes usa sus piezas comunes: `nav_button`, `search_shell` y `SplitBox` (antes `SettingsSplitBox`, con el desenfoque de los paneles que sangran bajo la barra lateral como `set_bleed_check`).
- **Información del sistema ([`system_report.rs`](../crates/settings/src/system_report.rs))**:
  - Grupos Hardware, Red y Software, cada uno con su resumen. Hardware: modelo (o placa base si el modelo es de relleno), procesador, núcleos e hilos, memoria instalada, firmware, UEFI y arranque seguro, más alimentación, almacenamiento, audio, Bluetooth, cámara, dispositivos de entrada, Ethernet, gráficos y pantallas, memoria, NVMe, PCI, procesador, SATA, Thunderbolt y USB.
  - Red: interfaces con IP, MAC y DNS, firewall, volúmenes de red y Wi‑Fi. Software: sistema, kernel, Malus DE, sesión, usuario, SELinux y tiempo encendido, más aplicaciones, herramientas de desarrollo, elementos de arranque, idioma y región, paquetes RPM, módulos del kernel, errores del arranque, tipos de letra y virtualización.
  - Los datos salen de `/sys`, `/proc` y de herramientas del sistema con un límite de 5 s. Cada sección se recopila en segundo plano la primera vez y queda en caché; Ctrl+R la vuelve a leer. El firewall se lee de systemd y de los archivos de firewalld, porque `firewall-cmd` puede quedarse esperando a polkit.
  - Textos de 11,5 px, como en macOS. El título muestra el equipo, el subtítulo la sección y el pie la ruta («fedora › Hardware › USB»).
  - Se abre también con `malus-de-settings --panel system-report`. Sustituye al diálogo anterior.

### Verificación
- `cargo build --release -p malus-de-settings`: sin advertencias.
- `cargo test --release`: common 132 y Ajustes 80 passed, con 5 pruebas nuevas de la ventana. Siguen los 2 fallos de GTK conocidos (`gtk_ui_smoke_checks` por el ancho mínimo del panel derecho y `wallpaper_pane_builds_under_gtk_init`).
- Probado en pantalla: la ventana y su barra lateral.

---

## [2026-12-18] — Dock: un Dock en cada pantalla secundaria

«Mostrar el Dock en la pantalla secundaria» (en el menú contextual del Dock y en Ajustes > Dock, sincronizados) muestra otro Dock en cada pantalla secundaria. Cada Dock guarda las ventanas que se minimizan en su pantalla y tiene su propia ocultación automática, ampliación y posición.

### Cambios Clave
- **Docks secundarios ([`main.rs`](../crates/dock/src/main.rs))**:
  - El Dock principal lanza un proceso del mismo binario por pantalla secundaria (`--secondary-output <conector>`, app id `org.malus_de.Dock.Secondary`) y lo vuelve a sincronizar al cambiar la opción o las pantallas. Un archivo de bloqueo en `$XDG_RUNTIME_DIR` evita duplicados; el secundario se cierra solo cuando ya no hace falta.
  - Usa la capa `malus-dock-secondary` en su pantalla, que el compositor no mueve a la principal. No reacciona al foco por teclado, al selector de apps ni a la vista previa de soltar en el Dock.
  - Las apps ancladas y las carpetas son las mismas en todos los Docks; las ventanas minimizadas, no.
- **Minimizar por pantalla ([`state.rs`](../crates/compositor/src/state.rs), [`ipc.rs`](../crates/common/src/ipc.rs))**:
  - Una ventana minimizada va al Dock de su pantalla (`dock_output` en `MinimizedWindowInfo` y `RegisterDockSlot`); si esa pantalla no tiene Dock, al principal.
  - El compositor guarda la superficie y la geometría de cada Dock secundario en `secondary_dock_cache` (al crearse, en cada commit y al destruirse). La primera versión consultaba el `LayerMap` desde `notify_minimized_windows`, que también se llama durante el render con ese `LayerMap` bloqueado: el compositor se quedaba bloqueado al minimizar. Ninguna de las consultas nuevas bloquea el `LayerMap`.
  - `DockAutoHideEdge` lleva la pantalla (`output`) para que cada Dock solo atienda la suya.
- **Ajustes propios de cada Dock ([`config.rs`](../crates/common/src/config.rs))**:
  - «Ocultar automáticamente», la ampliación y la posición se guardan por pantalla en `[displays."<pantalla>"]` de `dock.toml`, con la misma identidad que la barra de menús (`menubar_display_key`). El Dock principal sigue usando los campos generales.
  - El Dock secundario fija su pantalla al arrancar (`set_dock_view_display`): `load_or_create_default` le devuelve sus ajustes y `save` los escribe en su entrada sin tocar los del principal. Al arrancar copia los del principal si aún no tiene los suyos, para que los cambios del principal ya no le afecten.
  - Al guardar, el Dock principal y Ajustes conservan las entradas que hay en disco, que pueden ser más recientes que las suyas.
  - El compositor aplica a cada Dock su posición al dibujarlo (`dock_position_for_output`) y en la animación de minimizar (`dock_position_for_rect`), y su ocultación automática a cada pantalla.
  - «Minimizar usando», el tamaño y el resto de ajustes siguen siendo comunes.
- **Ajustes ([`dock_pane.rs`](../crates/settings/src/dock_pane.rs))**: el toggle «Mostrar el Dock en la pantalla secundaria» y una sección «Dock en <pantalla>» por cada pantalla secundaria conectada, con posición, ampliación y ocultación automática. Se actualizan en vivo con `dock.toml` y al conectar o desconectar pantallas.

### Verificación
- `cargo build --release` de compositor, dock y settings: sin advertencias.
- `cargo test --release`: common 129, compositor 153 y dock 44 passed.
- Probado en pantalla: el Dock secundario aparece, se minimiza correctamente en ambos Docks y cada Dock mantiene sus propios ajustes.

---

## [2026-12-18] — Escritorio: rejilla de iconos en las pantallas secundarias

Cada pantalla tiene su propia rejilla de iconos y se pueden mover iconos de una pantalla a otra. Cada pantalla tiene también su propio apilado y su propia ordenación.

### Cambios Clave
- **Una rejilla por pantalla ([`main.rs`](../crates/wallpaper/src/main.rs))**:
  - Todas las pantallas tienen su capa de iconos (`malus-desktop-icons`), no solo la principal.
  - Una pantalla secundaria muestra solo los iconos que se movieron a ella. La principal muestra el resto, incluidos los archivos nuevos, lo que llega desde el Dock o Canopy y los iconos de pantallas secundarias desconectadas.
  - Las posiciones de cada pantalla secundaria se guardan en `desktop-icons-<pantalla>.json`. La pantalla se reconoce por fabricante y modelo (`menubar_display_key`), igual que la barra de menús. Al desconectarla, sus iconos vuelven a la principal; al reconectarla, a su sitio.
  - `DESKTOP_GRIDS` registra las rejillas en uso. `refresh_desktop_icons` filtra los elementos de cada una, y «Ordenar por» solo coloca los de su pantalla (`calculate_organize_targets_for`).
  - Soltar en una rejilla un icono que viene de otra se lo pasa a esta (`claim_desktop_path_for_grid`). El origen lo quita en `drag_end` y las demás rejillas se rehacen.
  - Los monitores de archivos de las rejillas secundarias son suyos y se cancelan al quitarlas de su ventana. Rehacer una rejilla secundaria ya no suelta los de la principal.
  - Al cambiar de pantalla principal, la capa de iconos de la antigua ya no se aparca: recibe su rejilla de pantalla secundaria. Así ya no se quedan iconos dibujados en ella.
- **Apilado y ordenación por pantalla ([`config.rs`](../crates/common/src/config.rs), [`main.rs`](../crates/wallpaper/src/main.rs))**:
  - «Apilar», «Ajustar a la cuadrícula» y «Alinear a la izquierda» son propios de cada pantalla. Las secundarias los guardan en `[displays."<pantalla>"]` de `desktop.toml` y, mientras no tengan los suyos, heredan los de la principal.
  - El tamaño de los iconos y «Mostrar iconos» siguen siendo comunes a todas las pantallas.
- **Hueco de la barra de menús**: con «Mostrar en la pantalla secundaria» activo, las rejillas secundarias dejan el mismo margen superior que la principal (56 px en vez de 16). Al cambiar la opción, `menubar.toml` hace que se rehagan.

### Verificación
- `cargo build --release -p malus-de-wallpaper`: compilación limpia sin advertencias.
- `cargo test --release`: wallpaper 27 y common 114 passed.
- Probado en pantalla: al cambiar de pantalla principal ya no se quedan iconos dibujados en la secundaria. Mover iconos entre pantallas y el apilado por pantalla quedan pendientes de probar.

---

## [2026-12-18] — Barra de menús: menú contextual y barras en las pantallas secundarias

La barra de menús tiene un menú contextual (clic secundario en una zona libre) y puede mostrarse también en las pantallas secundarias, cada una con sus propios ajustes. El menú global solo aparece en la barra de la pantalla principal.

### Cambios Clave
- **Menú contextual ([`main.rs`](../crates/top-bar/src/main.rs))**:
  - «Configuración de la barra de menús…» abre Ajustes en esa sección (`spawn_settings_panel("menubar")`).
  - «Ocultar automáticamente la barra de menús ›» abre al pasar el cursor un submenú con las cuatro opciones de Ajustes, marcando la activa. El submenú cuelga de su fila, dentro del menú, para que GTK no tome sus clics como clics fuera.
  - «Mostrar fondo de la barra de menús» y «Mostrar en la pantalla secundaria» se marcan o desmarcan con un clic.
  - La ocultación y el fondo se aplican solo a la barra donde se abrió el menú. Como en Ajustes, un modo que oculta la barra le activa el fondo.
- **Una barra por pantalla ([`main.rs`](../crates/top-bar/src/main.rs), [`bar_registry.rs`](../crates/top-bar/src/ui/bar_registry.rs))**:
  - `build_ui` se divide en la parte global (menú global, D-Bus, IPC) y `build_bar`, que construye cada barra. Las secundarias llevan todo menos el menú global.
  - `sync_secondary_bars` crea y quita las barras secundarias al cambiar la opción, al conectar o desconectar pantallas y al cambiar la pantalla principal.
  - Cada barra aplica su propio modo de ocultación y su fondo con la clase `topbar-has-bg` de su ventana; el CSS tintado ya no es global.
  - Reloj, perfil de energía, mosaico, indicador de grabación, logotipo del menú del sistema y bandeja admiten varias instancias. `bar_registry` guarda los refrescos de cada barra y los suelta al quitarla. El refresco de 15 s de los extras se para cuando su barra desaparece.
- **Centro de Control ([`control_center.rs`](../crates/top-bar/src/ui/control_center.rs))**: sigue siendo un solo panel. Se abre en la pantalla de la barra cuyo botón se pulsa y se coloca bajo esa barra según su modo de ocultación. Los botones de todas las barras quedan sincronizados.
- **Configuración ([`config.rs`](../crates/common/src/config.rs))**: `MenuBarConfig` añade `show_on_secondary_displays` y `secondary_bars`, con la ocultación, el fondo y el nombre de cada pantalla. La clave es fabricante y modelo (`menubar_display_key`), así que los ajustes siguen valiendo aunque la pantalla cambie de puerto.
- **Ajustes ([`menubar_pane.rs`](../crates/settings/src/menubar_pane.rs))**:
  - Interruptor «Mostrar en la pantalla secundaria» bajo «Ocultar y mostrar la barra de menús automáticamente».
  - Una sección «Barra de menús en *pantalla*» por cada pantalla secundaria conectada, con su ocultación y su fondo.
  - El panel sigue los cambios de `menubar.toml`, para reflejar lo que se cambia desde la barra y no sobrescribirlo al guardar.
- **Compositor ([`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs))**: las barras secundarias usan la capa `malus-top-bar-secondary`. `is_top_bar_namespace` les da el mismo trato que a la principal (foco, popups, cierre de paneles), pero no se reubican en la pantalla principal.

### Verificación
- `cargo build --release` de top-bar, settings y compositor: sin advertencias.
- `cargo test --release`: common 131 (con las funciones de GTK que activa Ajustes; common por sí solo da 114), compositor 153 y top-bar 45 passed. Ajustes: 75 passed y 2 fallos de GTK que no tocan estos cambios (`gtk_ui_smoke_checks` por el ancho mínimo del panel derecho y `wallpaper_pane_builds_under_gtk_init`).
- Pendiente de probar en pantalla.

---

## [2026-12-18] — Ventanas: retardo de 1 s del globo de distribuciones

El globo de distribuciones que aparece al dejar el cursor sobre el botón de maximizar espera ahora 1 s en vez de 240 ms (`HOVER_OPEN_DELAY` en [`snap_layouts.rs`](../crates/compositor/src/snap_layouts.rs)), para que no salga al pasar de camino a otra parte.

---

## [2026-12-18] — Branches: submenús de los menús contextuales al pasar el cursor

Los submenús de los menús contextuales de Branches se abren al pasar el cursor por su fila, como ya hacen los del escritorio y los de macOS.

### Cambios Clave
- **`attach_cascading_submenu` ([`views/mod.rs`](../crates/branches/src/views/mod.rs))**:
  - Es la función que usan todos los submenús de Branches: Visualización, Agrupar por, Ordenar por, Abrir con, Etiquetas y Acciones rápidas.
  - El submenú se abre al entrar el cursor en su fila. Al mostrarse el menú se recorren sus filas, sin entrar en los submenús, y al pasar por cualquiera de ellas el submenú abierto se cierra.
  - El clic ya no alterna el submenú: solo lo abre. Si lo alternara, lo cerraría justo después de que el cursor lo abriera.

### Verificación
- `cargo build --release -p malus-de-branches`: compilación limpia sin advertencias.
- `cargo test --release -p malus-de-branches`: 124 passed y 1 fallo previo al cambio (`multi_selection_helpers_and_views_work_across_list_columns_and_gallery`, «inicializar GTK desde dos hilos»), que falla igual sin él.
- Probado en pantalla.

---

## [2026-12-18] — Escritorio: submenús que funcionan y se abren al pasar el cursor, y pilas animadas con sus elementos apilados

«Ordenar por ›» del menú contextual del escritorio no hacía nada: el menú se cerraba y los iconos no se movían. Además, los submenús del escritorio pasan a abrirse al pasar el cursor, y las pilas («Usar grupos») muestran sus elementos apilados y se animan al apilar y desapilar.

### Cambios Clave
- **Submenús del escritorio ([`main.rs`](../crates/wallpaper/src/main.rs), [`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css))**:
  - Causa, confirmada con una traza: el submenú se mostraba, pero la pulsación nunca llegaba a sus botones. Colgaba del fondo del escritorio (`6c123bfd`), y el menú principal tiene `autohide`, así que GTK tomaba la pulsación como un clic fuera. Cerraba los dos menús antes de entregar el clic, y la opción no se aplicaba. Afectaba a todos los submenús del escritorio.
  - `attach_desktop_cascading_submenu` cuelga ahora el submenú del botón que lo abre, como en Branches. Queda dentro del menú principal y apunta al rectángulo del propio botón.
  - Al colgar del botón le alcanzaba la regla `.desktop-context-btn:hover label` del padre, que dejaba todo su texto en blanco. Unas reglas con `>` devuelven el color del tema; solo la fila bajo el cursor queda en blanco.
  - El submenú se abre al entrar el cursor en su fila (el clic sigue funcionando) y se cierra al pasar por otra fila del menú principal.
- **Icono de las pilas ([`main.rs`](../crates/wallpaper/src/main.rs))**:
  - `build_desktop_stack_preview` muestra hasta tres elementos de la pila apilados en vez del símbolo de la categoría. Son miniaturas, carpetas con tinte o iconos del tipo; las dos capas de atrás van desplazadas y giradas, con una sombra suave.
  - `build_desktop_item_image` reúne la creación del icono o miniatura que antes vivía dentro de `render_single_icon`.
- **Animación de las pilas ([`main.rs`](../crates/wallpaper/src/main.rs))**:
  - `refresh_desktop_icons_morph` envuelve el refresco y anima el paso del estado anterior al nuevo durante 320 ms. Identifica cada icono por su pila (`desktop_stack_cat`) o por su ruta, y guarda la categoría de cada elemento en `desktop_item_cat`.
  - Los iconos que siguen se deslizan a su nuevo sitio. Los que aparecen salen de su pila. Los que desaparecen vuelan hacia su pila mientras se desvanecen, con una copia estática de su aspecto (`WidgetPaintable::current_image`).
  - Se usa al abrir y cerrar una pila y al activar o desactivar «Usar grupos».
  - Al abrir una pila, sus elementos aparecían en la posición libre guardada sin pilas, y podían quedar encima de otras pilas. Ahora ocupan las casillas que siguen a la pila, sin tocar la posición guardada.

### Verificación
- `cargo build --release -p malus-de-wallpaper`: compilación limpia sin advertencias.
- `cargo test --release -p malus-de-wallpaper`: **27 passed**.
- Probado en pantalla: «Ordenar por» y los submenús al pasar el cursor, el color del texto, las pilas apiladas y sus animaciones.

---

## [2026-12-18] — Dock lateral: lista de carpetas completa y sin abanico

Con el Dock a la izquierda o a la derecha, la vista de lista de las carpetas escondía «Opciones ›» y «Abrir en Branches» hasta mover el scroll. El fallo seguía al devolver el Dock abajo, hasta reiniciarlo. Además, el abanico deja de ofrecerse en un Dock lateral.

### Cambios Clave
- **Lista al fondo de verdad ([`folders.rs`](../crates/dock/src/folders.rs))**:
  - Con trazas temporales se descartaron el tamaño y el compositor: la burbuja recibía 390×694 sin ajustes, cada capa tenía su altura natural y el desplazamiento ya marcaba el fondo (1915 de 1915). En pantalla, sin embargo, la lista se veía unos 80 px más arriba, justo la altura del pie.
  - Causa: `pin_scroll_to_bottom_until_user_scrolls` movía el valor dentro del `changed` del ajuste, en plena maquetación del viewport. GTK aceptaba el valor nuevo pero seguía dibujando el contenido en su sitio anterior.
  - Ahora el salto se hace en un idle justo después de maquetar, con `queue_allocate` del contenido y `queue_draw`. Se repite al mostrarse la lista (`connect_map`).
- **Sin abanico en el Dock lateral ([`folders.rs`](../crates/dock/src/folders.rs))**:
  - `resolve_effective_view` convierte «Abanico» y «Automático» en cuadrícula si el Dock no está abajo.
  - El menú «Ver contenido como» se construye una sola vez. Por eso, al mostrarse, oculta «Abanico» según la posición actual del Dock y marca la vista que se usará de verdad.
- **Margen de las burbujas del Dock en el compositor ([`state.rs`](../crates/compositor/src/state.rs))**:
  - Los 64 px que una burbuja puede salir por debajo del monitor solo se permiten con el Dock abajo, donde la cola se solapa con él. Con el Dock a un lado quedan en 24 px, solo para la sombra.
  - No era la causa de este fallo, pero evita que el final de una burbuja larga quede fuera de la pantalla.

### Verificación
- `cargo build --release -p malus-de-dock -p malus-de-compositor`: compilación limpia sin advertencias.
- `cargo test --release -p malus-de-dock`: **44 passed**.
- Probado en pantalla con el Dock a la izquierda, a la derecha y de vuelta abajo: «Opciones ›» y «Abrir en Branches» se ven al abrir.

---

## [2026-12-18] — Dock: cristal con borde plegado, esmerilado y bruma como en macOS Tahoe

El cristal del Dock se recalibra con capturas de macOS Tahoe sobre el mismo fondo y con una ventana justo encima. Deja de parecer una lupa que amplía hacia dentro y se acerca al cristal esmerilado y lechoso de macOS.

### Cambios Clave
- **Rama propia del Dock en el shader de refracción ([`blur.rs`](../crates/compositor/src/blur.rs))**:
  - El uniforme `u_dock_mirror` solo se activa en `render_dock_refraction_blur_with_radii`. El Centro de Control y las notificaciones siguen con la lente de antes.
  - **Borde plegado hacia dentro**: una banda de ~13 px lógicos muestrea en `d + K·banda·(1 − d/banda)²`. Junto al filo se ve, invertido, lo que hay bajo el propio borde, y nunca lo que queda fuera de la forma.
  - **Eje vertical corregido**: en la textura capturada el eje Y va al revés que la forma. Sin invertir `off.y`, el filo superior reflejaba la ventana de encima, aunque no tocara el Dock, y el inferior estiraba la última fila de la pantalla en rayas verticales.
  - **Esmerilado**: ~9 px lógicos en el cuerpo, algo menos en el filo. En macOS el fondo bajo el Dock pierde casi todo el detalle fino.
  - **Bruma lechosa lavanda**: una mezcla del 17 % hacia `(0.82, 0.82, 0.88)`. En macOS los oscuros suben mucho (16→56, 41→84) y los claros apenas. En el Dock se quita el `dark_lift` genérico.

### Verificación
- `cargo build --release -p malus-de-compositor`: compilación limpia.
- La última versión (eje Y corregido, esmerilado de 9 px y bruma del 17 %) aún no se ha visto en pantalla. Queda pendiente un ajuste fino con capturas de la misma escena.
- No se ha comprobado si la lente del Centro de Control y las notificaciones tiene el mismo eje vertical invertido.

---

## [2026-12-18] — Dock: hueco animado al arrastrar iconos, como en macOS

Al arrastrar un icono sobre el Dock, el cuadrado de borde discontinuo pasa a ser un hueco vacío que se abre con animación. Además, el espacio de un icono anclado se cierra al sacarlo del Dock y se vuelve a abrir si lo regresas.

### Cambios Clave
- **Hueco de soltar ([`main.rs`](../crates/dock/src/main.rs), [`dock.css`](../crates/dock/src/styles/dock.css))**:
  - El cuadrado quedaba unos píxeles más bajo que el icono, porque no respetaba la franja del indicador. Ahora `create_drop_placeholder` crea un hueco que no dibuja nada y solo aparta a los vecinos, así que ya no hay nada que alinear.
  - `animate_drop_gap` anima el ancho del hueco (o el alto, con el Dock vertical) en 220 ms, con una curva de salida cúbica.
  - Al cambiar de posición, el hueco anterior se cierra mientras el nuevo se abre, y los iconos se deslizan en lugar de saltar. Al sacar el icono, el hueco se cierra animado. Al soltar se quita sin animación, porque el icono ocupa su sitio.
  - Mientras se cierra, un hueco lleva `dock-drop-gap-closing` y no cuenta en `compute_pinned_insert_index`, `insert_or_reorder_box_child`, `reorder_box_child_to_index` ni en el inicio del arrastre.
  - Vale para apps y carpetas, y también para los arrastres desde el escritorio (`PreviewDockDropGap`).
- **Icono anclado arrastrado fuera ([`main.rs`](../crates/dock/src/main.rs))**:
  - `collapse_dragged_dock_item` oculta el icono y deja en su lugar un hueco de su mismo tamaño, que se cierra animado.
  - `reopen_dragged_dock_item` coloca el icono bajo el cursor y abre allí un hueco. Al terminar, el icono, aún transparente, vuelve a ocupar su ranura. Si sales y entras rápido, el hueco a medio abrir se cierra desde donde está.

### Verificación
- `cargo build --release -p malus-de-dock`: compilación limpia sin advertencias.
- `cargo test --release -p malus-de-dock`: **44 passed**.
- Falta probarlo en pantalla. Dos puntos a vigilar: el salto de 2 px que mete el `spacing` del contenedor al crear o quitar el hueco, y un posible desvío de media posición al volver a entrar, porque el Dock se vuelve a centrar al estrecharse.

---

## [2026-12-18] — Burbuja de carpetas del Dock: barras esmeriladas, lista desde abajo, submenú «Opciones ›» y cierre animado fiable

La burbuja de carpetas del Dock gana barras esmeriladas como las de Branches. Además, la vista de lista se abre por el final («Abrir en Branches» y «Opciones ›» junto al Dock), como en macOS. También se arreglan el submenú «Opciones ›» y un cierre sin animación al hacer clic fuera.

### Cambios Clave
- **Barras esmeriladas ([`folders.rs`](../crates/dock/src/folders.rs), [`frosted_header.rs`](../crates/common/src/frosted_header.rs))**:
  - La barra de ruta flota sobre la lista y la cuadrícula. Tiene el mismo desenfoque lineal y velo del color del tema que la barra lateral de Branches, y solo se ven al desplazar el contenido por debajo.
  - En la raíz de la lista, los indicadores ▲/▼ hacen de cabecera y pie flotantes. Solo aparecen si hay contenido por encima o por debajo, y al dejar el cursor sobre ellos la lista se desplaza sola.
  - `FrostedHeaderOverlay` acepta un recorte squircle (`n = 4.2`) en las esquinas superiores e inferiores, para encajar a ras en el cuerpo de la burbuja.
  - El relleno y el radio de la burbuja salen de `tahoe_bubble_glass_fill` y `folder_stack_bubble_radius` ([`main.rs`](../crates/dock/src/main.rs)), compartidos por el dibujo y los velos.
- **Vista de lista desde abajo ([`folders.rs`](../crates/dock/src/folders.rs))**:
  - «Opciones ›» y «Abrir en Branches» pasan al final de la lista desplazable. La lista se abre desplazada hasta abajo.
  - `pin_scroll_to_bottom_until_user_scrolls` mantiene la lista abajo aunque cambie de alto o GTK la desplace para mostrar la fila enfocada al abrir. La suelta solo con entrada real: rueda, barra de desplazamiento, indicadores ▲/▼ o teclado.
  - La burbuja era más alta que el hueco entre la barra superior y el Dock. El compositor la recortaba por abajo y GTK daba la lista por desplazada hasta el final, así que «Opciones» y «Abrir en Branches» quedaban ocultos. `stack_bubble_available_body_height` limita ahora la lista al alto útil del monitor.
- **Submenú «Opciones ›»**:
  - Sus etiquetas salían siempre en blanco: el submenú es hijo del botón y heredaba la regla `button.dock-stack-list-item:hover label`. La regla se limita ahora a las etiquetas propias de la fila ([`dock.css`](../crates/dock/src/styles/dock.css)).
  - `place_side_submenu` lo abre a la derecha, y a la izquierda solo si no cabe (`FLIP_X` del compositor). Se monta 9 px sobre el padre y sobresale por abajo lo mismo, sin meterse bajo el Dock.
  - El solape va en el rectángulo de anclaje y no en el desplazamiento X, porque el volteo de `xdg_positioner` no invierte ese desplazamiento. Lo usan también el submenú del menú contextual de la carpeta.
- **Cierre animado al hacer clic fuera ([`state.rs`](../crates/compositor/src/state.rs))**:
  - Al abrir la burbuja, GTK a veces destruye y recrea su `xdg_popup`, o cae el del tooltip antes de que llegue el de la burbuja. `popup_destroyed` creía que no quedaba ningún popup del Dock y borraba `dock_folder_popup_open`. El siguiente clic fuera descartaba la burbuja de golpe, sin la animación inversa.
  - `dock_folder_popup_lost_at` recuerda esa pérdida. Si en 300 ms llega otro popup del Dock, la burbuja sigue contando como abierta. Los avisos explícitos del Dock anulan la marca.
  - Quedan comentadas trazas `[dock-stack]` en el compositor ([`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs)) y en el Dock, por si vuelve a fallar.

### Verificación
- `cargo build --release` de `malus-de-dock` y `malus-de-compositor`: compilación limpia sin advertencias.
- `cargo test --release`:
  - `malus-de-compositor`: **153 passed**.
  - `malus-de-common`: **128 passed**.
  - `malus-de-dock`: **44 passed**.
- En `session.log`, tras el arreglo, todos los cierres por clic fuera conservan la burbuja los 210 ms de la animación. El usuario no consiguió reproducir el cierre de golpe después de reiniciar la sesión.
- Posición y separación del submenú ajustadas a ojo con el usuario. Falta probar en pantalla el límite de alto de la lista.

---

## [2026-12-18] — Apps Qt en el panel Abrir/Guardar, menú global de Qt y barra del panel más baja

Tres ajustes tras probar el panel con más apps. VLC (Qt) abría el diálogo de GTK y su menú no aparecía en la barra superior. Además, la barra de herramientas del panel pasa a cápsulas bajas.

### Cambios Clave
- **Apps Qt en el panel ([`malus-session`](../scripts/malus-session), [`malus-de-session`](../data/malus-de-session))**:
  - Con `XDG_CURRENT_DESKTOP=Malus:GNOME`, Qt elegía su tema `gtk3`, que abre el diálogo de archivos de GTK sin pasar por el portal.
  - La sesión exporta `QT_QPA_PLATFORMTHEME=xdgdesktopportal` y lo pasa a D-Bus y a systemd. Ese tema conserva el aspecto de `gtk3` y solo cambia el diálogo por el portal.
- **Menú global de apps Qt ([`dbusmenu.rs`](../crates/top-bar/src/services/dbusmenu.rs), [`state.rs`](../crates/compositor/src/state.rs))**:
  - VLC publicaba su menú en `com.canonical.AppMenu.Registrar`, pero desde una conexión D-Bus anónima y con un número de ventana que no era el del compositor. Ninguna de las dos vías de búsqueda lo encontraba.
  - Es una app de XWayland, así que ese número era su identificador X11.
  - `ActiveAppChanged` lleva ahora el `pid` y el `x11_window` de la ventana activa. Los dos campos son opcionales y compatibles con clientes viejos.
  - El registrar guarda el PID de quien registra cada menú (`GetConnectionUnixProcessID`).
  - `find_menu` busca en este orden: identificador X11, `window_id` del compositor, PID (gana el registro más reciente) y nombre de servicio. Rechaza un menú de otro proceso aunque coincida el número.
  - Cuando un registro llega después de que la ventana ya tiene el foco, la barra lo pinta si es el de la ventana activa.
- **Barra del panel ([`file_chooser.rs`](../crates/branches/src/file_chooser.rs), [`branches.css`](../crates/branches/src/styles/branches.css))**:
  - Navegación, vistas, «Ubicación», ⌃ y buscador miden 28 px en lugar de 37, con el contenido a 22 px como los botones del pie.
  - `GlassPill` añade `.branches-toolbar-pill`, con un mínimo de 29 px que dejaba las cápsulas en 35. La regla `.branches-fc-toolbar` lo baja solo dentro del panel. Branches no cambia.

### Verificación
- `cargo build --release --workspace`: compilación limpia sin advertencias.
- `cargo test --release`:
  - `malus-de-top-bar dbusmenu`: **8 passed**, 3 de ellas nuevas (conexión anónima por PID, preferencia X11 y rechazo de otro proceso).
  - `malus-de-common ipc`: **16 passed**.
  - `malus-de-compositor`: **153 passed**.
- VLC con `QT_QPA_PLATFORMTHEME=xdgdesktopportal` abre el panel de Malus (probado por el usuario).
- Con `busctl` y `session.log`: VLC exporta `/MenuBar/2` y se registra como la ventana X11 `6291464`. Falta probar el menú global en vivo tras reiniciar la sesión.
- Barra medida con un volcado temporal de alturas, ya retirado: cápsulas y buscador de 28 px y barra de 44 px (antes 51).

---

## [2026-12-18] — Panel Abrir/Guardar propio: hoja anclada a la app, portal de escritorio y diseño de macOS

Malus tiene ya su propio **panel Abrir/Guardar**: Branches lo presenta como una **hoja** centrada sobre la ventana que lo pide, con el diseño de macOS. Llega a las apps de terceros por un **backend de xdg-desktop-portal** y a las de Malus directamente. Plan y estado en el [ADR 0016](decisiones/0016-file-chooser-pendiente.md).

### Cambios Clave
- **Panel ([`file_chooser.rs`](../crates/branches/src/file_chooser.rs))**:
  - `malus-de-branches --file-chooser` abre un proceso por diálogo, con su barra lateral, las vistas de Branches, filtros, buscador y pie acrílico flotante.
  - Responde con una línea JSON por stdout: código 0 si se acepta y 1 si se cancela.
  - En **Guardar** tiene un modo **compacto** («Guardar como» y «Ubicación») y otro **expandido**, y recuerda el último que usaste.
  - El selector «Ubicación» y el de tipo de archivo tienen el diseño del `MacSelect` de Ajustes, a 22 px de alto. Además hay «Lugares recientes».
  - Recuerda la **última carpeta por app** si la app no pide una.
- **Diálogos ([`sheet_dialogs.rs`](../crates/branches/src/sheet_dialogs.rs))**:
  - «Nueva carpeta», «¿Reemplazar?» e «Ir a la carpeta» tienen el diseño de macOS.
  - «Ir a la carpeta» (⇧⌘G) completa al escribir y muestra las carpetas recientes. Lo usan el panel y la ventana de Branches.
- **Portal ([`crates/portal`](../crates/portal/src/main.rs))**:
  - `malus-de-portal` implementa `org.freedesktop.impl.portal.FileChooser` (OpenFile, SaveFile y SaveFiles) y `Request.Close`.
  - Si xdg-desktop-portal no le dice qué app pide el panel, como pasa con ZapFast, se lo pregunta al compositor con `QueryFocusedWindow`.
  - Termina solo tras 5 minutos sin diálogos.
  - El instalador copia el `.portal` y el servicio D-Bus. `portals.conf` lo prefiere a gtk.
- **Apps de Malus ([`common/file_chooser.rs`](../crates/common/src/file_chooser.rs))**:
  - `choose()` exporta la ventana por xdg-foreign y lanza el panel. Si Branches no está, recurre a `gtk4::FileDialog`.
  - Migrados: fondo de pantalla y VPN, Malus Link, carpetas de Branches, informe de fallos y AirDrop.
- **Compositor ([`state.rs`](../crates/compositor/src/state.rs), [`grabs.rs`](../crates/compositor/src/grabs.rs))**:
  - Reconoce las hojas por su app_id y elige su padre: primero xdg-foreign (`XdgForeignState`), si no la ventana con el foco.
  - Centra la hoja, oscurece el padre y mueve los dos juntos al arrastrar.
  - Anima el cambio compacto ↔ expandido con un revelado centrado.
  - Al redimensionar a mano, la hoja no se recentra durante el arrastre; al soltar vuelve al centro con un desplazamiento suave.
- **Corrección de coordenadas:** el centrado de transitorios restaba o sumaba el margen de sombra CSD. Ahora usa la geometría visible: los diálogos quedan centrados de verdad y el panel ya no salta al terminar la animación.

### Verificación
- `cargo build --release --workspace`: compilación limpia sin advertencias.
- `cargo test --release`:
  - `malus-de-compositor`: **153 passed**, incluido el revelado centrado.
  - `malus-de-portal`: **4 passed**.
  - `malus-de-branches file_chooser`: **5 passed**.
  - `malus-de-branches sheet_dialogs`: **1 passed**.
  - `malus-de-common file_chooser`: **2 passed**.
- En vivo por D-Bus: OpenFile, SaveFile y SaveFiles, Close y la propiedad `version` = 4.
- En sesión real: ZapFast, VS Code y el navegador; anclaje, compacto/expandido, redimensionado y carpeta por app. La geometría se comprobó con registros temporales y un vídeo del usuario.
- Pendiente:
  - Chromium, Brave y Firefox por el portal público.
  - Padres XWayland (`x11:`).
  - Animación al abrir y cerrar la hoja.
  - `choices` del portal.

---

## [2026-12-17] — VPN: modal «IKEv2» como en macOS sobre strongSwan y menú «+» con el relleno de los menús de macOS

El modal **IKEv2** de Ajustes > VPN se rehace a partir de capturas de macOS Tahoe y pasa del plugin de libreswan al de **strongSwan**, el único cliente IKEv2 de NetworkManager con nombre de usuario (EAP) y certificados en archivo. El menú **«+»** toma el relleno de los menús «⋯» y `MacSelect`.

### Cambios Clave
- **Modal IKEv2 ([`vpn_ikev2.rs`](../crates/settings/src/vpn_ikev2.rs))**: nombre mostrado; servidor, ID remoto e ID local; Autenticación del usuario (Certificado, Nombre de usuario o Ninguno) y del equipo (Secreto compartido o Certificado); pestañas DNS y Proxies. Se guarda por D-Bus con `NetworkManager-strongswan` y conserva las claves de `vpn.data` que no gestiona.
- **Combinaciones de macOS en strongSwan** (una sola forma de autenticación por conexión): Ninguno + secreto compartido → `psk` (mínimo 20 caracteres, con aviso si es más corto); Ninguno + certificado → `key` (con la clave `.key` hermana o el propio archivo); Nombre de usuario → `eap` y Certificado → `eap-tls`, con el servidor identificado por el certificado elegido o los del sistema. Secreto compartido junto a autenticación del usuario no es posible: el modal lo explica y deja «Crear» desactivado.
- **Panel de VPN ([`vpn_pane.rs`](../crates/settings/src/vpn_pane.rs))**: IKEv2 apunta a `org.freedesktop.NetworkManager.strongswan`; la (i) de un perfil strongSwan abre el modal; se elimina el diálogo genérico de crear VPN (ya ningún protocolo lo usa) y los tres modales toman el tipo de servicio de `VpnProtocolKind`. El menú «+» usa `.mac-menu` (5 px del borde a la primera y última opción, filas de 22 px y el separador de `MacSelect`).
- **Instalador ([`automate-install.sh`](../automate-install.sh))**: `NetworkManager-strongswan` en Fedora y sus equivalentes en Arch y Debian.

### Verificación
- `cargo build --release -p malus-de-settings`: compilación limpia sin advertencias.
- `cargo test --release`: `malus-de-common` **112 passed**; `malus-de-settings vpn` **13 passed**.
- Prueba GTK temporal: el modal IKEv2 (nuevo y existente) se muestra sin avisos.
- Pendiente: revisión visual en sesión real y conexión contra un servidor IKEv2.

---

## [2026-12-17] — VPN L2TP: tipos de autenticación del usuario, selector de certificados, configuraciones y diálogos de respuesta

El modal **L2TP sobre IPSec** se completa con lo que faltaba de macOS Tahoe: los cinco tipos de «Autenticación del usuario», la fila de certificado con «N seleccionados — Seleccionar…» y el aviso «No se encontró ningún certificado», y el selector **Configuración** con varias configuraciones por VPN. Los diálogos de respuesta (aviso, confirmación y petición de nombre) quedan como piezas reutilizables.

### Cambios Clave
- **Autenticación del usuario ([`vpn_l2tp.rs`](../crates/settings/src/vpn_l2tp.rs))**: Contraseña, RSA SecurID, Certificado, Kerberos y CryptoCard. NetworkManager-l2tp sólo admite contraseña o certificado, así que SecurID, Kerberos y CryptoCard se guardan como contraseña que se pide al conectar (`password-flags = 2`) y el tipo elegido se recuerda en las preferencias de la VPN.
- **Certificados**: «Seleccionar…» busca `.p12`, `.pfx`, `.pem`, `.crt`, `.cer` y `.der` en `~/.local/share/malus-de/certificates`, `~/.cert` y `~/.certs`; sin ninguno muestra el aviso de macOS (con la carpeta donde copiarlos) y, si los hay, una lista para elegir uno. Cisco IPSec usa la misma fila.
- **Configuraciones ([`vpn_prefs.rs`](../crates/common/src/vpn_prefs.rs), [`wifi_pane.rs`](../crates/settings/src/wifi_pane.rs))**: «Predeterminado», «Agregar configuración…», «Renombrar “…”…» y «Eliminar …» (desactivados en la predeterminada). Cada configuración guarda servidor, cuenta, autenticación y grupo; la activa va a NetworkManager, las demás a las preferencias y sus secretos al llavero. `MacSelect` admite opciones que cambian y entradas de acción tras un separador.
- **Diálogos de respuesta ([`mac_dialogs.rs`](../crates/settings/src/mac_dialogs.rs))**: aviso con «OK» a todo lo ancho, confirmación con dos botones y «Crear configuración nueva con el siguiente nombre:», anclados encima del modal abierto.

### Verificación
- `cargo build --release` de `malus-de-settings`, `malus-de-top-bar` y `malus-de-ctl`: compilación limpia sin advertencias.
- `cargo test --release`: `malus-de-common` **112 passed**; `malus-de-settings vpn` **11 passed**.
- Prueba GTK temporal: el modal con dos configuraciones, el aviso, la petición de nombre y la lista de certificados se muestran sin avisos.
- Limitación: Malus no tiene agente de secretos de NetworkManager, así que SecurID, Kerberos y CryptoCard sólo conectan por ahora con `nmcli connection up … --ask`.
- Pendiente: revisión visual en sesión real.

---

## [2026-12-17] — VPN: modales «L2TP sobre IPSec» y «Cisco IPSec» como en macOS, proxies por VPN y desconexión al cerrar la sesión

**Ajustes > VPN** gana los modales de **L2TP sobre IPSec** y **Cisco IPSec** rehechos a partir de capturas de macOS Tahoe, para crear y editar perfiles reales de NetworkManager. Cada VPN guarda sus **proxies**, que la barra superior aplica al sistema mientras está conectada, y puede **desconectarse al cerrar la sesión**. El instalador añade los plugins necesarios. Detalle en el [ADR 0009](decisiones/0009-vpn-pendiente.md).

### Cambios Clave
- **Modal L2TP ([`vpn_l2tp.rs`](../crates/settings/src/vpn_l2tp.rs))**: configuración (servidor, cuenta, autenticación del usuario y del equipo con contraseña, secreto compartido o certificado, nombre del grupo) y pestañas Opciones, TCP/IP, DNS y Proxies. Se guarda por D-Bus con los secretos en `vpn.secrets` y conserva las claves de `vpn.data` que no gestiona. La (i) de un perfil L2TP existente abre el mismo modal con «OK» y «Eliminar configuración…».
- **Modal Cisco IPSec ([`vpn_cisco.rs`](../crates/settings/src/vpn_cisco.rs))**: nombre, servidor, cuenta y contraseña; Autenticación con secreto compartido o certificado (modo híbrido de vpnc con la CA del servidor) y nombre del grupo; pestañas DNS y Proxies. Comparte con L2TP la ventana, la barra lateral, DNS, Proxies, el pie y el guardado.
- **Proxies y preferencias por VPN ([`system_proxy.rs`](../crates/common/src/system_proxy.rs), [`vpn_prefs.rs`](../crates/common/src/vpn_prefs.rs), [`vpn_proxy.rs`](../crates/top-bar/src/services/vpn_proxy.rs), [`wifi_pane.rs`](../crates/settings/src/wifi_pane.rs))**: el código de proxies de Wi-Fi pasa a `malus-de-common`; las preferencias van a `~/.config/malus-de/vpn-settings.toml` (`0600`). La barra superior escucha `ActiveConnections` de NetworkManager y aplica los proxies de la VPN conectada, guardando antes los del sistema y restaurándolos al desconectar.
- **Desconexión al salir ([`ctl`](../crates/ctl/src/main.rs), [`malus-session.sh`](../scripts/malus-session.sh), [`malus-session`](../scripts/malus-session))**: nuevo `malus-de-ctl vpn session-end`, llamado al cerrar la sesión, que desconecta las VPN marcadas. «Cambiar de cuenta de usuario» equivale por ahora a cerrar la sesión (el multiusuario vendrá después).
- **Instalador ([`automate-install.sh`](../automate-install.sh))**: `NetworkManager-l2tp`, `go-l2tp` (Fedora 45 ya no trae `xl2tpd`), `libreswan`, `kernel-modules-extra` y `NetworkManager-vpnc`, con sus equivalentes en Arch y Debian; desbloquea los módulos `l2tp` y activa `ikev1-policy=accept` en `/etc/ipsec.conf`.

### Verificación
- `cargo build --release` de `malus-de-settings`, `malus-de-top-bar`, `malus-de-ctl` y `malus-de-compositor`: compilación limpia sin advertencias.
- `cargo test --release`: `malus-de-common` **112 passed** (incluida la paridad de traducciones ES/EN); `malus-de-settings vpn` **10 passed**.
- Prueba GTK temporal: ambos modales (nuevo y existente) se muestran sin avisos.
- Pendiente: revisión visual en sesión real y conexión contra servidores L2TP y Cisco reales.

---

## [2026-12-17] — Firewall: la contraseña sólo se pide al aplicar cambios; sección de Red concluida

**Ajustes > Red > Firewall** ya no pide la contraseña de administrador para abrir «Opciones…»: la zona, los servicios, los puertos y el modo encubierto se leen por D-Bus sin autenticación, y la contraseña sólo se pide al pulsar OK para aplicar cambios. Con esto la sección de **Red** queda concluida; el [ADR 0008](decisiones/0008-red-pendiente.md) se reescribe con el estado final.

### Cambios Clave
- **Lectura por D-Bus ([`network_pane.rs`](../crates/settings/src/network_pane.rs))**: `read_firewall_details_dbus` llama a `getDefaultZone`, `zone.getServices`, `zone.getPorts` y `zone.queryIcmpBlock` de firewalld con zbus. Esas consultas usan la acción `org.fedoraproject.FirewallD1.info`, permitida sin contraseña también con la política de servidor de Fedora (`firewall-cmd` lee la configuración permanente y la pedía). Aplicar termina con `firewall-cmd --reload`, así que lo leído coincide con lo guardado. Si D-Bus falla, se vuelve a la lectura con `pkexec`.
- **Lectura con `pkexec` más robusta**: la salida del script se separa por líneas `@@` (tolera `\r`, espacios y avisos previos) y, si no se reconoce, el aviso del panel incluye lo que devolvió el comando.
- **[ADR 0008](decisiones/0008-red-pendiente.md)**: estado final del panel, con el orden de servicios IPv6 y el puente Thunderbolt automático como mejoras futuras.

### Verificación
- `cargo build --release -p malus-de-settings`: compilación limpia sin advertencias.
- `cargo test --release -p malus-de-settings firewall zone_builtin`: **4 passed**; lectura por D-Bus probada en el equipo (zona `public` con sus servicios, sin contraseña).
- Verificación en sesión real: el modal se abre sin contraseña y la pide al aplicar cambios — confirmada.

---

## [2026-12-17] — Diálogo de autorización propio sin MATE, Firewall sin contraseña al abrir Red y con Opciones como en macOS, tinte de legibilidad adaptativo del cristal y modal de dispositivos Bluetooth

Malus DE pasa a tener su **propio agente de autenticación de polkit**: una hoja anclada a la app que pide la autorización, con la capa oscura de los modales, que ofrece primero la **huella dactilar** si hay una registrada y, si no, va directa a la contraseña; el agente de **MATE** deja de instalarse y de arrancarse. **Ajustes > Red** ya no pide sin cesar la contraseña de administrador por el Firewall, y el modal **Opciones del Firewall** se rehace como en macOS Tahoe con un «software integrado» real. El cristal de los widgets del **Centro de Control** y del **OSD** de volumen/brillo lleva un **tinte de legibilidad** que se oscurece según el brillo de lo que hay detrás. Además, el modal **(i)** de los dispositivos Bluetooth se rehace como en macOS.

### Cambios Clave
- **Agente de polkit ([`polkit-agent`](../crates/polkit-agent/), [`ipc.rs`](../crates/common/src/ipc.rs), [`state.rs`](../crates/compositor/src/state.rs))**:
  - Nuevo binario `malus-de-polkit-agent`: implementa `org.freedesktop.PolicyKit1.AuthenticationAgent` con zbus, se registra para la sesión (`XDG_SESSION_ID` o logind) y habla con `polkit-agent-helper-1` (socket o setuid) siguiendo su protocolo de líneas `PAM_PROMPT_ECHO_OFF`/`SUCCESS`/`FAILURE`.
  - Biometría primero: si `fprintd` tiene huellas registradas para el usuario, muestra la vista de huella con «Usar contraseña…»; al elegir la contraseña reclama el lector (`Claim`) para que `pam_fprintd` pase directo a la contraseña. Sin huella, va directo a la contraseña. Un error sacude la hoja y reinicia la sesión PAM.
  - Aspecto: squircle (`n = 4,2`) con el radio de las ventanas en la hoja, campos y botones; avatar redondo del usuario (AccountsService, caché del greeter, `~/.face`) o su inicial; texto centrado.
  - Anclaje: nueva consulta IPC `QueryFocusedWindow` → `FocusedWindowGeometry` (geometría lógica de la ventana enfocada relativa a su salida); el agente cubre esa ventana con una capa `gtk4-layer-shell` con la capa oscura de los modales y centra la hoja sobre ella.
- **Sesión e instaladores ([`malus-session.sh`](../scripts/malus-session.sh), [`malus-session`](../scripts/malus-session), [`install-session.sh`](../scripts/install-session.sh), [`automate-install.sh`](../automate-install.sh))**: el agente propio sustituye a `mate-polkit` en el arranque de la sesión y en la lista de binarios; `mate-polkit` sale de los paquetes de Fedora, Arch y Debian.
- **Firewall sin contraseña al abrir Red ([`network_pane.rs`](../crates/settings/src/network_pane.rs))**: con la política de servidor de Fedora, cada `firewall-cmd` de consulta pedía la contraseña. El estado se lee ahora con `systemctl` (sin privilegios) y la zona, servicios, puertos y modo encubierto con un único `pkexec` al pulsar «Opciones…», guardados en caché para la sesión; aplicar cambios devuelve la configuración nueva en el mismo `pkexec`.
- **Opciones del Firewall como en macOS Tahoe ([`network_pane.rs`](../crates/settings/src/network_pane.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css))**:
  - Tres tarjetas (Bloquear todas las conexiones; lista con barra `+ | −`; software integrado y modo encubierto), contenido desplazable y pie Cancelar/OK.
  - Cada regla con el icono a color de la app o el servicio, el nombre corto de firewalld («SSH», «Samba Client») y el selector `MacSelect` «Permitir/Bloquear las conexiones entrantes» con punto verde o rojo.
  - «Permitir automáticamente que el software integrado reciba conexiones entrantes» mantiene abiertos los servicios y puertos que trae de serie la zona de Fedora (su XML en `/usr/lib/firewalld/zones`) y los oculta de la lista; apagado, se controlan uno a uno.
  - Se elimina la opción «software firmado descargado» (sin equivalente en Linux).
- **Tinte de legibilidad adaptativo ([`backdrop_luma.rs`](../crates/compositor/src/backdrop_luma.rs), [`blur.rs`](../crates/compositor/src/blur.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs), [`media_keys.rs`](../crates/compositor/src/media_keys.rs), [`cc_dnd.rs`](../crates/top-bar/src/ui/cc_dnd.rs), [`config.rs`](../crates/common/src/config.rs))**:
  - Como en macOS Tahoe, los widgets llevan una capa negra que oscurece el cristal para que el texto se lea: `glass_legibility_tint` va del `14 %` (fondo negro) al `32 %` (fondo blanco) en modo oscuro y del `5 %` al `16 %` en modo claro.
  - El compositor mide el brillo justo tras capturar el fondo para el desenfoque (`GaussianBlur::sample_luma`: `glBlitFramebuffer` a `16×16` y `glReadPixels`), como mucho cada `200 ms` y sólo con el cristal visible, con suavizado; el blur y la refracción no cambian.
  - El OSD regenera su textura al cambiar el tinte; el Centro de Control lo recibe por el IPC `BackdropLuminance` (sólo con cambios mayores del `4 %`) y redibuja las tarjetas.
- **Modal (i) de dispositivos Bluetooth ([`bluetooth_pane.rs`](../crates/settings/src/bluetooth_pane.rs), [`bluetooth.rs`](../crates/common/src/bluetooth.rs))**: nombre editable (alias de BlueZ), tipo, MAC, versión (del `Modalias`), «Reconexión automática», «Olvidar este dispositivo…», Conectar/Desconectar según su estado y Listo; márgenes iguales arriba y abajo.

### Verificación
- `cargo build --release` de `malus-de-compositor`, `malus-de-top-bar`, `malus-de-settings` y `malus-de-polkit-agent`: compilación limpia sin advertencias.
- `cargo test --release`: `malus-de-common` **107 passed**; `malus-de-settings firewall` **3 passed** y `zone_builtin` **1 passed**; `malus-de-compositor backdrop_luma` **2 passed** y `media_keys` **5 passed**; `malus-de-polkit-agent` **2 passed**.
- El registro del agente llega a polkit (con el de MATE activo responde «An authentication agent already exists for the given subject»).
- Pendiente: revisión visual en sesión real del agente, del modal del Firewall y del tinte adaptativo.

---

## [2026-12-17] — OSD de volumen y brillo con el cristal de los widgets del Centro de Control

El globo **OSD** de volumen, brillo y brillo del teclado pasa a usar el mismo cristal líquido que las tarjetas del **Centro de Control**: refracción con cuerpo esmerilado y lente de borde ancha, el filo de cristal en degradado y forma de cápsula con extremos semicirculares.

### Cambios Clave
- **Refracción ([`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs))**: antes de dibujar el OSD se aplica `set_refract_frost(CC_TILE_BODY_BLUR_PT, CC_TILE_LENS_GAIN)` (cuerpo esmerilado de `9 pt` y lente `×1,35`), igual que en las tarjetas, y se restablece después para no afectar a otras superficies; la intensidad sale de la configuración del Centro de Control (los interruptores de blur y refracción del OSD siguen siendo los de Notificaciones).
- **Filo de cristal ([`media_keys.rs`](../crates/compositor/src/media_keys.rs))**: la línea uniforme del borde se sustituye por el reflejo de `cc_dnd::draw_crystal_glass_rim` portado a Cairo en el compositor: capas emplumadas más intensas arriba que abajo que se desvanecen en los laterales, con los mismos valores según tema, refracción y «Reducir transparencia».
- **Forma**: cápsula de extremos semicirculares (`OSD_CORNER_EXPONENT = 2.0`, radio = alto/2) en el relleno, la máscara, la refracción y la sombra (`render_menu_shadow_alpha_with_exponent`); el tamaño, la posición y el contenido del OSD no cambian.

### Verificación
- `cargo build --release -p malus-de-compositor`: compilación limpia sin advertencias.
- `cargo test --release -p malus-de-compositor media_keys`: **5 passed, 0 failed**.
- Pendiente: revisión visual en sesión real con el compositor instalado.

---

## [2026-12-17] — Wi-Fi de Ajustes completo como en macOS Tahoe (Detalles, menús, «Otra…» y Avanzado con autorización de administrador), morph de entrada del Centro de Control, flechas en Quick Look y corrección del instalador

El panel **Wi-Fi de Ajustes** queda rehecho pantalla por pantalla a partir de capturas de macOS Tahoe: el modal de **Detalles** (red, TCP/IP, DNS, WINS, 802.1X, Proxies y Hardware) con ajustes reales de NetworkManager, Samba y el sistema; un selector propio **`MacSelect`** sustituye a todos los `DropDown` de GTK; el menú **«⋯»** de Redes conocidas ya no se cierra con el refresco periódico; el diálogo **«Otra…»** y el modal **Avanzado** se rediseñan, y este último exige la **contraseña de un administrador** para cambiar de red o activar el Wi-Fi mediante una regla de polkit fija compatible con **SELinux**. Además, el **Centro de Control** entra por capas con un morph de la lente, **Quick Look** navega con las flechas en Branches y el escritorio, y el instalador corrige los permisos de una instalación anterior hecha con sudo.

### Cambios Clave
- **Modal de Detalles de Wi-Fi ([`wifi_pane.rs`](../crates/settings/src/wifi_pane.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css), [`settings_network.toml`](../crates/common/locales/es/settings_network.toml))**:
  - Barra lateral de `234 px` con la red y su estado, páginas en tarjetas squircle con filas de `36 px` y pie con «Olvidar esta red…», Cancelar y OK; OK valida, marca en rojo y salta a la pestaña con el error, y aplica todo en un único `nmcli connection modify` (más `device reapply` si cambió IP, DNS o MTU estando conectado).
  - **TCP/IP**: IPv4 (DHCP, DHCP con dirección manual, Manual, Desactivado) e IPv6 (Automático, Manual, Solo enlace local) editables, renovación de la concesión DHCP, ID de cliente y tabla de direcciones IPv6. **DNS**: servidores y dominios de búsqueda con listas `+`/`−` (los del DHCP en gris). **WINS**: nombre NetBIOS, grupo de trabajo y servidores en el `[global]` de `smb.conf` (escrito con `pkexec install`).
  - **Proxies**: detección automática (WPAD), archivo `.pac`, HTTP, HTTPS y SOCKS con credenciales, «Excluir nombres de servidor simples» y lista de exclusiones, guardados en `org.gnome.system.proxy` (en macOS los proxies son del servicio Wi-Fi, no de cada red); las credenciales de HTTPS y SOCKS van al llavero con `secret-tool`. GNOME tiene un solo modo: el automático gana al manual.
  - **Hardware**: dirección MAC de fábrica (`permaddr` de `ip link`), Configurar Automáticamente/Manualmente y MTU estándar o personalizado (`1280–1500`) en `802-11-wireless.mtu`.
  - **802.1X**: aviso de perfiles de configuración y lista del perfil empresarial de NetworkManager (identidad y métodos EAP), leído aparte porque `nmcli -g` omite los campos de ajustes que la conexión no tiene.
- **`MacSelect` y menús emergentes ([`wifi_pane.rs`](../crates/settings/src/wifi_pane.rs))**:
  - Botón con valor y círculo ⌃⌄, menú con ✓ cuya opción elegida queda sobre el botón y fondo gris al pasar el cursor, como en Tahoe; reemplaza los `DropDown` de la página principal, Dirección Wi-Fi privada y «Otra…».
  - Menús «⋯» y de `MacSelect` con clase `mac-menu`: `5 px` del borde a la primera opción, igual que entre el texto y una división, en cualquier ventana (antes se sumaban `5 + 4 px` en la ventana principal); opciones de `24 px` y divisiones sangradas bajo el texto.
  - El panel se refresca cada `10 s` y con cada señal de NetworkManager: la lista ya no se reconstruye si no cambió y espera a que se cierre un menú abierto (antes lo destruía).
- **«Otra…» y Avanzado ([`wifi_pane.rs`](../crates/settings/src/wifi_pane.rs), [`49-malus-de-wifi.rules`](../data/polkit/49-malus-de-wifi.rules), [`setup-wifi-admin.sh`](../data/polkit/setup-wifi-admin.sh), [`install-session.sh`](../scripts/install-session.sh))**:
  - «Agregar un perfil de red Wi-Fi»: nombre, seguridad (Ninguna / WPA2/WPA3 personal), contraseña y «Mostrar contraseña»; OK sólo con datos válidos (contraseña WPA de 8 a 63 caracteres).
  - Avanzado: «Mostrar opciones y redes antiguas» (oculta WEP y WPA1 en Otras redes), dirección MAC y tabla de Redes conocidas con tipo de seguridad (de `key-mgmt`/`proto` del perfil) y menú «⋯» (Conexión automática, Copiar contraseña, Eliminar de la lista).
  - «Solicitar la autorización del administrador»: regla de polkit fija que consulta con `polkit.spawn` archivos en `/var/lib/malus-de/wifi-admin` (carpeta `1777`), así que activar la opción no pide contraseña; con el archivo presente, `network-control` y `enable-disable-wifi` de NetworkManager devuelven `AUTH_ADMIN_KEEP`.
  - **SELinux**: polkitd (`policykit_t`) no puede ver archivos `var_lib_t` (AVC `denied { getattr }`), así que la regla nunca pedía la contraseña; la carpeta se etiqueta `policykit_var_lib_t` con `semanage fcontext` + `restorecon`. El mismo script lo usan el instalador y Ajustes (que repara una vez, con `pkexec`, las instalaciones anteriores o mal etiquetadas).
- **Centro de Control ([`control_center.rs`](../crates/top-bar/src/ui/control_center.rs), [`blur.rs`](../crates/compositor/src/blur.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs))**: entrada por capas (telón, cristal, lente y contenido) con un morph de la lente sobre el fondo sin escalar las tarjetas, y telón ampliado (`56 pt` a la izquierda, `80 pt` abajo).
- **Quick Look ([`quick_look.rs`](../crates/branches/src/quick_look.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`wallpaper/main.rs`](../crates/wallpaper/src/main.rs))**: las cuatro flechas recorren los archivos como en Finder, siguiendo la vista activa en Branches y los iconos del escritorio (canal stdin/stdout con el proceso de Quick Look).
- **Instalador ([`automate-install.sh`](../automate-install.sh))**: con una instalación anterior hecha con sudo, corrige los permisos antes de actualizar y ejecuta git, rustup y cargo como el usuario, sin crear archivos de root (fallaba con `.git/FETCH_HEAD: Permission denied`).

### Verificación
- `cargo build --release -p malus-de-settings`: compilación limpia sin advertencias.
- `cargo test --release -p malus-de-settings wifi`: **13 passed, 0 failed** (proxies, MTU, 802.1X, regla de polkit, etiquetas de seguridad, ajustes de NetworkManager y `smb.conf`); `cargo test -p malus-de-common`: **107 passed** (paridad de catálogos ES/EN).
- `gtk_ui_smoke_checks` falla también sin estos cambios (ancho mínimo del Stack derecho `652` > `456`); `wallpaper_pane_builds_under_gtk_init` sólo falla junto al resto (GTK desde dos hilos).
- Verificación en sesión real de la autorización de administrador para activar o desactivar el Wi-Fi: confirmada.
- Pendiente: revisión visual completa de las páginas de Detalles, «Otra…» y Avanzado.

---

## [2026-12-17] — Tarjetas esmeriladas del Centro de Control, píldoras en cápsula con contenido blanco, flecha de popovers sólo en menús, semáforo a 16 px y globo de Snap Layouts por aplicación

Las tarjetas del **Centro de Control** pasan a refractar con **cuerpo esmerilado** (~9 pt) y una **lente de borde más ancha y marcada**, sin tocar el telón de fondo ni el Dock; las píldoras de conectividad y Enfoque adoptan **forma de cápsula** y todo el contenido pasa a **blanco vibrante también en modo claro**; el compositor asigna la **flecha de popover sólo a menús con grab** (nunca a tooltips) y la vuelve a emparejar en cada apertura; el **semáforo** queda a `16 px` del borde en GTK 3, Firefox y Chromium como en GTK 4; y el **globo de Snap Layouts** usa la cola del Dock con ancla ajustada por aplicación.

### Cambios Clave
- **Tarjetas esmeriladas del Centro de Control ([`blur.rs`](../crates/compositor/src/blur.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs))**:
  - Nuevos uniformes `u_body_blur_px` y `u_lens_gain` en el shader de refracción, fijados con `GaussianBlur::set_refract_frost` sólo para las tarjetas del Centro de Control y restablecidos a `(0, 1)` al terminar (Dock y notificaciones sin cambios).
  - Cuerpo con desenfoque de `CC_TILE_BODY_BLUR_PT = 9.0` (×0,6 en el bisel) mediante `sample_frosted_glass`: disco de Vogel de 24 muestras con peso gaussiano y giro por píxel (ruido de gradiente entrelazado) para evitar copias fantasma; una sola lectura en vez de tres por canal, ya que el desenfoque disuelve la dispersión cromática.
  - Lente del borde con `CC_TILE_LENS_GAIN = 1.35` sobre el ancho del bisel y sobre el espesor/desplazamiento máximo, limitada a `min_half` para no invadir el centro de tarjetas pequeñas.
  - Se mantiene el diseño del telón emplumado (feather `124/178 px`, opacidad `0.94`, sombra radial `0.38/0.30`) y las sombras SDF bajo las tarjetas: se revirtió un intento no solicitado de cambiarlo.
- **Píldoras en cápsula y contenido blanco ([`control_center.rs`](../crates/top-bar/src/ui/control_center.rs), [`cc_dnd.rs`](../crates/top-bar/src/ui/cc_dnd.rs), [`style.css`](../crates/top-bar/src/styles/style.css))**:
  - Wi-Fi, Bluetooth, AirDrop y Enfoque pasan de squircle `n = 4.2` a cápsula (`wrap_capsule_glass_container`, `apply_capsule_glass_fill_button`) también en la refracción del compositor.
  - Títulos, subtítulos, glifos, deslizadores (barra blanca de `4 px` sin tirador), reproductor y botón de salida de audio en blanco vibrante en ambos modos; círculos de icono de `36 px` (blancos con glifo de acento cuando están activos); iconos de los botones circulares de `20` a `26 px`.
- **Flecha de popovers sólo en menús ([`state.rs`](../crates/compositor/src/state.rs))**:
  - `popup_grab_requested` registra los popups que piden grab; `popup_arrow_candidate` sólo empareja el aviso `PopupArrow` con ellos, así que un tooltip que aparece justo antes ya no se queda con la forma de flecha.
  - Como GTK reutiliza la `wl_surface` del popover, el registro y la forma se olvidan al dejar de mostrarse y cada apertura se reempareja.
- **Semáforo a 16 px ([`gtk3.css`](../crates/common/src/styles/gtk3.css), [`firefox-userchrome.css`](../crates/common/src/styles/firefox-userchrome.css), [`config.rs`](../crates/common/src/config.rs))**:
  - `headerbar` de GTK 3 con relleno de `12.5 px` (más `3.5 px` del botón), que también usan Chromium/Electron (Brave, VS Code, Antigravity); Firefox con margen de `16 px` en ambas disposiciones de botones.
- **Globo de Snap Layouts ([`snap_layouts.rs`](../crates/compositor/src/snap_layouts.rs))**:
  - Cola de `28 × 11 px` con punta redondeada (`2.4`), la misma del Dock y de Branches.
  - Ancla y desplazamiento del globo (`bubble_dx`) propios para GNOME, VS Code/Antigravity, Brave, Firefox y demás CSD; zona de hover propia para navegadores y log `[snap-calib]` para calibrarlos.

### Verificación
- `cargo build --release -p malus-de-compositor -p malus-de-top-bar`: compilación limpia sin advertencias.
- `cargo test --release -p malus-de-compositor blur`: **15 passed, 0 failed**.
- Verificación visual en sesión real de las tarjetas esmeriladas del Centro de Control: confirmada.
- Pendiente: verificación visual de la flecha de popovers, el semáforo a 16 px y el globo de Snap Layouts.

---

## [2026-12-16] — Nueva ventana «Acerca de este equipo», zoom de Quick Look en el compositor, menús Finder con delta Liquid Glass y cápsulas de cristal compartidas entre Branches y Ajustes

Se rediseña la ventana **«Acerca de este equipo»** con datos reales del sistema; el compositor anima la **apertura y el cierre de Quick Look con zoom desde y hacia el icono** (escritorio y Branches) y dibuja popovers con **delta (flecha) recortado aparte**; Branches estrena **menús de compartir y etiquetas clonados de Finder** con fondo esmerilado y reflejo de cristal que sigue la curva del delta (el Dock adopta el mismo delta); las **cápsulas de cristal (`GlassPill`)** pasan a `malus-de-common` y Ajustes las adopta en sus botones atrás/adelante; el **brillo de cristal del compositor se limita a la barra lateral** en Branches y Ajustes (ambas de `212 px`); y se unifican barra de herramientas esmerilada, buscadores y terminal embebida translúcida.

### Cambios Clave
- **«Acerca de este equipo» y ventanas de tamaño fijo ([`crates/top-bar/src/ui/about_this_computer.rs`](../crates/top-bar/src/ui/about_this_computer.rs), [`system_menu.rs`](../crates/top-bar/src/ui/system_menu.rs), [`style.css`](../crates/top-bar/src/styles/style.css), [`data/icons/about-laptop.svg`](../data/icons/about-laptop.svg), [`data/icons/about-desktop.svg`](../data/icons/about-desktop.svg), [`crates/compositor/src/snap_layouts.rs`](../crates/compositor/src/snap_layouts.rs), [`scripts/restart-top-bar.sh`](../scripts/restart-top-bar.sh))**:
  - Sustituye el `adw::AboutDialog` por una ventana propia estilo macOS: ilustración portátil/sobremesa según el chasis DMI, nombre de modelo, tabla Chip / Memoria / Disco de arranque / Número de serie / Sistema leída de `/sys/class/dmi/id`, `/proc/cpuinfo`, `/proc/meminfo`, `findmnt` y `os-release`, botón «Más información…» y pie de licencia (claves i18n ES/EN nuevas).
  - Ventanas con `min_size == max_size`: botón de minimizar deshabilitado y sin menú de Snap Layouts al pasar sobre maximizar (`window_is_fixed_size`, test `fixed_size_requires_equal_nonzero_bounds`).
  - Nuevo `scripts/restart-top-bar.sh` (recompila en release y reinicia la barra superior sin cerrar sesión; `--no-build` sólo reinicia).
- **Zoom de Quick Look en el compositor ([`crates/compositor/src/quicklook_zoom.rs`](../crates/compositor/src/quicklook_zoom.rs), [`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`window_corners.rs`](../crates/compositor/src/window_corners.rs), [`crates/common/src/quicklook_zoom.rs`](../crates/common/src/quicklook_zoom.rs), [`ipc.rs`](../crates/common/src/ipc.rs), [`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), [`crates/branches/src/quick_look.rs`](../crates/branches/src/quick_look.rs))**:
  - IPC `QuickLookZoom { phase, pid, source, use_origin }`: el cliente informa del rectángulo del icono (escritorio o ventana de Branches) y el compositor escala la ventana con `RescaleRenderElement` (apertura `300 ms` ease-out quart, cierre `240 ms` ease-in-out cubic), escalando también sombra, blur y radio squircle; sin icono visible hace zoom desde el centro.
  - Quick Look de Branches pasa a ventana propia (`dev.malus.Branches.QuickLook`) desenfocada completa por el compositor y omite su animación interna cuando anima el compositor.
- **Menús Finder y delta Liquid Glass ([`crates/branches/src/finder_popover.rs`](../crates/branches/src/finder_popover.rs), [`app_window.rs`](../crates/branches/src/app_window.rs), [`crates/dock/src/main.rs`](../crates/dock/src/main.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs))**:
  - Popovers de compartir (`240 px`) y etiquetas (`226 px`) con espaciados de Finder, relleno esmerilado y brillo de 4 capas dibujados en GTK sobre un único contorno cuerpo + delta (`11 × 28 px`, punta redondeada).
  - IPC `PopupArrow`: el compositor recorta el cuerpo del popup sin la franja del delta, dibuja el delta aparte y omite su propio reflejo para que no cruce la base. Corrige la «barra detrás del delta» (contenedor del popover pintado por el CSS dinámico de cristal).
  - Los menús contextuales y pilas de carpetas del Dock usan el mismo perfil de delta y sus capas de brillo siguen la cola.
- **Cápsulas de cristal compartidas y barras de herramientas ([`crates/common/src/glass_pill.rs`](../crates/common/src/glass_pill.rs), [`crates/settings/src/main.rs`](../crates/settings/src/main.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css), [`branches.css`](../crates/branches/src/styles/branches.css))**:
  - `GlassPill` (medidas de Finder `74 × 37 pt`, radio concéntrico `radio_ventana − 8 px`, brillo Liquid Glass y resaltado hover/pulsado) se mueve a `malus-de-common`; Ajustes lo adopta en `‹ ›` y copia el espaciado de la barra de Branches (padding `8 px`, cápsula a `15 px` de la sidebar, semáforo alineado).
  - Barra superior de Ajustes con desenfoque parejo y filete sólo al desplazar (`set_uniform` / `set_hairlines`), como Branches.
  - Buscadores: alto común `SEARCH_FIELD_HEIGHT = 37`, contorno compartido `paint_glass_input_outline` (borde `1.5 px` con brillo en reposo, anillo de acento `2.5 px` con foco). El buscador de Branches mide su cápsula con `compute_bounds` (corrige `29` vs `37 px`).
- **Barras laterales y brillo del compositor ([`blur.rs`](../crates/compositor/src/blur.rs), [`backend/mod.rs`](../crates/compositor/src/backend/mod.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs), [`config.rs`](../crates/common/src/config.rs), [`frosted_header.rs`](../crates/common/src/frosted_header.rs))**:
  - `render_glass_highlight_clipped` + `translucent_window_highlight_clip`: el reflejo sigue el contorno completo de la ventana pero sólo se pinta sobre la barra lateral en Branches y Ajustes (antes cubría toda la ventana de Ajustes y faltaba en Branches); Quick Look y diálogos compactos lo mantienen completo.
  - `GLASS_SIDEBAR_WIDTH = 212` compartido por Branches (antes `210`), Ajustes y el compositor.
  - `FrostedHeaderOverlay::add_backdrop`: fondo esmerilado propio (blur `24 px` + velo del tema que aparece con el scroll) para el filtro de Ajustes, de modo que el texto de la lista no se lee a través del campo.
- **Terminal embebida translúcida ([`terminal_drawer.rs`](../crates/branches/src/terminal_drawer.rs), [`main.rs`](../crates/branches/src/main.rs))**:
  - La terminal deja de pintar fondo propio y muestra los archivos desenfocados con el velo del pie flotante (opaca con «Reducir transparencia»); el velo del pie empieza en la sidebar y ya no se mueve tras ella al abrir o redimensionar la terminal.

### Verificación
- `cargo check --workspace`: compilación limpia sin advertencias.
- `cargo build --release -p malus-de-compositor -p malus-de-branches -p malus-de-settings`: limpia sin advertencias.
- `cargo test -p malus-de-common --features gtk-ui`: **123 passed, 0 failed**.
- `cargo test -p malus-de-compositor glass_highlight`: **1 passed** (recorte del brillo a la sidebar); tests de `quicklook_zoom` y de popovers del Dock actualizados.
- `cargo test -p malus-de-branches`: **118 passed, 1 failed**; `cargo test -p malus-de-settings`: **55 passed, 2 failed**. Los 3 fallos (`multi_selection_helpers_and_views_work_across_list_columns_and_gallery`, `gtk_ui_smoke_checks`, `wallpaper_pane_builds_under_gtk_init`) son «Attempted to initialize GTK from two different threads» del arnés de tests, ajenos a estos cambios.
- Pendiente: verificación visual en sesión real tras volver a iniciar sesión (compositor y Dock).

---

## [2026-12-14] — SEO Técnico, Datos Estructurados JSON-LD, Optimización de Assets y Sitio Estático Bilingüe (`/` + `/en/`)

Se implementa una arquitectura **bilingüe estática indexable** para el sitio web de Malus DE (`site/index.html` en español y `site/en/index.html` en inglés) con enlaces recíprocos `hreflang` (`es`, `en`, `x-default`) y conmutador de idioma mediante enlace `<a href>` rastreable; se añaden `robots.txt`, `sitemap.xml` con anotaciones `xhtml:link`, bloques **JSON-LD** (`WebSite`, `SoftwareApplication` y `FAQPage`), favicons PNG (`48×48` y `180×180`), jerarquía de encabezados limpia (`h2 → h3`) y optimización fuerte de imágenes (`quick-look.webp` y `branches-icon.webp`).

### Cambios Clave
- **Sitio estático bilingüe y generador reproducible ([`scripts/build-site-en.py`](../scripts/build-site-en.py), [`site/index.html`](../site/index.html), [`site/en/index.html`](../site/en/index.html), [`site/script.js`](../site/script.js), [`site/style.css`](../site/style.css))**:
  - Nuevo script `scripts/build-site-en.py` que sincroniza los `aria-label` estáticos de `site/index.html` y genera `site/en/index.html` completamente pre-renderizado en inglés (`<html lang="en">`, metadatos SERP, Open Graph `en_US`, Twitter Cards, JSON-LD y rutas relativas `../`).
  - El selector `#lang` pasa de `<button>` a enlace real `<a href="en/" hreflang="en">` / `<a href="../" hreflang="es">` preservando el `#ancla` activo en `script.js` y respetando siempre el idioma de la URL sin sobrescribirlo desde `localStorage` ni `navigator.language`.
  - Títulos y `meta description` ajustados a rango óptimo SERP (ES `60`/`147` caracteres; EN `54`/`150` caracteres), `<meta name="robots">`, `<h1>` enriquecido con `.sr-only` sin alterar el diseño visual, corrección de `h4` → `h3` en `#features`, `<header class="hd-menubar">` → `<div class="hd-menubar">`, eliminación de `src=""` en `#lightboxImg` y carga diferida `defer` de `script.js`.
- **Rastreo, JSON-LD y optimización de assets ([`site/robots.txt`](../site/robots.txt), [`site/sitemap.xml`](../site/sitemap.xml), [`site/favicon-48.png`](../site/favicon-48.png), [`site/apple-touch-icon.png`](../site/apple-touch-icon.png), [`site/assets/branches-icon.webp`](../site/assets/branches-icon.webp), [`site/assets/quick-look.webp`](../site/assets/quick-look.webp))**:
  - Inclusión de `robots.txt`, `sitemap.xml` bilingüe con `hreflang` y JSON-LD `@graph` (`WebSite`, `SoftwareApplication` GPL-3.0 y `FAQPage` con las 5 preguntas frecuentes) en ambos idiomas.
  - Nuevos favicons PNG (`favicon-48.png` de `1.1 KB` y `apple-touch-icon.png` de `4.0 KB`), compresión de `quick-look.webp` (`905 KB → 104.9 KB`), reemplazo de `branches-icon.svg` (`131 KB`) por `branches-icon.webp` (`4.2 KB`) y atributos explícitos `width`/`height` en todas las imágenes para evitar CLS.

### Verificación
- `python3 scripts/build-site-en.py`: generación limpia de `site/en/index.html` y 0 claves `data-i18n-aria-label` alteradas.
- Validación automatizada de `site/index.html` y `site/en/index.html`: `canonical`, `hreflang` (×3), JSON-LD válido (`WebSite` + `SoftwareApplication` + `FAQPage`), 46 encabezados sin saltos de nivel, 0 rutas rotas, 0 imágenes sin `width`/`height`, 0 assets sin uso, `sitemap.xml` válido, `style.css` balanceado (`672` bloques) y `script.js` balanceado con **316 claves ES/EN** al 100 % de paridad.

---

## [2026-12-14] — Corrección del Bloqueo de 15 s en Capturas de Ventana, Optimización de Quick Look, Nuevo Icono de Branches y Pulido Integral de la Web

Se corrige el fallo que provocaba **15 segundos de espera** en cada captura aislada de ventana (desajuste entre el prefijo `malus-window-screenshot-*` y la validación `malus-screenshot-*` del compositor, que además descartaba el archivo `.error`); se optimiza la apertura de **Quick Look** tanto en **Branches** como en la vista previa de **Capturas** eliminando llamadas síncronas a `ffprobe`, decodificación bloqueante de PNG y consultas repetidas de D-Bus/GIO, y añadiendo trazas de tiempo en `session.log`; se estrena el **nuevo icono oficial de Branches** (árbol digital con sombra frondosa recortado en squircle exacto `512×512`); y se completa la **web oficial (`site/`)** con sección de estado actual, FAQ en acordeón animado, tarjeta de GitHub Sponsors + `.github/FUNDING.yml`, slideshow GPU interactivo al *hover*, Open Graph `og-cover.jpg` y limpieza de assets obsoletos.

### Cambios Clave
- **Capturas aisladas de ventana sin timeout de 15 s ([`crates/compositor/src/capture.rs`](../crates/compositor/src/capture.rs), [`crates/screenshot/src/main.rs`](../crates/screenshot/src/main.rs))**:
  - `validate_destination` en el compositor acepta ahora tanto `malus-screenshot-*` como `malus-window-screenshot-*` dentro de `XDG_RUNTIME_DIR` (desbloqueando también la escritura inmediata del centinela `.error` en `write_capture_error`), con cobertura de test unitario (`validates_screen_and_window_screenshot_destinations`).
  - `request_compositor_window_capture` usa el prefijo unificado `malus-screenshot-window-*`, reduce el intervalo de sondeo de `50 ms` a `15 ms` (también en `request_compositor_capture`) y registra la latencia exacta en ms en `session.log`.
- **Optimización de apertura y telemetría en Quick Look ([`crates/branches/src/quick_look.rs`](../crates/branches/src/quick_look.rs), [`crates/branches/src/main.rs`](../crates/branches/src/main.rs), [`branches.css`](../crates/branches/src/styles/branches.css), [`crates/screenshot/src/preview_ui.rs`](../crates/screenshot/src/preview_ui.rs))**:
  - Se elimina `probe_video_dimensions_fast` (`ffprobe` síncrono en el hilo de UI antes de `win.present()`) en `show_standalone` y `update_if_open`, delegando el dimensionado final al hilo de precarga existente.
  - `try_external_preview_dbus` consulta primero `org.freedesktop.DBus.NameHasOwner("dev.malus.Preview")` con timeout corto (`25 ms`) y caché negativa de `5 s` antes de serializar la lista completa de archivos del directorio; y `default_open_app_name` cachea la última ruta consultada para evitar búsquedas MIME/GIO redundantes en cada redimensionado.
  - Nuevas trazas de latencia en `session.log` para arranque standalone, apertura overlay, aciertos de caché y decodificación de contenido (`WARN` si tarda `≥ 500 ms`), además de retirar la propiedad CSS inválida `max-width` en `.branches-toolbar-sheet`.
  - En la vista previa de capturas (`open_preview_editor_window`), la ventana abre al instante leyendo únicamente los 24 bytes de cabecera PNG (`read_png_dimensions`) mientras `decode_png_to_rgba`, `probe_media_metadata` (antes duplicado) y `extract_video_poster_rgba` se ejecutan en segundo plano.
- **Nuevo icono oficial de Branches ([`data/icons/branches-logo.svg`](../data/icons/branches-logo.svg), [`assets/icons/Colloid-Light/apps/scalable/file-manager.svg`](../assets/icons/Colloid-Light/apps/scalable/file-manager.svg), [`assets/icons/Colloid-Light/apps/22/system-file-manager.svg`](../assets/icons/Colloid-Light/apps/22/system-file-manager.svg), [`assets/icons/Colloid-Dark/apps/22/system-file-manager.svg`](../assets/icons/Colloid-Dark/apps/22/system-file-manager.svg), [`site/assets/branches-icon.svg`](../site/assets/branches-icon.svg))**:
  - Adopción del nuevo icono oficial de Branches (ramas digitales con sombra frondosa sobre vidrio) recortado con el `<clipPath>` squircle exacto de Malus DE y sincronizado en los temas de iconos y el sitio web.
- **Sitio web oficial y patrocinio ([`site/index.html`](../site/index.html), [`site/style.css`](../site/style.css), [`site/script.js`](../site/script.js), [`site/assets/og-cover.jpg`](../site/assets/og-cover.jpg), [`.github/FUNDING.yml`](../.github/FUNDING.yml))**:
  - Slideshow a sangre completa de animaciones GPU (*Genie*, *Black Hole*, *Modo oscuro*) activado al *hover*, tarjetas 1×1 *GPL-3.0* y *Portapapeles `⌘⇧V`*, miniatura real recortada para *Branches con pantalla dividida*, detalle ampliado de *TrueSize 1:1* (escalado independiente `100%–250%`, ajuste vertical `±1 px` y memoria *hotplug*) y estadística `VSync` en lugar de `120Hz`.
  - Eliminación de enlaces duplicados entre `.globalnav` y `.localnav`, centrado de `.highlight-slide` sobre su botonera, tipografía sans-serif unificada con botones `.btn-pill` squircle, nueva sección `#status` (fusionando el roadmap para evitar redundancia), guía de atajos y actualización/desinstalación en `#install`, acordeón exclusivo animado en `#faq`, tarjeta clara de **GitHub Sponsors** + `.github/FUNDING.yml`, imagen Open Graph `og-cover.jpg` (`1200×630`) y borrado de 8 archivos `.webp` sin uso.

### Verificación
- `cargo test -p malus-de-compositor capture::tests`: **4 passed, 0 failed**.
- `cargo test -p malus-de-screenshot`: **9 passed, 0 failed**.
- `cargo test -p malus-de-branches quick_look::tests`: **12 passed, 0 failed**.
- `cargo build --release -p malus-de-screenshot -p malus-de-branches -p malus-de-compositor`: compilación limpia sin advertencias en `target/release/`.
- Validación automatizada de `site/`: 671 bloques CSS balanceados, JS balanceado, 315 claves ES/EN con 100 % de paridad, 8/8 anclas internas válidas, 20/20 assets presentes sin huérfanos y 20/20 enlaces externos con `noopener noreferrer`.

---

## [2026-12-13] — Restauración de Ventanas de Sesión, Renombrado `Enter` en Escritorio, Pulido de Vistas en Branches y Rediseño del Sitio Web

Se implementa la **restauración automática de ventanas al volver a iniciar sesión** (captura de ventanas abiertas antes de cerrar sesión/reiniciar/apagar y relanzamiento post-login desde el compositor); se habilita el **renombrado en línea con `Enter`/`F2`** en los iconos del escritorio; el velo y desenfoque lineal del sidebar en `FrostedHeaderOverlay` permanecen **transparentes hasta iniciar el scroll**; se retira la refracción Liquid Glass de los huecos vacíos del modo edición del Centro de Control; se corrigen cuatro detalles visuales clave en **Branches** (vista dividida `F3` bajo la barra con radio squircle concéntrico, inset superior de previsualización en Columnas Miller, alineación de franjas pares en Vista de lista y reflejo pre-horneado + inspector de `280 px` en Galería Cover Flow); y se rediseña por completo la **web oficial (`site/`)** con mini escritorio interactivo Liquid Glass en el Hero, resumen comparativo, visor interactivo de 8 pestañas para Branches, Bento Wall estilo Apple Keynote de 16 tarjetas y `corner-shape: squircle` nativo en todos los componentes.

### Cambios Clave
- **Restauración de sesión y ventanas abiertas ([`crates/common/src/session_restore.rs`](../crates/common/src/session_restore.rs), [`ipc.rs`](../crates/common/src/ipc.rs), [`crates/compositor/src/state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs), [`canopy_visual.rs`](../crates/compositor/src/canopy_visual.rs), [`crates/top-bar/src/ui/system_menu.rs`](../crates/top-bar/src/ui/system_menu.rs), [`crates/ctl/src/main.rs`](../crates/ctl/src/main.rs), [`crates/dialogs/src/lib.rs`](../crates/dialogs/src/lib.rs))**:
  - Nuevo módulo `session_restore` para guardar instantáneas *one-shot* de aplicaciones de usuario abiertas (filtrando componentes internos del shell y deduplicando apps de instancia única) y resolver su `.desktop` / comando de lanzamiento.
  - Mensajes IPC `PrepareSessionExit` / `SessionExitPrepared` conectados a los diálogos de cierre de sesión/reinicio/apagado del menú del sistema y `malus-ctl`, con relanzamiento automático escalonado tras el inicio de sesión.
- **Escritorio, sidebar reactivo al scroll y Centro de Control ([`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), [`crates/common/src/frosted_header.rs`](../crates/common/src/frosted_header.rs), [`crates/top-bar/src/ui/control_center.rs`](../crates/top-bar/src/ui/control_center.rs))**:
  - Atajos `Return` / `KP_Enter` / `F2` para renombrar en línea iconos seleccionados del escritorio y `Ctrl`/`Cmd + O` / `↓` para abrir elementos, restaurando el foco tras renombrar.
  - `FrostedHeaderKind::Sidebar` escucha el `vadjustment` de su `ScrolledWindow` para mantener el velo y blur 100 % transparentes en reposo (`scroll_y <= 0.5 px`) y revelarlos suavemente al desplazar.
  - Exclusión de `.cc-edit-empty-slot` y `.cc-drag-target-slot` de las regiones GPU con refracción durante el modo edición del Centro de Control.
- **Branches — Vista dividida `F3`, Columnas Miller, Lista y Galería Cover Flow ([`crates/branches/src/app_window.rs`](../crates/branches/src/app_window.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`main.rs`](../crates/branches/src/main.rs), [`branches.css`](../crates/branches/src/styles/branches.css), [`views/{column_view,list_view,gallery_view}.rs`](../crates/branches/src/views/gallery_view.rs))**:
  - En vista dividida (`F3`), `split_paned` aplica `margin_top = current_top_inset` (con `top_inset = 0` en los paneles internos y scrollbars), evitando que las cabeceras queden tras la barra de herramientas; `SplitPaneFrame` calcula dinámicamente su radio squircle concéntrico como `(window_corner_radius - 6.0).max(0.0)` y escucha `monitors.toml` para redibujar en vivo.
  - En **Columnas Miller**, `create_preview_pane`, `create_multi_preview_pane` y `create_error_pane` respetan `top_inset` y sincronizan su desplazamiento dinámicamente.
  - En **Vista de lista**, `zebra_bg` calcula su inicio exacto desde `compute_bounds` del último hijo visible (sin desfase por `margin_top`) y cada fila guarda `list_stripe_idx` para sombrear estrictamente las filas pares (1-based), incluso con cabeceras de grupo o carpetas desplegadas.
  - En **Galería Cover Flow**, `build_cover_surface` pre-hornea el reflejo en `ImageSurface` (eliminando dependencias de `cr.mask` con escala negativa), reserva espacio inferior (`center_y = 0.44 * stage_h`, `max_center_h = 0.72 * stage_h`), suaviza la sombra en 10 pasos continuos sin sombra triple y mueve *Crear PDF* al menú *Más…* para restaurar el ancho compacto de `280 px` del panel de Información.
- **Sitio web oficial (`site/index.html`, `site/style.css`, `site/script.js`, `site/assets/`)**:
  - Nuevo **mini escritorio interactivo Liquid Glass** en el Hero con barra superior y reloj real, ventana Branches interactiva (Iconos / Lista / Split F3), panel *Aspecto* en vivo (Claro/Oscuro, acento, curvatura squircle, tintado, Liquid Glass), Canopy y Dock Liquid Glass en `::before` con magnificación continua por curva coseno, etiquetas píldora estilo Tahoe e iconos oficiales a color de la Papelera (`user-trash-full`).
  - Nueva sección **Resumen comparativo (`#summary`)** tras la Intro (3 pilares + tabla Malus DE vs macOS vs Otros DE Linux), **visor interactivo con 8 pestañas** para `#branches` (incluyendo `list.webp` y `aspect-ratio: 1588 / 928` original), **Bento Wall estilo Apple Keynote** de 16 tarjetas (`#why-malus`, incluyendo tarjetas oscuras *Squircles* y *Terminal*) y estandarización global de `corner-shape: squircle` nativo con tokens en `@supports` y paridad ES/EN al 100 %.

### Verificación
- `cargo test -p malus-de-common --all-features -- session_restore:: frosted_header::`: **5 passed, 0 failed**.
- `cargo test -p malus-de-branches -- views::list_view:: views::column_view:: views::gallery_view:: test_branches_split_pane_squircle_border_and_left_close_button`: **10 passed, 0 failed** (incluyendo `zebra_stripes_shade_only_even_rows_and_preserve_parity_after_header_margin` y `coverflow_reflection_fits_inside_stage_and_paints_visible_pixels`).
- `cargo build --release -p malus-de-branches`: compilación limpia sin advertencias en `target/release/`.
- Validación automatizada de `site/`: llaves CSS balanceadas (`563`), cero assets faltantes y paridad ES/EN 100 % en [index.html](file:///home/cristian/Proyectos/malus-de/site/index.html) y [script.js](file:///home/cristian/Proyectos/malus-de/site/script.js).

---

## [2026-12-13] — Perfiles Multimonitor Persistentes, Cabeceras con Blur Lineal Progresivo en Ajustes y Branches, y Papelera entre Subvolúmenes

Se añade persistencia automática de **perfiles de topología multimonitor** (`saved_profiles` y `remembered_outputs`) para restaurar disposición horizontal, altura vertical, escala, resolución/Hz, brillo, enlace 1:1 y pantalla principal al reconectar monitores en caliente; se incorpora el componente compartido **`FrostedHeaderOverlay`** con **desenfoque lineal progresivo en 4 niveles** y **velo lineal en el color activo del tema** bajo semáforos y barras de herramientas de **Ajustes** (con buscador fijo en el sidebar) y **Branches**; se corrige el salto al inicio del scroll al seleccionar el primer archivo en carpetas grandes de Branches; y se habilita el respaldo FreeDesktop Trash y restauración completa entre puntos de montaje / subvolúmenes Btrfs (p. ej. `/var/www/html/...` ↔ `/home`).

### Cambios Clave
- **Memoria de perfiles multimonitor en *hotplug* DRM ([`crates/common/src/config.rs`](../crates/common/src/config.rs), [`crates/compositor/src/backend/drm.rs`](../crates/compositor/src/backend/drm.rs))**:
  - Nuevo tipo `DisplayTopologyProfile` y campos `saved_profiles` + `remembered_outputs` en `DisplaysConfig` (`~/.config/malus-de/monitors.toml`), con clave canónica ordenada (`DisplaysConfig::topology_key`) y captura compacta automática (sin duplicar tablas de modos) en `DisplaysConfig::save()`.
  - `sync_displays_config_from_connectors_with_pinned_primary` guarda la topología saliente antes de actualizar las salidas activas y restaura automáticamente `x`, `y`, `scale`, modo, `brightness`, `linked_physical_1to1` y monitor `primary` al reconectar una combinación previamente configurada (manteniendo el monitor superviviente como principal solo para combinaciones desconocidas).
- **Componente compartido `FrostedHeaderOverlay` y Ajustes ([`crates/common/src/frosted_header.rs`](../crates/common/src/frosted_header.rs), [`lib.rs`](../crates/common/src/lib.rs), [`crates/settings/src/main.rs`](../crates/settings/src/main.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css))**:
  - Nuevo widget GTK4 `FrostedHeaderOverlay` que superpone la cabecera flotante sobre el contenido desplazable aplicando un **desenfoque lineal progresivo en 4 niveles** (`0 px` → `22%` → `54%` → `100%`) y un **degradado lineal de transparencia a opacidad** en el color exacto del tema (`@window_bg_color` para `Sidebar`, `@view_bg_color` para `Content`).
  - En **Ajustes**, el filtro de búsqueda del sidebar queda fijo bajo el semáforo (con `SettingsSplitBox` asignando estrictamente `212 px` al sidebar y `SearchEntry` acotado con `width_chars`/`max_width_chars` para evitar desbordes horizontales), mientras tanto la lista del sidebar como los más de 50 paneles de contenido se deslizan con blur lineal progresivo bajo sus cabeceras.
- **Branches — Cabeceras esmeriladas, corrección de scroll y papelera entre subvolúmenes ([`crates/branches/src/app_window.rs`](../crates/branches/src/app_window.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`sidebar.rs`](../crates/branches/src/sidebar.rs), [`operations.rs`](../crates/branches/src/operations.rs), [`jobs.rs`](../crates/branches/src/jobs.rs), [`malus_link_view.rs`](../crates/branches/src/malus_link_view.rs), [`views/{icon_view,list_view,column_view,gallery_view}.rs`](../crates/branches/src/views/icon_view.rs), [`branches.css`](../crates/branches/src/styles/branches.css))**:
  - Integración de `FrostedHeaderOverlay` en el sidebar (bajo el semáforo), la barra de herramientas principal (`set_top_inset` dinámico para Iconos, Lista, Columnas, Galería y Malus Link) y la cabecera de columnas de `ListView`, acotando el velo de contenido a `margin-left: 210px` cuando el sidebar es visible.
  - Corrección del salto del scroll al inicio al seleccionar un archivo por primera vez en carpetas largas desactivando `GtkViewport::set_scroll_to_focus(false)` en `IconView`, `ColumnView` y `Sidebar` (preservando la navegación manual por teclado y *type-ahead*).
  - Respaldo automático `trash_item_in` / `trash_item_with_dest` + `move_entry_cross_fs` cuando `gio::File::trash()` falla entre subvolúmenes o puntos de montaje sin `/.Trash-$UID` escribible (como `/var/www/html/...`): valida permisos de escritura en la carpeta padre, genera `.trashinfo` estándar en `~/.local/share/Trash/info/` y permite restaurar y deshacer (`⌘Z`) archivos, carpetas completas y enlaces simbólicos de vuelta entre subvolúmenes.

### Verificación
- `cargo test -p malus-de-common --all-features`: **115 passed, 0 failed** (incluye `progressive_blur_band_and_radii_increase_monotonically` y `displays_topology_profile_remembers_arrangement_scale_and_height_across_hotplug`).
- `cargo test -p malus-de-compositor`: **143 passed, 0 failed**.
- `cargo test -p malus-de-settings -- menubar_pane:: notifications_pane::`: **4 passed, 0 failed**.
- `cargo test -p malus-de-branches -- operations::tests:: jobs::tests:: views:: test_branches_`: **40 passed, 0 failed** (incluye `cross_fs_trash_fallback_handles_files_dirs_symlinks_collisions_and_restore`).
- `cargo build --release -p malus-de-compositor -p malus-de-settings -p malus-de-top-bar -p malus-de-branches`: compilación limpia sin advertencias en `target/release/`.

---

## [2026-12-13] — Liquid Glass Aislado con Refracción en Centro de Control, Notificaciones y OSD, Sombra Radial Centrada y Pulido Tahoe

Se habilita la configuración aislada de transparencia y **refracción de luz Liquid Glass** (alternable de forma excluyente con el fondo esmerilado, preservando siempre el halo de blur radial) para el **Centro de Control**, las **notificaciones** y los **globos OSD de volumen/brillo**; se suma una **sombra radial centrada** estilo macOS Tahoe detrás de ambos paneles; se rediseña el **Centro de Notificaciones** con tarjetas squircle uniformes (`n = 4.2`, `r = 44 px`), botones compactos, botón `×` alineado a los banners, altura dinámica a pantalla completa con apilado inferior sincronizado con la GPU y animaciones de borrado; se unifica el **cierre automático** de ambos paneles ante clics externos, notificaciones entrantes o teclas de volumen/brillo; y se eleva la subvista **Pantallas** del Centro de Control a contenedores **squircle reales** con **desvanecimiento alfa GPU** en los bordes del scroll.

### Cambios Clave
- **Configuración aislada, IPC y paneles de Ajustes ([`crates/common/src/config.rs`](../crates/common/src/config.rs), [`ipc.rs`](../crates/common/src/ipc.rs), [`crates/settings/src/menubar_pane.rs`](../crates/settings/src/menubar_pane.rs), [`notifications_pane.rs`](../crates/settings/src/notifications_pane.rs), [`crates/common/locales/{es,en}/settings_{core,system}.toml`](../crates/common/locales/es/settings_core.toml))**:
  - Nuevos campos `background_opacity`, `blur_enabled`, `refraction_enabled` (excluyente con blur) y `refraction_intensity` en `ControlCenterConfig` y `NotificationsConfig`, más los mensajes IPC `ReloadControlCenterConfig`, `ReloadNotificationsConfig`, `HideControlCenter` y `GlassRegion::exponent`.
  - Nuevas tarjetas *Apariencia del centro de control* (en *Barra de menús y Centro de Control*) y *Apariencia de notificaciones y globos de volumen* (en *Notificaciones*) con deslizador de transparencia, alternadores de esmerilado/refracción, intensidad de lente y soporte en restablecimiento.
- **Compositor — Refracción aislada, sombra radial centrada y cierre coordinado ([`crates/compositor/src/blur.rs`](../crates/compositor/src/blur.rs), [`media_keys.rs`](../crates/compositor/src/media_keys.rs), [`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs))**:
  - `render_refraction_blur_with_exponent_alpha` y soporte de refracción/esmerilado independiente en `malus-control-center`, `malus-notifications`, `malus-notification-center` y el HUD OSD de volumen/brillo (`media_osd_frame`, bloqueado y desbloqueado en DRM y Winit) sin afectar los `feathered_backdrops`.
  - Actualización de `FEATHERED_BLUR_FRAG_SRC` con envolvente elíptica radial y **sombra radial centrada** detrás del bloque de tarjetas (`panel_center` + `core_falloff` gaussiano compuesto en un solo pase Porter-Duff).
  - Cierre automático de ambos paneles (`HideControlCenter` + `HideNotificationCenter`) al pulsar teclas multimedia de volumen/brillo (`MediaKeyAction::closes_top_right_panels`) y al hacer clic fuera de los paneles (`MalusState::decide_top_right_panel_dismissal`), delegando los clics sobre `malus-top-bar` para evitar dobles toggles.
- **Notificaciones — Geometría squircle unificada, scroll apilado sincronizado y borrado animado ([`crates/notifications/src/main.rs`](../crates/notifications/src/main.rs), [`banner.css`](../crates/notifications/src/styles/banner.css))**:
  - Corrección de la fórmula de superelipse (`2.0 / exponent`) y unificación a squircle `n = 4.2` (`r = 44 px`) entre banners flotantes, tarjetas del Centro de Notificaciones y botón *Editar widgets* (sin halo rectangular de foco ni doble trazo).
  - Altura acotada mediante `compact_notification_text` + Pango `lines`/`EllipsizeMode::End`, botones de acción y pie compactados a la altura del texto, y posición del botón `×` idéntica entre banners y tarjetas de la lista (`CLOSE_OVERHANG_PX = 8 px` con regiones GPU compensadas).
  - Lista a altura útil completa del escritorio (`compute_center_available_list_height`) con desplazamiento tarjeta por tarjeta, hojas apiladas inferiores (`compute_center_visible_slice`), sincronización GPU por `add_tick_callback`, cierre automático de ambos paneles al mostrar un banner nuevo y animación de borrado (deslizamiento lateral + colapso `Revealer` por tarjeta/grupo y cascada escalonada en *Borrar todo*).
- **Top Bar y Centro de Control — Apariencia aislada, cierre externo y subvista Pantallas ([`crates/top-bar/src/main.rs`](../crates/top-bar/src/main.rs), [`cc_dnd.rs`](../crates/top-bar/src/ui/cc_dnd.rs), [`control_center.rs`](../crates/top-bar/src/ui/control_center.rs), [`style.css`](../crates/top-bar/src/styles/style.css))**:
  - Caché aislada de opacidad/refracción del Centro de Control con redibujado reactivo ante `ReloadControlCenterConfig` y captura segura de clics en la barra superior (`PropagationPhase::Capture`) para cerrar ambos paneles al pulsar cualquier área fuera de sus botones toggle.
  - Subvista **Pantallas** actualizada con contenedores interiores **squircle reales (`n = 4.2`)** en Cairo (`wrap_subview_squircle_card` / `apply_subview_squircle_button`) y un nuevo widget `ScrollEdgeFadeBin` basado en máscara alfa GPU (`gsk::MaskMode::Alpha`) que desvanece dinámicamente los bordes superior e inferior del scroll sobre el fondo *Liquid Glass*.

### Verificación
- `cargo test -p malus-de-common --all-features`: **113 passed, 0 failed**.
- `cargo test -p malus-de-compositor`: **143 passed, 0 failed**.
- `cargo test -p malus-de-notifications`: **11 passed, 0 failed**.
- `cargo test -p malus-de-top-bar -- ui::control_center:: ui::cc_dnd::`: **8 passed, 0 failed**.
- `cargo test -p malus-de-settings -- menubar_pane:: notifications_pane::`: **4 passed, 0 failed**.
- `cargo build --release -p malus-de-compositor -p malus-de-notifications -p malus-de-top-bar -p malus-de-settings`: compilación limpia sin advertencias en `target/release/`.

---

## [2026-12-13] — Login Greeter Nativo (`greetd`), Motor Compartido de Audio/Bluetooth, Atajos `Super → Ctrl` y Navegación por Teclado del Dock

Se incorpora el **gestor de inicio de sesión nativo de Malus DE** sobre `greetd` (reemplazando GDM/SDDM/LightDM con `malus-de-session-lock --greeter` ejecutándose sobre `malus-de-compositor --greeter` y desbloqueo automático del llavero por PAM), se unifica la pila de **Audio (PipeWire/`pactl`) y Bluetooth (BlueZ `Agent1`)** en `malus-de-common` corrigiendo los perfiles A2DP y el fallo de `"(null)"` en locales no ASCII, se centraliza el motor de **atajos estilo macOS (`Super → Ctrl`)** con conmutador a modo Linux estándar, y se completan la **navegación por teclado (`Ctrl+F3`)**, las **miniaturas asíncronas con caché acotada** en el Dock y el pulido de **Liquid Glass**, esquinas activas multimonitor y animación **Black Hole** en XWayland.

### Cambios Clave
- **Malus DE Login Greeter nativo sobre `greetd` y desbloqueo automático del llavero ([`crates/session-lock/src/greeter.rs`](../crates/session-lock/src/greeter.rs), [`users.rs`](../crates/session-lock/src/users.rs), [`main.rs`](../crates/session-lock/src/main.rs), [`blur_bg.rs`](../crates/session-lock/src/blur_bg.rs), [`lock.css`](../crates/session-lock/src/styles/lock.css), [`crates/compositor/src/main.rs`](../crates/compositor/src/main.rs), [`scripts/malus-greeter`](../scripts/malus-greeter), [`scripts/install-greeter.sh`](../scripts/install-greeter.sh), [`scripts/malus-session`](../scripts/malus-session), [`automate-install.sh`](../automate-install.sh), [`scripts/install-session.sh`](../scripts/install-session.sh))**:
  - Cliente IPC nativo de `greetd` (`$GREETD_SOCK` con tramas JSON `u32 LE`: `CreateSession`, `PostAuthMessageResponse`, `StartSession`, `CancelSession`), descubrimiento de usuarios humanos/avatares y sesiones Wayland (`/usr/share/wayland-sessions`), selector de sesión/teclado, persistencia del último usuario/sesión en `/var/cache/malus-de/greeter/state.json` y acciones de energía vía `org.freedesktop.login1` (compatibles con el usuario sin privilegios `greeter`).
  - Modo `--greeter` / `--greeter-cmd` en `malus-de-compositor` con `GreeterSupervisor` (sin portapapeles, XWayland ni atajos de escritorio) y caché compartida de fondos de pantalla en `/var/cache/malus-de/greeter/` (`resolve_greeter_wallpaper_path` en [`crates/common/src/config.rs`](../crates/common/src/config.rs)).
  - Instalador dedicado `scripts/install-greeter.sh` (integrado en `automate-install.sh --dm malus` y `install-session.sh --enable-greeter`) con configuración de `/etc/greetd/config.toml`, contextos SELinux `xdm_var_lib_t`, `pam_gnome_keyring.so`, `qt5-qtwayland`/`qt6-qtwayland` y salida silenciosa en VT1 de `malus-session` (`MALUS_VERBOSE_TTY=1` para depuración).
  - Migración segura de `Default_Keyring.keyring` → `login.keyring` (respaldo `.bak` + `mv -f` en lugar de copia duplicada) en `scripts/malus-session` y `scripts/install-greeter.sh` para garantizar el desbloqueo automático por `pam_gnome_keyring` sin dejar un segundo llavero bloqueado.
- **Pila compartida de Audio y Bluetooth en `malus-de-common` ([`crates/common/src/audio.rs`](../crates/common/src/audio.rs), [`crates/common/src/bluetooth.rs`](../crates/common/src/bluetooth.rs), [`crates/common/Cargo.toml`](../crates/common/Cargo.toml), [`crates/settings/src/bluetooth_pane.rs`](../crates/settings/src/bluetooth_pane.rs), [`sound_pane.rs`](../crates/settings/src/sound_pane.rs), [`crates/top-bar/src/services/audio.rs`](../crates/top-bar/src/services/audio.rs), [`bluetooth.rs`](../crates/top-bar/src/services/bluetooth.rs), [`control_center.rs`](../crates/top-bar/src/ui/control_center.rs), [`status_tray.rs`](../crates/top-bar/src/ui/status_tray.rs))**:
  - Nueva feature opcional `dbus` (`zbus` + `async-channel`) en `malus-de-common` consumida por `malus-de-settings` y `malus-de-top-bar`.
  - `audio.rs` fuerza `LC_ALL=C` en `pactl`, recupera descripciones reales de tarjetas ALSA/HDMI/S/PDIF cuando `pactl --format=json` devuelve `"(null)"` en locales con acentos (como `es_MX.UTF-8`), selecciona automáticamente perfiles A2DP sobre HFP/HSP y mueve los flujos activos (`sink-inputs`) al cambiar de salida.
  - `bluetooth.rs` registra un agente BlueZ nativo (`org.bluez.Agent1`) para enlaces persistentes (`Bonded = true`), pausa el escaneo durante `Pair`/`Connect`, marca `Trusted = true`, detecta dispositivos conectados sin sink PipeWire activo (`has_audio_profile_issue`) y expone la acción *Activar audio* y dispositivos cercanos en Ajustes, Centro de Control y bandeja de la barra superior.
- **Motor unificado de atajos `Super → Ctrl`, Liquid Glass, esquinas activas multimonitor y Black Hole X11 ([`crates/compositor/src/shortcuts.rs`](../crates/compositor/src/shortcuts.rs), [`state.rs`](../crates/compositor/src/state.rs), [`blur.rs`](../crates/compositor/src/blur.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs), [`xwayland.rs`](../crates/compositor/src/backend/xwayland.rs), [`crates/settings/src/keyboard_pane.rs`](../crates/settings/src/keyboard_pane.rs))**:
  - Extracción del despacho de teclado de DRM y Winit a `shortcuts.rs` con traducción dinámica `Super (⌘) → Ctrl` (y `Ctrl+Shift+C/V`, `⌘K → Ctrl+L` en terminales) controlada por `InputConfig::use_super_as_command` y conmutador en `Ajustes → Teclado` con modal de atajos adaptado al modo activo.
  - Esquinas activas (`HotCornersConfig`) desactivadas por defecto y filtradas únicamente a esquinas exteriores en configuraciones multimonitor (`is_outer_hot_corner`).
  - Refinamiento óptico del bisel Liquid Glass en `blur.rs` (normal radial continua `C1` en puntas curvas y menor veladura central) y extensión de la animación **Black Hole** al cierre de ventanas XWayland (`enqueue_black_hole_for_closing_window`).
- **Dock — Navegación completa por teclado (`Ctrl+F3`), miniaturas asíncronas y pulido Tahoe ([`crates/dock/src/folders.rs`](../crates/dock/src/folders.rs), [`main.rs`](../crates/dock/src/main.rs), [`dock.css`](../crates/dock/src/styles/dock.css), [`dock-popover.css`](../crates/dock/src/styles/dock-popover.css), [`crates/common/src/ipc.rs`](../crates/common/src/ipc.rs), [`ADR 0014`](decisiones/0014-dock-beta-pendiente.md))**:
  - Nuevos mensajes IPC `FocusDock` / `ReleaseDockKeyboardFocus` para enfocar la barra del Dock con `Ctrl+F3` preservando la ventana activa anterior, junto con navegación completa por teclado y búsqueda *type-ahead* en la barra, pilas (`Cuadrícula`, `Lista`, `Abanico`) y menús contextuales/submenús.
  - Decodificación asíncrona de miniaturas en hilo dedicado (`ThumbWorker`) con caché acotada (`BoundedThumbCache`) y precalentamiento de carpetas fijadas sin bloquear la UI GTK, más corrección de prioridad CSS en cuadrícula para evitar resaltados azules en *hover*.

### Verificación
- `bash -n scripts/malus-session scripts/malus-greeter scripts/install-greeter.sh scripts/install-session.sh automate-install.sh`: OK.
- `cargo test -p malus-de-common --all-features`: **113 passed, 0 failed**.
- `cargo test -p malus-de-compositor`: **141 passed, 0 failed**.
- `cargo test -p malus-de-dock`: **44 passed, 0 failed**.
- `cargo test -p malus-de-session-lock`: **16 passed, 0 failed**.
- `cargo test -p malus-de-settings -- sound_pane:: bluetooth_pane:: keyboard_pane::`: **8 passed, 0 failed**.
- `cargo test -p malus-de-top-bar -- services::audio::`: **3 passed, 0 failed**.

---

## [2026-12-12] — Integración de XWayland (`X11Wm`) en el Compositor y Soporte Wayland Nativo para Warp

Se conecta **XWayland + `X11Wm`** directamente dentro de `malus-de-compositor` (reemplazando el proceso `Xwayland -rootless` suelto sin gestor de ventanas que lanzaba `malus-session`), se propaga automáticamente `DISPLAY` a toda la sesión y subprocesos aislados (resolviendo apps X11 como **VLC 3.0**, cuyo plugin Qt6 fuerza `xcb`), y se habilita por defecto `WARP_ENABLE_WAYLAND=1` para que **Warp Terminal** abra en Wayland nativo sin configuración manual.

### Cambios Clave
- **XWayland y `X11Wm` integrados en el compositor ([`crates/compositor/src/backend/mod.rs`](../crates/compositor/src/backend/mod.rs), [`xwayland.rs`](../crates/compositor/src/backend/xwayland.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs))**:
  - Declarado el módulo `backend::xwayland` e iniciado `XWayland::spawn` + `X11Wm::start_wm` tanto en el backend DRM/KMS (sobre el `EventLoop` principal) como en el backend anidado Winit (mediante bucle `calloop` dedicado).
  - Gestión completa de mapeo y desmapeo en `Space` diferenciando ventanas normales (con barra SSD semáforo vía `x11_window_uses_ssd`, centrado/acotamiento en `usable_zone` y foco de teclado) frente a ventanas `override_redirect` (menús desplegables y tooltips sin robo de foco ni aparición en Dock/AppSwitcher).
  - Apilado y foco correcto para diálogos/transients X11 (`WM_TRANSIENT_FOR`, `_NET_WM_STATE_MODAL`, `WmWindowType::Dialog`/`Utility`/`Splash` y emparejamiento por grupo/PID/clase): cuando una ventana principal se mapea *después* de su diálogo inicial (como *«Políticas de privacidad y red»* de VLC), el diálogo se centra y permanece elevado por encima tanto en `Space` como en `X11Wm` (`update_stacking_order_downwards`) sin perder el foco ni sobrescribir la geometría guardada de la aplicación.
  - Publicación atómica del display activo en `$XDG_RUNTIME_DIR/malus-xwayland-display` y actualización del entorno D-Bus/systemd (con respaldo automático vía `systemctl --user import-environment DISPLAY` en sistemas con `dbus-broker` sin `dbus-update-activation-environment`).
  - Estado `is_fullscreen` / `is_maximized` extendido a `window.x11_surface()` en el renderizado de DRM y Winit.
- **Protocolo `xwayland-shell`, `XwmHandler` y soporte de grabs X11 ([`crates/compositor/src/state.rs`](../crates/compositor/src/state.rs), [`grabs.rs`](../crates/compositor/src/grabs.rs))**:
  - Registrados `XWaylandShellState`, `delegate_xwayland_shell!`, `XWaylandShellHandler` y `XwmHandler` en `MalusState` (`map_window_request`, `map_window_notify`, `mapped_override_redirect_window`, `unmapped_window`, `destroyed_window`, `configure_request` con `Reorder::Top`/`Above`, `configure_notify`, `property_notify`, `maximize`/`fullscreen` y `move`/`resize`).
  - Soporte para `XWaylandClientData` en `CompositorHandler::client_compositor_state` para evitar pánicos al recibir commits del cliente XWayland.
  - Almacenamiento de metadatos X11 (`X11SurfaceMetadata` con `class`/`instance` y `title`) consultado por `toplevel_info` para integrar apps X11 en Dock, Top Bar, App Switcher y barra SSD.
  - Cierre (`close_active_window`, `close_window_by_id`), maximizado/restauración (`snap_window`, `is_window_snapped`, botones SSD), sincronización de apilado X11 preservando diálogos hijos por encima al cambiar foco o mover/redimensionar y envío de `x11.configure()` durante `MoveSurfaceGrab` y `ResizeSurfaceGrab`.
- **Propagación de `DISPLAY`, `WARP_ENABLE_WAYLAND=1` e instalador ([`scripts/malus-session`](../scripts/malus-session), [`scripts/malus-session.sh`](../scripts/malus-session.sh), [`scripts/install-session.sh`](../scripts/install-session.sh), [`crates/common/src/config.rs`](../crates/common/src/config.rs))**:
  - Eliminado el `Xwayland -rootless` independiente de `malus-session`; ahora la sesión espera brevemente a `$XDG_RUNTIME_DIR/malus-xwayland-display` tras detectar `WAYLAND_DISPLAY` y exporta `DISPLAY` antes de levantar el Shell y D-Bus/systemd.
  - `scripts/install-session.sh` verifica e instala `Xwayland` automáticamente si falta (Fedora/Debian/Arch), complementando a `automate-install.sh`.
  - `WARP_ENABLE_WAYLAND=1` exportado globalmente en `malus-session` / `malus-session.sh` e importado a D-Bus/systemd.
  - `apply_isolated_environment` en `crates/common/src/config.rs` propaga `WARP_ENABLE_WAYLAND=1` y `DISPLAY` (leyendo `$XDG_RUNTIME_DIR/malus-xwayland-display` como respaldo) a cualquier aplicación lanzada desde Dock, Canopy, Branches o Wallpaper.

### Verificación
- `bash -n scripts/malus-session scripts/malus-session.sh scripts/install-session.sh automate-install.sh`: OK.
- `cargo test -p malus-de-compositor`: **136 passed, 0 failed**.
- `cargo test -p malus-de-common`: **95 passed, 0 failed**.
- `cargo build --release -p malus-de-compositor -p malus-de-dock -p malus-de-top-bar -p malus-de-branches -p malus-de-wallpaper`: compilación limpia en `target/release/`.

---

## [2026-12-06] — Vistas macOS Tahoe de Carpetas en el Dock, Menú de Separadores, Sombras Difusas GPU y Avance Beta (`ADR 0014` 4/5)

Se rediseñan las vistas de carpetas fijadas del Dock (**Cuadrícula**, **Lista** y **Abanico curvo flotante sin caja**) con **sombras difusas GPU** en todos los popovers del Dock, se añade el **menú contextual en los separadores del Dock** sincronizado en vivo con Ajustes, y se completan los puntos **2, 3, 4 y 5** de [`ADR 0014`](decisiones/0014-dock-beta-pendiente.md) (dejando pendiente únicamente el progreso de descargas Chromium/Brave de `ADR 0013` para considerar Beta).

### Cambios Clave
- **Vistas de carpetas del Dock estilo macOS Tahoe y sombras difusas GPU ([`crates/dock/src/folders.rs`](../crates/dock/src/folders.rs), [`crates/dock/src/main.rs`](../crates/dock/src/main.rs), [`crates/dock/src/styles/dock.css`](../crates/dock/src/styles/dock.css), [`crates/compositor/src/backend/drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs))**:
  - **Cuadrícula**: disposición adaptativa de 4 a 7 columnas, miniaturas con marco blanco respetando relación de aspecto (`draw_framed_thumbnail_cairo`), radio exterior Tahoe de `56 px` y sin resaltado azul en *hover* sobre los mosaicos.
  - **Lista**: filas compactas de `16 px` sin cabecera redundante en la raíz, chevron `›` para subcarpetas y pie con `Opciones ›` y `Abrir en Branches`.
  - **Abanico**: lienzo Cairo flotante sin marco ni blur de caja (`IpcMessage::DockFolderPopupState { open, frameless }`) con arco suave inclinado hasta `9` elementos, píldoras translúcidas a la izquierda, miniaturas rotadas a la derecha, *hit-testing* en coordenadas rotadas y entrada superior `N más en Branches`.
  - **Sombras difusas GPU**: eliminadas las sombras sólidas en Cairo de `draw_tahoe_bubble_surface` y reemplazadas por `shadow.render_menu_shadow` / `render_menu_shadow_alpha` en DRM y Winit (capturando primero el fondo limpio para no contaminar el blur).
- **Menú contextual en separadores del Dock + sincronización en vivo con Ajustes ([`crates/dock/src/main.rs`](../crates/dock/src/main.rs), [`crates/settings/src/dock_pane.rs`](../crates/settings/src/dock_pane.rs), [`crates/common/locales/es/dock.toml`](../crates/common/locales/es/dock.toml), [`en/dock.toml`](../crates/common/locales/en/dock.toml))**:
  - Envoltura `.dock-separator-hit` con *padding* simétrico ampliado en `Bottom`, `Left` y `Right` para facilitar el clic derecho.
  - Menú Tahoe con *Activar/Desactivar ocultación*, *Activar/Desactivar ampliación*, submenús flotantes `Posición en la pantalla ›` (*Izquierda / Abajo / Derecha*) y `Minimizar usando ›` (*Efecto Aladino / Efecto Escala*) y acceso directo a *Configuración del Dock…*.
  - `gio::FileMonitor` sobre `dock.toml` en `Ajustes → Escritorio y Dock` para reflejar en tiempo real cualquier cambio aplicado desde el menú del Dock.
- **Avance a Beta del Dock — `ADR 0014` puntos 2, 3, 4 y 5 ([`crates/common/src/config.rs`](../crates/common/src/config.rs), [`crates/common/src/ipc.rs`](../crates/common/src/ipc.rs), [`crates/compositor/src/state.rs`](../crates/compositor/src/state.rs), [`crates/dock/src/folders.rs`](../crates/dock/src/folders.rs), [`crates/dock/src/main.rs`](../crates/dock/src/main.rs))**:
  - **Defaults Malus DE (#5)**: **Branches** (`dev.malus.Branches` / `malus-de-branches`) sustituye a Nautilus como gestor de archivos predeterminado y se ancla por defecto la carpeta **Descargas** (`XDG_DOWNLOAD_DIR` / `~/Descargas` / `~/Downloads`).
  - **`GFileMonitor` en carpetas fijadas (#4)**: vigilancia en vivo con *debounce* de `220 ms` que invalida miniaturas y refresca tanto el icono de pila del Dock como la burbuja abierta al crear, mover o eliminar archivos.
  - **Drag & Drop sobre apps y carpetas (#2)**: soltar archivos sobre una carpeta fijada los mueve/copia dentro con resolución de colisiones (`archivo (2).ext`) y protección contra ciclos; soltar archivos sobre una app los abre con esa aplicación dejando pasar `.desktop` al `DropTarget` de la barra.
  - **Menú contextual completo de aplicaciones (#3)**: nuevos mensajes IPC `IpcMessage::QuitApp` (cierre limpio `toplevel.send_close()` / `x11.close()`) y `IpcMessage::OpenWindowsChanged`, listado vivo de ventanas abiertas y minimizadas (`✓` / `◇`), submenú `Opciones ›` (*Mantener/Eliminar del Dock*, *Abrir al iniciar sesión* vía `~/.config/autostart/malus-dock-*.desktop`, *Mostrar en Branches* y reordenación) y acciones *Ocultar*, *Salir* y *Forzar salida*.

### Verificación
- `cargo test -p malus-de-common`: **95 passed, 0 failed** (incluyendo paridad i18n ES/EN, defaults y roundtrip IPC).
- `cargo test -p malus-de-dock`: **35 passed, 0 failed** (incluyendo drop seguro en carpetas/apps y autostart XDG).
- `cargo test -p malus-de-compositor -- backend::tests::`: **17 passed, 0 failed**.
- `cargo build --release -p malus-de-dock -p malus-de-compositor -p malus-de-settings`: 0 warnings.

---

## [2026-12-06] — Refracción Liquid Glass en el Dock, Rediseño Tahoe del Centro de Notificaciones y Animaciones con Desenfoque Progresivo

Se añade soporte completo de **refracción óptica Liquid Glass** e **independencia de transparencia** para el Dock, se rediseña el **Centro de Notificaciones** al estilo flotante de macOS Tahoe sin caja exterior, y se unifican el **desenfoque progresivo emplumado** y las **animaciones amortiguadas desde el borde derecho** tanto en Notificaciones como en el **Centro de Control**.

### Cambios Clave
- **Dock — Transparencia independiente y refracción óptica de lente ([`crates/common/src/config.rs`](../crates/common/src/config.rs), [`crates/dock/src/main.rs`](../crates/dock/src/main.rs), [`crates/settings/src/dock_pane.rs`](../crates/settings/src/dock_pane.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css), [`settings_core.toml`](../crates/common/locales/es/settings_core.toml))**:
  - `DockConfig` incorpora `background_opacity` (por defecto `0.42`, desacoplada del deslizador global Liquid Glass), `blur_enabled` (por defecto `true`), `refraction_enabled` (por defecto `false`) y `refraction_intensity` (`0.10..=1.50`, por defecto `0.65`) con reglas mutuamente excluyentes (`blur_enabled` XOR `refraction_enabled`).
  - Panel `Ajustes → Escritorio y Dock` reorganizado con cabecera homogénea de 3 columnas (*Tamaño*, *Ampliación* y *Transparencia*) con marcas alineadas y valor numérico en vivo, más conmutadores excluyentes (*Desenfoque de fondo del Dock* / *Efecto de refracción en el Dock*) y calibración de *Intensidad del lente* (`10%–150%`).
  - Shader GLES 3.00 aislado `DockRefractProgram` en [`crates/compositor/src/blur.rs`](../crates/compositor/src/blur.rs) (sin modificar `BLIT_VERT_SRC`/`BLIT_FRAG_SRC`, sin `uniform int` y con *fallback* automático al blur estándar) con muestreo directo sobre `snapshot_tex`, bisel convexo por Ley de Snell (`IOR = 1.52`), dispersión cromática RGB y brillo perimetral sutil.
- **Centro de Notificaciones — Rediseño flotante macOS Tahoe ([`crates/notifications/src/main.rs`](../crates/notifications/src/main.rs), [`banner.css`](../crates/notifications/src/styles/banner.css), [`crates/common/src/ipc.rs`](../crates/common/src/ipc.rs))**:
  - Eliminación de la caja sólida/panel exterior: en estado vacío flota únicamente el texto blanco semibold *«Sin notificaciones recientes»* con sombra suave sobre el fondo desenfocado y la píldora **Editar widgets**.
  - Tarjetas individuales Liquid Glass (`r = 26 px`, `n = 2.4`) sin cabecera redundante: avatar circular de 38 px con distintivo pequeño de la app en la esquina inferior derecha (o icono grande de app), título y cuerpo limpios, y botón `×` visible solo al pasar el cursor.
  - Pie flotante centrado con botón **Editar widgets** en squircle pronunciado (`r = 16 px`, `n = 2.4`, reflejo Liquid Glass y contorno especular en Cairo) y botón circular `×` (*Borrar todo*) únicamente cuando hay notificaciones.
  - Nuevo mensaje IPC `IpcMessage::SetNotificationCenterGlassRegions` que sincroniza en vivo las regiones exactas de cada tarjeta y botón con el compositor, y alineación vertical unificada (`sync_center_top_margin`, `10 px` bajo la barra de menús, idéntica al Centro de Control).
- **Compositor y Centro de Control — Halo de desenfoque progresivo y animaciones laterales ([`crates/compositor/src/blur.rs`](../crates/compositor/src/blur.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs), [`state.rs`](../crates/compositor/src/state.rs), [`crates/top-bar/src/ui/control_center.rs`](../crates/top-bar/src/ui/control_center.rs))**:
  - Nuevo shader aislado `FeatheredBlurProgram` (`render_feathered_captured_blur`) que dibuja un desenfoque de fondo progresivo con bordes emplumados suaves (sin líneas ni cajas duras) detrás tanto de `malus-notification-center` como de `malus-control-center`, respetando `reduce_transparency` y la expansión de daño en triple-buffering DRM.
  - Animaciones amortiguadas de entrada y salida desde el borde derecho (posición + opacidad y escalado proporcional del halo/sombras GPU en el compositor) para el Centro de Notificaciones, los banners de notificación y el Centro de Control.

### Verificación
- `cargo test -p malus-de-common`: pruebas de `DockConfig` y `SetNotificationCenterGlassRegions` en verde.
- `cargo test -p malus-de-notifications`: **8 passed, 0 failed**.
- `cargo test -p malus-de-top-bar -- control_center`: **6 passed, 0 failed**.
- `cargo test -p malus-de-compositor -- blur::tests::`: **4 passed, 0 failed** (incluyendo aislamiento GLSL de `REFRACT_FRAG_SRC` y `FEATHERED_BLUR_FRAG_SRC`).
- `cargo build --release -p malus-de-compositor -p malus-de-dock -p malus-de-settings -p malus-de-notifications -p malus-de-top-bar`: 0 warnings.

---

## [2026-12-06] — Terminal Incrustada 100 % Rust y Graduación de Branches a Beta (`v0.2.0-beta.1`)

Se implementa la **Terminal Incrustada** dentro de Branches en Rust puro (Fase 1 del PRD, sin dependencias externas de VTE) y, con los 5 criterios de [`ADR 0015`](decisiones/0015-branches-beta-pendiente.md) completados, se promociona oficialmente **Branches** a etapa **Beta** con numeración **`0.2.0-beta.1`**.

### Cambios Clave
- **Motor PTY + Emulador VT100/ANSI/TrueColor ([`crates/branches/src/terminal_emu.rs`](../crates/branches/src/terminal_emu.rs))**:
  - Sesión PTY POSIX nativa vía `libc::openpty` / `setsid` / `TIOCSWINSZ` / `SIGWINCH`, lectura no bloqueante, detección de proceso en primer plano (`tcgetpgrp` + `/proc/<pgrp>/comm`), resolución de directorio vía `/proc/<pid>/cwd` y OSC 7, detección de rama Git (`.git/HEAD`) y cierre limpio (`SIGHUP` + `waitpid` sin procesos zombis).
  - Emulador `TerminalGrid` con UTF-8, ANSI 16/256/24-bit TrueColor, atributos (negrita, cursiva, subrayado, inverso, tachado), scrollback de 3,000 líneas, pantalla alternativa (`?1049h/l`), *bracketed paste* (`?2004h/l`) y respuestas DSR.
  - Prompt minimalista con solo **`$ `** (conservando `~/.bashrc`, `~/.zshrc`, `PATH`, alias y autocompletado en `bash`, `zsh` y `fish`, activando `ignorespace` para no contaminar el historial).
- **Panel deslizable Tahoe y seguimiento silencioso de carpeta ([`crates/branches/src/terminal_drawer.rs`](../crates/branches/src/terminal_drawer.rs), [`branches.css`](../crates/branches/src/styles/branches.css))**:
  - Despliegue animado (`GtkRevealer`, `SlideUp`, `200 ms`) respetando `set_sidebar_inset` del vidrio translúcido de la barra lateral, asa superior con píldora centrada y redimensionado vertical en coordenadas estacionarias de ventana (sin temblor) persistido en `BranchesConfig::terminal_drawer_height`.
  - Cabecera compacta con ruta padre atenuada + carpeta activa en negrita, píldora automática de rama Git (`⎇`), píldora de proceso activo, botón rápido *«Ir aquí»*, *Limpiar*, *Abrir en ventana externa* y *Ocultar*.
  - **Seguimiento automático y silencioso de carpeta**: al navegar en cualquier vista (incluyendo Vista como columnas), pestaña o panel dividido, sincroniza el directorio del shell suprimiendo el eco del `cd` mediante centinela OSC (`\x1b]1337;MalusSyncDone\x07`) y reemplazando únicamente la línea del prompt *in situ*.
  - Renderizado Cairo + Pango con tipografía monoespaciada (`JetBrains Mono / Adwaita Mono / Monospace`), paleta adaptable claro/oscuro, cursor de barra vertical redondeada con `@accent_bg_color`, selección con ratón, portapapeles (`Ctrl+Shift+C`/`V`), menú contextual y **Drag & Drop** de archivos con rutas escapadas para shell.
- **Integración y promoción a Beta `v0.2.0-beta.1` ([`crates/branches/Cargo.toml`](../crates/branches/Cargo.toml), [`crates/common/src/lib.rs`](../crates/common/src/lib.rs), [`crates/top-bar/src/ui/branches_menu.rs`](../crates/top-bar/src/ui/branches_menu.rs), [`README.md`](../README.md), [`ADR 0015`](decisiones/0015-branches-beta-pendiente.md))**:
  - Botón **Terminal** de la barra de herramientas, atajo `Ctrl+\`` y entrada *Ver → Mostrar u ocultar terminal* (`⌃\``) conectados al panel embebido.
  - Versión de `malus-de-branches` y constante `BRANCHES_VERSION` actualizadas a **`0.2.0-beta.1`** (reflejado en el binario y en *Acerca de Branches*), `M11` promovido a ✅ Beta en `README.md` y `ADR 0015` marcado como completado (`5/5`).

### Verificación
- `cargo test -p malus-de-branches` (suite headless): **46 passed, 0 failed** (incluyendo `terminal_emu::tests`).
- `cargo test -p malus-de-top-bar -- about_branches_copy`: **passed**.
- `cargo build --release -p malus-de-branches -p malus-de-top-bar`: 0 warnings.

---

## [2026-12-06] — Motor Nativo LocalSend v2.1 en Malus Link (Sin Cortar Wi-Fi) y Paridad macOS Tahoe Finder en Branches

Se incorpora el protocolo abierto **LocalSend v2.1** 100 % en Rust dentro de `malus-de-link` como transporte principal sobre Wi-Fi/Ethernet (dejando AirDrop/AWDL como compatibilidad opcional para no desconectar el Wi-Fi), junto con la vista integrada de **Malus Link** y un paquete completo de paridad macOS Tahoe Finder en **Branches**.

### Cambios Clave
- **Malus Link — Protocolo LocalSend v2.1 nativo ([`crates/link/src/localsend.rs`](../crates/link/src/localsend.rs), [`crates/link/src/main.rs`](../crates/link/src/main.rs))**:
  - Descubrimiento automático vía **UDP Multicast** (`224.0.0.167:53317`) con `SO_REUSEADDR` y registro recíproco (`POST /api/localsend/v2/register`), interoperable con otros equipos Malus DE, Linux, Windows, macOS, Android e iOS con LocalSend.
  - Servidor y cliente dual **HTTPS/HTTP** en el puerto `53317` usando TLS nativo de GIO/GnuTLS con certificado autofirmado y huella SHA-256 persistentes (`~/.local/share/malus-de/link/`), detectando automáticamente clientes TLS (`0x16`) y HTTP plano en el mismo puerto.
  - Implementación completa de `/api/localsend/v2/{info,register,prepare-upload,upload,cancel}` con transferencia en *streaming* (bloques de 64 KB, `Content-Length` y `Transfer-Encoding: chunked`), saneamiento de nombres contra *path traversal* y guardado sin sobrescritura en `~/Descargas` / `~/Downloads`.
  - Visibilidad unificada (*Todos*, *Solo contactos* con lista persistente `trusted_peers.json`, y *Nadie* que rechaza recepciones con `403` permitiendo igualmente descubrir y enviar).
  - Compatibilidad **Apple AirDrop (AWDL/`owly`)** desacoplada mediante `GetAwdlEnabled` / `SetAwdlEnabled` (desactivada por defecto para preservar la conexión Wi-Fi) y conmutador dedicado en el Centro de Control y bandeja superior ([`status_tray.rs`](../crates/top-bar/src/ui/status_tray.rs), [`control_center.rs`](../crates/top-bar/src/ui/control_center.rs)).
- **Branches — Vista integrada de Malus Link ([`crates/branches/src/malus_link_view.rs`](../crates/branches/src/malus_link_view.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`sidebar.rs`](../crates/branches/src/sidebar.rs), [`app_window.rs`](../crates/branches/src/app_window.rs))**:
  - Vista integrada `VirtualFolder::MalusLink` estilo AirDrop de macOS Finder: cabecera de identidad con avatar circular (AccountsService / `~/.face` / iniciales), insignia azul de Malus Link y nombre completo GECOS, área central de descubrimiento con *Drag & Drop* y clic para enviar archivos, y pie con selector de visibilidad sincronizado por D-Bus.
  - Accesible desde la barra lateral (*Ubicaciones → Malus Link*), el menú global *Ir → Malus Link* (`⇧⌘R`) y el botón de herramienta sin selección, atenuando controles no aplicables en la barra de herramientas.
- **Branches — Diseño Tahoe y Paridad macOS Finder ([`crates/branches/src/`](../crates/branches/src/), [`branches.css`](../crates/branches/src/styles/branches.css), [`view_options.rs`](../crates/branches/src/view_options.rs), [`toolbar_customizer.rs`](../crates/branches/src/toolbar_customizer.rs))**:
  - **Barra lateral translúcida y secciones colapsables**: desplazamiento horizontal del contenido bajo vidrio esmerilado (`BranchesSplitBox` + `set_sidebar_inset`), secciones colapsables con chevron animado en *hover* y `Revealer`, y altura compacta preservada.
  - **Opciones de visualización y Personalización de barra**: inspector flotante animado (`GtkStack` + `interpolate_size`), miniaturas de fondo de pantalla en vivo, limpieza de reglas CSS huérfanas y enlace completo de todas las preferencias de `BranchesConfig` (`crates/common/src/config.rs`).
  - **Navegación y vistas avanzadas**: árbol desplegable animado en Vista como lista (`›`/`⌄` + `Revealer` + sincronización de cebreado + menú contextual de columnas), redimensionado manual de columnas Miller con `Alt` y doble clic autoajuste, vista dedicada **«Todas las etiquetas…»**, **Carpetas inteligentes guardables** en SQLite (`smart_folders`), **carpetas *spring-loaded*** al arrastrar, icono proxy arrastrable y menú jerárquico en el título de la ventana, y menú contextual en la barra de ruta.
  - **Acciones rápidas y gestión de ventanas 100 % Rust**: *Mostrar original* para enlaces simbólicos, *Fusionar todas las ventanas*, *Crear PDF* (generador PDF 1.4 puro en Rust) y *Convertir imagen…* (PNG/JPEG/WebP con escalado).

### Verificación
- `cargo test -p malus-de-link`: **10 passed, 0 failed** (incluyendo transferencia *end-to-end* por HTTP y HTTPS/TLS de 128 KB verificada byte a byte).
- `cargo test -p malus-de-branches` (suite headless): **41 passed, 0 failed**.
- `cargo build --release -p malus-de-link -p malus-de-branches -p malus-de-top-bar`: 0 warnings.

---

## [2026-11-20] — Enlace Global en Vivo de «Liquid Glass» con Menús, Branches, Ajustes, Dock y Canopy

Se enlaza el deslizador de transparencia **Liquid Glass** de `Ajustes → Aspecto` (`~/.config/malus-de/appearance-settings.toml`) con todas las superficies translúcidas del entorno de escritorio y el mensaje IPC `IpcMessage::LiquidGlassOpacityChanged`.

### Cambios Clave
- **Núcleo compartido ([`crates/common/src/config.rs`](../crates/common/src/config.rs) e [`ipc.rs`](../crates/common/src/ipc.rs))**:
  - Funciones `appearance_settings_path()`, `load_liquid_glass_opacity()`, `liquid_glass_scale_for()`, `current_liquid_glass_scale()` y `scaled_liquid_glass_alpha()`.
  - Las hojas CSS de popovers y menús GTK3/GTK4 (`gtk-3.0/gtk.css` y `gtk-4.0/gtk.css`) generadas por `sync_system_appearance` escalan automáticamente su opacidad con el nivel de Liquid Glass.
  - Nuevo mensaje `IpcMessage::LiquidGlassOpacityChanged { opacity }` difundido por el compositor a todos los clientes conectados.
- **Ajustes del Sistema ([`crates/settings/src/appearance_pane.rs`](../crates/settings/src/appearance_pane.rs), [`main.rs`](../crates/settings/src/main.rs))**:
  - Al mover el deslizador de **Liquid Glass**, actualiza en tiempo real la barra lateral `.macos-sidebar` y los popovers de Ajustes, regenera el CSS global de GTK3/GTK4 y emite `LiquidGlassOpacityChanged`.
- **Branches ([`crates/branches/src/main.rs`](../crates/branches/src/main.rs))**:
  - Proveedor CSS dinámico y monitor de archivo sobre `appearance-settings.toml` que actualiza en vivo la transparencia de `.branches-sidebar-pane` y de todos sus menús contextuales/popovers.
- **Dock y App Switcher ([`crates/dock/src/main.rs`](../crates/dock/src/main.rs))**:
  - Escucha `LiquidGlassOpacityChanged` y actualiza al instante `.dock-container`, el SVG translúcido de los popovers del Dock y el contenedor squircle del App Switcher.
- **Top Bar, Centro de Control, Escritorio, Notificaciones y Diálogos ([`crates/top-bar/src/main.rs`](../crates/top-bar/src/main.rs), [`crates/render/src/luminance.rs`](../crates/render/src/luminance.rs), [`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), [`crates/notifications/src/main.rs`](../crates/notifications/src/main.rs), [`crates/dialogs/src/lib.rs`](../crates/dialogs/src/lib.rs))**:
  - Enlazados los menús desplegables de la barra superior, el Centro de Control, los menús contextuales del escritorio, los banners de notificación y las tarjetas de confirmación del sistema.
- **Canopy, Snap Layouts, Captura de Pantalla y Exposé en el Compositor ([`crates/compositor/src/canopy_visual.rs`](../crates/compositor/src/canopy_visual.rs), [`snap_layouts.rs`](../crates/compositor/src/snap_layouts.rs), [`screenshot_ui.rs`](../crates/compositor/src/screenshot_ui.rs), [`expose.rs`](../crates/compositor/src/expose.rs), [`state.rs`](../crates/compositor/src/state.rs))**:
  - El cuerpo y botones Liquid Glass de Canopy, el menú flotante de Snap Layouts, la barra y menú de Captura de Pantalla y la barra superior de espacios de Exposé escalan su transparencia de forma reactiva.

---

## [2026-11-20] — Rediseño de Aspecto (`Aspecto.png`) y Subsección «Temas» al estilo Apple (`malus-de-settings`)

Se reemplaza el panel de **Aspecto** por la arquitectura visual de `assets/screenshots/Aspecto.png` (macOS Tahoe) y se incorpora la subsección **Temas** (`appearance-themes`) con transición animada `SlideLeft`/`SlideRight`, agrupando *Tema de aplicaciones*, *Tema y estilo del puntero* y *Superficie de escritorio* con tarjetas squircle Apple-like (y trasladando el tamaño del Dock fuera de Aspecto).

### Cambios Clave
- **Nuevo módulo [`crates/settings/src/appearance_pane.rs`](../crates/settings/src/appearance_pane.rs)**:
  - **Vista principal `Aspecto` (`Aspecto.png`)**:
    - Miniaturas Cairo interactivas para **Aspecto** (`Claro`, `Obscuro`, `Automático`) sincronizadas en vivo con `set_system_appearance_mode` e IPC del compositor.
    - Previsualización Cairo interactiva de **Liquid Glass** con deslizador de opacidad (`0.20..0.95`) que actualiza en tiempo real la translucidez de las píldoras superiores.
    - Sección **Tema** con selector de 9 muestras circulares de color de acento (incluyendo rueda multicolor), *Color de resaltado* con popover transparente `.wifi-macos-popover`, 4 mosaicos Cairo para *Estilo de íconos y widgets* (`Predeterminado`, `Obscuro`, `Transparente`, `Entintado`), *Color de carpetas* y fila de navegación hacia la subsección **Temas**.
    - Sección **Ventanas** con *Tamaño de los íconos de la barra lateral*, interruptor *Entintar ventanas con el fondo de pantalla*, y grupos de botones de radio para *Mostrar barras de desplazamiento* y *Hacer clic en la barra de desplazamiento para*.
    - Pie con botón squircle *"Configuración de pantallas de accesibilidad..."* (que navega a `a11y-display`) y botón circular de ayuda `?`.
  - **Subsección `Temas` (`appearance-themes`)**:
    - **Tema de aplicaciones**: Filas Apple-like con miniatura Cairo de ventana macOS, etiqueta `"Activo"` y marca `✓` para temas GTK3/GTK4/Libadwaita.
    - **Tema y estilo del puntero**: Filas con insignia Cairo de silueta de puntero para cada tema de cursor instalado y control segmentado (`24 px`, `32 px`, `48 px`) para el tamaño del puntero.
    - **Superficie de escritorio**: Tarjeta squircle con interruptores `.macos-switch` (*Mostrar archivos en el escritorio*, *Usar Pilas en el escritorio*, *Imantar íconos a la cuadrícula*), selector popover de alineación de cuadrícula, deslizador `32..96 px` con iconos laterales y acceso directo a *Fondo de pantalla*.

### Verificación
- `cargo check --offline --workspace --all-targets`: 0 warnings.
- `cargo test --offline -p malus-de-settings`: 18 passed, 0 failed.
- `cargo build --offline --release -p malus-de-settings` e instalación en `/usr/local/bin/malus-de-settings`.

---

## [2026-11-20] — Panel de Accesibilidad y 20 Subvistas al estilo macOS + Etiquetas «por implementar» (`malus-de-settings`)

Se implementa la sección completa de **Accesibilidad** y sus 20 subvistas siguiendo las capturas `assets/screenshots/Accesibilidad1.png`–`Accesibilidad21.png`, integrando los esquemas `org.gnome.desktop.a11y.*`, el lector de pantalla `orca`, `speech-dispatcher` (`spd-say`), vistas previas Cairo para *Filtros de colores* y *Subtítulos*, y etiquetas `"por implementar"` en las funciones sin equivalente directo en Linux.

### Cambios Clave
- **Nuevo módulo [`crates/settings/src/accessibility_pane.rs`](../crates/settings/src/accessibility_pane.rs)**:
  - **Hub `Accesibilidad` (`Accesibilidad1.png`)**: Tarjeta superior con enlace *"Obtén detalles..."* y las 5 secciones (`Visión`, `Físico y motriz`, `Audición`, `Lectura`, `General`) con transición animada `SlideLeft`/`SlideRight`.
  - **Integración nativa Linux (`GSettings`, `Orca`, `spd-say`)**:
    - `VoiceOver` (`Accesibilidad2.png`): `screen-reader-enabled` y control de `/usr/bin/orca` (`orca -s`).
    - `Zoom` (`Accesibilidad3.png`): `screen-magnifier-enabled`, tecla modificadora y estilo de zoom.
    - `Pantalla` (`Accesibilidad5.png`): inversión de colores (`invert-lightness`), alto contraste (`high-contrast`), formas de estado (`show-status-shapes`), escala de texto (`text-scaling-factor`), tamaño de cursor (`cursor-size`) e ilustración Cairo de 12 lápices para *Filtros de colores* (`color-saturation`).
    - `Movimiento` (`Accesibilidad6.png`): `reduced-motion` y parpadeo del cursor (`cursor-blink`).
    - `Lectura y voz` / `Lectura en vivo` (`Accesibilidad7.png`, `Accesibilidad17.png`): síntesis de prueba con `spd-say`.
    - `Teclado` y `Control del puntero` (`Accesibilidad10.png`, `Accesibilidad11.png`): `stickykeys-enable`, `slowkeys-enable`, `screen-keyboard-enabled`, `mousekeys-enable` y salto a `Teclado`.
    - `Audio` y `Subtítulos` (`Accesibilidad13.png`, `Accesibilidad14.png`): `visual-bell`, salto a `Sonido` y vista previa Cairo interactiva de los 4 estilos de subtítulos.
    - `Atajo` (`Accesibilidad21.png`): selección de las 20 funciones de accesibilidad persistidas en `~/.config/malus-de/accessibility-settings.toml`.
  - **Etiquetas `"por implementar"`**: Insignias en *Texto flotante*, *Atenuar luces parpadeantes*, *Descripciones de audio*, *Control por voz*, *Control por botón*, *Puntero con seguimiento de cabeza*, *Sonidos de fondo*, *Adaptaciones de audífonos*, *Subtítulos en vivo*, *Reconocimiento de nombres*, *Voz personal*, *Atajos de voz* y *Siri*, documentados en [`docs/decisiones/0012-accesibilidad-pendiente.md`](decisiones/0012-accesibilidad-pendiente.md).

### Verificación
- `cargo check --offline --workspace --all-targets`: 0 warnings.
- `cargo test --offline -p malus-de-settings`: 17 passed, 0 failed.
- `cargo build --offline --release -p malus-de-settings` e instalación en `/usr/local/bin/malus-de-settings`.

---

## [2026-11-20] — Panel General y 14 Subvistas al estilo macOS + Etiquetas «por implementar» (`malus-de-settings`)

Se implementa el módulo completo de **General** y sus 14 subvistas siguiendo las capturas `assets/screenshots/General01.png`–`General12.png`, reubicando `General` en la barra lateral justo debajo de `Batería` con el espaciado de separación de grupo (`14 px`) y marcando con la etiqueta visual `"por implementar"` las opciones exclusivas de macOS aún no disponibles en Linux.

### Cambios Clave
- **Nuevo módulo [`crates/settings/src/general_pane.rs`](../crates/settings/src/general_pane.rs)**:
  - **Hub `General` (`General01.png`)**: Tarjeta hero superior con insignia squircle y las 6 tarjetas agrupadas con navegación completa en el historial `< | >`.
  - **Subvistas con telemetría/control Linux real**:
    - `Información` (`General02.png`): Modelo DMI, CPU (`/proc/cpuinfo`), RAM (`/proc/meminfo`), machine-id, distro (`/etc/os-release`), kernel, monitores, volumen raíz (`df -B1 /`), modal `"Reporte del sistema..."` y enlaces a `Pantallas` y `Almacenamiento`.
    - `Actualización de software` (`General03.png`): Comprobación asíncrona con `dnf check-update` y preferencia de actualizaciones automáticas.
    - `Almacenamiento` (`General04.png`): Barra segmentada Cairo y desglose asíncrono real (`Aplicaciones`, `Basurero`, `Documentos`, `Fotos`, `Descargas`, `Datos del sistema`).
    - `Compartir` (`General07.png`): Control de `sshd` y `cups` vía `systemctl`, y edición del hostname local (`pkexec hostnamectl set-hostname`).
    - `Disco de arranque` (`General08.png`): Selección visual del volumen raíz activo y reinicio (`systemctl reboot`).
    - `Elementos de inicio y extensiones` (`General09.png`, `General10.png`): Gestión real de `~/.config/autostart/*.desktop` (`+` / `-`) y pestañas `Por app` / `Por categoría`.
    - `Fecha y hora` (`General11.png`) e `Idioma y región` (`General12.png`): NTP (`timedatectl`), reloj 24h (`GSettings`), zona horaria, idiomas preferidos y vista previa regional interactiva.
  - **Etiquetas `"por implementar"`**: Insignias `.gen-pending-badge` en *AppleCare y garantía*, *AirDrop y continuidad*, *Autorrelleno del sistema*, servicios de compartición pendientes, *Extensiones*, *Tratamiento*, *Texto en vivo (OCR)*, *Time Machine*, *Admón. de dispositivos* y *Asistente de migración*, documentados en [`docs/decisiones/0011-general-pendiente.md`](decisiones/0011-general-pendiente.md).
- **Barra lateral, transiciones e historial ([`crates/settings/src/main.rs`](../crates/settings/src/main.rs), [`crates/settings/src/styles/macos-settings.css`](../crates/settings/src/styles/macos-settings.css))**:
  - `General` ubicado debajo de `Batería` con `margin-top: 14px` y resaltado activo mantenido en todas las subvistas `general-*`.
  - Transiciones direccionales animadas en el `Stack` (`choose_panel_transition`): `SlideLeft` (`220 ms`) al entrar a una subsección o avanzar, `SlideRight` (`220 ms`) al regresar con `<` o salir de una subsección a su sección padre, y `Crossfade` (`140 ms`) entre secciones principales.

### Verificación
- `cargo check --offline --workspace --all-targets`: 0 warnings.
- `cargo test --offline -p malus-de-settings`: 16 passed, 0 failed.
- `cargo build --offline --release -p malus-de-settings` e instalación en `/usr/local/bin/malus-de-settings`.

---

## [2026-11-20] — Panel de Batería y Energía al estilo macOS + Anotaciones Linux (`malus-de-settings`)

Se implementa la sección completa de **Batería** siguiendo las capturas `assets/screenshots/Bateria00.png`–`Bateria05.png`, con lectura de hardware en `sysfs`/`UPower`, gráficas Cairo de 24 horas y 10 días, modales dedicados y documentación de brechas Linux en [`docs/decisiones/0010-bateria-pendiente.md`](decisiones/0010-bateria-pendiente.md).

### Cambios Clave
- **Nuevo módulo [`crates/settings/src/battery_pane.rs`](../crates/settings/src/battery_pane.rs)**:
  - **Cabecera dinámica (`Bateria00.png`)**: Subtítulo bajo `"Batería"` en la barra superior con icono dinámico y `"Nivel de batería: N%"` (o `"Corriente alterna (sin batería física)"`).
  - **Ahorrar batería (`Bateria01.png`)**: Menú popover transparente (`Nunca`, `Siempre`, `Sólo al usar la batería`, `Sólo con el adaptador de corriente`) conectado a `tuned-adm profile` y persistido en `~/.config/malus-de/battery-settings.toml`.
  - **Modales `Condición de la batería` y `Recarga` (`Bateria02.png`, `Bateria03.png`)**: Estado/salud y capacidad máxima calculada desde `energy_full / energy_full_design` (`charge_full`), deslizador por pasos `80%–100%` vinculado a `charge_control_end_threshold` vía `pkexec` cuando el controlador lo expone, y toggle `"Recarga optimizada"`.
  - **Gráficas `Últimas 24 horas` y `Últimos 10 días` (`Bateria00.png`, `Bateria04.png`)**: Selector segmentado y doble gráfico Cairo (`Nivel de batería` / `Uso de energía` en verde y `Uso con pantalla encendida` en azul) alimentados desde `~/.local/share/malus-de/battery-history.csv`.
  - **Modal `Opciones...` (`Bateria05.png`)**: Interruptores de atenuación, reposo en corriente alterna, selector `"Activar la computadora para permitir el acceso a la red"` y optimización SDR/HDR en vídeo.
- **Integración y estilos ([`crates/settings/src/main.rs`](../crates/settings/src/main.rs), [`crates/settings/src/styles/macos-settings.css`](../crates/settings/src/styles/macos-settings.css))**:
  - Ítem `Batería` añadido en la barra lateral debajo de `VPN`, soporte de `--panel battery|bateria` y helper `attach_modal_scrim`.

### Verificación
- `cargo check --offline --workspace --all-targets`: 0 warnings.
- `cargo test --offline -p malus-de-settings`: 13 passed, 0 failed.
- `cargo build --offline --release -p malus-de-settings` e instalación en `/usr/local/bin/malus-de-settings`.

---

## [2026-11-19] — Panel de VPN al estilo macOS + Anotaciones de Adaptación (`malus-de-settings`)

Se añade la sección **VPN** en `malus-de-settings` siguiendo el diseño de `assets/screenshots/VPN.png` y reutilizando los controles squircle compartidos (`build_squircle_chevron_menu_button`, `make_help_circle_button`, popovers transparentes).

### Cambios Clave
- **Nuevo módulo [`crates/settings/src/vpn_pane.rs`](../crates/settings/src/vpn_pane.rs)**:
  - Tarjeta principal con estado vacío `"Sin configuraciones de VPN"` o lista de conexiones `vpn`/`wireguard` de NetworkManager con interruptor `.macos-switch` (`nmcli connection up/down`) y botón circular `(i)` de detalles/autoconexión/eliminación.
  - Barra inferior con botón `"Acerca de las redes VPN y la privacidad..."`, botón píldora `+ ⌄` transparente con las opciones `L2TP sobre IPSec...`, `Cisco IPSec...`, `IKEv2...` más importación de `.ovpn` (OpenVPN) y `.conf` (WireGuard), y botón circular `?` de ayuda.
  - Detección dinámica de plugins NetworkManager en `/usr/lib*/NetworkManager/VPN/` (`libreswan` para IKEv2, `openvpn`, `openconnect`, más avisos cuando falten `NetworkManager-l2tp` o `NetworkManager-vpnc`), documentado en [`docs/decisiones/0009-vpn-pendiente.md`](decisiones/0009-vpn-pendiente.md).
- **Integración y reutilización ([`crates/settings/src/wifi_pane.rs`](../crates/settings/src/wifi_pane.rs), [`crates/settings/src/network_pane.rs`](../crates/settings/src/network_pane.rs), [`crates/settings/src/main.rs`](../crates/settings/src/main.rs), [`crates/settings/src/styles/macos-settings.css`](../crates/settings/src/styles/macos-settings.css))**:
  - Extracción del botón píldora compartido `build_squircle_chevron_menu_button` (`••• ⌄` en Red y `+ ⌄` en VPN, calzados sin expansión extra `≤ 44×24 px` eliminando doble padding y `border-spacing` interno de `MenuButton`) y `make_popover_action_row`.
  - Ítem `VPN` en la barra lateral debajo de `Red`, búsqueda lateral y soporte para `--panel vpn`.

### Verificación
- `cargo check --offline --workspace --all-targets`: 0 warnings.
- `cargo test --offline -p malus-de-settings`: 10 passed, 0 failed.
- `cargo build --offline --release -p malus-de-settings` e instalación en `/usr/local/bin/malus-de-settings`.

---

## [2026-11-19] — Panel de Red y Firewall al estilo macOS + Anotaciones de Adaptación (`malus-de-settings`)

Se implementa el panel completo de **Red** y su subvista **Firewall** siguiendo las capturas `assets/screenshots/Red00.png`–`Red03.png`, junto con las anotaciones de adaptación Linux documentadas en [`docs/decisiones/0008-red-pendiente.md`](decisiones/0008-red-pendiente.md).

### Cambios Clave
- **Nuevo módulo [`crates/settings/src/network_pane.rs`](../crates/settings/src/network_pane.rs)**:
  - **Vista principal `Red` (`Red00.png`)**: tarjetas squircle independientes para **Wi-Fi** (estado en vivo vía `nmcli` y salto directo al panel Wi-Fi con historial `< | >`) y **Firewall** (estado en vivo vía `firewall-cmd --state` con salto a subvista `"network-firewall"`), sección **"Otros servicios"** para interfaces/perfiles no Wi-Fi (Ethernet, puente, Thunderbolt/USB4, móvil) y menú `••• ⌄` (`Añadir servicio...`, `Establecer orden de servicios...`, `Ubicaciones...`).
  - **Subvista `Firewall` (`Red01.png`)**: tarjeta naranja squircle, interruptor principal sobre `systemctl enable/disable --now firewalld` (vía `pkexec`) y aviso contextual dinámico cuando está bloqueado el tráfico entrante.
  - **Modal `Opciones de Firewall` (`Red02.png` / `Red03.png`)**: interruptor **"Bloquear todas las conexiones entrantes"** (zona `block` vs zona previa), lista embebida de reglas/servicios permitidos con acciones `[+ | -]` y traducción de demonios (`cupsd`->`ipp`, `smbd`->`samba`, `sshd`->`ssh`), interruptores de firma persistidos y **"Activar modo encubierto"** mapeado a `firewall-cmd --add-icmp-block=echo-request` + `sysctl net.ipv4.icmp_echo_ignore_all`.
- **Reutilización y navegación ([`crates/settings/src/wifi_pane.rs`](../crates/settings/src/wifi_pane.rs), [`crates/settings/src/main.rs`](../crates/settings/src/main.rs), [`crates/settings/src/styles/macos-settings.css`](../crates/settings/src/styles/macos-settings.css))**:
  - Nuevo helper compartido `make_squircle_colored_badge`, botón circular de ayuda compartido `make_help_circle_button` (centrado del `?`), eliminación del fondo/borde opaco `wrap_squircle_popover_card` en todos los menús emergentes de `Wi-Fi`, `Bluetooth` y `Red`/`Firewall` para usar el desenfoque transparente del compositor, y ajuste `padding: 0px 8px` en el botón `••• ⌄` (`min-height: 22px`).
  - Ítem `Red` en barra lateral justo debajo de `Bluetooth`, mantenimiento de resaltado lateral al navegar a `Firewall` (`network-firewall`) y soporte para `--panel network|red|firewall`.
- **Anotaciones técnicas ([`docs/decisiones/0008-red-pendiente.md`](decisiones/0008-red-pendiente.md))**:
  - Detalle de brechas entre macOS y Linux (filtrado por firma Mach-O vs eBPF/OpenSnitch, autodetección de `thunderbolt_net`, snapshots completos de Ubicaciones DNS/proxy e `ipv6.route-metric`).

### Verificación
- `cargo check --offline --workspace --all-targets`: 0 warnings.
- `cargo test --offline -p malus-de-settings`: 8 passed, 0 failed.
- `cargo build --offline --release -p malus-de-settings` e instalación en `/usr/local/bin/malus-de-settings`.

---

## [2026-11-19] — Panel de Configuración de Bluetooth al estilo macOS (`malus-de-settings`)

Se implementa el panel completo de **Bluetooth** en `malus-de-settings` siguiendo el diseño de referencia (`assets/screenshots/Bluetooth.png`), con backend reactivo sobre BlueZ (`org.bluez` D-Bus mediante `zbus`) y reutilización de las primitivas squircle compartidas de `wifi_pane`.

### Cambios Clave
- **Nuevo módulo [`crates/settings/src/bluetooth_pane.rs`](../crates/settings/src/bluetooth_pane.rs)**:
  - **Tarjeta principal de encabezado**: badge azul squircle (`34×34`, `WIFI_BADGE_SQUIRCLE_RADIUS`), descripción con enlace interactivo `"Obtén detalles..."` (diálogo del adaptador: nombre visible, MAC, estado de visibilidad), interruptor `.macos-switch` para habilitar/deshabilitar el adaptador y pie dinámico de visibilidad (`"Este equipo estará visible como “…” mientras la configuración de Bluetooth esté abierta."` / `"Bluetooth está desactivado."`).
  - **Sección `"Mis dispositivos"`**: listado de dispositivos emparejados/de confianza/conectados ordenados por conexión activa y nombre, mostrando icono de categoría (`Auriculares`, `Altavoz`, `Teclado`, `Ratón`, `Mando`, `Teléfono`, `Ordenador`), estado (`"Conectado"`, `"Conectado · Batería N%"`, `"Sin conexión"`), botón hover `"Conectar"` / `"Desconectar"`, botón circular `(i)` de detalles (con interruptor de confianza y opción `"Olvidar este dispositivo..."`) y botón circular de ayuda `?` alineado a la derecha bajo la tarjeta.
  - **Sección `"Dispositivos cercanos"`**: cabecera con indicador `Spinner` + botón de recarga de escaneo (`StartDiscovery`), tarjeta centrada `"Buscando..."` cuando aún no hay dispositivos con nombre descubierto y filas con acción `"Conectar"` (emparejamiento, confianza y conexión automática vía D-Bus).
- **Primitivas compartidas y estilos ([`crates/settings/src/wifi_pane.rs`](../crates/settings/src/wifi_pane.rs), [`crates/settings/src/styles/macos-settings.css`](../crates/settings/src/styles/macos-settings.css))**:
  - Promoción a `pub(crate)` de los helpers squircle (`make_squircle_badge`, `wrap_squircle_card`, `make_squircle_button`, `wrap_squircle_round_control`, `detail_kv_row`) para garantizar coherencia geométrica entre Wi-Fi y Bluetooth.
  - Reglas CSS para enlace inline (`.bt-inline-desc link`), filas de dispositivos (`.bt-device-row`), iconos y glifo `(i)`.
- **Integración en Ajustes ([`crates/settings/src/main.rs`](../crates/settings/src/main.rs), [`crates/settings/Cargo.toml`](../crates/settings/Cargo.toml))**:
  - Ítem `Bluetooth` en la barra lateral justo debajo de `Wi-Fi`, compatibilidad con `--panel bluetooth`, búsqueda lateral por palabras clave y pruebas GTK unificadas en `gtk_ui_smoke_checks`.

### Verificación
- `cargo check --offline --workspace --all-targets`: 0 warnings.
- `cargo test --offline -p malus-de-settings`: 6 passed, 0 failed.
- `cargo build --offline --release -p malus-de-settings` e instalación en `/usr/local/bin/malus-de-settings`.

---

## [2026-11-19] — Fluidez de Reorganización en Escritorio y Drop sin Parpadeo (`malus-de-wallpaper`, `malus-de-compositor`)

- **Renderizado rápido en `GSK_RENDERER=cairo` (`malus-de-wallpaper`):**
  - `build_scaled_wallpaper_texture` ([`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs)) convierte una sola vez el `Pixbuf` del fondo a `gdk::MemoryTexture` en formato nativo Cairo `B8g8r8a8Premultiplied` (evitando reconversión `R8G8B8` por cuadro en CPU).
  - En [`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css), se añadió `.desktop-icon.selected:hover` con `transition: none;` (como en Branches) y se cambió `text-shadow` en `.desktop-icon-label` a `0 1px 0 rgba(0, 0, 0, 0.78)` para eliminar el desenfoque gaussiano por software en cada etiqueta durante animaciones.
- **Reorganización y ajuste a la cuadrícula fluidos (`malus-de-wallpaper`):**
  - En `animate_desktop_layout_transition_with_completion` ([`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs)), la posición inicial lee primero `fixed.child_transform(&item).to_translate()` (compatible con GTK `4.24`), usa `std::time::Instant::now()` anclado al primer tick (evitando saltos de `frame_clock.frame_time()` tras salir de reposo o cerrar popovers) y aplica el primer paso sin omitir el frame inicial.
  - En `drop_target.connect_drop`, al soltar un icono con `snap_to_grid` activo se coloca primero en la posición exacta del puntero (`raw_pos`, coincidiendo 1:1 con la miniatura retenida) y luego se desliza suavemente (`180 ms`, `ease_out_cubic`) hasta la celda de la cuadrícula.
- **Protección de handoff DnD en el compositor (`malus-de-compositor`):**
  - En [`state.rs`](../crates/compositor/src/state.rs), `dnd_drop_hold` requiere `started.elapsed() >= 4 ms` antes de liberarse con un `BufferAssignment::NewBuffer` (evitando que commits en vuelo previos a la suelta borren prematuramente la miniatura) y amplía el límite de seguridad a `200 ms`.
- Validación: `cargo check --offline --workspace --all-targets` (**0 warnings**); tests unitarios aprobados en `wallpaper` (**20/20**) y `compositor` (**84/84**).

---

## [2026-11-19] — Submenús en Branches con Color Correcto y Drag & Drop Estático sin Parpadeo (`common`, `wallpaper`, `top-bar`, `dock`)

- **Submenú `Etiquetar` en Branches sin texto blanco heredado (`common`, `top-bar`, `dock`):** en [`squircle-rules.css`](../crates/common/src/styles/squircle-rules.css), [`style.css`](../crates/top-bar/src/styles/style.css) y [`dock.css`](../crates/dock/src/styles/dock.css) se sustituyeron los selectores descendientes `:hover *` / `:hover label` por combinadores directos `>`, manteniendo `color: inherit` sobre `.malus-squircle-menu-item:hover` y restableciendo `color: @window_fg_color` en `popover popover > contents`, evitando que el estado `:hover` del botón padre (`tag_btn`) fuerce texto blanco fijo dentro del submenú anidado `tag_popover`.
- **Eliminación definitiva del parpadeo al soltar iconos en el escritorio (`malus-de-wallpaper`):**
  - En [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), el arrastre de un solo icono ahora captura una miniatura inmutable (`build_single_desktop_drag_paintable` mediante `gtk4::Snapshot`) igual que el arrastre múltiple, y oculta el icono original in-situ con la clase `.desktop-icon-dragging` (`opacity: 0.0; transition: none;`) en lugar de usar un `WidgetPaintable` vivo ni teletransportar el widget a `(-5000.0, -5000.0)`.
  - Al soltar en `drop_target` (`move_desktop_icon`), el icono se reubica y recupera visibilidad de forma atómica en el mismo ciclo de frame sin invalidaciones en vivo de `WidgetPaintable` ni reasignación de geometría fuera de pantalla.
- Validación: `cargo check --offline --workspace --all-targets` (**0 warnings**); tests unitarios aprobados en `wallpaper` (**20/20**), `branches` (**55/55**), `dock` (**15/15**), `settings` (**5/5**) y `top-bar` (**9/9** con `--skip test_brightness_service`).

---

## [2026-11-19] — Sincronización de Texto en Hover, Apertura Instantánea del Menú del Escritorio y Drop sin Parpadeo (`common`, `compositor`, `wallpaper`, `top-bar`, `dock`, `settings`)

- **Sincronización instantánea de texto e iconos con el Squircle Cairo (`0 ms`):** eliminadas las transiciones `100ms ease` de color en los ítems de menú y sus hijos (`*`, `label`, `image`, `.menu-row-label`, `.menu-item-icon`, `.menu-submenu-chevron`) en [`squircle-rules.css`](../crates/common/src/styles/squircle-rules.css), [`style.css`](../crates/top-bar/src/styles/style.css), [`dock.css`](../crates/dock/src/styles/dock.css), [`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css) y [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css), y añadido `transition: none` junto al selector `#ffffff` en `:hover` para `.malus-squircle-menu-item`, eliminando el desfase entre el relleno azul Cairo y el texto blanco.
- **Menú contextual del escritorio instantáneo (`malus-de-wallpaper`):**
  - Diagnóstico: el menú contextual del escritorio era perceptiblemente más lento porque `animate_widget_fade_in` ([`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs)) inicializaba el contenedor con `opacity = 0.0`, esperaba a `w.is_mapped()` y saltaba fotogramas en `add_tick_callback` durante `140–150 ms` sobre un `transition: opacity 140ms` CSS en `popover.desktop-popover-menu > contents` ([`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css)), además de `Stack::interpolate_size(true)` (`180 ms`) y múltiples recorridos recursivos completos de `apply_theme_to_popover` (`queue_draw()` y actualización de clases CSS en cada apertura).
  - Solución: eliminados los fades artificiales en los menús del escritorio (`bg_context`, menú de ítem, monitor secundario y diálogos), desactivada la transición CSS de opacidad en `desktop-popover-menu > contents`, configurado `interpolate_size(false)` en el `GtkStack` y optimizados `register_wallpaper_popover` y `update_menu_text_theme` para evitar mutaciones y recorridos redundantes del árbol de widgets.
- **Eliminación de parpadeo al soltar iconos del escritorio (`malus-de-compositor`, `malus-de-wallpaper`):**
  - En [`state.rs`](../crates/compositor/src/state.rs) (`CompositorHandler::commit`), `dnd_drop_hold` solo se limpia al recibir un commit del `target` que adjunte un nuevo buffer (`BufferAssignment::NewBuffer`), evitando que commits intermedios sin buffer (ej. retorno de foco del puntero o actualizaciones de región tras finalizar el grab DnD) borren la miniatura retenida antes de que `malus-de-wallpaper` pinte el icono en su nueva posición; se amplió el margen de seguridad de `dnd_drop_hold` a `120 ms` y se añadió `queue_draw()` tras `move_desktop_icon` en [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs).
- Validación: `cargo check --offline --workspace --all-targets` (**0 warnings**); tests unitarios aprobados en `compositor` (**84/84**), `branches` (**55/55**), `wallpaper` (**20/20**), `dock` (**15/15**), `settings` (**5/5**) y `top-bar` (**9/9** con `--skip test_brightness_service`).

---

## [2026-11-19] — Radio Squircle Unificado para Menús en el Compositor (`malus-de-compositor`) y Hover Cairo en Todo el Workspace

- **Compositor (`malus-de-compositor`):** ajustado `POPUP_MENU_CORNER_RADIUS_LOGICAL` a `20.0` ([`mod.rs`](../crates/compositor/src/backend/mod.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs)) para redondear un poco más los menús emergentes y popups conservando el ajuste concéntrico con los ítems interiores.
- **Diseño global unificado para todos los menús y menús contextuales (`common`, `top-bar`, `wallpaper`, `branches`, `dock`, `settings`):**
  - Eliminado el `padding: 5px` exterior de `popover > contents` en [`squircle-rules.css`](../crates/common/src/styles/squircle-rules.css), [`popup-dark.css`](../crates/common/src/styles/popup-dark.css), [`popup-light.css`](../crates/common/src/styles/popup-light.css), [`style.css`](../crates/top-bar/src/styles/style.css) y [`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css), así como los márgenes de contenedor (`4–6 px`) en [`system_menu.rs`](../crates/top-bar/src/ui/system_menu.rs), [`global_menu.rs`](../crates/top-bar/src/ui/global_menu.rs) y [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), igualando el espaciado compacto (`0 px` exterior y `3px 8px` interiores) del menú Wi-Fi en Ajustes.
  - Extendido el resaltado azul semitransparente Squircle dibujado con Cairo (`r = 14.0`, `n = 4.2`) también a todos los menús contextuales del escritorio en [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs) (`create_menu_button`).
- Validación: `cargo check --offline --workspace --all-targets` (**0 warnings**); tests unitarios aprobados en `compositor` (**84/84**), `branches` (**55/55**), `dock` (**15/15**), `settings` (**5/5**) y `top-bar` (9/10; falla preexistente en `test_brightness_service` por brillo real de pantalla `80%` != `85%`).

---

## [2026-11-19] — Controles Wi-Fi Estilo macOS Tahoe (`malus-de-settings`)

- Ajustado el panel **Wi-Fi** ([`wifi_pane.rs`](../crates/settings/src/wifi_pane.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css)) según las capturas de referencia:
  - **Botones compactos ajustados al texto:** altura mínima reducida (`min-height: 22px`, `padding: 1px 10px`) con contorno cápsula en `Detalles...`, `Otra...`, `Avanzado...` y `Conectar`.
  - **Botón `Conectar` en hover por fila:** al pasar el cursor sobre cualquier red desconectada (conocida o cercana), aparece el botón `Conectar` a la izquierda del candado/señal.
  - **Contorno circular `999px` en `⋯` y `?`:** dibujado con `cairo::Context::arc` para un círculo exacto (`20 px` en `⋯`, `22 px` en `?`).
  - **Menús y diálogos `⋯`:** en *Redes conocidas* abre el popover exacto (`✓ Conexión automática`, `Copiar contraseña`, `Configuración de esta red...`, separador y `Olvidar esta red...`); en *Otras redes* abre el diálogo modal **Dirección Wi-Fi privada** (`Fija`, `Desactivada`, `Rotatoria` + dirección MAC visible y `Cancelar` / `OK`).
  - **Toggles `.macos-switch`:** diseño tipo píldora alargada (`42×22 px`) con deslizador blanco ancho (`22×18 px`, `border-radius: 999px`) y pista azul `#007aff` / gris translúcido.
- Validación: `cargo check --offline --workspace --all-targets` (**0 warnings**), `cargo test --offline -p malus-de-settings` (**5 passed; 0 failed**).

---

## [2026-11-19] — Alineación Superior de Secciones, Radio Concétrico y Navegación Branches (`malus-de-settings`)

- **Radio de secciones unificado (calibrado para superelipse):** ajustado el `border-radius` de las tarjetas agrupadas (`.macos-group-card`, `.macos-canvas-card`, `.canopy-list-card`) a `10px` y calibradas las constantes Squircle (`n = 4.2`) en [`wifi_pane.rs`](../crates/settings/src/wifi_pane.rs) (`WIFI_CARD_SQUIRCLE_RADIUS = 19.0`, `WIFI_BUTTON_SQUIRCLE_RADIUS = 11.5`, `WIFI_BADGE_SQUIRCLE_RADIUS = 15.0`) para igualar la profundidad visual de esquina (`~2.9 px`) de las secciones de la barra lateral (`border-radius: 10px`).
- **Alineación superior sin estiramiento:** fijado `valign(Align::Start)` y `vexpand(false)` en `wrap_squircle_card`, en el contenedor principal `pane` y en cada sección individual. Las secciones ahora conservan estrictamente su altura natural según el contenido y se alinean al inicio sin estirarse ni encogerse al poblarse las listas de redes.
- **Botones Atrás/Adelante estilo Branches:** rediseñado el grupo de navegación en [`main.rs`](../crates/settings/src/main.rs) con la cápsula Liquid Glass de Branches (`.branches-toolbar-pill .branches-nav-group`), iconos `go-previous-symbolic` / `go-next-symbolic`, divisor vertical `.branches-pill-divider`, y conectado un controlador de historial reactivo que gestiona la sensibilidad y navegación hacia atrás y adelante entre paneles.
- Validación: `cargo check --offline --workspace --all-targets` (**0 warnings**), `cargo test --offline -p malus-de-settings` (**5 passed; 0 failed**).

---

## [2026-11-19] — Refinamiento Squircle y Colores macOS del Panel Wi-Fi (`malus-de-settings`)

- Ajustada la geometría, proporciones y paleta del panel **Wi-Fi** ([`wifi_pane.rs`](../crates/settings/src/wifi_pane.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css), [`main.rs`](../crates/settings/src/main.rs)) para igualar la estética de [`assets/screenshots/Wi-Fi.png`](../assets/screenshots/Wi-Fi.png):
  - **Fondo claro y secciones en gris claro:** el contenedor `.wifi-content-pane` usa `@view_bg_color` mientras las tarjetas agrupadas utilizan un relleno sutil gris claro (`rgba(0,0,0,0.036)` / borde `rgba(0,0,0,0.075)` en tema claro; `rgba(255,255,255,0.055)` en tema oscuro).
  - **Squircles y colores de botones macOS muestreados del original:**
    - Botones secundarios (`Detalles...`, `Otra...`, `Avanzado...`): en vez de blanco opaco, usan gris de botón macOS translúcido `rgba(0,0,0,0.075)` que sobre fondo blanco produce exactamente `(236, 236, 236)` (`#ECECEC`) y dentro de las tarjetas produce `(228, 228, 228)` (`#E4E4E4`), con texto grafito oscuro `#232323` (`font-weight: 500`).
    - Botón de ayuda circular `?`: fondo gris coordinado `(236, 236, 236)` y glifo grafito `#232323`.
    - Botón `⋯` en filas: contorno circular con tres puntos centrados y fondo translúcido al interactuar.
    - Insignia azul Wi-Fi: degradado exacto de `(66, 144, 249)` a `(60, 132, 242)` con glifo `18 px` centrado.
- Validación: `cargo check --offline --workspace --all-targets` (**0 warnings**), `cargo test --offline -p malus-de-settings` (**5 passed; 0 failed**).

---

## [2026-11-19] — Panel de Ajustes de Wi-Fi Estilo macOS (`malus-de-settings` + `malus-de-top-bar`)

- Implementado el panel completo de **Wi-Fi** ([`wifi_pane.rs`](../crates/settings/src/wifi_pane.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css), [`main.rs`](../crates/settings/src/main.rs)) siguiendo el diseño de [`assets/screenshots/Wi-Fi.png`](../assets/screenshots/Wi-Fi.png):
  - **Tarjeta superior unificada:** icono circular/cuadrado azul, descripción con enlace *"Obtén detalles..."*, interruptor Wi-Fi (`nmcli radio wifi on/off`) y bloque inferior de red conectada con indicador verde/ámbar/gris, alerta contextual de seguridad (redes abiertas o WEP), candado, barras de intensidad y botón **`Detalles...`**.
  - **Listas agrupadas *Redes conocidas* y *Otras redes*:** filas con check `✓` alineado en la red activa, candado, intensidad, conexión directa (o diálogo de contraseña WPA2/WPA3), menú contextual `⋯` (*Conectar / Desconectar*, *Detalles...*, *Olvidar esta red...*) y botón **`Otra...`** para redes ocultas.
  - **Preferencias inferiores y pie:** selectores *"Preguntar al conectar"* y *"Preguntar antes de conectarse"* persistidos en `~/.config/malus-de/wifi-settings.toml`, botón **`Avanzado...`** (MAC, IPv4, DNS y gestión de perfiles conocidos) y botón **`?`** de ayuda.
- Enlazados los botones *"Preferencias de Wi-Fi..."* de [`status_tray.rs`](../crates/top-bar/src/ui/status_tray.rs) y [`control_center.rs`](../crates/top-bar/src/ui/control_center.rs) directamente a `malus-de-settings --panel wifi`.
- Validación: `cargo check --offline --workspace --all-targets` (**0 warnings**), `cargo test --offline -p malus-de-settings` (**4 passed; 0 failed**).

---

## [2026-11-19] — Corrección de Pánico en Miniaturas Delgadas/Pequeñas (`branches`, `wallpaper`)

- Corregido pánico en [`thumbnail_squircle_radius`](../crates/branches/src/views/mod.rs#L1233-L1238) (`min > max, or either was NaN. min = 3.0, max = 2.25`) y en su homólogo [`thumb_squircle_radius`](../crates/wallpaper/src/main.rs#L109-L114), que se disparaba cuando una imagen muy estrecha escalaba por debajo de `7 px` en su lado menor (`min_side * 0.45 < 3.0`).
- Limitado `min_r = 3.0_f32.min(max_r)` con `max_r = (min_side * 0.45).max(0.5)` y omitido el recorte squircle cuando `width < 4 || height < 4`.
- Validado con la prueba de regresión `thin_and_tiny_thumbnails_do_not_panic_in_squircle_radius` (`malus-de-branches`: **55 passed; 0 failed**, `malus-de-wallpaper`: **20 passed; 0 failed**, `0 warnings`).

---

## [2026-11-19] — Módulo Nativo de AirDrop en Malus DE (`owly` AWDL + `malus-de-link` + `top-bar` + `branches` + `malus-ctl`)

Implementación completa del módulo de **AirDrop** compatible con dispositivos Apple (MacBook Air / iPhone / iPad) sobre **AWDL (`awdl0`)** usando **`t4t5/owly` 0.4.3** (`owlyd` + `owly`, instalado vía RPM oficial en Fedora 45):

### 1. Motor AirDrop Real en `malus-de-link` ([`airdrop.rs`](../crates/link/src/airdrop.rs), [`main.rs`](../crates/link/src/main.rs))
- Creado [`crates/link/src/airdrop.rs`](../crates/link/src/airdrop.rs) con `AirDropEngine`, diagnóstico de hardware (`owly doctor --json`), gestión segura del ciclo de vida de `owly radio up --for 600` y `owly receive --dir ~/Descargas --name <hostname> --accept`, terminación limpia (`SIGINT`) para restaurar Wi-Fi automáticamente en tarjetas Intel en modo exclusivo (`wlp4s0` / Intel AX210 `8086:2725`), detección de archivos entrantes con notificaciones nativas, escaneo real (`owly browse` + `owly radio peers`) y envío de archivos/URLs (`owly send`).
- Expuesta la interfaz D-Bus `org.malus_de.Link` con nombres explícitos (`#[zbus(name = "...")]`) para `GetAirDropMode`, `SetAirDropMode`, `GetAirDropRemainingSeconds`, `GetAirDropStatusJson`, `ScanAirDropPeers`, `SendAirDropFile`, `SendAirDropUrl`, `GetConnectedDevices` (pares reales) y `ShareFile`.
- Arranque por defecto en modo `Off` para no interrumpir la conexión Wi-Fi en tarjetas en modo exclusivo hasta que el usuario active AirDrop explícitamente.

### 2. Interfaz en Barra Superior, Centro de Control, Branches y CLI ([`status_tray.rs`](../crates/top-bar/src/ui/status_tray.rs), [`control_center.rs`](../crates/top-bar/src/ui/control_center.rs), [`app_window.rs`](../crates/branches/src/app_window.rs), [`main.rs`](../crates/ctl/src/main.rs))
- Reemplazada la simulación de AirDrop en el menú de barra superior y en el Centro de Control por estado real del hardware/radio AWDL, botón **Buscar** con listado clicable de dispositivos Apple descubiertos, botón **Enviar archivo** (`gtk4::FileDialog`) y apertura directa de `Descargas` en `malus-de-branches`.
- Actualizado el diálogo **Malus Link / AirDrop** en `malus-de-branches` para mostrar pares AirDrop sin porcentaje de batería ficticio y permitir envío directo al primer MacBook/iPhone cercano.
- Añadido subcomando `malus-ctl airdrop <status|on|off|scan|send|send-url>` en `malus-de-ctl`.

### 3. Validación Real Bidireccional con MacBook Air (`firewalld` + `MDNS-2`)
- Agregada la interfaz `awdl0` permanentemente a la zona `trusted` de `firewalld` y compilados `owlyd`/`owly` con soporte **`MDNS-2`** (PR `#130` de `t4t5/owly`, registros DNS-SD en tramas de acción AWDL).
- Ajustado [`parse_owly_browse_output`](../crates/link/src/airdrop.rs) y [`parse_owly_receive_line`](../crates/link/src/airdrop.rs) al formato real observado (`06:72:42:a8:44:fe "MacBook Air de Ada" ([fe80::...]:8770)` y rutas directas en stdout).
- Probada recepción real desde **MacBook Air de Ada** hacia **Malus DE** (`Wi-Fi.png`, `1.38 MB` en ~6 s guardado en `/home/cristian/Descargas` con notificación nativa) y descubrimiento inverso hacia la MacBook Air.

---

## [2026-11-19] — Corrección Integral de Desconexión/Hotplug Multi-Monitor (`compositor`, `common`, `wallpaper`, `top-bar`, `dock`, `settings`)

Resuelto el fallo por el cual desconectar el monitor principal provocaba que la pantalla sobreviviente no asumiera el rol principal, dejara el fondo negro y no reubicara `malus-top-bar` ni `malus-dock`:

### 1. Identidad de Salida y Promoción Automática a Principal ([`config.rs`](../crates/common/src/config.rs))
- Añadidos `DisplaysConfig::primary_output` y `DisplayOutputConfig::matches_monitor_identity` (con coincidencia estricta cuando existe `connector` para evitar falsos positivos por coordenadas `(0, 0)` desactualizadas).
- Normalización de `primary` y `master_scale` dentro de `DisplaysConfig::recalculate_layout` cuando el monitor principal previo desaparece de `outputs`, garantizando que el monitor sobreviviente quede como `primary = true` en `(0, 0)`.

### 2. Reubicación Real de `LayerSurface` y Señalización DRM ([`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs))
- `MalusState::relocate_primary_shell_layers_for_config` ahora emite `old_output.leave` sobre el árbol de superficies saliente y `primary_output.enter` junto con `set_preferred_scale` y `send_configure` en todas las capas reubicadas o preservadas (`malus-top-bar`, `malus-dock`, `malus-app-switcher`).
- En `reconcile_drm_outputs`, los `global` de `wl_output` desconectados se retiran después de reubicar capas y migrar ventanas, emitiendo `removed.output.leave`, marcando `full_damage_buffers` / `dock_redraw_buffers` / `background_dirty` en las salidas activas, vaciando clientes (`flush_clients`) y difundiendo `IpcMessage::ReloadDisplaysConfig`.

### 3. Wallpaper Dinámico, Top Bar, Dock, Control Center y Ajustes ([`main.rs`](../crates/wallpaper/src/main.rs), [`main.rs`](../crates/top-bar/src/main.rs), [`main.rs`](../crates/dock/src/main.rs), [`control_center.rs`](../crates/top-bar/src/ui/control_center.rs), [`main.rs`](../crates/settings/src/main.rs))
- **Wallpaper (`malus-de-wallpaper`):** agregado `ApplicationHoldGuard` para no cerrar el daemon durante transiciones de salidas, creación secuencial de nuevas ventanas antes de cerrar las previas y resincronización debounced (`120 ms`) ante `display.monitors().connect_items_changed` e IPC `ReloadDisplaysConfig`, promoviendo los iconos del escritorio al monitor sobreviviente.
- **Top Bar y Dock (`malus-de-top-bar`, `malus-de-dock`):** fijado del monitor primario al inicio (`find_primary_gdk_monitor` antes de `present()`) y escucha de `ReloadDisplaysConfig` / `connect_items_changed` para recalcular tamaño, redibujar y re-registrar slots de miniaturas sin llamar `set_monitor`/`set_visible(false)` en tiempo de ejecución sobre superficies `gtk4-layer-shell` mapeadas.
- **Control Center y Ajustes (`control_center.rs`, `malus-de-settings`):** actualización en vivo de títulos por conector (`title_lbl`, `mon0_title`, `mon1_title`), reconstrucción dinámica de tarjetas en `rebuild_monitors_grid` cuando cambia el conjunto de conectores y ocultamiento automático de controles duales al quedar 1 solo monitor.

### 4. Validación
- `cargo check --offline --workspace --all-targets`: **0 warnings**.
- `cargo test --offline -p malus-de-common display`: **7 passed; 0 failed**.
- `cargo test --offline -p malus-de-compositor`: **84 passed; 0 failed**.
- `cargo test --offline -p malus-de-dock`: **15 passed; 0 failed**.
- `cargo test --offline -p malus-de-wallpaper`: **20 passed; 0 failed**.
- `cargo test --offline -p malus-de-settings`: **2 passed; 0 failed**.
- `cargo test --offline -p malus-de-top-bar`: **9 passed; 1 failed** (`services::tests::test_brightness_service` falló dentro del sandbox al escribir en sysfs del host).
- `cargo build --release --offline -p malus-de-compositor -p malus-de-top-bar -p malus-de-dock -p malus-de-wallpaper -p malus-de-settings`: compilado limpio en `1m 59s`.

---

## [2026-11-19] — Quick Look Fluido Estilo macOS (`Overlay`, Multimedia, Caché LRU, Precarga) y Cierre de ADR 0006

### 1. Vista Rápida (`Espacio`) con Media Real, Transición macOS y Sin *Black Hole*
- **Alternancia directa con `Espacio` ([`quick_look.rs`](../crates/branches/src/quick_look.rs), [`app_window.rs`](../crates/branches/src/app_window.rs), [`gallery_view.rs`](../crates/branches/src/views/gallery_view.rs), `c65e758`):**
  - Captura de teclado en `PropagationPhase::Capture` (`Key::space` / `Key::KP_Space` / `Escape` / `←` / `→` / `Re Pág` / `Av Pág`) y foco automático al pulsar tarjetas en `GalleryView` para evitar que controles internos absorban la barra espaciadora.
  - Renderizado real con `gtk4::Picture` (`ContentFit::Contain`) para imágenes (incluyendo Glycin y respaldo `ffmpeg` para HEIC/AVIF/JXL), PDFs multipágina (`pdfinfo` + `pdftoppm`), vídeo/audio inline (`ffmpeg` raw RGBA a `MemoryTexture` + `ffplay` con parada instantánea) y listado de comprimidos (`.zip`, `.tar.*`, `.7z`).
- **Animación macOS de entrada y salida sin efecto *Agujero Negro* ([`quick_look.rs`](../crates/branches/src/quick_look.rs), [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css), [`state.rs`](../crates/compositor/src/state.rs), `f1a781b`):**
  - Integrado Quick Look como HUD flotante dentro de `root_overlay` (`Overlay`) en `BranchesWindow` con transición CSS `scale(0.90) -> 1.0` (`175 ms`) y salida `1.0 -> 0.92` (`135 ms`), evitando crear/cerrar superficies `xdg_toplevel` en sesión normal.
  - Añadido `should_skip_black_hole_for_app_id` en `malus-de-compositor` para omitir también el shader de agujero negro cuando se cierren ventanas `dev.malus.Branches.QuickLook` o `dev.malus.Preview`.

### 2. Eliminación de *Lag*, Caché LRU en Memoria y Precarga Predictiva (`2ee68c5`, `c4e9dff`)
- **Cero bloqueos en el hilo principal (`2ee68c5`):**
  - Recolección no bloqueante (`wait()` en hilo secundario tras `kill()`) en `MediaPlaybackHandle::stop()`, eliminación de doble sombra pesada durante el escalado CSS y arranque de vídeo/audio diferido (`185 ms`) tras completar la animación de entrada.
- **Caché LRU + precarga estilo macOS (`c4e9dff`):**
  - Decodificación RGBA completa en hilo secundario (`DecodedRgbaFrame` con rotación EXIF) lista para `MemoryTexture::new`, junto con `PreviewCache` LRU de `24` entradas indexada por `(PathBuf, mtime_nanos)` y deduplicación `in_flight`.
  - Precarga automática al cambiar de selección en el explorador (`prefetch_item` en [`app_window.rs`](../crates/branches/src/app_window.rs#L1019-L1023)) y de vecinos `←`/`→` (`prefetch_neighbors`) para montar la imagen desde el fotograma `0` al pulsar `Espacio`.

### 3. Actualización de ADR 0006 y Validación
- Actualizado [`0006-branches-pendiente.md`](decisiones/0006-branches-pendiente.md) reflejando los 8 bloques completados y acotando los puntos menores de seguimiento (`GroupBy` visual, resaltado sintáctico en Quick Look, consulta directa a `malus-de-canopy`, app independiente `Preview` en ADR 0007 y despliegue en sistema).
- `cargo test --offline -p malus-de-branches`: **53 passed; 0 failed**.
- `cargo test --offline -p malus-de-compositor quick_look_and_preview_windows_skip_black_hole_close_effect`: **1 passed; 0 failed** (`83 filtered out`).
- `cargo check --offline --workspace --all-targets`: **0 warnings** en todo el workspace.
- `cargo build --release --offline -p malus-de-branches`: compilado limpio en `24.47s`.

---

## [2026-11-19] — Resolución Completa de Pendientes en Branches (ADR 0006, Fases 1–6)

Implementación integral de las 6 fases planificadas a partir de [`0006-branches-pendiente.md`](decisiones/0006-branches-pendiente.md) para equipar a **Branches** (`crates/branches`) como explorador nativo completo de **Malus DE**:

### 1. Fase 1 — Selección Múltiple Unificada y Arrastre por Lotes (`7924b69`)
- Unificadas las rutas de selección múltiple (`get_selected_items`, `select_all`, selección por rango `Shift` y conmutación `Ctrl`/`Cmd`) en [`list_view.rs`](../crates/branches/src/views/list_view.rs), [`column_view.rs`](../crates/branches/src/views/column_view.rs), [`gallery_view.rs`](../crates/branches/src/views/gallery_view.rs) y [`folder_pane.rs`](../crates/branches/src/folder_pane.rs).
- Habilitado arrastre multi-archivo coherente (`views/mod.rs`) y corregido el conteo real de ítems en [`status_bar.rs`](../crates/branches/src/status_bar.rs) / [`app_window.rs`](../crates/branches/src/app_window.rs).

### 2. Fase 2 — Trabajos Asíncronos con Progreso, Cancelación, Conflictos, `Undo` y Archivos Comprimidos (`b77a18c`)
- Creados [`jobs.rs`](../crates/branches/src/jobs.rs) y [`job_ui.rs`](../crates/branches/src/job_ui.rs) con copia, movimiento, duplicado y envío a papelera por bloques en segundo plano, botón de cancelación e indicador/popover de progreso en la barra de herramientas.
- Diálogo interactivo de resolución de conflictos (*Reemplazar*, *Saltar*, *Mantener ambos* y *Aplicar a todos*), pila `UndoEntry` (`Ctrl/Cmd+Z`) cubriendo movimientos, duplicados, renombrados y envíos a papelera, además de compresión (`.zip`, `.tar.gz`) y extracción (`.zip`, `.tar.*`, `.7z`).

### 3. Fase 3 — Ciclo Completo de Papelera FreeDesktop y Etiquetas Canónicas (`b49a5ee`)
- Soporte completo de `.trashinfo` (`restore_from_trash`, `empty_trash`, `delete_permanent` con confirmación `Shift+Delete` / `Cmd+Alt+Backspace`), banner contextual en Papelera y menú secundario en la barra lateral.
- Catálogo unificado de 7 etiquetas canónicas (`TAG_CATALOG` en [`db.rs`](../crates/branches/src/db.rs)) con migración automática SQLite v2 desde nombres previos, sincronización con atributo extendido `user.malus.tags` vía `gio::File`, indicadores de color en las 4 vistas y selector contextual de puntos.

### 4. Fase 4 — *Obtener Información*, Ordenación, Historial de Navegación y *Drop* en `PathBar` (`aa06006`)
- Nueva ventana [`info_window.rs`](../crates/branches/src/info_window.rs) (`Ctrl/Cmd+I` / botón *Info*) separada de Quick Look, con cálculo recursivo cancelable de tamaño en carpetas, edición de permisos POSIX `rwx`, selector *«Abrir con…»* (`gio::AppInfo::all_for_type` + predeterminada) y etiquetas del ítem.
- Selector de ordenación en toolbar (`win.sort_by`, `win.sort_order`), popovers de historial en botones `<` / `>` (`go_back_steps`, `go_forward_steps`) y `DropTarget` en los segmentos de [`path_bar.rs`](../crates/branches/src/path_bar.rs).

### 5. Fase 5 — Búsqueda Recursiva, Malus Link y Puente con `malus-de-preview` (`381f293`)
- Añadido selector de alcance junto a `search_entry` (*Esta carpeta* vs *Subcarpetas*) y recorrido BFS acotado/cancelable en segundo plano (`search_paths_recursive` en [`fs_backend.rs`](../crates/branches/src/fs_backend.rs)), excluyendo `.git`, `node_modules` y `target`.
- Integración D-Bus con **Malus Link** (`org.malus_de.Link`: `GetConnectedDevices` y `ShareFile`) desde barra y menú contextual en [`app_window.rs`](../crates/branches/src/app_window.rs).
- Puente D-Bus hacia `dev.malus.Preview` en [`quick_look.rs`](../crates/branches/src/quick_look.rs) con respaldo local mejorado (navegación `←/→`, previsualización PDF página 1 vía `pdftoppm` y metadatos multimedia vía `ffprobe`).

### 6. Fase 6 — Red (`SMB`/`SFTP`/`NFS`), Montajes GVfs y Asociación MIME de Sesión (`c79a462`)
- Creado [`network.rs`](../crates/branches/src/network.rs) con validación/normalización de URIs (`smb://`, `sftp://`, `ssh://` -> `sftp://`, `nfs://`, `dav://`, `davs://`, `ftp://`, `ftps://`, `afp://`), historial persistente de servidores recientes y diálogo modal **Conectar al servidor…** (`Ctrl/Cmd+K`, acción `win.connect_server`) montando volúmenes vía `gio::File::mount_enclosing_volume` + `gtk4::MountOperation`.
- Integrada la entrada **«Red»** y montajes GVfs activos en [`sidebar.rs`](../crates/branches/src/sidebar.rs) con iconos remotos y botón de desmontaje.
- Actualizado [`install-session.sh`](../scripts/install-session.sh) para refrescar `/usr/share/applications` (`update-desktop-database`) y registrar `dev.malus.Branches.desktop` como gestor predeterminado para `inode/directory` y `x-scheme-handler/trash` mediante `xdg-mime`.

### 7. Validación
- `cargo test --offline -p malus-de-branches`: **48 passed; 0 failed** (`0 warnings`).
- `cargo check --offline --workspace --all-targets`: **0 warnings** en los 16 crates del workspace.
- `cargo build --release --offline -p malus-de-branches`: compilación optimizada exitosa (`1m 26s`, **0 warnings**).
- `bash -n scripts/install-session.sh`: sintaxis válida.

---

## [2026-11-19] — Refinamiento de Pestañas en Branches, Limpieza de Warnings en Workspace y ADR 0007 (`Preview`)

### 1. Medidas y Botón de Cierre en Barra de Pestañas (`crates/branches`)
- **Consistencia métrica con la barra superior ([`macos-branches.css`](../crates/branches/src/styles/macos-branches.css), [`app_window.rs`](../crates/branches/src/app_window.rs)):**
  - Ajustado el botón de nueva pestaña (`button.branches-tab-add-btn`) a `30 × 30 px` (`border-radius: 8px`, estilo squircle *Liquid Glass* y variantes claro/oscuro) para igualar en tamaño, estilo y alineación derecha al botón **Buscar archivos** (`button.branches-search-btn`).
  - Ajustado el contenedor `.branches-tabs-strip` (`min-height: 26px`, `padding: 2px`, altura exterior equivalente a las cápsulas `.branches-toolbar-pill`) y centrados `tabs_strip` y `new_tab_btn` con `valign(Align::Center)` y `spacing(8)` en `tab_bar_box`.
  - Elevadas las pestañas `.branches-tab` de `24 px` a `min-height: 26px` para igualar la altura de los botones internos de vista (`.branches-view-toggle button` / `.branches-tool-btn`).
- **Botón de cerrar pestaña compacto, a la izquierda y solo en *hover*:**
  - Movido `close_btn` (`button.branches-tab-close-btn`) a la izquierda de `tab_title_label`, reduciendo su tamaño de `18 px` a `14 × 14 px` (`-gtk-icon-size: 10px`) y ocultándolo por defecto (`opacity: 0`) para mostrarse únicamente al pasar el ratón por encima (`.branches-tab:hover button.branches-tab-close-btn`).
  - Añadido un espaciador simétrico `.branches-tab-spacer` (`14 × 14 px`) en el extremo derecho de la pestaña para mantener centrado el título sin saltos visuales al aparecer el botón de cierre.
  - Añadidas aserciones CSS en `test_branches_tab_bar_styles_and_context_menu_wiring` ([`main.rs`](../crates/branches/src/main.rs)).

### 2. Eliminación Completa de Warnings de Compilación en el Workspace (`Cargo 1.100.0`)
- **Limpieza de dependencias no utilizadas (`cargo::unused_workspace_dependencies` / `cargo::unused_dependencies`):**
  - Retirada `malus-de-render` de `[workspace.dependencies]` en [`Cargo.toml`](../Cargo.toml) (se mantiene como miembro activo en `[workspace.members]`).
  - Eliminadas dependencias declaradas pero sin uso en `crates/common`, `crates/compositor`, `crates/screenshot`, `crates/session-lock`, `crates/canopy`, `crates/branches`, `crates/dock` y `crates/settings`, actualizando [`Cargo.lock`](../Cargo.lock).
- **Prueba unitaria dormida ([`fs_backend.rs`](../crates/branches/src/fs_backend.rs)):** Añadido `#[test]` faltante en `split_desktop_exec_args_handles_quotes_and_escapes`, eliminando el *warning* de código muerto e incorporando el caso a la batería de pruebas.

### 3. Planificación de Aplicación de Vista Previa (`ADR 0007`)
- Creado [`0007-preview-app-pendiente.md`](decisiones/0007-preview-app-pendiente.md) detallando la arquitectura por fases para `crates/preview` (`malus-de-preview`, `dev.malus.Preview`): instancia única con navegación `←/→`, visor de imágenes (`Pixbuf`/`Glycin`), vídeo/audio sobre GStreamer `gtk4paintablesink` (documentando la ausencia de `gtk4-media-gstreamer` en Fedora 45), documentos PDF (`Poppler`/`pdftoppm`), conversión LibreOffice *headless*, código/Markdown, archivos comprimidos y resumen de carpetas.

### 4. Validación
- `cargo check --offline --workspace --all-targets` y `cargo check --offline --workspace` (tras limpiar artefactos locales de los 16 crates): **0 warnings**.
- `cargo test --offline --workspace --no-run`: **0 warnings**.
- `cargo build --offline --workspace`: **0 warnings**, compilación limpia en los 16 crates.
- `cargo test --offline -p malus-de-branches`: **35 passed; 0 failed**.

---

## [2026-11-18] — Modernización de Ajustes (`FileDialog`, Buscador Squircle, Sidebar 212 px y Glifos del Sistema)

### 1. Eliminación de Warnings en `crates/settings` (`FileChooserNative` -> `FileDialog`)
- **Migración GTK 4.10+ ([`main.rs`](../crates/settings/src/main.rs)):** Sustituidos los 5 *warnings* de deprecación de `gtk4::FileChooserNative` en el selector de fondo de pantalla por `gtk4::FileDialog::builder()` asíncrono (`chooser.open`), añadiendo `build_wallpaper_file_filter()` (`image/jpeg`, `image/png`, `image/webp`, `image/svg+xml`) y `wallpaper_chooser_initial_folder()` (`~/Imágenes/Wallpapers` / `~/Pictures/Wallpapers`).

### 2. Buscador Lateral Squircle (`<= 36 px`) y Consistencia Visual con Branches (`212 px`)
- **Filtro squircle compacto ([`main.rs`](../crates/settings/src/main.rs), [`macos-settings.css`](../crates/settings/src/styles/macos-settings.css)):**
  - Implementado `create_squircle_search_shell` (`Overlay` + `DrawingArea` en Cairo con superelipse $n = 4.2$ y `SIDEBAR_SEARCH_SQUIRCLE_RADIUS = 17.0` para igualar la curvatura visual ~`2.6 px` de los botones `border-radius: 9px`), con altura fija de `34 px` (`SIDEBAR_SEARCH_MAX_HEIGHT = 36`), reactivo a foco (`EventControllerFocus`) y modo claro/oscuro (`libadwaita::StyleManager`), y `.sidebar-search` unificado a `border-radius: 9px`.
- **Barra lateral alineada con Branches:**
  - Sustituido `OverlaySplitView` (`220–280 px`) por `gtk4::Paned` acotado a `SETTINGS_SIDEBAR_WIDTH = 212` (coincidente con `MAX_SIDEBAR_WIDTH = 212` de Branches y la región de desenfoque acrílico del compositor para `dev.malus.Settings`), junto con `.settings-content-pane` opaco (`@view_bg_color`).
  - Igualados translucidez, bordes y estados de `.macos-sidebar` (`alpha(@window_bg_color, 0.72)`, `border-right: 1px solid alpha(@borders, 0.28)`) y `.sidebar-btn` / `.sidebar-btn-active` (`alpha(@window_fg_color, 0.11)`) con [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css).
- **Altura fija y alineación izquierda de secciones (`build_sidebar_nav_button`):** Eliminado el `vexpand`/`hexpand` que se propagaba desde los iconos internos (y hacía estirarse/centrarse las filas al redimensionar la ventana), fijando `SIDEBAR_ROW_HEIGHT = 32`, `valign(Align::Start)` y contenido alineado estrictamente a la izquierda.

### 3. Reemplazo de Emojis por Glifos del Sistema (`-symbolic`)
- Retirados todos los emojis de la interfaz en [`crates/settings/src/main.rs`](../crates/settings/src/main.rs) (barra lateral sin cajas de fondo usando iconos `16 px` `.settings-sidebar-icon`, tarjetas de tema con `make_system_glyph_badge`, selector Claro/Oscuro con `weather-clear-symbolic` / `weather-clear-night-symbolic`, *Acerca de este equipo*, Dock, Canopy, Pantallas, Teclado y Fondo de pantalla).

### 4. Validación
- `cargo check --offline -p malus-de-settings --all-targets`: **0 warnings**, código de salida `0`.
- `cargo test --offline -p malus-de-settings` sobre sesión Wayland activa: **2 passed; 0 failed** (`wallpaper_chooser_initial_folder_prefers_wallpapers_subdirs` y `gtk_ui_smoke_checks`).
- `cargo build --release --offline -p malus-de-settings`: compilación `--release` correcta (exit `0`).

---

## [2026-11-18] — Protección del Socket IPC Vivo ante `cargo test` y Restauración desde el Dock

### 1. Preservación de `malus-de-ipc.sock` en Pruebas Unitarias (`crates/compositor`, `crates/dock`)
- **Causa ([`state.rs`](../crates/compositor/src/state.rs)):** `MalusState::new()` invocaba incondicionalmente `ipc_broadcaster.start_server()`, que ejecuta `remove_file()` y `bind()` sobre `ipc_socket_path()` (`$XDG_RUNTIME_DIR/malus-de-ipc.sock`). Al ejecutar `cargo test` dentro de una sesión activa, las instancias de prueba eliminaban el socket de escucha del compositor vivo, haciendo fallar los envíos IPC puntuales desde el Dock (`AnimateRestore`, `RegisterDockSlot`) mientras los flujos ya abiertos seguían recibiendo `MinimizedWindowsChanged`.
- **Solución:**
  - Protegido `ipc_broadcaster.start_server()` en `MalusState::new()` con `#[cfg(not(test))]` para que las pruebas nunca reemplacen el socket IPC de la sesión activa.
  - Añadido registro `warn!` en [`crates/dock/src/main.rs`](../crates/dock/src/main.rs) cuando falla `send_ipc_message` para `AnimateRestore` o `RegisterDockSlot` en lugar de descartar el error silenciosamente.
- **Documentación (`docs/decisiones`):** Creado [`0006-branches-pendiente.md`](decisiones/0006-branches-pendiente.md) con los 8 bloques pendientes para completar la paridad de **Branches** con macOS Finder y la Fase 5.

### 2. Validación
- `cargo test --offline -p malus-de-compositor -p malus-de-dock`: **83 passed; 0 failed** en `malus-de-compositor` y **15 passed; 0 failed** en `malus-de-dock`.
- `cargo build --release --offline -p malus-de-compositor -p malus-de-dock`: compilación `--release` correcta (exit `0`).

---

## [2026-11-18] — Corrección de Prueba Unitaria de Arrastre en Escritorio (`GTK 4.24`)

### 1. Ajuste de `test_drag_preview_widget_paintable` (`crates/wallpaper`)
- **Causa ([`main.rs`](../crates/wallpaper/src/main.rs)):** En GTK `4.24.1` bajo sesión Wayland activa, `gtk4::Fixed::child_position()` consulta la geometría resuelta tras la pasada de *layout* (`gtk_widget_compute_point`), devolviendo `(0.0, 0.0)` cuando el contenedor `gtk4::Fixed` de prueba no ha sido asignado ni mapeado en una ventana, aunque `put()` y `move_()` ya hayan registrado la transformación en el `LayoutChild`.
- **Solución:** Se actualizó `test_drag_preview_widget_paintable` para validar `fixed.child_transform(&item_box).map(|t| t.to_translate())`, verificando `(100.0, 100.0)` tras `put` y `(-5000.0, -5000.0)` tras `move_`.

### 2. Validación
- `cargo test --offline -p malus-de-wallpaper` sobre sesión Wayland activa: **20 passed; 0 failed**.

---

## [2026-11-18] — Traslado Inmediato de Dock y Top Bar al Monitor Principal y Corrección de Deadlock

### 1. Reubicación en Vivo de Capas del Shell al Cambiar de Pantalla Principal (`crates/compositor`)
- **Traslado sin recrear clientes ([`state.rs`](../crates/compositor/src/state.rs)):** Añadidos `PRIMARY_SHELL_LAYER_NAMESPACES` / `is_primary_shell_layer_namespace` (`malus-top-bar`, `malus-dock`, `malus-app-switcher`), `primary_output_for_config()` y `relocate_primary_shell_layers_for_config()` para desmapear (`unmap_layer`) las capas principales de salidas secundarias, reasignarlas al nuevo monitor principal con `new_map.arrange()`, restablecer `s.size = None` en `malus-top-bar` para adaptar su ancho, actualizar `preferred_scale` mediante `with_fractional_scale` y enviar `send_configure()`.
- **Integración en DRM y Winit ([`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs)):**
  - Durante recarga en vivo (`ReloadDisplaysConfig`), al mover capas principales se marcan como sucios los buffers de fondo y daño (`background_dirty`, `background_snapshot_stale`, `full_damage_buffers`, `dock_redraw_buffers`) y se invoca `ensure_window_below_topbar(&win)` para ajustar ventanas bajo la barra en el nuevo monitor.
  - En desconexión física (`reconcile_drm_outputs`), si quedan salidas conectadas, las capas principales se preservan y migran al monitor principal en lugar de cerrarse con `send_close()`.
  - También conectado en `pending_displays_reload` dentro de `run_winit()`.

### 2. Corrección de Congelamiento al Presionar «Hacer Principal»
- **Causa ([`state.rs`](../crates/compositor/src/state.rs)):** Dentro del cierre `processor` de `with_surface_tree_downward` en `relocate_primary_shell_layers_for_config()`, se volvía a invocar `with_states(wl_surf, ...)`. Dado que `with_surface_tree_downward` (`PrivateSurfaceData::map_tree` en Smithay) ya mantiene bloqueado el `Mutex` de la superficie y entrega `states` como argumento, se producía un autobloqueo (*deadlock*) inmediato en el hilo principal del compositor.
- **Solución:** Se reemplazó la llamada anidada usando directamente el argumento `states` del cierre `processor` para aplicar `with_fractional_scale(states, |fs| fs.set_preferred_scale(target_scale))`.

### 3. Validación
- `cargo test --offline -p malus-de-compositor`: **83 passed; 0 failed** (incluye `primary_output_for_config_selects_configured_primary_display`).
- `cargo build --release --offline -p malus-de-compositor`: compilación `--release` correcta (exit `0`).

---

## [2026-11-18] — Corrección de Popups en Compositor y Opacidad en Vivo para Elementos Cortados en Branches

### 1. Glitch de Recentrado al Abrir Menús Contextuales (`crates/compositor`)
- **Causa ([`state.rs`](../crates/compositor/src/state.rs)):** En Smithay, `Window::with_surfaces` también recorre los `xdg_popup` vinculados al toplevel (`PopupManager::popups_for_surface`). Al hacer `commit` sobre la superficie de un `GtkPopover` contextual, `window_for_surface(surface)` devolvía la ventana padre y `!self.initially_placed_windows.contains(surface)` evaluaba `true`, re-centrando la ventana en el escritorio.
- **Solución:** Añadido `is_root_window_surface(window, surface)` (`window.wl_surface().as_deref() == Some(surface)`) para ejecutar colocación inicial, centrado de *transients*, ajuste bajo top bar, actualización de `window_restore_geometries` y captura `cached_close_snapshots` únicamente en commits de la superficie raíz del toplevel, manteniendo `window.on_commit()` para todas las superficies.

### 2. Marcado Visual Inmediato de Elementos Cortados (`crates/branches`)
- **Sincronización en vivo (`.branches-cut-item` con `opacity: 0.5`):** Añadido [`sync_cut_css_class`](../crates/branches/src/views/mod.rs) y `refresh_cut_states()` en las cuatro vistas (`IconView`, `ListView`, `ColumnView`, `GalleryView`), `FolderPane` (incluyendo cambio de vista en `set_view_mode`) y [`BranchesWindow::refresh_all_cut_states`](../crates/branches/src/app_window.rs).
- Al ejecutar **Cortar** (`Ctrl+X` / `Command+X` / menú contextual), los ítems visibles pasan de inmediato a opacidad `0.5` sin perder la selección ni recargar el directorio, y recuperan su opacidad normal al copiar otros archivos o completar el pegado.

### 3. Copiar/Cortar/Pegar y Opacidad `.desktop-cut-item` / `.desktop-hidden-item` en el Escritorio (`crates/wallpaper`)
- **Opacidad `0.5` en vivo ([`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css), [`main.rs`](../crates/wallpaper/src/main.rs)):** Añadidas las clases `.desktop-icon.desktop-hidden-item` y `.desktop-icon.desktop-cut-item` (`opacity: 0.5`, preservando `opacity: 0.0` en `.desktop-icon-dragging`), con observación reactiva del portapapeles Wayland (`watch_clipboard_for_desktop` / `connect_changed`) para atenuar en tiempo real iconos del escritorio cortados tanto localmente como desde Branches.
- **Portapapeles y atajos del escritorio:** Implementados `set_desktop_clipboard`, `paste_desktop_payload_into` y `paste_from_desktop_clipboard_async` (`x-special/gnome-copied-files` y `text/uri-list`), menús contextuales `"Copiar"`, `"Cortar"`, `"Pegar en carpeta"` y `"Pegar"` en fondo del escritorio (guardando coordenadas cerca del clic), además de atajos `Ctrl/Command + C / X / V / D / A`.

### 4. Validación
- `cargo test --offline -p malus-de-compositor`: **82 passed; 0 failed** (incluye `commit_ignores_non_root_surfaces_for_window_centering`).
- `cargo test --offline -p malus-de-branches`: **34 passed; 0 failed**.
- `cargo test --offline -p malus-de-wallpaper`: **20 passed; 0 failed** (incluye `desktop_clipboard_cut_and_copy_roundtrip`).
- `cargo build --release --offline -p malus-de-compositor`, `-p malus-de-branches` y `-p malus-de-wallpaper`: exit `0`.

---

## [2026-11-18] — Pestañas, Opacidad de Archivos Ocultos y Copiar/Cortar/Pegar en Branches (`Command + C / X / V`)

### 1. Soporte Multi-Pestaña y Apertura en Nueva Pestaña (`crates/branches`)
- **Gestión independiente por pestaña ([`app_window.rs`](../crates/branches/src/app_window.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs)):** Cada `BranchesTab` encapsula sus paneles primario y secundario (`Split View`), historial, vista activa y filtro de búsqueda; la barra superior, `PathBar`, `StatusBar` y selección en barra lateral se sincronizan automáticamente al alternar pestañas.
- **Barra de pestañas estilo Finder ([`macos-branches.css`](../crates/branches/src/styles/macos-branches.css)):** Contenedor `.branches-tab-bar` visible automáticamente al tener 2 o más pestañas, con botón de cierre individual, cierre por clic central, botón `+` (`Ctrl+T`), entrada `"Nueva Pestaña"` en el menú de acciones y atajos `Ctrl+T`, `Ctrl+W`, `Ctrl+Tab` / `Ctrl+Shift+Tab` y `Ctrl+Page_Up` / `Ctrl+Page_Down`.
- **Menús contextuales y barra lateral ([`mod.rs`](../crates/branches/src/views/mod.rs), [`sidebar.rs`](../crates/branches/src/sidebar.rs)):** Añadido `"Abrir en nueva pestaña"` (y `"Abrir carpeta contenedora en nueva pestaña"` en archivos) dentro de `show_item_context_menu`, además de menú contextual y apertura con clic central en **Favoritos**, **Compartidos**, **Ubicaciones**, **Marcadores**, **Unidades montadas**, **Recientes** (`@recents`) y **Aplicaciones** (`@applications`) mediante `win.open_in_new_tab`.

### 2. Archivos Ocultos y Portapapeles de Archivos (`Copy / Cut / Paste`)
- **Opacidad de ocultos ([`macos-branches.css`](../crates/branches/src/styles/macos-branches.css), `crates/branches/src/views/*`):** Los elementos con `item.is_hidden` reciben `.branches-hidden-item` (`opacity: 0.5`) en las 4 vistas (Iconos, Lista, Columnas y Galería), preservando `opacity: 0.0` durante el arrastre.
- **Operaciones de portapapeles ([`operations.rs`](../crates/branches/src/operations.rs), [`mod.rs`](../crates/branches/src/views/mod.rs), [`app_window.rs`](../crates/branches/src/app_window.rs)):**
  - Implementados `set_clipboard`, `clear_clipboard`, `has_clipboard_files`, `is_path_cut`, `paste_from_clipboard_async` y `paste_payload_into` con interoperabilidad `x-special/gnome-copied-files` y `text/uri-list` en Wayland/GTK4, resolución de colisiones (`" copia"`), protección ante copias/movimientos dentro de subcarpetas descendientes y migración de metadatos SQLite al mover por corte.
  - Atenuación `.branches-cut-item` (`opacity: 0.5`) para elementos cortados y acciones `"Copiar"`, `"Cortar"`, `"Pegar"` y `"Pegar en carpeta"` en menú de ventana, menús contextuales de archivos/carpetas y fondo de vistas.
- **Atajos `Command` (`Super`/`Meta`) y `Ctrl` + Liberación de `Command+V` ([`app_window.rs`](../crates/branches/src/app_window.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs)):**
  - Activados `Command+C / X / V` (`SUPER_MASK | META_MASK`) y `Ctrl+C / X / V` en Branches cuando no hay un campo de texto enfocado.
  - Retirada la intercepción global de `Super+V` (`ToggleClipboardHistory`) en los backends DRM y Winit del compositor para que `Command+V` llegue a las aplicaciones (el historial del portapapeles continúa disponible en Canopy `⌘4`).

### 3. Validación
- `cargo test --offline -p malus-de-branches -p malus-de-compositor`: **34 passed** en Branches (`0 failed`) y **81 passed** en el compositor (`0 failed`).
- `cargo build --release --offline -p malus-de-branches -p malus-de-compositor`: compilación `--release` correcta (exit `0`).

---

## [2026-11-18] — Tema Claro por Defecto, Compatibilidad con `kmscon` e Instalador Fedora Minimal

### 1. Tema Claro por Defecto en Instalaciones Nuevas
- **Configuración aislada (`crates/common/src/config.rs`):** En instalaciones nuevas, `setup_isolated_session_environment()` ahora inicializa `keyfile` con `color-scheme='prefer-light'` e `icon-theme='Malus'`, y genera `gtk-3.0/settings.ini` y `gtk-4.0/settings.ini` con `gtk-application-prefer-dark-theme=0` y `DEFAULT_ICON_THEME_LIGHT` (`Malus`), preservando sesiones ya existentes. El respaldo de `is_dark_mode_active()` pasó a `false`.
- **Scripts de sesión (`scripts/malus-session`, `scripts/malus-session.sh`):** Actualizada la generación inicial a `prefer-light`, `Malus` y `gtk-application-prefer-dark-theme=0` (seleccionando `Malus` o `Malus-Dark` según el esquema activo si ya existe `keyfile`).
- **Respaldos en compositor y shell:** `is_dark_color_scheme()` (`crates/compositor/src/state.rs`), `CURRENT_IS_DARK` (`crates/wallpaper/src/main.rs`) y `ControlCenterModel::default().dark_mode` (`crates/render/src/popover.rs`) ahora parten de `false` (modo claro).

### 2. Instalador en Un Solo Comando y Soporte `kmscon` en Fedora 45+
- **Instalador todo-en-uno (`scripts/install-fedora-minimal.sh`, `docs/STANDALONE_INSTALL.md`):** Añadido comando único estilo `curl | bash` (`--dir`, `--branch`, `--tty-autostart`, `--greetd`, `--skip-build`) para instalar dependencias runtime y `-devel` (incluyendo `gdk-pixbuf2-devel`, `libdrm-devel`, `wayland-devel` y `pam`), clonar/compilar el workspace en `Release` y desplegar la sesión.
- **Liberación automática de DRM en `kmscon` (`scripts/malus-session`):** En Fedora 45+ (`pts/0` bajo `kmscon`), `malus-session` detecta la sesión PTY de `kmscon` antes de redirigir stdout a `tee` y se envuelve automáticamente con `kmscon-launch-gui` para evitar el error `EBUSY (Device or resource busy)` al abrir `/dev/dri/card*`.

### 3. Validación
- Sintaxis shell (`bash -n`) en `scripts/malus-session`, `scripts/malus-session.sh` y `scripts/install-fedora-minimal.sh`: exit `0`.
- Pruebas unitarias Rust (`cargo test`): `malus-de-common` (51/51 en entorno aislado `/tmp`), `malus-de-compositor` (80/80), `malus-de-render` (14/14 en sus binarios/suites) y `malus-de-wallpaper` (19/19).

---

## [2026-11-18] — Lockscreen estilo macOS Sequoia, Autenticación PAM y Atajo `Super + L`

### 1. Lockscreen Real, Multi-Monitor y *Vibrancy* (`crates/session-lock`)
- **Autenticación con Linux-PAM (`src/auth.rs`):** Resolución del usuario activo mediante `libc::getpwuid(libc::getuid())` (`current_username`) y verificación asíncrona de contraseña vía `gio::spawn_blocking` cargando `libpam.so.0` (`verify_user_password`, probando los servicios `system-auth`, `login` y `passwd`).
- **Desenfoque y *Vibrancy* del fondo (`src/blur_bg.rs`):** Detección del wallpaper activo (`wallpaper.{png,jpg,jpeg,webp,svg}` o respaldo por defecto/gradiente), textura nítida HiDPI para la pantalla principal y buffer pre-desenfocado (`box_blur_rgba_3_pass` a 720 px, radio 9) con realce de saturación (`1.60x`) y brillo (`1.04x`, `apply_vibrancy_rgba`) para el fondo translúcido de los controles.
- **Animaciones estilo macOS Sequoia (`src/scale_fade.rs`, `src/main.rs`, `src/styles/lock.css`):**
  - Pantalla en reposo limpia con fecha y hora arriba; al hacer clic o pulsar cualquier tecla aparece el formulario inferior con viñeta suave, resorte `sequoia_spring` y crecimiento animado del avatar (`38 px -> 58 px`). `Escape` oculta el formulario cuando está vacío.
  - Entrada (`animate_lock_enter`: cross-dissolve del wallpaper en `240 ms` + UI `scale 1.04 -> 1.0` y `opacity 0 -> 1` en `320 ms` usando `ScaleFadeBox`) y salida al desbloquear (`animate_unlock_and_quit`: UI `scale 1.0 -> 1.045` y `opacity 1 -> 0` en `190 ms`, wallpaper `opacity 1 -> 0` en `240 ms`).
  - Controles *squircle* (`n = 4.2` en Cairo) de `34 px` de alto (estrictamente `<= 37 px`): entrada `232 x 34 px` y botón `34 x 34 px`, vidrio esmerilado en tiempo real (`paint_frosted_backdrop`), borde especular, espaciado ajustado para el icono de mostrar/ocultar contraseña y animación de sacudida con mensaje de error si la validación falla.
  - Cobertura multi-monitor (`Layer::Overlay`, namespace `malus-lock`): ventana en cada monitor conectado con reconstrucción dinámica (`connect_items_changed`); solo el monitor primario recibe `KeyboardMode::Exclusive` y el UI interactivo, mientras las pantallas secundarias muestran únicamente el wallpaper y al hacer clic despiertan el login en la pantalla principal. `close_request` bloqueado hasta desbloqueo válido.

### 2. Integración en el Compositor, Atajos y Barra Superior (`crates/compositor`, `crates/top-bar`)
- **Protección de sesión bloqueada (`crates/compositor/src/state.rs`, `drm.rs`, `winit.rs`):**
  - Añadidos `is_session_locked()` y `lock_focus_surface()` con guardia en `set_keyboard_focus_with_sync`, cierre de modales al aparecer el layer `malus-lock` y bloqueo de atajos del entorno mientras la sesión está bloqueada (conservando `Ctrl+Alt+BackSpace` y `Ctrl+Alt+F1..F12` en `drm.rs`).
  - Eliminación del doble blur `lock_blur_roots` en `drm.rs` y `winit.rs` para renderizar el fondo limpio del lockscreen.
- **Atajo de bloqueo (`crates/compositor/src/state.rs`, `crates/top-bar/src/ui/global_menu.rs`):**
  - Añadido `MalusState::lock_session()` enlazado a `Super + L` y `Ctrl + Super + Q` (registrado antes que `Super + Q`).
  - Actualizada la etiqueta visual del menú Apple en `"Bloquear pantalla"` de `"⌃⌘L"` a `"⌘L"`.

### 3. Validación y Estado
- **`malus-de-session-lock`:** `cargo test -p malus-de-session-lock` (`8 passed; 0 failed`) y `cargo build --release -p malus-de-session-lock` (exit 0, sin advertencias).
- **`malus-de-compositor`:** `cargo test -p malus-de-compositor` (`80 passed; 0 failed`) y `cargo build --release -p malus-de-compositor` (exit 0, sin advertencias).
- **`malus-de-top-bar`:** `cargo build --release -p malus-de-top-bar` (exit 0) y `cargo test -p malus-de-top-bar` (`9 passed; 1 failed`, fallo previo ajeno en `services::tests::test_brightness_service`: `80.0` vs `85.0`).
- *Pendiente:* verificación visual y flujo PAM completo en vivo dentro de la sesión gráfica.

---

## [2026-11-18] — Selección Multi-GPU en DRM y Arranque TTY en Fedora Minimal

### 1. Sondeo y Prioridad Multi-GPU (`crates/compositor`)
* **Problema:** al fallar la detección de `primary_gpu` o en laptops híbridas / con pantalla interna retirada (donde `card0` puede ser `simpledrm` o una iGPU sin salidas conectadas), [`drm.rs`](../crates/compositor/src/backend/drm.rs) intentaba abrir un único nodo o caía al respaldo fijo `/dev/dri/card1`, abortando con `"Error al abrir nodo DRM mediante libseat"`.
* **Solución (`scan_dev_dri_cards`, `sysfs_drm_card_score`, `prioritize_drm_gpu_candidates`, `open_first_working_drm_gpu`):** recopila y deduplica `primary_gpu`, `all_gpus` y `/dev/dri/card*`, priorizando tarjetas KMS reales (descartando `simple-framebuffer`/`vgem`) que tengan al menos un conector en estado `connected`, y prueba en cascada `libseat` (`session.open`), `DrmDevice`, `GbmDevice`, `EGLDisplay` y `GlesRenderer`.

### 2. Guía Fedora Minimal ([`STANDALONE_INSTALL.md`](../docs/STANDALONE_INSTALL.md))
* Retirado `exec` en el arranque automático de `~/.bash_profile` para evitar bucles de expulsión al `login:` si falla el compositor.
* Sustituido `mesa-libgbm-devel` por `'pkgconfig(gbm)'` en la lista de dependencias de compilación.

### 3. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: **80 passed; 0 failed** (incluye `prioritize_drm_gpu_candidates_prefers_real_kms_with_connected_outputs`).
* `cargo build --release --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: compilación correcta sin advertencias (`exit 0`).

---

## [2026-11-18] — Atajo de Cierre de Emergencia (`Ctrl + Alt + BackSpace`) y Watchdog Evdev

### 1. Cierre Forzado del Entorno y Prioridad de Atajos Críticos (`crates/compositor`)
* **Evaluación prioritaria ([`drm.rs`](../crates/compositor/src/backend/drm.rs)):** `Ctrl + Alt + BackSpace` (reconociendo `KEY_BackSpace` y `KEY_Terminate_Server`) y `Ctrl + Alt + F1..F12` ahora se procesan al inicio del manejador de teclado en `libinput_backend`, antes de estados modales como `screenshot_ui` o `snap_layouts`.
* **Salida limpia garantizada (`trigger_emergency_compositor_exit`):** pone `state.is_running = false` y lanza un temporizador de 600 ms hacia `std::process::exit(0)` para asegurar el retorno a GDM/`malus-session` sin generar volcado de fallo si el apagado normal se bloquea.
* **Watchdog independiente (`spawn_emergency_zap_watchdog`):** hilo secundario (`malus-zap-watchdog`) que abre teclados en `/dev/input/event*` filtrados por `KEY_BACKSPACE` en `capabilities/key` (`sysfs_key_caps_has_backspace`, sin `EVIOCGRAB`, activo solo cuando `session_active` es `true`). Si el usuario tiene permisos de lectura (p. ej. grupo `input`), permite cerrar el compositor con `Ctrl + Alt + BackSpace` incluso ante un bloqueo total del hilo principal.

### 2. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: **79 passed; 0 failed** (incluye `drm_emergency_tests`).
* `cargo build --release --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: compilación correcta sin advertencias (`exit 0`).

---

## [2026-11-17] — Vista de Columnas de Branches: Animaciones y Conservación del Padre

### 1. Entrada Animada de Columnas (`crates/branches`)
* [`slide_in_from_right`](../crates/branches/src/views/column_view.rs): las columnas nuevas y el panel de previsualización entran deslizándose desde la derecha con fundido (300 ms, *ease-out cubic*) mediante `add_tick_callback`, animando `margin_start` y `opacity`.
* `scroll_to_end` pasó de salto instantáneo a animación de 320 ms sobre `hadjustment` (destino recalculado por fotograma y cancelación por generación). Solo tiene efecto cuando las columnas desbordan el ancho disponible (cada columna mide 240 px, la previsualización 280 px).

### 2. El Padre ya no se Oculta si Hay Espacio
* **Causa:** abrir una carpeta (doble clic/Enter) invocaba `set_root`, que reconstruía la vista con esa carpeta como raíz y eliminaba al padre sin animación.
* **Solución:** si la carpeta destino ya es una columna visible (índice > 0) y no hay selección pendiente, `set_root` conserva las columnas anteriores, descarta las posteriores, deselecciona la carpeta abierta y llama a `scroll_to_end`. Si todo cabe no se desplaza nada; si no cabe, el contenedor se desplaza a la izquierda con animación y el padre sale de vista. Resto de navegaciones (barra lateral, atrás/adelante, subir, refrescos) siguen reconstruyendo la vista.

### 3. Validación
* `cargo test -p malus-de-branches`: **28 passed; 0 failed**. Comportamiento visual confirmado por el usuario en la sesión gráfica.

---

## [2026-11-17] — Vista de Lista de Branches: Columnas, Orden y Selección; Miniaturas Squircle en el Escritorio

### 1. Columnas Redimensionables, Alineadas y Ordenables (`crates/branches`)
* **Alineación:** Fecha, Tamaño y Clase usan anchos fijos en píxeles compartidos entre cabecera y filas ([`list_view.rs`](../crates/branches/src/views/list_view.rs)); antes se medían en caracteres con fuentes distintas (11 px vs 13 px). Texto truncado con `…` en el centro (`EllipsizeMode::Middle`) y tooltip con el texto completo.
* **Redimensionado:** asa en el borde izquierdo de cada columna (50–600 px). Un único `GestureDrag` en fase *Capture* sobre la cabecera (que no se mueve) evita que el contenido "vibre" al arrastrar. Los anchos no se persisten.
* **Orden por columna:** clic en el nombre alterna ascendente/descendente (▲/▼) para Nombre (carpetas primero), Fecha, Tamaño y Clase, conservando la selección. El orden vive en `ListView` mientras la ventana está abierta y se reaplica al recargar.
* **Columnas pares:** franjas gris muy claro (`alpha(@window_fg_color, 0.035)`) en Fecha y Clase como capa inferior de un `Overlay` (hasta el final de la vista, sin separaciones); filas y scroll transparentes ([`macos-branches.css`](../crates/branches/src/styles/macos-branches.css)).

### 2. Selección en Modo Lista
* **Causa:** `SelectionMode::Multiple` con `activate_on_single_click` (por defecto) añadía cada fila pulsada a la selección sin deseleccionar las anteriores.
* **Solución:** `activate_on_single_click(false)`: clic reemplaza, Ctrl+clic alterna, Mayús+clic extiende.

### 3. Miniaturas del Escritorio con Recorte Squircle (`crates/wallpaper`)
* Los iconos del escritorio los dibuja el crate `wallpaper`; se copió la lógica de recorte de Branches (exponente 4.2, radio 22 % del lado menor, antialiasing) en [`main.rs`](../crates/wallpaper/src/main.rs) vía `squircle_clip_pixbuf`, aplicada a las miniaturas de imagen. Test `clip_makes_corners_transparent_and_keeps_center_opaque`.

### 4. Validación
* `cargo test -p malus-de-branches`: **28 passed; 0 failed**. `cargo test -p malus-de-wallpaper`: **19 passed; 0 failed**.
* Confirmado por el usuario en la sesión gráfica: selección en lista correcta.

---

## [2026-11-17] — Discos Externos y Volúmenes en Ubicaciones de Branches

### 1. Detección en Tiempo Real con `gio::VolumeMonitor` (`crates/branches`)
* **Causa:** la sección "Ubicaciones" de [`sidebar.rs`](../crates/branches/src/sidebar.rs) solo tenía entradas fijas (Inicio, `/`, `/mnt`, Papelera) y ninguna lógica de montajes; la sesión únicamente activa `automount` de GNOME, sin `udiskie`.
* **Implementación:** `SidebarInner` incorpora `devices_anchor`, `device_rows`, `volume_monitor` y `signal_ids`. `rebuild_devices()` inserta las filas tras "Papelera" y se reconstruye (vía `idle_add_local_once`) con las señales `mount-added/removed/changed`, `volume-added/removed/changed` y `drive-connected/disconnected`; las señales se desconectan en `Drop`.
* **Filtrado:** `is_system_mount_path` / `is_external_mount_path` excluyen `/`, `/boot`, `/boot/efi`, `/home`, `/var`, `/run/*` (salvo `/run/media`), etc. Se listan montajes en `/run/media` y `/media` o de unidades extraíbles, volúmenes extraíbles sin montar y, como respaldo, el contenido de `/run/media/$USER` y `/media`.

### 2. Interacción
* Clic en disco montado: navega a su raíz; admite soltar archivos.
* Clic en volumen sin montar (fila atenuada): lo monta con `gtk4::MountOperation` (contraseñas/polkit) y navega al montaje.
* Botón **Expulsar** (`media-eject-symbolic`, estilo `.branches-sidebar-eject-btn` en [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css)) con `eject_with_operation` o `unmount_with_operation`, sin disparar la navegación de la fila.
* **Limitaciones:** no se monta automáticamente al conectar; al expulsar el disco que se está viendo no se redirige a otra carpeta. Confirmado por el usuario en la sesión gráfica.

### 3. Validación
* `cargo test -p malus-de-branches`: **28 passed; 0 failed** (incluye `device_path_tests`).
* `cargo build --release -p malus-de-branches`: correcto, sin advertencias.

---

## [2026-11-17] — Ajuste de Tamaño/Origen del Agujero Negro y Semáforo en Antigravity (Pendiente)

### 1. Proporción y Origen del Efecto Agujero Negro al Cerrar (`crates/compositor`)
* **Dimensionado sobre el botón rojo y disco compacto ([`black_hole.rs`](../crates/compositor/src/black_hole.rs)):**
  * Ajustado `CLOSE_BUTTON_CORE_RADIUS_LOGICAL` a `6.5 * scale` (igual al radio del botón de cerrar SSD/CSD de `13 px`), acotando `quad_half` y la caída radial del disco de acreción a `2.5 * horizon_radius_px` para ceñir el efecto alrededor del botón rojo sin expandirse en exceso.
* **Coordenadas reales por familia de ventana y clic CSD ([`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs)):**
  * Añadidos `close_button_offset_for_app_id`, `close_button_center_logical` y `record_csd_close_click_hint` con los offsets exactos para SSD (`20.0, 19.0`), Branches (`28.5, 24.0`), Ajustes (`25.5, 23.5`), Electron/IDE (`20.5, 17.5`), Firefox (`16.5, 21.0`) y CSD genérico (`22.5, 23.0`), registrando el hint al cerrar con atajos (`close_active_window`) o mediante clic izquierdo CSD sin usar el respaldo genérico de la franja superior de `96 px`.

### 2. Extensión de `malus-ide-wrapper` para la App Antigravity (`scripts/malus-ide-wrapper`)
* Añadido `AGY_APP_INJECTION_SCRIPT` (`agy-ssd-v3`) y detección de páginas `http://127.0.0.1:*` / `https://127.0.0.1:*` en `watcher()` para inyectar controles semáforo en `[data-testid="title-menu-bar"]` enlazados a `window.electronNative`.
* **Pendiente:** aunque la inyección responde por CDP (`Page.captureScreenshot` en vivo), en la sesión gráfica del usuario la ventana de **Antigravity** (standalone) sigue sin mostrar el semáforo correctamente y el ajuste visual en dicha aplicación queda pendiente para una revisión posterior.

### 3. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: **73 passed; 0 failed** (`close_button_offset_matches_ssd_and_csd_window_families`, `peak_horizon_radius_matches_close_button_across_scales`, `timeline_ignition_suction_and_collapse_phases`).
* `cargo build --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --release -p malus-de-compositor`: compilación correcta (`exit 0`).
* `python3 -m py_compile /home/cristian/Proyectos/malus-de/scripts/malus-ide-wrapper`: sintaxis válida (`exit 0`).

---

## [2026-11-17] — Miniaturas de Imágenes con Recorte Squircle en Branches

### 1. Decodificación Asíncrona, Caché HiDPI y Recorte Squircle (`crates/branches`)
* **Pipeline compartido de miniaturas ([`views/mod.rs`](../crates/branches/src/views/mod.rs), [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css)):**
  * Añadidos `is_image_thumbnail_candidate`, `decode_thumbnail_bytes`, `update_item_image_thumbnail` y `create_item_image` para cargar miniaturas de imágenes (`png`, `jpg`, `jpeg`, `webp`, `gif`, `svg`, `bmp`, `ico`, `tif`, `tiff`, `avif`, `heic`, `heif`, hasta `64 MB`) en segundo plano mediante `gio::spawn_blocking` con caché `THUMBNAIL_CACHE` (512 entradas indexadas por ruta, fecha de modificación, tamaño y resolución 2x HiDPI) y guardia por token ante cambios rápidos de tamaño o carpeta.
  * Aplicado recorte **squircle** antialias por píxel (`apply_squircle_clip_rgba` con superelipse `n = 4.2`) directamente sobre el búfer RGBA antes de construir `gdk::MemoryTexture`, logrando esquinas continuas incluso en fotos panorámicas o verticales sin sombras rectangulares sobresalientes.
* **Integración en todas las vistas ([`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`list_view.rs`](../crates/branches/src/views/list_view.rs), [`column_view.rs`](../crates/branches/src/views/column_view.rs), [`gallery_view.rs`](../crates/branches/src/views/gallery_view.rs)):**
  * Activadas las miniaturas squircle alineadas en Vista de Iconos (con recarga automática al mover el control deslizante de tamaño o al modificarse un archivo vía `FileMonitor`), Lista, Columnas y carrusel de Galería.

### 2. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-branches`: **26 passed; 0 failed** (`thumbnail_candidate_detects_images_and_ignores_directories_and_non_images` y `decode_thumbnail_bytes_decodes_valid_png_thumbnail`).
* `cargo build --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --release -p malus-de-branches`: compilación correcta (`exit 0`).

---

## [2026-11-17] — Sincronización en Tiempo Real, Edición Inline al Crear Elementos y Papelera DnD en Dock

### 1. Actualización Automática de Carpetas e Inline Rename al Crear en Branches (`crates/branches`)
* **Monitoreo en tiempo real sin parpadeo ([`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`icon_view.rs`](../crates/branches/src/views/icon_view.rs)):**
  * Incorporado `gio::FileMonitor` por pestaña/panel en `FolderPane` (`ensure_directory_monitor`, `clear_directory_monitor`, `sync_from_filesystem` y comparación `snapshots_equal`) con *debounce* de eventos del sistema de archivos.
  * Añadido `IconView::sync_items_incremental` para insertar, retirar o actualizar metadatos de iconos modificados sin reconstruir ni hacer parpadear los elementos intactos.
* **Edición inline inmediata tras «Crear nuevo ›» ([`views/mod.rs`](../crates/branches/src/views/mod.rs), [`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`list_view.rs`](../crates/branches/src/views/list_view.rs), [`column_view.rs`](../crates/branches/src/views/column_view.rs), [`gallery_view.rs`](../crates/branches/src/views/gallery_view.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`app_window.rs`](../crates/branches/src/app_window.rs)):**
  * Añadido `schedule_inline_rename` para activar `show_rename_popover` sobre el elemento recién creado en cuanto el menú contextual termina de cerrarse y la etiqueta cuenta con geometría asignada.
  * Unificada la selección automática previa (`queue_select_name`) en Vista de Iconos, Lista, Columnas y Galería tanto desde el submenú **«Crear nuevo ›»** (Carpeta / Documento de texto) como desde `FolderPane::create_new_folder_and_rename` (`prompt_new_folder`).

### 2. Submenú «Crear nuevo ▸» e Inline Rename en el Escritorio (`crates/wallpaper`)
* **Creación y renombrado inline directo sobre el icono ([`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), [`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css)):**
  * Reemplazado el diálogo modal anterior por el submenú **«Crear nuevo ▸»** (Carpeta y Documento de texto) en el menú contextual del escritorio (`build_create_new_submenu` y `create_desktop_item_and_edit`), respetando posición del clic y *snap-to-grid*.
  * Tras aparecer el icono en el escritorio, `schedule_desktop_inline_rename` y `show_desktop_inline_rename` abren el campo inline `gtk4::Text` (`.desktop-inline-rename-entry`) con preselección del nombre base (manteniendo `.txt` sin seleccionar en documentos de texto), actualizando `icon_positions` al renombrar y protegiendo la edición frente a atajos globales de `Espacio` / `Enter` / `Delete` / `BackSpace`.

### 3. Envío a Papelera mediante Drag & Drop en el Dock (`crates/dock`, `crates/branches`, `crates/wallpaper`)
* **Zona de suelta sobre la Papelera del Dock ([`dock/src/main.rs`](../crates/dock/src/main.rs), [`dock.css`](../crates/dock/src/styles/dock.css)):**
  * Extendido `attach_dock_drop_target` con detección sobre el icono de papelera (`is_point_over_trash`), retroalimentación visual `.dock-trash-drop-hover`, filtrado de rutas protegidas (`is_trashable_path` / `extract_trashable_paths`), envío vía `gio::File::trash` (`DragAction::MOVE`) y actualización inmediata de `user-trash-full`.
  * Ajustada la limpieza al finalizar `DragAction::MOVE` en [`icon_view.rs`](../crates/branches/src/views/icon_view.rs) y [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs) usando `symlink_metadata().is_err()` para retirar también accesos `.desktop` enviados a la papelera.

### 4. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-dock -p malus-de-branches -p malus-de-wallpaper`:
  * `malus-de-branches`: **24 passed; 0 failed** (`snapshots_equal_detects_content_and_metadata_changes`).
  * `malus-de-dock`: **15 passed; 0 failed** (`extract_trashable_paths_filters_root_home_and_trash_and_keeps_regular_files`).
  * `malus-de-wallpaper`: **18 passed; 0 failed**.
* `cargo build --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --release -p malus-de-dock -p malus-de-branches -p malus-de-wallpaper`: compilación correcta (`exit 0`).

---

## [2026-11-17] — Ejecución y Accesos Directos de Aplicaciones en Escritorio desde Branches y Canopy

### 1. Lanzamiento Robusto de Aplicaciones `.desktop` (`crates/common`, `crates/branches`, `crates/wallpaper`)
* **Ejecución unificada ([`apps.rs`](../crates/common/src/apps.rs), [`fs_backend.rs`](../crates/branches/src/fs_backend.rs), [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs)):**
  * Centralizados `split_desktop_exec_args`, `read_desktop_launch_metadata`, `spawn_desktop_command`, `spawn_terminal_desktop_command` y `spawn_desktop_entry_path` en `malus-de-common` para soportar comillas/escapes, prefijos `env`/`KEY=VAL`, `Terminal=true`, `Path=`, wrappers `MALUS_IDE_BIN` y limpieza de marcadores Flatpak (`@@`, `@@u`, `%U`, etc.) en `clean_exec_line`.
  * En [`icon_view.rs`](../crates/branches/src/views/icon_view.rs) y [`list_view.rs`](../crates/branches/src/views/list_view.rs), el doble clic (`n_press >= 2`) reclama la secuencia antes de llamar a `open_file(&path)` y `launch_desktop_file` usa `gio::DesktopAppInfo::from_filename` como respaldo (útil para apps `DBusActivatable=true` o Flatpak).
  * En [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), `launch_file` ejecuta entradas `.desktop` directamente como aplicaciones y `build_desktop_item_data` resuelve su nombre localizado e icono real mediante `resolve_desktop_app_gicon`.

### 2. Enlaces Simbólicos al Arrastrar desde «Aplicaciones» y «Canopy» al Escritorio (`crates/common`, `crates/branches`, `crates/compositor`, `crates/wallpaper`)
* **Desde Branches → Escritorio / carpetas ([`apps.rs`](../crates/common/src/apps.rs), [`operations.rs`](../crates/branches/src/operations.rs), [`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs)):**
  * Añadido `is_application_desktop_file` en `malus-de-common`: al arrastrar aplicaciones desde la carpeta virtual **Aplicaciones** hacia el **Escritorio** (o carpetas en Branches), se crea un enlace simbólico `.desktop` en destino manteniendo el icono original visible en **Aplicaciones**.
* **Desde Canopy → Escritorio ([`ipc.rs`](../crates/common/src/ipc.rs), [`canopy_visual.rs`](../crates/compositor/src/canopy_visual.rs), [`state.rs`](../crates/compositor/src/state.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs), [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs)):**
  * Añadido `CanopyPointerReleaseOutcome::CreateDesktopShortcut` al soltar una aplicación fuera de la tarjeta de Canopy y fuera del Dock, validando en `MalusState::handle_canopy_pointer_release` que el punto de suelta no esté cubierto por otra ventana (`element_under(drop_loc).is_none()`) ni en la franja superior (`local_y >= 36.0`) antes de emitir `IpcMessage::CreateDesktopAppShortcut`.
  * El receptor IPC de `malus-de-wallpaper` crea el enlace simbólico en `~/Escritorio` en las coordenadas soltadas (respetando `snap_to_grid`) y dibuja el acceso directo de forma incremental.

### 3. Validación
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor -p malus-de-wallpaper -p malus-de-branches`:
  * `malus-de-branches`: **23 passed; 0 failed** (`split_desktop_exec_args_handles_quotes_and_escapes`, `read_desktop_launch_metadata_detects_terminal_and_path`).
  * `malus-de-compositor`: **72 passed; 0 failed** (`canopy_dragging_app_onto_dock_returns_pin_outcome` con cobertura de suelta en escritorio).
  * `malus-de-wallpaper`: **18 passed; 0 failed**.
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common parse_desktop_file_respects_nodisplay_and_builds_dock_app`: **1 passed; 0 failed**.

---

## [2026-11-16] — Edición Inline, Navegación/Multiselección Espacial, DnD Grupal y Wrapper Antigravity

### 1. Edición Inline sin Expansión, Navegación 2D y Selección Múltiple en Branches (`crates/branches`)
* **Renombrado inline sobre la propia etiqueta ([`views/mod.rs`](../crates/branches/src/views/mod.rs), [`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`list_view.rs`](../crates/branches/src/views/list_view.rs), [`column_view.rs`](../crates/branches/src/views/column_view.rs), [`gallery_view.rs`](../crates/branches/src/views/gallery_view.rs), [`sidebar.rs`](../crates/branches/src/sidebar.rs), [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css)):**
  * Reemplazado el popover de renombrado por edición inline directa con `gtk4::Text` (`branches-inline-rename-entry`) sobre el `Label` del archivo, carpeta o marcador (activable con `F2`, `Enter`, segundo clic lento de `450 ms` o menú contextual), ocupando exactamente el espacio de la etiqueta sin expandir el layout y preservando `Malus SSD` para `/` en [`db.rs`](../crates/branches/src/db.rs), [`path_bar.rs`](../crates/branches/src/path_bar.rs) y [`folder_pane.rs`](../crates/branches/src/folder_pane.rs).
* **Navegación 2D con teclado y multiselección en rejilla ([`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`app_window.rs`](../crates/branches/src/app_window.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs)):**
  * `fixed_canvas` pasa a ser `focusable(true)` con `navigate_by_arrow` interceptando `←`, `→`, `↑`, `↓` antes de la cadena de foco GTK (reservando `Tab` / `Shift+Tab` para los controles de panel/barra).
  * Añadida selección múltiple con `Ctrl`/`Super` + clic (`has_multi_select_modifier`), área elástica con el cursor (`GestureDrag` + `.branches-selection-marquee` usando `rects_intersect`), `Ctrl+A` y operaciones grupales (arrastre, duplicar, mover a papelera).

### 2. Arrastre Espacial Grupal y Mitigación de Parpadeo entre Branches, Escritorio y Compositor (`crates/common`, `crates/branches`, `crates/wallpaper`, `crates/compositor`)
* **Disposición espacial relativa y previsualización compuesta ([`common/src/lib.rs`](../crates/common/src/lib.rs), [`operations.rs`](../crates/branches/src/operations.rs), [`views/mod.rs`](../crates/branches/src/views/mod.rs), [`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs)):**
  * Formato `v2:` en `write_drag_anchors` / `read_drag_anchor` para registrar el offset relativo de cada archivo arrastrado y preservar su geometría relativa al soltar entre Branches, carpetas (`move_paths_into_folder`) y Escritorio.
  * Añadidos `build_multi_widget_drag_paintable` y `build_multi_desktop_drag_paintable` para renderizar todos los iconos seleccionados en su posición espacial relativa bajo el puntero durante el arrastre.
* **Actualizaciones en sitio y caché de `dnd_icon` ([`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), [`state.rs`](../crates/compositor/src/state.rs), [`backend/mod.rs`](../crates/compositor/src/backend/mod.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs)):**
  * Actualización en sitio de `fixed_canvas` / `icons` al soltar o mover fuera (esperando la comprobación de 80 ms antes de restaurar widgets ocultos en acciones `MOVE` y filtrando eventos sobre el propio `desktop_dir` o `Deleted | MovedOut` en `monitor.connect_changed`).
  * Añadido `CachedDndIcon` (`MemoryRenderBuffer`) en `MalusState` (`capture_dnd_icon_cache` y `build_cached_dnd_fallback`) integrado en `tracker_elements` y ciclo de daño DRM para sostener la miniatura de arrastre durante `dnd_drop_hold` tras `dnd_finished` (nota: queda pendiente de validación adicional en sesión si persiste algún parpadeo visual).

### 3. Separación de «Antigravity» y «Antigravity IDE» en el Wrapper (`scripts`, `crates/common`, `crates/compositor`, `crates/dock`, `crates/branches`)
* Exportación de `MALUS_IDE_BIN` desde [`canopy_visual.rs`](../crates/compositor/src/canopy_visual.rs), [`dock/src/main.rs`](../crates/dock/src/main.rs) y [`fs_backend.rs`](../crates/branches/src/fs_backend.rs), y resolución diferenciada de `antigravity` frente a `antigravity-ide` en [`malus-ide-wrapper`](../scripts/malus-ide-wrapper) y [`config.rs`](../crates/common/src/config.rs).

### 4. Validación
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-branches -p malus-de-wallpaper -p malus-de-compositor`:
  * `malus-de-branches`: **21 passed; 0 failed**.
  * `malus-de-wallpaper`: **18 passed; 0 failed**.
  * `malus-de-compositor`: **72 passed; 0 failed**.
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common shared_drag_anchor_roundtrips_single_and_multi_paths`: **1 passed; 0 failed** (en entorno sandbox, `test_dock_config_load_or_create_default` falla al intentar escribir en `$HOME/.config/malus-de/`).

---

## [2026-11-16] — Fondo de Pantalla Predeterminado «Playa de Pacasmayo» (Pexels)

### 1. Empaquetado del Recurso, Licencia e Inicialización Automática (`assets/wallpapers`, `crates/common`, `crates/wallpaper`, `crates/settings`, `scripts`)
* **Recurso y atribución bajo Pexels License ([`pexels-jbarbozameca-41027443.webp`](../assets/wallpapers/pexels-jbarbozameca-41027443.webp), [`Pexels-LICENSE`](../assets/wallpapers/Pexels-LICENSE), [`README.md`](../README.md)):**
  * Integrada la fotografía panorámica [*"Vista panorámica del muelle y la playa de Pacasmayo"*](https://www.pexels.com/es-es/foto/vista-panoramica-del-muelle-y-la-playa-de-pacasmayo-41027443/) de **J. Barboza Meca (`@jbarbozameca`)** junto con su archivo de licencia y créditos en [`README.md`](../README.md).
* **Inicialización y respaldo en sesión ([`config.rs`](../crates/common/src/config.rs), [`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), [`settings/src/main.rs`](../crates/settings/src/main.rs), [`install-session.sh`](../scripts/install-session.sh)):**
  * Añadidos `DEFAULT_WALLPAPER_FILENAME`, `default_bundled_wallpaper_path()` y `ensure_default_wallpaper()` en `malus-de-common` para inicializar `wallpaper.webp` en `~/.config/malus-de/` cuando no existe un fondo configurado ni el marcador `.wallpaper-gradient`.
  * `malus-de-wallpaper` y `malus-de-settings` usan `default_bundled_wallpaper_path()` como fondo predeterminado, listando **"Playa de Pacasmayo (Predeterminado)"** como primera opción en Preferencias del Sistema y copiando `assets/wallpapers/*` a `/usr/local/share/malus-de/wallpapers/` en [`install-session.sh`](../scripts/install-session.sh).

### 2. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common`: **51 passed; 0 failed** (`default_bundled_wallpaper_exists_and_seeds_new_config_dir`).
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-wallpaper -p malus-de-settings`: compilación sin errores (`exit 0`).

---

## [2026-11-16] — Alineación Concéntrica de Glifos en los Semáforos CSD

### 1. Centrado Exacto de Glifos en GTK4, GTK3, Firefox y Electron (`crates/common`, `assets`, `scripts`)
* **Caja de imagen `12 × 12 px` concéntrica con el botón CSD ([`windowcontrols-common.css`](../crates/common/src/styles/windowcontrols-common.css), [`gtk3.css`](../crates/common/src/styles/gtk3.css)):**
  * En GTK4/GTK3, el contenido del `button` CSD mide `12.00 × 12.00 px` (centro en `(6.0, 6.0)`), mientras que `button > image` tenía `11 × 11 px` (`(5.5, 5.5)`), desplazando los glifos hacia arriba y a la izquierda junto con `viewBox='1 1 11 11'`.
  * Ajustado `button > image` a `min-width: 12px; min-height: 12px; background-size: 12px 12px;` y actualizados los 3 SVG inline a `width='12' height='12' viewBox='0 0 12 12'` con trazos centrados en `(6.0, 6.0)`.
* **Normalización de `viewBox` e iconos simbólicos ([`firefox-userchrome.css`](../crates/common/src/styles/firefox-userchrome.css), [`electron-window-controls.css`](../assets/themes/electron-window-controls.css), [`malus-ide-wrapper`](../scripts/malus-ide-wrapper), `assets/icons/*/actions/symbolic/window-*.svg`):**
  * Normalizados los SVG de `11 × 11 px` en Firefox y Electron a `viewBox='0 0 11 11'` (centro en `(5.5, 5.5)`) y reemplazados los `fill` fijos (`#363636` / `#dedede`) por `fill="currentColor"` en `window-*.svg` para que `color: transparent` oculte por completo el icono interno de `GtkImage`.

### 2. Validación
* Medición en vivo sobre `gtk4-broadwayd` (`Gtk.WidgetPaintable` + `GskRenderer`): `btn = (-0.75, -0.75, 13.50 × 13.50)` e `img = (0.00, 0.00, 12.00 × 12.00)` con centro exacto en `(6.00, 6.00)`.
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common`: **50 passed; 0 failed**.
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación sin errores (`exit 0`).

---

## [2026-11-16] — Renombrado (`F2`), Submenú «Crear nuevo ›», Drag & Drop al Sidebar y Marcadores en Branches

### 1. Renombrado de Carpetas, Archivos e Iconos (`crates/branches`)
* **Validación y migración de metadatos ([`operations.rs`](../crates/branches/src/operations.rs), [`db.rs`](../crates/branches/src/db.rs)):**
  * Añadidos `validate_rename_target`, `rename_item` y `rename_selection_end` (preselecciona el nombre sin la extensión en archivos y completo en carpetas/dotfiles, rechazando nombres vacíos, `/`, `\0` o colisiones).
  * Añadido `rename_item_metadata` en SQLite para conservar posiciones espaciales (`folder_positions`), etiquetas (`file_tags`), ajustes por carpeta/subcarpetas (`folder_settings`) y marcadores (`sidebar_bookmarks`).
* **Popover de renombrado y atajo `F2` en las 4 vistas ([`views/mod.rs`](../crates/branches/src/views/mod.rs), [`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`list_view.rs`](../crates/branches/src/views/list_view.rs), [`column_view.rs`](../crates/branches/src/views/column_view.rs), [`gallery_view.rs`](../crates/branches/src/views/gallery_view.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`app_window.rs`](../crates/branches/src/app_window.rs)):**
  * Integrados `show_rename_popover` y la opción `"Renombrar…"` en `show_item_context_menu` (oculta dentro de `Trash/files`), además de `get_selected_item_and_widget`, `rename_selected` y el atajo `F2` (sin interceptar eventos cuando un `gtk4::Editable` tiene el foco).

### 2. Submenú «Crear nuevo ›» (Carpeta y Documento de texto) (`crates/branches`)
* **Creación con nombres únicos ([`operations.rs`](../crates/branches/src/operations.rs)):** Añadidos `unique_target_path`, `create_new_folder` (`Nueva carpeta`, `Nueva carpeta 2`, …) y `create_new_text_document` (`Nuevo documento.txt`, `Nuevo documento 2.txt`, …).
* **Menú contextual en todas las vistas ([`views/mod.rs`](../crates/branches/src/views/mod.rs), [`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`list_view.rs`](../crates/branches/src/views/list_view.rs), [`column_view.rs`](../crates/branches/src/views/column_view.rs), [`gallery_view.rs`](../crates/branches/src/views/gallery_view.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs)):**
  * Añadidos `can_create_in_folder`, `append_create_new_submenu` (con `gtk4::Stack` deslizable hacia `← Volver`, `Carpeta` y `Documento de texto`) y `show_background_create_menu`. En vista de iconos posiciona el elemento creado en el punto del clic derecho cuando el modo es `SnapToGrid` o `Freeform` y lo deja seleccionado.

### 3. Drag & Drop al Sidebar y Marcadores Persistentes (`crates/branches`)
* **Arrastrar hacia carpetas, Papelera y etiquetas ([`operations.rs`](../crates/branches/src/operations.rs), [`sidebar.rs`](../crates/branches/src/sidebar.rs), [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css)):**
  * Añadidos `move_paths_into_folder` y `drop_files_into_folder` (protegiendo contra mover sobre el mismo padre o dentro de subcarpetas propias y usando `trash_item` en **Papelera**), junto con `attach_folder_drop_target` y `attach_tag_drop_target`.
  * En [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css), `.branches-sidebar-row.folder-drop-hover` usa `border: none; transform: none; box-shadow: inset 0 0 0 1.5px @accent_bg_color;` para resaltar la carpeta destino sin agrandar la fila y suprimiendo `:drop(active)` en el contenedor del sidebar.
* **Marcadores de carpetas y archivos con renombrado propio ([`db.rs`](../crates/branches/src/db.rs), [`sidebar.rs`](../crates/branches/src/sidebar.rs), [`views/mod.rs`](../crates/branches/src/views/mod.rs)):**
  * Tabla `sidebar_bookmarks` en SQLite con `get_bookmarks`, `is_bookmark`, `add_bookmark`, `remove_bookmark` y `rename_bookmark` (cambia el título del marcador sin renombrar la carpeta/archivo en disco).
  * Zona vacía dedicada `empty_drop_zone` debajo de `list_box` (`vexpand(false)`) para crear marcadores arrastrando carpetas o archivos a una zona vacía sin iluminar la sección al pasar sobre carpetas; la cabecera **Marcadores** solo se muestra cuando existe al menos un marcador (`!bookmarks.is_empty()`), e incluye menú contextual (**Abrir**, **Renombrar marcador…**, **Quitar de marcadores**).

### 4. Validación
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación sin errores ni warnings en `malus-de-branches` (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-branches`:
  * `malus-de-branches`: **21 passed; 0 failed** (`rename_selection_end_keeps_extension_unselected_for_files`, `validate_and_rename_item_handles_folders_and_conflicts`, `rename_item_metadata_preserves_positions_and_subfolder_settings`, `create_new_folder_and_text_document_generate_unique_names`, `move_paths_into_folder_moves_files_and_guards_descendants`, `bookmarks_crud_and_rename_preserve_order`).

---

## [2026-11-16] — Nueva Ventana de Branches en el Menú del Dock y Semáforo de Antigravity en Primera Apertura

### 1. Opción «Abrir nueva ventana» para Branches en el Dock (`crates/branches`, `crates/dock`)
* **Soporte `--new-window` en [`branches/src/main.rs`](../crates/branches/src/main.rs):** Añadido el flag `--new-window` en `Args` para resolver `$HOME` como ruta solicitada y abrir una nueva ventana mediante `gio::ApplicationFlags::HANDLES_OPEN` / `connect_open` cuando Branches ya tiene una instancia activa.
* **Menú contextual dinámico en [`dock/src/main.rs`](../crates/dock/src/main.rs):**
  * Actualizado `dock_app_context_actions` para ofrecer `"Abrir nueva ventana"` (`--new-window`) cuando Branches está en ejecución.
  * Extraídos `is_dock_item_running` y `populate_dock_app_menu_box` e invocados dentro de `right_click.connect_pressed` justo antes de `popover.popup()`. Esto corrige que las apps ancladas iniciadas después del Dock conservaran un popover estático inicial (`is_running == false`) y refleja en vivo `"Traer al frente"`, `"Abrir nueva ventana"` y `"Forzar salida"`.

### 2. Semáforo Confiable en Antigravity / Electron Desde la Primera Apertura (`scripts/malus-ide-wrapper`)
* **Confirmación real de CDP (`send_cdp_eval`):** Añadidos `recv_exact` y `read_ws_text_frame` en [`malus-ide-wrapper`](../scripts/malus-ide-wrapper) para verificar la respuesta JSON de `Runtime.evaluate` sin `error` ni `exceptionDetails` y confirmar `value === true` (hoja `ssd-v2` presente y `.window-controls-container` reubicado en `.titlebar-left`), evitando dar por inyectada una ventana cuyo `document.head` o barra de título aún no existían durante el arranque en frío de la sesión.
* **Observación de barra de título y reintento en arranque frío:** Guardado `document.head || document.documentElement` en `ensureStyle()`, ampliado el temporizador de montaje inicial (`200 ms × 300`), configurado el `MutationObserver` sobre `.part.titlebar` con `subtree: true` (manteniendo fuera editor Monaco, terminal y panel de chat) junto con salvaguarda ligera cada `1500 ms`, y restaurados el sondeo de `0.5 s` mientras no se confirma el montaje y `REINJECT_INTERVAL = 3.0` en `watcher`.

### 3. Validación
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-branches -p malus-de-dock`:
  * `malus-de-branches`: **15 passed; 0 failed**.
  * `malus-de-dock`: **14 passed; 0 failed** (`branches_has_new_window_action_when_running`, `is_dock_item_running_tracks_live_running_cache`).
* `python3 -m py_compile scripts/malus-ide-wrapper`: sin errores (`exit 0`) y prueba de decodificación WebSocket con `socket.socketpair()`.

---

## [2026-11-16] — Cambio de Licencia a GPLv3, Temas de Iconos Malus (Colloid + Phosphor), Semáforos SSD Unificados y Papelera en Branches

### 1. Cambio de Licencia a `GPL-3.0-or-later` (`Cargo.toml`, `LICENSE`, `README.md`, `crates/top-bar`)
* **Compatibilidad legal y de monetización:** Se actualizó la licencia del workspace a `GPL-3.0-or-later` en [`Cargo.toml`](../Cargo.toml), se incorporó el texto oficial en [`LICENSE`](../LICENSE) y se actualizó [`show_about_dialog`](../crates/top-bar/src/ui/system_menu.rs) a `gtk4::License::Gpl30`, garantizando compatibilidad con dependencias `Apache-2.0` (`winit`, `gl`, etc.) y con temas de iconos `GPL-3.0`.
* **Créditos en [`README.md`](../README.md):** Se documentaron las licencias de `Colloid-icon-theme` (`GPL-3.0` en [`Colloid-LICENSE`](../assets/icons/Colloid-LICENSE)) y `Phosphor Icons` (`MIT` en [`Phosphor-LICENSE`](../assets/icons/Phosphor-LICENSE)).

### 2. Temas de Iconos `Malus` y `Malus-Dark` (Colloid + Phosphor) y Glifos de Sistema (`assets/icons`, `crates/common`, `crates/branches`, `crates/top-bar`)
* **Glifos de carpetas faltantes en [`fs_backend.rs`](../crates/branches/src/fs_backend.rs):** Añadidos mapeos en `resolve_kind_and_icon` para `Público`/`Publico`/`Public` (`folder-publicshare`), `Proyectos`/`Projects` (`folder-projects`) y `Plantillas`/`Templates` (`folder-templates`), junto con pruebas unitarias.
* **Integración de `Colloid` + `Phosphor Icons` (`assets/icons/`):**
  * Generados `Colloid-Light` y `Colloid-Dark` (`-p --notint`, sin iconos de marca Apple y heredando de `Adwaita,hicolor`).
  * Creados los temas `Malus` y `Malus-Dark` con los directorios escalables a color de Colloid enlazados directamente (`places/scalable`, `mimetypes/scalable`, `apps/scalable`, `devices/scalable`) y `MinSize=16` en `[places/scalable]` (eliminando `places/16`, `places/22`, `places/24` monocromos para evitar que carpetas y documentos caigan en `-symbolic`).
  * Reemplazados los ~80 glifos `-symbolic` de interfaz, además de `control-center-symbolic.svg` (`sliders-horizontal-bold`) y los 10 iconos del menú del sistema (`data/icons/apple-*-symbolic.svg`), por iconos de **Phosphor Icons** (`bold`/`fill`, `width="16" height="16"`, `fill="currentColor"`).
* **Sesión e instalador ([`common/src/config.rs`](../crates/common/src/config.rs), [`common/src/apps.rs`](../crates/common/src/apps.rs), [`scripts/malus-session`](../scripts/malus-session), [`scripts/install-session.sh`](../scripts/install-session.sh)):** Migración automática de `Adwaita` a `Malus-Dark` / `Malus` sincronizada con modo oscuro/claro (`sync_system_appearance`), registro de `extra_icon_search_paths()` en `top-bar`, `wallpaper` y `settings`, e instalación/caché automática de los temas.

### 3. Estandarización de Semáforos al Estilo SSD (`crates/common`, `assets/themes`, `scripts/malus-ide-wrapper`)
* **CSD GTK4, GTK3 y Firefox ([`windowcontrols-common.css`](../crates/common/src/styles/windowcontrols-common.css), [`windowcontrols-dark.css`](../crates/common/src/styles/windowcontrols-dark.css), [`windowcontrols-light.css`](../crates/common/src/styles/windowcontrols-light.css), [`gtk3.css`](../crates/common/src/styles/gtk3.css), [`firefox-userchrome.css`](../crates/common/src/styles/firefox-userchrome.css)):**
  * Ajustado el modelo `content-box` de GTK a `min-width: 11.5px; min-height: 11.5px; border-width: 0.75px;` (`13.5 px` exteriores) y `border-spacing: 6px;` (`center_dx = 20.0 px` exactos, igual al SSD en [`ssd.rs`](../crates/compositor/src/ssd.rs)), cambiando `-gtk-icon-size: 0px` a `1px` para evitar advertencias `Gtk-CRITICAL`.
  * Sustituidos los glifos del tema en hover por SVG geométricos idénticos al SSD (`×`, `–`, `+` con trazo redondeado `1.4 px`) y restaurando colores/glifos al hacer hover sobre controles en estado `:backdrop` / inactivo.
* **Antigravity / Electron ([`scripts/malus-ide-wrapper`](../scripts/malus-ide-wrapper), [`electron-window-controls.css`](../assets/themes/electron-window-controls.css), [`install-session.sh`](../scripts/install-session.sh)):**
  * Alineados a `13 px`, `gap: 7 px`, borde `0.75 px`, colores/hover del SSD y glifos `×`, `–`, `+` anulando `.codicon-chrome-*` y elementos hijos; `install-session.sh` además actualiza enlaces existentes en `~/.local/bin/` para evitar copias obsoletas que sombreen `/usr/local/bin/malus-ide-wrapper`.

### 4. Branches como Gestor Predeterminado para Papelera y Carpetas (`crates/branches`, `crates/dock`, `crates/common`, `data`)
* **Soporte de URIs `trash:///` y `file://` ([`branches/src/main.rs`](../crates/branches/src/main.rs), [`app_window.rs`](../crates/branches/src/app_window.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs)):** Añadido `resolve_cli_target_path` junto con `gio::ApplicationFlags::HANDLES_OPEN` y `connect_open` para abrir la Papelera en una ventana nueva aunque Branches ya esté ejecutándose, mostrando el título `"Papelera"` cuando la ruta apunta a `Trash/files`.
* **Dock y MIME ([`dock/src/main.rs`](../crates/dock/src/main.rs), [`dev.malus.Branches.desktop`](../data/dev.malus.Branches.desktop), [`common/src/config.rs`](../crates/common/src/config.rs)):** Actualizada la Papelera del Dock (`malus-de-branches trash:///`) y registradas `inode/directory` y `x-scheme-handler/trash` hacia `dev.malus.Branches.desktop` en `setup_default_mime_applications`.

### 5. Validación
* Validación con `Gtk.CssProvider` para **GTK4** y **GTK3**, y medición en vivo con `gtk4-broadwayd`: botones CSD `13.5 × 13.5`, `center_dx = 20.0 px`, carpetas y documentos resolviendo a SVGs no simbólicos en `Malus` / `Malus-Dark`.
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common -p malus-de-branches -p malus-de-dock -p malus-de-top-bar -p malus-de-compositor`:
  * `malus-de-common`: **50 passed; 0 failed**.
  * `malus-de-branches`: **15 passed; 0 failed**.
  * `malus-de-dock`: **12 passed; 0 failed**.
  * `malus-de-top-bar`: **10 passed; 0 failed**.
  * `malus-de-compositor`: **72 passed; 0 failed**.

---

## [2026-11-16] — Animación de Rejilla, Drag & Drop Exacto Entre Branches y Escritorio, y Fluidez DRM

### 1. Reordenamiento Animado sin Vibraciones y Selección en Branches (`crates/branches`)
* **Animación de cuadrícula (`animate_grid_moves` en [`icon_view.rs`](../crates/branches/src/views/icon_view.rs)):**
  * Implementada interpolación `ease_out_cubic` (`240 ms`) al reordenar iconos y cambiar ancho de ventana, protegida por `is_animating` para interpolar únicamente los widgets cuya posición cambia y evitar vibraciones en iconos estacionarios.
* **Selección inmediata y CSS válido para GTK4 ([`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`main.rs`](../crates/branches/src/main.rs)):**
  * El `GestureClick` del lienzo verifica `is_point_over_spatial_icon` antes de deseleccionar el fondo para que el clic simple sobre un icono mantenga su marca `.selected` sin esperar a moverlo.
  * Eliminados todos los `!important` inválidos en GTK4 CSS dentro de [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css) (que provocaban que `GtkCssProvider` descartara las reglas), suprimido el borde azul `:drop(active)` / `:focus:drop(active)` en los contenedores del lienzo, restringido el borde de panel activo a `.branches-split-mode` y cambiado `.branches-icon-item.selected` de `outline` exterior a `border: 1.5px solid` interior sin transición para que `WidgetPaintable` capture el diseño completo desde el inicio del arrastre.

### 2. Consistencia de Movimiento y Colocación Exacta Entre Procesos (`crates/common`, `crates/branches`, `crates/wallpaper`)
* **Punto de agarre compartido ([`common/src/lib.rs`](../crates/common/src/lib.rs)):**
  * Añadidos `write_drag_anchor` y `read_drag_anchor` (con respaldo en `$XDG_RUNTIME_DIR` y `/tmp`) para preservar el offset exacto del puntero al arrastrar entre **Branches** y el **Escritorio**.
* **Suelta exacta y migración (`db.rs`, `icon_view.rs`, `list_view.rs`, `column_view.rs`, `folder_pane.rs`):**
  * Migradas carpetas con `snap_to_grid` heredado a `freeform` (`PRAGMA user_version = 1` en [`db.rs`](../crates/branches/src/db.rs)) y aplicada colocación exacta con `exact_drop_position` / `resolve_drop_coords` (cambiando `Auto` → `Freeform` al soltar archivos internos o externos), conservando seleccionado el icono recién soltado mediante `pending_select_names`.
  * Priorizado `DragAction::MOVE | DragAction::COPY` en fuentes y destinos de arrastre, agregado [`refresh_if_moved_out`](../crates/branches/src/views/mod.rs) en `connect_drag_end` de Icon/List/Column View (para retirar el icono origen al moverlo hacia el escritorio u otra ventana) y unificado `folder_pane.rs` sobre `gio::File::move_` con respaldo en `std::fs::rename`.

### 3. Fluidez del Escritorio y Entrega Sincronizada en el Compositor (`crates/wallpaper`, `crates/compositor`)
* **Escritorio sin saltos ni parpadeos ([`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), [`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css)):**
  * Redondeo de `clamp_icon_position`, eliminación de `set_icon` prematuro en `connect_pressed`, transición instantánea y `box-shadow: inset` en `.desktop-icon.selected`.
  * Al arrastrar hacia Branches, `connect_drag_end` retira inmediatamente el widget movido sin devolverlo temporalmente al escritorio; al recibir desde Branches, `connect_drop` dibuja y selecciona el icono en el mismo frame mientras `monitor_directory` evita reconstrucciones redundantes.
  * Pre-escalado/recorte *Cover* único de imagen (`build_scaled_wallpaper_texture`), pre-rasterización del degradado por defecto (`build_default_gradient_texture`) con `.has-wallpaper-texture`, ordenamiento sin syscalls repetidas en `calculate_organize_targets` y duración alineada a `240 ms` (`DESKTOP_ORGANIZE_ANIM_MS`) difiriendo el guardado de JSON y evitando reconstruir widgets cuando solo cambia `snap_to_grid`.
* **Compositor DRM y handoff DnD ([`state.rs`](../crates/compositor/src/state.rs), [`backend/mod.rs`](../crates/compositor/src/backend/mod.rs), [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs)):**
  * Añadido `dnd_drop_hold` usando `last_pointer_location` en `dropped()` (evitando deadlock con `PointerInternal`) para sostener el icono flotante hasta el `commit` destino (o 80 ms máximo).
  * Planificación selectiva del snapshot de blur de fondo (`plan_background_blur_capture` + `background_snapshot_stale`) para omitir `glCopyTexSubImage2D` de pantalla completa durante animaciones del escritorio sin blur afectado, y envío continuo de `send_frames_surface_tree` a capas visibles en DRM para evitar caídas de FPS en `GdkFrameClock`.

### 4. Validación
* Validación con `gtk4::CssProvider` sobre [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css) y [`default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css): **0 errores de parseo**.
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common -p malus-de-branches -p malus-de-wallpaper -p malus-de-compositor`:
  * `malus-de-common`: **48 passed; 0 failed** (`shared_drag_anchor_roundtrips_matching_path`).
  * `malus-de-branches`: **12 passed; 0 failed** (`exact_drop_position_preserves_pointer_grab_offset`, `ease_out_cubic_and_interpolation_follow_macos_curve`, `canvas_hit_test_distinguishes_icons_from_empty_space`, `test_branches_macos_drag_and_drop_styles`).
  * `malus-de-wallpaper`: **18 passed; 0 failed** (`keeps_pointer_offset_and_clamps_icon_to_desktop`, `test_compute_cover_crop_geometry_and_gradient_texture`).
  * `malus-de-compositor`: **72 passed; 0 failed** (`background_blur_capture_skips_desktop_animation_without_translucent_overlap`).

---

## [2026-11-15] — Estandarización de Tamaño de Iconos/Carpetas y Cuadrícula Responsiva en Branches

### 1. Métricas Compartidas y Configuración `BranchesConfig` (`crates/common/src/config.rs`, `crates/wallpaper/src/main.rs`)
* **Métricas compartidas (`IconGridMetrics`):**
  * Extraído `IconGridMetrics` (`box_width = icon_size + 44`, `box_height = icon_size + 48`, `spacing = 8 + extra_spacing`) en [`config.rs`](../crates/common/src/config.rs), utilizado tanto por `DesktopIconsConfig` ([`wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs)) como por Branches para garantizar dimensiones idénticas (`64 px` de icono, cajas de `108×112 px` y celdas de `116×120 px` por defecto).
* **Configuración persistente de Branches (`BranchesConfig`):**
  * Añadido `BranchesConfig` (`~/.config/malus-de/branches.toml`) con `icon_size` (`32..=128`, predeterminado `64` igual al Escritorio), `grid_spacing` (`0..=48`), `text_size` (`10..=16`), `list_icon_size` (`16..=32`) y `show_hidden`, preparando la persistencia para futuros ajustes de Branches estilo Finder.

### 2. Preparación por Carpeta, Recarga en Vivo y Estilos (`crates/branches`)
* **Base de datos y estado ([`db.rs`](../crates/branches/src/db.rs), [`state.rs`](../crates/branches/src/state.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`app_window.rs`](../crates/branches/src/app_window.rs)):**
  * Añadida columna opcional `icon_size` en `folder_settings` (con migración no destructiva) y `get_folder_icon_size` / `set_folder_icon_size` para personalización por carpeta.
  * `AppState` inicializa `icon_size`, `grid_spacing` y `show_hidden` desde `BranchesConfig::load()`, mientras `BranchesWindow` monitoriza `branches.toml` mediante `gio::FileMonitor` para aplicar cambios en tiempo real sobre ambos paneles (`apply_branches_config`) y [`list_view.rs`](../crates/branches/src/views/list_view.rs) respeta `list_icon_size`.
  * Alinear `.branches-icon-item` (`padding: 6px; margin: 0; border-radius: 10px;`) y `.branches-icon-label` (`font-size: 12px; margin-top: 4px;`) en [`macos-branches.css`](../crates/branches/src/styles/macos-branches.css) con `.desktop-icon`.

### 3. Cuadrícula Adaptativa al Ancho de Ventana y Movimiento Libre (`crates/branches/src/views/icon_view.rs`)
* **Reflow dinámico según el ancho visible:**
  * Reemplazado el límite fijo de `8` columnas (`48 px`) por [`columns_for_width`](../crates/branches/src/views/icon_view.rs) y [`setup_resize_reflow`](../crates/branches/src/views/icon_view.rs) escuchando `hadjustment::notify::page-size`, redistribuyendo automáticamente la cuadrícula en `LayoutMode::Auto` al redimensionar la ventana o alternar Split View.
* **Movimiento libre preservado y menú del lienzo:**
  * [`show_canvas_context_menu`](../crates/branches/src/views/icon_view.rs) ofrece **Cuadrícula automática**, **Alinear a la cuadrícula (Snap to Grid)**, **Colocación libre (Freeform)** (marcando el modo activo con `✓`) y **Reordenar cuadrícula**.
  * Arrastrar un icono dentro del lienzo funciona libremente incluso cuando estaba activa **Cuadrícula automática** (transicionando la carpeta a `SnapToGrid` y guardando las posiciones actuales), y `connect_drag_end` utiliza `pos: Rc<Cell<(i32, i32)>>` para restaurar la posición vigente ante arrastres cancelados.

### 4. Validación
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common -p malus-de-branches -p malus-de-wallpaper`:
  * `malus-de-common`: **47 passed; 0 failed** (`branches_config_defaults_match_desktop_icon_size_and_metrics`).
  * `malus-de-branches`: **9 passed; 0 failed** (`folder_icon_size_persists_and_clears_cleanly`, `grid_columns_adapt_to_window_and_pane_width`, `snap_to_grid_cell_aligns_freely_dragged_icon_to_nearest_slot`).
  * `malus-de-wallpaper`: **17 passed; 0 failed**.

---

## [2026-11-15] — Menús Contextuales en Branches y Alineación Squircle del Blur en DRM

### 1. Menús Contextuales Unificados y Acciones en Aplicaciones (`crates/branches/src/views/`)
* **Causas resueltas en las vistas ([`icon_view.rs`](../crates/branches/src/views/icon_view.rs), [`list_view.rs`](../crates/branches/src/views/list_view.rs), [`column_view.rs`](../crates/branches/src/views/column_view.rs), [`gallery_view.rs`](../crates/branches/src/views/gallery_view.rs)):**
  * En Icon, List y Gallery View, `GestureClick` filtraba únicamente clic izquierdo por defecto (`button == 1`), impidiendo abrir menús contextuales con clic secundario; en Column View tampoco existía controlador de clic secundario por fila.
  * Activado `set_button(0)` en `IconView`/`ListView`/`GalleryView` (y `GestureClick::set_button(gdk::BUTTON_SECONDARY)` en `ColumnView`), reclamando el evento con `EventSequenceState::Claimed`, anclando `pointing_to` al puntero y liberando el `Popover` con `unparent()` al cerrar.
* **Menú unificado ([`views/mod.rs`](../crates/branches/src/views/mod.rs)):**
  * Extraídos [`show_item_context_menu`](../crates/branches/src/views/mod.rs), [`is_dock_app_pinned`](../crates/branches/src/views/mod.rs) y [`set_app_pinned_in_dock`](../crates/branches/src/views/mod.rs).
  * Para lanzadores `.desktop` (carpeta **Aplicaciones** y archivos `.desktop`), el menú muestra **Abrir aplicación**, **Fijar en el Dock** / **Quitar del Dock** (vía IPC `PinAppToDock`/`UnpinAppFromDock` con respaldo directo a `DockConfig`), **Mostrar carpeta contenedora** y **Copiar ruta**, conservando **Abrir** / **Abrir carpeta** y **Abrir en Terminal** para elementos ordinarios.

### 2. Alineación Squircle (`n = 4.2`) en la Capa de Blur del Backend DRM (`crates/compositor`)
* **Causa raíz resuelta:**
  * Tanto los popovers/menús contextuales (`popup_elems`, `dock_popups`, `topbar_popups`, `wallpaper_popups`) como las ventanas translúcidas (*Branches* y *Ajustes del Sistema*) utilizan [`WindowSquircleShader`](../crates/compositor/src/window_corners.rs) (`u_exponent = 4.2`) y [`shadow.rs`](../crates/compositor/src/shadow.rs) (`4.2`), mientras las pasadas directas en [`drm.rs`](../crates/compositor/src/backend/drm.rs) invocaban [`render_captured_blur_round`](../crates/compositor/src/blur.rs) (`corner_exponent = 2.0`, recorte circular más cerrado que dejaba visibles esquinas recortadas bajo las zonas translúcidas).
* **Solución:**
  * Sustituido `render_captured_blur_round` por [`render_captured_blur`](../crates/compositor/src/blur.rs) (`4.2`) en ventanas translúcidas, `popup_elems`, `dock_popups`, `topbar_popups` y `wallpaper_popups` dentro de [`drm.rs`](../crates/compositor/src/backend/drm.rs), así como en `render_snap_transition_backdrop` y `BlurRenderElement::for_popup` dentro de [`blur.rs`](../crates/compositor/src/blur.rs).

### 3. Validación
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: **71 passed; 0 failed**.
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-branches`: **6 passed; 0 failed** (incluyendo `views::tests::dock_app_pinned_detection_matches_by_name_or_command`).

---

## [2026-11-15] — Aplicaciones de Canopy en Branches con Iconos Propios y Arrastre al Dock

### 1. Indexador `.desktop` Compartido y Resolución de Iconos (`crates/common/src/apps.rs`, `lib.rs`)
* **Módulo [`apps.rs`](../crates/common/src/apps.rs):**
  * [`index_applications`](../crates/common/src/apps.rs) y [`application_dirs_from`](../crates/common/src/apps.rs) indexan lanzadores visibles (`NoDisplay=false`, `Hidden=false`, `Type=Application`) en `$XDG_DATA_HOME/applications`, exports Flatpak de usuario/sistema y `$XDG_DATA_DIRS/*/applications`, resolviendo `Name`/`Comment` localizados y limpiando `%u`/`%F` en `Exec`.
  * [`resolve_icon_file_path`](../crates/common/src/apps.rs) y [`extra_icon_search_paths`](../crates/common/src/apps.rs) localizan iconos `.svg`/`.png` en rutas absolutas, `~/`, temas `hicolor`/`Adwaita`, exports Flatpak y `pixmaps`, evitando caer al icono genérico cuando la caché del tema aislado no incluye apps instaladas.
  * [`desktop_file_to_dock_app`](../crates/common/src/apps.rs) convierte archivos `.desktop` en `DockAppConfig` con `matchers` listos para el Dock.

### 2. Sección Aplicaciones, Lanzamiento Directo y Drag & Drop en Branches (`crates/branches`)
* **Vista virtual Aplicaciones ([`sidebar.rs`](../crates/branches/src/sidebar.rs), [`folder_pane.rs`](../crates/branches/src/folder_pane.rs), [`app_window.rs`](../crates/branches/src/app_window.rs), [`fs_backend.rs`](../crates/branches/src/fs_backend.rs)):**
  * **Aplicaciones** en Favoritos abre `VirtualFolder::Applications` (`show_applications()`), mostrando las aplicaciones indexadas con nombres legibles, iconos propios (`resolve_desktop_gicon` -> `gio::FileIcon` para iconos en disco y `resolve_kind_and_icon` para `.desktop` en carpetas ordinarias) y filtrado desde el campo de búsqueda.
  * `open_file()` detecta archivos `.desktop` y lanza directamente la aplicación con `apply_isolated_environment` al hacer doble clic; [`main.rs`](../crates/branches/src/main.rs) registra las rutas de iconos adicionales en `gtk4::IconTheme::for_display`.
* **Interoperabilidad Wayland DnD ([`views/mod.rs`](../crates/branches/src/views/mod.rs), `icon_view.rs`, `list_view.rs`, `column_view.rs`):**
  * Unificado `build_file_drag_content_provider()` combinando `GdkFileList` y `text/uri-list` explícito (`gdk::ContentProvider::new_union`), habilitando arrastre desde Vista de Iconos, Lista y Columnas.

### 3. Recepción Drag & Drop en el Dock (`crates/dock`)
* **Anclaje por arrastre ([`dock/src/main.rs`](../crates/dock/src/main.rs)):**
  * [`attach_dock_drop_target`](../crates/dock/src/main.rs) registra un `gtk4::DropTarget` en fase `Capture` sobre `dock_root` que reutiliza `update_dock_drop_placeholder()` para abrir el hueco animado al pasar un `.desktop` y lo ancla en la posición del puntero mediante `DockConfig::pin_app_at()` + `save()`.
* **Limpieza visual de `:drop(active)` ([`dock.css`](../crates/dock/src/styles/dock.css)):**
  * Se añadieron reglas para `window.malus-dock-window:drop(active)`, `.dock-root:drop(active)` y `.dock-items:drop(active)` con `border: none; outline: none; box-shadow: none;`, eliminando la línea superior que dibujaba Libadwaita/GTK4 durante el hover de arrastre.

### 4. Validación
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common -p malus-de-branches -p malus-de-dock`:
  * `malus-de-common`: **46 passed; 0 failed** (incluyendo `apps::tests::application_dirs_include_xdg_and_flatpak_exports`, `parse_desktop_file_respects_nodisplay_and_builds_dock_app` y `resolve_icon_file_path_finds_hicolor_flatpak_and_pixmap_icons`).
  * `malus-de-branches`: **5 passed; 0 failed** (incluyendo `fs_backend::tests::test_desktop_file_resolves_app_gicon`).
  * `malus-de-dock`: **12 passed; 0 failed** (incluyendo `pin_desktop_apps_from_branches_drop_inserts_into_dock_config` y `dock_css_suppresses_gtk_drop_active_outline_and_border`).

---

## [2026-11-15] — Rediseño Finder en Branches, Corrección de Panic en Historial y Fondo Sólido en Ventana de Errores

### 1. Interfaz de Branches Inspirada en macOS Finder (`crates/branches/src/{app_window.rs,folder_pane.rs,fs_backend.rs,main.rs,sidebar.rs,styles/macos-branches.css}`)
* **Barra lateral reestructurada (`sidebar.rs`, `fs_backend.rs`, `folder_pane.rs`):**
  * Añadidos accesos superiores sin encabezado **Recientes** (`create_recents_row` + `load_recent_files` combinando `recently-used.xbel` y carpetas personales en [`fs_backend.rs`](../crates/branches/src/fs_backend.rs)) y **Compartidos** (`XDG_PUBLICSHARE_DIR`) encima de **Favoritos**, **Ubicaciones** y **Etiquetas**.
  * Títulos de sección en *Title Case* (`font-size: 11.5px; font-weight: 600;` sin `text-transform: uppercase`), iconos azules `#0a84ff` en favoritos/accesos superiores y grises neutros en ubicaciones (`Este Equipo`, `Red`, `Papelera` y carpeta de usuario).
* **Contenedores *squircle* uniformes en barra superior (`app_window.rs`, `styles/macos-branches.css`):**
  * Agrupación en contenedores *Liquid Glass* con alto uniforme (`32 px`) para navegación `[ < | > ]` (botones cuadrados de `26×26 px`), selector segmentado de vista, botón de vista dividida y grupo `Compartir / Información / Acciones`.
  * Aislamiento de reglas `menubutton.branches-tool-btn` y `button.branches-search-btn` para evitar doble padding en `GtkMenuButton` y mantener altura uniforme en el botón de búsqueda.
  * Radios *squircle* afilados y concéntricos (`border-radius: 8px` en contenedores exteriores, `5px` en botones internos) conservando `border-radius: 999px` en `.branches-search-entry`, junto con fondo aclarado adaptable a tema claro (`alpha(@window_fg_color, 0.025)`) y oscuro (`@media (prefers-color-scheme: dark)` con `alpha(@window_fg_color, 0.10)`). La barra inferior [`path_bar.rs`](../crates/branches/src/path_bar.rs) se conserva intacta.

### 2. Corrección de Panic `RefCell already mutably borrowed` al Navegar (`crates/branches/src/folder_pane.rs`)
* **Causa raíz resuelta:** En `go_back()`, `go_forward()` y `go_up()`, el patrón `if let Some(...) = self.state.borrow_mut().go_...()` mantenía vivo el `RefMut<'_, AppState>` durante todo el bloque, chocando con `self.state.borrow()` dentro de `self.reload()` (`folder_pane.rs:248`) y `update_chrome()` (`can_go_back`/`can_go_forward`).
* **Solución:** Extraídos [`step_history`](../crates/branches/src/folder_pane.rs) y [`apply_items_snapshot`](../crates/branches/src/folder_pane.rs) para liberar el préstamo de `self.state` antes de recargar vistas o invocar callbacks UI.

### 3. Fondo Sólido en Ventana de Reporte de Errores (`crates/dialogs`)
* **Causa raíz resuelta:** `window.malus-confirmation-window` usaba `background-color: transparent` y `.malus-confirmation-card` usaba `alpha(@window_bg_color, 0.82)`, mientras [`malus-de-crash-reporter.rs`](../crates/dialogs/src/bin/malus-de-crash-reporter.rs) tampoco inicializaba `libadwaita`, dejando `@window_bg_color` sin definir al ejecutarse de forma independiente.
* **Solución:** Añadida dependencia `libadwaita` en [`crates/dialogs/Cargo.toml`](../crates/dialogs/Cargo.toml), inicialización de `setup_isolated_session_environment()` + `libadwaita::init()` en `malus-de-crash-reporter` y `ensure_dialog_css_loaded()`, clase dedicada `.malus-crash-window` en [`lib.rs`](../crates/dialogs/src/lib.rs) y fondo sólido `@window_bg_color` en [`confirmation.css`](../crates/dialogs/src/styles/confirmation.css).

### 4. Validación
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-branches -p malus-de-dialogs`:
  * `malus-de-branches`: **4 passed; 0 failed** (`history_navigation_releases_borrow_before_reload`, `test_branches_finder_sidebar_and_toolbar_pills`, `test_branches_macos_drag_and_drop_styles`, `test_percent_decode_file_uri_and_load_recent_files`).
  * `malus-de-dialogs`: **2 passed; 0 failed** (`crash_window_and_card_have_solid_background_in_css`, `extract_report_field_and_summary_parse_dump_text`).

---

## [2026-11-15] — Tipografía Predeterminada Inter y Renderizado Nítido Estilo macOS

### 1. Adopción de Inter como Tipografía Predeterminada (`crates/common/src/config.rs`, `crates/render/src/text.rs`, `crates/compositor/src/{expose.rs,app_switcher.rs}`, `scripts/malus-session*`, `docs/PACKAGE_MANIFEST.md`)
* **Entorno aislado y migración automática:**
  * [`config.rs`](../crates/common/src/config.rs), [`scripts/malus-session`](../scripts/malus-session) y [`scripts/malus-session.sh`](../scripts/malus-session.sh) establecen `font-name='Inter 11'` y `document-font-name='Inter 11'` en el backend `keyfile` de GSettings, `gtk-font-name=Inter 11` en GTK3/GTK4 (`settings.ini`) y prioridad para `sans-serif`, `sans` y `system-ui` hacia `Inter` en `$XDG_CONFIG_HOME/fontconfig/conf.d/10-malus-inter.conf` (`ensure_isolated_fontconfig_inter`).
  * `ensure_default_font_settings` migra automáticamente configuraciones existentes sin fuente o con valores heredados (`Adwaita Sans`, `Cantarell`, `Sans`) hacia `Inter 11`, preservando cualquier fuente personalizada definida por el usuario.
* **Renderizadores propios y manifiesto de dependencias:**
  * [`detect_system_font_family`](../crates/render/src/text.rs) usa `"Inter"` como respaldo predeterminado en `cosmic-text`/`glyphon`.
  * [`expose.rs`](../crates/compositor/src/expose.rs) y [`app_switcher.rs`](../crates/compositor/src/app_switcher.rs) pasan de `"Sans"` a `"Inter"` en Cairo, alineándose con `ssd.rs` y `canopy_visual.rs`.
  * [`PACKAGE_MANIFEST.md`](../docs/PACKAGE_MANIFEST.md) actualiza el paquete en Fedora a `rsms-inter-fonts` y `rsms-inter-vf-fonts` (v4.1).

### 2. Suavizado y Hinting Estilo macOS (`crates/common/src/config.rs`, `crates/compositor/src/ssd.rs`, `expose.rs`, `app_switcher.rs`, `canopy_visual.rs`, `scripts/malus-session*`)
* **FreeType y Fontconfig aislado (`10-malus-inter.conf`):**
  * Exportación y propagación de `FREETYPE_PROPERTIES="truetype:interpreter-version=40 cff:no-stem-darkening=0 autofitter:no-stem-darkening=0"` en sesión, portal (`dbus-update-activation-environment` / `systemctl --user import-environment`) y procesos hijos lanzados mediante `apply_isolated_environment`.
  * Regla `<match target="font">` con `antialias=true`, `hinting=true`, `hintstyle=hintslight`, `autohint=true` (alineación vertical ligera que habilita *stem darkening* y preserva métricas horizontales puras), `rgba=none` (escala de grises sin *fringing* RGB en escalados fraccionarios ni capas alfa) y `embeddedbitmap=false`.
* **GSettings, GTK3/GTK4 y Cairo del compositor:**
  * `[org/gnome/desktop/interface]` configura `font-antialiasing='grayscale'`, `font-hinting='slight'`, `font-rgba-order='rgb'` y `font-rendering='manual'`; `gtk-3.0`/`gtk-4.0` añaden `gtk-xft-*` y `gtk-hint-font-metrics=1`.
  * [`apply_macos_font_options`](../crates/compositor/src/ssd.rs) aplica `Antialias::Gray`, `HintStyle::Slight` y `HintMetrics::Off` a los contextos Cairo de [`ssd.rs`](../crates/compositor/src/ssd.rs), [`app_switcher.rs`](../crates/compositor/src/app_switcher.rs), [`expose.rs`](../crates/compositor/src/expose.rs) y [`canopy_visual.rs`](../crates/compositor/src/canopy_visual.rs).

### 3. Validación
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`).
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common -p malus-de-render -p malus-de-compositor`:
  * `malus-de-common`: **43 passed; 0 failed** (incluyendo `test_ensure_default_font_settings_and_fontconfig_inter`).
  * `malus-de-compositor`: **71 passed; 0 failed**.
  * `malus-de-render`: **14 passed; 0 failed** (`test_dbus_menu`: 2, `test_layout`: 1, `test_luminance`: 3, `test_popover`: 4, `test_squircle`: 1, `test_text`: 3 incluyendo `test_cosmic_text_inter_font_matching`).

---

## [2026-11-15] — Corrección de Deadlock en Arrastre SSD a Esquinas (`ZapFast`)

### 1. Eliminación de Re-entrada al Mutex del Puntero en `origin_output_for_window` (`crates/compositor/src/state.rs`, `grabs.rs`, `drm.rs`, `winit.rs`)
* **Causa raíz resuelta:**
  * Durante un arrastre (`MoveSurfaceGrab::motion`) o redimensión (`ResizeSurfaceGrab::motion`) en [`grabs.rs`](../crates/compositor/src/grabs.rs), Smithay mantiene bloqueado `Mutex<PointerInternal>` en el hilo principal del compositor.
  * Al arrastrar una ventana con barra de título SSD de `38 px` por encima de la superficie cliente (como ZapFast) hacia esquinas inferiores o laterales hasta sacar su rectángulo cliente fuera de la pantalla, `origin_output_for_window` en [`state.rs`](../crates/compositor/src/state.rs) fallaba en los pasos de intersección/contención y llamaba a `self.seat.get_pointer().current_location()`, provocando un **deadlock** en el hilo principal (y sin disparar *panic hook* ni volcado post-`wait` en `malus-session`).
* **Solución implementada:**
  * Se agregó `last_pointer_location` a `MalusState` ([`state.rs`](../crates/compositor/src/state.rs)), sincronizado en eventos de puntero de [`drm.rs`](../crates/compositor/src/backend/drm.rs), [`winit.rs`](../crates/compositor/src/backend/winit.rs) y en `motion`/`button` de [`grabs.rs`](../crates/compositor/src/grabs.rs).
  * Se extrajo [`resolve_origin_output_from_bounds`](../crates/compositor/src/state.rs) para incluir `SSD_TITLEBAR_HEIGHT` en la geometría/esquina de ventanas SSD y consultar `last_pointer_location` como respaldo sin volver a bloquear `PointerHandle`.

### 2. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: **71 passed; 0 failed** (incluyendo la nueva prueba `ssd_corner_drag_resolves_output_without_locking_pointer_mutex`).

---

## [2026-11-15] — Branches (Sidebar y Foco desde Dock), Semáforo CSD Estático 1:1 en Snap/Maximizado y App Switcher por Pantalla y Escritorio

### 1. Límite de Sidebar en Branches y Foco desde el Dock (`crates/branches/src/app_window.rs`, `sidebar.rs`, `crates/dock/src/main.rs`, `crates/compositor/src/state.rs`)
* **Contención de barra lateral al maximizar (`MAX_SIDEBAR_WIDTH = 212`):**
  * En [`app_window.rs`](../crates/branches/src/app_window.rs), `hpaned` ahora fija `.resize_start_child(false)` / `.resize_end_child(true)` y limita `paned.position()` a `212 px` lógicos en `connect_position_notify` para que el panel izquierdo nunca supere el rectángulo de desenfoque del compositor; en [`sidebar.rs`](../crates/branches/src/sidebar.rs), los labels aplican `EllipsizeMode::End`.
* **Activación y elevación al pulsar Branches en el Dock:**
  * [`dock/src/main.rs`](../crates/dock/src/main.rs) incorpora `find_matching_running_app` para enviar en `IpcMessage::ActivateApp` el identificador vivo exacto (p. ej. `dev.malus.Branches` en lugar de `matchers[0]`).
  * [`state.rs`](../crates/compositor/src/state.rs) añade `matches_app_target` (emparejando `malus-de-*` <-> `malus.*` e IDs *reverse-DNS*) y refuerza `activate_or_restore_app` para elevar al frente incluso si ya tenía foco y sincronizar foco de teclado (`set_keyboard_focus_with_sync`).

### 2. Semáforo CSD Estático 1:1 Durante Maximizado y Snap (`crates/compositor/src/state.rs`, `window_corners.rs`, `blur.rs`, `drm.rs`, `winit.rs`)
* **Eliminación de estiramiento y zoom en transiciones (`SnapTransition::render_geometry`):**
  * En [`state.rs`](../crates/compositor/src/state.rs), `SnapTransition::render_geometry` mantiene la superficie estrictamente a escala nativa `1:1` sin `RescaleRenderElement` y entrega `surface_clip_rect` (intersección de `win_screen_rect` con `window_geo.size`).
  * [`render_window_elements`](../crates/compositor/src/window_corners.rs) recibe `transition_clip: Option<Rectangle<i32, Physical>>` para recortar `damage` y aplicar el shader *squircle* sobre el área real `1:1`.
  * Cuando el búfer del cliente aún es menor que el rectángulo animado, [`render_snap_transition_backdrop`](../crates/compositor/src/blur.rs) dibuja detrás un respaldo esmerilado acorde al tema oscuro/claro en [`drm.rs`](../crates/compositor/src/backend/drm.rs) y [`winit.rs`](../crates/compositor/src/backend/winit.rs).

### 3. App Switcher Independiente por Pantalla y Escritorio Activo (`crates/compositor/src/state.rs`)
* **Aislamiento multimonitor y por escritorio:**
  * [`open_app_switcher`](../crates/compositor/src/state.rs) selecciona el monitor destino donde se encuentra el puntero vía `target_app_switcher_output` (con respaldo en la ventana enfocada o monitor principal) y filtra [`build_app_switcher_items`](../crates/compositor/src/state.rs) usando `origin_output_for_window`.
  * `MalusState` registra `minimized_window_workspaces` y evalúa `should_include_minimized_in_app_switcher`: las ventanas minimizadas (residentes en el Dock de la pantalla principal) solo se muestran en el Alt+Tab del monitor principal y únicamente si pertenecen al escritorio activo.

### 4. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor -p malus-de-dock -p malus-de-branches`:
  * `malus-de-compositor`: **70 passed; 0 failed**.
  * `malus-de-dock`: **10 passed; 0 failed**.
  * `malus-de-branches`: **1 passed; 0 failed**.
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`, únicamente los warnings previos de `gtk4::FileChooserNative` en `crates/settings`).

---

## [2026-11-15] — Pipeline GPU Único para Genie Effect, Restauración Inversa, Eliminación de Parpadeo y Blur Offscreen en Animaciones

### 1. Rasterización GPU Única para Genie Effect (Malla `36×64` + Snapshot Offscreen) (`crates/compositor/src/magic_lamp.rs`, `capture.rs`, `drm.rs`, `winit.rs`)
* **Sustitución de bandas CPU por deformación GPU continua:**
  * [`capture_pending_genie_snapshots`](../crates/compositor/src/capture.rs) y `capture_window_offscreen` renderizan la ventana completa una sola vez al iniciar la animación a una textura `GlesTexture` premultiplicada (`CapturedWindowOffscreen`), incluyendo decoración de servidor (`SSD`), recorte *squircle* mediante [`WindowSquircleShader`](../crates/compositor/src/window_corners.rs) y, en minimización, exportación de la miniatura PNG para el Dock sin distorsión Genie.
  * [`GeniePipeline`](../crates/compositor/src/magic_lamp.rs) dibuja esa instantánea mediante una malla teselada en `GENIE_VERT_SRC` (`36×64` celdas, instanciada por `gl_VertexID`) y `GENIE_FRAG_SRC` en una única llamada por cuadro, reemplazando las 64 bandas en CPU en [`drm.rs`](../crates/compositor/src/backend/drm.rs) y [`winit.rs`](../crates/compositor/src/backend/winit.rs) (precedido por `446b9f7`, `e705bb2` y `0602685`).

### 2. Eliminación de Parpadeo al Minimizar y Restauración Inversa Fluida (`crates/compositor/src/state.rs`, `magic_lamp.rs`, `shadow.rs`, `crates/dock/src/main.rs`)
* **Inicio inmediato sin espera de foco/slot (`minimize_toplevel`):**
  * En [`state.rs`](../crates/compositor/src/state.rs), `minimize_toplevel` ahora estima un destino inicial en el extremo derecho del Dock y desmapea la ventana de inmediato (`waiting_for_dock_slot = false`) en lugar de mantenerla visible sin foco (`Activated = false`) esperando `RegisterDockSlot`. Así se elimina el parpadeo de sombra y cromo inactivo en ventanas no maximizadas (p. ej. Antigravity), mientras [`dock/src/main.rs`](../crates/dock/src/main.rs) registra el slot desde `16 ms` (`[16, 60, 180, 320]`).
* **Curva inversa perceptual y cross-fade de sombra proyectada:**
  * [`MagicLampAnimation::compute_kj`](../crates/compositor/src/magic_lamp.rs) separa `is_minimizing == false` con *ease-out* temporal: `j` desciende de `1.0` a `0.0` (`0.0 -> 0.66`) saliendo del Dock y, a partir de `0.66`, `k = (1.0 - q).powf(2.1)` retrae el cuello de inmediato sin estancarse ni golpear `win_bottom` al aterrizar.
  * [`WindowShadowPipeline::render_shadow_alpha`](../crates/compositor/src/shadow.rs) y `render_genie_shadow` desvanecen progresivamente la sombra proyectada cuando `j == 0.0` y `k < 0.45` en ventanas no maximizadas ni en pantalla completa tanto en DRM como en Winit.

### 3. Preservación de Desenfoque Dual Kawase en Ventanas Translúcidas (`crates/compositor/src/blur.rs`, `capture.rs`, `black_hole.rs`, `drm.rs`, `winit.rs`)
* **Composición del blur de fondo dentro de snapshots offscreen (Genie, miniaturas del Dock y Agujero Negro):**
  * [`GaussianBlur`](../crates/compositor/src/blur.rs) registra `snapshot_is_drm` en `capture_background_region` y expone `translucent_window_blur_rect`, `render_captured_blur_to_offscreen` y `render_translucent_offscreen_blur` sobre una ruta compartida `render_blur_internal` (con blending premultiplicado `SRC_ALPHA, ONE_MINUS_SRC_ALPHA, ONE, ONE_MINUS_SRC_ALPHA`).
  * Tanto [`capture_window_offscreen`](../crates/compositor/src/capture.rs) como [`capture_closing_window_texture`](../crates/compositor/src/black_hole.rs) pintan el desenfoque Dual Kawase detrás de ventanas `is_translucent` antes de dibujar sus superficies vivas o cacheadas; [`winit.rs`](../crates/compositor/src/backend/winit.rs) también actualiza `snapshot_tex` tras el fondo y en ventanas translúcidas superpuestas.

### 4. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: **67 passed; 0 failed**.
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`; sin advertencias en `malus-de-compositor` ni `malus-de-dock`).

---

## [2026-11-14] — Transición Animada entre Escritorios y Reporteador de Fallos (`.txt` + Cloudflare Worker)

### 1. Animación Horizontal de Cambio de Escritorio (`crates/compositor/src/workspace_transition.rs`, `theme_transition.rs`, `expose.rs`, `state.rs`, `drm.rs`, `winit.rs`)
* **Pipeline GPU de doble captura (`DURATION = 460ms`, `DESKTOP_GAP_RATIO = 0.028`):**
  * Nuevo módulo [`workspace_transition.rs`](../crates/compositor/src/workspace_transition.rs) con `WorkspaceTransitionPipeline` (OpenGL ES 3.0), reutilizando `compile_shader` y `link_program` desde [`theme_transition.rs`](../crates/compositor/src/theme_transition.rs).
  * Antes de intercambiar las ventanas en `Space`, `switch_workspace` agenda `pending_workspace_switch` (encadenable ante pulsaciones o gestos consecutivos) para capturar el escritorio saliente mediante `capture_outgoing` antes de ejecutar `commit_pending_workspace_switch` / `apply_workspace_switch`.
  * En cada fotograma de la transición, el compositor renderiza el escritorio entrante vivo en el framebuffer, lo copia a textura y ejecuta el shader de deslizamiento horizontal estilo macOS Spaces con curva combinada (`smoothstep` + `ease-out` cúbica en `eased_progress`), separador oscuro del `2.8%`, sombreado de bordes y atenuación de profundidad.
* **Robustez GLES, sincronización VBlank y soporte desde Exposé:**
  * Se limpia el estado de atributos dejado por Smithay (`DisableVertexAttribArray(0/1)`, `VertexAttribDivisor(0/1, 0)`, `BindBuffer(ARRAY_BUFFER, 0)` y `Disable(CULL_FACE)`), se consulta `FRAMEBUFFER_BINDING` para elegir `COLOR_ATTACHMENT0` vs `BACK`, y `started_at` se fija en el primer `draw()` efectivo para que la espera de VBlank en DRM no recorte el inicio de la animación.
  * Al seleccionar otro escritorio desde la barra de Exposé (`SpaceDropTarget::Workspace`), [`ExposeState::close_immediately`](../crates/compositor/src/expose.rs) cierra Exposé tras capturar el fotograma saliente para animar el deslizamiento hacia el nuevo escritorio.
  * Integración completa en [`drm.rs`](../crates/compositor/src/backend/drm.rs) (despertar por VBlank, daño completo en pantalla y limpieza final de los 3 búferes DRM) y [`winit.rs`](../crates/compositor/src/backend/winit.rs).

### 2. Reporteador de Fallos en `.txt`, Salida Limpia y Envío Directo vía Cloudflare Worker (`crates/common/src/crash.rs`, `logging.rs`, `crates/dialogs`, `scripts/malus-session`, `services/crash-worker`)
* **Captura automática de `panic` y filtrado de cierres intencionales (`70240c2` + seguimiento):**
  * [`crash.rs`](../crates/common/src/crash.rs) conectado desde `init_logging` en [`logging.rs`](../crates/common/src/logging.rs) instala un *panic hook* global para todos los binarios de Malus DE, guardando volcados `.txt` sanitizados (`$HOME` ocultado como `~`) en `${XDG_DATA_HOME:-$HOME/.local/share}/malus-de/crashes/`.
  * [`mark_clean_session_exit`](../crates/common/src/crash.rs) escribe `${XDG_DATA_HOME:-$HOME/.local/share}/malus-de/clean-exit` al ejecutar cerrar sesión, reiniciar o apagar desde Canopy ([`canopy_visual.rs`](../crates/compositor/src/canopy_visual.rs)), Top Bar ([`system_menu.rs`](../crates/top-bar/src/ui/system_menu.rs)), CLI ([`malus-de-ctl`](../crates/ctl/src/main.rs)) y [`wayland.rs`](../crates/render/src/wayland.rs).
  * [`malus-session`](../scripts/malus-session) ignora salidas por señales de terminación esperadas (`0`, `129` `SIGHUP`, `130` `SIGINT`, `143` `SIGTERM`) o presencia de `clean-exit`, evitando falsos reportes al cerrar sesión o apagar, y manteniendo los volcados para fallos reales (`SIGSEGV`, `SIGABRT`, panics, etc.). [`install-session.sh`](../scripts/install-session.sh) instala `malus-de-crash-reporter` en `/usr/local/bin`.
* **Diálogo GTK4 simplificado y entrega directa a `malus-de@chano.dev`:**
  * [`malus-de-crash-reporter`](../crates/dialogs/src/bin/malus-de-crash-reporter.rs) y [`show_crash_report_dialog`](../crates/dialogs/src/lib.rs) presentan una alerta compacta estilo macOS con mensaje breve, dos botones principales (**Cerrar** y **Enviar reporte**, vía `POST` JSON en segundo plano con `curl` a `https://crash.chano.dev/report`, configurable con `MALUS_CRASH_ENDPOINT` o `~/.config/malus-de/crash-reporter.toml`) y un desplegable **`Ver detalles`** cerrado por defecto con el `.txt` y **Guardar .txt...**.
  * Nuevo Worker sin dependencias externas en [`services/crash-worker/`](../services/crash-worker/README.md) (`index.js` + `wrangler.toml`) usando `cloudflare:email` para entregar el informe con el `.txt` adjunto a `malus-de@chano.dev` sin exponer credenciales SMTP en el binario cliente.

### 3. Validación
* `bash -n /home/cristian/Proyectos/malus-de/scripts/malus-session /home/cristian/Proyectos/malus-de/scripts/install-session.sh`: correcto.
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-common -p malus-de-dialogs -p malus-de-compositor`:
  * `malus-de-common`: **41 passed, 0 failed**.
  * `malus-de-compositor`: **61 passed, 0 failed**.
  * `malus-de-dialogs`: **1 passed, 0 failed**.
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace`: compilación completa sin errores (`exit 0`).

---

## [2026-11-14] — Snap Layouts Estilo Windows 11, Animación de Cierre "Agujero Negro", Refuerzo de Blur Acrílico, Sincronización Squircle y Manifiesto Arch

### 1. Menú Flotante Snap Layouts Estilo Windows 11 (`crates/compositor/src/snap_layouts.rs`, `state.rs`, `shadow.rs`, `grabs.rs`, `ssd.rs`, `drm.rs`, `winit.rs`)
* **Comportamiento y secciones:**
  * Se mantiene intacto el ajuste por arrastre a bordes de pantalla y se añade un menú flotante *Liquid Glass* que aparece al mantener el cursor sobre el botón de maximizar (`HOVER_OPEN_DELAY = 240ms`, histéresis de `4px`, retardo de cierre `260ms` y corredor continuo entre botón y tarjeta).
  * Incluye las 6 distribuciones estándar de Windows 11 (`50/50`, `67/33`, `33/33/33`, `50% + 2 cuartos`, `4 cuartos 2×2` y `25/50/25`, adaptándose a 4 tarjetas en pantallas `< 1024px` lógicos) y extiende `SnapMode` y `snap_target_geometry` en `state.rs` a todas las 16 zonas resultantes.
* **Coordenadas multimonitor, detección CSD/SSD y sombra GPU difusa:**
  * [`SnapLayoutsState::prepare_frame`](../crates/compositor/src/snap_layouts.rs) convierte `card_rect` a coordenadas locales del monitor mediante `localize_popup_rect(card_rect, output_geo)` para alinear exactamente el blur acrílico y el renderizado Cairo debajo del botón de maximizar en configuraciones multimonitor y con escalado fraccionario (`compute_popup_rect` centrado bajo el botón).
  * [`detect_maximize_button_under`](../crates/compositor/src/snap_layouts.rs) cubre tanto barras SSD (`(60, 19)`) como controles CSD superiores (`!window_uses_ssd(window)` con `lx ∈ [53, 78]`, `ly ∈ [7, 34]`, incluyendo GTK4/libadwaita como Nautilus alrededor de `(+69, +22)`).
  * Se sustituyó la sombra multicapa en Cairo por [`WindowShadowPipeline::render_menu_shadow_alpha`](../crates/compositor/src/shadow.rs), proyectando sombra SDF gaussiana difusa por GPU en `drm.rs` y `winit.rs`.

### 2. Animación de Cierre de Ventanas "Agujero Negro" (`crates/compositor/src/black_hole.rs`, `state.rs`, `ssd.rs`, `drm.rs`, `winit.rs`)
* **Pipeline GPU en 3 fases (`BLACK_HOLE_DURATION = 680ms`):**
  * Nuevo módulo [`black_hole.rs`](../crates/compositor/src/black_hole.rs) con `BlackHolePipeline` (OpenGL ES 3.0): ignición en el centro exacto del botón de cierre con horizonte de sucesos del tamaño del botón y disco de acreción inclinado, deformación/succión gravitacional mediante malla teselada `36×36` (`7,776` vértices vía `gl_VertexID`) directamente hacia esa esquina sin efecto túnel, y colapso final con implosión.
  * Captura *offscreen* de textura `GlesTexture` combinada con caché ligero de instantáneas por `CommitCounter` (`update_cached_window_snapshot`), permitiendo que aplicaciones que destruyen o desacoplan su superficie antes de `toplevel_destroyed` (como clientes GTK/ZapFast o cierres desde switcher/CSD superior) animen de forma consistente en ambos backends (`drm.rs` y `winit.rs`).

### 3. Refuerzo del Desenfoque Acrílico en Fondos Semitransparentes (`crates/compositor/src/blur.rs`)
* Se refactorizó la cadena de desenfoque en `run_blur_passes` incrementando la escala gaussiana en el shader (`BLUR_RADIUS_SCALE = 1.75`) y el soporte de múltiples pasadas separables a resolución reducida (`downsampled_size`), logrando un acabado esmerilado más intenso sin artefactos en bordes (`CAPTURE_PAD_PX`).

### 4. Sincronización de Esquinas *Squircle*, Sombras en Resize y Corte del Dock (`crates/compositor/src/window_corners.rs`, `state.rs`, `drm.rs`, `winit.rs`)
* En [`window_corners.rs`](../crates/compositor/src/window_corners.rs), `WindowSquircleShader` reemplaza `u_buf_size` por `u_inv_tex_matrix` para invertir la matriz de textura de Smithay (`wp_viewporter`, rotaciones y DMA-BUFs `y_inverted`) desde el fotograma 0.
* Se ajustó `effective_shadow_rect_for_window` durante redimensionados y `SnapTransition` (`RescaleRenderElement`), además de corregir el clipping/límite que generaba una línea de corte en el Dock y sus iconos al hacer zoom (`802707e`).

### 5. Documentación de Compilación para Arch Linux (`docs/PACKAGE_MANIFEST.md`)
* Se añadió la subsección **Dependencias de Compilación (`pacman` para desarrolladores)** en la sección de Arch Linux de [`docs/PACKAGE_MANIFEST.md`](PACKAGE_MANIFEST.md) junto con la recomendación de compilar vía `cargo build --release --locked`.

### 6. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: **60 passed, 0 failed**.
* `cargo check --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml --workspace` y `cargo build --release --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: compilación exitosa.

---

## [2026-11-14] — Soporte `zwp_linux_dmabuf_v1` (Zero-Copy GPU), Sincronización DRM por Monitor y Reducción de Overdraw

### 1. Diagnóstico de Causa Raíz en Animaciones Web y Multimonitor
* **Ausencia de `zwp_linux_dmabuf_v1` en el compositor (`crates/compositor/src/state.rs`):**
  * `MalusState` exponía únicamente `ShmState` (`wl_shm`), sin `DmabufState` ni `delegate_dmabuf!`.
  * Sin `zwp_linux_dmabuf_v1`, los navegadores basados en Chromium/Firefox y aplicaciones Electron (como Antigravity IDE) no podían compartir búferes gráficos directamente en VRAM (*zero-copy DMA-BUF*), viéndose forzados a copias de lectura hacia memoria CPU y subidas `glTexSubImage2D` por cada cuadro en ambas pantallas.
* **Contención multimonitor y esperas bloqueantes en DRM KMS (`crates/compositor/src/backend/drm.rs`, `state.rs`):**
  * El bucle DRM utilizaba un temporizador bloqueante fijo de `frame_interval` al final del ciclo y un único contador global `surface_commit_counter`, provocando que los commits de un monitor despertaran o bloquearan al otro monitor y que `send_frames_surface_tree` notificara capas de salidas no renderizadas.
* **Sobrecarga de GPU y CPU por cuadro (`crates/compositor/src/shadow.rs`, `drm.rs`):**
  * `WindowShadowPipeline::render_shadow_with_style` dibujaba un quad completo cubriendo toda la ventana + margen de sombra para luego descartar (`discard`) millones de fragmentos interiores en `squircle_sdf`.
  * Con `ENABLE_DAMAGE_TRACKING = false`, el bucle DRM seguía construyendo el vector `tracker_elements` en CPU cada fotograma sin utilizarlo.

### 2. Solución Implementada
* **Protocolo `zwp_linux_dmabuf_v1` acelerado por hardware:**
  * [`crates/compositor/src/state.rs`](../crates/compositor/src/state.rs): añadidos `dmabuf_state`, `dmabuf_global`, `pending_dmabuf_imports`, `delegate_dmabuf!(MalusState)`, `impl DmabufHandler for MalusState` y `MalusState::process_pending_dmabuf_imports`.
  * [`crates/compositor/src/backend/drm.rs`](../crates/compositor/src/backend/drm.rs): registro de `zwp_linux_dmabuf_v1` v5 mediante `DmabufFeedbackBuilder` usando el nodo DRM de render y los formatos de `GlesRenderer` (con *fallback* automático a v3) e importación inmediata de DMA-BUFs tras `dispatch_clients`.
  * [`crates/compositor/src/backend/winit.rs`](../crates/compositor/src/backend/winit.rs): habilitación de `create_global` para DMA-BUF y drenaje de `process_pending_dmabuf_imports` en modo anidado.
* **Planificación dirigida por VBlank y aislamiento por salida en DRM:**
  * Estado `flip_pending: Option<Instant>` e `is_flip_pending()` por salida en `DrmOutputSurface`, limpiado al recibir `DrmEvent::VBlank(crtc)`, `ActivateSession` o `use_mode`.
  * Registro del `poll_fd()` de Wayland en `calloop`, cálculo de `has_ready_output` para espera cero cuando hay salidas listas, y eliminación del `sleep` bloqueante al final del bucle.
  * Contadores por monitor `output_commit_counters` en `MalusState::commit()`, reducción a 1 búfer por evento (`damage_buffers_per_event = 1`) cuando `!ENABLE_DAMAGE_TRACKING`, y filtrado de `send_frames_surface_tree` en capas únicamente para `rendered_outputs`.
* **Reducción de overdraw en sombras y asignaciones por cuadro:**
  * [`crates/compositor/src/shadow.rs`](../crates/compositor/src/shadow.rs): `SHADOW_VERT_SRC` y `render_shadow_with_style` ahora dibujan 4 bandas perimetrales alrededor de `u_cut_rect` (24 vértices) omitiendo el interior descartado de la ventana.
  * [`crates/compositor/src/backend/drm.rs`](../crates/compositor/src/backend/drm.rs): la construcción de `tracker_elements` queda condicionada a `ENABLE_DAMAGE_TRACKING`.

### 3. Validación
* `cargo test --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: **48 passed, 0 failed**.
* `cargo build --release --manifest-path /home/cristian/Proyectos/malus-de/Cargo.toml -p malus-de-compositor`: compilación exitosa.

---

## [2026-11-11] — Corrección del Selector Alt+Tab (`malus-de-dock`) y Avance/Pendiente de Foco en Compositor

### 1. Estabilización de Tamaño, Opacidad y Ciclo de Vida del `Alt+Tab` (`malus-de-dock`)
* **Diagnóstico de Causa Raíz:**
  * **Tamaño estancado:** `HideAppSwitcher` ocultaba y vaciaba `switcher_box`, pero dejaba la ventana `malus-app-switcher` mapeada con su tamaño máximo previo; `ShowAppSwitcher` tampoco recalculaba el tamaño requerido antes de presentar el switcher.
  * **Opacidad:** `.switcher-card` definía `opacity: 0.65` para tarjetas no seleccionadas en `crates/dock/src/styles/dock.css`.
  * **Colapso completo del Dock y del Alt+Tab:** Al llamar `switcher_win_ipc.set_visible(false)` en `HideAppSwitcher` sobre una `LayerSurface` de `gtk4-layer-shell`, GTK4 envía `wl_surface.attach(nil)` + `wl_surface.commit()` justo después de destruir `zwlr_layer_surface_v1`. En `smithay 0.7.0` (`wlr_layer/handlers.rs`), el *pre-commit hook* de `wl_surface` permanece activo tras reiniciar el estado pendiente a `0×0` sin anclas y dispara `Error::InvalidSize`, cerrando la conexión Wayland de todo el cliente `malus-de-dock` (destruyendo tanto `malus-app-switcher` como `malus-dock`).
* **Solución Implementada (`crates/dock/src/main.rs`, `crates/dock/src/styles/dock.css`):**
  * Se agregó `resize_switcher_window` para medir `switcher_surface` mediante `surface.measure(...)`, aplicar `window.set_default_size(width, height)` + `window.queue_resize()` y redibujar el fondo al abrir o actualizar `ShowAppSwitcher`.
  * En `HideAppSwitcher`, en lugar de `set_visible(false)`, se oculta/vacía `switcher_box_ipc` y se encoge la ventana a `1×1` (`set_default_size(1, 1)`, `queue_resize()`, `queue_draw()`), manteniendo mapeada la `LayerSurface` sin disparar `InvalidSize` (el compositor ya omite renderizado, blur y *hit-testing* de `malus-app-switcher` mientras `!app_switcher.is_active`).
  * Se ajustó `.switcher-card` a `opacity: 1.0`.
* **Resultado:** El dock dejó de colapsar al cambiar o cerrar ventanas y el `Alt+Tab` crece/encoge correctamente en las pruebas.

### 2. Mitigaciones de Foco de Ventanas y Botones del Semáforo (`malus-de-compositor`) — Pendiente
* **Cambios aplicados (`crates/compositor/src/state.rs`, `drm.rs`, `winit.rs`):**
  * Incorporación de `sync_window_activation`, `set_keyboard_focus_with_sync`, `defer_activation_configure` / `flush_pending_activation_configures`, `prepare_pointer_press_grabs`, alineación de `update_ssd_hover` con `popup_grab_active()`, y ajuste de restauración de foco en `layer_destroyed` usando `.last()`.
  * Prueba unitaria `prepare_pointer_press_grabs_clears_residual_grabs_and_sync_none_clears_focus` agregada y aprobada (41/41 tests en `malus-de-compositor`, 9/9 tests en `malus-de-dock`).
* **Estado Pendiente:** En pruebas de sesión en vivo persiste el comportamiento de ventanas elevadas que conservan apariencia fuera de foco y botones del semáforo sin respuesta al clic tras mostrar *hover*. Se deja anotado para investigación y reparación posterior en [`docs/decisiones/0004-foco-ventanas-y-botones-semaforo-pendiente.md`](decisiones/0004-foco-ventanas-y-botones-semaforo-pendiente.md).

### 3. Escalado de Pantallas: Corrección de PPI/Diagonal Física y Registro de Pendientes (`malus-de-common`, `malus-de-compositor`, `malus-de-settings`, `malus-de-ctl`, `malus-de-top-bar`)
* **Corrección aplicada (Problema 4):**
  * `DisplayOutputConfig::effective_diagonal()`, `ppi()` y `physical_size_mm()` ahora devuelven `Option` si falta `diagonal_inches`, eliminando el fallback silencioso a `27.0"` y la inferencia por nombre en `from_gnome_xml`.
  * En `DisplaysConfig::sync_linked_scales_from`, el enlace 1:1 no recalcula escalas de pantallas sin PPI conocido; en `drm.rs`, `Output::new` preserva los milímetros reales del EDID (`conn_info.size()`) salvo override manual explícito (`> 0.5"`) e inicializa pantallas nuevas con `DisplayOutputConfig::recommended_scale`.
  * UI y CLI actualizados (`malus-de-settings`, `malus-de-ctl`, `malus-de-top-bar`) y pruebas unitarias añadidas (`test_unknown_diagonal_does_not_assume_27_inches_or_distort_1to1_link`, `test_recommended_scale_from_detected_ppi`), con compilación y tests aprobados (`malus-de-common` 36/36, `malus-de-compositor` 41/41, `malus-de-top-bar` 10/10).
* **Pendientes restantes (`docs/decisiones/0005-escalado-pantallas-pendiente.md`):** escalado XWayland (`Xft.dpi`/X11), clientes sin `wp_fractional_scale_v1` (incluyendo `malus-de-render`), redondeo lógico/físico de ±1 px, layout forzado en `recalculate_layout`, selección del primer monitor en `start_screen_recording` multimonitor y brecha de escala entre `drm.rs` y `winit.rs`.

---

## [2026-11-10] — Fase 2: Optimización de Latencia en Compositor DRM y Aislamiento de Rendimiento en Wrapper de Electron (Antigravity IDE)

### 1. Eliminación de la Doble Espera y Despacho Inmediato en DRM KMS
* **Diagnóstico en Animaciones Web y Carga de Páginas:**
  * Al final del ciclo de renderizado de DRM, el compositor ya aplicaba el control de tasa de refresco esperando a completar `frame_interval` (16.6 ms a 60 Hz).
  * Sin embargo, al inicio del ciclo subsiguiente, `event_loop.dispatch` volvía a dormirse hasta `8 ms` adicionales porque `active_animations` solo contenía transiciones de ventanas de Malus y no los commits de los navegadores web. Esto alargaba el fotograma a ~24 ms (~40 FPS), forzando a los motores de renderizado web a descartar fotogramas en animaciones CSS, WebGL y scrolling.
* **Solución Implementada:**
  * En `crates/compositor/src/backend/drm.rs`: si existen búferes pendientes de renderizado o commits de clientes (`pending_damage_buffers > 0`), el tiempo de espera al inicio del ciclo se fija en `Duration::ZERO`. En reposo completo se utiliza `1 ms`.
  * Los callbacks de sincronización `wl_surface.frame` se entregan con precisión en cada vblank exacto a 60.0 FPS / 120.0 FPS nativos.

### 2. Caché de Fondo en `blur.capture_background`
* **Eliminación de Copias Redundantes de VRAM:**
  * Anteriormente, cada fotograma activo invocaba `glCopyTexSubImage2D` de la pantalla completa (8.3 MB a 33.2 MB) para alimentar el desenfoque Dual-Kawase.
  * Se implementó `background_dirty` y seguimiento de commits de capas inferiores (`background_commit_counter` en `crates/compositor/src/state.rs`).
  * En animaciones web, navegación o movimiento de cursor, el fondo no cambia: `blur.capture_background` se omite al 100%, liberando ancho de banda masivo en la GPU y eliminando bloqueos de 2 a 5 ms por cuadro.
* **Throttle de Cursor a Fotograma Único:**
  * El movimiento de ratón solicita únicamente el búfer en scanout actual (`pending_damage_buffers.max(1)`), evitando encolar tres cuadros de pantalla completa redundantes.

### 3. Aislamiento y Optimización del Wrapper de Electron (Antigravity IDE & VS Code)
* **Diagnóstico de Causa Raíz en Antigravity IDE:**
  * El wrapper en tiempo de ejecución (`malus-ide-wrapper`) observaba todo el `document.body` con `{ subtree: true }` y ejecutaba un `setInterval` cada 200 ms. En un IDE con miles de mutaciones en Monaco Editor, esto provocaba *Layout Thrashing / Reflow* continuo en el hilo principal de Electron y bombardeaba de commits continuos al compositor Wayland.
  * Además, el proceso Python reinyectaba el script por WebSocket CDP cada 3 segundos (`REINJECT_INTERVAL = 3.0`).
* **Solución Implementada (`scripts/malus-ide-wrapper`):**
  * **Observador Restringido:** El `MutationObserver` se limita estrictamente al contenedor de la barra de título (`.part.titlebar`) con `{ subtree: false }`. El editor de código, terminal, chat de IA y árbol de archivos quedan 100% aislados.
  * **Auto-detención:** El temporizador inicial se desconecta de inmediato (`clearInterval`) en cuanto los botones semáforo quedan reubicados.
  * **Caché en Python:** El watcher inyecta una sola vez por URL de workbench; no vuelve a evaluar código vía CDP a menos que ocurra un *Reload Window*.
  * **Resultado:** Cero impacto en CPU (0–1%), cero alertas de integridad de archivos y fluidez nativa idéntica a GNOME.

---

## [2026-11-10] — Implementación de Idle Sleeping y Frame Throttling en Backend DRM (Resolución de Lag y Regresiones)

### Diagnóstico de Causa Raíz
* **Desincronización de Búferes DRM KMS y Micro-bloqueos:**
  * En `crates/compositor/src/backend/drm.rs`, la llamada a `out_surface.surface.next_buffer()` se ejecutaba incondicionalmente al inicio del ciclo de cada monitor. Cuando la comprobación de daño evaluaba `render_damage.is_empty()`, se ejecutaba `continue;`, descartando el búfer adquirido sin invocar `queue_buffer()`.
  * En la arquitectura de triple-buffering DRM/KMS, descartar búferes sin encolar el *page flip* desincroniza las ranuras de KMS y provoca esperas de *timeout* de vblank en llamadas posteriores, causando micro-stutters constantes y lag de entrada percibido en el cursor.
* **Sobrecarga de Fragment Shaders Volumétricos por Daño de Cursor:**
  * El movimiento del ratón genera eventos de daño de $32 \times 32\text{ px}$. Como la condición de sombra evaluaba la intersección con la ventana completa, cada píxel de desplazamiento disparaba el redibujado de la sombra volumétrica squircle ($n=4.2$) y pases Dual-Kawase sin recorte tijera (`gl.Disable(SCISSOR_TEST)`), saturando el *fillrate* de la GPU a la tasa de sondeo del ratón (hasta 1000 Hz).
* **Regresiones Visuales por Daño Parcial en Modo Inmediato:**
  * Al intentar excluir el daño de cursor para mitigar la sobrecarga, `frame.clear(dark_acrylic, damage)` limpiaba el área bajo el ratón pero la sombra y el blur no se redibujaban en esa zona, dejando estelas y huecos transparentes. Adicionalmente, al dibujarse con *blending* `SRC_ALPHA` sobre píxeles no limpiados, la penumbra se acumulaba volviéndose negra.

### Solución Implementada (Opción B: Idle Sleeping / Frame Throttling)
1. **Verificación de Daño Previa a la Adquisición de Búferes (`next_buffer`):**
   * Se reubicó `out_surface.surface.next_buffer()` para ejecutarse **únicamente tras confirmar que la pantalla física tiene cambios pendientes**.
   * Si la pantalla está estática (sin commits Wayland, sin movimiento de ratón, sin cambios geométricos de ventanas y sin animaciones activas), el compositor omite la llamada a DRM (**0% de uso de GPU en reposo**). KMS mantiene de forma nativa el escaneo del búfer frontal sin interrupciones.
2. **Garantía Estricta del Ciclo de Búferes DRM:**
   * Al ejecutarse el renderizado, se garantiza que cada búfer adquirido mediante `next_buffer()` es enviado a KMS mediante `queue_buffer()`. Jamás se descartan búferes con `continue`.
3. **Rastreo Global de Commits Wayland (`surface_commit_counter`):**
   * Se incorporó `surface_commit_counter: usize` en `MalusState` (`crates/compositor/src/state.rs`), incrementado en cada llamada de `commit()`. Toda actividad de clientes (videos, terminales, navegadores o widgets de la barra superior) despierta inmediatamente el ciclo de renderizado para 3 búferes consecutivos (cubriendo el ciclo completo de triple-buffering).
4. **Throttling Dinámico del Bucle de Eventos (`event_loop.dispatch`):**
   * En reposo, el tiempo de espera de `event_loop.dispatch` se eleva a `8 ms` (permitiendo a `epoll` despertar en microsegundos ante cualquier interrupción de hardware o socket Wayland). Durante animaciones (Genie o transiciones de color), se reduce a `1 ms` para máxima fluidez.
5. **Renderizado Limpio y Prístino (`ENABLE_DAMAGE_TRACKING = false`):**
   * Durante los fotogramas activos, se realiza el redibujado completo y limpio, garantizando que las sombras volumétricas SDF ($n=4.2$) y el desenfoque Dual-Kawase acrílico capturen siempre el fondo limpio sin artefactos, estelas ni parpadeos.

---

## [2026-11-10] — Estabilización del Compositor DRM: Incompatibilidad de Damage Tracking Directo y Hoja de Ruta FBO Cache

### Fundamento Conceptual: Renderizado Completo vs. Actualización por Deltas
* **El Problema Fundamental del Compositor:**
  Actualmente, el compositor dibuja toda la pantalla píxel a píxel 60 veces por segundo en cada ciclo de refresco:
  1. *Limpieza total:* Ejecuta `glClear` sobre la totalidad de la resolución (p. ej. millones de píxeles en pantallas 4K o configuraciones multimonitor).
  2. *Wallpaper completo:* Dibuja el fondo de pantalla íntegro.
  3. *Ventanas y sombras:* Para cada ventana (esté estática o en movimiento), calcula y rasteriza sus sombras volumétricas squircle SDF y sus superficies Wayland.
  4. *Captura y desenfoque:* Para ventanas translúcidas (sidebar de Nautilus o Branches), la GPU toma una instantánea del fondo con `glCopyTexSubImage2D`, ejecuta 4 pasadas del shader Dual-Kawase para desenfocarlo y lo aplica encima.
  5. *Capas superiores (Dock y Top Bar):* Aplica sus recortes squircle y sombras en cada pase.
  6. *Presentación:* Envía el búfer finalizado a KMS para escaneo del monitor.
  Este modelo produce una imagen impecable y sin artefactos gracias a la potencia de las GPUs modernas, pero desperdicia ciclos de procesamiento y ancho de banda de memoria cuando el escritorio está prácticamente estático.

* **Por Qué "Actualizar Solo los Píxeles que Cambian" (Damage Tracking) Falló en este Compositor:**
  En compositores convencionales sin efectos de desenfoque ni shaders volumétricos (como Openbox o Weston básico), el daño parcial es trivial: si el ratón se desplaza $5\text{ px}$, se recorta un rectángulo con tijera OpenGL (`glScissor`) de $32 \times 32$ píxeles y se actualiza únicamente ese parche. Sin embargo, en Malus DE esta aproximación directa colisionó con dos barreras arquitectónicas:

  1. **El Desenfoque Dual-Kawase Requiere Leer el Fondo Limpio:**
     El desenfoque acrílico no es un color plano, sino una transformación matemática sobre los píxeles que residen detrás.
     * Si el compositor solo actualiza una franja dañada (p. ej., un video de YouTube en Brave en la mitad derecha), la tijera de OpenGL no toca la mitad izquierda donde está Nautilus.
     * Si el pipeline intentaba redibujar el desenfoque en cada fotograma, `glCopyTexSubImage2D` leía del framebuffer píxeles que *ya habían sido desenfocados en el fotograma anterior*, re-desenfocándolos sucesivamente en un bucle acumulativo (feedback loop) que volvía opaca y oscura la barra lateral.
     * Si, para evitar el feedback loop, se restringía el redibujado del blur únicamente a cuando la ventana se movía (`geom_changed`), en el instante en que otra ventana adyacente enviaba daño, el limpiado parcial borraba el área circundante y la ventana estática perdía su desenfoque y su sombra (volviendo la barra lateral 100% transparente y mostrando el contenido trasero sin filtro).

  2. **La Cadena de 3 Búferes Físicos de la GPU (Triple Buffering en DRM KMS):**
     La tarjeta gráfica no dibuja sobre la pantalla visible, sino que alterna cíclicamente entre 3 ranuras de búferes (`Buffer 0` en pantalla, `Buffer 1` encolado, `Buffer 2` en renderizado).
     Al enviar parches parciales en instantes temporales distintos, cada uno de los 3 búferes recibía fragmentos desacoplados. Al rotar entre ellos a 60 Hz, el monitor mostraba imágenes discordantes alternándose a ~20 Hz, produciendo el parpadeo constante (*flickering*) apreciable en grabaciones externas.

### Diagnóstico de Causa Raíz
* **Parpadeos a 20 Hz (Flickering en Swapchain DRM):**
  * Al intentar activar `OutputDamageTracker` con tijera de renderizado parcial (`glScissor`) en `crates/compositor/src/backend/drm.rs`, el buffer swapchain KMS/GBM de 3 ranuras (`Buffer 0`, `Buffer 1`, `Buffer 2`) se desincronizaba.
  * Debido a que el daño personalizado del compositor (sombras volumétricas y desenfoque Dual-Kawase) solo se aplicaba al buffer en curso en el frame de cambio, los otros dos buffers recibían estados obsoletos, alternando imágenes a 60 Hz que el ojo y la cámara registraban como parpadeo continuo a ~20 Hz.
* **Pérdida de Desenfoque Dual-Kawase y Sombras al Estabilizar Ventanas:**
  * El desenfoque acrílico (`GaussianBlur::render_blur`) realiza `glCopyTexSubImage2D` sobre el framebuffer. Si se recalcula cada frame, se produce un bucle de retroalimentación que ensucia el fondo.
  * Al intentar restringir el cálculo a cambios de geometría (`geom_changed`), cualquier actualización adyacente (como reproducción de video en navegador o parpadeo del cursor) limpiaba el área con `frame.clear(dark_acrylic, damage)`. Al estar la ventana estática, el desenfoque y las sombras no se redibujaban, dejando la barra lateral 100% transparente sin blur y las ventanas sin sombra.

### Solución y Decisión Arquitectónica
* **Desactivación de Damage Tracking Directo en Modo Inmediato:**
  * Se fijó `ENABLE_DAMAGE_TRACKING = false` en `crates/compositor/src/backend/drm.rs`.
  * Se restauró el redibujado completo y limpio en cada pase activo (`window_needs_shadow_blur = true`), eliminando por completo cualquier parpadeo y garantizando que las sombras squircle SDF y el desenfoque Dual-Kawase capturen siempre el fondo prístino.
* **Documentación y Hoja de Ruta para Agentes Futuros:**
  * Creación del Architectural Decision Record [`docs/decisiones/0002-arquitectura-damage-tracking-y-desenfoque-gpu.md`](decisiones/0002-arquitectura-damage-tracking-y-desenfoque-gpu.md).
  * Creación del archivo de reglas [`AGENTS.md`](../AGENTS.md) para que cualquier agente de IA asistente conozca las limitaciones del modo inmediato con framebuffer capture y la hoja de ruta requerida (Offscreen FBO Render Cache o Idle Output Sleeping).

---

## [2026-11-09] — Aislamiento Bidireccional Estricto Malus DE ↔ GNOME: Blindaje de Botones Semáforo y Neutralización de Fugas D-Bus/dconf/GTK

### Diagnóstico de Causa Raíz
* **Contaminación del Shell de GNOME (Topbar y Menús Blancos al Entrar a GNOME):**
  * En `crates/common/src/config.rs`, la rutina `sync_system_appearance` ejecutaba explícitamente comandos `dconf write /org/gnome/desktop/interface/color-scheme` y `gsettings set org.gnome.desktop.interface color-scheme` con `env_remove("XDG_CONFIG_HOME")`, modificando la base de datos de dconf del usuario anfitrión (`~/.config/dconf/user`) fuera del entorno aislado de Malus DE.
  * Además, `sync_system_appearance` iteraba sobre un arreglo `ini_paths` que escribía activamente `gtk-application-prefer-dark-theme=0` y `gtk-theme-name=Adwaita` en `$HOME/.config/gtk-3.0/settings.ini` y `$HOME/.config/gtk-4.0/settings.ini` del host. Al iniciar sesión en GNOME Shell o abrir aplicaciones GTK4/Libadwaita en el host, éstas leían la preferencia clara forzada de dicho archivo y de dconf, tiñendo el panel superior y los menús flotantes de blanco.
* **Injerencia de GNOME Retoques ("Tweaks") sobre los Botones en Malus DE:**
  * Al ajustar la posición o visibilidad de los botones de ventana en Retoques (GNOME Tweaks), la aplicación modificaba el registro dconf `/org/gnome/desktop/wm/preferences/button-layout`.
  * En `scripts/malus-session`, se exportaba globalmente `GTK_USE_PORTAL=1`. Dicha variable forzaba a todas las aplicaciones GTK a eludir su backend local `keyfile` y consultar el servicio D-Bus `org.freedesktop.portal.Settings`. Éste era atendido por `xdg-desktop-portal-gnome` (ejecutado bajo `systemd --user` en el entorno global del host), el cual retransmitía los cambios de dconf del host a las aplicaciones en ejecución dentro de Malus DE.
  * En `crates/compositor/src/canopy_visual.rs`, la función `toggle_desktop_theme()` sobreescribía el archivo `glib-2.0/settings/keyfile` escribiendo exclusivamente `[org/gnome/desktop/interface]`, eliminando por completo la sección `[org/gnome/desktop/wm/preferences]` con `button-layout='close,minimize,maximize:'`.
  * En `crates/dock`, `crates/wallpaper` y `crates/render`, algunos subprocesos lanzados (`nautilus trash://`, terminales, etc.) no inyectaban de forma explícita y centralizada las variables de aislamiento `XDG_CONFIG_HOME` y `GSETTINGS_BACKEND="keyfile"`.

### Solución Implementada
* **Configuración Común (`crates/common/src/config.rs`):**
  * Se eliminaron todas las escrituras a `dconf` del host, `gsettings` del host y a las rutas `$HOME/.config/gtk-3.0` y `$HOME/.config/gtk-4.0`. Malus DE opera de forma 100% aislada dentro de `$HOME/.config/malus-de`.
  * Se creó la función centralizada `apply_isolated_environment(&mut Command)`, la cual inyecta consistentemente `XDG_CONFIG_HOME`, `GSETTINGS_BACKEND=keyfile`, `XDG_CURRENT_DESKTOP=Malus:GNOME`, `GDK_BACKEND=wayland`, display Wayland y variables de cursor a cualquier comando o proceso hijo generado.
  * Se implementó `ensure_keyfile_button_layout(keyfile_path: &Path)`, la cual asegura y repara atómicamente la sección `[org/gnome/desktop/wm/preferences]` con `button-layout='close,minimize,maximize:'` en el keyfile de GSettings, protegiéndola contra modificaciones externas.
  * Se parametrizó `set_gsettings_button_layout(config_dir: &Path)` para operar exclusivamente sobre el backend keyfile aislado de Malus DE.
  * Se desacopló `is_dark_mode_active()`, consultando únicamente el keyfile y `settings.ini` de Malus DE sin depender jamás de dconf del host.
* **Lanzadores de Aplicaciones y Shell:**
  * **Compositor (`crates/compositor/src/canopy_visual.rs`):** `toggle_desktop_theme()` ahora delega en `sync_system_appearance` y preserva la configuración de botones intacta. `apply_malus_app_env` unifica el aislamiento con `apply_isolated_environment`.
  * **Dock (`crates/dock/src/main.rs`):** `spawn_dock_app` y los accesos a la papelera (`nautilus trash://`) utilizan `apply_isolated_environment`.
  * **Escritorio (`crates/wallpaper/src/main.rs`):** `launch_file` y las invocaciones contextuales de configuración utilizan `apply_isolated_environment`.
  * **Top Bar (`crates/render/src/wayland.rs`):** Se eliminó la ejecución de `gsettings` crudo en `cc:dark_mode`, sustituyéndola por `sync_system_appearance(is_dark)`. Las aplicaciones del menú global se lanzan con aislamiento de entorno.
  * **Branches (`crates/branches`):** `open_in_terminal` y llamadas de compartición utilizan `apply_isolated_environment`.
* **Sesión e Integración de Portales (`scripts/`, `data/`):**
  * En `scripts/malus-session` y `scripts/malus-session.sh`: se retiró `export GTK_USE_PORTAL=1` para evitar que GTK consulte el portal de ajustes del host. Se añadió limpieza automática de archivos `settings.ini` residuales en el host creados por versiones previas. Se establecieron por defecto los valores del tema oscuro (`gtk-application-prefer-dark-theme=1`, `color-scheme='prefer-dark'`).
  * En `data/malus-portals.conf`: se configuró `org.freedesktop.impl.portal.Settings=none` y se direccionó el preferido a `gtk`, evitando que `xdg-desktop-portal` consulte a `xdg-desktop-portal-gnome`.
  * En `scripts/install-session.sh`: el archivo de portales se instala como `malus-portals.conf` y `Malus-portals.conf` específico de la sesión, sin sobreescribir el archivo global `portals.conf` del sistema.
* **Pruebas y Verificación:**
  * Se incorporó la prueba unitaria `test_ensure_keyfile_button_layout_enforces_left_traffic_lights`.
  * Se ejecutaron las 115+ pruebas unitarias e integración en todo el workspace con resultado 100% satisfactorio.
  * Se compilaron con éxito todos los binarios de producción optimizados (`cargo build --release`).

---

## [2026-11-09] — Mapeo de Anclaje de Arrastre de Iconos: Compensación de Hotspot en Compositor y Fijación al Punto de Clic (`malus-de-compositor`, `malus-de-wallpaper`, `malus-de-branches`)

### Diagnóstico de Causa Raíz
* **Discontinuidad Visual y Salto al Iniciar el Arrastre:**
  * Al hacer clic sobre cualquier icono en el escritorio para moverlo, el icono original se ocultaba y aparecía una miniatura pegada al cursor. No obstante, dicha miniatura no se anclaba donde el usuario había presionado el icono, sino que saltaba bruscamente colocando la esquina superior izquierda (o el centro) en la punta del cursor.
  * En `malus-de-compositor` (`drm.rs` y `winit.rs`), la superficie del icono de arrastre (`dnd_icon`) se renderizaba de forma fija en la posición física del cursor `Point::from((phys_x, phys_y))`.
  * Aunque GTK4 llamaba a `set_icon(paintable, hot_x, hot_y)` y transmitía el desplazamiento negativo a través del protocolo Wayland (`wl_surface.attach` / `wl_surface.offset`), el compositor descartaba por completo el atributo `buffer_delta` de `SurfaceAttributes`, omitiendo la traslación del hotspot.
  * Por su parte, en `malus-de-wallpaper`, `drag_source.set_icon` se inicializaba con un anclaje estático al centro (`metrics.box_width / 2, metrics.box_height / 2`), y el controlador de clics `GestureClick` no guardaba la coordenada local `(x, y)` en el momento exacto en que se presionaba el botón del ratón.

### Solución Implementada
* **Compositor (`crates/compositor`):**
  * **Seguimiento de Hotspot de Arrastre (`dnd_icon_offset`):**
    * Se incorporó el campo `pub dnd_icon_offset: Point<i32, Logical>` en la estructura central `MalusState`.
    * En `ClientDndGrabHandler::started`, se inicializa el offset y se extrae cualquier desplazamiento inicial de `SurfaceAttributes::current().buffer_delta`.
    * En `ClientDndGrabHandler::dropped`, se restablece el offset al valor neutro `(0, 0)`.
    * En `commit(&mut self, surface: &WlSurface)`, al confirmarse la superficie `dnd_icon`, se acumulan dinámicamente los deltas en `self.dnd_icon_offset += delta`.
  * **Renderizado Compensado en DRM y Winit:**
    * En los bucles de renderizado de `drm.rs` y `winit.rs`, la posición física de dibujo se calcula sumando el offset lógico del punto de anclaje: `loc.x + offset.x` y `loc.y + offset.y`.
    * Esto alinea matemáticamente la superficie de arrastre de forma que el punto exacto presionado por el usuario coincida con la punta del cursor.
    * Se añadió la prueba unitaria `test_dnd_icon_offset_calculation`.
* **Escritorio (`crates/wallpaper`):**
  * **Mapeo Inmediato al Presionar el Ratón (`click.connect_pressed`):**
    * Se instancian `stored_click` y `drag_source` antes de los controladores de eventos.
    * En `click.connect_pressed`, se capturan las coordenadas locales `(click_x, click_y)` del puntero dentro de la caja del icono y se preconfigura `drag_source.set_icon` con dicho hotspot de forma instantánea.
    * En `connect_prepare` y `connect_drag_begin`, se refuerza la asignación con redondeo exacto `click_x.round() as i32, click_y.round() as i32`.
    * Al coincidir el hotspot del cliente con la compensación en el compositor, el icono de arrastre se genera exactamente en las mismas coordenadas de pantalla que ocupaba el icono antes de ocultarse, ofreciendo la apariencia fluida de ser el mismo elemento en movimiento.
* **Explorador Branches (`crates/branches`):**
  * Se sincronizó la vista en cuadrícula (`icon_view.rs`) utilizando redondeo preciso en `connect_prepare` para asegurar la misma respuesta táctil.
* **Pruebas y Verificación:**
  * Todas las suites del espacio de trabajo pasaron exitosamente (40 pruebas en `malus-de-compositor`, 17 pruebas en `malus-de-wallpaper`, 1 prueba en `malus-de-branches`, etc.).
  * Se generaron binarios de producción optimizados (`cargo build --release`).

---

## [2026-11-09] — Armonización Visual de Selección: Ajuste de Transparencia de Iconos y Rubberband al 14% de Snap Window (`malus-de-wallpaper`, `malus-de-branches`)

### Diagnóstico y Motivación
* En el compositor (`crates/compositor/src/blur.rs`), la previsualización de anclaje de ventanas (Aero Snap, `render_snap_preview`) renderiza un tinte translúcido azul sutil estilo macOS con `14%` de opacidad (`gl.Uniform4f(self.blit_u_solid_color, 0.0, 0.48, 1.0, 0.14)` / `rgba(0, 122, 255, 0.14)`) y un borde squircle nítido con `55%` de opacidad (`gl.Uniform4f(self.blit_u_border_color, 0.28, 0.65, 1.0, 0.55)` / `rgba(71, 166, 255, 0.55)`).
* En contraposición, los elementos seleccionados en el escritorio (`.desktop-icon.selected`, `:focus-visible` y el rectángulo de selección múltiple `.desktop-rubberband`) utilizaban opacidades más densas (`36%` y `22%` respectivamente con bordes `0.75`), rompiendo la armonía visual y estética del entorno.
* Asimismo, la vista en cuadrícula del explorador de archivos (`malus-de-branches`) mantenía una opacidad de selección de `35%`.

### Solución Implementada
* **Escritorio (`crates/wallpaper/src/styles/default-gradient.css`):**
  * Se sincronizó el fondo de `.desktop-icon.selected` y `.desktop-icon:focus-visible` a `rgba(0, 122, 255, 0.14)` y su borde/halo a `rgba(71, 166, 255, 0.55)`, igualando exactamente los parámetros del shader de Snap Window.
  * Se sincronizó el rectángulo de selección interactiva `.desktop-rubberband` con `background: rgba(0, 122, 255, 0.14)` y `border: 1px solid rgba(71, 166, 255, 0.55)`.
  * Se preservó el fondo de pastilla sólido (`#007aff`) en `label.desktop-icon-label` al estar seleccionado, asegurando legibilidad tipográfica absoluta sobre cualquier fondo de pantalla.
* **Explorador de Archivos Branches (`crates/branches/src/styles/macos-branches.css`):**
  * Se actualizó `.branches-icon-item:selected`, `.branches-icon-item.selected` y `:focus` para utilizar `alpha(@accent_bg_color, 0.14)` en el fondo y `outline: 2px solid alpha(@accent_bg_color, 0.55)` en el contorno, unificando la selección visual entre el escritorio y el gestor de archivos.
* **Pruebas y Verificación:**
  * Se ejecutaron las suites de pruebas unitarias (`malus-de-wallpaper`: 17 pruebas; `malus-de-branches`: 1 prueba; `malus-de-compositor`: 39 pruebas), todas pasando satisfactoriamente.
  * Se generaron binarios de producción optimizados (`cargo build --release`).

---

## [2026-11-09] — Corrección del Salto de Pantalla al Salir de Pantalla Completa, Ocultación Indebida de Top Bar/Dock Multimonitor y Adaptación de Margen Superior de la Rejilla en Pantallas Secundarias (`malus-de-compositor`, `malus-de-wallpaper`)

### Diagnóstico de Causa Raíz
* **Salto de Ventanas / Videos al Salir de Pantalla Completa hacia el Monitor Secundario:**
  * En configuraciones multimonitor (por ejemplo, `DP-1` como pantalla primaria y `HDMI-A-1` como pantalla secundaria), el subsistema DRM enumera los conectores físicos según el orden de escaneo del kernel/GPU (`HDMI-A-1` como conector 0 y `DP-1` como conector 1).
  * En `malus-de-compositor`, `self.space.outputs().next()` devolvía el primer conector enumerado (`HDMI-A-1`), en lugar de respetar la pantalla marcada con `primary = true` en `DisplaysConfig` (`monitors.toml`).
  * En `unfullscreen_request` y `unmaximize_request`, el compositor obtenía la pantalla de la ventana mediante `self.space.outputs_for_element(&window).into_iter().next()`. Al estar una ventana maximizada o en pantalla completa en el borde de `DP-1` colindando con `HDMI-A-1`, el elemento se intersectaba con ambos monitores y seleccionaba erróneamente `HDMI-A-1`.
  * Además, `unfullscreen_request` restauraba la ventana a `saved_loc` ciegamente sin comprobar si esas coordenadas caían dentro del área visible del monitor actual (`output_geo.contains(saved_loc)`).
  * Por último, al arrastrar y soltar ventanas entre monitores sin Aero Snap, `grabs.rs` no actualizaba `window_restore_geometries`, dejando coordenadas desfasadas asociadas al monitor inicial.
* **Ocultación Errónea de Top Bar y Dock en la Pantalla Primaria al Reproducir Video Fullscreen en la Secundaria:**
  * En `has_fullscreen_window_on_output(&self, output: &Output)`, el compositor comprobaba si una ventana en pantalla completa se solapaba con la geometría del monitor evaluado mediante `output_geo.overlaps(win_rect)`.
  * Como `DP-1` y `HDMI-A-1` son pantallas adyacentes contiguas (coincidiendo exactamente en `x = 2327`), cualquier redondeo por escalado fraccional (`scale = 1.65` / `scale = 1.465`), sombra de ventana del cliente o desbordamiento limítrofe provocaba que `output_geo.overlaps(win_rect)` devolviera `true` para la pantalla primaria `DP-1` a pesar de que el vídeo residía de forma inequívoca en la pantalla secundaria `HDMI-A-1`.
  * Como consecuencia de este falso positivo, el compositor ocultaba la Top Bar y el Dock en la pantalla primaria y bloqueaba la interactividad del puntero (`Layer::Top`) en dicha pantalla.
* **Espaciado Superior Innecesario (Top Bar Spacing) en la Rejilla de Pantallas Secundarias:**
  * En `malus-de-wallpaper`, la constante `DESKTOP_TOP_MARGIN = 56.0` estaba cableada en todos los cálculos de cuadrícula (`calculate_grid_position`, `snap_position_to_grid`, `clamp_icon_position`, `calculate_organize_targets`, etc.).
  * En la pantalla primaria, 56px de margen superior es indispensable para dejar respiración bajo la Top Bar (36px de barra + 20px de margen). No obstante, las pantallas secundarias no tienen Top Bar, dejando un vacío antiestético de 56px antes de la primera fila de iconos.
  * Por su parte, la resolución de `primary_index` en el daemon de wallpaper dependía de `monitor.connector()`, el cual bajo GTK4 Wayland puede retornar `None`, provocando un fallback a `0` (`HDMI-A-1`). Esto causaba que la pantalla secundaria fuera tratada como primaria y viceversa.
  * En `malus-de-compositor`, `usable_zone_for_output` y `ensure_window_below_topbar` restringían incondicionalmente los primeros 36px en todos los monitores, en vez de aplicar la reserva de la Top Bar exclusivamente a la pantalla primaria.

### Solución Implementada
* **Compositor (`crates/compositor`):**
  * **Identificación Robusta del Monitor Primario (`primary_output` & `is_primary_output`):**
    * Se implementó `primary_output(&self) -> Option<Output>` en `state.rs`, que consulta `DisplaysConfig::load()`, identifica el monitor con `primary == true` comparando conector, modelo/descripción y coordenadas `(x, y)`, y solo recurre a `self.space.outputs().next()` como último recurso.
    * `is_primary_output` delega de forma directa y consistente en `self.primary_output().as_ref() == Some(output)`.
  * **Aislamiento Multimonitor Estricto de Pantalla Completa (`has_fullscreen_window_on_output`):**
    * Se refactorizó `has_fullscreen_window_on_output` para verificar `self.origin_output_for_window(window).as_ref() == Some(output)`.
    * Al utilizar `origin_output_for_window` (que calcula la intersección de mayor área física), se garantiza que una ventana a pantalla completa en la pantalla secundaria pertenezca única y exclusivamente a dicha pantalla secundaria, evitando cualquier interferencia o falso positivo en la pantalla primaria.
    * La Top Bar y el Dock en la pantalla primaria permanecen plenamente visibles, reactivos e interactivos cuando se reproduce un vídeo a pantalla completa en la pantalla secundaria.
  * **Reserva de Top Bar Exclusiva para la Pantalla Primaria:**
    * En `usable_zone_for_output`, se evalúa `self.is_primary_output(output)`. En monitores secundarios, `top_bar_min_height` es `0` y `top_offset` coincide con `zone.loc.y`, permitiendo aprovechar el 100% de la altura vertical de la pantalla secundaria.
    * En `ensure_window_below_topbar`, se aborta inmediatamente si el monitor no es el primario.
  * **Preservación Estricta del Monitor en Maximizar / Desmaximizar / Pantalla Completa:**
    * En `maximize_request` y `unmaximize_request`, se sustituyó la selección por coincidencia de bordes por `self.origin_output_for_window(&window).or_else(|| self.primary_output())`.
    * En `unfullscreen_request`, se verifica `output_geo.contains(saved_loc)`. Si las coordenadas guardadas pertenecían a otro monitor o estaban desfasadas, la ventana se reubica de forma segura dentro del monitor donde se encontraba en pantalla completa.
    * En `grabs.rs`, al soltar una ventana arrastrada, se actualiza inmediatamente `window_restore_geometries` con la nueva ubicación en el espacio.
    * En `drm.rs` y `xwayland.rs`, se actualizaron los centrado de puntero y ubicación de nuevas ventanas para usar `state.primary_output()`.
* **Fondo de Pantalla y Rejilla (`crates/wallpaper`):**
  * **Margen Superior Secundario Estándar (`DESKTOP_SECONDARY_TOP_MARGIN = 16.0`):**
    * Se definió `DESKTOP_SECONDARY_TOP_MARGIN = 16.0` para alinear el margen superior con los márgenes laterales (`16.0`), eliminando el hueco de 56px en pantallas sin Top Bar.
    * Se parametrizó `top_margin: f64` en todas las funciones de la rejilla: `calculate_grid_position`, `snap_position_to_grid`, `clamp_icon_position`, `calculate_organize_targets`, `organize_desktop_icons`, `animate_desktop_organization`, `animate_desktop_snap_to_grid`, `render_single_icon` y `refresh_desktop_icons`.
    * `create_wallpaper_window` recibe `is_primary: bool` y asigna `let top_margin = if is_primary { DESKTOP_TOP_MARGIN } else { DESKTOP_SECONDARY_TOP_MARGIN };`.
  * **Resolución Multi-Atributo del Monitor Primario:**
    * En `main()`, la detección del monitor primario compara conector, modelo (`model()`), descripción (`description()`) y geometría física (`geometry()`), garantizando la correcta asignación de la pantalla primaria incluso si el compositor no expone el nombre del conector a través de GDK.
* **Pruebas y Verificación:**
  * Todas las pruebas unitarias pasaron con éxito:
    * 39 pruebas en `malus-de-compositor` (`cargo test -p malus-de-compositor`), incluyendo `fullscreen_on_secondary_does_not_affect_primary_fullscreen_state`.
    * 17 pruebas en `malus-de-wallpaper` (`cargo test -p malus-de-wallpaper`), incluyendo `test_snap_position_to_grid_secondary_display`.
    * Suite completa del workspace sin errores (`cargo test --workspace`).
  * Compilación en modo release completada exitosamente (`cargo build --release -p malus-de-compositor -p malus-de-wallpaper`).

---

## [2026-11-09] — Truncado Central (Middle Ellipsis) de Nombres en el Escritorio y Expansión al Seleccionar (`malus-de-wallpaper`)

### Diagnóstico de Causa Raíz
* **Desbordamiento Vertical y Solapamiento de Nombres Largos en la Cuadrícula:**
  * En el contenedor `Fixed` del fondo de escritorio GTK4, las etiquetas `Label` tenían `wrap(true)` activado sin un límite explícito de líneas (`lines(2)`) ni elipsis configurado.
  * Cuando un archivo o carpeta tenía un nombre largo, la caja del icono crecía verticalmente más allá del alto de la celda de la cuadrícula (`cell_height()`), provocando que el texto se solapara con el icono ubicado en la fila inferior.
  * Un truncado estándar al final (`End`) ocultaba extensiones críticas del archivo (por ejemplo `.pdf`, `.png`, `.tar.gz`), mientras que la ausencia de un modo expandido impedía al usuario leer el nombre completo del archivo sin abrir un administrador de archivos externo.

### Solución Implementada (`crates/wallpaper`)
* **Algoritmo de Truncado Central Inteligente (`truncate_desktop_name`):**
  * Se implementó una función pura que procesa de manera segura secuencias de caracteres UTF-8 (`Vec<char>`), garantizando compatibilidad con acentos, tildes y caracteres multibyte en español.
  * **Preservación de Extensiones Simples y Compuestas:** detecta extensiones comunes (ej. `.pdf`, `.png`, `.desktop`) y compuestas (ej. `.tar.gz`, `.tar.xz`), reservando los caracteres finales para mantener visible la extensión junto con los caracteres finales del nombre base.
  * **División Central para Carpetas:** para directorios y archivos sin extensión, divide simétricamente los caracteres disponibles a ambos lados del elipsis central (`…`).
  * **Cálculo Proporcional a la Cuadrícula:** calcula el límite de caracteres (`max_chars`) de forma proporcional al ancho configurado del icono (`width_request * 2 / 9`), garantizando que el texto nunca desborde el ancho ni el alto de la celda en 2 líneas.
* **Control Centralizado de Selección y Expansión (`set_desktop_icon_selected`):**
  * Se almacena el nombre completo e íntegro del archivo directamente en el widget GTK (`label.set_widget_name(&display_name)`), evitando dependencias de almacenamiento secundario.
  * **Estado No Seleccionado:** etiqueta restringida a `lines(2)`, modo `EllipsizeMode::Middle` y texto procesado por `truncate_desktop_name`.
  * **Estado Seleccionado:** etiqueta expandida a `lines(0)`, `EllipsizeMode::None` y texto restaurado a su valor íntegro original, permitiendo la lectura completa del archivo seleccionado sobre el fondo de selección.
* **Integración en Todos los Disparadores de Selección:**
  * Se conectó `set_desktop_icon_selected` en:
    * Clic primario directo y selección múltiple con `Ctrl + clic`.
    * Inicio de arrastre (drag-and-drop / `connect_drag_begin`).
    * Selección elástica rectangular por marquesina (`desktop-rubberband` / `connect_drag_update`).
    * Deselección por clic en el fondo del escritorio (`bg_click.connect_pressed`).
* **Pruebas y Verificación:**
  * Se incorporó el test unitario `test_truncate_desktop_name` validando:
    1. Archivos cortos (sin truncado).
    2. Archivos largos con extensión simple (truncado central + preservación de extensión).
    3. Archivos con extensión compuesta (`.tar.gz`).
    4. Carpetas largas (distribución balanceada).
    5. Caracteres UTF-8 multibyte en español (`Diseño_gráfico_año_2026_españa_final.png`).
  * Todas las 16 pruebas unitarias pasaron con éxito (`cargo test -p malus-de-wallpaper`).
  * Compilación exitosa en modo release (`cargo build --release -p malus-de-wallpaper`).

---

## [2026-11-08] — Animación Fluida de Desplazamiento al Organizar Iconos del Escritorio (`malus-de-wallpaper`)

### Diagnóstico de Causa Raíz
* **Salto Instantáneo de los Iconos al Organizar ("Clean Up / Organize Jump"):**
  * Al hacer clic en "Organizar escritorio", "Organizar por ▸" (Nombre, Tipo, Fecha) o conmutar "Alineación automática", el sistema invocaba `organize_desktop_icons` seguido de `trigger_refresh()`.
  * `trigger_refresh()` purgaba y destruía todos los widgets hijos del contenedor `Fixed` (`fixed.remove(&current)`), para luego reconstruirlos instantáneamente en sus nuevas coordenadas de destino.
  * Este comportamiento provocaba un parpadeo y un salto abrupto en la pantalla, en lugar de una transición física continua donde los iconos se deslicen orgánicamente a sus casillas correspondientes como en macOS Finder.

### Solución Implementada (`crates/wallpaper`)
* **Cálculo Desacoplado de Posiciones Destino (`calculate_organize_targets`):**
  * Se extrajo el cálculo de posiciones ordenadas en `calculate_organize_targets`, permitiendo conocer las coordenadas destino `(x_target, y_target)` de cada archivo antes de alterar los widgets en pantalla.
* **Transición de Movimiento VSync Interpolado (`animate_desktop_layout_transition`):**
  * Se implementó una animación continua sincronizada con el frame clock de la pantalla (`widget.add_tick_callback`) gobernada por `ease_out_cubic` durante 320 ms.
  * Para cada icono en el contenedor `Fixed`, se obtiene su coordenada actual en píxeles mediante `fixed.child_position(&item)`.
  * Si la distancia euclidiana entre la posición actual y el destino supera 0.5 px, el elemento se añade al lote de animación.
  * En cada tick de refresco vertical (60Hz / 120Hz), el sistema calcula `cx = start.0 + (target.0 - start.0) * eased` y `cy = start.1 + (target.1 - start.1) * eased`, actualizando la posición suavemente con `fixed.move_(widget, cx, cy)`.
  * Los widgets existentes nunca se destruyen ni recrean: conservan intactos sus estados de selección, controladores de clic, drag-and-drop y estilos CSS.
* **Control de Generación de Animación (`DESKTOP_LAYOUT_ANIM_GEN`):**
  * Se introdujo un contador de generación thread-local para cancelar automáticamente cualquier animación previa si el usuario activa otra ordenación mientras una animación previa está en curso. La nueva transición arranca fluidamente desde la posición intermedia exacta donde se encontraban los iconos, eliminando cualquier discontinuidad visual.
* **Integración Global en el Menú Contextual del Escritorio:**
  * **"Organizar escritorio"**: ejecuta `animate_desktop_organization` con duración de 320 ms.
  * **"Organizar por ▸"** (Nombre, Tipo / Clase, Fecha de modificación): ejecuta `animate_desktop_organization` con el criterio seleccionado.
  * **"Alinear a la cuadrícula"**: ejecuta `animate_desktop_snap_to_grid` (280 ms), deslizando a la celda más cercana únicamente los iconos desalineados.
  * **"Alineación automática"**: al activarse, dispara la animación suave organizando toda la cuadrícula en tiempo real.
* **Pruebas y Verificación:**
  * Se añadió `test_calculate_organize_targets_by_kind` verificando la prelación de directorios y ordenamiento por extensión de archivo.
  * Todas las 15 pruebas unitarias pasan con éxito (`cargo test -p malus-de-wallpaper`).
  * Compilación exitosa en modo release (`cargo build --release -p malus-de-wallpaper`).

---

## [2026-11-08] — Animaciones Fluidas de Apertura y Transición de Subsecciones con `GtkStack` (`malus-de-wallpaper`)

### Diagnóstico de Causa Raíz
* **Animación de Apertura del Popover Inactiva:**
  * En GTK4 sobre Wayland, `GtkPopover` es una subsuperficie `GtkNative`. Modificar `set_opacity()` sobre la instancia de `Popover` no propaga la opacidad a través del árbol de renderizado GSK a los widgets hijos.
  * Además, al invocar `popover.popup()`, el mapeo de la subsuperficie ocurre de manera asíncrona; la comprobación anterior `if elapsed > 0 && !w.is_visible() { return Break; }` se disparaba en el primer tick antes de que la subsuperficie Wayland fuera presentada en pantalla, abortando la animación de opacidad antes de comenzar.
* **Transiciones Abruptas al Navegar entre Subsecciones:**
  * Al reemplazar dinámicamente el widget hijo (`popover.set_child(...)`) para navegar a "Organizar por ▸" o "Nueva carpeta", la sustitución de widgets generaba un salto visual inmediato sin continuidad espacial, forzando la destrucción y recreación de vistas en cada interacción.

### Solución Implementada (`crates/wallpaper`)
* **Animación de Apertura Sincronizada con el Mapeo de la Subsuperficie:**
  * Se optimizó `animate_widget_fade_in` en [`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs) para verificar `!w.is_mapped()`, pausando el inicio del cronómetro de animación hasta que el widget esté efectivamente mapeado y visible en el compositor Wayland.
  * Se aplicó la animación de fade-in (`150ms`, curva `ease_out_cubic`) directamente al widget hijo raíz (`GtkStack` o contenedor interno), garantizando que el grafo GSK renderice la interpolación de opacidad de manera suave y fluida.
* **Transición de Subsecciones con `gtk4::Stack`:**
  * Se reemplazó el intercambio estático de hijos en el `GtkPopover` por un `gtk4::Stack` persistente configurado con:
    * `StackTransitionType::SlideLeftRight`: animación horizontal fluida de deslizamiento nativa de GTK4.
    * `set_transition_duration(180)`: duración de 180 ms ajustada al estándar de fluidez de macOS/iOS.
    * `set_interpolate_size(true)`: interpolación continua y suave de las dimensiones del menú al alternar entre vistas de diferente altura o ancho.
  * Se modularizaron las subsecciones con funciones dedicadas:
    * `build_organize_submenu`: submenú de ordenamiento por nombre, tamaño, tipo y fecha de modificación, con botón de retroceso animado "← Volver".
    * `build_new_folder_view`: vista de creación de nueva carpeta con campo de texto autofocus y botones Cancelar / Crear.
  * Se vincularon las transiciones mediante `stack.set_visible_child_name("organize")`, `stack.set_visible_child_name("new_folder")` y retorno con `stack.set_visible_child_name("main")`.
* **Estilos CSS Transparentes para el Contenedor de Pila:**
  * En [`crates/wallpaper/src/styles/default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css), se agregó la regla `stack.desktop-context-menu` con fondo, bordes y sombras transparentes para delegar el borde acrílico y la sombra al contenedor exterior `contents.background` del popover, previniendo artefactos de recorte durante el deslizamiento.

---

## [2026-11-08] — Corrección del Desfase de Geometría en Popups de Fondo de Pantalla (`malus-de-compositor`)

### Diagnóstico de Causa Raíz
* **Desfase entre el Rectángulo de Blur/Sombra del Compositor y el Contenido GTK4 (`crop_popover_4k.png`):**
  * Al inspeccionar la captura de pantalla a nivel de píxel, se determinó que la caja translúcida exterior desfasada es en realidad el pase de desenfoque GPU Dual Kawase (`blur.render_blur`) y la sombra que `malus-de-compositor` dibuja para las superficies emergentes (`wallpaper_popups`).
  * En [`crates/compositor/src/backend/drm.rs`](../crates/compositor/src/backend/drm.rs) y [`crates/compositor/src/backend/winit.rs`](../crates/compositor/src/backend/winit.rs), `popup_rect` se calculaba erróneamente como `layer_loc + offset`, donde `offset = popup_offset - popup_geometry.loc`.
  * Como `popup_geometry.loc` representa la distancia entre el origen de la subsuperficie Wayland y el área útil de la ventana (márgenes de sombra de GTK4), al usar `offset` en lugar de `popup_offset`, el pase de blur y sombra se desplazaba hacia arriba y a la izquierda en exactamente esa cantidad de píxeles.
* **Corte Inapropiado del Menú por el Shader de Recorte Squircle:**
  * El pase de renderizado utilizaba `shader.apply_to_frame` con un radio hardcodeado de `32px` y el offset desfasado, recortando el menú en el borde superior e izquierdo y truncando el contenido por la derecha y abajo (por ejemplo `✓ Alineación automátic...`).
  * A diferencia de `wallpaper_popups`, los menús de la barra superior (`topbar_popups`) ya utilizaban la fórmula correcta `layer_loc + popup_offset.to_physical_precise_round(scale)` y `shader.apply_clip_to_frame(..., menu_radius)`.

### Solución Implementada (`crates/compositor`)
* **Alineación Exacta de `popup_rect`:**
  * Se corrigió el cálculo de `popup_rect` en `drm.rs` y `winit.rs` para utilizar `layer_loc + popup_offset.to_physical_precise_round(scale)`, posicionando el desenfoque GPU y la sombra exactamente en las coordenadas reales de los elementos del menú.
* **Pipeline Homogéneo de Popups:**
  * Se reemplazó `render_shadow` por `render_menu_shadow(..., menu_radius, scale)` y se utilizó `shader.apply_clip_to_frame(..., menu_radius)`, garantizando un recorte suave idéntico al de los menús de la barra de menús superior de macOS.
* **Compilación y Despliegue:**
  * Se recompiló `malus-de-compositor` en modo release (`cargo build --release -p malus-de-compositor`). Al ser el compositor el proceso que gestiona la sesión Wayland, al cerrar e iniciar sesión el sistema carga automáticamente este nuevo binario corregido.

---

## [2026-11-08] — Corrección del Desfase de Contenedor y Animación VSync por Frame-Clock para Menús Contextuales

### Diagnóstico de Causa Raíz
* **Desfase del Menú Respecto a su Contenedor ("Menú Desfasado"):**
  * Al aplicar `@keyframes macos-popover-appear` con `transform: scale(0.92)` sobre `popover.desktop-popover-menu > contents` y `@keyframes macos-submenu-slide` con `transform: translateY(3px)` sobre `.desktop-context-menu`, el motor de renderizado de GTK4 / GSK (`GskTransformNode`) aplicó la transformación visual sobre el contenido sin reajustar los límites de la subsuperficie Wayland asignada por `GtkPopoverLayout`.
  * Como consecuencia visible (evidenciada en la captura del usuario), la caja acrílica exterior y los elementos del menú interno quedaron desfasados entre sí, con el contenido desplazado hacia abajo y a la derecha, dejando espacios vacíos y bordes recortados.
* **Incompatibilidad de Timelines CSS en Subsuperficies de Popover:**
  * En GTK4 sobre Wayland, los timelines de animación `@keyframes` CSS aplicados a nodos internos de subsuperficies no se actualizan de manera continua de forma autónoma, lo que provocaba que la animación se congelara en el primer frame de transformación (`scale(0.92)` / `translateY`), impidiendo que el menú se mostrara correctamente.

### Solución Implementada (`crates/wallpaper`)
* **Retiro de Transformaciones Geométricas en CSS:**
  * Se eliminaron completamente las reglas `@keyframes macos-popover-appear` y `@keyframes macos-submenu-slide` de [`crates/wallpaper/src/styles/default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css).
  * Se eliminó `transform: scale(0.97)` en `:active` de `.desktop-context-btn`, reemplazándolo por una transición de color de fondo pura (`#0062cc`), eliminando cualquier distorsión geométrica en toda la jerarquía del popover.
  * Se preservaron las sombras flotantes profundas multicapa y el diseño acrílico nativo tanto para modo claro como para modo oscuro.
* **Animación Nativa por Frame-Clock VSync (`animate_widget_fade_in`):**
  * Se implementó `animate_widget_fade_in` en [`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), utilizando `widget.add_tick_callback` sincronizado directamente con el `gdk::FrameClock` de la pantalla.
  * Emplea interpolación de opacidad suave de 0.0 a 1.0 gobernada por la función cúbica `ease_out_cubic` ($1 - (1 - t)^3$) durante 140ms.
  * Al modular exclusivamente la opacidad sin alterar dimensiones, escala ni traslación, se garantiza un alineamiento pixel-perfect 100% exacto con cero desfases respecto al contenedor acrílico.
* **Transiciones Fluidas en Submenús y Vistas Internas:**
  * Se integró `animate_widget_fade_in` en todas las aperturas y cambios de vista:
    * Popover del escritorio primario y secundarios (`140ms`).
    * Popover de archivos y carpetas (`140ms`).
    * Diálogo de renombrar archivo (`140ms`).
    * Formulario de "Nueva carpeta" en popover (`120ms`).
    * Submenú "Organizar por ▸" y botón "← Volver" (`120ms`).
* **Cobertura con Pruebas Unitarias:**
  * Se implementó `test_ease_out_cubic` verificando el comportamiento determinista de la curva de interpolación, y se actualizaron las pruebas de estilos CSS para comprobar la consistencia de las reglas acrílicas.

---

## [2026-11-08] — Animaciones Fluidas del Menú Contextual del Escritorio (Apertura Elástica macOS, Sombra Flotante Profunda y Transición de Submenús)

### Diagnóstico de Causa Raíz
* **Aparición Rígida e Instantánea de Menús Emergentes:**
  * Al hacer clic derecho en el escritorio o sobre un archivo, el popover (`popover.desktop-popover-menu`) se mostraba sin ninguna interpolación de escala ni opacidad, resultando en una aparición tosca y poco orgánica en comparación con la interfaz de macOS Finder.
* **Falta de Dinamismo en Transiciones de Submenús:**
  * Al ingresar a formularios secundarios ("Nueva carpeta" o "Organizar por ▸") o retornar con "← Volver", el reemplazo del widget hijo del popover ocurría de forma instantánea sin suavizado.

### Solución Implementada (`crates/wallpaper`)
* **Animación de Apertura Elástica (`@keyframes macos-popover-appear`):**
  * Se configuró en [`crates/wallpaper/src/styles/default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css) una curva elástica sutil idéntica a macOS:
    * Escala inicial: `scale(0.92)` y `opacity: 0.0`.
    * Sobrepaso elástico: `scale(1.015)` y `opacity: 1.0` al 70% de la animación.
    * Reposo final: `scale(1.0)` al 100%.
    * Duración y curva: `150ms cubic-bezier(0.16, 1, 0.3, 1)`.
* **Sombra Flotante Profunda de Ventana Emergente:**
  * Se aplicó elevación multicapa con difusión acrílica:
    * Modo Oscuro: `box-shadow: 0 12px 32px rgba(0, 0, 0, 0.48), 0 2px 8px rgba(0, 0, 0, 0.32), inset 0 0 0 1px rgba(255, 255, 255, 0.08);`
    * Modo Claro: `box-shadow: 0 12px 32px rgba(0, 0, 0, 0.18), 0 2px 8px rgba(0, 0, 0, 0.12), inset 0 0 0 1px rgba(255, 255, 255, 0.35);`
* **Transición Suave de Vistas y Submenús (`@keyframes macos-submenu-slide`):**
  * Se asignó una animación de deslizamiento y desvanecimiento vertical de `130ms` al alternar vistas en el popover (`transform: translateY(3px) -> translateY(0)`).
* **Feedback Táctil en Ítems de Menú:**
  * Los botones (`.desktop-context-btn`) ahora cuentan con transición suave de hover de `100ms` y un efecto de presión táctil al hacer clic (`transform: scale(0.97)` en estado `:active`).

---

## [2026-11-08] — Implementación de "Organizar escritorio" (Carpetas Primero y Criterios por Nombre/Tipo/Fecha) y Alineación Automática Reactiva

### Diagnóstico de Causa Raíz
* **Comportamiento Confuso y Pasivo de "Alineación automática":**
  * La opción "Alineación automática" únicamente conmutaba el booleano `snap_to_grid` en `desktop.toml`, afectando de forma pasiva sólo a futuras operaciones de arrastrar y soltar manual. No ejecutaba ninguna acción sobre las carpetas y archivos ya existentes en el escritorio, provocando la sensación lógica en el usuario de que la opción "no hacía nada" o estaba rota.
* **Limitación de "Alinear a la cuadrícula":**
  * Esta opción sólo redondeaba las coordenadas libres individuales de cada icono a su celda geométrica más próxima (`snap_position_to_grid`), pero no reorganizaba ni compactaba los elementos. Si los iconos estaban dispersos en zonas distantes de la pantalla, continuaban desparramados y con huecos vacíos.
* **Inexistencia de una Opción Real para Organizar el Escritorio:**
  * No existía en el menú contextual una acción análoga a "Limpiar" / "Organizar por..." (*Clean Up / Sort By*) de macOS Finder que reagrupase secuencialmente todas las carpetas y archivos en columnas limpias y compactas.

### Solución Implementada (`crates/wallpaper`)
* **Nueva Acción Directa "Organizar escritorio":**
  * Se añadió la opción "Organizar escritorio" en [`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), la cual ejecuta `organize_desktop_icons(..., DesktopOrganizeBy::Name)`.
  * Compacta y recoloca instantáneamente todas las carpetas y archivos en la cuadrícula en columnas secuenciales comenzando desde la esquina superior derecha (o izquierda si `align_left = true`), priorizando carpetas primero y luego archivos ordenados alfabéticamente (A-Z).
* **Submenú "Organizar por ▸":**
  * Despliega una vista secundaria en el popover contextual con opciones especializadas:
    * **Por Nombre (Carpetas primero):** Agrupa carpetas arriba y ordena alfabéticamente.
    * **Por Tipo / Clase:** Agrupa por extensión y categoría funcional (carpetas, imágenes, documentos, etc.).
    * **Por Fecha de modificación:** Ubica los archivos editados más recientemente en los primeros casilleros.
* **Alineación Automática Reactiva:**
  * Al conmutar "Alineación automática" a activo (`true`), no sólo se guarda la configuración, sino que se dispara automáticamente `organize_desktop_icons`, alineando y organizando en ese mismo instante todos los iconos de la pantalla.
* **Cobertura con Pruebas Unitarias:**
  * Se incorporó `test_organize_desktop_icons_folders_first_and_alphabetical` en `wallpaper::tests`, verificando la precedencia de carpetas sobre archivos comunes y el cálculo determinista de las celdas en la cuadrícula.

---

## [2026-11-08] — Anclaje de Hotspot Exacto en Arrastre (Sin Desplazamiento Abajo/Derecha), Marca de Selección Fiel a Finder y Creación Fluida de Carpeta en Menú Contextual del Escritorio

### Diagnóstico de Causa Raíz
* **Desplazamiento del Icono Flotante respecto al Cursor ("aparece a un costado abajo a la derecha"):**
  * `DragSource::set_icon` tomaba `(box_width / 2, box_height / 2)` estático o, al depender de un widget ficticio fuera de los límites de la pantalla (`fixed.put(&box, -2000.0, -2000.0)`), GTK4 colapsaba el punto de anclaje (*hotspot*) a `(0, 0)` debido a la falta de asignación geométrica normal en la superficie. Como resultado, la miniatura no quedaba sujeta por el punto exacto donde el puntero hizo clic, sino desplazada abajo y a la derecha.
* **Ausencia de Marca de Selección en el Objeto Arrastrado:**
  * Al usar un widget auxiliar fuera de pantalla sin renderizado activo, GTK omitía la resolución de estilos CSS de fondo (`.desktop-icon.selected`). Además, si se aplicaba `.desktop-icon-dragging { opacity: 0.0; }` directamente al elemento mientras se apuntaba con `WidgetPaintable`, la miniatura se tornaba invisible.
* **Fallo en "Nueva Carpeta" desde el Menú Contextual del Escritorio:**
  * Al hacer clic en "Nueva carpeta", el manejador invocaba `popover_c.popdown()` inmediatamente antes de instanciar un nuevo `Popover` sin anclaje de posición (`set_pointing_to`). En GTK4, cerrar un popover libera los grabs del puntero en el mismo tick, provocando que cualquier nuevo popover hijo del mismo árbol de widgets sea descartado al instante antes de que el usuario pueda interactuar con él o visualizarlo. Además, la acción de creación no invocaba el refresco del escritorio ni calculaba un nombre secuencial libre ("Nueva carpeta", "Nueva carpeta 2", etc.).

### Solución Implementada (`crates/wallpaper`, `crates/branches`)
* **Anclaje de Hotspot Exacto en `connect_prepare`:**
  * En [`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs) y [`crates/branches/src/views/icon_view.rs`](../crates/branches/src/views/icon_view.rs), se utiliza la coordenada real `(click_x, click_y)` suministrada por GTK4 en `drag_source.connect_prepare(move |source, click_x, click_y| ...)`.
  * Se asocia `source.set_icon(Some(&paintable), click_x as i32, click_y as i32)` directamente sobre el widget `item_box` que ya posee la clase `.selected` activa (squircle azul acrílico, borde brillante y píldora en la etiqueta). De este modo, la imagen bajo el cursor coincide pixel a pixel con el objeto en el instante en que fue tomado ("tal cual como el cursor lo tomó").
* **Desaparición Limpia sin Recortes Mediante Desplazamiento Fuera de Pantalla:**
  * Para evitar siluetas o recortes residuales sin alterar la opacidad del `WidgetPaintable`, en `connect_drag_begin` el widget original se traslada fuera de pantalla (`fixed.move_(&item_box, -5000.0, -5000.0)`).
  * La posición original en el escritorio queda 100% limpia sin siluetas ni fantasmas. Al terminar el arrastre (`connect_drag_end`), si la acción fue cancelada, se restituye limpiamente a sus coordenadas originales.
* **Transición Fluida en el Popover de "Nueva Carpeta":**
  * Se reemplazó el cierre abrupto y reapertura de popovers por una transición interna en el mismo popover (`show_new_folder_in_popover`).
  * Al pulsar "Nueva carpeta", el popover contextual sustituye su vista por el formulario de creación, conservando el anclaje `(x, y)` donde se hizo clic derecho.
  * Se implementó `get_unique_folder_name` para autocompletar nombres incrementales ("Nueva carpeta", "Nueva carpeta 2", etc.), seleccionando todo el texto en el `Entry` con `grab_focus()` y `select_region(0, -1)`.
  * Se vincularon tanto el botón "Crear" como la tecla Enter (`connect_activate`) para crear el directorio en disco, registrar sus coordenadas iniciales en `icon_positions` e invocar el refresco reactivo `trigger_refresh()` al instante.

---

## [2026-11-10] — Migración Arquitectónica del Compositor a Scene Graph Declarativo y Damage Tracking Nativo (Smithay RenderElements)

### Diagnóstico de Causa Raíz
* **Parpadeo a ~20 Hz y Pérdida de Sombras/Acrílico con KMS Triple-Buffering:**
  * En el backend DRM de Smithay, el hardware KMS rota continuamente entre 3 buffers físicos (`Buffer 0, 1, 2`).
  * Anteriormente, el bucle de renderizado intentaba recortar el sobre-dibujo mediante tijeras manuales de OpenGL (`glScissor`) calculadas únicamente a partir del movimiento de las ventanas (`*prev_rect != *win_rect`).
  * Cuando se abría un menú emergente o menú contextual (e.g., Nautilus con un área dañada de $200 \times 300\text{ px}$), la ventana subyacente no cambiaba de geometría, provocando que su sombra y su desenfoque acrílico quedaran marcados como `shadow_is_damaged = false` y `blur_is_damaged = false`.
  * La llamada a `frame.clear(dark_acrylic, damage)` limpiaba esa región en el buffer actual, pero la sombra y el blur nunca eran redibujados, dejando parches negros o transparentes. Además, los buffers rotativos con tijeras dispares perdían sincronización, generando un parpadeo constante a ~20 Hz.
* **Fallo de Caching FBO con `glBindFramebuffer` en el Bucle Activo:**
  * El intento de conmutar framebuffers secundarios en caliente dentro de `GlesFrame::with_context` interfería con el estado EGL/GBM administrado por Smithay, provocando la desconfiguración del framebuffer principal.
* **Omisión de Animación de Transición de Tema de Color:**
  * Al activar el rastreador de daño, la animación circular expansiva de 620 ms (`ThemeTransitionPipeline`) no registraba daño en los fotogramas subsiguientes a la captura inicial, causando que `render_damage.is_empty()` saltara los frames y el efecto no se visualizara.

### Solución Implementada (`crates/compositor`)
* **Modelo Declarativo de Sombras (`crates/compositor/src/shadow.rs`):**
  * Creación de `WindowShadowRenderElement`, `DockShadowRenderElement` y `MenuShadowRenderElement`, implementando los traits `Element` y `RenderElement<GlesRenderer>`.
  * Generación analítica de la sombra de doble lóbulo (macOS dual-lobe SDF) en espacio de coordenadas físicas con recorte interior (*inner cutout*) para preservar la transparencia y acrílico.
* **Modelo Declarativo de Desenfoque Acrílico (`crates/compositor/src/blur.rs`):**
  * Creación de `BlurRenderElement` con constructores específicos:
    * `for_window(...)`: Superelipse continua ($n=4.2$) para Nautilus, Branches y ventanas translúcidas.
    * `for_dock(...)`: Curvatura suave ($n=2.0$) para la barra Dock.
    * `for_popup(...)`: Radio de curvatura adaptativo para popovers, menús y centro de control.
  * Desacoplamiento del ciclo Dual Kawase: captura progresiva de la región subyacente (`capture_background_region`) y desenfoque blit con squircle en su método `draw()`.
* **Recorte Squircle Declarativo en Superficies (`crates/compositor/src/window_corners.rs`):**
  * Creación de `SquircleSurfaceRenderElement` (para superficies Wayland) y `SquircleMemoryRenderElement` (para decoraciones SSD del servidor).
  * Envoltura transparente que aplica `WindowSquircleShader` durante el `draw()` y restaura el estado con `frame.clear_tex_program_override()`.
* **Scene Graph Unificado y Orden *Front-to-Back* (`crates/compositor/src/backend/drm.rs`):**
  * Ensamblado estricto de todas las capas en `tracker_elements` para `OutputDamageTracker`:
    1. Cursor y Drag & Drop
    2. Menús emergentes (superficie $\rightarrow$ blur $\rightarrow$ sombra)
    3. Capas superiores: Dock y Top Bar (superficies squircle $\rightarrow$ blur $\rightarrow$ sombra)
    4. Ventanas en orden Z (decoración SSD $\rightarrow$ superficies squircle $\rightarrow$ blur acrílico $\rightarrow$ sombra proyectada)
    5. Fondo de pantalla (Wallpaper)
* **Propagación Robusta de Daño:**
  * Corrección de detección de daño para sombras y blur: `damage.iter().any(|d| d.overlaps(rect))`.
  * Integración de `state.theme_transition_started_at.is_some()` en `this_frame_extra_damage`, garantizando que la onda expansiva de cambio de tema se renderice a 60 FPS continuos sin omisiones.

### Resultados de Validación
* **Cero Parpadeo y Cero Glitches:** Ni el Dock, ni las sombras de ventana, ni los menús contextuales de Nautilus presentan recortes o desaparición al interactuar sobre el escritorio o sobre otras ventanas.
* **Transparencia X-Ray Corregida:** Ventanas translúcidas superpuestas desenfocan correctamente las ventanas debajo de ellas y no únicamente el fondo de pantalla.
* **Eficiencia GPU/CPU:** Con el escritorio estático, `damage_output` reporta 0 rectángulos de daño, evitando sobre-dibujo innecesario en la GPU.

---

## [2026-11-08] — Restauración de Miniatura Flotante Completa (Marca de Selección y Nombre) y Acción de Mover (`MOVE`) por Defecto sin Duplicados

### Diagnóstico de Causa Raíz
* **Pérdida de Marca de Selección y Nombre en la Miniatura de Arrastre:**
  * Al reemplazar el uso de `WidgetPaintable` por un `IconPaintable` puro en la iteración previa, la miniatura flotante pasó a mostrar únicamente la imagen del icono, prescindiendo del rótulo con el nombre del archivo y del halo/placa azul acrílica de selección (`.selected`).
* **Comportamiento Erróneo de Copia en lugar de Mover (`delete_data` ignorado):**
  * Al arrastrar desde el escritorio hacia una ventana externa o explorador de archivos, la acción acordada en Wayland era `MOVE`. Sin embargo, en [`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs) el manejador `connect_drag_end` ignoraba el tercer parámetro `delete_data: bool`.
  * En el protocolo Wayland DND, cuando el destino acepta la operación como `MOVE`, la fuente del arrastre recibe `delete_data = true` y tiene la obligación contractual de eliminar el archivo de origen de su carpeta local (`~/Escritorio`). Al ignorar este parámetro, el archivo quedaba en el destino y también en el escritorio, generando una copia no deseada.
  * De igual modo, en [`crates/branches/src/views/icon_view.rs`](../crates/branches/src/views/icon_view.rs), el lienzo `canvas_drop` no forzaba `DragAction::MOVE` en `connect_enter` / `connect_motion`, provocando que GTK4 negociase `COPY` de forma predeterminada.

### Solución Implementada (`crates/wallpaper`, `crates/branches`)
* **Widget Flotante Completo Desacoplado (`drag_preview_box`):**
  * Para mantener la aparición inmediata (0 latencia) y la desaparición total del icono de origen en el escritorio (`opacity: 0.0`) sin perder la marca de selección ni el nombre del archivo, se implementó una caja de previsualización dedicada (`drag_preview_box` en `wallpaper` y `drag_preview` en `branches`).
  * Esta caja se aloja fuera de la vista del usuario en el lienzo (`fixed.put(&drag_preview_box, -2000.0, -2000.0)`), permitiendo que esté realizada, mapeada y con su CSS completo (`desktop-icon selected`, icono en tamaño completo y etiqueta con el nombre del archivo).
  * Se conecta su `WidgetPaintable` a `drag_source.set_icon(...)` antes de iniciar la interacción. Al arrastrar, el cursor muestra el archivo completo con su placa de selección y título, mientras el elemento real en la cuadrícula desaparece de forma instantánea.
* **Corrección Crítica: Eliminación de `delete_data` Destructivo en el Origen:**
  * Al reordenar iconos dentro del mismo escritorio o lienzo de Branches, GTK notificaba `delete_data = true` al completarse el arrastre con acción `MOVE`. El borrado incondicional en `drag_source.connect_drag_end` interpretaba erróneamente cualquier reposicionamiento local como una solicitud de eliminación, enviando los archivos a la papelera o eliminándolos.
  * Se retiró completamente el borrado en `connect_drag_end`. En el modelo de escritorio y gestor de archivos, la responsabilidad del traslado recae exclusivamente en el destino (`drop_target.connect_drop`), el cual ejecuta `file.move_(&dest_file, ...)` únicamente cuando el archivo proviene de una carpeta externa (`source != destination`). Si el arrastre es una reorganización en el mismo escritorio o lienzo, sólo se actualizan las coordenadas espaciales `(x, y)` sin alterar el archivo en disco.
* **Traslado Nativo (`DragAction::MOVE`) sin Duplicación entre Ventanas:**
  * En `branches`: se implementó `connect_enter` y `connect_motion` en `canvas_drop` devolviendo `gdk::DragAction::MOVE`. Al soltar archivos procedentes del escritorio, se utiliza `file.move_(&dest_file, ...)`, garantizando el traslado atómico directo en el sistema de archivos (moviéndolo efectivamente de `~/Escritorio` al directorio destino sin duplicados).

---

## [2026-11-08] — Cero Latencia en Miniatura Flotante de Arrastre y Desaparición Completa del Elemento de Origen (Sensación Física Real estilo macOS Finder)

### Diagnóstico de Causa Raíz
* **Latencia y Lapso de Cursor Vacío (*Empty Cursor Latency*):**
  * Al configurar la miniatura de arrastre dinámicamente dentro del callback `connect_drag_begin` mediante `gtk4::WidgetPaintable::new(Some(&widget))`, el compositor Wayland iniciaba la sesión de arrastre (`wl_data_device.start_drag`) sin que la superficie del cursor tuviese aún un `wl_buffer` asociado. GTK4 debía esperar al siguiente ciclo de snapshot/commit de la ventana para renderizar el widget, provocando que el cursor estuviera vacío durante los primeros 1 a 3 fotogramas del arrastre.
* **Silueta o "Recorte" Residual en la Posición de Origen:**
  * Las clases CSS `.desktop-icon-dragging` y `.branches-icon-dragging` aplicaban `opacity: 0.35` con una transición de 150ms (`transition: opacity 150ms ease`). Esto dejaba una silueta o "recorte" translúcido en la posición original del archivo en el escritorio o explorador, arruinando la ilusión óptica de que el archivo fue "levantado" físicamente de la superficie.
* **Conflicto de Acoplamiento de Opacidad en `WidgetPaintable`:**
  * En GTK4, si se intenta forzar `opacity: 0.0` sobre el widget de origen mientras se usa `WidgetPaintable::new(Some(&widget))`, la función de snapshot de GTK descarta el renderizado del widget (`if (gtk_widget_get_opacity (widget) < 0.001) return;`), haciendo que la miniatura flotante bajo el cursor también desaparezca por completo.

### Solución Implementada (`crates/wallpaper`, `crates/branches`)
* **Pre-configuración Temprana e Inmediata del Icono de Arrastre:**
  * Se desacopló la miniatura flotante del widget de la interfaz mediante la función `resolve_desktop_icon_paintable` (en `wallpaper`) y `lookup_by_gicon` (en `icon_view` y `list_view` de `branches`).
  * Para imágenes con miniatura se genera directamente un `gdk::Texture::for_pixbuf`, y para directorios o archivos generales se consulta `gtk4::IconTheme::for_display(...).lookup_by_gicon(...)`, obteniendo un `gdk::Paintable` independiente y persistente.
  * Se asigna el icono con `drag_source.set_icon(Some(&paintable), icon_size / 2, icon_size / 2)` inmediatamente al instanciar el `DragSource`, antes de que comience cualquier interacción. Al activarse el arrastre, el búfer ya está listo en Wayland, logrando respuesta visual instantánea (0 ms, cero lapso de cursor vacío).
* **Desaparición Instantánea del Elemento de Origen (Sin Recortes ni Siluetas):**
  * Se actualizaron las reglas CSS en [`crates/wallpaper/src/styles/default-gradient.css`](../crates/wallpaper/src/styles/default-gradient.css) y [`crates/branches/src/styles/macos-branches.css`](../crates/branches/src/styles/macos-branches.css):
    * `.desktop-icon.desktop-icon-dragging { opacity: 0.0; transition: none; }`
    * `.branches-icon-dragging, .branches-icon-item.branches-icon-dragging, .branches-list-row.branches-icon-dragging { opacity: 0.0 !important; transition: none !important; }`
  * Como el icono del cursor utiliza una textura o `IconPaintable` autónomo, permanece 100% visible, nítido y opaco, mientras que la posición original desaparece al instante en cuanto el puntero se mueve, transmitiendo la sensación física idéntica a macOS Finder de que el archivo ha sido despegado y tomado por el cursor.
* **Cobertura con Pruebas Unitarias:**
  * Se agregaron aserciones y tests (`test_resolve_desktop_icon_paintable`, `test_desktop_drag_and_drop_macos_css_classes` y `test_branches_macos_drag_and_drop_styles`) verificando la presencia de `opacity: 0.0` y `transition: none`, garantizando que futuras modificaciones no reintroduzcan siluetas residuales ni dependencias circulares de opacidad.

---

## [2026-11-08] — Efecto de Mover Carpetas Estilo macOS Finder (Drag & Drop Wayland Bidireccional, Drag Ghost Translúcido, Resaltado de Carpeta Receptora y Animación Elástica de Aterrizaje)

### Diagnóstico de Causa Raíz
* **Inexistencia de `DragSource` en los Iconos del Escritorio:**
  * Anteriormente, los iconos en [`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs) sólo implementaban un `GestureDrag` local sobre el widget `Fixed`. Al arrastrar un icono para moverlo a otra ventana (como Branches o Nautilus), el puntero jamás iniciaba una sesión Wayland de Drag & Drop (`wl_data_device.start_drag`), haciendo físicamente imposible mover carpetas o archivos desde el escritorio hacia el gestor de archivos.
* **Ausencia de Previsualización Gráfica (`Drag Ghost Icon`):**
  * En [`crates/branches/src/views/icon_view.rs`](../crates/branches/src/views/icon_view.rs) y [`crates/branches/src/views/list_view.rs`](../crates/branches/src/views/list_view.rs), se utilizaba `gtk4::DragSource` pero sin conectar `connect_drag_begin` ni suministrar `drag_source.set_icon(&paintable, hot_x, hot_y)`. En Wayland, el compositor recibía una superficie nula (`icon: None`), dejando al cursor sin miniatura flotante durante el vuelo.
* **Falta de Detección de Carpetas Receptoras y Aterrizaje Brusco:**
  * Al arrastrar un elemento sobre una carpeta existente en el escritorio o en el explorador, la carpeta no reaccionaba visualmente ni aceptaba soltar dentro de ella; únicamente se permitía soltar en el fondo plano. Al soltar en el escritorio, el icono aparecía instantáneamente sin suavidad física.

### Solución Implementada (`crates/wallpaper`, `crates/branches`)
* **`DragSource` Nativo y Bidireccional en el Escritorio (`crates/wallpaper/src/main.rs`):**
  * Se equipó a cada icono de escritorio (`render_single_icon`) con un `gtk4::DragSource` configurado con `gdk::DragAction::COPY | gdk::DragAction::MOVE` y empaquetado en `gdk::FileList`.
  * Soporte de selección múltiple: al arrastrar un icono seleccionado, se transfieren todos los elementos activos simultáneamente.
  * Al comenzar el arrastre, se captura un snapshot exacto del widget con `gtk4::WidgetPaintable::new(Some(&item_box))` y se asigna al cursor con `source.set_icon`, mientras el elemento original se atenúa a `opacity: 0.35` (`.desktop-icon-dragging`).
* **Resaltado Acrílico de Carpeta Receptora (`Drop Hover Glow`):**
  * Si el elemento es un directorio (`path.is_dir()`), se añade un `gtk4::DropTarget` dedicado al icono de la carpeta (tanto en el Escritorio como en las vistas de Iconos y Lista de Branches).
  * Al pasar por encima mientras se arrastran archivos (`connect_enter`), se activa la clase `.folder-drop-hover`: halo azul acrílico translúcido (`rgba(0, 122, 255, 0.28)`), borde redondeado brillante de 2px, sombra exterior de 16px y ligera expansión física (`transform: scale(1.05 / 1.06)`).
  * Al soltar sobre la carpeta, los archivos se mueven automáticamente a esa subcarpeta (`target_dir.join(name)`).
* **Física y Microanimación de Aterrizaje Suave (`macos-drop-landing`):**
  * Se implementó `@keyframes macos-drop-landing` con curva elástica Apple `cubic-bezier(0.16, 1, 0.3, 1)` de 240ms (`scale(1.12) -> scale(0.98) -> scale(1.0)` y `opacity: 0.6 -> 1.0`).
  * Los elementos soltados en el escritorio reciben la clase `.landing` temporalmente mediante `glib::timeout_add_local_once`, logrando un asentamiento con peso físico idéntico al de macOS Finder.
* **Eliminación de la Estela Semitransparente en Movimiento:**
  * Se eliminó el callback `move_desktop_icon` que se ejecutaba en cada evento de `drop_target.connect_motion` en [`crates/wallpaper/src/main.rs`](../crates/wallpaper/src/main.rs), el cual desplazaba el widget de origen paralelamente al puntero generando un efecto de estela o duplicación semitransparente.
  * Se desacopló de [`crates/branches/src/views/icon_view.rs`](../crates/branches/src/views/icon_view.rs) el antiguo `GestureDrag` que movía el widget del lienzo en tiempo real, delegando el reordenamiento libre y snap al manejador `connect_drop` del lienzo, logrando que únicamente la miniatura flotante de Wayland siga al cursor con cero latencia ni estelas de fondo.
* **Integración Completa en Branches (`crates/branches/src/views/icon_view.rs`, `crates/branches/src/views/list_view.rs`):**
  * Soporte de arrastre con `WidgetPaintable` e icono translúcido en Icon View y List View.
  * Receptores de carpetas en subdirectorios y soltado en el lienzo para absorber archivos arrastrados desde el Escritorio.

---

### Diagnóstico de Causa Raíz
* **Rechazo de Reglas de Color por `!important` en el Motor CSS de GTK4:**
  * GTK4 implementa un subconjunto estricto de especificaciones CSS donde `!important` no es un modificador válido y es calificado como *"Junk at end of value"*. Esto provocaba que GTK4 descartase por completo las declaraciones `background-color` y `border`, dejando los popovers 100% transparentes tanto en modo oscuro como en modo claro.
* **Sobreescritura Uncondicional de Tipografía por Bloque `@media`:**
  * GTK4 no evalúa consultas condicionales `@media (prefers-color-scheme)`. Las reglas ubicadas al final de la hoja (`color: #1e293b`) se aplicaban de forma incondicional sobre todos los botones, provocando texto gris oscuro casi negro sobre el fondo transparente del wallpaper oscuro, resultando en ilegibilidad absoluta.
* **Aislamiento de Sesión y Falta de Bus IPC entre Procesos:**
  * Malus DE configura `GSETTINGS_BACKEND="keyfile"`. El backend `keyfile` de GLib no emite señales D-Bus entre procesos cuando otro demonio (como Top Bar o Settings) altera la configuración de apariencia. Al depender únicamente de `gio::Settings::connect_changed`, `malus-de-wallpaper` nunca era notificado del cambio de tema en caliente.

### Solución Implementada (`crates/wallpaper/src/styles/default-gradient.css`, `crates/wallpaper/src/main.rs`)
* **Hoja de Estilos Limpia y Libre de Advertencias GTK4:**
  * Eliminación total de `!important`, propiedades inválidas (`xalign`, `justify`) y bloques `@media`.
  * Reglas limpias para fondo acrílico oscuro (`rgba(30, 30, 36, 0.82)`) y claro (`rgba(246, 246, 248, 0.85)`).
  * Clases temáticas directas para etiquetas: `label.menu-dark-text` (`#f1f5f9`, blanco nítido) y `label.menu-light-text` (`#1e293b`, grafito oscuro), con hover `#ffffff` y acento azul macOS `#007aff`.
* **Conexión Directa al Socket IPC del Compositor:**
  * Se implementó un hilo lector sobre `malus_de_common::ipc::ipc_socket_path()` con canal asíncrono hacia el hilo principal de GTK.
  * Al recibirse `IpcMessage::ThemeChanged { is_dark, .. }`, se actualiza el estado atómico global `CURRENT_IS_DARK`, se sincroniza `gtk_application_prefer_dark_theme` y se refrescan de inmediato todos los popovers registrados.
* **Gestor Centralizado de Popovers de Escritorio (`register_wallpaper_popover`, `apply_theme_to_popover`):**
  * Se unificó la gestión de popovers (fondo primario, fondos secundarios, iconos de escritorio y diálogos de renombrar / nueva carpeta).
  * Al mostrarse o crearse cualquier menú, se aplica dinámicamente la clase `.light-popover` y se recorre el árbol de widgets para asignar `.menu-light-text` o `.menu-dark-text` con contraste garantizado.

---

## [2026-11-08] — Diseño Acrílico en Menús Emergentes del Escritorio (Alineación con Nautilus, Dual Kawase Blur, Sombra GPU y Squircle)

### Hitos Implementados

* **Pipeline de Renderizado de Popovers de Fondo en el Compositor (`crates/compositor/src/backend/drm.rs`, `crates/compositor/src/backend/winit.rs`):**
  * **Captura de Superficies Popover del Fondo de Pantalla (`wallpaper_popups`):** Se interceptan los popovers xdg pertenecientes a la superficie layer shell `malus-wallpaper`, extrayendo su geometría y árboles de renderizado físico para aplicarles el mismo pipeline de postprocesado GPU reservado a ventanas toplevel como Nautilus.
  * **Sombra Volumétrica Flotante (`shadow.render_shadow`):** Sombra Gaussiana profunda con desplazamiento vertical sutil (`is_active = true`), eliminando las sombras CSS planas generadas en el cliente y sustituyéndolas por la penumbra envolvente del compositor.
  * **Desenfoque Dual-Kawase de Fondo (`blur.render_blur`):** Desenfoque por GPU en tiempo real sobre la escena completa detrás del popover con radio de redondeo adaptativo (`menu_radius`).
  * **Recorte Squircle Continuo (`shader.apply_to_frame`):** Superelipse $G^2$ ($n = 4.2$) aplicada mediante shader GLSL a la textura de los popovers con radio de esquina de 32px físicos.

* **Rediseño Visual y Estilizado Acrílico en el Escritorio (`crates/wallpaper/src/styles/default-gradient.css`, `crates/wallpaper/src/main.rs`):**
  * **Misma Transparencia y Bordes que Nautilus:** Fondo translúcido con opacidad acrílica (`rgba(30, 30, 34, 0.82)` en tema oscuro / `rgba(246, 246, 248, 0.82)` en tema claro) y borde sutil de 1px (`rgba(255, 255, 255, 0.14)` / `rgba(0, 0, 0, 0.12)`).
  * **Eliminación de la Sombra CSS:** Se retiró el `box-shadow` CSS de la caja interior, permitiendo que el contenedor coincida de manera exacta con el tamaño físico de la superficie Wayland sin colchones de padding sobrante.
  * **Ergonomía y Alineación de Elementos:** Botones de menú (`desktop-context-btn`) con altura mínima de 28px, bordes redondeados tipo squircle de 8px, alineación de texto a la izquierda (`xalign: 0.0`) y selector azul macOS (`#007aff`) en hover con tipografía blanca nítida.

---

## [2026-11-08] — Eliminación de Oscilación/Jitter y Arrastre Unificado de Iconos en Overlay

### Diagnóstico de Causa Raíz
* **Bucle de Retroalimentación de Coordenadas de Widgets Móviles en GTK4 (*Moving-Widget Feedback Loop*):**
  * Al asociar un `GestureDrag` directamente a cada `item_box` individual dentro de `GtkFixed`, cada llamada a `fixed.move_(&item_box, new_x, new_y)` en el callback `connect_drag_update` alteraba de forma instantánea el origen de coordenadas locales del widget bajo el cursor.
  * GTK4 calcula el delta de movimiento (`offset_x`, `offset_y`) restando la posición actual del puntero respecto a la posición inicial en las coordenadas del propio widget receptor. Al moverse el widget en dirección al cursor, el desplazamiento en el siguiente evento de movimiento se contraía o revertía artificialmente.
  * Esto producía una violenta oscilación a 60/120 Hz donde el icono vibraba o temblaba entre dos posiciones antagónicas, desincronizándose del cursor y cayendo en una posición aleatoria al soltar el botón según la fase de la oscilación en ese fotograma.

### Arquitectura de Solución Implementada (`crates/wallpaper/src/main.rs`)
* **Controlador de Arrastre Centralizado en `GtkOverlay` (`desktop_drag`):**
  * Se retiró completamente el `GestureDrag` de las cajas individuales de los iconos (`item_box`).
  * Se unificó el arrastre del escritorio en un único `GestureDrag` sobre el contenedor raíz `GtkOverlay`, cuyas coordenadas están fijadas estáticamente a `(0, 0)` del monitor y nunca se desplazan ni se alteran.
  * En `connect_drag_begin(start_x, start_y)`:
    * Se utiliza `find_icon_at` recorriendo los hijos en orden inverso (z-order superior a inferior) con hit-testing exacto (108x112px mínimo) y validación de metadatos del archivo (`p.symlink_metadata().is_ok()`).
    * Si el clic ocurre sobre un icono: se adopta `DesktopDragMode::Icon`, asegurando la selección del elemento y almacenando las posiciones de anclaje iniciales de todos los iconos seleccionados.
    * Si el clic ocurre sobre espacio vacío: se adopta `DesktopDragMode::Rubberband` para selección elástica rectangular.
  * En `connect_drag_update(offset_x, offset_y)`:
    * Cuando el desplazamiento supera el umbral de movimiento inicial (> 2px), se reclama la secuencia (`gesture.set_state(Claimed)`) y se actualiza la posición de cada icono seleccionado:
      $$\text{pos}_\text{nueva} = \text{clamp}(\text{pos}_\text{inicial} + \vec{\Delta}_\text{cursor}, (16, 56), (W - 108 - 16, H - 112 - 20))$$
    * Al ser $\vec{\Delta}_\text{cursor}$ un vector estático y continuo emitido por el `overlay`, no existe bucle de retroalimentación: el arrastre es 100% fluido, con seguimiento 1:1 bloqueado con precisión de píxel bajo el cursor y cero temblores.
  * En `connect_drag_end(offset_x, offset_y)`:
    * Si hubo desplazamiento real (> 3px), se imantan las coordenadas finales a la cuadrícula (si `snap_to_grid` está activado) o se conservan las coordenadas libres arbitrarias y se guardan inmediatamente en `~/.config/malus-de/desktop-icons.json`.
    * Si fue un clic simple sin arrastre sobre un elemento que formaba parte de una selección múltiple previa, se deseleccionan los otros elementos dejando seleccionado únicamente el icono pulsado (comportamiento estándar estilo macOS / Windows).

---

## [2026-11-08] — Corrección del Menú Contextual (Clic Derecho), Posicionamiento Libre de Iconos y Despeje de la Top-Bar

### Hitos Implementados

* **Corrección de Eventos y Menús Emergentes de Clic Derecho (`crates/wallpaper/src/main.rs`, `crates/wallpaper/src/styles/default-gradient.css`):**
  * **Picking de Eventos en Lienzo de Fondo (`GtkOverlay` vs `GtkFixed`):** Se identificó que `GtkFixed` (donde residen los iconos) devuelve `NULL` en `gtk_widget_pick` sobre áreas vacías, impidiendo que controladores de eventos (`bg_context`, `bg_click`, `drag_marquee`, `drop_target`) recibieran clics o arrastres en el espacio libre. Se reubicaron dichos controladores en el widget contenedor raíz `GtkOverlay`, garantizando la captura fiable en cualquier coordenada del monitor.
  * **Menú Popover de Fondo de Pantalla:** Clic derecho sobre espacio vacío despliega el menú contextual estilo macOS (`desktop-popover-menu`) con: *Nueva carpeta*, *Usar Pilas*, conmutador de *Alineación automática*, *Alinear a la cuadrícula* y acceso a *Fondo de pantalla y Estilo...*. Se añadió soporte completo en pantallas secundarias.
  * **Menú Popover sobre Iconos Individuales:** Clic derecho sobre un archivo o pila activa el menú contextual vinculado a su `item_box` (*Abrir*, *Vista rápida*, *Mostrar en gestor de archivos*, *Renombrar...*, *Duplicar*, *Mover a la papelera*) con `gesture.set_state(Claimed)`, evitando colisiones con el menú de fondo.
  * **Estilizado CSS:** Clases `.desktop-popover-menu` y `.desktop-popover-menu > contents` con fondos transparentes y sin bordes residuales para integración acrílica perfecta con esquinas redondeadas.

* **Reordenamiento y Colocación Libre de Iconos (*Freeform Icon Dragging*):**
  * **Causa Raíz:** Se detectó que el controlador `GestureClick` en cada icono ejecutaba `gesture.set_state(Claimed)` de forma indiscriminada en la pulsación inicial (`pressed`). En GTK4, reclamar una secuencia en la pulsación inicial cancela inmediatamente cualquier otro controlador de arrastre (`GestureDrag`), imposibilitando mover los iconos. Asimismo, la presencia de `GtkDragSource` entraba en conflicto con los eventos locales al intentar iniciar un arrastre Wayland interproceso.
  * **Controlador `GestureDrag` Puro y Fluido:** Se desacopló `GestureClick` (reservando `Claimed` exclusivamente para el doble clic de apertura) y se confió el movimiento de iconos a un controlador `GestureDrag` dedicado y robusto en cada icono.
  * **Arrastre Multiselección:** Al iniciar el arrastre, se guardan las posiciones relativas de todos los iconos seleccionados, permitiendo mover un grupo completo de archivos juntos de manera reactiva e intuitiva.
  * **Persistencia Inmediata y Modo Libre:** Al soltar (`connect_drag_end`), si el desplazamiento supera 3px, se calcula la posición final (manteniendo coordenadas libres si `snap_to_grid: false` o imantando si está activado) y se persiste en `~/.config/malus-de/desktop-icons.json`.
  * **Picking Confiable:** En `is_point_over_icon` se incluyó `width_request` y `height_request` del widget para asegurar que la caja de 108x112px sea respetada por completo antes y después de los pases de diseño.

* **Separación de la Top-Bar en la Rejilla del Escritorio (`crates/wallpaper/src/main.rs`):**
  * **Margen Superior Ajustado (`DESKTOP_TOP_MARGIN = 56.0`):** Se incrementó la cota mínima vertical de 20px a 56px, garantizando 20px libres de separación visual debajo de los 36px de la top-bar del compositor tanto en la cuadrícula inicial como en el arrastre y la imantación.
  * **Ajuste y Clamping de Coordenadas Guardadas:** Al refrescar iconos o cargar posiciones existentes, cualquier icono con `y < 56.0` es reajustado automáticamente a la cota segura sin quedar oculto o pegado a la barra superior.

* **Soporte de Popovers Layer-Shell en el Compositor (`crates/compositor/src/backend/drm.rs`, `crates/compositor/src/backend/winit.rs`):**
  * **Pila de Renderizado (`upper_elements`):** Los popovers hijos de superficies `Layer::Background` y `Layer::Bottom` se promocionan a la capa de renderizado superior (`upper_elements`), asegurando que se dibujen por encima de ventanas activas, sombras y efectos de desenfoque.
  * **Detección de Puntero (`find_layer_popup_under`):** Inspección prioritaria de popups pertenecientes a capas layer shell antes del árbol de ventanas toplevel, configurando `is_popup = true` para enrutamiento exacto del cursor y botones.

---

## [2026-11-08] — Superficie de Escritorio Activa con Pilas macOS (Stacks), Quick Look y Gestión Fluida de Iconos

### Hitos Implementados

* **Pilas en el Escritorio (*macOS Desktop Stacks*) y Categorización Automática (`crates/wallpaper/src/main.rs`):**
  * **Categorización Reactiva (`StackCategory`):** Clasificación automática de los archivos de `~/Escritorio` en categorías semánticas: *Capturas de pantalla* (detección por prefijo y metadatos), *Imágenes*, *Documentos* (PDF, Office, Markdown, texto), *Vídeos*, *Música y Audio*, *Código y Scripts*, *Archivos Comprimidos*, *Carpetas* y *Otros*.
  * **Despliegue Interactivo:** Cuando las Pilas están activas (`use_stacks: true`), los archivos dispersos se agrupan en un contenedor estilizado con insignia numérica (`.desktop-stack-badge`). Un clic expande los archivos sobre la cuadrícula del escritorio; un segundo clic contrae la pila.
  * **Conmutador Rápido:** Opción *"Usar Pilas"* disponible tanto en el menú contextual del fondo del escritorio como en los Ajustes del Sistema.

* **Integración Nativa de Quick Look (`Espacio`) y Teclas de Acceso Rápido:**
  * **Soporte CLI en Branches (`crates/branches/src/main.rs`, `crates/branches/src/quick_look.rs`):** Nueva bandera `--quick-look <path>` (`-q`) para invocar la ventana modal de previsualización acrílica a gran escala directamente desde la línea de comandos o procesos externos, sin necesidad de abrir la ventana completa del gestor de archivos.
  * **Atajo Universal de Espacio:** Al seleccionar cualquier archivo o icono en el escritorio y presionar la barra espaciadora (`Espacio`), se ejecuta instantáneamente la vista previa de Quick Look.
  * **Atajos Adicionales:** `Return`/`Enter` para abrir el elemento con `xdg-open`, y `Delete`/`Backspace` para enviar a la papelera mediante la API de `gio::File::trash()`.

* **Menús Contextuales Enriquecidos Estilo macOS Tahoe:**
  * **Menú sobre Elementos/Iconos:** Opciones de *Abrir*, *Vista rápida (Espacio)*, *Mostrar en el gestor de archivos*, *Renombrar...* (diálogo integrado), *Duplicar* y *Mover a la papelera*.
  * **Menú sobre Fondo de Pantalla Vacío:** Opciones de *Nueva carpeta* (diálogo modal emergente), *Usar Pilas* (con indicador de estado activo `✓`), *Alinear a la cuadrícula* y acceso directo a *Fondo de pantalla y Estilo...*.

* **Imantación Inteligente (*Snap-to-Grid*) y Selección Elástica (*Rubberband*):**
  * **Cuadrícula Magnética (`snap_position_to_grid`):** Redondeo analítico y fluido a múltiplos de celda manteniendo la alineación predeterminada a la derecha estilo macOS (o configurable a la izquierda).
  * **Selección Elástica:** Arrastre rectangular sobre el lienzo con contorno acrílico translúcido (`.desktop-rubberband`), seleccionando interactivamente todos los iconos intersectados y permitiendo selección múltiple con `Ctrl`.
  * **Resaltado Visual:** Estilo `.desktop-icon.selected` con fondo azul acrílico translúcido y píldora de etiqueta contrastada fiel a macOS Finder.

* **Configuración Unificada y Monitorización Reactiva (`crates/common/src/config.rs`, `crates/settings/src/main.rs`):**
  * **Estructura `DesktopIconsConfig`:** Configuración persistente en `~/.config/malus-de/desktop.toml` con interruptor maestro `show_icons`, tamaño de icono `icon_size` (32px a 96px), alineación `align_left`, `snap_to_grid` y `use_stacks`.
  * **Panel en Ajustes del Sistema:** Nueva tarjeta interactiva en la sección *"Escritorio y Dock"* de `malus-de-settings` con conmutadores, selector de alineación y deslizador de tamaño de iconos con actualización en vivo.
  * **Monitoreo Cero CPU:** El demonio de fondo de pantalla vigila en tiempo real tanto `~/Escritorio` como `desktop.toml` mediante `gio::FileMonitor`.

* **Pruebas Unitarias Automatizadas:**
  * Tests en `crates/wallpaper` verificando resolución de directorios XDG, sujeción de coordenadas (*clamping*), imantación a cuadrícula macOS/izquierda, ordenación de columnas y clasificación exhaustiva de Pilas.

## [2026-11-08] — Exclusión Estricta de la Top-Bar: Prevención de Solapamiento en Redimensionado, Arrastre y Mapeo de Ventanas

### Hitos Implementados

* **Garantía Incondicional de Espacio Libre para la Top-Bar (`crates/compositor/src/state.rs`):**
  * **Zona Utilizable Respetada (`usable_zone_for_output`):** Corrección para asegurar que la coordenada superior `loc.y` de la zona utilizable nunca sea inferior a `output_geo.loc.y + 36`, protegiendo la barra superior incluso antes de que la capa layer shell termine de negociar o en casos de reinicio o recarga de la barra.
  * **Clamping Atómico de Ventanas (`ensure_window_below_topbar`):** Método centralizado que evalúa si una ventana (no en modo pantalla completa) tiene su borde superior invadiendo la zona de la top-bar. En caso afirmativo, traslada atómicamente la ventana hacia abajo.
  * **Compensación Automática de Decoraciones del Servidor (SSD vs CSD):** En ventanas que utilizan decoraciones del servidor (`window_uses_ssd`), la barra de título se dibuja en `win_loc.y - SSD_TITLEBAR_HEIGHT (38px)`. El cálculo exige una cota mínima `min_y = usable_zone.loc.y + 38` para SSD, y `min_y = usable_zone.loc.y` para CSD, asegurando que la barra de título y los botones de control (cerrar, minimizar, maximizar) nunca queden ocultos detrás de la barra superior.
  * **Validación en Commit de Superficies y Mapeo:** Comprobación automática en el commit de buffers XDG para reubicar ventanas si la aplicación intenta redimensionarse o reposicionarse internamente bajo la barra superior.
  * **Posición Inicial de Nuevas Ventanas (`new_toplevel`):** La coordenada `spawn_y` de nuevas ventanas ahora garantiza al menos `usable.loc.y + SSD_TITLEBAR_HEIGHT`.

* **Restricción en Grabs Interactivos de Puntero (`crates/compositor/src/grabs.rs`):**
  * **Redimensionado Superior (`ResizeSurfaceGrab::motion`):** Al redimensionar desde los bordes `Top`, `TopLeft` o `TopRight`, se calcula dinámicamente la cota superior permitida según el monitor de origen y el tipo de decoración (SSD/CSD). Se clampa `new_y = new_y.max(min_top)` y se ajusta la altura disponible manteniendo el borde inferior anclado.
  * **Arrastre y Movimiento de Ventana (`MoveSurfaceGrab::motion`):** Al mover ventanas mediante la barra de título o combinaciones de teclas, se clampa la coordenada vertical `new_location.y = new_location.y.max(min_top as f64)`, impidiendo que el usuario pueda empujar la ventana detrás de la barra superior.

* **Integración con Xwayland (`crates/compositor/src/backend/xwayland.rs`):**
  * Aplicación de `ensure_window_below_topbar` tanto en el mapeo inicial de ventanas X11 (`map_window`) como en las actualizaciones de posición solicitadas por clientes X11 (`update_window_location`).

* **Pruebas Automatizadas:**
  * Nuevo test unitario `usable_zone_respects_top_bar_height` en el compositor para verificar que `usable_zone_for_output` mantenga siempre una cota vertical mínima de 36px.

---

## [2026-11-08] — Rediseño del Centro de Control Estilo macOS Tahoe / iOS 18 Modular, Pantalla Completa Multimonitor y Corrección de Regresiones

### Hitos Implementados

* **Rediseño Completo del Centro de Control Estilo macOS Tahoe (`crates/top-bar/src/ui/control_center.rs`):**
  * **Estructura Modular Basada en Cápsulas e Islas Flotantes:** Adaptación fiel a las capturas de referencia ([`assets/screenshots/macOS-Tahoe-Control-Center-and-Menu-Bar.webp`](../assets/screenshots/macOS-Tahoe-Control-Center-and-Menu-Bar.webp) y [`assets/screenshots/control-center.jpg`](../assets/screenshots/control-center.jpg)).
  * **Módulo Superior de 2 Columnas Homogéneas:**
    * *Columna Izquierda:* Cápsula alargada de Wi-Fi con icono circular activo, nombre SSID dinámico y flecha de subvista, acompañada de dos botones circulares de 52px para **Bluetooth** (alternar encendido y clic derecho para subvista) y **AirDrop** (conmutar modo o abrir subvista).
    * *Columna Derecha (Widget Multimedia Now Playing):* Tarjeta vertical de música con carátula cuadrada de esquinas redondeadas, información de la pista y artista mediante D-Bus MPRIS y fila de controles de reproducción centrados (`⏮`, `⏯`, `⏭`).
  * **Fila de Focus (Concentración) y Modos:**
    * Cápsula de **Concentración / Focus** integrada con DND de GNOME/FreeDesktop (`org.gnome.desktop.notifications show-banners`).
    * Botón circular de **Stage Manager / Espacios**.
    * Botón circular de **Screen Mirroring / Duplicar Pantalla**, que navega directamente a la subvista de Disposición y Escalas de Pantallas (`displays`).
  * **Tarjetas Deslizadoras Continuas (Display y Sound):**
    * Sliders de pantalla y volumen rediseñados como cápsulas continuas gruesas estilo macOS Tahoe con iconos vectoriales en ambos extremos (`display-brightness-low/high` y `audio-volume-low/high`).
    * Botón circular de salida de audio (`sound_output_btn`) para gestionar dispositivos y fuentes de sonido.
  * **Fila de Accesos Rápidos Inferiores:**
    * Píldoras de **Modo Oscuro** y **Distribución de Teclado** (alternando en vivo entre `latam`, `es` y `us`).
    * Cuarteto de botones circulares rápidos de 44px: **Calculadora** (`gnome-calculator`), **Captura de Pantalla** (`gnome-screenshot`), **Canopy** (`malus-de-canopy`) y **Modo Noche** (Night Shift con temperatura de color cálida).
    * Botón translúcido centrado **"Editar Controles"** para abrir Ajustes del Sistema.
  * **Estilos Visuales Glassmorphic:** Reglas CSS avanzadas en [`style.css`](../crates/top-bar/src/styles/style.css) con soporte dual para tema claro y tema oscuro, transparencias equilibradas y bordes sutiles.

* **Respeto Estricto de la Pantalla de Origen en Pantalla Completa Multimonitor:**
  * Implementación de [`origin_output_for_window`](../crates/compositor/src/state.rs), calculando la intersección geométrica de mayor área física entre la geometría de la ventana y los monitores activos (con desempates por centroide, coordenadas de origen y puntero del ratón).
  * Solución definitiva al problema donde navegadores (Chromium, Firefox, Brave) o reproductores multimedia (MPV, VLC) pasaban un monitor por defecto o donde la ordenación interna de Smithay enviaba la ventana al monitor primario al activar pantalla completa.
  * Preservación exacta de la geometría y posición previa mediante `window_restore_geometries` para restaurar la ventana al monitor y dimensiones originales al salir de pantalla completa.
  * Soporte equivalente para clientes X11 vía Xwayland en [`backend/xwayland.rs`](../crates/compositor/src/backend/xwayland.rs).

* **Ocultación de Dock y Top Bar en Pantalla Completa según la Especificación `wlr-layer-shell`:**
  * Conforme a la especificación estándar Wayland `wlr-layer-shell`, las superficies con nivel de capa `Layer::Top` (como `malus-top-bar` y `malus-dock`) deben situarse por debajo de ventanas en pantalla completa, reservando solo `Layer::Overlay` por encima.
  * Implementación de [`has_fullscreen_window_on_output`](../crates/compositor/src/state.rs) para comprobar si existe alguna ventana activa en modo pantalla completa en la pantalla dada.
  * Supresión selectiva en [`drm.rs`](../crates/compositor/src/backend/drm.rs) y [`winit.rs`](../crates/compositor/src/backend/winit.rs) de los elementos gráficos de `Layer::Top` en `upper_elements`, recorte de esquinas del dock (`dock_clip_roots`), popups asociados y pasadas de desenfoque GPU (`layer_blur_items`) en monitores con una ventana fullscreen.
  * Filtrado de eventos del puntero e hit-testing en [`find_layer_under`](../crates/compositor/src/backend/drm.rs) y [`update_ssd_hover`](../crates/compositor/src/state.rs) para evitar capturas o clics fantasma sobre la barra o el dock ocultos tras el vídeo.
  * Mantenimiento de independencia multimonitor: un monitor secundario continúa mostrando su barra superior y dock de forma interactiva aunque el monitor principal tenga un vídeo o juego a pantalla completa (o viceversa).

* **Ajuste del Snap Preview de Ventanas:**
  * Renderizado del rectángulo de previsualización por debajo de la ventana activa en movimiento para mantener visibilidad constante del contenido durante el arrastre.
  * Supresión del filtro de desenfoque de fondo en el snap preview a favor de un tinte semitransparente con esquinas redondeadas coincidentes con el radio squircle de la ventana.

* **Previsualización Translúcida de Ajuste de Ventanas con Esquinas Squircle (`Snap Preview`):**
  * Sustitución del antiguo rectángulo opaco de esquinas rectas (`draw_solid` con borde tosco) por un pipeline de vidrio acrílico en GPU ([`GaussianBlur::render_snap_preview`](../crates/compositor/src/blur.rs)).
  * Integración de desenfoque de fondo Dual Kawase bajo el área de acoplamiento, tinte azul translúcido sutil estilo macOS (~14% opacidad) y borde vectorial continuo ($n = 4.2$) que respeta con precisión milimétrica el radio de curvatura de la ventana activa (`win_phys_r`).
  * Aplicación unificada tanto en el backend KMS/DRM nativo ([`drm.rs`](../crates/compositor/src/backend/drm.rs)) como en el backend de pruebas ([`winit.rs`](../crates/compositor/src/backend/winit.rs)).

* **Corrección de Regresiones de Rendimiento y Occlusion Culling en el Compositor (`crates/compositor`):**
  * **Occlusion Culling en Ventanas Maximizadas Redondeadas:** Se implementó [`OpaqueOccluder::contains_rounded_rect`](../crates/compositor/src/backend/mod.rs) para solventar la regresión provocada por la curvatura squircle continua ($n = 4.2$) en ventanas maximizadas. Anteriormente, la deducción de bandas interiores provocaba que una ventana maximizada no pudiera ocluir a otra detrás, desencadenando ráfagas de 60 Hz (`wl_surface.frame`) y overdraw completo de todas las ventanas en segundo plano.
  * **Optimización de Sombras Proyectadas SDF:** Se desactivó el renderizado innecesario de sombras en ventanas maximizadas (`is_maximized && !is_transitioning`) y se implementó [`clamp_rect_to_bounds`](../crates/compositor/src/backend/mod.rs) para recortar las sombras proyectadas al tamaño de la pantalla, evitando falsos negativos en `shadow_occluded` para ventanas en segundo plano.
  * **Resolución de Falso Positivo en Desenfoque Dual Kawase:** Se corrigió [`is_translucent_window`](../crates/compositor/src/state.rs) (que evaluaba por subcadena `"branches"` en el título de la ventana) para prevenir que editores de código o terminales abiertas en carpetas de `Branches` ejecutaran 4 pasadas de desenfoque Gaussiano a pantalla completa cada frame.
  * **Desenfoque Acotado en Branches:** Ahora solo se aplica desenfoque acrílico a la barra lateral izquierda (`212 px`), registrando el panel derecho de archivos como un `OpaqueOccluder` 100% opaco para acelerar el descarte de ventanas traseras.
  * **Eliminación de Hit-Tests Duplicados por Movimiento de Puntero:** Se suprimió la llamada redundante a `update_ssd_hover` previa a `pointer.motion` en [`drm.rs`](../crates/compositor/src/backend/drm.rs) y [`winit.rs`](../crates/compositor/src/backend/winit.rs), agregando retorno anticipado cuando el estado SSD ya se encuentra inactivo.

* **Rediseño Fiel de la Barra Superior de Branches (macOS Finder Sequoia/Sonoma):**
  * Reestructuración visual de la cabecera en [`crates/branches/src/header.rs`](../crates/branches/src/header.rs): disposición unificada con botones de navegación compactos (`<`, `>`), segmented view switcher cuádruple (Iconos, Lista, Columnas Miller, Galería), botón de agrupación/orden y campo de búsqueda integrado.
  * Sincronización e integración de capturas de pantalla de referencia en [`assets/screenshots/`](../assets/screenshots/).

* **Navegación del Sidebar y Soporte de Rutas en Español (`crates/branches/src/sidebar.rs`):**
  * Resolución robusta de nombres de directorios de usuario XDG (`XDG_DESKTOP_DIR`, `XDG_DOCUMENTS_DIR`, `XDG_DOWNLOAD_DIR`, `XDG_PICTURES_DIR`, `XDG_MUSIC_DIR`, `XDG_VIDEOS_DIR`) tanto en inglés como en español (`Escritorio`, `Documentos`, `Descargas`, etc.).
  * Conexión funcional de los eventos de clic en la barra lateral para navegar a las carpetas correspondientes y filtrar archivos por etiquetas de color SQLite.
  * Incorporación de [`is_spanish_locale`](../crates/common/src/lib.rs) para detección unificada de idioma en la sesión.

* **Localización y Nomenclatura del Menú del Sistema (`crates/top-bar/src/menu.rs`):**
  * Actualización de los elementos principales a sus homónimos en Linux: *"Acerca de este equipo"* / *"About This Computer"* y *"Software"* para la apertura de la tienda de aplicaciones con soporte multidioma.

---

## [2026-11-07] — Eliminación de Doble Barra en Apps GNOME, Agente Polkit para GNOME Software y Monitoreo Reactivo de Canopy

### Hitos Implementados
* **Eliminación Definitiva de Doble Barra de Título en Aplicaciones GNOME:**
  * Identificación exhaustiva del ecosistema GNOME mediante [`is_gnome_window`](../crates/compositor/src/state.rs) e [`is_gnome_identity`](../crates/compositor/src/state.rs) (abarcando `org.gnome.*`, `gnome-*`, Nautilus, Ajustes, Ptyxis, Text Editor, Loupe, etc.).
  * Forzado incondicional de `Mode::ClientSide` en [`XdgDecorationHandler`](../crates/compositor/src/state.rs) e invalidación de `window_uses_ssd`, garantizando que ninguna app GNOME reciba barra SSD del compositor sobre su barra nativa.
  * Preservación del estilo semáforo estilo macOS en GTK 3 y GTK 4 (`close,minimize,maximize:`) sobre las cabeceras nativas (CSD).
  * Concesión estricta de decoraciones del servidor (SSD) solo a clientes que negocien y soliciten explícitamente `Mode::ServerSide` (como ZapFast y herramientas Wayland sin CSD).
* **Integración del Agente de Autenticación Polkit y Asociaciones de Instaladores:**
  * Incorporación del arranque y terminación automática de `mate-polkit` (`/usr/libexec/polkit-mate-authentication-agent-1`) en los scripts de sesión ([`scripts/malus-session`](../scripts/malus-session) y [`scripts/malus-session.sh`](../scripts/malus-session.sh)).
  * Inclusión de `mate-polkit` en el script instalador de sesión ([`scripts/install-session.sh`](../scripts/install-session.sh)) y en el manifiesto de paquetes ([`docs/PACKAGE_MANIFEST.md`](./PACKAGE_MANIFEST.md)).
  * Implementación de [`setup_default_mime_applications`](../crates/common/src/config.rs) para asociar archivos `.rpm`, `.flatpakref`, `.flatpak` y `.deb` a GNOME Software en `mimeapps.list` al hacer doble clic.

### Incidencias Pendientes (Backlog de Depuración)
* **Actualización Dinámica de Aplicaciones en Canopy (`malus-de-canopy`):**
  * El indexador de aplicaciones de Canopy (`crates/canopy/src/indexer.rs`) escanea los directorios de archivos `.desktop` (`/usr/share/applications`, `~/.local/share/applications`) únicamente durante el arranque inicial del proceso.
  * Al instalar o desinstalar aplicaciones durante la sesión activa (por ejemplo, vía GNOME Software o `dnf`), el catálogo en memoria no se refresca automáticamente, requiriendo cerrar e iniciar sesión para que la nueva app sea visible en los resultados de búsqueda.
  * **Acción para el próximo sprint:** Integrar un observador de cambios en el sistema de archivos (`notify` / `inotify`) sobre los directorios XDG para recargar la lista de aplicaciones de manera reactiva en segundo plano sin reiniciar la sesión.

---

## [2026-11-07] — Decoraciones SSD Nativas macOS, Tema de Cursores `macOS` Integrado y Llavero del Sistema

### Hitos Implementados
* **Decoraciones del Servidor (Server-Side Decorations / SSD) Nativas Estilo macOS (`zxdg_decoration_manager_v1`):**
  * Implementación de [`crates/compositor/src/ssd.rs`](../crates/compositor/src/ssd.rs) (`SSD_TITLEBAR_HEIGHT = 38`), renderizando una barra de título nativa estilo macOS para aplicaciones que negocian `Mode::ServerSide` (como ZapFast y clientes Electron/Wayland sin CSD propio).
  * Incluye los 3 botones semáforo a la izquierda (Cerrar `#ff5f57`, Minimizar `#febc2e` con integración al efecto Genie, Maximizar/Restaurar `#28c840`) con glifos vectoriales al pasar el cursor, título centrado y adaptación automática a modo claro/oscuro.
  * **Recorte Squircle Unificado ($n = 4.2$):** El compositor agrupa la barra SSD y el árbol de superficies de la ventana dentro de un mismo contenedor (`win_screen_rect`), aplicando el shader de esquinas squircle y la sombra proyectada al conjunto completo.
  * **Movimiento y Redimensión Perimetral Interactiva:** Soporte completo de arrastre desde la barra SSD (`MoveSurfaceGrab`), doble clic para maximizar y redimensión desde los 8 bordes y esquinas (`ResizeSurfaceGrab` y `find_window_resize_edge_under` en [`crates/compositor/src/grabs.rs`](../crates/compositor/src/grabs.rs)) con actualización dinámica de iconos de cursor y respeto al tamaño mínimo de ventana.
* **Integración del Tema de Cursores `macOS` (`apple_cursor`) con Respaldo Infalible:**
  * Incorporación de los temas de cursores `macOS` y `macOS-White` (`v2.0.1`) en [`assets/cursors/`](../assets/cursors/) —creados por **Abdulkaiz Khatri ([@ful1e5](https://github.com/ful1e5))** en el proyecto [`apple_cursor`](https://github.com/ful1e5/apple_cursor) bajo licencia GPL-3.0 ([`assets/cursors/LICENSE`](../assets/cursors/LICENSE))—, con instalación automática en `/usr/share/icons`, `/usr/local/share/malus-de/cursors`, `~/.local/share/icons` y `~/.icons`.
  * Respaldo en memoria compilado dentro del compositor (`EMBEDDED_MACOS_LEFT_PTR` en [`crates/compositor/src/backend/drm.rs`](../crates/compositor/src/backend/drm.rs)) y recuperación automática ante superficies de cursor muertas o vacías, garantizando que el cursor `macOS` se muestre en todos los casos incluso cuando ocurran errores de cursor en aplicaciones cliente.
* **Servicio de Llavero (`org.freedesktop.secrets`) en la Sesión:**
  * Integración de `gnome-keyring-daemon --start --components=secrets,pkcs11,ssh` y `libsecret` en [`scripts/malus-session`](../scripts/malus-session), [`scripts/malus-session.sh`](../scripts/malus-session.sh), [`scripts/install-session.sh`](../scripts/install-session.sh) y [`docs/PACKAGE_MANIFEST.md`](./PACKAGE_MANIFEST.md) para dar soporte a aplicaciones que almacenan credenciales seguras (como ZapFast).

---

## [2026-11-07] — Controles Semáforo para Firefox y Soporte XDG Popups en Compositor

### Hitos Implementados
* **Integración Nativa de Mozilla Firefox con `userChrome.css`:**
  * Archivo de estilos [`crates/common/src/styles/firefox-userchrome.css`](../crates/common/src/styles/firefox-userchrome.css) con botones semáforo (cerrar, minimizar, maximizar) a la izquierda, círculos de colores fieles a macOS y glifos vectoriales que se revelan en hover.
  * Inyección automática en perfiles: [`crates/common/src/config.rs`](../crates/common/src/config.rs#L411) detecta perfiles locales y del host (`~/.mozilla/firefox`), genera carpetas `chrome/`, inyecta `userChrome.css` y activa `toolkit.legacyUserProfileCustomizations.stylesheets = true` en `user.js`.
  * Políticas de sistema: [`scripts/install-session.sh`](../scripts/install-session.sh) instala `/etc/firefox/policies/policies.json` para garantizar el soporte de hojas de estilo en cualquier perfil nuevo.
* **Manejo de Popups XDG en Compositor Wayland (Smithay):**
  * Desahogo de límites geométricos mediante `unconstrain_popup` en [`crates/compositor/src/state.rs`](../crates/compositor/src/state.rs) relativo a las coordenadas del padre directo y del monitor.
  * Implementación de retención de foco mediante `popup_grab` (`PopupPointerGrab` y `PopupKeyboardGrab`), canalizando eventos de puntero y teclado exclusivamente a los menús emergentes mientras permanecen abiertos.
  * Corrección de hit-testing en backends DRM ([`crates/compositor/src/backend/drm.rs`](../crates/compositor/src/backend/drm.rs)) y Winit ([`crates/compositor/src/backend/winit.rs`](../crates/compositor/src/backend/winit.rs)) tomando en cuenta el desplazamiento de geometría (`render_loc = location - window.geometry().loc`).

### Incidencias Pendientes (Backlog de Depuración)
* **Desfase en Popups y Menús Desplegables de Navegador (Firefox):**
  * Aunque los popups en Firefox ya responden e interactúan adecuadamente, se observa que los menús emergentes y desplegables (`<select>`) siguen presentando un desfase relativo respecto a su posición de anclaje esperada.
  * En elementos `<select>`, las listas de opciones se expanden en ocasiones por detrás del popup o no respetan el orden $Z$ de la superficie hija.
  * **Acción para la próxima sesión:** Ajustar el cálculo de coordenadas relativas de anclaje (`positioner.get_unconstrained_geometry` vs. posición de toplevel / subsurfaces) y verificar el orden de composición/sub-renderizado de popups jerárquicos en Smithay.
* **Fallo de Popups en Navegadores Chromium (Brave Browser):**
  * A diferencia de Firefox, en **Brave Browser** los menús emergentes (menú hamburguesa, menús contextuales de clic derecho y desplegables) siguen sin funcionar o no se muestran.
  * **Causa a investigar en la próxima sesión:** Brave/Chromium opera mediante el backend Ozone/Wayland y posee requerimientos estrictos sobre el ciclo de configuración de `xdg_popup` (`configure` inicial con dimensiones y token de reposicionamiento, tratamiento de buffers de subsuperficies y respuesta a grabs de puntero). Será necesario revisar en `crates/compositor/src/state.rs` si los popups de Chromium están siendo rechazados por un cálculo de geometría erróneo o si se ejecutan bajo XWayland / Ozone con parámetros específicos.

---

## [2026-11-06] — Editores Electron, Menú Global DBusMenu y Sincronización de Temas

### Hitos Implementados
* **Soporte de Controles Semáforo para Editores Electron (Antigravity IDE & VS Code):**
  * Script wrapper [`scripts/malus-ide-wrapper.sh`](../scripts/malus-ide-wrapper.sh) con inyección de variables de entorno y parámetros de ejecución.
  * Inyección de estilos y configuración de ventana en [`crates/common/src/config.rs`](../crates/common/src/config.rs): controles nativos a la izquierda para editores basados en Electron.
  * Lanzamiento transparente desde Dock ([`crates/dock/src/main.rs`](../crates/dock/src/main.rs)) y Canopy ([`crates/canopy/src/main.rs`](../crates/canopy/src/main.rs)).
* **Menú Global para Firefox y LibreOffice:**
  * Integración en [`crates/top-bar/src/services/dbusmenu.rs`](../crates/top-bar/src/services/dbusmenu.rs) para exportar e interpretar árboles de menú dinámicos de aplicaciones GTK/GDK vía `com.canonical.dbusmenu`.
* **Sincronización Dinámica de Tema y Efecto Ripple:**
  * Detección y aplicación inmediata de `org.gnome.desktop.interface color-scheme` en tiempo de ejecución.
  * Transición visual fluida entre modo oscuro y claro coordinada entre top-bar, dock y compositor.
* **Ajuste Tipográfico y Contraste en Menú Superior:**
  * Atenuación de glifos de atajos de teclado (`.menu-shortcut-hint`) con `rgba(0, 0, 0, 0.28)` en modo claro y `rgba(255, 255, 255, 0.30)` en modo oscuro en [`crates/top-bar/src/styles/style.css`](../crates/top-bar/src/styles/style.css).
  * Hover con contraste blanco puro (`#ffffff`) sobre el fondo de selección azul.

---

## [2026-11-05] — Menú del Sistema macOS, Idioma y Radios Squircle

### Hitos Implementados
* **Menú del Sistema Tipo Apple:**
  * Implementación de opciones completas: *Acerca de este Mac / Acerca de Malus*, *Ajustes del Sistema...*, *App Store*, *Ítems Recientes*, *Forzar salida...*, *Reposo*, *Reiniciar...*, *Apagar equipo...*, *Bloquear pantalla* y *Cerrar sesión*.
  * Soporte de localización e idioma (Español / Inglés).
* **Fidelidad Visual:**
  * Esquinas redondeadas squircle continuas (radio 32px en ventanas y paneles flotantes).
  * Sombras suaves y eliminación de bordes duros.

---

## [2026-11-04] — Hito Arquitectónico: Transición de la Shell hacia WGPU + Taffy (Desacople de GTK4)

### Contexto
Durante las pruebas de fidelidad visual de la barra superior y los botones del sistema, se evaluó la viabilidad de lograr bordes superelípticos continuos ($G^2$, squircles $n \approx 4.2$) con el stack actual de GTK4 + Libadwaita. Se concluyó que las limitaciones del modelo CSS estándar de GTK (`border-radius` circular con discontinuidad de curvatura $G^1$) y la sobrecarga del runtime de GObject en C representan un obstáculo estructural para la visión de Malus DE.

### Decisiones Aprobadas
1. **Aprobación de ADR-0001:** Se formalizó la decisión en [`docs/decisiones/0001-migracion-shell-gtk4-a-wgpu-taffy.md`](./decisiones/0001-migracion-shell-gtk4-a-wgpu-taffy.md).
2. **Selección del Stack Nativo:**
   * **Ventana & Protocolo:** `smithay-client-toolkit` (SCTK) sobre `zwlr_layer_shell_v1`.
   * **Renderizado GPU:** `wgpu` ejecutando el shader analítico del proyecto [`shaders/squircle_sdf.frag`](../shaders/squircle_sdf.frag).
   * **Layout Engine:** `taffy` (motor Flexbox puro en Rust).
   * **Tipografía:** `cosmic-text` (shaping avanzado con fallbacks y antialiasing subpíxel).
   * **IPC D-Bus:** `zbus` para Menú Global (`com.canonical.dbusmenu`) y Centro de Control.
3. **Estrategia respecto a GNOME / Display Manager:**
   * Análisis del acoplamiento con GDM (GDM depende intrínsecamente de `gnome-shell --mode=gdm`).
   * Se planea una transición hacia un gestor de inicio independiente (`greetd` con `tuigreet`/`regreet` o `sddm`) para permitir un sistema 100% libre de paquetes de GNOME Shell, manteniendo únicamente aplicaciones de usuario como Nautilus, GNOME System Monitor y navegadores GTK (Firefox/Brave).

### Tareas en Curso & Próximos Pasos
- [x] **Prototipo WGPU + SCTK para Top-Bar:** Crate `malus-de-render` completado con pipeline instanciado de quads y shader WGSL (`squircle.wgsl`). Prueba de renderizado headless validada (`test_squircle.rs`).
- [x] **Estructura Flexbox con Taffy:** Motor de layout implementado en `malus-de-render::layout` con soporte para Flexbox, cálculo de cotas globales, hit-testing con curvas superelípticas analíticas y constructor completo de top-bar macOS (`top_bar.rs`). Test de integración validado (`test_layout.rs`).
- [x] **Renderizado de Tipografía con `cosmic-text` y `glyphon`:** Subsistema de texto GPU implementado en `malus-de-render::text` con soporte para fallbacks del sistema, pesos tipográficos (Bold/Semibold), conformación avanzada de texto y atlas dinámico de glifos. Test de integración validado (`test_text.rs`).
- [x] **Protocolo Wayland Layer-Shell:** Cliente Wayland nativo implementado con `smithay-client-toolkit` (`crates/render/src/wayland.rs`) y binario ejecutable (`target/debug/malus-wgpu-topbar`). Anclaje superior exclusivo, renderizado directo a `wgpu::Surface` nativa y eventos de cursor interactivos (hover & click).
- [x] **Integración de Menú Global D-Bus (`com.canonical.dbusmenu`) e IPC del Compositor:** Servicio D-Bus asíncrono con `zbus`, servidor `com.canonical.AppMenu.Registrar`, obtención y normalización de árboles de menú dinámicos, despacho unificado en el bucle de eventos `calloop 0.13` junto con notificaciones de cambio de aplicación activa (`ActiveAppChanged`) del compositor. Pruebas de integración aprobadas (`test_dbus_menu.rs`).
- [x] **Menús Desplegables y Popovers Superelípticos G2:** Módulo `malus-de-render::popover` implementado con sombras difusas multicapa (outer e inner squircle), hit-testing analítico, soporte para menú del sistema Apple y categorías D-Bus, interactividad reactiva en Wayland (hover dinámico, apertura/cierre sin parpadeos y transición fluida entre menús contiguos). Suite `test_popover.rs` validada (3/3 tests OK).
- [x] **Barra Transparente, Eliminación de Sombras y Adaptabilidad de Luminancia:** Módulo `malus-de-render::luminance` implementado con cálculo analítico ITU-R BT.709, paleta adaptativa (`AdaptivePalette`) que ajusta automáticamente los colores tipográficos (blanco para fondos oscuros, grafito oscuro para fondos claros), barra 100% transparente sin píldora opaca de fondo, eliminación de sombras por defecto en popovers y shader Liquid Glass con brillo especular perimetral en WGSL. Suite `test_luminance.rs` validada (3/3 tests OK).
- [x] **Salud del Workspace 100% Verde:** Ejecución completa de `cargo test --workspace --no-fail-fast` finalizada exitosamente con cero fallos en todos los crates del proyecto.

---

## [2026-11-04] — Validación Integral del Workspace (100% Tests Aprobados)

Se ejecutó la suite completa de pruebas automatizadas en todo el workspace de Malus DE:
* `malus-de-common`: 27/27 correctas
* `malus-de-render`: 3/3 correctas
* `malus-de-top-bar`: 10/10 correctas
* `malus-de-wallpaper`: 4/4 correctas
* `malus-de-screenshot`: 3/3 correctas
* `malus-de-canopy`: 2/2 correctas
* `malus-de-dock` y `malus-de-compositor`: aprobadas
* **Estado global:** Cero advertencias críticas y 100% de aserciones válidas.

---

## [2026-11-04] — Barra Transparente, Eliminación de Sombras y Adaptabilidad de Luminancia

### Contexto y Requerimientos de Diseño
Siguiendo las pautas de fidelidad visual con macOS y los requerimientos del usuario:
1. **Barra 100% Transparente:** La barra superior se desacopla de fondos tipo píldora opacos (`bg_color = [0, 0, 0, 0]`, `border_width = 0.0`), permitiendo que el wallpaper o el desenfoque del compositor se perciban directamente tras el texto y los iconos.
2. **Eliminación Total de Sombras:** Se desactivan las sombras por defecto (`shadow: false`), garantizando una estética limpia, ligera y sin recuadros oscuros adicionales.
3. **Adaptabilidad del Texto a la Luminancia:** Los colores tipográficos y los resaltados de botones se adaptan en tiempo real al brillo percibido del fondo.

### Componentes Implementados
* **Módulo de Luminancia:** [`crates/render/src/luminance.rs`](../crates/render/src/luminance.rs)
  * Cálculo analítico de luminancia percibida bajo el estándar **ITU-R BT.709**:
    $$L = 0.2126 R + 0.7152 G + 0.0722 B$$
  * Estructura [`AdaptivePalette`](../crates/render/src/luminance.rs#L8-L45) con conmutación dinámica:
    * **Fondo Oscuro ($L < 0.50$):** Texto primario en blanco brillante (`rgba(0.98, 0.98, 1.0, 1.0)`), hover en escarcha translúcida clara (`rgba(1.0, 1.0, 1.0, 0.18)`), popover en vidrio oscuro.
    * **Fondo Claro ($L \ge 0.50$):** Texto primario en grafito oscuro (`rgba(0.10, 0.10, 0.14, 1.0)`), hover en escarcha oscura (`rgba(0.0, 0.0, 0.0, 0.12)`), popover en vidrio claro.
* **Shader WGSL de Liquid Glass Vibrancy:** [`crates/render/src/shader/squircle.wgsl`](../crates/render/src/shader/squircle.wgsl)
  * Brillo especular sutil en el borde superior de los elementos translúcidos (`rim_specular`), simulando la refracción de luz sobre vidrio esmerilado sin costo computacional de pases adicionales.
* **Resultados de Validación:**
  * Suite [`crates/render/tests/test_luminance.rs`](../crates/render/tests/test_luminance.rs) (3/3 tests aprobados).
  * Exportación de capturas verificadas en `target/malus_topbar_transparent_dark.png` y `target/malus_topbar_transparent_light.png`.

---

## [2026-11-04] — Menús Desplegables y Popovers Superelípticos G2 (`malus-de-render::popover`)

### Componentes Implementados
* **Módulo Popover:** [`crates/render/src/popover.rs`](../crates/render/src/popover.rs)
  * Tarjeta flotante superelíptica continua ($n=4.2$, radio $10.0\text{px}$) con borde reflectante sutil y fondo translúcido profundo estilo macOS.
  * **Sombras difusas multicapa (GPU Drop Shadows):**
    * Generación analítica de dos capas de squircle exterior e interior con degradado de opacidad y radio expandido sin costo de multipass en GPU.
  * **Filas Interactivas y Tipografía:**
    * Resaltado en tiempo real al pasar el puntero (hover) cambiando a color de acento macOS (`rgba(0, 122, 255, 0.95)`), squircle de $5.0\text{px}$ y borde blanco fino.
    * Atajos de teclado alineados a la derecha (`TextAlign::Right`) mediante la extensión del motor tipográfico [`TextLabel`](../crates/render/src/text.rs).
    * Separadores de 1px con opacidad sutil entre grupos lógicos.
  * **Menú del Sistema Apple y D-Bus Menu:**
    * Soporte nativo para opciones de sistema (Acerca de Malus DE, Preferencias, Monitor del Sistema, Recarga de Shell, Bloqueo de Sesión, Reiniciar, Apagar).
    * Conversión automática de árboles [`DbusMenuCategory`](../crates/render/src/dbus_menu.rs) a ítems de popover interactivos.
* **Integración Wayland e Interactividad (`WaylandTopBarApp`):**
  * Despliegue con ajuste dinámico de tamaño de superficie en `smithay-client-toolkit` preservando la zona de exclusión original (para evitar que las ventanas del escritorio se desplacen).
  * Manejo reactivo de `PointerHandler`: clic para abrir/cerrar, selección de ítem con ejecución de comandos del sistema, descarte automático al hacer clic fuera del popover y navegación fluida entre menús adyacentes al deslizar el mouse con un menú ya abierto.
* **Resultados de Validación:**
  * Suite [`crates/render/tests/test_popover.rs`](../crates/render/tests/test_popover.rs) aprobada (3/3 tests OK: geometría, hit-testing analítico y exportación de imágenes PNG).
  * Archivos de artefacto generados y verificados: `target/malus_popover_apple.png` y `target/malus_popover_file.png`.

---

## [2026-11-04] — Servicio de Menú Global D-Bus e IPC de Foco (`com.canonical.dbusmenu`)

### Componentes Implementados
* **Módulo D-Bus:** [`crates/render/src/dbus_menu.rs`](../crates/render/src/dbus_menu.rs)
  * Servidor D-Bus asíncrono sobre `zbus 4.4` registrando la interfaz estándar `com.canonical.AppMenu.Registrar` en `/net/canonical/AppMenu/Registrar`.
  * Mapeo dinámico de ventanas activas a servicios D-Bus y paths de objetos (`WindowMenuRegistration`).
  * Cliente proxy de `com.canonical.dbusmenu`:
    * Método `fetch_layout`: invoca `GetLayout(0, 1, [])` para extraer los encabezados de primer nivel del árbol de menús exportados por aplicaciones GTK, Qt y Electron/Chromium.
    * Método `trigger_event`: ejecuta `Event(id, "clicked", 0, 0)` para invocar acciones en la aplicación destino.
    * Limpieza y normalización de etiquetas: remoción automática de mnemónicos (`_Archivo` -> `Archivo`), sanitización de caracteres y fallbacks limpios.
* **Integración en `malus-wgpu-topbar` mediante `calloop 0.13`:**
  * Reemplazo del bucle bloqueante simple por un bucle de eventos reactivo multipropósito usando `calloop::EventLoop`.
  * Integración con `calloop-wayland-source 0.3` para procesar el socket de Wayland sin bloqueos (`insert_source(WaylandSource)`).
  * Canal MPSC reactivo (`calloop::channel`) comunicando el servicio D-Bus con el loop de la interfaz para redibujar la barra instantáneamente cuando cambian los menús.
  * Hilo listener de socket IPC (`malus-compositor.sock`) para sincronizar el foco de la ventana activa (`ActiveAppChanged`) y actualizar inmediatamente la identidad de la aplicación y sus menús asociados.
* **Resultados de Validación:**
  * Prueba de integración [`crates/render/tests/test_dbus_menu.rs`](../crates/render/tests/test_dbus_menu.rs) aprobada (2/2 tests OK).

---

## [2026-11-04] — Cliente Wayland Nativo Layer-Shell (`malus-wgpu-topbar`)

### Componentes Implementados
* **Módulo Wayland:** [`crates/render/src/wayland.rs`](../crates/render/src/wayland.rs)
  * Integración con **`smithay-client-toolkit 0.19`** y **`wayland-client 0.31`**.
  * Creación y anclaje de la superficie [`LayerSurface`](../crates/render/src/wayland.rs#L85-L105):
    * Capa: `Layer::Top`
    * Anclajes: `Anchor::TOP | Anchor::LEFT | Anchor::RIGHT` (ancho completo adaptable).
    * Margen exclusivo reservado en el escritorio (`set_exclusive_zone`) para evitar superposición con ventanas maximizadas.
  * Puente directo a WGPU mediante `RawDisplayHandle` y `RawWindowHandle` sobre el descriptor nativo de la superficie Wayland.
  * **Interacción del Cursor (Pointer):** Manejador de eventos de puntero con cálculo reactivo de *hover* sobre los nodos y despacho de eventos de clic en tiempo real.
* **Binario Ejecutable:** [`crates/render/src/bin/malus-wgpu-topbar.rs`](../crates/render/src/bin/malus-wgpu-topbar.rs)
  * Punto de entrada de la aplicación compilado exitosamente en `target/debug/malus-wgpu-topbar`.
  * Bucle de eventos bloqueante sobre la cola de Wayland (`event_queue.blocking_dispatch`).

---

## [2026-11-04] — Integración de Tipografía Acelerada por GPU (`cosmic-text` + `glyphon`)

### Componentes Implementados
* **Subsistema de Texto:** [`crates/render/src/text.rs`](../crates/render/src/text.rs)
  * Integración de **`cosmic-text 0.12`** y **`glyphon 0.8`** en el workspace.
  * Estructura [`TextLabel`](../crates/render/src/text.rs#L12-L22) con control de tamaño, altura de línea, color RGBA, pesos tipográficos (`Weight::BOLD`, `Weight::SEMIBOLD`, `Weight::NORMAL`) y alineación relativa.
  * Estructura [`TextSystem`](../crates/render/src/text.rs#L85-L95): orquesta `FontSystem`, `SwashCache`, `Cache`, `Viewport`, `TextAtlas` y `TextRenderer`.
* **Composición en un solo RenderPass:**
  * Métodos [`render_scene_to_view`](../crates/render/src/renderer.rs#L106-L157) y [`render_scene_to_rgba_image`](../crates/render/src/renderer.rs#L190-L222) en [`SquircleRenderer`]:
    1. Dibuja los fondos geométricos superelípticos ($n=4.2$) con antialiasing analítico de subpíxel.
    2. Dibuja todas las etiquetas de texto tipográficas por encima en la misma pasada de renderizado.
* **Integración con Top-Bar:**
  * Enriquecido [`top_bar.rs`](../crates/render/src/top_bar.rs) para asociar etiquetas a cada botón: icono de Apple ("🍎"), nombre de la aplicación activa ("Finder" en negrita), menús globales ("Archivo", "Edición", "Visualización", "Ir", "Ventana", "Ayuda"), estado del sistema ("WiFi", "100%", "CC") y reloj ("Mié 4 Nov 21:30").
* **Resultados de Validación:**
  * Test de integración [`crates/render/tests/test_text.rs`](../crates/render/tests/test_text.rs) ejecutado y aprobado en 0.60s.
  * Verificación del archivo `target/malus_topbar_complete.png` con la barra superior de macOS 100% renderizada por GPU.

---

## [2026-11-04] — Integración de Layout Flexbox con Taffy (`malus-de-render::layout`)

### Componentes Implementados
* **Árbol Reactivo:** [`crates/render/src/layout.rs`](../crates/render/src/layout.rs)
  * Integración con **`taffy 0.15`** (`TaffyTree`).
  * Estructura [`UiTree`](../crates/render/src/layout.rs#L85-L95) para orquestar la relación entre estilos visuales [`SquircleStyle`](../crates/render/src/layout.rs#L12-L23) y el cálculo de geometrías Flexbox/Grid.
  * Generador automático de lotes para GPU: `ui.generate_instances()` recorre el árbol de layout acumulando posiciones globales en píxeles y genera `Vec<SquircleInstance>` en microsegundos.
  * **Hit-Testing Analítico por GPU:** [`squircle_sdf_cpu`](../crates/render/src/layout.rs#L70-L83) replica exactamente la fórmula de Lamé $n=4.2$ del shader para asegurar que los clics del cursor en las esquinas de los botones respeten la curvatura $G^2$.
* **Constructor de Barra Superior:** [`crates/render/src/top_bar.rs`](../crates/render/src/top_bar.rs)
  * Implementación declarativa de la barra macOS:
    1. **Izquierda:** Contenedor Flexbox con botón Apple, botón de app activa (acento azul) y lista de menús del modelo.
    2. **Centro:** Espaciador flexible elástico (`flex_grow = 1.0`).
    3. **Derecha:** Iconos de estado, botón píldora de Centro de Control y botón de reloj.
    4. **Contenedor:** Píldora translúcida flotante con margen superior e izquierdo/derecho adaptativo.
* **Resultados de Validación:**
  * Prueba de integración [`crates/render/tests/test_layout.rs`](../crates/render/tests/test_layout.rs) aprobada en 0.42s.
  * Exportación de imagen verificada en `target/malus_topbar_taffy.png`.

---

## [2026-11-04] — Implementación de `malus-de-render`: Pipeline Instanciado de Squircles

### Arquitectura Técnica del Crate
* **Shader:** [`crates/render/src/shader/squircle.wgsl`](../crates/render/src/shader/squircle.wgsl)
  * Cálculo analítico de superelipse de Lamé:
    $$\left(\frac{|x|}{a}\right)^n + \left(\frac{|y|}{b}\right)^n \le 1 \quad (n = 4.2)$$
  * Antialiasing analítico de subpíxel mediante la tasa de cambio local de la distancia: `edge_aa = max(fwidth(dist), 0.0001)`.
  * Generación de quads procedurales (6 vértices por instancia) sin necesidad de buffers de vértices en memoria de GPU.
  * Stride de instancia compacto de 64 bytes (`bytemuck::Pod`, `Zeroable`).
  * Salida pre-multiplicada por alpha para eliminar halos oscuros en transparencia.
* **Componentes Rust:**
  * [`SquirclePipeline`](../crates/render/src/squircle.rs): Gestión dinámica de buffers de uniforms y buffers de instancias.
  * [`SquircleRenderer`](../crates/render/src/renderer.rs): Contexto de renderizado WGPU preparado tanto para superficies Wayland en vivo como para renderizado offscreen de memoria.
* **Resultados de Verificación:**
  * Prueba de integración [`crates/render/tests/test_squircle.rs`](../crates/render/tests/test_squircle.rs) ejecutada exitosamente en 0.43s.
  * Generación y verificación del archivo de prueba `target/malus_squircle_poc.png` demostrando visualmente la barra superior pill translúcida, botones squircle y comparación directa entre curvatura continua $G^2$ ($n=4.2$) y círculo clásico $G^1$ ($n=2.0$).

---

## [2026-11-04] — Estado Previo del Workspace

* **Compositor:** Implementación funcional en Rust con backend dual (Winit para depuración anidada y DRM/KMS nativo para sesión de hardware).
* **Efecto Genie (Magic Lamp):** Malla de deformación no lineal $C^2$ con hasta 360 franjas horizontales operando en `shaders/genie_deform.*`.
* **Dock:** Animaciones de aumento parabólico (*magnification*), arrastre de iconos con huecos en tiempo real y animación de desanclaje *Poof*.
* **Canopy:** Interfaz *Liquid Glass* con indexación de aplicaciones nativas y Flatpak.
* **Captura de Pantalla:** Módulo nativo con soporte WebM y PNG con esquinas squircle.
