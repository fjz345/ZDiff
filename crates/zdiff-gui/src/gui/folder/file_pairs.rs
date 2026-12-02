use std::rc::Rc;

use eframe::egui;

use crate::folder::{
    compare_picks::{ComparePicks, Pick},
    fs_tree::{DiffState, VisibleRowTwoFolderDiff},
    roots::Side,
};

pub type OneSidedFiles = [Vec<String>; 2];

#[derive(Debug, Default)]
pub struct FilePairs {
    pairs: Vec<[String; 2]>,
    requests: Vec<PairEdit>,
    version: u64,
    one_sided_files: Rc<OneSidedFiles>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairEdit {
    Pair([String; 2]),
    Unpair(String),
}

fn side_index(side: Side) -> usize {
    match side {
        Side::Folder1 => 0,
        Side::Folder2 => 1,
    }
}

impl FilePairs {
    pub fn pairs(&self) -> &[[String; 2]] {
        &self.pairs
    }

    pub fn version(&self) -> u64 {
        self.version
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
                PairEdit::Pair(pair) => {
                    self.pairs.retain(|kept| {
                        let replaced = kept[0] == pair[0] || kept[1] == pair[1];
                        if replaced {
                            changed.push(kept[0].clone());
                        }
                        !replaced
                    });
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
        self.requests.clear();
    }
}

#[derive(Clone, Copy)]
pub struct Pairing<'a> {
    pub one_sided_files: &'a OneSidedFiles,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PairMenu {
    pub pair_picks: Option<[String; 2]>,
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

fn picked_pair(picks: &ComparePicks, one_sided_files: &OneSidedFiles) -> Option<[String; 2]> {
    let [source, target] = picks.source_and_target()?;
    let one_sided = |pick: &Pick| one_sided_files[side_index(pick.side)].contains(&pick.rel_path);
    if source.side == target.side || !one_sided(source) || !one_sided(target) {
        return None;
    }
    let mut pair = [source, target].map(|pick| pick.rel_path.clone());
    if source.side == Side::Folder2 {
        pair.reverse();
    }
    Some(pair)
}

pub fn pair_menu(
    entry: &VisibleRowTwoFolderDiff,
    row_files: [Option<&str>; 2],
    pairing: Pairing,
    picks: Option<&ComparePicks>,
) -> PairMenu {
    if entry.manually_paired_with.is_some() {
        return PairMenu {
            unpair: true,
            ..PairMenu::default()
        };
    }
    PairMenu {
        pair_picks: picks
            .filter(|picks| picks.row_is_picked(row_files))
            .and_then(|picks| picked_pair(picks, pairing.one_sided_files)),
        unpair: false,
    }
}

pub fn show_pair_menu(ui: &mut egui::Ui, menu: &PairMenu, rel_path: &str) -> Option<PairEdit> {
    if *menu == PairMenu::default() {
        return None;
    }
    ui.separator();
    let mut edit = None;
    if menu.unpair && ui.button("Unpair").clicked() {
        edit = Some(PairEdit::Unpair(rel_path.to_owned()));
    }
    if let Some(pair) = &menu.pair_picks
        && ui
            .button("Pair Source With Target")
            .on_hover_text("Shows and compares them as one row until Unpair")
            .clicked()
    {
        edit = Some(PairEdit::Pair(pair.clone()));
    }
    edit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::compare_picks::PickClick;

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

    fn find<'a>(rows: &'a [VisibleRowTwoFolderDiff], rel_path: &str) -> &'a VisibleRowTwoFolderDiff {
        rows.iter().find(|row| row.rel_path == rel_path).unwrap()
    }

    fn files_of(row: &VisibleRowTwoFolderDiff) -> [Option<&str>; 2] {
        let path = Some(row.rel_path.as_str());
        match row.diff_state {
            DiffState::OnlyInFirst(_) => [path, None],
            DiffState::OnlyInSecond(_) => [None, path],
            _ => [path, row.manually_paired_with.as_deref().or(path)],
        }
    }

    fn picked(rows: &[VisibleRowTwoFolderDiff], [source, target]: [(Side, &str); 2]) -> ComparePicks {
        let mut picks = ComparePicks::default();
        for (click, (side, rel_path)) in [(PickClick::Plain, source), (PickClick::Ctrl, target)] {
            picks.click(click, side_index(side), files_of(find(rows, rel_path)));
        }
        picks
    }

    fn menu_at(
        rows: &[VisibleRowTwoFolderDiff],
        rel_path: &str,
        picks: Option<&ComparePicks>,
    ) -> PairMenu {
        let entry = find(rows, rel_path);
        let files = one_sided_files(rows);
        let pairing = Pairing {
            one_sided_files: &files,
        };
        pair_menu(entry, files_of(entry), pairing, picks)
    }

    #[test]
    fn a_one_sided_source_and_target_on_opposite_sides_offer_their_pair_on_both_picked_rows_only() {
        let rows = [left("a.txt"), right("deep/b.txt"), right("c.txt")];
        let pair = Some(["a.txt".to_owned(), "deep/b.txt".to_owned()]);
        let a = (Side::Folder1, "a.txt");
        let b = (Side::Folder2, "deep/b.txt");

        for [source, target] in [[a, b], [b, a]] {
            let picks = picked(&rows, [source, target]);
            for (_, rel_path) in [source, target] {
                assert_eq!(
                    menu_at(&rows, rel_path, Some(&picks)).pair_picks,
                    pair,
                    "{source:?} {rel_path}"
                );
            }
            assert_eq!(menu_at(&rows, "c.txt", Some(&picks)), PairMenu::default());
        }
    }

    #[test]
    fn picks_on_one_side_or_on_a_two_sided_file_or_without_a_target_offer_no_pair() {
        let rows = [
            left("a.txt"),
            left("b.txt"),
            row("c.txt", false, DiffState::Different(1, 2)),
            right("d.txt"),
        ];
        let one_side = [(Side::Folder1, "a.txt"), (Side::Folder1, "b.txt")];
        let two_sided_target = [(Side::Folder1, "a.txt"), (Side::Folder2, "c.txt")];
        let two_sided_source = [(Side::Folder1, "c.txt"), (Side::Folder2, "d.txt")];

        for picks in [one_side, two_sided_target, two_sided_source] {
            let [(_, source), (_, target)] = picks;
            let picks = picked(&rows, picks);
            for rel_path in [source, target] {
                assert_eq!(menu_at(&rows, rel_path, Some(&picks)), PairMenu::default(), "{rel_path}");
            }
        }
        let mut no_target = picked(&rows, [(Side::Folder1, "a.txt"), (Side::Folder2, "d.txt")]);
        no_target.aim(None);
        assert_eq!(menu_at(&rows, "a.txt", Some(&no_target)), PairMenu::default());
        assert_eq!(menu_at(&rows, "a.txt", None), PairMenu::default());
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
        assert_eq!(menu_at(&rows, "a.txt", None), unpair_only);
        for rel_path in ["c.txt", "d"] {
            assert_eq!(menu_at(&rows, rel_path, None), PairMenu::default());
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
}
