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
      "alt.expose": "Mission Control: las ventanas abiertas se separan en un mosaico",
      "alt.stage": "Organizador visual: una ventana al centro y las demás en una franja lateral",
      "alt.snap": "Snap Layouts: tres ventanas se acomodan con las plantillas del botón verde",
      "alt.tiling": "Auto-tiling: las ventanas se reparten la pantalla al abrir y cerrar otras",
      "alt.switcher": "Selector de apps: las ventanas abiertas en tarjetas en cascada",
      "alt.show-desktop": "Mostrar escritorio: las ventanas se apartan hacia los bordes",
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
      "hd.app.store": "Tienda",
      "hd.app.passwords": "Contraseñas",
      "hd.app.clipboard": "Portapapeles",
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
      "hl.carousel.go.expose": "Ir a Mission Control",
      "hl.carousel.go.stage": "Ir al Organizador visual",
      "hl.carousel.go.snap": "Ir a Snap Layouts",
      "hl.carousel.go.tiling": "Ir al auto-tiling",
      "hl.carousel.go.switcher": "Ir al selector de apps",
      "hl.carousel.go.show-desktop": "Ir a Mostrar escritorio",
      "hl.genie.eyebrow": "Efecto Genie", "hl.genie.title": "Minimiza con magia.",
      "hl.genie.text": "Las ventanas se deforman con física no lineal hacia el Dock, igual que siempre debió ser.",
      "hl.bh.eyebrow": "Black Hole", "hl.bh.title": "Cerrar nunca fue tan dramático.",
      "hl.bh.text": "Al cerrar una ventana, esta se contrae hasta desaparecer en un agujero negro.",
      "hl.dark.eyebrow": "Modo oscuro", "hl.dark.title": "Del día a la noche, sin parpadeos.",
      "hl.canopy.eyebrow": "Canopy", "hl.canopy.title": "Encuéntralo todo. Al instante.",
      "hl.canopy.text": "Apps, archivos, carpetas, calculadora y portapapeles en un solo buscador universal.",
      "hl.expose.eyebrow": "Mission Control", "hl.expose.title": "Todo a la vista.",
      "hl.expose.text": "Las ventanas se separan en un mosaico, con tus espacios arriba. Elige una y todas vuelven a su sitio.",
      "hl.stage.eyebrow": "Organizador visual", "hl.stage.title": "Una app a la vez.",
      "hl.stage.text": "El resto de tus ventanas espera en una franja lateral. Un clic y se intercambian.",
      "hl.snap.eyebrow": "Snap Layouts", "hl.snap.title": "Cada ventana, en su lugar.",
      "hl.snap.text": "Detente sobre el botón verde, elige una plantilla y la ventana se acomoda sola.",
      "hl.tiling.eyebrow": "Auto-tiling", "hl.tiling.title": "Ordena por ti.",
      "hl.tiling.text": "Pulsa Super + Y y tus ventanas se reparten la pantalla. Abre o cierra una y las demás se reacomodan solas.",
      "hl.switcher.eyebrow": "Selector de apps", "hl.switcher.title": "Cambia de app como quien pasa cartas.",
      "hl.switcher.text": "Alt + Tab despliega en cascada todas tus ventanas abiertas, en vivo.",
      "hl.show-desktop.eyebrow": "Mostrar escritorio", "hl.show-desktop.title": "El escritorio, a un gesto.",
      "hl.show-desktop.text": "Las ventanas se apartan hacia los bordes y dejan asomar una tira. Nada se minimiza.",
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
      "why.store.sub": "Flathub y los paquetes de tu distribución",
      "why.store.get": "Obtener",
      "why.store.open": "Abrir",
      "why.passwords.sub": "Códigos y avisos de seguridad",
      "why.gpl.sub": "Código libre",
      "why.clip.title": "Portapapeles",
      "why.accent.title": "Acento libre y tintado",
      "why.squircle.title": "Squircles",
      "why.squircle.sub": "Redondeado squircle real en todos los componentes",
      "why.canopy.title": "Búsqueda Canopy",
      "why.canopy.prompt": "Apps, archivos, 24 × 8…<i class=\"bw-caret\"></i>",
      "why.branches.sub": "Dos carpetas a la vez",
      "why.branches.from": "Descargas",
      "why.branches.to": "Imágenes",
      "why.notifs.title": "Notificaciones y Dock",
      "why.term.p1": "Colorea lo que escribes",
      "why.term.p2": "Completa con tu historial",
      "why.term.p3": "Avisa cuando termina",
      "why.term.done": "Comando finalizado",
      "why.capture.title": "Captura y OCR",
      "why.capture.sub": "MP4 · Texto en vivo",
      "why.session.pill": "Sesión aislada<br>Reabre tus ventanas",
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
      "st.meter.title": "Avance técnico por hitos (M1 – M36)",
      "st.meter.done": "18 completados",
      "st.meter.wip": "12 en progreso",
      "st.meter.plan": "5 planificados",
      "st.c1.tag": "Operativo hoy",
      "st.c1.title": "Base diaria construida",
      "st.c1.l1": "Compositor Wayland Smithay (DRM/KMS + XWayland), Snap Layouts y auto-tiling.",
      "st.c1.l2": "Menú global, Barra superior, Centro de Control y Dock flotante con Pilas.",
      "st.c1.l3": "Branches v0.2.0-beta.1 con 4 vistas, F3 dividido, Quick Look, OCR y terminal Rust.",
      "st.c1.l4": "Canopy reactivo, Modos de Enfoque, notificaciones, Portapapeles, TrueSize 1:1 y Ajustes bilingües.",
      "st.c1.l5": "La pantalla se atenúa, se apaga y se bloquea sola, y la barra avisa si una app usa la cámara o el micrófono.",
      "st.c2.tag": "En estabilización",
      "st.c2.title": "Pulido y validación real",
      "st.c2.l1": "Pruebas en hardware variado, distintas GPUs y configuraciones multi-monitor.",
      "st.c2.l2": "Malus Link (LocalSend v2.1), Graft y teléfono Android, a falta de pruebas con equipos reales.",
      "st.c2.l3": "Cierre de la tapa, suspensión automática y Night Shift.",
      "st.c2.l4": "Zoom de accesibilidad y reducir movimiento en todo el sistema.",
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
      "alt.expose": "Mission Control: open windows spread out side by side",
      "alt.stage": "Stage Manager: one window in the center and the others in a side strip",
      "alt.snap": "Snap Layouts: three windows arranged with the green button layouts",
      "alt.tiling": "Auto-tiling: windows share the screen as others open and close",
      "alt.switcher": "App switcher: open windows as cascading cards",
      "alt.show-desktop": "Show Desktop: windows slide to the screen edges",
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
      "hd.app.store": "Store",
      "hd.app.passwords": "Passwords",
      "hd.app.clipboard": "Clipboard",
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
      "hl.carousel.go.expose": "Go to Mission Control",
      "hl.carousel.go.stage": "Go to Stage Manager",
      "hl.carousel.go.snap": "Go to Snap Layouts",
      "hl.carousel.go.tiling": "Go to auto-tiling",
      "hl.carousel.go.switcher": "Go to the app switcher",
      "hl.carousel.go.show-desktop": "Go to Show Desktop",
      "hl.genie.eyebrow": "Genie effect", "hl.genie.title": "Minimize with magic.",
      "hl.genie.text": "Windows warp toward the Dock with non-linear physics, just the way it was always meant to be.",
      "hl.bh.eyebrow": "Black Hole", "hl.bh.title": "Closing was never this dramatic.",
      "hl.bh.text": "When you close a window, it collapses until it disappears into a black hole.",
      "hl.dark.eyebrow": "Dark Mode", "hl.dark.title": "Day to night, without a flicker.",
      "hl.canopy.eyebrow": "Canopy", "hl.canopy.title": "Find anything. Instantly.",
      "hl.canopy.text": "Apps, files, folders, calculator and clipboard in a single universal search.",
      "hl.expose.eyebrow": "Mission Control", "hl.expose.title": "Everything in sight.",
      "hl.expose.text": "Your windows spread out side by side, with your spaces on top. Pick one and they all settle back.",
      "hl.stage.eyebrow": "Stage Manager", "hl.stage.title": "One app at a time.",
      "hl.stage.text": "Your other windows wait in a strip on the side. One click and they trade places.",
      "hl.snap.eyebrow": "Snap Layouts", "hl.snap.title": "A place for every window.",
      "hl.snap.text": "Rest on the green button, pick a layout and the window moves right into it.",
      "hl.tiling.eyebrow": "Auto-tiling", "hl.tiling.title": "It tidies up for you.",
      "hl.tiling.text": "Press Super + Y and your windows share the screen. Open or close one and the rest rearrange themselves.",
      "hl.switcher.eyebrow": "App switcher", "hl.switcher.title": "Flip through apps like cards.",
      "hl.switcher.text": "Alt + Tab fans out every open window in a live cascade.",
      "hl.show-desktop.eyebrow": "Show Desktop", "hl.show-desktop.title": "The desktop, one gesture away.",
      "hl.show-desktop.text": "Windows slide to the edges and leave a sliver in view. Nothing gets minimized.",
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
      "why.store.sub": "Flathub and your distribution’s packages",
      "why.store.get": "Get",
      "why.store.open": "Open",
      "why.passwords.sub": "Codes and security alerts",
      "why.gpl.sub": "Open Source",
      "why.clip.title": "Clipboard",
      "why.accent.title": "Custom accent & tint",
      "why.squircle.title": "Squircles",
      "why.squircle.sub": "True squircle rounding on every component",
      "why.canopy.title": "Canopy Search",
      "why.canopy.prompt": "Apps, files, 24 × 8…<i class=\"bw-caret\"></i>",
      "why.branches.sub": "Two folders at once",
      "why.branches.from": "Downloads",
      "why.branches.to": "Pictures",
      "why.notifs.title": "Notifications & Dock",
      "why.term.p1": "Colors as you type",
      "why.term.p2": "Completes from history",
      "why.term.p3": "Tells you when it’s done",
      "why.term.done": "Command finished",
      "why.capture.title": "Capture & OCR",
      "why.capture.sub": "MP4 · Live Text",
      "why.session.pill": "Isolated session<br>Reopen your windows",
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
      "st.meter.title": "Technical progress across milestones (M1 – M36)",
      "st.meter.done": "18 completed",
      "st.meter.wip": "12 in progress",
      "st.meter.plan": "5 planned",
      "st.c1.tag": "Working today",
      "st.c1.title": "Daily foundation built",
      "st.c1.l1": "Smithay Wayland compositor (DRM/KMS + XWayland), Snap Layouts and auto-tiling.",
      "st.c1.l2": "Global menu, Top Bar, Control Center and floating Dock with Stacks.",
      "st.c1.l3": "Branches v0.2.0-beta.1 with 4 views, F3 split screen, Quick Look, OCR and Rust terminal.",
      "st.c1.l4": "Reactive Canopy, Focus Modes, notifications, Clipboard, TrueSize 1:1 and bilingual Settings.",
      "st.c1.l5": "The screen dims, turns off and locks by itself, and the menu bar shows when an app uses the camera or microphone.",
      "st.c2.tag": "Stabilizing",
      "st.c2.title": "Real-world validation",
      "st.c2.l1": "Testing across varied hardware, GPUs and external multi-monitor setups.",
      "st.c2.l2": "Malus Link (LocalSend v2.1), Graft and Android phone, pending tests on real devices.",
      "st.c2.l3": "Lid close, automatic suspend and Night Shift.",
      "st.c2.l4": "Accessibility zoom and reduced motion across the whole system.",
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

  // --- Canopy: textos, contenido de muestra y guion --------------------------------------------
  // Los textos son los de crates/common/locales/*/compositor.toml
  var CANOPY_TEXT = {
    es: {
      modes: ["Aplicaciones", "Archivos", "Acciones", "Portapapeles"],
      placeholders: ["Buscar aplicaciones", "Buscar archivos", "Buscar acciones", "Buscar en portapapeles"],
      search: "Búsqueda de Canopy", empty: "No se encontraron resultados.",
      searchChips: ["Todo", "Apps", "Archivos", "Acciones"],
      chips: [
        ["Todo", "Productividad", "Desarrollo", "Multimedia", "Sistema"],
        ["Todo", "PDF", "Imágenes", "Documentos", "Código"],
        ["Todo", "Sistema", "Nota rápida", "Escritorio"],
        ["Todo", "Texto", "Enlaces"]
      ],
      calc: "Resultado de cálculo para ", copy: "Copiar", app: "App", action: "Acción",
      clipboard: "Portapapeles", clipboardHint: "Copiado al portapapeles — Pulsa Intro para copiar",
      note: ["Crear nota", "Contenido", "en", "Notes"], typed: "Comprar pan",
      apps: [
        ["Branches", "Explorador de archivos", 4], ["Terminal", "Línea de comandos", 2], ["Tienda", "Instala apps", 4],
        ["Ajustes", "Configura el sistema", 4], ["Notas", "Apuntes rápidos", 1], ["Calendario", "Agenda y eventos", 1],
        ["Correo", "Mensajes", 1], ["Calculadora", "Operaciones", 1], ["Editor", "Editor de código", 2],
        ["Git", "Control de versiones", 2], ["Música", "Tu biblioteca", 3], ["Fotos", "Tus recuerdos", 3],
        ["Videos", "Reproductor", 3], ["Navegador", "Internet", 0], ["Mapas", "Rutas y lugares", 0]
      ],
      files: [
        ["Presupuesto.pdf", "~/Documentos/"], ["Playa.jpg", "~/Imágenes/"], ["Proyectos", "~/"], ["terminal.rs", "~/Proyectos/"],
        ["Reunión.md", "~/Documentos/"], ["Montaña.png", "~/Imágenes/"], ["Portada.webp", "~/Imágenes/"]
      ],
      actions: [
        ["Crear nota", "Crear una nota rápida con contenido en ~/Notes", 2], ["Ejecutar comando", "Ejecutar un comando de shell directamente desde Canopy", 3],
        ["Ajustes del Sistema", "Abrir Ajustes del Sistema de Malus DE", 1], ["Capturar pantalla", "Tomar una captura de la pantalla actual", 3],
        ["Alternar modo oscuro / claro", "Cambiar la apariencia del escritorio", 3], ["Bloquear pantalla", "Bloquear la sesión actual inmediatamente", 1],
        ["Cerrar sesión", "Cerrar la sesión actual de Malus DE", 1], ["Reiniciar", "Reiniciar el equipo", 1], ["Apagar", "Apagar el equipo", 1]
      ],
      clips: ["Reunión el jueves a las 10:30", "https://wayland.freedesktop.org", "cargo build --release"]
    },
    en: {
      modes: ["Applications", "Files", "Actions", "Clipboard"],
      placeholders: ["Search Applications", "Search Files", "Search Actions", "Search Clipboard"],
      search: "Canopy Search", empty: "No results found.",
      searchChips: ["All", "Apps", "Files", "Actions"],
      chips: [
        ["All", "Productivity", "Development", "Media", "System"],
        ["All", "PDF", "Images", "Documents", "Code"],
        ["All", "System", "Quick Note", "Desktop"],
        ["All", "Text", "Links"]
      ],
      calc: "Calculation result for ", copy: "Copy", app: "App", action: "Action",
      clipboard: "Clipboard", clipboardHint: "Copied to Clipboard — Press Return to copy",
      note: ["Create note", "Contents", "in", "Notes"], typed: "Buy some bread",
      apps: [
        ["Branches", "File manager", 4], ["Terminal", "Command line", 2], ["Store", "Install apps", 4],
        ["Settings", "Set up your system", 4], ["Notes", "Quick notes", 1], ["Calendar", "Events and schedule", 1],
        ["Mail", "Messages", 1], ["Calculator", "Do the math", 1], ["Editor", "Code editor", 2],
        ["Git", "Version control", 2], ["Music", "Your library", 3], ["Photos", "Your memories", 3],
        ["Videos", "Player", 3], ["Browser", "Internet", 0], ["Maps", "Routes and places", 0]
      ],
      files: [
        ["Budget.pdf", "~/Documents/"], ["Beach.jpg", "~/Pictures/"], ["Projects", "~/"], ["terminal.rs", "~/Projects/"],
        ["Meeting.md", "~/Documents/"], ["Mountain.png", "~/Pictures/"], ["Cover.webp", "~/Pictures/"]
      ],
      actions: [
        ["Create Note", "Create a quick note with title and content in ~/Notes", 2], ["Run Command", "Execute a shell command directly from Canopy", 3],
        ["System Settings", "Open Malus DE System Settings", 1], ["Take Screenshot", "Capture screenshot of the current screen", 3],
        ["Toggle Dark / Light Mode", "Switch desktop appearance between Dark and Light", 3], ["Lock Screen", "Lock the current session immediately", 1],
        ["Log Out", "Close current Malus DE session", 1], ["Restart", "Reboot the computer", 1], ["Shut Down", "Power off the computer", 1]
      ],
      clips: ["Meeting on Thursday at 10:30", "https://wayland.freedesktop.org", "cargo build --release"]
    }
  };
  var CANOPY_APP_COLORS = ["#3b8cf0", "#2b2f38", "#35c26b", "#7b8494", "#f5b82e", "#e5484d", "#4aa8ff", "#ff8a3d", "#6c5ce7", "#d9534f", "#e84393", "#22b8a7", "#8e5cf0", "#2f7de1", "#57b65f"];

  // Canopy sobre la maqueta. `kit` trae las herramientas de dibujo de initWindowDemo.
  // Medidas y colores: crates/compositor/src/canopy_visual.rs; muelles: canopy_motion.rs.
  function createCanopyDemo(ctx, kit) {
    var X = 74, Y = 42, ZOOM = 1.25; // sitio y tamaño dentro de la escena
    var WIDTH = 650, CAPSULE_W = 426, CAPSULE_H = 54, BUTTON = 48, BUTTON_GAP = 8;
    var OPEN = 0.5, REST = 1.5, SPLIT = 1.6, CLOSE = 22.6, END = 23.1, NOTE_TYPING = 13.2;
    var CARD = [0.285, 0.834], APPEAR = [0.268, 0.6], BAR = [0.382, 0.62];
    var MOVE = [[0.35, 0.58], [0.453, 0.61], [0.549, 0.656], [0.599, 0.697]];
    var GROW = [[0.42, 0.595], [0.525, 0.68], [0.648, 0.687], [0.7, 0.74]];
    var INK = "26, 28, 34", MUTED = "72, 76, 88", BLUE = "61, 135, 247";
    var font = getComputedStyle(ctx.canvas).fontFamily;
    var clamp01 = kit.clamp01, mix = kit.mix;

    // Guion: cada paso cambia parte del estado. `mode` -1 es la búsqueda general.
    var steps = [
      { at: OPEN, mode: -1, filter: 0, selected: 0, query: "", split: false, hover: -1, note: null },
      { at: SPLIT, split: true },
      { at: 2.5, hover: 0 }, { at: 2.95, hover: 1 }, { at: 3.4, hover: 2 }, { at: 3.85, hover: 3 },
      { at: 4.4, mode: 0, hover: -1, split: false },
      { at: 5.9, filter: 2 },
      { at: 7.1, mode: 1, filter: 0 },
      { at: 8.6, filter: 2 },
      { at: 9.8, mode: 2, filter: 0 },
      { at: 11, filter: 1 }, { at: 12.3, filter: 0 },
      { at: 12.8, note: { field: 0 } }, // el texto se va tecleando en drawBar
      { at: 14.4, note: { full: true, field: 1 } },
      { at: 15.3, mode: 3, note: null },
      { at: 16.7, filter: 2 },
      { at: 17.8, mode: -1, filter: 0 }
    ];
    [["24*8", 18.2], ["term", 20.3]].forEach(function (typed) {
      typed[0].split("").forEach(function (key, i) { steps.push({ at: typed[1] + i * 0.15, query: typed[0].slice(0, i + 1) }); });
    });

    // Estados acumulados, uno por paso
    var states = [], current = {};
    steps.forEach(function (step) {
      var next = {}, key;
      for (key in current) { next[key] = current[key]; }
      for (key in step) { next[key] = step[key]; }
      if (step.mode !== undefined) { next.selected = 0; }
      states.push(current = next);
    });
    function stateAt(time) {
      var found = states[0];
      states.forEach(function (state) { if (state.at <= time) { found = state; } });
      return found;
    }
    function isExpanded(state) { return state.mode >= 0 || state.query !== ""; }

    // --- Resultados, con los mismos filtros que Canopy
    function extension(name) { return name.indexOf(".") > 0 ? name.split(".").pop() : ""; }
    var FILE_FILTERS = [null, /^pdf$/, /^(png|jpg|webp)$/, /^(pdf|md)$/, /^rs$/];
    function fileRow(file) {
      var ext = extension(file[0]);
      var color = ext === "pdf" ? "230, 66, 61" : /^(png|jpg|webp)$/.test(ext) ? "148, 87, 235" : ext === "rs" ? "51, 173, 117" : "66, 143, 245";
      return { title: file[0], subtitle: file[1] + file[0], badge: ext.toUpperCase(), icon: 1, color: color };
    }
    function calculate(query) {
      var parts = /^(\d+)\*(\d+)$/.exec(query);
      return parts ? String(parts[1] * parts[2]) : null;
    }
    function matches(value, query) { return value.toLowerCase().indexOf(query) >= 0; }
    function appsFor(state, text) {
      return text.apps.map(function (app, i) { return { name: app[0], group: app[2], color: CANOPY_APP_COLORS[i] }; })
        .filter(function (app) { return !state.filter || app.group === state.filter; });
    }
    function rowsFor(state, text) {
      if (state.mode === 1) {
        return text.files.filter(function (file) {
          return !state.filter || FILE_FILTERS[state.filter].test(extension(file[0]));
        }).map(fileRow);
      }
      if (state.mode === 2) {
        return text.actions.filter(function (action) { return !state.filter || action[2] === state.filter; }).map(function (action) {
          return { title: action[0], subtitle: action[1], badge: text.chips[2][action[2]], icon: 2, color: "224, 82, 138" };
        });
      }
      if (state.mode === 3) {
        return text.clips.filter(function (clip) { return state.filter !== 2 || /^https?:/.test(clip); }).map(function (clip) {
          return { title: clip, subtitle: text.clipboardHint, badge: text.clipboard, icon: 3, color: "89, 158, 217" };
        });
      }
      var rows = [], result = calculate(state.query);
      if (result) {
        rows.push({ title: "= " + result, subtitle: text.calc + state.query, badge: text.copy, icon: "=", color: "242, 148, 41" });
      }
      text.apps.forEach(function (app, i) {
        if (matches(app[0] + "\n" + app[1], state.query)) {
          rows.push({ title: app[0], subtitle: app[1], badge: text.app, app: CANOPY_APP_COLORS[i] });
        }
      });
      text.actions.forEach(function (action) {
        // «terminal» es una de las palabras clave de la acción de ejecutar un comando
        if (matches(action[0] + "\n" + action[1] + (action === text.actions[1] ? "\nterminal" : ""), state.query)) {
          rows.push({ title: action[0], subtitle: action[1], badge: text.action, icon: 2, color: "224, 82, 138" });
        }
      });
      text.files.forEach(function (file) { if (matches(file[0], state.query)) { rows.push(fileRow(file)); } });
      return rows;
    }
    function cardHeight(state, text) {
      if (!isExpanded(state)) { return CAPSULE_H; }
      if (state.mode === 0) {
        return Math.min(430, Math.max(220, 134 + Math.min(3, Math.max(1, Math.ceil(appsFor(state, text).length / 5))) * 98));
      }
      var count = rowsFor(state, text).length;
      return count ? Math.min(456, Math.max(180, 128 + Math.min(count, 6) * 56)) : 180;
    }

    // --- Muelles (`Spring`): cada cambio de destino conserva la velocidad que llevaba
    function springState(part, time) {
      var t = Math.max(0, time - part.at), w = Math.PI * 2 / part.tuning[0], z = part.tuning[1];
      var decay = z * w, wd = w * Math.sqrt(1 - z * z), a = part.from - part.to, b = (part.velocity + decay * a) / wd;
      var sin = Math.sin(wd * t), cos = Math.cos(wd * t), e = Math.exp(-decay * t);
      return [part.to + e * (a * cos + b * sin), e * ((b * wd - decay * a) * cos - (a * wd + decay * b) * sin)];
    }
    function spring(start, changes) {
      var parts = [{ at: 0, from: start, to: start, velocity: 0, tuning: CARD }];
      changes.forEach(function (change) {
        var last = parts[parts.length - 1];
        if (Math.abs(last.to - change.to) < 1e-4) { return; }
        var now = springState(last, change.at);
        parts.push({ at: change.at, from: now[0], to: change.to, velocity: now[1], tuning: change.tuning });
      });
      return function (time) {
        var part = parts[0];
        parts.forEach(function (candidate) { if (candidate.at <= time) { part = candidate; } });
        return springState(part, time)[0];
      };
    }
    // Rampa entre 0 y 1 con cada cambio, para lo que no lleva muelle
    function ramp(changes) {
      return function (time) {
        var value = 0;
        changes.forEach(function (change) {
          if (change.at <= time) { value = mix(value, change.to, kit.smoothstep((time - change.at) / change.duration)); }
        });
        return value;
      };
    }
    function splitChanges(tuning) {
      return states.map(function (state) { return { at: state.at, to: state.split ? 1 : 0, tuning: state.split ? tuning : CARD }; });
    }
    function flips(test, delayIn, durationIn, durationOut) {
      var previous = false, out = [];
      states.forEach(function (state) {
        var on = test(state);
        if (on !== previous) { out.push({ at: state.at + (on ? delayIn : 0), to: on ? 1 : 0, duration: on ? durationIn : durationOut }); }
        previous = on;
      });
      return out;
    }
    var stretch = spring(0.115, [{ at: OPEN, to: 0, tuning: APPEAR }]);
    var bar = spring(0, splitChanges(BAR));
    var moves = MOVE.map(function (tuning) { return spring(0, splitChanges(tuning)); });
    var grows = GROW.map(function (tuning) { return spring(0, splitChanges(tuning)); });
    var icons = ramp(flips(function (state) { return state.split; }, 0.2, 0.26, 0.07));
    var expand = ramp(flips(isExpanded, 0, 0.26, 0.26));
    var heights = {};
    function heightAt(time, language, text) {
      if (!heights[language]) {
        var previous = CAPSULE_H;
        heights[language] = spring(CAPSULE_H, states.map(function (state) {
          var to = cardHeight(state, text), delay = previous === CAPSULE_H ? 0.03 : 0;
          previous = to;
          return { at: state.at + delay, to: to, tuning: CARD };
        }));
      }
      return heights[language](time);
    }

    // --- Dibujo
    function write(value, x, y, size, color, weight, align) {
      ctx.font = (weight || 400) + " " + size + "px " + font;
      ctx.textAlign = align || "left";
      ctx.fillStyle = color;
      ctx.fillText(value, x, y);
      return ctx.measureText(value).width;
    }
    function ink(alpha) { return "rgba(" + INK + ", " + alpha.toFixed(3) + ")"; }
    function muted(alpha) { return "rgba(" + MUTED + ", " + alpha.toFixed(3) + ")"; }
    function blue(alpha) { return "rgba(" + BLUE + ", " + alpha.toFixed(3) + ")"; }

    function drawLens(x, y) {
      ctx.strokeStyle = muted(0.92);
      ctx.lineWidth = 2;
      ctx.lineCap = "round";
      ctx.beginPath();
      ctx.arc(x - 1.5, y - 1.5, 6.5, 0, Math.PI * 2);
      ctx.moveTo(x + 3.4, y + 3.4);
      ctx.lineTo(x + 8, y + 8);
      ctx.stroke();
    }
    function drawModeIcon(index, x, y, color) {
      ctx.strokeStyle = ctx.fillStyle = color;
      ctx.lineWidth = 1.7;
      ctx.lineCap = ctx.lineJoin = "round";
      if (index === 0) {
        [[-4.8, -4.8], [4.8, -4.8], [-4.8, 4.8], [4.8, 4.8]].forEach(function (d) {
          kit.squircle(ctx, x + d[0] - 3.3, y + d[1] - 3.3, 6.6, 6.6, 2);
          ctx.stroke();
        });
      } else if (index === 1) {
        kit.squircle(ctx, x - 8.5, y - 5.5, 17, 12, 2.5);
        ctx.stroke();
        ctx.beginPath();
        ctx.moveTo(x - 8, y - 3);
        ctx.lineTo(x - 2, y - 3);
        ctx.lineTo(x, y - 5.5);
        ctx.stroke();
      } else if (index === 2) {
        kit.trace(ctx, [[1.5, -8], [-5.5, 1], [0.5, 1], [-1.5, 8], [5.5, -1], [-0.5, -1]].map(function (d) { return [x + d[0], y + d[1]]; }));
        ctx.stroke();
      } else {
        kit.squircle(ctx, x - 6.5, y - 6.5, 13, 14.5, 2.4);
        ctx.stroke();
        kit.fillSquircle(ctx, x - 3.5, y - 8.2, 7, 3.2, 1.2, color);
      }
    }
    function drawPill(x, y, w, h, label, alpha) {
      kit.fillSquircle(ctx, x, y, w, h, h * 0.38, muted(0.14 * alpha));
      write(label, x + w / 2, y + h / 2 + 4.2, 11.5, muted(0.92 * alpha), 700, "center");
    }
    function drawApp(x, y, size, name, color) {
      kit.fillSquircle(ctx, x - size * 0.44, y - size * 0.44, size * 0.88, size * 0.88, size * 0.32, color);
      write(name.charAt(0), x, y + size * 0.15, size * 0.42, "rgba(255, 255, 255, .96)", 700, "center");
    }
    function drawField(x, y, label, hasValue, focused) {
      ctx.font = "400 14.5px " + font;
      var w = Math.max(68, ctx.measureText(label).width + 20);
      kit.fillSquircle(ctx, x, y - 14, w, 28, 9, focused ? blue(0.22) : ink(0.12));
      ctx.lineWidth = 1.2;
      ctx.strokeStyle = blue(focused ? 0.85 : 0.25);
      ctx.stroke();
      write(label, x + 10, y + 5, 14.5, ink(hasValue ? 0.96 : 0.58));
      return x + w;
    }

    function drawBar(state, time, w, opened, text) {
      var middle = CAPSULE_H / 2, x = 48, y = middle + 6;
      drawLens(27, middle);
      if (state.note) {
        var typed = state.note.full ? text.typed : text.typed.slice(0, Math.max(0, Math.floor((time - NOTE_TYPING) / 0.08)));
        x += write(text.note[0], x, y, 17.5, ink(0.95)) + 8;
        x = drawField(x, middle, typed || text.note[1], typed !== "", state.note.field === 0) + 8;
        x += write(text.note[2], x, y, 16, muted(0.9)) + 8;
        drawField(x, middle, text.note[3], true, state.note.field === 1);
        return;
      }
      if (state.hover >= 0) {
        // Al pasar por un botón, la barra dice qué modo es y su atajo
        write(text.modes[state.hover], x, y, 17.5, ink(0.92));
        drawPill(w - 54, middle - 12, 38, 24, "⌘" + (state.hover + 1), 1);
        return;
      }
      if (!state.query) {
        write(state.mode < 0 ? text.search : text.placeholders[state.mode], x, y, 17.5, muted(0.78));
      } else {
        var end = x + write(state.query, x, y, 17.5, ink(0.96));
        if (state.query.length > 1) {
          var app = text.apps.filter(function (candidate) { return candidate[0].toLowerCase().indexOf(state.query) === 0; })[0];
          if (app) { write(app[0].slice(state.query.length), end, y, 17.5, muted(0.55)); }
        }
        ctx.fillStyle = blue(0.92);
        ctx.fillRect(end + 0.5, middle - 10, 2, 20);
      }
      var alpha = clamp01((opened - 0.35) / 0.65);
      if (state.mode >= 0 && alpha > 0) {
        ctx.beginPath();
        ctx.arc(w - 33, middle, 17, 0, Math.PI * 2);
        ctx.fillStyle = "rgba(64, 138, 250, " + 0.24 * alpha + ")";
        ctx.fill();
        drawModeIcon(state.mode, w - 33, middle, ink(0.95 * alpha));
      }
    }

    function drawResults(state, w, h, text) {
      ctx.fillStyle = ink(0.08);
      ctx.fillRect(18, 53.5, w - 36, 1);
      var x = 20;
      (state.mode < 0 ? text.searchChips : text.chips[state.mode]).forEach(function (label, i) {
        ctx.font = "400 12.5px " + font;
        var chip = Math.max(48, ctx.measureText(label).width + 26), active = state.filter === i;
        kit.fillSquircle(ctx, x, 64, chip, 26, 10, active ? blue(0.88) : ink(0.07));
        write(label, x + chip / 2, 81.5, 12.5, active ? "#ffffff" : muted(0.95), 400, "center");
        x += chip + 8;
      });

      var top = 102;
      ctx.beginPath();
      ctx.rect(10, top, w - 20, Math.max(0, h - 114));
      ctx.clip();
      if (state.mode === 0) {
        var column = (w - 36) / 5;
        appsFor(state, text).forEach(function (app, i) {
          var cx = 18 + (i % 5) * column, cy = top + Math.floor(i / 5) * 98;
          if (i === state.selected) { kit.fillSquircle(ctx, cx + 4, cy + 2, column - 8, 94, 18, ink(0.09)); }
          drawApp(cx + column / 2, cy + 34, 48, app.name, app.color);
          write(app.name, cx + column / 2, cy + 78, 12.5, ink(0.92), 400, "center");
        });
        return;
      }
      var rows = rowsFor(state, text);
      if (!rows.length) { write(text.empty, w / 2, top + (h - 114) * 0.48, 15, muted(0.78), 700, "center"); }
      rows.forEach(function (row, i) {
        var y = top + i * 56, middle = y + 28;
        if (i === state.selected) { kit.fillSquircle(ctx, 16, y + 2, w - 32, 52, 15, blue(0.2)); }
        if (row.app) {
          drawApp(44, middle, 38, row.title, row.app);
        } else {
          ctx.beginPath();
          ctx.arc(44, middle, 17, 0, Math.PI * 2);
          ctx.fillStyle = "rgba(" + row.color + ", .9)";
          ctx.fill();
          if (row.icon === "=") {
            write("=", 44, middle + 5.5, 17, "#ffffff", 600, "center");
          } else {
            drawModeIcon(row.icon, 44, middle, "rgba(255, 255, 255, .95)");
          }
        }
        write(row.title, 72, y + 24, 14.5, ink(0.96), 700);
        write(row.subtitle, 72, y + 42, 12, muted(0.85));
        if (row.badge) {
          ctx.font = "700 11.5px " + font;
          var badge = Math.max(40, ctx.measureText(row.badge).width + 18);
          drawPill(w - 26 - badge, y + 17, badge, 22, row.badge, 1);
        }
      });
    }

    return {
      start: OPEN,
      rest: REST, // la barra recogida, ya quieta: lo que se ve con el efecto parado
      split: SPLIT,
      end: END,
      // `leave` (0-1): se cierra antes de tiempo porque la animación deja de verse
      draw: function (time, language, leave) {
        if (time < OPEN || time >= END) { return; }
        var closing = Math.max(clamp01((time - CLOSE) / 0.12), leave || 0);
        var alpha = clamp01((time - OPEN) / 0.14) * (1 - closing);
        if (alpha <= 0) { return; }
        var text = CANOPY_TEXT[language] || CANOPY_TEXT.es, state = stateAt(Math.min(time, CLOSE));
        var opened = expand(time), extra = WIDTH * stretch(time);
        var w = WIDTH - (WIDTH - CAPSULE_W) * bar(time) + extra, h = Math.max(1, heightAt(time, language, text)), left = -extra / 2;
        // La cápsula acaba en semicírculos; al desplegarse, las esquinas pasan a squircle
        var shapes = [kit.outline(left, 0, w, h, Math.min(30, h / 2), mix(2, 4.2, opened))];
        var buttons = moves.map(function (move, i) {
          var from = CAPSULE_W + 8, to = CAPSULE_W + BUTTON_GAP + BUTTON / 2 + i * (BUTTON + BUTTON_GAP);
          return { x: mix(from, to, move(time)), r: Math.max(0, BUTTON / 2 * mix(0.13, 1, grows[i](time))), shown: Math.abs(move(time)) > 1e-3 };
        }).filter(function (button) { return button.shown; });
        buttons.forEach(function (button) {
          shapes.push(kit.outline(button.x - button.r, CAPSULE_H / 2 - button.r, button.r * 2, button.r * 2, button.r, 2));
        });

        ctx.save();
        ctx.globalAlpha = alpha;
        kit.drawShadow(shapes.map(function (shape) {
          return shape.map(function (point) { return [X + point[0] * ZOOM, Y + point[1] * ZOOM]; });
        }), 0.9);
        var grow = ZOOM * (1 + 0.02 * closing);
        ctx.translate(X + WIDTH / 2 * ZOOM, Y);
        ctx.scale(grow, grow);
        ctx.translate(-WIDTH / 2, 0);

        // Un solo trazado: la barra y las burbujas que se solapan forman una silueta
        ctx.beginPath();
        shapes.forEach(function (shape) { kit.addShape(ctx, shape); });
        ctx.strokeStyle = "rgba(255, 255, 255, .95)";
        ctx.lineWidth = 2.2;
        ctx.stroke();
        ctx.fillStyle = "rgba(238, 242, 249, .96)";
        ctx.fill();

        var shown = icons(time);
        buttons.forEach(function (button, i) {
          if (state.hover === i) {
            ctx.beginPath();
            ctx.arc(button.x, CAPSULE_H / 2, button.r, 0, Math.PI * 2);
            ctx.fillStyle = blue(0.2);
            ctx.fill();
          }
          if (shown > 0.01) { drawModeIcon(i, button.x, CAPSULE_H / 2, ink(0.92 * shown)); }
        });
        ctx.save();
        ctx.translate(left, 0);
        drawBar(state, time, w, opened, text);
        if (opened > 0.05 && isExpanded(state)) {
          kit.trace(ctx, kit.outline(0, 0, w, h, Math.min(30, h / 2), mix(2, 4.2, opened)));
          ctx.clip();
          ctx.globalAlpha = alpha * clamp01((opened - 0.12) / 0.88);
          drawResults(state, w, h, text);
        }
        ctx.restore();
        ctx.restore();
      }
    };
  }

  // Efectos con varias ventanas sobre la maqueta. `kit` trae las herramientas de initWindowDemo.
  // Medidas y curvas del compositor; las duraciones van algo alargadas, porque en el escritorio
  // casi todo ocurre en 0,2 s y aquí no hay nadie moviendo el puntero que anuncie lo que viene.
  function createPanesDemo(effect, ctx, kit) {
    var W = 960, H = 758, FLOOR = 632, ACCENT = "#0a84ff";
    var clamp01 = kit.clamp01, mix = kit.mix, smoothstep = kit.smoothstep;
    var RADIUS = 30, SIDE = 0.3, LIGHTS = ["#ff5f57", "#febc2e", "#28c840"], LIGHT_X = 34, LIGHT_Y = 32, LIGHT_GAP = 24;
    // De la primera a la última que se usó. Son iguales; las distingue el icono de su app.
    var SIDEBAR = "#e6edf7", CONTENT = "#ffffff";
    var PANES = [
      { app: 0, x: 255, y: 120, w: 610, h: 440 },
      { app: 2, x: 60, y: 52, w: 470, h: 350 },
      { app: 3, x: 500, y: 44, w: 400, h: 330 },
      { app: 1, x: 70, y: 268, w: 430, h: 300 }
    ];
    var STACK = [3, 2, 1, 0]; // de atrás adelante

    function easeOut(time, at, duration) { return 1 - Math.pow(1 - clamp01((time - at) / duration), 3); }
    // Muelle con amortiguación crítica, desde parado
    function settle(time, omega) { return time <= 0 ? 0 : 1 - (1 + omega * time) * Math.exp(-omega * time); }
    function rectOf(pane) { return { x: pane.x, y: pane.y, w: pane.w, h: pane.h }; }
    function mixRect(a, b, t) { return { x: mix(a.x, b.x, t), y: mix(a.y, b.y, t), w: mix(a.w, b.w, t), h: mix(a.h, b.h, t) }; }

    // `at` lleva un punto de la ventana a la escena; `look`: { dim, shadow }
    function drawPane(pane, w, h, at, look) {
      look = look || {};
      function put(points) { return points.map(function (point) { return at(point[0], point[1]); }); }
      var body = put(kit.outline(0, 0, w, h, RADIUS)), side = Math.max(112, Math.round(w * SIDE));
      kit.drawShadow([put(kit.outline(5, 5, w - 10, h - 10, RADIUS))], look.shadow === undefined ? 0.8 : look.shadow);
      kit.trace(ctx, body);
      ctx.fillStyle = SIDEBAR;
      ctx.fill();
      kit.trace(ctx, put(kit.outline(side, 0, w - side, h, [RADIUS, RADIUS, 0, 0])));
      ctx.fillStyle = CONTENT;
      ctx.fill();
      LIGHTS.forEach(function (color, i) {
        kit.trace(ctx, put(kit.outline(LIGHT_X + i * LIGHT_GAP - 7.5, LIGHT_Y - 7.5, 15, 15, 7.5, 2)));
        ctx.fillStyle = color;
        ctx.fill();
      });
      kit.trace(ctx, body);
      if (look.dim > 0.002) {
        ctx.fillStyle = "rgba(8, 14, 30, " + look.dim.toFixed(3) + ")";
        ctx.fill();
      }
      ctx.strokeStyle = "rgba(0, 0, 0, .14)";
      ctx.lineWidth = 1;
      ctx.stroke();
    }
    // La ventana entera, ampliada o reducida hasta llenar `rect`
    function drawScaled(pane, rect, look) {
      var sx = rect.w / pane.w, sy = rect.h / pane.h;
      drawPane(pane, pane.w, pane.h, function (x, y) { return [rect.x + x * sx, rect.y + y * sy]; }, look);
    }
    // La ventana con otro tamaño: los botones no cambian
    function drawResized(pane, rect) {
      drawPane(pane, rect.w, rect.h, function (x, y) { return [rect.x + x, rect.y + y]; });
    }
    function drawBadge(pane, x, y, size, alpha) {
      if (alpha <= 0.002) { return; }
      ctx.save();
      ctx.globalAlpha *= alpha;
      kit.fillSquircle(ctx, x, y, size, size, size * 0.38, kit.apps[pane.app]);
      ctx.strokeStyle = "rgba(255, 255, 255, .55)";
      ctx.lineWidth = 1.5;
      ctx.stroke();
      ctx.restore();
    }
    function dimDesktop(alpha) {
      if (alpha <= 0.002) { return; }
      var screen = kit.bounds();
      ctx.fillStyle = "rgba(5, 8, 13, " + (0.22 * alpha).toFixed(3) + ")";
      ctx.fillRect(screen.x, screen.y, screen.w, screen.h);
    }
    function raise(order, index) { return order.filter(function (i) { return i !== index; }).concat(index); }

    // --- Mission Control (expose.rs) ----------------------------------------------------------
    function expose() {
      var MOVE = 0.42, BAR = 104;
      var rounds = [
        { open: 1, close: 3.1, order: STACK, pick: 1, tour: [[1.75, 2], [2.1, 3], [2.5, 1]] },
        { open: 4.2, close: 6, order: raise(STACK, 1), pick: 0, tour: [[4.9, 1], [5.3, 0]] }
      ];
      var slots = layout({ x: 0, y: BAR, w: W, h: FLOOR - BAR });

      // `compute_expose_layout`: la cuadrícula que deja las ventanas más grandes sin que se pisen
      function layout(zone) {
        var n = PANES.length, gapX = 24, gapY = 40, availW = zone.w - 64, availH = zone.h - 72, best = null;
        for (var cols = 1; cols <= n; cols++) {
          var rows = Math.ceil(n / cols), cellW = (availW - gapX * (cols - 1)) / cols, cellH = (availH - gapY * (rows - 1)) / rows;
          var area = 0, least = Infinity;
          PANES.forEach(function (pane) {
            var s = Math.min(cellW / pane.w, cellH / pane.h, 0.9);
            least = Math.min(least, s);
            area += pane.w * s * pane.h * s;
          });
          var score = area * (1 - (cols * rows - n) * 0.02) + least * 1000;
          if (!best || score > best.score) { best = { score: score, cols: cols, rows: rows, w: cellW, h: cellH }; }
        }
        return PANES.map(function (pane, i) {
          var row = Math.floor(i / best.cols), inRow = row === best.rows - 1 ? n - row * best.cols : best.cols;
          var s = Math.min(best.w / pane.w, best.h / pane.h, 0.9), w = pane.w * s, h = pane.h * s;
          var left = zone.x + 32 + (best.cols - inRow) * (best.w + gapX) / 2 + (i % best.cols) * (best.w + gapX);
          return { x: left + (best.w - w) / 2, y: zone.y + 28 + row * (best.h + gapY) + (best.h - h) / 2, w: w, h: h };
        });
      }

      // La barra de espacios: el actual, con sus ventanas en miniatura; otro, y el botón de añadir
      function drawSpaces(progress, order) {
        var h = 74, w = h * W / H, gap = 18, add = 40, x = (W - w * 2 - gap * 2 - add) / 2, y = 20 - (1 - progress) * (BAR + 10);
        ctx.save();
        ctx.globalAlpha *= progress;
        [order, [2]].forEach(function (shown, i) {
          var left = x + i * (w + gap);
          kit.fillSquircle(ctx, left, y, w, h, 13, "#dbe1ea");
          ctx.save();
          ctx.clip();
          shown.forEach(function (index) {
            var pane = PANES[index], k = w / W;
            kit.fillSquircle(ctx, left + pane.x * k, y + pane.y * k, pane.w * k, pane.h * k, 3.5, CONTENT);
            ctx.strokeStyle = "rgba(0, 0, 0, .16)";
            ctx.lineWidth = 0.75;
            ctx.stroke();
          });
          ctx.restore();
          kit.squircle(ctx, left, y, w, h, 13);
          ctx.strokeStyle = i ? "rgba(255, 255, 255, .7)" : ACCENT;
          ctx.lineWidth = i ? 1 : 2.4;
          ctx.stroke();
        });
        var cx = x + (w + gap) * 2 + add / 2, cy = y + h / 2;
        ctx.beginPath();
        ctx.arc(cx, cy, add / 2, 0, Math.PI * 2);
        ctx.fillStyle = "rgba(255, 255, 255, .55)";
        ctx.fill();
        ctx.beginPath();
        ctx.moveTo(cx - 7, cy);
        ctx.lineTo(cx + 7, cy);
        ctx.moveTo(cx, cy - 7);
        ctx.lineTo(cx, cy + 7);
        ctx.strokeStyle = "rgba(30, 40, 60, .7)";
        ctx.lineWidth = 2;
        ctx.lineCap = "round";
        ctx.stroke();
        ctx.restore();
      }

      return {
        start: rounds[0].open, end: rounds[1].close + MOVE, loop: 7.4,
        draw: function (time) {
          var round = time < rounds[1].open ? rounds[0] : rounds[1], closing = time >= round.close;
          var progress = easeOut(time, round.open, MOVE) - easeOut(time, round.close, MOVE);
          var order = closing ? raise(round.order, round.pick) : round.order;
          dimDesktop(progress);
          kit.drawDock(0, 0, [1, 1, 1, 1]);
          if (progress > 0) { drawSpaces(progress, order); }
          order.forEach(function (i) {
            var rect = mixRect(rectOf(PANES[i]), slots[i], progress);
            drawScaled(PANES[i], rect);
            // Marco de la tarjeta señalada
            var lit = 0;
            round.tour.forEach(function (stop, n) {
              var next = round.tour[n + 1];
              if (stop[1] === i) { lit = Math.max(lit, clamp01((time - stop[0]) / 0.12) * (next ? 1 - clamp01((time - next[0]) / 0.12) : 1)); }
            });
            lit *= 1 - easeOut(time, round.close, 0.2);
            if (lit > 0) {
              var pad = 7;
              kit.squircle(ctx, rect.x - pad, rect.y - pad, rect.w + pad * 2, rect.h + pad * 2, RADIUS * rect.w / PANES[i].w + pad);
              ctx.strokeStyle = "rgba(10, 132, 255, " + (0.96 * lit).toFixed(3) + ")";
              ctx.lineWidth = 3.5;
              ctx.stroke();
            }
          });
        }
      };
    }

    // --- Organizador visual (stage_pose.rs, stage_manager.rs) ---------------------------------
    function stage() {
      var FLY = 11, TURN = 44 * Math.PI / 180, EYE = 1250, LEAD = 2.45, SCALE = 0.27, MARGIN = 24, ICON = 32;
      var SLOTS = [196, 340, 484], CENTER = { x: 560, y: 340 }, OFF = 6.9;
      // Cada paso trae una ventana al centro; la que estaba ocupa su puesto en la franja
      var picks = [{ at: 2.5, slot: 0 }, { at: 3.9, slot: 1 }, { at: 5.3, slot: 0, back: true }];
      var strip = [1, 2, 3], shown = 0;
      // Tramos de cada ventana: `far` va de la miniatura (0) a su sitio (1)
      var tracks = PANES.map(function (pane, i) {
        return i ? [{ at: 0, far: 1, place: rectOf(pane), slot: i - 1 }, { at: 1, far: 0, place: rectOf(pane), slot: i - 1 }]
          : [{ at: 0, far: 1, place: rectOf(pane), slot: 0 }];
      });
      var hovers = PANES.map(function () { return []; });
      function centered(pane) { return { x: CENTER.x - pane.w / 2, y: CENTER.y - pane.h / 2, w: pane.w, h: pane.h }; }
      picks.forEach(function (pick) {
        // La última vuelta devuelve al centro a la primera, esté donde esté
        var slot = pick.back ? strip.indexOf(0) : pick.slot, next = strip[slot];
        hovers[next].push(pick.at);
        tracks[next].push({ at: pick.at, far: 1, place: centered(PANES[next]), slot: slot });
        tracks[shown].push({ at: pick.at, far: 0, place: tracks[shown][tracks[shown].length - 1].place, slot: slot });
        strip[slot] = shown;
        shown = next;
      });
      strip.forEach(function (i) {
        var last = tracks[i][tracks[i].length - 1];
        tracks[i].push({ at: OFF, far: 1, place: rectOf(PANES[i]), slot: last.slot });
      });

      function drawActor(i, time) {
        var pane = PANES[i], track = tracks[i], part = track[0], before = 1;
        track.forEach(function (candidate, n) {
          if (n && candidate.at <= time) { part = candidate; before = track[n - 1].far; }
        });
        var far = mix(before, part.far, part.at ? settle(time - part.at, FLY) : 1);
        // La miniatura crece un poco justo antes de elegirla, como bajo el puntero
        var hover = 0;
        hovers[i].forEach(function (at) { hover = Math.max(hover, smoothstep((time - at + 0.4) / 0.15) * (time > at ? 1 - clamp01((time - at) / 0.2) : 1)); });
        var turn = 1 - far, lead = 1 - Math.pow(1 - far, LEAD);
        var hinge = mix(MARGIN, part.place.x, lead), middle = mix(SLOTS[part.slot], part.place.y + pane.h / 2, far);
        var scale = mix(SCALE * (1 + 0.07 * hover), 1, far), sin = Math.sin(turn * TURN), cos = Math.cos(turn * TURN);
        // `Pose::warp`: gira sobre su borde izquierdo, con el horizonte a media pantalla
        drawPane(pane, pane.w, pane.h, function (x, y) {
          var depth = scale * x, w = 1 + depth * sin / EYE;
          return [hinge + depth * cos / w, (H / 2 * (w - 1) + middle + scale * (y - pane.h / 2)) / w];
        }, { dim: 0.04 * turn * (1 - hover), shadow: mix(0.35, 0.8, far) });
        var depth = scale * pane.w, width = depth * cos / (1 + depth * sin / EYE);
        drawBadge(pane, hinge + far * width * 0.25 - 7, middle + scale * pane.h / 2 + 8 - ICON, ICON, clamp01(1 - far / 0.6));
      }

      return {
        start: 1, end: OFF + 0.8, loop: 8.6,
        draw: function (time) {
          kit.drawDock(0, 0, [1, 1, 1, 1]);
          // Las que se van pasan por debajo de las que llegan
          function leaving(i) {
            var goal = 1;
            tracks[i].forEach(function (part) { if (part.at <= time) { goal = part.far; } });
            return goal === 0;
          }
          STACK.filter(leaving).forEach(function (i) { drawActor(i, time); });
          STACK.filter(function (i) { return !leaving(i); }).forEach(function (i) { drawActor(i, time); });
        }
      };
    }

    // --- Snap Layouts (snap_layouts.rs) -------------------------------------------------------
    function snap() {
      var MOVE = 0.36, K = 1.25, PAD = 14 * K, CARD_W = 82 * K, CARD_H = 54 * K, GAP = 10 * K, ZONE_GAP = 3.5 * K, TAIL = 11 * K, HALF = 14 * K;
      var ZONE = { x: 14, y: 14, w: W - 28, h: FLOOR - 14 }, SPACE = 8;
      // Las cuatro plantillas de las pantallas estrechas: [x0, y0, x1, y1]
      var CARDS = [
        [[0, 0, 0.5, 1], [0.5, 0, 1, 1]],
        [[0, 0, 2 / 3, 1], [2 / 3, 0, 1, 1]],
        [[0, 0, 0.5, 1], [0.5, 0, 1, 0.5], [0.5, 0.5, 1, 1]],
        [[0, 0, 0.5, 0.5], [0.5, 0, 1, 0.5], [0, 0.5, 0.5, 1], [0.5, 0.5, 1, 1]]
      ];
      var BUBBLE_W = PAD * 2 + CARD_W * 2 + GAP, BUBBLE_H = PAD * 2 + CARD_H * 2 + GAP;
      // Las dos de atrás, a la derecha: al apartarse la primera quedan a la vista
      var third = { app: 2, x: 480, y: 336, w: 430, h: 272 };
      var turns = [
        { pane: PANES[0], at: 1, tour: [[0.4, 0, 0], [0.75, 2, 0]], card: 2, zone: 0, drop: 1.35 },
        { pane: PANES[2], at: 3, tour: [[0.4, 2, 1]], card: 2, zone: 1, drop: 1 },
        { pane: third, at: 4.6, tour: [[0.4, 2, 2]], card: 2, zone: 2, drop: 1 }
      ];
      var BACK = 7;

      function zoneRect(card, zone) {
        var z = CARDS[card][zone], half = SPACE / 2;
        var x = ZONE.x + z[0] * ZONE.w + (z[0] ? half : 0), y = ZONE.y + z[1] * ZONE.h + (z[1] ? half : 0);
        return {
          x: x, y: y,
          w: ZONE.x + z[2] * ZONE.w - (z[2] < 1 ? half : 0) - x, h: ZONE.y + z[3] * ZONE.h - (z[3] < 1 ? half : 0) - y
        };
      }
      function rectAt(turn, time) {
        var away = easeOut(time, turn.at + turn.drop, MOVE) - easeOut(time, BACK, MOVE);
        return mixRect(rectOf(turn.pane), zoneRect(turn.card, turn.zone), away);
      }
      function bezier(from, a, b, to) {
        var out = [];
        for (var i = 1; i <= 8; i++) {
          var t = i / 8, u = 1 - t;
          out.push([0, 1].map(function (n) { return u * u * u * from[n] + 3 * u * u * t * a[n] + 3 * u * t * t * b[n] + t * t * t * to[n]; }));
        }
        return out;
      }
      // `build_tahoe_speech_bubble_path`: el globo con su pico, que apunta al botón de maximizar
      function bubbleShape(x, y, tail) {
        var tip = 2.4 * K, points = kit.outline(x, y, BUBBLE_W, BUBBLE_H, 22 * K);
        function p(u, n) { return [tail + u, y - n]; }
        return points.concat([p(-HALF, 0)],
          bezier(p(-HALF, 0), p(-HALF * 0.52, 0), p(-HALF * 0.34, TAIL - tip * 1.1), p(-tip, TAIL - tip * 0.62)),
          bezier(p(-tip, TAIL - tip * 0.62), p(-tip * 0.45, TAIL), p(tip * 0.45, TAIL), p(tip, TAIL - tip * 0.62)),
          bezier(p(tip, TAIL - tip * 0.62), p(HALF * 0.34, TAIL - tip * 1.1), p(HALF * 0.52, 0), p(HALF, 0)));
      }
      function drawBubble(turn, time, picked) {
        var shown = easeOut(time, turn.at, 0.2) * (1 - clamp01((time - turn.at - turn.drop) / 0.12));
        if (shown <= 0) { return; }
        var rect = rectOf(turn.pane), ax = rect.x + LIGHT_X + LIGHT_GAP * 2, ay = rect.y + LIGHT_Y;
        var x = Math.min(W - 10 - BUBBLE_W, Math.max(10, ax - BUBBLE_W / 2)), y = ay + 9 + TAIL, zoom = mix(0.9, 1, shown);
        ctx.save();
        ctx.globalAlpha *= shown;
        // El botón verde, señalado
        ctx.beginPath();
        ctx.arc(ax, ay, 9, 0, Math.PI * 2);
        ctx.fillStyle = LIGHTS[2];
        ctx.fill();
        ctx.beginPath();
        ctx.moveTo(ax - 4, ay);
        ctx.lineTo(ax + 4, ay);
        ctx.moveTo(ax, ay - 4);
        ctx.lineTo(ax, ay + 4);
        ctx.strokeStyle = "rgba(0, 70, 10, .75)";
        ctx.lineWidth = 1.8;
        ctx.stroke();
        var shape = bubbleShape(x, y, ax).map(function (point) { return [mix(ax, point[0], zoom), mix(ay, point[1], zoom)]; });
        kit.drawShadow([shape], 0.75);
        kit.trace(ctx, shape);
        var fill = ctx.createLinearGradient(0, y, 0, y + BUBBLE_H);
        fill.addColorStop(0, "#fbfafd");
        fill.addColorStop(1, "#eeedf2");
        ctx.fillStyle = fill;
        ctx.fill();
        ctx.strokeStyle = "rgba(20, 26, 36, .14)";
        ctx.lineWidth = 1;
        ctx.stroke();
        ctx.translate(ax, ay);
        ctx.scale(zoom, zoom);
        ctx.translate(-ax, -ay);
        CARDS.forEach(function (zones, card) {
          zones.forEach(function (z, zone) {
            var zx = x + PAD + (card % 2) * (CARD_W + GAP) + z[0] * CARD_W + ZONE_GAP / 2;
            var zy = y + PAD + Math.floor(card / 2) * (CARD_H + GAP) + z[1] * CARD_H + ZONE_GAP / 2;
            var lit = picked && picked[1] === card && picked[2] === zone;
            kit.fillSquircle(ctx, zx, zy, (z[2] - z[0]) * CARD_W - ZONE_GAP, (z[3] - z[1]) * CARD_H - ZONE_GAP, 4.5 * K, lit ? ACCENT : "rgba(20, 26, 36, .1)");
            ctx.strokeStyle = lit ? "rgba(255, 255, 255, .55)" : "rgba(20, 26, 36, .22)";
            ctx.lineWidth = 1.2;
            ctx.stroke();
          });
        });
        ctx.restore();
      }

      return {
        start: 1, end: BACK + MOVE, loop: 8.2,
        draw: function (time) {
          kit.drawDock(0, 0, [1, 0, 1, 1]);
          turns.slice().reverse().forEach(function (turn) { drawResized(turn.pane, rectAt(turn, time)); });
          turns.forEach(function (turn) {
            var local = time - turn.at, picked = null, before = null;
            if (local < 0 || local > turn.drop + 0.4) { return; }
            turn.tour.forEach(function (stop) { if (stop[0] <= local) { before = picked; picked = stop; } });
            if (picked) {
              // Dónde quedará la ventana
              var target = zoneRect(picked[1], picked[2]);
              if (before) { target = mixRect(zoneRect(before[1], before[2]), target, easeOut(local, picked[0], 0.2)); }
              ctx.save();
              ctx.globalAlpha *= clamp01((local - turn.tour[0][0]) / 0.12) * (1 - clamp01((local - turn.drop) / 0.2));
              kit.fillSquircle(ctx, target.x, target.y, target.w, target.h, RADIUS, "rgba(0, 122, 255, .16)");
              ctx.strokeStyle = "rgba(60, 155, 255, .8)";
              ctx.lineWidth = 2;
              ctx.stroke();
              ctx.restore();
            }
            drawBubble(turn, time, picked);
          });
        }
      };
    }

    // --- Auto-tiling (`compute_auto_tiling_slots`, state.rs) ----------------------------------
    function tiling() {
      var MOVE = 0.36, GAP = 10, ZONE = { x: 14, y: 14, w: W - 28, h: FLOOR - 14 }, OFF = 8;
      // Tres ventanas sueltas; se abren otras dos y se cierran
      var actors = [
        { pane: PANES[0], opens: 0, closes: 99 }, { pane: PANES[1], opens: 0, closes: 99 }, { pane: PANES[2], opens: 0, closes: 99 },
        { pane: PANES[3], opens: 2.4, closes: 5.4 }, { pane: { app: 0, w: 430, h: 300 }, opens: 3.8, closes: 6.6 }
      ];
      // Cada cambio reparte de nuevo la pantalla entre las que hay
      var changes = [1, 2.4, 3.8, 5.4, 6.6].map(function (at) {
        var open = actors.filter(function (actor) { return actor.opens <= at && actor.closes > at; });
        return { at: at, open: open, slots: slots(open.length) };
      });

      // Dos mitades; una grande y dos apiladas; o filas con la raíz de columnas
      function slots(count) {
        var half = (ZONE.w - GAP) / 2, low = (ZONE.h - GAP) / 2, out = [];
        if (count === 3) {
          return [
            { x: ZONE.x, y: ZONE.y, w: half, h: ZONE.h }, { x: ZONE.x + half + GAP, y: ZONE.y, w: half, h: low },
            { x: ZONE.x + half + GAP, y: ZONE.y + low + GAP, w: half, h: low }
          ];
        }
        var cols = Math.ceil(Math.sqrt(count)), rows = Math.ceil(count / cols), h = (ZONE.h - GAP * (rows - 1)) / rows;
        for (var row = 0; row < rows; row++) {
          var inRow = Math.min(cols, count - row * cols), w = (ZONE.w - GAP * (inRow - 1)) / inRow;
          for (var col = 0; col < inRow; col++) { out.push({ x: ZONE.x + col * (w + GAP), y: ZONE.y + row * (h + GAP), w: w, h: h }); }
        }
        return out;
      }
      function rectAt(actor, time) {
        var rect = actor.pane.x === undefined || actor.opens ? null : rectOf(actor.pane);
        changes.forEach(function (change) {
          var slot = change.slots[change.open.indexOf(actor)];
          if (change.at > time || !slot) { return; }
          // La recién abierta aparece ya en su hueco
          rect = rect ? mixRect(rect, slot, easeOut(time, change.at, MOVE)) : slot;
        });
        return actor.opens ? rect : mixRect(rect, rectOf(actor.pane), easeOut(time, OFF, MOVE));
      }

      return {
        start: 1, end: OFF + MOVE, loop: 9.2,
        draw: function (time) {
          var fourth = clamp01((time - 2.4) / 0.2) * (1 - clamp01((time - 5.4) / 0.2));
          kit.drawDock(0, 0, [1, fourth, 1, 1]);
          actors.slice().reverse().forEach(function (actor) {
            // Al abrir y al cerrar, un zoom corto con fundido
            var shown = (actor.opens ? easeOut(time, actor.opens + 0.08, 0.3) : 1) * (1 - easeOut(time, actor.closes, 0.24));
            if (shown <= 0) { return; }
            var rect = rectAt(actor, time), zoom = mix(0.9, 1, shown), cx = rect.x + rect.w / 2, cy = rect.y + rect.h / 2;
            ctx.save();
            ctx.globalAlpha *= shown;
            drawPane(actor.pane, rect.w, rect.h, function (x, y) { return [cx + (rect.x + x - cx) * zoom, cy + (rect.y + y - cy) * zoom]; });
            ctx.restore();
          });
        }
      };
    }

    // --- Selector de apps (app_switcher.rs) ---------------------------------------------------
    function switcher() {
      var OPEN = 0.34, CLOSE = 0.3, SLIDE = 0.3;
      // `items`, de la más reciente a la más antigua; la primera pulsación ya señala la segunda
      var rounds = [
        { open: 1, items: [0, 1, 2, 3], steps: [1, 1.9, 2.7], close: 3.6, under: STACK, over: raise(STACK, 3) },
        { open: 4.9, items: [3, 0, 1, 2], steps: [4.9], close: 6.1, under: raise(STACK, 3), over: STACK }
      ];

      // `compute_deck_layout`: cada tarjeta, según su distancia a la señalada
      function card(pane, delta) {
        var away = Math.abs(delta), depth = Math.min(1, Math.max(0.66, 1 - 0.085 * away));
        var fit = Math.min(W * 0.5 / pane.w, H * 0.56 / pane.h, 0.88) * depth, w = pane.w * fit, h = pane.h * fit;
        var offset = away <= 1 ? away * 0.43 : 0.43 + (away - 1) * 0.23;
        return {
          rect: { x: W / 2 + (delta < 0 ? -1 : 1) * offset * 480 - w / 2, y: 352 - h / 2, w: w, h: h },
          dim: away < 0.05 ? 0 : Math.min(0.44, 0.09 + 0.1 * away) * Math.min(1, away * 2),
          header: away <= 2.6 ? Math.min(1, Math.max(0.25, 1 - Math.max(0, away - 0.5) * 0.28)) : 0
        };
      }

      return {
        start: 1, end: rounds[1].close + CLOSE, loop: 7.4,
        draw: function (time) {
          var round = time < rounds[1].open ? rounds[0] : rounds[1];
          var progress = easeOut(time, round.open, OPEN) - easeOut(time, round.close, CLOSE), focus = 0;
          round.steps.forEach(function (at) { focus += easeOut(time, at, SLIDE); });
          dimDesktop(progress);
          kit.drawDock(0, 0, [1, 1, 1, 1]);
          var closing = time >= round.close;
          var order = closing && progress < 0.6 ? round.over : progress <= 0 ? round.under :
            round.items.slice().sort(function (a, b) {
              return Math.abs(round.items.indexOf(b) - focus) - Math.abs(round.items.indexOf(a) - focus) || a - b;
            });
          order.forEach(function (i) {
            var pane = PANES[i], delta = round.items.indexOf(i) - focus, goal = card(pane, delta), rect = mixRect(rectOf(pane), goal.rect, progress);
            drawScaled(pane, rect, { dim: goal.dim * progress });
            // El icono va fuera de la tarjeta: a la izquierda o, en las de la derecha, por donde asoma
            drawBadge(pane, mix(rect.x + 14, rect.x + rect.w - 48, smoothstep(delta)), rect.y - 44, 34, goal.header * progress * progress);
          });
        }
      };
    }

    // --- Mostrar escritorio (show_desktop.rs) -------------------------------------------------
    function showDesktop() {
      var OUT = 1, BACK = 2.8, OMEGA = 13, PEEK = 15, FRAME = 16;
      // `exit_vector`: por el borde más cercano, salvo el de arriba
      function exit(pane, screen) {
        var left = pane.x, right = W - pane.x - pane.w, bottom = FLOOR - pane.y - pane.h;
        if (bottom < Math.min(left, right) - 8 || Math.abs(left - right) <= 8) { return [0, screen.y + screen.h - PEEK - pane.y]; }
        return left < right ? [screen.x + PEEK - pane.x - pane.w, 0] : [screen.x + screen.w - PEEK - pane.x, 0];
      }
      return {
        start: OUT, end: BACK + 0.7, loop: 4.6,
        draw: function (time) {
          var screen = kit.bounds(), position = settle(time - OUT, OMEGA) - settle(time - BACK, OMEGA);
          STACK.forEach(function (i) {
            var pane = PANES[i], away = exit(pane, screen);
            drawScaled(pane, { x: pane.x + away[0] * position, y: pane.y + away[1] * position, w: pane.w, h: pane.h });
          });
          kit.drawDock(0, 0, [1, 1, 1, 1]);
          // El marco oscuro del borde
          var frame = clamp01((position - 0.72) / 0.2);
          if (frame > 0) {
            ctx.beginPath();
            ctx.rect(screen.x, screen.y, screen.w, screen.h);
            kit.addShape(ctx, kit.outline(screen.x + FRAME, screen.y + FRAME, screen.w - FRAME * 2, screen.h - FRAME * 2, 26));
            ctx.fillStyle = "rgba(0, 0, 0, " + (0.24 * frame).toFixed(3) + ")";
            ctx.fill("evenodd");
          }
        }
      };
    }

    return { "expose": expose, "stage": stage, "snap": snap, "tiling": tiling, "switcher": switcher, "show-desktop": showDesktop }[effect]();
  }

  // Efectos de ventana dibujados con código sobre una misma maqueta de escritorio.
  // data-window-demo elige el efecto, con las curvas del compositor:
  //   "genie"      minimizar en el Dock  (crates/compositor/src/magic_lamp.rs)
  //   "black-hole" cerrar la ventana     (crates/compositor/src/black_hole.rs)
  //   "dark-mode"  cambiar de tema       (crates/compositor/src/theme_transition.rs)
  //   "canopy"     el buscador, con todos sus modos (createCanopyDemo)
  //   "expose", "stage", "snap", "tiling", "switcher" y "show-desktop": con varias ventanas (createPanesDemo)
  var windowDemos = new WeakMap();

  function setDemoPlaying(slide, playing) {
    var canvas = slide.querySelector("[data-window-demo]");
    if (canvas && windowDemos.has(canvas)) { windowDemos.get(canvas)(playing); }
  }

  function initWindowDemo(canvas) {
    var ctx = canvas.getContext("2d");
    if (!ctx) { return; }
    var effect = canvas.getAttribute("data-window-demo");
    var blackHole = effect === "black-hole", darkMode = effect === "dark-mode";

    // La escena se compone en 960 × 758 y se escala; el fondo llena lo que sobre.
    var SCENE_W = 960, SCENE_H = 758;
    var LIGHT = {
      wallpaper: "#dbe1ea", content: "#ffffff", sidebar: "#e6edf7", border: "rgba(0, 0, 0, .14)", divider: "rgba(0, 0, 0, .08)",
      dock: "rgba(120, 140, 175, .38)", dockBorder: "rgba(255, 255, 255, .5)", separator: "rgba(0, 0, 0, .24)",
      dot: "20, 30, 50", shadow: "25, 40, 75", shadowAlpha: 0.4, layer: document.createElement("canvas")
    };
    var DARK = {
      wallpaper: "#2c323e", content: "#1b1c20", sidebar: "#2a2d35", border: "rgba(255, 255, 255, .16)", divider: "rgba(0, 0, 0, .3)",
      dock: "rgba(150, 165, 195, .24)", dockBorder: "rgba(255, 255, 255, .16)", separator: "rgba(255, 255, 255, .22)",
      dot: "255, 255, 255", shadow: "0, 0, 0", shadowAlpha: 0.6, layer: document.createElement("canvas")
    };
    var theme = LIGHT;
    var WIN = { x: 92, y: 44, w: 776, h: 560, r: 34 };
    var DOCK = { y: 646, h: 94, pad: 15, icon: 64, gap: 16, r: 38 };
    var APPS = ["#ff8a3d", "#3b8cf0", "#2b2f38", "#35c26b"];
    var WINDOW_APP = 0, SEPARATOR = 14, SLOT = DOCK.icon + DOCK.gap;
    // Una vuelta, en segundos
    // Genie: minimizar, restaurar y hueco del Dock
    var MIN_START = 1, MOVE = 0.8, MAX_START = 2.9, SLOT_MOVE = 0.22;
    // Black Hole: cerrar y volver a abrir. Como en el escritorio, el horizonte mide lo que el
    // botón de cierre; se calcula a triple detalle para que el anillo de fotones salga nítido.
    var CLOSE_START = 1, CLOSE = 0.95, OPEN_START = 2.9, OPEN = 0.3;
    var BUTTON = { x: 34, y: 32, r: 7.5 }, HOLE_DETAIL = 3;
    // Modo oscuro: a oscuro y de vuelta a claro. El círculo nace donde estaría el puntero al
    // pulsar el interruptor del Centro de Control, arriba a la derecha.
    var DARK_START = 1, LIGHT_START = 2.9, REVEAL = 0.8, SWITCH = { x: 900, y: 26 };
    // Fuera de este tramo la ventana está abierta y quieta: así se queda al detenerse
    var canopy = effect !== "canopy" ? null : createCanopyDemo(ctx, {
      clamp01: clamp01, mix: mix, smoothstep: smoothstep, outline: outline, addShape: addShape, trace: trace,
      squircle: squircle, fillSquircle: fillSquircle, drawShadow: drawShadow
    });
    var panes = !/^(expose|stage|snap|tiling|switcher|show-desktop)$/.test(effect) ? null : createPanesDemo(effect, ctx, {
      clamp01: clamp01, mix: mix, smoothstep: smoothstep, outline: outline, addShape: addShape, trace: trace,
      squircle: squircle, fillSquircle: fillSquircle, drawShadow: drawShadow, drawDock: drawDock, apps: APPS, bounds: bounds
    });
    var scripted = canopy || panes;
    var LOOP = canopy ? canopy.end : panes ? panes.loop : 4.6;
    var BUSY_START = scripted ? scripted.start : darkMode ? DARK_START : blackHole ? CLOSE_START : MIN_START;
    var BUSY_END = scripted ? scripted.end : darkMode ? LIGHT_START + REVEAL : blackHole ? OPEN_START + OPEN : MAX_START + MOVE + SLOT_MOVE;

    // Como en el Dock real: apps, separador, ventanas minimizadas y papelera. `open` (0-1) es
    // el hueco de la miniatura, que ensancha el Dock por los dos lados.
    var iconY = DOCK.y + (DOCK.h - DOCK.icon) / 2 - 2;
    function dockLayout(open) {
      var w = DOCK.pad * 2 + APPS.length * SLOT + SEPARATOR + SLOT * open + DOCK.icon;
      var x = (SCENE_W - w) / 2, right = x + DOCK.pad + APPS.length * SLOT + SEPARATOR;
      return { x: x, w: w, apps: x + DOCK.pad, slot: right, trash: right + SLOT * open };
    }
    // La miniatura es la propia ventana al ancho de un icono, centrada en su hueco
    var thumbH = DOCK.icon * WIN.h / WIN.w;
    var target = { x: dockLayout(1).slot, y: iconY + (DOCK.icon - thumbH) / 2, w: DOCK.icon, h: thumbH };

    function clamp01(v) { return Math.min(1, Math.max(0, v)); }
    function smoothstep(v) { v = clamp01(v); return v * v * (3 - 2 * v); }
    function smootherstep(v) { v = clamp01(v); return v * v * v * (v * (v * 6 - 15) + 10); }
    function mix(a, b, t) { return a + (b - a) * t; }

    // Contorno con esquinas squircle (superelipse n = 4.2), como en el resto de Malus.
    // `r` es un radio o los cuatro: [sup. der., inf. der., inf. izq., sup. izq.]
    // `n` es el exponente: 4.2 salvo en lo que es redondo de verdad (2).
    function outline(x, y, w, h, r, n) {
      var steps = 10, e = 2 / (n || 4.2), points = [];
      [[1, 0], [1, 1], [0, 1], [0, 0]].forEach(function (corner, at) {
        var cr = Math.min(Array.isArray(r) ? r[at] : r, w / 2, h / 2);
        var cx = corner[0] ? x + w - cr : x + cr, cy = corner[1] ? y + h - cr : y + cr;
        for (var i = 0; i <= steps; i++) {
          var a = i / steps * Math.PI / 2;
          var u = Math.pow(Math.sin(a), e) * cr, v = Math.pow(Math.cos(a), e) * cr;
          var d = [[u, -v], [v, u], [-u, v], [-v, -u]][at];
          points.push([cx + d[0], cy + d[1]]);
        }
      });
      return points;
    }
    function addShape(c, points) {
      points.forEach(function (point, i) { c[i ? "lineTo" : "moveTo"](point[0], point[1]); });
      c.closePath();
    }
    function trace(c, points) {
      c.beginPath();
      addShape(c, points);
    }
    function squircle(c, x, y, w, h, r) { trace(c, outline(x, y, w, h, r)); }
    function fillSquircle(c, x, y, w, h, r, fill) {
      squircle(c, x, y, w, h, r);
      c.fillStyle = fill;
      c.fill();
    }

    var SIDEBAR = 214, LIGHTS = ["#ff5f57", "#febc2e", "#28c840"], LIGHT_GAP = 24;

    // La ventana se dibuja una vez por tamaño y luego solo se deforma
    function paintWindow(c) {
      var side = SIDEBAR;
      squircle(c, 0, 0, WIN.w, WIN.h, WIN.r);
      c.save();
      c.clip();
      c.fillStyle = theme.content;
      c.fillRect(0, 0, WIN.w, WIN.h);
      c.fillStyle = theme.sidebar;
      c.fillRect(0, 0, side, WIN.h);
      LIGHTS.forEach(function (color, i) {
        c.beginPath();
        c.arc(BUTTON.x + i * LIGHT_GAP, BUTTON.y, BUTTON.r, 0, Math.PI * 2);
        c.fillStyle = color;
        c.fill();
      });
      c.fillStyle = theme.divider;
      c.fillRect(side, 0, 1, WIN.h);
      c.restore();
      squircle(c, 0.5, 0.5, WIN.w - 1, WIN.h - 1, WIN.r);
      c.strokeStyle = theme.border;
      c.lineWidth = 1;
      c.stroke();
    }

    // (k, j) de `MagicLampAnimation::compute_kj`: k estrecha el cuello, j succiona la ventana
    function computeKj(progress, minimizing) {
      var split = 0.34, p;
      if (minimizing) {
        if (progress <= split) { return [1 - Math.pow(1 - progress / split, 2.1), 0]; }
        p = (progress - split) / (1 - split);
        return [1, clamp01(smoothstep(p) * 0.45 + Math.pow(p, 1.35) * 0.55)];
      }
      if (progress <= 1 - split) {
        p = progress / (1 - split);
        return [1, clamp01(1 - (smoothstep(p) * 0.45 + (1 - Math.pow(1 - p, 1.45)) * 0.55))];
      }
      return [Math.pow(1 - clamp01((progress - (1 - split)) / split), 2.1), 0];
    }

    // `MagicLampAnimation::deform_slice` con el Dock abajo: [y, x, ancho] de la franja `s`
    function deformSlice(s, k, j) {
      var bottom = WIN.y + WIN.h, dockEnd = target.y + target.h;
      var trail = mix(WIN.y, target.y, j <= 0 ? 0 : Math.pow(j, 1.12));
      var lead = mix(bottom, dockEnd, Math.max(k, j));
      var y = trail + (s + k * (1 - j) * 0.22 * s * (1 - s)) * (lead - trail);
      var u = clamp01((y - WIN.y) / (dockEnd - WIN.y));
      var neck = Math.min(0.72, j * 0.52);
      var funnel = j > 0 ? clamp01((u - neck) / Math.max(0.05, 1 - neck)) : s;
      var tau = clamp01(funnel * (1 - j) + j);
      var pinch = (1 - Math.pow(1 - smoothstep(tau), 1.85)) * k;
      var sweep = smootherstep(tau) * k;
      var width = mix(WIN.w, target.w, clamp01(mix(pinch, 1, j)));
      var center = mix(WIN.x + WIN.w / 2, target.x + target.w / 2, clamp01(mix(sweep, 1, j)));
      return [y, center - width / 2, width];
    }

    var scale = 1, offsetX = 0, offsetY = 0;
    // La sombra va difuminada: a un cuarto de resolución se ve igual y cuesta mucho menos
    var shadowLayer = document.createElement("canvas"), SHADOW_SCALE = 0.25;
    var trash = new Image();
    // El lienzo entero, que puede ser mayor que la escena, en sus mismas unidades
    function bounds() { return { x: -offsetX / scale, y: -offsetY / scale, w: canvas.width / scale, h: canvas.height / scale }; }

    function drawShadow(shapes, strength) {
      var sh = shadowLayer.getContext("2d"), q = scale * SHADOW_SCALE;
      // Solo la zona a la que llega la sombra: con varias ventanas se nota
      var x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity, reach = 84;
      shapes.forEach(function (shape) {
        shape.forEach(function (point) {
          x0 = Math.min(x0, point[0]);
          x1 = Math.max(x1, point[0]);
          y0 = Math.min(y0, point[1]);
          y1 = Math.max(y1, point[1]);
        });
      });
      x0 = Math.max(0, Math.floor((x0 - reach) * q + offsetX * SHADOW_SCALE));
      y0 = Math.max(0, Math.floor((y0 - reach) * q + offsetY * SHADOW_SCALE));
      x1 = Math.min(shadowLayer.width, Math.ceil((x1 + reach) * q + offsetX * SHADOW_SCALE));
      y1 = Math.min(shadowLayer.height, Math.ceil((y1 + reach) * q + offsetY * SHADOW_SCALE));
      var w = x1 - x0, h = y1 - y0;
      if (!(w > 0 && h > 0)) { return; }
      sh.setTransform(1, 0, 0, 1, 0, 0);
      // Se limpia entera: al ampliar la zona, Chromium mezcla también los píxeles de alrededor
      sh.clearRect(0, 0, shadowLayer.width, shadowLayer.height);
      sh.setTransform(q, 0, 0, q, offsetX * SHADOW_SCALE, offsetY * SHADOW_SCALE);
      sh.shadowColor = "rgba(" + theme.shadow + ", " + (theme.shadowAlpha * strength).toFixed(3) + ")";
      sh.shadowBlur = 44 * q;
      sh.shadowOffsetY = 16 * q;
      sh.fillStyle = theme.sidebar;
      sh.beginPath();
      shapes.forEach(function (shape) { addShape(sh, shape); });
      sh.fill();
      ctx.save();
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.drawImage(shadowLayer, x0, y0, w, h, x0 / SHADOW_SCALE, y0 / SHADOW_SCALE, w / SHADOW_SCALE, h / SHADOW_SCALE);
      ctx.restore();
    }

    // --- Black Hole -------------------------------------------------------------------------
    var hole = { x: WIN.x + BUTTON.x, y: WIN.y + BUTTON.y };
    var holeFar = Math.hypot(WIN.w - BUTTON.x, WIN.h - BUTTON.y);
    var holeLayer = document.createElement("canvas"), holePixels = null;

    function range(a, b, v) { return smoothstep((v - a) / (b - a)); }

    // `BlackHoleTimelineSample::sample`
    function holeSample(t) {
      var u = clamp01((t - 0.1) / 0.66), cu = clamp01((t - 0.76) / 0.24), collapse = smoothstep(cu);
      var suction = u * u * (2.5 - 1.5 * u);
      return {
        suction: suction,
        radius: BUTTON.r * (1 + 0.08 * Math.sin(suction * Math.PI)) * Math.pow(1 - collapse, 1.35),
        intensity: range(0, 0.13, t) * (1 + 0.25 * range(0.25, 0.68, t) * (1 - collapse * 0.4)) * (1 - range(0.5, 1, collapse)),
        flash: range(0.05, 0.3, cu) * (1 - range(0.3, 0.78, cu)),
        fade: range(0, 0.04, t) * (1 - range(0.55, 1, cu)),
        spin: t * 5.2 + t * t * 3.8 + collapse * collapse * 3.2
      };
    }

    // `WARP_VERT_SRC`: cuánto tira el agujero de un punto según su distancia, y dónde lo deja
    function holePull(distance, suction) {
      var lag = clamp01(distance / holeFar) * 0.14;
      return Math.pow(smoothstep((suction - lag) / (1 - lag)), 1.25);
    }
    function suck(points, suction) {
      var out = [];
      points.forEach(function (to, n) {
        // Los lados rectos se subdividen, porque al deformarse se curvan
        var from = points[(n || points.length) - 1];
        var pieces = Math.max(1, Math.ceil(Math.hypot(to[0] - from[0], to[1] - from[1]) / 24));
        for (var i = 1; i <= pieces; i++) {
          var dx = mix(from[0], to[0], i / pieces) - hole.x, dy = mix(from[1], to[1], i / pieces) - hole.y;
          var pull = holePull(Math.hypot(dx, dy), suction), near = range(0.68, 1, pull);
          var twist = near * near * 0.9, cos = Math.cos(twist), sin = Math.sin(twist), shrink = 1 - pull;
          out.push([hole.x + (dx * cos - dy * sin) * shrink, hole.y + (dx * sin + dy * cos) * shrink]);
        }
      });
      return out;
    }

    function drawSuckedWindow(sample) {
      var s = sample.suction;
      if (s >= 0.999) { return; }
      var border = suck(outline(WIN.x, WIN.y, WIN.w, WIN.h, WIN.r), s);
      drawShadow([suck(outline(WIN.x + 5, WIN.y + 5, WIN.w - 10, WIN.h - 10, WIN.r), s)], 1 - s);
      trace(ctx, border);
      ctx.fillStyle = theme.sidebar;
      ctx.fill();
      trace(ctx, suck(outline(WIN.x + SIDEBAR, WIN.y, WIN.w - SIDEBAR, WIN.h, [WIN.r, WIN.r, 0, 0]), s));
      ctx.fillStyle = theme.content;
      ctx.fill();
      LIGHTS.forEach(function (color, i) {
        var circle = [];
        for (var a = 0; a < 24; a++) {
          circle.push([hole.x + i * LIGHT_GAP + Math.cos(a * Math.PI / 12) * BUTTON.r, hole.y + Math.sin(a * Math.PI / 12) * BUTTON.r]);
        }
        trace(ctx, suck(circle, s));
        ctx.fillStyle = color;
        ctx.fill();
      });
      trace(ctx, border);
      ctx.strokeStyle = theme.border;
      ctx.lineWidth = 1;
      ctx.stroke();
      // La ventana se calienta al rozar el disco (`WARP_FRAG_SRC`)
      var heat = range(0.55, 0.96, holePull(0, s)) * 0.75;
      if (heat > 0.01 && sample.radius > 0.5) {
        var glow = ctx.createRadialGradient(hole.x, hole.y, sample.radius * 0.85, hole.x, hole.y, sample.radius * 2.8);
        glow.addColorStop(0, "rgba(255, 184, 92, " + heat.toFixed(3) + ")");
        glow.addColorStop(1, "rgba(255, 128, 31, 0)");
        trace(ctx, border);
        ctx.fillStyle = glow;
        ctx.fill();
      }
    }

    // `BH_FRAG_SRC`, píxel a píxel: horizonte, disco de acreción inclinado, anillo de fotones y destello
    function drawHole(sample) {
      if (sample.radius <= 0.25 || sample.fade <= 0.002) { return; }
      var size = holeLayer.width, half = size / 2, detail = scale * HOLE_DETAIL, radius = Math.max(0.5, sample.radius * detail);
      var data = holePixels.data, ct = Math.cos(-0.22), st = Math.sin(-0.22), spin = sample.spin;
      var exp = Math.exp, sin = Math.sin, pow = Math.pow, max = Math.max;
      for (var row = 0, o = 0; row < size; row++) {
        for (var col = 0; col < size; col++, o += 4) {
          var px = (col + 0.5 - half) / radius, py = (row + 0.5 - half) / radius;
          var sphere = Math.sqrt(px * px + py * py);
          if (sphere > 2.5) { data[o + 3] = 0; continue; }
          var x = px * ct - py * st, y = px * st + py * ct, dy = y / 0.32;
          var disk = Math.sqrt(x * x + dy * dy);
          var spiral = Math.atan2(dy, x) - spin * (2.6 + 2.8 / max(disk, 0.65)) + 3.8 / max(disk, 0.55);
          var filaments = mix(0.45, 1.18,
            (0.5 + 0.5 * sin(spiral * 3 + disk * 7.5 - spin * 4)) * 0.55 +
            (0.5 + 0.5 * sin(spiral * 7 - disk * 11 + spin * 6.5)) * 0.3 +
            (0.5 + 0.5 * sin(spiral * 13 + disk * 16)) * 0.15);
          var band = range(0.95, 1.15, disk) * exp(-pow(max(disk - 1.15, 0) / 0.72, 1.65)) * filaments *
            Math.min(1.55, max(0.52, 1 - 0.42 * x / max(disk, 0.4)));
          var halo = range(0.95, 1.06, sphere) * exp(-pow(max(sphere - 1.06, 0) / 0.32, 1.75)) *
            mix(0.65, 1.15, 0.5 + 0.5 * sin(Math.atan2(y, x) * 5 - spin * 5 + sphere * 9)) *
            mix(0.45, 1.15, Math.abs(y) / max(sphere, 0.1)) * 0.88;
          var behind = 1 - range(0.94, 1.03, sphere);
          band *= mix(1 - behind, 1, range(-0.18, 0.22, y));
          var ring = exp(-pow((sphere - 1.01) / 0.075, 2)) * 1.25;
          var temp = clamp01(1 - (disk - 1.02) / 1.05), hot = range(0.45, 0.95, temp), warm = range(0.05, 0.65, temp);
          var lens = 1 - range(1.02, 1.35, sphere);
          var corona = exp(-sphere * 1.25) * 0.15 * (1 - behind * 0.85);
          var spark = exp(-pow(sphere / 0.85, 2)) * sample.flash * 1.65;
          var red = (mix(0.82, 1, warm) * band + mix(0.98, 1, lens) * halo + ring + 0.95 * corona) * sample.intensity + 0.95 * spark;
          var green = (mix(0.22, mix(0.58, 0.96, hot), warm) * band + mix(0.54, 0.92, lens) * halo + 0.95 * ring + 0.42 * corona) * sample.intensity + 0.97 * spark;
          var blue = (mix(0.05, mix(0.14, 0.84, hot), warm) * band + mix(0.14, 0.72, lens) * halo + 0.82 * ring + 0.12 * corona) * sample.intensity + spark;
          // El original suma luz al fondo; sobre uno claro se quemaría, así que aquí lo cubre
          var alpha = Math.min(1, max(behind * range(0, 0.12, sample.intensity), red, blue));
          var light = 255 / max(alpha, 0.001);
          data[o] = red * light;
          data[o + 1] = green * light;
          data[o + 2] = blue * light;
          data[o + 3] = 255 * alpha * sample.fade;
        }
      }
      holeLayer.getContext("2d").putImageData(holePixels, 0, 0);
      ctx.drawImage(holeLayer, hole.x - half / detail, hole.y - half / detail, size / detail, size / detail);
    }

    function drawClosing(time) {
      var opening = clamp01((time - OPEN_START) / OPEN);
      if (time < CLOSE_START || opening >= 1) {
        drawDock(0, 0, 1);
        drawWindow(0, 0);
      } else if (time < CLOSE_START + CLOSE) {
        var sample = holeSample((time - CLOSE_START) / CLOSE);
        drawDock(0, 0, 1);
        drawSuckedWindow(sample);
        drawHole(sample);
      } else {
        // Ventana nueva: aparece con un zoom corto
        var eased = 1 - Math.pow(1 - opening, 3), zoom = mix(0.94, 1, eased);
        var closed = clamp01((time - CLOSE_START - CLOSE) / 0.2);
        drawDock(0, 0, opening > 0 ? opening : 1 - closed);
        if (opening > 0) {
          ctx.save();
          ctx.globalAlpha = eased;
          ctx.translate(WIN.x + WIN.w / 2, WIN.y + WIN.h / 2);
          ctx.scale(zoom, zoom);
          ctx.translate(-WIN.x - WIN.w / 2, -WIN.y - WIN.h / 2);
          drawWindow(0, 0);
          ctx.restore();
        }
      }
    }

    // --- Genie ------------------------------------------------------------------------------
    function drawWindow(k, j) {
      if (j >= 1) { return; }
      var i, a, b, slices = [], count = 40;
      for (i = 0; i <= count; i++) { slices.push(deformSlice(i / count, k, j)); }

      // Silueta ya deformada, algo menor que la ventana para que no asome por debajo de ella
      var shape = [];
      if (k <= 0) {
        shape = outline(WIN.x + 5, WIN.y + 5, WIN.w - 10, WIN.h - 10, WIN.r);
      } else {
        for (i = 0; i <= count * 2 + 1; i++) {
          var side = i <= count, n = side ? i : count * 2 + 1 - i;
          b = Math.min(n === 0 || n === count ? 10 : 5, slices[n][2] / 3);
          a = n === 0 ? 5 : n === count ? -5 : 0;
          shape.push([slices[n][1] + (side ? b : slices[n][2] - b), slices[n][0] + a]);
        }
      }
      drawShadow([shape], 1 - 0.6 * j);

      if (k <= 0) {
        ctx.drawImage(theme.layer, WIN.x, WIN.y, WIN.w, WIN.h);
        return;
      }
      // Una franja por fila de píxeles, para que los bordes no salgan escalonados
      var rows = theme.layer.height, from = 0, slice = deformSlice(0, k, j), next;
      var edge = Math.round(slice[0] * scale + offsetY), y = edge;
      ctx.save();
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      for (i = 1; i <= rows; i++) {
        next = deformSlice(i / rows, k, j);
        edge = Math.round(next[0] * scale + offsetY);
        for (var top = y, span = edge - top; y < edge; y++) {
          a = (y - top + 0.5) / span;
          b = (i - from) / span;
          var width = mix(slice[2], next[2], a) * scale;
          ctx.drawImage(theme.layer, 0, Math.min(rows - 1, from + (y - top) * b), theme.layer.width, Math.min(rows, Math.max(1, b)),
            mix(slice[1], next[1], a) * scale + offsetX, y, width, 1);
        }
        if (span > 0) { from = i; slice = next; }
      }
      ctx.restore();
    }

    function drawDock(open, minimized, running) {
      var dock = dockLayout(open);
      fillSquircle(ctx, dock.x, DOCK.y, dock.w, DOCK.h, DOCK.r, theme.dock);
      squircle(ctx, dock.x + 0.5, DOCK.y + 0.5, dock.w - 1, DOCK.h - 1, DOCK.r);
      ctx.strokeStyle = theme.dockBorder;
      ctx.lineWidth = 1;
      ctx.stroke();
      APPS.forEach(function (color, i) {
        fillSquircle(ctx, dock.apps + i * SLOT, iconY, DOCK.icon, DOCK.icon, 24, color);
      });
      // Un punto bajo cada app abierta: `running` es el de la ventana o uno por app
      APPS.forEach(function (color, i) {
        var shown = Array.isArray(running) ? running[i] : i === WINDOW_APP ? running : 0;
        if (!shown) { return; }
        ctx.beginPath();
        ctx.arc(dock.apps + i * SLOT + DOCK.icon / 2, DOCK.y + DOCK.h - 8, 2.6, 0, Math.PI * 2);
        ctx.fillStyle = "rgba(" + theme.dot + ", " + 0.8 * shown + ")";
        ctx.fill();
      });
      ctx.fillStyle = theme.separator;
      ctx.fillRect(dock.slot - (DOCK.gap + SEPARATOR) / 2 - 0.75, iconY + 6, 1.5, DOCK.icon - 12);
      if (minimized > 0) {
        ctx.drawImage(theme.layer, target.x, target.y, target.w, target.h);
        // Insignia de la app, en la esquina de la miniatura
        ctx.globalAlpha = minimized;
        fillSquircle(ctx, target.x + target.w - 19, target.y + target.h - 15, 22, 22, 8, APPS[WINDOW_APP]);
        ctx.globalAlpha = 1;
      }
      if (trash.complete && trash.naturalWidth) {
        ctx.drawImage(trash, dock.trash, iconY, DOCK.icon, DOCK.icon);
      }
    }

    function drawWallpaper() {
      ctx.save();
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.fillStyle = theme.wallpaper;
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.restore();
    }

    // --- Modo oscuro ------------------------------------------------------------------------
    function drawDesktop(which) {
      theme = which;
      drawWallpaper();
      drawDock(0, 0, 1);
      drawWindow(0, 0);
    }

    // El escritorio nuevo se descubre en un círculo sobre la imagen del anterior
    function drawThemeChange(time) {
      var back = time >= LIGHT_START;
      var progress = clamp01((time - (back ? LIGHT_START : DARK_START)) / REVEAL);
      if (progress <= 0 || progress >= 1) {
        drawDesktop(progress >= 1 !== back ? DARK : LIGHT);
        return;
      }
      drawDesktop(back ? DARK : LIGHT);
      // Hasta la esquina más lejana del lienzo, que puede ser mayor que la escena
      var farX = Math.max(SWITCH.x + offsetX / scale, (canvas.width - offsetX) / scale - SWITCH.x);
      var farY = Math.max(SWITCH.y + offsetY / scale, (canvas.height - offsetY) / scale - SWITCH.y);
      ctx.save();
      ctx.beginPath();
      ctx.arc(SWITCH.x, SWITCH.y, Math.hypot(farX, farY) * smoothstep(progress), 0, Math.PI * 2);
      ctx.clip();
      drawDesktop(back ? LIGHT : DARK);
      ctx.restore();
    }

    function draw(time) {
      ctx.setTransform(scale, 0, 0, scale, offsetX, offsetY);
      ctx.imageSmoothingQuality = "high";
      if (darkMode) {
        drawThemeChange(time);
        return;
      }
      drawWallpaper();
      if (blackHole) {
        drawClosing(time);
        return;
      }
      if (canopy) {
        drawDock(0, 0, 0);
        canopy.draw(time, lang, leave);
        return;
      }
      if (panes) {
        panes.draw(time);
        if (leave > 0) {
          // Al parar a medias, las ventanas en su sitio aparecen encima
          ctx.save();
          ctx.globalAlpha = leave;
          drawWallpaper();
          panes.draw(0);
          ctx.restore();
        }
        return;
      }
      var kj = [0, 0], minimized = 0;
      if (time >= MIN_START && time < MAX_START) {
        kj = computeKj(clamp01((time - MIN_START) / MOVE), true);
        minimized = clamp01((time - MIN_START - MOVE) / 0.12 + (time >= MIN_START + MOVE ? 0.01 : 0));
      } else if (time >= MAX_START) {
        kj = computeKj(clamp01((time - MAX_START) / MOVE), false);
      }
      // El hueco se abre al empezar a minimizar y se cierra cuando la ventana ya ha salido
      var open = smoothstep((time - MIN_START) / SLOT_MOVE) - smoothstep((time - MAX_START - MOVE) / SLOT_MOVE);
      drawDock(open, minimized, 1);
      drawWindow(kj[0], kj[1]);
    }

    // Lo que se ve con el efecto parado: la ventana abierta o, en Canopy, la barra recogida
    var REST = canopy ? canopy.rest : 0;
    var time = REST, last = 0, frame = 0, playing = false, visible = true;
    var leave = 0; // salida anticipada (0-1) de los efectos largos, que no esperan a su final

    function tick(now) {
      frame = 0;
      // En un equipo lento se saltan fotogramas, pero el efecto dura lo mismo
      var passed = last ? Math.min(0.4, (now - last) / 1000) : 0;
      last = now;
      // Al parar a medias, termina el efecto en vez de dar un salto
      var done = false;
      if (panes && !playing && time >= BUSY_START && time < BUSY_END) {
        leave = Math.min(1, leave + passed / 0.25);
        done = leave >= 1;
      } else if (!canopy || playing) {
        time += passed;
        done = !playing && (time < BUSY_START || time >= BUSY_END);
      } else if (time >= canopy.split) {
        // Canopy se cierra y vuelve a abrirse recogido
        leave += passed / 0.15;
        if (leave >= 1) { time = canopy.start; leave = 0; }
      } else {
        time += passed;
        done = time >= REST;
      }
      if (done) {
        time = REST;
        leave = last = 0;
        draw(time);
        return;
      }
      time %= LOOP;
      draw(time);
      schedule();
    }
    function schedule() {
      if (!frame && visible && (playing || time !== REST)) { frame = requestAnimationFrame(tick); }
    }

    function resize() {
      var width = canvas.clientWidth, height = canvas.clientHeight;
      if (!width || !height) { return; }
      // Siempre al doble: al reducirlo, el navegador suaviza los bordes del embudo
      var dpr = 2;
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(height * dpr);
      scale = Math.min(canvas.width / SCENE_W, canvas.height / SCENE_H);
      offsetX = (canvas.width - SCENE_W * scale) / 2;
      offsetY = (canvas.height - SCENE_H * scale) / 2;
      if (blackHole) {
        // El disco llega a 2,5 radios, y el radio crece hasta un 8 % al tragar
        holeLayer.width = holeLayer.height = Math.ceil(BUTTON.r * 1.08 * 2.5 * scale * HOLE_DETAIL) * 2;
        holePixels = holeLayer.getContext("2d").createImageData(holeLayer.width, holeLayer.height);
      }
      shadowLayer.width = Math.ceil(canvas.width * SHADOW_SCALE);
      shadowLayer.height = Math.ceil(canvas.height * SHADOW_SCALE);
      (scripted ? [] : darkMode ? [LIGHT, DARK] : [LIGHT]).forEach(function (which) {
        theme = which;
        theme.layer.width = Math.ceil(WIN.w * scale);
        theme.layer.height = Math.ceil(WIN.h * scale);
        var layer = theme.layer.getContext("2d");
        layer.scale(theme.layer.width / WIN.w, theme.layer.height / WIN.h);
        paintWindow(layer);
      });
      theme = LIGHT;
      draw(time);
    }

    // Parado y fuera de la pantalla no hay nada que terminar: queda ya en reposo
    function settle() {
      if (playing || visible || time === REST) { return; }
      time = REST;
      draw(time);
    }

    windowDemos.set(canvas, function (value) {
      playing = value;
      leave = 0;
      last = 0;
      settle();
      schedule();
    });
    trash.addEventListener("load", function () { draw(time); });
    if (canopy) {
      // Parado también muestra texto: se repinta al cambiar de idioma o al llegar la tipografía
      new MutationObserver(function () { draw(time); }).observe(root, { attributes: true, attributeFilter: ["lang"] });
      if (document.fonts) { document.fonts.addEventListener("loadingdone", function () { draw(time); }); }
    }
    trash.src = canvas.getAttribute("data-demo-trash");
    if ("IntersectionObserver" in window) {
      new IntersectionObserver(function (entries) {
        visible = entries[entries.length - 1].isIntersecting;
        last = 0;
        settle();
        schedule();
      }).observe(canvas);
    }
    if ("ResizeObserver" in window) {
      new ResizeObserver(resize).observe(canvas);
    } else {
      window.addEventListener("resize", resize);
    }
    resize();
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
        slide.classList.toggle("is-active", active);
        slide.setAttribute("aria-current", active ? "true" : "false");
        slide.setAttribute("aria-hidden", active ? "false" : "true");
        slide.setAttribute("tabindex", active ? "0" : "-1");
        slide.toggleAttribute("inert", !active);
        setDemoPlaying(slide, active && !reduce);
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
  document.querySelectorAll("[data-window-demo]").forEach(initWindowDemo);
  initCarousels();
  initBranchesShowcase();
  initFaqAccordion();
  onScroll();
})();
