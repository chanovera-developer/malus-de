(function () {
  "use strict";

  var T = {
    es: {
      "nav.overview": "Resumen", "nav.highlights": "Destacados", "nav.branches": "Branches", "nav.features": "Funciones",
      "nav.install": "Instalar", "nav.roadmap": "Progreso", "nav.specs": "Especificaciones", "nav.get": "Instalar",
      "hero.eyebrow": "Prototipo en desarrollo activo",
      "hero.sub": "El escritorio de macOS.<br>Libre. Para Linux.",
      "hero.install": "Instalar", "hero.repo": "Ver en GitHub",
      "intro.text": "Un compositor Wayland propio escrito en Rust. Una barra superior con menú global. Un Dock que se siente en casa. <span>Todo lo que amas del Mac, sobre un stack abierto, modular y controlado por ti.</span>",
      "hl.title": "Hecho para impresionar.<br>Acelerado por GPU.",
      "hl.genie.eyebrow": "Efecto Genie", "hl.genie.title": "Minimiza con magia.",
      "hl.genie.text": "Las ventanas se deforman con física no lineal hacia el Dock, igual que siempre debió ser.",
      "hl.bh.eyebrow": "Black Hole", "hl.bh.title": "Cerrar nunca fue tan dramático.",
      "hl.dark.eyebrow": "Modo oscuro", "hl.dark.title": "Del día a la noche, sin parpadeos.",
      "hl.canopy.eyebrow": "Canopy", "hl.canopy.title": "Encuéntralo todo. Al instante.",
      "hl.canopy.text": "Apps, archivos, carpetas, calculadora y portapapeles en un solo buscador universal.",
      "perf.title": "Rust de punta a punta.<br><span class=\"grad\">Rápido por naturaleza.</span>",
      "perf.s1": "crates especializados en un monorepo",
      "perf.s2": "de GPU en reposo con idle sleeping DRM/KMS",
      "perf.s3": "animaciones fluidas a la tasa de tu pantalla",
      "perf.s4": "esquinas squircle reales en cada ventana",
      "br.eyebrow": "Branches", "br.title": "Tus archivos.<br>Como en un Finder.",
      "br.text": "Vista dividida, Columnas Miller, galería, etiquetas de color, Quick Look Liquid Glass y Texto en vivo para copiar texto directamente desde imágenes.",
      "ap.eyebrow": "Ajustes del Sistema", "ap.title": "Tu escritorio.<br>A tu manera.",
      "ap.text": "Tema claro, oscuro o automático, color de acento, opacidad Liquid Glass y estilos de iconos que se aplican en tiempo real.",
      "ft.title": "Todo lo que esperas.<br>Y un poco más.",
      "ft.1.t": "Compositor Wayland", "ft.1.d": "Smithay, DRM/KMS, XWayland y auto-tiling multi-monitor.",
      "ft.2.t": "Menú global", "ft.2.d": "Menús de aplicación en la barra superior vía D-Bus.",
      "ft.3.t": "Dock flotante", "ft.3.d": "Ampliación, miniaturas de ventanas y Papelera.",
      "ft.4.t": "Centro de Control", "ft.4.d": "Wi-Fi, Bluetooth, sonido, pantallas y Enfoque.",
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
      "rm.3.t": "Gestos, Enfoque y notificaciones enriquecidas",
      "rm.4.t": "Branches, motor GPU, Accesibilidad y Ajustes completos",
      "rm.5.t": "Navegador web nativo estilo Safari",
      "rm.link": "Leer la hoja de ruta completa",
      "final.title": "Pruébalo hoy.", "final.star": "Danos una estrella en GitHub",
      "ft.note": "Malus DE es un prototipo funcional en desarrollo activo. No está pensado como alpha pública ni como reemplazo estable de tu escritorio. Malus DE no está afiliado, asociado ni respaldado por Apple Inc. macOS y Finder son marcas de Apple Inc.",
      "ft.license": "Licencia GPL-3.0 o posterior. Iconos Colloid (GPL-3.0), Phosphor (MIT), cursores macOS (GPL-3.0), fondo por defecto (Pexels License)."
    },
    en: {
      "nav.overview": "Overview", "nav.highlights": "Highlights", "nav.branches": "Branches", "nav.features": "Features",
      "nav.install": "Install", "nav.roadmap": "Progress", "nav.specs": "Specs", "nav.get": "Install",
      "hero.eyebrow": "Prototype under active development",
      "hero.sub": "The macOS desktop.<br>Free. For Linux.",
      "hero.install": "Install", "hero.repo": "View on GitHub",
      "intro.text": "A Wayland compositor of its own, written in Rust. A top bar with a global menu. A Dock that feels like home. <span>Everything you love about the Mac, on an open, modular stack you control.</span>",
      "hl.title": "Built to impress.<br>Powered by the GPU.",
      "hl.genie.eyebrow": "Genie effect", "hl.genie.title": "Minimize with magic.",
      "hl.genie.text": "Windows warp toward the Dock with non-linear physics, just the way it was always meant to be.",
      "hl.bh.eyebrow": "Black Hole", "hl.bh.title": "Closing was never this dramatic.",
      "hl.dark.eyebrow": "Dark Mode", "hl.dark.title": "Day to night, without a flicker.",
      "hl.canopy.eyebrow": "Canopy", "hl.canopy.title": "Find anything. Instantly.",
      "hl.canopy.text": "Apps, files, folders, calculator and clipboard in a single universal search.",
      "perf.title": "Rust, end to end.<br><span class=\"grad\">Fast by nature.</span>",
      "perf.s1": "specialized crates in one monorepo",
      "perf.s2": "GPU usage at idle with DRM/KMS idle sleeping",
      "perf.s3": "smooth animations at your display's refresh rate",
      "perf.s4": "true squircle corners on every window",
      "br.eyebrow": "Branches", "br.title": "Your files.<br>Finder-style.",
      "br.text": "Split view, Miller columns, gallery, color tags, Liquid Glass Quick Look and Live Text to copy text right out of images.",
      "ap.eyebrow": "System Settings", "ap.title": "Your desktop.<br>Your way.",
      "ap.text": "Light, dark or automatic theme, accent color, Liquid Glass opacity and icon styles applied in real time.",
      "ft.title": "Everything you expect.<br>And then some.",
      "ft.1.t": "Wayland compositor", "ft.1.d": "Smithay, DRM/KMS, XWayland and multi-monitor auto-tiling.",
      "ft.2.t": "Global menu", "ft.2.d": "App menus in the top bar over D-Bus.",
      "ft.3.t": "Floating Dock", "ft.3.d": "Magnification, window thumbnails and Trash.",
      "ft.4.t": "Control Center", "ft.4.d": "Wi-Fi, Bluetooth, sound, displays and Focus.",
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
      "rm.3.t": "Gestures, Focus and rich notifications",
      "rm.4.t": "Branches, GPU engine, Accessibility and full Settings",
      "rm.5.t": "Native Safari-style web browser",
      "rm.link": "Read the full roadmap",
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
    document.querySelectorAll("[data-i18n]").forEach(function (el) {
      var v = T[lang][el.getAttribute("data-i18n")];
      if (v !== undefined) { el.innerHTML = v; }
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

  applyLang();
  onScroll();
})();
