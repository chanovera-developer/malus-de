# ADR 0024 — Auditoría de seguridad del proyecto y plan de corrección

**Fecha:** 2026-12-21
**Estado:** Primera auditoría (fases 1–7) implementada en `64aa6dc9`; **segunda auditoría completa (fases 8–12) implementada y verificada el 2026-12-21** (quedan pendientes las pruebas manuales en pantalla de las fases 1–6 y retirar los grupos `video`/`input` del usuario `greeter`).
**Módulos afectados:**
- `crates/common` (`apps.rs`, `pam_auth.rs`, `sandbox.rs`, `ipc.rs`, `live_text.rs`, `crash.rs`, `video_thumb.rs`, `lib.rs`).
- `crates/branches` y `crates/wallpaper`: lanzadores `.desktop`, miniaturas, vista rápida, descompresión (`jobs.rs`), cajón de terminal (`terminal_drawer.rs`, `terminal_emu.rs`), selector de archivos (`file_chooser.rs`), servidores recientes (`network.rs`).
- `crates/portal` (`main.rs`): portal `FileChooser` (`SaveFile` / `SaveFiles`).
- `crates/compositor` (`state.rs`, `client_trust.rs`, `backend/{drm,winit}.rs`): protocolos Wayland con privilegios y detección de clientes aislados.
- `crates/settings` (`wifi_pane.rs`, `printers_pane.rs`, `general_pane.rs`, `storage_info.rs`) y `data/polkit/`.
- `crates/link` (`localsend.rs`, `airdrop.rs`, `main.rs`).
- `crates/top-bar`, `crates/dock`, `crates/clipboard`, `crates/notifications`, `crates/screenshot`, `crates/terminal`, `crates/passwords`, `crates/session-lock`, `crates/polkit-agent`.
- `scripts/malus-greeter`, `scripts/install-greeter.sh`, `scripts/install-session.sh`, `automate-install.sh`, `services/crash-worker`.

---

## Contexto

Revisión de seguridad de todo el repositorio en el commit `a5aac50d` (unas 316 000 líneas de Rust en 22 crates, más los scripts de instalación y de sesión). Se revisaron los puntos donde un dato que no controla el usuario llega a algo con poder:

- lo que corre como root (`pkexec`, reglas de polkit, instaladores);
- los límites entre procesos: protocolos Wayland, socket IPC, D-Bus, portal;
- la red local (Malus Link / LocalSend);
- los archivos que llegan de fuera (descargas, ZIP, USB) y se abren, se descomprimen o se previsualizan;
- la autenticación (bloqueo de pantalla, greeter, agente de polkit) y el manejo de secretos.

**Modelo de amenaza.** Se protege al usuario frente a:
1. otros equipos de la red local;
2. archivos descargados o recibidos;
3. aplicaciones aisladas (Flatpak), que no deben salir de su aislamiento;
4. otros usuarios del mismo equipo;
5. un atacante con acceso físico a la pantalla bloqueada.

Un programa sin aislar que ya corre como el usuario puede leer sus archivos de todos modos. Frente a él solo se protege la escalada a root.

### Lo que ya está bien (no requiere cambios)
- **Socket IPC del compositor:** permisos `0600`, comprobación de UID con `SO_PEERCRED` y límite de clientes. Las apps Flatpak no ven `XDG_RUNTIME_DIR`.
- **Las ~35 llamadas a `pkexec` de Ajustes:**
  - pasan los datos como argumentos separados, nunca dentro de `sh -c`;
  - el script del cortafuegos los recibe en `"$@"`;
  - las contraseñas para `chpasswd` rechazan los saltos de línea;
  - los nombres de usuario y de grupo se validan;
  - los límites de carga de la batería solo se escriben bajo `/sys`.
- **Agente de polkit:** delega la comprobación en `polkit-agent-helper-1`.
- **Bloqueo de pantalla:**
  - PAM con esperas crecientes tras los fallos (5 s → 60 s) y borrado de la contraseña en memoria;
  - si el cliente de bloqueo muere, la sesión sigue bloqueada y se relanza;
  - un segundo `ext-session-lock` se rechaza mientras el primero vive.
- **Secretos:**
  - las claves Wi-Fi y de VPN van por D-Bus a NetworkManager;
  - las credenciales del proxy van por la entrada estándar a `secret-tool`;
  - ningún secreto aparece en argumentos ni en los registros.
- **Portapapeles:**
  - respeta la marca de contenido sensible y no llega a leerlo;
  - tiene límites de tamaño;
  - guarda el historial con permisos `0600`.
- **Terminal:** ignora OSC 52, filtra los caracteres de control al pegar (commit `a5aac50d`) y solo abre enlaces `http(s)` con ⌘+clic.
- **Descompresión en Branches:** valida cada ruta antes de extraer, extrae en una carpeta temporal y vuelve a comprobar el árbol antes de moverlo.
- **LocalSend:**
  - TLS con huella del par;
  - en «Solo contactos», verifica que el emisor es dueño de la huella;
  - nombres de archivo saneados, cabeceras HTTP limitadas y el modo «Todos» caduca a los 10 minutos.
- **Portal y D-Bus:**
  - el portal solo implementa el selector de archivos;
  - `FileManager1` solo muestra carpetas, no abre archivos;
  - las notificaciones se pintan como texto plano.

## Hallazgos

| # | Gravedad | Hallazgo | Dónde |
|---|---|---|---|
| A1 | **Alta** | Se ejecuta cualquier lanzador `.desktop` al abrirlo, sin comprobar si es de confianza | [fs_backend.rs:909](../../crates/branches/src/fs_backend.rs#L909), [wallpaper/main.rs:1953](../../crates/wallpaper/src/main.rs#L1953) |
| A2 | **Alta** | El compositor da protocolos con privilegios a cualquier cliente Wayland, incluido Flatpak | [state.rs:2414](../../crates/compositor/src/state.rs#L2414), [state.rs:2427](../../crates/compositor/src/state.rs#L2427), [state.rs:12240](../../crates/compositor/src/state.rs#L12240) |
| M1 | Media | Archivos de `/tmp` con nombre predecible que root instala con `pkexec` | [wifi_pane.rs:2609](../../crates/settings/src/wifi_pane.rs#L2609), [wifi_pane.rs:4413](../../crates/settings/src/wifi_pane.rs#L4413) |
| M2 | Media | LocalSend en «Todos» recibe sin preguntar y sin límite de tamaño | [localsend.rs:1268](../../crates/link/src/localsend.rs#L1268), [localsend.rs:1408](../../crates/link/src/localsend.rs#L1408) |
| M3 | Media | Miniaturas y vista rápida decodifican archivos ajenos sin aislamiento | [video_thumb.rs:286](../../crates/common/src/video_thumb.rs#L286), [quick_look.rs:2692](../../crates/branches/src/quick_look.rs#L2692), [quick_look.rs:2844](../../crates/branches/src/quick_look.rs#L2844) |
| B1 | Baja | NetBIOS y grupo de trabajo se escriben en `smb.conf` sin validar los caracteres | [wifi_pane.rs:4203](../../crates/settings/src/wifi_pane.rs#L4203) |
| B2 | Baja | Malus Link se anuncia y responde a `/info` con la recepción apagada; el puerto UDP 1716 está abierto sin uso | [localsend.rs:245](../../crates/link/src/localsend.rs#L245), [link/main.rs:372](../../crates/link/src/main.rs#L372) |
| B3 | Baja | El greeter recurre a `/tmp` con nombres predecibles; el usuario `greeter` está en los grupos `video` e `input` | [malus-greeter:18](../../scripts/malus-greeter#L18), [install-greeter.sh:80](../../scripts/install-greeter.sh#L80) |
| B4 | Baja | PAM usa servicios genéricos (`system-auth`, `login`, `passwd`) en lugar de uno propio | [pam_auth.rs:239](../../crates/common/src/pam_auth.rs#L239) |
| B5 | Higiene | 31 lecturas `unsafe { obj.data::<T>("clave") }` de GObject sin tipo comprobado | `crates/branches`, `crates/wallpaper` |

### A1 — Lanzadores `.desktop` ejecutados sin confianza
`open_file` (Branches) y `launch_file` (escritorio) ejecutan con `spawn_desktop_entry_path` cualquier archivo con extensión `.desktop`. No miran dónde está, ni si tiene el permiso de ejecución, ni si el usuario confió en él. Además, Branches lo muestra con el `Name=` y el `Icon=` que declara el propio archivo.

**Escenario:**
1. Llega un `Factura.pdf.desktop` con `Name=Factura.pdf`, `Icon=application-pdf` y `Exec=sh -c '…'`. Puede llegar por descarga, por LocalSend en «Todos» (M2), en un USB o dentro de un ZIP.
2. Branches lo enseña como un PDF.
3. El doble clic ejecuta la orden.

GNOME (Nautilus) y KDE exigen permiso de ejecución y la marca `metadata::trusted`, y piden confirmación la primera vez.

### A2 — Protocolos con privilegios para cualquier cliente
El compositor no implementa `wp_security_context_v1`, que es como Flatpak marca a sus clientes. Por eso no distingue una app aislada de la barra o del dock.

- **`wlr-data-control`** se anuncia a todos (`|_| true`). Cualquier app puede leer el portapapeles en cualquier momento, sin foco y sin que se note, y también reemplazarlo. Esto incluye las contraseñas que se copian.
- **Capa `malus-lock`:** solo se rechaza si hay un bloqueo vivo con otro PID. Sin bloqueo activo, cualquier cliente puede crear esa capa. El compositor da la sesión por bloqueada y le pasa el teclado, así que una pantalla de bloqueo falsa recibe la contraseña.
- **`ext-session-lock`** también se acepta de cualquiera (`|_| true`). En los 800 ms que tarda el relanzamiento tras caerse el cliente de bloqueo, otra app puede quedarse con el bloqueo y desbloquear.
- **`wlr-layer-shell`:** cualquier cliente puede crear capas superpuestas con teclado exclusivo. Las capas con los nombres de la barra y del dock reciben trato especial solo por el nombre (`is_top_bar_namespace`, `is_dock_namespace`).

### M1 — Archivos temporales que instala root
- **`install_file_privileged`** escribe el contenido en `/tmp/malus-priv-<pid>.tmp` y luego ejecuta `pkexec install` sobre ese archivo. Lo usa `smb.conf`.
- **`ensure_wifi_admin_support`** hace lo mismo con la regla de polkit, en `/tmp/malus-wifi-rules-<pid>.tmp`.

Mientras se muestra la ventana de la contraseña, cualquier proceso del usuario puede cambiar el archivo. Root acaba instalando otra cosa: una regla de polkit es JavaScript que ejecuta polkitd, y la regla cambiada puede autorizarlo todo. Es una escalada a root desde un programa del usuario. Contra otros usuarios del equipo protegen `fs.protected_regular` y `fs.protected_symlinks`, pero eso depende de la configuración del kernel.

### M2 — LocalSend en «Todos»
- En «Todos», `prepare-upload` acepta sin preguntar.
- Si la subida no trae `Content-Length`, se copia con `io::copy` sin tope.
- No se comprueba que lo recibido coincida con el tamaño declarado, ni el espacio libre.
- No hay límite de sesiones ni de archivos por sesión.

Durante esos 10 minutos, un equipo de la red puede llenar el disco o dejar en Descargas archivos preparados para A1.

### M3 — Decodificadores sin aislamiento
Al abrir una carpeta, Branches genera miniaturas con `ffmpeg` y `ffprobe`. La vista rápida usa además `pdftoppm`. Los procesos tienen límite de tiempo y la ruta se pasa con `safe_ffmpeg_input_arg`, pero corren con todos los permisos del usuario. GNOME ejecuta sus generadores de miniaturas dentro de `bwrap` porque estos decodificadores tienen fallos explotables con frecuencia.

### Hallazgos de gravedad baja
- **B1:** el campo NetBIOS admite 15 caracteres sin filtrar, y caben `x` + salto de línea + `include=/a/b`. Para explotarlo, el propio usuario tendría que pegar ese texto y autorizarlo con la contraseña de administrador.
- **B2:** con la recepción apagada, Malus Link sigue enviando un anuncio al arrancar y responde a `/info` con el nombre del equipo. El socket UDP 1716 (KDE Connect) solo registra lo que recibe.
- **B3:** si falta `XDG_RUNTIME_DIR`, el greeter usa `/tmp/malus-greeter-runtime-<uid>` y un log en `/tmp`. Otro usuario puede crearlos antes: hoy eso provoca que el greeter no arranque. Por otro lado, el grupo `input` da acceso directo a todos los teclados; con logind o seatd puede no hacer falta.
- **B4:** con un servicio PAM propio, el administrador podría ajustar el bloqueo de pantalla (huella, `pam_faillock`) sin tocar `login`. Hoy, si `system-auth` no existe, el orden de búsqueda depende de la distribución.
- **B5:** si una clave se reutiliza con otro tipo, `data::<T>` lee memoria con el tipo equivocado. No se puede provocar desde fuera.

## Decisión

### 1. Lanzadores de confianza (A1)
- **Nueva función `malus_de_common::apps::desktop_entry_trust(path) -> DesktopTrust`**, con tres resultados:
  - `System`: la ruta canónica está bajo un `applications/` de `XDG_DATA_DIRS`, de `~/.local/share` o de las exportaciones de Flatpak.
  - `Trusted`: el archivo es del usuario, tiene el permiso de ejecución y lleva `metadata::trusted = true` (atributo de gio, el mismo que usa Nautilus, para que la confianza sea compartida).
  - `Untrusted`: cualquier otro caso.
- **Nueva función `launch_desktop_entry_checked`**, que sustituye a las llamadas directas desde Branches y desde el escritorio:
  - Con `Untrusted` no ejecuta: muestra un modal de `malus-de-ui` con el nombre real del archivo y la línea `Exec`.
  - El modal tiene dos botones: «Cancelar» (el predeterminado) y «Confiar y abrir».
  - «Confiar y abrir» pone el permiso de ejecución y la marca `metadata::trusted`, y después lanza el programa.
- **Un `.desktop` que no es de confianza** se muestra con su nombre de archivo real y un icono genérico de lanzador, no con su `Name=` ni su `Icon=`.
- **`session_restore`** solo lanza entradas del índice de aplicaciones (`System`), así que no cambia.

### 2. Clientes con privilegios en el compositor (A2)
- **Implementar `wp_security_context_v1`** (`SecurityContextState` de smithay) y guardar en los datos de cada cliente si viene de un aislamiento (`sandbox_engine`, `app_id`).
- **Aplicar tres niveles:**
  - **Clientes aislados:** sin `wlr-data-control`, sin `wlr-layer-shell` y sin `ext-session-lock`. Estos protocolos se filtran en el `filter` de cada global, así que el cliente ni siquiera los ve.
  - **Clientes sin aislar:** como hoy. Herramientas como `wl-clipboard` siguen funcionando.
  - **Componentes de Malus:** las capas `malus-lock`, de la barra y del dock, y `ext-session-lock`, solo se aceptan si `/proc/<pid>/exe` del cliente (PID de `SO_PEERCRED`) apunta a un binario de Malus. Se buscan junto al ejecutable del compositor (`current_exe().parent()`) o en `/usr/local/bin`. Para `malus-lock` y `ext-session-lock`, el binario debe ser `malus-de-session-lock`, haya o no un bloqueo vivo.
- **Esta comprobación no toca el renderizado**, así que no le afectan las restricciones de damage tracking de `AGENTS.md`.

### 3. Escritura privilegiada sin archivos temporales (M1)
- **`install_file_privileged`** pasa a `pkexec tee -- <ruta>` con el contenido por la entrada estándar, como ya hacen la batería y GDM. Primero se escribe en `<ruta>.malus-new` y se renombra al final, para no dejar el archivo a medias si se cancela.
- **La regla de polkit de Wi-Fi** viaja por la entrada estándar al script fijo `WIFI_ADMIN_SETUP_SCRIPT`, que la escribe con `umask 022` en `rules.d` y la renombra. Desaparece el archivo de `/tmp`.

### 4. Recepción en LocalSend (M2)
- **En «Todos», antes de responder a `prepare-upload`**, una notificación con acciones pregunta «*Alias* quiere enviarte *N* archivos (*tamaño*)», con los botones «Aceptar» y «Rechazar».
  - Si no hay respuesta en 60 s, se rechaza con 403.
  - «Solo contactos» no pregunta, como AirDrop.
- **Límites:**
  - Cada archivo debe declarar su tamaño, y se corta y borra el `.part` si se recibe más.
  - El total de la sesión no puede superar el espacio libre menos 1 GiB (`statvfs`).
  - Como mucho 4 sesiones a la vez y 1 000 archivos por sesión.
  - Una subida sin `Content-Length` ni `chunked` se rechaza.

### 5. Decodificadores aislados (M3)
- **Nuevo `malus_de_common::sandbox::sandboxed(program) -> SandboxedCommand`.** Envuelve el programa en `bwrap` con:
  - `--unshare-all` (sin red), `--die-with-parent`, `--new-session` y `--cap-drop ALL`;
  - `/usr`, `/etc/fonts` y las bibliotecas en solo lectura;
  - el archivo de entrada en solo lectura y la carpeta de salida en escritura;
  - límites de memoria y CPU con `setrlimit` en `pre_exec`.
- **Lo usan** `ffmpeg` y `ffprobe` (miniaturas y vista rápida) y `pdftoppm`.
- **Sin `bwrap`**, se ejecuta como hoy y se avisa una vez en el registro.
- **`bubblewrap`** se añade a las listas de paquetes de `automate-install.sh` en las tres distribuciones.

### 6. Correcciones menores (B1–B5)
- **B1:** NetBIOS y grupo de trabajo solo aceptan `[A-Z0-9._-]`; los servidores WINS, caracteres de nombre de host o de IP. El campo muestra el error y no escribe nada.
- **B2:**
  - Con la recepción apagada: sin anuncio inicial, y `/info` responde 403.
  - Se quita el socket UDP 1716 hasta que KDE Connect se implemente de verdad.
- **B3:**
  - Sin `XDG_RUNTIME_DIR`, el greeter termina con un error claro y deja de usar `/tmp`. El log va a `/var/cache/malus-de/greeter` o al journal.
  - Comprobar en las tres distribuciones si el usuario `greeter` necesita los grupos `video` e `input` con logind o seatd, y quitarlos si no.
- **B4:** instalar `/etc/pam.d/malus-de` (con `auth` y `account` incluyendo `system-auth` o `common-auth` según la distribución) y probarlo primero. La lista actual queda como respaldo.
- **B5:** sustituir `data::<T>` por un mapa tipado (`Rc<RefCell<HashMap<…>>>`) o por subclases con propiedades. Se hará al tocar cada archivo, sin fase propia.

### 7. Vigilancia de dependencias
- **Añadir `cargo audit`**, que cruza `Cargo.lock` con RustSec, y **`cargo deny check advisories licenses`** con un `deny.toml`. Se ejecutan a mano antes de cada versión y en la CI cuando exista.

## Alternativas descartadas
- **Negar `wlr-data-control` a todos los clientes salvo `malus-de-clipboard`.** Rompería `wl-clipboard` y otras herramientas sin aislar, que ya pueden leer los archivos del usuario. El problema real está en las apps aisladas.
- **Comprobar los componentes de Malus solo por el nombre de la capa o el PID del bloqueo**, que es lo que hay hoy. El nombre lo elige el cliente, y el PID solo protege mientras hay un bloqueo vivo.
- **Prohibir del todo los `.desktop` fuera de las carpetas de aplicaciones.** Rompería los accesos directos que crea el propio dock (`CreateDesktopAppShortcut`). Pedir confianza una vez cubre el caso igual que Nautilus.
- **Aislar las miniaturas con `systemd-run --user -p …`.** Es más lento al arrancar cada proceso, y `bwrap` ya lo usan Flatpak y GNOME.

## Fases

### Fase 0 — Auditoría y ADR ✅ (2026-12-21)
- [x] Revisión de privilegios, límites entre procesos, red, archivos externos, autenticación y secretos.
- [x] Redactar `docs/decisiones/0024-auditoria-seguridad.md`.

### Fase 1 — Lanzadores de confianza (A1) ✅ (2026-12-21, falta la prueba en pantalla)
- [x] `classify_desktop_trust`, `desktop_entry_trust` y `mark_desktop_entry_trusted` en `crates/common/src/apps.rs`, con pruebas: carpeta de aplicaciones, enlace del Escritorio hacia ella, enlace plantado hacia Descargas, sin permiso de ejecución, sin marca, de otro usuario y otra extensión.
- [x] `malus_de_dialogs::open_desktop_launcher`: modal «¿Abrir…?» con la orden y «Confiar y abrir» (el foco queda en «Cancelar»), en Branches y en el escritorio. Sustituye a `launch_desktop_entry_checked`, que no hizo falta.
- [x] Icono genérico en Branches, y nombre de archivo real con icono genérico en el escritorio, para los `.desktop` que no son de confianza.
- [ ] Prueba en pantalla: un `.desktop` descargado pregunta una vez y, tras confiar, se abre sin preguntar; los accesos directos del dock no preguntan.

### Fase 2 — Clientes con privilegios en el compositor (A2) ✅ (2026-12-21, falta la prueba en pantalla)
- [x] `wp_security_context_v1`: `ClientState::security_context` y `enable_security_context`, que llaman los backends DRM y winit con su bucle de eventos. En winit solo fuera del greeter, porque allí no hay bucle.
- [x] Filtros de los globals `wlr-data-control`, `wlr-layer-shell`, `ext-session-lock` y `wp_security_context_manager_v1` para clientes aislados.
- [x] Nuevo `crates/compositor/src/client_trust.rs`. Las capas `malus-…` exigen un binario `malus-de-…` de una carpeta de confianza; `malus-lock` y `ext-session-lock`, el de `malus-de-session-lock`. Además, el proceso debe estar en el mismo espacio de montaje que el compositor, porque dentro de un aislamiento `/usr/bin` es otro sistema de archivos. Pruebas de la decisión sobre la ruta y del espacio de montaje.
- [ ] Prueba en pantalla: una app Flatpak no ve el portapapeles en segundo plano ni puede crear capas; el bloqueo, la barra, el dock, las notificaciones y el agente de polkit siguen funcionando.

### Fase 3 — Escritura privilegiada sin `/tmp` (M1) ✅ (2026-12-21, falta la prueba en pantalla)
- [x] `install_file_privileged` con un script fijo de root (`PRIVILEGED_INSTALL_SCRIPT`) que lee la entrada estándar, escribe `<ruta>.malus-new` y lo renombra. Se usó `sh -c` en lugar de `tee` para poder renombrar al final. Probado fuera de root con `chown` simulado.
- [x] Regla de polkit de Wi-Fi por la entrada estándar: `setup-wifi-admin.sh` acepta `-`, y `install-session.sh` sigue pasando la ruta del repositorio.
- [ ] Prueba: guardar NetBIOS y activar «Solicitar la autorización del administrador» en Wi-Fi > Avanzado.

### Fase 4 — Recepción en LocalSend (M2) ✅ (2026-12-21, falta la prueba con otro equipo)
- [x] En «Todos», `ask_airdrop` muestra una notificación con «Aceptar» y «Rechazar» (`notify-send --action`) y espera 60 s; no contestar o cerrarla rechaza con 403. No pregunta a un contacto que lo demuestra con su certificado. Solo hay una pregunta a la vez: otra oferta mientras tanto recibe 409.
- [x] Límites, con pruebas en `localsend.rs`:
  - como mucho 1 000 archivos por oferta y 4 sesiones a la vez;
  - la suma de tamaños declarados más 1 GiB debe caber en el espacio libre (`filesystem::free` de gio), y una suma que desborda se rechaza;
  - una subida sin `Content-Length` ni `chunked` recibe 411, y una `Content-Length` distinta de lo declarado, 413;
  - `LimitedWriter` corta un cuerpo `chunked` mayor que lo declarado, y un archivo incompleto se borra.
- [x] La pregunta es un campo del estado (`ask_user`), así que las pruebas no muestran notificaciones. Prueba de extremo a extremo del rechazo: el envío falla y no llega nada a Descargas.
- [ ] Prueba con la app LocalSend en otro equipo: aceptar, rechazar, dejar caducar y enviar a un Malus con poco espacio.

### Fase 5 — Decodificadores aislados (M3) ✅ (2026-12-21, falta la prueba en pantalla y la del PDF)
- [x] `crates/common/src/sandbox.rs`: `decoder_command` lanza el programa con `bwrap` (todos los espacios de nombres separados, sin red, sin capacidades, entorno vacío, `/usr` y las bibliotecas en solo lectura, `/tmp` vacío) y le da solo el archivo de entrada en solo lectura y, si hace falta, un único archivo de salida creado antes (`create_output_file`, 0600, nunca reutiliza uno que exista). `setrlimit`: 4 GiB de memoria, 30 s de CPU en las tareas cortas, sin volcados de memoria. Si `bwrap` no está, avisa una vez en el registro y lo lanza sin aislar.
- [x] Pruebas: no ve `/home` ni escribe fuera de la salida, no tiene más red que `lo`, y `ffmpeg`, `ffprobe` y `pdftoppm` reales funcionan dentro (la parte del PDF se omite si no está `pdftoppm`).
- [x] Aislados: miniaturas y vídeo en línea de `video_thumb.rs`; en la vista rápida, imágenes HEIC/AVIF/JXL, póster, sondeo y reproducción de vídeo, páginas y número de páginas de PDF (`pdftoppm`, `pdfinfo`) y el listado de archivos comprimidos (`unzip`, `tar`, `7z`). Prueba en `quick_look.rs` que recorre esas rutas reales.
- [x] `bubblewrap` en `automate-install.sh` (Fedora, Arch y Debian).
- [ ] Sin aislar todavía: el audio con `ffplay` (necesita el socket de PipeWire/Pulse), la extracción de archivos comprimidos de `jobs.rs` y el fondo de escritorio (escriben muchos archivos en una carpeta elegida) y las vistas previas de capturas propias. Quedan para una revisión posterior.
- [ ] Prueba en pantalla: miniaturas de vídeo en Branches y el escritorio, y la vista rápida de una imagen HEIC, un vídeo, un PDF y un zip.

### Fase 6 — Correcciones menores (B1–B4) ✅ (2026-12-21, falta la prueba en pantalla)
- [x] B1: la interfaz ya validaba NetBIOS y grupo de trabajo (`[A-Z0-9_-]`, 15 caracteres) y los WINS nuevos (solo IP); la auditoría no lo vio. Se añade `smb_settings_are_safe` justo antes de escribir como root: ningún valor puede tener caracteres de control ni empezar por `[`, y los WINS son IP o nombre de host. Con pruebas de inyección.
- [x] B2: el anuncio inicial ya respetaba «Desactivado». Ahora `/info` responde 403 con la recepción apagada (con prueba). Fuera el socket UDP 1716: KDE Connect (ADR 0019) no está implementado. `/register` sigue respondiendo, porque es como contestan los otros equipos a una búsqueda que hace el propio usuario.
- [x] B3: `malus-greeter` ya no usa nombres fijos en `/tmp`. Sin un `XDG_RUNTIME_DIR` propio, avisa y crea uno con `mktemp -d` en lugar de no arrancar, para no dejar el equipo sin pantalla de acceso; el log va a `/var/cache/malus-de/greeter` o a `XDG_RUNTIME_DIR`. También `intrusion.rs` (contador de intentos fallidos del bloqueo), que recurría a `/tmp/malus-de/` sin `HOME`, el caso del usuario `greeter`: ahora usa `XDG_RUNTIME_DIR` y, si no hay, solo memoria.
- [ ] B3: grupos `video` e `input` del usuario `greeter`. `input` lo usa el vigilante de Ctrl+Alt+Retroceso, que lee el teclado directamente, y el greeter termina al abrir la sesión, así que el riesgo se limita a la pantalla de acceso. Quitarlos necesita probar greetd en las tres distribuciones: queda pendiente.
- [x] B4: `install-session.sh` instala `/etc/pam.d/malus-de` (incluye `system-auth` o `common-auth`; no se sobrescribe si existe). `pam_auth.rs` lo prueba primero y solo usa servicios cuyo archivo existe: con uno que falta, `pam_start` no falla sino que usa `other`.

### Fase 7 — Dependencias y nueva revisión ✅ (2026-12-21)
- [x] `cargo-audit` y `cargo-deny` instalados; `deny.toml` en la raíz. `cargo deny check` pasa: avisos, crates prohibidas, licencias y orígenes.
- [x] Resuelto lo que salió:
  - 4 vulnerabilidades: `serde_json` 1.0.151 → 1.0.157 (tres avisos, uno de ellos de desbordamiento de pila al leer JSON no fiable, que Malus Link lee de la red) y `libsqlite3-sys` 0.30 → 0.41, subiendo `rusqlite` 0.32 → 0.44 en Branches y el escritorio, sin cambios de código.
  - Código inseguro con versión compatible corregida: `rustix` 1.1.6 y `tokio` 1.55. Versiones retiradas: `serde` 1.0.230, `async-executor`, `pin-project-lite`.
  - Quedan 10 avisos ignorados con su motivo en `deny.toml`: crates sin mantenimiento o con código inseguro en funciones que Malus no llama, que llegan a través de smithay, winit, glyphon y zbus 4, sin versión corregida compatible. Revisar al subir esas dependencias.
  - Licencias: todas compatibles con GPL-3.0-or-later. Las crates del workspace pasan a `publish = false`.
- [x] Nueva revisión de las fases 1–6 (34 archivos): sin fallos nuevos. Comprobado en concreto que la marca de pregunta en curso de LocalSend se libera en todos los caminos y que el remitente y los nombres de archivo no se interpretan como marcado en la notificación (Malus no anuncia `body-markup`). Queda como riesgo aceptado, propio de LocalSend, que el nombre que se muestra lo elige el remitente.

---

## Segunda revisión integral del proyecto (2026-12-21, commit `64aa6dc9`)

Tras cerrar las fases 1–7 se realizó una auditoría completa de los 22 crates de Rust, las reglas de polkit, los scripts de sesión/instalación y `services/crash-worker`. Se verificaron los controles ya implementados (VPN por D-Bus/`secret-tool`, cortafuegos, batería, usuarios, `malus-de-auto-updates.sh`, consultas SQL parametrizadas en `branches/db.rs`, filtrado de IPC bloqueado y ausencia de marcado Pango sin escapar) y se detectaron **nuevos fallos y brechas en controles anteriores**, incluyendo cuatro supuestos de «Lo que ya está bien» que tenían excepciones reales:

- **Portal:** `SaveFile` acepta `current_name` sin sanear y `file_chooser.rs` permite `/` y `~/`, lo que permite escapar del aislamiento Flatpak (A3).
- **Descompresión:** la comprobación previa solo mira nombres (no symlinks) y corre `unzip`/`7z`/`tar` sin aislar antes de comprobar el árbol (A4).
- **Terminal embebido y nativa:** el parche de pegado (`a5aac50d`) no se aplicó al cajón embebido de Branches (A5), y la Terminal nativa también abre archivos locales (incluidos `.desktop`) con `⌘+clic` (M5).
- **LocalSend y Portapapeles:** `LocalSendEngine` arranca en `Everyone` sin expiración (A7), `verify_sender_by_callback` es eludible por retransmisión TCP (A6), y `sync_primary_selection` filtra secretos del portapapeles a `PRIMARY` (M11).

### Nuevos hallazgos

| # | Gravedad | Hallazgo | Dónde |
|---|---|---|---|
| A3 | **Alta** | Portal `SaveFile`: traversal por `current_name` sin sanear (escape Flatpak) y sobrescritura silenciosa en `SaveFiles` | [portal/main.rs:142](../../crates/portal/src/main.rs#L142), [file_chooser.rs:1765-1804](../../crates/branches/src/file_chooser.rs#L1765-L1804) |
| A4 | **Alta** | Escritura arbitraria al extraer ZIP/7z/TAR (ataque de 2 entradas con symlink, bypass de symlink encadenado colgante y carpeta temporal predecible) | [jobs.rs:926-1139](../../crates/branches/src/jobs.rs#L926-L1139), [wallpaper/main.rs:5069-5190](../../crates/wallpaper/src/main.rs#L5069-L5190) |
| A5 | **Alta** | Ejecución arbitraria de comandos en el cajón de terminal de Branches por bytes de control PTY (`cd`, Drag & Drop) y pegado bracketed sin filtrar | [terminal_drawer.rs:355-395](../../crates/branches/src/terminal_drawer.rs#L355-L395), [terminal_drawer.rs:650-672](../../crates/branches/src/terminal_drawer.rs#L650-L672), [terminal_emu.rs:992-1006](../../crates/branches/src/terminal_emu.rs#L992-L1006) |
| A6 | **Alta** | Bypass de «Solo contactos» en LocalSend mediante retransmisión TCP del handshake TLS en `verify_sender_by_callback` | [localsend.rs:1212-1229](../../crates/link/src/localsend.rs#L1212-L1229), [localsend.rs:1307-1332](../../crates/link/src/localsend.rs#L1307-L1332) |
| A7 | **Alta** | Inyección de argumentos en `notify-send` (`ask_airdrop`, falta `--`) y modo «Todos» permanente desde el arranque sin caducidad en LocalSend | [airdrop.rs:1022-1091](../../crates/link/src/airdrop.rs#L1022-L1091), [localsend.rs:207](../../crates/link/src/localsend.rs#L207) |
| M4 | Media | Bypass parcial de A2 (`is_sandboxed`) en Flatpak < 1.15.6 (Debian 12 / Ubuntu 24.04), Snap y `bwrap`, y lectura tardía de PID en `client_trust.rs` | [client_trust.rs:36-38](../../crates/compositor/src/client_trust.rs#L36-L38), [client_trust.rs:97-106](../../crates/compositor/src/client_trust.rs#L97-L106), [drm.rs:3751-3754](../../crates/compositor/src/backend/drm.rs#L3751-L3754) |
| M5 | Media | Brechas de A1 (`.desktop`): desajuste de `Exec=` duplicado vía respaldo `gio::DesktopAppInfo`, anclaje al Dock sin comprobar confianza y `⌘+clic` a archivos `.desktop` en Terminal | [apps.rs:175-184](../../crates/common/src/apps.rs#L175-L184), [fs_backend.rs:956-966](../../crates/branches/src/fs_backend.rs#L956-L966), [dock/main.rs:6359-6365](../../crates/dock/src/main.rs#L6359-L6365), [views/mod.rs:1403](../../crates/branches/src/views/mod.rs#L1403), [canvas.rs:1455-1467](../../crates/terminal/src/app/canvas.rs#L1455-L1467) |
| M6 | Media | Bypass de M2 en LocalSend: `handle_upload_stream` no valida `pf.received` ni marca en curso, permitiendo subir el mismo `fileId` indefinidamente | [localsend.rs:1509-1627](../../crates/link/src/localsend.rs#L1509-L1627) |
| M7 | Media | LocalSend: DoS remoto (hilos sin límite, preasignación 4 MiB, bucle infinito en líneas chunked vacías, `peers` sin tope), degradación HTTPS→HTTP tras 55 s y symlinks de subcarpeta en Descargas | [localsend.rs:692-702](../../crates/link/src/localsend.rs#L692-L702), [localsend.rs:848-922](../../crates/link/src/localsend.rs#L848-L922), [localsend.rs:1556-1595](../../crates/link/src/localsend.rs#L1556-L1595), [localsend.rs:1846-1885](../../crates/link/src/localsend.rs#L1846-L1885) |
| M8 | Media | Brecha de M3: `tesseract` (Live Text) corre sin `bwrap` y deja PNGs legibles (`0644`) en `/tmp`; decodificación `gdk-pixbuf`/SVG en proceso en Portapapeles, pila Descargas del Dock, Notificaciones y Quick Look | [live_text.rs:246-283](../../crates/common/src/live_text.rs#L246-L283), [clipboard/main.rs:820-832](../../crates/clipboard/src/main.rs#L820-L832), [folders.rs:344](../../crates/dock/src/folders.rs#L344), [notifications/main.rs:1388-1392](../../crates/notifications/src/main.rs#L1388-L1392) |
| M9 | Media | Carpeta `1777` `/var/lib/malus-de/wifi-admin` permite desactivar la restricción de administrador Wi-Fi sin root y bloqueos/DoS multiusuario en `/var` | [setup-wifi-admin.sh:11-12](../../data/polkit/setup-wifi-admin.sh#L11-L12), [49-malus-de-wifi.rules:7-22](../../data/polkit/49-malus-de-wifi.rules#L7-L22), [wifi_pane.rs:4426-4490](../../crates/settings/src/wifi_pane.rs#L4426-L4490) |
| M10 | Media | MPRIS `mpris:artUrl`: lectura GVFS de cualquier URI (`smb://`, `http://`, `file:///dev/zero`) sin límite de tamaño y `PixbufLoader` sin aislar en la barra superior | [audio.rs:799-800](../../crates/top-bar/src/services/audio.rs#L799-L800), [control_center.rs:3828-3834](../../crates/top-bar/src/ui/control_center.rs#L3828-L3834), [control_center.rs:3920-3936](../../crates/top-bar/src/ui/control_center.rs#L3920-L3936) |
| M11 | Media | Portapapeles: secretos sensibles (`x-kde-passwordManagerHint`) se copian y persisten sin marca en la selección `PRIMARY` cuando `sync_primary_selection` está activado | [data_control.rs:226-244](../../crates/clipboard/src/data_control.rs#L226-L244), [data_control.rs:582-596](../../crates/clipboard/src/data_control.rs#L582-L596), [clipboard/main.rs:1066-1084](../../crates/clipboard/src/main.rs#L1066-L1084) |
| M12 | Media | Desbordamiento entero con signo (`i32`) en `StatusNotifierItem` `IconPixmap` (`w * h * 4`) y recorrido de `IconThemePath` en el hilo principal | [status_notifier.rs:460-492](../../crates/top-bar/src/services/status_notifier.rs#L460-L492), [sni_tray.rs:220-295](../../crates/top-bar/src/ui/sni_tray.rs#L220-L295) |
| M13 | Media | Respaldo IPC en `/tmp/malus-de-runtime-<uid>` sigue devolviendo la ruta tras fallar la verificación de dueño (y clientes sin `SO_PEERCRED`); respaldo de `bashrc`/`.zshrc` en `/tmp/malus-terminal-shell` | [ipc.rs:455-477](../../crates/common/src/ipc.rs#L455-L477), [ipc.rs:754-800](../../crates/common/src/ipc.rs#L754-L800), [shell_integration.rs:13-17](../../crates/terminal/src/shell_integration.rs#L13-L17), [terminal_emu.rs:1399-1409](../../crates/branches/src/terminal_emu.rs#L1399-L1409) |
| M14 | Media | Bombas de descompresión (ZIP/TAR/7z) sin comprobación de tamaño descomprimido, número de entradas ni espacio libre | [jobs.rs:926-1139](../../crates/branches/src/jobs.rs#L926-L1139), [wallpaper/main.rs:5069-5190](../../crates/wallpaper/src/main.rs#L5069-L5190) |
| B6 | Baja | Contraseña Wi-Fi copiada sin `x-kde-passwordManagerHint` ni borrado temporal en Ajustes (y respaldo de Contraseñas sin la marca si falla `set_content`) | [wifi_pane.rs:1605-1636](../../crates/settings/src/wifi_pane.rs#L1605-L1636), [passwords/app/mod.rs:577-581](../../crates/passwords/src/app/mod.rs#L577-L581) |
| B7 | Baja | Inyección de opciones (`-`) en `pkexec cupsenable/cupsdisable`, `pkexec hostnamectl`, `pkexec dnf/apt/pacman` y `nmcli device wifi connect` | [printers_pane.rs:204-217](../../crates/settings/src/printers_pane.rs#L204-L217), [general_pane.rs:2310-2323](../../crates/settings/src/general_pane.rs#L2310-L2323), [wifi_pane.rs:1567](../../crates/settings/src/wifi_pane.rs#L1567), [top-bar/network.rs:176](../../crates/top-bar/src/services/network.rs#L176), [storage_info.rs:2792-2800](../../crates/settings/src/storage_info.rs#L2792-L2800) |
| B8 | Baja | Exposición de datos privados: cuerpo de notificaciones registrado en `INFO` en `session.log` (y enviado en `crash.rs`), historial de Terminal `0644` con respaldo `/tmp`, y credenciales en texto plano en `branches-servers.txt` (`0644`) | [notifications/main.rs:978-981](../../crates/notifications/src/main.rs#L978-L981), [crash.rs:23-51](../../crates/common/src/crash.rs#L23-L51), [history.rs:50-56](../../crates/terminal/src/history.rs#L50-L56), [branches/network.rs:34-66](../../crates/branches/src/network.rs#L34-L66) |
| B9 | Baja | Rutas temporales predecibles o legibles por otros usuarios en `/tmp` restantes (`malus-de-testprint.txt`, `malus-de-drag-anchor.txt`, póster de vídeo en Capturas con `ffmpeg -y`, respaldos en `video_thumb.rs` y `localsend.rs`) | [printers_pane.rs:502-511](../../crates/settings/src/printers_pane.rs#L502-L511), [common/lib.rs:49-103](../../crates/common/src/lib.rs#L49-L103), [preview_ui.rs:293-384](../../crates/screenshot/src/preview_ui.rs#L293-L384), [video_thumb.rs:212-235](../../crates/common/src/video_thumb.rs#L212-L235) |
| B10 | Baja | Brecha de B2: `POST /api/localsend/v2/register` sigue respondiendo con `alias`, `device_model` y `fingerprint` cuando la recepción está apagada | [localsend.rs:1203-1216](../../crates/link/src/localsend.rs#L1203-L1216) |
| B11 | Baja | `services/crash-worker`: autenticación *fail-open* si `CRASH_API_TOKEN` está vacío y límite por IP solo en memoria por instancia | [crash-worker/index.js:20-54](../../services/crash-worker/src/index.js#L20-L54) |
| B12 | Baja | Inyección de parámetros en URI `mailto:` al compartir por correo y lectura completa `fs::read` (OOM) en vista rápida de texto | [app_window.rs:6647-6656](../../crates/branches/src/app_window.rs#L6647-L6656), [quick_look.rs:3634-3645](../../crates/branches/src/quick_look.rs#L3634-L3645) |
| B13 | Baja | Contraseñas en memoria sin `zeroize` al bloquear/liberar en `passwords`, `session-lock`, `greeter` y `polkit-agent` (y carrera de `Cancel` en `polkit-agent`) | [vault.rs:230-232](../../crates/passwords/src/vault.rs#L230-L232), [session-lock/main.rs:1838](../../crates/session-lock/src/main.rs#L1838), [greeter.rs:56-68](../../crates/session-lock/src/greeter.rs#L56-L68), [polkit-agent/main.rs:51](../../crates/polkit-agent/src/main.rs#L51) |
| B14 | Higiene | Socket Unix de `malus-de-clipboard` sin `0600`, sin `SO_PEERCRED` ni lectura acotada; falta `RLIMIT_FSIZE`/`--size` en `sandbox.rs` y `CString` tras `fork()` en `terminal/pty.rs` | [clipboard/main.rs:577-630](../../crates/clipboard/src/main.rs#L577-L630), [sandbox.rs:103-164](../../crates/common/src/sandbox.rs#L103-L164), [pty.rs:101-106](../../crates/terminal/src/pty.rs#L101-L106) |

---

### Detalle de los nuevos hallazgos críticos y altos

#### A3 — Escape del aislamiento Flatpak en el portal `SaveFile` y sobrescritura silenciosa en `SaveFiles`
`malus-de-portal` reenvía `options["current_name"]` sin filtrar (`/`, `..`, `~/`) hacia `malus-de-branches --file-chooser save`. Al confirmar en `ChooserMode::Save` (`file_chooser.rs:1773-1781`), si el texto de `name_entry` empieza por `/` o `~/`, `branches` ignora por completo la carpeta elegida por el usuario (y si contiene `../`, atraviesa fuera de ella). Una app Flatpak puede proponer un nombre largo relleno de espacios que empuje `/../../../.config/autostart/…` fuera del ancho visible del campo: al no existir aún el destino, no salta el aviso de reemplazo y `xdg-desktop-portal` concede escritura en el host. Además, `SaveFiles` no muestra los nombres a escribir ni pide confirmación cuando sobrescribe archivos existentes.

#### A4 — Escritura arbitraria fuera de destino al extraer archivos comprimidos
1. **Ataque de 2 entradas antes de validar el árbol:** `validate_archive_before_extract` y `validate_desktop_archive_entries` solo revisan las rutas declaradas, no si alguna entrada es un enlace simbólico o duro. Luego lanzan `unzip`, `7z` o `tar` sin aislamiento antes de ejecutar `verify_extracted_tree_safe`. En Info-ZIP `unzip` y `7z`, una entrada symlink hacia fuera seguida de un archivo bajo ese symlink escribe directamente fuera de la carpeta temporal durante la extracción; borrar `tmp_dir` después no deshace la escritura.
2. **Bypass de symlink encadenado colgante:** cuando `fs::canonicalize(parent.join(&target))` falla porque el destino no existe, `verify_extracted_tree_safe` (y `desktop_extracted_tree_has_escaping_symlink`) resuelve `target.components()` de forma puramente léxica sobre `parent` sin resolver symlinks intermedios, dejando pasar un enlace colgante que atraviesa otro enlace hacia fuera de `canonical_root`.
3. **Directorio temporal predecible:** `jobs.rs:1086` crea `.branches_extract_<id>` (con `id` secuencial desde 1) mediante `create_dir_all`; si se extrae en `/tmp`, otro usuario local puede precrear esa carpeta.

#### A5 — Inyección de comandos en el cajón de terminal embebido de Branches
1. **Bytes de control PTY en nombres de archivo/carpeta:** `try_flush_pending_sync_cwd` y el Drag & Drop escriben directamente al PTY (`\x15 cd -- '<ruta>' ...\r`). Aunque `shell_escape_path` envuelve en comillas simples, el PTY / readline interpreta bytes de control (`0x15` Ctrl+U borra la comilla inicial, `0x03`, `0x1b`, `\r`) *antes* de que el shell analice la sintaxis. Una carpeta extraída de un ZIP con `\x15<orden>\r` en su nombre ejecuta código al entrar en ella con el cajón abierto. Además, en `fish`, `\` escapa comillas dentro de `'...'`.
2. **Bracketed paste sin filtrar:** `paste_from_clipboard` (`terminal_drawer.rs:658-667`) envía `text.as_bytes()` crudo entre `\x1b[200~` y `\x1b[201~`, permitiendo cerrar el bloque y ejecutar órdenes al pegar texto copiado de una web. El filtro del commit `a5aac50d` solo se aplicó a `crates/terminal`.

#### A6 — Bypass de «Solo contactos» en LocalSend por retransmisión TCP de TLS
En `ContactsOnly`, cuando el emisor no presenta certificado de cliente TLS pero anuncia una huella de `trusted_fingerprints` (difundida en claro por UDP multicast `224.0.0.167:53317`), `verify_sender_by_callback` abre una conexión TLS a `peer_ip:port`, comprueba la huella del servidor y la cierra sin reto criptográfico ni vinculación con la sesión HTTP. Un atacante en la LAN puede retransmitir los bytes TLS crudos de ese callback hacia el dispositivo real del contacto de confianza, pasar la verificación y depositar archivos en Descargas sin preguntar al usuario (además de marcar `authenticated = true` para la IP del atacante).

#### A7 — Inyección de argumentos en `notify-send` y modo «Todos» permanente en LocalSend
1. `ask_airdrop` y `notify_airdrop` pasan `summary` y `body` a `notify-send` sin terminador `--`. Como `summary` empieza con `{sender}` (el `alias` del remitente remoto), un alias que empiece por `-` (p. ej. `--action=accept=Rechazar`) se interpreta como opción CLI de `notify-send`, permitiendo inyectar un botón rotulado como rechazo cuya acción devuelve `accept`.
2. `LocalSendEngine::start` (`localsend.rs:207`) inicializa `mode: AirDropMode::Everyone` y nunca lo expira (`everyone_until` solo existía en `airdrop.rs` para AWDL/owly), dejando el receptor abierto en la LAN en cada arranque de sesión.

---

### Detalle resumido de los nuevos hallazgos medios y bajos

- **M4 (A2 incompleto):** `is_sandboxed` solo consulta `wp_security_context_v1` (Flatpak ≥ 1.15.6). En Debian 12 (Flatpak 1.14.x), Ubuntu 24.04 (1.14.6), Snap y `bwrap`, el cliente entra por el socket principal con `security_context: None` y sigue recibiendo `wlr-data-control` y `wlr-layer-shell`. Además, `malus_component` consulta `/proc/<pid>/exe` tarde (al pedir la capa/bloqueo) en vez de fijar la identidad en `insert_client`.
- **M5 (A1 incompleto):**
  - `parse_desktop_file_with_locale` lee la primera clave `Exec=` (la que enseña el modal), pero si falla al arrancar, `launch_trusted_desktop_file` recurre a `gio::DesktopAppInfo` (`GKeyFile`), que usa la *última* clave `Exec=`.
  - Arrastrar un `.desktop` no confiable al Dock (`extract_dropped_desktop_apps`) o elegir «Añadir al Dock» desde Branches/Escritorio lo guarda en `dock.toml` y permite ejecutarlo sin pasar por A1.
  - En `crates/terminal`, `⌘+clic` sobre rutas locales llama a `xdg-open` sin comprobar `desktop_entry_trust` cuando la ruta termina en `.desktop`.
- **M6 (M2 en LocalSend):** `handle_upload_stream` nunca comprueba ni bloquea `pf.received` antes de escribir; mientras quede otro archivo pendiente en la sesión (o con peticiones en paralelo), un mismo `fileId`/`token` puede subirse infinitas veces llenando el disco.
- **M7 (DoS / degradación / symlinks en LocalSend):** hilos sin límite en HTTP y en respuestas multicast, `out.resize(content_length)` inmediato hasta 4 MiB, `continue` infinito ante líneas vacías en chunked, `peers` sin tope, degradación HTTPS→HTTP en cuanto caduca `PEER_TTL_SECS` (55 s), y subdirectorios relativos en `sanitize_relative_filename` que siguen symlinks existentes en `~/Descargas`.
- **M8 (M3 en decodificadores):** Quick Look ejecuta `tesseract` (Live Text) sin `bwrap` ni límites y guarda PNGs escalados `0644` en `/tmp/malus-livetext-*.png`; además `gdk-pixbuf` decodifica imágenes (incluido `image/svg+xml`) en proceso en Portapapeles, pila Descargas del Dock y Notificaciones.
- **M9 (polkit Wi-Fi `1777`):** como los marcadores de `/var/lib/malus-de/wifi-admin` pertenecen al usuario y la carpeta es `1777`, cualquier proceso de la sesión puede borrar el marcador sin contraseña de administrador para saltarse la restricción, y cualquier otro usuario local puede crear marcadores ajenos o llenar `/var`.
- **M10 (MPRIS `artUrl`):** `malus-de-top-bar` llama a `gio::File::for_uri(&url).load_contents_future()` sin lista blanca de esquemas ni tope de bytes, permitiendo a un Flatpak sin red o a una web (MediaSession) provocar peticiones GVFS (`smb://`, `http://`, `sftp://`), OOM con `file:///dev/zero` o decodificación sin aislar.
- **M11 (Portapapeles `PRIMARY`):** cuando `sync_primary_selection` está activado, `data_control.rs` lee las selecciones marcadas con `x-kde-passwordManagerHint` y las replica en `PRIMARY` sin la marca sensible, manteniendo contraseñas en claro tras el borrado automático del gestor.
- **M12 (`StatusNotifierItem`):** `w * h * 4` en `i32` desborda con dimensiones grandes y supera la comprobación de longitud (cuelgue/aborto de `malus-de-top-bar`); `find_icon_file` recorre `IconThemePath` (p. ej. `/`) síncronamente en el hilo principal.
- **M13 (`/tmp` en IPC y scripts de shell):** `ipc_socket_path` avisa si `/tmp/malus-de-runtime-<uid>` no pertenece al usuario pero sigue devolviéndolo, y los clientes IPC no validan `SO_PEERCRED`; sin `XDG_RUNTIME_DIR`, `crates/terminal/src/shell_integration.rs` y `crates/branches/src/terminal_emu.rs` escriben `bashrc`/`.zshrc` en rutas fijas bajo `/tmp` y los pasan a `bash --rcfile` / `ZDOTDIR` (ejecución de código entre usuarios locales).
- **M14 (Bombas de descompresión):** ni `jobs.rs` ni `wallpaper/main.rs` verifican tamaño total descomprimido, límite de archivos ni espacio libre antes de extraer.
- **B6–B14 (Bajas / Higiene):**
  - **B6:** `copy_wifi_password_async` en Ajustes no añade `x-kde-passwordManagerHint` ni temporizador de borrado (la clave Wi-Fi acaba en claro en el historial del portapapeles); en Contraseñas, si falla `set_content`, el respaldo `clipboard.set_text` omite la marca.
  - **B7:** falta `--` y/o rechazo de `-` inicial en `pkexec cupsenable/cupsdisable`, `pkexec hostnamectl`, `pkexec dnf/apt/pacman` (`storage_info.rs`) y `nmcli device wifi connect` (Ajustes y barra superior).
  - **B8:** `NotificationServer::notify` registra `summary` y `body` (códigos 2FA, mensajes) en `INFO` dentro de `session.log`, que `crash.rs` adjunta a los informes de fallo (creados con umask por defecto y respaldo `/tmp`); `terminal-history.jsonl` se crea `0644` con respaldo `/tmp`; `branches-servers.txt` guarda contraseñas incrustadas en URIs (`smb://u:p@...`) en claro y `0644`.
  - **B9:** quedan archivos predecibles o `0644` en `/tmp`: `malus-de-testprint.txt` (`printers_pane.rs`), `malus-de-drag-anchor.txt` (leído incluso cuando existe `XDG_RUNTIME_DIR`), póster de vídeo con `ffmpeg -y` (`screenshot/preview_ui.rs`) y respaldos de `video_thumb.rs` (además FNV-1a en lugar de SHA-256) y `localsend.rs`.
  - **B10:** `POST /api/localsend/v2/register` devuelve identidad del equipo con `AirDropMode::Off`.
  - **B11:** `services/crash-worker/src/index.js` autoriza cualquier petición si falta `CRASH_API_TOKEN` y su limitador en memoria no es global entre instancias.
  - **B12:** `share_email` en Branches concatena rutas sin percent-encoding en `mailto:`; `read_text_preview_string` lee archivos enteros con `fs::read` antes de recortar a 150 KB.
  - **B13:** `Vault::forget` (`passwords`), `session-lock`, `greeter` y `polkit-agent` liberan cadenas de contraseñas sin `zeroize`; `polkit-agent` tiene una carrera menor si llega `CancelAuthentication` durante `preparing`.
  - **B14:** el socket de `malus-de-clipboard` carece de `0600`, `SO_PEERCRED`, tope de clientes y lectura acotada; `sandbox.rs` no impone `RLIMIT_FSIZE` ni `--size` en `--tmpfs /tmp`; `terminal/pty.rs` aloja `CString` tras `fork()` en un proceso multihilo.

---

### Plan de corrección — Nuevas fases (Fases 8–12)

#### Fase 8 — Portal, descompresión segura y terminal embebido (A3, A4, A5, M14) ✅ (2026-12-21)
- [x] **A3:** `sanitize_save_filename` y `resolve_save_target` en `crates/common/src/file_chooser.rs` + saneo en `crates/portal/src/main.rs` y `crates/branches/src/file_chooser.rs` (`Save` prohíbe `/`, `~/` y `..`; `SaveFiles` muestra la lista de nombres y pide confirmación de reemplazo si alguno existe); argumentos `--fc-*=<valor>` y `allow_hyphen_values = true` en `crates/branches/src/main.rs`. Pruebas unitarias en `common` y `portal`.
- [x] **A4 + M14:** nuevo `crates/common/src/archive.rs` + `sandbox::create_staging_dir` (`0700` aleatorio criptográfico) y `sandbox::extractor_command` (con `bwrap`, `RLIMIT_FSIZE` y `--size` en `--tmpfs /tmp`), adoptados en `crates/branches/src/jobs.rs` y `crates/wallpaper/src/main.rs`. Inspección previa aislada rechazando symlinks/hardlinks/especiales/bytes de control y comprobando `MAX_ARCHIVE_ENTRIES`, suma sin desbordamiento y espacio libre (`statvfs`); verificación post-extracción rechazando cualquier symlink o archivo especial y exceso real de bytes. Pruebas unitarias + prueba real con ZIP de 2 entradas con symlink y extracción benigna en `bwrap`.
- [x] **A5:** `sanitize_paste`, `paste_payload` y `shell_escape_path_safe` (compatible con `bash`, `zsh` y `fish`, rechazando bytes de control PTY) en `crates/branches/src/terminal_emu.rs` y aplicados a auto-sync `cwd`, Drag & Drop y `paste_from_clipboard` en `crates/branches/src/terminal_drawer.rs`, con pruebas unitarias.

#### Fase 9 — Endurecimiento de LocalSend y red local (A6, A7, M6, M7, B10) ✅ (2026-12-21)
- [x] **A7:** añadido `"--"` antes de `summary` y `body` en `notify_airdrop` y `ask_airdrop` (`crates/link/src/airdrop.rs`, con prueba); `LocalSendEngine::start` arranca ahora en `AirDropMode::Off` y `LocalSendShared::effective_mode` caduca automáticamente `AirDropMode::Everyone` a los 10 minutos (`EVERYONE_DURATION_SECS`).
- [x] **A6:** eliminado `verify_sender_by_callback`; en `ContactsOnly` solo se acepta sin pregunta cuando el emisor demuestra posesión de su clave mediante certificado de cliente TLS en la conexión entrante (`client_fp.is_some()`), exigiendo confirmación explícita en el resto (probado contra simulación de retransmisión TCP).
- [x] **M6 + M7 + B10:** máquina de estados `UploadState::{Pending, InProgress, Completed, Failed}` con transición atómica bajo el mutex (409 en reenvíos), comprobación de espacio libre antes de cada subida, tope de hilos HTTP (`16`) y respuestas multicast (`8`) vía `SlotGuard`, `MAX_PEERS` (`256`), `MAX_HEADER_DURATION` (`10 s`), lectura incremental por bloques de 8 KiB sin preasignar `Content-Length`, límite `MAX_EMPTY_CHUNK_LINES` (`8`), bloqueo permanente de degradación a HTTP para contactos en `trusted_fingerprints`, validación `ensure_safe_destination_parent` contra symlinks en `Descargas`, y `POST /register` cerrado con 403 en `Off` fuera de `scan_peers`. (`malus-de-link`: 25/25 pruebas en verde.)

#### Fase 10 — Aislamiento del compositor, A1 completo y protección de secretos (M4, M5, M9, M11, B6) ✅ (2026-12-21)
- [x] **M4:** `client_state_for_stream` en `crates/compositor/src/client_trust.rs` captura credenciales vía `SO_PEERCRED` en el instante de `insert_client` (`drm.rs` y `winit.rs`), fija `peer_malus_component` y detecta aislamientos sin `wp_security_context_v1` (`.flatpak-info`, cgroup `app-flatpak-`/`snap.`, espacio de montaje distinto); `ClientState` guarda la instantánea (`peer_sandboxed`, `peer_malus_component`, `peer_inspected`). (`malus-de-compositor client_trust`: 3/3 pruebas en verde.)
- [x] **M5:** eliminado el respaldo a `gio::DesktopAppInfo` en `launch_trusted_desktop_file` (`crates/branches/src/fs_backend.rs` y `crates/wallpaper/src/main.rs`), `desktop_file_to_dock_app` (`crates/common/src/apps.rs`) y `drop_has_desktop_file` (`crates/dock/src/main.rs`) rechazan `.desktop` con `DesktopTrust::Untrusted` (bloqueando arrastre y «Añadir al Dock»), y `open_detected_link` (`crates/terminal/src/app/canvas.rs`) bloquea `⌘+clic` sobre `.desktop` no confiables (abre su carpeta en Branches y solo ejecuta los de confianza vía `spawn_desktop_entry_path`). (`malus-de-common apps`: 9/9 pruebas en verde.)
- [x] **M9:** `/var/lib/malus-de/wifi-admin` pasa a `0755 root:root` en `data/polkit/setup-wifi-admin.sh` (corrigiendo también instalaciones previas `1777` y recibiendo ambos marcadores como argumentos fijos `0|1`); `crates/settings/src/wifi_pane.rs` valida `uid == 0 && (mode & 0o022) == 0` y delega cualquier cambio de ambos marcadores en `pkexec` vía `apply_wifi_admin_flags`.
- [x] **M11 + B6:** `crates/clipboard/src/data_control.rs` y `crates/clipboard/src/main.rs` dejan de leer y replicar hacia `PRIMARY` selecciones marcadas como sensibles (`10/10` pruebas en verde); `copy_wifi_password_async` en `crates/settings/src/wifi_pane.rs` copia con `x-kde-passwordManagerHint=secret` y borra la selección a los 45 s; `crates/passwords/src/app/mod.rs` ya no degrada a `clipboard.set_text` sin marca si falla `set_content`.

#### Fase 11 — Decodificadores, barra superior e IPC (M8, M10, M12, M13, B14) ✅ (2026-12-21)
- [x] **M8:** `crates/common/src/live_text.rs` ejecuta `tesseract` dentro de `sandbox::decoder_command` (`bwrap` + límites `ONE_SHOT`, incluyendo `RLIMIT_FSIZE` y `--size` en `--tmpfs /tmp`) y reemplaza `/tmp/malus-livetext-*.png` (`0644`) por un directorio privado `0700` con `scaled.png` (`0600`); nuevo `decode_untrusted_image_bytes`/`decode_untrusted_image_file` con lista blanca de firmas rasterizadas (`detect_safe_raster_mime`, excluyendo SVG/XML y dispositivos especiales) y tope de dimensiones (`16 384 px` / `64 MP`) en `crates/common/src/sandbox.rs`, adoptado en Portapapeles (`crates/clipboard/src/{main.rs, window.rs}`, retirando `image/svg+xml` de la captura automática), pila de carpetas del Dock (`crates/dock/src/folders.rs`), Notificaciones (`crates/notifications/src/main.rs`) y portadas MPRIS; añadido `-protocol_whitelist file` a todas las invocaciones de `ffplay` (`quick_look.rs`, `video_thumb.rs` y `screenshot/preview_ui.rs`). (`malus-de-common sandbox`: 6/6 pruebas.)
- [x] **M10 + M12:** `mpris:artUrl` en `crates/top-bar/src/ui/control_center.rs` pasa a `classify_mpris_art_url` + `load_safe_mpris_art_bytes` (solo archivos locales regulares excluyendo `/dev`, `/proc`, `/sys`, o `https://` públicos acotados a 5 s y 8 MiB vía `curl --proto =https`, sin esquemas GVFS arbitrarios); `crates/top-bar/src/services/status_notifier.rs` y `crates/top-bar/src/ui/sni_tray.rs` validan `IconPixmap` con `validated_pixmap_byte_len` (`1..=512`, `checked_mul`) y acotan/mueven `find_icon_file` fuera del hilo principal (`spawn_blocking`, presupuesto de 256 entradas, rechazo de rutas amplias/virtuales y sin seguir symlinks de directorios). (`malus-de-top-bar`: 47/47 pruebas no-hardware en verde.)
- [x] **M13 + B14:** `crates/common/src/ipc.rs` asegura directorios privados atómicos `0700` (`ensure_private_runtime_dir`), rechaza rutas `/tmp/malus-de-runtime-<uid>` ajenas o symlinkeadas y expone `connect_ipc_socket()`/`connect_verified_unix_socket()` con comprobación `SO_PEERCRED` en cliente (adoptado en `ipc.rs`, `common/src/clipboard.rs`, `clipboard`, `notifications`, `link`, `settings`, `branches`, `dock`, `top-bar`, `wallpaper` y `screenshot/recorder.rs`; `17/17` pruebas); eliminados los respaldos `/tmp` en `crates/terminal/src/shell_integration.rs` y `crates/branches/src/terminal_emu.rs` (`0700`/`0600` y rechazo de symlinks); socket de `malus-de-clipboard` con `0600`, `SO_PEERCRED`, tope de 16 clientes concurrentes y lectura de encabezado acotada a 8 KiB con timeout de 5 s (`11/11` pruebas); `CString` de entorno preasignados antes de `fork()` en `crates/terminal/src/pty.rs` (`15/15` pruebas).

#### Fase 12 — Higiene, CLI, registros y `crash-worker` (B7, B8, B9, B11, B12, B13) ✅ (2026-12-21)
- [x] **B7:** `sanitize_cups_queue_name` recorta `-` inicial/final y `is_safe_cups_arg` + `--` protegen `cupsenable`/`cupsdisable`, `cancel`, `lp` y `lpadmin` en `crates/settings/src/printers_pane.rs`; `hostnamectl set-hostname --` y recorte de `-` en `crates/settings/src/general_pane.rs`; `validate_package_names` + `--` en `dnf`/`apt`/`pacman` y `flatpak uninstall` en `crates/settings/src/storage_info.rs`; conexiones Wi-Fi abiertas/ocultas migradas a D-Bus (`connect_wifi_dbus` en `crates/settings/src/wifi_pane.rs` y `NetworkService::connect_to_ssid` vía `ActivateConnection`/`AddAndActivateConnection` en `crates/top-bar/src/services/network.rs`).
- [x] **B8 + B9:** `crates/notifications/src/main.rs` deja de registrar `summary`/`body` en `INFO`; `crates/common/src/crash.rs`, `crates/terminal/src/history.rs` y `crates/branches/src/network.rs` escriben con permisos `0600` (en carpetas `0700`), sin respaldos en `/tmp` compartido y eliminando contraseñas embebidas en URIs (`strip_uri_password`, `4/4` pruebas en verde); `printers_pane.rs` envía la página de prueba a `lp` por `stdin`; `crates/common/src/lib.rs` elimina `/tmp/malus-de-drag-anchor.txt`; `crates/screenshot/src/preview_ui.rs` emite el póster de vídeo por `pipe:1` dentro de `bwrap` sin archivos en `/tmp` ni `ffmpeg -y`; `crates/common/src/video_thumb.rs` pasa a `SHA-256` sin respaldo `/tmp` y `crates/link/src/localsend.rs` elimina el respaldo `/tmp` para `key.pem`.
- [x] **B11 + B12 + B13:** `services/crash-worker/src/index.js` hace *fail-closed* `CRASH_API_TOKEN` y `services/crash-worker/wrangler.toml` declara el binding `[[ratelimits]]` (`RATE_LIMITER`); percent-encoding en `share_email` (`crates/branches/src/app_window.rs`) y lectura acotada `Read::take(150_000)` en `read_text_preview_string` (`crates/branches/src/quick_look.rs`); `zeroize_string` en `crates/common/src/pam_auth.rs` aplicado en `crates/passwords/src/{model.rs, vault.rs}` (`Vault::forget` + `Drop`, `30/30` pruebas), `crates/session-lock/src/{main.rs, greeter.rs}` (`14/14` pruebas) y `crates/polkit-agent/src/main.rs`, cerrando además la carrera de `CancelAuthentication` durante `preparing`.

