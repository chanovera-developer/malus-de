(function () {
  "use strict";

  var T = {
    es: {
      "meta.title": "Malus DE — Escritorio estilo macOS para Linux (Wayland/Rust)",
      "meta.desc": "Malus DE es un entorno de escritorio libre (GPL-3.0) estilo macOS para Linux en Wayland y Rust: Liquid Glass por GPU, Branches, Dock y menú global.",
      "hero.h1sr": " — Entorno de escritorio estilo macOS para Linux en Wayland y Rust",
      "a11y.skip": "Saltar al contenido",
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
      "nav.install": "Instalar", "nav.status": "Estado", "nav.faq": "FAQ", "nav.specs": "Especificaciones", "nav.sponsor": "Patrocinar", "nav.get": "Instalar",
      "nav.aria": "Navegación de producto", "intro.aria": "Introducción a Malus DE",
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
      "perf.s3": "animaciones sincronizadas a la tasa de tu pantalla",
      "perf.s4": "esquinas squircle reales en cada ventana",
      "br.eyebrow": "Branches · Beta v0.2.0-beta.1", "br.title": "Tus archivos.<br>Mejor que en Finder.",
      "br.text": "Vista dividida, vista de lista, Columnas Miller, galería, etiquetas de color, Quick Look Liquid Glass, Texto en vivo, Malus Link y terminal integrada que sigue automáticamente tu carpeta.",
      "why.eyebrow": "Por qué Malus DE",
      "why.title": "La elegancia.<br>Sin sus límites.",
      "why.text": "Todo lo que hace especial a Malus DE en un solo vistazo: refinamiento de Mac con la velocidad, modularidad y libertad de Linux.",
      "why.glass.title": "Liquid Glass óptico por GPU",
      "why.link.title": "Malus Link · LocalSend",
      "why.link.sub": "Linux · Mac · iOS · Android",
      "why.snap.title": "Snap Layouts<br>y auto-tiling",
      "why.rust.title": "Rust nativo<br>0% GPU en reposo",
      "why.displays.eyebrow": "Multi-monitor",
      "why.displays.title": "TrueSize 1:1",
      "why.displays.p1": "Escala independiente por monitor (100%–250%).",
      "why.displays.p2": "Altura ajustable al píxel (±1 px) para continuidad real.",
      "why.displays.p3": "Recuerda posición, escala y altura al reconectar.",
      "why.displays.step": "±2.5%",
      "why.displays.hotplug": "Hotplug · Restaura tu perfil",
      "why.focus.title": "Modos de Enfoque",
      "why.focus.sub": "Horarios y alertas inteligentes",
      "why.hero.sub": "macOS libre · Wayland · Rust",
      "why.gpu.title": "Efectos por GPU",
      "why.gpu.aria": "Animaciones por GPU",
      "why.gpu.genie": "Genie",
      "why.gpu.bh": "Black Hole",
      "why.gpu.dark": "Modo oscuro",
      "why.gpl.sub": "Código libre",
      "why.clip.title": "Portapapeles",
      "why.accent.title": "Acento libre y tintado",
      "why.squircle.title": "Squircles",
      "why.squircle.sub": "Redondeado squircle real en todos los componentes",
      "why.canopy.title": "Búsqueda Canopy",
      "why.canopy.prompt": "Apps, archivos, 24 × 8…<i class=\"bw-caret\"></i>",
      "why.branches.title": "Branches con pantalla dividida",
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
      "in.opts": "Opciones del instalador", "in.tested": "Probado principalmente en Fedora 45. ¿Usas NixOS? Hay soporte experimental: <a href=\"https://github.com/chanovera-developer/malus-de/blob/main/docs/NIXOS.md\" rel=\"noopener noreferrer\">sigue la guía</a>.",
      "in.uninstall.title": "Actualizar o desinstalar limpiamente",
      "in.uninstall.code": "# Actualizar: vuelve a ejecutar el instalador (reutiliza tu carpeta y compila cambios)\ncurl -fsSL https://malus-de.site/install | bash\n\n# Desinstalar sin tocar GNOME, KDE ni Hyprland:\nsudo rm -f /usr/share/wayland-sessions/malus.desktop /usr/local/bin/malus-*\nsudo rm -rf /usr/local/share/malus-de /usr/share/applications/dev.malus.*.desktop\nrm -rf ~/.config/malus-de",
      "sc.eyebrow": "Primeros pasos tras instalar",
      "sc.title": "Atajos esenciales desde el minuto uno.",
      "sc.note": "Usa modo macOS (⌘) por defecto, con traducción automática ⌘→Ctrl en apps Linux (preservando Ctrl+C en terminal) y modo Linux (Ctrl) opcional en Ajustes.",
      "sc.canopy.t": "Canopy", "sc.canopy.d": "Buscador de apps, archivos y calculadora",
      "sc.switch.t": "App Switcher", "sc.switch.d": "Cambia o cierra ventanas en HUD / Deck",
      "sc.shot.t": "Captura y grabación", "sc.shot.d": "Barra interactiva · ⌘⇧4 área · ⌘⇧O texto OCR",
      "sc.tile.t": "Auto-Tiling y Snap", "sc.tile.d": "Alterna mosaico · ⌘ + flechas para acoplar",
      "sc.mc.t": "Mission Control", "sc.mc.d": "Exposé y espacios · también con 3 dedos en trackpad",
      "sc.br.t": "Branches", "sc.br.d": "Pantalla dividida, Quick Look y Enter para renombrar",
      "sc.lock.t": "Bloquear sesión", "sc.lock.d": "Bloqueo inmediato (Ctrl+Alt+L en modo Linux)",
      "sc.rec.t": "Recuperación segura DRM", "sc.rec.d": "Cierra el compositor y vuelve al login · Ctrl+Alt+F1–F12 TTY",
      "st.eyebrow": "Estado actual del proyecto",
      "st.title": "Transparencia total.<br><span class=\"grad\">Qué funciona hoy y qué viene.</span>",
      "st.sub": "Malus DE es un prototipo funcional en fase de maduración y estabilización. Su infraestructura principal ya corre a diario en pruebas, pero todavía no está pensado como reemplazo estable de producción en cualquier equipo.",
      "st.meter.aria": "Progreso de hitos de Malus DE",
      "st.meter.title": "Avance técnico por hitos (M1 – M25)",
      "st.meter.done": "16 completados",
      "st.meter.wip": "6 en progreso",
      "st.meter.plan": "3 planificados",
      "st.c1.tag": "Operativo hoy",
      "st.c1.title": "Base diaria construida",
      "st.c1.l1": "Compositor Wayland Smithay (DRM/KMS + XWayland), Snap Layouts y auto-tiling.",
      "st.c1.l2": "Menú global, Barra superior, Centro de Control y Dock flotante con Pilas.",
      "st.c1.l3": "Branches v0.2.0-beta.1 con 4 vistas, F3 dividido, Quick Look, OCR y terminal Rust.",
      "st.c1.l4": "Canopy reactivo, Modos de Enfoque, notificaciones, Portapapeles, TrueSize 1:1 y Ajustes bilingües.",
      "st.c2.tag": "En estabilización",
      "st.c2.title": "Pulido y validación real",
      "st.c2.l1": "Pruebas en hardware variado, distintas GPUs y configuraciones multi-monitor.",
      "st.c2.l2": "Malus Link (LocalSend v2.1) y migración progresiva al motor gráfico nativo.",
      "st.c2.l3": "Energía e inactividad (ext-idle-notify, tapa y suspensión) y Night Shift/VRR.",
      "st.c2.l4": "Agente Polkit nativo, indicadores de cámara/micrófono y zoom GPU de accesibilidad.",
      "st.c3.tag": "Próximos hitos",
      "st.c3.title": "En el horizonte",
      "st.c3.l1": "ScreenCast PipeWire vía xdg-desktop-portal (compartir pantalla en OBS y navegadores).",
      "st.c3.l2": "IME (text-input-v3/Fcitx5), selector de emojis y bloqueo de puntero para juegos.",
      "st.c3.l3": "Instalación empaquetada por distribución y flujo guiado de reversión.",
      "st.c3.l4": "Navegador web nativo estilo Safari integrado con Malus DE (M25).",
      "st.footnote": "Validado principalmente en Fedora 45. El alcance técnico refleja el estado actual del repositorio y puede variar según GPU, controladores o distribución.",
      "faq.eyebrow": "Preguntas frecuentes",
      "faq.title": "Antes de probarlo.",
      "faq.q1": "¿Afecta o modifica mi GNOME, KDE o Hyprland actual?",
      "faq.a1": "No. Malus DE ejecuta su propia sesión Wayland totalmente aislada: toda su configuración vive en <code>~/.config/malus-de/</code> y tus escritorios existentes permanecen intactos en el gestor de inicio de sesión.",
      "faq.q2": "¿Qué GPUs, monitores y aplicaciones son compatibles?",
      "faq.a2": "Funciona sobre DRM/KMS con soporte Wayland nativo y XWayland para aplicaciones clásicas (GTK, Qt, Electron y Flatpak). Incluye escalado fraccional independiente, TrueSize 1:1 y memoria multi-monitor al reconectar.",
      "faq.q3": "¿En qué distribuciones puedo instalarlo?",
      "faq.a3": "El entorno principal de validación es Fedora 45, pero <code>automate-install.sh</code> detecta automáticamente Fedora/RHEL, Arch Linux, Debian, Ubuntu y derivadas para instalar dependencias y compilar en Release. En NixOS el soporte es experimental: se declara en la configuración del sistema, sin este instalador.",
      "faq.q4": "¿Es seguro probarlo en mi equipo principal?",
      "faq.a4": "Sí, como sesión alternativa junto a tu escritorio habitual. Si en algún momento el compositor no responde, <code>Ctrl + Alt + BackSpace</code> fuerza un cierre limpio de vuelta al login y <code>Ctrl + Alt + F1–F12</code> cambia de TTY.",
      "faq.q5": "¿Cómo reporto fallos o colaboro con el proyecto?",
      "faq.a5": "Si ocurre un cierre inesperado, <code>malus-de-crash-reporter</code> muestra el diagnóstico y te permite guardarlo en un archivo de texto para adjuntarlo en un Issue de GitHub. Todo el monorepo está escrito en Rust bajo licencia GPL-3.0 y las pruebas en distintas distros y GPUs son de gran ayuda.",
      "com.eyebrow": "Comunidad · Código abierto GPL-3.0",
      "com.title": "Ayúdanos a construirlo.",
      "com.text": "Prueba Malus DE en tu hardware, abre un Issue en GitHub si encuentras fallos o contribuye directamente al monorepo Rust.",
      "com.issues": "Reportar un fallo",
      "com.repo": "Explorar código",
      "com.devlog": "Leer Devlog",
      "sp.eyebrow": "Apoya el proyecto",
      "sp.title": "Mantén Malus DE independiente.",
      "sp.text": "Software libre GPL-3.0 sin patrocinadores corporativos. Tu apoyo financia tiempo de desarrollo y hardware de pruebas — el proyecto seguirá siendo 100 % gratuito.",
      "sp.cta": "Patrocinar en GitHub",
      "rm.link": "Leer la hoja de ruta completa",
      "rm.devlog": "Ver diario de desarrollo",
      "final.title": "Pruébalo hoy.", "final.star": "Danos una estrella en GitHub",
      "ft.note": "Malus DE es un prototipo funcional en desarrollo activo. No está pensado como alpha pública ni como reemplazo estable de tu escritorio. Malus DE no está afiliado, asociado ni respaldado por Apple Inc. macOS y Finder son marcas de Apple Inc.",
      "ft.license": "Licencia GPL-3.0 o posterior. Iconos Colloid (GPL-3.0), Phosphor (MIT), cursores macOS (GPL-3.0), fondo por defecto (Pexels License)."
    },
    en: {
      "meta.title": "Malus DE — macOS-Style Linux Desktop on Wayland & Rust",
      "meta.desc": "Malus DE is a free (GPL-3.0) macOS-style Linux desktop built on Wayland and Rust, with GPU Liquid Glass, Branches file manager, Dock, and global menu.",
      "hero.h1sr": " — Free macOS-style Desktop Environment for Linux on Wayland and Rust",
      "a11y.skip": "Skip to content",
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
      "nav.install": "Install", "nav.status": "Status", "nav.faq": "FAQ", "nav.specs": "Specs", "nav.sponsor": "Sponsor", "nav.get": "Install",
      "nav.aria": "Product navigation", "intro.aria": "Introduction to Malus DE",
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
      "perf.s3": "animations synced to your display refresh rate",
      "perf.s4": "true squircle corners on every window",
      "br.eyebrow": "Branches · Beta v0.2.0-beta.1", "br.title": "Your files.<br>Better than Finder.",
      "br.text": "Split view, list view, Miller columns, gallery, color tags, Liquid Glass Quick Look, Live Text, Malus Link and an integrated terminal that automatically follows your folder.",
      "why.eyebrow": "Why Malus DE",
      "why.title": "The elegance.<br>Without its limits.",
      "why.text": "Everything that makes Malus DE special at a glance: Mac-grade polish with the speed, modularity and freedom of Linux.",
      "why.glass.title": "GPU Optical Liquid Glass",
      "why.link.title": "Malus Link · LocalSend",
      "why.link.sub": "Linux · Mac · iOS · Android",
      "why.snap.title": "Snap Layouts<br>& auto-tiling",
      "why.rust.title": "Native Rust<br>0% idle GPU",
      "why.displays.eyebrow": "Multi-display",
      "why.displays.title": "TrueSize 1:1",
      "why.displays.p1": "Independent scale per monitor (100%–250%).",
      "why.displays.p2": "Pixel-exact height tuning (±1 px) for seamless continuity.",
      "why.displays.p3": "Remembers position, scale & height on reconnect.",
      "why.displays.step": "±2.5%",
      "why.displays.hotplug": "Hotplug · Restores your profile",
      "why.focus.title": "Focus Modes",
      "why.focus.sub": "Schedules & smart alerts",
      "why.hero.sub": "Free macOS · Wayland · Rust",
      "why.gpu.title": "GPU Effects",
      "why.gpu.aria": "GPU animations",
      "why.gpu.genie": "Genie",
      "why.gpu.bh": "Black Hole",
      "why.gpu.dark": "Dark Mode",
      "why.gpl.sub": "Open Source",
      "why.clip.title": "Clipboard",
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
      "in.opts": "Installer options", "in.tested": "Mainly tested on Fedora 45. On NixOS? Support is experimental: <a href=\"https://github.com/chanovera-developer/malus-de/blob/main/docs/NIXOS.md\" rel=\"noopener noreferrer\">follow the guide</a>.",
      "in.uninstall.title": "Update or uninstall cleanly",
      "in.uninstall.code": "# Update: re-run the installer (reuses your checkout and rebuilds changes)\ncurl -fsSL https://malus-de.site/install | bash\n\n# Uninstall without touching GNOME, KDE or Hyprland:\nsudo rm -f /usr/share/wayland-sessions/malus.desktop /usr/local/bin/malus-*\nsudo rm -rf /usr/local/share/malus-de /usr/share/applications/dev.malus.*.desktop\nrm -rf ~/.config/malus-de",
      "sc.eyebrow": "First steps after installing",
      "sc.title": "Essential shortcuts from minute one.",
      "sc.note": "Uses macOS mode (⌘) by default, with transparent ⌘→Ctrl remapping in Linux apps (preserving Ctrl+C in terminals) and an optional Linux mode (Ctrl) in Settings.",
      "sc.canopy.t": "Canopy", "sc.canopy.d": "Launcher for apps, files and calculator",
      "sc.switch.t": "App Switcher", "sc.switch.d": "Switch or close windows in HUD / Deck",
      "sc.shot.t": "Capture & recording", "sc.shot.d": "Interactive bar · ⌘⇧4 area · ⌘⇧O OCR text",
      "sc.tile.t": "Auto-Tiling & Snap", "sc.tile.d": "Toggle tiling · ⌘ + arrows to snap windows",
      "sc.mc.t": "Mission Control", "sc.mc.d": "Exposé and spaces · also 3-finger trackpad swipe",
      "sc.br.t": "Branches", "sc.br.d": "Split screen, Quick Look and Enter to rename",
      "sc.lock.t": "Lock session", "sc.lock.d": "Instant lock (Ctrl+Alt+L in Linux mode)",
      "sc.rec.t": "Safe DRM recovery", "sc.rec.d": "Cleanly exits compositor to login · Ctrl+Alt+F1–F12 TTY",
      "st.eyebrow": "Current project status",
      "st.title": "Full transparency.<br><span class=\"grad\">What works today and what's next.</span>",
      "st.sub": "Malus DE is a functional prototype in active maturation and stabilization. Its core infrastructure already runs daily in testing, though it is not yet intended as a drop-in stable production desktop on every machine.",
      "st.meter.aria": "Malus DE milestone progress",
      "st.meter.title": "Technical progress across milestones (M1 – M25)",
      "st.meter.done": "16 completed",
      "st.meter.wip": "6 in progress",
      "st.meter.plan": "3 planned",
      "st.c1.tag": "Working today",
      "st.c1.title": "Daily foundation built",
      "st.c1.l1": "Smithay Wayland compositor (DRM/KMS + XWayland), Snap Layouts and auto-tiling.",
      "st.c1.l2": "Global menu, Top Bar, Control Center and floating Dock with Stacks.",
      "st.c1.l3": "Branches v0.2.0-beta.1 with 4 views, F3 split screen, Quick Look, OCR and Rust terminal.",
      "st.c1.l4": "Reactive Canopy, Focus Modes, notifications, Clipboard, TrueSize 1:1 and bilingual Settings.",
      "st.c2.tag": "Stabilizing",
      "st.c2.title": "Real-world validation",
      "st.c2.l1": "Testing across varied hardware, GPUs and external multi-monitor setups.",
      "st.c2.l2": "Malus Link (LocalSend v2.1) and progressive migration to the native GPU engine.",
      "st.c2.l3": "Power & idle handling (ext-idle-notify, lid close, suspend) and scheduled Night Shift/VRR.",
      "st.c2.l4": "Native Polkit agent, camera/microphone indicators and GPU accessibility zoom.",
      "st.c3.tag": "Up next",
      "st.c3.title": "On the horizon",
      "st.c3.l1": "PipeWire ScreenCast via xdg-desktop-portal (screen sharing in OBS and browsers).",
      "st.c3.l2": "IME (text-input-v3/Fcitx5), emoji picker and pointer constraints for games.",
      "st.c3.l3": "Distro-packaged installation and guided rollback workflow.",
      "st.c3.l4": "Native Safari-style web browser integrated with Malus DE (M25).",
      "st.footnote": "Primarily validated on Fedora 45. Technical scope reflects the current repository state and may vary across GPUs, drivers or distributions.",
      "faq.eyebrow": "Frequently asked questions",
      "faq.title": "Before you try it.",
      "faq.q1": "Does it affect or modify my existing GNOME, KDE or Hyprland?",
      "faq.a1": "No. Malus DE runs its own fully isolated Wayland session: all configuration lives under <code>~/.config/malus-de/</code>, leaving your existing desktops untouched in your login manager.",
      "faq.q2": "Which GPUs, monitors and apps are supported?",
      "faq.a2": "Runs on DRM/KMS with native Wayland and XWayland support for classic apps (GTK, Qt, Electron and Flatpak). Includes independent fractional scaling, TrueSize 1:1 and hotplug multi-monitor memory.",
      "faq.q3": "Which distributions does the installer support?",
      "faq.a3": "Primary validation runs on Fedora 45, and <code>automate-install.sh</code> automatically detects Fedora/RHEL, Arch Linux, Debian, Ubuntu and derivatives to install dependencies and build in Release mode. NixOS support is experimental: you declare it in your system configuration instead of using this installer.",
      "faq.q4": "Is it safe to try on my main machine?",
      "faq.a4": "Yes, as an alternate session alongside your daily desktop. If the compositor ever becomes unresponsive, <code>Ctrl + Alt + BackSpace</code> exits cleanly back to login and <code>Ctrl + Alt + F1–F12</code> switches TTY.",
      "faq.q5": "How can I report bugs or contribute?",
      "faq.a5": "On unexpected crashes, <code>malus-de-crash-reporter</code> shows the diagnostic details and lets you save a text report to attach to a GitHub Issue. The entire monorepo is written in Rust under GPL-3.0, and testing on varied distros and GPUs is hugely welcome.",
      "com.eyebrow": "Community · Open source GPL-3.0",
      "com.title": "Help us build it.",
      "com.text": "Test Malus DE on your hardware, open a GitHub Issue if you hit any bugs or contribute directly to the Rust monorepo.",
      "com.issues": "Report an issue",
      "com.repo": "Explore code",
      "com.devlog": "Read Devlog",
      "sp.eyebrow": "Support the project",
      "sp.title": "Keep Malus DE independent.",
      "sp.text": "Free GPL-3.0 software with no corporate sponsors. Your support funds development time and test hardware — and the project will always remain 100% free.",
      "sp.cta": "Sponsor on GitHub",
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
  var pageLang = (root.getAttribute("lang") || "es").toLowerCase().indexOf("en") === 0 ? "en" : "es";
  var lang = pageLang;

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
    var langEl = document.getElementById("lang");
    if (langEl) {
      langEl.textContent = lang === "es" ? "EN" : "ES";
    }
  }

  var langToggle = document.getElementById("lang");
  if (langToggle) {
    langToggle.addEventListener("click", function (ev) {
      var href = langToggle.getAttribute("href");
      var nextLang = lang === "es" ? "en" : "es";
      store.set("malus-lang", nextLang);
      if (href && window.location.protocol !== "file:") {
        ev.preventDefault();
        window.location.assign(href + window.location.hash);
        return;
      }
      if (href) { ev.preventDefault(); }
      lang = nextLang;
      applyLang();
    });
  }

  document.getElementById("copy").addEventListener("click", function () {
    var btn = this;
    var status = document.getElementById("copyStatus");
    var text = document.getElementById("cmd").textContent.replace(/^\s*\$\s*/, "");
    var done = function () {
      btn.textContent = T[lang]["in.copied"];
      if (status) { status.textContent = T[lang]["in.copied"]; }
      setTimeout(function () {
        btn.textContent = T[lang]["in.copy"];
        if (status) { status.textContent = ""; }
      }, 1600);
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
        slide.setAttribute("aria-hidden", active ? "false" : "true");
        slide.setAttribute("tabindex", active ? "0" : "-1");
        slide.toggleAttribute("inert", !active);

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
        panel.toggleAttribute("inert", !active);
        panel.toggleAttribute("hidden", !active);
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

  // Estado actual de navegación para lectores de pantalla y navegación secundaria
  var navSectionIds = ["summary", "highlights", "branches", "features", "status", "faq"];
  var navSections = navSectionIds.map(function (id) {
    return document.getElementById(id);
  }).filter(Boolean);
  if ("IntersectionObserver" in window && navSections.length) {
    var navObserver = new IntersectionObserver(function (entries) {
      var visible = entries.filter(function (entry) { return entry.isIntersecting; });
      if (!visible.length) { return; }
      visible.sort(function (a, b) { return b.intersectionRatio - a.intersectionRatio; });
      var activeId = visible[0].target.id;
      document.querySelectorAll(".ln-links a, .mobile-nav a").forEach(function (link) {
        var href = link.getAttribute("href") || "";
        if (href === "#" + activeId) {
          link.setAttribute("aria-current", "location");
        } else {
          link.removeAttribute("aria-current");
        }
      });
    }, { rootMargin: "-20% 0px -65% 0px", threshold: [0, 0.15, 0.4] });
    navSections.forEach(function (section) { navObserver.observe(section); });
  }

  // Menú móvil
  var menuToggle = document.getElementById("menuToggle");
  var mobileNav = document.getElementById("mobileNav");
  function setMobileMenu(open) {
    if (!menuToggle || !mobileNav) { return; }
    menuToggle.setAttribute("aria-expanded", open ? "true" : "false");
    mobileNav.hidden = !open;
    if (open) {
      var firstLink = mobileNav.querySelector("a");
      if (firstLink) { firstLink.focus(); }
    }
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
  var lightboxOpener = null;
  function openLightbox(img, slide) {
    if (!lightbox || !lightboxImg) { return; }
    lightboxOpener = document.activeElement;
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
    if (lightboxOpener && typeof lightboxOpener.focus === "function") {
      lightboxOpener.focus();
    }
    lightboxOpener = null;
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
      if (lightbox && !lightbox.hidden) {
        closeLightbox();
      } else if (mobileNav && !mobileNav.hidden) {
        setMobileMenu(false);
        if (menuToggle) { menuToggle.focus(); }
      }
    }
    if (e.key === "Tab" && lightbox && !lightbox.hidden) {
      var focusable = Array.prototype.slice.call(lightbox.querySelectorAll("button, [href], [tabindex]:not([tabindex='-1'])"));
      if (!focusable.length) { return; }
      var first = focusable[0];
      var last = focusable[focusable.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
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

  function initGpuSlideshow() {
    var card = document.querySelector("[data-gpu-slideshow]");
    if (!card) { return; }
    var slides = Array.prototype.slice.call(card.querySelectorAll("[data-gpu-slide]"));
    var tabs = Array.prototype.slice.call(card.querySelectorAll("[data-gpu-tab]"));
    var pill = card.querySelector("[data-gpu-next]");
    var labelEl = card.querySelector("[data-gpu-label]");
    if (!slides.length) { return; }

    var activeIndex = 0;
    var hovered = false;
    var focused = false;
    var timer = null;
    var DURATION = 4600;

    function isEngaged() {
      return hovered || focused;
    }

    function stopTimer() {
      if (timer) {
        clearTimeout(timer);
        timer = null;
      }
    }

    function restartProgress() {
      if (!pill) { return; }
      pill.classList.remove("is-active");
      void pill.offsetWidth;
      if (isEngaged() && !reduce) {
        pill.classList.add("is-active");
      }
    }

    function scheduleNext() {
      stopTimer();
      if (reduce || !isEngaged()) { return; }
      timer = setTimeout(function () {
        setSlide((activeIndex + 1) % slides.length, true);
      }, DURATION);
    }

    function syncPlayback() {
      var playing = isEngaged() && !reduce;
      card.classList.toggle("is-engaged", playing);
      slides.forEach(function (slide, i) {
        var active = i === activeIndex;
        var motion = slide.querySelector(".bw-gpu-motion");
        if (active && playing && motion) {
          var src = motion.getAttribute("data-animated-src");
          if (motion.getAttribute("src") !== src) {
            slide.classList.remove("is-playing");
            motion.addEventListener("load", function () {
              if (i === activeIndex && isEngaged()) {
                slide.classList.add("is-playing");
              }
            }, { once: true });
            motion.setAttribute("src", src);
          } else {
            slide.classList.add("is-playing");
          }
        } else {
          if (motion && motion.hasAttribute("src")) {
            motion.removeAttribute("src");
          }
          slide.classList.remove("is-playing");
        }
      });
    }

    function setSlide(index, forceRestartAnim) {
      activeIndex = ((index % slides.length) + slides.length) % slides.length;
      slides.forEach(function (slide, i) {
        var active = i === activeIndex;
        slide.classList.toggle("is-active", active);
        slide.setAttribute("aria-current", active ? "true" : "false");
        slide.setAttribute("aria-hidden", active ? "false" : "true");
        slide.toggleAttribute("inert", !active);
      });
      tabs.forEach(function (tab, i) {
        var active = i === activeIndex;
        tab.classList.toggle("is-active", active);
        tab.setAttribute("aria-pressed", active ? "true" : "false");
      });
      if (labelEl) {
        var key = slides[activeIndex].getAttribute("data-label-key");
        if (key) {
          labelEl.setAttribute("data-i18n", key);
          if (T[lang] && T[lang][key] !== undefined) {
            labelEl.textContent = T[lang][key];
          }
        }
      }
      if (forceRestartAnim) {
        restartProgress();
      }
      syncPlayback();
      scheduleNext();
    }

    function refreshEngagement() {
      syncPlayback();
      if (isEngaged()) {
        restartProgress();
        scheduleNext();
      } else {
        stopTimer();
        if (pill) { pill.classList.remove("is-active"); }
      }
    }

    if (pill) {
      pill.addEventListener("click", function () {
        setSlide(activeIndex + 1, true);
      });
    }

    tabs.forEach(function (tab, i) {
      tab.addEventListener("click", function () {
        setSlide(i, true);
      });
      tab.addEventListener("keydown", function (event) {
        if (event.key === "ArrowRight") {
          event.preventDefault();
          var nextIdx = (activeIndex + 1) % slides.length;
          setSlide(nextIdx, true);
          tabs[nextIdx].focus();
        } else if (event.key === "ArrowLeft") {
          event.preventDefault();
          var prevIdx = (activeIndex - 1 + slides.length) % slides.length;
          setSlide(prevIdx, true);
          tabs[prevIdx].focus();
        }
      });
    });

    card.addEventListener("pointerenter", function () {
      hovered = true;
      refreshEngagement();
    });
    card.addEventListener("pointerleave", function () {
      hovered = false;
      refreshEngagement();
    });
    card.addEventListener("focusin", function () {
      focused = true;
      refreshEngagement();
    });
    card.addEventListener("focusout", function (event) {
      if (card.contains(event.relatedTarget)) { return; }
      focused = false;
      refreshEngagement();
    });

    setSlide(0, false);
  }

  function initFaqAccordion() {
    var list = document.querySelector("[data-faq-accordion]");
    if (!list) { return; }
    var items = Array.prototype.slice.call(list.querySelectorAll(".faq-item"));
    if (!items.length) { return; }

    var anims = new WeakMap();

    function cancelAnim(item) {
      var prev = anims.get(item);
      if (prev) {
        prev.cancel();
        anims.delete(item);
      }
    }

    function closeItem(item) {
      if (!item.open) { return; }
      var body = item.querySelector(".faq-body");
      cancelAnim(item);
      if (reduce || !body || !body.animate) {
        item.classList.remove("is-closing");
        item.open = false;
        return;
      }
      var startHeight = body.getBoundingClientRect().height;
      item.classList.add("is-closing");
      var anim = body.animate([
        { height: startHeight + "px", opacity: 1 },
        { height: "0px", opacity: 0 }
      ], {
        duration: 280,
        easing: "cubic-bezier(0.22, 1, 0.36, 1)"
      });
      anims.set(item, anim);
      anim.onfinish = function () {
        item.open = false;
        item.classList.remove("is-closing");
        anims.delete(item);
      };
      anim.oncancel = function () {
        item.classList.remove("is-closing");
      };
    }

    function openItem(item) {
      var body = item.querySelector(".faq-body");
      cancelAnim(item);
      item.classList.remove("is-closing");

      items.forEach(function (other) {
        if (other !== item && other.open) {
          closeItem(other);
        }
      });

      item.open = true;
      if (reduce || !body || !body.animate) { return; }

      var targetHeight = body.scrollHeight;
      var anim = body.animate([
        { height: "0px", opacity: 0 },
        { height: targetHeight + "px", opacity: 1 }
      ], {
        duration: 340,
        easing: "cubic-bezier(0.22, 1, 0.36, 1)"
      });
      anims.set(item, anim);
      anim.onfinish = function () {
        anims.delete(item);
      };
    }

    items.forEach(function (item) {
      var summary = item.querySelector("summary");
      if (!summary) { return; }
      summary.addEventListener("click", function (event) {
        event.preventDefault();
        if (item.open && !item.classList.contains("is-closing")) {
          closeItem(item);
        } else {
          openItem(item);
        }
      });
    });
  }

  if (lang !== pageLang) {
    applyLang();
  }
  initHeroDesktop();
  initCarousels();
  initBranchesShowcase();
  initGpuSlideshow();
  initFaqAccordion();
  onScroll();
})();
