# ADR 0018 — Graft: continuidad entre equipos con Malus DE, sin cuenta (emparejamiento y actividad compartida)

**Fecha:** 2026-12-19 (actualizado 2026-12-23: Fases 1–5 implementadas)
**Estado:** Implementado parcialmente (Fases 0–5 ✅; Fase 6 pendiente). Este documento es el plan de trabajo: cada fase se marca al terminarla para que otra sesión pueda retomarla.
**Módulos afectados:** `crates/link` (identidad TLS, emparejamiento, canal de actividad); `crates/common` (tipos de actividad e IPC); `crates/settings` (PollenDrop y continuidad: «Mis equipos», interruptor «Graft»); `crates/dock` (icono de Graft); `crates/branches` y las demás apps que adopten Graft; `crates/clipboard` (fase del portapapeles universal)

---

## Contexto
En macOS, Handoff permite empezar algo en un dispositivo y seguirlo en otro: el Dock del segundo muestra el icono de la app y, al pulsarlo, abre lo mismo en el mismo punto. Apple lo apoya en dos cosas: Bluetooth LE para saber qué dispositivos están cerca, e iCloud para saber que son del mismo dueño y pueden confiar entre sí.

Malus DE no tiene versión móvil ni cuentas, pero la misma idea tiene sentido entre dos equipos con Malus (sobremesa y portátil). En Malus se llama **Graft** (injerto): unir una rama de un árbol a otro, en la línea de Malus, Branches y Canopy. En Ajustes > General > PollenDrop y continuidad ya existe el interruptor «Graft» (preferencia `handoff_enabled`, nombre heredado), marcado «por implementar».

La pregunta inicial era si hace falta un sistema de cuentas para empezar. **No hace falta.** La cuenta de iCloud solo resuelve la confianza entre dispositivos, y eso se puede conseguir emparejando los equipos. PollenDrop ya tiene casi todo lo necesario:

- **Descubrimiento** de equipos cercanos en la red local (LocalSend: multicast `224.0.0.167:53317` y servidor HTTPS en el mismo puerto).
- **Identidad por equipo:** cada equipo tiene un certificado TLS propio (`ensure_tls_identity`), y su huella SHA-256 es su identificador.
- **Lista de confianza:** `trusted_fingerprints` (`trusted_peers.json` en `~/.local/share/malus-de/link/`), que usa «Sólo contactos».
- **Foco de la app activa:** el compositor ya emite `IpcMessage::ActiveAppChanged` (`crates/common/src/ipc.rs`).

### Lo que hoy no sirve como base de confianza
Revisando `crates/link/src/localsend.rs`:

1. **El cliente acepta cualquier certificado** (`connect_accept_certificate(|_, _, _| true)`), y el servidor no pide certificado al cliente.
2. **La huella la declara el propio equipo** en su anuncio (`info.fingerprint`) y no se comprueba contra el certificado de la conexión. «Sólo contactos» decide con esa huella declarada, así que un equipo de la misma red puede hacerse pasar por un contacto copiando su huella.
3. **La confianza se concede sola:** `mark_peer_trusted` añade a la lista a cualquier equipo al que se le envía un archivo.

Esto vale para compartir archivos con un aviso de aceptación. No vale para Graft, que expone lo que estás haciendo (documentos, URLs, carpetas) y abre cosas en tu equipo. La fase 0 lo corrige.

## Decisión

### 1. Confianza por emparejamiento, no por cuenta
- **«Mis equipos» es una lista aparte de «Contactos de PollenDrop conocidos».** Un contacto puede enviarte archivos en «Sólo contactos»; un equipo tuyo, además, ve tu actividad y comparte el portapapeles. Nunca se pasa de una lista a la otra automáticamente.
- **Se entra en «Mis equipos» solo emparejando de forma explícita** (punto 3). Enviar un archivo no empareja.
- **La identidad es la huella SHA-256 del certificado TLS**, comprobada en cada conexión (punto 2).

### 2. Huella ligada al certificado (TLS mutuo)
- **Al conectar como cliente:** calcular la SHA-256 del certificado que presenta el otro equipo y compararla con la huella esperada (la del anuncio o la guardada al emparejar). Si no coincide, se corta la conexión.
- **Al conectar como cliente, además:** presentar nuestro certificado como certificado de cliente, para que el otro equipo pueda comprobarnos.
- **Al recibir como servidor:** pedir certificado de cliente (`TlsAuthenticationMode::Requested`, opcional). Si el emisor presenta uno y su huella no es la que anuncia, se rechaza siempre, sea cual sea la visibilidad. Las peticiones del canal de Graft solo se atienden si el certificado del cliente está en «Mis equipos».
- **Emisores sin certificado de cliente (apps LocalSend):** las apps oficiales no presentan certificado de cliente, así que con lo anterior no se podría comprobar a un contacto que use LocalSend. En «Sólo contactos», si la huella anunciada es de un contacto y no llegó certificado, PollenDrop **se conecta de vuelta a la IP de origen** de la conexión, en el puerto anunciado, y exige que el certificado que encuentre tenga esa huella. Suplantar a un contacto exigiría entonces, además, falsificar su IP en la red (ARP spoofing).
- **Emisores por HTTP:** no tienen certificado, así que su identidad no se puede comprobar. En «Todos» se aceptan como siempre; en «Sólo contactos» se rechazan.
- **Compatibilidad:** las apps LocalSend siguen pudiendo enviar y recibir como hasta ahora, sin acceso al canal de Graft. Su huella en HTTPS es la SHA-256 del DER de su certificado, la misma que se comprueba aquí.
- **Renovación:** si un equipo regenera su certificado, deja de ser reconocido y hay que emparejarlo otra vez. Es lo esperado: un certificado nuevo es una identidad nueva.

### 3. Emparejamiento con un código de un solo uso (PAKE)
1. En el equipo A, Ajustes > PollenDrop y continuidad > «Mis equipos» > «Añadir equipo…» muestra un código de 6 dígitos y espera unos minutos.
2. En el equipo B se elige A en la lista de equipos cercanos y se escribe el código.
3. Los dos ejecutan **SPAKE2** (crate `spake2`, RustCrypto) con el código como contraseña, sobre la conexión TLS e incluyendo las dos huellas en la transcripción. Si el código coincide, los dos obtienen la misma clave y cada uno confirma la huella del otro.
4. Cada equipo guarda al otro en «Mis equipos» con su nombre, modelo y fecha.

**Por qué PAKE y no un HMAC del código:** con un HMAC, quien intercepte el intercambio prueba el millón de códigos sin conexión en segundos. Con SPAKE2, un atacante activo solo tiene un intento por emparejamiento. Además, A invalida el código tras 3 intentos fallidos o al caducar.

**Descartado: comparar un número en las dos pantallas** sin compromiso previo. Un atacante puede generar certificados hasta que los dos números coincidan (unos 10⁶ intentos, factible). Bluetooth lo evita con compromisos y nonces, y eso es más complejo que usar SPAKE2.

### 4. Grupo de equipos: la «cuenta» local
Al emparejar el primer par se crea un **grupo de equipos** con una clave propia (Ed25519) y un identificador. Esa clave viaja cifrada al equipo que se une.
- **Para lo que sirve:**
  - Al emparejar un tercer equipo con cualquiera del grupo, recibe la lista firmada del grupo y confía en todos sin emparejarse uno a uno.
  - Quitar un equipo desde cualquiera de ellos publica una lista nueva firmada, que los demás aplican.
- **Para lo que no sirve:** no es una cuenta en un servidor. Si mañana existe una cuenta de Malus, el grupo puede guardarse en ella como una forma más de unirse, sin cambiar el protocolo.

La primera versión puede limitarse a pares (fases 1–3) y añadir el grupo después (fase 6), pero el formato de «Mis equipos» se diseña desde el principio para guardar el identificador de grupo.

### 5. Actividad: qué se comparte
Una actividad describe lo que haces en la app activa:

```rust
pub struct GraftActivity {
    pub activity_type: String,      // «malus.branches.folder», «malus.web.page», …
    pub app_id: String,             // id de la app de escritorio (.desktop)
    pub title: String,              // lo que se ve en el aviso del Dock
    pub target: GraftTarget,      // Url(String) | File { path, size, mtime } | None
    pub state: serde_json::Value,   // estado propio de la app (posición, selección…)
    pub updated_at: u64,            // segundos UNIX
}
```

- **Publicación:** las apps publican y retiran su actividad por D-Bus en el demonio de PollenDrop (`org.malus_de.Link.Graft`: `PublishActivity(app_id, json)` y `ClearActivity(app_id)`). Cada app guarda la suya; el demonio solo anuncia la de la app que tiene el foco, según `ActiveAppChanged` del compositor.
- **Anuncio:** el multicast solo dice que hay una actividad nueva (un contador), nunca su contenido. Los equipos de «Mis equipos» piden el contenido por el canal TLS mutuo (`GET /api/malus/v1/graft/activity`). Así nadie en la red ve títulos, rutas ni URLs.
- **Caducidad:** una actividad sin cambios deja de ofrecerse a los 8 minutos, y deja de ofrecerse al bloquear la pantalla o suspender el equipo.
- **Requisito de proximidad:** misma red local. No se usa Bluetooth LE en la primera versión. Queda como mejora para detectar proximidad física y no ofrecer Graft entre equipos en salas distintas de la misma red.

### 6. Recepción: el icono en el Dock
- El Dock del otro equipo muestra al final un icono con la app y una insignia del equipo de origen, con el aviso «<App> desde <Equipo>».
- **Al pulsarlo:**
  - **URL:** se abre con la app indicada o con el navegador predeterminado.
  - **Archivo:**
    - Si la misma ruta existe en este equipo con el mismo tamaño y fecha (por ejemplo, una carpeta sincronizada del ADR 0017), se abre la copia local.
    - Si no, se pide el archivo al equipo de origen por PollenDrop y se guarda en Descargas.
  - **Estado de la app:** se lanza la app con `--graft <ruta a un JSON temporal>` o por activación D-Bus. Una app que no lo admite se abre con el destino (URL o archivo) y se ignora el resto.
- Si hay varios equipos con actividad, se muestra la más reciente.

### 7. Portapapeles universal (después de Graft)
Va sobre el mismo canal y la misma confianza:
- Al copiar en A, el demonio anuncia a «Mis equipos» que hay un portapapeles nuevo, con el tipo y el tamaño.
- B lo trae al momento si es pequeño (texto, imágenes de hasta unos pocos MB) y lo pone en su portapapeles a través de `crates/clipboard`. Si es grande, lo trae al pegar.
- Caduca a los 2 minutos, como en macOS.
- Hoy `SyncClipboard` del demonio solo registra un mensaje; esta fase lo implementa.

### 8. Ajustes
En Ajustes > General > PollenDrop y continuidad:
- **Interruptor «Graft»**, con la descripción «Continúa en este equipo lo que empezaste en otro de tus equipos con Malus, y al revés…»: activa o desactiva publicar y recibir actividad. La preferencia sigue llamándose `handoff_enabled` para no perder el valor guardado. Se quita la marca «por implementar» cuando la fase 4 esté hecha.
- **Fila nueva «Mis equipos»:** lista de equipos emparejados con «Añadir equipo…» y «Quitar».
- El texto del modal «Acerca de PollenDrop y la privacidad» y la fila de «Datos y la privacidad» se amplían con Graft: qué se comparte, con quién y cuánto dura.

## Alternativas descartadas
- **Cuenta de Malus con servidor desde el principio:** exige servidores, registro y su política de privacidad. Contradice «no necesitas una cuenta de Malus» y no hace falta para equipos en la misma red. Queda como posible forma de unirse al grupo (punto 4) y para Graft entre redes distintas (con un relay).
- **KDE Connect:** su protocolo y su emparejamiento resuelven algo parecido, pero está pensado para teléfono ↔ equipo y no tiene concepto de actividad de app. Duplicaría el descubrimiento que ya hace PollenDrop.
- **Confiar en la huella declarada,** como hace hoy «Sólo contactos»: suplantable desde la misma red (ver Contexto).
- **Mandar la actividad en el multicast:** cualquiera en la red vería títulos y rutas.

## Limitaciones aceptadas
- **Solo en la misma red local.** Entre redes distintas haría falta un relay, y con él un servidor.
- **Solo apps que adopten la API.** El resto no ofrece Graft. Las primeras serán Branches (carpeta abierta) y el navegador (URL), que es lo más útil con menos trabajo.
- **Sin Bluetooth LE:** dos equipos en la misma red pero en sitios distintos se ofrecen Graft igual.
- **Sin interoperabilidad con Apple:** el Handoff de Apple usa un protocolo propio ligado a iCloud.

## Riesgos
- **Redes que bloquean multicast o aíslan clientes** (Wi-Fi de invitados, algunas de empresa): el descubrimiento falla. Se puede añadir un equipo por IP como recurso.
- **Cambio de comportamiento en «Sólo contactos»:** al exigir huella ligada al certificado (fase 0), contactos guardados con una huella declarada que no corresponde a su certificado dejarán de reconocerse. Es el comportamiento correcto, pero hay que avisarlo.
- **Abrir el estado recibido en una app:** el JSON viene de otro equipo, aunque sea de confianza. Las apps deben validarlo como entrada no confiable: rutas dentro de lo permitido, URLs solo `http`/`https`, nada que se ejecute.

---

## Fases

### Fase 0 — Identidad comprobada en PollenDrop ✅ (2026-12-19)
- [x] Cliente: comparar la SHA-256 del certificado del otro equipo con la huella esperada y cortar si no coincide (`PeerAuth`, `connect_peer_stream`). Presentar nuestro certificado como certificado de cliente.
- [x] Servidor: pedir certificado de cliente y pasar su huella a los manejadores HTTP (`wrap_incoming_stream`). Un certificado que no corresponde a la huella anunciada se rechaza en `register` y `prepare-upload`.
- [x] «Sólo contactos» decide con la huella comprobada: por el certificado de cliente o, sin él, conectándose de vuelta al emisor (`verify_sender_by_callback`).
- [x] Un equipo solo pasa a ser contacto después de un envío cuya conexión comprobó su identidad (antes se añadía antes de conectar).
- [x] (2026-12-22) Además, tiene que haber aceptado el envío y por HTTPS. `trusted_peers.json` guarda nombre, modelo y fecha, y Ajustes permite ver y quitar contactos.
- [x] Pruebas: huella del certificado igual a la de openssl; no se envía a un certificado ajeno; en «Sólo contactos», contacto con certificado aceptado, otro certificado con la huella del contacto rechazado, emisor sin certificado y sin vuelta posible rechazado, desconocido rechazado, y emisor sin certificado comprobado por la vuelta aceptado.
- [x] Recibir de un Mac con la app oficial de LocalSend (2026-12-27, en uso real).
- [ ] Probar con las apps oficiales de LocalSend en Android, iOS y Windows, en los dos sentidos; enviar a un Mac, y «Sólo contactos».

### Fase 1 — «Mis equipos» y emparejamiento ✅ (2026-12-23)
- [x] Almacén `my_devices.json` (`0600` atómico, huella, nombre, modelo, fecha, `group_id` opcional) separado de `trusted_peers.json` en `crates/link/src/graft_pairing.rs`.
- [x] SPAKE2 (`spake2` + `hmac`) con código aleatorio de 6 dígitos, caducidad de 3 min y tope de 3 intentos fallidos; endpoints mTLS `/api/malus/v1/graft/pair/{start,finish}` y métodos D-Bus `StartPairing`, `CancelPairing`, `JoinPairing`, `ListMyDevicesJson`, `RemoveMyDevice`.
- [x] Ajustes (`crates/settings/src/link_my_devices.rs`): fila «Mis equipos» con «Añadir equipo…» (modal con código + cuenta atrás o selector de equipo cercano / IP manual) y «Quitar».

### Fase 2 — Canal de actividad ✅ (2026-12-23)
- [x] Tipos `GraftActivity`, `GraftTarget`, `RemoteGraftOffer` y `MyDevice` con validadores estrictos (sin `.desktop`, URLs solo `http`/`https`, sin `..`, `state` ≤ 16 KiB) en `crates/common/src/graft.rs`.
- [x] D-Bus `PublishGraftActivity` / `ClearGraftActivity` / `GetRemoteGraftOfferJson` / `ActivateRemoteGraft` + señal `GraftOfferChanged`; selección de actividad por `ActiveAppChanged` del compositor.
- [x] Contadores opacos `graftSeq`/`clipSeq` en multicast (cero metadatos en claro); `GET /api/malus/v1/graft/activity` y `POST /api/malus/v1/graft/file` solo con TLS mutuo y equipo en `my_devices.json`; caducidad a 8 min, pausa por `SessionLockChanged` y `login1.PrepareForSleep`.

### Fase 3 — Primeras apps ✅ (2026-12-23)
- [x] Branches (`crates/branches`) publica la carpeta abierta y su `view_mode`, y los restaura mediante `--graft <JSON 0600>`.
- [x] Terminal (`crates/terminal`) publica el directorio de trabajo actual (`cwd` portátil, nunca comandos ni historial) y abre en el directorio remoto con `--working-directory`.
- [x] Navegador: extensión Manifest V3 (`data/graft-browser-extension/`) + puente Native Messaging (`malus-de-ctl graft native-host` / `publish-url`), ignorando ventanas privadas/incógnito y esquemas fuera de `http`/`https`.

### Fase 4 — Dock y Ajustes ✅ (2026-12-23)
- [x] Icono de Graft en el Dock (`crates/dock/src/main.rs`) con insignia del dispositivo de origen, tooltip «<App> desde <Equipo>», integración en ampliación y apertura de URL, archivo local, archivo remoto (descarga mTLS a Descargas) o estado de app.
- [x] Interruptor «Graft» funcional conectado a D-Bus (`SetGraftEnabled`); retirada la etiqueta «por implementar» de Continuidad.
- [x] Textos de privacidad ampliados en `crates/settings/src/link_privacy.rs` y catálogos `es`/`en`.

### Fase 5 — Portapapeles universal ✅ (2026-12-23)
- [x] Anuncio (`clipSeq`) y recogida mTLS (`GET /api/malus/v1/graft/clipboard`, máx. 4 MiB, rechazo de SVG, caducidad de 2 minutos) entre «Mis equipos»; integración con `crates/clipboard` mediante `malus_de_common::clipboard::inject_remote` y bandera anti-bucle `remote_origin`, preservando el filtrado de secretos (`x-kde-passwordManagerHint` y heurísticas).
- [x] Interruptor «Portapapeles universal» en Ajustes (`universal_clipboard_enabled`, D-Bus `SetUniversalClipboardEnabled`).

### Fase 6 — Grupo de equipos ⬜
- [ ] Clave Ed25519 del grupo, lista firmada de miembros, unión de un tercer equipo y baja propagada.
