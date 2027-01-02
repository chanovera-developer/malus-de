use anyhow::{bail, Context, Result};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
                Id, Kind,
            },
            gles::{GlesRenderer, GlesTexture},
            Bind, Color32F, ExportMem, Frame, Offscreen, Renderer,
        },
    },
    desktop::Window,
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel,
    utils::{Buffer as BufferCoord, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::seat::WaylandFocus,
};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    path::Path,
    time::Duration,
};

pub fn capture_frame<R>(
    renderer: &mut R,
    target: &R::Framebuffer<'_>,
    size: Size<i32, Physical>,
    destination: &Path,
    transform: Transform,
) -> Result<()>
where
    R: ExportMem,
{
    validate_destination(destination)?;
    let buffer_size = Size::<i32, BufferCoord>::from((size.w, size.h));
    let region: Rectangle<i32, BufferCoord> = Rectangle::from_size(buffer_size);
    let mapping = renderer
        .copy_framebuffer(target, region, Fourcc::Abgr8888)
        .map_err(|error| {
            anyhow::anyhow!("No se pudo leer el framebuffer del compositor: {error:?}")
        })?;
    let pixels = renderer.map_texture(&mapping).map_err(|error| {
        anyhow::anyhow!("No se pudo mapear el framebuffer capturado: {error:?}")
    })?;
    let expected_len = (size.w as usize)
        .checked_mul(size.h as usize)
        .and_then(|pixel_count| pixel_count.checked_mul(4))
        .context("La resolución de pantalla excede el tamaño permitido")?;
    if pixels.len() != expected_len {
        bail!(
            "El framebuffer tiene un tamaño inesperado: {} bytes, se esperaban {expected_len}",
            pixels.len()
        );
    }

    let image = orient_pixels(&pixels, size.w as usize * 4, transform);
    let temporary = destination.with_extension("pending");
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .with_context(|| format!("No se pudo crear {}", temporary.display()))?;
    let mut encoder = png::Encoder::new(file, size.w as u32, size.h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = match encoder.write_header() {
        Ok(writer) => writer,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error).context("No se pudo iniciar la escritura de la captura PNG");
        }
    };
    if let Err(error) = writer.write_image_data(&image) {
        drop(writer);
        let _ = fs::remove_file(&temporary);
        return Err(error).context("No se pudo escribir la captura PNG");
    }
    drop(writer);
    if let Err(error) = fs::hard_link(&temporary, destination) {
        let _ = fs::remove_file(&temporary);
        return Err(error)
            .with_context(|| format!("No se pudo finalizar {}", destination.display()));
    }
    if let Err(error) = fs::remove_file(&temporary) {
        tracing::warn!(
            "No se pudo limpiar el archivo temporal {}: {error}",
            temporary.display()
        );
    }
    Ok(())
}

#[derive(Clone)]
pub struct CapturedWindowOffscreen {
    pub texture: GlesTexture,
    /// Rectángulo lógico completo de la textura capturada respecto a `state.space`
    /// (incluye `SSD_TITLEBAR_HEIGHT` en la parte superior cuando usa barra SSD).
    pub win_rect_logical: Rectangle<i32, Logical>,
    /// Zona esmerilada si la ventana es translúcida. La textura no lleva el desenfoque: el Genie
    /// lo compone en vivo detrás de ella.
    pub glass: Option<crate::magic_lamp::GenieGlass>,
}

/// Captura los snapshots GPU offscreen para las animaciones Genie activas (minimizar y restaurar)
/// y, en minimización, exporta desde el mismo renderizado la miniatura PNG del Dock.
#[allow(clippy::too_many_arguments)]
pub fn capture_pending_genie_snapshots(
    state: &mut crate::state::MalusState,
    renderer: &mut GlesRenderer,
    squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
    mut blur_pipeline: Option<&mut crate::blur::GaussianBlur>,
    snapshots: &mut HashMap<u64, CapturedWindowOffscreen>,
    output_geo: Rectangle<i32, Logical>,
    screen_size: Size<i32, Physical>,
    filter_by_output: bool,
    scale: f64,
    win_phys_r: Option<i32>,
    is_dark_theme: bool,
    now: std::time::Instant,
) {
    let active_ids: HashSet<u64> = state
        .active_animations
        .iter()
        .map(|anim| anim.window_id)
        .collect();
    snapshots.retain(|id, _| active_ids.contains(id));

    let mut pending = Vec::new();
    for anim in &state.active_animations {
        let needs_snapshot = !snapshots.contains_key(&anim.window_id);
        let needs_png = anim.is_minimizing
            && !state
                .minimized_window_thumbnails
                .contains_key(&anim.window_id);
        if (!needs_snapshot && !needs_png)
            || now.duration_since(anim.start_time) > Duration::from_millis(250)
        {
            continue;
        }
        if filter_by_output && !output_geo.overlaps(anim.window_rect) {
            continue;
        }
        pending.push((
            anim.window_id,
            anim.window.clone(),
            anim.window_rect.loc,
            needs_snapshot,
            needs_png,
        ));
    }

    let mut captured_any_png = false;
    for (window_id, window, window_loc, needs_snapshot, needs_png) in pending {
        let png_path_opt = if needs_png {
            match window_thumbnail_path(window_id) {
                Ok(p) => Some(p),
                Err(error) => {
                    tracing::warn!(
                        "No se pudo resolver la ruta de miniatura para {}: {error:#}",
                        window_id
                    );
                    None
                }
            }
        } else {
            None
        };

        match capture_window_offscreen(
            renderer,
            &mut state.ssd,
            squircle_shader,
            blur_pipeline.as_deref_mut(),
            &window,
            window_loc,
            output_geo.loc,
            screen_size,
            scale,
            win_phys_r,
            is_dark_theme,
            png_path_opt.as_deref(),
        ) {
            Ok(captured) => {
                if needs_snapshot {
                    snapshots.insert(window_id, captured);
                }
                if let Some(path) = png_path_opt {
                    state
                        .minimized_window_thumbnails
                        .insert(window_id, path.display().to_string());
                    captured_any_png = true;
                }
            }
            Err(error) => {
                tracing::warn!(
                    "No se pudo capturar snapshot offscreen de la ventana {}: {error:#}",
                    window_id
                );
            }
        }
    }

    if captured_any_png {
        state.notify_minimized_windows();
    }
}

/// Atiende las capturas de ventana (o del fondo de pantalla) pendientes de la salida.
#[allow(clippy::too_many_arguments)]
pub fn process_window_captures(
    state: &mut crate::state::MalusState,
    renderer: &mut GlesRenderer,
    squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
    mut blur_pipeline: Option<&mut crate::blur::GaussianBlur>,
    wallpaper: &crate::wallpaper::CompositorWallpaper,
    output_name: &str,
    output_geo: Rectangle<i32, Logical>,
    screen_size: Size<i32, Physical>,
    scale: f64,
    win_phys_r: Option<i32>,
    is_dark_theme: bool,
) {
    while let Some(index) = state
        .pending_window_screenshot_requests
        .iter()
        .position(|r| r.output_name.as_deref().is_none_or(|name| name == output_name))
    {
        let Some(request) = state.pending_window_screenshot_requests.remove(index) else {
            return;
        };
        let result = match request.window_id {
            None => capture_wallpaper_to_png(renderer, wallpaper, screen_size, &request.destination),
            Some(id) => state
                .window_by_id(id)
                .with_context(|| format!("No se encontró la ventana {id} para capturarla"))
                .and_then(|window| {
                    validate_destination(&request.destination)?;
                    if let Some(blur) = blur_pipeline.as_deref_mut() {
                        // Sin el fondo de detrás, el cristal saldría transparente o con lo de otra ventana.
                        if let Err(error) = refresh_window_backdrop(
                            state, renderer, squircle_shader, blur, wallpaper, &window, output_geo,
                            screen_size, scale, win_phys_r, is_dark_theme,
                        ) {
                            tracing::warn!("No se pudo preparar el fondo de la ventana {id}: {error:#}");
                        }
                    }
                    capture_isolated_window_to_png(
                        renderer,
                        &mut state.ssd,
                        squircle_shader,
                        blur_pipeline.as_deref_mut(),
                        &window,
                        state.space.element_location(&window).unwrap_or_default(),
                        output_geo.loc,
                        screen_size,
                        scale,
                        win_phys_r,
                        is_dark_theme,
                        &request.destination,
                    )
                }),
        };
        if let Err(error) = result {
            tracing::warn!("Error en la captura de {request:?}: {error:#}");
            write_capture_error(&request.destination, &error);
        }
    }
}

/// Guarda el fondo de pantalla tal como se ve, sin nada encima.
fn capture_wallpaper_to_png(
    renderer: &mut GlesRenderer,
    wallpaper: &crate::wallpaper::CompositorWallpaper,
    screen_size: Size<i32, Physical>,
    destination: &Path,
) -> Result<()> {
    let mut texture = offscreen_wallpaper(renderer, wallpaper, screen_size)?;
    let target = renderer
        .bind(&mut texture)
        .map_err(|error| anyhow::anyhow!("No se pudo enlazar el fondo: {error:?}"))?;
    capture_frame(renderer, &target, screen_size, destination, Transform::Normal)
}

/// Textura del tamaño de la pantalla con el fondo dibujado.
fn offscreen_wallpaper(
    renderer: &mut GlesRenderer,
    wallpaper: &crate::wallpaper::CompositorWallpaper,
    screen_size: Size<i32, Physical>,
) -> Result<GlesTexture> {
    let buffer_size = Size::<i32, BufferCoord>::from((screen_size.w, screen_size.h));
    let mut texture: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, buffer_size)
        .map_err(|error| anyhow::anyhow!("No se pudo crear la textura del fondo: {error:?}"))?;
    let mut target = renderer
        .bind(&mut texture)
        .map_err(|error| anyhow::anyhow!("No se pudo enlazar el fondo: {error:?}"))?;
    let mut frame = renderer
        .render(&mut target, screen_size, Transform::Normal)
        .map_err(|error| anyhow::anyhow!("No se pudo dibujar el fondo: {error:?}"))?;
    let full = [Rectangle::from_size(screen_size)];
    let _ = frame.clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &full);
    wallpaper.render(&mut frame, screen_size, &full);
    let _ = frame
        .finish()
        .map_err(|error| anyhow::anyhow!("No se pudo terminar el fondo: {error:?}"))?;
    drop(target);
    Ok(texture)
}

fn window_bounds(window: &Window, loc: Point<i32, Logical>) -> Rectangle<i32, Logical> {
    Rectangle::new(loc, window.geometry().size)
}

/// Las ventanas que hay debajo de `window` en su `area` y, al final, ella misma.
fn windows_up_to(
    state: &crate::state::MalusState,
    window: &Window,
    area: Rectangle<i32, Logical>,
) -> Vec<(Window, Point<i32, Logical>)> {
    let mut found: Vec<_> = state
        .space
        .elements()
        .take_while(|other| *other != window)
        .filter_map(|other| Some((other.clone(), state.space.element_location(other)?)))
        .filter(|(other, loc)| window_bounds(other, *loc).overlaps(area))
        .collect();
    found.push((window.clone(), area.loc));
    found
}

/// Deja en la textura compartida del desenfoque lo que hay detrás de `window`: el fondo de pantalla y
/// las ventanas de debajo. En pantalla solo está ahí mientras se dibuja su cristal.
#[allow(clippy::too_many_arguments)]
fn refresh_window_backdrop(
    state: &mut crate::state::MalusState,
    renderer: &mut GlesRenderer,
    squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
    blur: &mut crate::blur::GaussianBlur,
    wallpaper: &crate::wallpaper::CompositorWallpaper,
    window: &Window,
    output_geo: Rectangle<i32, Logical>,
    screen_size: Size<i32, Physical>,
    scale: f64,
    win_phys_r: Option<i32>,
    is_dark_theme: bool,
) -> Result<()> {
    let area = window_bounds(window, state.space.element_location(window).unwrap_or_default());
    let mut below = windows_up_to(state, window, area);
    below.pop();

    let mut backdrop = offscreen_wallpaper(renderer, wallpaper, screen_size)?;
    for (other, loc) in below {
        draw_window_on_backdrop(
            &mut state.ssd, renderer, squircle_shader, Some(&mut *blur), &mut backdrop, &other, loc, output_geo,
            screen_size, scale, win_phys_r, is_dark_theme,
        )?;
    }

    let title = if crate::state::window_uses_ssd(window) { crate::ssd::SSD_TITLEBAR_HEIGHT } else { 0 };
    let region = Rectangle::new(
        (area.loc.x - output_geo.loc.x, area.loc.y - output_geo.loc.y - title).into(),
        (area.size.w, area.size.h + title).into(),
    )
    .to_physical_precise_round(scale);
    draw_on_backdrop(renderer, &mut backdrop, screen_size, |frame| {
        let projection = *frame.projection();
        let _ = frame.with_context(|gl| blur.capture_background_region(gl, &projection, screen_size, region));
    })
}

/// Dibuja una ventana, con su cristal, sobre lo que ya hay en `backdrop`. Devuelve su imagen y dónde ha
/// quedado; nada si todavía no tiene contenido.
#[allow(clippy::too_many_arguments)]
fn draw_window_on_backdrop(
    ssd: &mut crate::ssd::SsdManager,
    renderer: &mut GlesRenderer,
    squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
    mut blur: Option<&mut crate::blur::GaussianBlur>,
    backdrop: &mut GlesTexture,
    window: &Window,
    loc: Point<i32, Logical>,
    output_geo: Rectangle<i32, Logical>,
    screen_size: Size<i32, Physical>,
    scale: f64,
    win_phys_r: Option<i32>,
    is_dark_theme: bool,
) -> Result<Option<(GlesTexture, Rectangle<i32, Physical>)>> {
    let Ok(captured) = capture_window_offscreen(
        renderer, ssd, squircle_shader, blur.as_deref_mut(), window, loc, output_geo.loc, screen_size, scale,
        win_phys_r, is_dark_theme, None,
    ) else {
        return Ok(None);
    };
    let origin: Point<i32, Physical> =
        (captured.win_rect_logical.loc - output_geo.loc).to_physical_precise_round(scale);
    let size = smithay::backend::renderer::Texture::size(&captured.texture);
    let dst = Rectangle::new(origin, Size::from((size.w, size.h)));
    draw_on_backdrop(renderer, backdrop, screen_size, |frame| {
        if let Some(blur) = blur {
            if let Some((rect, tone, glass)) =
                captured.glass.as_ref().and_then(|glass| Some((glass.rect, glass.tone?, glass)))
            {
                let rect = Rectangle::new(rect.loc + origin, rect.size);
                let glass = crate::cc_glass::WindowGlass {
                    src: rect,
                    dst: rect,
                    radius: glass.corner_radius,
                    scale: scale as f32,
                    tone,
                    alpha: 1.0,
                };
                let projection = *frame.projection();
                let _ = frame.with_context(|gl| {
                    blur.capture_background_region(gl, &projection, screen_size, rect);
                    blur.render_window_glass(gl, &projection, screen_size, &glass);
                });
            }
        }
        draw_texture(frame, &captured.texture, Rectangle::from_size(size).to_f64(), dst);
    })?;
    Ok(Some((captured.texture, dst)))
}

fn draw_texture(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    texture: &GlesTexture,
    src: Rectangle<f64, BufferCoord>,
    dst: Rectangle<i32, Physical>,
) {
    let _ = frame.render_texture_from_to(
        texture,
        src,
        dst,
        &[Rectangle::from_size(dst.size)],
        &[],
        Transform::Normal,
        1.0,
        None,
        &[],
    );
}

/// Dónde se pone en un vídeo de medida fija una ventana que ha podido cambiar de tamaño: centrada y, si
/// no cabe, reducida. Con un par de píxeles de diferencia, tal cual.
fn fit_in_video(window: Size<i32, Physical>, video: Size<i32, Physical>) -> Rectangle<i32, Physical> {
    if (window.w - video.w).abs() <= 2 && (window.h - video.h).abs() <= 2 {
        return Rectangle::from_size(window);
    }
    let (w, h) = (f64::from(window.w.max(1)), f64::from(window.h.max(1)));
    let fit = (f64::from(video.w) / w).min(f64::from(video.h) / h).min(1.0);
    let size = Size::from(((w * fit).round().max(1.0) as i32, (h * fit).round().max(1.0) as i32));
    Rectangle::new(((video.w - size.w) / 2, (video.h - size.h) / 2).into(), size)
}

/// Graba un fotograma de la ventana sola, aunque haya otras encima o se salga de la pantalla: con lo
/// que tiene detrás, sus menús y el puntero, que dibuja `pointer` en coordenadas de la pantalla.
#[allow(clippy::too_many_arguments)]
pub fn record_window_frame(
    state: &mut crate::state::MalusState,
    renderer: &mut GlesRenderer,
    squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
    mut blur: Option<&mut crate::blur::GaussianBlur>,
    wallpaper: &crate::wallpaper::CompositorWallpaper,
    window_id: u64,
    output_geo: Rectangle<i32, Logical>,
    screen_size: Size<i32, Physical>,
    scale: f64,
    win_phys_r: Option<i32>,
    is_dark_theme: bool,
    pointer: impl FnOnce(&mut smithay::backend::renderer::gles::GlesFrame<'_, '_>),
    now: std::time::Instant,
) -> Result<()> {
    // Minimizada o en otro escritorio: el vídeo se queda con lo último que se vio.
    let Some(window) = state.window_by_id(window_id) else {
        return Ok(());
    };
    let mut backdrop = offscreen_wallpaper(renderer, wallpaper, screen_size)?;
    let area = window_bounds(&window, state.space.element_location(&window).unwrap_or_default());
    let mut drawn = None;
    for (other, loc) in windows_up_to(state, &window, area) {
        drawn = draw_window_on_backdrop(
            &mut state.ssd, renderer, squircle_shader, blur.as_deref_mut(), &mut backdrop, &other, loc,
            output_geo, screen_size, scale, win_phys_r, is_dark_theme,
        )?;
    }
    let Some((texture, place)) = drawn else {
        return Ok(());
    };

    let mut popups: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = Vec::new();
    if let Some(surface) = window.wl_surface() {
        let origin = area.loc - output_geo.loc;
        for (popup, offset) in smithay::desktop::PopupManager::popups_for_surface(surface.as_ref()) {
            let at = origin + offset - popup.geometry().loc;
            popups.extend(render_elements_from_surface_tree(
                renderer,
                popup.wl_surface(),
                at.to_physical_precise_round(scale),
                Scale::from(scale),
                1.0,
                Kind::Unspecified,
            ));
        }
    }
    draw_on_backdrop(renderer, &mut backdrop, screen_size, |frame| {
        let full = [Rectangle::from_size(screen_size)];
        let _ = smithay::backend::renderer::utils::draw_render_elements(frame, scale, &popups, &full);
        pointer(frame);
    })?;

    let Some(session) = state.active_screen_recording.as_mut() else {
        return Ok(());
    };
    let video = Size::<i32, Physical>::from((session.frame_width as i32, session.frame_height as i32));
    let dst = fit_in_video(place.size, video);
    let mut picture: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, Size::from((video.w, video.h)))
        .map_err(|error| anyhow::anyhow!("No se pudo crear el fotograma: {error:?}"))?;
    draw_on_backdrop(renderer, &mut picture, video, |frame| {
        let _ = frame.clear(Color32F::BLACK, &[Rectangle::from_size(video)]);
        // Lo que se sale de la pantalla solo está en la imagen de la ventana.
        draw_texture(frame, &texture, Rectangle::from_size((place.size.w, place.size.h).into()).to_f64(), dst);
        if let Some(seen) = place.intersection(Rectangle::from_size(screen_size)) {
            let fit = f64::from(dst.size.w) / f64::from(place.size.w);
            let part: Rectangle<f64, Physical> = Rectangle::new(
                (seen.loc - place.loc).to_f64().upscale(fit),
                seen.size.to_f64().upscale(fit),
            );
            let mut part: Rectangle<i32, Physical> = part.to_i32_round();
            part.loc += dst.loc;
            let src = Rectangle::new((seen.loc.x, seen.loc.y).into(), (seen.size.w, seen.size.h).into());
            draw_texture(frame, &backdrop, Rectangle::<i32, BufferCoord>::to_f64(src), part);
        }
    })?;
    let target = renderer
        .bind(&mut picture)
        .map_err(|error| anyhow::anyhow!("No se pudo enlazar el fotograma: {error:?}"))?;
    session.capture_frame_async(renderer, &target, Rectangle::from_size((video.w, video.h).into()), now);
    Ok(())
}

fn draw_on_backdrop(
    renderer: &mut GlesRenderer,
    backdrop: &mut GlesTexture,
    screen_size: Size<i32, Physical>,
    draw: impl FnOnce(&mut smithay::backend::renderer::gles::GlesFrame<'_, '_>),
) -> Result<()> {
    let mut target = renderer
        .bind(backdrop)
        .map_err(|error| anyhow::anyhow!("No se pudo enlazar el fondo: {error:?}"))?;
    let mut frame = renderer
        .render(&mut target, screen_size, Transform::Normal)
        .map_err(|error| anyhow::anyhow!("No se pudo dibujar sobre el fondo: {error:?}"))?;
    draw(&mut frame);
    let _ = frame
        .finish()
        .map_err(|error| anyhow::anyhow!("No se pudo terminar el fondo: {error:?}"))?;
    Ok(())
}

/// Captura una ventana individual de forma aislada en un FBO offscreen RGBA con fondo
/// 100% transparente (`A = 0`) y esquinas squircle analíticas, escribiendo el PNG atómicamente.
/// Con `blur_pipeline`, el cristal sale como se ve en pantalla (ver [`refresh_window_backdrop`]).
#[allow(clippy::too_many_arguments)]
fn capture_isolated_window_to_png(
    renderer: &mut GlesRenderer,
    ssd: &mut crate::ssd::SsdManager,
    squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
    blur_pipeline: Option<&mut crate::blur::GaussianBlur>,
    window: &Window,
    window_loc_logical: Point<i32, Logical>,
    output_origin_logical: Point<i32, Logical>,
    screen_size: Size<i32, Physical>,
    scale: f64,
    win_phys_r: Option<i32>,
    is_dark_theme: bool,
    destination: &Path,
) -> Result<()> {
    validate_destination(destination)?;
    let temporary = destination.with_extension("pending");
    let capture_res = capture_window_offscreen(
        renderer,
        ssd,
        squircle_shader,
        blur_pipeline,
        window,
        window_loc_logical,
        output_origin_logical,
        screen_size,
        scale,
        win_phys_r,
        is_dark_theme,
        Some(&temporary),
    );
    if let Err(err) = capture_res {
        let _ = fs::remove_file(&temporary);
        return Err(err);
    }
    if let Err(error) = fs::hard_link(&temporary, destination) {
        let _ = fs::remove_file(&temporary);
        return Err(error)
            .with_context(|| format!("No se pudo finalizar {}", destination.display()));
    }
    if let Err(error) = fs::remove_file(&temporary) {
        tracing::warn!(
            "No se pudo limpiar el archivo temporal {}: {error}",
            temporary.display()
        );
    }
    Ok(())
}

/// Captura una ventana individual aislada en RGBA en memoria (sin disco) para Ventana Remota Individual (ADR 0025).
#[allow(clippy::too_many_arguments)]
pub fn capture_isolated_window_rgba(
    renderer: &mut GlesRenderer,
    ssd: &mut crate::ssd::SsdManager,
    squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
    window: &Window,
    window_loc_logical: Point<i32, Logical>,
    output_origin_logical: Point<i32, Logical>,
    screen_size: Size<i32, Physical>,
    scale: f64,
    win_phys_r: Option<i32>,
    is_dark_theme: bool,
) -> Result<(u32, u32, Vec<u8>)> {
    let captured = capture_window_offscreen(
        renderer,
        ssd,
        squircle_shader,
        None,
        window,
        window_loc_logical,
        output_origin_logical,
        screen_size,
        scale,
        win_phys_r,
        is_dark_theme,
        None,
    )?;
    let tex_size = smithay::backend::renderer::Texture::size(&captured.texture);
    let w = tex_size.w.max(1);
    let h = tex_size.h.max(1);
    let mut tex = captured.texture;
    let target = renderer
        .bind(&mut tex)
        .map_err(|e| anyhow::anyhow!("No se pudo enlazar textura de ventana remota: {e:?}"))?;
    let region = Rectangle::from_size(Size::<i32, BufferCoord>::from((w, h)));
    let mapping = renderer
        .copy_framebuffer(&target, region, Fourcc::Abgr8888)
        .map_err(|e| anyhow::anyhow!("No se pudo leer textura de ventana remota: {e:?}"))?;
    let mapped = renderer
        .map_texture(&mapping)
        .map_err(|e| anyhow::anyhow!("No se pudo mapear textura de ventana remota: {e:?}"))?;
    let rgba = unpremultiply_rgba(&mapped);
    Ok((w as u32, h as u32, rgba))
}

/// Renderiza un output virtual (`VIRTUAL-GRAFT-1`) completo a un buffer RGBA en memoria para
/// streaming de Pantalla Externa Virtual (ADR 0025).
#[allow(clippy::too_many_arguments)]
pub fn render_virtual_output_rgba(
    renderer: &mut GlesRenderer,
    ssd: &mut crate::ssd::SsdManager,
    squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
    output_origin_logical: Point<i32, Logical>,
    output_size_physical: Size<i32, Physical>,
    scale: f64,
    windows: &[(Window, Point<i32, Logical>)],
    cursor_local_px: Option<(i32, i32)>,
    is_dark_theme: bool,
) -> Result<(u32, u32, Vec<u8>)> {
    let w = output_size_physical.w.max(1);
    let h = output_size_physical.h.max(1);
    let buf_size: Size<i32, BufferCoord> = Size::from((w, h));
    let mut tex: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, buf_size)
        .map_err(|e| anyhow::anyhow!("No se pudo crear buffer offscreen virtual: {e:?}"))?;

    let scale_f = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let render_scale = Scale::from(scale_f);

    // Construir todos los elementos de ventana antes de enlazar el FBO y abrir `frame`.
    let mut prepared = Vec::with_capacity(windows.len());
    for (win, win_loc) in windows {
        let Some(surface) = win.wl_surface() else {
            continue;
        };
        let rel_logical = Point::<i32, Logical>::from((
            win_loc.x - output_origin_logical.x,
            win_loc.y - output_origin_logical.y,
        ));
        let rel_phys: Point<i32, Physical> = rel_logical.to_physical_precise_round(scale_f);
        let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            render_elements_from_surface_tree(
                renderer,
                surface.as_ref(),
                rel_phys,
                render_scale,
                1.0,
                Kind::Unspecified,
            );
        if elements.is_empty() {
            continue;
        }
        let bbox = win.bbox();
        let clip_rect = Rectangle::new(rel_phys, bbox.size.to_physical_precise_round(scale_f));
        let ssd_elem = if crate::state::window_uses_ssd(win) {
            let tb_h = (crate::ssd::SSD_TITLEBAR_HEIGHT as f64 * scale_f).round() as i32;
            let tb_loc = Point::from((rel_phys.x, rel_phys.y - tb_h));
            let title = crate::state::window_title_for_ssd(win);
            ssd.render_element_for_window(
                renderer,
                surface.as_ref(),
                tb_loc,
                clip_rect.size.w.max(1),
                tb_h.max(1),
                scale_f,
                &title,
                true,
                is_dark_theme,
            )
        } else {
            None
        };
        let root_id = Id::from_wayland_resource(surface.as_ref());
        prepared.push((root_id, elements, ssd_elem, clip_rect));
    }

    let pixels = {
        let mut target = renderer
            .bind(&mut tex)
            .map_err(|e| anyhow::anyhow!("No se pudo enlazar FBO virtual: {e:?}"))?;
        {
            let mut frame = renderer
                .render(&mut target, output_size_physical, Transform::Normal)
                .map_err(|e| anyhow::anyhow!("No se pudo iniciar frame virtual: {e:?}"))?;
            let full_rect = Rectangle::from_size(output_size_physical);
            let bg = if is_dark_theme {
                Color32F::new(0.08, 0.10, 0.14, 1.0)
            } else {
                Color32F::new(0.84, 0.88, 0.94, 1.0)
            };
            let _ = frame.clear(bg, &[full_rect]);

            for (root_id, elements, ssd_elem, clip_rect) in &prepared {
                crate::window_corners::render_window_elements(
                    &mut frame,
                    scale_f,
                    &[full_rect],
                    squircle_shader,
                    None,
                    root_id,
                    elements,
                    ssd_elem.as_ref(),
                    *clip_rect,
                    None,
                    false,
                    false,
                    crate::window_corners::WindowBorder::NONE,
                    None,
                    None,
                );
            }
            let _ = frame
                .finish()
                .map_err(|e| anyhow::anyhow!("Error finalizando frame virtual: {e:?}"))?;
        }
        let region = Rectangle::from_size(buf_size);
        let mapping = renderer
            .copy_framebuffer(&target, region, Fourcc::Abgr8888)
            .map_err(|e| anyhow::anyhow!("Error leyendo framebuffer virtual: {e:?}"))?;
        let mapped = renderer
            .map_texture(&mapping)
            .map_err(|e| anyhow::anyhow!("Error mapeando framebuffer virtual: {e:?}"))?;
        mapped.to_vec()
    };

    let mut rgba = pixels;
    if let Some((cx, cy)) = cursor_local_px {
        draw_software_cursor(&mut rgba, w as usize, h as usize, cx, cy);
    }
    Ok((w as u32, h as u32, rgba))
}

/// Dibuja un puntero nítido blanco con borde negro sobre el buffer RGBA de la Pantalla Virtual.
fn draw_software_cursor(rgba: &mut [u8], w: usize, h: usize, cx: i32, cy: i32) {
    let shape: [(i32, i32, bool); 34] = [
        (0, 0, false), (0, 1, false), (1, 1, false), (0, 2, false), (1, 2, true), (2, 2, false),
        (0, 3, false), (1, 3, true), (2, 3, true), (3, 3, false),
        (0, 4, false), (1, 4, true), (2, 4, true), (3, 4, true), (4, 4, false),
        (0, 5, false), (1, 5, true), (2, 5, true), (3, 5, true), (4, 5, true), (5, 5, false),
        (0, 6, false), (1, 6, true), (2, 6, true), (3, 6, true), (4, 6, false),
        (0, 7, false), (1, 7, true), (2, 7, false), (3, 7, false),
        (0, 8, false), (1, 8, false), (0, 9, false), (2, 8, false),
    ];
    for (dx, dy, is_fill) in shape {
        let px = cx + dx;
        let py = cy + dy;
        if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
            let off = ((py as usize) * w + (px as usize)) * 4;
            if off + 4 <= rgba.len() {
                if is_fill {
                    rgba[off] = 255;
                    rgba[off + 1] = 255;
                    rgba[off + 2] = 255;
                    rgba[off + 3] = 255;
                } else {
                    rgba[off] = 15;
                    rgba[off + 1] = 18;
                    rgba[off + 2] = 24;
                    rgba[off + 3] = 255;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn capture_window_offscreen(
    renderer: &mut GlesRenderer,
    ssd: &mut crate::ssd::SsdManager,
    squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
    mut blur_pipeline: Option<&mut crate::blur::GaussianBlur>,
    window: &Window,
    window_loc_logical: Point<i32, Logical>,
    output_origin_logical: Point<i32, Logical>,
    screen_size: Size<i32, Physical>,
    scale: f64,
    win_phys_r: Option<i32>,
    is_dark_theme: bool,
    png_destination: Option<&Path>,
) -> Result<CapturedWindowOffscreen> {
    if !scale.is_finite() || scale <= 0.0 {
        bail!("La escala de salida no es válida para capturar el snapshot");
    }

    let geo = window.geometry();
    if geo.size.w <= 0 || geo.size.h <= 0 {
        bail!("La geometría de la ventana no es válida para capturar el snapshot");
    }

    let main_surface = window
        .wl_surface()
        .context("La ventana no tiene superficie Wayland activa")?;
    let root_id = Id::from_wayland_resource(main_surface.as_ref());

    let uses_ssd = crate::state::window_uses_ssd(window);
    let (is_fullscreen, is_active, is_maximized) = window
        .toplevel()
        .map(|t| {
            let states = &t.current_state().states;
            (
                states.contains(xdg_toplevel::State::Fullscreen),
                states.contains(xdg_toplevel::State::Activated),
                states.contains(xdg_toplevel::State::Maximized),
            )
        })
        .unwrap_or((false, false, false));
    let is_firefox = crate::state::is_firefox_window(window);
    let flags = crate::state::WindowRenderFlags::from_window(window, main_surface.as_ref());
    let is_translucent = flags.is_translucent;

    let phys_loc = Point::from((-geo.loc.x, -geo.loc.y)).to_physical_precise_round(scale);
    let base_win_rect = Rectangle::new(
        Point::from((0, 0)),
        geo.size.to_physical_precise_round(scale),
    );

    let probe_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            main_surface.as_ref(),
            phys_loc,
            Scale::from(scale),
            1.0,
            Kind::Unspecified,
        );
    if probe_elems.is_empty() {
        bail!("La ventana aún no tiene superficies listas para capturar");
    }

    let content_rect = if !uses_ssd {
        crate::window_corners::effective_shadow_rect_for_window(
            &probe_elems,
            &root_id,
            base_win_rect,
            scale,
            is_translucent,
            uses_ssd,
        )
    } else {
        base_win_rect
    };

    let (final_rect, tb_loc_opt, tb_phys_h) = if uses_ssd && !is_fullscreen {
        let tb_h = (crate::ssd::SSD_TITLEBAR_HEIGHT as f64 * scale).round() as i32;
        let tb_loc = Point::from((content_rect.loc.x, content_rect.loc.y - tb_h));
        let full_rect = Rectangle::new(
            tb_loc,
            Size::from((content_rect.size.w, content_rect.size.h + tb_h)),
        );
        (full_rect, Some(tb_loc), tb_h)
    } else {
        (content_rect, None, 0)
    };

    if final_rect.size.w <= 0 || final_rect.size.h <= 0 {
        bail!("Las dimensiones calculadas del snapshot son inválidas");
    }

    let shift = Point::from((-final_rect.loc.x, -final_rect.loc.y));
    let offscreen_win_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            main_surface.as_ref(),
            phys_loc + shift,
            Scale::from(scale),
            1.0,
            Kind::Unspecified,
        );
    if offscreen_win_elems.is_empty() {
        bail!("La ventana no produjo elementos renderizables");
    }

    let ssd_elem = tb_loc_opt.and_then(|tb_loc| {
        let ssd_title = crate::state::window_title_for_ssd(window);
        ssd.render_element_for_window(
            renderer,
            main_surface.as_ref(),
            tb_loc + shift,
            final_rect.size.w,
            tb_phys_h,
            scale,
            &ssd_title,
            is_active,
            is_dark_theme,
        )
    });

    let buf_size = Size::<i32, BufferCoord>::from((final_rect.size.w, final_rect.size.h));
    let mut texture: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, buf_size)
        .map_err(|error| anyhow::anyhow!("No se pudo crear textura offscreen: {error:?}"))?;

    let offscreen_rect = Rectangle::from_size(final_rect.size);
    let should_round = win_phys_r.is_some() && !is_fullscreen;

    let corner_radius = if should_round {
        win_phys_r.unwrap_or(0) as f32
    } else {
        0.0
    };
    // Sin pipeline de blur (las ventanas remotas) no hay cristal.
    let has_glass = is_translucent && blur_pipeline.is_some();
    let tone = crate::backend::window_glass_tone(is_translucent, flags.is_terminal, is_dark_theme);
    let glass = has_glass.then(|| crate::magic_lamp::GenieGlass {
        rect: crate::backend::translucent_window_blur_rect(
            offscreen_rect,
            flags.is_branches,
            is_translucent,
            flags.is_full_translucent,
            win_phys_r,
            scale,
        ),
        corner_radius,
        tone,
    });
    // El bisel, igual que en pantalla; las capturas sin cristal lo llevan entero.
    let border = if blur_pipeline.is_none() {
        crate::window_corners::WindowBorder::FULL
    } else if is_maximized {
        crate::window_corners::WindowBorder::NONE
    } else {
        crate::backend::window_border(offscreen_rect, tone, flags.is_branches, flags.is_full_translucent, scale)
    };

    let pixels_opt = {
        let mut target = renderer
            .bind(&mut texture)
            .map_err(|error| anyhow::anyhow!("No se pudo enlazar FBO offscreen: {error:?}"))?;
        // La miniatura del Dock necesita el desenfoque horneado; la malla del Genie, no.
        let mut pixels_opt = None;
        let needs_baked_pass = has_glass && png_destination.is_some();
        for bake_blur in [true, false] {
            if bake_blur && !needs_baked_pass {
                continue;
            }
            {
                let mut frame = renderer
                    .render(&mut target, final_rect.size, Transform::Normal)
                    .map_err(|error| {
                        anyhow::anyhow!("No se pudo iniciar frame offscreen: {error:?}")
                    })?;
                let _ = frame.clear(Color32F::new(0.0, 0.0, 0.0, 0.0), &[offscreen_rect]);
                if let Some(blur) = blur_pipeline.as_deref_mut().filter(|_| bake_blur) {
                    let win_screen_origin = (window_loc_logical - output_origin_logical)
                        .to_physical_precise_round(scale);
                    let screen_win_rect =
                        Rectangle::new(win_screen_origin + final_rect.loc, final_rect.size);
                    blur.render_translucent_offscreen_blur(
                        &mut frame,
                        screen_size,
                        screen_win_rect,
                        offscreen_rect,
                        flags.is_branches,
                        flags.is_full_translucent,
                        scale,
                        win_phys_r,
                        should_round,
                        tone,
                    );
                }
                crate::window_corners::render_window_elements(
                    &mut frame,
                    scale,
                    &[offscreen_rect],
                    squircle_shader,
                    None,
                    &root_id,
                    &offscreen_win_elems,
                    ssd_elem.as_ref(),
                    offscreen_rect,
                    win_phys_r,
                    should_round,
                    is_firefox,
                    border,
                    None,
                    None,
                );
                if let Some(blur) = blur_pipeline
                    .as_deref_mut()
                    .filter(|_| has_glass && !is_maximized)
                {
                    let projection = *frame.projection();
                    let sidebar = crate::backend::translucent_window_highlight_clip(
                        offscreen_rect,
                        flags.is_branches,
                        flags.is_full_translucent,
                        scale,
                    );
                    let _ = frame.with_context(|gl| {
                        blur.render_glass_highlight_clipped(
                            gl,
                            &projection,
                            final_rect.size,
                            offscreen_rect,
                            sidebar,
                            corner_radius,
                            4.2,
                            scale,
                            is_dark_theme,
                            crate::backend::has_thin_rim(tone, sidebar.is_some()),
                        );
                    });
                }
                let _ = frame.finish().map_err(|error| {
                    anyhow::anyhow!("No se pudo finalizar frame offscreen: {error:?}")
                })?;
            }

            if png_destination.is_some() && pixels_opt.is_none() {
                let region = Rectangle::from_size(buf_size);
                let mapping = renderer
                    .copy_framebuffer(&target, region, Fourcc::Abgr8888)
                    .map_err(|error| {
                        anyhow::anyhow!("No se pudo leer el framebuffer de la ventana: {error:?}")
                    })?;
                let mapped = renderer.map_texture(&mapping).map_err(|error| {
                    anyhow::anyhow!("No se pudo mapear la miniatura capturada: {error:?}")
                })?;
                let expected_len = (final_rect.size.w as usize)
                    .checked_mul(final_rect.size.h as usize)
                    .and_then(|pixel_count| pixel_count.checked_mul(4))
                    .context("El tamaño de la miniatura excede el tamaño permitido")?;
                if mapped.len() != expected_len {
                    bail!(
                        "La miniatura tiene un tamaño inesperado: {} bytes, se esperaban {expected_len}",
                        mapped.len()
                    );
                }
                pixels_opt = Some(unpremultiply_rgba(&mapped));
            }
        }
        pixels_opt
    };

    if let (Some(destination), Some(pixels)) = (png_destination, pixels_opt) {
        let temporary = destination.with_extension("pending");
        let file = File::create(&temporary)
            .with_context(|| format!("No se pudo crear {}", temporary.display()))?;
        let mut encoder =
            png::Encoder::new(file, final_rect.size.w as u32, final_rect.size.h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = match encoder.write_header() {
            Ok(writer) => writer,
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                return Err(error).context("No se pudo iniciar la escritura de la miniatura PNG");
            }
        };
        if let Err(error) = writer.write_image_data(&pixels) {
            drop(writer);
            let _ = fs::remove_file(&temporary);
            return Err(error).context("No se pudo escribir la miniatura PNG");
        }
        drop(writer);
        if let Err(error) = fs::rename(&temporary, destination) {
            let _ = fs::remove_file(&temporary);
            return Err(error).with_context(|| {
                format!(
                    "No se pudo finalizar la miniatura {}",
                    destination.display()
                )
            });
        }
    }

    let logical_dx = (final_rect.loc.x as f64 / scale).round() as i32;
    let logical_dy = (final_rect.loc.y as f64 / scale).round() as i32;
    let logical_w = (final_rect.size.w as f64 / scale).round().max(1.0) as i32;
    let logical_h = (final_rect.size.h as f64 / scale).round().max(1.0) as i32;
    let win_rect_logical = Rectangle::new(
        (
            window_loc_logical.x + logical_dx,
            window_loc_logical.y + logical_dy,
        )
            .into(),
        (logical_w, logical_h).into(),
    );

    Ok(CapturedWindowOffscreen {
        glass,
        texture,
        win_rect_logical,
    })
}

fn unpremultiply_rgba(pixels: &[u8]) -> Vec<u8> {
    let mut out = pixels.to_vec();
    for px in out.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            let a_u16 = u16::from(a);
            px[0] = ((u16::from(px[0]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
            px[1] = ((u16::from(px[1]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
            px[2] = ((u16::from(px[2]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
        }
    }
    out
}

pub fn window_thumbnail_path(window_id: u64) -> Result<std::path::PathBuf> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .context("XDG_RUNTIME_DIR no está definido")?;
    Ok(runtime_dir.join(format!(
        "malus-window-thumbnail-{}-{window_id}.png",
        std::process::id()
    )))
}

fn orient_pixels(pixels: &[u8], row_len: usize, transform: Transform) -> Vec<u8> {
    match transform {
        Transform::Flipped180 => pixels
            .chunks_exact(row_len)
            .rev()
            .flat_map(|row| row.iter().rev().copied())
            .collect(),
        Transform::Flipped => pixels
            .chunks_exact(row_len)
            .rev()
            .flatten()
            .copied()
            .collect(),
        _ => pixels.to_vec(),
    }
}

pub fn write_capture_error(destination: &Path, error: &anyhow::Error) {
    if validate_destination(destination).is_err() {
        return;
    }
    let error_path = destination.with_extension("error");
    if let Err(write_error) = fs::write(&error_path, error.to_string()) {
        tracing::warn!(
            "No se pudo informar el fallo de captura en {}: {write_error}",
            error_path.display()
        );
    }
}

fn validate_destination(destination: &Path) -> Result<()> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .context("XDG_RUNTIME_DIR no está definido")?;
    let filename = destination
        .file_name()
        .and_then(|name| name.to_str())
        .context("La ruta de captura no tiene un nombre de archivo válido")?;
    if !destination.is_absolute()
        || destination.parent() != Some(runtime_dir.as_path())
        || !(filename.starts_with("malus-screenshot-")
            || filename.starts_with("malus-window-screenshot-"))
        || destination.extension().and_then(|ext| ext.to_str()) != Some("png")
    {
        bail!("La ruta de captura debe ser un PNG dentro de XDG_RUNTIME_DIR");
    }
    Ok(())
}

/// Dibuja una superficie sola, sobre gris, para mirarla en las pruebas.
#[cfg(test)]
pub fn paint_surface_to_png(
    renderer: &mut GlesRenderer,
    surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    size: Size<i32, Physical>,
    scale: f64,
    destination: &Path,
) {
    let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(renderer, surface, (0, 0), scale, 1.0, Kind::Unspecified);
    let mut texture: GlesTexture =
        renderer.create_buffer(Fourcc::Abgr8888, Size::<i32, BufferCoord>::from((size.w, size.h))).unwrap();
    let mut target = renderer.bind(&mut texture).unwrap();
    let full = [Rectangle::from_size(size)];
    let mut frame = renderer.render(&mut target, size, Transform::Normal).unwrap();
    frame.clear(Color32F::new(0.4, 0.45, 0.4, 1.0), &full).unwrap();
    smithay::backend::renderer::utils::draw_render_elements(&mut frame, scale, &elements, &full).unwrap();
    let _ = frame.finish().unwrap();
    capture_frame(renderer, &target, size, destination, Transform::Normal).unwrap();
}

#[cfg(test)]
mod tests {
    use super::{fit_in_video, orient_pixels, unpremultiply_rgba, validate_destination};
    use smithay::utils::{Rectangle, Transform};

    #[test]
    fn a_resized_window_still_fits_in_its_video() {
        let fit = |w, h| fit_in_video((w, h).into(), (800, 600).into());
        assert_eq!(fit(801, 600), Rectangle::from_size((801, 600).into()), "sin reescalar por un píxel");
        assert_eq!(fit(400, 300), Rectangle::new((200, 150).into(), (400, 300).into()));
        assert_eq!(fit(1600, 600), Rectangle::new((0, 150).into(), (800, 300).into()));
    }

    #[test]
    fn validates_screen_and_window_screenshot_destinations() {
        let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") else {
            return;
        };
        let base = std::path::PathBuf::from(runtime_dir);
        assert!(validate_destination(&base.join("malus-screenshot-1-2.png")).is_ok());
        assert!(validate_destination(&base.join("malus-screenshot-window-7-1-2.png")).is_ok());
        assert!(validate_destination(&base.join("malus-window-screenshot-7-1-2.png")).is_ok());
        assert!(validate_destination(&base.join("other-file.png")).is_err());
        assert!(validate_destination(&base.join("malus-screenshot-1-2.jpg")).is_err());
        assert!(validate_destination(std::path::Path::new("/tmp/malus-screenshot-1.png")).is_err());
    }

    #[test]
    fn flips_image_vertically_without_rotating_it() {
        let pixels = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

        assert_eq!(
            orient_pixels(&pixels, 8, Transform::Flipped),
            [9, 10, 11, 12, 13, 14, 15, 16, 1, 2, 3, 4, 5, 6, 7, 8]
        );
        assert_eq!(orient_pixels(&pixels, 8, Transform::Normal), pixels);
    }

    #[test]
    fn rotates_image_180_degrees() {
        let pixels = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

        assert_eq!(
            orient_pixels(&pixels, 8, Transform::Flipped180),
            [16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1]
        );
    }

    #[test]
    fn unpremultiplies_alpha_without_overflow_or_halo() {
        let input = [
            0, 0, 0, 0, // transparente
            10, 20, 30, 255, // opaco
            128, 64, 0, 128, // semitransparente
            255, 255, 255, 1, // clamp a 255 sin desbordamiento
        ];
        let out = unpremultiply_rgba(&input);
        assert_eq!(&out[0..4], &[0, 0, 0, 0]);
        assert_eq!(&out[4..8], &[10, 20, 30, 255]);
        assert_eq!(&out[8..12], &[255, 128, 0, 128]);
        assert_eq!(&out[12..16], &[255, 255, 255, 1]);
    }
}
