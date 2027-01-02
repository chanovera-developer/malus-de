# ADR 0030 — Optimización de memoria RAM global y en equipos con páginas de 16 KiB / ≤ 8 GiB (Apple Silicon y modestos)

- **Estado:** En curso (Fase 1 implementada el 2027-01-02; Fases 2–4 propuestas)
- **Fecha:** 2027-01-02
- **Relacionados:** [ADR 0002](0002-arquitectura-damage-tracking-y-desenfoque-gpu.md) (desenfoque GPU), [ADR 0026](0026-arquitectura-ligera-shell-unificado.md) (shell unificado y demonios headless), [ADR 0027](0027-fluidez-equipos-modestos.md) (fluidez y memoria en equipos modestos)

---

## Contexto y medición base

Tras consolidar el shell en un único proceso GTK4 ([ADR 0026](0026-arquitectura-ligera-shell-unificado.md)) y pasar PollenDrop a arranque bajo demanda ([ADR 0027](0027-fluidez-equipos-modestos.md)), se midió el consumo real de Malus DE en un equipo **Apple Silicon con Fedora Asahi Remix** (kernel `7.3.9-400.asahi.fc45.aarch64+16k`, páginas de **16 KiB**, **7,3 GiB** de memoria unificada CPU+GPU, pantalla Retina HiDPI 2× y `zram` de 8 GiB):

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

### Fase 2 — Reducir los 4 búferes SHM a pantalla completa del escritorio (~40–60 MiB potenciales) ⏳
- [ ] Auditar por qué la capa de iconos del escritorio (`crates/wallpaper`) mantiene 4 `/memfd:gdk-wayland` de 15,7 MiB (`62,8 MiB` compartidos entre shell y compositor) cuando hay pocos iconos estáticos en el escritorio.
- [ ] Evaluar limitar el tamaño de superficie o liberar búferes intermedios cuando no hay interacción en el escritorio, o migrar el renderizado estático de iconos a una sola superficie compacta/estática sin cuádruple buffering SHM.

### Fase 3 — Consolidación de conexiones D-Bus y paneles perezosos (~15–25 MiB potenciales) ⏳
- [ ] Compartir una única `zbus::Connection` de sesión por proceso en `malus-de-shell` (hoy 6 hilos `zbus::Connection`), `malus-de-compositor` (hoy 4) y `malus-de-link` (hoy 4).
- [ ] Construir las subvistas del Centro de Control y del Centro de Notificaciones la primera vez que se abran, en lugar de instanciarlas al iniciar sesión.
- [ ] Limitar con caché LRU acotada según `MemoryProfile` las miniaturas de pilas del Dock (`crates/dock/src/folders.rs`) y escritorio.

### Fase 4 — XWayland bajo demanda (~5–33 MiB potenciales) ⏳
- [ ] Coordinado con Fase 6 del [ADR 0027](0027-fluidez-equipos-modestos.md): crear los sockets X11 en el compositor y lanzar `Xwayland` solo cuando se conecte el primer cliente X11.

---

## Medición tras Fase 1

Medido tras reiniciar `malus-de-shell` en esta misma sesión (13 s después del arranque, ya aplicado el primer `release_free_heap()`):

| Métrica de `malus-de-shell` | Antes | Después (Fase 1) | Cambio |
|---|---:|---:|---:|
| Memoria privada anónima (`Pss_Anon`) | 40,2 MiB | **36,6 MiB** | **−3,6 MiB (−9 %)** |
| Montón (`[heap]` PSS / Virt) | 28,2 / 30,0 MiB | **25,5 / 26,0 MiB** | **−2,7 MiB PSS / −4,0 MiB virt** |
| RSS total | 194,5 MiB | **190,5 MiB** | **−4,0 MiB** |

*(Los cambios en `malus-de-compositor`, `malus-de-link`, `malus-de-polkit-agent` y `malus-de-clipboard` ya están instalados en `/usr/local/bin` y entrarán en vigor al iniciar la próxima sesión completa. Como muestra la tabla base, el mayor ahorro pendiente de una sola tacada está en la **Fase 2**: los 4 búferes SHM de 15,7 MiB = **62,8 MiB** de la capa del escritorio en Retina 2×.)*
