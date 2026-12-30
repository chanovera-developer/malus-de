//! `malus-de-ui`: componentes de interfaz de Malus DE (ADR 0022).
//!
//! - [`tokens`]: valores comunes (forma, radios, texto, opacidades, colores).
//! - [`shape`]: formas squircle y globos, y su pintado.
//! - [`paint`]: colores vistos desde un widget (primer plano, tema, acento).
//! - [`surface`]: fondos squircle, tarjetas (también la de sección de Ajustes), cápsulas y
//!   controles redondos.
//! - [`about`]: la ventana «Acerca de …».
//! - [`app_icon`]: el icono de una app como baldosa squircle, igual que en el Dock.
//! - [`avatar`]: foto redonda del usuario.
//! - [`progress_ring`]: anillo de avance con «parar».
//! - [`install_button`]: cápsula que se convierte en ese anillo y vuelve (App Store).
//! - [`shelf`]: estante horizontal con ⟨ ⟩ (App Store).
//! - [`badge`]: insignia squircle de color con un glifo (filas de Ajustes).
//! - [`button`]: botones suave, de icono y fila de menú.
//! - [`checkbox`]: casilla de verificación squircle estilo macOS.
//! - [`bubble`]: globo de cristal con pico, y menú de cristal sin él.
//! - [`popover`]: el menú de cristal para un `Popover` ya hecho.
//! - [`dropdown`]: el menú de un `DropDown` de GTK, como los demás menús.
//! - [`select`]: selector emergente estilo macOS (`Select`) con `⌃⌄` y menú alineado.
//! - [`list`]: lista con selección, lista agrupada y «copiar al hacer clic».
//! - [`field`]: campos de texto.
//! - [`modal`]: velo detrás de los modales.
//! - [`switch`]: interruptor (`MacSwitch`).
//! - [`range`]: rango (deslizador) estándar, con marcas, pasos e iconos a los lados.
//! - [`range_bar`]: la barra del Centro de Control, con el tirador de cristal.
//! - [`tween`]: el fundido corto de los controles de macOS.
//! - [`glass`]: cápsulas y campos de cristal (`GlassPill`).
//! - [`lights`]: semáforo de ventanas propias, con puntos apagados.
//! - [`sidebar_window`]: ventana con barra lateral de cristal (Ajustes, Portapapeles…).
//!
//! Cada componente instala solo la hoja CSS del crate la primera vez que se crea.

pub mod about;
pub mod app_icon;
pub mod avatar;
pub mod badge;
pub mod bubble;
pub mod button;
pub mod checkbox;
pub mod clipboard_drag;
pub mod desktop_trust;
pub mod dropdown;
pub mod field;
pub mod file_chooser;
pub mod file_thumb;
pub mod fixed_width;
pub mod folder_icon;
pub mod frosted_header;
pub mod gallery;
pub mod glass;
pub mod icon_selection;
pub mod image_convert;
pub mod image_decode;
pub mod install_button;
pub mod lens;
pub mod lights;
pub mod list;
pub mod live_text;
pub mod modal;
pub mod monitors;
pub mod paint;
pub mod popover;
pub mod progress_ring;
pub mod quicklook_zoom;
pub mod range;
pub mod range_bar;
pub mod segmented;
pub mod select;
pub mod shape;
pub mod shelf;
pub mod sidebar_style;
pub mod sidebar_window;
mod style;
pub mod surface;
pub mod switch;
pub mod system_proxy;
mod tab_focus;
pub mod toast;
pub mod tokens;
pub mod toolbar_glass;
pub mod tween;
pub mod video_thumb;
pub mod window_id;

pub use tab_focus::TAB_STOP_CLASS;
pub use tokens::Rgba;
