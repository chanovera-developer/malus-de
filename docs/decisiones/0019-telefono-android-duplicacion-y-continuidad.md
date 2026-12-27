# ADR 0019 — Teléfono: duplicación de Android, cámara como webcam y continuidad con KDE Connect

**Fecha:** 2026-12-19 (actualizado 2026-12-23: Fases 1–5 implementadas)
**Estado:** Implementado parcialmente (Fases 1–5 ✅; Fase 6 de empaquetado COPR pendiente). Este documento es el plan de trabajo: cada fase se marca al terminarla para que otra sesión pueda retomarla.
**Módulos afectados:** `crates/link` (duplicación y cámara con adb/scrcpy, protocolo KDE Connect); `crates/settings` (sección del teléfono en PollenDrop y continuidad); `crates/notifications` (notificaciones del teléfono); `crates/top-bar` (widget del teléfono en el Centro de Control); `crates/clipboard`; `crates/ctl` (`malus-ctl link`); `automate-install.sh`, `docs/PACKAGE_MANIFEST.md`

---

## Contexto
En Ajustes > General > PollenDrop y continuidad, la sección «Widgets y duplicación del teléfono», con el interruptor «Widgets del teléfono», viene de macOS. Allí, el Mac muestra los widgets del iPhone y lo duplica en una ventana (Duplicación del iPhone). Está marcada «por implementar».

### Lo que no se puede hacer
- **iPhone (widgets y duplicación):** usan protocolos cerrados de Apple que solo funcionan entre un iPhone y un Mac con la misma cuenta de Apple. No hay forma documentada ni fiable de hacerlo desde Linux.
- **Widgets de Android en el escritorio:** Android dibuja los widgets dentro del lanzador del teléfono (`AppWidgetHost`) y no tiene ninguna forma de exportarlos a otro dispositivo. Habría que escribir una app de Android que los aloje y envíe su imagen, con un mantenimiento desproporcionado para lo que aporta.

### Lo que sí se puede hacer
- **Duplicación de Android:** `scrcpy` (Apache 2.0) muestra la pantalla de un Android en una ventana y lo controla con el ratón y el teclado. Pasa el audio (Android 11+) y comparte el portapapeles. Funciona por USB o por Wi-Fi y no instala ninguna app en el teléfono: usa la depuración de Android (`adb`).
- **Continuidad con Android:** el protocolo de **KDE Connect** está documentado y es libre. Su app para Android es oficial y está en Google Play y F-Droid. Con él, el equipo recibe las notificaciones del teléfono (y puede responderlas), ve su batería, comparte el portapapeles y archivos, hace sonar el teléfono y controla su reproducción. GSConnect, en GNOME, es una implementación propia del mismo protocolo, así que no es una idea nueva.
- **Ya existe un esbozo** en `crates/link`:
  - `protocol.rs` con los paquetes de identidad, ping, `findmyphone` y portapapeles.
  - Un hilo que escucha UDP en el puerto 1716 y solo registra lo que llega.
  - Métodos D-Bus vacíos: `GetConnectedDevices` (con un campo de batería), `RingDevice` y `SyncClipboard`.
  - `malus-ctl link` («integración móvil»).

## Decisión

### 1. La sección se rehace en torno a Android
- «Widgets y duplicación del teléfono» pasa a llamarse **«Teléfono Android»**.
- El interruptor «Widgets del teléfono» se quita: lo que promete no se puede cumplir. Lo más cercano es mostrar el estado del teléfono en el Centro de Control (punto 5).
- Dentro, tres partes: **Duplicación** (punto 2), **Cámara del teléfono** (punto 3, usa lo mismo que la duplicación) y **Continuidad** (punto 4). Un teléfono puede usar cualquier combinación.

### 2. Duplicación con scrcpy
- **Motor:** `scrcpy` como proceso hijo, lanzado y vigilado por el demonio `malus-de-link` (`crates/link/src/phone_mirror.rs`). Ajustes y la barra solo hablan con el demonio por D-Bus, nunca con adb ni scrcpy.
- **Detección de teléfonos:** `adb track-devices` en un hilo, para saber al momento qué teléfonos hay conectados por USB o Wi-Fi y si están autorizados.
- **Emparejamiento por Wi-Fi (Android 11+), con código QR:**
  1. Ajustes muestra un código QR con un nombre y una contraseña de un solo uso (`WIFI:T:ADB;S:<nombre>;P:<contraseña>;;`), el mismo formato que usa Android Studio.
  2. En el teléfono: Opciones de desarrollador > Depuración inalámbrica > «Vincular dispositivo con código QR».
  3. El demonio espera el servicio mDNS `_adb-tls-pairing._tcp` con ese nombre, ejecuta `adb pair` y después `adb connect`.
  - Como alternativa al QR, el código de 6 dígitos que muestra el teléfono («Vincular con código de sincronización»).
- **La ventana:**
  - `scrcpy --window-title=<nombre del teléfono>` con un `app_id` propio, para que el Dock y el compositor la traten como «Duplicación de Android».
  - Opciones fijas: teclado y ratón por HID (`--keyboard=uhid --mouse=uhid`), audio, mantener despierto, y apagar la pantalla del teléfono mientras se duplica (opcional).
- **Guía en Ajustes:** activar las Opciones de desarrollador (tocar 7 veces «Número de compilación») y la depuración USB o inalámbrica, con capturas por pasos. Es el mayor obstáculo para un usuario normal.
- **Revocar:** botón «Olvidar este teléfono» (`adb disconnect`), y la indicación de que en el teléfono se puede usar «Revocar autorizaciones de depuración».

### 3. Cámara del teléfono como webcam
La cámara del teléfono, normalmente mucho mejor que la del portátil, se ofrece a las apps del equipo como una webcam más («Cámara del teléfono»). Funciona en Zoom, Meet, Teams, OBS y el navegador.

- **Captura:** el mismo `scrcpy`, con la cámara como fuente en lugar de la pantalla y sin ventana:
  `scrcpy --video-source=camera --camera-facing=back|front --camera-size=… --camera-fps=… --v4l2-sink=/dev/videoN --no-playback`.
  - Necesita Android 12 o posterior y la depuración de Android, como la duplicación.
  - Por USB tiene menos latencia y no gasta batería; por Wi-Fi también funciona.
- **Cámara virtual: `v4l2loopback`** (opción principal):
  - Se carga con `exclusive_caps=1` (lo exige Chrome para verla como cámara) y `card_label="Cámara del teléfono"`.
  - Se configura una sola vez con `pkexec`, en `/etc/modules-load.d/` y `/etc/modprobe.d/`, para que exista en cada arranque.
  - El demonio busca el `/dev/videoN` cuyo nombre es «Cámara del teléfono», no un número fijo.
- **Respaldo sin módulo del kernel: cámara de PipeWire.**
  - Si `v4l2loopback` no está disponible, el demonio publica la imagen como fuente de vídeo de PipeWire. Firefox y Chrome la ven a través del portal de cámara.
  - Muchas apps (Zoom, Teams, algunas versiones de OBS) todavía solo ven cámaras V4L2, así que Ajustes avisa de que en ese modo no todas las apps la verán.
  - Cómo pasar la imagen de scrcpy a PipeWire (por ejemplo, decodificando su grabación con GStreamer y `pipewiresink`) se decide en la fase 0.
- **Micrófono del teléfono** (opcional): `--audio-source=mic` (Android 11+) y una entrada virtual de PipeWire («Micrófono del teléfono») para que las apps lo elijan como micrófono.
- **Ajustes:** en «Teléfono Android» > «Cámara del teléfono»:
  - Interruptor «Usar como webcam».
  - Cámara trasera o delantera.
  - Calidad (720p/1080p, 30/60 fps).
  - Micrófono del teléfono, con su propio interruptor.
  - Estado de la cámara virtual: lista, falta el módulo, o falta firmarlo.
- **Arranque bajo demanda:**
  - La captura no está encendida todo el rato. Arranca al activarla o, mejor, cuando una app abre la cámara virtual, y se detiene al cerrarla, para no gastar batería ni calentar el teléfono.
  - Detectar la apertura con `v4l2loopback` se estudia en la fase 0. Si no es posible, se enciende y apaga desde Ajustes y desde el widget del Centro de Control.
- **Indicador:** mientras la cámara del teléfono está en uso, la barra muestra el indicador de cámara, como con cualquier webcam.

### 4. Continuidad con el protocolo de KDE Connect, implementado en `malus-de-link`
- **Implementación propia en Rust,** dentro del demonio `malus-de-link` y sobre el esbozo actual. No se usa el demonio de KDE (`kdeconnectd`) (ver alternativas).
- **Transporte:**
  - Identidad por UDP en el puerto 1716.
  - Conexión TCP en el rango 1714–1764 con TLS y certificado propio autofirmado. Es una identidad aparte de la de LocalSend, porque KDE Connect liga el certificado al `deviceId`.
- **Emparejamiento:**
  - El del propio protocolo: petición y aceptación en los dos dispositivos, con una clave de verificación derivada de los dos certificados que se muestra en ambas pantallas.
  - La versión del protocolo (7 u 8) se fija en la fase 0 según lo que exija la app actual de Android.
  - Los teléfonos emparejados se guardan con su `deviceId` y la huella de su certificado, y cada conexión comprueba esa huella (la misma lección que la fase 0 del ADR 0018).
- **Funciones, por orden:**
  1. **Batería y conexión:** nivel, si carga, aviso de batería baja.
  2. **Buscar mi teléfono:** lo hace sonar aunque esté en silencio.
  3. **Portapapeles:** en los dos sentidos, con interruptor propio.
  4. **Notificaciones:** se muestran en el centro de notificaciones de Malus con el icono de la app. Se pueden descartar y, si la app lo permite, responder desde el equipo. En el teléfono, la app de KDE Connect deja elegir qué apps las envían.
  5. **Compartir archivos y enlaces:** desde «Compartir» y Branches. Lo recibido va a Descargas, como con PollenDrop.
  6. **Control de reproducción:** lo que suena en el teléfono aparece en los controles multimedia del Centro de Control (MPRIS).
- **Convivencia:** si `kdeconnectd` o GSConnect están en marcha, el puerto 1716 está ocupado. `malus-de-link` no arranca su parte de KDE Connect y Ajustes lo explica, en lugar de pelear por el puerto.

### 5. Estado del teléfono en el Centro de Control
Sustituye a «Widgets del teléfono» con un widget de Malus «Teléfono»:
- Nombre y batería del teléfono emparejado.
- «Buscar» (hacer sonar).
- «Duplicar» (abre scrcpy si el teléfono está disponible por adb).
- «Cámara» (activa o desactiva la cámara del teléfono como webcam).
- Si no hay teléfono, el widget no aparece.

### 6. Privacidad
- Todo viaja por la red local, cifrado, y solo con teléfonos emparejados.
- Las notificaciones del teléfono no se guardan en disco más allá del historial normal del centro de notificaciones.
- Duplicar y usar la cámara exigen la depuración de Android, que da mucho control sobre el teléfono. Ajustes lo dice al activarla y explica cómo revocarla.
- La imagen de la cámara va del teléfono al equipo por USB o por la red local, y no sale de ahí salvo que una app (por ejemplo, la de videollamadas) la envíe.
- En «Datos y la privacidad» se añade la fila «Teléfono Android».

## Alternativas descartadas
- **Usar `kdeconnectd` y hablar con su D-Bus:** menos trabajo de protocolo, pero arrastra KDE Frameworks y Qt (más de 100 MB en un sistema GNOME), además de su propio indicador y sus avisos. No encaja con el resto de Malus.
- **Una app propia de Malus para Android:** permitiría widgets e integración más profunda, pero exige publicar y mantener una app. La de KDE Connect ya existe, es libre y la mantiene una comunidad activa.
- **Apps de webcam de terceros (DroidCam, Iriun):** necesitan su propia app en el teléfono, a menudo con publicidad o de pago para la alta resolución, y su cliente de Linux no se integra con el escritorio. scrcpy ya da lo mismo sin instalar nada en el teléfono.
- **Duplicar con la función de proyección de Android (Miracast/Cast):** solo muestra la pantalla, sin control. Además, Miracast en Linux es poco fiable.
- **Waydroid o Android en el equipo:** es otra cosa (ejecutar apps de Android en el equipo), no continuidad con tu teléfono.

## Limitaciones aceptadas
- **Sin iPhone:** ni widgets ni duplicación.
- **Sin widgets de Android:** solo el estado del teléfono en el Centro de Control.
- **La duplicación exige la depuración de Android.** Sin ella no hay duplicación. La continuidad (KDE Connect) no la necesita.
- **Wi-Fi:** emparejar por Wi-Fi exige Android 11 o posterior. Antes, solo USB.
- **Cámara:** exige Android 12 o posterior. Algunos fabricantes limitan qué cámaras (gran angular, teleobjetivo) se pueden abrir desde fuera de su app de cámara.
- **Fabricantes:** algunas capas (MIUI/HyperOS, sobre todo) exigen pasos extra para permitir el control desde adb. La guía lo menciona.

## Riesgos
- **Disponibilidad de scrcpy:** está en los repositorios de Debian, Ubuntu y Arch, pero no en los oficiales de Fedora. **Decisión:** se publica en un **COPR propio de Malus** para no depender del COPR de otra persona. Ese COPR podrá alojar después los paquetes de Malus DE.
- **Cambios del protocolo de KDE Connect:** la app de Android ha subido de versión de protocolo y ha endurecido el emparejamiento. Hay que seguir sus versiones y probar con la app real.
- **Optimización de batería en Android:** puede cerrar la app de KDE Connect en segundo plano. La guía indica excluirla.
- **`v4l2loopback` no viene con el kernel.** **Decisión:** no se empaqueta en un repositorio propio. Se usa el de la distribución:
  - En Fedora, RPM Fusion free (`akmod-v4l2loopback`).
  - En Debian, Ubuntu y Arch, el paquete DKMS oficial.
  - Un repositorio propio no evitaría el paso de Secure Boot: compilado en el equipo exige la misma clave local, y precompilado exigiría registrar una clave de Malus. Además obligaría a publicar un módulo para cada kernel de Fedora (casi cada semana). Y una clave de Malus registrada en el firmware permitiría firmar cualquier módulo que esos equipos aceptarían.
  - **Con Secure Boot activado,** el módulo tiene que estar firmado: hay que registrar una clave (MOK) una vez y confirmarla en la pantalla azul al reiniciar. Es el paso más incómodo para un usuario normal. Ajustes lo guía, y si no se hace queda el respaldo de PipeWire.
  - Cada actualización del kernel recompila el módulo. Si falla, la cámara virtual desaparece hasta que se arregle.
- **Redes que bloquean UDP de difusión:** como en el ADR 0018, se puede añadir el teléfono por IP.

---

## Fases

### Fase 0 — Prototipo manual ⬜
- [ ] `adb` y `scrcpy` por USB y por Wi-Fi (emparejamiento con QR y con código) con un teléfono real: latencia, audio, teclado y ratón por HID.
- [ ] Compilar scrcpy desde su código en un COPR de prueba para Fedora.
- [ ] Cámara: comprobar `--video-source=camera` con un teléfono real (Android 12+), latencia por USB y por Wi-Fi.
- [ ] App de KDE Connect actual contra el esbozo de `malus-de-link`: capturar la identidad que envía y fijar la versión del protocolo y el emparejamiento que exige.

### Fase 1 — Duplicación en el demonio ✅ (2026-12-23)
- [x] `crates/link/src/phone_mirror.rs`: seguimiento de teléfonos ADB (USB/Wi-Fi), lanzar y vigilar `scrcpy` (`--keyboard=uhid --mouse=uhid --stay-awake`, opcional `--turn-screen-off`), emparejamiento por QR (`WIFI:T:ADB;S:...;P:...;;` + mDNS `_adb-tls-pairing._tcp`) y por código de 6 dígitos.
- [x] D-Bus en `org.malus_de.Link`: `GetAndroidStatusJson`, `StartWirelessQrPairing`, `CancelWirelessPairing`, `PairAndroidWithCode`, `MirrorAndroidDevice`, `StopAndroidMirror`, `ForgetAndroidDevice`.

### Fase 2 — Ajustes: «Teléfono Android» ✅ (2026-12-23)
- [x] Sección renombrada a «Teléfono Android» y retirada la etiqueta «por implementar» y «Widgets del teléfono» en `crates/settings/src/general_pane.rs` y `crates/settings/src/link_phone.rs`.
- [x] Parte Duplicación: teléfonos detectados, «Emparejar por Wi-Fi…» (modal con código QR renderizado con `qrcode` y pestaña de código de 6 dígitos), «Duplicar / Detener», «Olvidar» y guía paso a paso de depuración.

### Fase 2b — Cámara del teléfono como webcam ✅ (2026-12-23)
- [x] `crates/link/src/phone_camera.rs`: `scrcpy --video-source=camera --v4l2-sink` con detección en sysfs de `v4l2loopback` («Cámara del teléfono»), respaldo automático PipeWire/GStreamer (`gst-launch-1.0 ... ! pipewiresink`) cuando falta el módulo o Secure Boot lo bloquea, y micrófono virtual opcional vía `pactl`.
- [x] Script `scripts/malus-de-phone-camera-setup.sh` con `pkexec` y detección del estado de `v4l2loopback`.
- [x] D-Bus: `GetPhoneCameraStatusJson`, `StartPhoneCamera`, `StopPhoneCamera`, `SetupPhoneCameraModule`.
- [x] Ajustes: tarjeta «Cámara del teléfono como webcam» (interruptor, cámara trasera/delantera, 1080p/720p, 30/60 fps, micrófono y estado) + acceso directo en el Centro de Control.

### Fase 3 — KDE Connect: transporte y emparejamiento ✅ (2026-12-23)
- [x] `crates/link/src/kdeconnect.rs` y `protocol.rs`: identidad UDP 1716, servidor/cliente TCP 1714–1764 con TLS mutuo, certificado y `deviceId` propios (`0600`).
- [x] Emparejamiento con clave de verificación simétrica; almacén `kdeconnect_devices.json` (`0600`) comprobando la huella TLS en cada reconexión.
- [x] Detección de convivencia con `kdeconnectd` / GSConnect (`org.kde.kdeconnect` y puerto 1716) con aviso en Ajustes.
- [x] Ajustes: parte Continuidad con lista de teléfonos, «Buscar teléfonos», «Emparejar / Aceptar / Hacer sonar / Quitar» e interruptores por función.

### Fase 4 — Funciones de continuidad ✅ (2026-12-23)
- [x] Batería (con aviso de batería baja), buscar mi teléfono y portapapeles bidireccional anti-bucle (`GetConnectedDevices`, `RingDevice`, `SyncClipboard` y `PublishUniversalClipboard`).
- [x] Notificaciones en `org.freedesktop.Notifications` con acción `inline-reply` conectada a `NotificationReplied` y descarte bidireccional por `NotificationClosed`.
- [x] Compartir archivos y enlaces (`ShareFile`, `ShareKdeConnectUrl`) y control multimedia (`SendKdeConnectMediaAction` / MPRIS).

### Fase 5 — Centro de Control y privacidad ✅ (2026-12-23)
- [x] Widget «Teléfono Android» en el Centro de Control (`crates/top-bar/src/ui/link_panel.rs`: nombre, batería, Duplicar, Cámara y Buscar), además de `malus-de-ctl link {status,ring,share,pair-code,mirror,camera}`.
- [x] Fila «Teléfono Android» añadida en «Datos y la privacidad» (`crates/settings/src/link_privacy.rs`).

### Fase 6 — Paquetes ⬜
- [ ] COPR de Malus con `scrcpy` (empaquetado desde el código fuente, con su servidor para Android), actualizado con cada versión.
- [x] `android-tools` y `scrcpy` en el instalador (`automate-install.sh`) y en `PACKAGE_MANIFEST.md` (en Fedora habilitando el COPR `zeno/scrcpy`, configurable con `MALUS_SCRCPY_COPR` cuando exista el COPR propio; en Debian/Ubuntu y Arch desde repos oficiales).
- [ ] `v4l2loopback` como paquete opcional desde la distribución (RPM Fusion free en Fedora, DKMS oficial en Debian/Arch), con la guía de Secure Boot.
- [x] Reglas de cortafuegos para los puertos 1714–1764 (`scripts/malus-de-link-firewall.sh --with-kdeconnect`).
