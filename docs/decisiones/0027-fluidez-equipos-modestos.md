# ADR 0027 — Fluidez y memoria en equipos modestos (Celeron N5100)

- **Estado:** En curso. Fases 0 a 4 implementadas el 2026-12-23. Las fases 0, 1 y 2, en uso en una sesión real con amdgpu; faltan ahí la 3 y la 4, y todas en el N5100. Las demás, propuestas.
- **Fecha:** 2026-12-23
- **Relacionados:** [ADR 0002](0002-arquitectura-damage-tracking-y-desenfoque-gpu.md) (repintado y desenfoque), [ADR 0003](0003-optimizacion-latencia-y-throttling-drm.md) (latencia), [ADR 0026](0026-arquitectura-ligera-shell-unificado.md) (shell unificado)

## Objetivo

Que Malus DE se use con fluidez en un Celeron N5100 (4 núcleos a 1,1 GHz, gráfica integrada) a 1080p y 60 Hz, sin cambiar el diseño. Un fotograma tiene 16,6 ms para CPU y GPU.

**Qué se espera:** ratón, ventanas, menús y Dock fluidos casi siempre, y entre 70 y 100 MB menos de RAM.

**Qué no se promete:** fluidez constante con varias ventanas translúcidas apiladas, con el Centro de Control abierto o a 4K. Tampoco que mejoren las webs pesadas o VS Code.

## Punto de partida

Medido el 2026-12-23 en la sesión real de un Ryzen 5 5600G a 4K. **No hay medidas del N5100.** Se estima que su CPU va unas 5 veces más lenta, porque la misma carga en reposo gastaba un 8 % allí y un 1,6 % en el Ryzen (DEVLOG, 2026-12-21).

| Qué | Medida |
|---|---|
| GPU por fotograma | unos 9 ms |
| CPU del compositor por fotograma | unos 1,6 ms (unos 8 ms estimados en el N5100) |
| Memoria de vídeo del compositor | 403–412 MB a 4K; en una gráfica integrada sale de la RAM |
| Memoria (PSS) del compositor / shell / Xwayland / Link | 116 / 105 / 33 / 26 MB |
| Shell en reposo | casi 0 % de CPU |
| Terminal | 82 despertares por segundo |
| Avisos de libinput «event processing lagging» desde el 4 de diciembre | 187; mediana 31 ms, máximo 1,09 s |

El número de fotogramas se dedujo de los envíos a la GPU, así que los costes por fotograma son aproximados. La fase 0 los mide bien.

## Reglas para todas las fases

- Nada de daño parcial con `glScissor` en `drm.rs` (AGENTS.md, sección 1). Los fotogramas que se dibujan, se dibujan completos.
- No cambian el cristal del Centro de Control ni la distorsión del Dock, y los bordes siguen siendo squircle.
- Cada fase se mide antes y después, y va en su propio commit cuando el usuario lo autorice.

---

## Fase 0 — Medir

Sin esto no se puede saber si algo mejora en el N5100.

- [x] **`scripts/medir-rendimiento.py`**, sin dependencias ni permisos de root. En 25 s recoge CPU, despertares, PSS, memoria de vídeo y tiempo de GPU por proceso de Malus DE, y añade el resumen a `~/.local/share/malus-de/rendimiento.txt`. Las demás apps se suman en una sola fila, sin nombrarlas. Lee los contadores de Intel (`drm-engine-render`) y de AMD (`drm-engine-gfx`); solo se ha probado en AMD.
- [x] **Contadores de fotogramas del compositor** ([`frame_stats.rs`](../../crates/compositor/src/frame_stats.rs)): fotogramas, cuántos llegan tarde, CPU por fotograma (mediana, p95 y máximo) y el bloqueo más largo. Se leen con `malus-de-ctl frame-stats`, que los pone a cero. Están siempre activos, en lugar de depender de `MALUS_FRAME_STATS=1`: solo suman en memoria, y así no hay que reiniciar la sesión para medir.

**Listo cuando:** en este equipo da cifras coherentes con la tabla anterior y el informe no incluye nombres de archivos, ventanas ni datos personales.

## Fase 1 — Mejoras de poco riesgo

- [x] **Terminal sin sondeo.** La Terminal ([`canvas.rs`](../../crates/terminal/src/app/canvas.rs)) y el cajón de Branches ([`terminal_drawer.rs`](../../crates/branches/src/terminal_drawer.rs)) esperan a que el PTY tenga datos. Mientras llegan, leen al mismo ritmo y con el mismo tope que antes. La Terminal en reposo pasa de 87 a 9,5 despertares por segundo: 4 son la revisión de carpeta y proceso activo, y el resto, el parpadeo del cursor.
- [x] **Registro de sesión.** Las trazas por píxel de las zonas de acople y las de menús creados y destruidos pasan a `trace`. `session.log` se rota a `session.log.1` al iniciar sesión si pasa de 5 MB.
- [x] **Recargas del Dock.** Las 8 962 vienen en ráfagas de una cada 16,7 ms: son los deslizadores de Ajustes, que aplican el cambio en vivo. No hay nada que corregir.
- [x] **Bucle al recargar el teclado** (encontrado al revisar el registro). Si otro programa modificaba `input.toml`, el compositor lo aplicaba y lo volvía a guardar, y eso contaba como otro cambio: cada 250 ms hasta cerrar la sesión. El 13 de diciembre ocurrió 4 443 veces. Ahora lo aplica sin guardarlo.
- [x] **Fondo ajustado a la pantalla** ([`wallpaper.rs`](../../crates/compositor/src/wallpaper.rs)). La textura se reduce a lo que pide la pantalla más exigente y se recalcula si cambian las pantallas. «Centrar» conserva el tamaño original. Con una foto de 5120 px a 1080p: de 35,4 a 8,9 MB. A 4K, igual. **Cambiado el 24-dic-2026:** el tope de 4096 px dejaba el fondo por debajo de 4K. Ahora hay una textura por resolución física conectada, recortada a la pantalla y dibujada píxel a píxel: 7,9 MB a 1080p y 31,6 MB a 4K, también en «Centrar».
- [x] **Título deslizante de la Terminal** (encontrado al medir). Si el título no cabía en la pestaña, la ventana enfocada se redibujaba en cada fotograma, incluso en las pausas. Ahora se desliza a 30 pasos por segundo y en las pausas no dibuja ([`marquee.rs`](../../crates/terminal/src/marquee.rs)). En la prueba a 4K, sin límite de 60 Hz: de 167 dibujados por segundo y un 52 % de un núcleo, a 21 de media y un 10 %. A 60 Hz, la versión anterior gastaría cerca de un 19 % (estimado).

**Comprobado:** `yes` y un archivo de 22 MB no bloquean la Terminal (hueco máximo entre dibujados, 23 ms; antes, 27). El fondo dibujado en la GPU con la textura de antes y la de ahora difiere de media 0,3 de 255 a 1080p, y «Rellenar» a 4K es idéntico. **Falta:** verlo en una sesión real.

**Listo cuando:** la Terminal en reposo baja de 5 despertares por segundo más el parpadeo del cursor, `yes` y `cat` de un archivo grande no la bloquean, y el fondo se ve igual en capturas a tamaño real en todos los modos.

## Fase 2 — Cursor por hardware

Antes, cada movimiento del ratón redibujaba la pantalla entera. Con el plano de cursor de la gráfica, moverlo no dibuja nada, y sigue suave aunque el resto vaya justo.

- [x] **Plano de cursor** ([`hw_cursor.rs`](../../crates/compositor/src/hw_cursor.rs)). Por pantalla, dos búferes del tamaño que admite la gráfica, que se rellenan solo cuando cambia la imagen, la escala o el punto activo. Vale para los cursores del tema y para los de las apps que usan memoria compartida (GTK, entre otras).
- [x] **Movimiento.** Se mueve al principio de cada vuelta del bucle, antes de dibujar. `GbmBufferedSurface` (Smithay 0.7) solo gestiona el plano principal, por eso se usan las llamadas clásicas de KMS (`set_cursor2` y `move_cursor`) en lugar de reescribir la salida con `DrmCompositor`.
- [x] **Vuelta al cursor dibujado** cuando la imagen no cabe en el plano, al agitar el ratón, si la app usa un cursor que no se puede copiar, en capturas y grabaciones, y si la gráfica rechaza la llamada (tras tres fallos seguidos no se insiste). El modo anidado (winit) no cambia.
- [x] **Cambios de TTY y de pantallas.** El cursor se retira al salir de la TTY y se repone tras el primer fotograma al volver. También se retira antes de apagar una pantalla.
- [x] **Apagarlo:** `malus-de-ctl hardware-cursor off` (y `on`), sin reiniciar la sesión y también desde otra TTY. Sustituye a la variable `MALUS_HW_CURSOR` prevista.
- [x] **Lo que dependía de que el ratón provocara un fotograma** ahora lo pide por su cuenta: el resaltado de los botones de ventana, el icono de arrastre, los iconos que se sacan del Dock, la animación de la pila de carpetas y el fotograma que borra un efecto al terminar.

**Comprobado sin pantalla:** el cursor del plano es igual al que dibuja la GPU (diferencia máxima de 1 sobre 255, con escalas 1, 1,75 y 2), y los cursores de la Terminal y de Branches se copian con su tamaño y punto activo.

**Comprobado en una sesión real** (Ryzen 5 5600G, amdgpu, una pantalla 4K): la llamada clásica convive con los commits atómicos de Smithay, sin avisos en el registro, y el usuario lo ve bien. Moviendo el ratón 20 s salieron 26,8 fotogramas por segundo, ninguno tarde. No son 0: el shell también trabajaba (4,9 % de CPU), quizá por pasar sobre el Dock o la barra, y falta repetirlo solo sobre el escritorio.

**Falta:** i915 (el N5100), dos pantallas y volver de otra TTY. Si la llamada choca, en `session.log` saldrán avisos «No se pudo mostrar el cursor por hardware» o «Error al encolar buffer en DRM».

**Listo cuando:** mover el ratón sobre un escritorio quieto dibuja 0 fotogramas, y no hay cursor doble, perdido ni desplazado con escala 1, 1,75 y 2, con dos pantallas y tras cambiar de TTY.

## Fase 3 — Tirones al abrir la captura y Canopy

De los 187 avisos, 44 salen justo después de abrir la barra de captura y 16 después de abrir Canopy.

- [x] **Medir** antes de cambiar nada. Se hizo fuera de la sesión, con la GPU real y una pantalla 4K simulada: el registro solo dice que hubo un tirón, no dónde. En la captura el problema no era tanto abrirla como usarla, porque cada movimiento del ratón repintaba la pantalla entera.
- [x] **Captura** ([`screenshot_ui.rs`](../../crates/compositor/src/screenshot_ui.rs)). Cairo pinta solo la barra, el menú, el marco de la selección y su etiqueta, cada uno en su propia imagen y solo si cambia. El oscurecido lo rellena la GPU con rectángulos lisos. Al cerrar se libera la memoria. Si no hay shaders de cristal, se sigue pintando la pantalla entera.
- [x] **Canopy** ([`canopy_loader.rs`](../../crates/compositor/src/canopy_loader.rs)). Un hilo lee los iconos, la configuración y el portapapeles. Un icono nuevo deja un hueco hasta que llega; los `dev.malus.*` se releen en cada apertura sin dejar de verse.

| Peor fotograma en 4K, CPU (Ryzen) | Antes | Ahora |
|---|---|---|
| Captura: mover la selección | 24,4 ms | 1,4 ms |
| Captura: mover la selección, con «Reducir transparencia» | 34,2 ms | 1,2 ms |
| Captura: pasar por los botones | 28,1 ms | 1,4 ms |
| Captura: abrirla por primera vez | 65,7 ms | 23,5 ms |
| Canopy: ver las apps por primera vez | 70,1 ms | 9,7 ms |
| Canopy: ver las apps en las siguientes aperturas | 21,9 ms | 6,2 ms |
| Canopy: escribir una búsqueda | 33,8 ms | 7,8 ms |

**Imágenes:** la captura con cristal es idéntica en los 44 casos comparados. Con «Reducir transparencia», 6 de 44 cambian en unos pocos píxeles donde se tocan dos letras. En Canopy solo hay las diferencias que ya da la versión anterior consigo misma, por su animación.

**Falta:** confirmarlo en la sesión real con `malus-de-ctl frame-stats`. Alt+Tab también lee sus iconos dentro del fotograma; no se ha tocado.

**Listo cuando:** abrir cualquiera de las dos no bloquea el bucle más de 16 ms en el Ryzen, sin contar la primera vez, y las capturas de ambas son iguales a las de ahora.

---

## Parada: prueba en el N5100

Con las fases 0 a 4 instaladas. Actualizar con `automate-install.sh`; compilar allí tardará bastante.

1. Reiniciar la sesión, no abrir nada y ejecutar `python3 scripts/medir-rendimiento.py --nota reposo`.
2. Repetirlo, cambiando la nota, mientras se mueve el ratón sin parar, y otra vez moviendo una ventana de Branches.
3. Repetir el paso 2 con **Ajustes › Accesibilidad › Reducir transparencia** activado.
4. Abrir Canopy, la captura, el Centro de Control y la pila de Descargas, y desplazarse por una carpeta grande de Branches. Anotar qué se nota lento.
5. Comparar el ratón con `malus-de-ctl hardware-cursor off`, y volver a activarlo con `on`.
6. Escribir en la Terminal sobre el fondo de pantalla, medirlo, y repetirlo con `malus-de-ctl glass-cache off`.

| Prueba en el N5100 | Fotogramas/s (tarde) | CPU p95 | GPU por fotograma | Nota |
|---|---|---|---|---|
| Reposo | | | | |
| Mover el ratón | | | | |
| Mover una ventana | | | | |
| Mover una ventana, sin transparencia | | | | |
| Desplazarse en Branches | | | | |
| Escribir en la Terminal | | | | |
| Escribir en la Terminal, `glass-cache off` | | | | |

RAM instalada, resolución y versión del sistema: _por anotar_.

**Según el resultado:**

| Si pasa esto | Sigue por |
|---|---|
| Sin transparencia mejora mucho | Fase 4: limita la GPU |
| Sin transparencia apenas cambia, y desplazarse va lento | Fase 5: limita la CPU |
| Va fluido | Fase 6, solo por memoria |

---

## Fase 4 — Guardar el desenfoque ya calculado

Es la opción A del ADR 0002. Se esperaba la mayor mejora posible de GPU; medida, es moderada: el resto del fotograma (fondo, sombras y contenido) se sigue dibujando entero.

- [x] **Medir** el coste de cada paso. La barra superior no lleva cristal, así que solo quedan el Dock y las ventanas. El caro es el de una ventana entera, como la Terminal; el del Dock y el de una barra lateral cuestan una quinta parte.
- [x] **Clave** ([`glass_cache.rs`](../../crates/compositor/src/glass_cache.rs)). Reúne el fondo de pantalla, el escritorio, las ventanas de debajo que llegan al cristal (también con su sombra o a través de otro cristal), la sombra propia, el tamaño y los parámetros. Se compara entera, sin resumirla.
- [x] **Reutilizar.** Tras tres fotogramas con la misma clave se guarda la zona ya dibujada. Después se copia tal cual, sin capturar el fondo ni desenfocarlo. El fotograma se sigue dibujando completo.
- [x] **Cuándo no se usa:** en Exposé, al cambiar de tema o de escritorio, y durante animaciones, ajustes de ventana y hojas de Abrir o Guardar. Con el Centro de Control, las notificaciones u otra capa de cristal a la vista, el Dock se dibuja como siempre.
- [x] **Memoria:** lo guardado se libera al cerrar u ocultar la ventana. Una Terminal de 1000 × 650 ocupa 2,5 MB a 1080p. El tope por pantalla es un fotograma: 8 MB a 1080p y 32 MB a 4K.
- [x] **Apagarlo:** `malus-de-ctl glass-cache off` (y `on`), sin reiniciar la sesión. No se recuerda al cerrarla.
- [x] **Filo de las ventanas:** se probó a dibujar solo su contorno. Ganaba entre un 0 y un 2 % y cambiaba algún píxel, así que se descartó.

| Fotograma completo, GPU (Ryzen), con el Dock | Antes | Fondo quieto |
|---|---|---|
| Terminal, 1080p | 1,81 ms | 1,39 ms (−23 %) |
| Terminal, 4K a escala 1,75 | 6,34 ms | 4,81 ms (−24 %) |
| Barra lateral de Branches, 1080p | 1,42 ms | 1,31 ms (−8 %) |
| Barra lateral de Branches, 4K a escala 1,75 | 5,21 ms | 4,70 ms (−10 %) |

Se midió con un fotograma de prueba fuera de la sesión, así que las cifras sirven para comparar entre sí. **No mejora** al mover la propia ventana de cristal ni con un vídeo detrás: ahí el fondo cambia y hay que desenfocarlo.

**Imágenes:** 539 fotogramas al azar, con y sin lo guardado, son idénticos byte a byte (`cached_frames_match_drawn_frames`, que necesita una gráfica y se lanza con `--ignored`). Mueven, activan, abren, cierran y reordenan ventanas, y cambian su contenido, el escritorio y el fondo. La prueba falla si se quita de la clave el fondo, la sombra o el cristal visto a través de otro.

**Falta:** comprobarlo en la sesión real, con vídeo detrás, al arrastrar, en Exposé y al cambiar de tema. La prueba usa superficies lisas y no pasa por `drm.rs`.

**Listo cuando:** las capturas con y sin caché son idénticas, también con vídeo detrás del cristal, al arrastrar, en Exposé y al cambiar de tema.

## Fase 5 — Dibujo de las apps GTK

La sesión fija `GSK_RENDERER=cairo`: ahorra memoria y a cambio dibuja con la CPU.

- [ ] Comparar en el N5100 `cairo` y `gl` en Branches, Ajustes y la Terminal: fluidez al desplazarse y memoria de cada proceso.
- [ ] Cambiarlo solo en las apps que ganen claramente. El shell se queda en `cairo` salvo que las medidas digan lo contrario.

**Listo cuando:** hay una decisión anotada aquí con sus cifras. Es un cambio que puede empeorar la memoria, así que «no cambiar nada» es un resultado válido.

## Fase 6 — Memoria

- [ ] **Memoria retenida en el compositor.** Durante la medición pasó de 116 a 202 MB, en cuatro zonas de unos 26 MB que glibc reserva por hilo. Podría venir de los hilos que compilan shaders en AMD, y entonces no afectaría al N5100. Reproducirlo antes de probar `mallopt(M_ARENA_MAX)` o `release_free_heap()`.
- [x] **PollenDrop solo si se usa (26 MB).** *(2026-12-27)* Lo arranca D-Bus al abrir su panel o al enviar algo, y se cierra tras 5 minutos sin uso ([`on_demand.rs`](../../crates/link/src/on_demand.rs)).
  - **Sigue en marcha mientras hace falta:** si el equipo es visible («Sólo contactos» o «Todos»), si hay equipos propios o un teléfono enlazados, y durante un envío, una recepción, un emparejamiento, una duplicación o la cámara. Con algo enlazado arranca ya con la sesión.
  - **Sin instalar nada:** `malus-de-link --session-start` deja su archivo de servicio en `$XDG_RUNTIME_DIR/dbus-1/services`, apuntando a su propio ejecutable, y `--session-end` lo quita. Si el bus no lo admite, se queda en marcha toda la sesión, como antes.
  - **Quien solo informa no lo arranca ni lo mantiene despierto** (`NO_AUTO_START`): la carpeta abierta en Branches y la Terminal, la pestaña del navegador, lo copiado, el Dock y el estado que enseña el Centro de Control al abrirse ([`common/src/link.rs`](../../crates/common/src/link.rs)).
- [ ] **Xwayland al abrir la primera app X11 (33 MB).** Smithay 0.7 lo lanza al crear los sockets, así que el compositor tendría que crearlos y vigilarlos él. Solo ahorra si no se usan apps X11. Si resulta frágil, se descarta.

---

## Orden

0 → 1 → 2 → 3 → prueba en el N5100 → 4 o 5 según las medidas → 6.
