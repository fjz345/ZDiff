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

#[derive(Debug, Clone, Default)]
pub struct ComparePicks {
    outlines: Vec<Pick>,
    target: Option<Pick>,
    three_way: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickEdit {
    Toggle(Pick),
    Clear,
    OpenTarget,
    DiffWith(Pick),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickOpen {
    Diff([Pick; 2]),
    Merge([Pick; 3]),
}

const SIDES: [Side; 2] = [Side::Folder1, Side::Folder2];

impl ComparePicks {
    pub fn is_empty(&self) -> bool {
        self.outlines.is_empty()
    }

    pub fn is_picked(&self, side: Side, rel_path: &str) -> bool {
        self.outlines
            .iter()
            .any(|pick| pick.side == side && pick.rel_path == rel_path)
    }

    pub fn set_three_way(&mut self, three_way: bool) {
        self.three_way = three_way;
        if !three_way && self.outlines.len() > 1 {
            self.outlines.drain(..self.outlines.len() - 1);
        }
    }

    pub fn toggle(&mut self, pick: Pick) {
        self.target = None;
        if let Some(i) = self.outlines.iter().position(|picked| *picked == pick) {
            self.outlines.remove(i);
            return;
        }
        let max_outlines = if self.three_way { 2 } else { 1 };
        if self.outlines.len() == max_outlines {
            self.outlines.remove(0);
        }
        self.outlines.push(pick);
    }

    pub fn clear(&mut self) {
        self.outlines.clear();
        self.target = None;
    }

    pub fn retain(&mut self, keep: impl FnMut(&Pick) -> bool) {
        self.outlines.retain(keep);
        self.target = None;
    }

    fn source(&self) -> Option<&Pick> {
        self.outlines.last()
    }

    fn base(&self) -> Option<&Pick> {
        match &self.outlines[..] {
            [base, _] => Some(base),
            _ => None,
        }
    }

    fn target_in(&self, row_files: [Option<&str>; 2]) -> Option<Pick> {
        let source = self.source()?;
        let across = usize::from(source.side == Side::Folder1);
        [across, 1 - across].into_iter().find_map(|side| {
            let pick = Pick {
                side: SIDES[side],
                rel_path: row_files[side]?.to_owned(),
            };
            (!self.outlines.contains(&pick)).then_some(pick)
        })
    }

    pub fn aim(&mut self, row_files: Option<[Option<&str>; 2]>) -> bool {
        let target = row_files.and_then(|row_files| self.target_in(row_files));
        let changed = target != self.target;
        self.target = target;
        changed
    }

    fn open_with(&self, target: Pick) -> Option<PickOpen> {
        match &self.outlines[..] {
            [source] => Some(PickOpen::Diff([source.clone(), target])),
            [base, source] => Some(PickOpen::Merge([base.clone(), source.clone(), target])),
            _ => None,
        }
    }

    pub fn open(&self) -> Option<PickOpen> {
        self.open_with(self.target.clone()?)
    }

    pub fn open_in(&self, row_files: [Option<&str>; 2]) -> Option<PickOpen> {
        self.open_with(self.target_in(row_files)?)
    }

    pub fn role(&self, side: Side, rel_path: &str) -> Option<PickRole> {
        let is = |pick: &Pick| pick.side == side && pick.rel_path == rel_path;
        if self.source().is_some_and(is) {
            Some(PickRole::Source)
        } else if self.base().is_some_and(is) {
            Some(PickRole::Base)
        } else if self.target.as_ref().is_some_and(is) {
            Some(PickRole::Target)
        } else {
            None
        }
    }

    pub fn apply(&mut self, edit: PickEdit) -> Option<PickOpen> {
        match edit {
            PickEdit::Toggle(pick) => {
                self.toggle(pick);
                None
            }
            PickEdit::Clear => {
                self.clear();
                None
            }
            PickEdit::OpenTarget => self.open(),
            PickEdit::DiffWith(other) => match self.source() {
                Some(source) => Some(PickOpen::Diff([source.clone(), other])),
                None => {
                    log::warn!("Diff With needs a picked Source file");
                    None
                }
            },
        }
    }

    pub fn status_text(&self, diff_key: Option<&str>) -> Option<String> {
        let name = |pick: &Pick| file_name(&pick.rel_path).to_owned();
        let source = name(self.source()?);
        let base = self
            .base()
            .map_or_else(String::new, |base| format!("Base: {}, ", name(base)));
        let verb = if self.base().is_some() { "merges" } else { "diffs" };
        Some(match &self.target {
            Some(target) => {
                let open = diff_key.map_or_else(String::new, |key| format!("{key} {verb} them, "));
                format!(
                    "{base}Source: {source} \u{2192} Target: {}    {open}Esc clears",
                    name(target)
                )
            }
            None => {
                let press = diff_key.map_or_else(String::new, |key| format!(" and press {key}"));
                format!("{base}Source: {source}    select the Target file{press}, Esc clears")
            }
        })
    }

    pub fn rel_paths(&self) -> String {
        let roles = self.base().map(|base| (PickRole::Base, base));
        let lines: Vec<String> = roles
            .into_iter()
            .chain(self.source().map(|source| (PickRole::Source, source)))
            .chain(self.target.as_ref().map(|target| (PickRole::Target, target)))
            .map(|(role, pick)| format!("{}: {}: {}", role.name(), pick.side, pick.rel_path))
            .collect();
        lines.join("\n")
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PickMenu {
    pub diff_target: bool,
    pub merge_target: bool,
    pub diff_with: Option<String>,
    pub pick: bool,
    pub unpick: bool,
    pub clear: bool,
}

pub fn pick_menu(picks: &ComparePicks, clicked_file: Option<&Pick>) -> PickMenu {
    let picked = clicked_file.is_some_and(|clicked| picks.outlines.contains(clicked));
    let open = picks.open();
    let diffs_target = clicked_file.is_some()
        && clicked_file == picks.target.as_ref()
        && matches!(open, Some(PickOpen::Diff(_)));
    let diff_with = match (picks.source(), clicked_file) {
        (Some(source), Some(_)) if !picked && !diffs_target => Some(source.rel_path.clone()),
        _ => None,
    };
    PickMenu {
        diff_target: matches!(open, Some(PickOpen::Diff(_))),
        merge_target: matches!(open, Some(PickOpen::Merge(_))),
        diff_with,
        pick: clicked_file.is_some() && !picked,
        unpick: picked,
        clear: !picks.is_empty(),
    }
}

pub fn pick_key_text(ctx: &egui::Context) -> String {
    format!("{}+Click", ctx.format_modifiers(egui::Modifiers::COMMAND))
}

pub fn show_pick_menu(
    ui: &mut egui::Ui,
    menu: &PickMenu,
    clicked_file: Option<&Pick>,
    diff_key: Option<String>,
) -> Option<PickEdit> {
    if *menu == PickMenu::default() {
        return None;
    }
    ui.separator();
    let mut edit = None;
    let clicked = || {
        clicked_file
            .expect("the menu offers file items only for a clicked file")
            .clone()
    };
    let open_target = if menu.merge_target {
        Some("Merge Base, Source and Target")
    } else {
        menu.diff_target.then_some("Diff Source With Target")
    };
    if let Some(text) = open_target {
        let mut button = egui::Button::new(text);
        if let Some(key) = diff_key {
            button = button.shortcut_text(key);
        }
        if ui.add(button).clicked() {
            edit = Some(PickEdit::OpenTarget);
        }
    }
    if let Some(picked) = &menu.diff_with
        && ui
            .button(format!("Diff With {}", file_name(picked)))
            .on_hover_text(picked)
            .clicked()
    {
        edit = Some(PickEdit::DiffWith(clicked()));
    }
    let toggle = if menu.unpick {
        Some("Unpick")
    } else {
        menu.pick.then_some("Pick as Source")
    };
    if let Some(text) = toggle
        && ui
            .add(egui::Button::new(text).shortcut_text(pick_key_text(ui.ctx())))
            .on_hover_text(
                "The outlined file is the diff's Source (left), \
                 the selected row's file its Target (right); \
                 with Options > Three-way Picks, the earlier of two outlines is the merge's Base",
            )
            .clicked()
    {
        edit = Some(PickEdit::Toggle(clicked()));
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

    fn picked(picks: &[Pick]) -> ComparePicks {
        let mut compare_picks = ComparePicks::default();
        for pick in picks {
            compare_picks.toggle(pick.clone());
        }
        compare_picks
    }

    #[test]
    fn one_file_is_outlined_at_a_time_and_ctrl_clicking_it_again_unpicks() {
        let mut picks = picked(&[left("a"), right("b")]);
        assert!(!picks.is_picked(Side::Folder1, "a"));
        assert!(picks.is_picked(Side::Folder2, "b"));

        picks.toggle(right("b"));
        assert!(picks.is_empty());
    }

    fn three_way(picks: &[Pick]) -> ComparePicks {
        let mut compare_picks = ComparePicks::default();
        compare_picks.set_three_way(true);
        for pick in picks {
            compare_picks.toggle(pick.clone());
        }
        compare_picks
    }

    #[test]
    fn with_three_way_picks_two_files_are_outlined_and_a_third_drops_the_oldest() {
        let mut picks = three_way(&[left("a"), right("b")]);
        assert!(picks.is_picked(Side::Folder1, "a") && picks.is_picked(Side::Folder2, "b"));

        picks.toggle(left("c"));
        assert!(!picks.is_picked(Side::Folder1, "a"));
        assert!(picks.is_picked(Side::Folder2, "b") && picks.is_picked(Side::Folder1, "c"));

        picks.toggle(right("b"));
        assert_eq!(picks.role(Side::Folder1, "c"), Some(PickRole::Source));
    }

    #[test]
    fn with_three_way_picks_the_first_outline_is_the_base_and_the_second_the_source() {
        let mut picks = three_way(&[left("a"), right("a")]);
        assert_eq!(picks.role(Side::Folder1, "a"), Some(PickRole::Base));
        assert_eq!(picks.role(Side::Folder2, "a"), Some(PickRole::Source));
        assert!(picks.aim(Some([Some("b"), None])));
        assert_eq!(picks.role(Side::Folder1, "b"), Some(PickRole::Target));
        assert_eq!(
            picks.apply(PickEdit::OpenTarget),
            Some(PickOpen::Merge([left("a"), right("a"), left("b")]))
        );
        assert_eq!(
            picks.open_in([None, Some("c")]),
            Some(PickOpen::Merge([left("a"), right("a"), right("c")]))
        );
        assert_eq!(
            picks.apply(PickEdit::DiffWith(right("c"))),
            Some(PickOpen::Diff([right("a"), right("c")]))
        );

        let one = three_way(&[left("a")]);
        assert_eq!(
            one.open_in([Some("b"), Some("b")]),
            Some(PickOpen::Diff([left("a"), right("b")]))
        );
    }

    #[test]
    fn the_target_is_never_an_outlined_file() {
        let picks = three_way(&[left("a"), right("b")]);
        assert_eq!(picks.target_in([Some("a"), None]), None);
        assert_eq!(picks.target_in([Some("a"), Some("a")]), Some(right("a")));
        assert_eq!(picks.target_in([Some("b"), Some("b")]), Some(left("b")));
        assert_eq!(picks.open_in([Some("a"), None]), None);
    }

    #[test]
    fn turning_three_way_picks_off_keeps_only_the_newest_outline_as_the_source() {
        let mut picks = three_way(&[left("a"), right("b")]);
        picks.aim(Some([Some("c"), None]));
        picks.set_three_way(false);
        assert!(!picks.is_picked(Side::Folder1, "a"));
        assert_eq!(picks.role(Side::Folder2, "b"), Some(PickRole::Source));
        assert_eq!(
            picks.apply(PickEdit::OpenTarget),
            Some(PickOpen::Diff([right("b"), left("c")]))
        );

        picks.toggle(left("a"));
        assert!(!picks.is_picked(Side::Folder2, "b"), "one outline again");
    }

    #[test]
    fn the_target_is_the_selected_rows_file_across_from_the_source_else_its_other_file() {
        let target = |source: &ComparePicks, row_files| source.target_in(row_files);
        let on_left = picked(&[left("a")]);
        assert_eq!(target(&on_left, [Some("b"), Some("b")]), Some(right("b")));
        assert_eq!(target(&on_left, [Some("b"), None]), Some(left("b")));
        assert_eq!(target(&on_left, [None, Some("c")]), Some(right("c")));
        assert_eq!(target(&on_left, [Some("x"), Some("y")]), Some(right("y")));
        assert_eq!(target(&on_left, [Some("a"), Some("a")]), Some(right("a")));
        assert_eq!(target(&on_left, [Some("a"), None]), None);
        assert_eq!(target(&on_left, [None, None]), None);

        let on_right = picked(&[right("a")]);
        assert_eq!(target(&on_right, [Some("b"), Some("b")]), Some(left("b")));
        assert_eq!(target(&on_right, [None, Some("b")]), Some(right("b")));
        assert_eq!(target(&on_right, [Some("a"), Some("a")]), Some(left("a")));

        assert_eq!(target(&ComparePicks::default(), [Some("b"), Some("b")]), None);
    }

    #[test]
    fn the_diff_is_the_source_left_against_the_target_right_whichever_columns_they_are_in() {
        let mut picks = picked(&[right("a")]);
        assert_eq!(
            picks.open_in([Some("b"), Some("b")]),
            Some(PickOpen::Diff([right("a"), left("b")]))
        );
        assert_eq!(picks.apply(PickEdit::OpenTarget), None, "nothing aimed at yet");

        picks.aim(Some([Some("b"), None]));
        assert_eq!(
            picks.apply(PickEdit::OpenTarget),
            Some(PickOpen::Diff([right("a"), left("b")]))
        );
        assert_eq!(
            picks.apply(PickEdit::DiffWith(right("c"))),
            Some(PickOpen::Diff([right("a"), right("c")]))
        );
        assert!(!picks.is_picked(Side::Folder2, "c"));

        assert_eq!(picks.apply(PickEdit::Clear), None);
        assert!(picks.is_empty());
        assert_eq!(picks.apply(PickEdit::DiffWith(right("c"))), None);
        assert_eq!(picks.apply(PickEdit::OpenTarget), None);
    }

    #[test]
    fn the_outline_is_the_source_and_the_aimed_file_the_target_until_the_outline_changes() {
        let mut picks = picked(&[left("a")]);
        assert!(picks.aim(Some([Some("b"), Some("b")])));
        assert!(!picks.aim(Some([Some("b"), Some("b")])));
        assert_eq!(picks.role(Side::Folder1, "a"), Some(PickRole::Source));
        assert_eq!(picks.role(Side::Folder2, "b"), Some(PickRole::Target));
        assert_eq!(picks.role(Side::Folder1, "b"), None);

        picks.toggle(right("b"));
        assert_eq!(picks.role(Side::Folder2, "b"), Some(PickRole::Source));
        assert_eq!(picks.open(), None);
        assert!(picks.aim(Some([Some("b"), Some("b")])));
        assert_eq!(picks.role(Side::Folder1, "b"), Some(PickRole::Target));

        assert!(picks.aim(None));
        assert_eq!(picks.open(), None);
        picks.aim(Some([Some("b"), Some("b")]));
        picks.clear();
        assert_eq!(picks.role(Side::Folder1, "b"), None);
    }

    #[test]
    fn the_menu_offers_diff_with_on_another_file_and_diff_source_with_target_once_aimed() {
        let none = ComparePicks::default();
        assert_eq!(
            pick_menu(&none, Some(&left("a"))),
            PickMenu {
                pick: true,
                ..PickMenu::default()
            }
        );
        assert_eq!(pick_menu(&none, None), PickMenu::default());

        let mut one = picked(&[left("a")]);
        assert_eq!(
            pick_menu(&one, Some(&right("a"))),
            PickMenu {
                diff_with: Some("a".to_owned()),
                pick: true,
                clear: true,
                ..PickMenu::default()
            }
        );
        assert_eq!(
            pick_menu(&one, Some(&left("a"))),
            PickMenu {
                unpick: true,
                clear: true,
                ..PickMenu::default()
            }
        );
        assert_eq!(
            pick_menu(&one, None),
            PickMenu {
                clear: true,
                ..PickMenu::default()
            }
        );

        one.aim(Some([Some("b"), Some("b")]));
        assert_eq!(
            pick_menu(&one, Some(&right("b"))),
            PickMenu {
                diff_target: true,
                pick: true,
                clear: true,
                ..PickMenu::default()
            }
        );
        assert_eq!(
            pick_menu(&one, Some(&left("b"))),
            PickMenu {
                diff_target: true,
                diff_with: Some("a".to_owned()),
                pick: true,
                clear: true,
                ..PickMenu::default()
            }
        );
    }

    #[test]
    fn with_two_outlines_the_menu_merges_instead_of_diffing_and_unpicks_the_base() {
        let mut two = three_way(&[left("a"), left("b")]);
        assert_eq!(
            pick_menu(&two, Some(&left("a"))),
            PickMenu {
                unpick: true,
                clear: true,
                ..PickMenu::default()
            }
        );

        two.aim(Some([Some("c"), None]));
        for clicked in [right("d"), left("c")] {
            assert_eq!(
                pick_menu(&two, Some(&clicked)),
                PickMenu {
                    merge_target: true,
                    diff_with: Some("b".to_owned()),
                    pick: true,
                    clear: true,
                    ..PickMenu::default()
                },
                "{clicked:?}"
            );
        }
    }
}
