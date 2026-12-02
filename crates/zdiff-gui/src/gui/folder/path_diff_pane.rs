use std::path::PathBuf;

use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use zcommon::presets::{BuiltinPreset, UserPresets};
use zcommon_ui::{
    keymap::Keymap,
    pane::{ZAppPane, options_menu_button, toolbar, toolbar_group},
    presets::presets_menu,
    table::Split,
    toggle::{TOGGLE_BUTTON_SIZE, reset_on_right_click, reset_tooltip, toggle_button_with_default},
};
use zdiff_folder::{
    external_diff_tool::DiffToolConfig,
    filter::{PathFilter, PatternList},
};

use crate::clipboard;
use crate::folder::{
    compare_picks::ComparePicks,
    file_pairs::FilePairs,
    folder_keymap::FolderAction,
    fs_tree::{
        CursorRowsCache, DiffState, FileSystemView, FolderTreeCtx, TreeMode, TreeTable,
        TwoFolderTable, copy_row_side, copy_side, draw_ui_folder_tree,
    },
    open_file::OpenFileSettings,
    panes::{PathDiffView, ViewChoice, view_switch},
    status_line::ToolMessage,
    tree_compare::TreeCompare,
    tree_cursor::TreeCursor,
    tree_filter::{DiffFilter, StateClass, StateSet},
    tree_find::TreeFindView,
    tree_map::{MapCtx, TreeMap},
    tree_sort::TreeSort,
    tree_tolerance::{SizeDelta, Tolerance},
    view::default_likeness_bar,
};

pub struct PathDiffPaneCtx<'a, 'b> {
    pub path_diff_view: &'a mut PathDiffView<'b>,

    // User Interaction State
    pub diff_tool_config: &'a DiffToolConfig,
    pub open_file: &'a OpenFileSettings,
    pub tool_message: &'a mut Option<ToolMessage>,
    pub path_filter: &'a mut PathFilter,
    pub filter_presets: &'a mut FilterPresets,
    pub tree_sort: &'a mut TreeSort,
    pub diff_filter: &'a mut DiffFilter,
    pub likeness_bar: &'a mut bool,
    pub details: &'a mut bool,
    pub tolerance: &'a mut Tolerance,
    pub tree_compare: &'a TreeCompare,
    pub file_pairs: &'a mut FilePairs,
    pub compare_picks: &'a mut ComparePicks,
    pub find: &'a mut TreeFindView<'b>,
    /// A widget had keyboard focus when the frame started, so the tree's keys are not
    /// for the cursor.
    pub keyboard_taken: bool,
    pub actions: &'a [FolderAction],
    pub keymap: &'a Keymap<FolderAction>,
    pub view_request: &'a mut Option<ViewChoice>,
}

#[derive(Serialize, Deserialize)]
pub struct PathDiffPane {
    pub title: Option<String>,

    #[serde(skip)]
    cursor: TreeCursor,
    /// Roots of the views the cursor belongs to.
    #[serde(skip)]
    cursor_roots: (Option<PathBuf>, Option<PathBuf>),
    #[serde(skip)]
    table: TreeTable,
    #[serde(skip)]
    rows_cache: CursorRowsCache,
    #[serde(default)]
    pub view: PaneView,
    #[serde(skip)]
    map: TreeMap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneView {
    #[default]
    Tree,
    Map,
}

impl ZAppPane for PathDiffPane {
    fn title(&self) -> String {
        self.title.clone().unwrap_or("Pane".to_string())
    }
}

impl PathDiffPane {
    pub fn new(title: Option<String>) -> Self {
        Self {
            title,
            cursor: TreeCursor::default(),
            cursor_roots: (None, None),
            table: TreeTable::default(),
            rows_cache: CursorRowsCache::default(),
            view: PaneView::Tree,
            map: TreeMap::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn cursor_mut(&mut self) -> &mut TreeCursor {
        &mut self.cursor
    }

    /// Opening another folder on either side clears the cursor. A rescan of the same roots
    /// keeps it.
    fn forget_cursor_of_other_roots(
        &mut self,
        file_system_1_view: Option<&FileSystemView>,
        file_system_2_view: Option<&FileSystemView>,
    ) {
        let root = |view: Option<&FileSystemView>| {
            view.map(|view| view.file_system.path(view.file_system.get_root_node_id()))
        };
        let roots = (root(file_system_1_view), root(file_system_2_view));
        if roots != self.cursor_roots {
            self.cursor = TreeCursor::default();
            self.map.clear_zoom();
            self.cursor_roots = roots;
        }
    }

    pub fn toolbar_ui(&mut self, ui: &mut egui::Ui, ctx: &mut PathDiffPaneCtx, swapped: bool) {
        toolbar(ui, |ui| {
            if let Some(choice) = view_switch(ui, self.view.into()) {
                *ctx.view_request = Some(choice);
            }
            ui.separator();

            toolbar_group(ui, |ui| {
                let views = [
                    ctx.path_diff_view.file_system_1_view.as_mut(),
                    ctx.path_diff_view.file_system_2_view.as_mut(),
                ];

                let (button_text, collapse) = FileSystemView::collapse_all_toggle(
                    views.iter().flatten().any(|v| v.is_anything_collapsed()),
                );

                let foldable =
                    self.view == PaneView::Tree && !ctx.diff_filter.is_flat(*ctx.tree_sort);
                if ui
                    .add_enabled(foldable, egui::Button::new(button_text))
                    .clicked()
                {
                    for v in views.into_iter().flatten() {
                        if let Some(children) = v.file_system.get_root().children() {
                            v.recursive_collapse_slice(&children.clone(), collapse);
                        }
                    }
                }

                if ui
                    .add_enabled(foldable, egui::Button::new("Expand Diffs Only"))
                    .clicked()
                {
                    let views = [
                        ctx.path_diff_view.file_system_1_view.as_mut(),
                        ctx.path_diff_view.file_system_2_view.as_mut(),
                    ];
                    for v in views.into_iter().flatten() {
                        if let Some(children) = v.file_system.get_root().children() {
                            v.recursive_collapse_slice(&children.clone(), false);
                        }
                    }
                    if let Some(rows) = ctx.path_diff_view.visible_rows.as_ref() {
                        for row in rows {
                            if let DiffState::Same(id1, id2) = row.diff_state {
                                if let Some(v1) = ctx.path_diff_view.file_system_1_view.as_mut() {
                                    v1.collapsed.insert(id1, true);
                                }
                                if let Some(v2) = ctx.path_diff_view.file_system_2_view.as_mut() {
                                    v2.collapsed.insert(id2, true);
                                }
                            }
                        }
                    }
                }
            });
            ui.separator();

            toolbar_group(ui, |ui| {
                // Like the filter, the app reorders the rows on the next update.
                ui.add_enabled_ui(!ctx.diff_filter.lists_files(), |ui| {
                    toggle_button_with_default(
                        ui,
                        &mut ctx.tree_sort.flat,
                        TreeSort::default().flat,
                        RichText::new("☰").strong(),
                        "Flat: list all entries by depth, then by the sorted column, instead of as a tree",
                    );
                })
                .response
                .on_disabled_hover_text(
                    "Flat has no effect while parent folders are hidden: only the matching files are listed",
                );
                ui.add_enabled_ui(ctx.diff_filter.filters(), |ui| {
                    toggle_button_with_default(
                        ui,
                        &mut ctx.diff_filter.show_parents,
                        DiffFilter::default().show_parents,
                        RichText::new("🗀").strong(),
                        "Show parent folders: off lists only the matching files, without folders, so Flat has no effect",
                    );
                })
                .response
                .on_disabled_hover_text(
                    "Show parent folders needs a state filter other than All",
                );
                state_filter_button(ui, &mut ctx.diff_filter.states);
                options_menu_button(ui, "Entry states", |ui| {
                    draw_state_settings(ui, &mut ctx.diff_filter.states, swapped)
                });
                toggle_button_with_default(
                    ui,
                    ctx.likeness_bar,
                    default_likeness_bar(),
                    RichText::new("%").strong(),
                    "Likeness: how alike the two files of each pair are, measured in the background",
                );
                toggle_button_with_default(
                    ui,
                    ctx.details,
                    false,
                    RichText::new("🕒").strong(),
                    "Details: each side's size and modification time; a folder shows the total of the files shown below it",
                );
                toggle_button_with_default(
                    ui,
                    &mut ctx.tolerance.enabled,
                    Tolerance::default().enabled,
                    RichText::new("≈").strong(),
                    "Tolerance: differing files that pass every enabled criterion count as Similar (≈)",
                );
                options_menu_button(ui, "Tolerance criteria", |ui| {
                    draw_tolerance_settings(ui, ctx.tolerance)
                });
            });
        });

        toolbar(ui, |ui| {
            draw_filter_bar(ui, ctx.path_filter, ctx.filter_presets);
        });
    }

    fn copy_cursor_row(&self, egui_ctx: &egui::Context, ctx: &PathDiffPaneCtx) {
        let views = [
            ctx.path_diff_view.file_system_1_view.as_ref(),
            ctx.path_diff_view.file_system_2_view.as_ref(),
        ];
        let rows = ctx
            .path_diff_view
            .visible_rows
            .as_deref()
            .unwrap_or_default();
        let entry = self
            .cursor
            .rel_path()
            .and_then(|at| rows.iter().find(|row| row.rel_path == at));
        let Some(entry) = entry else {
            log::info!("Copy: no row is selected");
            return;
        };
        copy_row_side(
            egui_ctx,
            views,
            entry,
            copy_side(ctx.compare_picks, views, entry),
        );
    }

    pub fn body_ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &mut PathDiffPaneCtx,
        swapped: bool,
        h_scroll_linked: bool,
        split: &mut Split,
    ) {
        self.forget_cursor_of_other_roots(
            ctx.path_diff_view.file_system_1_view.as_ref(),
            ctx.path_diff_view.file_system_2_view.as_ref(),
        );

        let shown = ctx.path_diff_view.file_system_1_view.is_some()
            || ctx.path_diff_view.file_system_2_view.is_some();
        if shown
            && !egui::Popup::is_any_open(ui.ctx())
            && clipboard::copy_requested(ui.ctx(), ctx.keyboard_taken)
        {
            self.copy_cursor_row(ui.ctx(), ctx);
        }
        if self.view == PaneView::Map
            && shown
            && let Some(rows) = ctx.path_diff_view.visible_rows.as_deref()
        {
            self.map.ui(
                ui,
                MapCtx {
                    file_system_1_view: ctx.path_diff_view.file_system_1_view,
                    file_system_2_view: ctx.path_diff_view.file_system_2_view,
                    rows,
                    rows_id: ctx.path_diff_view.rows_id,
                    likeness: *ctx.likeness_bar,
                    compare: ctx.tree_compare,
                    diff_tool_config: ctx.diff_tool_config,
                    open_file: ctx.open_file,
                    tool_message: ctx.tool_message,
                    root_requests: ctx.path_diff_view.root_requests,
                    file_pairs: ctx.file_pairs,
                    compare_picks: ctx.compare_picks,
                    open_keys: Some(ctx.keymap),
                    cursor: &mut self.cursor,
                    keyboard_taken: ctx.keyboard_taken,
                    actions: ctx.actions,
                },
            );
            return;
        }

        // A click on a name would start a label selection, and Ctrl+C would copy the name.
        ui.style_mut().interaction.selectable_labels = false;
        // Not inside a ScrollArea: the table scrolls itself, and at fractional DPI an outer
        // area overflows by a subpixel and lays its own bar over the table's.
        draw_ui_folder_tree(
            ui,
            FolderTreeCtx {
                file_system_1_view: ctx.path_diff_view.file_system_1_view,
                file_system_2_view: ctx.path_diff_view.file_system_2_view,
                visible_rows: ctx.path_diff_view.visible_rows.as_deref(),
                rows_id: ctx.path_diff_view.rows_id,
                root_requests: ctx.path_diff_view.root_requests,
                diff_tool_config: ctx.diff_tool_config,
                open_file: ctx.open_file,
                tool_message: ctx.tool_message,
                cursor: &mut self.cursor,
                rows_cache: &mut self.rows_cache,
                sort: ctx.tree_sort,
                keyboard_taken: ctx.keyboard_taken,
                actions: ctx.actions,
                open_keys: Some(ctx.keymap),
                diff_filter: *ctx.diff_filter,
                scanning: ctx.path_diff_view.scanning,
                scan_error: ctx.path_diff_view.scan_error.as_deref(),
            },
            TreeMode::TwoFolder(TwoFolderTable {
                compare: ctx.tree_compare,
                file_pairs: ctx.file_pairs,
                compare_picks: ctx.compare_picks,
                likeness_bar: *ctx.likeness_bar,
                details: *ctx.details,
                tolerance: ctx.tolerance,
                table: &mut self.table,
                split,
                linked: h_scroll_linked,
                swapped,
                find: ctx.find,
            }),
        );
    }
}

pub const BLACKLIST_PRESETS: &[BuiltinPreset] = &[
    BuiltinPreset {
        name: "No build dirs",
        text: "bin/ obj/ target/ Intermediate/ Binaries/ DerivedDataCache/ Saved/ .vs/",
    },
    BuiltinPreset {
        name: "No VCS",
        text: ".git/ .svn/ .hg/",
    },
    BuiltinPreset {
        name: "No binaries",
        text: "*.exe *.dll *.pdb *.lib *.obj *.o",
    },
];

pub const WHITELIST_PRESETS: &[BuiltinPreset] = &[
    BuiltinPreset {
        name: "Text only",
        text: "*.txt *.md *.log *.json *.xml *.ini *.cfg *.yaml *.yml *.toml *.csv",
    },
    BuiltinPreset {
        name: "Source",
        text: "*.rs *.c *.h *.cpp *.hpp *.cs *.py *.js *.ts *.hlsl *.usf *.ush",
    },
    BuiltinPreset {
        name: "Images",
        text: "*.png *.tga *.jpg *.jpeg *.bmp *.dds *.exr *.hdr *.psd",
    },
    BuiltinPreset {
        name: "Unreal assets",
        text: "*.uasset *.umap",
    },
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterPresets {
    #[serde(default)]
    pub blacklist: UserPresets,
    #[serde(default)]
    pub whitelist: UserPresets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterField {
    Blacklist,
    Whitelist,
}

impl FilterField {
    fn label(self) -> &'static str {
        match self {
            FilterField::Blacklist => "Blacklist:",
            FilterField::Whitelist => "Whitelist:",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            FilterField::Blacklist => r"*.obj target/ My\ Folder/",
            FilterField::Whitelist => "*.rs *.toml",
        }
    }

    fn patterns(self, filter: &PathFilter) -> &PatternList {
        match self {
            FilterField::Blacklist => &filter.blacklist,
            FilterField::Whitelist => &filter.whitelist,
        }
    }

    pub fn presets(
        self,
        presets: &mut FilterPresets,
    ) -> (&'static [BuiltinPreset], &mut UserPresets) {
        match self {
            FilterField::Blacklist => (BLACKLIST_PRESETS, &mut presets.blacklist),
            FilterField::Whitelist => (WHITELIST_PRESETS, &mut presets.whitelist),
        }
    }

    /// Typed text and a picked preset both land here, so a pick is an ordinary filter change.
    pub fn set_text(self, filter: &mut PathFilter, text: impl Into<String>) {
        let list = match self {
            FilterField::Blacklist => &mut filter.blacklist,
            FilterField::Whitelist => &mut filter.whitelist,
        };
        *list = PatternList::new(text);
    }
}

/// Only edits the filter: the app rebuilds the rows on the next update when it changed, so the
/// table drawn below still has this frame's rows.
fn state_filter_button(ui: &mut egui::Ui, states: &mut StateSet) {
    let label = egui::WidgetText::from(RichText::new(states.label()).strong()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let width = label.size().x + 2.0 * ui.spacing().button_padding.x;
    let size = egui::vec2(width.max(TOGGLE_BUTTON_SIZE.x), TOGGLE_BUTTON_SIZE.y);
    let button =
        egui::Button::new(egui::WidgetText::from(label)).selected(*states != StateSet::ALL);
    let shown: Vec<&str> = StateClass::ALL
        .into_iter()
        .filter(|&class| states.shows(class))
        .map(state_class_glyphs)
        .collect();
    let tooltip = format!(
        "Showing {}. Click cycles All, Δ Diff (≠ − +), =≠ (no − +), = (= ≈)",
        shown.join(" ")
    );
    let response = ui.add_sized(size, button).on_hover_text(reset_tooltip(&tooltip, "All"));
    if response.clicked() {
        *states = states.next();
    }
    reset_on_right_click(&response, states, StateSet::ALL);
}

fn state_class_glyphs(class: StateClass) -> &'static str {
    match class {
        StateClass::Equal => "= ≈",
        StateClass::Changed => "≠",
        StateClass::OnlyFirst => "−",
        StateClass::OnlySecond => "+",
    }
}

fn draw_state_settings(ui: &mut egui::Ui, states: &mut StateSet, swapped: bool) {
    let side = |first: bool| if first != swapped { "Left" } else { "Right" };
    for class in StateClass::ALL {
        let (name, hover) = match class {
            StateClass::Equal => ("Equal".to_owned(), "Same, or similar within the tolerance"),
            StateClass::Changed => ("Changed".to_owned(), "Different, or not compared yet"),
            StateClass::OnlyFirst => (format!("{} only", side(true)), "Missing on the other side"),
            StateClass::OnlySecond => {
                (format!("{} only", side(false)), "Missing on the other side")
            }
        };
        let mut shown = states.shows(class);
        let checkbox = egui::Checkbox::new(
            &mut shown,
            format!("{name} ({})", state_class_glyphs(class)),
        );
        if ui
            .add_enabled(states.can_toggle(class), checkbox)
            .on_hover_text(hover)
            .changed()
        {
            *states = states.toggled(class);
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        for (preset, name) in StateSet::PRESETS {
            if ui.selectable_label(*states == preset, name).clicked() {
                *states = preset;
            }
        }
    });
}

fn draw_tolerance_settings(ui: &mut egui::Ui, tolerance: &mut Tolerance) {
    ui.checkbox(&mut tolerance.enabled, "Tolerance");
    ui.add_enabled_ui(tolerance.enabled, |ui| {
        ui.horizontal(|ui| {
            ui.checkbox(&mut tolerance.size, "Sizes differ by at most");
            ui.add_enabled_ui(tolerance.size, |ui| {
                draw_size_delta(ui, &mut tolerance.max_size_delta)
            });
        });
        ui.checkbox(
            &mut tolerance.same_size_and_time,
            "Same size and modification time",
        )
        .on_hover_text("Decides without reading the files");
        ui.horizontal(|ui| {
            ui.checkbox(&mut tolerance.likeness, "Likeness at least")
                .on_hover_text(
                    "Measured in the background; a pair stays different until it is measured",
                );
            ui.add_enabled(
                tolerance.likeness,
                egui::DragValue::new(&mut tolerance.min_likeness)
                    .range(0.0..=100.0)
                    .speed(0.1)
                    .suffix(" %"),
            );
        });
    });
}

fn draw_size_delta(ui: &mut egui::Ui, delta: &mut SizeDelta) {
    match delta {
        SizeDelta::Bytes(max) => ui.add(egui::DragValue::new(max).suffix(" bytes")),
        SizeDelta::Percent(max) => ui.add(
            egui::DragValue::new(max)
                .range(0.0..=100.0)
                .speed(0.1)
                .suffix(" %"),
        ),
    };
    let percent = matches!(delta, SizeDelta::Percent(_));
    if ui.selectable_label(!percent, "bytes").clicked() && percent {
        *delta = SizeDelta::Bytes(1024);
    }
    if ui.selectable_label(percent, "%").clicked() && !percent {
        *delta = SizeDelta::Percent(1.0);
    }
}

fn draw_filter_bar(ui: &mut egui::Ui, filter: &mut PathFilter, presets: &mut FilterPresets) {
    for field in [FilterField::Blacklist, FilterField::Whitelist] {
        toolbar_group(ui, |ui| {
            ui.label(field.label());
            draw_pattern_field(ui, filter, presets, field);
        });
    }
    toolbar_group(ui, |ui| {
        let has_text = *filter != PathFilter::default();
        if ui
            .add_enabled(has_text, egui::Button::new("Clear"))
            .clicked()
        {
            *filter = PathFilter::default();
            ui.ctx().request_repaint();
        }
        if filter.is_active() {
            ui.label(RichText::new("Filter active").color(ui.visuals().warn_fg_color));
        }
    });
}

fn draw_pattern_field(
    ui: &mut egui::Ui,
    filter: &mut PathFilter,
    presets: &mut FilterPresets,
    field: FilterField,
) {
    let mut text = field.patterns(filter).text().to_owned();
    let edit = egui::TextEdit::singleline(&mut text)
        .hint_text(field.hint())
        .desired_width(300.0);
    let mut new_text = ui.add(edit).changed().then(|| text.clone());
    let (builtins, user) = field.presets(presets);
    if let Some(picked) = presets_menu(ui, ("filter_presets", field), builtins, user, &text) {
        new_text = Some(picked);
    }
    if let Some(text) = new_text {
        field.set_text(filter, text);
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BLACKLIST_PRESETS, FilterField, FilterPresets, PaneView, PathDiffPane, WHITELIST_PRESETS,
    };
    use crate::folder::{fs_tree::FileSystemView, tree_cursor::TreeCursor};
    use std::{path::Path, sync::Arc};
    use tempfile::tempdir;
    use zdiff_folder::{filter::PathFilter, fs::FileSystemModel};

    const DIR: bool = true;
    const FILE: bool = false;

    fn load_view(root: &Path) -> FileSystemView {
        FileSystemView::new(Arc::new(FileSystemModel::new(root).unwrap()))
    }

    fn preset_names(field: FilterField, presets: &mut FilterPresets) -> Vec<String> {
        let (builtins, user) = field.presets(presets);
        user.list(builtins).map(|e| e.name.to_string()).collect()
    }

    #[test]
    fn every_filter_preset_matches_one_name_per_pattern_and_nothing_else() {
        use FilterField::{Blacklist, Whitelist};
        type Names = &'static [(&'static str, bool)];
        let samples: &[(FilterField, &str, Names, Names)] = &[
            (
                Blacklist,
                "No build dirs",
                &[
                    ("bin", DIR),
                    ("obj", DIR),
                    ("target", DIR),
                    ("Intermediate", DIR),
                    ("Binaries", DIR),
                    ("DerivedDataCache", DIR),
                    ("Saved", DIR),
                    (".vs", DIR),
                ],
                &[("target", FILE), ("src", DIR), ("Content", DIR)],
            ),
            (
                Blacklist,
                "No VCS",
                &[(".git", DIR), (".svn", DIR), (".hg", DIR)],
                &[(".git", FILE), (".gitignore", FILE), ("git", DIR)],
            ),
            (
                Blacklist,
                "No binaries",
                &[
                    ("a.exe", FILE),
                    ("a.dll", FILE),
                    ("a.pdb", FILE),
                    ("a.lib", FILE),
                    ("a.obj", FILE),
                    ("a.o", FILE),
                ],
                &[("a.rs", FILE), ("a.object", FILE), ("a.o.txt", FILE)],
            ),
            (
                Whitelist,
                "Text only",
                &[
                    ("a.txt", FILE),
                    ("a.md", FILE),
                    ("a.log", FILE),
                    ("a.json", FILE),
                    ("a.xml", FILE),
                    ("a.ini", FILE),
                    ("a.cfg", FILE),
                    ("a.yaml", FILE),
                    ("a.yml", FILE),
                    ("a.toml", FILE),
                    ("a.csv", FILE),
                ],
                &[("a.rs", FILE), ("a.png", FILE), ("txt", FILE)],
            ),
            (
                Whitelist,
                "Source",
                &[
                    ("a.rs", FILE),
                    ("a.c", FILE),
                    ("a.h", FILE),
                    ("a.cpp", FILE),
                    ("a.hpp", FILE),
                    ("a.cs", FILE),
                    ("a.py", FILE),
                    ("a.js", FILE),
                    ("a.ts", FILE),
                    ("a.hlsl", FILE),
                    ("a.usf", FILE),
                    ("a.ush", FILE),
                ],
                &[("a.txt", FILE), ("a.rs.bak", FILE)],
            ),
            (
                Whitelist,
                "Images",
                &[
                    ("a.png", FILE),
                    ("a.tga", FILE),
                    ("a.jpg", FILE),
                    ("a.jpeg", FILE),
                    ("a.bmp", FILE),
                    ("a.dds", FILE),
                    ("a.exr", FILE),
                    ("a.hdr", FILE),
                    ("a.psd", FILE),
                ],
                &[("a.txt", FILE), ("a.gif", FILE)],
            ),
            (
                Whitelist,
                "Unreal assets",
                &[("a.uasset", FILE), ("a.umap", FILE)],
                &[("a.uexp", FILE), ("a.ubulk", FILE)],
            ),
        ];

        let all = [
            (Blacklist, BLACKLIST_PRESETS),
            (Whitelist, WHITELIST_PRESETS),
        ];
        assert_eq!(
            samples.len(),
            BLACKLIST_PRESETS.len() + WHITELIST_PRESETS.len()
        );
        for (field, builtins) in all {
            for preset in builtins {
                let (_, _, matched, unmatched) = samples
                    .iter()
                    .find(|(f, name, ..)| *f == field && *name == preset.name)
                    .unwrap_or_else(|| panic!("no sample for {field:?} {}", preset.name));
                assert_eq!(
                    preset.text.split_whitespace().count(),
                    matched.len(),
                    "{}: one name per pattern",
                    preset.name
                );
                let mut filter = PathFilter::default();
                field.set_text(&mut filter, preset.text);
                let hides = |name: &str, is_dir: bool| !filter.keeps(name, is_dir);
                let blacklist = field == Blacklist;
                for &(name, is_dir) in *matched {
                    assert_eq!(hides(name, is_dir), blacklist, "{}: {name}", preset.name);
                }
                for &(name, is_dir) in *unmatched {
                    assert_eq!(hides(name, is_dir), !blacklist, "{}: {name}", preset.name);
                }
                if !blacklist {
                    assert!(!hides("src", DIR), "{}: folders stay", preset.name);
                }
            }
        }
    }

    #[test]
    fn blacklist_and_whitelist_presets_are_separate_stores() {
        let mut presets = FilterPresets::default();
        let (builtins, user) = FilterField::Blacklist.presets(&mut presets);
        user.save(builtins, "Mine", "*.tmp").unwrap();
        let (builtins, user) = FilterField::Whitelist.presets(&mut presets);
        user.save(builtins, "Shaders", "*.hlsl").unwrap();

        assert_eq!(
            preset_names(FilterField::Blacklist, &mut presets),
            ["No build dirs", "No VCS", "No binaries", "Mine"]
        );
        assert_eq!(
            preset_names(FilterField::Whitelist, &mut presets),
            ["Text only", "Source", "Images", "Unreal assets", "Shaders"]
        );
    }

    #[test]
    fn opening_another_folder_on_either_side_clears_the_cursor() {
        let (a, b, c) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
        let mut pane = PathDiffPane::new(None);
        pane.forget_cursor_of_other_roots(Some(&load_view(a.path())), Some(&load_view(b.path())));

        pane.cursor = TreeCursor::at("x");
        pane.forget_cursor_of_other_roots(Some(&load_view(a.path())), Some(&load_view(c.path())));
        assert_eq!(pane.cursor, TreeCursor::default(), "right side changed");

        pane.cursor = TreeCursor::at("x");
        pane.forget_cursor_of_other_roots(Some(&load_view(b.path())), Some(&load_view(c.path())));
        assert_eq!(pane.cursor, TreeCursor::default(), "left side changed");

        pane.cursor = TreeCursor::at("x");
        pane.forget_cursor_of_other_roots(Some(&load_view(b.path())), None);
        assert_eq!(pane.cursor, TreeCursor::default(), "right side closed");
    }

    #[test]
    fn rescanning_the_same_folders_keeps_the_cursor() {
        let (a, b) = (tempdir().unwrap(), tempdir().unwrap());
        let mut pane = PathDiffPane::new(None);
        pane.forget_cursor_of_other_roots(Some(&load_view(a.path())), Some(&load_view(b.path())));
        pane.cursor = TreeCursor::at("x");

        // New models of the same roots, as a rescan makes.
        pane.forget_cursor_of_other_roots(Some(&load_view(a.path())), Some(&load_view(b.path())));
        assert_eq!(pane.cursor, TreeCursor::at("x"));
    }

    #[test]
    fn a_pane_saved_before_the_map_opens_as_the_tree_and_the_map_view_is_kept() {
        let old: PathDiffPane = serde_json::from_str(r#"{"title":"Folder Diff"}"#).unwrap();
        assert_eq!(old.view, PaneView::Tree);

        let mut pane = PathDiffPane::new(None);
        pane.view = PaneView::Map;
        let saved = serde_json::to_string(&pane).unwrap();
        let restored: PathDiffPane = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.view, PaneView::Map);
    }
}
