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
      "intro.text": "Un compositor Wayland propio escrito en Rust. Una barra superior con menú global. Un Dock que se siente en casa. <span>Todo lo que amas del Mac, sobre un stack abierto, modular y controlado por ti.</span>",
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
      "br.carousel.previous": "Función anterior de Branches",
      "br.carousel.next": "Siguiente función de Branches",
      "br.carousel.go.split": "Ir a vista dividida",
      "br.carousel.go.columns": "Ir a Columnas Miller",
      "br.carousel.go.gallery": "Ir a galería",
      "br.carousel.go.tags": "Ir a etiquetas de color",
      "br.carousel.go.quicklook": "Ir a Quick Look",
      "br.carousel.go.livetext": "Ir a Texto en vivo",
      "br.carousel.go.terminal": "Ir a terminal integrada",
      "br.slide.split.title": "Vista dividida",
      "br.slide.split.text": "Trabaja con dos ubicaciones lado a lado en una misma ventana.",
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
      "br.text": "Vista dividida, Columnas Miller, galería, etiquetas de color, Quick Look, Texto en vivo, Malus Link y terminal integrada que sigue automáticamente tu carpeta.",
      "ap.tag": "Solo en Malus",
      "ap.slide.snap.title": "Snap Layouts y auto-tiling",
      "ap.slide.snap.text": "Organiza ventanas en cuadrículas y mosaicos, también en varios monitores.",
      "ap.slide.split.title": "Vista dividida real",
      "ap.slide.split.text": "Dos ubicaciones lado a lado en una sola ventana, algo que Finder no ofrece.",
      "ap.slide.terminal.title": "Terminal que te sigue",
      "ap.slide.terminal.text": "La terminal integrada cambia de carpeta contigo, sin salir del explorador.",
      "ap.eyebrow": "Ajustes del Sistema", "ap.title": "Tu escritorio.<br>A tu manera.",
      "ap.text": "Personalización profunda, Snap Layouts, vista dividida y una terminal que te sigue: lo que macOS no te deja hacer.",
      "ap.carousel.label": "Opciones de aspecto",
      "ap.carousel.previous": "Opción de aspecto anterior",
      "ap.carousel.next": "Siguiente opción de aspecto",
      "ap.carousel.go.theme": "Ir a tema adaptable",
      "ap.carousel.go.accent": "Ir a color de acento",
      "ap.carousel.go.sidebar": "Ir a tintado de sidebar",
      "ap.carousel.go.glass": "Ir a opacidad Liquid Glass",
      "ap.carousel.go.icons": "Ir a estilos de iconos",
      "ap.carousel.go.corners": "Ir a curvatura de ventanas y escritorio",
      "ap.carousel.go.buttons": "Ir a posición de botones de ventana",
      "ap.slide.theme.title": "Tema adaptable",
      "ap.slide.theme.text": "Elige un tema claro, oscuro o automático.",
      "ap.slide.accent.title": "Color de acento",
      "ap.slide.accent.text": "Personaliza el color de acento de tu escritorio.",
      "ap.slide.sidebar.title": "Tintado de sidebar",
      "ap.slide.sidebar.text": "Aplica el color de acento seleccionado a la barra lateral.",
      "ap.slide.glass.title": "Opacidad Liquid Glass",
      "ap.slide.glass.text": "Ajusta la transparencia de las superficies Liquid Glass.",
      "ap.slide.icons.title": "Estilos de iconos",
      "ap.slide.icons.text": "Cambia el estilo de los iconos y aplica el cambio al instante.",
      "ap.slide.corners.title": "Curvatura de ventanas y escritorio",
      "ap.slide.corners.text": "Ajusta por separado el radio de las esquinas de las ventanas y del escritorio.",
      "ap.slide.buttons.title": "Posición de los botones de ventana",
      "ap.slide.buttons.text": "Mueve los botones de cerrar, minimizar y maximizar al lado que prefieras.",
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
      "intro.text": "A Wayland compositor of its own, written in Rust. A top bar with a global menu. A Dock that feels like home. <span>Everything you love about the Mac, on an open, modular stack you control.</span>",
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
      "br.carousel.previous": "Previous Branches feature",
      "br.carousel.next": "Next Branches feature",
      "br.carousel.go.split": "Go to split view",
      "br.carousel.go.columns": "Go to Miller columns",
      "br.carousel.go.gallery": "Go to gallery",
      "br.carousel.go.tags": "Go to color tags",
      "br.carousel.go.quicklook": "Go to Quick Look",
      "br.carousel.go.livetext": "Go to Live Text",
      "br.carousel.go.terminal": "Go to integrated terminal",
      "br.slide.split.title": "Split view",
      "br.slide.split.text": "Work with two locations side by side in one window.",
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
      "br.text": "Split view, Miller columns, gallery, color tags, Liquid Glass Quick Look, Live Text, Malus Link and an integrated terminal that automatically follows your folder.",
      "ap.tag": "Only in Malus",
      "ap.slide.snap.title": "Snap Layouts and auto-tiling",
      "ap.slide.snap.text": "Arrange windows into grids and tiles, across multiple monitors too.",
      "ap.slide.split.title": "True split view",
      "ap.slide.split.text": "Two locations side by side in one window, something Finder doesn't offer.",
      "ap.slide.terminal.title": "A terminal that follows you",
      "ap.slide.terminal.text": "The built-in terminal changes folder with you, without leaving the file manager.",
      "ap.eyebrow": "System Settings", "ap.title": "Your desktop.<br>Your way.",
      "ap.text": "Deep customization, Snap Layouts, split view and a terminal that follows you: what macOS won't let you do.",
      "ap.carousel.label": "Appearance options",
      "ap.carousel.previous": "Previous appearance option",
      "ap.carousel.next": "Next appearance option",
      "ap.carousel.go.theme": "Go to adaptive theme",
      "ap.carousel.go.accent": "Go to accent color",
      "ap.carousel.go.sidebar": "Go to sidebar tint",
      "ap.carousel.go.glass": "Go to Liquid Glass opacity",
      "ap.carousel.go.icons": "Go to icon styles",
      "ap.carousel.go.corners": "Go to window and desktop corner radius",
      "ap.carousel.go.buttons": "Go to window button placement",
      "ap.slide.theme.title": "Adaptive theme",
      "ap.slide.theme.text": "Choose a light, dark or automatic theme.",
      "ap.slide.accent.title": "Accent color",
      "ap.slide.accent.text": "Personalize your desktop's accent color.",
      "ap.slide.sidebar.title": "Sidebar tint",
      "ap.slide.sidebar.text": "Apply the selected accent color to the sidebar.",
      "ap.slide.glass.title": "Liquid Glass opacity",
      "ap.slide.glass.text": "Adjust the transparency of Liquid Glass surfaces.",
      "ap.slide.icons.title": "Icon styles",
      "ap.slide.icons.text": "Change the icon style and apply it instantly.",
      "ap.slide.corners.title": "Window and desktop corner radius",
      "ap.slide.corners.text": "Adjust the corner radius of windows and the desktop independently.",
      "ap.slide.buttons.title": "Window button placement",
      "ap.slide.buttons.text": "Move the close, minimize and maximize buttons to your preferred side.",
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

  // Barra local adaptativa (oscura sobre secciones negras) y escala del hero
  var localnav = document.getElementById("localnav");
  var heroMedia = document.getElementById("heroMedia");
  var darkSections = document.querySelectorAll(".hero, .intro, .perf, .install");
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
  document.addEventListener("keydown", function (e) {
    if (e.key === "Escape") {
      closeLightbox();
      setMobileMenu(false);
    }
  });

  applyLang();
  initCarousels();
  onScroll();
})();
