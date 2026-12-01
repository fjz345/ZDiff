use super::*;

pub(in crate::ui_egui) struct BlockBand<'a> {
    pub(in crate::ui_egui) block: &'a RowBlock,
    pub(in crate::ui_egui) shown_rows: usize,
    pub(in crate::ui_egui) any_revealed: bool,
    pub(in crate::ui_egui) hovered: bool,
    pub(in crate::ui_egui) request: &'a mut BlockRequest,
}

type BlockRequest = Option<(usize, BlockToggle)>;

const BUTTON_GAP: f32 = 6.0;
const BUTTON_PADDING: egui::Vec2 = egui::vec2(5.0, 1.0);
const BAND_TEXT: egui::Color32 = egui::Color32::from_gray(130);

fn offered<const N: usize>(
    actions: [(bool, BlockToggle); N],
) -> impl Iterator<Item = BlockToggle> {
    actions
        .into_iter()
        .filter_map(|(offered, toggle)| offered.then_some(toggle))
}

pub(super) fn block_actions(block: &RowBlock, shown_rows: usize) -> Vec<BlockToggle> {
    let [down, up] = block.steps(shown_rows);
    offered([(down, BlockToggle::ExpandDown), (up, BlockToggle::ExpandUp)])
        .chain(band_actions(block))
        .collect()
}

fn band_actions(block: &RowBlock) -> Vec<BlockToggle> {
    offered([
        (!block.expanded(), BlockToggle::ExpandToScope),
        (!block.expanded(), BlockToggle::Expand),
        (block.revealed(), BlockToggle::Collapse),
    ])
    .collect()
}

pub(super) fn block_action_text(toggle: BlockToggle, block: &RowBlock) -> (String, String) {
    match toggle {
        BlockToggle::ExpandDown => (
            format!("{EXPAND_STEP} below"),
            format!("Show the next {EXPAND_STEP} hidden lines below the change above"),
        ),
        BlockToggle::ExpandUp => (
            format!("{EXPAND_STEP} above"),
            format!("Show the last {EXPAND_STEP} hidden lines above the change below"),
        ),
        BlockToggle::ExpandToScope => (
            "Scope".to_owned(),
            "Expand up to the signature of the scope the change below is in; again for each outer scope"
                .to_owned(),
        ),
        BlockToggle::Expand => (
            "All".to_owned(),
            format!("Expand all {}", hidden_lines_label(block.hidden)),
        ),
        BlockToggle::Collapse => (
            "Collapse".to_owned(),
            match block.total() {
                1 => "Collapse 1 line".to_owned(),
                lines => format!("Collapse {lines} lines"),
            },
        ),
        BlockToggle::CollapseAll => (
            "Collapse All".to_owned(),
            "Hide again every line shown in any collapsed block of this diff".to_owned(),
        ),
    }
}

pub(super) fn band_text(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).color(BAND_TEXT).size(11.0)
}

fn band_galley(ui: &egui::Ui, text: impl Into<String>) -> Arc<egui::Galley> {
    egui::WidgetText::from(band_text(text)).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    )
}

pub(super) fn block_menu(
    ui: &mut egui::Ui,
    block: &RowBlock,
    shown_rows: usize,
    any_revealed: bool,
    request: &mut BlockRequest,
) {
    let collapse_all = any_revealed.then_some(BlockToggle::CollapseAll);
    for toggle in block_actions(block, shown_rows).into_iter().chain(collapse_all) {
        if toggle == BlockToggle::CollapseAll {
            ui.separator();
        }
        let hover = block_action_text(toggle, block).1;
        if ui
            .button(block_menu_label(toggle, block))
            .on_hover_text(hover)
            .clicked()
        {
            *request = Some((block.key, toggle));
            ui.close();
        }
    }
}

fn block_menu_label(toggle: BlockToggle, block: &RowBlock) -> String {
    let lines = |count: usize| match count {
        1 => "1 Line".to_owned(),
        count => format!("{count} Lines"),
    };
    match toggle {
        BlockToggle::ExpandDown => format!("Expand {EXPAND_STEP} Lines Down"),
        BlockToggle::ExpandUp => format!("Expand {EXPAND_STEP} Lines Up"),
        BlockToggle::ExpandToScope => "Expand to Scope".to_owned(),
        BlockToggle::Expand => format!("Expand All {}", lines(block.hidden)),
        BlockToggle::Collapse => format!("Collapse {}", lines(block.total())),
        BlockToggle::CollapseAll => FileAction::CollapseAllExpanded.label().to_owned(),
    }
}

fn band_button(
    ui: &mut egui::Ui,
    response: egui::Response,
    galley: Arc<egui::Galley>,
    hover: String,
) -> egui::Response {
    let color = if response.hovered() {
        ui.visuals().hyperlink_color
    } else {
        BAND_TEXT
    };
    ui.painter()
        .galley_with_override_text_color(response.rect.min, galley, color);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover)
}

pub(super) fn row_hovered(ui: &egui::Ui, table_x: egui::Rangef) -> bool {
    let y = ui
        .max_rect()
        .y_range()
        .intersection(ui.clip_rect().y_range());
    ui.ctx()
        .rect_contains_pointer(ui.layer_id(), egui::Rect::from_x_y_ranges(table_x, y))
}

pub(super) fn paint_band_hover(ui: &egui::Ui, rect: egui::Rect) {
    let fill = ui
        .visuals()
        .widgets
        .hovered
        .weak_bg_fill
        .gamma_multiply(0.5);
    ui.painter().rect_filled(rect, 0.0, fill);
}

pub(super) fn band_hit(
    ui: &mut egui::Ui,
    id: egui::Id,
    block: &RowBlock,
    shown_rows: usize,
    any_revealed: bool,
    request: &mut BlockRequest,
) {
    let response = ui
        .interact(unscrolled_cell(ui), id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!(
            "Click to expand all {}",
            hidden_lines_label(block.hidden)
        ));
    if response.clicked() {
        *request = Some((block.key, BlockToggle::Expand));
    }
    response.context_menu(|ui| block_menu(ui, block, shown_rows, any_revealed, request));
}

fn band_button_width(galley: &egui::Galley) -> f32 {
    galley.size().x + 2.0 * BUTTON_PADDING.x
}

pub(super) fn band_buttons(
    ui: &mut egui::Ui,
    id: egui::Id,
    block: &RowBlock,
    shown_rows: usize,
    any_revealed: bool,
    request: &mut BlockRequest,
) {
    for (index, toggle) in band_actions(block).into_iter().enumerate() {
        let (text, hover) = block_action_text(toggle, block);
        ui.add_space(BUTTON_GAP);
        let galley = band_galley(ui, text);
        let height = (galley.size().y + 2.0 * BUTTON_PADDING.y).min(ui.available_height());
        let (_, rect) = ui.allocate_space(egui::vec2(band_button_width(&galley), height));
        let response = ui.interact(rect, id.with(index), egui::Sense::click());
        let visuals = ui.style().interact(&response);
        ui.painter().rect(
            rect,
            visuals.corner_radius,
            visuals.weak_bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let text_pos = rect.center() - galley.size() / 2.0;
        ui.painter()
            .galley_with_override_text_color(text_pos, galley, visuals.text_color());
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hover);
        if response.clicked() {
            *request = Some((block.key, toggle));
        }
        response.context_menu(|ui| block_menu(ui, block, shown_rows, any_revealed, request));
    }
}

pub(super) fn band_buttons_width(ui: &egui::Ui, block: &RowBlock) -> f32 {
    band_actions(block)
        .into_iter()
        .map(|toggle| {
            BUTTON_GAP + band_button_width(&band_galley(ui, block_action_text(toggle, block).0))
        })
        .sum()
}

pub(super) fn collapse_chevron(
    ui: &mut egui::Ui,
    side: ActiveSide,
    block: &RowBlock,
    request: &mut BlockRequest,
) {
    let cell = unscrolled_cell(ui);
    let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
    let galley = band_galley(ui, "⏶");
    let rect = egui::Rect::from_min_size(
        egui::pos2(
            cell.left() + ui.spacing().item_spacing.x,
            cell.top() + (row_h - galley.size().y) / 2.0,
        ),
        galley.size(),
    );
    let response = ui.interact(
        rect,
        egui::Id::new(("collapse_chevron", block.key, side as usize)),
        egui::Sense::click(),
    );
    let hover = block_action_text(BlockToggle::Collapse, block).1;
    if band_button(ui, response, galley, hover).clicked() {
        *request = Some((block.key, BlockToggle::Collapse));
    }
}

#[cfg(test)]
mod tests {
    use crate::diff_ctx::{BlockToggle::*, EXPAND_STEP, RowBlock};

    fn block(rows: std::ops::Range<usize>, top: usize, hidden: usize) -> RowBlock {
        RowBlock {
            key: 4,
            rows,
            top,
            hidden,
        }
    }

    #[test]
    fn a_block_offers_stepwise_expansion_only_while_more_than_a_step_is_hidden() {
        let actions = |block: RowBlock| super::block_actions(&block, 100);

        assert_eq!(
            actions(block(4..5, 0, EXPAND_STEP + 1)),
            [ExpandDown, ExpandUp, ExpandToScope, Expand]
        );
        assert_eq!(
            actions(block(4..25, 20, EXPAND_STEP + 1)),
            [ExpandDown, ExpandUp, ExpandToScope, Expand, Collapse]
        );
        assert_eq!(
            actions(block(4..5, 0, EXPAND_STEP)),
            [ExpandToScope, Expand]
        );
        assert_eq!(
            actions(block(4..25, 20, EXPAND_STEP)),
            [ExpandToScope, Expand, Collapse]
        );
        assert_eq!(actions(block(4..44, 0, 0)), [Collapse]);
    }

    #[test]
    fn the_band_shows_scope_and_all_and_collapse_once_part_of_the_block_is_revealed() {
        let buttons = |block: RowBlock| super::band_actions(&block);

        assert_eq!(buttons(block(4..5, 0, 57)), [ExpandToScope, Expand]);
        assert_eq!(
            buttons(block(4..25, 20, 37)),
            [ExpandToScope, Expand, Collapse]
        );
        assert_eq!(
            buttons(block(4..30, 0, 37)),
            [ExpandToScope, Expand, Collapse]
        );
        assert_eq!(buttons(block(4..61, 0, 0)), [Collapse]);
    }

    #[test]
    fn a_block_at_either_end_of_the_file_steps_only_from_its_change() {
        let actions = |block: RowBlock| super::block_actions(&block, 100);

        assert_eq!(
            actions(block(0..1, 0, 57)),
            [ExpandUp, ExpandToScope, Expand]
        );
        assert_eq!(
            actions(block(99..100, 0, 57)),
            [ExpandDown, ExpandToScope, Expand]
        );
    }

    #[test]
    fn action_texts_count_the_lines_they_show_or_hide() {
        let counts = |toggle, block: RowBlock| {
            let (link, hover) = super::block_action_text(toggle, &block);
            let numbers = |text: String| -> Vec<usize> {
                text.split(|c: char| !c.is_ascii_digit())
                    .filter_map(|n| n.parse().ok())
                    .collect()
            };
            (numbers(link), numbers(hover))
        };
        let collapsed = || block(4..5, 0, 57);

        assert_eq!(counts(Expand, collapsed()).1, [57]);
        assert_eq!(
            counts(ExpandDown, collapsed()),
            (vec![EXPAND_STEP], vec![EXPAND_STEP])
        );
        assert_eq!(
            counts(ExpandUp, collapsed()),
            (vec![EXPAND_STEP], vec![EXPAND_STEP])
        );
        assert_eq!(counts(Collapse, block(4..25, 20, 37)).1, [57]);
        assert_eq!(counts(Collapse, block(4..30, 10, 40)).1, [65]);
        assert_eq!(counts(Collapse, block(4..61, 0, 0)).1, [57]);
    }
}
