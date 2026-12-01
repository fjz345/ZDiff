mod confirm;
mod counterpart;
mod folder_mode;
mod input;
mod launch;
mod menu;
mod nav;
mod quickdiff;
mod revert_write;
mod state;
mod ui;
#[cfg(test)]
mod frame_tests;
use launch::{LaunchOutcome, apply_launch};
use zcommon_ui::window_memory::WindowMemory;
use state::AppState;

use eframe::egui::{self};
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};
use zcommon_ui::app::{default_zoom, deserialize_zoom, sync_zoom};
use zcommon_ui::frame_stats::{self, FrameStats};
use zcommon_ui::h_scroll::{self};

use zcommon_ui::keymap_editor::KeymapEditor;
use zcommon_ui::shared_keymap::load_shared;
use zcommon_ui::style_window::StyleWindow;

use crate::{
    cli::{self},
    diff_ctx::UpdateDiffRowsInput,
    file::LoadedFile,
    folder::{self, folder_keymap::FolderAction, view::FolderView},
    keybindings::FileAction,
    p4::update_p4_profiles,
    revert::{PendingP4Edit, RevertTarget},
    ui_egui::{
        diff_pane::{FileDiffPane, wheel_rects_id},
        merge_pane::{MergeView, OpenMergeForm},
        panes::Pane,
    },
    viewer::{
        LoadedSide, SharedKinds, ViewerKind, ViewerResolution, Viewers, conflict_count,
        decode_fallback, ffmpeg_fallback, image_decode_fallback, resolve_viewer,
        video_meta::VideoTab,
    },
};

#[derive(Serialize, Deserialize)]
// #[serde(bound(serialize = "", deserialize = "T: RawToken"))]
pub struct ZApp {
    #[serde(default = "default_zoom", deserialize_with = "deserialize_zoom")]
    zoom: f32,
    // Option > Hack to avoid cloning state when matching &mut self.state in update loop
    state: Option<AppState>,
    tree: egui_tiles::Tree<Pane>,
    #[serde(default)]
    pub(crate) folder: FolderView,

    #[serde(skip)]
    open_shortcuts_window: bool,
    #[serde(skip)]
    keymap_editor: KeymapEditor<FileAction>,
    #[serde(skip)]
    folder_keymap_editor: KeymapEditor<FolderAction>,
    #[serde(skip)]
    style_window: StyleWindow,
    #[serde(skip)]
    open_universal_path_window: bool,
    #[serde(skip)]
    open_viewers_window: bool,
    /// The diff collects the phase trace while it is open.
    #[serde(skip)]
    open_phase_trace_window: bool,
    #[serde(skip)]
    phase_overlay: bool,
    /// A revert waiting on the p4 edit prompt.
    #[serde(skip)]
    pending_p4_edit: Option<(RevertTarget, PendingP4Edit)>,
    #[serde(skip)]
    file_change: Option<confirm::FileChangePrompt>,
    #[serde(skip)]
    toggle_active_side: bool,
    #[serde(skip)]
    open_help_window: bool,
    #[serde(skip)]
    launch_error: Option<String>,
    /// Shown instead of the file diff while open.
    #[serde(skip)]
    merge: Option<MergeView>,
    #[serde(skip)]
    open_merge_form: OpenMergeForm,
    /// Read by main once the window closed: the exit code of the last closed merge view.
    #[serde(skip)]
    exit_code: Arc<AtomicU8>,
    #[serde(skip)]
    window_title: Option<String>,
    #[serde(skip)]
    window_memory: WindowMemory,
    #[serde(skip)]
    frame_stats: FrameStats,
    #[serde(default)]
    pub(crate) show_frame_breakdown: bool,
    #[serde(skip)]
    no_save: bool,
}

impl ZApp {
    pub fn report_exit_code_to(&mut self, exit_code: Arc<AtomicU8>) {
        self.exit_code = exit_code;
    }

    pub fn remember_window_from(&mut self, storage: Option<&dyn eframe::Storage>) {
        self.window_memory = WindowMemory::load(storage);
    }

    pub fn request_init(&mut self) {
        log::info!(
            "Request init called with state: {}",
            self.state
                .as_ref()
                .map(|f| f.variant_name())
                .unwrap_or_default()
        );
        self.run_startup_again();

        if let Some(AppState::Startup(ctx) | AppState::Idle(ctx)) = &mut self.state {
            update_p4_profiles(ctx.p4_profiles.clone());
            ctx.kinds = SharedKinds::load(
                zcommon::kinds::kinds_file_path(),
                &mut ctx.legacy_extension_map,
            );
        }
        let (_, args) = zcommon::console::take_log_flag(env::args_os().skip(1));
        self.launch(args);
    }

    fn resolve_folder_pair(&mut self) -> bool {
        let merge_open = self.merge.is_some();
        self.state
            .as_mut()
            .expect("State was not valid while resolving the viewer")
            .ctx_mut()
            .resolve_folder_pair(merge_open)
    }

    pub(super) fn run_startup_again(&mut self) {
        self.state = self
            .state
            .take()
            .map(|ctx| AppState::Startup(ctx.into_ctx()));
    }

    pub(super) fn launch(&mut self, args: Vec<OsString>) {
        let (no_save, args) = cli::take_no_save_flag(args);
        self.no_save = no_save;
        let ctx = self
            .state
            .as_mut()
            .expect("State should always be valid at launch")
            .ctx_mut();
        if args.is_empty() {
            ctx.restore_last_paths();
            return;
        }
        let outcome = apply_launch(
            &mut ctx.file_1,
            &mut ctx.file_2,
            &mut ctx.known_folders,
            cli::parse_launch(&args, Path::is_dir),
        );
        match outcome {
            LaunchOutcome::Opened => {}
            LaunchOutcome::Merge(request, names) => {
                self.merge =
                    Some(MergeView::new(*request, ctx.myers_diff_algorithm).with_names(names));
            }
            LaunchOutcome::Help => self.open_help_window = true,
            LaunchOutcome::Error(message) => {
                // A tool trusting the exit code must not take a failed launch as a merge.
                self.exit_code.store(1, Ordering::Relaxed);
                self.launch_error = Some(message);
            }
        }
    }

    pub fn new() -> Self {
        Self {
            zoom: default_zoom(),
            state: Some(AppState::default()),
            tree: Self::create_tree(),
            folder: FolderView::default(),
            open_shortcuts_window: false,
            keymap_editor: KeymapEditor::default(),
            folder_keymap_editor: KeymapEditor::default(),
            style_window: StyleWindow::default().with_row_looks().with_syntax(),
            open_universal_path_window: false,
            open_viewers_window: false,
            open_phase_trace_window: false,
            phase_overlay: false,
            pending_p4_edit: None,
            file_change: None,
            toggle_active_side: false,
            open_help_window: false,
            launch_error: None,
            merge: None,
            open_merge_form: OpenMergeForm::default(),
            exit_code: Arc::default(),
            window_title: None,
            window_memory: WindowMemory::default(),
            frame_stats: FrameStats::default(),
            show_frame_breakdown: false,
            no_save: false,
        }
    }

    pub(super) fn startup(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.style_window.load(ctx);
        log::debug!("pixels_per_point {}", ctx.pixels_per_point());
        log::debug!(
            "native_pixels_per_point {:?}",
            ctx.native_pixels_per_point()
        );
        ctx.set_zoom_factor(self.zoom);
        // ctx.set_debug_on_hover(true);
    }

    pub(super) fn create_tree() -> egui_tiles::Tree<Pane> {
        let mut tiles = egui_tiles::Tiles::default();

        let mut tabs = vec![];

        let tile_path_diff = tiles.insert_pane(Pane::FileDiff(FileDiffPane::new(Some(
            "Path Diff".to_string(),
        ))));

        // let master_tile = tiles.insert_horizontal_tile(vec![tile_duplicate_file]);
        let master_tile = tiles.insert_horizontal_tile(vec![tile_path_diff]);
        tabs.push(tiles.insert_vertical_tile(vec![master_tile]));

        let root = tiles.insert_tab_tile(tabs);

        egui_tiles::Tree::new("my_tree", root, tiles)
    }
}

impl eframe::App for ZApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let Some(text_rects) = ctx.data_mut(|data| {
            let rects = data.get_temp::<[egui::Rect; 2]>(wheel_rects_id());
            data.remove::<[egui::Rect; 2]>(wheel_rects_id());
            rects
        }) else {
            return;
        };
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        h_scroll::remap_wheel_events(
            &mut raw_input.events,
            pointer,
            text_rects,
            state.ctx_mut().h_scroll_modifier,
        );
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.no_save {
            return;
        }
        self.window_memory.keep_restorable(storage);
        if let Some(state) = self.state.as_mut() {
            state.ctx_mut().remember_paths(&std::env::temp_dir());
        }
        if let Ok(json) = serde_json::to_string(self) {
            storage.set_string(eframe::APP_KEY, json);
            log::debug!("App state saved");
        }
    }

    fn persist_egui_memory(&self) -> bool {
        !self.no_save
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        folder::view::on_exit();
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.frame_stats.begin_frame(ctx, frame);
        // Update conflict cursor before input processing
        {
            let _scope = frame_stats::scope("Conflict count");
            let app_ctx = self
                .state
                .as_mut()
                .expect("State was not valid while processing inputs")
                .ctx_mut();
            let strings_view = app_ctx.strings_view();
            let text_conflicts = if !strings_view
                && app_ctx
                    .viewers
                    .is_some_and(|v| v != Viewers::Pair(ViewerKind::Text))
            {
                0
            } else {
                app_ctx
                    .diff_processor
                    .get_minimal_diff_ctx()
                    .as_ref()
                    .map(|f| f.precomputed_diffs.len())
                    .unwrap_or_default()
            };
            let hex_stops = if strings_view {
                text_conflicts
            } else {
                app_ctx.hex_processor.nav_count()
            };
            let conflict_max = conflict_count(app_ctx.viewers, text_conflicts, hex_stops);
            app_ctx.diff_processor.conflict_cursor.set_max(conflict_max);
        }

        let state = self
            .state
            .as_mut()
            .expect("State should always be valid during update");
        if matches!(state, AppState::Startup(_))
            || ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true)))
        {
            load_shared(&mut state.ctx_mut().keybindings.keymap);
            load_shared(self.folder.keymap_mut());
        }

        let timed = frame_stats::scope("Shortcut dispatch");
        let folders = self.resolve_folder_pair();
        let map_claims_back = self.process_ctx_inputs(ctx, frame, folders);
        // An Undo or a quick diff just changed the sides.
        let folders = self.resolve_folder_pair();
        drop(timed);
        self.frame_stats.mark("Input and shortcuts");

        let current_state = self
            .state
            .take()
            .expect("State should always be valid during update");

        let next_state = match current_state {
            AppState::Startup(mut state_ctx) => {
                self.startup(ctx, frame);
                state_ctx.file_1.set_repaint(ctx);
                state_ctx.file_2.set_repaint(ctx);
                state_ctx.diff_processor.set_repaint(ctx);
                // Nothing else schedules the first Idle frame, which starts the loads.
                ctx.request_repaint();
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.centered_and_justified(|ui| ui.label("Loading..."));
                });
                AppState::Idle(state_ctx)
            }

            AppState::Idle(mut state) => {
                self.zoom = sync_zoom(ctx);
                if folders {
                    self.poll_folder(ctx, &mut state, map_claims_back);
                }

                let timed = frame_stats::scope("Viewer resolution");
                state.file_1.set_pdb_options(&state.pdb_options);
                state.file_2.set_pdb_options(&state.pdb_options);
                let loaded_1 = state.file_1.get_loaded_file();
                let loaded_2 = state.file_2.get_loaded_file();
                state.remember_pick_dir();
                let path_1 = state.file_1.get_full_path();
                let path_2 = state.file_2.get_full_path();
                state.viewer_override.observe_pair(&path_1, &path_2);
                state.header_source_check.observe_pair(&path_1, &path_2);
                state.observe_history();
                fn side(f: &LoadedFile) -> LoadedSide<'_> {
                    LoadedSide {
                        path: f.path(),
                        sniffed: f.viewer_kind(),
                    }
                }
                let resolution = resolve_viewer(
                    state.viewer_override.kind,
                    &state.kinds.table,
                    loaded_1.as_ref().map(side),
                    loaded_2.as_ref().map(side),
                );
                drop(timed);
                let files_for = |resolution: &Option<ViewerResolution>, kind| {
                    resolution.as_ref().map_or([None, None], |r| {
                        r.viewers
                            .files_for(kind, [loaded_1.clone(), loaded_2.clone()])
                    })
                };
                let timed = frame_stats::scope("Image");
                // Decoding follows the first resolution, so a failed decode stays cached (and
                // the pair stays in Hex) instead of being retried every frame. No files drops
                // the old pair's pixels and textures.
                let [image_1, image_2] = files_for(&resolution, ViewerKind::Image);
                state.image_processor.request(image_1, image_2);
                state
                    .image_processor
                    .poll(ctx.input(|i| i.max_texture_side));
                let resolution =
                    resolution.map(|r| image_decode_fallback(r, &state.image_processor.failures()));
                drop(timed);
                // Like the image decode above: probing follows the first resolution.
                let timed = frame_stats::scope("Video frames");
                let video_files = files_for(&resolution, ViewerKind::Video);
                let video = video_files.iter().any(Option::is_some);
                let ffmpeg = video.then(|| state.ffmpeg.lookup().ok()).flatten();
                state.video_frames.request(video_files, ffmpeg);
                state.video_frames.poll(ctx.input(|i| i.max_texture_side));
                let resolution = resolution
                    .map(|r| decode_fallback(r, ViewerKind::Video, &state.video_frames.failures()));
                drop(timed);
                let timed = frame_stats::scope("Audio");
                // Only a media pair looks ffmpeg up.
                let resolution = resolution.map(|r| {
                    if r.viewers.shows(ViewerKind::Audio) || r.viewers.shows(ViewerKind::Video) {
                        ffmpeg_fallback(r, state.ffmpeg.lookup())
                    } else {
                        r
                    }
                });
                // Video audio decodes on the first Audio tab open and stays until the pair changes.
                let viewers = resolution.as_ref().map(|r| r.viewers);
                let [audio_1, audio_2] = if viewers == Some(Viewers::Pair(ViewerKind::Video)) {
                    state.audio_processor.video_pair_files(
                        state.video_meta.tab == VideoTab::Audio,
                        [loaded_1.clone(), loaded_2.clone()],
                    )
                } else {
                    files_for(&resolution, ViewerKind::Audio)
                };
                if (audio_1.is_some() || audio_2.is_some())
                    && let Ok(ffmpeg) = state.ffmpeg.lookup()
                {
                    state.audio_processor.set_context(ctx);
                    state.audio_processor.request(ffmpeg, audio_1, audio_2);
                } else {
                    // Kills running decodes and drops the old pair's samples.
                    state.audio_processor.clear();
                }
                state.audio_processor.poll();
                let resolution = resolution.map(|r| {
                    decode_fallback(r, ViewerKind::Audio, &state.audio_processor.failures())
                });
                drop(timed);
                // Resolved every frame, so only a changed reason is logged.
                let fallback = resolution.as_ref().and_then(|r| r.fallback.clone());
                if fallback != state.viewer_fallback {
                    if let Some(reason) = &fallback {
                        log::warn!("{}", reason);
                    }
                    state.viewer_fallback = fallback;
                }
                state.viewers = if folders {
                    Some(Viewers::Folders)
                } else {
                    resolution.as_ref().map(|r| r.viewers)
                };
                // Metadata compares two files, so a mismatched pair has none.
                let timed = frame_stats::scope("Media metadata");
                let audio_pair = match (state.viewers, &loaded_1, &loaded_2) {
                    (Some(Viewers::Pair(ViewerKind::Audio)), Some(a), Some(b)) => state
                        .ffmpeg
                        .lookup()
                        .ok()
                        .map(|ffmpeg| ([a.clone(), b.clone()], ffmpeg)),
                    _ => None,
                };
                state.audio_meta.request(audio_pair);
                let video_pair = match (state.viewers, &loaded_1, &loaded_2) {
                    (Some(Viewers::Pair(ViewerKind::Video)), Some(a), Some(b)) => state
                        .ffmpeg
                        .lookup()
                        .ok()
                        .map(|ffmpeg| ([a.clone(), b.clone()], ffmpeg)),
                    _ => None,
                };
                state.video_meta.request(video_pair);
                drop(timed);
                let timed = frame_stats::scope("Hex");
                let [hex_1, hex_2] = files_for(&resolution, ViewerKind::Hex);
                let hex_files = [hex_1.clone(), hex_2.clone()];
                // The cursor may hold the text diff's or the previous pair's stop.
                if state.hex_processor.request(ctx, hex_1, hex_2)
                    && state.viewers == Some(Viewers::Pair(ViewerKind::Hex))
                {
                    state.diff_processor.conflict_cursor.set(0);
                }
                state.hex_processor.poll();
                drop(timed);

                let timed = frame_stats::scope("Hex strings");
                // The text diff's state is the other mode's (or another pair's) on a switch.
                let strings_view = state.strings_view();
                if strings_view != state.strings_active {
                    state.strings_active = strings_view;
                    state.diff_processor.cancel_in_progress();
                    state.diff_processor.in_progress_input = None;
                    state.diff_processor.reset_ctx();
                }
                if strings_view {
                    state
                        .hex_strings
                        .request(ctx, hex_files, state.hex_settings.min_string_len);
                    state.hex_strings.poll();
                } else {
                    state.hex_strings.clear();
                }
                drop(timed);
                self.frame_stats.mark("Viewer requests and polling");
                let timed = frame_stats::scope("Build diff input");
                let strings_files = state
                    .hex_strings
                    .sides()
                    .map(|sides| sides.each_ref().map(|s| s.as_ref().map(|s| s.file.clone())));

                let is_text = if strings_view {
                    strings_files.is_some()
                } else {
                    state.viewers.is_none_or(|v| v.shows(ViewerKind::Text))
                };
                let loaded = [state.file_1.get_loaded_file(), state.file_2.get_loaded_file()];
                let cached = loaded.each_ref().map(|f| f.as_ref().and_then(|f| f.text().cloned()));
                let dumps = loaded.each_ref().map(|f| f.as_ref().is_some_and(LoadedFile::is_dump));
                // A mismatched pair's text side is diffed alone, so its rows are all one side's.
                // Pins pair lines of both sides, and the cursor may hold another viewer's stop.
                let ([text_1, text_2], pins, pdb_dumps) = match (&strings_files, state.viewers) {
                    (Some(files), _) => (files.clone(), state.diff_processor.pins().to_vec(), [false; 2]),
                    (None, Some(viewers @ Viewers::Sides(_))) => {
                        state.diff_processor.conflict_cursor.set(0);
                        let dumps = viewers.files_for(ViewerKind::Text, dumps.map(Some));
                        (
                            viewers.files_for(ViewerKind::Text, cached),
                            Vec::new(),
                            dumps.map(|dump| dump == Some(true)),
                        )
                    }
                    _ => (cached, state.diff_processor.pins().to_vec(), dumps),
                };

                let update_input = UpdateDiffRowsInput {
                    file_1: text_1,
                    file_2: text_2,
                    options: state.diff_options.clone(),
                    myers_diff_algorithm: state.myers_diff_algorithm,
                    pins,
                    collect_trace: self.open_phase_trace_window || self.phase_overlay,
                    pdb_dumps,
                    strings_view: strings_files.is_some(),
                };
                drop(timed);

                let timed = frame_stats::scope("Compare with shown diff");
                let diff_ctx_invalidated = if state.file_1.get_loading_path().is_some()
                    || state.file_2.get_loading_path().is_some()
                {
                    false
                } else if let Some(in_progress_input) = &state.diff_processor.in_progress_input {
                    *in_progress_input != update_input
                } else if let Some(diff_ctx) = state.diff_processor.get_minimal_diff_ctx() {
                    let input_equal = update_input == diff_ctx.input;

                    if !input_equal && state.diff_processor.in_progress_input.is_none() {
                        log::debug!("diff_ctx invalidated!");
                    }
                    !input_equal
                } else {
                    state.diff_processor.in_progress_input.is_none()
                };
                drop(timed);

                if diff_ctx_invalidated
                    && is_text
                    && (strings_files.is_some()
                        || state.file_1.get_cached_file().is_some()
                        || state.file_2.get_cached_file().is_some())
                {
                    let _scope = frame_stats::scope("Request recompute");
                    state.diff_processor.request_update(update_input);
                }

                let timed = frame_stats::scope("Poll diff stages");
                state.diff_processor.update();
                drop(timed);
                self.frame_stats.mark("Text diff pipeline");

                self.ui(ctx, frame, &mut state);
                self.apply_folder_root_requests(&mut state);

                AppState::Idle(state)
            }

            AppState::Exit(state) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                AppState::Exit(state)
            }
        };

        self.state = Some(next_state);
    }
}
