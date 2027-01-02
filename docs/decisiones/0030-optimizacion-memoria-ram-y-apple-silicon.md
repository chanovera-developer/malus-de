# ADR 0030 — Optimización de memoria RAM global y en equipos con páginas de 16 KiB / ≤ 8 GiB (Apple Silicon y modestos)

- **Estado:** Implementado (Fases 1–3 completadas el 2027-01-02; Fase 4 descartada/diferida)
- **Fecha:** 2027-01-02
- **Relacionados:** [ADR 0002](0002-arquitectura-damage-tracking-y-desenfoque-gpu.md) (desenfoque GPU), [ADR 0026](0026-arquitectura-ligera-shell-unificado.md) (shell unificado y demonios headless), [ADR 0027](0027-fluidez-equipos-modestos.md) (fluidez y memoria en equipos modestos)

---

## Contexto y medición base

Tras consolidar el shell en un único proceso GTK4 ([ADR 0026](0026-arquitectura-ligera-shell-unificado.md)) y pasar PollenDrop a arranque bajo demanda ([ADR 0027](0027-fluidez-equipos-modestos.md)), se midió el consumo real de Malus DE en un equipo **Apple Silicon con Fedora Asahi Remix** (kernel `7.3.9-400.asahi.fc45.aarch64+16k`, páginas de **16 KiB**, **7,3 GiB** de memoria unificada CPU+GPU, pantalla Retina HiDPI 2× y `/var/swap/swapfile` de 8 GiB):

| Proceso | PSS | RSS | Anon (privada) | Hilos | Hallazgo principal |
|---|---:|---:|---:|---:|---|
| `malus-de-shell` | 110,3 MiB | 194,5 MiB | 40,2 MiB | 46 | `[heap]` 28,2 MiB + 4 × `/memfd:gdk-wayland` de 15,7 MiB (31,2 MiB PSS) + 6 conexiones `zbus` |
| `malus-de-compositor` | 97,5 MiB | 163,3 MiB | 42,7 MiB | 41 | `[heap]` 36,9 MiB (56,0 MiB virt) + 4 × `/memfd:gdk-wayland` compartidos (31,2 MiB PSS) + 4 conexiones `zbus` |
| `malus-de-link` | 13,3 MiB | 20,7 MiB | 6,8 MiB | 20 | 4 conexiones `zbus` + hilos de escucha |
| `Xwayland` | 5,3 MiB | 26,6 MiB | 0,0 MiB | 1 | Residente aunque no haya apps X11 |
| `malus-de-polkit-agent` | 3,2 MiB | 5,1 MiB | 0,7 MiB | 7 | Headless (ya muy ligero) |
| `malus-de-clipboard` | 1,1 MiB | 2,9 MiB | 0,1 MiB | 4 | Headless (ya muy ligero) |
| **Total Malus DE + Xwayland** | **230,7 MiB** | — | **90,5 MiB** | **119** | |

### Por qué en Apple Silicon (Asahi) duele más el consumo de RAM
1. **Páginas de 16 KiB (`aarch64+16k`):** 4× mayores que en x86_64 (4 KiB). Cada *arena* de `glibc`, pila de hilo o fragmento privado retenido desperdicia hasta 4× más memoria física por fragmentación interna. Con 41–46 hilos en compositor y shell, el valor por defecto de `glibc` (`8 × núcleos` arenas) multiplica la fragmentación del montón.
2. **Memoria unificada (7,3 GiB) + pantalla HiDPI 2×:** los búferes SHM de GTK4 (`2560 × 1600 × 4 = 15,625 MiB` por búfer), las texturas de `glass_cache`, el fondo GPU y los FBO del blur salen de la misma RAM que el resto del sistema.

---

## Decisión: estrategia global con detección de perfil (sin ramas exclusivas de hardware)

Todas las optimizaciones son **globales** en Malus DE y no introducen condicionales «solo Apple Silicon». En su lugar, `malus_de_common::memory::MemoryProfile` detecta en tiempo de ejecución dos parámetros objetivos del sistema:
- **`total_ram_mib`** (desde `/proc/meminfo`) → perfil `Tight` si `≤ 8 192 MiB`, `Standard` si es mayor.
- **`page_size_bytes`** (desde `sysconf(_SC_PAGESIZE)`) → detecta páginas grandes (`≥ 16 KiB`).

De este modo, tanto un Mac Apple Silicon de 8 GB como un portátil x86 modesto de 4–8 GB reciben automáticamente los límites más estrictos de caché y limpieza, mientras los equipos con ≥ 16 GB conservan márgenes más holgados.

---

## Evaluación de impacto en la experiencia de usuario

| Cambio | ¿Empeora la experiencia? | Detalle técnico |
|---|---|---|
| `M_ARENA_MAX = 2` en procesos de Malus DE | **No** | El hilo principal GTK/Smithay concentra casi todas las asignaciones; limitar *arenas* evita fragmentación entre los 40+ hilos auxiliares sin contención perceptible. No se aplica a apps pesadas de terceros. |
| `M_MMAP_THRESHOLD` (`128 KiB` en `Tight`/16K, `256 KiB` en `Standard`) y `M_TRIM_THRESHOLD` (`128 KiB`) | **No** | Solo afecta a asignaciones grandes y poco frecuentes (imágenes, miniaturas, `Pixbuf`, decodificación de fondo) para que vuelvan inmediatamente al kernel vía `munmap()`. Las asignaciones pequeñas y frecuentes siguen en el heap rápido. |
| `malloc_trim(0)` tras cerrar overlays pesados y en reposo (`45 s` / `90 s`) | **No** | Tarda ~0,5–1 ms y se ejecuta en *idle* (baja prioridad en GLib) o justo al cerrar `screenshot_ui`; nunca durante animaciones ni dentro del bucle de fotograma. |
| Presupuesto de `glass_cache` al 50 % de pantalla en `Tight` (≤ 8 GiB) | **Prácticamente imperceptible** | Alcanza para cachear el Dock y la ventana translúcida principal. Solo si se apilan simultáneamente dos o más ventanas translúcidas a pantalla completa en ≤ 8 GiB, las secundarias recalculan el desenfoque como antes de Fase 4 del ADR 0027. |
| *(Fases futuras)* Construcción perezosa de paneles / XWayland bajo demanda | **Micro-latencia puntual (1.ª vez)** | La primera apertura del Centro de Control o de la primera app X11 puede tardar ~20–80 ms extra; las siguientes son idénticas. |

---

## Plan por fases

### Fase 1 — Perfil de memoria, ajuste del asignador y limpieza en reposo ✅ (2027-01-02)
- [x] Ampliar `crates/common/src/memory.rs` con:
  - `MemoryProfile::current()` (`MemTotal`, `PAGESIZE`, `MemoryTier::{Tight, Standard}`).
  - `configure_allocator()`: aplica `mallopt(M_ARENA_MAX, 2)`, `mallopt(M_MMAP_THRESHOLD, …)` y `mallopt(M_TRIM_THRESHOLD, 131_072)` en Linux/glibc antes de lanzar hilos.
  - `glass_cache_budget_pixels(screen_pixels)` (50 % en `Tight`, 100 % en `Standard`).
  - Pruebas unitarias de parseo de `/proc/meminfo`, perfiles 16K/≤8 GiB y presupuesto de caché.
- [x] Invocar `configure_allocator()` al inicio de `main()` en `malus-de-compositor`, `malus-de-shell`, `malus-de-link`, `malus-de-polkit-agent` y `malus-de-clipboard`.
- [x] En `malus-de-shell`: añadir recorte de montón periódico en baja prioridad (`idle_trim_interval`: 45 s en `Tight`, 90 s en `Standard`), además del recorte a los 10 s del arranque.
- [x] En `malus-de-compositor`: invocar `release_free_heap()` al cerrar la barra de captura (`screenshot_ui::close`) y aplicar el presupuesto adaptativo en `glass_cache::GlassCache::plan`.

### Fase 2 — Reducir los 4 búferes SHM a pantalla completa del escritorio (~60 MiB en Retina 2×) ✅ (2027-01-02)
- [x] **Diagnóstico exacto:** los 4 `/memfd:gdk-wayland` de `16 032 KiB` (`62,6 MiB` compartidos entre shell y compositor) correspondían a:
  1. `malus-desktop-widgets` (`2 × 16 032 KiB = 31,3 MiB`), anclada a los 4 bordes incluso con un único widget en reposo.
  2. `malus-desktop-icons` (`2 × 16 032 KiB = 31,3 MiB`), anclada a los 4 bordes siempre que exista al menos 1 archivo en el escritorio (`~/Escritorio`).
- [x] **Superficie compacta en `malus-desktop-widgets` (`crates/notifications/src/desktop.rs`, `crates/notifications/src/stage.rs`, `crates/compositor/src/jelly/tiles.rs`):**
  - En reposo se ancla únicamente a `Top + Left` con la caja mínima que envuelve los widgets activos (+4 px de margen, limitada al monitor), desplazando `layout`, `paint`, `update_input` y puntero por `(origin.x, origin.y)` mientras el cristal y el IPC al compositor permanecen en coordenadas de monitor.
  - Al entrar en «Editar widgets», arrastrar un widget o recibir uno desde la galería se expande automáticamente a pantalla completa y vuelve a compactarse + `release_free_heap()` al terminar la animación.
  - En el compositor, `follow_jelly_tiles` suma `layer_geometry(layer).loc` a `input_spots` para mantener coherencia de coordenadas en cualquier modo.
- [x] **Superficie compacta bajo demanda en `malus-desktop-icons` (`crates/wallpaper/src/on_demand.rs`, `crates/wallpaper/src/lib.rs`, `crates/common/src/ipc.rs`, `crates/compositor/src/desktop_on_demand.rs`):**
  - Contenedor `ViewportOffset` que mantiene la rejilla `Overlay`/`Fixed` en coordenadas de monitor completo mientras recorta y traslada la superficie Wayland a la caja mínima de los iconos visibles (+16 px de margen) cuando el escritorio está en reposo (si cubre < 85 % de la pantalla).
  - En `desktop_on_demand.rs`, `hold_desktop_press`, `tick_desktop_on_demand` y `retarget_drag_over_desktop` comprueban que la capa cubra todo el monitor (`layer_covers_output`), expandiéndola de forma transparente al pulsar/arrastrar en espacio vacío o iniciar un DnD y compactándola de nuevo tras 5 s en reposo.
  - Negociado de forma retrocompatible mediante `compact_supported: bool` (`#[serde(default)]`) en `IpcMessage::DesktopSurfaceNeeded`, de modo que sesiones activas con un compositor anterior siguen funcionando sin cambios hasta el siguiente inicio de sesión.

### Fase 3 — Consolidación de conexiones D-Bus, paneles perezosos y cachés acotadas ✅ (2027-01-02)
- [x] **Bus D-Bus compartido por proceso (`crates/common/src/dbus.rs`):** `session()`, `system()`, `session_blocking()` y `system_blocking()` con semáforo de inicialización libre de bloqueos para compartir una única conexión de sesión y una de sistema por proceso:
  - `malus-de-shell` (`notifications`, `top-bar`, `widgets`, `common`): de **7** hilos `zbus::Connection` a **2** (y elimina el hilo estacionado de `com.canonical.AppMenu.Registrar`).
  - `malus-de-compositor` (`idle.rs`, `sleep.rs`, `media_keys.rs`): de **4** hilos `zbus::Connection` a **2**.
  - `malus-de-link` (`main.rs`, `kdeconnect.rs`, `firewall.rs`, `on_demand.rs`): consolidado sobre las conexiones compartidas.
- [x] **Construcción perezosa de paneles:**
  - Centro de Notificaciones (`ensure_notification_center` en `crates/notifications/src/lib.rs`) ya se construía bajo demanda al abrirlo por primera vez.
  - Centro de Control (`crates/top-bar/src/ui/control_center.rs`): eliminado el precalentamiento automático a los 350 ms del arranque; ahora se construye en el primer clic, atajo o IPC (`ensure_control_center_initialized()`), conservando apertura instantánea en todos los usos posteriores.
- [x] **Cachés de miniaturas y trabajadores acotados según `MemoryProfile` (`crates/common/src/memory.rs`, `crates/dock/src/folders.rs`, `crates/wallpaper/src/lib.rs`):**
  - En `MemoryTier::Tight` (≤ 8 GiB): las cachés LRU de pilas del Dock (`384 → 128`, iconos en abanico `128 → 42`, precarga `36 → 18`) y del escritorio (`256 → 85`) se reducen a un tercio, y el decodificador de miniaturas del escritorio usa **1** hilo en lugar de **2**.

### Fase 4 — XWayland bajo demanda (Descartada / diferida) 🚫
- [~] **Decisión (2027-01-02):** descartada en favor de mantener `XWayland::spawn` de Smithay 0.7. En la sesión real de Apple Silicon `Xwayland` en reposo solo consume `5,3 MiB` de PSS (`0 MiB` de memoria privada anónima), el ahorro desaparece en cuanto cualquier app X11 toca `$DISPLAY`, y mantener manualmente los sockets `/tmp/.X11-unix/X{N}`, bloqueos `.X{N}-lock`, `-listenfd` y sincronización diferida de `X11Wm` introduce fragilidad innecesaria frente al bajo retorno (coherente con [ADR 0027](0027-fluidez-equipos-modestos.md)). Se reconsiderará solo si una futura versión de Smithay ofrece activación por socket de forma nativa.

---

## Medición tras Fase 1

Medido tras reiniciar `malus-de-shell` en esta misma sesión (13 s después del arranque, ya aplicado el primer `release_free_heap()`):

| Métrica de `malus-de-shell` | Antes | Después (Fase 1) | Cambio |
|---|---:|---:|---:|
| Memoria privada anónima (`Pss_Anon`) | 40,2 MiB | **36,6 MiB** | **−3,6 MiB (−9 %)** |
| Montón (`[heap]` PSS / Virt) | 28,2 / 30,0 MiB | **25,5 / 26,0 MiB** | **−2,7 MiB PSS / −4,0 MiB virt** |
| RSS total | 194,5 MiB | **190,5 MiB** | **−4,0 MiB** |

*(Los cambios en `malus-de-compositor`, `malus-de-link`, `malus-de-polkit-agent` y `malus-de-clipboard` ya están instalados en `/usr/local/bin` y entrarán en vigor al iniciar la próxima sesión completa.)*

---

## Medición tras Fase 2

Medido en vivo tras instalar `/usr/local/bin/malus-de-shell` y `/usr/local/bin/malus-de-compositor` y reiniciar `malus-de-shell` (con 1 widget mediano y 1 archivo en `~/Escritorio` en pantalla Retina 2× `2560×1600`):

| Métrica | Base | Tras Fase 1 | Tras Fase 2 (en vivo) | Cambio acumulado |
|---|---:|---:|---:|---:|
| Búferes SHM de `malus-desktop-widgets` (2× `/memfd:gdk-wayland`) | 31,3 MiB (`2 × 16 032 KiB`) | 31,3 MiB | **1,3 MiB (`2 × 672 KiB`)** | **−30,0 MiB (−95,8 %)** |
| Total `/memfd:gdk-wayland` compartidos (shell + compositor) | ~64,4 MiB | ~64,4 MiB | **34,9 MiB** (`17,4 MiB` PSS c/u) | **−29,5 MiB inmediatos** |
| `malus-de-shell` RSS total | 194,5 MiB | 190,5 MiB | **157,2 MiB** | **−37,3 MiB (−19,2 %)** |
| `malus-de-shell` `Pss_Shmem` | ~32,2 MiB | ~32,2 MiB | **17,5 MiB** | **−14,7 MiB** *(+ otros −14,7 MiB en compositor)* |

*(En esta sesión en vivo sigue corriendo en memoria el compositor previo, que aún no anuncia `compact_supported: true`; al iniciar la próxima sesión con el nuevo `/usr/local/bin/malus-de-compositor`, los 2 búferes restantes de `16 032 KiB` de `malus-desktop-icons` bajarán también de `31,3 MiB` a `~0,6 MiB`, sumando otros **~30,7 MiB** de ahorro hasta **~60,7 MiB** totales solo en Fase 2.)*

---

## Medición tras Fase 3

Medido en vivo tras instalar `/usr/local/bin/malus-de-shell`, `/usr/local/bin/malus-de-compositor` y `/usr/local/bin/malus-de-link`, reiniciar `malus-de-shell` y esperar al recorte inicial de memoria (13 s):

| Métrica de `malus-de-shell` | Base | Tras Fase 1 | Tras Fase 2 | Tras Fase 3 (en vivo) | Cambio acumulado |
|---|---:|---:|---:|---:|---:|
| Hilos `zbus::Connection` | 6–7 | 6–7 | 7 | **2** (`1 session + 1 system`) | **−5 hilos (−71 %)** |
| Hilos totales del proceso | 46–47 | 46–47 | 47 | **38** | **−9 hilos (−19 %)** |
| Memoria privada anónima (`Pss_Anon`) | 40,2 MiB | 36,6 MiB | 36,1 MiB | **34,4 MiB** | **−5,8 MiB (−14,4 %)** |
| Montón (`[heap]` PSS / Virt) | 28,2 / 30,0 MiB | 25,5 / 26,0 MiB | 24,8 / 25,8 MiB | **24,0 / 24,8 MiB** | **−4,2 MiB PSS / −5,2 MiB virt** |
| RSS total | 194,5 MiB | 190,5 MiB | 157,2 MiB | **158,7 MiB** | **−35,8 MiB (−18,4 %)** |

*(Adicionalmente, en el próximo inicio de sesión `malus-de-compositor` pasará de 4 a 2 hilos `zbus::Connection` y `malus-desktop-icons` activará su superficie compacta bajo demanda, sumando otros ~31 MiB de ahorro compartido en Retina 2×.)*
