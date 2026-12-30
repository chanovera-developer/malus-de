# ADR 0029 — App Notas (`malus-de-notes`)

**Fecha:** 2026-12-29
**Estado:** Fases 0–6 completadas (2026-12-29). Queda únicamente la Fase 7 («Después»: sincronización entre «Mis equipos», notas compartidas/menciones, ortografía, dictado y reconocimiento de escritura a mano).
**Módulos afectados:**
- `crates/notes` (nuevo): biblioteca `notes_core` (sin GTK) y app `malus-de-notes` (`dev.malus.Notes`).
- `crates/compositor`: cristal de la barra lateral, centro del botón de cerrar e icono.
- `crates/dock`, `crates/widgets`, `crates/common`: icono en el Dock y widgets de notas.
- `crates/assistant`: un tipo de petición para las herramientas de escritura.
- `data/dev.malus.Notes.desktop`, `data/icons/notes-logo.svg`, `scripts/install-session.sh`, `automate-install.sh`, `docs/PACKAGE_MANIFEST.md`.

---

## Contexto

Malus DE tiene widgets de notas, pero no una app: leen las de GNOME Notas si está instalada. El modelo es Notas de macOS 26 (versión 4.13), analizada en un vídeo de diez minutos. Lo que sigue es lo que se ve en él, con sus textos, para no depender del vídeo.

### La ventana
Unos 1000 × 660 pt, en tres columnas. El acento de la app es siempre el amarillo de Notas (≈ `#F0AE27`), no el del sistema: selección, menús propios, botones principales, casillas y cursor de texto. El menú global sí usa el del sistema.

| Columna | Contenido |
|---|---|
| **Barra lateral** (≈ 220 pt) | Semáforo; «Nueva carpeta» y «Ocultar barra lateral». Debajo, una sección por cuenta con sus carpetas: glifo, nombre y número de notas. |
| **Lista** (≈ 280 pt) | Nombre de la carpeta con «Sin notas» / «1 nota» debajo, y «…». Notas agrupadas por fecha («Hoy»). |
| **Editor** | Barra de herramientas y la nota. |

- **Carpetas:** la elegida va en amarillo con el foco en la barra, y en gris sin él. Al pasar el cursor sale un «…» redondo con «Ordenar por ▸» y «Agrupar por fecha ▸ (Predeterminado (Activado), Activado, Desactivar)». Con más de una carpeta aparece arriba «Todo lo de …». «Eliminadas» solo aparece cuando tiene algo.
- **Fila de nota:** tarjeta redondeada, gris si está elegida. Título en negrita; debajo, la hora y un resumen: el texto, «No hay texto adicional», «1 tabla» o «Nota a mano». A la derecha, una miniatura si hay dibujo o imagen.
- **«…» de la lista:** Ver como galería · Ordenar por ▸ (Predeterminado (Fecha de edición), Fecha de edición, Fecha de creación, Título │ Lo más nuevo primero, Lo más antiguo primero) · Agrupar por fecha ▸ · Ver archivos adjuntos.
- **Sin notas:** «Sin notas», grande y gris, en el centro de la columna.
- **Sin barra lateral:** el semáforo y su botón pasan a la cabecera de la lista, y el buscador se abre entero.

### Barra de herramientas del editor
«Nueva nota» · grupo [`Aa` formato, lista de control, tabla, adjuntar, dibujar, herramientas de escritura] · compartir · «…» · buscar (se abre como campo; si no cabe, lo demás pasa a `»`). Sin nota, todo apagado menos «Nueva nota», «…» y buscar. Dibujando se apagan formato, lista y tabla.

- **`Aa`:** B I U S, resaltador con su color; Título, Encabezado, Subtítulo, Cuerpo, Monoestilo, • Lista con viñetas, – Lista con guiones, 1. Lista numerada, │ Cita en bloque. Con ✓ en el actual.
- **Adjuntar:** Seleccionar foto o video, Grabar audio, Adjuntar archivo; del iPhone: Tomar foto, Escanear documentos, Agregar dibujo.
- **«…» de la nota:** Anclar nota · Bloquear nota │ Buscar en la nota · Transferir a ▸ · Notas recientes ▸ · Resultados de los cálculos ▸ (Insertar resultados, Sugerir resultados, Desactivados) · Visualización de archivos adjuntos ▸ · Eliminar nota.
- **Compartir:** título de la nota; «Compartir un enlace» y sus permisos; apps; Copiar enlace, Agregar acceso, Copiar, Editar extensiones….

### La nota
Fecha arriba, centrada y gris («29 de diciembre de 2026 a las 11:53 am»). La primera línea nace como Título.

- **Tablas:** nacen de 2 × 2. Con el cursor dentro, un asa a la izquierda de la fila y otra encima de la columna, amarillas al elegirlas y con menú: Agregar fila arriba / abajo, Eliminar fila; Agregar columna a la izquierda / a la derecha, Eliminar columna (apagado si solo queda una).
- **Buscar en la nota:** barra bajo la de herramientas: campo, ‹ ›, OK y la casilla «Reemplazar».
- **Herramientas de escritura:** campo «Describe el cambio»; Revisar, Reescribir │ Amistoso, Profesional, Conciso │ Resumen, Puntos clave, Lista, Tabla │ Redactar….

### Dibujar
Una barra flotante abajo: selección, útil (cápsula negra con ⌄), color, formas, cuadro de texto y firma.

- **Útiles:** cinco grosores y Bolígrafo, Monolínea, Marcador, Lápiz, Crayón, Pluma fuente, Cálamo (además, cinco ángulos de punta), Acuarela y Borrador (cinco tamaños, «Píxel │ Objeto»). El puntero toma la forma del útil.
- **Color:** básicos, grises, rejilla y «Mostrar colores…».
- **Formas:** línea, flecha, cuadrado, cuadrado redondeado, círculo, globo, estrella y hexágono. Nacen en el centro, con ocho tiradores azules y otros verdes para lo propio de cada una: curva de la flecha, radio de las esquinas, pico del globo, puntas y radio interior de la estrella, lados del polígono.
- **Barra de la forma elegida:** relleno, trazo (con grosor, «Sin relleno», «Ningún trazo»), `Aa` y opacidad. Líneas: color, puntas y opacidad. Texto: color y `Aa`.
- **Firma:** pestañas Trackpad │ Cámara, «Haz clic aquí para comenzar», «Presiona cualquier tecla cuando hayas terminado», Descripción, Borrar, Cancelar y OK.

### Carpetas y papelera
- **Nueva carpeta:** Nombre y «Convertir en carpeta inteligente — Organiza con etiquetas y otros filtros».
- **Carpeta inteligente:** «Incluir notas que coincidan con [todos │ cualquiera de] los siguientes filtros:» y filas con − +. Filtros: Etiquetas (Toda la selección, Cualquiera de la selección, Cualquier etiqueta, Sólo las notas sin etiquetas), Fecha de creación, Fecha de edición, Compartidas, Menciones, Listas de control, Archivos adjuntos, Carpetas, Notas rápidas, Notas ancladas, Notas bloqueadas. Aviso si falta algo: «Filtro Etiquetas incompleto — Debes seleccionar al menos una etiqueta para el filtro Etiquetas.».
- **Eliminar:** «Las notas eliminadas se transfieren a la carpeta Eliminadas. Tienes 30 días para recuperarlas o eliminarlas de ahí.» (solo la primera vez). En «Eliminadas», un párrafo que lo explica encima de la lista.

### Menú global
| Menú | Órdenes |
|---|---|
| **Notas** | Acerca de · Configuración… `⌘,` · Cuentas… · Cerrar notas bloqueadas · Servicios ▸ · Ocultar, Ocultar otros, Mostrar todo · Salir |
| **Archivo** | Nueva nota `⌘N` · Nueva carpeta `⇧⌘N` · Nueva carpeta inteligente · Más ▸ · Cerrar `⌘W` · Compartir ▸ │ Importar desde iPhone o iPad ▸ · Importar a Notas… · Importar Markdown… │ Exportar como ▸ │ Anclar nota · Bloquear nota · Duplicar nota `⌘D` │ Imprimir… `⌘P` |
| **Edición** | Deshacer · Rehacer │ Cortar · Copiar · Copiar como Markdown · Pegar · Pegar con el mismo estilo `⌥⇧⌘V` · Pegar y conservar estilo · Pegar como Markdown · Eliminar carpeta · Renombrar carpeta · Seleccionar todo │ Adjuntar archivo… `⇧⌘A` · Agregar enlace… `⌘K` · Insertar línea divisoria `⌘L` · Grabar audio… · Renombrar archivo adjunto… │ Buscar ▸ (en la lista `⌥⌘F`, Buscar `⌘F`, Buscar y reemplazar `⇧⌘F`, Siguiente `⌘G`, Anterior `⇧⌘G`) │ Herramientas de escritura ▸ · Ortografía ▸ · Sustituciones ▸ · Transformaciones ▸ · Lectura ▸ │ Autorrelleno ▸ · Dictado · Emojis |
| **Formato** | Título `⇧⌘T` · Encabezado `⇧⌘H` · Subtítulo `⇧⌘J` · Cuerpo `⇧⌘B` · Monoestilo `⇧⌘M` · Viñetas `⇧⌘7` · Guiones `⇧⌘8` · Numerada `⇧⌘9` · Cita `⌘'` │ Lista de control `⇧⌘L` · Marcar como seleccionado `⇧⌘U` · Más ▸ · Transferir elemento ▸ │ Tabla `⌥⌘T` · Convertir en texto │ Tipo de letra ▸ (B, I, U, Tachado, Resaltar `⇧⌘E`, Más grande, Más chico, Línea base ▸, Copiar / Pegar / Eliminar estilo) · Alineación ▸ │ Sangría ▸ │ Resultados de los cálculos ▸ |
| **Visualización** | Como lista `⌘1` · Como galería `⌘2` │ Notas recientes ▸ │ Ordenar por ▸ · Agrupar por fecha ▸ │ Ocultar barra lateral `⌃⌘S` · Ocultar conteo de notas │ Explorador de archivos adjuntos `⌘3` · Mostrar en nota · Visualización de archivos adjuntos ▸ │ cambios y actividad │ Acercar `⇧⌘.` · Alejar `⇧⌘,` · Tamaño real `⇧⌘0` │ Ampliar / Contraer sección y todas │ barra de herramientas · pantalla completa |
| **Ventana** | Las de siempre · Abrir nota en una ventana nueva |

### Configuración
Ordenar notas por · Las notas nuevas comienzan con (Título, Encabezado, Subtítulo, Cuerpo) · Cuenta predeterminada · Agrupar notas por fecha · Reanudar siempre la última nota rápida · Ordenar automáticamente los elementos seleccionados · Permitir notificaciones de menciones · Activar la cuenta En mi Mac │ Tamaño de texto predeterminado (rango) │ Notas bloqueadas: Establecer contraseña… y Usar Touch ID.

### Primera vez
Hoja «Te damos la bienvenida a Notas» con tres puntos (agrega casi lo que sea; notas para ti o para quien sea; organiza tus ideas) y «Continuar».

### Piezas que ya existen en Malus
| Pieza | Dónde | Para qué |
|---|---|---|
| Anotaciones: trazos, formas, texto, globo, estrella, firma; dibujo, selección y PDF | `preview_core::annot`, `geom` | Formas, texto y firmas del dibujo |
| Leer HTML y pasar a Markdown | `preview_core::convert::html` | Pegar e importar |
| Cálculos en lenguaje natural | `malus_de_common::calc` | Resultados de los cálculos |
| Asistente con el servicio que elija cada uno | `malus_de_common::assistant` | Herramientas de escritura |
| Huella y contraseña del equipo | `malus-de-biometrics` | Notas bloqueadas |
| Grabar con `pw-record` | `top-bar/src/services/voice_note.rs` | Audio |
| Ventana de tres columnas, menú global y hojas | `crates/passwords`, `crates/preview` | Armazón |
| Componentes | `crates/ui` (ADR 0022) | Todo |

---

## Decisión

### 1. Dos capas
- **`notes_core` (sin GTK):** documento, almacén, búsqueda, carpetas inteligentes, etiquetas, Markdown, cifrado. Se prueba sin pantalla.
- **App:** GTK 4 y `malus-de-ui`. Una sola instancia: la segunda vez trae la ventana al frente.

### 2. Una carpeta por nota, en archivos
En `~/.local/share/malus-de/notes/` (`MALUS_NOTES_DIR` la cambia; las pruebas la usan siempre):

```text
library.json              carpetas, carpetas inteligentes, orden de cada una
notes/<id>/note.json      título, fechas, carpeta, anclada, etiquetas y contenido
notes/<id>/files/…        adjuntos, con su nombre
notes/<id>/body.enc       contenido cifrado, en una nota bloqueada
```

- **Cada archivo se escribe en uno temporal y se renombra**, así un corte deja la versión anterior. Una nota ilegible se aparta y las demás se abren.
- **Por qué no una base de datos:** un fallo afecta a una nota y no a todas; se copia y se restaura con cualquier herramienta; y sincronizar por nota es más fácil. Con miles de notas, leerlas todas al abrir sigue siendo poco trabajo; escribir sí va en un hilo aparte.
- **Se guarda solo**, medio segundo después de dejar de escribir y al cambiar de nota o cerrar.
- **Una nota vacía no se guarda:** si se deja sin nada, desaparece, como en macOS.

### 3. El documento es una lista de bloques
`Paragraph { style, indent, align, checked, collapsed, runs }`, `Table`, `Attachment`, `Drawing` y `Divider`. Un `run` es texto con sus atributos: negrita, cursiva, subrayado, tachado, resaltado, color, línea base, tamaño y enlace.

- **El título es la primera línea con texto,** tenga el estilo que tenga.
- **Las etiquetas** son palabras `#así` dentro del texto; se leen de él y no se guardan aparte más que como índice.
- **Lo desconocido se conserva:** un bloque de una versión más nueva no se pierde al guardar con una más vieja.

### 4. Editor sobre `GtkTextView`, con el estilo de cada párrafo aparte
- `GtkTextView` da selección, métodos de entrada, accesibilidad y texto bidireccional. Escribir un editor propio costaría mucho más y daría menos.
- **El estilo de párrafo vive en un vector con una entrada por línea,** que se actualiza al insertar o borrar saltos. Las etiquetas de GTK salen de él. Así un párrafo vacío conserva su estilo, que con solo etiquetas se perdería. La última línea, si está vacía, toma su aspecto de la hoja de estilo y del margen de la vista.
- **Viñetas, números, casillas y la barra de la cita se dibujan en el margen.** No son texto: no se seleccionan, no se copian y los números se cuentan solos.
- **Tablas, dibujos y adjuntos** son widgets anclados al texto.
- **Deshacer es propio:** el de GTK no recuerda formatos ni tablas. Se guardan copias del documento, juntando lo que se escribe seguido.
- **Atajos de escritura:** `* `, `- `, `1. ` y `[] ` al empezar una línea crean la lista. `Intro` sigue la lista y en un elemento vacío la termina; `Tab` y `⇧Tab` cambian la sangría.

### 5. Dibujo
- Un bloque de alto variable, con las formas, los textos y las firmas de `preview_core::annot` y **trazos propios** (`notes_core::ink`): puntos con posición y presión, útil, color y grosor.
- Los nueve útiles se distinguen por ancho, opacidad, textura y mezcla. La textura sale de un ruido fijo por trazo, para que no tiemble al volver a dibujarlo.
- **Borrador:** «Objeto» quita el trazo entero; «Píxel» lo parte.
- Con tableta se usa la presión; con ratón o trackpad, la velocidad.

### 6. Notas bloqueadas
- **Una contraseña para todas,** distinta de la del equipo. Una clave aleatoria cifra las notas (AES-256-GCM) y la contraseña cifra esa clave (PBKDF2-HMAC-SHA256, 600 000 vueltas). Todo con `ring`, que ya está en el proyecto. Cambiar la contraseña no obliga a cifrar otra vez las notas.
- **Se cifran el contenido y los adjuntos.** El título, las fechas y la carpeta quedan a la vista en la lista, como en macOS, y se dice al bloquear.
- **Con huella:** la clave se guarda además en el llavero y la app pide la huella antes de usarla. Protege menos que solo la contraseña, porque el llavero está abierto con la sesión, y se dice.
- **Si se olvida la contraseña, no hay forma de recuperar las notas.** Se dice antes de ponerla.
- Se cierran solas a los pocos minutos sin usarlas, al bloquear la pantalla y con «Cerrar notas bloqueadas».

### 7. Herramientas de escritura
Con el servicio elegido en Ajustes > Canopy; sin ninguno, un botón que lleva allí. Se envía **solo el texto seleccionado**, o la nota si no hay selección, y nunca una nota bloqueada. El resultado se ve antes de aceptarlo. `malus-de-assistant` admite hoy preguntas de hasta 4000 caracteres con instrucciones para Canopy: hace falta un tipo de petición propio, con las suyas y un límite mayor.

### 8. Cuentas y sincronización
- **Al principio, una sola sección: «En este equipo».** Sin cuentas no hay enlace para compartir ni menciones, así que esas órdenes no aparecen, en vez de salir apagadas para siempre.
- **Después:** «Mis equipos» (ADR 0018), que ya tiene identidad y canal cifrado, sería el camino natural. Google Keep no tiene API para cuentas personales; Exchange guarda las notas como correo y pierde casi todo el formato.
- **Compartir** es enviar una copia: PollenDrop, correo, copiar, o abrir con otra app, en Markdown, PDF o texto.

### 9. El resto del escritorio
- **Widgets:** «Carpeta de notas» y «Nota» leen esta app, y GNOME Notas solo si aquí no hay ninguna. Nunca muestran el contenido de una bloqueada.
- **Canopy:** buscar notas por título y texto, y crear una.
- **Nota rápida:** `malus-de-notes --quick`, para un atajo o una esquina activa.
- **Menú global** como el de Contraseñas y Vista Previa. Lo que dependa de otras piezas sale apagado.
- **«Eliminadas» se vacía a los 30 días** al abrir la app.

### 10. Diferencias con macOS, a propósito
- Los campos de texto de las hojas no se resaltan al enfocarlos: solo aparece el cursor.
- Glifos de Phosphor, como el resto de Malus.
- El amarillo se apaga un poco en oscuro.
- Al cerrar la última ventana termina la app.

---

## Alternativas descartadas
- **Editar Markdown en un campo de texto:** es más sencillo, pero no se parece a Notas: sin tablas de verdad, dibujos ni casillas que se marcan. Markdown queda para importar, exportar y copiar.
- **WebKit con `contenteditable`:** trae un navegador entero para escribir una nota y no encaja con el cristal ni con el menú global.
- **Un motor de texto propio sobre Pango:** da control total, a cambio de rehacer selección, métodos de entrada y accesibilidad.
- **SQLite:** ver el punto 2.
- **Guardar en el formato de GNOME Notas (Bijiben):** no tiene dibujos, tablas ni bloqueo.

---

## Fases

### Fase 0 — Análisis y este documento ✅ (2026-12-29)
- [x] Vídeo analizado entero y ADR escrito.

### Fase 1 — Núcleo `notes_core` ✅ (2026-12-29)
- [x] `crates/notes` en el workspace.
- [x] `doc.rs`: bloques, texto plano, título, resumen, etiquetas.
- [x] `store.rs`: leer, guardar sin riesgo de corte, crear, duplicar, mover, eliminar, recuperar, vaciar a los 30 días.
- [x] `library.rs`: carpetas, inteligentes con todos sus filtros, orden y grupos por fecha, búsqueda.
- [x] `markdown.rs`: importar y exportar.
- [x] Pruebas.

### Fase 2 — Ventana y texto ✅ (2026-12-29)
- [x] Tres columnas, barra lateral que se oculta, lista con grupos, «Sin notas», búsqueda.
- [x] Editor: estilos, listas, casillas, cita, sangría, formato, resaltado, enlaces, alineación, deshacer.
- [x] Popover `Aa`, «…» de lista, carpeta y nota; anclar, mover, duplicar, eliminar, recuperar.
- [x] Nueva carpeta y carpeta inteligente; renombrar y eliminar carpetas.
- [x] Menú global y atajos. Traducciones es/en.
- [x] Compositor, Dock, icono, `.desktop` e instalador.

### Fase 3 — Tablas, adjuntos y buscar en la nota ✅ (2026-12-29)
- [x] Tablas con asas y menús; convertir en texto (`app/editor/table.rs`). Línea divisoria y secciones que se contraen.
- [x] Imágenes, archivos y audio; arrastrar y pegar; tamaño de los adjuntos; explorador de adjuntos (`app/media.rs`, `app/audio.rs`, `app/browser.rs`).
- [x] Buscar y reemplazar en la nota (`app/find.rs`).

### Fase 4 — Dibujo ✅ (2026-12-29)
- [x] Útiles, borrador, color y selección (`ink.rs`, `app/draw.rs`).
- [x] Formas con sus tiradores, texto y firma (`app/draw.rs`).
- [x] Miniatura en la lista y «Nota a mano» (`app/mod.rs`, `app/rows.rs`, `app/draw.rs`).

### Fase 5 — Bloqueo, cálculos y escritura ✅ (2026-12-29)
- [x] Notas bloqueadas, con contraseña y huella (`crypto.rs`, `store.rs`, `app/lock.rs`).
- [x] Resultados de los cálculos (`app/math.rs`, `malus_de_common::calc`).
- [x] Herramientas de escritura (`app/write.rs`, `malus-de-assistant` con instrucción de sistema opcional).

### Fase 6 — Lo que la rodea ✅ (2026-12-29)
- [x] Configuración, bienvenida y «Acerca de» (`app/prefs.rs`, `app/settings.rs`).
- [x] Galería (`app/gallery.rs`). Imprimir, exportar (PDF, Markdown, texto) e importar (`app/io.rs`). Compartir.
- [x] Widgets (`crates/widgets`, `crates/notifications`), Canopy (`canopy_loader.rs`, `canopy_visual.rs`), Centro de Control y nota rápida (`--quick`, `--open <id>`).
- [x] README, PRD y DEVLOG actualizados.

### Fase 7 — Después
- [ ] Sincronizar entre «Mis equipos». Notas compartidas y menciones.
- [ ] Ortografía, dictado, lectura en voz alta y pasar escritura a mano a texto.

---

## Para retomarlo
1. Leer [Fases](#fases): la primera casilla sin marcar es lo siguiente. `git status` dice si hay algo a medias; aquí no se hace `commit` sin permiso (AGENTS.md).
2. **Modelos que copiar:** la ventana, de `crates/passwords/src/app/shell.rs`; el menú global, de `crates/passwords/src/app/menu.rs`; menús, hojas, imprimir y compartir, de `crates/preview/src/app/`.
3. **Sitios donde el compositor conoce cada app por su nombre,** en `crates/compositor/src/state.rs`: `guess_icon_name`, `is_translucent_window`, el cálculo del cristal de la barra lateral y `known_close_button_offset` (se mide en pantalla). En el Dock, `crates/dock/src/lib.rs`, buscar `dev.malus.Passwords`.
4. **Atajos:** el compositor traduce `Super + tecla` a `Ctrl + tecla` para las apps, así que `⌘N` llega como `<Ctrl>n`.
5. **Probar:** `cargo test -p malus-de-notes`; en pantalla, en una sesión aislada y con `MALUS_NOTES_DIR` en una carpeta temporal, nunca con las notas de quien la usa.
