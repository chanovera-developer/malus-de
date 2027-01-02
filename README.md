# Malus DE

Malus DE es una reimplementación libre del entorno de escritorio de macOS para Linux, construida sobre Wayland y Rust. La idea es ofrecer una experiencia visual y operativa cercana a macOS, pero con un stack abierto, modular y controlado por el usuario.

![Escritorio de Malus DE](./assets/screenshots/escritorio.webp)

> Estado: prototipo funcional en desarrollo activo. No está pensado como alpha pública ni como reemplazo estable del escritorio del usuario en producción. La sesión Wayland propia, el compositor DRM/KMS y varios componentes shell ya están implementados, pero la validación en hardware, casos de uso reales y el proceso de instalación siguen en evolución.
>
> Para el detalle completo del producto y la arquitectura, consulta [PRD.md](./PRD.md).

## Instalación en una sola línea

Instala dependencias, compila en perfil Release y registra la sesión **Malus DE** automáticamente en **Fedora, Arch Linux, Debian, Ubuntu y derivadas** (incluyendo ediciones Minimal sin gestor de inicio gráfico):

```bash
curl -fsSL https://malus-de.site/install | bash
```

*(Redirige directamente a [`automate-install.sh`](./automate-install.sh) en este repositorio.)*

Al finalizar, cierra sesión y selecciona **Malus DE** en tu gestor de arranque (`GDM`, `SDDM`, `LightDM`, `greetd`, etc.) o ejecuta `/usr/local/bin/malus-session` desde una TTY.

<details>
<summary>Opciones del instalador (gestor de login, autoinicio TTY, rama personalizada)</summary>

```bash
# Instalar también un gestor de inicio gráfico (gdm | sddm | lightdm | greetd)
curl -fsSL https://malus-de.site/install | bash -s -- --dm sddm

# Configurar autoinicio directo en TTY1 (sin gestor de login)
curl -fsSL https://malus-de.site/install | bash -s -- --tty-autostart

# Usar otra carpeta de compilación o rama de Git
curl -fsSL https://malus-de.site/install | bash -s -- --dir ~/src/malus-de --branch main

# Modo desarrollo: instala además clippy y rustfmt
curl -fsSL https://malus-de.site/install | bash -s -- --dev

# Sin pantalla de arranque gráfica (Plymouth); por defecto se activa con un gestor de login gráfico
curl -fsSL https://malus-de.site/install | bash -s -- --no-plymouth
```

La pantalla de arranque también se puede activar por separado con `sudo scripts/install-plymouth.sh`.

</details>

### NixOS (experimental)

En NixOS no se usa el instalador: Malus se declara en la configuración del sistema con el módulo de este repositorio. La guía está en [docs/NIXOS.md](./docs/NIXOS.md). Solo se ha probado en una máquina virtual con NixOS 26.11, todavía no en un equipo real.

## Galería y demostraciones

### Explorador de archivos (Branches)

![Explorador de archivos Branches](./assets/screenshots/Branches.webp)

### Aspecto y personalización en tiempo real

![Panel Aspecto en Ajustes del sistema](./assets/screenshots/aspecto.webp)

### Efectos GPU y funciones en acción

| Modo claro / oscuro | Efecto Genie |
| :---: | :---: |
| ![Transición entre modo claro y modo oscuro](./assets/screenshots/dark-mode.webp) | ![Animación GPU Genie al minimizar y restaurar](./assets/screenshots/Genie.webp) |
| **Transición GPU** fluida entre tema claro y oscuro. | **Animación Genie** al minimizar y restaurar ventanas hacia el Dock. |

| Efecto Black Hole | Canopy (buscador rápido) |
| :---: | :---: |
| ![Efecto GPU Black Hole al cerrar ventanas](./assets/screenshots/Black-hole.webp) | ![Canopy buscador universal y lanzador rápido](./assets/screenshots/Canopy.webp) |
| **Black Hole** al cerrar ventanas con colapso por shader GPU. | **Canopy**, lanzador y buscador universal de apps, archivos, carpetas y portapapeles. |

## Qué incluye

- Compositor Wayland nativo con Smithay, auto-tiling inteligente multi-monitor y menú flotante **Snap Layouts** estilo globo Liquid Glass al pasar el cursor sobre el botón de maximizar.
- Decoraciones de ventanas estilo macOS, barra superior de `24 px`, dock flotante con carpetas/pilas (*Stacks*) y switcher de apps.
- Espacios virtuales, exposé/mission control y soporte multi-monitor.
- Efectos visuales GPU: esquinas squircle, sombra procedural, desenfoque Dual-Kawase, ventanas de gelatina opcionales, animación de apertura de ventanas y menús/globos (con soporte para *Reducir movimiento*) y animaciones sincronizadas en un solo pase.
- **Widgets** en el Centro de Notificaciones y sobre el escritorio: 28 (clima, calendario, relojes, batería, rendimiento, notas, fotos, «Ahora suena»…), con galería, varios tamaños y atenuado mientras se usa una app.
- **Centro de Control y barra de menús editables**, con una galería de controles que se añaden con un clic o arrastrando.
- **Bandeja de paso:** agita lo que arrastras y sale un estante donde dejar archivos, imágenes, enlaces y textos, para comprimirlos, convertirlos o soltarlos juntos en otro sitio. También es un widget.
- Canopy (buscador rápido), portapapeles, captura/grabación arrastrable con OCR (`Super + Shift + O`), fondo de escritorio y configuración nativa bilingüe (`es`/`en`).
- Explorador de archivos nativo (**Branches**) con 4 vistas (Iconos, Lista, Columnas y Galería), pestañas, Split View, Quick Look Liquid Glass con **Texto en vivo (Live Text)** y servicios de sesión propios.
- Aplicaciones propias: **Vista Previa** (PDF, imágenes, documentos y modelos 3D), **Terminal**, **Contraseñas**, **Notas** (editor rico, tablas, adjuntos, dibujo, cifrado con huella, cálculos, galería y nota rápida), **Reloj** (reloj mundial con terminador solar, alarmas, cronómetro, temporizadores y Pomodoro), **Contactos** (cuentas en línea GOA/CardDAV, vista póster Liquid Glass, listas inteligentes, duplicados, vCard y plantilla configurable) y **Tienda** (Flathub y los paquetes de la distribución).
- Continuidad: **PollenDrop** para enviar archivos a cualquier dispositivo con LocalSend, **Graft** entre equipos con Malus DE y duplicación de teléfonos Android.
- Los nombres de las carpetas personales XDG estándar siguen el idioma de la interfaz y se actualizan en el siguiente inicio de sesión tras cambiarlo desde **Ajustes → General → Idioma y región**; se conservan las ubicaciones personalizadas y las carpetas existentes si hay conflictos de nombre.

### Entrada y juegos

- `Ctrl + Super + Espacio` abre el [selector de emojis y símbolos](./docs/decisiones/0034-selector-emojis-y-simbolos.md) junto al cursor de texto o, si la aplicación no indica su posición, junto al puntero. Prueba a buscar «raíz», «flecha derecha» o «kaomoji abrazo».
- `Super + Esc` [libera el puntero](./docs/decisiones/0033-puntero-relativo-y-restricciones.md) cuando un juego o un cliente de escritorio remoto lo bloquea o limita su movimiento.

### Energía en portátiles

- En **Ajustes → Pantalla bloqueada** puedes elegir cuándo apagar la pantalla y cuándo suspender el equipo, con tiempos distintos para batería y corriente. Ambos plazos cuentan desde la última actividad. La suspensión automática viene en «Nunca».
- En **Ajustes → Batería** puedes activar el ahorro al desconectar el cargador o cuando la carga baje al 20 %, reducir las animaciones durante el ahorro, consultar el historial de 10 días y el consumo estimado por aplicación, configurar avisos al 20 % y 5 %, fijar un límite de carga (80–100 %) o recarga optimizada mediante UPower, y usar SDR temporalmente con batería en pantallas HDR10. En paneles compatibles, la atenuación opcional baja el brillo físico un 10 % al desconectar el cargador y lo recupera al volver a conectarlo si no lo cambiaste a mano.
- Al cerrar la tapa, el equipo se suspende y la sesión queda bloqueada. Si hay un monitor externo activo y el portátil está conectado a la corriente, solo se apaga la pantalla integrada. Al abrir la tapa, vuelve a activarse.

## Estado actual

Malus DE está en desarrollo y se prueba en distintos equipos. En un equipo con **Intel Celeron N5100** sin pantalla integrada se comprobó la salida de vídeo a un monitor externo. En el portátil de pruebas con **Asahi Linux**, la salida de vídeo externa aún no está disponible.

Quedan pendientes las siguientes comprobaciones.

- Validar el inicio de sesión y la recuperación en distintas máquinas.
- Probar el cierre de tapa en un portátil con pantalla integrada y salida de vídeo externa compatible.
- Verificar la instalación empaquetada y el proceso de reversión.
- Completar las pruebas automatizadas y las herramientas de diagnóstico para el usuario final.

La lista de funciones implementadas es útil para entender el alcance técnico, pero no garantiza que todo funcione igual en todas las distribuciones, GPUs o configuraciones.

## Estado de progreso del proyecto

El proyecto sigue una hoja de ruta incremental por hitos. La base del escritorio y la experiencia Shell ya están operativas; algunas áreas clave siguen en evolución y refinamiento.

| Hito | Módulo | Estado | Nota |
| :--- | :--- | :---: | :--- |
| M1 | Compositor base | ✅ | Smithay, DRM/KMS, XWayland, auto-tiling multi-monitor, **Snap Layouts** en globo Liquid Glass con cola curva sobre el botón de maximizar, animación GPU de apertura de apps (`AppOpen`) y de entrada/salida para menús y todos los globos de ventana, animación en un solo pase para pilas del Dock, posicionamiento adyacente de ventanas secundarias, popups/modales squircle y efecto Black Hole restringido a cierres reales. |
| M2 | Dock flotante | ✅ | Estilo Tahoe: lupa estable, **carpetas/pilas (*Stacks*)** con vistas Automático/Abanico/Cuadrícula/Lista, árbol de directorios interactivo, submenú `Opciones ›` difuminado y animación simétrica GPU, iconos vivos (Terminal y Reloj con segundero escalonado con rebote) e iconos nativos adaptables a *Estilo de íconos y widgets* (Branches, Ajustes, Contraseñas, Terminal y Contactos), tooltips con cola curva, menús contextuales squircle, apps recientes, globos push y progreso de descargas (pendientes para Beta en [ADR 0013](./docs/decisiones/0013-dock-progreso-descargas-chromium-pendiente.md) y [ADR 0014](./docs/decisiones/0014-dock-beta-pendiente.md)). |
| M3 | Menú global y Apple | ✅ | Barra de `24 px`, icono principal rediseñado adaptativo al fondo de barra, menús contextuales y submenús confinados al escritorio y diálogos de energía/cierre de sesión estilo Tahoe. |
| M4 | Centro de control | ✅ | D-Bus, menús de bandeja Tahoe (Wi-Fi, Bluetooth, Sonido con mezclador por app) y cuadrícula editable con galería de controles, que pueden estar a la vez en la barra. |
| M5 | Animación Genie | ✅ | Animaciones Genie/escala, minimizado al ícono de app, efecto Black Hole al cerrar ventanas y quitar widgets, y ventanas de gelatina opcionales. |
| M6 | Integración móvil / Link | 🟡 | **PollenDrop** con protocolo nativo **LocalSend v2.1** (UDP Multicast + HTTPS/HTTP dual en Rust sobre Wi-Fi/LAN sin cortar el Wi-Fi) y compatibilidad opcional Apple AirDrop (AWDL/`owly`), integrado en Branches y Centro de Control. Recibe de un Mac con la app oficial de LocalSend; falta probar Android, iOS y Windows. |
| M7 | Sesión GDM nativa | ✅ | Launcher, aislamiento, instalación en release y arranque optimizado sin bloqueos. |
| M8 | Multi-monitor 4K y teclado | ✅ | Soporte dual 4K, hotplug sin desconexión, brillo por pantalla vía LUT gamma CRTC y XKB latam. |
| M9 | Portapapeles | ✅ | Historial persistente con búsqueda y fijados. |
| M10 | Captura y grabación | ✅ | Barra interactiva arrastrable (`Super + Shift + 5`), captura completa/área/ventana aislada RGBA transparente (`Espacio`), grabación MP4 H.264/Lossless, OCR de región (`Super + Shift + O`) y Quick Look Liquid Glass unificado con Texto en vivo (Live Text). |
| M11 | Explorador de archivos | ✅ | **Branches `v0.2.0-beta.1` (Beta)**: 4 vistas (Iconos, Lista con árbol desplegable, Columnas redimensionables y Galería), barra lateral translúcida con secciones colapsables, **terminal incrustada 100 % Rust** con seguimiento silencioso de carpeta, vista integrada **PollenDrop**, Opciones de visualización y Personalizar barra, Carpetas Inteligentes guardables, *Todas las etiquetas…*, *spring-loaded folders*, acciones rápidas (Crear PDF / Convertir imagen), operaciones asíncronas con conflictos y `Deshacer`/`Rehacer`, Papelera, `Obtener Información`, red `SMB`/`SFTP`/`NFS`, D-Bus `FileManager1` y Quick Look con Texto en vivo ([ADR 0015](./docs/decisiones/0015-branches-beta-pendiente.md) completado). |
| M12 | Ajustes del sistema | ✅ | App nativa bilingüe (`es`/`en`) con carga diferida y modales squircle; paneles de Apariencia, Pantallas, Fondo, Escritorio y Dock, Barra de menús, Sonido, Notificaciones, Canopy, Red, Wi-Fi, Bluetooth, VPN, Batería, Accesibilidad, Trackpad, Mouse, Teclado, Usuarios/Biometría, Impresoras, Privacidad y General. |
| M13 | Motor gráfico nativo | ❌ | Prototipo en `wgpu` descartado; el shell sigue en GTK4 ([ADR 0001](./docs/decisiones/0001-migracion-shell-gtk4-a-wgpu-taffy.md)). |
| M14 | Optimización DRM | ✅ | Idle sleep, caché de fondos/miniaturas y ajustes de rendimiento ya aplicados. |
| M15 | Canopy reactivo | ✅ | Monitoreo reactivo nativo con `inotify` + `eventfd` en segundo plano para directorios `.desktop` (incluyendo Flatpak y carpetas creadas después del arranque), búsqueda de archivos en hilos aparte y apertura de Canopy sin I/O síncrono. Asistente opcional con el servicio que elija cada uno. |
| M16 | Hotkeys (`XF86*`) y OSD | ✅ | Teclas de volumen, micrófono, brillo, luz de teclado, controles MPRIS2 y OSD flotante Liquid Glass squircle de 16 segmentos. |
| M17 | Gestos, Trackpad y Hot Corners | ✅ | Gestos `GestureSwipe*`, `GesturePinch*` y `GestureHold*`, ajustes `libinput` en vivo (scroll natural, velocidad/aceleración, clic secundario y *Disable While Typing*), *shake cursor* animado, eventos táctiles `wl_touch` y Hot Corners completos (Mission Control, escritorio, bloqueo y Centro de Control). |
| M18 | Energía, Batería e Inactividad | 🟡 | [Ahorro de batería, historial de 10 días, consumo estimado por app, recarga optimizada/límite manual, avisos, apagado de pantalla, bloqueo, suspensión automática y cierre de tapa](#energía-en-portátiles) ([ADR 0010](./docs/decisiones/0010-bateria-pendiente.md)). Pasaron las pruebas en un escritorio virtual; falta validar despertar por red, transición HDR10→SDR en batería y tapa cerrada con monitor externo. |
| M19 | Night Shift y pantalla | 🟡 | Brillo real, Night Shift con horario, perfiles de color ICC, giro y duplicación de pantallas, y panel Pantallas estilo Apple con «Igualar a ojo» para cuadrar dos monitores. VRR y HDR10 por pantalla en DRM, pendientes de validación física. |
| M20 | ScreenCast PipeWire | 🟡 | [Pantalla, ventana o área](docs/decisiones/0032-screencast-pipewire.md) con parada desde la barra. Pendiente de validar en navegadores y OBS. |
| M21 | Métodos de entrada, emojis y juegos | 🟡 | Selector de emojis y símbolos, puntero relativo y confinamiento. Pendiente de integrar IBus y Fcitx5 y probar juegos. |
| M22 | Concentración (DND) y Avisos | ✅ | Enfoque con perfiles propios: personas, apps y llamadas permitidas, activación por hora, Wi-Fi, app o pantalla completa, filtros (apariencia, energía, Dock y pantalla bloqueada) y No molestar compartido con el teléfono; `malus-de-notifications` con reglas por app (escritorio, centro y pantalla bloqueada), agrupación por app y conversación (pilas `+N más`), resúmenes locales opcionales, botones de acción, miniaturas `image-data`/`image-path`, `expire_timeout`, privacidad `WhenUnlocked` y Centro de Notificaciones desplegable al pulsar el reloj o esquina activa, con **widgets** también en el escritorio. |
| M23 | Ajustes completos y Polkit | 🟡 | Paneles de Red, Wi-Fi, Bluetooth, VPN, Batería, Sonido, Notificaciones, Trackpad/Mouse y Usuarios/Biometría operativos, Privacidad y seguridad con permisos por app, accesorios USB y modo hermético, Pantalla bloqueada con actividades en vivo y ventana de inicio de sesión configurable, Tiempo en pantalla con límites, horario y filtro de sitios, agente Polkit nativo y avisos de cámara (incluida la del teléfono por PipeWire), micrófono y pantalla compartida en uso; pendientes ajustes menores «por implementar» y validaciones físicas. |
| M24 | Accesibilidad y Mezclador | 🟡 | Mezclador PipeWire por app (enrutamiento, balance L/R y sonidos), panel de Accesibilidad, reducir transparencia, reducir movimiento en todo el sistema (compositor, shell y aplicaciones GTK), zoom (pantalla completa, pantalla dividida, imagen dentro de otra y gesto de trackpad), tecleado fácil con indicador HUD de modificadores, teclas lentas, teclas para el mouse y soporte Orca/`spd-say`; falta el teclado en pantalla dentro de la sesión. |
| M25 | Navegador web nativo | 📋 | Navegador estilo Safari Tahoe en Rust + GTK4 + CEF (OSR) con `corner-shape: squircle` nativo, `adblock-rust`, H.264/AAC, Widevine L3 bajo demanda e integración completa con Malus DE. |

Los hitos M26–M36 (continuidad entre equipos, teléfono, Contraseñas, Terminal, Vista Previa, Tienda y otros) están en el [PRD](./PRD.md#4-hitos).

En conjunto, el proyecto está en una fase de maduración técnica: la infraestructura principal ya está construida y la mayor parte del trabajo actual está centrado en estabilización, validación y completitud funcional de módulos específicos.

## Arquitectura general

El proyecto sigue un monorepo Rust con varios crates especializados:

- `crates/compositor`: compositor Wayland y backend DRM/Winit.
- `crates/shell`: el proceso que reúne la barra superior, el Dock, el escritorio y las notificaciones.
- `crates/top-bar`: barra superior, menú global y centro de control.
- `crates/dock`: dock flotante, ventanas minimizadas y stacks.
- `crates/canopy`: abre el buscador universal, que dibuja el compositor.
- `crates/wallpaper`: iconos y menús del escritorio.
- `crates/notifications`: avisos, Centro de Notificaciones y dónde se colocan los widgets.
- `crates/widgets`: datos y dibujo de cada widget.
- `crates/screen-time`: mide el uso de las apps y tapa las que no toca usar.
- Aplicaciones: `branches`, `settings`, `terminal`, `passwords`, `notes`, `clock`, `contacts`, `preview`, `store`.
- Servicios: `clipboard`, `screenshot`, `session-lock`, `polkit-agent`, `portal`, `link`, y la línea de comandos `ctl`.
- `crates/biometrics`: el lector de huellas (`fprintd`), que comparten Ajustes, el bloqueo, Contraseñas y Wallet.
- `crates/common` y `crates/ui`: librerías compartidas y componentes de interfaz.

La lista completa está en el [PRD](./PRD.md#22-crates).

## Requisitos

Malus DE se prueba principalmente en Fedora 45 y usa una pila moderna de Linux:

- Wayland y compositor propio
- PipeWire / WirePlumber
- NetworkManager y BlueZ
- GTK4 / Libadwaita
- Tesseract OCR (`spa`/`eng`) para Texto en vivo y captura OCR
- XWayland para compatibilidad
- session manager / D-Bus / Polkit

## Desarrollo y arranque

Compilar el workspace:

```bash
cargo build --release --workspace
```

Para arrancar la sesión de desarrollo se usa el lanzador incluido:

```bash
./scripts/malus-session
```

### Atajos de recuperación (sesión DRM)

- `Ctrl + Alt + BackSpace`: fuerza el cierre limpio del compositor y vuelve al login sin apagar el equipo. Para que funcione también si el hilo principal se congela por completo, añade tu usuario al grupo `input` (`sudo usermod -aG input $USER` y vuelve a iniciar sesión).
- `Ctrl + Alt + F1` .. `F12`: cambia de consola virtual (TTY) mediante `libseat`.

La documentación de instalación y soporte para Fedora está en:

- [docs/STANDALONE_INSTALL.md](./docs/STANDALONE_INSTALL.md)
- [docs/PACKAGE_MANIFEST.md](./docs/PACKAGE_MANIFEST.md)

## Documentación

- [PRD.md](./PRD.md): visión del producto, arquitectura, componentes, hitos y trabajo pendiente.
- [docs/NIXOS.md](./docs/NIXOS.md): instalación en NixOS (experimental).
- [docs/DEVLOG.md](./docs/DEVLOG.md): registro de avances y soluciones técnicas.
- [docs/THEME_DEVELOPMENT_GUIDE.md](./docs/THEME_DEVELOPMENT_GUIDE.md): guía para temas visuales y estilos.
- [docs/decisiones/](./docs/decisiones/): decisiones de diseño (ADR). Con trabajo pendiente:
  - [0005](./docs/decisiones/0005-escalado-pantallas-pendiente.md) — Escalado de pantallas
  - [0010](./docs/decisiones/0010-bateria-pendiente.md), [0011](./docs/decisiones/0011-general-pendiente.md) y [0012](./docs/decisiones/0012-accesibilidad-pendiente.md) — Ajustes: batería, General y accesibilidad
  - [0013](./docs/decisiones/0013-dock-progreso-descargas-chromium-pendiente.md) y [0014](./docs/decisiones/0014-dock-beta-pendiente.md) — Dock: descargas de Chromium y Brave
  - [0016](./docs/decisiones/0016-file-chooser-pendiente.md) — Panel Abrir/Guardar
  - [0017](./docs/decisiones/0017-nube-servicios-externos-y-archivos-a-demanda.md) — Nube (propuesta, sin empezar)
  - [0018](./docs/decisiones/0018-graft-continuidad-entre-equipos-sin-cuenta.md) y [0019](./docs/decisiones/0019-telefono-android-duplicacion-y-continuidad.md) — Graft y teléfono Android
  - [0020](./docs/decisiones/0020-app-contrasenas.md) — Contraseñas: navegador e importación
  - [0022](./docs/decisiones/0022-framework-ui-malus.md) — Componentes de interfaz
  - [0024](./docs/decisiones/0024-auditoria-seguridad.md) — Seguridad
  - [0027](./docs/decisiones/0027-fluidez-equipos-modestos.md) — Fluidez en equipos modestos
  - [0029](./docs/decisiones/0029-app-notas.md) — Notas

## Licencia

El proyecto está licenciado bajo GNU GPL v3.0 o posterior. Los recursos gráficos e iconos de terceros conservan sus licencias respectivas y se documentan en la carpeta de assets.

## Créditos

- Código principal: Malus DE, GPL-3.0-or-later.
- Iconos Colloid: GPL-3.0.
- Icons Phosphor: MIT.
- Cursores macOS: GPL-3.0.
- Fondo por defecto: Pexels License.
- Imágenes de cuenta: dominio público y CC0 1.0, de Wikimedia Commons ([lista](./assets/account-pictures/CREDITOS.md)).
- Tipos de cambio: [Frankfurter](https://frankfurter.dev), con datos de bancos centrales.
- Datos del clima: [Open-Meteo.com](https://open-meteo.com/), CC BY 4.0. Su servicio gratuito es solo para uso no comercial.
- Ciudades del buscador de los widgets: [GeoNames](https://www.geonames.org/), CC BY 4.0.
