#!/usr/bin/env python3
"""Sincroniza atributos accesibles en site/index.html y genera site/en/index.html
con contenido, metadatos Open Graph/Twitter y JSON-LD pre-renderizados en inglés
para indexación bilingüe con hreflang en motores de búsqueda."""

from __future__ import annotations

import html
import json
import re
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SITE = ROOT / "site"
SRC_HTML = SITE / "index.html"
SCRIPT_JS = SITE / "script.js"
OUT_EN = SITE / "en" / "index.html"

BASE_URL = "https://chanovera-developer.github.io/malus-de/"
EN_URL = f"{BASE_URL}en/"

VOID_TAGS = {
    "area", "base", "br", "col", "embed", "hr", "img", "input",
    "link", "meta", "param", "source", "track", "wbr",
}


def strip_tags(fragment: str) -> str:
    text = re.sub(r"<[^>]+>", "", fragment)
    return html.unescape(re.sub(r"\s+", " ", text)).strip()


def extract_translations(js_text: str) -> dict[str, dict[str, str]]:
    """Extrae los diccionarios T.es y T.en desde site/script.js."""
    result: dict[str, dict[str, str]] = {}
    for lang in ("es", "en"):
        m = re.search(rf"\b{lang}\s*:\s*\{{", js_text)
        if not m:
            raise RuntimeError(f"No se encontró el bloque '{lang}' en {SCRIPT_JS}")
        pos = m.end() - 1
        depth = 0
        in_str = False
        esc = False
        end = None
        for i in range(pos, len(js_text)):
            ch = js_text[i]
            if in_str:
                if esc:
                    esc = False
                elif ch == "\\":
                    esc = True
                elif ch == '"':
                    in_str = False
            else:
                if ch == '"':
                    in_str = True
                elif ch == "{":
                    depth += 1
                elif ch == "}":
                    depth -= 1
                    if depth == 0:
                        end = i + 1
                        break
        if end is None:
            raise RuntimeError(f"Bloque '{lang}' sin cierre en {SCRIPT_JS}")
        block = js_text[pos:end]
        # Eliminar comas finales antes de } por si existieran
        block = re.sub(r",\s*}", "}", block)
        result[lang] = json.loads(block)
    return result


def line_offsets(text: str) -> list[int]:
    offs = [0]
    for line in text.splitlines(keepends=True):
        offs.append(offs[-1] + len(line))
    return offs


def apply_i18n_to_html(src: str, tmap: dict[str, str], translate_inner: bool) -> str:
    """Aplica data-i18n-aria-label, data-i18n-alt y (opcionalmente) data-i18n."""
    offs = line_offsets(src)
    edits: list[tuple[int, int, str]] = []

    class Collector(HTMLParser):
        def __init__(self) -> None:
            super().__init__(convert_charrefs=False)
            self.stack: list[tuple[str, str | None, int]] = []

        def cur_offset(self) -> int:
            line, col = self.getpos()
            return offs[line - 1] + col

        def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
            start = self.cur_offset()
            raw = self.get_starttag_text()
            assert raw is not None
            end = start + len(raw)
            attr_dict = dict(attrs)
            new_raw = raw

            aria_key = attr_dict.get("data-i18n-aria-label")
            if aria_key and aria_key in tmap:
                val = html.escape(tmap[aria_key], quote=True)
                if re.search(r'(?<!-)\baria-label="[^"]*"', new_raw):
                    new_raw = re.sub(r'(?<!-)\baria-label="[^"]*"', f'aria-label="{val}"', new_raw, count=1)
                else:
                    new_raw = new_raw[:-1] + f' aria-label="{val}">'

            alt_key = attr_dict.get("data-i18n-alt")
            if translate_inner and alt_key and alt_key in tmap:
                val = html.escape(tmap[alt_key], quote=True)
                if re.search(r'(?<!-)\balt="[^"]*"', new_raw):
                    new_raw = re.sub(r'(?<!-)\balt="[^"]*"', f'alt="{val}"', new_raw, count=1)
                else:
                    new_raw = new_raw[:-1] + f' alt="{val}">'

            if new_raw != raw:
                edits.append((start, end, new_raw))

            if tag not in VOID_TAGS:
                i18n_key = attr_dict.get("data-i18n") if translate_inner else None
                self.stack.append((tag, i18n_key, end))

        def handle_endtag(self, tag: str) -> None:
            end_start = self.cur_offset()
            while self.stack:
                open_tag, i18n_key, content_start = self.stack.pop()
                if open_tag == tag:
                    if i18n_key and i18n_key in tmap:
                        edits.append((content_start, end_start, tmap[i18n_key]))
                    break

    Collector().feed(src)

    # Resolver ediciones no solapadas de atrás hacia adelante; si un padre con data-i18n
    # envuelve hijos, quedarnos con la edición más externa para innerHTML.
    edits.sort(key=lambda e: (e[0], -(e[1] - e[0])))
    filtered: list[tuple[int, int, str]] = []
    last_end = -1
    for s, e, rep in edits:
        if s >= last_end:
            filtered.append((s, e, rep))
            last_end = e

    out = src
    for s, e, rep in reversed(filtered):
        out = out[:s] + rep + out[e:]
    return out


def build_en_jsonld(en: dict[str, str]) -> str:
    faqs = []
    for i in range(1, 6):
        faqs.append({
            "@type": "Question",
            "name": strip_tags(en[f"faq.q{i}"]),
            "acceptedAnswer": {
                "@type": "Answer",
                "text": strip_tags(en[f"faq.a{i}"]),
            },
        })
    graph = {
        "@context": "https://schema.org",
        "@graph": [
            {
                "@type": "WebSite",
                "name": "Malus DE",
                "url": BASE_URL,
                "inLanguage": ["es", "en"],
            },
            {
                "@type": "SoftwareApplication",
                "name": "Malus DE",
                "alternateName": "Malus Desktop Environment",
                "applicationCategory": "DesktopEnvironment",
                "operatingSystem": "Linux (Wayland)",
                "softwareVersion": "0.2.0-beta.1",
                "description": (
                    "Free (GPL-3.0) macOS-style desktop environment for Linux built in Rust "
                    "on Wayland (Smithay), featuring GPU Liquid Glass, Branches file manager, "
                    "floating Dock, global menu, and Canopy search."
                ),
                "url": EN_URL,
                "downloadUrl": "https://github.com/chanovera-developer/malus-de",
                "codeRepository": "https://github.com/chanovera-developer/malus-de",
                "license": "https://www.gnu.org/licenses/gpl-3.0.html",
                "isAccessibleForFree": True,
                "inLanguage": "en",
                "screenshot": f"{BASE_URL}assets/og-cover.jpg",
                "author": {
                    "@type": "Person",
                    "name": "chanovera-developer",
                    "url": "https://github.com/chanovera-developer",
                },
                "offers": {
                    "@type": "Offer",
                    "price": "0",
                    "priceCurrency": "USD",
                },
            },
            {
                "@type": "FAQPage",
                "mainEntity": faqs,
            },
        ],
    }
    formatted = json.dumps(graph, ensure_ascii=False, indent=2)
    indented = "\n".join("  " + line for line in formatted.splitlines())
    return f'<script type="application/ld+json">\n{indented}\n  </script>'


# aria-label/alt que no se traducen, o que main() cambia aparte (el conmutador de idioma)
SAME_IN_BOTH = {"Global", "Malus DE", "Switch to English"}


def check_translatable(src: str) -> None:
    """Falla si un aria-label o alt no tiene clave: saldría en español en la página inglesa."""
    missing: list[str] = []

    class Checker(HTMLParser):
        def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
            attr_dict = dict(attrs)
            for attr in ("aria-label", "alt"):
                value = attr_dict.get(attr)
                if value and value not in SAME_IN_BOTH and f"data-i18n-{attr}" not in attr_dict:
                    missing.append(f'línea {self.getpos()[0]}: <{tag} {attr}="{value}">')

    Checker().feed(src)
    if missing:
        raise RuntimeError(f"Sin clave data-i18n en {SRC_HTML}:\n  " + "\n  ".join(missing))


def sub_once(pattern: str, replacement: str, text: str) -> str:
    """Sustituye la única aparición de `pattern`. Cada espacio admite saltos de línea, para que
    reformatear el HTML no deje partes sin traducir sin avisar."""
    out, count = re.subn(pattern.replace(" ", r"\s+"), lambda _: replacement, text, flags=re.S)
    if count != 1:
        raise RuntimeError(f"Se esperaba 1 coincidencia y hay {count}: {pattern}")
    return out


def set_meta(text: str, attr: str, name: str, value: str) -> str:
    return sub_once(
        rf'<meta {attr}="{re.escape(name)}" content="[^"]*">',
        f'<meta {attr}="{name}" content="{html.escape(value, quote=True)}">',
        text,
    )


def main() -> None:
    translations = extract_translations(SCRIPT_JS.read_text(encoding="utf-8"))
    es = translations["es"]
    en = translations["en"]

    # 1. Asegurar aria-label estáticos en site/index.html para cero-JS y accesibilidad
    es_src = SRC_HTML.read_text(encoding="utf-8")
    check_translatable(es_src)
    es_synced = apply_i18n_to_html(es_src, es, translate_inner=False)

    # 2. Generar site/en/index.html completamente traducido
    en_html = apply_i18n_to_html(es_synced, en, translate_inner=True)

    # Idioma y metadatos SEO en inglés
    en_html = sub_once('<html lang="es">', '<html lang="en">', en_html)
    en_html = sub_once(r"<title>.*?</title>", f"<title>{html.escape(en['meta.title'])}</title>", en_html)
    en_html = sub_once(
        f'<link rel="canonical" href="{re.escape(BASE_URL)}">',
        f'<link rel="canonical" href="{EN_URL}">',
        en_html,
    )
    en_og_title = "Malus DE — Free macOS-style Desktop Environment for Linux"
    en_og_desc = (
        "Free (GPL-3.0) reimplementation of the macOS desktop on Wayland and Rust: "
        "GPU Liquid Glass, Branches file manager, floating Dock, and global menu."
    )
    en_og_alt = "Malus DE — Free macOS-style desktop environment for Linux on Wayland and Rust"
    for attr, name, value in (
        ("name", "description", en["meta.desc"]),
        ("property", "og:locale", "en_US"),
        ("property", "og:locale:alternate", "es_ES"),
        ("property", "og:url", EN_URL),
        ("property", "og:title", en_og_title),
        ("property", "og:description", en_og_desc),
        ("property", "og:image:alt", en_og_alt),
        ("name", "twitter:title", en_og_title),
        ("name", "twitter:description", en_og_desc),
        ("name", "twitter:image:alt", en_og_alt),
    ):
        en_html = set_meta(en_html, attr, name, value)

    # JSON-LD en inglés
    en_html = sub_once(
        r'<script type="application/ld\+json">.*?</script>', build_en_jsonld(en), en_html
    )

    # Rutas relativas para subdirectorio site/en/
    for attr in (
        'href="favicon.svg"',
        'href="favicon-48.png"',
        'href="apple-touch-icon.png"',
        'href="style.css"',
        'src="script.js"',
        'src="branches.js"',
    ):
        en_html = en_html.replace(attr, attr.replace('="', '="../'))

    en_html = en_html.replace('src="assets/', 'src="../assets/')
    en_html = en_html.replace('data-animated-src="assets/', 'data-animated-src="../assets/')
    en_html = en_html.replace('data-demo-trash="assets/', 'data-demo-trash="../assets/')

    # Conmutador de idioma apuntando de vuelta a la versión en español
    en_html = sub_once(
        '<a id="lang" class="gn-lang" href="en/" hreflang="en" lang="en" aria-label="Switch to English">EN</a>',
        '<a id="lang" class="gn-lang" href="../" hreflang="es" lang="es" aria-label="Cambiar a español">ES</a>',
        en_html,
    )

    # Se escribe solo si todo ha ido bien
    if es_synced != es_src:
        SRC_HTML.write_text(es_synced, encoding="utf-8")
    OUT_EN.parent.mkdir(parents=True, exist_ok=True)
    OUT_EN.write_text(en_html, encoding="utf-8")
    print(f"OK: {SRC_HTML.relative_to(ROOT)} sincronizado y {OUT_EN.relative_to(ROOT)} generado ({len(en_html)} bytes).")


if __name__ == "__main__":
    main()
