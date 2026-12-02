use eframe::egui;
use std::path::PathBuf;
use zdiff::universal_path::UniversalPath;

use crate::{
    revert::{HistoryStep, PlannedRevert, RevertTarget},
    ui_egui::{diff_pane::revert_texts, merge_pane::MergeView},
};

pub(super) enum FileChange {
    Revert(RevertTarget, PlannedRevert),
    RevertStep(HistoryStep, PathBuf),
    MergeSave(PathBuf),
}

impl FileChange {
    fn summary(&self) -> (String, String) {
        let (action, path) = match self {
            FileChange::Revert(target, planned) => (revert_texts(*target).0, &planned.path),
            FileChange::RevertStep(HistoryStep::Undo, path) => ("Undo Revert", path),
            FileChange::RevertStep(HistoryStep::Redo, path) => ("Redo Revert", path),
            FileChange::MergeSave(path) => ("Save Merge", path),
        };
        let name = path
            .file_name()
            .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        (format!("{action}: {name}"), path.display().to_string())
    }
}

pub(super) fn request_merge_save(
    merge: &mut MergeView,
    prompt: &mut Option<FileChangePrompt>,
    confirm: bool,
    shown_paths: [UniversalPath; 2],
) {
    match merge.loaded_output() {
        Some(output) if confirm => {
            let change = FileChange::MergeSave(output.to_path_buf());
            *prompt = Some(FileChangePrompt::new(change, shown_paths));
        }
        _ => merge.request_save(),
    }
}

pub(super) struct FileChangePrompt {
    change: FileChange,
    shown_paths: [UniversalPath; 2],
    dont_ask_again: bool,
    key_answer: Option<bool>,
}

pub(super) enum Prompted {
    Open(FileChangePrompt),
    Yes(FileChange),
    Closed,
}

impl FileChangePrompt {
    pub(super) fn new(change: FileChange, shown_paths: [UniversalPath; 2]) -> Self {
        Self {
            change,
            shown_paths,
            dont_ask_again: false,
            key_answer: None,
        }
    }

    /// Run before anything else reads keys this frame: panes draw before the prompt does.
    pub(super) fn take_keys(&mut self, ctx: &egui::Context) {
        let (enter, escape) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            )
        });
        if escape {
            self.key_answer = Some(false);
        } else if enter {
            self.key_answer = Some(true);
        }
    }

    pub(super) fn show(
        mut self,
        ctx: &egui::Context,
        shown_paths: [UniversalPath; 2],
        confirm_file_changes: &mut bool,
    ) -> Prompted {
        let (summary, full_path) = self.change.summary();
        if shown_paths != self.shown_paths {
            log::info!("{summary} dropped: the diff shows other files now");
            return Prompted::Closed;
        }
        ctx.memory_mut(|m| {
            if let Some(focused) = m.focused() {
                m.surrender_focus(focused);
            }
        });
        let mut clicked = None;
        // Not `should_close`: a backdrop click or Esc must not dismiss it unanswered.
        egui::Modal::new(egui::Id::new("file_change_prompt")).show(ctx, |ui| {
            ui.heading("Action modifies file");
            ui.label(&summary).on_hover_text(full_path);
            ui.checkbox(&mut self.dont_ask_again, "Don't ask again");
            ui.horizontal(|ui| {
                if ui.button("Yes").clicked() {
                    clicked = Some(true);
                }
                if ui.button("No").clicked() {
                    clicked = Some(false);
                }
            });
        });
        match clicked.or(self.key_answer.take()) {
            Some(true) => {
                if self.dont_ask_again {
                    *confirm_file_changes = false;
                }
                Prompted::Yes(self.change)
            }
            Some(false) => {
                log::info!("{summary} declined");
                Prompted::Closed
            }
            None => Prompted::Open(self),
        }
    }
}
