use std::rc::Rc;

use eframe::egui;

use crate::folder::{
    fs_tree::{DiffState, VisibleRowTwoFolderDiff},
    roots::Side,
};

pub type OneSidedFiles = [Vec<String>; 2];

#[derive(Debug, Default)]
pub struct FilePairs {
    pairs: Vec<[String; 2]>,
    marked: Option<(Side, String)>,
    requests: Vec<PairEdit>,
    version: u64,
    one_sided_files: Rc<OneSidedFiles>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairEdit {
    Mark(Side, String),
    Pair([String; 2]),
    Unpair(String),
}

fn side_index(side: Side) -> usize {
    match side {
        Side::Folder1 => 0,
        Side::Folder2 => 1,
    }
}

fn other_side(side: Side) -> Side {
    match side {
        Side::Folder1 => Side::Folder2,
        Side::Folder2 => Side::Folder1,
    }
}

impl FilePairs {
    pub fn pairs(&self) -> &[[String; 2]] {
        &self.pairs
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn marked(&self) -> Option<(Side, &str)> {
        let (side, rel_path) = self.marked.as_ref()?;
        Some((*side, rel_path))
    }

    pub fn set_one_sided_files(&mut self, rows: &[VisibleRowTwoFolderDiff]) {
        self.one_sided_files = Rc::new(one_sided_files(rows));
    }

    pub fn one_sided_files(&self) -> Rc<OneSidedFiles> {
        self.one_sided_files.clone()
    }

    pub fn request(&mut self, edit: PairEdit) {
        self.requests.push(edit);
    }

    pub fn has_requests(&self) -> bool {
        !self.requests.is_empty()
    }

    pub fn apply_requests(&mut self) -> Vec<String> {
        let mut changed = Vec::new();
        for edit in std::mem::take(&mut self.requests) {
            match edit {
                PairEdit::Mark(side, rel_path) => self.marked = Some((side, rel_path)),
                PairEdit::Pair(pair) => {
                    self.pairs.retain(|kept| {
                        let replaced = kept[0] == pair[0] || kept[1] == pair[1];
                        if replaced {
                            changed.push(kept[0].clone());
                        }
                        !replaced
                    });
                    if let Some((side, rel_path)) = &self.marked
                        && *rel_path == pair[side_index(*side)]
                    {
                        self.marked = None;
                    }
                    changed.push(pair[0].clone());
                    self.pairs.push(pair);
                }
                PairEdit::Unpair(left) => {
                    self.pairs.retain(|kept| kept[0] != left);
                    changed.push(left);
                }
            }
        }
        if !changed.is_empty() {
            self.version += 1;
        }
        changed
    }

    pub fn clear(&mut self) {
        if !self.pairs.is_empty() {
            self.version += 1;
        }
        self.pairs.clear();
        self.marked = None;
        self.requests.clear();
    }
}

#[derive(Clone, Copy)]
pub struct Pairing<'a> {
    pub one_sided_files: &'a OneSidedFiles,
    pub marked: Option<(Side, &'a str)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PairMenu {
    pub mark: bool,
    pub pair_with_marked: Option<String>,
    pub unpair: bool,
}

fn alone_on(row: &VisibleRowTwoFolderDiff, side: Side) -> bool {
    let alone = match side {
        Side::Folder1 => matches!(row.diff_state, DiffState::OnlyInFirst(_)),
        Side::Folder2 => matches!(row.diff_state, DiffState::OnlyInSecond(_)),
    };
    alone && !row.is_dir
}

pub fn one_sided_files(rows: &[VisibleRowTwoFolderDiff]) -> OneSidedFiles {
    [Side::Folder1, Side::Folder2].map(|side| {
        rows.iter()
            .filter(|row| alone_on(row, side))
            .map(|row| row.rel_path.clone())
            .collect()
    })
}

pub(crate) fn file_name(rel_path: &str) -> &str {
    rel_path.rsplit_once('/').map_or(rel_path, |(_, name)| name)
}

pub fn pair_menu(entry: &VisibleRowTwoFolderDiff, clicked: Side, pairing: Pairing) -> PairMenu {
    if entry.manually_paired_with.is_some() {
        return PairMenu {
            unpair: true,
            ..PairMenu::default()
        };
    }
    if !alone_on(entry, clicked) {
        return PairMenu::default();
    }
    let other = other_side(clicked);
    let others = &pairing.one_sided_files[side_index(other)];
    let pair_with_marked = pairing
        .marked
        .filter(|&(side, marked)| side == other && others.iter().any(|rel_path| rel_path == marked))
        .map(|(_, marked)| marked.to_owned());
    PairMenu {
        mark: true,
        pair_with_marked,
        unpair: false,
    }
}

pub fn show_pair_menu(
    ui: &mut egui::Ui,
    menu: &PairMenu,
    clicked: Side,
    rel_path: &str,
) -> Option<PairEdit> {
    if *menu == PairMenu::default() {
        return None;
    }
    ui.separator();
    let mut edit = None;
    let pair_with = |other: &str| {
        let mut pair = [other.to_owned(), other.to_owned()];
        pair[side_index(clicked)] = rel_path.to_owned();
        PairEdit::Pair(pair)
    };
    if menu.unpair && ui.button("Unpair").clicked() {
        edit = Some(PairEdit::Unpair(rel_path.to_owned()));
    }
    if !menu.mark {
        return edit;
    }
    if let Some(marked) = &menu.pair_with_marked
        && ui
            .button(format!("Pair With {}", file_name(marked)))
            .on_hover_text(marked)
            .clicked()
    {
        edit = Some(pair_with(marked));
    }
    if ui
        .button("Mark for Pairing")
        .on_hover_text("Then right-click a one-sided file on the other side, in any folder")
        .clicked()
    {
        edit = Some(PairEdit::Mark(clicked, rel_path.to_owned()));
    }
    edit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(rel_path: &str, is_dir: bool, diff_state: DiffState) -> VisibleRowTwoFolderDiff {
        VisibleRowTwoFolderDiff {
            rel_path: rel_path.to_owned(),
            is_dir,
            depth: rel_path.matches('/').count() as u16 + 1,
            diff_state,
            file_kinds: [None, None],
            blueprints: [false, false],
            folder_likeness: None,
            manually_paired_with: None,
        }
    }

    fn left(rel_path: &str) -> VisibleRowTwoFolderDiff {
        row(rel_path, false, DiffState::OnlyInFirst(1))
    }

    fn right(rel_path: &str) -> VisibleRowTwoFolderDiff {
        row(rel_path, false, DiffState::OnlyInSecond(1))
    }

    fn menu_at(
        rows: &[VisibleRowTwoFolderDiff],
        rel_path: &str,
        clicked: Side,
        marked: Option<(Side, &str)>,
    ) -> PairMenu {
        let entry = rows.iter().find(|row| row.rel_path == rel_path).unwrap();
        let files = one_sided_files(rows);
        let pairing = Pairing {
            one_sided_files: &files,
            marked,
        };
        pair_menu(entry, clicked, pairing)
    }

    #[test]
    fn a_one_sided_file_on_either_side_offers_only_mark_for_pairing_while_nothing_is_marked() {
        let rows = [left("a.txt"), right("b.txt"), right("sub/c.txt")];
        let mark_only = PairMenu {
            mark: true,
            ..PairMenu::default()
        };

        assert_eq!(menu_at(&rows, "a.txt", Side::Folder1, None), mark_only);
        assert_eq!(menu_at(&rows, "sub/c.txt", Side::Folder2, None), mark_only);
    }

    #[test]
    fn a_file_marked_on_the_other_side_anywhere_is_offered_while_it_is_still_unpaired() {
        let rows = [left("a.txt"), right("deep/b.txt"), left("deep/c.txt")];

        let offered = |rel_path, clicked, marked| {
            menu_at(&rows, rel_path, clicked, Some(marked)).pair_with_marked
        };

        assert_eq!(
            offered("a.txt", Side::Folder1, (Side::Folder2, "deep/b.txt")),
            Some("deep/b.txt".to_owned())
        );
        assert_eq!(
            offered("deep/b.txt", Side::Folder2, (Side::Folder1, "a.txt")),
            Some("a.txt".to_owned())
        );
        assert_eq!(
            offered("a.txt", Side::Folder1, (Side::Folder1, "deep/c.txt")),
            None
        );
        assert_eq!(
            offered("a.txt", Side::Folder1, (Side::Folder2, "gone.txt")),
            None
        );
    }

    #[test]
    fn only_a_manually_paired_row_offers_unpair_and_other_rows_offer_nothing() {
        let mut paired = row("a.txt", false, DiffState::Same(1, 2));
        paired.manually_paired_with = Some("b.txt".to_owned());
        let rows = [
            paired,
            row("c.txt", false, DiffState::Different(1, 2)),
            row("d", true, DiffState::OnlyInFirst(1)),
            right("e.txt"),
        ];

        let unpair_only = PairMenu {
            unpair: true,
            ..PairMenu::default()
        };
        assert_eq!(menu_at(&rows, "a.txt", Side::Folder1, None), unpair_only);
        assert_eq!(menu_at(&rows, "a.txt", Side::Folder2, None), unpair_only);
        for rel_path in ["c.txt", "d"] {
            assert_eq!(
                menu_at(&rows, rel_path, Side::Folder1, None),
                PairMenu::default()
            );
        }
    }

    fn pair(left: &str, right: &str) -> PairEdit {
        PairEdit::Pair([left.to_owned(), right.to_owned()])
    }

    #[test]
    fn a_pairing_replaces_any_pairing_of_either_file_and_reports_the_changed_left_paths() {
        let mut pairs = FilePairs::default();
        pairs.request(pair("a", "x"));
        pairs.request(pair("b", "y"));
        assert_eq!(pairs.apply_requests(), ["a", "b"]);
        let version = pairs.version();

        pairs.request(pair("a", "y"));
        assert_eq!(pairs.apply_requests(), ["a", "b", "a"]);
        assert_eq!(pairs.pairs(), [["a".to_owned(), "y".to_owned()]]);
        assert!(pairs.version() > version);

        pairs.request(PairEdit::Unpair("a".to_owned()));
        assert_eq!(pairs.apply_requests(), ["a"]);
        assert!(pairs.pairs().is_empty());
    }

    #[test]
    fn pairing_the_marked_file_clears_the_mark_and_a_mark_alone_changes_no_pair() {
        let mut pairs = FilePairs::default();
        pairs.request(PairEdit::Mark(Side::Folder2, "x".to_owned()));
        assert!(pairs.apply_requests().is_empty());
        assert_eq!(pairs.version(), 0);
        assert_eq!(pairs.marked(), Some((Side::Folder2, "x")));

        pairs.request(pair("x", "y"));
        pairs.apply_requests();
        assert_eq!(pairs.marked(), Some((Side::Folder2, "x")));

        pairs.request(pair("a", "x"));
        pairs.apply_requests();
        assert_eq!(pairs.marked(), None);
    }
}
