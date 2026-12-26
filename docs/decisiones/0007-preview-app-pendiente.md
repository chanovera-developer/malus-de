# ADR 0007: Vista Previa (`malus-de-preview`)

## Estado
Implementado (`2026-12-26`), a falta de usarlo en la sesión real. El plan original (`2026-11-18`) proponía una sola app para Quick Look y Vista Previa, con vídeo incluido. Se cambió: ver [Decisiones](#2-decisiones).

---

## 1. Qué es
Una aplicación propia que hace el papel de Vista Previa de macOS: abre casi cualquier documento, permite anotarlo, firmarlo y rellenarlo, y une páginas de fuentes distintas en un PDF.

- **Crate:** [`crates/preview`](../../crates/preview/Cargo.toml). La biblioteca `preview_core` lee, dibuja y guarda sin necesitar ventana; el binario `malus-de-preview` es la interfaz.
- **App ID y nombre en D-Bus:** `dev.malus.Preview`. Un solo proceso con varias ventanas.
- **Sin archivo:** abre el panel Abrir, como en macOS.

## 2. Decisiones

| Decisión | Motivo |
| :--- | :--- |
| Quick Look sigue en Branches | Tiene que abrirse al instante y con otra interfaz. Se quitó el puente D-Bus que intentaba delegar en `dev.malus.Preview`: ahora ese nombre existe, pero no atiende ese método, y cada vista rápida habría esperado hasta 150 ms. |
| Sin vídeo ni audio | Fuera del alcance pedido. |
| Poppler, Little CMS y gexiv2 se cargan en marcha | No hacen falta paquetes de desarrollo para compilar. Sin Poppler no se abren los PDF; sin las otras dos solo faltan datos en el inspector y los perfiles de color. |
| Los PDF se leen con Poppler y se escriben con `lopdf` | Poppler no sabe unir documentos ni reordenar páginas. |
| Los modelos 3D se dibujan con un motor propio, en la CPU | No obliga a llevar otro motor gráfico ni compite con el compositor por la GPU. |
| Predeterminada solo donde no hay otra elegida | `setup_default_mime_applications` rellena los huecos de `mimeapps.list` para PDF, imágenes y modelos. Los textos y los documentos de oficina se abren, pero no se le quitan a su editor. |

## 3. Formatos

| Grupo | Formatos |
| :--- | :--- |
| PDF | PDF, y PDF de Illustrator. PostScript y EPS con Ghostscript (macOS dejó de abrirlos en Ventura). |
| Imágenes | PNG, APNG, JPEG, GIF, WebP, TIFF, BMP, ICO, HEIC, AVIF, JPEG XL, JPEG 2000, PSD, OpenEXR, HDR, TGA, PICT, DDS, FITS, SVG, ICNS y otros menos comunes. |
| RAW | DNG, CR2, CR3, NEF, ARW, RAF, ORF, RW2, PEF, SRW, X3F y otros. |
| 3D | USD, USDA, USDC, USDZ, PLY, STL, Alembic, glTF, GLB, OBJ, MaterialX, OpenVDB, COLLADA y `.splat`. |
| Documentos | Texto y código, Markdown, CSV, HTML, RTF, DOCX, ODT, XLSX, ODS, PPTX, ODP, EPUB, y Pages, Numbers y Keynote (la vista previa que llevan dentro). DOC, XLS y PPT con LibreOffice. |

La lista completa de extensiones está en [`formats.rs`](../../crates/preview/src/formats.rs). Los formatos 3D que `shared-mime-info` no conoce se declaran en [`data/mime/dev.malus.Preview.xml`](../../data/mime/dev.malus.Preview.xml).

## 4. Integración

- **Compositor:** es una app normal, con la barra lateral de cristal. Al ocultarla, GTK declara opaca toda la ventana y el compositor deja de pintar el desenfoque y el filo (`is_preview_without_sidebar`). No recuerda el tamaño: cada ventana toma el de su documento.
- **Dock y Canopy:** nombre traducido e icono propio.
- **Instalación:** [`install-session.sh`](../../scripts/install-session.sh), [`automate-install.sh`](../../automate-install.sh) y [`nix/package.nix`](../../nix/package.nix).

## 5. Diferencias con macOS

- **Quitar el fondo** separa por color y bordes, sin aprendizaje automático: funciona con fondos lisos y falla con los complicados.
- **Al exportar** no hay PDF/A, PDF/X-3 ni PDF optimizado para la web.
- **Importar del teléfono o la cámara** requiere que estén montados con GVfs, y escanear, `scanimage`.
- **Sin herramientas de escritura ni dictado.**
- **No se abren** FlashPix ni WMF, los glTF comprimidos con Draco ni los Alembic en HDF5.
- **Los modelos 3D** se guardan como archivo nuevo.

## 6. Por probar

- Arrastrar miniaturas para reordenar páginas o unir documentos: el entorno de pruebas (Broadway) se cierra con cualquier arrastre de GTK.
- En la sesión real: menú global, cristal, esquinas, impresión, escáner y teléfono.
- Archivos CR2 y `.splat` reales.
