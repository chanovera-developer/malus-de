# ADR 0023 — App Terminal de Malus DE (`malus-de-terminal`)

**Fecha:** 2026-12-20
**Estado:** En progreso (falta la prueba en pantalla). Este documento es el plan de trabajo: cada fase se marca al terminarla para que otra sesión pueda retomarla.
**Módulos afectados:**
- `crates/terminal` (nuevo): biblioteca `terminal-core` (sin GTK) y app `malus-de-terminal` (`dev.malus.Terminal`).
- `crates/compositor`: desenfoque completo de ventana (`is_full_translucent`), centro del botón cerrar y atajos de terminal (`is_terminal_app_id`).
- `crates/top-bar`: sin cambios. Ya pinta el menú global de `com.canonical.dbusmenu` con `x-malus-app-menu`, y la Terminal lo publica.
- `data/icons/terminal-logo.svg`, `.desktop`, `scripts/install-session.sh` (binario, `.desktop` e icono), `automate-install.sh` y `docs/PACKAGE_MANIFEST.md`.

---

## Contexto

Malus DE utiliza hoy `ptyxis` como emulador de terminal externo y cuenta con un cajón de terminal rápido dentro de Branches ([`crates/branches/src/terminal_emu.rs`](../../crates/branches/src/terminal_emu.rs)). Sin embargo, no dispone de una aplicación de terminal propia que aproveche el lenguaje visual y las capacidades del compositor:

- **Liquid Glass real:** fondo semitransparente con esmerilado GPU coordinado con el compositor y radio squircle `n = 4.2`, respetando *Reducir transparencia*.
- **Temas del sistema + independencia:** adaptarse automáticamente al modo Claro/Oscuro y acento de `~/.config/malus-de/appearance.toml`, pero permitiendo elegir una paleta o color de fondo independiente sin cambiar el tema global.
- **Productividad moderna sin plugins obligatorios:** recordatorio fantasma inline de comandos previos según lo escrito (*fish-style*), resaltado de sintaxis en tiempo real en la línea activa y bloques semánticos `OSC 133`.
- **Pestañas vivas y legibles:** mostrar dinámicamente `carpeta`, `ruta corta`, `proceso` o `carpeta · proceso` con una **marquesina suave** cuando el texto excede el ancho disponible, deteniéndola en reposo o sin foco para preservar el `0 % GPU en reposo`.
- **Integración nativa con Malus DE:** controles de `malus-de-ui` (ADR 0022), menú global en la barra superior, atajos estilo macOS (`⌘C`/`⌘V`/`⌘K`/`⌘T`/`⌘D`/`⌘F`) dejando `Ctrl+C` como `SIGINT`, notificaciones al terminar comandos largos en segundo plano y protección de contraseñas (`ECHO=off`).

---

## Decisión

### 1. Dos capas: `terminal-core` (sin GTK) y `malus-de-terminal` (GTK4 + `malus-de-ui`)
- **`terminal-core` (biblioteca):** emulación VT/xterm completa sobre `alacritty_terminal`, gestión de PTY (`openpty` + `TIOCSWINSZ` + inspección de `termios`/`ECHO` y proceso en primer plano vía `tcgetpgrp`/`/proc`), integración ligera de shell (`OSC 7` + `OSC 133`), motor de historial y autosugerencias, analizador léxico de resaltado de sintaxis, detector de enlaces (`URL`, rutas, `archivo:línea`) y perfiles de color. Sin dependencias GTK para pruebas unitarias rápidas y deterministas.
- **`malus-de-terminal` (app GTK4 + `malus-de-ui`):** `app_id = dev.malus.Terminal`. Lienzo Pango/Cairo de alto rendimiento con fondo alfa real, barra de pestañas con marquesina inteligente (`MarqueeLabel`), paneles divididos (`⌘D` / `⇧⌘D`), búsqueda en scrollback (`⌘F`), menú global `dbusmenu` y ventana de Configuración (`⌘,`) construida con `malus-de-ui`.

### 2. Fondo semitransparente y esmerilado Liquid Glass en el compositor
- En `crates/compositor/src/state.rs`, `is_malus_terminal_identifier` (`dev.malus.terminal`) activa `is_full_translucent` para que `translucent_window_blur_rect` y `translucent_window_highlight_clip` desenfoquen **toda la ventana** de la terminal en DRM y Winit, conservando `should_persist_window_geometry = true`.
- La app controla su propia opacidad (`0.45..=1.0`, por defecto `0.78`) y cae a fondo opaco automáticamente cuando `load_reduce_transparency()` está activo o el perfil desactiva el esmerilado.

### 3. Temas del sistema y perfiles de color independientes
- Configuración en `~/.config/malus-de/terminal.toml`:
  - `theme_mode`: `System` (sigue Claro/Oscuro y acento del sistema), `Light` o `Dark`.
  - `profile_name`: perfil activo independiente (`Malus Glass`, `Obsidian`, `Basic Light`, `Solarized Dark`, `Solarized Light`, `Tokyo Night`, `Catppuccin Mocha` o `Personalizado`).
  - `custom_bg` / `custom_fg` / `custom_cursor`: colores sobrescribibles sin alterar el resto del escritorio.
  - Monitor de cambios en `appearance.toml` para reaccionar al instante cuando el usuario cambia entre Claro y Oscuro en Ajustes.

### 4. Autosugerencias del historial y resaltado de sintaxis
- **Integración de shell sin ensuciar dotfiles:** al lanzar `bash` o `zsh`, se inyecta un pequeño wrapper temporal (`--rcfile` / `ZDOTDIR`) que carga primero la configuración normal del usuario y añade hooks ligeros para emitir `OSC 7` (carpeta actual) y `OSC 133` (`A` prompt, `B` inicio de entrada, `C` inicio de salida, `D;exit` fin).
- **Índice local de historial:** `~/.local/share/malus-de/terminal-history.jsonl` con importación inicial del historial existente de bash/zsh/fish. Prioriza coincidencias en la **carpeta actual (`cwd`)** y combina frecuencia + recencia.
- **Privacidad y convivencia:**
  - Si `termios` tiene `ECHO` apagado (`sudo`, `ssh`, `gpg`), muestra un candado sutil y **nunca** guarda ni sugiere esa línea.
  - En pantalla alternativa (`vim`, `btop`, `tmux`, `less`) se desactivan automáticamente tanto las autosugerencias como el resaltado de sintaxis de línea.
  - Aceptar sugerencia: `→` / `End` (completa), `⌥→` (siguiente palabra), `⌥↑`/`⌥↓` (alternativas).
- **Resaltado de sintaxis en tiempo real:** analiza el texto entre `OSC 133;B` y el cursor coloreando comandos válidos (en `$PATH` o *builtins*) en verde, desconocidos en rojo, flags en azul/cian, cadenas en ámbar, variables en violeta, operadores en magenta/gris y rutas existentes con subrayado sutil.

### 5. Pestañas inteligentes con marquesina
- **Cabecera mínima (2026-12-24):** con una sola pestaña solo se ve el semáforo; la barra y su «+» salen a partir de la segunda. No hay más botones: dividir, cerrar panel y Configuración van por el menú global y los atajos. La búsqueda (`⌘F`) se abre dentro de la cabecera, a la derecha.
- Modos configurables: `FolderName`, `ShortPath`, `FolderAndProcess` (predeterminado) y `ProcessOnly`.
- `MarqueeLabel` mide el texto con Pango: si cabe, permanece estático (`0` ticks); si desborda, solo se anima en la **pestaña activa o en *hover*** cuando la ventana tiene foco (pausa inicial `1.5 s`, desplazamiento suave con desvanecido alfa en los bordes y pausa al completar), deteniendo su `tick_callback` al perder el foco (`0 % GPU en reposo`).

### 6. Integración con el ecosistema Malus DE
- **Atajos:** `dev.malus.terminal` se añade a `is_terminal_app_id` en `crates/compositor/src/shortcuts.rs` (`⌘C`/`⌘V`/`⌘T`/`⌘W`/`⌘N`/`⌘F`/`⌘K` sin romper `Ctrl+C` como `SIGINT`).
- **Bloques `OSC 133`:** `⌘↑`/`⌘↓` salta entre prompts anteriores y notifica vía `org.freedesktop.Notifications` cuando un comando que tardó `> 3 s` termina con la ventana/pestaña en segundo plano.
- **Enlaces y Drag & Drop:** `⌘+clic` abre URLs, rutas locales o `archivo:línea`, y arrastrar archivos desde Branches inserta la ruta escapada.
- **Menú global:** `Terminal`, `Shell`, `Edición`, `Visualización`, `Perfiles`, `Ventana` y `Ayuda` vía `com.canonical.dbusmenu`.

---

## Alternativas descartadas

- **Extender `crates/branches/src/terminal_emu.rs`:** ideal para un cajón auxiliar, pero mantener compatibilidad total con `neovim`, `tmux`, `btop`, Unicode de ancho doble, *Kitty keyboard protocol* y `DEC 2026` requeriría reimplementar años de emulación VT que `alacritty_terminal` ya resuelve en Rust puro.
- **Usar `vte4` (libvte):** acopla el renderizado a C/VTE e impide superponer limpiamente texto fantasma, resaltado de sintaxis sobre la línea activa y transparencia/squircle exactos de Malus DE.
- **Inyectar plugins en `~/.bashrc` / `~/.zshrc`:** intrusivo y propenso a romper configuraciones del usuario.

---

## Fases

### Fase 0 — ADR 0023 y esqueleto del crate ✅ (2026-12-20)
- [x] Redactar `docs/decisiones/0023-app-terminal.md`.
- [x] Registrar `crates/terminal` en el workspace `Cargo.toml` con `terminal-core` + `malus-de-terminal`.

### Fase 1 — Compositor: Liquid Glass completo y atajos ✅ (2026-12-20)
- [x] Activar `is_full_translucent` para `dev.malus.terminal` en `crates/compositor/src/state.rs` (preservando persistencia de geometría y centro de botón cerrar).
- [x] Registrar `dev.malus.terminal` en `is_terminal_app_id` (`crates/compositor/src/shortcuts.rs`) con pruebas unitarias.

### Fase 2 — Núcleo `terminal-core` (sin GTK) ✅ (2026-12-20)
- [x] PTY (`openpty`, `TIOCSWINSZ`, `ECHO`, `tcgetpgrp`, `cwd`) y emulador VT sobre `alacritty_terminal` con marcas `OSC 7` / `OSC 133`.
- [x] Motor de historial y autosugerencias (`history.rs`) con ranking por carpeta + frecuencia + filtro de privacidad.
- [x] Analizador léxico de resaltado de sintaxis (`syntax.rs`) y detector de enlaces (`links.rs`).
- [x] Perfiles de color y configuración `terminal.toml` (`profile.rs`).
- [x] Pruebas unitarias exhaustivas de `terminal-core`.

### Fase 3 — App GTK4 + `malus-de-ui` ✅ (2026-12-20)
- [x] Ventana principal semitransparente con cabecera de semáforos (`malus_de_ui::lights`), pestañas inteligentes con `MarqueeLabel` y paneles divididos (`⌘D` / `⇧⌘D`).
- [x] Lienzo `DrawingArea` Pango/Cairo con render de celdas, resaltado de sintaxis, sugerencia fantasma inline, selección, enlaces `⌘+clic`, Drag & Drop y candado `ECHO=off`.
- [x] Barra de búsqueda `⌘F`, menú global `dbusmenu` y ventana de Configuración (`⌘,`) con perfiles de color, opacidad y vista previa en vivo.

### Fase 4 — Integración final, icono e instalador ✅ (2026-12-20)
- [x] Notificaciones nativas al concluir comandos largos en segundo plano y aviso modal al cerrar con proceso activo.
- [x] Icono vectorial SVG (`data/icons/terminal-logo.svg`) y archivo `.desktop` (`data/dev.malus.Terminal.desktop`).
- [x] El instalador (`scripts/install-session.sh`) copia el binario, el `.desktop` y el icono.
- [x] Verificación: `cargo build --workspace` sin avisos y `cargo test` de terminal, ui y compositor en verde (188 pruebas).
- [ ] Prueba en pantalla dentro de la sesión Malus: cristal, pestañas, menú global y atajos.
