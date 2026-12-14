(function () {
  "use strict";

  var T = {
    es: {
      "meta.title": "Malus DE — El escritorio de macOS. Libre. Para Linux.",
      "meta.desc": "Malus DE es una reimplementación libre del entorno de escritorio de macOS para Linux, construida sobre Wayland y Rust.",
      "nav.menu": "Abrir menú de navegación",
      "lb.close": "Cerrar vista ampliada",
      "alt.hero": "Escritorio de Malus DE",
      "alt.genie": "Efecto Genie",
      "alt.bh": "Efecto Black Hole",
      "alt.dark": "Transición de modo claro a oscuro",
      "alt.canopy": "Canopy",
      "alt.br.split": "Vista dividida de Branches",
      "alt.br.list": "Vista de lista en Branches",
      "alt.br.columns": "Columnas Miller de Branches",
      "alt.br.gallery": "Galería de Branches",
      "alt.br.tags": "Etiquetas de color en Branches",
      "alt.br.quicklook": "Quick Look Liquid Glass en Branches",
      "alt.br.livetext": "Texto en vivo en Branches",
      "alt.br.terminal": "Terminal integrada en Branches",
      "alt.ap.theme": "Selector de tema en Ajustes del Sistema",
      "alt.ap.accent": "Color de acento aplicado a la barra lateral",
      "alt.ap.sidebar": "Tintado de la barra lateral con el color de acento",
      "alt.ap.glass": "Control de opacidad Liquid Glass",
      "alt.ap.icons": "Opciones de estilo de iconos",
      "alt.ap.corners": "Controles para ajustar la curvatura de ventanas y escritorio",
      "alt.ap.buttons": "Opción para cambiar la posición de los botones de ventana",
      "nav.overview": "Resumen", "nav.highlights": "Destacados", "nav.branches": "Branches", "nav.features": "Funciones",
      "nav.install": "Instalar", "nav.roadmap": "Progreso", "nav.specs": "Especificaciones", "nav.get": "Instalar",
      "hero.eyebrow": "Prototipo en desarrollo activo",
      "hero.sub": "El escritorio de macOS.<br>Libre. Para Linux.",
      "hero.install": "Instalar", "hero.repo": "Ver en GitHub",
      "hd.aria": "Mini escritorio interactivo de Malus DE",
      "hd.menu.file": "Archivo",
      "hd.menu.edit": "Edición",
      "hd.menu.view": "Ver",
      "hd.menu.window": "Ventana",
      "hd.menu.help": "Ayuda",
      "hd.cc.toggle": "Mostrar u ocultar panel de Aspecto",
      "hd.side.fav": "Favoritos",
      "hd.side.tags": "Etiquetas",
      "hd.folder.recents": "Recientes",
      "hd.folder.desktop": "Escritorio",
      "hd.folder.docs": "Documentos",
      "hd.folder.downloads": "Descargas",
      "hd.folder.projects": "Proyectos",
      "hd.folder.pictures": "Imágenes",
      "hd.folder.music": "Música",
      "hd.tag.red": "Rojo",
      "hd.tag.orange": "Naranja",
      "hd.tag.green": "Verde",
      "hd.views.aria": "Vistas de Branches",
      "hd.view.icons": "Vista de iconos",
      "hd.view.list": "Vista de lista",
      "hd.view.split": "Vista dividida",
      "hd.count.16": "16 crates",
      "hd.count.4": "4 elementos",
      "hd.count.1": "1 elemento",
      "hd.count.8": "8 elementos",
      "hd.count.0": "Ningún elemento",
      "hd.count.3": "3 elementos",
      "hd.col.name": "Nombre",
      "hd.col.kind": "Clase",
      "hd.col.size": "Tamaño",
      "hd.kind.folder": "Carpeta",
      "hd.status.items": "6 ítems",
      "hd.status.free": "414.1 GB disponibles",
      "hd.cc.title": "Aspecto",
      "hd.cc.live": "En vivo",
      "hd.cc.theme": "Modo de aspecto",
      "hd.theme.dark": "Oscuro",
      "hd.theme.light": "Claro",
      "hd.cc.accent": "Color",
      "hd.cc.corners": "Esquinas squircle",
      "hd.cc.tint": "Teñir paneles",
      "hd.canopy.placeholder": "Canopy · Busca apps, archivos o 128 × 4…",
      "hd.dock.aria": "Dock interactivo de Malus DE",
      "hd.app.branches": "Branches",
      "hd.app.canopy": "Canopy",
      "hd.app.settings": "Ajustes",
      "hd.app.terminal": "Terminal",
      "hd.app.link": "Malus Link",
      "hd.app.trash": "Papelera",
      "intro.text": "Un compositor Wayland propio escrito en Rust. Una barra superior con menú global. Un Dock que se siente en casa. <span>Todo lo que amas del Mac, sobre un stack abierto, modular y controlado por ti.</span>",
      "sum.eyebrow": "En resumen",
      "sum.title": "Lo mejor de dos mundos.<br><span class=\"grad\">Sin sus renuncias.</span>",
      "sum.sub": "Un vistazo rápido a lo que diferencia a Malus DE frente a macOS y frente a los escritorios tradicionales de Linux.",
      "sum.p1.tag": "Frente a macOS",
      "sum.p1.title": "El mismo refinamiento, sin hardware cautivo.",
      "sum.p1.text": "Corre en cualquier PC o portátil Linux bajo licencia GPL-3.0, con color de acento libre, tintado de paneles, curvatura squircle ajustable y botones de ventana donde prefieras.",
      "sum.p2.tag": "Frente a otros Linux DE",
      "sum.p2.title": "No es un tema parcheado sobre GNOME o KDE.",
      "sum.p2.text": "Compositor Wayland propio en Rust, menú global real, Branches, Dock, Canopy y efectos Liquid Glass diseñados como un único sistema coherente de punta a punta.",
      "sum.p3.tag": "Listo para convivir",
      "sum.p3.title": "Sesión aislada y 0 % GPU en reposo.",
      "sum.p3.text": "Se instala como sesión independiente sin tocar tu escritorio actual, soporta Wayland + XWayland y puede reabrir tus ventanas al volver a iniciar sesión.",
      "sum.col.feature": "Característica",
      "sum.col.linux": "Otros DE Linux",
      "sum.r1.k": "Hardware y licencia",
      "sum.r1.m": "Cualquier PC · GPL-3.0",
      "sum.r1.mac": "Solo hardware Apple",
      "sum.r1.lin": "Cualquier PC · Libre",
      "sum.r2.k": "Diseño estilo Mac",
      "sum.r2.m": "Nativo (Liquid Glass + squircles)",
      "sum.r2.mac": "Nativo",
      "sum.r2.lin": "Temas y extensiones frágiles",
      "sum.r3.k": "Gestor de archivos",
      "sum.r3.m": "Branches (split, Miller, OCR, terminal)",
      "sum.r3.mac": "Finder (sin vista dividida ni terminal)",
      "sum.r3.lin": "Dolphin / Nautilus / Thunar",
      "sum.r4.k": "Envío local de archivos",
      "sum.r4.m": "Malus Link · LocalSend (multiplataforma)",
      "sum.r4.mac": "AirDrop (solo ecosistema Apple)",
      "sum.r4.lin": "Requiere app externa",
      "sum.r5.k": "Multi-monitor y escala",
      "sum.r5.m": "Escalado fraccional independiente",
      "sum.r5.mac": "HiDPI integrado",
      "sum.r5.lin": "Variable según compositor",
      "sum.r6.k": "Personalización visual",
      "sum.r6.m": "Acento libre, tintado, radio y semáforo",
      "sum.r6.mac": "Muy limitada",
      "sum.r6.lin": "Alta, pero heterogénea",
      "sum.r7.k": "Stack y eficiencia",
      "sum.r7.m": "Rust + Wayland · 0 % GPU en reposo",
      "sum.r7.mac": "Propietario (Quartz)",
      "sum.r7.lin": "C / C++ / JavaScript",
      "hl.title": "Hecho para impresionar.<br>Acelerado por GPU.",
      "hl.carousel.label": "Destacados",
      "hl.carousel.previous": "Destacado anterior",
      "hl.carousel.next": "Siguiente destacado",
      "hl.carousel.go.genie": "Ir al efecto Genie",
      "hl.carousel.go.black-hole": "Ir al efecto Black Hole",
      "hl.carousel.go.dark-mode": "Ir al modo oscuro",
      "hl.carousel.go.canopy": "Ir a Canopy",
      "hl.genie.eyebrow": "Efecto Genie", "hl.genie.title": "Minimiza con magia.",
      "hl.genie.text": "Las ventanas se deforman con física no lineal hacia el Dock, igual que siempre debió ser.",
      "hl.bh.eyebrow": "Black Hole", "hl.bh.title": "Cerrar nunca fue tan dramático.",
      "hl.bh.text": "Al cerrar una ventana, esta se contrae hasta desaparecer en un agujero negro.",
      "hl.dark.eyebrow": "Modo oscuro", "hl.dark.title": "Del día a la noche, sin parpadeos.",
      "hl.canopy.eyebrow": "Canopy", "hl.canopy.title": "Encuéntralo todo. Al instante.",
      "hl.canopy.text": "Apps, archivos, carpetas, calculadora y portapapeles en un solo buscador universal.",
      "br.carousel.label": "Funciones de Branches",
      "br.zoom": "Ampliar captura de Branches",
      "br.slide.split.title": "Vista dividida",
      "br.slide.split.text": "Trabaja con dos ubicaciones lado a lado en una misma ventana.",
      "br.slide.list.title": "Vista de lista",
      "br.slide.list.text": "Explora carpetas en árbol desplegable con columnas redimensionables y bandas alternas.",
      "br.slide.columns.title": "Columnas Miller",
      "br.slide.columns.text": "Navega jerarquías de carpetas manteniendo visible cada nivel.",
      "br.slide.gallery.title": "Galería",
      "br.slide.gallery.text": "Explora tus imágenes en una vista amplia y visual.",
      "br.slide.tags.title": "Etiquetas de color",
      "br.slide.tags.text": "Organiza y reconoce archivos con etiquetas de color.",
      "br.slide.quicklook.title": "Quick Look",
      "br.slide.quicklook.text": "Previsualiza archivos en una ventana rápida.",
      "br.slide.livetext.title": "Texto en vivo",
      "br.slide.livetext.text": "Copia texto directamente desde tus imágenes.",
      "br.slide.terminal.title": "Terminal integrada",
      "br.slide.terminal.text": "Ejecuta comandos sin salir de Branches con seguimiento automático de carpeta.",
      "perf.title": "Rust de punta a punta.<br><span class=\"grad\">Rápido por naturaleza.</span>",
      "perf.s1": "crates especializados en un monorepo",
      "perf.s2": "de GPU en reposo con idle sleeping DRM/KMS",
      "perf.s3": "animaciones fluidas a la tasa de tu pantalla",
      "perf.s4": "esquinas squircle reales en cada ventana",
      "br.eyebrow": "Branches · Beta v0.2.0-beta.1", "br.title": "Tus archivos.<br>Mejor que en Finder.",
      "br.text": "Vista dividida, vista de lista, Columnas Miller, galería, etiquetas de color, Quick Look Liquid Glass, Texto en vivo, Malus Link y terminal integrada que sigue automáticamente tu carpeta.",
      "why.eyebrow": "Por qué Malus DE",
      "why.title": "La elegancia de macOS.<br>Sin sus límites.",
      "why.text": "Todo lo que hace especial a Malus DE en un solo vistazo: refinamiento de Mac con la velocidad, modularidad y libertad de Linux.",
      "why.glass.title": "Liquid Glass óptico por GPU",
      "why.link.title": "Malus Link · LocalSend",
      "why.link.sub": "Linux · Mac · iOS · Android",
      "why.snap.title": "Snap Layouts<br>y auto-tiling",
      "why.rust.title": "Rust nativo<br>0% GPU en reposo",
      "why.displays.title": "TrueSize<br>1:1",
      "why.displays.sub": "Escala física real y memoria multi-monitor",
      "why.displays.hotplug": "Hotplug automático",
      "why.focus.title": "Modos de Enfoque",
      "why.focus.sub": "Horarios y alertas inteligentes",
      "why.hero.sub": "macOS libre · Wayland · Rust",
      "why.gpu.title": "Efectos GPU a 120 Hz",
      "why.accent.title": "Acento libre y tintado",
      "why.squircle.title": "Squircles",
      "why.squircle.sub": "Redondeado squircle real en todos los componentes",
      "why.canopy.title": "Búsqueda Canopy",
      "why.canopy.prompt": "Apps, archivos, 24 × 8…<i class=\"bw-caret\"></i>",
      "why.branches.title": "Branches dividido",
      "why.notifs.title": "Notificaciones y Dock",
      "why.term.title": "Terminal",
      "why.term.sub": "Terminal embebida, rastreo de carpeta",
      "why.capture.title": "Captura y OCR",
      "why.capture.sub": "MP4 · Texto en vivo",
      "why.session.pill": "Sesión aislada · Reabre tus ventanas",
      "ft.title": "Todo lo que esperas.<br>Y un poco más.",
      "ft.1.t": "Compositor Wayland", "ft.1.d": "Smithay, DRM/KMS, XWayland, Snap Layouts y auto-tiling multi-monitor.",
      "ft.2.t": "Menú global", "ft.2.d": "Menús de aplicación en la barra superior vía D-Bus.",
      "ft.3.t": "Dock flotante", "ft.3.d": "Ampliación, Pilas de carpetas, miniaturas de ventanas y Papelera.",
      "ft.4.t": "Centro de Control y Malus Link", "ft.4.d": "Wi-Fi, Bluetooth, sonido, Enfoque y envío de archivos LocalSend v2.1.",
      "ft.5.t": "Enfoque", "ft.5.d": "Perfiles con horarios y notificaciones agrupadas.",
      "ft.6.t": "Captura y grabación", "ft.6.d": "Áreas, ventanas aisladas, MP4 y extractor OCR.",
      "ft.7.t": "Portapapeles", "ft.7.d": "Historial persistente con búsqueda y fijados.",
      "ft.8.t": "Mission Control", "ft.8.d": "Exposé, espacios virtuales y gestos multitáctiles.",
      "in.title": "Una línea.<br>Y listo.",
      "in.sub": "Instala dependencias, compila en Release y registra la sesión en Fedora, Arch, Debian, Ubuntu y derivadas.",
      "in.copy": "Copiar", "in.copied": "Copiado",
      "in.after": "Después, cierra sesión y elige Malus DE en tu gestor de inicio, o ejecuta /usr/local/bin/malus-session desde una TTY.",
      "in.opts": "Opciones del instalador", "in.tested": "Probado principalmente en Fedora 45.",
      "rm.title": "Construido paso a paso.",
      "rm.sub": "La infraestructura principal ya está construida. El trabajo actual se centra en estabilizar, validar y completar.",
      "rm.done": "Hecho", "rm.wip": "En progreso", "rm.plan": "Planificado",
      "rm.1.t": "Compositor, Dock, Menú global y Centro de Control",
      "rm.2.t": "Portapapeles, captura y Ajustes nativos",
      "rm.3.tag": "Beta",
      "rm.3.t": "Branches v0.2.0-beta.1, Gestos, Enfoque y notificaciones",
      "rm.4.t": "Malus Link, motor GPU, Accesibilidad y Ajustes completos",
      "rm.5.t": "Navegador web nativo estilo Safari",
      "rm.link": "Leer la hoja de ruta completa",
      "rm.devlog": "Ver diario de desarrollo",
      "final.title": "Pruébalo hoy.", "final.star": "Danos una estrella en GitHub",
      "ft.note": "Malus DE es un prototipo funcional en desarrollo activo. No está pensado como alpha pública ni como reemplazo estable de tu escritorio. Malus DE no está afiliado, asociado ni respaldado por Apple Inc. macOS y Finder son marcas de Apple Inc.",
      "ft.license": "Licencia GPL-3.0 o posterior. Iconos Colloid (GPL-3.0), Phosphor (MIT), cursores macOS (GPL-3.0), fondo por defecto (Pexels License)."
    },
    en: {
      "meta.title": "Malus DE — The macOS desktop. Free. For Linux.",
      "meta.desc": "Malus DE is a free reimplementation of the macOS desktop environment for Linux, built on Wayland and Rust.",
      "nav.menu": "Toggle navigation menu",
      "lb.close": "Close enlarged view",
      "alt.hero": "Malus DE desktop",
      "alt.genie": "Genie effect",
      "alt.bh": "Black Hole effect",
      "alt.dark": "Light to dark mode transition",
      "alt.canopy": "Canopy search",
      "alt.br.split": "Branches split view",
      "alt.br.list": "Branches list view",
      "alt.br.columns": "Branches Miller columns",
      "alt.br.gallery": "Branches gallery view",
      "alt.br.tags": "Color tags in Branches",
      "alt.br.quicklook": "Liquid Glass Quick Look in Branches",
      "alt.br.livetext": "Live Text in Branches",
      "alt.br.terminal": "Integrated terminal in Branches",
      "alt.ap.theme": "Theme selector in System Settings",
      "alt.ap.accent": "Accent color applied to sidebar",
      "alt.ap.sidebar": "Sidebar tint with accent color",
      "alt.ap.glass": "Liquid Glass opacity control",
      "alt.ap.icons": "Icon style options",
      "alt.ap.corners": "Window and desktop corner radius controls",
      "alt.ap.buttons": "Window button position setting",
      "nav.overview": "Overview", "nav.highlights": "Highlights", "nav.branches": "Branches", "nav.features": "Features",
      "nav.install": "Install", "nav.roadmap": "Progress", "nav.specs": "Specs", "nav.get": "Install",
      "hero.eyebrow": "Prototype under active development",
      "hero.sub": "The macOS desktop.<br>Free. For Linux.",
      "hero.install": "Install", "hero.repo": "View on GitHub",
      "hd.aria": "Interactive Malus DE mini-desktop",
      "hd.menu.file": "File",
      "hd.menu.edit": "Edit",
      "hd.menu.view": "View",
      "hd.menu.window": "Window",
      "hd.menu.help": "Help",
      "hd.cc.toggle": "Toggle Appearance panel",
      "hd.side.fav": "Favorites",
      "hd.side.tags": "Tags",
      "hd.folder.recents": "Recents",
      "hd.folder.desktop": "Desktop",
      "hd.folder.docs": "Documents",
      "hd.folder.downloads": "Downloads",
      "hd.folder.projects": "Projects",
      "hd.folder.pictures": "Pictures",
      "hd.folder.music": "Music",
      "hd.tag.red": "Red",
      "hd.tag.orange": "Orange",
      "hd.tag.green": "Green",
      "hd.views.aria": "Branches views",
      "hd.view.icons": "Icon view",
      "hd.view.list": "List view",
      "hd.view.split": "Split view",
      "hd.count.16": "16 crates",
      "hd.count.4": "4 items",
      "hd.count.1": "1 item",
      "hd.count.8": "8 items",
      "hd.count.0": "Zero items",
      "hd.count.3": "3 items",
      "hd.col.name": "Name",
      "hd.col.kind": "Kind",
      "hd.col.size": "Size",
      "hd.kind.folder": "Folder",
      "hd.status.items": "6 items",
      "hd.status.free": "414.1 GB available",
      "hd.cc.title": "Appearance",
      "hd.cc.live": "Live",
      "hd.cc.theme": "Appearance mode",
      "hd.theme.dark": "Dark",
      "hd.theme.light": "Light",
      "hd.cc.accent": "Color",
      "hd.cc.corners": "Squircle corners",
      "hd.cc.tint": "Tint panels",
      "hd.canopy.placeholder": "Canopy · Search apps, files or 128 × 4…",
      "hd.dock.aria": "Interactive Malus DE Dock",
      "hd.app.branches": "Branches",
      "hd.app.canopy": "Canopy",
      "hd.app.settings": "Settings",
      "hd.app.terminal": "Terminal",
      "hd.app.link": "Malus Link",
      "hd.app.trash": "Trash",
      "intro.text": "A Wayland compositor of its own, written in Rust. A top bar with a global menu. A Dock that feels like home. <span>Everything you love about the Mac, on an open, modular stack you control.</span>",
      "sum.eyebrow": "At a glance",
      "sum.title": "The best of both worlds.<br><span class=\"grad\">Without the trade-offs.</span>",
      "sum.sub": "A quick look at how Malus DE stands apart from macOS and traditional Linux desktop environments.",
      "sum.p1.tag": "Compared to macOS",
      "sum.p1.title": "The same polish, without locked-in hardware.",
      "sum.p1.text": "Runs on any Linux PC or laptop under GPL-3.0, with custom accent colors, panel tinting, adjustable squircle corners and window controls wherever you want them.",
      "sum.p2.tag": "Compared to other Linux DEs",
      "sum.p2.title": "Not a fragile theme on top of GNOME or KDE.",
      "sum.p2.text": "Its own Rust Wayland compositor, real global menu, Branches, Dock, Canopy and Liquid Glass effects designed together as one cohesive system.",
      "sum.p3.tag": "Built to coexist",
      "sum.p3.title": "Isolated session and 0% idle GPU.",
      "sum.p3.text": "Installs as a separate session without touching your current desktop, supports Wayland + XWayland and can reopen your windows on login.",
      "sum.col.feature": "Feature",
      "sum.col.linux": "Other Linux DEs",
      "sum.r1.k": "Hardware & license",
      "sum.r1.m": "Any PC · GPL-3.0",
      "sum.r1.mac": "Apple hardware only",
      "sum.r1.lin": "Any PC · Open source",
      "sum.r2.k": "Mac-grade design",
      "sum.r2.m": "Native (Liquid Glass + squircles)",
      "sum.r2.mac": "Native",
      "sum.r2.lin": "Themes & fragile extensions",
      "sum.r3.k": "File manager",
      "sum.r3.m": "Branches (split, Miller, OCR, terminal)",
      "sum.r3.mac": "Finder (no split view or terminal)",
      "sum.r3.lin": "Dolphin / Nautilus / Thunar",
      "sum.r4.k": "Local file sharing",
      "sum.r4.m": "Malus Link · LocalSend (cross-platform)",
      "sum.r4.mac": "AirDrop (Apple devices only)",
      "sum.r4.lin": "Requires third-party app",
      "sum.r5.k": "Multi-monitor scaling",
      "sum.r5.m": "Independent fractional scaling",
      "sum.r5.mac": "Built-in HiDPI",
      "sum.r5.lin": "Varies by compositor",
      "sum.r6.k": "Visual customization",
      "sum.r6.m": "Custom accent, tint, corners & controls",
      "sum.r6.mac": "Very limited",
      "sum.r6.lin": "High, but inconsistent",
      "sum.r7.k": "Stack & efficiency",
      "sum.r7.m": "Rust + Wayland · 0% idle GPU",
      "sum.r7.mac": "Proprietary (Quartz)",
      "sum.r7.lin": "C / C++ / JavaScript",
      "hl.title": "Built to impress.<br>Powered by the GPU.",
      "hl.carousel.label": "Highlights",
      "hl.carousel.previous": "Previous highlight",
      "hl.carousel.next": "Next highlight",
      "hl.carousel.go.genie": "Go to Genie effect",
      "hl.carousel.go.black-hole": "Go to Black Hole effect",
      "hl.carousel.go.dark-mode": "Go to Dark Mode",
      "hl.carousel.go.canopy": "Go to Canopy",
      "hl.genie.eyebrow": "Genie effect", "hl.genie.title": "Minimize with magic.",
      "hl.genie.text": "Windows warp toward the Dock with non-linear physics, just the way it was always meant to be.",
      "hl.bh.eyebrow": "Black Hole", "hl.bh.title": "Closing was never this dramatic.",
      "hl.bh.text": "When you close a window, it collapses until it disappears into a black hole.",
      "hl.dark.eyebrow": "Dark Mode", "hl.dark.title": "Day to night, without a flicker.",
      "hl.canopy.eyebrow": "Canopy", "hl.canopy.title": "Find anything. Instantly.",
      "hl.canopy.text": "Apps, files, folders, calculator and clipboard in a single universal search.",
      "br.carousel.label": "Branches features",
      "br.zoom": "Enlarge Branches screenshot",
      "br.slide.split.title": "Split view",
      "br.slide.split.text": "Work with two locations side by side in one window.",
      "br.slide.list.title": "List view",
      "br.slide.list.text": "Browse folders as an expandable tree with resizable columns and alternating rows.",
      "br.slide.columns.title": "Miller columns",
      "br.slide.columns.text": "Browse folder hierarchies while keeping each level in view.",
      "br.slide.gallery.title": "Gallery",
      "br.slide.gallery.text": "Browse your images in a spacious visual view.",
      "br.slide.tags.title": "Color tags",
      "br.slide.tags.text": "Organize and recognize files with color tags.",
      "br.slide.quicklook.title": "Quick Look",
      "br.slide.quicklook.text": "Preview files in a quick window.",
      "br.slide.livetext.title": "Live Text",
      "br.slide.livetext.text": "Copy text directly from your images.",
      "br.slide.terminal.title": "Integrated terminal",
      "br.slide.terminal.text": "Run commands right inside Branches with automatic folder syncing.",
      "perf.title": "Rust, end to end.<br><span class=\"grad\">Fast by nature.</span>",
      "perf.s1": "specialized crates in one monorepo",
      "perf.s2": "GPU usage at idle with DRM/KMS idle sleeping",
      "perf.s3": "smooth animations at your display's refresh rate",
      "perf.s4": "true squircle corners on every window",
      "br.eyebrow": "Branches · Beta v0.2.0-beta.1", "br.title": "Your files.<br>Better than Finder.",
      "br.text": "Split view, list view, Miller columns, gallery, color tags, Liquid Glass Quick Look, Live Text, Malus Link and an integrated terminal that automatically follows your folder.",
      "why.eyebrow": "Why Malus DE",
      "why.title": "The elegance of macOS.<br>Without its limits.",
      "why.text": "Everything that makes Malus DE special at a glance: Mac-grade polish with the speed, modularity and freedom of Linux.",
      "why.glass.title": "GPU Optical Liquid Glass",
      "why.link.title": "Malus Link · LocalSend",
      "why.link.sub": "Linux · Mac · iOS · Android",
      "why.snap.title": "Snap Layouts<br>& auto-tiling",
      "why.rust.title": "Native Rust<br>0% idle GPU",
      "why.displays.title": "TrueSize<br>1:1",
      "why.displays.sub": "True physical scale & display memory",
      "why.displays.hotplug": "Auto hotplug",
      "why.focus.title": "Focus Modes",
      "why.focus.sub": "Schedules & smart alerts",
      "why.hero.sub": "Free macOS · Wayland · Rust",
      "why.gpu.title": "120 Hz GPU Effects",
      "why.accent.title": "Custom accent & tint",
      "why.squircle.title": "Squircles",
      "why.squircle.sub": "True squircle rounding on every component",
      "why.canopy.title": "Canopy Search",
      "why.canopy.prompt": "Apps, files, 24 × 8…<i class=\"bw-caret\"></i>",
      "why.branches.title": "Split-view Branches",
      "why.notifs.title": "Notifications & Dock",
      "why.term.title": "Terminal",
      "why.term.sub": "Embedded terminal, folder tracking",
      "why.capture.title": "Capture & OCR",
      "why.capture.sub": "MP4 · Live Text",
      "why.session.pill": "Isolated session · Reopen your windows",
      "ft.title": "Everything you expect.<br>And then some.",
      "ft.1.t": "Wayland compositor", "ft.1.d": "Smithay, DRM/KMS, XWayland, Snap Layouts and multi-monitor auto-tiling.",
      "ft.2.t": "Global menu", "ft.2.d": "App menus in the top bar over D-Bus.",
      "ft.3.t": "Floating Dock", "ft.3.d": "Magnification, folder Stacks, window thumbnails and Trash.",
      "ft.4.t": "Control Center & Malus Link", "ft.4.d": "Wi-Fi, Bluetooth, sound, Focus and LocalSend v2.1 file sharing.",
      "ft.5.t": "Focus", "ft.5.d": "Scheduled profiles and grouped notifications.",
      "ft.6.t": "Capture & recording", "ft.6.d": "Areas, isolated windows, MP4 and OCR extractor.",
      "ft.7.t": "Clipboard", "ft.7.d": "Persistent history with search and pinning.",
      "ft.8.t": "Mission Control", "ft.8.d": "Exposé, virtual spaces and multi-touch gestures.",
      "in.title": "One line.<br>That's it.",
      "in.sub": "Installs dependencies, builds in Release and registers the session on Fedora, Arch, Debian, Ubuntu and derivatives.",
      "in.copy": "Copy", "in.copied": "Copied",
      "in.after": "Then log out and choose Malus DE in your login manager, or run /usr/local/bin/malus-session from a TTY.",
      "in.opts": "Installer options", "in.tested": "Mainly tested on Fedora 45.",
      "rm.title": "Built step by step.",
      "rm.sub": "The core infrastructure is in place. Current work focuses on stabilizing, validating and completing.",
      "rm.done": "Done", "rm.wip": "In progress", "rm.plan": "Planned",
      "rm.1.t": "Compositor, Dock, Global menu and Control Center",
      "rm.2.t": "Clipboard, capture and native Settings",
      "rm.3.tag": "Beta",
      "rm.3.t": "Branches v0.2.0-beta.1, Gestures, Focus and notifications",
      "rm.4.t": "Malus Link, GPU engine, Accessibility and full Settings",
      "rm.5.t": "Native Safari-style web browser",
      "rm.link": "Read the full roadmap",
      "rm.devlog": "Read development log",
      "final.title": "Try it today.", "final.star": "Star us on GitHub",
      "ft.note": "Malus DE is a working prototype under active development. It is not intended as a public alpha or a stable replacement for your desktop. Malus DE is not affiliated with, associated with or endorsed by Apple Inc. macOS and Finder are trademarks of Apple Inc.",
      "ft.license": "GPL-3.0-or-later license. Colloid icons (GPL-3.0), Phosphor (MIT), macOS cursors (GPL-3.0), default wallpaper (Pexels License)."
    }
  };

  var root = document.documentElement;
  var store = {
    get: function (k) { try { return localStorage.getItem(k); } catch (e) { return null; } },
    set: function (k, v) { try { localStorage.setItem(k, v); } catch (e) { /* noop */ } }
  };
  var lang = store.get("malus-lang") ||
    ((navigator.language || "es").toLowerCase().indexOf("es") === 0 ? "es" : "en");

  function applyLang() {
    root.lang = lang;
    if (T[lang]["meta.title"]) {
      document.title = T[lang]["meta.title"];
    }
    var metaDesc = document.querySelector('meta[name="description"]');
    if (metaDesc && T[lang]["meta.desc"]) {
      metaDesc.setAttribute("content", T[lang]["meta.desc"]);
    }
    document.querySelectorAll("[data-i18n]").forEach(function (el) {
      var v = T[lang][el.getAttribute("data-i18n")];
      if (v !== undefined) { el.innerHTML = v; }
    });
    document.querySelectorAll("[data-i18n-aria-label]").forEach(function (el) {
      var v = T[lang][el.getAttribute("data-i18n-aria-label")];
      if (v !== undefined) { el.setAttribute("aria-label", v); }
    });
    document.querySelectorAll("[data-i18n-alt]").forEach(function (el) {
      var v = T[lang][el.getAttribute("data-i18n-alt")];
      if (v !== undefined) { el.setAttribute("alt", v); }
    });
    document.getElementById("lang").textContent = lang === "es" ? "EN" : "ES";
  }

  document.getElementById("lang").addEventListener("click", function () {
    lang = lang === "es" ? "en" : "es";
    store.set("malus-lang", lang);
    applyLang();
  });

  document.getElementById("copy").addEventListener("click", function () {
    var btn = this;
    var text = document.getElementById("cmd").textContent.replace(/^\s*\$\s*/, "");
    var done = function () {
      btn.textContent = T[lang]["in.copied"];
      setTimeout(function () { btn.textContent = T[lang]["in.copy"]; }, 1600);
    };
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(done, done);
    } else { done(); }
  });

  // Aparición al hacer scroll
  var reduce = window.matchMedia && matchMedia("(prefers-reduced-motion: reduce)").matches;
  var reveals = document.querySelectorAll(".reveal");
  if (!reduce && "IntersectionObserver" in window) {
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) {
        if (e.isIntersecting) { e.target.classList.add("visible"); io.unobserve(e.target); }
      });
    }, { rootMargin: "0px 0px -8% 0px", threshold: 0.08 });
    reveals.forEach(function (el) { io.observe(el); });
  } else {
    reveals.forEach(function (el) { el.classList.add("visible"); });
  }

  function initCarousel(carousel) {
    var viewport = carousel.querySelector("[data-carousel-viewport]");
    var slides = Array.prototype.slice.call(carousel.querySelectorAll("[data-carousel-slide]"));
    var dots = Array.prototype.slice.call(carousel.querySelectorAll("[data-carousel-dot]"));
    var previous = carousel.querySelector("[data-carousel-prev]");
    var next = carousel.querySelector("[data-carousel-next]");
    var activeIndex = -1;
    var scrollPending = false;

    function setActive(index) {
      if (index === activeIndex) { return; }
      activeIndex = index;

      slides.forEach(function (slide, i) {
        var active = i === activeIndex;
        var motion = slide.querySelector(".highlight-motion");
        slide.classList.toggle("is-active", active);
        slide.setAttribute("aria-current", active ? "true" : "false");

        if (active && !reduce && motion) {
          var src = motion.getAttribute("data-animated-src");
          motion.addEventListener("load", function () {
            slide.classList.add("is-playing");
          }, { once: true });
          motion.addEventListener("error", function () {
            console.error("No se pudo cargar la animación destacada: " + src);
          }, { once: true });
          motion.setAttribute("src", src);
        } else {
          if (motion) { motion.removeAttribute("src"); }
          slide.classList.remove("is-playing");
        }
      });

      dots.forEach(function (dot, i) {
        dot.setAttribute("aria-current", i === activeIndex ? "true" : "false");
      });
      previous.disabled = activeIndex === 0;
      next.disabled = activeIndex === slides.length - 1;
    }

    function updateActiveFromScroll() {
      scrollPending = false;
      var viewportCenter = viewport.getBoundingClientRect().left + viewport.clientWidth / 2;
      var nearestIndex = 0;
      var nearestDistance = Infinity;

      slides.forEach(function (slide, i) {
        var rect = slide.getBoundingClientRect();
        var distance = Math.abs(rect.left + rect.width / 2 - viewportCenter);
        if (distance < nearestDistance) {
          nearestDistance = distance;
          nearestIndex = i;
        }
      });
      setActive(nearestIndex);
    }

    function scheduleActiveUpdate() {
      if (!scrollPending) {
        scrollPending = true;
        requestAnimationFrame(updateActiveFromScroll);
      }
    }

    function scrollToSlide(index) {
      var targetIndex = Math.max(0, Math.min(index, slides.length - 1));
      slides[targetIndex].scrollIntoView({
        behavior: reduce ? "auto" : "smooth",
        block: "nearest",
        inline: "center"
      });
      setActive(targetIndex);
    }

    viewport.addEventListener("scroll", scheduleActiveUpdate, { passive: true });
    viewport.addEventListener("keydown", function (event) {
      if (event.key === "ArrowLeft" && activeIndex > 0) {
        event.preventDefault();
        scrollToSlide(activeIndex - 1);
      } else if (event.key === "ArrowRight" && activeIndex < slides.length - 1) {
        event.preventDefault();
        scrollToSlide(activeIndex + 1);
      }
    });
    slides.forEach(function (slide, i) {
      slide.addEventListener("focusin", function () { scrollToSlide(i); });
      slide.addEventListener("click", function (event) {
        if (i === activeIndex && event.target && event.target.matches && event.target.matches("img[data-zoomable]")) {
          openLightbox(event.target, slide);
          return;
        }
        scrollToSlide(i);
      });
    });
    dots.forEach(function (dot) {
      dot.addEventListener("click", function () {
        scrollToSlide(Number(dot.getAttribute("data-carousel-dot")));
      });
    });
    previous.addEventListener("click", function () { scrollToSlide(activeIndex - 1); });
    next.addEventListener("click", function () { scrollToSlide(activeIndex + 1); });
    window.addEventListener("resize", scheduleActiveUpdate);
    setActive(0);
  }

  function initCarousels() {
    document.querySelectorAll(".highlight-carousel").forEach(initCarousel);
  }

  function initBranchesShowcase() {
    var rootEl = document.querySelector("[data-branches-showcase]");
    if (!rootEl) { return; }
    var tabsBar = rootEl.querySelector(".branches-tabs");
    var tabs = Array.prototype.slice.call(rootEl.querySelectorAll("[data-br-tab]"));
    var panels = Array.prototype.slice.call(rootEl.querySelectorAll("[data-br-panel]"));
    var zoomBtn = rootEl.querySelector("[data-br-zoom]");
    var capTitle = document.getElementById("branchesCapTitle");
    var capText = document.getElementById("branchesCapText");
    var activeIndex = 0;

    function selectTab(index, focusTab) {
      var nextIndex = (index + tabs.length) % tabs.length;
      activeIndex = nextIndex;
      tabs.forEach(function (tab, i) {
        var active = i === activeIndex;
        tab.setAttribute("aria-selected", active ? "true" : "false");
        tab.setAttribute("tabindex", active ? "0" : "-1");
      });
      panels.forEach(function (panel, i) {
        var active = i === activeIndex;
        panel.classList.toggle("is-active", active);
        panel.setAttribute("aria-hidden", active ? "false" : "true");
      });
      var activeTab = tabs[activeIndex];
      if (activeTab) {
        var titleKey = activeTab.getAttribute("data-title-key");
        var textKey = activeTab.getAttribute("data-text-key");
        if (capTitle && titleKey) {
          capTitle.setAttribute("data-i18n", titleKey);
          if (T[lang][titleKey] !== undefined) { capTitle.innerHTML = T[lang][titleKey]; }
        }
        if (capText && textKey) {
          capText.setAttribute("data-i18n", textKey);
          if (T[lang][textKey] !== undefined) { capText.innerHTML = T[lang][textKey]; }
        }
        if (focusTab) { activeTab.focus(); }
        if (tabsBar && tabsBar.scrollWidth > tabsBar.clientWidth) {
          var targetLeft = activeTab.offsetLeft - (tabsBar.clientWidth - activeTab.offsetWidth) / 2;
          tabsBar.scrollTo({ left: Math.max(0, targetLeft), behavior: reduce ? "auto" : "smooth" });
        }
      }
    }

    function openActiveInLightbox() {
      var activePanel = panels[activeIndex];
      var img = activePanel ? activePanel.querySelector("img") : null;
      if (!img) { return; }
      openLightbox(img, { querySelector: function () { return capTitle; } });
    }

    tabs.forEach(function (tab, i) {
      tab.addEventListener("click", function () { selectTab(i, false); });
      tab.addEventListener("keydown", function (event) {
        if (event.key === "ArrowRight") {
          event.preventDefault();
          selectTab(activeIndex + 1, true);
        } else if (event.key === "ArrowLeft") {
          event.preventDefault();
          selectTab(activeIndex - 1, true);
        } else if (event.key === "Home") {
          event.preventDefault();
          selectTab(0, true);
        } else if (event.key === "End") {
          event.preventDefault();
          selectTab(tabs.length - 1, true);
        }
      });
    });

    panels.forEach(function (panel) {
      var img = panel.querySelector("img[data-zoomable]");
      if (img) {
        img.addEventListener("click", openActiveInLightbox);
      }
    });

    if (zoomBtn) {
      zoomBtn.addEventListener("click", openActiveInLightbox);
    }
  }

  // Barra local adaptativa (oscura sobre secciones negras) y escala del hero
  var localnav = document.getElementById("localnav");
  var heroMedia = document.getElementById("heroMedia");
  var darkSections = document.querySelectorAll(".hero, .intro, .summary, .perf, .install");
  var ticking = false;

  function onScroll() {
    ticking = false;
    var probe = localnav.getBoundingClientRect().bottom;
    var onDark = false;
    darkSections.forEach(function (s) {
      var r = s.getBoundingClientRect();
      if (r.top <= probe && r.bottom >= probe) { onDark = true; }
    });
    localnav.classList.toggle("on-dark", onDark);

    if (!reduce && heroMedia) {
      var r = heroMedia.getBoundingClientRect();
      var vh = window.innerHeight;
      var p = Math.min(Math.max((vh - r.top) / (vh * 1.1), 0), 1);
      var scale = 0.86 + 0.14 * p;
      heroMedia.style.transform = "scale(" + scale.toFixed(4) + ")";
    }
  }
  window.addEventListener("scroll", function () {
    if (!ticking) { ticking = true; requestAnimationFrame(onScroll); }
  }, { passive: true });
  window.addEventListener("resize", onScroll);

  // Menú móvil
  var menuToggle = document.getElementById("menuToggle");
  var mobileNav = document.getElementById("mobileNav");
  function setMobileMenu(open) {
    if (!menuToggle || !mobileNav) { return; }
    menuToggle.setAttribute("aria-expanded", open ? "true" : "false");
    mobileNav.hidden = !open;
  }
  if (menuToggle && mobileNav) {
    menuToggle.addEventListener("click", function () {
      setMobileMenu(mobileNav.hidden);
    });
    mobileNav.querySelectorAll("a").forEach(function (link) {
      link.addEventListener("click", function () { setMobileMenu(false); });
    });
  }

  // Lightbox para ampliar capturas activas
  var lightbox = document.getElementById("lightbox");
  var lightboxImg = document.getElementById("lightboxImg");
  var lightboxCaption = document.getElementById("lightboxCaption");
  var lightboxClose = document.getElementById("lightboxClose");
  function openLightbox(img, slide) {
    if (!lightbox || !lightboxImg) { return; }
    lightboxImg.src = img.currentSrc || img.src;
    lightboxImg.alt = img.alt || "";
    var titleEl = slide ? slide.querySelector("h3") : null;
    if (lightboxCaption) {
      lightboxCaption.textContent = titleEl ? titleEl.textContent : (img.alt || "");
    }
    lightbox.hidden = false;
    document.body.style.overflow = "hidden";
    if (lightboxClose) { lightboxClose.focus(); }
  }
  function closeLightbox() {
    if (!lightbox || lightbox.hidden) { return; }
    lightbox.hidden = true;
    document.body.style.overflow = "";
  }
  if (lightbox) {
    lightbox.addEventListener("click", function (e) {
      if (e.target === lightbox) { closeLightbox(); }
    });
  }
  if (lightboxClose) {
    lightboxClose.addEventListener("click", closeLightbox);
  }
  document.querySelectorAll(".bento-wall img[data-zoomable]").forEach(function (img) {
    img.addEventListener("click", function () {
      openLightbox(img, null);
    });
  });
  document.addEventListener("keydown", function (e) {
    if (e.key === "Escape") {
      closeLightbox();
      setMobileMenu(false);
    }
  });

  function initHeroDesktop() {
    var desk = document.getElementById("heroDesktop");
    if (!desk) { return; }

    // Reloj + fecha real en formato Malus DE (ej. "dom 13 dic 20:42")
    var clockEl = document.getElementById("hdClock");
    function updateClock() {
      if (!clockEl) { return; }
      var now = new Date();
      var locale = lang === "es" ? "es-ES" : "en-US";
      try {
        var day = now.toLocaleDateString(locale, { weekday: "short", day: "numeric", month: "short" }).replace(/\./g, "");
        var hh = String(now.getHours()).padStart(2, "0");
        var mm = String(now.getMinutes()).padStart(2, "0");
        clockEl.textContent = day + " " + hh + ":" + mm;
      } catch (e) {
        clockEl.textContent = String(now.getHours()).padStart(2, "0") + ":" + String(now.getMinutes()).padStart(2, "0");
      }
    }
    updateClock();
    setInterval(updateClock, 30000);

    // Claro / Oscuro (tarjetas y acceso rápido en barra superior)
    var themeBtns = desk.querySelectorAll("[data-hd-theme]");
    function setDesktopLight(isLight) {
      desk.classList.toggle("is-light", isLight);
      themeBtns.forEach(function (b) {
        b.classList.toggle("is-active", (b.getAttribute("data-hd-theme") === "light") === isLight);
      });
    }
    themeBtns.forEach(function (btn) {
      btn.addEventListener("click", function () {
        setDesktopLight(btn.getAttribute("data-hd-theme") === "light");
      });
    });
    var quickTheme = document.getElementById("hdQuickTheme");
    if (quickTheme) {
      quickTheme.addEventListener("click", function () {
        setDesktopLight(!desk.classList.contains("is-light"));
      });
    }

    // Cambio de vista en Branches (Iconos / Lista / Split F3)
    var hdWin = document.getElementById("hdWin");
    var viewBtns = desk.querySelectorAll("[data-hd-view]");
    viewBtns.forEach(function (btn) {
      btn.addEventListener("click", function () {
        var mode = btn.getAttribute("data-hd-view");
        if (hdWin && mode) { hdWin.setAttribute("data-view", mode); }
        viewBtns.forEach(function (b) { b.classList.toggle("is-on", b === btn); });
      });
    });

    // Color de acento en vivo
    var swatches = desk.querySelectorAll("[data-hd-accent]");
    swatches.forEach(function (sw) {
      sw.addEventListener("click", function () {
        var color = sw.getAttribute("data-hd-accent");
        if (color) { desk.style.setProperty("--hd-accent", color); }
        swatches.forEach(function (s) {
          var active = s === sw;
          s.classList.toggle("is-active", active);
          s.setAttribute("aria-pressed", active ? "true" : "false");
        });
      });
    });

    // Slider de curvatura squircle
    var radiusRange = document.getElementById("hdRadiusRange");
    var radiusVal = document.getElementById("hdRadiusVal");
    function syncRadius() {
      if (!radiusRange) { return; }
      var v = Number(radiusRange.value);
      var min = Number(radiusRange.min || 0);
      var max = Number(radiusRange.max || 28);
      var pct = ((v - min) / (max - min)) * 100;
      desk.style.setProperty("--hd-radius", v + "px");
      radiusRange.style.setProperty("--hd-range-pct", pct.toFixed(1) + "%");
      if (radiusVal) { radiusVal.textContent = v + " px"; }
    }
    if (radiusRange) {
      radiusRange.addEventListener("input", syncRadius);
      syncRadius();
    }

    // Switches de Tintado y Liquid Glass
    var tintBtn = document.getElementById("hdToggleTint");
    if (tintBtn) {
      tintBtn.addEventListener("click", function () {
        var on = desk.getAttribute("data-tint") !== "on";
        desk.setAttribute("data-tint", on ? "on" : "off");
        tintBtn.classList.toggle("is-on", on);
        tintBtn.setAttribute("aria-pressed", on ? "true" : "false");
      });
    }
    var glassBtn = document.getElementById("hdToggleGlass");
    if (glassBtn) {
      glassBtn.addEventListener("click", function () {
        var on = desk.getAttribute("data-glass") !== "on";
        desk.setAttribute("data-glass", on ? "on" : "off");
        glassBtn.classList.toggle("is-on", on);
        glassBtn.setAttribute("aria-pressed", on ? "true" : "false");
      });
    }

    // Mostrar/ocultar Aspecto y Canopy desde la barra superior
    var ccBtn = document.getElementById("hdToggleCc");
    var ccPanel = document.getElementById("hdCc");
    var canopyEl = document.getElementById("hdCanopy");
    if (ccBtn && ccPanel) {
      ccBtn.addEventListener("click", function () {
        var hidden = ccPanel.classList.toggle("is-hidden");
        ccBtn.classList.toggle("is-active", !hidden);
        ccBtn.setAttribute("aria-pressed", hidden ? "false" : "true");
      });
    }
    var quickCanopy = document.getElementById("hdQuickCanopy");
    if (quickCanopy && canopyEl) {
      quickCanopy.addEventListener("click", function () {
        canopyEl.hidden = !canopyEl.hidden;
      });
    }

    // Cambio de carpeta en la sidebar de Branches
    var folderTitle = document.getElementById("hdFolderTitle");
    var pathLeaf = document.getElementById("hdPathLeaf");
    var folderBtns = desk.querySelectorAll("[data-hd-folder]");
    folderBtns.forEach(function (btn) {
      btn.addEventListener("click", function () {
        folderBtns.forEach(function (b) { b.classList.toggle("is-active", b === btn); });
        var labelSpan = btn.querySelector("[data-i18n]");
        if (labelSpan) {
          var key = labelSpan.getAttribute("data-i18n");
          [folderTitle, pathLeaf].forEach(function (el) {
            if (el && key) {
              el.setAttribute("data-i18n", key);
              if (T[lang][key] !== undefined) { el.innerHTML = T[lang][key]; }
            }
          });
        }
      });
    });

    // Selección de archivos/filas en Branches
    var fileCards = desk.querySelectorAll("#hdFiles .hd-file");
    fileCards.forEach(function (card) {
      card.addEventListener("click", function () {
        fileCards.forEach(function (c) { c.classList.toggle("is-sel", c === card); });
      });
    });
    var listRows = desk.querySelectorAll(".hd-list-row");
    listRows.forEach(function (row) {
      row.addEventListener("click", function () {
        listRows.forEach(function (r) { r.classList.toggle("is-sel", r === row); });
      });
    });

    // Magnificación continua estilo macOS/Malus DE Dock (curva coseno suave por posición del puntero)
    var dockEl = desk.querySelector(".hd-dock");
    var dockItems = Array.prototype.slice.call(desk.querySelectorAll(".hd-dock-item"));
    if (dockEl && dockItems.length && !reduce) {
      var dockRaf = 0;
      var lastPointerX = null;
      var MAG_RADIUS = 118;

      function applyDockMagnification() {
        dockRaf = 0;
        if (lastPointerX === null) { return; }
        dockItems.forEach(function (item) {
          var rect = item.getBoundingClientRect();
          var center = rect.left + rect.width * 0.5;
          var dist = Math.abs(lastPointerX - center);
          var mag = dist < MAG_RADIUS ? 0.5 * (1 + Math.cos((Math.PI * dist) / MAG_RADIUS)) : 0;
          item.style.setProperty("--mag", mag.toFixed(4));
        });
      }

      dockEl.addEventListener("pointermove", function (event) {
        if (event.pointerType === "touch") { return; }
        lastPointerX = event.clientX;
        dockEl.classList.add("is-hovering");
        if (!dockRaf) { dockRaf = requestAnimationFrame(applyDockMagnification); }
      });

      dockEl.addEventListener("pointerleave", function () {
        lastPointerX = null;
        if (dockRaf) { cancelAnimationFrame(dockRaf); dockRaf = 0; }
        dockEl.classList.remove("is-hovering");
        dockItems.forEach(function (item) {
          item.style.setProperty("--mag", "0");
        });
      });
    }

    // Interacción del Dock
    desk.querySelectorAll("[data-hd-app]").forEach(function (item) {
      item.addEventListener("click", function () {
        var app = item.getAttribute("data-hd-app");
        if (app === "canopy" && canopyEl) {
          canopyEl.hidden = !canopyEl.hidden;
        } else if (app === "settings" && ccPanel) {
          ccPanel.classList.remove("is-hidden");
          if (ccBtn) {
            ccBtn.classList.add("is-active");
            ccBtn.setAttribute("aria-pressed", "true");
          }
          if (canopyEl) { canopyEl.hidden = true; }
        } else if (app === "branches") {
          if (canopyEl) { canopyEl.hidden = true; }
          var el = document.getElementById("branches");
          if (el) { el.scrollIntoView({ behavior: reduce ? "auto" : "smooth" }); }
        } else {
          if (canopyEl) { canopyEl.hidden = true; }
          var why = document.getElementById("why-malus");
          if (why) { why.scrollIntoView({ behavior: reduce ? "auto" : "smooth" }); }
        }
      });
    });
  }

  applyLang();
  initHeroDesktop();
  initCarousels();
  initBranchesShowcase();
  onScroll();
})();
