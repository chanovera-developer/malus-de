# ADR 0025 — Continuidad espacial sobre Graft: Control Universal, Pantalla Externa Virtual y Ventana Remota Individual

**Fecha:** 2026-12-23
**Estado:** Implementado
**Módulos afectados:** `crates/common` (`spatial.rs`, `ipc.rs`), `crates/compositor` (`spatial.rs`, `state.rs`, `backend/drm.rs`, `backend/winit.rs`), `crates/link` (túnel mTLS `/api/malus/v1/graft/spatial`, D-Bus), `crates/spatial-viewer` (visor GTK4 para pantalla externa virtual y ventana remota), `crates/settings` (`displays_pane.rs`), `crates/ctl` (`spatial` CLI)

---

## Contexto
Con **Graft** ([ADR 0018](0018-graft-continuidad-entre-equipos-sin-cuenta.md)) ya existe confianza criptográfica entre los equipos propios del usuario (`my_devices.json`, emparejados con SPAKE2 sobre TLS mutuo en el puerto `53317/TCP`). Sobre esa base de confianza, los usuarios con varios equipos Malus DE en la misma red local necesitan tres capacidades de continuidad espacial:

1. **Control Universal (Universal Control):** cruzar el puntero por el borde izquierdo o derecho del monitor hacia otro equipo de «Mis equipos» para controlar ambos escritorios con un solo teclado y ratón.
2. **Pantalla Externa Virtual (estilo Sidecar):** extender el escritorio del Equipo A creando un monitor virtual en `malus-de-compositor` que se transmite en baja latencia al Equipo B a pantalla completa, devolviendo puntero, rueda y teclado al monitor virtual.
3. **Ventana Remota Individual (*Seamless Remote Window*):** exportar una ventana concreta del Equipo A (renderizada aislada fuera de pantalla vía `capture_window_offscreen`) para que aparezca como una ventana independiente y redimensionable en el Equipo B, reenviando foco, ratón, teclado y redimensionamiento a la ventana original en el Equipo A.

## Decisión

### 1. Plano de transporte unificado sobre mTLS (`POST /api/malus/v1/graft/spatial`)
- Reutiliza el puerto `53317/TCP` de `malus-de-link` (cero puertos nuevos ni cambios en firewall) mediante upgrade HTTP/1.1 `101 Switching Protocols` (`Upgrade: malus-spatial-v1`).
- **Exigencia mTLS estricta:** solo se acepta si el certificado cliente TLS pertenece a `my_devices.json`. Contactos de LocalSend y desconocidos reciben `403 Forbidden`.
- **Enmarcado binario (`crates/common/src/spatial.rs`):** `[u8 tag][u32 BE payload_len][payload]` con cota estricta `MAX_SPATIAL_FRAME_BYTES = 16 MiB` y validación de coordenadas/dimensiones.
  - Mensajes de control (`Hello`, `Ack`, `WindowMeta`, `ResizeRequest`, `CloseSession`, `Ping`, `Pong`) e input (`InputEnter`, `InputLeave`, `PointerMotion`, `PointerButton`, `PointerAxis`, `KeyEvent`).
  - Mensajes de vídeo (`VideoFrame`): carga binaria JPEG (codificada con `gdk-pixbuf` en hilo dedicado, calidad configurable 60–95) o RGBA crudo para pruebas/ventanas con transparencia.

### 2. Socket binario local dedicado (`$XDG_RUNTIME_DIR/malus-spatial.sock`)
- El socket JSON `malus-de-ipc.sock` (cota 64 KiB) queda reservado a control ligero (`ConfigureUniversalControl`, `CreateVirtualOutput`, `DestroyVirtualOutput`, `StartRemoteWindow`, `StopRemoteWindow`).
- Los frames de vídeo y eventos de input de alta frecuencia circulan por `$XDG_RUNTIME_DIR/malus-spatial.sock` (`0600`, verificación `SO_PEERCRED` mismo UID) usando el mismo enmarcado `SpatialPacket`.

### 3. Seguridad e invariantes (ADR 0024)
- **Bloqueo y suspensión:** cuando `state.is_session_locked()` es verdadero (o llega `PrepareForSleep`), se corta cualquier captura remota de teclado/puntero, se rechaza cualquier inyección de input remoto y se detienen los streams de vídeo salientes.
- **Escape físico garantizado:** `Ctrl+Alt+Esc` libera localmente la captura de Control Universal aunque el equipo remoto deje de responder o se caiga la red.
- **Nada se retiene sin túnel** (2026-12-27): el compositor solo aparta el teclado y el ratón locales cuando hay un túnel abierto que los reciba. Los bordes los activa `malus-de-link` al arrancar, no la configuración.
- **Límites estrictos:** resoluciones acotadas (`320..=7680` × `240..=4320`), FPS acotados (`5..=60`), coordenadas `NaN`/infinitas descartadas y tiempo de espera de latido (`Ping`/`Pong`) para limpiar sesiones huérfanas.

### 4. Visor nativo (`crates/spatial-viewer` -> `malus-de-spatial-viewer`)
- Al aceptar un túnel `VirtualDisplay` o `RemoteWindow`, `malus-de-link` crea un socket Unix efímero (`0600`) en `$XDG_RUNTIME_DIR/malus-spatial-view-<id>.sock` y lanza `malus-de-spatial-viewer`:
  - `--mode display`: ventana GTK4 a pantalla completa con barra flotante discreta (nombre del equipo + botón Desconectar + atajo `Ctrl+Alt+Esc`).
  - `--mode window`: ventana GTK4 independiente con el título de la ventana remota; al redimensionar envía `ResizeRequest` con debounce y al cerrar envía `CloseSession`.
  - Captura movimiento de ratón, clics, rueda y teclado (`EventControllerMotion`, `GestureClick`, `EventControllerScroll`, `EventControllerKey`) y los devuelve por el socket al túnel mTLS.

### 5. Integración en Ajustes y CLI
- **Ajustes › Pantallas (`displays_pane.rs`):**
  - Se activan los 3 interruptores de Control Universal en *Avanzado…* (retirando «por implementar»).
  - *Actualización (2026-12-29):* todo ello está en **Ajustes > General > PollenDrop y continuidad**, junto a «Mis equipos» (`crates/settings/src/link_spatial.rs`). Pantallas solo trata las de este equipo.
  - Nueva tarjeta *Continuidad entre equipos*: asignación de **Borde izquierdo** y **Borde derecho** a equipos de «Mis equipos», y control de **Pantalla externa virtual** (equipo, resolución, lado y Conectar/Desconectar).
  - Botón `+ Añadir pantalla` en el escenario superior de monitores y soporte generalizado para arrastrar N monitores en *Organizar*.
- **CLI (`malus-de-ctl spatial ...`):** `status`, `control`, `extend`, `disconnect-display`, `send-window` y `stop-window`.

### 6. Movimiento remoto del puntero (M21)

El compositor calcula el desplazamiento entre posiciones remotas consecutivas y aplica las mismas restricciones que a la entrada local. Descarta el movimiento remoto mientras la sesión está bloqueada. El [ADR 0033](0033-puntero-relativo-y-restricciones.md) detalla la liberación del puntero y las pruebas pendientes.
