# Malus DE: requisitos del producto (PRD)

**Versión:** 3.0.4 (2026-12-27)  
**Estado del proyecto:** prototipo funcional en desarrollo activo, con sesión Wayland propia sobre DRM/KMS  
**Tecnología:** Rust (edición 2021), Smithay 0.7, GTK4 / Libadwaita con Layer Shell, OpenGL ES, PipeWire, NetworkManager, BlueZ, XWayland  
**Licencia:** GPL-3.0-or-later

Este es el único PRD del proyecto. Dice qué debe ser Malus DE, qué existe hoy y qué falta. Sustituye también a `prd_entorno_escritorio.md`, que se eliminó al fusionarlo aquí.

- El **cómo y el porqué** de cada pieza están en los [ADR](docs/decisiones/), y el **historial** en el [DEVLOG](docs/DEVLOG.md). Si un ADR y este documento no coinciden en un detalle técnico, manda el ADR.
- Los estados se comprobaron contra el código el 2026-12-23, y las opciones sin efecto de Ajustes ([5.5](#55-ajustes-que-se-guardan-pero-no-hacen-nada)) y los puntos abiertos de los ADR, el 2026-12-27. «Hecho» significa que está implementado, no que se haya probado en todo tipo de hardware.
- **Estados:** ✅ hecho · 🟡 en progreso · 📋 planificado · ⏸️ aplazado · ❌ descartado.

**Contenido:** [1. Visión](#1-visión) · [2. Arquitectura](#2-arquitectura) · [3. Componentes](#3-componentes) · [4. Hitos](#4-hitos) · [5. Trabajo pendiente](#5-trabajo-pendiente) · [Anexo A. Navegador](#anexo-a-plan-del-navegador-m25)

---

## 1. Visión

Malus DE es un entorno de escritorio independiente para Linux. Une la estética y la ergonomía de **macOS**, la organización de ventanas de **Windows** y el control y la privacidad de Linux.

No es una extensión ni una adaptación de GNOME Shell: tiene su propio compositor y su propio shell, escritos en Rust. Usa servicios estándar del sistema (NetworkManager, BlueZ, PipeWire, UPower, polkit) y ejecuta sin cambios las aplicaciones GTK, Qt, Electron y X11.

### 1.1. Principios

1. **Fidelidad a macOS.** Barra superior con menú global, Dock con lupa, Canopy, Centro de Control, Mission Control y ventanas con semáforo. Donde macOS no tiene referencia, el diseño es propio pero coherente.
2. **Un solo lenguaje visual.** Se aplica a todo el sistema, también a las aplicaciones propias:
   - todas las esquinas son squircle con exponente n = 4,2, nunca el `border-radius` circular de CSS;
   - los materiales son cristal translúcido con desenfoque por GPU, en claro y en oscuro;
   - los iconos simbólicos salen de Phosphor;
   - los controles salen de `malus-de-ui`, no se copian en cada aplicación.
3. **Aislamiento de GNOME.** Usar Malus DE no cambia la configuración de una sesión GNOME en el mismo equipo, ni al revés.
4. **Privacidad local.** Sin cuentas obligatorias. El historial, las contraseñas y el emparejamiento entre equipos se quedan en los equipos del usuario.
5. **Ligereza.** En reposo, un único proceso GTK4 residente y ningún fotograma nuevo si nada cambia. Debe ir fluido en equipos modestos: la referencia es un Celeron N5100.
6. **Seguridad por defecto.** Las aplicaciones aisladas no acceden a protocolos privilegiados, y un fallo del bloqueo nunca deja ver el escritorio.

### 1.2. Fuera del alcance

- Receptor de AirPlay y duplicación de pantalla de iPhone: dependen de protocolos cerrados de Apple ([ADR 0011](docs/decisiones/0011-general-pendiente.md), [ADR 0019](docs/decisiones/0019-telefono-android-duplicacion-y-continuidad.md)).
- Widgets de Android en el escritorio: Android no permite exportarlos.
- Reescribir el shell en `wgpu`: descartado ([ADR 0001](docs/decisiones/0001-migracion-shell-gtk4-a-wgpu-taffy.md)).
- Damage tracking parcial con `glScissor` en el pase inmediato: rompe el desenfoque y el triple búfer ([ADR 0002](docs/decisiones/0002-arquitectura-damage-tracking-y-desenfoque-gpu.md)).

---

## 2. Arquitectura

### 2.1. Procesos de la sesión

```mermaid
graph TD
    subgraph Residentes ["Siempre en marcha"]
        Compositor["malus-de-compositor<br/>Wayland, XWayland, efectos, fondo de pantalla,<br/>Canopy, Mission Control, OSD"]
        Shell["malus-de-shell (único proceso GTK4)<br/>barra superior, Dock, notificaciones,<br/>iconos del escritorio"]
        Clip["malus-de-clipboard<br/>historial, sin ventana"]
        Polkit["malus-de-polkit-agent<br/>sin ventana"]
    end

    subgraph Demanda ["Se abren al usarlos"]
        Link["malus-de-link<br/>archivos, Graft y teléfono"]
        Apps["Branches · Ajustes · Terminal · Contraseñas · Vista Previa · Tienda"]
        Dialogs["clipboard-ui · polkit-dialog · screenshot<br/>portal · spatial-viewer"]
        Lock["malus-de-session-lock<br/>bloqueo y pantalla de acceso"]
    end

    subgraph Sistema ["Servicios del sistema"]
        Sys["PipeWire · NetworkManager · BlueZ<br/>UPower · logind · polkit · PAM"]
    end

    Shell -->|layer-shell + IPC| Compositor
    Apps -->|xdg-shell| Compositor
    Dialogs --> Compositor
    Lock -->|ext-session-lock-v1| Compositor
    Clip -->|data-control| Compositor
    Link <-->|IPC y socket espacial| Compositor
    Clip --> Dialogs
    Polkit --> Dialogs
    Shell --> Sys
    Apps --> Sys
    Polkit --> Sys
```

`malus-de-link` arranca al usarlo, y sigue en marcha mientras el equipo sea visible o tenga otro equipo o un teléfono enlazados ([ADR 0027](docs/decisiones/0027-fluidez-equipos-modestos.md)).

El shell se unificó en un proceso para ahorrar memoria ([ADR 0026](docs/decisiones/0026-arquitectura-ligera-shell-unificado.md)). La barra, el Dock, las notificaciones y el escritorio son bibliotecas dentro de `malus-de-shell`.

### 2.2. Crates

Un workspace de Cargo con **28 crates**:

| Grupo | Crates |
| :--- | :--- |
| Núcleo | `compositor`, `common` (configuración, IPC, traducciones, tema), `ctl` (línea de comandos) |
| Shell | `shell` (binario), `top-bar`, `dock`, `notifications`, `wallpaper` (escritorio), `canopy` (lanza el Canopy del compositor), `assistant` (claves y red del asistente de Canopy) |
| Interfaz | `ui` (componentes), `ui-gallery` (muestra), `widgets` (dibujo y datos de los widgets), `dialogs` |
| Servicios | `clipboard`, `clipboard-ui`, `polkit-agent`, `polkit-dialog`, `portal`, `session-lock`, `link`, `spatial-viewer`, `screenshot` |
| Aplicaciones | `branches`, `settings`, `terminal`, `passwords`, `preview`, `store` |

### 2.3. Comunicación y configuración

- **Wayland:** `xdg-shell`, `wlr-layer-shell`, `ext-session-lock`, `fractional-scale`, `viewporter`, `linux-dmabuf`, `presentation-time`, `xdg-decoration`, `xdg-dialog`, `xdg-foreign`, `security-context`, `data-control`, selección primaria y `xwayland-shell`.
- **IPC propio:** el socket `malus-de-ipc.sock` del directorio de ejecución une el compositor, el shell, las aplicaciones y `malus-ctl`. Las sesiones de pantalla remota usan otro socket, binario.
- **Configuración:** archivos TOML en `~/.config/malus-de/` que se aplican en vivo.
- **Idiomas:** español e inglés.

### 2.4. Sesión e instalación

- El lanzador [`malus-session`](scripts/malus-session) aísla la sesión: `XDG_CONFIG_HOME` propio, GSettings con backend `keyfile` y portales propios ([`malus-portals.conf`](data/malus-portals.conf)).
- Se entra desde GDM, SDDM, LightDM, greetd o una TTY.
- El [instalador](automate-install.sh) funciona en Fedora, Arch, Debian, Ubuntu y derivadas. La distribución de referencia es Fedora 45.
- [`malus-ide-wrapper`](scripts/malus-ide-wrapper) pone el semáforo en VS Code y Antigravity sin modificar sus archivos.
- Pruebas en ventana, sin salir de la sesión actual: `cargo run -p malus-de-compositor -- --backend winit`.

---

## 3. Componentes

Cada apartado describe lo que **ya funciona**. Lo que falta está en la línea «Pendiente» y, con más detalle, en el [apartado 5](#5-trabajo-pendiente).

### 3.1. Compositor (`crates/compositor`)

- **Backends:** DRM/KMS con varias pantallas y Winit (en ventana) para desarrollo. XWayland para aplicaciones X11.
- **Rendimiento:** no dibuja si nada cambia, despacho inmediato mientras hay actividad, cursor por hardware y cristal ya dibujado en caché ([ADR 0003](docs/decisiones/0003-optimizacion-latencia-y-throttling-drm.md), [ADR 0027](docs/decisiones/0027-fluidez-equipos-modestos.md)).
- **Efectos:** esquinas squircle, sombras procedurales, desenfoque Dual-Kawase con refracción en los bordes, esquinas redondeadas de la pantalla, transición animada entre claro y oscuro.
- **Animaciones:** Genie o escala al minimizar, Hoyo Negro al cerrar, gelatina opcional al mover, encajar y maximizar ventanas y al mover widgets del escritorio, y apertura y cierre comunes para los modales ([ADR 0021](docs/decisiones/0021-animacion-modales.md)).
- **Decoraciones:** semáforo a la izquierda (cerrar, minimizar, maximizar) o a la derecha (minimizar, maximizar, cerrar) para las ventanas que no dibujan su propia barra.
- **Pantallas:** escala fraccionaria por pantalla, conexión en caliente, disposición libre (también una encima de otra), giro, duplicación, perfiles de color, Night Shift con horario y enlace *TrueSize* 1:1 según la densidad física de cada panel. «Igualar a ojo» calcula la altura y la escala de un monitor con una ventana atravesada entre los dos.
- **Fondo:** imagen, par claro/oscuro, degradado o color sólido. Lo dibuja el propio compositor.
- **Pendiente:** validar ScreenCast en aplicaciones (M20), validación física de VRR y HDR10 (M19), integración de métodos de entrada y pruebas en juegos (M21), y los puntos 2–4 y 7 del [ADR 0005](docs/decisiones/0005-escalado-pantallas-pendiente.md) sobre escalado.

### 3.2. Ventanas y espacios (`crates/compositor`)

- **Ajuste a bordes:** arrastrar a la izquierda o a la derecha ocupa media pantalla, y arriba maximiza; con `Opción`, además, un cuarto en cada esquina. Una silueta muestra antes dónde quedará la ventana.
- **Snap Layouts:** menú con seis plantillas al posar el cursor sobre el botón de maximizar.
- **Mosaico automático:** se alterna desde la barra o con el teclado.
- **Espacios:** hasta ocho escritorios virtuales, comunes a todas las pantallas. Al ir a una aplicación se puede saltar al espacio donde está, y ordenarlos por uso.
- **Mission Control y App Exposé:** todas las ventanas sin solaparse, barra de espacios, filtro al teclear, Quick Look con `Espacio` y ventanas agrupadas por aplicación. Mission Control, App Exposé y mostrar el escritorio tienen tecla propia, a elegir en Ajustes.
- **Conmutador de aplicaciones**, **mostrar el escritorio** y **esquinas activas**.
- **Gestos:** cambio de espacio, Mission Control y App Exposé siguiendo los dedos; pellizco para la lista de aplicaciones y para mostrar el escritorio; zoom y rotación hacia las aplicaciones; zoom inteligente con dos toques de dos dedos; pasar página con dos o tres; Centro de Notificaciones desde el borde derecho. Agitar el ratón agranda el cursor.
- **Pendiente:** ver [5.6](#56-ventanas-y-espacios).

### 3.3. Barra superior y Centro de Control (`crates/top-bar`)

- **Izquierda:** menú del sistema, nombre de la aplicación activa y su menú global (`com.canonical.dbusmenu` u `org.gtk.Menus`, con un menú estándar para las que no lo exportan).
- **Derecha:** bandeja de aplicaciones (StatusNotifierItem), indicadores de estado, Centro de Control y reloj, que abre el Centro de Notificaciones. Qué iconos se muestran se elige en Ajustes.
- **Menús de estado:** Wi-Fi, Bluetooth, sonido con mezclador por aplicación, batería y perfil de energía, mosaico automático, PollenDrop y grabación en curso.
- **Centro de Control:** cuadrícula editable con subvistas. Los controles se eligen en una galería, cambian de tamaño y pueden estar a la vez en la barra.
- **Cámara y micrófono en uso:** aviso verde y naranja junto a los iconos de estado. Al pulsarlo dice qué aplicación los usa y lleva a Ajustes → Privacidad.
- La barra muestra «Compartiendo» durante una transmisión del portal y permite detenerla.

### 3.4. Dock (`crates/dock`)

- **Aspecto:** flotante o de borde a borde, abajo o a los lados, con lupa, opacidad, separación e indicadores configurables.
- **Contenido:** aplicaciones fijadas y recientes, carpetas (abanico, cuadrícula, lista o automático), ventanas minimizadas con miniatura y papelera.
- **Comportamiento:** ocultación automática, Dock en las pantallas secundarias con ajustes propios, arrastrar para ordenar, fijar, abrir o mover archivos, rebote al lanzar, globos de avisos y progreso de descargas.
- **Pendiente:** porcentaje de descarga en Chromium y Brave ([ADR 0013](docs/decisiones/0013-dock-progreso-descargas-chromium-pendiente.md)), lo único que falta para la Beta ([ADR 0014](docs/decisiones/0014-dock-beta-pendiente.md)).

### 3.5. Canopy (`crates/compositor`)

- Buscador universal en el centro de la pantalla, con cuatro modos: aplicaciones (`Super + 1`), archivos (`Super + 2`), acciones (`Super + 3`) y portapapeles (`Super + 4`).
- Lanzador «Aplicaciones» (`dev.malus.Apps`) para el Dock: abre directamente la lista de aplicaciones, y la cierra si ya se ve. También con `malus-de-ctl canopy --apps`.
- Responde a cuentas y conversiones mientras se escribe, con el resultado a la derecha: operaciones, porcentajes, unidades, monedas, zonas horarias y cantidades a un ritmo («320 MB a 50 Mbps»).
- Bloc de cálculo (`Super + 5`): varias líneas, cada una con su resultado. No se guarda en el disco.
- Los tipos de cambio son de Frankfurter, y solo se descargan al convertir una moneda.
- Busca archivos y carpetas por su nombre en toda la carpeta personal, y elementos en los menús de la aplicación activa. En Ajustes se elige qué tipos salen y en qué ubicaciones no se busca. La lista de archivos se rehace al abrirlo y no se guarda en el disco; la de aplicaciones se actualiza sola al instalarlas.
- **Teclas rápidas** (`Super + K` sobre un resultado) y un **historial** local: `↑` recupera las búsquedas, y lo que más se elige sale primero.
- Puede buscar en internet con el navegador. No se envía nada hasta que se elige ese resultado.
- **Asistente** (`crates/assistant`), apagado de fábrica: pregunta a un servicio de inteligencia artificial y enseña la respuesta ahí mismo, y se puede seguir preguntando. Cada uno elige el servicio en Ajustes: Claude o ChatGPT con su plan, Claude o Gemini con una clave de API, Ollama en el equipo, o abrir la pregunta en el navegador con una cuenta gratuita. Solo contesta: no ve la pantalla ni los archivos, ni hace nada en el equipo.
- **Pendiente:** ver [5.7](#57-canopy-dock-y-escritorio).

### 3.6. Escritorio (`crates/wallpaper`)

- Archivos de `~/Escritorio` como iconos, con selección elástica, Quick Look, menús y arrastrar y soltar.
- Pilas por categoría, como en macOS.
- **Widgets**, los mismos que en el Centro de Notificaciones. Se colocan donde se quiera, en cualquier pantalla, y los iconos se apartan. Se atenúan mientras hay una aplicación activa.
- La ventana del escritorio solo existe cuando hace falta, para ahorrar memoria.

### 3.7. Notificaciones y Concentración (`crates/notifications`)

- Avisos agrupados por aplicación y conversación, con acciones, respuesta rápida, miniaturas y Centro de Notificaciones.
- **Por aplicación:** si avisa en el escritorio, en el centro y en la pantalla bloqueada, si el aviso se va solo o se queda, su sonido, su contador, su agrupación y qué se lee de él.
- **Según la pantalla:** en reposo no la encienden, y mientras se graba o la ve otro equipo no salen, salvo que se permita.
- **Resúmenes** opcionales de mensajes largos y de grupos. Se eligen frases del propio aviso, en el equipo y sin modelos.
- **Widgets** en el Centro de Notificaciones, con una galería para añadirlos, cambiarles el tamaño y ordenarlos. Los datos del clima son de Open-Meteo, y las ciudades, de una lista propia (GeoNames) que se busca sin internet.
- **Enfoque:** «No molestar» y los perfiles que se quieran, con su nombre, color e icono. Cada uno decide de qué personas y apps llegan avisos, qué llamadas, y si pasa lo urgente. Se activa a mano, a una hora, en una red Wi-Fi, al usar una app o a pantalla completa. Mientras dura puede cambiar la apariencia, el modo de energía, los globos del Dock y la pantalla bloqueada. Se comparte con el No molestar de un teléfono Android conectado por `adb`, y las apps pueden saber que hay un enfoque (`Inhibited`).
- Privacidad: la vista previa puede ocultarse siempre o solo con la sesión bloqueada; entonces se dice la aplicación y nada más.

### 3.8. Portapapeles (`crates/clipboard`, `crates/clipboard-ui`)

- Conserva lo copiado aunque se cierre la aplicación de origen: texto, enlaces, archivos, imágenes, PDF y RTF.
- Historial local de hasta 50 elementos y 50 MiB (10 MiB por elemento), con búsqueda y fijados.
- Omite por defecto lo que la aplicación marca como contraseña y lo que parece una credencial. El filtro es heurístico: no garantiza detectarlo todo y puede equivocarse.
- Se abre desde Canopy, el Centro de Control o el menú global. `Super + V` pega, como en macOS.
- **Bandeja de paso** (`crates/shelf`): un estante flotante donde se dejan archivos, capturas, enlaces y textos mientras se cambia de ventana, de espacio o de pantalla, para sacarlos luego juntos.
  - Sale junto al puntero al agitarlo mientras se arrastra algo. También con cualquier arrastre, si se elige, y siempre desde la aplicación, el menú de la barra o un atajo de Ajustes → Teclado (sin combinación de fábrica).
  - Guarda la ruta de los archivos, no una copia: siguen donde estaban. Lo que se arrastra fuera sale de la bandeja, salvo que se elija conservarlo.
  - Acciones sobre todo o sobre lo elegido: comprimir en ZIP, convertir a JPEG o PNG, juntar en un PDF, enviar con PollenDrop, adjuntar a un correo, copiar y vaciar. Puede vaciarse sola cada día.
  - Lo mismo se ve en el estante, en una página de la aplicación y en un widget de tres tamaños.
- **Pendiente:** decidir si el historial tiene atajo propio. Al soltar en Branches un texto o un enlace sueltos no se crea un archivo; junto con archivos, sí.

### 3.9. Captura y grabación (`crates/screenshot`)

- Barra de captura como la de macOS: pantalla entera, ventana, área y grabación, con destino, temporizador y última selección recordados. Se arrastra desde cualquier hueco.
- La ventana sale sola, sobre fondo transparente, con el cristal ya mezclado con lo de detrás, su sombra y su margen. Con `Alt` al pulsar, sin sombra. También se pueden capturar el Dock, la barra superior o el fondo solo.
- Destinos: Escritorio, Documentos, carpeta de capturas, portapapeles, correo, Vista Previa u otra carpeta.
- Miniatura flotante que abre un editor.
- Grabación de la pantalla entera, de una ventana sola (aunque otra la tape o se salga de la pantalla) o de una parte, con lo demás oscurecido mientras dura. MP4 (H.264 por hardware con VA-API, o por CPU) con temporizador y audio opcional, a 60 fps hasta unos 5 megapíxeles y a 30 en los tamaños mayores.
- Reproductor de la grabación con los mandos sobre la imagen: saltos de 15 s, velocidad, copiar texto del fotograma, pantalla completa y recorte.
- Extracción de texto (OCR) de cualquier zona, en local con Tesseract.
- **Pendiente:** ver [5.8](#58-captura-y-continuidad).

### 3.10. Bloqueo, acceso y permisos (`crates/session-lock`, `crates/polkit-agent`, `crates/biometrics`)

- Bloqueo con `ext-session-lock-v1` y PAM. Si el programa de bloqueo falla, la pantalla queda en negro y se relanza: nunca se ve el escritorio.
- Con la sesión bloqueada se ve lo que suena, con sus controles, lo que avanza cada app y los avisos que se permitan. Un aviso se puede apartar, o dejar pedido que se abra al entrar.
- El mismo programa sirve de pantalla de acceso para greetd, con la lista de cuentas o pidiendo el nombre. Tiene un menú con lector de pantalla, zoom, teclado en pantalla y ayudas de teclas. La cuenta de invitado entra sin contraseña, y al fallar se enseña la pista de quien la tenga.
- Diálogo de autorización propio para polkit, con contraseña o huella. Dice qué se va a hacer y quién lo pide, en el idioma de Malus.
- **Huella:** desbloquea la sesión, Contraseñas y Wallet, y autoriza cambios. Cada uso tiene su interruptor en Ajustes → Biometría y contraseña, y tras cinco huellas equivocadas hace falta la contraseña. Al encender el equipo se entra siempre con ella.
- **Pendiente:** reconocimiento facial.
- Se bloquea solo tras un tiempo sin uso, según Ajustes → Pantalla bloqueada.
- Se bloquea siempre antes de suspender: el equipo no se duerme hasta que ninguna pantalla muestra el escritorio.

### 3.11. Branches (`crates/branches`)

Explorador de archivos, inspirado en Finder. Es el predeterminado del sistema y está en **Beta** (`v0.2.0-beta.1`).

- **Vistas:** iconos (con posición libre o cuadrícula), lista, columnas y galería, con agrupación por secciones.
- **Navegación:** pestañas, vista dividida, barra de ruta y barra lateral con favoritos, ubicaciones y etiquetas.
- **Operaciones:** en segundo plano, con ventana de progreso, conflictos, deshacer y rehacer. Siguen aunque se cierre Branches. Renombrado por lotes, compresión, carpetas inteligentes y papelera.
- **Más:** Quick Look, texto en vivo, terminal incrustada, red (SMB, SFTP, NFS) y PollenDrop.
- Detalle en el [ADR 0006](docs/decisiones/0006-branches-pendiente.md) y el [ADR 0015](docs/decisiones/0015-branches-beta-pendiente.md).
- **Pendiente:** panel Abrir/Guardar (M31) y sección Nube (M34).

### 3.12. Ajustes (`crates/settings`)

- Sustituye a GNOME Control Center, con la estructura de Ajustes del Sistema de macOS.
- **Paneles:** Wi-Fi, Bluetooth, red y firewall, VPN, batería, General, accesibilidad, Aspecto, Canopy, barra de menús, Escritorio y Dock, fondo, pantallas, sonido, notificaciones, Concentración, Tiempo en pantalla, pantalla bloqueada, privacidad, biometría, usuarios, cuentas, Wallet, teclado, ratón, trackpad e impresoras.
- **Privacidad y seguridad:** los permisos de cada app Flatpak, el micrófono y el sonido del equipo de cualquier app, la cámara entera, los accesorios USB (USBGuard), la clave de recuperación del disco, las actualizaciones de seguridad y el modo hermético. Las apps que no son Flatpak no están aisladas, y el panel lo dice.
- **Tiempo en pantalla** (`crates/screen-time`): informe de uso por día y por semana, apps bloqueadas o siempre permitidas, límites por categoría, horario por grupos de días, filtro de sitios web, restricciones y un código. La app que no toca usar se tapa. Es una ayuda para uno mismo o para un menor con cuenta estándar, no una barrera de seguridad.
- **Pendiente:** algunos paneles muestran opciones con la etiqueta «por implementar» ([ADR 0010](docs/decisiones/0010-bateria-pendiente.md), [0011](docs/decisiones/0011-general-pendiente.md), [0012](docs/decisiones/0012-accesibilidad-pendiente.md)). Otras se guardan sin tener efecto: ver [5.5](#55-ajustes-que-se-guardan-pero-no-hacen-nada).

### 3.13. Terminal (`crates/terminal`)

- Terminal propia con pestañas, perfiles de color, autosugerencias y resaltado de sintaxis ([ADR 0023](docs/decisiones/0023-app-terminal.md)).
- **Pendiente:** completar la prueba en pantalla.

### 3.14. Contraseñas (`crates/passwords`)

- Contraseñas, códigos de verificación y redes Wi-Fi, guardados en el llavero del sistema ([ADR 0020](docs/decisiones/0020-app-contrasenas.md)).
- Se desbloquea con la contraseña de la cuenta o con la huella.
- **Pendiente:** importar y exportar, ventana de configuración, extensión del navegador y autorrelleno.

### 3.15. Vista Previa (`crates/preview`)

- Abre PDF, imágenes, RAW, documentos y modelos 3D. Anota, firma, rellena formularios y une páginas de varios archivos ([ADR 0007](docs/decisiones/0007-preview-app-pendiente.md)).
- **Pendiente:** probarla en la sesión real, sobre todo arrastrar miniaturas, imprimir y escanear.

### 3.16. Continuidad (`crates/link`, `crates/spatial-viewer`)

- **Archivos con cualquier dispositivo:** compatible con LocalSend, por la red local. AirDrop con equipos Apple es opcional y depende de `owly`. Visibilidad: nadie, contactos o todos.
- **Graft, entre equipos con Malus DE:** se emparejan con un código, sin cuenta. Permite seguir en un equipo lo empezado en otro y compartir el portapapeles ([ADR 0018](docs/decisiones/0018-graft-continuidad-entre-equipos-sin-cuenta.md)).
- **Control Universal, pantalla externa virtual y ventana remota:** un teclado y un ratón para dos equipos, uno como monitor del otro, o una sola ventana llevada al otro ([ADR 0025](docs/decisiones/0025-continuidad-espacial-control-pantalla-ventana.md)).
- **Teléfono Android:** duplicar la pantalla, usar la cámara como webcam y, con KDE Connect, compartir archivos, portapapeles, notificaciones con respuesta, control multimedia, batería y localizar el teléfono ([ADR 0019](docs/decisiones/0019-telefono-android-duplicacion-y-continuidad.md)).
- **Pendiente:** probarlo entre equipos y teléfonos reales, y lo indicado en [5.8](#58-captura-y-continuidad).

### 3.17. Atajos de teclado

Hay dos modos, que se eligen en Ajustes. En el modo **Super** (predeterminado), `Super` hace de tecla ⌘ y se traduce a `Ctrl` en las aplicaciones: `Super + C` copia y `Super + V` pega.

Estos son los de fábrica. En Ajustes > Teclado > «Atajos de teclado…» se cambia la combinación de casi todos, se desactivan y se asignan los que no traen ninguna, entre ellos los que abren un elemento de menú de una aplicación por su nombre. Se guardan en `~/.config/malus-de/shortcuts.toml`; la tabla completa está en [`shortcuts.rs`](crates/common/src/shortcuts.rs).

| Acción | Modo Super | Modo Ctrl |
| :--- | :--- | :--- |
| Canopy | `Super + Espacio` | `Ctrl + Espacio` |
| Cambiar de aplicación | `Super + Tab` | `Alt + Tab` |
| Salir de la aplicación (en modo Ctrl, cerrar la ventana) | `Super + Q` | `Alt + F4` |
| Minimizar | `Super + M` o `H` | `Ctrl + Alt + M` o `H` |
| Mission Control / App Exposé | `Ctrl + ↑` / `Ctrl + ↓` | `Ctrl + Alt + ↑` / `↓` |
| Espacio anterior / siguiente | `Ctrl + ←` / `→` | `Ctrl + Alt + ←` / `→` |
| Media pantalla, maximizar, restaurar | `Super + ←`, `→`, `↑`, `↓` | igual |
| Mosaico automático | `Super + Y` | `Ctrl + Alt + Y` |
| Captura completa / área / panel | `Super + Mayús + 3` / `4` / `5` | `Ctrl + Mayús + 3` / `4` / `5` |
| Extraer texto (OCR) | `Super + Mayús + O` | `Ctrl + Alt + O` |
| Detener la grabación | `Ctrl + Super + Esc` | `Ctrl + Alt + Esc` |
| Bloquear | `Ctrl + Super + Q` | `Ctrl + Alt + L` |
| Ajustes | `Super + ,` sin ventana activa | `Ctrl + Alt + ,` |
| Llevar el foco al Dock | `Ctrl + F3` | igual |
| Ocultar o mostrar siempre el Dock | `Alt + Super + D` | igual |
| Fuente de entrada anterior / siguiente | `Ctrl + Espacio` / `Ctrl + Alt + Espacio` | `Super + Espacio` / `Mayús + Super + Espacio` |
| Emojis y símbolos | `Ctrl + Super + Espacio` | igual |
| Salida de emergencia | `Ctrl + Alt + Retroceso` | igual |

`Impr Pant` captura la pantalla; con `Mayús`, un área. Las teclas de volumen, brillo, multimedia y luz del teclado muestran un OSD.

### 3.18. Tienda (`crates/store`)

- Busca, instala, actualiza y quita apps de Flathub, de la distribución (Fedora, Debian, Ubuntu o Arch) y de otros repositorios, con calificaciones, reseñas (también se pueden escribir) y permisos ([ADR 0028](docs/decisiones/0028-tienda.md)).
- Añade orígenes de Flatpak y, en Fedora, de RPM y COPR. Las actualizaciones del sistema se instalan al reiniciar en Fedora y en el momento en las demás.
- **Pendiente:** probar en una sesión real las apps de Flatpak, los orígenes del sistema y la actualización al reiniciar. Instalar un paquete de Fedora ya está probado.

---

## 4. Hitos

M1–M25 conservan su número original. M26–M37 recogen lo que se añadió después o tenía ADR sin hito.

| Hito | Módulo | Estado | Situación |
| :--- | :--- | :---: | :--- |
| **M1** | Compositor base | ✅ | DRM/KMS, Winit, XWayland, efectos squircle y cristal. |
| **M2** | Dock | ✅ | Falta un punto para la Beta ([ADR 0014](docs/decisiones/0014-dock-beta-pendiente.md)). |
| **M3** | Menú global y del sistema | ✅ | |
| **M4** | Centro de Control | ✅ | Cuadrícula editable y subvistas. |
| **M5** | Animación Genie | ✅ | También escala, Hoyo Negro y gelatina. |
| **M6** | PollenDrop | 🟡 | LocalSend implementado y en uso para recibir de un Mac con la aplicación oficial; falta probarlo con Android, iOS y Windows, y enviando. |
| **M7** | Sesión e instalador | ✅ | Cinco formas de entrar y cuatro familias de distribuciones. |
| **M8** | Varias pantallas y teclado latam | ✅ | Quedan detalles de escalado ([ADR 0005](docs/decisiones/0005-escalado-pantallas-pendiente.md)). |
| **M9** | Portapapeles | ✅ | |
| **M10** | Captura y grabación | ✅ | |
| **M11** | Branches | ✅ | Beta desde el 2026-12-06. |
| **M12** | Ajustes | ✅ | Los paneles existen; ver M23 y [5.5](#55-ajustes-que-se-guardan-pero-no-hacen-nada). |
| **M13** | Motor gráfico en `wgpu` | ❌ | Descartado el 2026-12-23 ([ADR 0001](docs/decisiones/0001-migracion-shell-gtk4-a-wgpu-taffy.md)). |
| **M14** | Optimización DRM y Electron | ✅ | Continúa en M33. |
| **M15** | Índice reactivo de Canopy | ✅ | |
| **M16** | Teclas multimedia y OSD | ✅ | |
| **M17** | Gestos y esquinas activas | ✅ | |
| **M18** | Energía e inactividad | 🟡 | Perfiles, apagado, bloqueo, suspensión automática y tapa implementados. Pendiente la validación física en portátil. |
| **M19** | Night Shift y pantalla | 🟡 | Hay brillo por pantalla, Night Shift con horario, perfiles de color (con asistente para calibrar), giro, duplicación, VRR y HDR10 por pantalla. Falta validar los dos últimos en hardware compatible. |
| **M20** | Compartir pantalla | 🟡 | Portal ScreenCast, selector y aviso en la barra implementados. Falta validar con aplicaciones y hardware. |
| **M21** | Métodos de entrada, emojis y juegos | 🟡 | Selector ampliado y protocolos de puntero implementados. Faltan los métodos de entrada externos y pruebas en aplicaciones. |
| **M22** | Concentración y avisos | ✅ | |
| **M23** | Ajustes completos y privacidad | 🟡 | Hechos los paneles, polkit propio, huella, permisos por app, modo hermético y los avisos de cámara, micrófono y pantalla compartida. |
| **M24** | Accesibilidad | 🟡 | Hechos mezclador, lector de pantalla, reducir transparencia, zoom de pantalla, tecleado fácil, teclas lentas y teclas para el mouse; reducir movimiento es parcial y falta el teclado en pantalla dentro de la sesión. |
| **M25** | Navegador | 📋 | Sin empezar ([Anexo A](#anexo-a-plan-del-navegador-m25)). |
| **M26** | Graft y continuidad entre equipos | 🟡 | Implementado para dos equipos; falta probarlo en equipos reales y admitir un tercero ([ADR 0018](docs/decisiones/0018-graft-continuidad-entre-equipos-sin-cuenta.md), [0025](docs/decisiones/0025-continuidad-espacial-control-pantalla-ventana.md)). |
| **M27** | Teléfono Android | 🟡 | Implementado; faltan pruebas con teléfonos y los paquetes ([ADR 0019](docs/decisiones/0019-telefono-android-duplicacion-y-continuidad.md)). |
| **M28** | Contraseñas | 🟡 | Funciona la aplicación; falta todo lo del navegador ([ADR 0020](docs/decisiones/0020-app-contrasenas.md)). |
| **M29** | Terminal | 🟡 | Implementada; falta terminar la prueba en pantalla ([ADR 0023](docs/decisiones/0023-app-terminal.md)). |
| **M30** | Componentes de interfaz | 🟡 | Los usan el shell y todas las aplicaciones; falta el control deslizante del Centro de Control ([ADR 0022](docs/decisiones/0022-framework-ui-malus.md)). |
| **M31** | Panel Abrir/Guardar | 🟡 | Código hecho; falta probarlo con aplicaciones reales y pulirlo ([ADR 0016](docs/decisiones/0016-file-chooser-pendiente.md)). |
| **M32** | Seguridad | ✅ | Dos auditorías aplicadas; quedan pruebas manuales ([ADR 0024](docs/decisiones/0024-auditoria-seguridad.md)). |
| **M33** | Memoria y fluidez | ✅ | Shell unificado y fases 0–4. Las fases 5 y 6 están aplazadas (⏸️): el N5100 ya va fluido ([ADR 0026](docs/decisiones/0026-arquitectura-ligera-shell-unificado.md), [0027](docs/decisiones/0027-fluidez-equipos-modestos.md)). |
| **M34** | Nube | 📋 | Propuesta: Google Drive y OneDrive con archivos a demanda ([ADR 0017](docs/decisiones/0017-nube-servicios-externos-y-archivos-a-demanda.md)). |
| **M35** | Vista Previa | 🟡 | Hecha y probada en un entorno aislado; falta usarla en la sesión real ([ADR 0007](docs/decisiones/0007-preview-app-pendiente.md)). |
| **M36** | Tienda | 🟡 | Hecha, y probada al instalar un paquete de Fedora. Falta el resto en una sesión real, y todo en las de Debian, Ubuntu y Arch, probadas en contenedores ([ADR 0028](docs/decisiones/0028-tienda.md)). |
| **M37** | Notas | 🟡 | Fases 0–6 hechas (editor rico, tablas, adjuntos, audio, dibujo/formas/firmas, cifrado AES-256-GCM + huella, cálculos, herramientas de escritura, galería, exportar/importar/imprimir, widgets, Canopy y nota rápida); falta prueba en sesión real y la Fase 7 futura ([ADR 0029](docs/decisiones/0029-app-notas.md)). |

---

## 5. Trabajo pendiente

Esta es la lista única de lo que falta. Los ADR guardan el detalle, y el DEVLOG, lo que quedó sin probar en cada cambio. Al terminar o probar algo, se quita de aquí.

El orden es una propuesta: primero lo que impide usar el escritorio a diario, al final lo más grande.

1. **M20, compartir pantalla:** validar la presentación en videollamadas y OBS.
2. **M18**. Probar la suspensión automática y el cierre de tapa con batería, corriente y monitor externo.
3. **Probar lo ya hecho:** M26, M27, M29, M31 y M36 dependen de pruebas en equipos reales ([5.10](#510-hecho-pero-sin-probar)).
4. **M19 y M21.** Validar VRR y HDR10, probar el puntero en juegos y completar los métodos de entrada externos.
5. **M23, M24, M28 y M30:** terminar lo empezado ([5.9](#59-módulos-por-terminar)).
6. **M34 y M25:** aplicaciones y servicios nuevos. El navegador es, con diferencia, el mayor.

### 5.1. Compartir pantalla (M20)

- El [portal ScreenCast de Malus](docs/decisiones/0032-screencast-pipewire.md) publica una fuente de vídeo por PipeWire. Permite seleccionar pantalla, ventana o área. La barra indica que se comparte y permite detenerlo.
- Pendiente de validar en Firefox, Chromium y OBS en una sesión DRM. La primera versión admite una fuente y cursor oculto.
- La captura directa con herramientas Wayland como `grim` sigue pendiente.

### 5.2. Energía e inactividad (M18)

- **Inactividad.** En Ajustes → Pantalla bloqueada se elige cuándo apagar las pantallas y cuándo suspender el equipo, por separado para batería y corriente. Ambos plazos cuentan desde la última actividad. La suspensión viene en «Nunca». La demora para pedir contraseña cuenta desde el apagado de pantalla.
- **Suspensión.** Malus bloquea la sesión antes de suspender aunque la contraseña por inactividad esté en «Nunca». Las aplicaciones pueden impedir la inactividad durante un vídeo o una llamada. Se respetan las solicitudes de mantener el equipo despierto y las grabaciones y sesiones de pantalla compartida.
- **Tapa.** En un portátil sin monitor externo, logind gestiona la suspensión al cerrar la tapa. Con un monitor externo activo y corriente, Malus retira la pantalla interna hasta que se vuelve a abrir la tapa. Con batería o al perder la última pantalla externa mientras se trabaja con la tapa cerrada, solicita la suspensión.
- **Pantalla de acceso.** Se atenúa y se apaga tras diez minutos sin uso. La entrada de teclado o ratón la reactiva.
- **Batería.** Se puede activar el ahorro al desconectar el cargador o al llegar al 20 % y reducir las animaciones durante el ahorro. El [ADR 0010](docs/decisiones/0010-bateria-pendiente.md) detalla las opciones y los requisitos del hardware.

Las pruebas aisladas cubren los inhibidores de inactividad y suspensión, el bloqueo antes de suspender y la reconexión de un monitor con la sesión bloqueada. Las comprobaciones físicas pendientes figuran en [5.10](#510-hecho-pero-sin-probar).

### 5.3. Pantalla y color (M19)

El [ADR 0031](docs/decisiones/0031-vrr-y-hdr10-por-pantalla.md) detalla las pruebas de cierre y qué registrar en cada equipo.

- **VRR (Adaptive Sync).** Validar en un monitor compatible que la frecuencia sigue a una aplicación a pantalla completa y vuelve a ser fija al salir. Probar «Siempre», la vuelta atrás, la reconexión y dos monitores con distintas capacidades. El panel integrado del equipo de desarrollo no anuncia VRR.
- **HDR10.** Probar en un monitor compatible el cambio de modo, la confirmación y la vuelta a SDR. Comprobar el escritorio junto a una ventana Wayland con vídeo PQ BT.2020, el brillo y Night Shift. Probar dos pantallas con distintas capacidades y el cambio de alimentación. Queda por validar el color en capturas, efectos y duplicación. HLG y los metadatos dinámicos quedan fuera de esta primera implementación.
- **Pruebas físicas.** Comprobar el giro, la duplicación y la corrección de color con perfiles ICC y Night Shift, además de la conexión de una TV y los sensores de luz.

### 5.4. Entrada, privacidad y accesibilidad (M21, M23, M24)

- **Métodos de entrada.** Malus recibe el texto y la ubicación del cursor mediante `text-input-v3`. Quedan pendientes `input-method-v2`, `virtual-keyboard-v1` y las pruebas con IBus y Fcitx5.
- **[Emojis y símbolos](docs/decisiones/0034-selector-emojis-y-simbolos.md).** `Ctrl + Super + Espacio` abre el selector junto al cursor de texto o, si falta su ubicación, junto al puntero. Admite búsqueda en español e inglés, símbolos matemáticos, flechas, divisas y kaomojis.
- **[Juegos y escritorio remoto](docs/decisiones/0033-puntero-relativo-y-restricciones.md).** El compositor admite `pointer-constraints-v1` y `relative-pointer-v1`. `Super + Esc` libera el puntero. Falta validar la captura en juegos nativos, XWayland y clientes remotos.
- **Privacidad:** falta el aviso cuando la cámara del teléfono se use sin `v4l2loopback`: esa no pasa por `/dev/video*`.
- **Accesibilidad:** el teclado en pantalla dentro de la sesión, los otros estilos de zoom y su gesto en el trackpad, un indicador de las teclas retenidas por el tecleado fácil, y reducir movimiento en todo el sistema. Hoy este solo lo respetan los modales, Canopy, el Hoyo Negro y la gelatina. El resto, en el [ADR 0012](docs/decisiones/0012-accesibilidad-pendiente.md).

### 5.5. Ajustes que se guardan pero no hacen nada

No queda ninguna conocida sin aviso. Las que faltan llevan la etiqueta «por implementar»:

- **Escritorio y Dock:** preguntar al cerrar documentos y cerrar las ventanas al salir de una app.
- **Mission Control:** espacios separados por pantalla.
- **Usuarios y grupos:** limitar los sitios web para adultos de la cuenta de invitado.
- **Teclado:** dictado, corrección ortográfica, texto predictivo y respuestas sugeridas. Las sustituciones, las mayúsculas iniciales, las comillas y los guiones no llegan a las aplicaciones que no usan `text-input-v3`: las de X11, y las de Chromium y Electron sin `--enable-wayland-ime`.
- **Trackpad:** firmeza del clic, clic silencioso, clic fuerte y «Consultar», que piden un trackpad con sensor de presión y un diccionario. Probar los gestos en un equipo que tenga trackpad.
- **Ratón táctil:** probar los gestos y la batería con un Magic Mouse.
- **Fondo:** mostrar el fondo en todos los espacios.
- **Barra de menús:** «Mostrar cuando se haya activado» en Sonido.

En la línea de comandos, `malus-ctl pip` y `malus-ctl ocr` solo escriben un mensaje. El compositor ya atiende la orden de reconocer texto (`TriggerOcrCapture`), así que a `ocr` solo le falta enviarla.

La lista sale de buscar qué preferencias no lee ningún componente. Puede faltar alguna.

### 5.6. Ventanas y espacios

- **Esquinas:** arrastrar a una esquina ocupa un cuarto de pantalla sin mantener `Opción`.
- **Snap Assist:** tras acoplar una ventana, ofrecer las demás para rellenar el hueco.
- **Divisor común:** redimensionar a la vez dos ventanas acopladas.
- **Grupos:** recuperar juntas las ventanas acopladas desde el Dock y el conmutador.
- **Espacios independientes por pantalla** y pantalla completa como espacio propio.
- **Imagen dentro de imagen** para cualquier ventana: siempre visible, en todos los espacios e imantada a las esquinas.
- **Mosaico:** dejar flotando una sola ventana sin salir del modo.
- **Atajos:** abrir Snap Layouts e ir a un espacio por su número.

### 5.7. Canopy, Dock y escritorio

- **Canopy:** buscar dentro de los documentos y ejecutar comandos con `>`.
- **Dock:** ocultarse solo si una ventana lo tapa, y pasar a la pantalla en la que se insiste con el cursor.
- **Widgets que faltan:** Bolsa y Casa, que necesitan un proveedor, y Recordatorios, Contactos y Atajos, que necesitan su aplicación. También, los calendarios de Cuentas de Internet: ya se agregan, pero el calendario de la barra y sus widgets no los leen.
- **Temas:** hojas de estilo propias en `~/.config/malus-de/themes/` con recarga en vivo. Las rutas están definidas, pero nadie las lee.
- **Fondo de vídeo** con transición según la hora del día.
- **Complementos** de terceros para la barra, el Dock y los widgets.

### 5.8. Captura y continuidad

- **Captura:** ponerle un fondo a la ventana para publicarla. `Super + Mayús + 4` y `Mayús + Impr Pant` siguen con el selector de área antiguo.
- **Graft:** clave de grupo para tres o más equipos.
- **Teléfono:** SMS, pausar la música al recibir una llamada, y paquetes de `scrcpy` y `v4l2loopback`.

### 5.9. Módulos por terminar

| Módulo | Qué falta | Detalle |
| :--- | :--- | :--- |
| **Contraseñas (M28)** | Extensión para Firefox y Chromium, importar y exportar CSV y `.kdbx`, iconos de sitios, ventana de configuración, menú en la barra y llaves de acceso. | [ADR 0020](docs/decisiones/0020-app-contrasenas.md) |
| **Componentes de interfaz (M30)** | El control deslizante del Centro de Control, como variante del común. Los botones y el reloj de la barra se quedan en cápsula (decidido el 2026-12-27). | [ADR 0022](docs/decisiones/0022-framework-ui-malus.md) |
| **Panel Abrir/Guardar (M31)** | Aplicaciones X11 (`x11:<xid>`), casillas y desplegables del portal (`choices`), animación de cierre y un fallo: los cambios de la carpeta no siempre se ven al momento. | [ADR 0016](docs/decisiones/0016-file-chooser-pendiente.md) |
| **Dock (M2)** | Porcentaje de descarga de Brave y Chromium. | [ADR 0013](docs/decisiones/0013-dock-progreso-descargas-chromium-pendiente.md), [0014](docs/decisiones/0014-dock-beta-pendiente.md) |
| **Escalado (M8)** | Apps X11 y clientes sin escala fraccionaria, y desvíos de ±1 px. | [ADR 0005](docs/decisiones/0005-escalado-pantallas-pendiente.md) |
| **Batería (M18)** | Validar la activación por red y el cambio temporal a SDR en batería con una pantalla HDR10 (M19). | [ADR 0010](docs/decisiones/0010-bateria-pendiente.md) |
| **Branches (M11)** | Resaltar el código en Quick Look y buscar en el índice de Canopy. | [ADR 0006](docs/decisiones/0006-branches-pendiente.md) |
| **Seguridad (M32)** | Aislar `ffplay`, la extracción de archivos y el fondo, y quitar al greeter los grupos `video` e `input`. | [ADR 0024](docs/decisiones/0024-auditoria-seguridad.md) |
| **Portal** | `Background`, para que las apps Flatpak puedan abrirse al iniciar sesión. | [DEVLOG](docs/DEVLOG.md) |

### 5.10. Hecho, pero sin probar

Está implementado y con pruebas automáticas o capturas, pero no consta que se haya usado de verdad.

**Hace falta otro equipo, un teléfono o un servidor**

- [ ] **PollenDrop:** con las aplicaciones oficiales de LocalSend en Android, iOS y Windows, en los dos sentidos; enviar a un Mac, y «Sólo contactos». Recibir de un Mac ya está probado.
- [ ] **Graft:** emparejar dos equipos, y compartir control, pantalla y ventanas.
- [ ] **Teléfono Android:** pantalla, audio, teclado, cámara y KDE Connect, por USB y por Wi-Fi.
- [ ] **Compartir:** activar cada servicio y entrar desde otro equipo.
- [ ] **Servidor de cuentas de red:** conectar a un Active Directory o FreeIPA y entrar con una de sus cuentas.
- [ ] **VPN:** conectar a servidores IKEv2, L2TP y Cisco IPSec.

**Hace falta otra distribución u otro hardware**

- [ ] **Tienda:** en sesiones reales de Debian, Ubuntu y Arch.
- [ ] **NixOS:** en un equipo físico, con Wi-Fi, Bluetooth y sonido.
- [ ] **Usuarios y grupos:** el inicio de sesión automático con GDM y la foto con una cámara.
- [ ] **N5100:** cristal guardado, captura, Canopy y cursor por hardware. En general ya va fluido; falta medirlos.
- [ ] **Varias pantallas:** apagar y encender una, y el cursor por hardware con dos.
- [ ] **Web:** los destacados, en Safari.

**Se puede probar en la sesión de siempre**

- [ ] **PollenDrop a demanda:** que no esté en marcha al entrar, que arranque al abrir su panel y que se cierre a los 5 minutos con la visibilidad en «Nadie».
- [ ] **Vista Previa:** menú global, cristal, arrastrar miniaturas, imprimir y escanear.
- [ ] **Tienda:** Flatpak, los orígenes del sistema, la actualización al reiniciar y los menús.
- [ ] **Panel Abrir/Guardar:** abrir, guardar y cancelar en Brave, en una app Electron y en una Qt.
- [ ] **Dock:** la animación de las pilas con el Dock a los lados.
- [ ] **Widgets:** uso normal, con dos pantallas.
- [ ] **Terminal:** cristal, pestañas, menú global y atajos.
- [ ] **Organizador visual:** uso normal, con varias aplicaciones.
- [ ] **Cámara y micrófono en uso:** una videollamada con una cámara real, en un navegador y en una app de Flatpak.
- [ ] **Portátil.** Verificar la suspensión por inactividad con batería y corriente. Cerrar la tapa con y sin monitor externo. Comprobar que con corriente se conserva el monitor externo, que al abrir la tapa vuelve el panel y que quitar el cargador o el monitor con la tapa cerrada suspende el equipo.
- [ ] **Pantalla de acceso.** Comprobar el apagado y la reactivación por teclado y ratón en el equipo físico.
- [ ] **Bloqueo al suspender:** suspender desde el menú, con las pantallas encendidas y con ellas apagadas por inactividad. Al despertar no se ve el escritorio ni un instante, y se puede desbloquear.
- [ ] **Inactividad:** que un vídeo o una llamada eviten el apagado, y que las ventanas sigan en su sitio al despertar.
- [ ] **Wallet:** desbloquear con la contraseña de la cuenta, ver las tarjetas de un navegador real y agregar una propia.
- [ ] **Usuarios y grupos:** crear una cuenta y entrar en ella, entrar como invitado con SELinux activo y comprobar que al salir no queda nada, el inicio automático con greetd, y cambiar la contraseña y la imagen propias.
- [ ] **Cuentas de Internet:** instalar GNOME Online Accounts desde el panel, agregar una cuenta real de Google, Microsoft 365 e iCloud, verla en Geary o Calendario de GNOME, y abrir OneDrive o Nextcloud en Branches.
- [ ] **Portapapeles:** soltar una imagen y un archivo en ZapFast y en Branches.
- [ ] **Bandeja de paso:** soltar y sacar en un navegador y en un cliente de correo, enviar varios archivos con PollenDrop, usarla con dos pantallas y ver que se vacía al cambiar de día.
- [ ] **Modales:** en apps GTK 3, Qt, Electron y X11, y con «Reducir movimiento».
- [ ] **Menú global:** en GIMP y en otras apps GTK y Qt.
- [ ] **Permisos:** abrir un `.desktop` descargado.
- [ ] **Privacidad y seguridad:** quitar y dar permisos a una app Flatpak de uso diario, desactivar la cámara, negar el micrófono en una videollamada, activar los accesorios y conectar una memoria USB con la sesión abierta y bloqueada, crear la clave de recuperación, y cerrar la sesión por inactividad.
- [ ] **Tiempo en pantalla:** llegar a un límite con el aviso previo, tapar una app con la barra de título de Malus, una de X11 y una a pantalla completa, con una y dos pantallas; bloquear un sitio y probarlo en Firefox y en un navegador basado en Chromium; ver el cambio de día, e intentar instalar una app y enviar un archivo con las restricciones puestas.
- [ ] **Huella, con un lector de verdad:** registrar un dedo, desbloquear la sesión, volver de una suspensión, abrir Contraseñas y Wallet, y autorizar la instalación de una app.
- [ ] **Bloqueo:** la espera tras varios intentos fallidos y el acceso con varios usuarios.
- [ ] **Notificaciones:** pulsar un aviso en la pantalla bloqueada y que se abra al entrar, y que uno encienda la pantalla en reposo.
- [ ] **Pantalla bloqueada:** las tarjetas con un reproductor y una descarga reales; entrar con «Nombre y contraseña»; el lector de pantalla antes de entrar, y el zoom con dos pantallas y en un equipo modesto.
- [ ] **Almacenamiento:** desinstalar una aplicación.
- [ ] **Aspecto:** repasar el cristal de menús, Canopy, captura, Quick Look, notificaciones y barras laterales, en claro y en oscuro.

---

## Anexo A. Plan del navegador (M25)

Plan original, sin empezar. Antes de hacerlo hay que revisar las versiones que cita y convertirlo en un ADR.

* **Objetivo:** Incorporar un navegador web nativo para Malus DE (`malus-de-browser`) con interfaz 100% diseñada en **Rust + GTK4 / Libadwaita** inspirada en **macOS Safari Tahoe**, renderizado web moderno con soporte nativo para **`corner-shape: squircle`**, bloqueo integrado de anuncios y rastreadores de nivel Brave, soporte multimedia **H.264/AAC** y reproducción **DRM Widevine L3** bajo demanda en Linux, sin mantener un fork de código de Chromium ni WebKit.
* **Arquitectura y Stack Técnico:**
  - **Interfaz y Shell:** Rust (Edición 2021), `gtk4-rs`, `libadwaita-rs`, Cairo (squircles $n=4.2$) y `malus-de-common` (tema claro/oscuro, color de acento, Liquid Glass, IPC y D-Bus).
  - **Motor Web:** **CEF (*Chromium Embedded Framework*) en modo OSR (*Off-Screen Rendering*)** mediante bindings Rust (`cef` / `cef-dll-sys`), usando un build de Chromium 139+ compilado con `proprietary_codecs=true`, `ffmpeg_branding="Chrome"` y `enable_widevine=true` (empaquetado en `/usr/local/lib/malus-de-browser/` sin modificar código upstream).
  - **Bloqueo de Anuncios y Rastreadores:** Crate oficial **`adblock`** (motor Rust de Brave Shields) ejecutándose en el proceso principal de Rust sobre el `RequestHandler` de CEF + inyección de reglas cosméticas CSS.
  - **Persistencia Local:** SQLite (`rusqlite`) en `~/.local/share/malus-de/browser.sqlite` para historial, marcadores, grupos de pestañas, lista de lectura, sesiones y preferencias por sitio.
* **Diseño UI e Integración con Malus DE:**
  - **Chrome estilo Safari Tahoe:** barra superior compacta con controles semáforo, navegación `[ < ] [ > ]`, botón de barra lateral, pestañas squircle (modo compacto o tradicional), barra de direcciones unificada con indicador de Escudos (`adblock-rust`), estado de carga, lector y botón de descargas.
  - **Barra Lateral Liquid Glass:** panel lateral translúcido con blur GPU del compositor de Malus DE para pestañas verticales / grupos de pestañas, marcadores, lista de lectura e historial.
  - **Página de Inicio Nativa:** favoritos en tarjetas squircle, sitios frecuentes, resumen de rastreadores bloqueados y fondo personalizable.
  - **Controles 100% Nativos:** menús contextuales en popovers squircle GTK4 (`CefContextMenuHandler`), diálogos modales Liquid Glass (`alert`/`confirm`/`prompt`, permisos de cámara/micrófono/ubicación/notificaciones) y selector de archivos nativo integrado con el escritorio.
  - **Integración Directa con el Shell:**
    - **Dock (`malus-de-dock`):** reporte directo del progreso de descargas desde `CefDownloadHandler::on_download_updated` vía D-Bus/IPC (evitando la limitación de Chromium/Brave documentada en el ADR 0013), globos de notificaciones push y acciones contextuales (*Nueva ventana*, *Nueva ventana privada*).
    - **Barra Superior (`malus-de-top-bar`):** menú global D-Bus (`com.canonical.dbusmenu`) con *Archivo, Edición, Visualización, Historial, Marcadores, Desarrollo, Ventana*.
    - **Notificaciones (`malus-de-notifications`):** puente de *Web Notifications* a burbujas Liquid Glass con activación directa de la pestaña origen al hacer clic.
    - **Audio:** integración nativa con PipeWire y el mezclador de volumen por aplicación de Malus DE.
* **Hoja de Ruta — Fases y Pasos de Implementación:**
  - **Fase 1: Pipeline de Build de CEF (H.264/AAC + Widevine) y Andamiaje del Crate**
    1. Crear script y flujo CI reproducible (`scripts/build-cef-linux.sh` / GitHub Actions) para generar el artefacto binario CEF Linux x86_64 (Chromium 139+) con `proprietary_codecs=true`, `ffmpeg_branding="Chrome"` y `enable_widevine=true`, e instalarlo en `/usr/local/lib/malus-de-browser/`.
    2. Añadir el crate `crates/browser` (`malus-de-browser`) al Cargo Workspace de Malus DE con dependencias `gtk4`, `libadwaita`, `malus-de-common`, `rusqlite`, `adblock` y bindings de CEF.
    3. Implementar el arranque multiproceso limpio de CEF (`--type=renderer|gpu|utility` o ejecutable helper `malus-de-browser-helper`) y la integración del bucle de eventos de CEF con el `MainContext` de GLib/GTK4.
  - **Fase 2: Widget `CefOsrView` en GTK4/Wayland (GPU + Puente de Entrada)**
    1. Implementar el widget reutilizable `CefOsrView` que recibe frames OSR (`CefRenderHandler::on_paint` / `on_accelerated_paint`) y los renderiza en `gtk4::GLArea` mediante textura GPU compartida (DMA-BUF / OpenGL) con respaldo BGRA.
    2. Sincronizar tamaño lógico, factor de escala HiDPI/4K (`device_scale_factor`) y redimensionado sin artefactos bajo Wayland y `wp_fractional_scale_v1`.
    3. Construir el puente completo de entrada GTK4 → CEF: movimiento/clic de ratón, scroll suave de alta resolución, teclado XKB `latam` (incluyendo teclas muertas, `ñ` y tildes), cursores dinámicos (`on_cursor_change`), foco, portapapeles y arrastrar/soltar.
    4. Validar renderizado nativo de **`corner-shape: squircle`** en páginas web y fluidez a 60/120 Hz.
  - **Fase 3: Interfaz Safari Tahoe, Pestañas y Persistencia**
    1. Construir la ventana principal GTK4/Libadwaita con barra compacta Tahoe, pestañas squircle (reordenables, fijables, con indicador de audio/silencio) y barra de direcciones unificada con autocompletado.
    2. Añadir navegación privada aislada (`CefRequestContext` en memoria sin persistencia de cookies, caché ni historial).
    3. Implementar la barra lateral translúcida Liquid Glass (grupos de pestañas, marcadores, historial y lista de lectura) y la página de inicio nativa.
    4. Persistir historial, marcadores, grupos de pestañas y restauración de sesión en SQLite (`browser.sqlite`) y sincronizar en vivo tema claro/oscuro (`prefers-color-scheme`), color de acento y reducir transparencia desde `malus-de-common`.
  - **Fase 4: Escudos de Privacidad y Bloqueador (`adblock-rust`)**
    1. Integrar el motor `adblock` en `CefRequestHandler::on_before_resource_load` para bloquear rastreadores y anuncios antes de realizar la petición de red.
    2. Inyectar filtros cosméticos CSS por dominio para ocultar contenedores vacíos de anuncios y banners molestos.
    3. Añadir gestor de actualización y caché local de listas de filtros (EasyList, EasyPrivacy, Fanboy Annoyances, Peter Lowe) en `~/.local/share/malus-de-browser/filters/`.
    4. Diseñar el popover de **Escudos** estilo Tahoe en la barra de direcciones con contador en vivo por sitio, conmutador de protección por dominio y bloqueo de *cookies* de terceros.
  - **Fase 5: Multimedia (H.264/AAC), Aceleración de Vídeo y Widevine DRM L3**
    1. Validar reproducción nativa de vídeo/audio MP4, H.264, AAC, WebM, AV1 y aceleración por hardware VA-API en Wayland/Linux.
    2. Implementar en Ajustes del navegador la opción *"Habilitar contenido protegido (Widevine DRM)"* con descarga bajo demanda del `WidevineCdm` oficial de Google Chrome (`libwidevinecdm.so` + `manifest.json` de versión compatible) en `~/.local/share/malus-de-browser/WidevineCdm/` sin redistribuir binarios propietarios en el repositorio.
    3. Configurar `User-Agent` estándar de Chrome Linux y verificar reproducción en plataformas DRM L3 (Spotify Web, Netflix 720p/L3, Prime Video).
  - **Fase 6: Menús Nativos, Diálogos e Integración Total con el Shell de Malus DE**
    1. Reemplazar el menú contextual de Chromium mediante `CefContextMenuHandler` mostrando popovers squircle de GTK4/Malus DE (*Abrir en nueva pestaña, Copiar enlace, Guardar imagen, Inspeccionar, etc.*).
    2. Implementar diálogos nativos Liquid Glass (`alert`, `confirm`, `prompt`, autenticación HTTP, permisos de cámara/micrófono/ubicación/notificaciones) y selector de archivos nativo.
    3. Construir el gestor de descargas con popover estilo Safari y emitir progreso y finalización directamente a `malus-de-dock` vía D-Bus/IPC.
    4. Exportar el menú global D-Bus (`com.canonical.dbusmenu`) hacia `malus-de-top-bar` y conectar *Web Notifications* con `malus-de-notifications` (enfocando la pestaña exacta al hacer clic).
  - **Fase 7: Herramientas de Usuario, DevTools y Empaquetado**
    1. Integrar DevTools de Chromium (acoplables o en ventana independiente), búsqueda en página (`Cmd+F`), zoom persistente por sitio, modo lectura (*Reader Mode*), impresión/exportar a PDF, atajos macOS (`Cmd+T`, `Cmd+W`, `Cmd+L`, `Cmd+Shift+T`, `Cmd+R`, `Cmd+[`/`]`) y guardado seguro de contraseñas vía `libsecret`.
    2. Integrar `malus-de-browser` en `scripts/install-session.sh`, crear `malus-de-browser.desktop`, registrar manejadores `http`/`https` opcionales y añadir pruebas unitarias del motor de filtrado, historial/marcadores SQLite y mapeo de entrada/atajos.
