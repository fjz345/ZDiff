use eframe::egui;

use crate::folder::{file_pairs::file_name, roots::Side};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub side: Side,
    pub rel_path: String,
}

#[derive(Debug, Clone, Default)]
pub struct ComparePicks {
    picks: Vec<Pick>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickEdit {
    Toggle(Pick),
    Clear,
    DiffPicked,
    DiffWith(Pick),
}

const MAX_PICKS: usize = 2;

impl ComparePicks {
    pub fn is_empty(&self) -> bool {
        self.picks.is_empty()
    }

    pub fn is_picked(&self, side: Side, rel_path: &str) -> bool {
        self.picks
            .iter()
            .any(|pick| pick.side == side && pick.rel_path == rel_path)
    }

    pub fn toggle(&mut self, pick: Pick) {
        if let Some(i) = self.picks.iter().position(|picked| *picked == pick) {
            self.picks.remove(i);
            return;
        }
        if self.picks.len() == MAX_PICKS {
            self.picks.remove(0);
        }
        self.picks.push(pick);
    }

    pub fn clear(&mut self) {
        self.picks.clear();
    }

    pub fn retain(&mut self, keep: impl FnMut(&Pick) -> bool) {
        self.picks.retain(keep);
    }

    fn diff_order(&self) -> Option<[usize; 2]> {
        match &self.picks[..] {
            [first, second] if (first.side, second.side) == (Side::Folder2, Side::Folder1) => {
                Some([1, 0])
            }
            [_, _] => Some([0, 1]),
            _ => None,
        }
    }

    pub fn pair(&self) -> Option<[Pick; 2]> {
        Some(self.diff_order()?.map(|i| self.picks[i].clone()))
    }

    pub fn diff_position(&self, side: Side, rel_path: &str) -> Option<usize> {
        self.diff_order()?.iter().position(|&i| {
            let pick = &self.picks[i];
            pick.side == side && pick.rel_path == rel_path
        })
    }

    pub fn apply(&mut self, edit: PickEdit) -> Option<[Pick; 2]> {
        match edit {
            PickEdit::Toggle(pick) => {
                self.toggle(pick);
                None
            }
            PickEdit::Clear => {
                self.clear();
                None
            }
            PickEdit::DiffPicked => self.pair(),
            PickEdit::DiffWith(other) => match &self.picks[..] {
                [picked] => ComparePicks {
                    picks: vec![picked.clone(), other],
                }
                .pair(),
                picks => {
                    log::warn!(
                        "Diff With needs exactly one picked file, not {}",
                        picks.len()
                    );
                    None
                }
            },
        }
    }

    pub fn status_text(
        &self,
        swapped: bool,
        diff_key: Option<&str>,
        pick_key: &str,
    ) -> Option<String> {
        let column = |position: usize| {
            let left = (position == 0) != swapped;
            if left { "left" } else { "right" }
        };
        let side_position = |side: Side| usize::from(side == Side::Folder2);
        let name = |pick: &Pick| file_name(&pick.rel_path).to_owned();
        match &self.picks[..] {
            [] => None,
            [pick] => Some(format!(
                "Picked: {} ({})    {pick_key} a second file to diff with it, Esc clears",
                name(pick),
                column(side_position(pick.side))
            )),
            _ => {
                let [left, right] = self.pair()?;
                let diff = diff_key.map_or_else(String::new, |key| format!("{key} diffs them, "));
                Some(format!(
                    "Picked: {} ({}) \u{2194} {} ({})    {diff}Esc clears",
                    name(&left),
                    column(0),
                    name(&right),
                    column(1)
                ))
            }
        }
    }

    pub fn rel_paths(&self) -> String {
        let lines: Vec<String> = self
            .picks
            .iter()
            .map(|pick| format!("{}: {}", pick.side, pick.rel_path))
            .collect();
        lines.join("\n")
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PickMenu {
    pub diff_picked: bool,
    pub diff_with: Option<String>,
    pub pick: bool,
    pub unpick: bool,
    pub clear: bool,
}

pub fn pick_menu(picks: &ComparePicks, clicked_file: Option<&Pick>) -> PickMenu {
    let picked = clicked_file.is_some_and(|clicked| picks.picks.contains(clicked));
    let diff_with = match (&picks.picks[..], clicked_file) {
        ([single], Some(_)) if !picked => Some(single.rel_path.clone()),
        _ => None,
    };
    PickMenu {
        diff_picked: picks.picks.len() == MAX_PICKS,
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
    if menu.diff_picked {
        let mut button = egui::Button::new("Diff Picked Files");
        if let Some(key) = diff_key {
            button = button.shortcut_text(key);
        }
        if ui.add(button).clicked() {
            edit = Some(PickEdit::DiffPicked);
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
        menu.pick.then_some("Pick for Diff")
    };
    if let Some(text) = toggle
        && ui
            .add(egui::Button::new(text).shortcut_text(pick_key_text(ui.ctx())))
            .on_hover_text("Pick two files, on either side or the same one, to diff them")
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
    fn a_third_pick_drops_the_oldest_and_picking_again_unpicks() {
        let mut picks = picked(&[left("a"), left("b"), right("c")]);
        assert!(!picks.is_picked(Side::Folder1, "a"));
        assert!(picks.is_picked(Side::Folder1, "b"));
        assert!(picks.is_picked(Side::Folder2, "c"));

        picks.toggle(left("b"));
        assert!(!picks.is_picked(Side::Folder1, "b"));
        assert_eq!(picks.pair(), None);

        picks.toggle(left("c"));
        assert!(picks.is_picked(Side::Folder1, "c") && picks.is_picked(Side::Folder2, "c"));
    }

    #[test]
    fn picks_on_both_sides_diff_left_against_right_and_on_one_side_in_pick_order() {
        let both_sides = [left("a"), right("b")];
        let swapped_order = picked(&[right("b"), left("a")]);
        assert_eq!(picked(&both_sides).pair(), Some(both_sides.clone()));
        assert_eq!(swapped_order.pair(), Some(both_sides));
        assert_eq!(swapped_order.diff_position(Side::Folder1, "a"), Some(0));
        assert_eq!(swapped_order.diff_position(Side::Folder2, "b"), Some(1));

        for side in [Side::Folder1, Side::Folder2] {
            let one_side = picked(&[pick(side, "z"), pick(side, "a")]);
            assert_eq!(one_side.pair(), Some([pick(side, "z"), pick(side, "a")]));
            assert_eq!(one_side.diff_position(side, "z"), Some(0));
        }
        assert_eq!(picked(&[left("a")]).diff_position(Side::Folder1, "a"), None);
    }

    #[test]
    fn diff_with_pairs_the_single_pick_with_the_clicked_file_without_picking_it() {
        let mut picks = picked(&[right("b")]);
        assert_eq!(
            picks.apply(PickEdit::DiffWith(left("a"))),
            Some([left("a"), right("b")])
        );
        assert_eq!(
            picks.apply(PickEdit::DiffWith(right("c"))),
            Some([right("b"), right("c")])
        );
        assert!(!picks.is_picked(Side::Folder1, "a"));

        picks.toggle(left("a"));
        assert_eq!(picks.apply(PickEdit::DiffWith(right("c"))), None);
        assert_eq!(
            picks.apply(PickEdit::DiffPicked),
            Some([left("a"), right("b")])
        );
        assert_eq!(picks.apply(PickEdit::Clear), None);
        assert!(picks.is_empty());
    }

    #[test]
    fn the_menu_offers_diff_with_only_on_another_file_while_one_is_picked() {
        let none = ComparePicks::default();
        assert_eq!(
            pick_menu(&none, Some(&left("a"))),
            PickMenu {
                pick: true,
                ..PickMenu::default()
            }
        );
        assert_eq!(pick_menu(&none, None), PickMenu::default());

        let one = picked(&[left("a")]);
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

        let two = picked(&[left("a"), left("b")]);
        assert_eq!(
            pick_menu(&two, Some(&right("c"))),
            PickMenu {
                diff_picked: true,
                pick: true,
                clear: true,
                ..PickMenu::default()
            }
        );
    }
}
