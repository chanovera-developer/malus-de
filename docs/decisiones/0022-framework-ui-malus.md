# ADR 0022 — `malus-de-ui`: framework de componentes de interfaz

**Fecha:** 2026-12-20
**Estado:** En curso. Lo usan el shell y todas las aplicaciones; falta el rango del Centro de Control. Este documento es el plan de trabajo: cada fase se marca al terminarla para que otra sesión pueda retomarla.
**Módulos afectados:**
- Nuevo: `crates/ui` (biblioteca `malus-de-ui`) y `crates/ui-gallery` (app de muestra).
- `crates/common`: se mudan `mac_switch.rs`, `glass_pill.rs`, `sidebar_window.rs` y la parte de dibujo de `icon_selection.rs`. La hoja del semáforo se queda: es del tema del sistema.
- `crates/settings`, `crates/branches`, `crates/passwords`, `crates/dialogs`, `crates/top-bar`: adoptan los componentes y borran sus copias.

---

## Contexto
Malus DE tiene un lenguaje visual propio:
- Todos los bordes redondeados son squircle n = 4.2, nunca el `border-radius` circular de CSS.
- Cristal (Liquid Glass) en barras y cápsulas.
- Radios concéntricos con la ventana.
- Texto base de 13 px.
- Semáforo con puntos apagados en las ventanas que no se minimizan.

GTK no trae nada de eso, así que cada app ha ido construyendo sus piezas, y hoy están repartidas y duplicadas:

| Componente | Dónde vive hoy |
|---|---|
| Interruptor (`MacSwitch`) | `common/src/mac_switch.rs` |
| Cápsula de cristal (`GlassPill`), radios concéntricos, contorno de campos | `common/src/glass_pill.rs` |
| Trazo squircle (`squircle_path_4corners`) | `common/src/icon_selection.rs`, mezclado con la selección de iconos |
| Semáforo | CSS `common/src/styles/windowcontrols-*.css` + `sidebar_window.rs` |
| Select (`MacSelect`) | `settings/src/wifi_pane.rs`, privado; Branches tiene otra copia en `file_chooser.rs` |
| Rango (deslizador) | CSS de `GtkScale` copiado casi igual en `settings/src/styles/macos-settings.css`, `top-bar/src/styles/style.css` y `branches/src/styles/branches.css`; la variante del Centro de Control (`scale.cc-tahoe-slider`), en `top-bar/src/styles/style.css` |
| Insignias, tarjetas, botones y controles redondos squircle, filas de menú | `settings/src/wifi_pane.rs` (`make_squircle_badge`, `wrap_squircle_card`, `make_squircle_button`, `make_popover_menu_row`…) |
| Globo con flecha (pico), coordinado con el compositor (IPC `PopupArrow`) | `branches/src/finder_popover.rs` |
| Botones squircle (suave, icono, fila de menú), tarjetas, selección de lista, menús emergentes, campos, cápsula «Copiado», velo de modales, semáforo con puntos apagados | `passwords/src/app/widgets.rs`, `about.rs`, `wifi_detail.rs` |
| Confirmaciones modales | `crates/dialogs` |

**Consecuencias de tenerlo así:**
- **Cada copia deriva.** Por ejemplo, Contraseñas tenía bordes circulares de CSS mientras Ajustes ya usaba squircle.
- **Los arreglos no se propagan.** Así se perdió el `padding` de un botón de texto al pasar el ratón por un selector más específico. Pasó lo mismo con la etiqueta de un mosaico que se medía con dos líneas por partirse tras un guion.
- **Los componentes nuevos se rehacen desde cero.**

## Decisión

### 1. Un crate de componentes: `malus-de-ui`
- **Biblioteca GTK4** (`crates/ui`), de la que dependen las apps. Solo depende de `gtk4`, `glib` y `cairo`. De `malus-de-common` toma lo justo para leer la configuración (radio de ventana, acento).
- **`malus-de-common` deja de tener widgets.** Se queda con lo que no es interfaz: configuración, IPC, i18n, PAM, etc.
- **Cada componente es un tipo con constructor** (`Button::soft("Mostrar")`, `Toggle::new()`, `Select::new(&opciones)`), con señales y métodos propios. Por dentro sigue siendo un widget GTK normal, accesible con `.widget()`, para que se pueda meter en cualquier contenedor.

### 2. Valores comunes (`malus_de_ui::tokens`)
Un único sitio para lo que hoy está repartido entre constantes y CSS:
- **Forma:** exponente squircle `4.2`.
- **Radios:**
  - Botón: 9 px.
  - Campo: 14 px, como las filas (desde el 2026-12-24; antes 8). Los campos que no dibuja este crate toman la misma forma del `gtk.css` del sistema (`malus_de_common::field_css`).
  - Fila seleccionada: 10 px.
  - Tarjeta: 14 px.
  - Mosaico: 32 px.
  - Menú emergente: 16 px.
- **Radio de ventana:** se lee de la configuración (`window_corner_radius`, 32 pt por defecto). Los radios interiores se derivan de él con `concentric_radius(ventana, separación, alto)`.
- **Texto:** base de 13 px. Títulos de 15, 18 y 22. Secundario de 12 y 11.
- **Opacidades:** las de rellenos y filos en uso: tarjeta 0.045, suave 0.07/0.12/0.17, separador 0.08, velo 0.22.
- **Colores:** acento del sistema, rojo de aviso `#ff3b30` y los de las categorías.

### 3. Formas (`malus_de_ui::shape`)
- **Trazo squircle** de rectángulos, con esquinas sueltas. Es el actual `squircle_path_4corners`, separado de la selección de iconos.
- **Globo con pico:** cuerpo squircle más un triángulo hacia el botón, en un solo contorno, como el de Branches. El pico puede ir arriba, abajo o a los lados.
- **Pintado común:** relleno, filo de 1 px, anillo de foco de teclado (acento, 2 px) y sombra suave dibujada dentro del margen.

### 4. Componentes
**Controles:**
- **Botón**, en los estilos suave, icono, fila de menú, cápsula (redonda del todo; gris, de acento o roja para lo que borra) y cristal (`GlassPill`). Fondo squircle dibujado dentro del botón y CSS sin fondo ni radio. Para cambiar el texto, `set_text`, que conserva el fondo. Incluye el botón de menú (`MenuButton`).
- **Interruptor** (`MacSwitch`).
- **Select** (`MacSelect`), con separadores, opciones ocultas y acciones al final.
- **Rango** (deslizador), sobre `GtkScale`, en dos diseños:
  - **Estándar** (el de la barra de estado de Branches, que ya usan Ajustes y la barra superior):
    - Riel de 3 px al 14 % del primer plano (blanco al 22 % sobre cristal oscuro), y el tramo lleno de 3 px en acento.
    - Tirador blanco en cápsula de 16 × 10 px, con filo negro al 12 % y sombra de 1 px. Al pasar el ratón, la sombra sube a 3 px; al pulsarlo, el tirador pasa a `#f4f4f6`.
    - Marcas opcionales: rayas de 4 × 1 px al 24 % del primer plano y etiquetas de 10,5 px al 62 %. Con marcas, el rango va por pasos (por ejemplo, de 80 a 100 % en la recarga de la batería).
    - Iconos opcionales a los lados, como el tamaño de los iconos del escritorio en Ajustes.
    - Desactivado, al 48 % de opacidad.
  - **Centro de Control:** barra blanca de 4 px sin tirador, igual en modo claro y oscuro: riel blanco al 14 % y tramo lleno blanco, dentro de su cápsula de cristal con título e icono. Para el brillo y el volumen.
    - Más adelante, cuando se active (al pulsarlo o arrastrarlo), mostrará el globo de cristal (`malus_de_ui::bubble`).
  - El riel, el tramo lleno y el tirador son cápsulas: son la excepción a la regla de no usar `border-radius` (punto 5).
- **Campo de texto y buscador:** campo squircle con anillo de foco, y la variante de cristal.
- **Botón ⓘ** (`button::info`): abre los detalles de una fila. Gris y sin fondo, también con el ratón encima; se oscurece al pulsarlo. Lo usan todos los ⓘ de Ajustes.
- **Punto de color** (`button::dot`): las etiquetas de Branches, con sus colores en `tokens::color::tag`. Lo usan el menú contextual de Branches y su menú Archivo en la barra.
- **Semáforo:** completo, solo cerrar, o cerrar con puntos apagados (ventanas que no se minimizan ni amplían, como «Acerca de»).

**Superficies:**
- **Tarjeta**, con relleno y filo opcional.
- **Lista agrupada:** tarjeta con filas «Etiqueta … valor» y separadores, como el detalle de Wi-Fi y las tarjetas de Ajustes. El valor puede ser texto, botón, interruptor o select, o copiarse con un clic y la cápsula «Copiado».
- **Lista con selección:** fondo squircle al pasar el ratón y al seleccionar, en acento si la lista tiene el foco. La fila se puede crear sin añadirla (`list::selectable_row`).
- **Imagen recortada en squircle** (`surface::picture`): la miniatura de una imagen en una lista, recortada al centro.
- **Menú emergente:** superficie squircle con sombra, filas con marca de verificación, títulos y separadores.
- **Globo:** menú emergente con pico. Si el compositor lo admite, se coordina con él para el desenfoque y el recorte (IPC `PopupArrow`).
- **Modal:**
  - Ventana con padre y sin decoración.
  - Sin radio propio: el compositor la recorta con el radio de la ventana, el mismo que la padre, y la anima (ADR 0021).
  - Velo oscuro sobre la ventana padre mientras está abierto.
  - Teclado (`modal::keys`): `Esc`, Ctrl+W y Super+W cierran; `Intro` pulsa el botón por defecto, también desde un campo de texto. Con el foco en otro botón, `Intro` pulsa ese (sobre «Cancelar», cancela), y en un texto de varias líneas es un salto de línea. `Esc` llega después que a los controles: un buscador con texto lo usa antes para borrarlo.
    - Lo usan los modales de Contraseñas (editor, detalle de Wi-Fi, contraseñas generadas, «Acerca de»), «Nueva carpeta» y «¿Reemplazar?» de Branches, y los tres cuadros de Diálogos. Quedan con su teclado propio los modales anclados de Ajustes (su `Esc` cierra con animación) y las ventanas con otros atajos (informe del sistema de Ajustes, ajustes de Branches).

**Avisos y otros:**
- Cápsula «Copiado», aviso al pie de la ventana e insignias squircle de color con glifo.
  - Aviso al pie (`toast::Toast`): cápsula squircle opaca con filo y sombra suave, dibujada con Cairo, que aparece con un fundido sobre el contenido (capa del `Overlay` de la ventana) y se va a los 2,2 s; otro aviso la sustituye y vuelve a contar. Lo usa Contraseñas («Copiado»…), que antes la hacía con CSS sobre `@window_bg_color`, transparente en Malus. El de Texto en vivo (`live_text`) es de `malus-de-common`, que no puede usar el crate.

### 5. CSS: una hoja por componente, cargada por el crate
- **Cada componente instala su CSS** al usarse por primera vez, con una prioridad fija del crate. Las apps no tienen que copiar reglas.
- **Las reglas de estado van completas:** normal, `:hover`, `:active`, `:checked`, `:disabled` y foco, en el mismo selector. Así no hay sorpresas de especificidad.
- **Ningún `border-radius` mayor que 0 salvo en las cápsulas.** Una prueba del crate lo comprueba en sus hojas.

### 6. App galería: `malus-de-ui-gallery`
- **Una ventana con todos los componentes** en todos sus estados, con conmutadores de modo claro u oscuro, acento, tamaño de barra lateral y radio de ventana.
- **Sirve para revisar cambios de un vistazo** y para las capturas de los ADR.
- **Con `--screenshot <ruta>`** guarda una captura de cada página, para comparar antes y después.

### 7. Reglas para las apps
- **Antes de dibujar un control a mano, se busca en `malus-de-ui`.** Si falta, se añade allí, no en la app.
- **Las apps solo escriben CSS de maquetación:** márgenes y anchos, nunca fondos, radios o colores de controles.

## Consecuencias
- **Un arreglo se hace una vez** y llega a todas las apps. Las copias de Ajustes, Branches y Contraseñas desaparecen.
- **Los componentes nuevos salen ya con el lenguaje de Malus:** squircle, foco, estados y modo oscuro.
- **`malus-de-common` adelgaza** y deja de arrastrar GTK a programas que no lo necesitan.
- **Migrar cuesta,** sobre todo en Ajustes, donde los helpers de `wifi_pane.rs` se usan en decenas de paneles. Por eso va por fases, y lo viejo convive con lo nuevo hasta que deja de usarse.

## Riesgos
- **Cambios visuales sin querer al unificar.** Dos copias que parecían iguales pueden diferir en un píxel o en un color. Para eso está la galería, con capturas antes y después de cada migración.
- **Componentes que piden ayuda al compositor,** como el globo con `PopupArrow`: el crate tiene que funcionar también sin él, por ejemplo en otras sesiones o en pruebas.
- **Rendimiento:** cada fondo squircle es un `DrawingArea`. En listas muy largas puede convenir dibujar la fila entera en uno solo. Se mide en la galería con mil filas.

## Fases

### Fase 0 — Crate y valores comunes ✅
- [x] `crates/ui` con `tokens` y `shape` (trazo squircle, globo, pintado común) y pruebas de las formas.
- [x] `crates/ui-gallery` vacía, con la página de valores comunes.

### Fase 1 — Lo de Contraseñas ✅
- [x] Botón (suave, icono, fila de menú, botón de menú), tarjeta, lista con selección, lista agrupada con «copiar al hacer clic», menú emergente, campo y velo de modal.
- [x] Contraseñas los usa y borra sus copias de `widgets.rs`.
- El semáforo pasa a la fase 2.

### Fase 2 — Lo de `malus-de-common` ✅
- [x] `MacSwitch` (`malus_de_ui::switch`), `GlassPill` y campos de cristal (`malus_de_ui::glass`) pasan a `malus-de-ui`.
- [x] `sidebar_window` se muda con ellos: usa la cápsula y el campo de cristal por dentro.
- [x] Semáforo de ventanas propias, con los puntos apagados (`malus_de_ui::lights`). «Acerca de» de Contraseñas lo usa.
- **Sin reexportaciones:** `malus-de-ui` depende de `malus-de-common` (configuración, i18n), y Cargo no admite dependencias circulares. Las apps importan desde `malus-de-ui` directamente; el cambio fue mecánico en 42 archivos de Ajustes, Branches, Portapapeles, Diálogos, la barra superior y Contraseñas.
- **La hoja del semáforo se queda en `malus-de-common`:** es parte del `gtk.css` que Malus escribe para todo el sistema y que viste también a las apps de terceros.
- **Menús y globos de cristal:** la superficie opaca de los menús de la fase 1 tapaba el cristal del compositor y quedaba encima del fondo translúcido que la hoja del sistema da a todo `popover > contents` (prioridad de usuario, por encima de la del crate). Ahora todos son de cristal, como los de Branches y del dock: relleno translúcido y reflejo dibujados con el mismo contorno, y el compositor desenfoca, sombrea y recorta el cuerpo en squircle (`PopupArrow`, con altura de pico 0 en los menús). La hoja del crate pasa a `USER + 10`.
- **El pico** de `shape::bubble` tiene el perfil del dock y de Branches: base de 28 px, alto de 11 px, flancos cóncavos y punta redondeada de 2,4 px. El perfil está en `malus_de_common::popup_arrow`, porque el compositor lo necesita para sombrear el pico: el globo le anuncia el centro (`PopupArrowCenter`) y el shader de sombras une ese contorno al del cuerpo. El Dock dibuja su cola con el mismo perfil y la anuncia aparte (`DockPopupTail`), porque sus globos son popups de su capa.
- **El aspecto del interruptor** viaja con el crate como base, por debajo de las hojas de las apps y de la del sistema, para que funcione también fuera de Malus. Las copias de Ajustes, Branches y la barra superior siguen mandando en sus apps hasta la fase 3; la de Diálogos, que no tenía efecto (la tapaba la del sistema), se borra.

### Fase 3 — Lo de Ajustes y Branches ✅
- [x] El select: `malus_de_ui::select::Select`, con separadores, opciones ocultas, acciones al final y cambio de opciones en vivo. La Configuración de la Terminal lo usa.
- [x] Los helpers squircle de `wifi_pane.rs` dibujan con el crate y conservan su firma, para no tocar sus ~700 llamadas (eso va con «panel a panel»):
  - Insignias (`make_squircle_badge`, `make_squircle_colored_badge`): `malus_de_ui::badge`, con el azul de macOS en `badge::BLUE`.
  - Tarjeta de sección (`wrap_squircle_card`): `surface::section_card`, teñida de acento con «Teñir el panel de contenido».
  - Cápsulas (`make_squircle_button` y el `••• ⌄` de `build_squircle_chevron_menu_button`): `surface::pill`, gris (`Pill::Soft`) o de acento (`Pill::Accent`). Su aspecto base (`pill.css`) va por debajo de las hojas de las apps, como el del interruptor.
  - Controles redondos (`wrap_squircle_round_control`): `surface::round`, con `Round::Solid` (`?`), `Round::Outline` (`⋯`) y `Round::Subtle` (recargar).
  - Todos en la galería. Las filas de menú (`make_popover_action_row`) se quedan hasta que esos menús pasen al cristal del crate.
- [x] El `Select` en la galería: normal, con separador, opción oculta y acción, con un punto delante del valor (`Select::prepend`) y desactivado.
- [x] El globo de `finder_popover.rs` (adelantado a la fase 2): `malus_de_ui::bubble`, con pico (`Bubble::with_arrow`) o sin él (`Bubble::menu`, y `popover::style` para un `Popover` ya hecho). Branches lo usa a través de una capa fina con su API de siempre.
- [x] Ajustes y Branches borran sus copias de `MacSelect`. Ajustes usa el `Select` (Wi-Fi, Red, General y VPN). Los selectores de «Ubicación» y de tipo de archivo de `file_chooser.rs`, cuyo menú cambia al abrirse, usan sus piezas: `select::trigger` (botón de 24 o 22 px, `Size`) y `select::Menu` (opciones con icono, títulos, separadores, acciones y el alineado de macOS). Las reglas CSS `mac-select*` y `branches-fc-location*` se borran (menos la del texto del valor); el menú «+» de la VPN conserva las suyas como `mac-menu-item` y `mac-menu-separator`.
- [x] Ajustes llama al crate sin envoltorios: `badge::blue` y `badge::badge` (que acepta colores `(r, g, b)`), `surface::section_card`, `button::pill` y `surface::round`, en sus ~650 llamadas de 33 archivos. Los envoltorios de `wifi_pane.rs` y `RoundControlStyle` se borran. El crate repinta lo que lleva acento con `paint::accent_changed`, que Ajustes llama al cambiarlo en Apariencia. El pie del panel Abrir/Guardar de Branches (`footer_button`) usa `button::pill`. Las hojas de Ajustes y Branches repiten la base de la cápsula a su prioridad (`button.mui-pill`), para que sus reglas generales de botón no la pisen. El aspecto no cambia.
- [x] Ajustes y Branches cambian sus componentes propios por los del crate, panel a panel y comparando capturas, porque aquí el aspecto sí cambia:
  - [x] Los menús de Ajustes, al cristal del crate. Primero Wi-Fi (el «⋯» de las redes conocidas y de la lista de Avanzado, y el globo del «?»), con `bubble::Bubble::menu`. Después los demás paneles, con `popover::set_content` (nuevo): la primera vez viste el `Popover` con el cristal del crate y las siguientes solo cambia el contenido del cuerpo, así que sirve también para los menús que se rehacen al abrirse o al elegir una opción.
    - Filas: `button::check_row` en los menús con `✓` (los desplegables de Accesibilidad, Apariencia, Batería, Dock, Barra de menús y Pantallas, y los de Sonido, que antes solo sangraban la opción elegida y ahora la marcan) y `button::menu_row` en los demás. Separadores, `bubble::separator`.
    - Popovers: los `wifi-macos-popover`, `wifi-menu-popover`, `macos-popover` y `malus-popover-menu` de Ajustes, y los globos de ayuda «?» que eran popovers de GTK sin estilo (Cuentas, Biometría, Teclado, Ratón, Impresoras, Privacidad, Trackpad, Usuarios y Cartera). Pierden el pico, como el de Wi-Fi.
    - Se borran `make_popover_action_row`, `make_popover_menu_row` y las reglas `wifi-macos-popover`, `wifi-menu-action-btn`, `mac-menu*` y la clase `wifi-popover-box`.
  - [x] Las tablas del modal de Detalles, a `list::Grouped`. El crate gana lo que les faltaba:
    - `Grouped::section`, sobre la tarjeta de sección de Ajustes (con su tinte de acento), y `list::section(radio, filas)` para hacerla de una vez.
    - El separador se oculta con su fila, y entre dos filas sangradas (`list::indent`, clase `mui-row-indented`) empieza en la sangría.
    - Filas `list::row` (título, subtítulo opcional y control) y `list::value_row` (valor gris y seleccionable), con su hoja base `list.css` por debajo de las de las apps (`box.mui-row`, `label.mui-row-title`, `mui-row-subtitle` y `mui-row-value`), para que cada app pueda ajustar una fila concreta.
    - Ajustes las usa en Wi-Fi, Red, Bluetooth, las VPN (L2TP, Cisco, IKEv2) y sus diálogos. Sus filas hechas a mano pasan a las clases del crate. Se borran `details_card`, `details_control_row`, `details_value_row` y las reglas `wifi-details-row`, `-title`, `-sub`, `-value`, `-subrow` y `-subsep`.
    - Cambio visible: los separadores son los del crate (primer plano al 8 %) en lugar de `alpha(@borders, 0.45)`.
  - [x] El `?` y el `••• ⌄`, con su CSS, al crate: `button::help` (círculo de 22 px que abre un globo) y `button::menu_pill(icono, ayuda)` (cápsula gris con icono y `⌄`). Sus reglas van en la hoja del crate, sin `border-radius` (el `?` llevaba `999px`). Ajustes los usa en sus ~30 llamadas, también la «i» de Canopy (clase `mui-help`; desde el 2026-12-23, `button::info`), y se borran `make_help_circle_button`, `build_squircle_chevron_menu_button` y las reglas `wifi-help-btn` y `net-more-pill-btn`.
  - [x] En Branches:
    - Las filas de menú: `attach_squircle_menu_hover` (22 llamadas) pasa a `button::style(…, Look::MenuRow, 8, 3)`, el mismo resaltado de acento que los menús de Ajustes.
    - Los menús `malus-popover-menu` (31 popovers: contextuales, de la barra lateral, de las vistas, de Ajustes de Branches y de la terminal), al cristal del crate con `popover::set_content`. Conservan la clase, porque la hoja del sistema da a sus botones el fondo transparente y el relleno de fila, y las reglas de Branches (los puntos de color de las etiquetas) cuelgan de ella. Los que fijaban su desplazamiento (submenús, desplegables de Ajustes) lo ponen después del cristal, que fija el suyo. El de las operaciones en curso pasa a globo con pico (`Bubble::with_arrow`), como los demás de la barra.
    - Los campos: `create_squircle_input_shell` pasa al crate como `glass::input_shell` (cápsula de cristal con anillo de foco). La hoja del crate deja el campo transparente (`mui-glass-input`); Branches conserva solo su relleno y su tamaño de letra.
    - Los botones de los modales (el OK de los avisos, Cancelar y Renombrar del renombrado por lotes y «Listo» al personalizar la barra), tres copias del mismo dibujo, pasan a `button::pill`. Cambia su forma: de rectángulo redondeado (radio 8,5) a cápsula, como los de Ajustes.
- [x] Una sola hoja del interruptor: `switch.css` del crate. Apagado, el carril es el color del texto translúcido (`alpha(currentColor, 0.15)`, lo que hacía la copia de Ajustes), así que vale en claro y en oscuro. Las copias de Ajustes, de Branches y de la hoja del sistema (`squircle-rules.css`) desaparecen; la barra superior se queda solo con su variante de cristal oscuro y la vuelta al gris claro en los menús claros.
- [x] El rango estándar en `malus-de-ui` (`malus_de_ui::range`): `new`, o `style` para un `GtkScale` ya hecho (clase `mui-range`), `add_marks`, `snap_to` (por pasos) y `with_icons`, y en la galería. Su hoja (`range.css`) va por debajo de las de las apps, y el riel usa el color del texto, así que vale en claro y en oscuro. Ajustes, Branches, la barra superior y la Terminal lo usan en todos sus rangos menos los del Centro de Control, y sus copias del CSS (cuatro, con la de la Terminal, más las del zoom de Branches y del volumen de la barra superior) se borran. Cada app conserva solo su relleno y la barra superior su variante de cristal. La hoja del sistema (`squircle-rules.css`) mantiene el rango estándar para todas las apps GTK 4, también las ajenas.
  - Quedan fuera el rango del Centro de Control (`cc-tahoe-slider`, fase 4), que conserva en la barra superior lo que heredaba de las reglas generales, y el del menú del escritorio (`wallpaper`), con su propia copia.

### Fase 4 — El resto de apps ⬜
- [x] `dialogs`:
  - Confirmación y fallos: sus botones eran de GTK con `border-radius: 12px` circular. Pasan a `button::pill`, más altos (28 px, clase `malus-dialog-btn`): Cancelar, Cerrar y Guardar en gris; Enviar en acento; el que confirma en rojo, con la variante nueva `Pill::Destructive` (`tokens::color::RED`).
  - El recuadro del informe de fallos pasa a `surface::card`.
  - Apagar, Reiniciar y Cerrar sesión: conserva su botón de radio concéntrico con la ventana, pero con `shape::squircle` y `tokens::concentric_radius` (sin bajar de 6 px), y el azul fijo pasa a ser el acento del sistema.
- [x] `clipboard`:
  - Lista del historial con `list::style` y `list::selectable_row` (antes, fila con `border-radius: 10px`).
  - Miniaturas squircle: la imagen con `surface::picture` y el icono sobre `surface::backdrop` teñido del color del tipo.
  - La estrella, sobre `surface::round` (`Subtle`); la tarjeta de ajustes, `list::section` con `list::row`; el menú del clic derecho, de cristal con `button::menu_row`.
  - «Borrar el historial» confirma con `malus_de_dialogs::show_confirmation`, como Contraseñas, en lugar del `AlertDialog` de GTK.
- [x] `notifications`:
  - Su trazado squircle propio pasa a `shape::squircle` y su exponente a `tokens::SQUIRCLE_EXPONENT`.
  - Los botones de acción (también «Desactivar» de Concentración), con fondo `button::style` suave en lugar de `border-radius: 8px`; la insignia de la app sobre el avatar, sobre `surface::backdrop` en lugar de `5px`.
  - La miniatura y «Editar» quitan su radio CSS (ya se dibujaban squircle) y la barra de Concentración pasa a cápsula declarada.
- [x] `link`: no tiene interfaz GTK (es el servicio de AirDrop y LocalSend).
- [x] `top-bar`:
  - [x] Su trazado squircle (`system_menu::squircle_path`) pasa a `shape::squircle`. «Más información…» de «Acerca de este equipo» pasa a `button::pill` (antes, `border-radius: 6px`). Se borra la regla muerta `link-btn`.
  - [x] Menús de la barra (Malus, aplicación, bandeja de apps, Branches y el clic derecho de la barra, con sus submenús): menú de cristal del crate con `popover::set_content`, y filas con `button::style_menu_row` (nuevo en el crate: fila de menú con el contenido a todo el ancho, que usan también `menu_row` y `check_row`). La barra borra `attach_squircle_menu_hover` y el fondo CSS de `malus-popover-menu`.
    - El compositor atiende ahora el aviso `PopupArrow` también en los popups de las capas: los menús de la barra se desenfocan, sombrean y recortan con el radio que anuncia el menú (`topbar_popup_radius`), y sin aviso, con el fijo de antes. Con aviso no pinta su reflejo, que ya dibuja el crate.
    - El emparejamiento (`sync_popup_arrow_shapes`) pasa a antes de tomar el mapa de capas de la salida: recorre ahora también las capas, y tomarlo dos veces bloquearía el compositor. Así la forma vale ya en el primer fotograma del menú.
  - [x] Paneles de la bandeja (Wi-Fi, Bluetooth, Sonido, Punto de acceso, portapapeles y los de `menubar_extras`): menú de cristal con `popover::set_panel_content`, de radio `tokens::radius::PANEL` (32 px, el que ya les daba el compositor). El radio del cristal pasa a ser configurable (`bubble::attach` recibe uno; sin él, el concéntrico con la ventana).
    - El relleno de cada panel (10/8/8 px los de estilo Sonido y 12 px los demás) pasa de CSS a margen de su contenido (`status_tray::set_tray_panel`): la hoja del crate, por encima de la de la barra, deja el popover sin relleno y el cuerpo con 5 px.
    - Con esto no queda en la barra ningún popover con fondo CSS: se borran las reglas de fondo de `control-center-popover` y `light-popover` y la parte de popovers del CSS dinámico de opacidad. La clase `light-popover` se conserva por los colores de texto que cuelgan de ella.
  - [x] Panel de PollenDrop: era una copia de la subvista del Centro de Control, de unas 14 líneas, con un `gtk4::Switch` de GNOME. Ahora es un menú de la bandeja como Wi-Fi, de 260 px de ancho. Arriba van el título y el estado (una línea recortada, completo en la ayuda emergente). Debajo, las opciones de recepción con ✓ (`button::check_row`), los dispositivos cercanos (solo si hay, hasta 150 px de alto y luego se desplazan) y «Compatibilidad con AirDrop» con el `MacSwitch` del crate. Al final, las acciones en filas de menú (`button::menu_row`). La descripción y los subtítulos pasan a ayudas emergentes, y las acciones pierden los emojis. 
    - El contenido es uno solo para el menú y para el widget del Centro de Control (`ui/link_panel.rs`: `link_panel::build(close, on_mode)`). Cada uno pone alrededor su título y su marco: el menú, su cristal; el Centro de Control, su tarjeta y su cabecera con «atrás», que no cambian. `on_mode` pone al día el mosaico de AirDrop del Centro de Control. Se borran las dos copias de las funciones de estado, cercanos, envío y D-Bus: unas 1100 líneas menos entre `status_tray.rs` y `control_center.rs`, frente a unas 460 del módulo.
  - [x] Dos fallos que trajo la migración de los menús, corregidos en el crate:
    - Los textos de los menús y paneles de la barra tenían sombra. Al borrar los fondos CSS de los popovers de la barra se fue también su `text-shadow: none`, y heredaban la sombra que la barra pone a su texto sobre el escritorio. Ahora el cristal del crate (`popover.mui-bubble`) quita las sombras de texto y de iconos a todo lo que lleva dentro.
    - El texto de los menús contextuales de Branches y Contraseñas salía centrado. `button::style` centraba el contenido también en `Look::MenuRow`, y solo `style_menu_row` lo estiraba. Ahora `style` estira a todo el ancho las filas de menú, con el texto a la izquierda, y `style_menu_row` queda como atajo de lo mismo.
    - Las filas de menú del crate salían en negrita (la de los botones de libadwaita) y las de la barra no. Ahora `button.mui-menu-row` lleva grosor 500, el de los menús de la barra.
    - Las ayudas emergentes de lo que va en un globo salían con texto oscuro sobre su fondo negro: cuelgan del globo en el árbol de CSS, y les llegaban las reglas de color del texto del menú de cada app (`popover.light-popover label`). La hoja del crate las deja en blanco y con grosor normal.
  - [x] Botones de la barra y reloj: se quedan en cápsula (`border-radius: 12px` con 24 px de alto). Decidido el 2026-12-27.
  - Quedan fuera las 35 reglas `cc-*` y los dibujos de `cc_dnd` y del editor: son del Centro de Control.
  - Las reglas `modelbutton` solo alcanzan los menús internos de GTK (el clic derecho de un campo): la barra no tiene menús `gio`.
- [ ] El rango del Centro de Control como variante del rango del crate. Después, su globo de cristal al activarlo.
- [x] **Cabecera canónica con semáforo (`malus_de_ui::lights`, 2026-12-31):** `HEADER_HEIGHT` (`53 px`), `HEADER_CLASS` (`.mui-window-header`), `window_header`, `header_bar` y `header_controls` unifican la posición exacta del semáforo y el relleno simétrico en Contactos, Reloj, Notas, Contraseñas, Vista Previa y Branches.
- [x] Prueba de las hojas CSS: ningún `border-radius` mayor que 0 salvo en las cápsulas (de 99 px en adelante). Cubre todas las hojas del crate, también `sidebar_window.css` y las que van dentro del código (semáforo y filas de la barra lateral).
  - Encontró el `border-radius: 9px` circular de las filas de la barra lateral. `sidebar_window::nav_button` dibuja ahora su fondo squircle (radio de botón): la elegida en acento al 16 % (22 % con el ratón encima) con filo al 28 %, y las demás al 5,5 % con el ratón encima, como antes. La fila trae su hoja completa a `USER + 4` (texto, elegida, icono y desactivada), así que no depende de la de la app; la copia de Ajustes se borra.

### Galería ✅
- [x] `--screenshot <carpeta>`: guarda cada página entera, también lo que queda fuera del desplazamiento, en `<página>-claro.png` y `<página>-oscuro.png`, y al final la ventana entera en `ventana.png`, y sale. La página pinta `@theme_bg_color` opaco, porque el `window_bg_color` de Malus es transparente (el cristal lo pone el compositor).
- [x] Conmutador de modo claro u oscuro (`gtk-interface-color-scheme` en GTK 4.20, `prefer-dark` antes).
- [x] Las filas de la barra lateral: normal, elegida y desactivada.
- [x] Inicia libadwaita, como las apps: sin él, colores del tema como `window_fg_color` no son los de las apps (la cápsula salía con el texto casi blanco en claro). El modo oscuro pasa por `adw::StyleManager`.
- [x] Los `MenuButton` de muestra llevan popover: sin él, GTK los desactiva y salen atenuados.
- [x] Vista previa de acento, tamaño de barra lateral y radio de ventana, arriba en la galería. Solo en el proceso de la galería: no escribe la configuración del sistema.
  - `malus-de-common` gana `config::set_accent_override` y `DisplaysConfig::set_window_corner_radius_override`. Se imponen por encima de lo leído de disco, y con `None` se vuelve a ello. Ninguna app los usa.
  - También gana `sidebar_style::install_sidebar_size_css`, que instala la hoja del tamaño de la barra lateral sin vigilar el archivo. El tamaño se aplica con `apply_sidebar_size_index`, que ya existía.
  - La galería carga el acento de Ajustes en `@accent_bg_color`, como las apps, y al cambiarlo llama a `paint::accent_changed`. Al cambiar el acento o el radio vuelve a pintar todo lo dibujado con Cairo. Las muestras «Acento» y «Ventana» leen el valor al pintar.
- [x] Una página por grupo, elegida desde una barra lateral hecha con `sidebar_window::nav_button`. Las páginas son Botones, Campos, Listas (con la barra lateral y las tarjetas de Ajustes), Valores comunes, Globos y Rendimiento.
- [x] Prueba de rendimiento con mil filas: lista del crate (`list::append`) con título, detalle y botón de copiar por fila, como en Contraseñas o el portapapeles. Se crea al abrir la página o con «Crear 1000 filas». «Desplazar de arriba abajo» la recorre en 2 s, contando fotogramas y el peor intervalo. Los resultados salen en la página y en la salida.
  - Medido en release, a 60 Hz: crear las filas cuesta 94 ms y el primer fotograma llega a unos 355 ms. El desplazamiento va a 58 fotogramas por segundo, con un peor intervalo de 37 a 48 ms.
  - El desplazamiento va bien, pero mostrar la lista la primera vez cuesta un tercio de segundo, porque `GtkListBox` crea y mide todas las filas. Una lista que pueda llegar a cientos de filas debería pasar a `GtkListView`, que solo crea las visibles, antes que dibujar la fila en un solo `DrawingArea`.
