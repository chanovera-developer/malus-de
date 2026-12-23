# ADR 0026 — Arquitectura ligera: `malus-de-common` sin GTK, demonios headless, fondo en compositor y `malus-de-shell` unificado

- **Estado:** Implementado (Fases 1–4 completas)
- **Fecha:** 2026-12-23
- **Relacionados:** ADR 0002 (damage tracking y blur GPU), ADR 0022 (framework UI `malus-de-ui`), ADR 0024 (auditoría de seguridad)

---

## Contexto

En reposo, una sesión de Malus DE lanza hoy **5–6 procesos GTK4 residentes simultáneos** (`malus-de-wallpaper`, `malus-de-top-bar`, `malus-de-dock`, `malus-de-notifications`, `malus-de-polkit-agent` y `malus-de-clipboard`). Cada instancia GTK4 mantiene su propio contexto GPU/GSK, caché de iconos, atlas de fuentes Pango y hojas CSS (~60–140 MB de RAM + VRAM por proceso).

Además:
- `malus-de-common` aún contiene 8 módulos GTK4 completos y 6 bloques condicionales tras la feature `gtk-ui`, duplicando compilaciones y mezclando UI en el crate base.
- `malus-de-wallpaper` mezcla dos responsabilidades muy distintas: ~900 líneas de renderizado del fondo (`Layer::Background`) y ~8.500 líneas de iconos, pilas y menús del escritorio (`Layer::Bottom`).
- `malus-de-polkit-agent` y `malus-de-clipboard` pasan >99 % del tiempo ocultos sin ninguna ventana abierta, pero mantienen GTK4/Libadwaita cargados en memoria permanentemente.

## Decisión

Reducir la sesión en reposo a **un único proceso GTK4 residente (`malus-de-shell`)** más el compositor y demonios Rust puros sin dependencias gráficas:

| Antes | Después |
|---|---|
| `malus-de-compositor` | `malus-de-compositor` + **renderizado GPU del fondo de pantalla por salida** |
| `malus-de-wallpaper` (GTK4) | **Eliminado** (fondo en compositor; iconos del escritorio dentro de `malus-de-shell`) |
| `malus-de-top-bar` (GTK4) | `malus-de-shell` (único binario y proceso GTK4 del shell) |
| `malus-de-dock` (GTK4) | ↳ módulo de biblioteca dentro de `malus-de-shell` |
| `malus-de-notifications` (GTK4) | ↳ módulo de biblioteca dentro de `malus-de-shell` |
| `malus-de-polkit-agent` (GTK4) | `malus-de-polkit-agent` (**headless**) + `malus-de-polkit-dialog` (bajo demanda) |
| `malus-de-clipboard` (GTK4+Adw) | `malus-de-clipboard` (**headless**) + `malus-de-clipboard-ui` (bajo demanda) |
| `malus-de-link` (headless) | `malus-de-link` (headless) |

Se decide dejar **únicamente `malus-de-shell`** como binario del shell (sin mantener binarios separados redundantes para barra, dock, notificaciones o fondo), manteniendo la compatibilidad de subcomandos en `malus-de-ctl reload`.

---

## Plan de implementación por fases

### Fase 1 — Sacar `gtk4` de `malus-de-common` ✅ (2026-12-23)
- [x] Mover los 8 módulos GTK completos (`folder_icon`, `frosted_header`, `icon_selection`, `live_text`, `quicklook_zoom`, `sidebar_style`, `toolbar_glass`, `video_thumb`) de `crates/common/src/` a `crates/ui/src/`.
- [x] Mover los 6 bloques `#[cfg(feature = "gtk-ui")]` (`apps` trusted xattr, `clipboard::drag`, `file_chooser` Wayland foreign/`gtk_client`, `sandbox::decode_untrusted_image_*`, `system_proxy::GnomeProxy`, `vpn_prefs::sync_vpn_proxy`) a `crates/ui/src/`, conservando los tipos y utilidades headless en `crates/common`.
- [x] Eliminar `gtk4` y la feature `gtk-ui` de `crates/common/Cargo.toml` y retirar `features = ["gtk-ui"]` de todos los `Cargo.toml` del workspace.
- [x] Verificar con `cargo tree -p malus-de-common`, `cargo test --offline -p malus-de-common` y `cargo check --offline --workspace` (0 errores, 0 advertencias).

### Fase 2 — Demonios headless (`malus-de-polkit-agent` y `malus-de-clipboard`) ✅ (2026-12-23)
- [x] **Polkit:** dejar `crates/polkit-agent` como demonio Rust puro sin GTK/GLib (`zbus`, registro de agente, cola FIFO y supervisión) y extraer la UI a `crates/polkit-dialog` (`malus-de-polkit-dialog`), recibiendo el `AuthRequest` JSON por **stdin pipe** (nunca en argumentos CLI) y terminando limpiamente ante `CancelAuthentication`.
- [x] **Portapapeles:** sustituir `gio::bus_get_sync` por `zbus::blocking::Connection::session()` en `publish_universal_clipboard_async`; dejar `crates/clipboard` como demonio headless (`zwlr_data_control_manager_v1`, socket `SO_PEERCRED`, persistencia `0600`, filtro de secretos, Graft y compatibilidad `--show`/`--toggle`/`--capture`) y añadir `ClipboardCommand::SetSettings`.
- [x] Extraer la ventana del historial a `crates/clipboard-ui` (`malus-de-clipboard-ui`, `APP_ID = "dev.malus.Clipboard"`), con recarga en vivo vía `gio::FileMonitor` sobre `clipboard-history.dat` y cierre real del proceso al pulsar Esc/cerrar.
- [x] Añadir `malus-de-polkit-dialog` y `malus-de-clipboard-ui` a `scripts/install-session.sh` y verificar con `ldd` que los dos demonios no enlazan `libgtk-4` ni `libadwaita`.

### Fase 3 — Fondo de pantalla GPU en `malus-de-compositor` ✅ (2026-12-23)
- [x] Crear `crates/compositor/src/wallpaper.rs` soportando `WallpaperMode::{Image, DynamicPair, Gradient, SolidColor}` y `WallpaperFitMode::{Fill, Fit, Stretch, Center}`, fallback heredado y orientación EXIF (decodificación en hilo de fondo para no bloquear commits DRM).
- [x] Dibujar el fondo por salida en `drm.rs` y `winit.rs` justo después de `frame.clear` y antes de `lower_elements`, alimentando automáticamente `GaussianBlur` (`capture_background`) y `backdrop_luma`.
- [x] Reaccionar en `MalusState` a `ReloadWallpaperConfig` y `ThemeChanged` marcando `background_dirty = true` y damage buffers en cada salida.
- [x] Retirar la superficie `Layer::Background` (`"malus-wallpaper"`) de `crates/wallpaper` y quitar `ensure_wallpaper_daemon_running` de `crates/settings/src/wallpaper_pane.rs`.

### Fase 4 — Consolidación en `malus-de-shell` (binario único) ✅ (2026-12-23)
- [x] Convertir `crates/top-bar`, `crates/dock`, `crates/notifications` y el módulo de iconos del escritorio (`crates/wallpaper`) en bibliotecas (`lib.rs`) consumidas exclusivamente por `crates/shell` (`malus-de-shell`), retirando sus binarios separados.
- [x] Acotar los selectores CSS globales en `top-bar` (`menubutton`, `.malus-popover-menu:not(.malus-dock-popover)`), separar `popover.malus-dock-popover` y acotar `default-gradient.css` a `popover.desktop-popover-menu.light-popover`.
- [x] Centralizar en `malus-de-shell` (`org.malus_de.Shell` + `app.hold()`): único `adw::init()`, carga coordinada de los 4 módulos y único `exec_restart_self()` coordinado ante `LanguageChanged`.
- [x] Soportar docks en monitores secundarios sin duplicar barra ni notificaciones (`malus-de-shell --secondary-output <connector>`).
- [x] Actualizar `scripts/malus-session`, `scripts/malus-session.sh`, `scripts/install-session.sh`, `scripts/restart-top-bar.sh`, `crates/ctl/src/main.rs` (`reload`), exclusiones en `session_restore.rs`, `dock` y `compositor` (`org.malus_de.shell` / `malus-de-shell`).
- [ ] Compilar e instalar binarios `--release`, actualizar `docs/DEVLOG.md` y crear commits (a petición del usuario).
