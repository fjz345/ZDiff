use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui;
use tempfile::{TempDir, tempdir};
use zdiff::universal_path::UniversalPath;
use zdiff_folder::{
    filter::{PathFilter, PatternList},
    fs::FileSystemModel,
};

use super::{
    ZApp, folder_mode,
    state::{AppState, AppStateCtx},
};
use crate::{
    clipboard,
    folder::{
        roots::Side,
        tree_cursor::TreeCursor,
        tree_filter::{StateClass, StateSet},
        view::FolderView,
    },
    keybindings::FileAction,
    ui_egui::{
        merge_pane::{MergeView, merge_request},
        text_mode::TextMode,
    },
    viewer::{ViewerKind, Viewers, hex_strings::HexMode},
};
use zcommon_ui::keymap::Shortcut;
use zdiff::myers::MyersDiffAlgorithm;

const FRAME_AT_60_HZ: Duration = Duration::from_micros(16_667);
const SCREEN: egui::Vec2 = egui::vec2(1600.0, 1000.0);

fn text_pair(dir: &Path) -> [PathBuf; 2] {
    let line = |i: usize, changed: bool| {
        let (ty, add) = if changed { ("i64", 2) } else { ("i32", 1) };
        format!("fn function_{i}(x: {ty}) -> {ty} {{ let y = x * {i}; y + {add} }}\n")
    };
    let (mut source, mut target) = (String::new(), String::new());
    for i in 0..30_000 {
        source.push_str(&line(i, false));
        target.push_str(&line(i, i % 30 == 0));
    }
    write_pair(dir, "txt", source.as_bytes(), target.as_bytes())
}

fn strings_pair(dir: &Path) -> [PathBuf; 2] {
    let string = |i: usize, changed: bool| {
        let word = if changed { "NUMBER" } else { "number" };
        format!("string {word} {i} here\0\0\x01\x02").into_bytes()
    };
    let (mut source, mut target) = (Vec::new(), Vec::new());
    for i in 0..20_000 {
        source.extend(string(i, false));
        target.extend(string(i, i % 25 == 0));
    }
    write_pair(dir, "bin", &source, &target)
}

fn write_pair(dir: &Path, ext: &str, source: &[u8], target: &[u8]) -> [PathBuf; 2] {
    let paths = [dir.join(format!("a.{ext}")), dir.join(format!("b.{ext}"))];
    std::fs::write(&paths[0], source).unwrap();
    std::fs::write(&paths[1], target).unwrap();
    paths
}

fn run_frame(
    ctx: &egui::Context,
    app: &mut ZApp,
    width: f32,
    events: Vec<egui::Event>,
) -> (Duration, egui::FullOutput) {
    let mut frame = eframe::Frame::_new_kittest();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, SCREEN.y),
        )),
        events,
        ..Default::default()
    };
    let start = Instant::now();
    let mut output = ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame));
    let _ = ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
    (start.elapsed(), output)
}

fn repaint_delay(output: &egui::FullOutput) -> Duration {
    output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

fn loaded_app(paths: &[PathBuf; 2], setup: impl FnOnce(&mut AppStateCtx)) -> (egui::Context, ZApp) {
    let mut app = ZApp::new();
    let state = app.state.as_mut().unwrap().ctx_mut();
    state.file_1.set_path(UniversalPath::from(paths[0].clone()));
    state.file_2.set_path(UniversalPath::from(paths[1].clone()));
    setup(state);
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        run_frame(&ctx, &mut app, SCREEN.x, Vec::new());
        let diff = &mut app.state.as_mut().unwrap().ctx_mut().diff_processor;
        if diff.get_minimal_diff_ctx().is_some() && diff.in_progress_input.is_none() {
            break;
        }
        assert!(Instant::now() < deadline, "the diff never finished");
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..10 {
        run_frame(&ctx, &mut app, SCREEN.x, Vec::new());
    }
    (ctx, app)
}

fn median_frame(
    ctx: &egui::Context,
    app: &mut ZApp,
    frames: usize,
    mut width_and_events: impl FnMut(usize) -> (f32, Vec<egui::Event>),
) -> Duration {
    let mut times: Vec<Duration> = (0..frames)
        .map(|i| {
            let (width, events) = width_and_events(i);
            run_frame(ctx, app, width, events).0
        })
        .collect();
    times.sort();
    times[frames / 2]
}

fn pointer_over_rows(i: usize) -> (f32, Vec<egui::Event>) {
    let pos = egui::pos2(300.0 + i as f32 * 23.0, 300.0 + i as f32 * 9.0);
    (SCREEN.x, vec![egui::Event::PointerMoved(pos)])
}

fn assert_idle_and_pointer_moved_frames_fit(ctx: &egui::Context, app: &mut ZApp) {
    let idle = median_frame(ctx, app, 31, |_| (SCREEN.x, Vec::new()));
    let pointer_moved = median_frame(ctx, app, 31, pointer_over_rows);

    assert!(idle < FRAME_AT_60_HZ, "idle frame took {idle:?}");
    assert!(
        pointer_moved < FRAME_AT_60_HZ,
        "pointer-moved frame took {pointer_moved:?}"
    );
}

#[test]
fn idle_and_pointer_moved_frames_of_a_30k_line_diff_fit_a_60_hz_frame() {
    let dir = tempdir().unwrap();
    let (ctx, mut app) = loaded_app(&text_pair(dir.path()), |_| {});

    assert_idle_and_pointer_moved_frames_fit(&ctx, &mut app);
}

#[test]
fn idle_and_pointer_moved_frames_of_a_20k_string_strings_diff_fit_a_60_hz_frame() {
    let dir = tempdir().unwrap();
    let (ctx, mut app) = loaded_app(&strings_pair(dir.path()), |state| {
        state.hex_settings.mode = HexMode::Strings;
    });

    assert_idle_and_pointer_moved_frames_fit(&ctx, &mut app);
}

#[test]
fn idle_and_pointer_moved_frames_of_a_30k_line_patch_fit_a_60_hz_frame() {
    let dir = tempdir().unwrap();
    let (ctx, mut app) = loaded_app(&text_pair(dir.path()), |state| {
        state.text_mode = TextMode::Patch;
    });

    assert_idle_and_pointer_moved_frames_fit(&ctx, &mut app);
}

fn assert_resizes_fit(paths: &[PathBuf; 2], strings: bool) {
    let (ctx, mut app) = loaded_app(paths, |state| {
        state.word_wrap = true;
        if strings {
            state.hex_settings.mode = HexMode::Strings;
        }
    });

    let resizing = median_frame(&ctx, &mut app, 21, |i| {
        (SCREEN.x + (i % 2) as f32 * 7.0, Vec::new())
    });

    assert!(resizing < FRAME_AT_60_HZ, "resized frame took {resizing:?}");
}

#[test]
fn resizing_a_wrapped_30k_line_diff_fits_a_60_hz_frame() {
    let dir = tempdir().unwrap();
    assert_resizes_fit(&text_pair(dir.path()), false);
}

#[test]
fn resizing_a_wrapped_20k_string_strings_diff_fits_a_60_hz_frame() {
    let dir = tempdir().unwrap();
    assert_resizes_fit(&strings_pair(dir.path()), true);
}

fn repaint_delay_after_pointer_motion(
    ctx: &egui::Context,
    app: &mut ZApp,
    at: egui::Pos2,
) -> Duration {
    for step in [egui::vec2(0.0, 0.0), egui::vec2(2.0, 1.0)] {
        run_frame(
            ctx,
            app,
            SCREEN.x,
            vec![egui::Event::PointerMoved(at + step)],
        );
    }
    let frames_until_hover_tooltips_show = (ctx.style().interaction.tooltip_delay
        / egui::RawInput::default().predicted_dt)
        .ceil() as usize;
    for _ in 0..frames_until_hover_tooltips_show + 20 {
        run_frame(ctx, app, SCREEN.x, Vec::new());
    }
    repaint_delay(&run_frame(ctx, app, SCREEN.x, Vec::new()).1)
}

#[test]
fn an_idle_diff_with_the_frame_time_breakdown_open_stops_repainting() {
    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"a\nb\n", b"a\nc\n");
    let (ctx, mut app) = loaded_app(&pair, |_| {});
    app.show_frame_breakdown = true;

    assert_eq!(
        repaint_delay_after_pointer_motion(&ctx, &mut app, egui::pos2(400.0, 400.0)),
        Duration::MAX
    );
}

#[test]
fn the_fps_label_turning_idle_costs_one_frame() {
    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"a\nb\n", b"a\nc\n");
    let (ctx, mut app) = loaded_app(&pair, |_| {});
    app.show_frame_breakdown = true;
    repaint_delay_after_pointer_motion(&ctx, &mut app, egui::pos2(400.0, 400.0));

    std::thread::sleep(Duration::from_millis(1300));
    assert!(ctx.has_requested_repaint());
    let idle_frame = repaint_delay(&run_frame(&ctx, &mut app, SCREEN.x, Vec::new()).1);
    std::thread::sleep(Duration::from_millis(1300));

    assert_eq!(idle_frame, Duration::MAX);
    assert!(!ctx.has_requested_repaint());
}

fn mouse_button_click(button: egui::PointerButton) -> Vec<egui::Event> {
    [true, false]
        .map(|pressed| egui::Event::PointerButton {
            pos: egui::Pos2::ZERO,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        })
        .to_vec()
}

#[test]
fn the_mouse_back_and_forward_buttons_close_and_reopen_a_folder_view() {
    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"a\nb\n", b"a\nc\n");
    let (ctx, mut app) = loaded_app(&pair, |_| {});
    let folder = dir.path().to_string_lossy().into_owned();
    let shown_after =|app: &mut ZApp, events: Vec<egui::Event>| {
        run_frame(&ctx, app, SCREEN.x, events);
        run_frame(&ctx, app, SCREEN.x, Vec::new());
        let state = app.state.as_mut().unwrap().ctx_mut();
        state.browser_folders.clone()
    };

    app.state.as_mut().unwrap().ctx_mut().browser_folders[0] = Some(folder.clone());
    assert_eq!(
        shown_after(&mut app, Vec::new()),
        [Some(folder.clone()), None]
    );
    assert_eq!(
        shown_after(&mut app, mouse_button_click(egui::PointerButton::Extra1)),
        [None, None]
    );
    assert_eq!(
        shown_after(&mut app, mouse_button_click(egui::PointerButton::Extra2)),
        [Some(folder), None]
    );
}

#[test]
fn an_idle_text_diff_stops_repainting_after_pointer_motion() {
    let dir = tempdir().unwrap();
    let (ctx, mut app) = loaded_app(&text_pair(dir.path()), |_| {});

    for (place, at) in [
        ("menu bar", egui::pos2(30.0, 8.0)),
        ("path bar", egui::pos2(300.0, 90.0)),
        ("left text row", egui::pos2(400.0, 400.0)),
        ("center column", egui::pos2(SCREEN.x / 2.0, 400.0)),
        ("right text row", egui::pos2(1200.0, 400.0)),
    ] {
        assert_eq!(
            repaint_delay_after_pointer_motion(&ctx, &mut app, at),
            Duration::MAX,
            "kept repainting with the pointer over the {place}"
        );
    }
}

fn frame_texts(ctx: &egui::Context, app: &mut ZApp, events: Vec<egui::Event>) -> Vec<String> {
    let painted = painted_texts(ctx, app, events);
    painted.into_iter().map(|(text, _)| text).collect()
}

fn painted_texts(
    ctx: &egui::Context,
    app: &mut ZApp,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Pos2)> {
    painted_texts_at(ctx, app, SCREEN.x, events)
}

fn painted_texts_at(
    ctx: &egui::Context,
    app: &mut ZApp,
    width: f32,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Pos2)> {
    painted_text_rects_at(ctx, app, width, events)
        .into_iter()
        .map(|(text, rect)| (text, rect.center()))
        .collect()
}

fn painted_text_rects_at(
    ctx: &egui::Context,
    app: &mut ZApp,
    width: f32,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    fn shape_texts(shape: &egui::Shape, texts: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                texts.push((text.galley.text().to_owned(), text.visual_bounding_rect()))
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| shape_texts(s, texts)),
            _ => {}
        }
    }
    let mut frame = eframe::Frame::_new_kittest();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, SCREEN.y),
        )),
        events,
        ..Default::default()
    };
    let output = ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame));
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        shape_texts(&clipped.shape, &mut texts);
    }
    texts
}

const FOLDER_NAMES: [&str; 2] = ["only_left.txt", "only_right.txt"];

fn folder_dirs() -> [TempDir; 2] {
    let dirs = [tempdir().unwrap(), tempdir().unwrap()];
    for (dir, name) in dirs.iter().zip(FOLDER_NAMES) {
        std::fs::write(dir.path().join(name), name).unwrap();
    }
    dirs
}

fn set_sides(app: &mut ZApp, sides: [&Path; 2]) {
    let state = app.state.as_mut().unwrap().ctx_mut();
    for (file, side) in [&mut state.file_1, &mut state.file_2]
        .into_iter()
        .zip(sides)
    {
        file.restore_path(UniversalPath::from(side), None);
    }
}

fn sides(app: &mut ZApp) -> [UniversalPath; 2] {
    let state = app.state.as_mut().unwrap().ctx_mut();
    [state.file_1.get_full_path(), state.file_2.get_full_path()]
}

fn viewers(app: &mut ZApp) -> Option<Viewers> {
    app.state.as_mut().unwrap().ctx_mut().viewers
}

fn paints_folder_names(texts: &[String]) -> bool {
    FOLDER_NAMES
        .iter()
        .all(|name| texts.iter().any(|text| text.contains(name)))
}

fn frames_until(
    ctx: &egui::Context,
    app: &mut ZApp,
    what: &str,
    done: impl Fn(&mut ZApp, &[String]) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let texts = frame_texts(ctx, app, Vec::new());
        if done(app, &texts) {
            return;
        }
        assert!(Instant::now() < deadline, "never {what}: {texts:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn frames_until_the_folder_tree_shows(ctx: &egui::Context, app: &mut ZApp) {
    frames_until(ctx, app, "showed the folder tree", |_, texts| {
        paints_folder_names(texts)
    });
}

fn frames_until_the_text_diff_shows(ctx: &egui::Context, app: &mut ZApp) {
    frames_until(ctx, app, "showed the text diff", |app, _| {
        let state = app.state.as_mut().unwrap().ctx_mut();
        state.viewers == Some(Viewers::Pair(ViewerKind::Text))
            && state.diff_processor.get_minimal_diff_ctx().is_some()
    });
}

fn shown_folder_app(dirs: &[TempDir; 2]) -> (egui::Context, ZApp) {
    let mut app = ZApp::new();
    set_sides(&mut app, [dirs[0].path(), dirs[1].path()]);
    let ctx = egui::Context::default();
    frames_until_the_folder_tree_shows(&ctx, &mut app);
    (ctx, app)
}

fn key_press(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }]
}

fn ctrl_f() -> Vec<egui::Event> {
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..egui::Modifiers::NONE
    };
    key_press(egui::Key::F, ctrl)
}

fn is_idle(app: &ZApp) -> bool {
    matches!(app.state, Some(AppState::Idle(_)))
}

#[test]
fn two_folders_on_the_command_line_show_the_folder_tree_under_the_shared_path_bars() {
    let dirs = folder_dirs();
    let mut app = ZApp::new();
    app.launch(vec![dirs[0].path().into(), dirs[1].path().into()]);

    let ctx = egui::Context::default();
    frames_until_the_folder_tree_shows(&ctx, &mut app);
    let painted = painted_texts(&ctx, &mut app, Vec::new());
    let top_of = |wanted: &dyn Fn(&str) -> bool| {
        let tops = painted.iter().filter(|(text, _)| wanted(text));
        tops.map(|(_, pos)| pos.y).min_by(f32::total_cmp).unwrap()
    };
    let tree_header = top_of(&|text| text.starts_with("Name"));

    for (dir, file) in dirs.iter().zip(FOLDER_NAMES) {
        let folder = dir.path().file_name().unwrap().to_str().unwrap();
        assert!(top_of(&|text| text == folder) < tree_header);
        assert!(top_of(&|text| text.contains(file)) > tree_header);
    }

    assert_eq!(viewers(&mut app), Some(Viewers::Folders));
    assert_eq!(
        sides(&mut app),
        [dirs[0].path(), dirs[1].path()].map(UniversalPath::from)
    );
    let title = app.window_title.as_deref().unwrap();
    assert!(title.starts_with("zdiff ["), "{title}");
}

#[test]
fn a_folder_pair_keeps_the_file_pipeline_idle() {
    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"shared_line\nleft\n", b"shared_line\nright\n");
    let (ctx, mut app) = loaded_app(&pair, |_| {});
    let dirs = folder_dirs();

    set_sides(&mut app, [dirs[0].path(), dirs[1].path()]);
    frames_until_the_folder_tree_shows(&ctx, &mut app);
    let texts = frame_texts(&ctx, &mut app, Vec::new());

    assert!(!texts.iter().any(|text| text.contains("shared_line")));
    let state = app.state.as_mut().unwrap().ctx_mut();
    for file in [&mut state.file_1, &mut state.file_2] {
        assert_eq!(file.get_loading_path(), None);
        assert!(file.get_loaded_file().is_none());
    }
    assert!(state.diff_processor.in_progress_input.is_none());
    assert!(!state.diff_processor.is_in_progress());
}

#[test]
fn setting_both_sides_to_folders_shows_the_folder_viewer_and_files_show_the_file_diff_again() {
    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"a\nb\n", b"a\nc\n");
    let files = [&pair[0], &pair[1]].map(|path| UniversalPath::from(path.clone()));
    let dirs = folder_dirs();
    let (ctx, mut app) = loaded_app(&pair, |_| {});
    assert_eq!(viewers(&mut app), Some(Viewers::Pair(ViewerKind::Text)));

    set_sides(&mut app, [dirs[0].path(), dirs[1].path()]);
    frames_until_the_folder_tree_shows(&ctx, &mut app);
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));

    frame_texts(
        &ctx,
        &mut app,
        mouse_button_click(egui::PointerButton::Extra1),
    );
    assert_eq!(sides(&mut app), files);
    frames_until_the_text_diff_shows(&ctx, &mut app);
    assert!(!paints_folder_names(&frame_texts(
        &ctx,
        &mut app,
        Vec::new()
    )));

    frame_texts(
        &ctx,
        &mut app,
        mouse_button_click(egui::PointerButton::Extra2),
    );
    frames_until_the_folder_tree_shows(&ctx, &mut app);
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));
}

#[test]
fn a_folder_against_a_file_reports_the_folder_side_as_an_error() {
    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"a\nb\n", b"a\nc\n");
    let mut app = ZApp::new();
    set_sides(&mut app, [dir.path(), &pair[1]]);
    let ctx = egui::Context::default();
    frames_until_the_text_diff_shows(&ctx, &mut app);

    let state = app.state.as_mut().unwrap().ctx_mut();
    let [folder_error, file_error] = folder_mode::load_errors(&mut state.file_1, &mut state.file_2);
    let folder_error = folder_error.expect("the folder side reports an error");
    assert!(folder_error.contains("is a folder"), "{folder_error}");
    assert_eq!(file_error, None);
    assert_eq!(state.file_1.load_error(), None);
    assert_eq!(state.file_1.get_loading_path(), None);
    assert!(state.file_1.get_loaded_file().is_none());
    assert!(!state.file_1.path_valid());
}

#[test]
fn esc_does_not_close_the_window() {
    let escape = || key_press(egui::Key::Escape, egui::Modifiers::NONE);
    let dirs = folder_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    frame_texts(&ctx, &mut app, escape());
    assert!(is_idle(&app));
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));

    frame_texts(&ctx, &mut app, ctrl_f());
    frame_texts(&ctx, &mut app, Vec::new());
    assert!(app.folder.find_open());
    frame_texts(&ctx, &mut app, escape());
    assert!(!app.folder.find_open());
    assert!(is_idle(&app));
    frame_texts(&ctx, &mut app, escape());
    assert!(is_idle(&app));

    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"a\nb\n", b"a\nc\n");
    let (ctx, mut app) = loaded_app(&pair, |_| {});
    let folder = dir.path().to_string_lossy().into_owned();
    app.state.as_mut().unwrap().ctx_mut().browser_folders[0] = Some(folder);
    frame_texts(&ctx, &mut app, Vec::new());
    frame_texts(&ctx, &mut app, escape());
    assert!(is_idle(&app));
    frame_texts(&ctx, &mut app, escape());
    assert!(is_idle(&app));
}

#[test]
fn tab_on_a_folder_pair_does_not_toggle_the_active_side() {
    let dirs = folder_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);

    frame_texts(
        &ctx,
        &mut app,
        key_press(egui::Key::Tab, egui::Modifiers::NONE),
    );
    assert!(!app.toggle_active_side);

    frame_texts(&ctx, &mut app, ctrl_f());
    assert!(!app.state.as_mut().unwrap().ctx_mut().find_open);
    assert!(app.folder.find_open());
}

#[test]
fn swap_sides_refresh_and_find_keys_act_once_on_a_folder_pair() {
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..egui::Modifiers::NONE
    };
    let scanning =
        |app: &ZApp| [Side::Folder1, Side::Folder2].map(|side| app.folder.is_scanning(side));
    let dirs = folder_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    frames_until(&ctx, &mut app, "finished the first scans", |app, _| {
        scanning(app) == [false; 2]
    });

    let swap = key_press(egui::Key::S, ctrl | egui::Modifiers::SHIFT);
    frame_texts(&ctx, &mut app, swap);
    assert!(app.state.as_mut().unwrap().ctx_mut().sides_swapped);

    frame_texts(&ctx, &mut app, key_press(egui::Key::R, ctrl));
    frame_texts(&ctx, &mut app, Vec::new());
    assert_eq!(scanning(&app), [true; 2]);
    frames_until(&ctx, &mut app, "finished the rescans", |app, _| {
        scanning(app) == [false; 2]
    });
    frame_texts(&ctx, &mut app, Vec::new());
    assert_eq!(scanning(&app), [false; 2]);

    frame_texts(&ctx, &mut app, ctrl_f());
    assert!(app.folder.find_open());
    assert!(!app.state.as_mut().unwrap().ctx_mut().find_open);
}

#[test]
fn a_pair_opened_after_a_folder_refresh_loads_an_edit_that_kept_its_size_and_mtime() {
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..egui::Modifiers::NONE
    };
    let dirs = folder_dirs();
    for dir in &dirs {
        std::fs::write(dir.path().join("a.txt"), "aaaa\n").unwrap();
    }
    let (ctx, mut app) = shown_folder_app(&dirs);
    open_cursor_row(&ctx, &mut app, "a.txt");
    frames_until_the_text_diff_shows(&ctx, &mut app);
    mouse_nav(&ctx, &mut app, egui::PointerButton::Extra1);
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));
    let edited = dirs[1].path().join("a.txt");
    let modified = std::fs::metadata(&edited).unwrap().modified().unwrap();
    std::fs::write(&edited, "AAAA\n").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&edited)
        .unwrap()
        .set_modified(modified)
        .unwrap();

    frame_texts(&ctx, &mut app, key_press(egui::Key::R, ctrl));
    frames_until(&ctx, &mut app, "finished the rescans", |app, _| {
        [Side::Folder1, Side::Folder2].map(|side| app.folder.is_scanning(side)) == [false; 2]
    });
    set_sides(&mut app, [&dirs[0].path().join("a.txt"), &edited]);
    frames_until(&ctx, &mut app, "loaded the right file", |app, _| {
        let state = app.state.as_mut().unwrap().ctx_mut();
        state.file_2.get_loaded_file().is_some()
    });

    let state = app.state.as_mut().unwrap().ctx_mut();
    assert_eq!(state.file_2.get_loaded_file().unwrap().bytes(), b"AAAA\n");
}

#[test]
fn a_scan_running_while_a_file_pair_is_shown_completes_after_returning() {
    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"a\nb\n", b"a\nc\n");
    let dirs = folder_dirs();
    let folders = [dirs[0].path(), dirs[1].path()];
    let mut app = ZApp::new();
    set_sides(&mut app, folders);
    let ctx = egui::Context::default();
    frame_texts(&ctx, &mut app, Vec::new());
    frame_texts(&ctx, &mut app, Vec::new());
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));

    set_sides(&mut app, [&pair[0], &pair[1]]);
    frames_until_the_text_diff_shows(&ctx, &mut app);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!paints_folder_names(&frame_texts(
        &ctx,
        &mut app,
        Vec::new()
    )));

    set_sides(&mut app, folders);
    let returned = frame_texts(&ctx, &mut app, Vec::new());
    assert!(paints_folder_names(&returned), "{returned:?}");
}

#[test]
fn a_missing_folder_next_to_a_folder_shows_the_scan_error_and_settles() {
    let dirs = folder_dirs();
    let missing = dirs[1].path().join("missing");
    let mut app = ZApp::new();
    set_sides(&mut app, [dirs[0].path(), &missing]);
    let ctx = egui::Context::default();

    frames_until(&ctx, &mut app, "showed the scan error", |app, texts| {
        app.folder.side_error(Side::Folder2).is_some()
            && texts.iter().any(|text| text.contains(FOLDER_NAMES[0]))
    });

    assert_eq!(viewers(&mut app), Some(Viewers::Folders));
    assert_eq!(app.folder.side_error(Side::Folder1), None);
    assert_eq!(sides(&mut app)[1], UniversalPath::from(&*missing));
    for _ in 0..5 {
        run_frame(&ctx, &mut app, SCREEN.x, Vec::new());
    }
    let settled = run_frame(&ctx, &mut app, SCREEN.x, Vec::new()).1;
    assert_eq!(repaint_delay(&settled), Duration::MAX);
    assert!(!app.folder.is_scanning(Side::Folder2));
}

#[test]
fn two_missing_sides_of_a_known_folder_pair_paint_both_scan_errors() {
    let dirs = folder_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    for dir in dirs {
        dir.close().unwrap();
    }
    let state = app.state.as_mut().unwrap().ctx_mut();
    ZApp::refresh_file_contents(&mut state.file_1, &mut state.file_2);
    app.folder.refresh();

    frames_until(&ctx, &mut app, "painted both scan errors", |app, texts| {
        [(Side::Folder1, "Left"), (Side::Folder2, "Right")]
            .into_iter()
            .all(|(side, name)| {
                app.folder.side_error(side).is_some_and(|error| {
                    let line = format!("{name}: {error}");
                    texts.iter().any(|text| text.contains(&line))
                })
            })
    });
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));
}

#[test]
fn a_swapped_folder_pair_paints_the_roots_in_swapped_columns_and_back_restores_them() {
    let dirs = folder_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    let name_columns = |app: &mut ZApp, events: Vec<egui::Event>| {
        let painted = painted_texts(&ctx, app, events);
        FOLDER_NAMES.map(|name| {
            let (_, pos) = painted
                .iter()
                .find(|(text, _)| text.contains(name))
                .unwrap();
            pos.x
        })
    };
    let [only_left, only_right] = name_columns(&mut app, Vec::new());
    assert!(only_left < only_right);

    app.state.as_mut().unwrap().ctx_mut().sides_swapped = true;
    let [only_left, only_right] = name_columns(&mut app, Vec::new());
    assert!(only_left > only_right);

    name_columns(&mut app, mouse_button_click(egui::PointerButton::Extra1));
    let [only_left, only_right] = name_columns(&mut app, Vec::new());
    assert!(!app.state.as_mut().unwrap().ctx_mut().sides_swapped);
    assert!(only_left < only_right);
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));
}

#[test]
fn a_folder_set_on_a_side_becomes_that_root() {
    let dirs = folder_dirs();
    let other = tempdir().unwrap();
    let (ctx, mut app) = shown_folder_app(&dirs);

    let picked = app.state.as_mut().unwrap().ctx_mut().file_2.get_tx();
    picked.send(UniversalPath::from(other.path())).unwrap();
    frame_texts(&ctx, &mut app, Vec::new());

    assert_eq!(
        app.folder.roots(),
        [dirs[0].path(), other.path()].map(|root| Some(root.to_path_buf()))
    );
}

#[test]
fn the_arrow_between_the_path_bars_opens_the_other_sides_folder_on_the_empty_side() {
    let dirs = folder_dirs();
    let folder = UniversalPath::from(dirs[0].path());
    for (empty, swapped, arrow, other_arrow) in [
        (1, false, "→", "←"),
        (0, false, "←", "→"),
        (1, true, "←", "→"),
        (0, true, "→", "←"),
    ] {
        let mut app = ZApp::new();
        let state = app.state.as_mut().unwrap().ctx_mut();
        state.sides_swapped = swapped;
        let set = if empty == 0 { &mut state.file_2 } else { &mut state.file_1 };
        set.restore_path(folder.clone(), None);
        let ctx = egui::Context::default();
        frames_until(&ctx, &mut app, "showed the one-sided folder", |_, texts| {
            texts.iter().any(|text| text.contains(FOLDER_NAMES[0]))
        });

        let texts = frame_texts(&ctx, &mut app, Vec::new());
        let case = format!("empty side {empty}, swapped {swapped}: {texts:?}");
        assert!(texts.iter().any(|text| text == arrow), "{case}");
        assert!(!texts.iter().any(|text| text == other_arrow), "{case}");
        click_text(&ctx, &mut app, arrow);

        frames_until(&ctx, &mut app, "opened the folder on both sides", |app, _| {
            sides(app) == [folder.clone(), folder.clone()]
        });
        assert_eq!(viewers(&mut app), Some(Viewers::Folders));
        let texts = frame_texts(&ctx, &mut app, Vec::new());
        assert!(!texts.iter().any(|text| text == "→" || text == "←"), "{texts:?}");
    }
}

#[test]
fn the_arrow_opens_the_other_sides_exact_folder_whatever_root_the_empty_side_has() {
    let dirs = folder_dirs();
    let folder = UniversalPath::from(dirs[0].path());
    for root in ["//depot/main", &dirs[1].path().to_string_lossy()] {
        let mut app = ZApp::new();
        let state = app.state.as_mut().unwrap().ctx_mut();
        state.file_1.restore_path(folder.clone(), None);
        state.file_2.set_root(UniversalPath::from(root));
        let ctx = egui::Context::default();
        frames_until(&ctx, &mut app, "showed the one-sided folder", |_, texts| {
            texts.iter().any(|text| text.contains(FOLDER_NAMES[0]))
        });

        click_text(&ctx, &mut app, "→");

        frames_until(&ctx, &mut app, "opened the folder on both sides", |app, _| {
            sides(app) == [folder.clone(), folder.clone()]
        });
    }
}

#[test]
fn a_pick_arriving_between_frames_moves_the_next_picks_start_folder() {
    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"left\n", b"right\n");
    let mut app = ZApp::new();
    let ctx = egui::Context::default();
    run_frame(&ctx, &mut app, SCREEN.x, Vec::new());

    let picked = app.state.as_mut().unwrap().ctx_mut().file_2.get_tx();
    picked.send(UniversalPath::from(pair[1].clone())).unwrap();
    run_frame(&ctx, &mut app, SCREEN.x, Vec::new());

    let state = app.state.as_mut().unwrap().ctx_mut();
    assert_eq!(state.pick_dir.as_deref(), dir.path().to_str());
}

#[test]
fn a_folder_pair_paints_one_pair_of_path_bars() {
    let dirs = folder_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);

    let texts = frame_texts(&ctx, &mut app, Vec::new());

    for dir in &dirs {
        let folder = dir.path().file_name().unwrap().to_str().unwrap();
        assert_eq!(texts.iter().filter(|text| *text == folder).count(), 1);
    }
    assert!(!texts.iter().any(|text| text == "Open Folder"));
}

#[test]
fn a_folder_pair_paints_one_menu_bar() {
    let dirs = folder_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);

    let texts = frame_texts(&ctx, &mut app, Vec::new());

    for menu in ["File", "Options"] {
        assert_eq!(texts.iter().filter(|text| *text == menu).count(), 1);
    }
}

fn path_bars_minus_rows(
    ctx: &egui::Context,
    app: &mut ZApp,
    events: Vec<egui::Event>,
) -> ([f32; 2], f32) {
    let painted = painted_text_rects_at(ctx, app, SCREEN.x, events);
    let side_lefts = |text: &str| -> [f32; 2] {
        let mut lefts: Vec<f32> = painted
            .iter()
            .filter(|(painted, _)| painted == text)
            .map(|(_, rect)| rect.left())
            .collect();
        lefts.sort_by(f32::total_cmp);
        <[f32; 2]>::try_from(lefts)
            .unwrap_or_else(|lefts| panic!("{text:?} is painted at {lefts:?}, not once per side"))
    };
    let rows = side_lefts("a.txt");
    let bars = side_lefts("Source control");
    ([bars[0] - rows[0], bars[1] - rows[1]], rows[1])
}

#[test]
fn the_folder_path_bars_follow_the_tree_columns_through_split_drags_and_reset() {
    let dirs = a_txt_pair_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    let aligned_frame = |app: &mut ZApp, events: Vec<egui::Event>| {
        let (offsets, right_row) = path_bars_minus_rows(&ctx, app, events);
        assert!(
            (offsets[0] - offsets[1]).abs() < 0.5,
            "path bar minus row x, left and right: {offsets:?}"
        );
        right_row
    };
    let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let drag = |app: &mut ZApp, from: egui::Pos2, dx: f32| {
        aligned_frame(app, vec![egui::Event::PointerMoved(from)]);
        aligned_frame(app, vec![button(from, true)]);
        for step in 1..=4 {
            let to = from + egui::vec2(dx * step as f32 / 4.0, 0.0);
            aligned_frame(app, vec![egui::Event::PointerMoved(to)]);
        }
        aligned_frame(app, vec![button(from + egui::vec2(dx, 0.0), false)])
    };
    frames_until(&ctx, &mut app, "finished the compare", |app, texts| {
        !app.folder.is_comparing() && texts.iter().any(|text| text.contains(", 0 pending"))
    });
    let extra_passes = || ctx.cumulative_pass_nr() - ctx.cumulative_frame_nr();
    let rest = aligned_frame(&mut app, Vec::new());
    let extra_passes_at_rest = extra_passes();

    let center = painted_at(&ctx, &mut app, "≠").x;
    let after_tree_drag = drag(&mut app, egui::pos2(center, SCREEN.y / 2.0), 80.0);
    assert!((after_tree_drag - rest - 80.0).abs() < 0.5, "{rest} -> {after_tree_drag}");

    let center = painted_at(&ctx, &mut app, "≠").x;
    let path_bar_y = painted_at(&ctx, &mut app, "Source control").y;
    let after_header_drag = drag(&mut app, egui::pos2(center, path_bar_y), -160.0);
    assert!(
        (after_tree_drag - after_header_drag - 160.0).abs() < 0.5,
        "{after_tree_drag} -> {after_header_drag}"
    );

    let center = painted_at(&ctx, &mut app, "≠").x;
    click_at(
        &ctx,
        &mut app,
        egui::pos2(center, SCREEN.y / 2.0),
        egui::PointerButton::Primary,
        2,
    );
    let reset = aligned_frame(&mut app, Vec::new());
    assert!((reset - rest).abs() < 0.5);
    assert_eq!(extra_passes(), extra_passes_at_rest, "a split drag or reset discarded a pass");
}

fn click_text(ctx: &egui::Context, app: &mut ZApp, text: &str) {
    let painted = painted_texts(ctx, app, Vec::new());
    let (_, pos) = painted
        .iter()
        .find(|(painted, _)| painted == text)
        .unwrap_or_else(|| panic!("{text:?} is not painted"));
    frame_texts(ctx, app, vec![egui::Event::PointerMoved(*pos)]);
    for pressed in [true, false] {
        let button = egui::Event::PointerButton {
            pos: *pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame_texts(ctx, app, vec![button]);
    }
}

#[test]
fn the_shell_scroll_link_drives_the_folder_tree() {
    let name = format!("{}.txt", "long_name_".repeat(20));
    let dirs = folder_dirs();
    for dir in &dirs {
        std::fs::write(dir.path().join(&name), "same").unwrap();
    }
    let name_shifts_after_scrolling_the_left_side = |linked: bool| {
        let (ctx, mut app) = shown_folder_app(&dirs);
        app.state.as_mut().unwrap().ctx_mut().h_scroll_linked = linked;
        let mut name_positions = |events| {
            let mut positions: Vec<egui::Pos2> = painted_texts(&ctx, &mut app, events)
                .into_iter()
                .filter(|(text, _)| *text == name)
                .map(|(_, pos)| pos)
                .collect();
            positions.sort_by(|a, b| a.x.total_cmp(&b.x));
            <[egui::Pos2; 2]>::try_from(positions).expect("the name is painted on both sides")
        };
        let before = name_positions(Vec::new());
        name_positions(vec![
            egui::Event::PointerMoved(egui::pos2(200.0, before[0].y)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(-300.0, 0.0),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for _ in 0..30 {
            name_positions(Vec::new());
        }
        let after = name_positions(Vec::new());
        [before[0].x - after[0].x, before[1].x - after[1].x]
    };

    let [left, right] = name_shifts_after_scrolling_the_left_side(true);
    assert!(left > 0.0 && left == right, "{left} {right}");

    let [left, right] = name_shifts_after_scrolling_the_left_side(false);
    assert!(left > 0.0 && right == 0.0, "{left} {right}");
}

fn sources_and_headers(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, format!("// {name}\nint x = 1;\n")).unwrap();
            path
        })
        .collect()
}

fn locals(paths: [&PathBuf; 2]) -> [UniversalPath; 2] {
    paths.map(|path| UniversalPath::Local(path.clone()))
}

#[test]
fn alt_o_switches_both_sides_to_their_headers_and_undo_and_redo_step_through_it() {
    let dir = tempdir().unwrap();
    let files = sources_and_headers(dir.path(), &["a.cpp", "a.h", "b.cpp", "b.h"]);
    let (ctx, mut app) = loaded_app(&[files[0].clone(), files[2].clone()], |_| {});
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..egui::Modifiers::NONE
    };

    run_frame(&ctx, &mut app, SCREEN.x, key_press(egui::Key::O, egui::Modifiers::ALT));
    assert_eq!(sides(&mut app), locals([&files[1], &files[3]]));
    run_frame(&ctx, &mut app, SCREEN.x, key_press(egui::Key::Z, ctrl));
    assert_eq!(sides(&mut app), locals([&files[0], &files[2]]));
    run_frame(&ctx, &mut app, SCREEN.x, key_press(egui::Key::Y, ctrl));
    assert_eq!(sides(&mut app), locals([&files[1], &files[3]]));
}

#[test]
fn the_switch_button_is_disabled_for_a_pair_checked_without_a_counterpart() {
    let dir = tempdir().unwrap();
    let files = sources_and_headers(dir.path(), &["a.cpp", "a.h", "b.cpp", "b.h", "c.cpp"]);
    let (ctx, mut app) = loaded_app(&[files[0].clone(), files[4].clone()], |_| {});
    sources_and_headers(dir.path(), &["c.h"]);
    click_text(&ctx, &mut app, "h/c");
    assert_eq!(sides(&mut app), locals([&files[0], &files[4]]));

    set_sides(&mut app, [&files[0], &files[2]]);
    frames_until_the_text_diff_shows(&ctx, &mut app);
    click_text(&ctx, &mut app, "h/c");
    assert_eq!(sides(&mut app), locals([&files[1], &files[3]]));
}

#[test]
fn the_view_choice_survives_a_restart() {
    let dirs = folder_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    assert!(!app.folder.duplicates_shown());

    click_text(&ctx, &mut app, "Duplicates");
    let json = serde_json::to_string(&app.folder).unwrap();
    let restored: FolderView = serde_json::from_str(&json).unwrap();

    assert!(app.folder.duplicates_shown());
    assert!(restored.duplicates_shown());
}

fn open_cursor_row(ctx: &egui::Context, app: &mut ZApp, rel_path: &str) {
    *app.folder.cursor_mut() = TreeCursor::at(rel_path);
    frame_texts(ctx, app, key_press(egui::Key::Enter, egui::Modifiers::NONE));
}

fn mouse_nav(ctx: &egui::Context, app: &mut ZApp, button: egui::PointerButton) {
    frame_texts(ctx, app, mouse_button_click(button));
    frame_texts(ctx, app, Vec::new());
}

fn sides_at(dirs: &[TempDir; 2], rel_path: &str) -> [UniversalPath; 2] {
    dirs.each_ref()
        .map(|dir| UniversalPath::Local(dir.path().join(rel_path)))
}

#[derive(Debug, PartialEq)]
struct FolderSnapshot {
    models: [*const FileSystemModel; 2],
    sub_collapsed: [bool; 2],
    cursor: TreeCursor,
    filter: PathFilter,
}

fn folder_snapshot(app: &mut ZApp, dirs: &[TempDir; 2]) -> FolderSnapshot {
    let cursor = app.folder.cursor_mut().clone();
    let state = app.folder.state_mut();
    let views = [
        &state.file_system_model_1_view,
        &state.file_system_model_2_view,
    ]
    .map(|view| view.as_ref().expect("both sides are scanned"));
    let sub_of = |i: usize| {
        let sub = dirs[i].path().join("sub");
        views[i].file_system.find_path(sub).unwrap()
    };
    FolderSnapshot {
        models: views.map(|view| Arc::as_ptr(&view.file_system)),
        sub_collapsed: [0, 1].map(|i| views[i].is_collapsed(sub_of(i))),
        cursor,
        filter: state.path_filter.clone(),
    }
}

#[test]
fn opening_a_row_then_back_returns_to_the_same_folder_view_and_forward_reopens_the_pair() {
    let dirs = folder_dirs();
    for (dir, text) in dirs.iter().zip(["a\nb\n", "a\nc\n"]) {
        std::fs::write(dir.path().join("a.txt"), text).unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub").join("deep.txt"), "deep").unwrap();
    }
    let (ctx, mut app) = shown_folder_app(&dirs);
    let state = app.folder.state_mut();
    state.path_filter = PathFilter {
        blacklist: PatternList::new("*.log"),
        ..PathFilter::default()
    };
    for (view, dir) in [
        &mut state.file_system_model_1_view,
        &mut state.file_system_model_2_view,
    ]
    .into_iter()
    .zip(&dirs)
    {
        let view = view.as_mut().unwrap();
        let sub = view.file_system.find_path(dir.path().join("sub")).unwrap();
        view.toggle_collapse(sub);
    }
    frame_texts(&ctx, &mut app, Vec::new());
    let folders = sides(&mut app);
    let pair = sides_at(&dirs, "a.txt");

    open_cursor_row(&ctx, &mut app, "a.txt");
    let opened = folder_snapshot(&mut app, &dirs);
    assert_eq!(opened.sub_collapsed, [true, true]);
    assert_eq!(opened.cursor, TreeCursor::at("a.txt"));
    assert_eq!(sides(&mut app), pair);
    frames_until_the_text_diff_shows(&ctx, &mut app);
    assert!(!paints_folder_names(&frame_texts(
        &ctx,
        &mut app,
        Vec::new()
    )));

    mouse_nav(&ctx, &mut app, egui::PointerButton::Extra1);
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));
    assert_eq!(sides(&mut app), folders);
    assert_eq!(folder_snapshot(&mut app, &dirs), opened);
    assert!(paints_folder_names(&frame_texts(
        &ctx,
        &mut app,
        Vec::new()
    )));

    mouse_nav(&ctx, &mut app, egui::PointerButton::Extra2);
    assert_eq!(sides(&mut app), pair);
    frames_until_the_text_diff_shows(&ctx, &mut app);
}

#[test]
fn a_compare_running_when_a_row_is_opened_finishes_after_back() {
    let dirs = folder_dirs();
    for dir in &dirs {
        std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        for i in 0..3000 {
            std::fs::write(dir.path().join(format!("f{i:04}.txt")), "same").unwrap();
        }
    }
    let mut app = ZApp::new();
    set_sides(&mut app, [dirs[0].path(), dirs[1].path()]);
    let ctx = egui::Context::default();
    frames_until(&ctx, &mut app, "started the compare", |app, texts| {
        app.folder.is_comparing() && texts.iter().any(|text| text.contains("a.txt"))
    });

    open_cursor_row(&ctx, &mut app, "a.txt");
    assert_eq!(sides(&mut app), sides_at(&dirs, "a.txt"));
    frames_until_the_text_diff_shows(&ctx, &mut app);

    mouse_nav(&ctx, &mut app, egui::PointerButton::Extra1);
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));
    frames_until(&ctx, &mut app, "finished the compare", |app, texts| {
        !app.folder.is_comparing() && texts.iter().any(|text| text.contains(", 0 pending"))
    });
}

#[test]
fn a_path_edit_stays_open_and_uncommitted_while_the_file_meta_drops_and_returns() {
    let dir = tempdir().unwrap();
    let paths = write_pair(dir.path(), "txt", b"a\n", b"b\n");
    let (ctx, mut app) = loaded_app(&paths, |_| {});
    let narrow = 600.0;
    let shows_meta = |texts: &[(String, egui::Pos2)]| {
        texts.iter().any(|(text, _)| text.starts_with("2 B · "))
    };
    let left_text = |texts: &[(String, egui::Pos2)], width: f32, wanted: &str| {
        texts
            .iter()
            .find(|(text, pos)| text == wanted && pos.x < width / 2.0)
            .map(|(_, pos)| *pos)
    };
    let texts = painted_texts(&ctx, &mut app, Vec::new());
    assert!(shows_meta(&texts));
    let name = left_text(&texts, SCREEN.x, "a.txt").unwrap();
    let edit = texts
        .iter()
        .find(|(text, pos)| {
            text == "Edit" && pos.x < SCREEN.x / 2.0 && (pos.y - name.y).abs() < 2.0
        })
        .map(|(_, pos)| *pos)
        .unwrap();
    painted_texts(&ctx, &mut app, vec![egui::Event::PointerMoved(edit)]);
    for pressed in [true, false] {
        let button = egui::Event::PointerButton {
            pos: edit,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        painted_texts(&ctx, &mut app, vec![button]);
    }
    painted_texts(&ctx, &mut app, Vec::new());
    let typed = paths[1].display().to_string();
    painted_texts(&ctx, &mut app, vec![egui::Event::Text(typed.clone())]);
    assert!(left_text(&painted_texts(&ctx, &mut app, Vec::new()), SCREEN.x, &typed).is_some());

    painted_texts_at(&ctx, &mut app, narrow, Vec::new());
    let texts = painted_texts_at(&ctx, &mut app, narrow, Vec::new());
    assert!(!shows_meta(&texts));
    assert!(left_text(&texts, narrow, &typed).is_some(), "the edit closed");

    painted_texts(&ctx, &mut app, Vec::new());
    let texts = painted_texts(&ctx, &mut app, Vec::new());
    assert!(shows_meta(&texts));
    assert!(left_text(&texts, SCREEN.x, &typed).is_some(), "the edit closed");
    assert_eq!(sides(&mut app)[0], UniversalPath::from(paths[0].clone()));
}

const CTRL: egui::Modifiers = egui::Modifiers {
    ctrl: true,
    command: true,
    ..egui::Modifiers::NONE
};

fn press_on_cursor_row(ctx: &egui::Context, app: &mut ZApp, rel_path: &str, key: egui::Key) {
    *app.folder.cursor_mut() = TreeCursor::at(rel_path);
    let release = egui::Event::Key {
        key,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: CTRL,
    };
    let mut events = key_press(key, CTRL);
    events.push(release);
    frame_texts(ctx, app, events);
}

#[test]
fn ctrl_d_opens_the_diff_of_the_selected_file_only() {
    let dirs = folder_dirs();
    for (dir, text) in dirs.iter().zip(["a\nb\n", "a\nc\n"]) {
        std::fs::write(dir.path().join("a.txt"), text).unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
    }
    let (ctx, mut app) = shown_folder_app(&dirs);
    let folders = sides(&mut app);

    for not_a_pair in ["sub", "only_left.txt"] {
        press_on_cursor_row(&ctx, &mut app, not_a_pair, egui::Key::D);
        frame_texts(&ctx, &mut app, Vec::new());
        assert_eq!(sides(&mut app), folders, "{not_a_pair}");
    }

    press_on_cursor_row(&ctx, &mut app, "a.txt", egui::Key::D);
    assert_eq!(sides(&mut app), sides_at(&dirs, "a.txt"));
    frames_until_the_text_diff_shows(&ctx, &mut app);
}

#[test]
fn ctrl_enter_opens_the_selected_file_alone_on_its_side_and_back_returns_to_the_folders() {
    let dirs = folder_dirs();
    let single = dirs[1].path().join("single.txt");
    std::fs::write(&single, "single_side_line\n").unwrap();
    let (ctx, mut app) = shown_folder_app(&dirs);
    let folders = sides(&mut app);

    press_on_cursor_row(&ctx, &mut app, "single.txt", egui::Key::Enter);
    assert_eq!(
        sides(&mut app),
        [UniversalPath::default(), UniversalPath::Local(single)]
    );
    frames_until(&ctx, &mut app, "showed the file alone", |app, texts| {
        let count = |wanted: &str| texts.iter().filter(|text| *text == wanted).count();
        viewers(app) == Some(Viewers::Pair(ViewerKind::Text))
            && count("single_side_line") == 1
            && count("No file") == 1
    });

    mouse_nav(&ctx, &mut app, egui::PointerButton::Extra1);
    assert_eq!(viewers(&mut app), Some(Viewers::Folders));
    assert_eq!(sides(&mut app), folders);
    frames_until_the_folder_tree_shows(&ctx, &mut app);
}

fn right_side_name(ctx: &egui::Context, app: &mut ZApp, name: &str) -> egui::Pos2 {
    side_names(ctx, app, name)[1]
}

fn side_names(ctx: &egui::Context, app: &mut ZApp, name: &str) -> [egui::Pos2; 2] {
    let painted = painted_texts(ctx, app, Vec::new());
    let mut positions: Vec<egui::Pos2> = painted
        .into_iter()
        .filter(|(text, _)| text == name)
        .map(|(_, pos)| pos)
        .collect();
    positions.sort_by(|a, b| a.x.total_cmp(&b.x));
    <[egui::Pos2; 2]>::try_from(positions).expect("the name is painted on both sides")
}

fn click_at(
    ctx: &egui::Context,
    app: &mut ZApp,
    pos: egui::Pos2,
    button: egui::PointerButton,
    clicks: usize,
) {
    frame_texts(ctx, app, vec![egui::Event::PointerMoved(pos)]);
    for _ in 0..clicks {
        for pressed in [true, false] {
            let event = egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame_texts(ctx, app, vec![event]);
        }
    }
}

fn a_txt_pair_dirs() -> [TempDir; 2] {
    let dirs = folder_dirs();
    for (dir, text) in dirs.iter().zip(["a\nb\n", "a\nc\n"]) {
        std::fs::write(dir.path().join("a.txt"), text).unwrap();
    }
    dirs
}

#[test]
fn double_clicking_a_file_name_opens_the_diff_or_a_one_sided_file_alone_unless_the_option_is_off() {
    let dirs = a_txt_pair_dirs();
    let only_right = dirs[1].path().join(FOLDER_NAMES[1]);
    for double_click_opens_file in [true, false] {
        let double_click = |at: fn(&egui::Context, &mut ZApp, &str) -> egui::Pos2, name| {
            let (ctx, mut app) = shown_folder_app(&dirs);
            app.folder.open_file_settings_mut().double_click_opens_file = double_click_opens_file;
            let folders = sides(&mut app);
            let pos = at(&ctx, &mut app, name);
            click_at(&ctx, &mut app, pos, egui::PointerButton::Primary, 2);
            (folders, sides(&mut app))
        };

        let (_, opened) = double_click(right_side_name, "a.txt");
        assert_eq!(opened, sides_at(&dirs, "a.txt"), "{double_click_opens_file}");

        let (folders, opened) = double_click(painted_at, FOLDER_NAMES[1]);
        let expected = if double_click_opens_file {
            [UniversalPath::default(), UniversalPath::Local(only_right.clone())]
        } else {
            folders
        };
        assert_eq!(opened, expected, "{double_click_opens_file}");
    }
}

#[test]
fn the_row_menu_opens_the_clicked_sides_file_or_the_diff() {
    let dirs = a_txt_pair_dirs();
    let pair = sides_at(&dirs, "a.txt");
    let right_alone = [UniversalPath::default(), pair[1].clone()];
    for (item, expected) in [("Open File", right_alone), ("Open Diff", pair)] {
        let (ctx, mut app) = shown_folder_app(&dirs);
        let name = right_side_name(&ctx, &mut app, "a.txt");

        click_at(&ctx, &mut app, name, egui::PointerButton::Secondary, 1);
        click_text(&ctx, &mut app, item);

        assert_eq!(sides(&mut app), expected, "{item}");
    }
}

#[test]
fn ctrl_c_copies_the_clicked_sides_file_and_copy_path_the_menus_side() {
    let dirs = a_txt_pair_dirs();
    let [left, right] = dirs.each_ref().map(|dir| dir.path().join("a.txt"));
    let copied = |path: &PathBuf| vec![(path.display().to_string(), vec![path.clone()])];
    let (ctx, mut app) = shown_folder_app(&dirs);
    let [left_name, right_name] = side_names(&ctx, &mut app, "a.txt");

    click_at(&ctx, &mut app, right_name, egui::PointerButton::Primary, 1);
    let output = run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]).1;

    assert_eq!(copied_text(&output), None);
    assert_eq!(clipboard::take_copied(), copied(&right));

    click_at(&ctx, &mut app, left_name, egui::PointerButton::Secondary, 1);
    click_text(&ctx, &mut app, "Copy Path");

    assert_eq!(clipboard::take_copied(), copied(&left));
}

#[test]
fn ctrl_c_copies_the_clicked_sides_folder_also_with_its_row_menu_open() {
    let dirs = a_txt_pair_dirs();
    let [left, right] = dirs.each_ref().map(|dir| dir.path().join("sub"));
    for folder in [&left, &right] {
        std::fs::create_dir(folder).unwrap();
    }
    let (ctx, mut app) = shown_folder_app(&dirs);
    let [left_name, right_name] = side_names(&ctx, &mut app, "📁 sub");

    click_at(&ctx, &mut app, right_name, egui::PointerButton::Primary, 1);
    run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]);
    assert_eq!(clipboard::take_copied(), copied(&right));

    click_at(&ctx, &mut app, left_name, egui::PointerButton::Secondary, 1);
    run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]);
    assert_eq!(clipboard::take_copied(), copied(&left));

    click_at(&ctx, &mut app, right_name, egui::PointerButton::Secondary, 1);
    run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]);
    assert_eq!(clipboard::take_copied(), copied(&right));
}

#[test]
fn ctrl_c_with_a_picked_rows_menu_open_copies_that_row_not_the_target() {
    let dirs = folder_dirs();
    for dir in &dirs {
        std::fs::write(dir.path().join("pink.json"), "p").unwrap();
        std::fs::write(dir.path().join("yellow.json"), "y").unwrap();
    }
    let (ctx, mut app) = shown_folder_app(&dirs);
    let [pink, _] = side_names(&ctx, &mut app, "pink.json");
    let [yellow, _] = side_names(&ctx, &mut app, "yellow.json");
    click_at(&ctx, &mut app, pink, egui::PointerButton::Primary, 1);
    ctrl_click_at(&ctx, &mut app, yellow);

    click_at(&ctx, &mut app, pink, egui::PointerButton::Secondary, 1);
    run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]);
    assert_eq!(
        clipboard::take_copied(),
        copied(&dirs[0].path().join("pink.json"))
    );

    run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]);
    assert_eq!(
        clipboard::take_copied(),
        copied(&dirs[0].path().join("yellow.json"))
    );
}

fn renamed_pair_dirs() -> [TempDir; 2] {
    let dirs = folder_dirs();
    std::fs::write(dirs[0].path().join("renamed_long_name.txt"), "same\n").unwrap();
    std::fs::write(dirs[1].path().join("b.txt"), "same\n").unwrap();
    dirs
}

fn painted_at(ctx: &egui::Context, app: &mut ZApp, text: &str) -> egui::Pos2 {
    let painted = painted_texts(ctx, app, Vec::new());
    let (_, pos) = painted
        .into_iter()
        .rfind(|(painted, _)| painted == text)
        .unwrap_or_else(|| panic!("{text:?} is not painted"));
    pos
}

fn row_menu_item(ctx: &egui::Context, app: &mut ZApp, name: &str, item: &str) {
    let pos = painted_at(ctx, app, name);
    click_at(ctx, app, pos, egui::PointerButton::Secondary, 1);
    let pos = painted_at(ctx, app, item);
    click_at(ctx, app, pos, egui::PointerButton::Primary, 1);
}

fn frames_until_rows(ctx: &egui::Context, app: &mut ZApp, rows: usize, equal_row: bool) {
    frames_until(ctx, app, &format!("showed {rows} rows"), |app, texts| {
        app.folder.title_counts() == rows.to_string() && texts.iter().any(|t| t == "=") == equal_row
    });
}

fn pair_source_with_target(ctx: &egui::Context, app: &mut ZApp, source: &str, target: &str) {
    click_then_ctrl_clicks(ctx, app, &[source, target]);
    row_menu_item(ctx, app, target, "Pair Source With Target");
}

#[test]
fn a_source_and_target_paired_from_across_stay_one_row_through_a_diff_and_back_until_unpaired() {
    let dirs = renamed_pair_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    let unpaired_rows: usize = app.folder.title_counts().parse().unwrap();

    pair_source_with_target(&ctx, &mut app, "renamed_long_name.txt", "b.txt");
    frames_until_rows(&ctx, &mut app, unpaired_rows - 1, true);
    assert!(
        !frame_texts(&ctx, &mut app, Vec::new()).iter().any(|t| t == "Source" || t == "Target"),
        "the picks outlived the pairing"
    );

    let left_model = |app: &mut ZApp| {
        let view = app.folder.state_mut().file_system_model_1_view.as_ref();
        Arc::as_ptr(&view.expect("the left side is scanned").file_system)
    };
    let scanned = left_model(&mut app);
    frame_texts(
        &ctx,
        &mut app,
        key_press(egui::Key::F5, egui::Modifiers::NONE),
    );
    frames_until(&ctx, &mut app, "rescanned", |app, _| {
        left_model(app) != scanned
    });
    frames_until_rows(&ctx, &mut app, unpaired_rows - 1, true);

    row_menu_item(&ctx, &mut app, "b.txt", "Open Diff");
    assert_eq!(
        sides(&mut app),
        [
            UniversalPath::Local(dirs[0].path().join("renamed_long_name.txt")),
            UniversalPath::Local(dirs[1].path().join("b.txt")),
        ]
    );
    frames_until_the_text_diff_shows(&ctx, &mut app);
    mouse_nav(&ctx, &mut app, egui::PointerButton::Extra1);
    frames_until_rows(&ctx, &mut app, unpaired_rows - 1, true);

    row_menu_item(&ctx, &mut app, "renamed_long_name.txt", "Unpair");
    frames_until_rows(&ctx, &mut app, unpaired_rows, false);

    let pos = painted_at(&ctx, &mut app, "renamed_long_name.txt");
    click_at(&ctx, &mut app, pos, egui::PointerButton::Secondary, 1);
    let menu = frame_texts(&ctx, &mut app, Vec::new());
    assert!(menu.iter().any(|t| t == "Open File"), "{menu:?}");
    assert!(!menu.iter().any(|t| t.starts_with("Mark") || t.starts_with("Pair")), "{menu:?}");
}

#[test]
fn a_paired_file_draws_its_find_matches_on_the_left_only() {
    let dirs = renamed_pair_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    let unpaired_rows: usize = app.folder.title_counts().parse().unwrap();

    pair_source_with_target(&ctx, &mut app, "renamed_long_name.txt", "b.txt");
    frames_until_rows(&ctx, &mut app, unpaired_rows - 1, true);

    frame_texts(&ctx, &mut app, ctrl_f());
    frame_texts(
        &ctx,
        &mut app,
        vec![egui::Event::Text("long_name".to_owned())],
    );
    frames_until(
        &ctx,
        &mut app,
        "drew the paired row under find",
        |_, texts| texts.iter().any(|t| t == "b.txt") && texts.iter().any(|t| t == "1 match"),
    );
}

#[test]
fn a_source_the_state_filter_hides_still_pairs_from_the_target() {
    let dirs = renamed_pair_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    let unpaired_rows: usize = app.folder.title_counts().parse().unwrap();

    click_then_ctrl_clicks(&ctx, &mut app, &["renamed_long_name.txt", "b.txt"]);
    let filter = &mut app.folder.state_mut().diff_filter;
    filter.states = filter.states.toggled(StateClass::OnlyFirst);
    frames_until(&ctx, &mut app, "hid the left-only files", |_, texts| {
        !texts.iter().any(|t| t == "renamed_long_name.txt")
    });
    row_menu_item(&ctx, &mut app, "b.txt", "Pair Source With Target");

    app.folder.state_mut().diff_filter.states = StateSet::ALL;
    frames_until_rows(&ctx, &mut app, unpaired_rows - 1, true);
}

fn right_click_text(ctx: &egui::Context, app: &mut ZApp, text: &str) {
    let (_, pos) = painted_texts(ctx, app, Vec::new())
        .into_iter()
        .find(|(painted, _)| painted == text)
        .unwrap_or_else(|| panic!("{text:?} is not painted"));
    click_at(ctx, app, pos, egui::PointerButton::Secondary, 1);
}

#[test]
fn right_clicking_the_state_filter_resets_it_to_all() {
    let dirs = folder_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    app.folder.state_mut().diff_filter.states = StateSet::DIFF;

    right_click_text(&ctx, &mut app, "Δ");

    assert_eq!(app.folder.state_mut().diff_filter.states, StateSet::ALL);
}

#[test]
fn right_clicking_the_text_mode_resets_it_to_side_by_side_without_opening_it() {
    let dir = tempdir().unwrap();
    let pair = write_pair(dir.path(), "txt", b"a\nb\n", b"a\nc\n");
    let (ctx, mut app) = loaded_app(&pair, |state| state.text_mode = TextMode::Unified);

    right_click_text(&ctx, &mut app, "Unified");

    assert_eq!(app.state.as_mut().unwrap().ctx_mut().text_mode, TextMode::SideBySide);
    let texts = frame_texts(&ctx, &mut app, Vec::new());
    assert!(!texts.iter().any(|t| t == "Patch"), "the text mode popup opened");
}

fn show_map(ctx: &egui::Context, app: &mut ZApp) {
    frame_texts(ctx, app, key_press(egui::Key::M, CTRL));
    frame_texts(ctx, app, Vec::new());
}

#[test]
fn the_map_row_menu_opens_the_diff_or_the_file_and_pairs_like_the_tree() {
    let dirs = a_txt_pair_dirs();
    let only_right = UniversalPath::Local(dirs[1].path().join(FOLDER_NAMES[1]));
    for (cell, item, expected) in [
        ("a.txt", "Open Diff", sides_at(&dirs, "a.txt")),
        ("+ only_right.txt", "Open File", [UniversalPath::default(), only_right]),
    ] {
        let (ctx, mut app) = shown_folder_app(&dirs);
        show_map(&ctx, &mut app);
        row_menu_item(&ctx, &mut app, cell, item);
        assert_eq!(sides(&mut app), expected, "{item}");
    }

    let dirs = renamed_pair_dirs();
    let (ctx, mut app) = shown_folder_app(&dirs);
    let paired_rows = (app.folder.title_counts().parse::<usize>().unwrap() - 1).to_string();
    show_map(&ctx, &mut app);
    pair_source_with_target(&ctx, &mut app, "\u{2212} renamed_long_name.txt", "+ b.txt");
    frames_until(&ctx, &mut app, "paired the two files", |app, _| {
        app.folder.title_counts() == paired_rows
    });
}

#[test]
fn in_the_map_ctrl_d_ctrl_enter_ctrl_click_and_a_double_click_open_as_in_the_tree() {
    let dirs = a_txt_pair_dirs();
    let [left, right] = dirs.each_ref().map(|dir| dir.path().to_owned());
    let only_right = [UniversalPath::default(), UniversalPath::Local(right.join(FOLDER_NAMES[1]))];
    let map_app = || {
        let (ctx, mut app) = shown_folder_app(&dirs);
        show_map(&ctx, &mut app);
        (ctx, app)
    };

    let (ctx, mut app) = map_app();
    press_on_cursor_row(&ctx, &mut app, "a.txt", egui::Key::D);
    assert_eq!(sides(&mut app), sides_at(&dirs, "a.txt"));

    let (ctx, mut app) = map_app();
    press_on_cursor_row(&ctx, &mut app, FOLDER_NAMES[1], egui::Key::Enter);
    assert_eq!(sides(&mut app), only_right);

    let (ctx, mut app) = map_app();
    click_then_ctrl_clicks(&ctx, &mut app, &["+ only_right.txt", "a.txt"]);
    press_on_cursor_row(&ctx, &mut app, "a.txt", egui::Key::D);
    assert_eq!(
        sides(&mut app),
        [right.join(FOLDER_NAMES[1]), left.join("a.txt")].map(UniversalPath::Local)
    );

    for double_click_opens_file in [true, false] {
        let (ctx, mut app) = map_app();
        app.folder.open_file_settings_mut().double_click_opens_file = double_click_opens_file;
        let folders = sides(&mut app);
        let pos = painted_at(&ctx, &mut app, "+ only_right.txt");
        click_at(&ctx, &mut app, pos, egui::PointerButton::Primary, 2);
        let expected = if double_click_opens_file { only_right.clone() } else { folders };
        assert_eq!(sides(&mut app), expected, "{double_click_opens_file}");
    }
}

fn ctrl_click_at(ctx: &egui::Context, app: &mut ZApp, pos: egui::Pos2) {
    modified_click_at(ctx, app, pos, CTRL);
}

fn ctrl_alt_click_at(ctx: &egui::Context, app: &mut ZApp, pos: egui::Pos2) {
    modified_click_at(ctx, app, pos, CTRL | egui::Modifiers::ALT);
}

fn modified_click_at(ctx: &egui::Context, app: &mut ZApp, pos: egui::Pos2, modifiers: egui::Modifiers) {
    frame_texts(ctx, app, vec![egui::Event::PointerMoved(pos)]);
    let mut frame = eframe::Frame::_new_kittest();
    for pressed in [true, false] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            modifiers,
            events: vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            }],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame));
    }
}

fn click_then_ctrl_clicks(ctx: &egui::Context, app: &mut ZApp, names: &[&str]) {
    let (first, rest) = names.split_first().expect("a file to click");
    let pos = painted_at(ctx, app, first);
    click_at(ctx, app, pos, egui::PointerButton::Primary, 1);
    for name in rest {
        let pos = painted_at(ctx, app, name);
        ctrl_click_at(ctx, app, pos);
    }
}

fn past_the_double_click_delay(ctx: &egui::Context, app: &mut ZApp) {
    for _ in 0..30 {
        frame_texts(ctx, app, Vec::new());
    }
}

#[test]
fn a_click_then_a_ctrl_click_pick_source_and_target_and_a_double_click_on_either_diffs_them() {
    let dirs = folder_dirs();
    for (name, text) in [("Pink.json", "{\"a\": 1}\n"), ("Yellow.json", "{\"a\": 2}\n")] {
        std::fs::write(dirs[0].path().join(name), text).unwrap();
    }
    let source_and_target =
        ["Pink.json", "Yellow.json"].map(|name| UniversalPath::Local(dirs[0].path().join(name)));
    let (ctx, mut app) = shown_folder_app(&dirs);

    click_then_ctrl_clicks(&ctx, &mut app, &["Pink.json", "Yellow.json"]);

    for name in ["Yellow.json", "Pink.json"] {
        past_the_double_click_delay(&ctx, &mut app);
        let pos = painted_at(&ctx, &mut app, name);
        click_at(&ctx, &mut app, pos, egui::PointerButton::Primary, 2);
        assert_eq!(sides(&mut app), source_and_target, "{name}");
        frames_until_the_text_diff_shows(&ctx, &mut app);
        mouse_nav(&ctx, &mut app, egui::PointerButton::Extra1);
        frames_until_the_folder_tree_shows(&ctx, &mut app);
    }
}

#[test]
fn ctrl_d_diffs_the_source_against_the_ctrl_clicked_target_until_esc_clears_the_picks() {
    let dirs = folder_dirs();
    for (name, text) in [("a.txt", "a\nb\n"), ("b.txt", "a\nc\n")] {
        std::fs::write(dirs[0].path().join(name), text).unwrap();
    }
    let [left, right] = dirs.each_ref().map(|dir| dir.path().to_owned());

    let (ctx, mut app) = shown_folder_app(&dirs);
    let folders = sides(&mut app);
    click_then_ctrl_clicks(&ctx, &mut app, &["a.txt", "b.txt"]);
    assert_eq!(*app.folder.cursor_mut(), TreeCursor::at("b.txt"));
    let source_and_target = [left.join("a.txt"), left.join("b.txt")].map(UniversalPath::Local);
    for _ in 0..2 {
        press_on_cursor_row(&ctx, &mut app, "b.txt", egui::Key::D);
        assert_eq!(sides(&mut app), source_and_target);
        frames_until_the_text_diff_shows(&ctx, &mut app);
        mouse_nav(&ctx, &mut app, egui::PointerButton::Extra1);
        assert_eq!(viewers(&mut app), Some(Viewers::Folders));
    }
    frame_texts(
        &ctx,
        &mut app,
        key_press(egui::Key::Escape, egui::Modifiers::NONE),
    );
    press_on_cursor_row(&ctx, &mut app, "b.txt", egui::Key::D);
    assert_eq!(sides(&mut app), folders);

    let (ctx, mut app) = shown_folder_app(&dirs);
    click_then_ctrl_clicks(&ctx, &mut app, &[FOLDER_NAMES[1], "a.txt"]);
    press_on_cursor_row(&ctx, &mut app, "a.txt", egui::Key::D);
    assert_eq!(
        sides(&mut app),
        [right.join(FOLDER_NAMES[1]), left.join("a.txt")].map(UniversalPath::Local)
    );
}

#[test]
fn with_a_ctrl_alt_clicked_base_a_double_click_on_the_target_ctrl_d_and_open_merge_merge_the_source_into_it() {
    let dirs = folder_dirs();
    for (name, text) in [("a.txt", "a\nb\n"), ("b.txt", "a\nc\n"), ("c.txt", "a\nd\n")] {
        std::fs::write(dirs[0].path().join(name), text).unwrap();
    }
    let opens: [(&str, fn(&egui::Context, &mut ZApp)); 3] = [
        ("double-click", |ctx, app| {
            past_the_double_click_delay(ctx, app);
            let pos = painted_at(ctx, app, "c.txt");
            click_at(ctx, app, pos, egui::PointerButton::Primary, 2);
        }),
        ("Ctrl+D", |ctx, app| {
            press_on_cursor_row(ctx, app, "c.txt", egui::Key::D);
        }),
        ("Open Merge", |ctx, app| {
            let pos = painted_at(ctx, app, "c.txt");
            click_at(ctx, app, pos, egui::PointerButton::Secondary, 1);
            let texts = frame_texts(ctx, app, Vec::new());
            assert!(!texts.iter().any(|text| text == "Open Diff"), "{texts:?}");
            click_text(ctx, app, "Open Merge");
        }),
    ];
    for (name, open) in opens {
        let (ctx, mut app) = shown_folder_app(&dirs);
        let folders = sides(&mut app);
        click_then_ctrl_clicks(&ctx, &mut app, &["b.txt", "c.txt"]);
        let base = painted_at(&ctx, &mut app, "a.txt");
        ctrl_alt_click_at(&ctx, &mut app, base);
        assert_eq!(*app.folder.cursor_mut(), TreeCursor::at("c.txt"), "{name}");

        open(&ctx, &mut app);
        assert!(app.merge.is_some(), "{name}");
        assert_eq!(sides(&mut app), folders, "{name}");
        frames_until(&ctx, &mut app, "showed the merge of b.txt into c.txt", |_, texts| {
            [("Base: ", "a.txt"), ("Theirs: ", "b.txt"), ("Yours: ", "c.txt")]
                .iter()
                .all(|(role, name)| {
                    texts
                        .iter()
                        .any(|text| text.starts_with(role) && text.ends_with(name))
                })
        });
    }
}

#[test]
fn a_base_without_a_source_leaves_ctrl_d_to_the_selected_row_and_ctrl_alt_click_on_the_base_unpicks_it() {
    let dirs = a_txt_pair_dirs();
    for (name, text) in [("b.txt", "a\nd\n"), ("c.txt", "a\ne\n")] {
        std::fs::write(dirs[0].path().join(name), text).unwrap();
    }
    let left = dirs[0].path().to_owned();
    let base_shown = |ctx: &egui::Context, app: &mut ZApp| {
        frame_texts(ctx, app, Vec::new()).iter().any(|text| text == "Base")
    };

    let (ctx, mut app) = shown_folder_app(&dirs);
    let a = painted_at(&ctx, &mut app, "a.txt");
    click_at(&ctx, &mut app, a, egui::PointerButton::Primary, 1);
    let base = painted_at(&ctx, &mut app, "b.txt");
    ctrl_alt_click_at(&ctx, &mut app, base);
    assert!(base_shown(&ctx, &mut app));
    press_on_cursor_row(&ctx, &mut app, "a.txt", egui::Key::D);
    assert!(app.merge.is_none());
    assert_eq!(sides(&mut app), sides_at(&dirs, "a.txt"));

    let (ctx, mut app) = shown_folder_app(&dirs);
    click_then_ctrl_clicks(&ctx, &mut app, &["b.txt", "c.txt"]);
    let base = painted_at(&ctx, &mut app, "a.txt");
    ctrl_alt_click_at(&ctx, &mut app, base);
    assert!(base_shown(&ctx, &mut app));
    past_the_double_click_delay(&ctx, &mut app);
    ctrl_alt_click_at(&ctx, &mut app, base);
    assert!(!base_shown(&ctx, &mut app));
    press_on_cursor_row(&ctx, &mut app, "c.txt", egui::Key::D);
    assert!(app.merge.is_none());
    assert_eq!(
        sides(&mut app),
        [left.join("b.txt"), left.join("c.txt")].map(UniversalPath::Local)
    );
}

#[test]
fn a_picked_rows_menu_opens_the_source_against_the_target_and_the_targets_row_diffs_left_with_right() {
    let dirs = a_txt_pair_dirs();
    let right = dirs[1].path().to_owned();
    let source_and_target =
        [right.join(FOLDER_NAMES[1]), right.join("a.txt")].map(UniversalPath::Local);
    for (name, item, expected) in [
        (FOLDER_NAMES[1], "Open Diff", source_and_target.clone()),
        ("a.txt", "Open Diff", source_and_target.clone()),
        ("a.txt", "Diff Left With Right", sides_at(&dirs, "a.txt")),
    ] {
        let (ctx, mut app) = shown_folder_app(&dirs);
        let source = painted_at(&ctx, &mut app, FOLDER_NAMES[1]);
        click_at(&ctx, &mut app, source, egui::PointerButton::Primary, 1);
        let target = right_side_name(&ctx, &mut app, "a.txt");
        ctrl_click_at(&ctx, &mut app, target);

        let pos = painted_at(&ctx, &mut app, name);
        click_at(&ctx, &mut app, pos, egui::PointerButton::Secondary, 1);
        let texts = frame_texts(&ctx, &mut app, Vec::new());
        let count = |text: &str| texts.iter().filter(|painted| *painted == text).count();
        assert_eq!(count("Open Diff"), 1, "{name}");
        assert_eq!(count("Diff Source With Target"), 0, "{name}");
        click_text(&ctx, &mut app, item);
        assert_eq!(sides(&mut app), expected, "{name}: {item}");
    }
}

#[test]
fn right_clicking_a_line_number_opens_the_same_menu_as_its_code() {
    let dir = tempdir().unwrap();
    let paths = write_pair(dir.path(), "txt", b"alpha\nbravo\n", b"alpha\ncharlie\n");
    let code = |painted: &[(String, egui::Pos2)]| {
        painted
            .iter()
            .find(|(text, _)| text == "charlie")
            .expect("the changed line is painted")
            .1
    };
    let line_number = |painted: &[(String, egui::Pos2)]| {
        let code = code(painted);
        painted
            .iter()
            .filter(|(text, pos)| text == "2" && (pos.y - code.y).abs() < 1.0 && pos.x < code.x)
            .map(|(_, pos)| *pos)
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .expect("the line number is painted left of its code")
    };
    let menu_texts = |at: &dyn Fn(&[(String, egui::Pos2)]) -> egui::Pos2| {
        let (ctx, mut app) = loaded_app(&paths, |_| {});
        let before = painted_texts(&ctx, &mut app, Vec::new());
        click_at(&ctx, &mut app, at(&before), egui::PointerButton::Secondary, 1);
        let mut opened = frame_texts(&ctx, &mut app, Vec::new());
        opened.retain(|text| {
            !text.contains(" fps") && !before.iter().any(|(painted, _)| painted == text)
        });
        opened
    };

    let from_code = menu_texts(&code);
    assert!(!from_code.is_empty(), "right-clicking the code opened no menu");
    assert_eq!(menu_texts(&line_number), from_code);
}

fn loaded_hex_app(paths: &[PathBuf; 2]) -> (egui::Context, ZApp) {
    let mut app = ZApp::new();
    let state = app.state.as_mut().unwrap().ctx_mut();
    state.file_1.set_path(UniversalPath::from(paths[0].clone()));
    state.file_2.set_path(UniversalPath::from(paths[1].clone()));
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        run_frame(&ctx, &mut app, SCREEN.x, Vec::new());
        let state = app.state.as_mut().unwrap().ctx_mut();
        if state.hex_processor.view_ctx().diff.is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "the hex diff never finished");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(viewers(&mut app).and_then(Viewers::pair), Some(ViewerKind::Hex));
    for _ in 0..3 {
        run_frame(&ctx, &mut app, SCREEN.x, Vec::new());
    }
    (ctx, app)
}

fn copied_text(output: &egui::FullOutput) -> Option<&str> {
    output.platform_output.commands.iter().find_map(|command| match command {
        egui::OutputCommand::CopyText(text) => Some(text.as_str()),
        _ => None,
    })
}

#[test]
fn ctrl_c_after_a_difference_jump_copies_its_left_bytes_as_hex() {
    let dir = tempdir().unwrap();
    let source: Vec<u8> = (0..=255).collect();
    let mut target = source.clone();
    target[0x41..0x44].fill(0);
    let paths = write_pair(dir.path(), "bin", &source, &target);
    let (ctx, mut app) = loaded_hex_app(&paths);

    app.state.as_mut().unwrap().ctx_mut().diff_processor.conflict_cursor.set(1);
    run_frame(&ctx, &mut app, SCREEN.x, Vec::new());
    let output = run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]).1;

    assert_eq!(copied_text(&output), Some("41 42 43"));
}

fn left_browser_until_listed(ctx: &egui::Context, app: &mut ZApp, folder: &Path, name: &str) {
    let folder = folder.to_string_lossy().into_owned();
    app.state.as_mut().unwrap().ctx_mut().browser_folders[0] = Some(folder);
    frames_until(ctx, app, "listed the browser's folder", |_, texts| {
        texts.iter().any(|text| text == name)
    });
}

fn browsed_dir() -> (TempDir, PathBuf, PathBuf) {
    let browsed = tempdir().unwrap();
    let file = browsed.path().join("listed.txt");
    let folder = browsed.path().join("sub");
    std::fs::write(&file, "listed\n").unwrap();
    std::fs::create_dir(&folder).unwrap();
    (browsed, file, folder)
}

fn copied(path: &Path) -> Vec<(String, Vec<PathBuf>)> {
    vec![(path.display().to_string(), vec![path.to_path_buf()])]
}

fn left_browser(app: &mut ZApp) -> Option<String> {
    app.state.as_mut().unwrap().ctx_mut().browser_folders[0].clone()
}

#[test]
fn ctrl_c_over_the_folder_browser_copies_the_hovered_entry_and_not_the_hex_selection_behind_it() {
    let dir = tempdir().unwrap();
    let source: Vec<u8> = (0..=255).collect();
    let mut target = source.clone();
    target[0x41..0x44].fill(0);
    let paths = write_pair(dir.path(), "bin", &source, &target);
    let (browsed, file, folder) = browsed_dir();
    let (ctx, mut app) = loaded_hex_app(&paths);
    app.state.as_mut().unwrap().ctx_mut().diff_processor.conflict_cursor.set(1);
    left_browser_until_listed(&ctx, &mut app, browsed.path(), "listed.txt");
    let listed = painted_at(&ctx, &mut app, "listed.txt");

    frame_texts(&ctx, &mut app, vec![egui::Event::PointerMoved(listed)]);
    let output = run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]).1;
    assert_eq!(copied_text(&output), None);
    assert_eq!(clipboard::take_copied(), copied(&file));

    let right_side = egui::pos2(SCREEN.x * 0.75, SCREEN.y * 0.6);
    frame_texts(&ctx, &mut app, vec![egui::Event::PointerMoved(right_side)]);
    let output = run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]).1;
    assert_eq!(copied_text(&output), Some("41 42 43"));
    assert_eq!(clipboard::take_copied(), []);

    let sub = painted_at(&ctx, &mut app, "📁 sub");
    click_at(&ctx, &mut app, sub, egui::PointerButton::Secondary, 1);
    click_text(&ctx, &mut app, "Copy Path");
    assert_eq!(clipboard::take_copied(), copied(&folder));
    assert!(left_browser(&mut app).is_some());

    click_at(&ctx, &mut app, sub, egui::PointerButton::Secondary, 1);
    let menu_item = painted_at(&ctx, &mut app, "Copy Path");
    frame_texts(&ctx, &mut app, vec![egui::Event::PointerMoved(menu_item)]);
    let output = run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]).1;
    assert_eq!(copied_text(&output), None);
    assert_eq!(clipboard::take_copied(), copied(&folder));

    frame_texts(&ctx, &mut app, key_press(egui::Key::Escape, egui::Modifiers::NONE));
    frame_texts(&ctx, &mut app, Vec::new());
    assert!(!frame_texts(&ctx, &mut app, Vec::new()).contains(&"Copy Path".to_owned()));
    assert!(left_browser(&mut app).is_some());
}

#[test]
fn ctrl_c_in_the_folder_browsers_path_edit_copies_its_text() {
    let dir = tempdir().unwrap();
    let paths = write_pair(dir.path(), "txt", b"a\nb\n", b"a\nc\n");
    let (browsed, _, _) = browsed_dir();
    let (ctx, mut app) = loaded_app(&paths, |_| {});
    left_browser_until_listed(&ctx, &mut app, browsed.path(), "listed.txt");
    let folder_name = browsed.path().file_name().unwrap().to_string_lossy();

    click_text(&ctx, &mut app, &folder_name);
    frame_texts(&ctx, &mut app, Vec::new());
    let output = run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]).1;

    let shown = browsed.path().to_string_lossy();
    assert_eq!(copied_text(&output), Some(&*shown));
    assert_eq!(clipboard::take_copied(), []);
}

#[test]
fn ctrl_c_over_a_folder_browser_on_the_folder_tree_copies_only_the_browsers_entry_or_folder() {
    let dirs = a_txt_pair_dirs();
    let (browsed, file, _) = browsed_dir();
    let (ctx, mut app) = shown_folder_app(&dirs);
    let right_name = right_side_name(&ctx, &mut app, "a.txt");
    click_at(&ctx, &mut app, right_name, egui::PointerButton::Primary, 1);
    left_browser_until_listed(&ctx, &mut app, browsed.path(), "listed.txt");
    let listed = painted_at(&ctx, &mut app, "listed.txt");

    frame_texts(&ctx, &mut app, vec![egui::Event::PointerMoved(listed)]);
    run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]);
    assert_eq!(clipboard::take_copied(), copied(&file));

    let below_rows = listed + egui::vec2(0.0, 300.0);
    frame_texts(&ctx, &mut app, vec![egui::Event::PointerMoved(below_rows)]);
    run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::Copy]);
    assert_eq!(clipboard::take_copied(), copied(browsed.path()));
}

fn left_row_0_byte_pos(ctx: &egui::Context, app: &mut ZApp, byte: usize) -> egui::Pos2 {
    fn row_0_texts(shape: &egui::Shape, texts: &mut Vec<egui::epaint::TextShape>) {
        match shape {
            egui::Shape::Text(text) if text.galley.text().starts_with("00000000  ") => {
                texts.push(text.clone())
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| row_0_texts(s, texts)),
            _ => {}
        }
    }
    let output = run_frame_with_modifiers(ctx, app, egui::Modifiers::NONE, Vec::new());
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        row_0_texts(&clipped.shape, &mut texts);
    }
    let left = texts
        .iter()
        .min_by(|a, b| a.pos.x.total_cmp(&b.pos.x))
        .expect("no hex row 0 painted");
    let column = 10 + byte * 3;
    let x = |column| left.galley.pos_from_cursor(egui::text::CCursor::new(column)).left();
    egui::pos2(
        left.pos.x + (x(column) + x(column + 1)) / 2.0,
        left.pos.y + left.galley.rect.center().y,
    )
}

fn run_frame_with_modifiers(
    ctx: &egui::Context,
    app: &mut ZApp,
    modifiers: egui::Modifiers,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut frame = eframe::Frame::_new_kittest();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        modifiers,
        events,
        ..Default::default()
    };
    ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
}

fn primary_button(pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    }
}

fn hex_selection(app: &mut ZApp) -> Vec<std::ops::Range<usize>> {
    let state = app.state.as_mut().unwrap().ctx_mut();
    state.hex_processor.view_ctx().selection.ranges().to_vec()
}

fn byte_pair_app() -> (TempDir, egui::Context, ZApp) {
    let dir = tempdir().unwrap();
    let bytes: Vec<u8> = (0..=255).collect();
    let paths = write_pair(dir.path(), "bin", &bytes, &bytes);
    let (ctx, app) = loaded_hex_app(&paths);
    (dir, ctx, app)
}

#[test]
fn a_byte_tapped_with_press_and_release_in_one_frame_is_selected() {
    let (_dir, ctx, mut app) = byte_pair_app();
    let pos = left_row_0_byte_pos(&ctx, &mut app, 5);
    let none = egui::Modifiers::NONE;

    run_frame(&ctx, &mut app, SCREEN.x, vec![egui::Event::PointerMoved(pos)]);
    let tap = vec![primary_button(pos, true, none), primary_button(pos, false, none)];
    run_frame(&ctx, &mut app, SCREEN.x, tap);
    run_frame(&ctx, &mut app, SCREEN.x, Vec::new());

    assert_eq!(hex_selection(&mut app), [5..6]);
}

#[test]
fn ctrl_click_toggles_a_byte_once_whether_released_in_the_same_frame_or_later() {
    let (_dir, ctx, mut app) = byte_pair_app();
    let pos = left_row_0_byte_pos(&ctx, &mut app, 5);
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    let press = primary_button(pos, true, ctrl);
    let release = primary_button(pos, false, ctrl);
    let frame = |app: &mut ZApp, events| run_frame_with_modifiers(&ctx, app, ctrl, events);

    frame(&mut app, vec![egui::Event::PointerMoved(pos)]);
    frame(&mut app, vec![press.clone(), release.clone()]);
    frame(&mut app, Vec::new());
    assert_eq!(hex_selection(&mut app), [5..6]);

    frame(&mut app, vec![press]);
    frame(&mut app, vec![release]);
    frame(&mut app, Vec::new());
    assert!(hex_selection(&mut app).is_empty());
}

#[test]
fn collapse_all_expanded_runs_from_a_bound_key_the_file_menu_and_a_band_menu() {
    fn has_expanded_blocks(app: &mut ZApp) -> bool {
        app.state.as_mut().unwrap().ctx_mut().diff_processor.has_expanded_blocks()
    }
    fn expand_first_block(app: &mut ZApp) {
        let diff = &mut app.state.as_mut().unwrap().ctx_mut().diff_processor;
        let first = diff.get_minimal_diff_ctx().unwrap().row_blocks[0].key;
        diff.set_block_expanded(first, true);
        assert!(diff.has_expanded_blocks());
    }

    let dir = tempdir().unwrap();
    let lines = |edit: bool| -> String {
        (1..=39)
            .map(|n| match edit && [3, 20, 37].contains(&n) {
                true => format!("edit_{n}\n"),
                false => format!("keep_{n}\n"),
            })
            .collect()
    };
    let paths = write_pair(dir.path(), "txt", lines(false).as_bytes(), lines(true).as_bytes());
    let ctrl_alt = egui::Modifiers {
        ctrl: true,
        command: true,
        alt: true,
        ..egui::Modifiers::NONE
    };
    let (ctx, mut app) = loaded_app(&paths, |state| {
        state.diff_options.diff_only_with_extra_rows = Some(2);
        *state.keybindings.keymap.shortcuts_mut(FileAction::CollapseAllExpanded) =
            vec![Shortcut::Key {
                key: egui::Key::K,
                modifiers: ctrl_alt,
            }];
    });

    expand_first_block(&mut app);
    frame_texts(&ctx, &mut app, key_press(egui::Key::K, ctrl_alt));
    assert!(!has_expanded_blocks(&mut app), "the bound key");

    expand_first_block(&mut app);
    click_text(&ctx, &mut app, "File");
    click_text(&ctx, &mut app, "Collapse All Expanded");
    assert!(!has_expanded_blocks(&mut app), "the File menu");

    expand_first_block(&mut app);
    let painted = painted_texts(&ctx, &mut app, Vec::new());
    let (_, second_band) = painted
        .iter()
        .find(|(text, _)| text == "12 hidden lines")
        .expect("the second block's band is painted");
    click_at(&ctx, &mut app, *second_band, egui::PointerButton::Secondary, 1);
    click_text(&ctx, &mut app, "Collapse All Expanded");
    assert!(!has_expanded_blocks(&mut app), "the band menu");
}

const REVERT_LEFT: &str = "alpha\nbravo\nkeep\ndelta\n";
const REVERT_RIGHT: &str = "alpha\ncharlie\nkeep\necho\n";
const FIRST_HUNK_REVERTED: &str = "alpha\nbravo\nkeep\necho\n";

fn writable_revert_pair() -> (TempDir, [PathBuf; 2]) {
    let outside_the_os_temp_dir = std::env::current_exe().unwrap();
    let dir = tempfile::tempdir_in(outside_the_os_temp_dir.parent().unwrap()).unwrap();
    let paths = write_pair(
        dir.path(),
        "txt",
        REVERT_LEFT.as_bytes(),
        REVERT_RIGHT.as_bytes(),
    );
    (dir, paths)
}

fn revert_right_hunk_at(ctx: &egui::Context, app: &mut ZApp, line: &str) {
    right_click_text(ctx, app, line);
    click_text(ctx, app, "Revert Right Hunk");
}

fn shows_file_change_prompt(ctx: &egui::Context, app: &mut ZApp) -> bool {
    frame_texts(ctx, app, Vec::new())
        .iter()
        .any(|text| text == "Action modifies file")
}

fn click_topmost(ctx: &egui::Context, app: &mut ZApp, text: &str) {
    let pos = painted_at(ctx, app, text);
    click_at(ctx, app, pos, egui::PointerButton::Primary, 1);
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn frames_until_the_first_hunk_reloaded(ctx: &egui::Context, app: &mut ZApp) {
    frames_until(ctx, app, "reloaded the reverted file", |_, texts| {
        texts.iter().any(|t| t == "echo") && !texts.iter().any(|t| t == "charlie")
    });
}

#[test]
fn a_hunk_revert_asks_first_and_only_yes_or_enter_writes_the_file() {
    let (_dir, paths) = writable_revert_pair();
    let (ctx, mut app) = loaded_app(&paths, |_| {});

    revert_right_hunk_at(&ctx, &mut app, "charlie");
    let texts = frame_texts(&ctx, &mut app, Vec::new());
    assert!(texts.iter().any(|t| t == "Action modifies file"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Revert Right Hunk: b.txt"), "{texts:?}");
    assert_eq!(read(&paths[1]), REVERT_RIGHT);

    click_topmost(&ctx, &mut app, "No");
    assert!(!shows_file_change_prompt(&ctx, &mut app));
    assert_eq!(read(&paths[1]), REVERT_RIGHT);

    revert_right_hunk_at(&ctx, &mut app, "charlie");
    frame_texts(&ctx, &mut app, key_press(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(!shows_file_change_prompt(&ctx, &mut app));
    assert_eq!(read(&paths[1]), REVERT_RIGHT);

    revert_right_hunk_at(&ctx, &mut app, "charlie");
    click_topmost(&ctx, &mut app, "Yes");
    assert_eq!(read(&paths[1]), FIRST_HUNK_REVERTED);
    assert!(!shows_file_change_prompt(&ctx, &mut app));

    frames_until_the_first_hunk_reloaded(&ctx, &mut app);
    revert_right_hunk_at(&ctx, &mut app, "echo");
    assert!(shows_file_change_prompt(&ctx, &mut app));
    frame_texts(&ctx, &mut app, key_press(egui::Key::Enter, egui::Modifiers::NONE));
    assert_eq!(read(&paths[1]), REVERT_LEFT);
}

#[test]
fn the_file_change_prompt_blocks_clicks_and_bound_keys_until_answered() {
    let (_dir, paths) = writable_revert_pair();
    let (ctx, mut app) = loaded_app(&paths, |_| {});
    revert_right_hunk_at(&ctx, &mut app, "charlie");

    let outside = egui::pos2(8.0, SCREEN.y - 8.0);
    click_at(&ctx, &mut app, outside, egui::PointerButton::Primary, 1);
    assert!(shows_file_change_prompt(&ctx, &mut app), "a click outside closed it");

    right_click_text(&ctx, &mut app, "echo");
    let texts = frame_texts(&ctx, &mut app, Vec::new());
    assert!(!texts.iter().any(|t| t == "Revert Right Hunk"), "a click reached the diff");

    let ctrl_shift = egui::Modifiers {
        ctrl: true,
        command: true,
        shift: true,
        ..egui::Modifiers::NONE
    };
    frame_texts(&ctx, &mut app, key_press(egui::Key::S, ctrl_shift));
    assert!(!app.state.as_mut().unwrap().ctx_mut().sides_swapped);
    assert!(shows_file_change_prompt(&ctx, &mut app));
    assert_eq!(read(&paths[1]), REVERT_RIGHT);
}

#[test]
fn dont_ask_again_turns_the_prompt_off_only_together_with_yes() {
    let confirming = |app: &mut ZApp| app.state.as_mut().unwrap().ctx_mut().confirm_file_changes;
    let (_dir, paths) = writable_revert_pair();
    let (ctx, mut app) = loaded_app(&paths, |_| {});

    revert_right_hunk_at(&ctx, &mut app, "charlie");
    click_topmost(&ctx, &mut app, "Don't ask again");
    click_topmost(&ctx, &mut app, "No");
    assert!(confirming(&mut app));
    assert_eq!(read(&paths[1]), REVERT_RIGHT);

    revert_right_hunk_at(&ctx, &mut app, "charlie");
    click_topmost(&ctx, &mut app, "Don't ask again");
    click_topmost(&ctx, &mut app, "Yes");
    assert!(!confirming(&mut app));
    assert_eq!(read(&paths[1]), FIRST_HUNK_REVERTED);

    frames_until_the_first_hunk_reloaded(&ctx, &mut app);
    revert_right_hunk_at(&ctx, &mut app, "echo");
    assert_eq!(read(&paths[1]), REVERT_LEFT);
    assert!(!shows_file_change_prompt(&ctx, &mut app));
}

#[test]
fn a_file_change_prompt_is_dropped_when_the_diff_shows_other_files() {
    let (_dir, paths) = writable_revert_pair();
    let (ctx, mut app) = loaded_app(&paths, |_| {});
    revert_right_hunk_at(&ctx, &mut app, "charlie");
    assert!(shows_file_change_prompt(&ctx, &mut app));

    let other_dir = tempdir().unwrap();
    let other = write_pair(other_dir.path(), "txt", b"x\n", b"y\n");
    set_sides(&mut app, [&other[0], &other[1]]);
    assert!(!shows_file_change_prompt(&ctx, &mut app));

    set_sides(&mut app, [&paths[0], &paths[1]]);
    assert!(!shows_file_change_prompt(&ctx, &mut app));
    frame_texts(&ctx, &mut app, key_press(egui::Key::Enter, egui::Modifiers::NONE));
    assert_eq!(read(&paths[1]), REVERT_RIGHT);
}

fn prompts_for(ctx: &egui::Context, app: &mut ZApp, summary: &str) -> bool {
    let texts = frame_texts(ctx, app, Vec::new());
    texts.iter().any(|t| t == "Action modifies file") && texts.iter().any(|t| t == summary)
}

fn confirm_file_changes(app: &mut ZApp, on: bool) {
    app.state.as_mut().unwrap().ctx_mut().confirm_file_changes = on;
}

fn first_hunk_reverted_app() -> (TempDir, [PathBuf; 2], egui::Context, ZApp) {
    let (dir, paths) = writable_revert_pair();
    let (ctx, mut app) = loaded_app(&paths, |_| {});
    revert_right_hunk_at(&ctx, &mut app, "charlie");
    click_topmost(&ctx, &mut app, "Yes");
    assert_eq!(read(&paths[1]), FIRST_HUNK_REVERTED);
    frames_until_the_first_hunk_reloaded(&ctx, &mut app);
    (dir, paths, ctx, app)
}

#[test]
fn undoing_or_redoing_a_revert_by_key_or_mouse_button_asks_first() {
    let (_dir, paths, ctx, mut app) = first_hunk_reverted_app();

    frame_texts(&ctx, &mut app, key_press(egui::Key::Z, CTRL));
    assert!(prompts_for(&ctx, &mut app, "Undo Revert: b.txt"));
    assert_eq!(read(&paths[1]), FIRST_HUNK_REVERTED);
    click_topmost(&ctx, &mut app, "No");
    assert!(!shows_file_change_prompt(&ctx, &mut app));
    assert_eq!(read(&paths[1]), FIRST_HUNK_REVERTED);

    frame_texts(&ctx, &mut app, mouse_button_click(egui::PointerButton::Extra1));
    assert!(prompts_for(&ctx, &mut app, "Undo Revert: b.txt"));
    click_topmost(&ctx, &mut app, "Yes");
    assert_eq!(read(&paths[1]), REVERT_RIGHT);

    frame_texts(&ctx, &mut app, key_press(egui::Key::Y, CTRL));
    assert!(prompts_for(&ctx, &mut app, "Redo Revert: b.txt"));
    frame_texts(&ctx, &mut app, key_press(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(!shows_file_change_prompt(&ctx, &mut app));
    assert_eq!(read(&paths[1]), REVERT_RIGHT);

    frame_texts(&ctx, &mut app, mouse_button_click(egui::PointerButton::Extra2));
    assert!(prompts_for(&ctx, &mut app, "Redo Revert: b.txt"));
    frame_texts(&ctx, &mut app, key_press(egui::Key::Enter, egui::Modifiers::NONE));
    assert_eq!(read(&paths[1]), FIRST_HUNK_REVERTED);

    confirm_file_changes(&mut app, false);
    frame_texts(&ctx, &mut app, key_press(egui::Key::Z, CTRL));
    assert_eq!(read(&paths[1]), REVERT_RIGHT);
    assert!(!shows_file_change_prompt(&ctx, &mut app));
}

#[test]
fn a_navigation_step_stays_silent_and_the_revert_behind_it_asks() {
    let (dir, paths, ctx, mut app) = first_hunk_reverted_app();
    let folder = dir.path().to_string_lossy().into_owned();
    app.state.as_mut().unwrap().ctx_mut().browser_folders[0] = Some(folder);
    frame_texts(&ctx, &mut app, Vec::new());

    frame_texts(&ctx, &mut app, key_press(egui::Key::Z, CTRL));
    assert!(!shows_file_change_prompt(&ctx, &mut app));
    let browsers = app.state.as_mut().unwrap().ctx_mut().browser_folders.clone();
    assert_eq!(browsers, [None, None]);

    frame_texts(&ctx, &mut app, key_press(egui::Key::Z, CTRL));
    assert!(prompts_for(&ctx, &mut app, "Undo Revert: b.txt"));
    assert_eq!(read(&paths[1]), FIRST_HUNK_REVERTED);
}

const MERGE_BASE: &str = "1\n2\n3\n";
const MERGE_THEIRS: &str = "1\nT\n3\n";

fn merge_app(yours: &str) -> (TempDir, PathBuf, egui::Context, ZApp) {
    let dir = tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    for (name, text) in [
        ("base.txt", MERGE_BASE),
        ("theirs.txt", MERGE_THEIRS),
        ("yours.txt", yours),
    ] {
        std::fs::write(path(name), text).unwrap();
    }
    let fields = ["base.txt", "theirs.txt", "yours.txt", "out.txt"]
        .map(|name| path(name).to_string_lossy().into_owned());
    let mut app = ZApp::new();
    app.merge = Some(MergeView::new(
        merge_request(&fields).unwrap(),
        MyersDiffAlgorithm::Linear,
    ));
    let ctx = egui::Context::default();
    frames_until(&ctx, &mut app, "showed the merge", |_, texts| {
        texts.iter().any(|t| t.starts_with("Unresolved "))
    });
    let out = path("out.txt");
    (dir, out, ctx, app)
}

#[test]
fn a_merge_save_from_the_toolbar_or_ctrl_s_asks_first() {
    let (_dir, out, ctx, mut app) = merge_app(MERGE_BASE);

    click_text(&ctx, &mut app, "Save");
    assert!(prompts_for(&ctx, &mut app, "Save Merge: out.txt"));
    assert!(!out.exists());
    click_topmost(&ctx, &mut app, "No");
    assert!(!shows_file_change_prompt(&ctx, &mut app));
    assert!(!out.exists());

    frame_texts(&ctx, &mut app, key_press(egui::Key::S, CTRL));
    assert!(prompts_for(&ctx, &mut app, "Save Merge: out.txt"));
    assert!(!out.exists());
    frame_texts(&ctx, &mut app, key_press(egui::Key::Enter, egui::Modifiers::NONE));
    assert_eq!(read(&out), MERGE_THEIRS);

    std::fs::remove_file(&out).unwrap();
    click_text(&ctx, &mut app, "Save");
    click_topmost(&ctx, &mut app, "Yes");
    assert_eq!(read(&out), MERGE_THEIRS);

    std::fs::remove_file(&out).unwrap();
    confirm_file_changes(&mut app, false);
    frame_texts(&ctx, &mut app, key_press(egui::Key::S, CTRL));
    assert_eq!(read(&out), MERGE_THEIRS);
    assert!(!shows_file_change_prompt(&ctx, &mut app));
}

#[test]
fn a_merge_save_with_conflicts_asks_about_the_markers_after_yes() {
    let (_dir, out, ctx, mut app) = merge_app("1\nY\n3\n");

    frame_texts(&ctx, &mut app, key_press(egui::Key::S, CTRL));
    assert!(prompts_for(&ctx, &mut app, "Save Merge: out.txt"));
    click_topmost(&ctx, &mut app, "Yes");
    frames_until(&ctx, &mut app, "asked about the markers", |_, texts| {
        texts.iter().any(|t| t == "Save with unresolved conflicts?")
    });
    assert!(!out.exists());

    click_topmost(&ctx, &mut app, "Save with markers");
    assert!(read(&out).contains("<<<<<<<"));
}
