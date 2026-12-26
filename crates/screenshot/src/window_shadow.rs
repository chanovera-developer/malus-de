//! Sombra de las capturas de ventana. El compositor entrega la ventana sola, sobre fondo transparente;
//! aquí se le añade alrededor la sombra que tiene en pantalla, como hace macOS.

use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Medidas en puntos, tomadas de una captura de macOS.
const SIGMA: f64 = 18.5;
const OFFSET_Y: f64 = 17.0;
const OPACITY: f32 = 0.47;
/// Hasta aquí llega la sombra: más allá no se distingue.
const REACH: f64 = 56.0;

/// Imagen RGBA de 8 bits, sin premultiplicar.
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// Devuelve `window` con su sombra y el margen que esta necesita.
pub fn with_shadow(window: &Rgba, scale: f64) -> Rgba {
    let px = |points: f64| (points * scale).round() as usize;
    let (reach, offset) = (px(REACH), px(OFFSET_Y));
    let (left, top) = (reach, reach - offset);
    let width = window.width + reach * 2;
    let height = window.height + top + reach + offset;

    let mut shadow = vec![0.0f32; width * height];
    for y in 0..window.height {
        let row = (y + top + offset) * width + left;
        for x in 0..window.width {
            shadow[row + x] = f32::from(window.pixels[(y * window.width + x) * 4 + 3]) / 255.0;
        }
    }
    blur(&mut shadow, width, height, SIGMA * scale);

    let mut pixels = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let index = y * width + x;
            let under = shadow[index] * OPACITY;
            let inside = (x >= left && x < left + window.width && y >= top && y < top + window.height)
                .then(|| ((y - top) * window.width + x - left) * 4);
            let source = inside.map_or(&[0u8; 4][..], |at| &window.pixels[at..at + 4]);
            let over = f32::from(source[3]) / 255.0;
            let alpha = over + under * (1.0 - over);
            if alpha <= 0.0 {
                continue;
            }
            let out = &mut pixels[index * 4..index * 4 + 4];
            for channel in 0..3 {
                out[channel] = (f32::from(source[channel]) * over / alpha).round() as u8;
            }
            out[3] = (alpha * 255.0).round() as u8;
        }
    }
    Rgba { width, height, pixels }
}

/// Desenfoque gaussiano: tres medias móviles seguidas por cada eje.
fn blur(values: &mut [f32], width: usize, height: usize, sigma: f64) {
    let radius = (((sigma * sigma * 4.0 + 1.0).sqrt() - 1.0) / 2.0).round() as usize;
    if radius == 0 {
        return;
    }
    let mut line = vec![0.0f32; width.max(height)];
    let mut sums = Vec::new();
    for _ in 0..3 {
        for row in values.chunks_exact_mut(width) {
            line[..width].copy_from_slice(row);
            average(&line[..width], radius, &mut sums, |i, value| row[i] = value);
        }
    }
    for x in 0..width {
        for y in 0..height {
            line[y] = values[y * width + x];
        }
        for _ in 0..3 {
            let source = line[..height].to_vec();
            average(&source, radius, &mut sums, |i, value| line[i] = value);
        }
        for y in 0..height {
            values[y * width + x] = line[y];
        }
    }
}

/// Media de los `radius` vecinos a cada lado; fuera de la línea no hay nada.
fn average(source: &[f32], radius: usize, sums: &mut Vec<f64>, mut set: impl FnMut(usize, f32)) {
    sums.clear();
    sums.push(0.0);
    let mut total = 0.0f64;
    for value in source {
        total += f64::from(*value);
        sums.push(total);
    }
    let size = (radius * 2 + 1) as f64;
    for i in 0..source.len() {
        let sum = sums[(i + radius + 1).min(source.len())] - sums[i.saturating_sub(radius)];
        set(i, (sum / size) as f32);
    }
}

pub fn read_png(path: &Path) -> Result<Rgba> {
    let file = File::open(path).with_context(|| format!("No se pudo abrir {}", path.display()))?;
    let mut reader = png::Decoder::new(BufReader::new(file))
        .read_info()
        .context("No se pudo leer la captura PNG")?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut pixels)
        .context("No se pudo decodificar la captura PNG")?;
    let (width, height) = (info.width as usize, info.height as usize);
    if info.color_type != png::ColorType::Rgba
        || info.bit_depth != png::BitDepth::Eight
        || info.buffer_size() != width * height * 4
    {
        anyhow::bail!("El formato de la captura PNG no es RGBA de 8 bits");
    }
    pixels.truncate(width * height * 4);
    Ok(Rgba { width, height, pixels })
}

/// Escribe en `path`, que no debe existir.
pub fn write_png(path: &Path, image: &Rgba) -> Result<()> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("No se pudo crear {}", path.display()))?;
    let written = (|| -> Result<()> {
        let mut encoder =
            png::Encoder::new(BufWriter::new(file), image.width as u32, image.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&image.pixels)?;
        writer.finish()?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written.with_context(|| format!("No se pudo escribir {}", path.display()))
}

/// Copia de `source` con la sombra puesta, junto a ella.
pub fn add_to_file(source: &Path, scale: f64) -> Result<PathBuf> {
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .context("El nombre de la captura temporal no es válido")?;
    let destination = source.with_file_name(format!("{stem}-shadow.png"));
    write_png(&destination, &with_shadow(&read_png(source)?, scale))?;
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opaque(width: usize, height: usize) -> Rgba {
        Rgba { width, height, pixels: [200, 100, 50, 255].repeat(width * height) }
    }

    #[test]
    fn shadow_has_the_margins_and_the_strength_of_the_original() {
        let result = with_shadow(&opaque(400, 300), 1.0);
        assert_eq!((result.width, result.height), (400 + 112, 300 + 39 + 73));
        let pixel = |x: usize, y: usize| {
            let at = (y * result.width + x) * 4;
            [0, 1, 2, 3].map(|c| result.pixels[at + c])
        };
        let alpha = |x, y| f64::from(pixel(x, y)[3]) / 255.0;

        // La ventana no cambia, ni siquiera en sus esquinas.
        assert_eq!(pixel(56, 39), [200, 100, 50, 255]);
        assert_eq!(pixel(455, 338), [200, 100, 50, 255]);
        // Debajo, a los lados y arriba, como en una captura de macOS.
        assert!((0.30..0.40).contains(&alpha(256, 340)), "{}", alpha(256, 340));
        assert!((0.20..0.26).contains(&alpha(54, 200)), "{}", alpha(54, 200));
        assert!((0.03..0.11).contains(&alpha(256, 37)), "{}", alpha(256, 37));
        assert_eq!(pixel(256, 345)[..3], [0, 0, 0]);
        // Y en el borde de la imagen ya no queda nada que se vea cortado.
        for (x, y) in [(0, 200), (511, 200), (256, 0), (256, 411), (0, 0)] {
            assert!(alpha(x, y) < 0.02, "{x},{y}: {}", alpha(x, y));
        }
    }

    #[test]
    fn shadow_scales_and_shows_through_translucent_pixels() {
        let mut window = opaque(200, 200);
        let centre = (100 * 200 + 100) * 4;
        window.pixels[centre + 3] = 128;
        let result = with_shadow(&window, 2.0);
        assert_eq!((result.width, result.height), (200 + 224, 200 + 78 + 146));
        let at = ((100 + 78) * result.width + 100 + 112) * 4;
        assert!(result.pixels[at + 3] > 128, "la sombra se suma debajo");
        assert!(result.pixels[at] < 200, "y oscurece el color");
    }

    /// Pone la sombra a `MALUS_TEST_CAPTURE` y la deja al lado, para mirarla.
    #[test]
    #[ignore = "necesita una captura"]
    fn shadow_of_a_real_capture() {
        let source = PathBuf::from(std::env::var("MALUS_TEST_CAPTURE").unwrap());
        let since = std::time::Instant::now();
        let result = add_to_file(&source, 1.0).unwrap();
        println!("{} en {} ms", result.display(), since.elapsed().as_millis());
    }
}
