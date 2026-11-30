use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};

use crate::folder::{
    fs_tree::{DiffState, VisibleRowTwoFolderDiff},
    tree_sort::{TreeSort, sort_file_list, sort_two_folder_rows},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateClass {
    Equal,
    Changed,
    OnlyFirst,
    OnlySecond,
}

impl StateClass {
    pub const ALL: [StateClass; 4] = [
        StateClass::Equal,
        StateClass::Changed,
        StateClass::OnlyFirst,
        StateClass::OnlySecond,
    ];

    pub fn of(state: &DiffState) -> Self {
        match state {
            DiffState::Same(..) | DiffState::Similar(..) => StateClass::Equal,
            DiffState::Different(..) | DiffState::Pending(..) => StateClass::Changed,
            DiffState::OnlyInFirst(..) => StateClass::OnlyFirst,
            DiffState::OnlyInSecond(..) => StateClass::OnlySecond,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateSet {
    equal: bool,
    changed: bool,
    only_first: bool,
    only_second: bool,
}

impl StateSet {
    pub const ALL: Self = Self {
        equal: true,
        changed: true,
        only_first: true,
        only_second: true,
    };
    pub const DIFF: Self = Self {
        equal: false,
        ..Self::ALL
    };
    pub const PAIRED: Self = Self {
        only_first: false,
        only_second: false,
        ..Self::ALL
    };
    pub const EQUAL: Self = Self {
        changed: false,
        ..Self::PAIRED
    };
    pub const PRESETS: [(Self, &'static str); 4] = [
        (Self::ALL, "All"),
        (Self::DIFF, "Diff"),
        (Self::PAIRED, "=≠"),
        (Self::EQUAL, "="),
    ];

    pub fn shows(self, class: StateClass) -> bool {
        match class {
            StateClass::Equal => self.equal,
            StateClass::Changed => self.changed,
            StateClass::OnlyFirst => self.only_first,
            StateClass::OnlySecond => self.only_second,
        }
    }

    pub fn can_toggle(self, class: StateClass) -> bool {
        StateClass::ALL
            .into_iter()
            .any(|other| other != class && self.shows(other))
    }

    pub fn toggled(self, class: StateClass) -> Self {
        if !self.can_toggle(class) {
            return self;
        }
        let mut set = self;
        let shown = match class {
            StateClass::Equal => &mut set.equal,
            StateClass::Changed => &mut set.changed,
            StateClass::OnlyFirst => &mut set.only_first,
            StateClass::OnlySecond => &mut set.only_second,
        };
        *shown = !*shown;
        set
    }

    pub fn next(self) -> Self {
        let presets = Self::PRESETS.map(|(set, _)| set);
        presets
            .iter()
            .position(|&preset| preset == self)
            .map_or(Self::ALL, |i| presets[(i + 1) % presets.len()])
    }

    pub fn label(self) -> &'static str {
        Self::PRESETS
            .into_iter()
            .find(|&(preset, _)| preset == self)
            .map_or("Custom", |(_, name)| name)
    }

    fn is_empty(self) -> bool {
        StateClass::ALL.into_iter().all(|class| !self.shows(class))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiffFilter {
    #[serde(alias = "diff_only", deserialize_with = "deserialize_states")]
    pub states: StateSet,
    /// Only applies when `states` filters.
    pub show_parents: bool,
}

impl Default for DiffFilter {
    fn default() -> Self {
        Self {
            states: StateSet::ALL,
            show_parents: true,
        }
    }
}

/// Also reads the `diff_only` bool and the preset names saved before the set existed.
fn deserialize_states<'de, D: Deserializer<'de>>(deserializer: D) -> Result<StateSet, D::Error> {
    #[derive(Deserialize)]
    enum Preset {
        All,
        Diff,
        Equal,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        DiffOnly(bool),
        Preset(Preset),
        States(StateSet),
    }
    let states = match Saved::deserialize(deserializer)? {
        Saved::DiffOnly(true) | Saved::Preset(Preset::Diff) => StateSet::DIFF,
        Saved::DiffOnly(false) | Saved::Preset(Preset::All) => StateSet::ALL,
        Saved::Preset(Preset::Equal) => StateSet::EQUAL,
        Saved::States(states) => states,
    };
    Ok(if states.is_empty() {
        StateSet::ALL
    } else {
        states
    })
}

impl DiffFilter {
    pub fn filters(self) -> bool {
        self.states != StateSet::ALL
    }

    pub fn lists_files(self) -> bool {
        self.filters() && !self.show_parents
    }

    /// The rows show no hierarchy, so folding doesn't apply.
    pub fn is_flat(self, sort: TreeSort) -> bool {
        sort.flat || self.lists_files()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DuplicatesFilter {
    pub duplicates_only: bool,
    /// Only applies with `duplicates_only`.
    pub show_parents: bool,
    pub hash_column: bool,
}

impl Default for DuplicatesFilter {
    fn default() -> Self {
        Self {
            duplicates_only: false,
            show_parents: true,
            hash_column: false,
        }
    }
}

impl DuplicatesFilter {
    pub fn diff_filter(self) -> DiffFilter {
        DiffFilter {
            states: if self.duplicates_only {
                StateSet::DIFF
            } else {
                StateSet::ALL
            },
            show_parents: self.show_parents,
        }
    }
}

/// The root row is always kept: the tree sort hangs every row under it and the header shows its
/// state.
pub fn filter_diff_rows(
    rows: Vec<VisibleRowTwoFolderDiff>,
    filter: DiffFilter,
) -> Vec<VisibleRowTwoFolderDiff> {
    filter_rows(rows, filter, |row| {
        !is_differing_folder_pair(row) && filter.states.shows(StateClass::of(&row.diff_state))
    })
}

/// Its state aggregates entries the filter may hide, so only the entries kept below it show it.
fn is_differing_folder_pair(row: &VisibleRowTwoFolderDiff) -> bool {
    let folder_on_each_side = row.is_dir && row.file_kinds == [None, None];
    folder_on_each_side
        && matches!(
            row.diff_state,
            DiffState::Different(..) | DiffState::Pending(..)
        )
}

/// `filter_diff_rows` with `keep` deciding which rows are kept.
pub fn filter_rows(
    mut rows: Vec<VisibleRowTwoFolderDiff>,
    filter: DiffFilter,
    keep: impl Fn(&VisibleRowTwoFolderDiff) -> bool,
) -> Vec<VisibleRowTwoFolderDiff> {
    if !filter.filters() {
        return rows;
    }
    if filter.lists_files() {
        rows.retain(|row| row.rel_path.is_empty() || (!row.is_dir && keep(row)));
        return rows;
    }
    let mut ancestors: HashSet<String> = HashSet::new();
    for row in rows.iter().filter(|row| keep(row)) {
        let mut path = row.rel_path.as_str();
        while let Some((parent, _)) = path.rsplit_once('/') {
            if !ancestors.insert(parent.to_owned()) {
                break;
            }
            path = parent;
        }
    }
    rows.retain(|row| row.rel_path.is_empty() || keep(row) || ancestors.contains(&row.rel_path));
    rows
}

pub fn arrange_two_folder_rows(
    rows: Vec<VisibleRowTwoFolderDiff>,
    filter: DiffFilter,
    sort: TreeSort,
) -> Vec<VisibleRowTwoFolderDiff> {
    let _scope = zcommon_ui::frame_stats::scope("Arrange rows (state filter, sort)");
    let rows = filter_diff_rows(rows, filter);
    if filter.lists_files() {
        sort_file_list(rows, sort)
    } else {
        sort_two_folder_rows(rows, sort)
    }
}

#[cfg(test)]
mod tests {
    use super::{DiffFilter, StateClass, StateSet, arrange_two_folder_rows, filter_diff_rows};
    use crate::folder::fs_tree::{DiffState, VisibleRowTwoFolderDiff};
    use crate::folder::tree_sort::{SortKey, TreeSort};

    fn row(rel_path: &str, is_dir: bool, diff_state: DiffState) -> VisibleRowTwoFolderDiff {
        VisibleRowTwoFolderDiff {
            rel_path: rel_path.to_owned(),
            is_dir,
            depth: rel_path.split('/').filter(|c| !c.is_empty()).count() as _,
            diff_state,
            file_kinds: [None, None],
            blueprints: [false, false],
            folder_likeness: None,
            manually_paired_with: None,
        }
    }

    fn rows() -> Vec<VisibleRowTwoFolderDiff> {
        vec![
            row("", true, DiffState::Different(0, 0)),
            row("a", true, DiffState::Different(0, 0)),
            row("a/same.txt", false, DiffState::Same(0, 0)),
            row("a/x", true, DiffState::Different(0, 0)),
            row("a/x/b.txt", false, DiffState::Different(0, 0)),
            row("added", true, DiffState::OnlyInSecond(0)),
            row("added/new.txt", false, DiffState::OnlyInSecond(0)),
            row("c.txt", false, DiffState::Different(0, 0)),
            row("empty_removed", true, DiffState::OnlyInFirst(0)),
            row("equal", true, DiffState::Same(0, 0)),
            row("equal/deep", true, DiffState::Same(0, 0)),
            row("equal/deep/e.txt", false, DiffState::Same(0, 0)),
            row("pending.txt", false, DiffState::Pending(0, 0)),
            row("removed.txt", false, DiffState::OnlyInFirst(0)),
            row("same.txt", false, DiffState::Same(0, 0)),
        ]
    }

    fn paths(rows: &[VisibleRowTwoFolderDiff]) -> Vec<&str> {
        rows.iter().map(|r| r.rel_path.as_str()).collect()
    }

    const DIFF_ONLY: DiffFilter = DiffFilter {
        states: StateSet::DIFF,
        show_parents: true,
    };
    const FILE_LIST: DiffFilter = DiffFilter {
        states: StateSet::DIFF,
        show_parents: false,
    };
    const EQUAL: DiffFilter = DiffFilter {
        states: StateSet::EQUAL,
        show_parents: true,
    };
    const EQUAL_FILE_LIST: DiffFilter = DiffFilter {
        states: StateSet::EQUAL,
        show_parents: false,
    };

    const PAIRED: DiffFilter = DiffFilter {
        states: StateSet::PAIRED,
        show_parents: true,
    };

    fn with_a_folder_that_differs_only_by_an_added_file() -> Vec<VisibleRowTwoFolderDiff> {
        let mut rows = rows();
        rows.push(row("only_added", true, DiffState::Different(0, 0)));
        rows.push(row("only_added/new.txt", false, DiffState::OnlyInSecond(0)));
        rows.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        rows
    }

    fn only(class: StateClass) -> StateSet {
        StateClass::ALL
            .into_iter()
            .filter(|&other| other != class)
            .fold(StateSet::ALL, StateSet::toggled)
    }

    #[test]
    fn the_state_presets_cycle_all_diff_paired_equal_and_a_custom_set_goes_to_all() {
        assert_eq!(StateSet::ALL.next(), StateSet::DIFF);
        assert_eq!(StateSet::DIFF.next(), StateSet::PAIRED);
        assert_eq!(StateSet::PAIRED.next(), StateSet::EQUAL);
        assert_eq!(StateSet::EQUAL.next(), StateSet::ALL);
        assert_eq!(only(StateClass::OnlyFirst).next(), StateSet::ALL);
    }

    #[test]
    fn the_last_shown_state_cannot_be_hidden() {
        let equal = StateSet::EQUAL;
        assert!(!equal.can_toggle(StateClass::Equal));
        assert_eq!(equal.toggled(StateClass::Equal), equal);
        assert!(equal.can_toggle(StateClass::Changed));
        assert_eq!(equal.toggled(StateClass::Changed), StateSet::PAIRED);
        assert_eq!(StateSet::PAIRED.toggled(StateClass::Changed), equal);
    }

    #[test]
    fn paired_hides_one_sided_entries_and_folders_that_differ_only_by_them() {
        assert_eq!(
            paths(&filter_diff_rows(
                with_a_folder_that_differs_only_by_an_added_file(),
                PAIRED
            )),
            [
                "",
                "a",
                "a/same.txt",
                "a/x",
                "a/x/b.txt",
                "c.txt",
                "equal",
                "equal/deep",
                "equal/deep/e.txt",
                "pending.txt",
                "same.txt",
            ]
        );
    }

    #[test]
    fn paired_without_parents_lists_only_equal_and_changed_files() {
        let paired_file_list = DiffFilter {
            show_parents: false,
            ..PAIRED
        };
        assert_eq!(
            paths(&filter_diff_rows(
                with_a_folder_that_differs_only_by_an_added_file(),
                paired_file_list
            )),
            [
                "",
                "a/same.txt",
                "a/x/b.txt",
                "c.txt",
                "equal/deep/e.txt",
                "pending.txt",
                "same.txt",
            ]
        );
    }

    #[test]
    fn a_single_one_sided_class_keeps_its_entries_and_the_folders_above_them() {
        let rows = with_a_folder_that_differs_only_by_an_added_file;
        let showing = |class| DiffFilter {
            states: only(class),
            show_parents: true,
        };
        assert_eq!(
            paths(&filter_diff_rows(rows(), showing(StateClass::OnlyFirst))),
            ["", "empty_removed", "removed.txt"]
        );
        assert_eq!(
            paths(&filter_diff_rows(rows(), showing(StateClass::OnlySecond))),
            [
                "",
                "added",
                "added/new.txt",
                "only_added",
                "only_added/new.txt"
            ]
        );
    }

    #[test]
    fn equal_with_parents_keeps_same_rows_and_their_ancestors() {
        assert_eq!(
            paths(&filter_diff_rows(rows(), EQUAL)),
            [
                "",
                "a",
                "a/same.txt",
                "equal",
                "equal/deep",
                "equal/deep/e.txt",
                "same.txt",
            ]
        );
    }

    #[test]
    fn equal_without_parents_lists_only_equal_files_and_the_root() {
        assert_eq!(
            paths(&filter_diff_rows(rows(), EQUAL_FILE_LIST)),
            ["", "a/same.txt", "equal/deep/e.txt", "same.txt"]
        );
    }

    #[test]
    fn without_diff_only_every_row_is_kept_whatever_show_parents_says() {
        let all = paths(&rows()).len();
        for show_parents in [true, false] {
            let filter = DiffFilter {
                states: StateSet::ALL,
                show_parents,
            };
            assert_eq!(filter_diff_rows(rows(), filter).len(), all);
        }
    }

    #[test]
    fn diff_only_with_parents_keeps_differing_rows_and_their_ancestors() {
        assert_eq!(
            paths(&filter_diff_rows(rows(), DIFF_ONLY)),
            [
                "",
                "a",
                "a/x",
                "a/x/b.txt",
                "added",
                "added/new.txt",
                "c.txt",
                "empty_removed",
                "pending.txt",
                "removed.txt",
            ]
        );
    }

    #[test]
    fn diff_only_hides_equal_subtrees() {
        let shown = filter_diff_rows(rows(), DIFF_ONLY);
        assert!(
            shown
                .iter()
                .all(|r| !matches!(r.diff_state, DiffState::Same(..)))
        );
        assert!(!paths(&shown).iter().any(|p| p.starts_with("equal")));
    }

    #[test]
    fn diff_only_keeps_one_sided_entries() {
        let shown = filter_diff_rows(rows(), DIFF_ONLY);
        for one_sided in ["added", "added/new.txt", "empty_removed", "removed.txt"] {
            assert!(paths(&shown).contains(&one_sided), "{one_sided}");
        }
        let listed = filter_diff_rows(rows(), FILE_LIST);
        for one_sided in ["added/new.txt", "removed.txt"] {
            assert!(paths(&listed).contains(&one_sided), "{one_sided}");
        }
    }

    #[test]
    fn diff_only_without_parents_lists_only_differing_files_and_the_root() {
        assert_eq!(
            paths(&filter_diff_rows(rows(), FILE_LIST)),
            [
                "",
                "a/x/b.txt",
                "added/new.txt",
                "c.txt",
                "pending.txt",
                "removed.txt",
            ]
        );
    }

    #[test]
    fn the_root_row_is_kept_when_everything_is_same() {
        let equal = || {
            vec![
                row("", true, DiffState::Same(0, 0)),
                row("a.txt", false, DiffState::Same(0, 0)),
            ]
        };
        assert_eq!(paths(&filter_diff_rows(equal(), DIFF_ONLY)), [""]);
        assert_eq!(paths(&filter_diff_rows(equal(), FILE_LIST)), [""]);
    }

    #[test]
    fn a_differing_row_under_a_same_folder_keeps_the_folder() {
        let rows = vec![
            row("", true, DiffState::Same(0, 0)),
            row("a", true, DiffState::Same(0, 0)),
            row("a/b.txt", false, DiffState::Different(0, 0)),
        ];
        assert_eq!(
            paths(&arrange_two_folder_rows(
                rows,
                DIFF_ONLY,
                TreeSort::default()
            )),
            ["", "a", "a/b.txt"]
        );
    }

    #[test]
    fn diff_only_hides_similar_rows_and_similar_folders() {
        let rows = || {
            vec![
                row("", true, DiffState::Different(0, 0)),
                row("near", true, DiffState::Similar(0, 0)),
                row("near/a.txt", false, DiffState::Similar(0, 0)),
                row("near/b.txt", false, DiffState::Same(0, 0)),
                row("near.txt", false, DiffState::Similar(0, 0)),
                row("far.txt", false, DiffState::Different(0, 0)),
            ]
        };
        assert_eq!(paths(&filter_diff_rows(rows(), DIFF_ONLY)), ["", "far.txt"]);
        assert_eq!(paths(&filter_diff_rows(rows(), FILE_LIST)), ["", "far.txt"]);
        assert_eq!(
            paths(&filter_diff_rows(rows(), EQUAL)),
            ["", "near", "near/a.txt", "near/b.txt", "near.txt"]
        );
    }

    #[test]
    fn the_file_list_is_sorted_by_the_active_key_with_the_root_first() {
        let name_asc = TreeSort::default();
        assert_eq!(
            paths(&arrange_two_folder_rows(rows(), FILE_LIST, name_asc)),
            [
                "",
                "a/x/b.txt",
                "c.txt",
                "added/new.txt",
                "pending.txt",
                "removed.txt",
            ]
        );
        let name_desc = name_asc.clicked(SortKey::Name);
        assert_eq!(
            paths(&arrange_two_folder_rows(rows(), FILE_LIST, name_desc)),
            [
                "",
                "removed.txt",
                "pending.txt",
                "added/new.txt",
                "c.txt",
                "a/x/b.txt",
            ]
        );
        let state_asc = name_asc.clicked(SortKey::State);
        assert_eq!(
            paths(&arrange_two_folder_rows(rows(), FILE_LIST, state_asc)),
            [
                "",
                "a/x/b.txt",
                "c.txt",
                "removed.txt",
                "added/new.txt",
                "pending.txt",
            ]
        );
    }

    #[test]
    fn the_file_list_ignores_flat() {
        let flat = TreeSort {
            flat: true,
            ..TreeSort::default()
        };
        assert_eq!(
            arrange_two_folder_rows(rows(), FILE_LIST, flat),
            arrange_two_folder_rows(rows(), FILE_LIST, TreeSort::default())
        );
    }

    #[test]
    fn diff_only_with_parents_sorts_as_a_tree() {
        assert_eq!(
            paths(&arrange_two_folder_rows(
                rows(),
                DIFF_ONLY,
                TreeSort::default()
            )),
            [
                "",
                "a",
                "a/x",
                "a/x/b.txt",
                "added",
                "added/new.txt",
                "empty_removed",
                "c.txt",
                "pending.txt",
                "removed.txt",
            ]
        );
    }

    #[test]
    fn only_the_file_list_and_flat_hide_the_hierarchy() {
        let tree = TreeSort::default();
        let flat = TreeSort { flat: true, ..tree };
        let no_diff_only_no_parents = DiffFilter {
            states: StateSet::ALL,
            show_parents: false,
        };
        assert!(!DiffFilter::default().is_flat(tree));
        assert!(!DIFF_ONLY.is_flat(tree));
        assert!(!no_diff_only_no_parents.is_flat(tree));
        assert!(FILE_LIST.is_flat(tree));
        assert!(EQUAL_FILE_LIST.is_flat(tree));
        assert!(DiffFilter::default().is_flat(flat));
    }
}
