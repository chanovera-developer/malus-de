use super::*;
use malus_de_common::screenshot::ScreenshotDestination as Destination;
use std::path::PathBuf;
use ScreenshotUiMode::*;

const FULL_HD: (i32, i32) = (1920, 1080);

fn screen((w, h): (i32, i32)) -> Rectangle<i32, Logical> {
    Rectangle::from_size((w, h).into())
}

fn opened(size: (i32, i32), mode: ScreenshotUiMode) -> ScreenshotUiState {
    let mut ui = ScreenshotUiState::new();
    ui.open_with_mode(screen(size), "DP-1".to_string(), mode);
    ui
}

fn window_target(x: i32, y: i32, w: i32, h: i32) -> HoveredTarget {
    HoveredTarget {
        target: CaptureTarget::Window(7),
        rect: Rectangle::new((x, y).into(), (w, h).into()),
        radius: 14.0,
    }
}

/// Centro de un elemento de la barra.
fn spot(ui: &ScreenshotUiState, size: (i32, i32), item: ToolbarItem) -> Point<f64, Logical> {
    let (x, y, _, h) = ui.full_toolbar_rect(f64::from(size.0), f64::from(size.1));
    let (ix, iw) = ui.layout().slot(item).unwrap();
    Point::from((x + ix + iw * 0.5, y + h * 0.5))
}

/// Centro de una fila del menú.
fn menu_spot(ui: &ScreenshotUiState, size: (i32, i32), wanted: MenuItem) -> Point<f64, Logical> {
    let (x, y, w, _) = ui.menu_rect(f64::from(size.0), f64::from(size.1));
    let mut top = y + MENU_PAD;
    for row in ui.menu_rows() {
        if matches!(&row, MenuRow::Item(item, _) if *item == wanted) {
            return Point::from((x + w * 0.5, top + MENU_ROW * 0.5));
        }
        top += row.height();
    }
    panic!("no está en el menú: {wanted:?}");
}

fn press(ui: &mut ScreenshotUiState, size: (i32, i32), at: Point<f64, Logical>) -> ScreenshotPointerResult {
    ui.handle_pointer_button(screen(size), at, ButtonState::Pressed, false)
}

fn release(ui: &mut ScreenshotUiState, size: (i32, i32), at: Point<f64, Logical>) -> ScreenshotPointerResult {
    ui.handle_pointer_button(screen(size), at, ButtonState::Released, false)
}

fn prepare(ui: &mut ScreenshotUiState, size: (i32, i32), gpu_glass: bool) -> Option<()> {
    ui.prepare_frame(screen(size), 1.0, false, gpu_glass, !gpu_glass, Instant::now())
}

#[test]
fn toolbar_has_the_measures_of_the_original() {
    let layout = ToolbarLayout::new(true);
    // La de macOS mide 450 y 362; esta lleva un icono más, el de copiar texto.
    assert_eq!((layout.full_width - MODE_PITCH, layout.compact_width - MODE_PITCH), (450.0, 362.0));
    assert_eq!(layout.separators.map(|x| x - MODE_PITCH), [190.0, 261.0]);
    let recording = ToolbarLayout::new(false);
    assert!(recording.slot(ToolbarItem::StopRecording).is_none());
    let centers = [RecordFull, RecordWindow, RecordArea].map(|mode| {
        let (x, w) = recording.slot(ToolbarItem::Mode(mode)).unwrap();
        x + w * 0.5 - recording.separators[0]
    });
    assert_eq!(centers, [37.5, 37.5 + RECORD_PITCH, 37.5 + RECORD_PITCH * 2.0]);
    assert_eq!(recording.full_width - MODE_PITCH, 560.5);
    for layout in [layout, recording] {
        let mut end = 0.0;
        for (item, x, w) in &layout.items {
            assert!(*x >= end, "{item:?} pisa al anterior");
            end = x + w;
        }
        assert_eq!(end + TOOLBAR_PADDING, layout.full_width);
    }

    let mut ui = ScreenshotUiState::new();
    ui.is_recording = true;
    assert!(!ui.is_open(), "Grabar no debe bloquear el teclado ni el escritorio");
    ui.open_with_mode(screen(FULL_HD), "DP-1".into(), RecordFull);
    assert_eq!(ui.mode, CaptureArea);
    let stop = spot(&ui, FULL_HD, ToolbarItem::StopRecording);
    assert_eq!(press(&mut ui, FULL_HD, stop), ScreenshotPointerResult::StopRecording);
}

#[test]
fn toolbar_is_dragged_from_any_gap_and_stays_on_screen() {
    let mut ui = opened(FULL_HD, CaptureArea);
    let (x, y, w, h) = ui.full_toolbar_rect(1920.0, 1080.0);
    // El hueco entre el botón de cerrar y el primer icono.
    let gap = Point::from((x + 37.0, y + h * 0.5));
    assert_eq!(press(&mut ui, FULL_HD, gap), ScreenshotPointerResult::Consumed);
    ui.update_pointer_motion(screen(FULL_HD), Point::from((gap.x - 300.0, gap.y - 200.0)), None);
    assert_eq!(ui.full_toolbar_rect(1920.0, 1080.0), (x - 300.0, y - 200.0, w, h));
    assert!(ui.toolbar_alpha.to == 1.0, "al moverla no se esconde");

    ui.update_pointer_motion(screen(FULL_HD), Point::from((-500.0, -500.0)), None);
    let (left, top, ..) = ui.full_toolbar_rect(1920.0, 1080.0);
    assert_eq!((left, top), (SCREEN_MARGIN, TOOLBAR_MIN_Y));
    assert_eq!(release(&mut ui, FULL_HD, Point::from((0.0, 0.0))), ScreenshotPointerResult::Consumed);
    assert_eq!(ui.take_changed_config().unwrap().toolbar, Some([SCREEN_MARGIN, TOOLBAR_MIN_Y]));
    assert!(ui.take_changed_config().is_none());

    // Arriba no cabe el menú: se abre hacia abajo.
    let options = spot(&ui, FULL_HD, ToolbarItem::Options);
    press(&mut ui, FULL_HD, options);
    let (_, menu_y, _, menu_h) = ui.menu_rect(1920.0, 1080.0);
    assert!(menu_y > top && menu_y + menu_h < 1080.0);
}

#[test]
fn recording_a_window_works_like_capturing_it() {
    let mut ui = opened(FULL_HD, RecordWindow);
    let at = Point::from((300.0, 300.0));
    assert_eq!(press(&mut ui, FULL_HD, at), ScreenshotPointerResult::Consumed, "sin ventana no graba");
    ui.update_pointer_motion(screen(FULL_HD), at, Some(window_target(100, 100, 600, 400)));
    assert_eq!(ui.cursor(screen(FULL_HD)), CAMERA_CURSOR);
    assert_eq!(press(&mut ui, FULL_HD, at), ScreenshotPointerResult::TriggerAction);
    ui.handle_key_press(keysyms::KEY_space.into(), ModifiersState::default());
    assert_eq!(ui.mode, RecordArea);
    ui.handle_key_press(keysyms::KEY_space.into(), ModifiersState::default());
    assert_eq!(ui.mode, RecordWindow);
    assert_eq!(ScreenshotUiMode::parse(ui.config.mode.as_deref().unwrap()), Some(RecordWindow));
}

#[test]
fn capture_button_needs_a_target_in_window_mode() {
    let mut ui = opened(FULL_HD, CaptureWindow);
    let now = Instant::now();
    let later = now + ACTION_FADE * 2;
    let width = |ui: &ScreenshotUiState, at| ui.toolbar_rect(1920.0, 1080.0, at).2;
    let layout = ui.layout();
    assert_eq!(width(&ui, now), layout.compact_width);
    let outside = Point::from((300.0, 300.0));
    assert_eq!(press(&mut ui, FULL_HD, outside), ScreenshotPointerResult::Consumed);
    assert!(!ui.handle_key_press(keysyms::KEY_Return.into(), ModifiersState::default()));

    // Al señalar una ventana la barra crece hacia la derecha, sin mover el borde izquierdo.
    let left = ui.toolbar_rect(1920.0, 1080.0, now).0;
    ui.pointer_motion_at(screen(FULL_HD), outside, Some(window_target(100, 100, 600, 400)), now);
    let half = width(&ui, now + ACTION_FADE / 2);
    assert!(half > layout.compact_width && half < layout.full_width);
    assert_eq!(width(&ui, later), layout.full_width);
    assert_eq!(ui.toolbar_rect(1920.0, 1080.0, later).0, left);

    // Encima de la barra sigue señalada, para poder pulsar el botón.
    let action = spot(&ui, FULL_HD, ToolbarItem::Action);
    ui.pointer_motion_at(screen(FULL_HD), action, None, later);
    assert!(ui.target.is_some());
    assert_eq!(
        ui.pointer_button_at(screen(FULL_HD), action, ButtonState::Pressed, false, later),
        ScreenshotPointerResult::TriggerAction
    );
    // Y un clic en la ventana la captura; con Alt, sin sombra.
    assert_eq!(
        ui.handle_pointer_button(screen(FULL_HD), outside, ButtonState::Pressed, true),
        ScreenshotPointerResult::TriggerAction
    );
    assert!(ui.without_shadow);
}

#[test]
fn menu_changes_the_settings_and_closes() {
    let mut ui = opened(FULL_HD, CaptureArea);
    assert_eq!(ui.destination(), Destination::Desktop);
    let choose = |ui: &mut ScreenshotUiState, item| {
        let options = spot(ui, FULL_HD, ToolbarItem::Options);
        press(ui, FULL_HD, options);
        assert!(ui.show_options_menu);
        let at = menu_spot(ui, FULL_HD, item);
        ui.update_pointer_motion(screen(FULL_HD), at, None);
        assert_eq!(ui.hovered_menu_item, Some(item));
        let result = press(ui, FULL_HD, at);
        assert!(!ui.show_options_menu);
        result
    };
    choose(&mut ui, MenuItem::Save(Destination::Clipboard));
    choose(&mut ui, MenuItem::Timer(5));
    choose(&mut ui, MenuItem::Thumbnail);
    choose(&mut ui, MenuItem::Pointer);
    let saved = ui.take_changed_config().unwrap();
    assert_eq!(saved.destination, Some(Destination::Clipboard));
    assert!(saved.timer_seconds == 5 && !saved.floating_thumbnail && saved.show_pointer);
    assert_eq!(choose(&mut ui, MenuItem::OtherFolder), ScreenshotPointerResult::ChooseFolder);

    // Una grabación no cabe en el portapapeles: va a su carpeta.
    ui.set_mode(RecordFull);
    assert_eq!(ui.destination(), Destination::Screenshots);
    assert!(!ui.menu_rows().iter().any(|r| matches!(r, MenuRow::Item(MenuItem::Pointer, _))));
    choose(&mut ui, MenuItem::Lossless);
    assert!(ui.config.lossless_video);

    // La carpeta elegida aparece con su nombre.
    ui.config.folder = Some(PathBuf::from("/tmp/Proyecto con un nombre larguísimo de verdad"));
    ui.config.destination = Some(Destination::Folder);
    assert!(ui.is_checked(MenuItem::Save(Destination::Folder)));
    let name = ui.menu_rows().into_iter().find_map(|r| match r {
        MenuRow::Item(MenuItem::Save(Destination::Folder), name) => Some(name),
        _ => None,
    });
    assert_eq!(name.unwrap().chars().count(), 26);
}

#[test]
fn settings_are_restored_on_opening() {
    let mut ui = opened(FULL_HD, CaptureArea);
    let window = spot(&ui, FULL_HD, ToolbarItem::Mode(CaptureWindow));
    press(&mut ui, FULL_HD, window);
    ui.selection = SelectionArea { x: 50.0, y: 60.0, width: 300.0, height: 200.0 };
    let saved = ui.take_changed_config().unwrap();
    assert_eq!(saved.mode.as_deref(), Some("window"));

    let mut other = ScreenshotUiState::new();
    other.apply_config(saved.clone());
    other.open(screen(FULL_HD), "DP-1".into());
    assert_eq!(other.mode, CaptureWindow);
    assert_eq!((other.selection.x, other.selection.width), (50.0, 300.0));

    other.config.remember_selection = false;
    other.config_changed = true;
    assert_eq!(other.take_changed_config().unwrap().selection, None);
    for mode in ScreenshotUiMode::ALL {
        assert_eq!(ScreenshotUiMode::parse(mode.as_str()), Some(mode));
    }
}

#[test]
fn space_toggles_area_and_window_and_escape_closes_step_by_step() {
    let mut ui = opened(FULL_HD, CaptureArea);
    let key = |ui: &mut ScreenshotUiState, sym: u32| ui.handle_key_press(sym.into(), ModifiersState::default());
    key(&mut ui, keysyms::KEY_space);
    assert_eq!(ui.mode, CaptureWindow);
    key(&mut ui, keysyms::KEY_space);
    assert_eq!(ui.mode, CaptureArea);
    assert!(key(&mut ui, keysyms::KEY_Return));
    ui.show_options_menu = true;
    key(&mut ui, keysyms::KEY_Escape);
    assert!(ui.is_open() && !ui.show_options_menu);
    key(&mut ui, keysyms::KEY_Escape);
    assert!(!ui.is_open());
}

#[test]
fn pointer_and_badge_follow_the_selection() {
    let mut ui = opened(FULL_HD, CaptureArea);
    ui.selection = SelectionArea { x: 400.0, y: 200.0, width: 500.0, height: 300.0 };
    let geo = screen(FULL_HD);
    let cursor = |ui: &mut ScreenshotUiState, x: f64, y: f64| {
        ui.update_pointer_motion(geo, Point::from((x, y)), None);
        ui.cursor(geo)
    };
    assert_eq!(cursor(&mut ui, 402.0, 199.0), CursorIcon::NwseResize);
    // El borde entero sirve, no solo el tirador.
    assert_eq!(cursor(&mut ui, 480.0, 203.0), CursorIcon::NsResize);
    assert_eq!(cursor(&mut ui, 900.0, 300.0), CursorIcon::EwResize);
    assert_eq!(cursor(&mut ui, 600.0, 350.0), CursorIcon::Grab);
    assert_eq!(cursor(&mut ui, 100.0, 100.0), CursorIcon::Crosshair);
    let bar = spot(&ui, FULL_HD, ToolbarItem::Options);
    assert_eq!(cursor(&mut ui, bar.x, bar.y), CursorIcon::Default);
    assert!(ui.badge(1920.0, 1080.0).is_none());

    // Al redimensionar, las medidas van junto al borde, por fuera.
    press(&mut ui, FULL_HD, Point::from((400.0, 350.0)));
    ui.update_pointer_motion(geo, Point::from((350.0, 350.0)), None);
    let (text, (x, y, w, h)) = ui.badge(1920.0, 1080.0).unwrap();
    assert_eq!(text, "550 × 300");
    assert_eq!((x + w, y + h * 0.5), (350.0 - BADGE_GAP, 350.0));
    assert_eq!(ui.toolbar_alpha.to, 1.0, "la barra no estorba");
    // Pegada al borde de la pantalla pasa adentro.
    ui.update_pointer_motion(geo, Point::from((-50.0, 350.0)), None);
    assert!(ui.badge(1920.0, 1080.0).unwrap().1 .0 >= BADGE_GAP);
    release(&mut ui, FULL_HD, Point::from((0.0, 350.0)));

    // Al moverla no hay medidas, el puntero agarra y la barra se aparta.
    press(&mut ui, FULL_HD, Point::from((600.0, 350.0)));
    assert_eq!(ui.cursor(geo), CursorIcon::Grabbing);
    assert!(ui.badge(1920.0, 1080.0).is_none());
    assert_eq!(ui.toolbar_alpha.to, 0.0);
    let gone = Instant::now() + TOOLBAR_FADE * 2;
    ui.prepare_frame(geo, 1.0, false, true, false, gone).unwrap();
    assert!(ui.painted.pieces.is_empty());
    release(&mut ui, FULL_HD, Point::from((600.0, 350.0)));
    assert_eq!(ui.toolbar_alpha.to, 1.0);

    // Redimensionar por encima de la barra también la aparta.
    let (bx, by, ..) = ui.full_toolbar_rect(1920.0, 1080.0);
    ui.selection = SelectionArea { x: bx, y: 300.0, width: 400.0, height: 300.0 };
    press(&mut ui, FULL_HD, Point::from((bx + 200.0, 600.0)));
    assert_eq!(ui.toolbar_alpha.to, 1.0);
    ui.update_pointer_motion(geo, Point::from((bx + 200.0, by + 10.0)), None);
    assert_eq!(ui.toolbar_alpha.to, 0.0);
    release(&mut ui, FULL_HD, Point::from((bx + 200.0, by + 10.0)));

    ui.set_mode(CaptureFull);
    assert_eq!(cursor(&mut ui, 600.0, 350.0), CAMERA_CURSOR);
    ui.set_mode(CaptureWindow);
    assert_eq!(cursor(&mut ui, 600.0, 350.0), CursorIcon::Default);
}

#[test]
fn tooltips_wait_and_center_on_their_icon() {
    let mut ui = opened(FULL_HD, CaptureArea);
    let at = spot(&ui, FULL_HD, ToolbarItem::Mode(CaptureWindow));
    let now = Instant::now();
    ui.pointer_motion_at(screen(FULL_HD), at, None, now);
    assert!(ui.tooltip(1920.0, 1080.0, now).is_none());
    let (_, (x, y, w, h)) = ui.tooltip(1920.0, 1080.0, now + TOOLTIP_DELAY).unwrap();
    assert!((x + w * 0.5 - at.x).abs() <= 1.0);
    assert_eq!(y + h + TOOLTIP_GAP, ui.full_toolbar_rect(1920.0, 1080.0).1);
    ui.show_options_menu = true;
    assert!(ui.tooltip(1920.0, 1080.0, now + TOOLTIP_DELAY).is_none());
}

#[test]
fn click_on_secondary_monitor_does_not_corrupt_selection_or_panic() {
    let mut ui = opened((2560, 1440), CaptureArea);
    let result = press(&mut ui, (2560, 1440), Point::from((3679.0, 789.0)));
    assert_eq!(result, ScreenshotPointerResult::Ignored);
    assert!(prepare(&mut ui, (2560, 1440), false).is_some());
}

#[test]
fn near_edge_click_and_out_of_bounds_selection_never_panic_on_render() {
    let size = (2560, 1440);
    let mut ui = opened(size, CaptureArea);
    // Clic pegado a la esquina inferior derecha (a 1 px del borde)
    assert_eq!(press(&mut ui, size, Point::from((2559.0, 1439.0))), ScreenshotPointerResult::Consumed);
    assert!(prepare(&mut ui, size, false).is_some());
    // Arrastre que sobresale hacia otro monitor a la derecha
    ui.update_pointer_motion(screen(size), Point::from((3679.0, 1800.0)), None);
    assert!(prepare(&mut ui, size, false).is_some());

    // Selección guardada de una pantalla más grande
    ui.selection = SelectionArea { x: 2600.0, y: 1500.0, width: 200.0, height: 200.0 };
    assert!(prepare(&mut ui, size, false).is_some());
    ui.open(screen(size), "DP-1".to_string());
    assert!(ui.selection.x + ui.selection.width <= 2560.0);
    assert!(ui.selection.y + ui.selection.height <= 1440.0);
    assert!(prepare(&mut ui, size, false).is_some());
}

#[test]
fn resize_handles_near_edges_with_small_selection_never_panic() {
    let geo = screen((2560, 1440));
    let handles = HandleType::RESIZE.into_iter().chain([HandleType::MoveBox, HandleType::NewSelection]);
    for handle in handles {
        for (x, y) in [(0.0, 0.0), (2550.0, 1430.0)] {
            let area = SelectionArea { x, y, width: 10.0, height: 10.0 };
            let mut ui = opened((2560, 1440), CaptureArea);
            ui.selection = area;
            ui.drag_start_area = area;
            ui.drag_start_pointer = (x, y);
            ui.active_handle = handle;
            for to in [(-200.0, -200.0), (4000.0, 3000.0)] {
                ui.update_pointer_motion(geo, Point::from(to), None);
                assert!(ui.selection.x >= 0.0 && ui.selection.y >= 0.0);
                assert!(ui.selection.x + ui.selection.width <= 2560.0);
                assert!(ui.selection.y + ui.selection.height <= 1440.0);
                if let Some((_, (bx, by, bw, bh))) = ui.badge(2560.0, 1440.0) {
                    assert!(bx >= 0.0 && by >= 0.0 && bx + bw <= 2560.0 && by + bh <= 1440.0);
                }
            }
        }
    }
}

#[test]
fn clamp_selection_handles_nan_and_tiny_outputs() {
    let clamped = clamp_selection_to_bounds(
        SelectionArea { x: f64::NAN, y: f64::INFINITY, width: f64::NEG_INFINITY, height: f64::NAN },
        6.0,
        6.0,
    );
    assert!(clamped.x.is_finite() && clamped.y.is_finite());
    assert!(clamped.width.is_finite() && clamped.height.is_finite());
    assert!(clamped.x + clamped.width <= 6.0);
    assert!(clamped.y + clamped.height <= 6.0);
}

fn pixels(buffer: &mut smithay::backend::renderer::element::memory::MemoryRenderBuffer) -> Vec<u8> {
    let mut data = Vec::new();
    let _ = buffer.render().draw(|dst| {
        data = dst.to_vec();
        Ok::<_, ()>(Vec::new())
    });
    data
}

/// Lo que se ve al juntar los trozos de Cairo y los rellenos lisos de la capa de abajo. Falla si algo
/// se solapa.
fn composed(ui: &mut ScreenshotUiState, w: usize, h: usize) -> Vec<u8> {
    let mut px = vec![0u8; w * h * 4];
    let mut used = vec![false; w * h];
    let mut put = |rect: Rectangle<i32, Physical>, color: &dyn Fn(usize) -> [u8; 4]| {
        for i in 0..(rect.size.w * rect.size.h) as usize {
            let x = rect.loc.x as usize + i % rect.size.w as usize;
            let y = rect.loc.y as usize + i / rect.size.w as usize;
            let at = y * w + x;
            assert!(!std::mem::replace(&mut used[at], true), "se solapan en {x},{y}");
            px[at * 4..at * 4 + 4].copy_from_slice(&color(i));
        }
    };
    for tile in &mut ui.painted.tiles {
        let data = pixels(&mut tile.buffer);
        put(tile.rect, &|i| data[i * 4..i * 4 + 4].try_into().unwrap());
    }
    for (rect, color) in &ui.painted.solids {
        let c = [color.b(), color.g(), color.r(), color.a()].map(|v| (v * 255.0).round() as u8);
        put(*rect, &|_| c);
    }
    px
}

#[test]
fn tiles_and_flat_fills_match_the_whole_layer_painted_at_once() {
    for scale in [1.75, 1.0, 1.25] {
        let size = (1200, 700);
        let geo = screen(size);
        let (w, h) = ((1200.0 * scale) as usize, (700.0 * scale) as usize);
        // El mismo estado de un caso al siguiente: así también se prueba lo que se reaprovecha.
        let mut ui = opened(size, CaptureArea);
        let area = |x, y, width, height| SelectionArea { x, y, width, height };
        let some = area(40.0, 60.0, 24.0, 31.0);
        for (mode, selection, handle, target) in [
            (CaptureArea, area(200.0, 180.0, 500.0, 300.0), HandleType::None, None),
            (CaptureArea, area(203.4, 181.7, 500.0, 300.0), HandleType::West, None),
            (CaptureArea, area(300.37, 150.61, 420.2, 480.0), HandleType::North, None),
            (CaptureArea, area(0.0, 0.0, 1200.0, 700.0), HandleType::SouthEast, None),
            (CaptureArea, area(0.0, 0.0, 1100.0, 690.0), HandleType::None, None),
            (OcrArea, area(1190.0, 690.0, 10.0, 10.0), HandleType::NorthWest, None),
            (RecordArea, some, HandleType::NewSelection, None),
            (RecordFull, some, HandleType::None, None),
            (CaptureFull, some, HandleType::None, None),
            (CaptureWindow, some, HandleType::None, None),
            (RecordWindow, some, HandleType::None, Some(window_target(100, 90, 640, 480))),
            (CaptureWindow, some, HandleType::None, Some(window_target(100, 90, 640, 480))),
            (CaptureWindow, some, HandleType::None, Some(window_target(0, 300, 1200, 400))),
            (CaptureWindow, some, HandleType::None, Some(window_target(500, 300, 5, 5))),
        ] {
            ui.mode = mode;
            ui.selection = selection;
            ui.active_handle = handle;
            ui.target = target;
            ui.prepare_frame(geo, scale, true, true, false, Instant::now()).unwrap();
            let got = composed(&mut ui, w, h);
            let painted: i32 = ui.painted.tiles.iter().map(|t| t.rect.size.w * t.rect.size.h).sum();
            assert!(painted < (w * h) as i32 / 4, "{mode:?}: Cairo pinta {painted} px");

            let mut whole = ImageSurface::create(Format::ARgb32, w as i32, h as i32).unwrap();
            {
                let ctx = Context::new(&whole).unwrap();
                ctx.scale(scale, scale);
                ui.draw_under(&ctx, 1200.0, 700.0);
            }
            let want = whole.data().unwrap().to_vec();
            let differs = got.iter().zip(&want).position(|(a, b)| a != b);
            assert_eq!(
                differs.map(|i| (i / 4 % w, i / 4 / w, got[i], want[i])),
                None,
                "{mode:?} a escala {scale}"
            );
        }
    }
}

#[test]
fn pieces_leave_the_body_to_the_gpu_and_reuse_what_did_not_change() {
    let mut ui = opened(FULL_HD, CaptureFull);
    ui.show_options_menu = true;
    prepare(&mut ui, FULL_HD, true).unwrap();
    assert!(ui.painted.tiles.is_empty() && ui.painted.solids.is_empty(), "sin selección no se oscurece nada");
    assert_eq!(ui.painted.pieces.len(), 2);
    for piece in &mut ui.painted.pieces {
        assert!(piece.mask.is_none());
        let data = pixels(&mut piece.tile.buffer);
        let w = piece.tile.rect.size.w as usize;
        // Junto al borde de arriba, lejos de cualquier botón, no hay relleno.
        assert_eq!(data[(4 * w + w / 2) * 4 + 3], 0);
        assert!(data.iter().any(|v| *v != 0));
    }

    // Sin el shader, el cuerpo lo pinta Cairo y hace falta la silueta.
    prepare(&mut ui, FULL_HD, false).unwrap();
    for piece in &mut ui.painted.pieces {
        let data = pixels(&mut piece.tile.buffer);
        let (w, h) = (piece.tile.rect.size.w as usize, piece.tile.rect.size.h as usize);
        let mask = piece.mask.as_ref().unwrap();
        assert_eq!(mask.len(), data.len());
        let middle = ((h / 2) * w + w / 2) * 4 + 3;
        assert!(mask[middle] == 255 && data[middle] > 100 && mask[3] == 0);
    }

    // Al cerrar no se queda con la memoria.
    ui.close();
    assert!(ui.painted.pieces.is_empty() && ui.painted.tiles.is_empty());
}

#[test]
fn camera_cursor_is_opaque_in_the_middle_and_clear_outside() {
    for size in [16, 24, 48, 96] {
        let (px, (w, h), hot) = camera_cursor(size).unwrap();
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert_eq!(w, size as i32);
        let alpha = |x: i32, y: i32| px[((y * w + x) * 4 + 3) as usize];
        assert!(alpha(hot.0, hot.1) == 255 && alpha(0, 0) == 0 && alpha(w - 1, h - 1) == 0);
    }
}

/// Dibuja la interfaz en la gráfica sobre una imagen y la guarda, para mirarla.
///
/// `MALUS_TEST_BACKDROP` es un PNG RGBA; `MALUS_TEST_OUT`, la carpeta de salida.
#[test]
#[ignore = "necesita una gráfica"]
fn paint_every_state_to_a_file() {
    use smithay::backend::allocator::{gbm::GbmDevice, Fourcc};
    use smithay::backend::egl::{EGLContext, EGLDisplay};
    use smithay::backend::renderer::{gles::GlesRenderer, Bind, Color32F, ExportMem, Frame, ImportMem, Offscreen, Renderer};
    use smithay::utils::{Buffer, Size, Transform};

    let out = PathBuf::from(std::env::var("MALUS_TEST_OUT").unwrap());
    let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
    let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
    let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();
    let mut blur = renderer.with_context(crate::blur::GaussianBlur::new).unwrap().unwrap();

    let decoder = png::Decoder::new(std::fs::File::open(std::env::var("MALUS_TEST_BACKDROP").unwrap()).unwrap());
    let mut reader = decoder.read_info().unwrap();
    let mut image = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut image).unwrap();
    let (w, h) = (info.width as i32, info.height as i32);
    let backdrop = renderer.import_memory(&image, Fourcc::Abgr8888, (w, h).into(), false).unwrap();
    let scale = 2.0;
    let size = (w / 2, h / 2);
    let physical = Size::<i32, Physical>::from((w, h));
    let full = [Rectangle::from_size(physical)];

    let mut shoot = |name: &str, ui: &mut ScreenshotUiState, dark: bool| {
        std::thread::sleep(Duration::from_millis(500));
        let frame_ui = ui.render_frame(&mut renderer, screen(size), scale, dark, true).unwrap();
        let mut texture: smithay::backend::renderer::gles::GlesTexture =
            renderer.create_buffer(Fourcc::Abgr8888, Size::<i32, Buffer>::from((w, h))).unwrap();
        let mut target = renderer.bind(&mut texture).unwrap();
        let mut frame = renderer.render(&mut target, physical, Transform::Normal).unwrap();
        let _ = frame.clear(Color32F::BLACK, &full);
        let _ = frame.render_texture_from_to(
            &backdrop, Rectangle::from_size((w, h).into()).to_f64(), full[0], &full, &[], Transform::Normal, 1.0, None, &[],
        );
        let projection = *frame.projection();
        crate::backend::draw_capture_ui(&mut frame, Some(&mut blur), &projection, physical, &frame_ui, &full);
        let _ = frame.finish().unwrap();
        let mapping = renderer
            .copy_framebuffer(&target, Rectangle::from_size((w, h).into()), Fourcc::Abgr8888)
            .unwrap();
        let data = renderer.map_texture(&mapping).unwrap();
        let file = std::fs::File::create(out.join(format!("{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(file, w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.write_header().unwrap().write_image_data(data).unwrap();
    };

    let mut ui = opened(size, CaptureArea);
    shoot("area", &mut ui, false);
    let at = spot(&ui, size, ToolbarItem::Mode(CaptureWindow));
    ui.update_pointer_motion(screen(size), at, None);
    shoot("tooltip-dark", &mut ui, true);
    ui.selection = SelectionArea { x: 500.0, y: 200.0, width: 500.0, height: 300.0 };
    press(&mut ui, size, Point::from((500.0, 350.0)));
    ui.update_pointer_motion(screen(size), Point::from((400.0, 350.0)), None);
    shoot("resize", &mut ui, false);
    release(&mut ui, size, Point::from((400.0, 350.0)));

    ui.set_mode(CaptureWindow);
    ui.update_pointer_motion(screen(size), Point::from((200.0, 200.0)), Some(window_target(100, 80, 900, 560)));
    shoot("window", &mut ui, false);
    ui.set_mode(CaptureWindow);
    ui.target = None;
    ui.action.jump(0.0);
    shoot("window-empty", &mut ui, true);

    ui.set_mode(CaptureFull);
    ui.action.jump(1.0);
    ui.show_options_menu = true;
    ui.hovered_menu_item = Some(MenuItem::Timer(5));
    shoot("menu", &mut ui, false);
    ui.set_mode(RecordFull);
    ui.show_options_menu = true;
    shoot("menu-video-dark", &mut ui, true);
    ui.show_options_menu = false;
    shoot("record-full", &mut ui, false);
    ui.set_mode(RecordWindow);
    ui.update_pointer_motion(screen(size), Point::from((200.0, 200.0)), Some(window_target(100, 80, 900, 560)));
    shoot("record-window-dark", &mut ui, true);
    ui.set_mode(RecordArea);
    shoot("record-area", &mut ui, false);
    ui.close();
    ui.is_recording = true;
    ui.open_with_mode(screen(size), "DP-1".into(), CaptureArea);
    shoot("recording", &mut ui, false);
}
