use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use zcommon::find::FindQuery;
use zcommon::presets::UserPresets;
use zcommon_ui::h_scroll::WheelModifier;
use zdiff::{
    diff_builder::DiffBuilderOptions, myers::MyersDiffAlgorithm, universal_path::UniversalPath,
};

use super::{
    counterpart::HeaderSourceCheck, folder_mode::folder_key, launch::absolute_side, nav::NavHistory,
};
use crate::{
    browser::BrowserColumns,
    diff_ctx::DiffProcessor,
    file::FileProcessor,
    keybindings::Keybindings,
    p4::P4Profiles,
    pdb_dump::PdbDumpOptions,
    revert::RevertHistory,
    toggle_all::ToggleAll,
    ui_egui::{diff_pane::TextMetric, syntax::DetectedLanguage, text_mode::TextMode},
    viewer::{
        FfmpegSetting, SharedKinds, ViewerKind, ViewerOverride, Viewers,
        audio::{AudioDiffProcessor, AudioSettings},
        audio_meta::AudioMetaProcessor,
        hex::HexDiffProcessor,
        hex_strings::{HexMode, HexSettings, HexStrings},
        image::{ImageDiffProcessor, ImageSettings},
        video_frames::VideoFrameProcessor,
        video_meta::VideoMetaProcessor,
    },
};

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct AppStateCtx {
    pub file_1: FileProcessor,
    pub file_2: FileProcessor,

    #[serde(skip, default)]
    pub diff_processor: DiffProcessor,
    #[serde(skip, default)]
    pub hex_processor: HexDiffProcessor,
    #[serde(default)]
    pub hex_settings: HexSettings,
    #[serde(skip, default)]
    pub hex_strings: HexStrings,
    #[serde(skip, default)]
    pub strings_active: bool,
    #[serde(skip, default)]
    pub image_processor: ImageDiffProcessor,
    #[serde(default)]
    pub image_settings: ImageSettings,
    #[serde(skip, default)]
    pub audio_processor: AudioDiffProcessor,
    #[serde(default)]
    pub audio_settings: AudioSettings,
    #[serde(skip, default)]
    pub audio_meta: AudioMetaProcessor,
    #[serde(skip, default)]
    pub video_frames: VideoFrameProcessor,
    #[serde(skip, default)]
    pub video_meta: VideoMetaProcessor,
    /// Resolved each frame from the loaded files; `None` while neither side is loaded.
    #[serde(skip, default)]
    pub viewers: Option<Viewers>,
    /// Not persisted: a reopened pair starts in the viewer its kinds pick.
    #[serde(skip, default)]
    pub viewer_override: ViewerOverride,
    /// The last logged reason the pair isn't in the viewer it asked for.
    #[serde(skip, default)]
    pub viewer_fallback: Option<String>,
    #[serde(skip, default)]
    pub header_source_check: HeaderSourceCheck,
    // Pre-shared-table viewer map, kept in the save until migrated into the kind file.
    #[serde(
        default,
        rename = "extension_map",
        skip_serializing_if = "Option::is_none"
    )]
    pub legacy_extension_map: Option<BTreeMap<String, ViewerKind>>,
    #[serde(skip, default)]
    pub kinds: SharedKinds,
    #[serde(default)]
    pub ffmpeg: FfmpegSetting,
    #[serde(default)]
    pub pdb_options: PdbDumpOptions,
    /// Undo and redo of reverts; in memory only.
    #[serde(skip, default)]
    pub revert_history: RevertHistory,
    #[serde(skip, default)]
    pub nav_history: NavHistory,
    #[serde(skip, default)]
    pub browser_folders: [Option<String>; 2],
    #[serde(skip, default)]
    pub known_folders: HashSet<String>,
    #[serde(skip, default)]
    pub toggle_all: ToggleAll,

    pub diff_options: DiffBuilderOptions,

    pub myers_diff_algorithm: MyersDiffAlgorithm,
    // A new key, so saves pinned to the old "rs" default load as Auto.
    #[serde(default)]
    pub code_language_override: Option<String>,
    #[serde(skip, default)]
    pub syntax_filter: String,
    #[serde(default = "default_search_syntax_variants")]
    pub search_syntax_variants: bool,
    #[serde(skip, default)]
    pub detected_languages: [DetectedLanguage; 2],

    // ### Keybindings
    pub keybindings: Keybindings,

    #[serde(default)]
    pub p4_profiles: P4Profiles,
    #[serde(default)]
    pub regex_ignore_presets: UserPresets,

    // ### UI TEMP
    pub scroll_left: f32,
    pub scroll_right: f32,
    // Saves from before the setting load linked, like a fresh state.
    #[serde(default = "default_h_scroll_linked")]
    pub h_scroll_linked: bool,
    #[serde(default)]
    pub h_scroll_modifier: WheelModifier,
    #[serde(default = "default_center_jumps")]
    pub center_jumps: bool,
    #[serde(default)]
    pub word_wrap: bool,
    #[serde(default)]
    pub browser_columns: BrowserColumns,
    #[serde(default)]
    pub scope_breadcrumb: bool,
    #[serde(default)]
    pub scope_block_headers: bool,
    #[serde(default = "default_revert_buttons")]
    pub revert_buttons: bool,
    #[serde(default = "default_confirm_file_changes")]
    pub confirm_file_changes: bool,
    #[serde(default)]
    pub text_mode: TextMode,
    #[serde(default)]
    pub text_likeness: TextMetric,
    #[serde(default)]
    pub sides_swapped: bool,

    #[serde(skip)]
    pub goto_open: bool,
    #[serde(skip)]
    pub goto_input: String,
    #[serde(skip)]
    pub find_open: bool,
    #[serde(skip)]
    pub find_query: FindQuery,
    #[serde(default)]
    pub find_both_panes: bool,
    #[serde(skip)]
    pub find_error: Option<String>,

    #[serde(default = "default_remember_last_paths")]
    pub remember_last_paths: bool,
    #[serde(default)]
    pub last_paths: [String; 2],
    #[serde(default)]
    pub last_folders: [bool; 2],
    #[serde(default)]
    pub pick_dir: Option<String>,
}

fn default_remember_last_paths() -> bool {
    true
}

fn default_h_scroll_linked() -> bool {
    true
}

fn default_center_jumps() -> bool {
    true
}

fn default_revert_buttons() -> bool {
    true
}

fn default_confirm_file_changes() -> bool {
    true
}

fn default_search_syntax_variants() -> bool {
    true
}

impl Default for AppStateCtx {
    fn default() -> Self {
        Self {
            file_1: Default::default(),
            file_2: Default::default(),
            diff_options: Default::default(),
            diff_processor: Default::default(),
            hex_processor: Default::default(),
            hex_settings: Default::default(),
            hex_strings: Default::default(),
            strings_active: false,
            image_processor: Default::default(),
            image_settings: Default::default(),
            audio_processor: Default::default(),
            audio_settings: Default::default(),
            audio_meta: Default::default(),
            video_frames: Default::default(),
            video_meta: Default::default(),
            viewers: None,
            viewer_override: Default::default(),
            viewer_fallback: None,
            header_source_check: Default::default(),
            legacy_extension_map: None,
            kinds: Default::default(),
            ffmpeg: Default::default(),
            pdb_options: Default::default(),
            revert_history: Default::default(),
            nav_history: Default::default(),
            browser_folders: [None, None],
            known_folders: HashSet::new(),
            toggle_all: Default::default(),
            scroll_left: Default::default(),
            scroll_right: Default::default(),
            h_scroll_linked: default_h_scroll_linked(),
            h_scroll_modifier: WheelModifier::Shift,
            center_jumps: default_center_jumps(),
            word_wrap: false,
            browser_columns: Default::default(),
            scope_breadcrumb: false,
            scope_block_headers: false,
            revert_buttons: default_revert_buttons(),
            confirm_file_changes: default_confirm_file_changes(),
            text_mode: Default::default(),
            text_likeness: Default::default(),
            sides_swapped: false,
            goto_open: Default::default(),
            find_open: Default::default(),
            goto_input: Default::default(),
            find_query: Default::default(),
            find_both_panes: false,
            find_error: None,
            keybindings: Default::default(),
            p4_profiles: Default::default(),
            regex_ignore_presets: Default::default(),
            myers_diff_algorithm: Default::default(),
            code_language_override: None,
            syntax_filter: String::new(),
            search_syntax_variants: default_search_syntax_variants(),
            detected_languages: Default::default(),
            remember_last_paths: default_remember_last_paths(),
            last_paths: Default::default(),
            last_folders: [false; 2],
            pick_dir: None,
        }
    }
}

impl AppStateCtx {
    /// The hex pair is shown as the text diff of its extracted strings.
    pub(super) fn strings_view(&self) -> bool {
        self.viewers == Some(Viewers::Pair(ViewerKind::Hex))
            && self.hex_settings.mode == HexMode::Strings
    }

    pub(super) fn shows_text_diff(&self) -> bool {
        self.strings_view()
            || self
                .viewers
                .is_none_or(|v| v == Viewers::Pair(ViewerKind::Text))
    }

    pub(super) fn remember_paths(&mut self, temp_root: &Path) {
        let sides = [self.file_1.get_full_path(), self.file_2.get_full_path()]
            .map(absolute_side)
            .map(|path| (self.remember_last_paths && !path.is_temp(temp_root)).then_some(path));
        if self.remember_last_paths && sides.iter().flatten().all(UniversalPath::is_empty) {
            return;
        }
        self.last_paths = sides
            .each_ref()
            .map(|side| side.as_ref().map(ToString::to_string).unwrap_or_default());
        self.last_folders = sides.map(|side| {
            side.is_some_and(|path| self.known_folders.contains(&folder_key(&path)))
        });
    }

    pub(super) fn restore_last_paths(&mut self) {
        if !self.remember_last_paths {
            return;
        }
        let files = [&mut self.file_1, &mut self.file_2];
        for ((file, saved), folder) in files.into_iter().zip(&self.last_paths).zip(self.last_folders)
        {
            if saved.is_empty() {
                continue;
            }
            let path = UniversalPath::new(saved);
            if let UniversalPath::Local(local) = &path
                && !local.exists()
            {
                continue;
            }
            if folder {
                self.known_folders.insert(folder_key(&path));
            }
            file.restore_path(path, None);
        }
    }

    pub(super) fn remember_pick_dir(&mut self) {
        for file in [&mut self.file_1, &mut self.file_2] {
            if let Some(dir) = file.take_picked().as_ref().and_then(folder_holding) {
                self.pick_dir = Some(dir);
            }
        }
    }
}

fn folder_holding(picked: &UniversalPath) -> Option<String> {
    let UniversalPath::Local(path) = picked else {
        return None;
    };
    path.parent()?.to_str().map(str::to_owned)
}

#[derive(Debug, Serialize, Deserialize)]
// #[serde(bound(serialize = "", deserialize = "T: RawToken"))]
pub(super) enum AppState {
    Startup(AppStateCtx),
    Idle(AppStateCtx),
    Exit(AppStateCtx),
}

impl AppState {
    pub(super) fn variant_name(&self) -> &'static str {
        match self {
            Self::Startup(_) => "Startup",
            Self::Idle(_) => "Idle",
            Self::Exit(_) => "Exit",
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        AppState::Startup(AppStateCtx::default())
    }
}

impl AppState {
    pub(super) fn into_ctx(self) -> AppStateCtx {
        match self {
            AppState::Startup(ctx) | AppState::Idle(ctx) | AppState::Exit(ctx) => ctx,
        }
    }
    pub(super) fn ctx_mut(&mut self) -> &mut AppStateCtx {
        match self {
            AppState::Startup(ctx) | AppState::Idle(ctx) | AppState::Exit(ctx) => ctx,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::ZApp;
    use super::*;
    use crate::viewer::audio::AudioMode;
    use crate::viewer::image::ImageSampling;
    use crate::{
        keybindings::FileAction,
        ui_egui::merge_pane::{MergeRequest, MergeView},
    };
    use zcommon_ui::keymap::Action;
    use zdiff::ignore::IgnorePatterns;
    use zdiff::{myers::DiffPhases, universal_path::UniversalPath};

    #[test]
    fn swapped_sides_survive_a_restart() {
        let state = AppStateCtx {
            sides_swapped: true,
            ..Default::default()
        };

        let json = serde_json::to_string(&state).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();

        assert!(restored.sides_swapped);
    }

    #[test]
    fn the_syntax_variant_search_survives_a_restart_and_an_old_save_searches_them() {
        assert!(AppStateCtx::default().search_syntax_variants);
        let state = AppStateCtx {
            search_syntax_variants: false,
            ..Default::default()
        };
        let mut json = serde_json::to_value(&state).unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert!(!restored.search_syntax_variants);

        json.as_object_mut()
            .unwrap()
            .remove("search_syntax_variants")
            .unwrap();
        let old: AppStateCtx = serde_json::from_value(json).unwrap();
        assert!(old.search_syntax_variants);
    }

    #[test]
    fn a_save_with_an_old_custom_language_still_highlights_it() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        let object = json.as_object_mut().unwrap();
        object.insert("code_language_override".into(), "go".into());
        object.insert("code_language_custom".into(), "go".into());

        let restored: AppStateCtx = serde_json::from_value(json).unwrap();

        let language = restored.code_language_override.as_deref().unwrap();
        assert_eq!(crate::ui_egui::syntax::language_name(language), Some("Go"));
        let resaved = serde_json::to_value(&restored).unwrap();
        assert!(resaved.get("code_language_custom").is_none());
    }

    #[test]
    fn pdb_options_survive_a_restart_and_an_old_save_loads_the_defaults() {
        let state = AppStateCtx {
            pdb_options: PdbDumpOptions {
                public_only: true,
                ignore_addresses: true,
                ignore_identity: false,
            },
            ..Default::default()
        };
        let mut json = serde_json::to_value(&state).unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.pdb_options, state.pdb_options);

        json["pdb_options"].as_object_mut().unwrap().remove("ignore_identity");
        let partial: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert!(partial.pdb_options.public_only && partial.pdb_options.ignore_identity);

        json.as_object_mut().unwrap().remove("pdb_options");
        let old: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(old.pdb_options, PdbDumpOptions::default());
    }

    #[test]
    fn a_state_saved_before_the_swap_existed_loads_unswapped() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut().unwrap().remove("sides_swapped");

        let restored: AppStateCtx = serde_json::from_value(json).unwrap();

        assert!(!restored.sides_swapped);
    }

    #[test]
    fn an_old_viewer_map_is_read_and_saved_again_until_migrated() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut().unwrap().insert(
            "extension_map".into(),
            serde_json::json!({ ".ZBIN": "Hex", "png": "Image" }),
        );
        let mut restored: AppStateCtx = serde_json::from_value(json).unwrap();
        let old = BTreeMap::from([
            (".ZBIN".to_string(), ViewerKind::Hex),
            ("png".to_string(), ViewerKind::Image),
        ]);
        assert_eq!(restored.legacy_extension_map, Some(old.clone()));

        let resaved: AppStateCtx =
            serde_json::from_str(&serde_json::to_string(&restored).unwrap()).unwrap();
        assert_eq!(resaved.legacy_extension_map, Some(old));

        restored.legacy_extension_map = None;
        let json = serde_json::to_value(&restored).unwrap();
        assert!(json.get("extension_map").is_none());
    }

    #[test]
    fn a_save_without_a_viewer_map_has_nothing_to_migrate() {
        let mut ctx = AppStateCtx::default();
        ctx.viewer_override.kind = Some(ViewerKind::Text);
        let json = serde_json::to_value(&ctx).unwrap();
        assert!(json.get("extension_map").is_none());
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.legacy_extension_map, None);
        assert_eq!(restored.viewer_override.kind, None);
    }

    #[test]
    fn the_ffmpeg_path_is_saved_and_older_saves_have_none() {
        let mut ctx = AppStateCtx::default();
        ctx.ffmpeg.path = r"C:\tools\ffmpeg\bin".to_string();
        let mut json = serde_json::to_value(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.ffmpeg.path, r"C:\tools\ffmpeg\bin");

        json.as_object_mut().unwrap().remove("ffmpeg");
        let older: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(older.ffmpeg.path, "");
    }

    #[test]
    fn the_image_sampling_is_saved_and_older_saves_have_nearest() {
        let mut ctx = AppStateCtx::default();
        ctx.image_settings.sampling = ImageSampling::Linear;
        let mut json = serde_json::to_value(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.image_settings.sampling, ImageSampling::Linear);

        json.as_object_mut().unwrap().remove("image_settings");
        let older: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(older.image_settings.sampling, ImageSampling::Nearest);
    }

    #[test]
    fn the_audio_view_mode_is_saved_and_older_saves_have_lanes() {
        let mut ctx = AppStateCtx::default();
        ctx.audio_settings.mode = AudioMode::Overlay;
        let mut json = serde_json::to_value(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.audio_settings.mode, AudioMode::Overlay);

        json.as_object_mut().unwrap().remove("audio_settings");
        let older: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(older.audio_settings.mode, AudioMode::Lanes);
    }

    #[test]
    fn pins_are_never_saved() {
        let mut ctx = AppStateCtx::default();
        ctx.diff_processor.set_pins(vec![zdiff::myers::Pin {
            source: 1,
            target: 2,
        }]);

        let json = serde_json::to_string(&ctx).unwrap();
        assert!(!json.contains("pin"), "{json}");
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert!(restored.diff_processor.pins().is_empty());
    }

    #[test]
    fn a_pivot_saved_by_an_older_version_is_discarded() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json["diff_options"].as_object_mut().unwrap().insert(
            "pivot_lines".into(),
            serde_json::json!({"left": 2, "right": 3}),
        );
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.diff_options, DiffBuilderOptions::default());
        assert!(restored.diff_processor.pins().is_empty());
        let saved_again = serde_json::to_string(&restored).unwrap();
        assert!(!saved_again.contains("pivot"), "{saved_again}");
    }

    #[test]
    fn horizontal_scroll_link_defaults_on_and_survives_a_restart() {
        assert!(AppStateCtx::default().h_scroll_linked);

        let ctx = AppStateCtx {
            h_scroll_linked: false,
            ..Default::default()
        };
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert!(!restored.h_scroll_linked);
    }

    #[test]
    fn horizontal_scroll_wheel_modifier_defaults_to_shift_and_survives_a_restart() {
        assert_eq!(
            AppStateCtx::default().h_scroll_modifier,
            WheelModifier::Shift
        );

        let ctx = AppStateCtx {
            h_scroll_modifier: WheelModifier::Ctrl,
            ..Default::default()
        };
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.h_scroll_modifier, WheelModifier::Ctrl);
    }

    #[test]
    fn a_save_without_the_horizontal_scroll_wheel_modifier_loads_shift() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("h_scroll_modifier")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.h_scroll_modifier, WheelModifier::Shift);
    }

    #[test]
    fn regex_ignore_presets_survive_a_restart() {
        use crate::ui_egui::diff_pane::REGEX_IGNORE_PRESETS;
        let mut ctx = AppStateCtx::default();
        ctx.regex_ignore_presets
            .save(REGEX_IGNORE_PRESETS, "Mine", r"\d+\nfoo")
            .unwrap();

        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.regex_ignore_presets, ctx.regex_ignore_presets);
        let user: Vec<_> = restored
            .regex_ignore_presets
            .list(REGEX_IGNORE_PRESETS)
            .filter(|e| !e.builtin)
            .map(|e| (e.name, e.text))
            .collect();
        assert_eq!(user, [("Mine", r"\d+\nfoo")]);
    }

    #[test]
    fn a_save_without_regex_ignore_presets_loads_none() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("regex_ignore_presets")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.regex_ignore_presets, UserPresets::default());
    }

    #[test]
    fn a_save_without_the_horizontal_scroll_link_loads_linked() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("h_scroll_linked")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert!(restored.h_scroll_linked);
    }

    #[test]
    fn centered_jumps_default_on_and_survive_a_restart() {
        assert!(AppStateCtx::default().center_jumps);

        let ctx = AppStateCtx {
            center_jumps: false,
            ..Default::default()
        };
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert!(!restored.center_jumps);
    }

    #[test]
    fn a_save_without_centered_jumps_loads_centered() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("center_jumps")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert!(restored.center_jumps);
    }

    #[test]
    fn scope_block_headers_default_off_and_survive_a_restart() {
        assert!(!AppStateCtx::default().scope_block_headers);

        let ctx = AppStateCtx {
            scope_block_headers: true,
            ..Default::default()
        };
        let mut json = serde_json::to_value(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert!(restored.scope_block_headers);

        json.as_object_mut()
            .unwrap()
            .remove("scope_block_headers")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert!(!restored.scope_block_headers);
    }

    #[test]
    fn revert_buttons_default_shown_and_survive_a_restart() {
        assert!(AppStateCtx::default().revert_buttons);

        let ctx = AppStateCtx {
            revert_buttons: false,
            ..Default::default()
        };
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert!(!restored.revert_buttons);
    }

    #[test]
    fn a_save_without_the_revert_buttons_setting_shows_them() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("revert_buttons")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert!(restored.revert_buttons);
    }

    #[test]
    fn browser_columns_default_to_size_and_modified_and_survive_a_restart() {
        let defaults = BrowserColumns {
            size: true,
            modified: true,
            created: false,
            permissions: false,
            depot_path: false,
            hash: false,
        };
        assert_eq!(AppStateCtx::default().browser_columns, defaults);

        let chosen = BrowserColumns {
            size: false,
            modified: true,
            created: true,
            permissions: true,
            depot_path: false,
            hash: true,
        };
        let ctx = AppStateCtx {
            browser_columns: chosen,
            ..Default::default()
        };
        let mut json = serde_json::to_value(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.browser_columns, chosen);

        json["browser_columns"]
            .as_object_mut()
            .unwrap()
            .remove("created")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(
            restored.browser_columns,
            BrowserColumns {
                created: false,
                ..chosen
            }
        );

        json.as_object_mut()
            .unwrap()
            .remove("browser_columns")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.browser_columns, defaults);
    }

    #[test]
    fn confirming_file_changes_defaults_on_survives_a_restart_and_an_old_save_confirms() {
        assert!(AppStateCtx::default().confirm_file_changes);
        let state = AppStateCtx {
            confirm_file_changes: false,
            ..Default::default()
        };
        let mut json = serde_json::to_value(&state).unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert!(!restored.confirm_file_changes);

        json.as_object_mut()
            .unwrap()
            .remove("confirm_file_changes")
            .unwrap();
        let old: AppStateCtx = serde_json::from_value(json).unwrap();
        assert!(old.confirm_file_changes);
    }

    #[test]
    fn zoom_survives_a_restart() {
        let mut app = ZApp::new();
        app.zoom = 1.7;
        let json = serde_json::to_string(&app).unwrap();
        let restored: ZApp = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.zoom, 1.7);
    }

    #[test]
    fn a_merge_is_never_saved() {
        let mut app = ZApp::new();
        app.merge = Some(MergeView::new(
            MergeRequest {
                base: None,
                theirs: UniversalPath::from("merge_theirs.txt"),
                yours: UniversalPath::from("merge_yours.txt"),
                output: UniversalPath::from("merge_output.txt"),
            },
            MyersDiffAlgorithm::Linear,
        ));
        let json = serde_json::to_string(&app).unwrap();
        for path in ["merge_theirs.txt", "merge_yours.txt", "merge_output.txt"] {
            assert!(!json.contains(path), "{json}");
        }
        let restored: ZApp = serde_json::from_str(&json).unwrap();
        assert!(restored.merge.is_none());
    }

    #[test]
    fn a_saved_zoom_out_of_range_loads_clamped() {
        let mut json = serde_json::to_value(ZApp::new()).unwrap();
        json["zoom"] = 10.0.into();
        assert_eq!(
            serde_json::from_value::<ZApp>(json.clone()).unwrap().zoom,
            3.0
        );
        json["zoom"] = 0.1.into();
        assert_eq!(serde_json::from_value::<ZApp>(json).unwrap().zoom, 0.5);
    }

    #[test]
    fn a_save_without_a_zoom_loads_at_100_percent() {
        let mut json = serde_json::to_value(ZApp::new()).unwrap();
        json.as_object_mut().unwrap().remove("zoom").unwrap();
        let restored: ZApp = serde_json::from_value(json).unwrap();
        assert_eq!(restored.zoom, 1.0);
    }

    #[test]
    fn a_save_with_the_removed_three_way_picks_option_loads_its_other_settings() {
        let mut app = ZApp::new();
        *app.folder.keep_file_pairs_mut() = true;
        let mut json = serde_json::to_value(&app).unwrap();
        let folder_state = json["folder"]["state"].as_object_mut().unwrap();
        assert_eq!(folder_state.insert("three_way_picks".into(), true.into()), None);

        let mut restored: ZApp = serde_json::from_value(json).unwrap();

        assert!(*restored.folder.keep_file_pairs_mut());
    }

    #[test]
    fn diff_phases_survive_a_restart() {
        let mut ctx = AppStateCtx::default();
        ctx.diff_options.phases = DiffPhases {
            scope: true,
            line: false,
            token: true,
            character: true,
        };
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.diff_options.phases, ctx.diff_options.phases);
    }

    #[test]
    fn a_save_without_diff_phases_loads_the_defaults() {
        let mut ctx = AppStateCtx::default();
        ctx.diff_options.ignore.whitespace = true;
        let mut json = serde_json::to_value(&ctx).unwrap();
        json["diff_options"]
            .as_object_mut()
            .unwrap()
            .remove("phases")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(
            restored.diff_options.phases,
            DiffBuilderOptions::default().phases
        );
        assert!(restored.diff_options.ignore.whitespace);
    }

    #[test]
    fn a_save_without_diff_marks_loads_the_line_and_token_marks() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        let options = json["diff_options"].as_object_mut().unwrap();
        for field in ["mark_scopes", "mark_lines", "mark_tokens", "mark_chars"] {
            options.remove(field).unwrap();
        }
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.diff_options, DiffBuilderOptions::default());
        let options = &restored.diff_options;
        assert!(options.highlight_rows && options.mark_lines && options.mark_tokens);
    }

    #[test]
    fn a_saved_token_mark_off_stays_off() {
        let mut ctx = AppStateCtx::default();
        ctx.diff_options.mark_tokens = false;
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert!(!restored.diff_options.mark_tokens);
    }

    #[test]
    fn regex_off_survives_a_restart_with_its_patterns() {
        let mut ctx = AppStateCtx::default();
        ctx.diff_options.ignore.patterns = IgnorePatterns::new(r"\d+");
        ctx.diff_options.ignore.regex_enabled = false;
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.diff_options.ignore, ctx.diff_options.ignore);
    }

    #[test]
    fn a_save_without_the_regex_flag_loads_with_regex_enabled() {
        let mut ctx = AppStateCtx::default();
        ctx.diff_options.ignore.patterns = IgnorePatterns::new(r"\d+");
        ctx.diff_options.ignore.regex_enabled = false;
        let mut json = serde_json::to_value(&ctx).unwrap();
        json["diff_options"]
            .as_object_mut()
            .unwrap()
            .remove("ignore_regex_enabled")
            .unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert!(restored.diff_options.ignore.regex_enabled);
        assert_eq!(restored.diff_options.ignore.patterns.text(), r"\d+");
    }

    #[test]
    fn word_wrap_defaults_off_and_survives_a_restart() {
        assert!(!AppStateCtx::default().word_wrap);

        let ctx = AppStateCtx {
            word_wrap: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert!(restored.word_wrap);
    }

    #[test]
    fn text_mode_defaults_to_side_by_side_and_survives_a_restart() {
        assert_eq!(AppStateCtx::default().text_mode, TextMode::SideBySide);

        let ctx = AppStateCtx {
            text_mode: TextMode::Unified,
            ..Default::default()
        };
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.text_mode, TextMode::Unified);
    }

    #[test]
    fn the_chosen_single_file_side_survives_a_restart() {
        for mode in [TextMode::SingleLeft, TextMode::SingleRight] {
            let ctx = AppStateCtx {
                text_mode: mode,
                ..Default::default()
            };
            let json = serde_json::to_string(&ctx).unwrap();
            let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.text_mode, mode);
        }
    }

    #[test]
    fn a_save_without_a_text_mode_loads_side_by_side() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut().unwrap().remove("text_mode").unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.text_mode, TextMode::SideBySide);
    }

    #[test]
    fn the_text_likeness_metric_survives_a_restart_and_older_saves_load_lines() {
        let ctx = AppStateCtx {
            text_likeness: TextMetric::Tokens,
            ..AppStateCtx::default()
        };
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.text_likeness, TextMetric::Tokens);

        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut().unwrap().remove("text_likeness").unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.text_likeness, TextMetric::Lines);
    }

    #[test]
    fn a_save_without_word_wrap_loads_unwrapped() {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        json.as_object_mut().unwrap().remove("word_wrap").unwrap();
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert!(!restored.word_wrap);
    }

    fn old_format_save(missing: &[&str]) -> serde_json::Value {
        let mut json = serde_json::to_value(AppStateCtx::default()).unwrap();
        let quick_diffs = json["keybindings"]["user_quick_diffs"].take();
        let mut old = serde_json::json!({ "user_quick_diffs": quick_diffs });
        for field in [
            "find",
            "undo_revert",
            "redo_revert",
            "redo_revert_alt",
            "diff_local_file",
        ] {
            if !missing.contains(&field) {
                old[field] = serde_json::Value::Null;
            }
        }
        json["keybindings"] = old;
        json
    }

    #[test]
    fn an_old_save_without_the_undo_keys_loads_the_defaults() {
        let json = old_format_save(&["undo_revert", "redo_revert", "redo_revert_alt"]);
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        let keymap = &restored.keybindings.keymap;
        assert!(!FileAction::Undo.defaults().is_empty());
        assert_eq!(
            keymap.shortcuts(FileAction::Undo),
            FileAction::Undo.defaults()
        );
        assert_eq!(keymap.shortcuts(FileAction::Redo).len(), 3);
        assert_eq!(
            keymap.shortcuts(FileAction::Redo),
            FileAction::Redo.defaults()
        );
        assert_eq!(keymap.shortcuts(FileAction::DiffLocalFile), []);
    }

    #[test]
    fn undo_keys_survive_a_restart() {
        let mut ctx = AppStateCtx::default();
        let find = ctx.keybindings.keymap.shortcuts(FileAction::Find)[0];
        let keymap = &mut ctx.keybindings.keymap;
        keymap.shortcuts_mut(FileAction::Undo).clear();
        keymap.shortcuts_mut(FileAction::Redo).insert(0, find);
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.keybindings.keymap, ctx.keybindings.keymap);
    }

    #[test]
    fn an_old_save_without_the_local_file_key_loads_the_default() {
        let json = old_format_save(&["diff_local_file"]);
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        let keymap = &restored.keybindings.keymap;
        assert!(!FileAction::DiffLocalFile.defaults().is_empty());
        assert_eq!(
            keymap.shortcuts(FileAction::DiffLocalFile),
            FileAction::DiffLocalFile.defaults()
        );
        assert_eq!(keymap.shortcuts(FileAction::Undo), []);
    }

    #[test]
    fn the_local_file_key_survives_a_restart() {
        let mut ctx = AppStateCtx::default();
        let find = ctx.keybindings.keymap.shortcuts(FileAction::Find)[0];
        *ctx.keybindings
            .keymap
            .shortcuts_mut(FileAction::DiffLocalFile) = vec![find];
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored
                .keybindings
                .keymap
                .shortcuts(FileAction::DiffLocalFile),
            [find]
        );

        ctx.keybindings
            .keymap
            .shortcuts_mut(FileAction::DiffLocalFile)
            .clear();
        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored
                .keybindings
                .keymap
                .shortcuts(FileAction::DiffLocalFile),
            []
        );
    }

    #[test]
    fn p4_profiles_and_slot_profiles_survive_a_restart() {
        let mut ctx = AppStateCtx::default();
        let id = ctx.p4_profiles.add("work".into());
        ctx.p4_profiles.profiles[0].config.port = "ssl:p4:1666".into();
        ctx.p4_profiles.default = Some(id);
        ctx.keybindings.user_quick_diffs[1].1.p4_profile = Some(id);

        let json = serde_json::to_string(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.p4_profiles, ctx.p4_profiles);
        let slot_profiles: Vec<_> = restored
            .keybindings
            .user_quick_diffs
            .iter()
            .map(|(_, slot)| slot.p4_profile)
            .collect();
        assert_eq!(slot_profiles, [None, Some(id), None, None]);
    }

    #[test]
    fn a_save_with_a_p4_password_loads_and_drops_it_on_the_next_save() {
        let mut ctx = AppStateCtx::default();
        ctx.p4_profiles.add("work".into());
        let mut json = serde_json::to_value(&ctx).unwrap();
        json["p4_profiles"]["profiles"][0]["config"]["password"] = "secret".into();

        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.p4_profiles, ctx.p4_profiles);
        assert!(
            !serde_json::to_string(&restored)
                .unwrap()
                .contains("password")
        );
    }

    /// The single p4 config before profiles was never saved, so such a save has no profiles.
    #[test]
    fn a_save_without_p4_profiles_loads_with_none_and_auto_slots() {
        let mut ctx = AppStateCtx::default();
        ctx.p4_profiles.add("work".into());
        let mut json = serde_json::to_value(&ctx).unwrap();
        json.as_object_mut().unwrap().remove("p4_profiles").unwrap();
        for slot in json["keybindings"]["user_quick_diffs"]
            .as_array_mut()
            .unwrap()
        {
            slot[1]
                .as_object_mut()
                .unwrap()
                .remove("p4_profile")
                .unwrap();
        }
        let restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_eq!(restored.p4_profiles, P4Profiles::default());
        assert_eq!(restored.keybindings.user_quick_diffs.len(), 4);
        assert!(
            restored
                .keybindings
                .user_quick_diffs
                .iter()
                .all(|(_, slot)| slot.p4_profile.is_none())
        );
    }

    #[test]
    fn a_save_with_p4_profiles_but_no_next_id_adds_unused_ids() {
        let mut ctx = AppStateCtx::default();
        let id = ctx.p4_profiles.add("work".into());
        let mut json = serde_json::to_value(&ctx).unwrap();
        json["p4_profiles"]
            .as_object_mut()
            .unwrap()
            .remove("next_id")
            .unwrap();
        let mut restored: AppStateCtx = serde_json::from_value(json).unwrap();
        assert_ne!(restored.p4_profiles.add("new".into()), id);
    }
    #[test]
    fn a_save_from_before_the_folder_diff_loads() {
        let mut app: ZApp =
            serde_json::from_str(include_str!("testdata/zdiff_state_before_folder_mode.json"))
                .unwrap();
        assert_eq!(app.zoom, 1.25);
        assert_eq!(app.folder.roots(), [None, None]);
        let state = app.state.as_mut().unwrap().ctx_mut();
        assert!(state.sides_swapped);
    }

    #[test]
    fn folder_settings_survive_a_restart_and_roots_are_the_sides() {
        let (left, right) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut app = ZApp::new();
        app.launch(vec![left.path().into(), right.path().into()]);
        app.folder
            .keymap_mut()
            .shortcuts_mut(crate::folder::folder_keymap::FolderAction::Refresh)
            .clear();
        let keymap = app.folder.keymap_mut().clone();
        let sides = |app: &mut ZApp| {
            let state = app.state.as_mut().unwrap().ctx_mut();
            [state.file_1.get_full_path(), state.file_2.get_full_path()]
        };
        assert_eq!(
            sides(&mut app),
            [left.path(), right.path()].map(UniversalPath::from)
        );
        assert_eq!(app.folder.roots(), [None, None]);

        let json = serde_json::to_string(&app).unwrap();
        let mut restored: ZApp = serde_json::from_str(&json).unwrap();
        assert_eq!(*restored.folder.keymap_mut(), keymap);
        assert_eq!(
            sides(&mut restored),
            [UniversalPath::default(), UniversalPath::default()]
        );
    }

    #[derive(Default)]
    struct MemoryStorage(std::collections::HashMap<String, String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }

        fn flush(&mut self) {}
    }

    #[test]
    fn a_window_minimized_at_exit_is_saved_as_it_was_at_startup() {
        const RESTORED: &str = "(inner_position_pixels:Some((x:169.0,y:262.0)),outer_position_pixels:Some((x:160.0,y:224.0)),fullscreen:false,maximized:false,inner_size_points:Some((x:1508.8,y:704.8)))";
        const MINIMIZED: &str = "(inner_position_pixels:Some((x:-32000.0,y:-32000.0)),outer_position_pixels:Some((x:-32000.0,y:-32000.0)),fullscreen:false,maximized:false,inner_size_points:Some((x:0.0,y:0.0)))";
        let mut storage = MemoryStorage::default();
        storage.0.insert("window".to_owned(), RESTORED.to_owned());
        let mut app = ZApp::new();
        app.remember_window_from(Some(&storage));

        storage.0.insert("window".to_owned(), MINIMIZED.to_owned());
        eframe::App::save(&mut app, &mut storage);

        assert_eq!(storage.0["window"], RESTORED);
    }

    #[test]
    fn a_new_window_opens_its_pair_and_never_saves_while_a_plain_launch_does() {
        let dir = tempfile::tempdir().unwrap();
        let pair = ["a.txt", "b.txt"].map(|name| {
            std::fs::write(dir.path().join(name), name).unwrap();
            UniversalPath::Local(dir.path().join(name))
        });
        let mut new_window = ZApp::new();
        new_window.launch(crate::cli::new_window_args(&pair));
        let state = new_window.state.as_mut().unwrap().ctx_mut();
        assert_eq!(
            [state.file_1.get_full_path(), state.file_2.get_full_path()],
            pair
        );
        let mut storage = MemoryStorage::default();
        eframe::App::save(&mut new_window, &mut storage);
        assert!(storage.0.is_empty(), "{:?}", storage.0.keys());
        assert!(!eframe::App::persist_egui_memory(&new_window));

        let mut plain = ZApp::new();
        plain.launch(pair.map(|path| path.to_string().into()).into());
        eframe::App::save(&mut plain, &mut storage);
        assert!(storage.0.contains_key(eframe::APP_KEY));
        assert!(eframe::App::persist_egui_memory(&plain));
    }

    #[test]
    fn a_restored_idle_app_runs_startup_again() {
        let mut app = ZApp::new();
        app.state = Some(AppState::Idle(AppStateCtx::default()));
        app.run_startup_again();
        assert!(matches!(app.state, Some(AppState::Startup(_))));
    }

    fn outside_the_os_temp_dir() -> tempfile::TempDir {
        let exe = std::env::current_exe().unwrap();
        tempfile::tempdir_in(exe.parent().unwrap()).unwrap()
    }

    fn written(dir: &std::path::Path, name: &str) -> UniversalPath {
        let path = dir.join(name);
        std::fs::write(&path, name).unwrap();
        UniversalPath::from(path)
    }

    fn app_with_sides(sides: [UniversalPath; 2]) -> ZApp {
        let mut app = ZApp::new();
        let state = app.state.as_mut().unwrap().ctx_mut();
        for (file, side) in [&mut state.file_1, &mut state.file_2].into_iter().zip(sides) {
            file.restore_path(side, None);
        }
        app
    }

    fn side_paths(app: &mut ZApp) -> [UniversalPath; 2] {
        let state = app.state.as_mut().unwrap().ctx_mut();
        [state.file_1.get_full_path(), state.file_2.get_full_path()]
    }

    fn saved_and_started(app: &mut ZApp, args: &[&str]) -> ZApp {
        let mut storage = MemoryStorage::default();
        eframe::App::save(app, &mut storage);
        let mut restored: ZApp = serde_json::from_str(&storage.0[eframe::APP_KEY]).unwrap();
        restored.launch(args.iter().map(std::ffi::OsString::from).collect());
        restored
    }

    #[test]
    fn reopening_the_last_sides_defaults_on_and_survives_a_restart() {
        assert!(AppStateCtx::default().remember_last_paths);
        let ctx = AppStateCtx {
            remember_last_paths: false,
            ..Default::default()
        };
        let mut json = serde_json::to_value(&ctx).unwrap();
        let restored: AppStateCtx = serde_json::from_value(json.clone()).unwrap();
        assert!(!restored.remember_last_paths);

        let object = json.as_object_mut().unwrap();
        for key in ["remember_last_paths", "last_paths", "last_folders", "pick_dir"] {
            object.remove(key).unwrap();
        }
        let old: AppStateCtx = serde_json::from_value(json).unwrap();
        assert!(old.remember_last_paths);
        assert_eq!(old.last_paths, [String::new(), String::new()]);
        assert_eq!(old.pick_dir, None);
    }

    #[test]
    fn the_last_files_and_folders_reopen_on_a_start_without_arguments() {
        let dir = outside_the_os_temp_dir();
        let folders = ["left", "right"].map(|name| {
            std::fs::create_dir(dir.path().join(name)).unwrap();
            UniversalPath::from(dir.path().join(name))
        });
        let files = ["a.txt", "b.txt"].map(|name| written(dir.path(), name));
        let revisions = [
            UniversalPath::new("//depot/main/a.cpp#3"),
            UniversalPath::new(format!("{}@git:HEAD~1", dir.path().join("deleted.txt").display())),
        ];
        for pair in [files, folders.clone(), revisions] {
            let mut restored = saved_and_started(&mut app_with_sides(pair.clone()), &[]);
            assert_eq!(side_paths(&mut restored), pair);
        }

        let mut restored = saved_and_started(&mut app_with_sides(folders), &[]);
        assert!(restored.resolve_folder_pair());
    }

    #[test]
    fn a_depot_folder_pair_reopens_as_folders() {
        let mut app = ZApp::new();
        app.launch(["--folder", "//depot/a", "//depot/b"].map(Into::into).to_vec());
        assert!(app.resolve_folder_pair());

        let mut restored = saved_and_started(&mut app, &[]);

        assert!(restored.resolve_folder_pair());
    }

    #[test]
    fn command_line_sides_win_over_the_last_sides() {
        let dir = outside_the_os_temp_dir();
        let [a, b] = ["a.txt", "b.txt"].map(|name| written(dir.path(), name));
        let mut app = app_with_sides([a.clone(), b.clone()]);

        let mut restored = saved_and_started(&mut app, &[&b.to_string(), &a.to_string()]);

        assert_eq!(side_paths(&mut restored), [b, a]);
    }

    #[test]
    fn a_local_side_that_is_gone_or_a_temp_copy_is_not_reopened() {
        let dir = outside_the_os_temp_dir();
        let kept = written(dir.path(), "kept.txt");
        let temp = tempfile::tempdir().unwrap();
        let temp_copy = written(temp.path(), "p4_copy.txt");
        let gone = UniversalPath::from(dir.path().join("gone.txt"));

        let mut restored = saved_and_started(&mut app_with_sides([temp_copy, kept.clone()]), &[]);
        assert_eq!(side_paths(&mut restored), [UniversalPath::default(), kept.clone()]);

        let mut restored = saved_and_started(&mut app_with_sides([kept.clone(), gone]), &[]);
        assert_eq!(side_paths(&mut restored), [kept, UniversalPath::default()]);
    }

    #[test]
    fn a_merge_or_temp_copy_session_keeps_the_last_sides() {
        let dir = outside_the_os_temp_dir();
        let last = ["a.txt", "b.txt"].map(|name| written(dir.path(), name));
        let temp = tempfile::tempdir().unwrap();
        let [base, theirs, yours, output, left, right] =
            ["base", "theirs", "yours", "output", "left", "right"]
                .map(|name| written(temp.path(), name).to_string());
        let folder = temp.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let folder = folder.to_str().unwrap();
        let merge: &[&str] = &[&base, &theirs, &yours, &output];
        let sessions: [&[&str]; 3] = [merge, &[&left, &right], &[folder]];

        for session in sessions {
            let mut session = saved_and_started(&mut app_with_sides(last.clone()), session);
            let mut restored = saved_and_started(&mut session, &[]);
            assert_eq!(side_paths(&mut restored), last);
        }

        let mut depot = ZApp::new();
        depot.launch(["--folder", "//depot/a", "//depot/b"].map(Into::into).to_vec());
        let mut session = saved_and_started(&mut depot, merge);
        assert!(session.merge.is_some());
        assert!(saved_and_started(&mut session, &[]).resolve_folder_pair());
    }

    #[test]
    fn a_session_with_a_real_side_replaces_the_last_sides_and_reopening_off_forgets_them() {
        let dir = outside_the_os_temp_dir();
        let [a, b] = ["a.txt", "b.txt"].map(|name| written(dir.path(), name));
        let temp = tempfile::tempdir().unwrap();
        let copy = written(temp.path(), "p4_copy.txt").to_string();
        let mut session =
            saved_and_started(&mut app_with_sides([a.clone(), b]), &[&copy, &a.to_string()]);

        let mut restored = saved_and_started(&mut session, &[]);

        assert_eq!(side_paths(&mut restored), [UniversalPath::default(), a]);
        let state = restored.state.as_mut().unwrap().ctx_mut();
        state.remember_last_paths = false;
        state.remember_paths(&std::env::temp_dir());
        assert_eq!(state.last_paths, [String::new(), String::new()]);
    }

    #[test]
    fn a_relative_side_reopens_as_the_file_it_named_in_the_launch_folder() {
        let relative = [
            UniversalPath::new("Cargo.toml"),
            UniversalPath::new("README.md@git:HEAD"),
        ];
        let absolute = |name| std::path::absolute(name).unwrap();

        let mut restored = saved_and_started(&mut app_with_sides(relative), &[]);

        assert_eq!(
            side_paths(&mut restored),
            [
                UniversalPath::from(absolute("Cargo.toml")),
                UniversalPath::new(format!("{}@git:HEAD", absolute("README.md").display())),
            ]
        );

        let one_sided = [UniversalPath::default(), UniversalPath::new("Cargo.toml")];
        let mut restored = saved_and_started(&mut app_with_sides(one_sided), &[]);

        assert_eq!(
            side_paths(&mut restored),
            [
                UniversalPath::default(),
                UniversalPath::from(absolute("Cargo.toml"))
            ]
        );
    }

    #[test]
    fn with_reopening_off_a_start_is_empty_but_the_picker_keeps_its_folder() {
        let dir = outside_the_os_temp_dir();
        let [a, b] = ["a.txt", "b.txt"].map(|name| written(dir.path(), name));
        let mut app = app_with_sides([a.clone(), b]);
        let state = app.state.as_mut().unwrap().ctx_mut();
        state.remember_last_paths = false;
        state.file_1.get_tx().send(a).unwrap();
        state.remember_pick_dir();

        let mut restored = saved_and_started(&mut app, &[]);

        assert_eq!(side_paths(&mut restored), [UniversalPath::default(), UniversalPath::default()]);
        let state = restored.state.as_mut().unwrap().ctx_mut();
        assert_eq!(state.pick_dir.as_deref(), dir.path().to_str());
    }

    #[test]
    fn the_picker_starts_in_the_folder_holding_the_last_pick() {
        let mut ctx = AppStateCtx::default();
        let folder = std::path::Path::new("work").join("old");

        ctx.file_2.get_tx().send(UniversalPath::from(folder.join("a.txt"))).unwrap();
        ctx.remember_pick_dir();
        assert_eq!(ctx.pick_dir.as_deref(), folder.to_str());

        ctx.file_1.get_tx().send(UniversalPath::from(folder.as_path())).unwrap();
        ctx.remember_pick_dir();
        assert_eq!(ctx.pick_dir.as_deref(), Some("work"));

        ctx.file_1.get_tx().send(UniversalPath::new("//depot/main/a.txt")).unwrap();
        ctx.file_2.set_path(UniversalPath::from(folder.join("typed.txt")));
        ctx.remember_pick_dir();
        assert_eq!(ctx.pick_dir.as_deref(), Some("work"));
    }
}
