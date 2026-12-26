//! `cargo run --example render -- archivo carpeta [escala]`: cada página, a PNG.
use preview_core::document::{Document, Renderer};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let scale = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let t = std::time::Instant::now();
    let d = Document::open(a[1].as_ref(), None).unwrap_or_else(|e| {
        println!("{}: ERROR {e}", a[1]);
        std::process::exit(1)
    });
    println!("{}: {:?} {} pág. en {:?}", a[1], d.format, d.pages.len(), t.elapsed());
    let mut r = Renderer::new();
    r.set_values(d.values.clone());
    std::fs::create_dir_all(&a[2]).unwrap();
    for (i, p) in d.pages.iter().enumerate().take(6) {
        let img = r.render_page(p, scale, true).unwrap();
        let name = std::path::Path::new(&a[1]).file_name().unwrap().to_string_lossy().into_owned();
        std::fs::write(format!("{}/{name}-{}.png", a[2], i + 1), img.encode_png().unwrap()).unwrap();
    }
}
