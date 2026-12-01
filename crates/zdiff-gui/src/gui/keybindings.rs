use eframe::egui::{self, Key, Modifiers};
use zcommon_ui::{
    common::{icon_button, section_heading},
    keymap::{Action, Keymap, Shortcut, TypingPolicy},
    keymap_editor::KeymapEditor,
    shared_keymap::SharedAction,
};

use crate::p4::{P4Profile, ui_p4_profile_combo};

type RootAndPath = (String, String);

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct QuickDiffPaths {
    pub target: RootAndPath,
    pub source: Option<RootAndPath>,
    /// A `P4Profile` id; `None` is Auto.
    #[serde(default)]
    pub p4_profile: Option<u64>,
}

const DEFAULT_COMMAND_ENABLE: bool = true;
const DEFAULT_CONTROL_ENABLE: bool = !cfg!(target_os = "macos");

const CTRL: Modifiers = Modifiers {
    ctrl: DEFAULT_CONTROL_ENABLE,
    command: DEFAULT_COMMAND_ENABLE,
    ..Modifiers::NONE
};
const CTRL_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..CTRL
};
const CTRL_ALT: Modifiers = Modifiers { alt: true, ..CTRL };

const fn shortcut(key: Key, modifiers: Modifiers) -> Shortcut {
    Shortcut::Key { key, modifiers }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileAction {
    OpenFileSource,
    OpenFileTarget,
    RefreshDiff,
    RefreshDiffRowsOnly,
    OpenKeybindings,
    OpenUniversalPath,
    Find,
    Goto,
    NextConflict,
    PrevConflict,
    NextFind,
    PrevFind,
    RevisionGraph,
    TimelapseView,
    Undo,
    Redo,
    /// Target becomes the local file of the source depot file.
    DiffLocalFile,
    DiffShelfBase,
    SwitchHeaderSource,
    SwapSides,
    IgnoreWhitespace,
    IgnoreComments,
    IgnoreRegex,
    IgnoreLineEndings,
    IgnoreFileMarkers,
    HighlightRows,
    GhostRows,
    LinkHScroll,
    WordWrap,
    DiffOnly,
    FewerContextRows,
    MoreContextRows,
    CollapseAllExpanded,
    ToggleAllOptions,
    SaveMerge,
    NextFrame,
    PrevFrame,
    OpenMerge,
    ClearFilePaths,
    OpenFileViewers,
    OpenStyle,
    ExportDiff,
}

impl Action for FileAction {
    fn all() -> &'static [Self] {
        &[
            Self::OpenFileSource,
            Self::OpenFileTarget,
            Self::RefreshDiff,
            Self::RefreshDiffRowsOnly,
            Self::OpenKeybindings,
            Self::OpenUniversalPath,
            Self::Find,
            Self::Goto,
            Self::NextConflict,
            Self::PrevConflict,
            Self::NextFind,
            Self::PrevFind,
            Self::RevisionGraph,
            Self::TimelapseView,
            Self::Undo,
            Self::Redo,
            Self::DiffLocalFile,
            Self::DiffShelfBase,
            Self::SwitchHeaderSource,
            Self::SwapSides,
            Self::IgnoreWhitespace,
            Self::IgnoreComments,
            Self::IgnoreRegex,
            Self::IgnoreLineEndings,
            Self::IgnoreFileMarkers,
            Self::HighlightRows,
            Self::GhostRows,
            Self::LinkHScroll,
            Self::WordWrap,
            Self::DiffOnly,
            Self::FewerContextRows,
            Self::MoreContextRows,
            Self::CollapseAllExpanded,
            Self::ToggleAllOptions,
            Self::SaveMerge,
            Self::NextFrame,
            Self::PrevFrame,
            Self::OpenMerge,
            Self::ClearFilePaths,
            Self::OpenFileViewers,
            Self::OpenStyle,
            Self::ExportDiff,
        ]
    }

    fn name(self) -> &'static str {
        match self {
            Self::OpenFileSource => "open_file_source",
            Self::OpenFileTarget => "open_file_target",
            Self::RefreshDiff => "refresh_diff",
            Self::RefreshDiffRowsOnly => "refresh_diff_rows_only",
            Self::OpenKeybindings => "open_options_keybindings",
            Self::OpenUniversalPath => "open_universal_path",
            Self::Find => "find",
            Self::Goto => "goto",
            Self::NextConflict => "next_conflict",
            Self::PrevConflict => "prev_conflict",
            Self::NextFind => "next_find",
            Self::PrevFind => "prev_find",
            Self::RevisionGraph => "revision_graph",
            Self::TimelapseView => "timelapse_view",
            Self::Undo => "undo_revert",
            Self::Redo => "redo_revert",
            Self::DiffLocalFile => "diff_local_file",
            Self::DiffShelfBase => "diff_shelf_base",
            Self::SwitchHeaderSource => "switch_header_source",
            Self::SwapSides => "swap_sides",
            Self::IgnoreWhitespace => "ignore_whitespace",
            Self::IgnoreComments => "ignore_comments",
            Self::IgnoreRegex => "ignore_regex",
            Self::IgnoreLineEndings => "ignore_line_endings",
            Self::IgnoreFileMarkers => "ignore_file_markers",
            Self::HighlightRows => "highlight_rows",
            Self::GhostRows => "ghost_rows",
            Self::LinkHScroll => "link_h_scroll",
            Self::WordWrap => "word_wrap",
            Self::DiffOnly => "diff_only",
            Self::FewerContextRows => "diff_only_fewer_context_rows",
            Self::MoreContextRows => "diff_only_more_context_rows",
            Self::CollapseAllExpanded => "collapse_all_expanded",
            Self::ToggleAllOptions => "toggle_all_options",
            Self::SaveMerge => "save_merge",
            Self::NextFrame => "next_frame",
            Self::PrevFrame => "prev_frame",
            Self::OpenMerge => "open_merge",
            Self::ClearFilePaths => "clear_file_paths",
            Self::OpenFileViewers => "open_file_viewers",
            Self::OpenStyle => "open_style",
            Self::ExportDiff => "export_diff",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::OpenFileSource => "Open Left",
            Self::OpenFileTarget => "Open Right",
            Self::RefreshDiff => "Refresh",
            Self::RefreshDiffRowsOnly => "Recompute Diff (Keep Loaded Files)",
            Self::OpenKeybindings => "Open Keyboard Shortcuts",
            Self::OpenUniversalPath => "Open P4Config Settings",
            Self::Find => "Find",
            Self::Goto => "Go to Line / Offset",
            Self::NextConflict => "Next Difference",
            Self::PrevConflict => "Previous Difference",
            Self::NextFind => "Next Find Result",
            Self::PrevFind => "Previous Find Result",
            Self::RevisionGraph => "P4V Revision Graph",
            Self::TimelapseView => "P4V Timelapse View",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::DiffLocalFile => "Diff Left Against Local File",
            Self::DiffShelfBase => "Diff Shelved File Against Base",
            Self::SwitchHeaderSource => "Switch Header/Source",
            Self::SwapSides => "Swap Sides",
            Self::IgnoreWhitespace => "Ignore Whitespace",
            Self::IgnoreComments => "Ignore Comments",
            Self::IgnoreRegex => "Ignore Regex",
            Self::IgnoreLineEndings => "Ignore Line Endings",
            Self::IgnoreFileMarkers => "Ignore File Markers",
            Self::HighlightRows => "Highlight Rows",
            Self::GhostRows => "Ghost Rows",
            Self::LinkHScroll => "Link Horizontal Scrolling",
            Self::WordWrap => "Word Wrap",
            Self::DiffOnly => "Diff Only",
            Self::FewerContextRows => "Diff Only: Fewer Context Rows",
            Self::MoreContextRows => "Diff Only: More Context Rows",
            Self::CollapseAllExpanded => "Collapse All Expanded",
            Self::ToggleAllOptions => "Toggle All Options",
            Self::SaveMerge => "Save Merge",
            Self::NextFrame => "Video: Next Frame",
            Self::PrevFrame => "Video: Previous Frame",
            Self::OpenMerge => "Open Merge",
            Self::ClearFilePaths => "Clear File Paths",
            Self::OpenFileViewers => "Open File Viewer Settings",
            Self::OpenStyle => "Open Style Settings",
            Self::ExportDiff => "Export Diff",
        }
    }

    fn defaults(self) -> &'static [Shortcut] {
        match self {
            Self::OpenFileSource => SharedAction::Open1.defaults(),
            Self::OpenFileTarget => SharedAction::Open2.defaults(),
            Self::RefreshDiff => SharedAction::Refresh.defaults(),
            Self::RefreshDiffRowsOnly => &[Shortcut::Key {
                key: Key::R,
                modifiers: CTRL_ALT,
            }],
            Self::OpenKeybindings => SharedAction::OpenKeybindings.defaults(),
            Self::OpenUniversalPath => &[Shortcut::Key {
                key: Key::U,
                modifiers: CTRL,
            }],
            Self::Find => SharedAction::Find.defaults(),
            Self::Goto => &[Shortcut::Key {
                key: Key::G,
                modifiers: CTRL,
            }],
            Self::NextConflict => SharedAction::NextDiff.defaults(),
            Self::PrevConflict => SharedAction::PrevDiff.defaults(),
            Self::NextFind => &[Shortcut::Key {
                key: Key::Enter,
                modifiers: Modifiers::NONE,
            }],
            Self::PrevFind => &[Shortcut::Key {
                key: Key::Enter,
                modifiers: Modifiers::SHIFT,
            }],
            Self::RevisionGraph => &[Shortcut::Key {
                key: Key::R,
                modifiers: CTRL_SHIFT,
            }],
            Self::TimelapseView => &[Shortcut::Key {
                key: Key::T,
                modifiers: CTRL_SHIFT,
            }],
            Self::Undo => SharedAction::Undo.defaults(),
            Self::Redo => SharedAction::Redo.defaults(),
            Self::DiffLocalFile => &[Shortcut::Key {
                key: Key::L,
                modifiers: CTRL,
            }],
            Self::SwapSides => SharedAction::SwapSides.defaults(),
            Self::IgnoreWhitespace => &[Shortcut::Key {
                key: Key::W,
                modifiers: Modifiers::ALT,
            }],
            Self::IgnoreComments => &[Shortcut::Key {
                key: Key::C,
                modifiers: Modifiers::ALT,
            }],
            Self::IgnoreRegex => &[Shortcut::Key {
                key: Key::X,
                modifiers: Modifiers::ALT,
            }],
            Self::IgnoreLineEndings => &[Shortcut::Key {
                key: Key::E,
                modifiers: Modifiers::ALT,
            }],
            Self::IgnoreFileMarkers => &[Shortcut::Key {
                key: Key::M,
                modifiers: Modifiers::ALT,
            }],
            Self::HighlightRows => &[Shortcut::Key {
                key: Key::H,
                modifiers: Modifiers::ALT,
            }],
            Self::GhostRows => &[Shortcut::Key {
                key: Key::G,
                modifiers: Modifiers::ALT,
            }],
            Self::LinkHScroll => &[Shortcut::Key {
                key: Key::L,
                modifiers: Modifiers::ALT,
            }],
            Self::WordWrap => &[Shortcut::Key {
                key: Key::Z,
                modifiers: Modifiers::ALT,
            }],
            Self::DiffOnly => &[Shortcut::Key {
                key: Key::D,
                modifiers: Modifiers::ALT,
            }],
            Self::FewerContextRows => &[Shortcut::Key {
                key: Key::OpenBracket,
                modifiers: Modifiers::ALT,
            }],
            Self::MoreContextRows => &[Shortcut::Key {
                key: Key::CloseBracket,
                modifiers: Modifiers::ALT,
            }],
            Self::CollapseAllExpanded => &[],
            Self::ToggleAllOptions => &[Shortcut::Key {
                key: Key::A,
                modifiers: Modifiers::ALT,
            }],
            Self::DiffShelfBase => &[Shortcut::Key {
                key: Key::B,
                modifiers: CTRL,
            }],
            Self::SwitchHeaderSource => &[Shortcut::Key {
                key: Key::O,
                modifiers: Modifiers::ALT,
            }],
            Self::SaveMerge => &[Shortcut::Key {
                key: Key::S,
                modifiers: CTRL,
            }],
            Self::NextFrame => &[Shortcut::Key {
                key: Key::ArrowRight,
                modifiers: Modifiers::NONE,
            }],
            Self::PrevFrame => &[Shortcut::Key {
                key: Key::ArrowLeft,
                modifiers: Modifiers::NONE,
            }],
            Self::OpenMerge => &[Shortcut::Key {
                key: Key::M,
                modifiers: CTRL,
            }],
            Self::ClearFilePaths => SharedAction::ClearPaths.defaults(),
            Self::OpenFileViewers => &[Shortcut::Key {
                key: Key::V,
                modifiers: CTRL_ALT,
            }],
            Self::OpenStyle => SharedAction::OpenStyle.defaults(),
            Self::ExportDiff => SharedAction::Export.defaults(),
        }
    }

    // Keys pressed while typing must not rewrite a file on disk or wipe both paths.
    fn typing_policy(self) -> TypingPolicy {
        match self {
            Self::Undo | Self::Redo | Self::ClearFilePaths => TypingPolicy::Never,
            _ => TypingPolicy::CtrlOrAlt,
        }
    }

    fn shared(self) -> Option<SharedAction> {
        match self {
            Self::OpenFileSource => Some(SharedAction::Open1),
            Self::OpenFileTarget => Some(SharedAction::Open2),
            Self::NextConflict => Some(SharedAction::NextDiff),
            Self::PrevConflict => Some(SharedAction::PrevDiff),
            Self::RefreshDiff => Some(SharedAction::Refresh),
            Self::Find => Some(SharedAction::Find),
            Self::OpenKeybindings => Some(SharedAction::OpenKeybindings),
            Self::SwapSides => Some(SharedAction::SwapSides),
            Self::ClearFilePaths => Some(SharedAction::ClearPaths),
            Self::OpenStyle => Some(SharedAction::OpenStyle),
            Self::ExportDiff => Some(SharedAction::Export),
            Self::Undo => Some(SharedAction::Undo),
            Self::Redo => Some(SharedAction::Redo),
            _ => None,
        }
    }
}

impl FileAction {
    pub fn applies_to_folders(self) -> bool {
        matches!(
            self,
            Self::OpenFileSource
                | Self::OpenFileTarget
                | Self::SwapSides
                | Self::ClearFilePaths
                | Self::Undo
                | Self::Redo
                | Self::OpenKeybindings
                | Self::OpenStyle
                | Self::OpenUniversalPath
                | Self::OpenFileViewers
                | Self::LinkHScroll
        )
    }
}

pub type QuickDiffSlot = (Option<Shortcut>, QuickDiffPaths);

#[derive(Debug, Clone, serde::Serialize)]
pub struct Keybindings {
    pub keymap: Keymap<FileAction>,
    pub user_quick_diffs: Vec<QuickDiffSlot>,
}

impl Default for Keybindings {
    fn default() -> Self {
        Self {
            keymap: Keymap::default(),
            user_quick_diffs: [Key::F1, Key::F2, Key::F3, Key::F4]
                .into_iter()
                .map(|key| {
                    (
                        Some(shortcut(key, Modifiers::NONE)),
                        QuickDiffPaths::default(),
                    )
                })
                .collect(),
        }
    }
}

impl<'de> serde::Deserialize<'de> for Keybindings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Saved {
            keymap: Keymap<FileAction>,
            user_quick_diffs: Vec<QuickDiffSlot>,
        }

        use serde::de::Error;
        let value = serde_json::Value::deserialize(deserializer)?;
        let mut keybindings = if value.get("keymap").is_some() {
            let mut saved: Saved = serde_json::from_value(value).map_err(D::Error::custom)?;
            // Empty was DiffShelfBase's default before Ctrl+B.
            let shelf_base = saved.keymap.shortcuts_mut(FileAction::DiffShelfBase);
            if shelf_base.is_empty() {
                *shelf_base = FileAction::DiffShelfBase.defaults().to_vec();
            }
            // The defaults before the mouse back and forward buttons.
            let old_defaults = [
                (FileAction::Undo, &[shortcut(Key::Z, CTRL)][..]),
                (
                    FileAction::Redo,
                    &[shortcut(Key::Y, CTRL), shortcut(Key::Z, CTRL_SHIFT)],
                ),
            ];
            for (action, old_default) in old_defaults {
                let shortcuts = saved.keymap.shortcuts_mut(action);
                if shortcuts.as_slice() == old_default {
                    *shortcuts = action.defaults().to_vec();
                }
            }
            Self {
                keymap: saved.keymap,
                user_quick_diffs: saved.user_quick_diffs,
            }
        } else {
            let missing = |field| value.get(field).is_none();
            let no_undo = missing("undo_revert");
            let no_redo = missing("redo_revert") && missing("redo_revert_alt");
            let legacy: LegacyKeybindings =
                serde_json::from_value(value).map_err(D::Error::custom)?;
            let mut keybindings = legacy.migrate();
            // A save from before undo existed gets today's defaults, not the ones of then.
            for (action, reset) in [(FileAction::Undo, no_undo), (FileAction::Redo, no_redo)] {
                if reset {
                    *keybindings.keymap.shortcuts_mut(action) = action.defaults().to_vec();
                }
            }
            keybindings
        };
        // Ctrl+R alone was Refresh's default before F5.
        let refresh = keybindings.keymap.shortcuts_mut(FileAction::RefreshDiff);
        if *refresh == [shortcut(Key::R, CTRL)] {
            *refresh = FileAction::RefreshDiff.defaults().to_vec();
        }
        // Ctrl+W was ClearFilePaths' default before Ctrl+Shift+W.
        let clear_paths = keybindings.keymap.shortcuts_mut(FileAction::ClearFilePaths);
        if *clear_paths == [shortcut(Key::W, CTRL)] {
            *clear_paths = FileAction::ClearFilePaths.defaults().to_vec();
        }
        Ok(keybindings)
    }
}

/// The named-field format saved before the keymap.
#[derive(serde::Deserialize)]
struct LegacyKeybindings {
    open_file_source: Option<Shortcut>,
    open_file_target: Option<Shortcut>,
    refresh_diff_rows_only: Option<Shortcut>,
    refresh_diff: Option<Shortcut>,
    open_options_keybindings: Option<Shortcut>,
    open_universal_path: Option<Shortcut>,
    find: Option<Shortcut>,
    goto: Option<Shortcut>,
    next_conflict: Option<Shortcut>,
    prev_conflict: Option<Shortcut>,
    next_find: Option<Shortcut>,
    prev_find: Option<Shortcut>,
    user_quick_diffs: Vec<QuickDiffSlot>,
    revision_graph: Option<Shortcut>,
    timelapse_view: Option<Shortcut>,
    #[serde(default = "legacy_default_undo_revert")]
    undo_revert: Option<Shortcut>,
    #[serde(default = "legacy_default_redo_revert")]
    redo_revert: Option<Shortcut>,
    #[serde(default = "legacy_default_redo_revert_alt")]
    redo_revert_alt: Option<Shortcut>,
    #[serde(default = "legacy_default_diff_local_file")]
    diff_local_file: Option<Shortcut>,
}

fn legacy_default_undo_revert() -> Option<Shortcut> {
    Some(shortcut(Key::Z, CTRL))
}

fn legacy_default_redo_revert() -> Option<Shortcut> {
    Some(shortcut(Key::Y, CTRL))
}

fn legacy_default_redo_revert_alt() -> Option<Shortcut> {
    Some(shortcut(Key::Z, CTRL_SHIFT))
}

fn legacy_default_diff_local_file() -> Option<Shortcut> {
    Some(shortcut(Key::L, CTRL))
}

impl LegacyKeybindings {
    fn migrate(self) -> Keybindings {
        let Self {
            open_file_source,
            open_file_target,
            refresh_diff_rows_only,
            refresh_diff,
            open_options_keybindings,
            open_universal_path,
            find,
            goto,
            next_conflict,
            prev_conflict,
            next_find,
            prev_find,
            user_quick_diffs,
            revision_graph,
            timelapse_view,
            undo_revert,
            redo_revert,
            redo_revert_alt,
            diff_local_file,
        } = self;

        let old_prev_conflict_default = shortcut(Key::Num1, CTRL_SHIFT);
        let prev_conflict = prev_conflict.map(|s| {
            if s == old_prev_conflict_default {
                shortcut(Key::Num1, CTRL)
            } else {
                s
            }
        });
        // The Alt arrows used to be hardcoded next to these bindings.
        let with_alt_arrow = |binding: Option<Shortcut>, arrow: Key| {
            let mut shortcuts: Vec<_> = binding.into_iter().collect();
            let alt_arrow = shortcut(arrow, Modifiers::ALT);
            if !shortcuts.contains(&alt_arrow) {
                shortcuts.push(alt_arrow);
            }
            shortcuts
        };
        let mut redo: Vec<_> = redo_revert.into_iter().chain(redo_revert_alt).collect();
        redo.dedup();

        let mut keymap = Keymap::default();
        for (action, shortcuts) in [
            (FileAction::OpenFileSource, Vec::from_iter(open_file_source)),
            (FileAction::OpenFileTarget, Vec::from_iter(open_file_target)),
            (FileAction::RefreshDiff, Vec::from_iter(refresh_diff)),
            (
                FileAction::RefreshDiffRowsOnly,
                Vec::from_iter(refresh_diff_rows_only),
            ),
            (
                FileAction::OpenKeybindings,
                Vec::from_iter(open_options_keybindings),
            ),
            (
                FileAction::OpenUniversalPath,
                Vec::from_iter(open_universal_path),
            ),
            (FileAction::Find, Vec::from_iter(find)),
            (FileAction::Goto, Vec::from_iter(goto)),
            (
                FileAction::NextConflict,
                with_alt_arrow(next_conflict, Key::ArrowDown),
            ),
            (
                FileAction::PrevConflict,
                with_alt_arrow(prev_conflict, Key::ArrowUp),
            ),
            (FileAction::NextFind, Vec::from_iter(next_find)),
            (FileAction::PrevFind, Vec::from_iter(prev_find)),
            (FileAction::RevisionGraph, Vec::from_iter(revision_graph)),
            (FileAction::TimelapseView, Vec::from_iter(timelapse_view)),
            (FileAction::Undo, Vec::from_iter(undo_revert)),
            (FileAction::Redo, redo),
            (FileAction::DiffLocalFile, Vec::from_iter(diff_local_file)),
        ] {
            *keymap.shortcuts_mut(action) = shortcuts;
        }
        Keybindings {
            keymap,
            user_quick_diffs,
        }
    }
}

pub fn ui_keybindings(
    ui: &mut egui::Ui,
    keybindings: &mut Keybindings,
    editor: &mut KeymapEditor<FileAction>,
    p4_profiles: &[P4Profile],
) {
    editor.ui(ui, &mut keybindings.keymap);

    section_heading(ui, "Quick Diffs");
    if ui.button("➕ Add Quick Diff").clicked() {
        keybindings
            .user_quick_diffs
            .push((None, QuickDiffPaths::default()));
    }
    let mut remove_quick_diff = None;
    for (i, (user_qd, quick_diff_path)) in keybindings.user_quick_diffs.iter_mut().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.strong(format!("Quick Diff {}", i + 1));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, "✖", "Remove this quick diff").clicked() {
                        remove_quick_diff = Some(i);
                    }
                });
            });
            egui::Grid::new(("quick_diff_grid", i))
                .num_columns(2)
                .spacing([16.0, 4.0])
                .show(ui, |ui| {
                    ui_quick_diff_rows(ui, i, user_qd, quick_diff_path, p4_profiles)
                });
        });
    }
    if let Some(i) = remove_quick_diff {
        keybindings.user_quick_diffs.remove(i);
    }
}

fn ui_quick_diff_rows(
    ui: &mut egui::Ui,
    index: usize,
    user_qd: &mut Option<Shortcut>,
    quick_diff_path: &mut QuickDiffPaths,
    p4_profiles: &[P4Profile],
) {
    let ui_shortcut_row = |ui: &mut egui::Ui, label: &str, shortcut: &mut Option<Shortcut>| {
        ui.label(label);

        let id = ui.next_auto_id();
        let is_listening = ui.memory(|mem| mem.has_focus(id));

        let button_text = if is_listening {
            "Press any key...".to_string()
        } else {
            shortcut
                .as_ref()
                .map_or_else(|| "None".to_string(), Shortcut::format)
        };

        if ui.add(egui::Button::new(button_text)).clicked() {
            ui.memory_mut(|mem| mem.request_focus(id));
        }

        if is_listening {
            let mut next_shortcut = None;
            let mut should_surrender = false;

            ui.input(|i| {
                if i.key_pressed(egui::Key::Escape) {
                    should_surrender = true;
                } else if i.pointer.secondary_clicked() {
                    next_shortcut = None;
                    should_surrender = true;
                } else {
                    for event in &i.events {
                        if let egui::Event::Key {
                            key,
                            pressed: true,
                            modifiers,
                            ..
                        } = event
                        {
                            next_shortcut = Some(Shortcut::Key {
                                key: *key,
                                modifiers: *modifiers,
                            });
                            should_surrender = true;
                            break;
                        }
                    }
                }
            });

            if should_surrender {
                log::info!(
                    "Setting shortcut for {}:\n{:?}\n -> \n{:?}",
                    label,
                    shortcut,
                    next_shortcut
                );
                *shortcut = next_shortcut;
                ui.memory_mut(|mem| mem.surrender_focus(id));
            }
        }
        ui.end_row();
    };

    let ui_quick_diff_path_row =
        |ui: &mut egui::Ui, label: &str, root: &mut String, path: &mut String| {
            ui.label(label);

            ui.horizontal(|ui| {
                let widget = egui::TextEdit::singleline(root).desired_width(150.0);
                ui.add(widget);
                ui.label("/");
                let widget = egui::TextEdit::singleline(path).desired_width(f32::INFINITY);
                ui.add(widget);
            });

            ui.end_row();
        };

    ui_shortcut_row(ui, "Shortcut", user_qd);
    ui_quick_diff_path_row(
        ui,
        "Right path",
        &mut quick_diff_path.target.0,
        &mut quick_diff_path.target.1,
    );

    let mut action_remove = false;
    let mut action_add = false;

    ui.label("Left path");
    match &mut quick_diff_path.source {
        Some((root, path)) => {
            ui.horizontal(|ui| {
                let widget = egui::TextEdit::singleline(root).desired_width(150.0);
                ui.add(widget);
                ui.label("/");
                let widget =
                    egui::TextEdit::singleline(path).desired_width(ui.available_width() - 24.0);
                ui.add(widget);
                if icon_button(ui, "✖", "Remove the left path").clicked() {
                    action_remove = true;
                }
            });
        }
        None => {
            if ui.button("➕ Add Left").clicked() {
                action_add = true;
            }
        }
    }
    ui.end_row();

    if action_remove {
        quick_diff_path.source = None;
    } else if action_add {
        quick_diff_path.source = Some((String::new(), String::new()));
    }

    ui.label("P4 profile");
    ui_p4_profile_combo(
        ui,
        ("quick_diff_p4_profile", index),
        p4_profiles,
        "Auto",
        &mut quick_diff_path.p4_profile,
    );
    ui.end_row();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn press(key: Key, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn file_action_names_are_unique() {
        let names: HashSet<_> = FileAction::all().iter().map(|a| a.name()).collect();
        assert_eq!(names.len(), FileAction::all().len());
    }

    #[test]
    fn every_shared_action_is_mapped_once_with_the_shared_defaults() {
        for &shared in SharedAction::ALL {
            let mapped: Vec<_> = FileAction::all()
                .iter()
                .filter(|a| a.shared() == Some(shared))
                .collect();
            assert_eq!(mapped.len(), 1, "{shared:?}");
            assert_eq!(mapped[0].defaults(), shared.defaults(), "{shared:?}");
        }
    }

    #[test]
    fn no_default_key_fires_in_both_keymaps_while_the_folder_viewer_shows() {
        use crate::folder::folder_keymap::FolderAction;

        let app_wide = || FileAction::all().iter().filter(|a| a.applies_to_folders());
        for &folder in FolderAction::all() {
            for file in app_wide() {
                for shortcut in folder.defaults() {
                    assert!(!file.defaults().contains(shortcut), "{folder:?} {file:?}");
                }
            }
            let Some(shared) = folder.shared() else {
                continue;
            };
            let counterparts: Vec<_> = FileAction::all()
                .iter()
                .filter(|a| a.shared() == Some(shared))
                .collect();
            assert_eq!(counterparts.len(), 1, "{folder:?}");
            assert!(!counterparts[0].applies_to_folders(), "{folder:?}");
        }
    }

    #[test]
    fn file_action_defaults_are_clash_free() {
        assert_eq!(Keymap::<FileAction>::default().clashes(), []);
    }

    #[test]
    fn f5_refreshes_by_default() {
        assert_eq!(
            Keymap::<FileAction>::default().dispatch(&[press(Key::F5, Modifiers::NONE)], false),
            [FileAction::RefreshDiff]
        );
    }

    #[test]
    fn every_file_action_but_collapse_all_expanded_has_a_default() {
        for &action in FileAction::all() {
            let unbound = action == FileAction::CollapseAllExpanded;
            assert_eq!(action.defaults().is_empty(), unbound, "{action:?}");
        }
    }

    #[test]
    fn undo_and_redo_never_fire_while_typing() {
        let keymap = Keymap::<FileAction>::default();
        let events = [
            press(Key::Z, CTRL),
            press(Key::Y, CTRL),
            press(Key::Z, CTRL_SHIFT),
        ];
        assert_eq!(keymap.dispatch(&events, true), []);
        assert_eq!(
            keymap.dispatch(&events, false),
            [FileAction::Undo, FileAction::Redo, FileAction::Redo]
        );
    }

    #[test]
    fn conflict_and_find_steps_dispatch_from_the_default_keys() {
        let keymap = Keymap::<FileAction>::default();
        let events = [
            press(Key::Num2, CTRL),
            press(Key::ArrowDown, Modifiers::ALT),
            press(Key::Num1, CTRL),
            press(Key::ArrowUp, Modifiers::ALT),
            press(Key::Enter, Modifiers::NONE),
            press(Key::Enter, Modifiers::SHIFT),
        ];
        assert_eq!(
            keymap.dispatch(&events, false),
            [
                FileAction::NextConflict,
                FileAction::NextConflict,
                FileAction::PrevConflict,
                FileAction::PrevConflict,
                FileAction::NextFind,
                FileAction::PrevFind,
            ]
        );
    }

    #[test]
    fn ctrl_s_saves_the_merge_and_ctrl_shift_s_still_swaps() {
        let keymap = Keymap::<FileAction>::default();
        assert_eq!(
            keymap.dispatch(&[press(Key::S, CTRL)], false),
            [FileAction::SaveMerge]
        );
        assert_eq!(
            keymap.dispatch(&[press(Key::S, CTRL)], true),
            [FileAction::SaveMerge]
        );
        assert_eq!(
            keymap.dispatch(&[press(Key::S, CTRL_SHIFT)], false),
            [FileAction::SwapSides]
        );
    }

    #[test]
    fn frame_steps_dispatch_from_the_arrow_keys_but_not_while_typing() {
        let keymap = Keymap::<FileAction>::default();
        let events = [
            press(Key::ArrowRight, Modifiers::NONE),
            press(Key::ArrowLeft, Modifiers::NONE),
        ];
        assert_eq!(
            keymap.dispatch(&events, false),
            [FileAction::NextFrame, FileAction::PrevFrame]
        );
        assert_eq!(keymap.dispatch(&events, true), []);
    }

    #[test]
    fn swap_and_toolbar_toggles_dispatch_from_the_default_keys() {
        let keymap = Keymap::<FileAction>::default();
        let expected = [
            (press(Key::S, CTRL_SHIFT), FileAction::SwapSides),
            (press(Key::W, Modifiers::ALT), FileAction::IgnoreWhitespace),
            (press(Key::C, Modifiers::ALT), FileAction::IgnoreComments),
            (press(Key::X, Modifiers::ALT), FileAction::IgnoreRegex),
            (press(Key::E, Modifiers::ALT), FileAction::IgnoreLineEndings),
            (press(Key::M, Modifiers::ALT), FileAction::IgnoreFileMarkers),
            (press(Key::H, Modifiers::ALT), FileAction::HighlightRows),
            (press(Key::G, Modifiers::ALT), FileAction::GhostRows),
            (press(Key::L, Modifiers::ALT), FileAction::LinkHScroll),
            (press(Key::Z, Modifiers::ALT), FileAction::WordWrap),
            (press(Key::D, Modifiers::ALT), FileAction::DiffOnly),
            (
                press(Key::OpenBracket, Modifiers::ALT),
                FileAction::FewerContextRows,
            ),
            (
                press(Key::CloseBracket, Modifiers::ALT),
                FileAction::MoreContextRows,
            ),
            (press(Key::A, Modifiers::ALT), FileAction::ToggleAllOptions),
            (press(Key::O, Modifiers::ALT), FileAction::SwitchHeaderSource),
        ];
        for (event, action) in expected {
            assert_eq!(
                keymap.dispatch(std::slice::from_ref(&event), false),
                [action]
            );
            assert_eq!(keymap.dispatch(&[event], true), [action], "while typing");
        }
    }

    #[test]
    fn clear_file_paths_takes_ctrl_shift_w_and_leaves_ctrl_w_unbound() {
        let keymap = Keymap::<FileAction>::default();
        assert_eq!(
            keymap.dispatch(&[press(Key::W, CTRL_SHIFT)], false),
            [FileAction::ClearFilePaths]
        );
        assert_eq!(keymap.dispatch(&[press(Key::W, CTRL)], false), []);
    }

    mod migration {
        use super::*;
        use serde_json::{Value, json};

        const LEGACY_FIELDS: [&str; 18] = [
            "open_file_source",
            "open_file_target",
            "refresh_diff_rows_only",
            "refresh_diff",
            "open_options_keybindings",
            "open_universal_path",
            "find",
            "goto",
            "next_conflict",
            "prev_conflict",
            "next_find",
            "prev_find",
            "revision_graph",
            "timelapse_view",
            "undo_revert",
            "redo_revert",
            "redo_revert_alt",
            "diff_local_file",
        ];

        fn f_key(i: usize) -> Shortcut {
            let key = Key::from_name(&format!("F{}", i + 1)).unwrap();
            shortcut(key, Modifiers::SHIFT)
        }

        fn alt(key: Key) -> Shortcut {
            shortcut(key, Modifiers::ALT)
        }

        fn legacy_save(fields: &[(&str, Option<Shortcut>)]) -> Value {
            let mut save = json!({
                "user_quick_diffs": Keybindings::default().user_quick_diffs,
            });
            for (field, binding) in fields {
                save[*field] = serde_json::to_value(binding).unwrap();
            }
            save
        }

        fn load(save: Value) -> Keymap<FileAction> {
            serde_json::from_value::<Keybindings>(save).unwrap().keymap
        }

        #[test]
        fn an_old_save_converts_field_by_field() {
            let fields: Vec<_> = LEGACY_FIELDS
                .iter()
                .enumerate()
                .map(|(i, field)| (*field, Some(f_key(i))))
                .collect();
            let mut save = legacy_save(&fields);
            save["goto"] = Value::Null;
            let keymap = load(save);

            let expected = [
                (FileAction::OpenFileSource, vec![f_key(0)]),
                (FileAction::OpenFileTarget, vec![f_key(1)]),
                (FileAction::RefreshDiffRowsOnly, vec![f_key(2)]),
                (FileAction::RefreshDiff, vec![f_key(3)]),
                (FileAction::OpenKeybindings, vec![f_key(4)]),
                (FileAction::OpenUniversalPath, vec![f_key(5)]),
                (FileAction::Find, vec![f_key(6)]),
                (FileAction::Goto, vec![]),
                (
                    FileAction::NextConflict,
                    vec![f_key(8), alt(Key::ArrowDown)],
                ),
                (FileAction::PrevConflict, vec![f_key(9), alt(Key::ArrowUp)]),
                (FileAction::NextFind, vec![f_key(10)]),
                (FileAction::PrevFind, vec![f_key(11)]),
                (FileAction::RevisionGraph, vec![f_key(12)]),
                (FileAction::TimelapseView, vec![f_key(13)]),
                (FileAction::Undo, vec![f_key(14)]),
                (FileAction::Redo, vec![f_key(15), f_key(16)]),
                (FileAction::DiffLocalFile, vec![f_key(17)]),
            ];
            let new_actions = [
                FileAction::DiffShelfBase,
                FileAction::SwitchHeaderSource,
                FileAction::SwapSides,
                FileAction::IgnoreWhitespace,
                FileAction::IgnoreComments,
                FileAction::IgnoreRegex,
                FileAction::IgnoreLineEndings,
                FileAction::IgnoreFileMarkers,
                FileAction::HighlightRows,
                FileAction::GhostRows,
                FileAction::LinkHScroll,
                FileAction::WordWrap,
                FileAction::DiffOnly,
                FileAction::FewerContextRows,
                FileAction::MoreContextRows,
                FileAction::CollapseAllExpanded,
                FileAction::ToggleAllOptions,
                FileAction::SaveMerge,
                FileAction::NextFrame,
                FileAction::PrevFrame,
                FileAction::OpenMerge,
                FileAction::ClearFilePaths,
                FileAction::OpenFileViewers,
                FileAction::OpenStyle,
                FileAction::ExportDiff,
            ];
            let expected: Vec<_> = expected
                .into_iter()
                .chain(new_actions.map(|a| (a, a.defaults().to_vec())))
                .collect();
            assert_eq!(expected.len(), FileAction::all().len());
            for (action, shortcuts) in expected {
                assert_eq!(keymap.shortcuts(action), shortcuts, "{action:?}");
            }
        }

        #[test]
        fn old_redo_fields_merge_into_redo() {
            let redo = shortcut(Key::Y, CTRL);
            let redo_alt = shortcut(Key::Z, CTRL_SHIFT);
            let both = legacy_save(&[
                ("redo_revert", Some(redo)),
                ("redo_revert_alt", Some(redo_alt)),
            ]);
            assert_eq!(load(both).shortcuts(FileAction::Redo), [redo, redo_alt]);

            let alt_only =
                legacy_save(&[("redo_revert", None), ("redo_revert_alt", Some(redo_alt))]);
            assert_eq!(load(alt_only).shortcuts(FileAction::Redo), [redo_alt]);

            let same = legacy_save(&[("redo_revert", Some(redo)), ("redo_revert_alt", Some(redo))]);
            assert_eq!(load(same).shortcuts(FileAction::Redo), [redo]);
        }

        #[test]
        fn old_default_previous_conflict_becomes_ctrl_1() {
            let old_default = Shortcut::Key {
                key: Key::Num1,
                modifiers: Modifiers {
                    ctrl: DEFAULT_CONTROL_ENABLE,
                    command: true,
                    shift: true,
                    ..Default::default()
                },
            };
            let keymap = load(legacy_save(&[("prev_conflict", Some(old_default))]));
            assert_eq!(
                keymap.shortcuts(FileAction::PrevConflict),
                [shortcut(Key::Num1, CTRL), alt(Key::ArrowUp)]
            );
        }

        #[test]
        fn a_customized_previous_conflict_is_kept() {
            let custom = shortcut(Key::Num1, Modifiers::ALT);
            let keymap = load(legacy_save(&[("prev_conflict", Some(custom))]));
            assert_eq!(
                keymap.shortcuts(FileAction::PrevConflict),
                [custom, alt(Key::ArrowUp)]
            );
        }

        #[test]
        fn alt_arrows_are_added_to_the_conflict_actions_once() {
            let keymap = load(legacy_save(&[
                ("next_conflict", Some(alt(Key::ArrowDown))),
                ("prev_conflict", None),
            ]));
            assert_eq!(
                keymap.shortcuts(FileAction::NextConflict),
                [alt(Key::ArrowDown)]
            );
            assert_eq!(
                keymap.shortcuts(FileAction::PrevConflict),
                [alt(Key::ArrowUp)]
            );
        }

        #[test]
        fn a_saved_empty_shelf_base_binding_gets_the_new_default() {
            let mut saved = Keybindings::default();
            saved
                .keymap
                .shortcuts_mut(FileAction::DiffShelfBase)
                .clear();
            let keymap = load(serde_json::to_value(&saved).unwrap());
            assert_eq!(
                keymap.shortcuts(FileAction::DiffShelfBase),
                FileAction::DiffShelfBase.defaults()
            );
        }

        #[test]
        fn saved_undo_and_redo_on_their_old_defaults_get_the_mouse_buttons() {
            let mut saved = Keybindings::default();
            *saved.keymap.shortcuts_mut(FileAction::Undo) = vec![shortcut(Key::Z, CTRL)];
            *saved.keymap.shortcuts_mut(FileAction::Redo) =
                vec![shortcut(Key::Y, CTRL), shortcut(Key::Z, CTRL_SHIFT)];
            let keymap = load(serde_json::to_value(&saved).unwrap());
            for action in [FileAction::Undo, FileAction::Redo] {
                assert_eq!(keymap.shortcuts(action), action.defaults(), "{action:?}");
            }

            *saved.keymap.shortcuts_mut(FileAction::Redo) = vec![shortcut(Key::Y, CTRL)];
            let keymap = load(serde_json::to_value(&saved).unwrap());
            assert_eq!(keymap.shortcuts(FileAction::Redo), [shortcut(Key::Y, CTRL)]);
        }

        #[test]
        fn a_refresh_saved_as_ctrl_r_alone_gets_f5_too_in_either_save_format() {
            let ctrl_r = shortcut(Key::R, CTRL);
            let mut saved = Keybindings::default();
            *saved.keymap.shortcuts_mut(FileAction::RefreshDiff) = vec![ctrl_r];
            let legacy = legacy_save(&[("refresh_diff", Some(ctrl_r))]);
            for save in [serde_json::to_value(&saved).unwrap(), legacy] {
                assert_eq!(
                    load(save).shortcuts(FileAction::RefreshDiff),
                    [ctrl_r, shortcut(Key::F5, Modifiers::NONE)]
                );
            }

            let custom = vec![ctrl_r, shortcut(Key::F6, Modifiers::NONE)];
            *saved.keymap.shortcuts_mut(FileAction::RefreshDiff) = custom.clone();
            let keymap = load(serde_json::to_value(&saved).unwrap());
            assert_eq!(keymap.shortcuts(FileAction::RefreshDiff), custom);
        }

        #[test]
        fn clear_file_paths_saved_on_its_old_ctrl_w_default_moves_to_ctrl_shift_w() {
            let ctrl_shift_w = [shortcut(Key::W, CTRL_SHIFT)];
            let mut saved = Keybindings::default();
            *saved.keymap.shortcuts_mut(FileAction::ClearFilePaths) = vec![shortcut(Key::W, CTRL)];
            let keymap = load(serde_json::to_value(&saved).unwrap());
            assert_eq!(keymap.shortcuts(FileAction::ClearFilePaths), ctrl_shift_w);

            let legacy = load(legacy_save(&[]));
            assert_eq!(legacy.shortcuts(FileAction::ClearFilePaths), ctrl_shift_w);

            let custom = vec![shortcut(Key::K, Modifiers::ALT)];
            *saved.keymap.shortcuts_mut(FileAction::ClearFilePaths) = custom.clone();
            let keymap = load(serde_json::to_value(&saved).unwrap());
            assert_eq!(keymap.shortcuts(FileAction::ClearFilePaths), custom);
        }

        #[test]
        fn a_save_from_before_collapse_all_expanded_loads_it_unbound_and_keeps_a_bound_key() {
            let mut save = serde_json::to_value(Keybindings::default()).unwrap();
            let keymap = save["keymap"].as_object_mut().unwrap();
            assert!(keymap.remove("collapse_all_expanded").is_some());
            let mut saved = Keybindings {
                keymap: load(save),
                user_quick_diffs: Vec::new(),
            };
            assert_eq!(saved.keymap.shortcuts(FileAction::CollapseAllExpanded), []);

            let bound = shortcut(Key::K, CTRL_ALT);
            *saved.keymap.shortcuts_mut(FileAction::CollapseAllExpanded) = vec![bound];
            let keymap = load(serde_json::to_value(&saved).unwrap());
            assert_eq!(
                keymap.dispatch(&[press(Key::K, CTRL_ALT)], false),
                [FileAction::CollapseAllExpanded]
            );
        }

        #[test]
        fn an_old_save_keeps_its_quick_diffs() {
            let mut slots = Keybindings::default().user_quick_diffs;
            slots[2].0 = None;
            slots[2].1.p4_profile = Some(7);
            let mut save = legacy_save(&[]);
            save["user_quick_diffs"] = serde_json::to_value(&slots).unwrap();
            let restored: Keybindings = serde_json::from_value(save).unwrap();
            assert_eq!(restored.user_quick_diffs, slots);
        }
    }
}
