//! Qué abre Vista Previa y con qué lector.
//!
//! La lista sale de la guía de Vista Previa de macOS (PDF, imágenes, RAW, Photoshop, iconos y
//! los formatos 3D de macOS 27) y suma lo que allí enseña Vista Rápida: textos, código y
//! documentos de oficina. El vídeo queda fuera a propósito.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Pdf,
    /// PostScript y EPS: macOS los dejó de abrir en Ventura; aquí, si está Ghostscript.
    PostScript,
    /// Imagen que leen gdk-pixbuf/glycin o ffmpeg.
    Image,
    Svg,
    Raw,
    Icns,
    /// Texto, código, registros…
    Text,
    Markdown,
    Csv,
    Html,
    Rtf,
    Docx,
    Odt,
    Xlsx,
    Ods,
    Pptx,
    Odp,
    /// Pages, Numbers y Keynote: llevan dentro una vista previa.
    IWork,
    /// Formatos binarios de Office de antes de 2007: solo con LibreOffice.
    LegacyOffice,
    Epub,
    Model,
}

pub const IMAGE: &[&str] = &[
    "png", "apng", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "tif", "tiff", "bmp", "dib", "ico", "cur", "heic", "heif", "heics",
    "hif", "avif", "avifs", "jxl", "jp2", "j2k", "jpf", "jpx", "jpm", "j2c", "jpc", "jls", "psd", "psb", "exr", "hdr", "pic", "rad", "tga",
    "targa", "vda", "icb", "vst", "sgi", "rgb", "rgba", "bw", "pict", "pct", "pntg", "mac", "qtif", "qti", "qif", "xbm", "xpm", "xwd",
    "pcx", "dcx", "ppm", "pgm", "pbm", "pnm", "pam", "pfm", "phm", "dds", "ras", "sun", "fits", "fit", "fts", "dpx", "cin", "qoi", "pcd", "wbmp",
    "fax", "g3", "ptx", "pix", "als", "cri", "pgx", "mpo", "gem", "xface",
];
pub const RAW: &[&str] = &[
    "dng", "cr2", "cr3", "crw", "nef", "nrw", "arw", "sr2", "srf", "raf", "orf", "ori", "rw2", "rwl", "raw", "pef", "srw", "x3f", "3fr",
    "erf", "mrw", "mos", "mef", "iiq", "kdc", "dcr", "k25", "gpr", "cap",
];
pub const MODEL: &[&str] = &[
    "usd", "usda", "usdc", "usdz", "ply", "stl", "abc", "gltf", "glb", "obj", "mtlx", "vdb", "dae", "splat",
];
pub const TEXT: &[&str] = &[
    "txt", "text", "log", "rs", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "m", "mm", "swift", "kt", "kts", "java", "js", "mjs", "cjs",
    "ts", "tsx", "jsx", "vue", "svelte", "css", "scss", "sass", "less", "py", "rb", "php", "pl", "pm", "lua", "go", "zig", "hs", "ml",
    "ex", "exs", "erl", "clj", "scala", "dart", "r", "jl", "sh", "bash", "zsh", "fish", "ps1", "bat", "cmd", "json", "jsonc", "json5",
    "ndjson", "yaml", "yml", "toml", "ini", "cfg", "conf", "desktop", "service", "env", "properties", "xml", "xsl", "plist", "gradle",
    "cmake", "mk", "diff", "patch", "sql", "graphql", "proto", "tex", "bib", "rst", "adoc", "org", "srt", "vtt", "ics", "vcf", "eml",
    "nix", "glsl", "wgsl", "frag", "vert", "asm", "s", "lock", "gitignore", "dockerfile", "csproj", "sln",
];

fn ext_format(ext: &str) -> Option<Format> {
    Some(match ext {
        "pdf" | "ai" => Format::Pdf,
        "eps" | "ps" | "epsf" | "epsi" => Format::PostScript,
        "svg" | "svgz" => Format::Svg,
        "icns" => Format::Icns,
        "md" | "markdown" | "mdown" | "mkd" => Format::Markdown,
        "csv" | "tsv" => Format::Csv,
        "html" | "htm" | "xhtml" | "webarchive" => Format::Html,
        "rtf" => Format::Rtf,
        "docx" | "docm" | "dotx" => Format::Docx,
        "odt" | "ott" | "fodt" => Format::Odt,
        "xlsx" | "xlsm" | "xltx" => Format::Xlsx,
        "ods" | "ots" => Format::Ods,
        "pptx" | "pptm" | "ppsx" | "potx" => Format::Pptx,
        "odp" | "otp" | "odg" => Format::Odp,
        "pages" | "numbers" | "key" => Format::IWork,
        "doc" | "xls" | "ppt" | "pps" | "dot" => Format::LegacyOffice,
        "epub" => Format::Epub,
        e if IMAGE.contains(&e) => Format::Image,
        e if RAW.contains(&e) => Format::Raw,
        e if MODEL.contains(&e) => Format::Model,
        e if TEXT.contains(&e) => Format::Text,
        _ => return None,
    })
}

fn magic_format(head: &[u8]) -> Option<Format> {
    let at = |o: usize, m: &[u8]| head.get(o..o + m.len()) == Some(m);
    // La cabecera de un PDF puede ir algo después del principio.
    if head.windows(5).take(1024).any(|w| w == b"%PDF-") {
        return Some(Format::Pdf);
    }
    if at(0, b"%!PS") || at(0, &[0xC5, 0xD0, 0xD3, 0xC6]) {
        return Some(Format::PostScript);
    }
    if at(0, b"icns") {
        return Some(Format::Icns);
    }
    if at(0, b"{\\rtf") {
        return Some(Format::Rtf);
    }
    if at(0, b"glTF") || at(0, b"PXR-USDC") || at(0, b"#usda") || at(0, b"Ogawa") || at(0, b"ply\n") || at(0, b"ply\r") {
        return Some(Format::Model);
    }
    if at(0, b"FUJIFILMCCD-RAW") || at(0, b"FOVb") || at(8, b"CR\x02") || at(4, b"ftypcrx ") {
        return Some(Format::Raw);
    }
    let image = at(0, b"\x89PNG")
        || at(0, &[0xFF, 0xD8, 0xFF])
        || at(0, b"GIF8")
        || (at(0, b"RIFF") && at(8, b"WEBP"))
        || at(0, b"8BPS")
        || at(0, b"BM")
        || at(0, &[0, 0, 1, 0])
        || at(0, b"II*\0")
        || at(0, b"MM\0*")
        || at(0, &[0x76, 0x2F, 0x31, 0x01])
        || at(0, b"#?RADIANCE")
        || at(0, &[0xFF, 0x0A])
        || at(4, b"JXL ")
        || at(4, b"jP  ")
        || at(0, &[0xFF, 0x4F, 0xFF, 0x51])
        || at(0, b"DDS ")
        || at(0, b"qoif")
        || (at(4, b"ftyp") && [&b"heic"[..], b"heix", b"mif1", b"msf1", b"avif", b"avis", b"hevc"].iter().any(|b| at(8, b)));
    image.then_some(Format::Image)
}

/// Formato de un archivo por su extensión y, si no basta, por sus primeros bytes. Los nombres sin
/// extensión conocida que son texto se abren como texto.
pub fn detect(path: &Path, head: &[u8]) -> Option<Format> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let by_ext = ext_format(&ext);
    let by_magic = magic_format(head);
    match (by_ext, by_magic) {
        // Un JPEG llamado .png se abre igual; un RAW basado en TIFF no se confunde con un TIFF.
        (Some(Format::Raw), _) => Some(Format::Raw),
        (Some(Format::Text), _) => Some(Format::Text),
        (_, Some(m)) => Some(m),
        // Un .ai sin PDF dentro es PostScript antiguo.
        (Some(Format::Pdf), None) if ext == "ai" => Some(Format::PostScript),
        (Some(f), None) => Some(f),
        (None, None) => looks_like_text(head).then_some(Format::Text),
    }
}

/// Sin bytes nulos y casi todo legible.
pub fn looks_like_text(head: &[u8]) -> bool {
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    let odd = head.iter().filter(|&&b| b < 32 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0C | 0x1B)).count();
    !head.contains(&0) && odd * 50 <= head.len()
}

/// Extensiones para el filtro del panel de abrir.
pub fn all_extensions() -> Vec<&'static str> {
    let mut v = vec![
        "pdf", "ai", "eps", "ps", "svg", "svgz", "icns", "md", "markdown", "csv", "tsv", "html", "htm", "rtf", "docx", "odt", "xlsx",
        "ods", "pptx", "odp", "odg", "pages", "numbers", "key", "doc", "xls", "ppt", "epub",
    ];
    v.extend(IMAGE);
    v.extend(RAW);
    v.extend(MODEL);
    v.extend(TEXT);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_content_before_name() {
        let d = |n: &str, h: &[u8]| detect(Path::new(n), h);
        assert_eq!(d("a.png", b"%PDF-1.7"), Some(Format::Pdf));
        assert_eq!(d("foto.nef", b"MM\0*"), Some(Format::Raw));
        assert_eq!(d("foto.tif", b"MM\0*"), Some(Format::Image));
        assert_eq!(d("a.usdz", b"PK\x03\x04"), Some(Format::Model));
        assert_eq!(d("LEEME", b"hola\n"), Some(Format::Text));
        assert_eq!(d("x.bin", &[0, 1, 2, 3]), None);
        assert_eq!(d("viejo.ai", b"%!PS-Adobe-3.0"), Some(Format::PostScript));
        // El vídeo no se abre.
        assert_eq!(d("a.mov", b"\0\0\0\x14ftypqt  "), None);
    }
}
