use super::{
    ZApp,
    confirm::{FileChange, FileChangePrompt, request_merge_save},
    counterpart::run_switch_header_source,
    launch::{toggle_all_options, toggle_option},
    quickdiff::{
        LocalFileRefusal, apply_quick_diff, diff_against_local_file, run_diff_against_shelf_base,
    },
    state::AppState,
};
use eframe::egui::{self, PointerButton};
use zcommon_ui::keymap::{Action, Shortcut};
use zdiff::universal_path::UniversalPath;

use crate::{
    folder::tree_map,
    keybindings::FileAction,
    p4::{P4Command, set_p4_slot_profile},
    revert::HistoryStep,
    toggle_all::OptionSet,
    ui_egui::export,
    viewer::video_meta::VideoTab,
};

impl ZApp {
    pub(super) fn request_shutdown(&mut self) {
        if let Some(state) = self.state.take() {
            let ctx = state.into_ctx();
            self.state = Some(AppState::Exit(ctx));
        }
    }

    pub(super) fn process_ctx_inputs(
        &mut self,
        ctx: &egui::Context,
        _frame: &mut eframe::Frame,
        folders: bool,
    ) -> bool {
        let map_claims_back = tree_map::take_mouse_back_claim(ctx);
        if let Some(prompt) = &mut self.file_change {
            prompt.take_keys(ctx);
        }
        // The editor takes the captured key press only later in this frame, when it is drawn.
        let blocked = self.shortcuts_blocked();
        let app_state_ctx = self
            .state
            .as_mut()
            .expect("State was not valid while processing inputs")
            .ctx_mut();
        let user_quit: bool = false;
        // Read outside ctx.input: Context methods inside its closure can deadlock.
        let text_focused = ctx.wants_keyboard_input();
        let mut history_step = None;
        let mut diff_local_file = false;
        let mut diff_shelf_base = false;
        let mut switch_header_source = false;
        let mut tab_pressed = false;
        let mut esc_pressed = false;
        let mut save_merge = false;
        let mut export_diff = false;
        let mut open_style = false;
        {
            ctx.input(|r| {
                if blocked {
                    return;
                }
                tab_pressed = r.key_pressed(egui::Key::Tab);
                esc_pressed = r.key_pressed(egui::Key::Escape);

                // DoubleLeftClick
                if r.pointer.button_double_clicked(PointerButton::Primary)
                    && let Some(mouse_pos) = r.pointer.interact_pos()
                {
                    log::info!("double click @({},{})", mouse_pos.x, mouse_pos.y);
                }
                if r.pointer.button_clicked(PointerButton::Middle)
                    && let Some(mouse_pos) = r.pointer.interact_pos()
                {
                    log::info!("middle click @({},{})", mouse_pos.x, mouse_pos.y);
                }

                let keymap = &app_state_ctx.keybindings.keymap;
                let actions = if map_claims_back {
                    let unclaimed = |e: &&egui::Event| {
                        !matches!(
                            e,
                            egui::Event::PointerButton {
                                button: PointerButton::Extra1,
                                ..
                            }
                        )
                    };
                    let events: Vec<_> = r.events.iter().filter(unclaimed).cloned().collect();
                    keymap.dispatch(&events, text_focused)
                } else {
                    keymap.dispatch(&r.events, text_focused)
                };
                for action in actions {
                    if folders && !action.applies_to_folders() {
                        continue;
                    }
                    log::info!("Action triggered: {}", action.label());
                    match action {
                        FileAction::OpenFileSource => Self::open_file_picker(
                            app_state_ctx.file_1.get_tx(),
                            app_state_ctx.pick_dir.as_deref(),
                            ctx.clone(),
                        ),
                        FileAction::OpenFileTarget => Self::open_file_picker(
                            app_state_ctx.file_2.get_tx(),
                            app_state_ctx.pick_dir.as_deref(),
                            ctx.clone(),
                        ),
                        FileAction::RefreshDiff => {
                            app_state_ctx.diff_processor.reset_ctx();
                            Self::refresh_file_contents(
                                &mut app_state_ctx.file_1,
                                &mut app_state_ctx.file_2,
                            );
                        }
                        FileAction::RefreshDiffRowsOnly => {
                            app_state_ctx.diff_processor.reset_ctx();
                        }
                        FileAction::OpenKeybindings => self.open_shortcuts_window = true,
                        FileAction::OpenUniversalPath => self.open_universal_path_window = true,
                        FileAction::Find => app_state_ctx.find_open = true,
                        FileAction::Goto => app_state_ctx.goto_open = true,
                        FileAction::SaveMerge => save_merge = true,
                        FileAction::ExportDiff => export_diff = true,
                        FileAction::OpenMerge => self.open_merge_form.open = true,
                        FileAction::ClearFilePaths => Self::clear_file_paths(
                            &mut app_state_ctx.file_1,
                            &mut app_state_ctx.file_2,
                            &mut app_state_ctx.diff_processor,
                        ),
                        FileAction::OpenFileViewers => self.open_viewers_window = true,
                        FileAction::OpenStyle => open_style = true,
                        FileAction::NextFrame | FileAction::PrevFrame => {
                            if app_state_ctx.video_meta.tab == VideoTab::Frames {
                                app_state_ctx
                                    .video_frames
                                    .step(action == FileAction::NextFrame);
                            }
                        }
                        FileAction::NextConflict | FileAction::PrevConflict
                            if let Some(merge) = &mut self.merge =>
                        {
                            merge.navigate(action == FileAction::NextConflict);
                        }
                        FileAction::NextConflict => {
                            app_state_ctx.diff_processor.conflict_cursor.inc();
                            log::info!(
                                "ConflictCursor++ @{}",
                                app_state_ctx.diff_processor.conflict_cursor.get()
                            );
                        }
                        FileAction::PrevConflict => {
                            app_state_ctx.diff_processor.conflict_cursor.dec();
                            log::info!(
                                "ConflictCursor-- @{}",
                                app_state_ctx.diff_processor.conflict_cursor.get()
                            );
                        }
                        // The popup takes Enter; stepping here would move the kept hits under an error.
                        FileAction::NextFind if !app_state_ctx.find_open => {
                            app_state_ctx.diff_processor.find_cursor.inc();
                            log::info!(
                                "FindCursor++ @{}",
                                app_state_ctx.diff_processor.find_cursor.get()
                            );
                        }
                        FileAction::PrevFind if !app_state_ctx.find_open => {
                            app_state_ctx.diff_processor.find_cursor.dec();
                            log::info!(
                                "FindCursor-- @{}",
                                app_state_ctx.diff_processor.find_cursor.get()
                            );
                        }
                        FileAction::NextFind | FileAction::PrevFind => {}
                        FileAction::RevisionGraph => match &app_state_ctx.file_1.get_full_path() {
                            file @ UniversalPath::Depot(..) => {
                                match P4Command::open_revision_graph(file) {
                                    Ok(_) => {
                                        log::info!("Revision graph returned Ok");
                                    }
                                    Err(e) => log::error!("Failed to open revision graph: {e}"),
                                }
                            }
                            UniversalPath::Local(path_buf) | UniversalPath::Git(path_buf, _) => {
                                log::info!(
                                    "Can not open revision graph for local path {}",
                                    path_buf.display()
                                );
                            }
                        },
                        FileAction::TimelapseView => match &app_state_ctx.file_1.get_full_path() {
                            file @ UniversalPath::Depot(..) => {
                                match P4Command::open_timelapse_view(file) {
                                    Ok(_) => {
                                        log::info!("Timelapse view returned Ok");
                                    }
                                    Err(e) => log::error!("Failed to open timelapse view: {e}"),
                                }
                            }
                            UniversalPath::Local(path_buf) | UniversalPath::Git(path_buf, _) => {
                                log::info!(
                                    "Can not open timelapse view for local path {}",
                                    path_buf.display()
                                );
                            }
                        },
                        FileAction::Undo | FileAction::Redo
                            if let Some(merge) = &mut self.merge =>
                        {
                            merge.undo_redo(action == FileAction::Redo);
                        }
                        FileAction::Undo => history_step = Some(HistoryStep::Undo),
                        FileAction::Redo => history_step = Some(HistoryStep::Redo),
                        FileAction::DiffLocalFile => diff_local_file = true,
                        FileAction::DiffShelfBase => diff_shelf_base = true,
                        FileAction::SwitchHeaderSource => switch_header_source = true,
                        FileAction::SwapSides => {
                            app_state_ctx.sides_swapped = !app_state_ctx.sides_swapped
                        }
                        FileAction::IgnoreWhitespace
                        | FileAction::IgnoreComments
                        | FileAction::IgnoreRegex
                        | FileAction::IgnoreLineEndings
                        | FileAction::IgnoreFileMarkers
                        | FileAction::HighlightRows
                        | FileAction::GhostRows
                        | FileAction::LinkHScroll
                        | FileAction::WordWrap
                        | FileAction::DiffOnly
                        | FileAction::FewerContextRows
                        | FileAction::MoreContextRows => toggle_option(app_state_ctx, action),
                        FileAction::CollapseAllExpanded => {
                            app_state_ctx.diff_processor.collapse_all_blocks()
                        }
                        FileAction::ToggleAllOptions => toggle_all_options(
                            &mut app_state_ctx.toggle_all,
                            &mut app_state_ctx.diff_options,
                            &mut app_state_ctx.word_wrap,
                        ),
                    }
                }
                let current = OptionSet::read(&app_state_ctx.diff_options, app_state_ctx.word_wrap);
                app_state_ctx.toggle_all.observe(current);

                let handle_kb = |opt: &Option<Shortcut>, func: &mut dyn FnMut(Shortcut)| {
                    if let Some(kb) = opt
                        && kb.matches(r)
                    {
                        log::info!("Shortcut triggered: {}", kb.format());
                        func(*kb);
                    }
                };

                for (i, (kb, path)) in app_state_ctx
                    .keybindings
                    .user_quick_diffs
                    .iter()
                    .enumerate()
                {
                    handle_kb(kb, &mut |kb| {
                        log::info!(
                            "User Quick Diff Shortcut [{}] triggered: {}",
                            i + 1,
                            kb.format()
                        );

                        if let Err(refusal) = apply_quick_diff(
                            path,
                            &mut app_state_ctx.file_1,
                            &mut app_state_ctx.file_2,
                            &std::env::temp_dir(),
                        ) {
                            log::warn!(
                                "User Quick Diff Shortcut [{}] disabled: {}:\n{}\n{}",
                                i + 1,
                                refusal,
                                app_state_ctx.file_1.get_full_path(),
                                app_state_ctx.file_2.get_full_path()
                            );
                        } else {
                            // Before the sides load: their fetches read it on the loader thread.
                            set_p4_slot_profile(path.p4_profile);
                            if path.source.is_some() {
                                log::info!(
                                    "User Quick Diff Shortcut set paths:\nSource: {}\nTarget: {}",
                                    app_state_ctx.file_1.get_full_path(),
                                    app_state_ctx.file_2.get_full_path()
                                );
                            } else {
                                log::info!(
                                    "User Quick Diff Shortcut set paths:\nTarget: {}",
                                    app_state_ctx.file_2.get_full_path()
                                );
                            }
                        }
                    });
                }
            });
        }
        if tab_pressed && !text_focused && !folders {
            // begin_pass already made Tab a focus move; cancel it before any widget takes it.
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            self.toggle_active_side = true;
        }
        if esc_pressed
            && !folders
            && !app_state_ctx.find_open
            && !app_state_ctx.goto_open
            && self.pending_p4_edit.is_none()
        {
            app_state_ctx.diff_processor.clear_results();
            app_state_ctx.hex_processor.clear_highlight();
        }
        if open_style {
            self.style_window.open(ctx);
        }
        // After the input closure: this writes to disk.
        if save_merge {
            match &mut self.merge {
                Some(merge) => {
                    let shown = [
                        app_state_ctx.file_1.get_full_path(),
                        app_state_ctx.file_2.get_full_path(),
                    ];
                    let confirm = app_state_ctx.confirm_file_changes;
                    request_merge_save(merge, &mut self.file_change, confirm, shown);
                }
                None => log::info!("Save Merge: no merge is open"),
            }
        }
        if export_diff {
            let diff_ctx = (self.merge.is_none() && app_state_ctx.shows_text_diff())
                .then(|| app_state_ctx.diff_processor.get_minimal_diff_ctx())
                .flatten();
            match diff_ctx {
                Some(diff_ctx) => export::export_diff(&diff_ctx),
                None => log::info!("Export Diff: no text diff is shown"),
            }
        }
        if let Some(step) = history_step {
            if !app_state_ctx.confirm_file_changes {
                Self::step_history(app_state_ctx, step);
            } else if let Some(path) = Self::step_unless_revert(app_state_ctx, step) {
                let shown = [
                    app_state_ctx.file_1.get_full_path(),
                    app_state_ctx.file_2.get_full_path(),
                ];
                let change = FileChange::RevertStep(step, path);
                self.file_change = Some(FileChangePrompt::new(change, shown));
            }
        }
        // After the input closure too: p4 can take a while.
        if diff_local_file {
            let p4 = P4Command::new(false).for_file(app_state_ctx.file_1.get_full_path());
            match diff_against_local_file(&mut app_state_ctx.file_1, &mut app_state_ctx.file_2, &p4)
            {
                Ok(local) => log::info!("Diffing against the local file {}", local.display()),
                Err(refusal @ LocalFileRefusal::LocalSource(_)) => {
                    log::info!("Can not diff against the local file: {refusal}")
                }
                Err(refusal) => log::error!("Can not diff against the local file: {refusal}"),
            }
        }
        if diff_shelf_base {
            run_diff_against_shelf_base(&mut app_state_ctx.file_1, &mut app_state_ctx.file_2);
        }
        if switch_header_source {
            run_switch_header_source(&mut app_state_ctx.file_1, &mut app_state_ctx.file_2);
        }

        if user_quit {
            self.request_shutdown();
        }
        map_claims_back
    }
}
