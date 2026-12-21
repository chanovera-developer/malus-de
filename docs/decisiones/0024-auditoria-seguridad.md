# ADR 0024 — Auditoría de seguridad del proyecto y plan de corrección

**Fecha:** 2026-12-21
**Estado:** Implementado (2026-12-21). Pendiente: pruebas en pantalla de las fases 1–6, quitar los grupos `video` e `input` del usuario `greeter` y aislar `ffplay` y la extracción de archivos comprimidos.
**Módulos afectados:**
- `crates/common` (`apps.rs`, `pam_auth.rs`, nuevo `sandbox.rs`).
- `crates/branches` y `crates/wallpaper`: apertura de lanzadores `.desktop`, miniaturas y vista rápida.
- `crates/compositor` (`state.rs`): protocolos Wayland con privilegios.
- `crates/settings` (`wifi_pane.rs`): escritura de archivos del sistema con `pkexec`.
- `crates/link` (`localsend.rs`, `main.rs`).
- `scripts/malus-greeter`, `scripts/install-greeter.sh`, `scripts/install-session.sh`, `automate-install.sh`.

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

