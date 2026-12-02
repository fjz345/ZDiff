use eframe::egui;

use crate::folder::{file_pairs::file_name, roots::Side};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub side: Side,
    pub rel_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickRole {
    Base,
    Source,
    Target,
}

impl PickRole {
    pub fn name(self) -> &'static str {
        match self {
            PickRole::Base => "Base",
            PickRole::Source => "Source",
            PickRole::Target => "Target",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickClick {
    Plain,
    Ctrl,
    CtrlAlt,
}

pub fn pick_click(modifiers: egui::Modifiers) -> Option<PickClick> {
    if modifiers.command_only() {
        Some(PickClick::Ctrl)
    } else if modifiers.matches_exact(egui::Modifiers::COMMAND | egui::Modifiers::ALT) {
        Some(PickClick::CtrlAlt)
    } else if modifiers.command {
        None
    } else {
        Some(PickClick::Plain)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ComparePicks {
    source: Option<Pick>,
    base: Option<Pick>,
    selected: Option<Pick>,
    folder: Option<Pick>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickEdit {
    Unpick(Pick),
    Clear,
    Open,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickOpen {
    Diff([Pick; 2]),
    Merge([Pick; 3]),
}

const SIDES: [Side; 2] = [Side::Folder1, Side::Folder2];

fn side_index(side: Side) -> usize {
    usize::from(side == Side::Folder2)
}

fn file_on(row_files: [Option<&str>; 2], side: usize) -> Option<Pick> {
    Some(Pick {
        side: SIDES[side],
        rel_path: row_files[side]?.to_owned(),
    })
}

fn is_in(pick: &Pick, row_files: [Option<&str>; 2]) -> bool {
    row_files[side_index(pick.side)] == Some(pick.rel_path.as_str())
}

impl ComparePicks {
    pub fn is_empty(&self) -> bool {
        self.source.is_none() && self.base.is_none()
    }

    fn outlines(&self) -> impl Iterator<Item = &Pick> {
        self.source.iter().chain(&self.base)
    }

    fn drop_outlines(&mut self, mut drop: impl FnMut(&Pick) -> bool) -> bool {
        let mut dropped = false;
        for outline in [&mut self.source, &mut self.base] {
            if outline.as_ref().is_some_and(&mut drop) {
                *outline = None;
                dropped = true;
            }
        }
        dropped
    }

    pub fn clear(&mut self) {
        self.source = None;
        self.base = None;
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Pick) -> bool) {
        self.drop_outlines(|pick| !keep(pick));
        self.selected = self.selected.take().filter(|pick| keep(pick));
    }

    fn source(&self) -> Option<&Pick> {
        self.source.as_ref()
    }

    fn base(&self) -> Option<&Pick> {
        self.base.as_ref()
    }

    fn target(&self) -> Option<&Pick> {
        self.selected.as_ref().filter(|_| self.source.is_some())
    }

    pub fn source_and_target(&self) -> Option<[&Pick; 2]> {
        Some([self.source()?, self.target()?])
    }

    pub fn select_folder(&mut self, side: usize, rel_path: &str) {
        self.folder = Some(Pick {
            side: SIDES[side],
            rel_path: rel_path.to_owned(),
        });
    }

    pub fn selected_side(
        &self,
        row_files: [Option<&str>; 2],
        row_folders: [Option<&str>; 2],
    ) -> Option<usize> {
        let file = self.selected.as_ref().filter(|file| is_in(file, row_files));
        let folder = self.folder.as_ref().filter(|folder| is_in(folder, row_folders));
        Some(side_index(file.or(folder)?.side))
    }

    fn selected_in(&self, row_files: [Option<&str>; 2]) -> Option<Pick> {
        let unpicked = |pick: &Pick| self.outlines().all(|outline| outline != pick);
        if let Some(selected) = self.selected.as_ref()
            && is_in(selected, row_files)
            && unpicked(selected)
        {
            return Some(selected.clone());
        }
        let first = self
            .source()
            .map_or(0, |source| usize::from(source.side == Side::Folder1));
        [first, 1 - first]
            .into_iter()
            .find_map(|side| file_on(row_files, side).filter(unpicked))
    }

    pub fn aim(&mut self, row_files: Option<[Option<&str>; 2]>) -> bool {
        let selected = row_files.and_then(|row_files| self.selected_in(row_files));
        let changed = selected != self.selected;
        self.selected = selected;
        changed && !self.is_empty()
    }

    pub fn click(&mut self, click: PickClick, side: usize, row_files: [Option<&str>; 2]) -> bool {
        let clicked = file_on(row_files, side).or_else(|| file_on(row_files, 1 - side));
        match click {
            PickClick::Plain => {
                if self.row_is_picked(row_files) {
                    return false;
                }
                self.clear();
                self.selected = clicked;
                self.folder = None;
                true
            }
            PickClick::Ctrl => {
                let Some(clicked) = clicked else {
                    return false;
                };
                match self.shown_role(side_index(clicked.side), row_files) {
                    Some((PickRole::Target, _)) => false,
                    Some((_, outline_side)) => {
                        let outline = file_on(row_files, outline_side);
                        self.drop_outlines(|pick| Some(pick) == outline.as_ref());
                        false
                    }
                    None if self.selected.as_ref() == Some(&clicked) => false,
                    None => {
                        if let Some(previous) = self.selected.replace(clicked) {
                            self.source = Some(previous);
                        }
                        true
                    }
                }
            }
            PickClick::CtrlAlt => {
                let Some(clicked) = clicked else {
                    return false;
                };
                match self.shown_role(side_index(clicked.side), row_files) {
                    Some((PickRole::Base, _)) => self.base = None,
                    Some(_) => {}
                    None if self.selected.as_ref() == Some(&clicked) => {}
                    None => self.base = Some(clicked),
                }
                false
            }
        }
    }

    pub fn unpick_row(&mut self, row_files: [Option<&str>; 2]) -> bool {
        self.drop_outlines(|pick| is_in(pick, row_files))
    }

    fn role_of(&self, side: usize, rel_path: &str) -> Option<PickRole> {
        let is = |pick: &Pick| pick.side == SIDES[side] && pick.rel_path == rel_path;
        if self.source().is_some_and(is) {
            Some(PickRole::Source)
        } else if self.base().is_some_and(is) {
            Some(PickRole::Base)
        } else if self.target().is_some_and(is) {
            Some(PickRole::Target)
        } else {
            None
        }
    }

    // A role spreads to the row's other side when it holds the same file and no role of its own.
    fn shown_role(&self, side: usize, row_files: [Option<&str>; 2]) -> Option<(PickRole, usize)> {
        if self.is_empty() {
            return None;
        }
        let file = row_files[side]?;
        [side, 1 - side]
            .into_iter()
            .filter(|&shown| row_files[shown] == Some(file))
            .find_map(|shown| Some((self.role_of(shown, file)?, shown)))
    }

    pub fn cell_role(&self, side: usize, row_files: [Option<&str>; 2]) -> Option<PickRole> {
        self.shown_role(side, row_files).map(|(role, _)| role)
    }

    pub fn outline_role(&self, side: usize, row_files: [Option<&str>; 2]) -> Option<PickRole> {
        self.cell_role(side, row_files)
            .filter(|role| *role != PickRole::Target)
    }

    pub fn row_is_picked(&self, row_files: [Option<&str>; 2]) -> bool {
        (0..2).any(|side| self.cell_role(side, row_files).is_some())
    }

    fn open_with(&self, target: Pick) -> Option<PickOpen> {
        let source = self.source.clone()?;
        Some(match self.base.clone() {
            Some(base) => PickOpen::Merge([base, source, target]),
            None => PickOpen::Diff([source, target]),
        })
    }

    pub fn open(&self) -> Option<PickOpen> {
        self.open_with(self.target()?.clone())
    }

    pub fn open_in(&self, row_files: [Option<&str>; 2]) -> Option<PickOpen> {
        if self.is_empty() {
            return None;
        }
        self.open_with(self.selected_in(row_files)?)
    }

    pub fn open_row(&self, row_files: [Option<&str>; 2]) -> Option<PickOpen> {
        if !self.row_is_picked(row_files) {
            return None;
        }
        self.open()
    }

    pub fn apply(&mut self, edit: PickEdit) -> Option<PickOpen> {
        match edit {
            PickEdit::Unpick(pick) => {
                self.drop_outlines(|outline| *outline == pick);
                None
            }
            PickEdit::Clear => {
                self.clear();
                None
            }
            PickEdit::Open => self.open(),
        }
    }

    pub fn status_text(&self, diff_key: Option<&str>, pick_key: &str) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let name = |pick: &Pick| file_name(&pick.rel_path).to_owned();
        let base = self.base().map(|base| format!("Base: {}", name(base)));
        let source = self.source().map(|source| format!("Source: {}", name(source)));
        let picked = base.into_iter().chain(source).collect::<Vec<_>>().join(", ");
        let verb = if self.base().is_some() { "merges" } else { "diffs" };
        Some(match self.target() {
            Some(target) => {
                let keys = diff_key.map_or_else(String::new, |key| format!(" or {key}"));
                format!(
                    "{picked} \u{2192} Target: {}    double-click{keys} {verb} them, Esc clears",
                    name(target)
                )
            }
            None => format!("{picked}    {pick_key} the Target file, Esc clears"),
        })
    }

    pub fn rel_paths(&self) -> String {
        let roles = self.base().map(|base| (PickRole::Base, base));
        let lines: Vec<String> = roles
            .into_iter()
            .chain(self.source().map(|source| (PickRole::Source, source)))
            .chain(self.target().map(|target| (PickRole::Target, target)))
            .map(|(role, pick)| format!("{}: {}: {}", role.name(), pick.side, pick.rel_path))
            .collect();
        lines.join("\n")
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PickMenu {
    pub open: Option<&'static str>,
    pub diff_left_with_right: bool,
    pub unpick: Option<Pick>,
    pub clear: bool,
}

pub fn pick_menu(picks: &ComparePicks, side: usize, row_files: [Option<&str>; 2]) -> PickMenu {
    let open = picks.open_row(row_files).map(|open| match open {
        PickOpen::Diff(_) => "Open Diff",
        PickOpen::Merge(_) => "Open Merge",
    });
    let target_row = picks.target().is_some_and(|target| is_in(target, row_files));
    let opens_this_rows_diff =
        picks.base().is_none() && picks.source().is_some_and(|source| is_in(source, row_files));
    PickMenu {
        open,
        diff_left_with_right: target_row
            && !opens_this_rows_diff
            && row_files.iter().all(Option::is_some),
        unpick: picks
            .shown_role(side, row_files)
            .filter(|(role, _)| *role != PickRole::Target)
            .and_then(|(_, outline_side)| file_on(row_files, outline_side)),
        clear: !picks.is_empty(),
    }
}

pub fn pick_key_text(ctx: &egui::Context) -> String {
    format!("{}+Click", ctx.format_modifiers(egui::Modifiers::COMMAND))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickOpenItem {
    Picks,
    LeftWithRight,
}

pub fn show_pick_open_items(
    ui: &mut egui::Ui,
    menu: &PickMenu,
    diff_key: Option<String>,
) -> Option<PickOpenItem> {
    let text = menu.open?;
    let mut item = None;
    let mut button = egui::Button::new(text);
    if let Some(key) = diff_key {
        button = button.shortcut_text(key);
    }
    if ui.add(button).clicked() {
        item = Some(PickOpenItem::Picks);
    }
    if menu.diff_left_with_right && ui.button("Diff Left With Right").clicked() {
        item = Some(PickOpenItem::LeftWithRight);
    }
    item
}

pub fn show_pick_menu(ui: &mut egui::Ui, menu: &PickMenu) -> Option<PickEdit> {
    if menu.unpick.is_none() && !menu.clear {
        return None;
    }
    ui.separator();
    let mut edit = None;
    if let Some(pick) = &menu.unpick
        && ui
            .add(egui::Button::new("Unpick").shortcut_text(pick_key_text(ui.ctx())))
            .clicked()
    {
        edit = Some(PickEdit::Unpick(pick.clone()));
    }
    if menu.clear
        && ui
            .add(egui::Button::new("Clear Picks").shortcut_text("Esc"))
            .clicked()
    {
        edit = Some(PickEdit::Clear);
    }
    edit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(side: Side, rel_path: &str) -> Pick {
        Pick {
            side,
            rel_path: rel_path.to_owned(),
        }
    }

    fn left(rel_path: &str) -> Pick {
        pick(Side::Folder1, rel_path)
    }

    fn right(rel_path: &str) -> Pick {
        pick(Side::Folder2, rel_path)
    }

    fn left_only(rel_path: &str) -> [Option<&str>; 2] {
        [Some(rel_path), None]
    }

    fn both(rel_path: &str) -> [Option<&str>; 2] {
        [Some(rel_path), Some(rel_path)]
    }

    const L: usize = 0;
    const R: usize = 1;

    fn chain(clicks: &[(usize, [Option<&str>; 2])]) -> ComparePicks {
        let mut picks = ComparePicks::default();
        let (first, rest) = clicks.split_first().expect("a first click");
        assert!(picks.click(PickClick::Plain, first.0, first.1));
        for &(side, row_files) in rest {
            assert!(picks.click(PickClick::Ctrl, side, row_files), "{row_files:?}");
        }
        picks
    }

    fn with_base(mut picks: ComparePicks, row_files: [Option<&str>; 2]) -> ComparePicks {
        assert!(!picks.click(PickClick::CtrlAlt, L, row_files), "{row_files:?}");
        picks
    }

    #[test]
    fn ctrl_picks_ctrl_alt_picks_the_base_and_other_ctrl_clicks_do_nothing() {
        use egui::Modifiers;
        assert_eq!(pick_click(Modifiers::NONE), Some(PickClick::Plain));
        assert_eq!(pick_click(Modifiers::SHIFT), Some(PickClick::Plain));
        assert_eq!(pick_click(Modifiers::COMMAND), Some(PickClick::Ctrl));
        assert_eq!(
            pick_click(Modifiers::COMMAND | Modifiers::ALT),
            Some(PickClick::CtrlAlt)
        );
        assert_eq!(pick_click(Modifiers::COMMAND | Modifiers::SHIFT), None);
        assert_eq!(
            pick_click(Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT),
            None
        );
    }

    #[test]
    fn a_click_selects_without_roles_and_a_ctrl_click_makes_it_the_source_and_the_new_file_the_target() {
        let mut picks = ComparePicks::default();
        assert!(picks.click(PickClick::Plain, L, left_only("Pink")));
        assert!(picks.is_empty());
        assert_eq!(picks.cell_role(L, left_only("Pink")), None);
        assert_eq!(picks.open(), None);

        assert!(picks.click(PickClick::Ctrl, L, left_only("Yellow")));
        assert_eq!(picks.cell_role(L, left_only("Pink")), Some(PickRole::Source));
        assert_eq!(picks.outline_role(L, left_only("Pink")), Some(PickRole::Source));
        assert_eq!(picks.cell_role(L, left_only("Yellow")), Some(PickRole::Target));
        assert_eq!(picks.outline_role(L, left_only("Yellow")), None);
        assert_eq!(
            picks.open(),
            Some(PickOpen::Diff([left("Pink"), left("Yellow")]))
        );
        for row in ["Pink", "Yellow"] {
            assert_eq!(picks.open_row(left_only(row)), picks.open(), "{row}");
        }
        assert_eq!(picks.open_row(left_only("other")), None);
    }

    #[test]
    fn repeated_ctrl_clicks_chain_the_target_into_the_source() {
        let mut picks = chain(&[(L, left_only("a")), (L, left_only("b"))]);
        assert!(picks.click(PickClick::Ctrl, R, [None, Some("c")]));
        assert_eq!(picks.cell_role(L, left_only("a")), None);
        assert_eq!(picks.open(), Some(PickOpen::Diff([left("b"), right("c")])));
    }

    #[test]
    fn a_plain_click_on_a_picked_row_keeps_the_picks_and_on_any_other_row_clears_them() {
        let mut picks = chain(&[(L, left_only("a")), (L, left_only("b"))]);
        let open = picks.open();
        for row in [left_only("a"), left_only("b")] {
            assert!(!picks.click(PickClick::Plain, L, row), "{row:?}");
            assert_eq!(picks.open(), open, "{row:?}");
        }

        assert!(picks.click(PickClick::Plain, R, both("c")));
        assert!(picks.is_empty());
        assert!(picks.click(PickClick::Ctrl, L, left_only("a")));
        assert_eq!(picks.open(), Some(PickOpen::Diff([right("c"), left("a")])));

        assert!(picks.click(PickClick::Plain, L, [None, None]));
        assert!(picks.is_empty());
        assert!(picks.click(PickClick::Ctrl, L, left_only("a")), "after a folder, it only selects");
        assert!(picks.is_empty());
    }

    #[test]
    fn a_ctrl_click_on_the_source_unpicks_it_and_on_the_target_a_folder_or_the_selection_does_nothing() {
        let mut picks = chain(&[(L, left_only("a")), (L, left_only("b"))]);
        assert!(!picks.click(PickClick::Ctrl, L, left_only("b")));
        assert!(!picks.click(PickClick::Ctrl, L, [None, None]));
        assert_eq!(picks.open(), Some(PickOpen::Diff([left("a"), left("b")])));

        assert!(!picks.click(PickClick::Ctrl, L, left_only("a")));
        assert!(picks.is_empty());
        assert_eq!(picks.open(), None);

        let mut selected = ComparePicks::default();
        selected.click(PickClick::Plain, L, left_only("a"));
        assert!(!selected.click(PickClick::Ctrl, L, left_only("a")));
        assert!(selected.is_empty());
    }

    #[test]
    fn a_pick_is_the_clicked_sides_file_else_the_rows_only_file() {
        let picks = chain(&[(R, both("a")), (R, [Some("b"), None])]);
        assert_eq!(picks.open(), Some(PickOpen::Diff([right("a"), left("b")])));

        let same_row = chain(&[(L, both("a")), (R, both("a"))]);
        assert_eq!(same_row.open(), Some(PickOpen::Diff([left("a"), right("a")])));
        assert_eq!(same_row.cell_role(L, both("a")), Some(PickRole::Source));
        assert_eq!(same_row.cell_role(R, both("a")), Some(PickRole::Target));
    }

    #[test]
    fn roles_show_on_every_side_of_a_picked_row_that_has_the_file() {
        let picks = chain(&[(R, both("a")), (L, both("b"))]);
        for side in [L, R] {
            assert_eq!(picks.cell_role(side, both("a")), Some(PickRole::Source));
            assert_eq!(picks.outline_role(side, both("a")), Some(PickRole::Source));
            assert_eq!(picks.cell_role(side, both("b")), Some(PickRole::Target));
        }
        assert_eq!(picks.cell_role(R, left_only("a")), None);
        let paired = [Some("renamed"), Some("a")];
        assert_eq!(picks.cell_role(R, paired), Some(PickRole::Source));
        assert_eq!(picks.cell_role(L, paired), None);
        assert_eq!(picks.outline_role(L, paired), None);
        assert!(picks.row_is_picked(paired));
    }

    #[test]
    fn a_selection_moved_by_keys_is_the_target_across_from_the_source_and_keeps_a_clicked_side() {
        let mut picks = chain(&[(L, both("a")), (L, both("b"))]);
        assert!(!picks.aim(Some(both("b"))), "the clicked side stays");
        assert_eq!(picks.open(), Some(PickOpen::Diff([left("a"), left("b")])));

        assert!(picks.aim(Some(both("c"))));
        assert_eq!(picks.open(), Some(PickOpen::Diff([left("a"), right("c")])));
        assert!(picks.aim(Some(both("a"))));
        assert_eq!(picks.open(), Some(PickOpen::Diff([left("a"), right("a")])));
        assert!(picks.aim(Some(left_only("a"))));
        assert_eq!(picks.open(), None, "the Source's own one-sided row");
        assert_eq!(
            picks.open_in([None, Some("d")]),
            Some(PickOpen::Diff([left("a"), right("d")]))
        );

        let mut unpicked = ComparePicks::default();
        assert!(!unpicked.aim(Some(both("c"))), "no Source, nothing shown changed");
        assert!(unpicked.click(PickClick::Ctrl, R, left_only("d")));
        assert_eq!(unpicked.open(), Some(PickOpen::Diff([left("c"), left("d")])));
    }

    #[test]
    fn a_ctrl_alt_click_picks_the_base_of_a_merge_and_on_the_base_again_unpicks_it() {
        let mut picks = with_base(chain(&[(L, left_only("a")), (L, left_only("b"))]), left_only("x"));
        assert_eq!(picks.cell_role(L, left_only("x")), Some(PickRole::Base));
        assert_eq!(picks.outline_role(L, left_only("x")), Some(PickRole::Base));
        assert_eq!(picks.cell_role(L, left_only("a")), Some(PickRole::Source));
        assert_eq!(picks.cell_role(L, left_only("b")), Some(PickRole::Target));
        let merge = Some(PickOpen::Merge([left("x"), left("a"), left("b")]));
        assert_eq!(picks.apply(PickEdit::Open), merge);
        assert_eq!(picks.open_in(left_only("b")), merge);
        for row in ["x", "a", "b"] {
            assert_eq!(picks.open_row(left_only(row)), merge, "{row}");
        }

        assert!(picks.click(PickClick::Ctrl, L, left_only("c")));
        assert_eq!(
            picks.open(),
            Some(PickOpen::Merge([left("x"), left("b"), left("c")]))
        );
        assert!(!picks.click(PickClick::CtrlAlt, L, left_only("y")));
        assert_eq!(
            picks.open(),
            Some(PickOpen::Merge([left("y"), left("b"), left("c")]))
        );

        assert!(!picks.click(PickClick::CtrlAlt, L, left_only("y")));
        assert_eq!(picks.cell_role(L, left_only("y")), None);
        assert_eq!(picks.open(), Some(PickOpen::Diff([left("b"), left("c")])));
    }

    #[test]
    fn a_ctrl_alt_click_on_the_source_the_target_the_selection_or_a_folder_does_nothing() {
        let mut picks = chain(&[(L, both("a")), (L, left_only("b"))]);
        for (side, row) in [(L, both("a")), (R, both("a")), (L, left_only("b")), (L, [None, None])] {
            assert!(!picks.click(PickClick::CtrlAlt, side, row), "{side} {row:?}");
            assert_eq!(
                picks.open(),
                Some(PickOpen::Diff([left("a"), left("b")])),
                "{side} {row:?}"
            );
        }

        let mut selected = ComparePicks::default();
        selected.click(PickClick::Plain, L, left_only("a"));
        assert!(!selected.click(PickClick::CtrlAlt, L, left_only("a")));
        assert!(selected.is_empty());
        assert!(selected.click(PickClick::Ctrl, L, left_only("b")));
        assert_eq!(selected.open(), Some(PickOpen::Diff([left("a"), left("b")])));
    }

    #[test]
    fn a_base_without_a_source_is_shown_but_opens_nothing_and_its_row_keeps_it_on_a_click() {
        let mut picks = ComparePicks::default();
        picks.click(PickClick::Plain, L, left_only("a"));
        let mut picks = with_base(picks, left_only("x"));
        assert!(!picks.is_empty());
        assert_eq!(picks.cell_role(L, left_only("x")), Some(PickRole::Base));
        assert_eq!(picks.cell_role(L, left_only("a")), None, "no Target without a Source");
        assert_eq!(picks.open(), None);
        for row in [left_only("x"), left_only("a")] {
            assert_eq!(picks.open_row(row), None, "{row:?}");
            assert_eq!(picks.open_in(row), None, "{row:?}");
        }

        assert!(!picks.click(PickClick::Plain, L, left_only("x")));
        assert!(picks.click(PickClick::Ctrl, L, left_only("b")));
        assert_eq!(
            picks.open(),
            Some(PickOpen::Merge([left("x"), left("a"), left("b")]))
        );
    }

    #[test]
    fn a_plain_click_elsewhere_esc_and_a_rescan_drop_the_base_too() {
        let picked = || with_base(chain(&[(L, left_only("a")), (L, left_only("b"))]), left_only("x"));
        let mut picks = picked();
        assert!(picks.click(PickClick::Plain, L, left_only("c")));
        assert!(picks.is_empty());

        let mut picks = picked();
        picks.apply(PickEdit::Clear);
        assert!(picks.is_empty());

        let mut picks = picked();
        picks.retain(|pick| pick.rel_path != "x");
        assert_eq!(picks.open(), Some(PickOpen::Diff([left("a"), left("b")])));
    }

    #[test]
    fn edits_unpick_an_outline_clear_the_picks_and_open_them() {
        let mut picks = chain(&[(L, left_only("a")), (L, left_only("b"))]);
        assert_eq!(
            picks.apply(PickEdit::Open),
            Some(PickOpen::Diff([left("a"), left("b")]))
        );
        assert_eq!(picks.apply(PickEdit::Unpick(left("a"))), None);
        assert!(picks.is_empty());

        let mut picks = chain(&[(L, left_only("a")), (L, left_only("b"))]);
        assert_eq!(picks.apply(PickEdit::Clear), None);
        assert!(picks.is_empty());
        assert_eq!(picks.apply(PickEdit::Open), None);
        assert!(picks.click(PickClick::Ctrl, L, left_only("c")), "the selection stays");
        assert_eq!(picks.open(), Some(PickOpen::Diff([left("b"), left("c")])));
    }

    #[test]
    fn unpicking_a_row_drops_every_outline_in_it() {
        let mut picks = ComparePicks::default();
        picks.click(PickClick::Plain, L, both("x"));
        picks.click(PickClick::CtrlAlt, R, both("x"));
        picks.click(PickClick::Ctrl, L, left_only("y"));
        assert_eq!(
            picks.open(),
            Some(PickOpen::Merge([right("x"), left("x"), left("y")]))
        );
        assert!(picks.unpick_row(both("x")));
        assert!(picks.is_empty());
        assert!(!picks.unpick_row(both("x")));
    }

    #[test]
    fn a_rescan_drops_the_picks_and_the_selection_whose_files_are_gone() {
        let mut picks = chain(&[(L, left_only("a")), (L, left_only("b"))]);
        picks.retain(|pick| pick.rel_path != "b");
        assert!(!picks.is_empty());
        assert_eq!(picks.open(), None);
        picks.retain(|pick| pick.rel_path != "a");
        assert!(picks.is_empty());
    }

    #[test]
    fn a_picked_rows_menu_opens_the_picks_and_the_target_row_also_diffs_left_with_right() {
        let picks = chain(&[(L, left_only("a")), (L, both("b"))]);
        assert_eq!(
            pick_menu(&picks, R, both("b")),
            PickMenu {
                open: Some("Open Diff"),
                diff_left_with_right: true,
                clear: true,
                ..PickMenu::default()
            }
        );
        assert_eq!(
            pick_menu(&picks, L, left_only("a")),
            PickMenu {
                open: Some("Open Diff"),
                unpick: Some(left("a")),
                clear: true,
                ..PickMenu::default()
            }
        );
        assert_eq!(
            pick_menu(&picks, L, both("c")),
            PickMenu {
                clear: true,
                ..PickMenu::default()
            }
        );
        assert_eq!(
            pick_menu(&ComparePicks::default(), L, both("c")),
            PickMenu::default()
        );

        let same_row = chain(&[(L, both("a")), (R, both("a"))]);
        let menu = pick_menu(&same_row, R, both("a"));
        assert!(!menu.diff_left_with_right, "that is the Open Diff");
        assert_eq!(menu.unpick, None);
        assert_eq!(pick_menu(&same_row, L, both("a")).unpick, Some(left("a")));
        let same_row_merge = with_base(same_row, left_only("x"));
        let menu = pick_menu(&same_row_merge, R, both("a"));
        assert_eq!(menu.open, Some("Open Merge"));
        assert!(menu.diff_left_with_right);

        let merge = with_base(chain(&[(L, left_only("b")), (L, left_only("c"))]), left_only("a"));
        let menu = pick_menu(&merge, L, left_only("a"));
        assert_eq!(menu.open, Some("Open Merge"));
        assert_eq!(menu.unpick, Some(left("a")));
        assert_eq!(pick_menu(&merge, L, left_only("c")).open, Some("Open Merge"));
    }
}
