use std::collections::HashMap;

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, RichText, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use zcommon_ui::{
    keymap::Keymap,
    likeness::{percent, ratio_color},
    style_window::role_color,
};
use zdiff_folder::{
    external_diff_tool::DiffToolConfig,
    fs::{FsNode, FsNodeId},
};

use crate::folder::{
    compare_picks::{ComparePicks, PickClick, pick_click, pick_key_text},
    file_pairs::{FilePairs, Pairing},
    folder_keymap::FolderAction,
    fs_tree::{
        DiffState, FileSystemView, FolderRole, RowMenuCtx, RowsId, VisibleRowTwoFolderDiff,
        apply_cursor_request, left_else_right, open_on_double_click, open_on_key, open_picks,
        paint_pick_outline, row_context_menu, row_files,
    },
    open_file::OpenFileSettings,
    roots::Side,
    status_line::ToolMessage,
    tree_compare::TreeCompare,
    tree_cursor::{CursorRequest, TreeCursor},
    tree_likeness::{LikenessCell, PreviewPair, likeness_cell, preview_ui},
    tree_menu::{RootRequests, apply_row_action},
    tree_tolerance::SideMeta,
};
use crate::meta_text::{meta_line, size_text};

pub const ROOT: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellState {
    Same,
    Similar,
    Different,
    OnlyInFirst,
    OnlyInSecond,
    Pending,
}

impl CellState {
    const ALL: [Self; 6] = [
        Self::Same,
        Self::Similar,
        Self::Different,
        Self::OnlyInFirst,
        Self::OnlyInSecond,
        Self::Pending,
    ];

    fn role(self) -> FolderRole {
        match self {
            Self::Same => FolderRole::Same,
            Self::Similar => FolderRole::Similar,
            Self::Different => FolderRole::Different,
            Self::OnlyInFirst => FolderRole::OnlyInFirst,
            Self::OnlyInSecond => FolderRole::OnlyInSecond,
            Self::Pending => FolderRole::DimmedText,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Same => "Same",
            Self::Similar => "Similar",
            Self::Different => "Different",
            Self::OnlyInFirst => "Only in Left",
            Self::OnlyInSecond => "Only in Right",
            Self::Pending => "Not compared yet",
        }
    }

    fn fill_strength(self) -> f32 {
        match self {
            Self::Same => 0.2,
            Self::Pending => 0.35,
            Self::Similar => 0.45,
            Self::Different | Self::OnlyInFirst | Self::OnlyInSecond => 0.6,
        }
    }

    fn name_prefix(self) -> &'static str {
        match self {
            Self::OnlyInFirst => "− ",
            Self::OnlyInSecond => "+ ",
            _ => "",
        }
    }

    fn of(state: &DiffState) -> Self {
        match state {
            DiffState::Same(..) => Self::Same,
            DiffState::Similar(..) => Self::Similar,
            DiffState::Different(..) => Self::Different,
            DiffState::OnlyInFirst(..) => Self::OnlyInFirst,
            DiffState::OnlyInSecond(..) => Self::OnlyInSecond,
            DiffState::Pending(..) => Self::Pending,
        }
    }

    fn merge(self, other: Self) -> Self {
        let rank = |state: Self| match state {
            Self::Same => 0,
            Self::Similar => 1,
            Self::Pending => 2,
            Self::Different | Self::OnlyInFirst | Self::OnlyInSecond => 3,
        };
        if self == other {
            self
        } else if rank(self).max(rank(other)) == 3 {
            Self::Different
        } else if rank(self) > rank(other) {
            self
        } else {
            other
        }
    }
}

#[derive(Debug, Clone)]
pub struct MapNode {
    path_row: usize,
    path_len: usize,
    pub row: Option<usize>,
    pub parent: usize,
    pub is_dir: bool,
    pub state: CellState,
    pub sizes: [u64; 2],
    pub weight: u64,
    pub files: u64,
    pub likeness: Option<f64>,
    pub children: Vec<usize>,
}

impl MapNode {
    fn folder(path_row: usize, path_len: usize, parent: usize) -> Self {
        Self {
            path_row,
            path_len,
            row: None,
            parent,
            is_dir: true,
            state: CellState::Same,
            sizes: [0, 0],
            weight: 0,
            files: 0,
            likeness: None,
            children: Vec::new(),
        }
    }
}

/// Children sorted largest first; paths index into the rows it was built from.
#[derive(Debug, Clone)]
pub struct MapTree {
    pub nodes: Vec<MapNode>,
}

impl MapTree {
    pub fn build(
        rows: &[VisibleRowTwoFolderDiff],
        sizes: impl Fn(&VisibleRowTwoFolderDiff) -> [u64; 2],
    ) -> Self {
        let mut nodes = vec![MapNode::folder(0, 0, ROOT)];
        let mut index: HashMap<&str, usize> = HashMap::with_capacity(rows.len());
        index.insert("", ROOT);
        for (i, row) in rows.iter().enumerate() {
            let node = node_for(&mut nodes, &mut index, i, &row.rel_path);
            let node = &mut nodes[node];
            node.row = Some(i);
            node.is_dir = row.is_dir;
            node.state = CellState::of(&row.diff_state);
            if !row.is_dir {
                node.sizes = sizes(row);
            }
        }

        // A parent's index is below its children's, so a reverse walk finishes each child first.
        let mut merged: Vec<Option<CellState>> = vec![None; nodes.len()];
        for i in (0..nodes.len()).rev() {
            let node = &mut nodes[i];
            node.is_dir |= !node.children.is_empty();
            if !node.is_dir {
                node.weight = node.sizes[0].max(node.sizes[1]).max(1);
                node.files = 1;
            } else if node.children.is_empty() {
                node.weight = 1;
            }
            if node.row.is_none()
                && let Some(state) = merged[i]
            {
                node.state = state;
            }
            if i == ROOT {
                break;
            }
            let (parent, weight, sizes, files, state) =
                (node.parent, node.weight, node.sizes, node.files, node.state);
            let parent_node = &mut nodes[parent];
            parent_node.weight += weight;
            parent_node.sizes[0] += sizes[0];
            parent_node.sizes[1] += sizes[1];
            parent_node.files += files;
            merged[parent] = Some(merged[parent].map_or(state, |s| s.merge(state)));
        }

        let mut tree = Self { nodes };
        for i in 0..tree.nodes.len() {
            let mut children = std::mem::take(&mut tree.nodes[i].children);
            children.sort_by(|&a, &b| {
                let weight = |n: usize| tree.nodes[n].weight;
                weight(b)
                    .cmp(&weight(a))
                    .then_with(|| tree.name(rows, a).cmp(tree.name(rows, b)))
            });
            tree.nodes[i].children = children;
        }
        tree
    }

    pub fn fill_likeness(
        &mut self,
        rows: &[VisibleRowTwoFolderDiff],
        ratio: impl Fn(&VisibleRowTwoFolderDiff) -> Option<f64>,
    ) {
        for node in &mut self.nodes {
            node.likeness = node.row.and_then(|row| ratio(&rows[row]));
        }
    }

    pub fn path<'r>(&self, rows: &'r [VisibleRowTwoFolderDiff], node: usize) -> &'r str {
        let node = &self.nodes[node];
        if node.path_len == 0 {
            return "";
        }
        &rows[node.path_row].rel_path[..node.path_len]
    }

    pub fn name<'r>(&self, rows: &'r [VisibleRowTwoFolderDiff], node: usize) -> &'r str {
        let path = self.path(rows, node);
        path.rsplit_once('/').map_or(path, |(_, name)| name)
    }

    pub fn resolve(&self, rows: &[VisibleRowTwoFolderDiff], zoom: &str) -> usize {
        let mut node = ROOT;
        for part in zoom.split('/').filter(|part| !part.is_empty()) {
            let child = self.nodes[node]
                .children
                .iter()
                .copied()
                .find(|&child| self.nodes[child].is_dir && self.name(rows, child) == part);
            match child {
                Some(child) => node = child,
                None => break,
            }
        }
        node
    }

    pub fn ancestors(&self, node: usize) -> Vec<usize> {
        let mut chain = vec![node];
        let mut at = node;
        while at != ROOT {
            at = self.nodes[at].parent;
            chain.push(at);
        }
        chain.reverse();
        chain
    }
}

fn node_for<'r>(
    nodes: &mut Vec<MapNode>,
    index: &mut HashMap<&'r str, usize>,
    row: usize,
    path: &'r str,
) -> usize {
    if let Some(&node) = index.get(path) {
        return node;
    }
    let parent_path = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    let parent = node_for(nodes, index, row, parent_path);
    let node = nodes.len();
    nodes.push(MapNode::folder(row, path.len(), parent));
    nodes[parent].children.push(node);
    index.insert(path, node);
    node
}

/// Squarified treemap (Bruls, Huizing, van Wijk); squarest with the weights sorted largest first.
pub fn squarify(weights: &[f64], rect: Rect) -> Vec<Rect> {
    let mut rects = vec![Rect::from_min_max(rect.min, rect.min); weights.len()];
    let total: f64 = weights.iter().sum();
    let area = rect.width() as f64 * rect.height() as f64;
    if total <= 0.0 || area <= 0.0 {
        return rects;
    }
    let areas: Vec<f64> = weights.iter().map(|weight| weight * area / total).collect();
    let mut free = [rect.min.x, rect.min.y, rect.max.x, rect.max.y].map(f64::from);
    let mut start = 0;
    while start < areas.len() {
        let side = (free[2] - free[0]).min(free[3] - free[1]);
        let (mut sum, mut big, mut small) = (areas[start], areas[start], areas[start]);
        let mut worst = worst_aspect(sum, big, small, side);
        let mut end = start + 1;
        while end < areas.len() {
            let area = areas[end];
            let next = worst_aspect(sum + area, big.max(area), small.min(area), side);
            if next > worst {
                break;
            }
            (sum, big, small, worst) = (sum + area, big.max(area), small.min(area), next);
            end += 1;
        }
        let last = end == areas.len();
        place_row(
            &areas[start..end],
            sum,
            &mut free,
            last,
            &mut rects[start..end],
        );
        start = end;
    }
    rects
}

fn worst_aspect(sum: f64, big: f64, small: f64, side: f64) -> f64 {
    let (sum2, side2) = (sum * sum, side * side);
    (side2 * big / sum2).max(sum2 / (side2 * small))
}

/// The last row takes all that is left, so float error never leaves a gap.
fn place_row(areas: &[f64], sum: f64, free: &mut [f64; 4], last: bool, out: &mut [Rect]) {
    let [x0, y0, x1, y1] = *free;
    let column = x1 - x0 >= y1 - y0;
    let (length, depth) = if column {
        (y1 - y0, x1 - x0)
    } else {
        (x1 - x0, y1 - y0)
    };
    let thickness = if last || length <= 0.0 {
        depth
    } else {
        (sum / length).min(depth)
    };
    let (mut along, row_end) = if column { (y0, y1) } else { (x0, x1) };
    for (i, (&area, rect)) in areas.iter().zip(out.iter_mut()).enumerate() {
        let end = if i + 1 == areas.len() {
            row_end
        } else if sum > 0.0 {
            along + area / sum * length
        } else {
            along
        };
        let [ax, ay, bx, by] = if column {
            [x0, along, x0 + thickness, end]
        } else {
            [along, y0, end, y0 + thickness]
        };
        *rect = Rect::from_min_max(
            Pos2::new(ax as f32, ay as f32),
            Pos2::new(bx as f32, by as f32),
        );
        along = end;
    }
    if column {
        free[0] = x0 + thickness;
    } else {
        free[1] = y0 + thickness;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutParams {
    pub header: f32,
    pub pad: f32,
    pub min_side: f32,
    pub visible: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    File,
    Folder {
        header: bool,
    },
    Closed,
    Rest {
        count: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapCell {
    pub node: usize,
    pub rect: Rect,
    pub kind: CellKind,
}

/// Cells in paint order: a folder before its entries.
pub fn layout(tree: &MapTree, root: usize, rect: Rect, params: LayoutParams) -> Vec<MapCell> {
    let mut cells = Vec::new();
    if tree.nodes[root].is_dir {
        layout_entries(tree, root, rect, params, &mut cells);
    } else {
        layout_node(tree, root, rect, params, &mut cells);
    }
    cells
}

fn shown_entries(tree: &MapTree, folder: usize, area: f32, params: LayoutParams) -> usize {
    let node = &tree.nodes[folder];
    let scale = area as f64 / node.weight as f64;
    let min_area = (params.min_side * params.min_side) as f64;
    node.children
        .iter()
        .take_while(|&&child| tree.nodes[child].weight as f64 * scale >= min_area)
        .count()
}

fn layout_entries(
    tree: &MapTree,
    folder: usize,
    rect: Rect,
    params: LayoutParams,
    cells: &mut Vec<MapCell>,
) {
    let children = &tree.nodes[folder].children;
    let shown = shown_entries(tree, folder, rect.area(), params);
    let mut weights: Vec<f64> = children[..shown]
        .iter()
        .map(|&child| tree.nodes[child].weight as f64)
        .collect();
    let rest = children.len() - shown;
    if rest > 0 {
        let rest_weight: u64 = children[shown..]
            .iter()
            .map(|&child| tree.nodes[child].weight)
            .sum();
        weights.push(rest_weight as f64);
    }
    let rects = squarify(&weights, rect);
    for (&child, &rect) in children[..shown].iter().zip(&rects) {
        layout_node(tree, child, rect, params, cells);
    }
    if rest > 0 && rects[shown].intersects(params.visible) {
        cells.push(MapCell {
            node: folder,
            rect: rects[shown],
            kind: CellKind::Rest { count: rest },
        });
    }
}

fn layout_node(
    tree: &MapTree,
    node: usize,
    rect: Rect,
    params: LayoutParams,
    cells: &mut Vec<MapCell>,
) {
    if !rect.intersects(params.visible) {
        return;
    }
    let cell = |kind| MapCell { node, rect, kind };
    if !tree.nodes[node].is_dir {
        cells.push(cell(CellKind::File));
        return;
    }
    let header = rect.height() >= params.header * 2.5 && rect.width() >= params.header * 2.5;
    let mut inner = rect.shrink(params.pad);
    if header {
        inner.min.y = rect.min.y + params.header;
    }
    let opens = inner.width() >= params.min_side
        && inner.height() >= params.min_side
        && shown_entries(tree, node, inner.area(), params) > 0;
    if !opens {
        cells.push(cell(CellKind::Closed));
        return;
    }
    cells.push(cell(CellKind::Folder { header }));
    layout_entries(tree, node, inner, params, cells);
}

pub fn cell_at(cells: &[MapCell], pos: Pos2) -> Option<usize> {
    cells.iter().rposition(|cell| cell.rect.contains(pos))
}

pub struct MapCtx<'a> {
    pub file_system_1_view: &'a mut Option<FileSystemView>,
    pub file_system_2_view: &'a mut Option<FileSystemView>,
    pub rows: &'a [VisibleRowTwoFolderDiff],
    pub rows_id: RowsId,
    pub likeness: bool,
    pub compare: &'a TreeCompare,
    pub diff_tool_config: &'a DiffToolConfig,
    pub open_file: &'a OpenFileSettings,
    pub tool_message: &'a mut Option<ToolMessage>,
    pub root_requests: &'a mut RootRequests,
    pub file_pairs: &'a mut FilePairs,
    pub compare_picks: &'a mut ComparePicks,
    pub open_keys: Option<&'a Keymap<FolderAction>>,
    pub cursor: &'a mut TreeCursor,
    pub keyboard_taken: bool,
    pub actions: &'a [FolderAction],
}

#[derive(PartialEq)]
struct LayoutKey {
    rows: RowsId,
    root: usize,
    rect: Rect,
    params: LayoutParams,
}

fn mouse_back_claim_id() -> egui::Id {
    egui::Id::new("tree_map_mouse_back_claim")
}

// Last frame's claim: a zoomed-in map under the pointer zooms out on the back button instead.
pub fn take_mouse_back_claim(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(mouse_back_claim_id()))
        .unwrap_or(false)
}

const MAX_SCALE: f32 = 256.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct MapView {
    scale: f32,
    pan: Vec2,
}

impl Default for MapView {
    fn default() -> Self {
        Self {
            scale: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

impl MapView {
    fn is_fit(&self) -> bool {
        self.scale <= 1.0
    }

    fn virtual_rect(&self, viewport: Rect) -> Rect {
        Rect::from_min_size(viewport.min + self.pan, viewport.size() * self.scale)
    }

    fn clamped(self, viewport: Rect) -> Self {
        let pan = self
            .pan
            .clamp(viewport.size() * (1.0 - self.scale), Vec2::ZERO);
        Self { pan, ..self }
    }

    fn zoomed_about(self, pointer: Pos2, factor: f32, viewport: Rect) -> Self {
        let scale = (self.scale * factor).clamp(1.0, MAX_SCALE);
        let at = pointer - viewport.min;
        let pan = at - (at - self.pan) * (scale / self.scale);
        Self { scale, pan }.clamped(viewport)
    }
}

#[derive(Default)]
pub struct TreeMap {
    zoom: String,
    view: MapView,
    tree: Option<((RowsId, bool), MapTree)>,
    cells: Option<(LayoutKey, Vec<MapCell>)>,
    menu_row: Option<String>,
}

impl TreeMap {
    pub fn clear_zoom(&mut self) {
        self.zoom.clear();
        self.view = MapView::default();
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, ctx: MapCtx) {
        let _scope = zcommon_ui::frame_stats::scope("Treemap");
        let MapCtx {
            file_system_1_view,
            file_system_2_view,
            rows,
            rows_id,
            likeness,
            compare,
            diff_tool_config,
            open_file,
            tool_message,
            root_requests,
            file_pairs,
            compare_picks,
            open_keys,
            cursor,
            keyboard_taken,
            actions,
        } = ctx;
        let tool_message_before = tool_message.clone();
        if self
            .tree
            .as_ref()
            .is_none_or(|(built, _)| *built != (rows_id, likeness))
        {
            let views = [file_system_1_view.as_ref(), file_system_2_view.as_ref()];
            let mut tree = MapTree::build(rows, |row| file_sizes(views, &row.diff_state));
            if likeness {
                tree.fill_likeness(rows, |row| row_ratio(row, views, compare));
            }
            self.tree = Some(((rows_id, likeness), tree));
        }
        let tree = &self.tree.as_ref().expect("built above").1;
        let mut root = tree.resolve(rows, &self.zoom);

        let mut zoom = None;
        let mut fit = false;
        ui.horizontal_wrapped(|ui| {
            for (i, node) in tree.ancestors(root).into_iter().enumerate() {
                if i > 0 {
                    ui.weak("›");
                }
                let name = if node == ROOT {
                    "Root"
                } else {
                    tree.name(rows, node)
                };
                if ui.selectable_label(node == root, name).clicked() && node != root {
                    zoom = Some(node);
                }
            }
            let shown = &tree.nodes[root];
            let [left, right] = shown.sizes.map(size_text);
            ui.weak(format!("{} files, {left} | {right}", shown.files))
                .on_hover_text(format!(
                    "Each box is a file sized by its larger side, colored by its diff state, \
                     or by its likeness while the % (likeness) toggle is on. \
                     Shows what the tree shows: filters and find apply. \
                     Hover a differing file to see where it differs.\n\
                     Click selects, double-click opens the diff or a one-sided file, \
                     a folder click zooms in, \
                     Backspace or mouse back zooms out. Right-click for the tree's row menu. \
                     {} on another file makes the selected file the diff's Source and that one \
                     its Target; double-click either to diff them. {}+Click a third file to \
                     make it the Base and merge them instead.\n\
                     Scroll zooms about the pointer and drag pans; middle-click or Fit \
                     shows the whole folder again.",
                    pick_key_text(ui.ctx()),
                    ui.ctx().format_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::ALT)
                ));
            if !self.view.is_fit() {
                fit = ui
                    .small_button("Fit")
                    .on_hover_text("Show the whole folder (middle-click, Backspace)")
                    .clicked();
            }
            if likeness {
                likeness_legend(ui);
            } else {
                state_legend(ui);
            }
        });
        if let Some(node) = zoom {
            root = node;
            fit = true;
        }

        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        if fit || response.middle_clicked() {
            self.view = MapView::default();
        }
        if response.dragged() {
            self.view.pan += response.drag_delta();
        }
        if let Some(pointer) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let factor = (scroll / 200.0).exp() * pinch;
            if factor != 1.0 {
                self.view = self.view.zoomed_about(pointer, factor, rect);
            }
        }
        self.view = self.view.clamped(rect);

        let line = ui.text_style_height(&egui::TextStyle::Small);
        let params = LayoutParams {
            header: line + 4.0,
            pad: 2.0,
            min_side: 4.0,
            visible: rect,
        };
        let virtual_rect = self.view.virtual_rect(rect);
        let key = LayoutKey {
            rows: rows_id,
            root,
            rect: virtual_rect,
            params,
        };
        if self.cells.as_ref().is_none_or(|(built, _)| *built != key) {
            self.cells = Some((key, layout(tree, root, virtual_rect, params)));
        }
        let cells = &self.cells.as_ref().expect("laid out above").1;

        let hovered = response.hover_pos().and_then(|pos| cell_at(cells, pos));
        let painter = ui.painter_at(rect);
        let look = Look::new(ui, params);
        painter.rect_filled(rect, 0.0, look.bg);
        if cells.is_empty() {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Nothing to show",
                look.font.clone(),
                look.weak,
            );
        }
        for cell in cells {
            look.paint(&painter, tree, rows, cell);
        }
        let views = [file_system_1_view.as_ref(), file_system_2_view.as_ref()];
        let files_of = |node: usize| tree.nodes[node].row.map(|row| row_files(views, &rows[row]));
        if !compare_picks.is_empty() {
            for cell in cells.iter().filter(|cell| cell.kind == CellKind::File) {
                let outlined = files_of(cell.node).is_some_and(|files| {
                    (0..2).any(|side| compare_picks.is_outlined(side, files))
                });
                if outlined {
                    paint_pick_outline(&painter, cell.rect);
                }
            }
        }
        let selected = cursor.rel_path().and_then(|at| {
            cells.iter().position(|cell| {
                !matches!(cell.kind, CellKind::Rest { .. }) && tree.path(rows, cell.node) == at
            })
        });
        if let Some(i) = selected {
            painter.rect_stroke(cells[i].rect, 0.0, look.selected, StrokeKind::Inside);
        }
        if let Some(i) = hovered {
            painter.rect_stroke(cells[i].rect, 0.0, look.hovered, StrokeKind::Inside);
        }

        let (mut select, mut open, mut open_picked) = (None, None, None);
        let cell_under = |clicked: bool| {
            clicked
                .then(|| response.interact_pointer_pos())
                .flatten()
                .and_then(|pos| cell_at(cells, pos))
        };
        let modifiers = ui.input(|i| i.modifiers);
        let picking = modifiers.command;
        if let Some(i) = hovered
            && !picking
            && click_zooms(cells[i], root)
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ZoomIn);
        }
        let mut picks_clicked = false;
        if let Some(i) = cell_under(response.clicked()) {
            let cell = cells[i];
            let entry = tree.nodes[cell.node].row.map(|row| &rows[row]);
            let file_entry = entry.filter(|_| cell.kind == CellKind::File);
            if response.double_clicked() && !picking {
                // The first click of a double click already acted, maybe on a layout it zoomed away.
                open_picked =
                    file_entry.and_then(|entry| compare_picks.open_row(row_files(views, entry)));
                let selected_file =
                    cell.kind == CellKind::File && cursor.is_at(tree.path(rows, cell.node));
                open = (open_picked.is_none() && selected_file).then_some(cell.node);
            } else if let Some(click) = pick_click(modifiers) {
                picks_clicked = true;
                match (click, cell.kind) {
                    (PickClick::Ctrl, _) => {
                        if let Some(entry) = file_entry
                            && !compare_picks.unpick_row(row_files(views, entry))
                            && click_row(compare_picks, click, views, Some(entry))
                        {
                            select = Some(cell.node);
                        }
                    }
                    (PickClick::CtrlAlt, _) => {
                        click_row(compare_picks, click, views, file_entry);
                    }
                    (PickClick::Plain, CellKind::File) => {
                        if click_row(compare_picks, click, views, file_entry) {
                            select = Some(cell.node);
                        }
                    }
                    (PickClick::Plain, CellKind::Folder { .. } | CellKind::Closed) => {
                        click_row(compare_picks, click, views, None);
                        select = Some(cell.node);
                        zoom = Some(cell.node);
                    }
                    (PickClick::Plain, CellKind::Rest { .. }) => {
                        zoom = (cell.node != root).then_some(cell.node);
                    }
                }
            }
        }
        if let Some(i) = cell_under(response.secondary_clicked()) {
            let cell = cells[i];
            let entry = tree.nodes[cell.node]
                .row
                .filter(|_| !matches!(cell.kind, CellKind::Rest { .. }))
                .map(|row| &rows[row]);
            self.menu_row = entry.map(|_| tree.path(rows, cell.node).to_owned());
            if entry.is_some() {
                picks_clicked = true;
                if click_row(compare_picks, PickClick::Plain, views, entry) {
                    select = Some(cell.node);
                }
            }
        }
        // Kept by path: the menu's click comes frames later, with the pointer off the cell.
        let menu_entry = self
            .menu_row
            .as_deref()
            .and_then(|path| rows.iter().find(|row| row.rel_path == path));
        let mut menu_choice = None;
        if let Some(entry) = menu_entry {
            // A menu per row, so a right-click on another cell moves it instead of closing it.
            let mut row_response = response.clone();
            row_response.id = response.id.with(&entry.rel_path);
            let one_sided_files = file_pairs.one_sided_files();
            let menu = RowMenuCtx {
                views: [file_system_1_view.as_ref(), file_system_2_view.as_ref()],
                entry,
                side: left_else_right(entry),
                diff_tool_config,
                open_file,
                pairing: Some(Pairing {
                    one_sided_files: &one_sided_files,
                    marked: file_pairs.marked(),
                }),
                picks: Some(compare_picks),
                open_keys,
            };
            menu_choice = Some(row_context_menu(&row_response, &menu, tool_message, None));
            if !row_response.context_menu_opened() {
                self.menu_row = None;
            }
        } else {
            self.menu_row = None;
        }
        let back = (!keyboard_taken && ui.input(|i| i.key_pressed(egui::Key::Backspace)))
            || (response.hovered()
                && ui.input(|i| i.pointer.button_clicked(egui::PointerButton::Extra1)));
        let claims_back = response.hovered() && (root != ROOT || !self.view.is_fit());
        ui.data_mut(|d| d.insert_temp(mouse_back_claim_id(), claims_back));
        if back {
            if !self.view.is_fit() {
                self.view = MapView::default();
                ui.ctx().request_repaint();
            } else if root != ROOT {
                zoom = Some(tree.nodes[root].parent);
            }
        }
        if let Some(i) = hovered {
            let views = [file_system_1_view.as_ref(), file_system_2_view.as_ref()];
            response.on_hover_ui_at_pointer(|ui| tooltip(ui, tree, rows, cells[i], views, compare));
        }

        if let Some(node) = zoom {
            self.zoom = tree.path(rows, node).to_owned();
            self.view = MapView::default();
            ui.ctx().request_repaint();
        }
        let mut request = |request: CursorRequest| {
            apply_cursor_request(
                file_system_1_view.as_mut(),
                file_system_2_view.as_mut(),
                rows,
                &request,
                diff_tool_config,
                tool_message,
            )
        };
        if let Some(node) = select {
            *cursor = TreeCursor::at(tree.path(rows, node));
            // So the tree shows the selection when switched back.
            for ancestor in tree.ancestors(node) {
                if ancestor != node && tree.nodes[ancestor].row.is_some() {
                    request(CursorRequest::Expand(tree.path(rows, ancestor).to_owned()));
                }
            }
        }
        let views = [file_system_1_view.as_ref(), file_system_2_view.as_ref()];
        if let Some(open) = open_picked {
            *tool_message = open_picks(views, &open, diff_tool_config);
        }
        if let Some(entry) = open.and_then(|node| tree.nodes[node].row).map(|row| &rows[row]) {
            let side = left_else_right(entry);
            *tool_message = open_on_double_click(views, entry, side, diff_tool_config, open_file);
        }
        for &action in actions {
            *tool_message = match action {
                FolderAction::OpenDiff | FolderAction::OpenFile => {
                    let entry = cursor
                        .rel_path()
                        .and_then(|at| rows.iter().find(|row| row.rel_path == at));
                    let Some(entry) = entry.filter(|entry| !entry.is_dir) else {
                        continue;
                    };
                    let picked = compare_picks
                        .open_in(row_files(views, entry))
                        .filter(|_| action == FolderAction::OpenDiff);
                    match picked {
                        Some(open) => open_picks(views, &open, diff_tool_config),
                        None => open_on_key(action, views, entry, diff_tool_config, open_file),
                    }
                }
                FolderAction::NextDiff
                | FolderAction::PrevDiff
                | FolderAction::Refresh
                | FolderAction::Find
                | FolderAction::KeepThis
                | FolderAction::NextGroup
                | FolderAction::PrevGroup
                | FolderAction::OpenDiffTools
                | FolderAction::ToggleDiffMode
                | FolderAction::Export
                | FolderAction::ToggleMap => continue,
            };
        }
        let menu_choice = menu_choice.unwrap_or_default();
        if let Some(edit) = menu_choice.pair_edit {
            file_pairs.request(edit);
        }
        if let Some(edit) = menu_choice.pick_edit {
            picks_clicked = true;
            if let Some(open) = compare_picks.apply(edit) {
                let views = [file_system_1_view.as_ref(), file_system_2_view.as_ref()];
                *tool_message = open_picks(views, &open, diff_tool_config);
            }
        }
        if let Some(action) = menu_choice.action {
            apply_row_action(ui.ctx(), action, root_requests);
        }
        let selected = cursor
            .rel_path()
            .and_then(|at| rows.iter().find(|row| row.rel_path == at));
        let views = [file_system_1_view.as_ref(), file_system_2_view.as_ref()];
        let target_moved = compare_picks.aim(selected.map(|entry| row_files(views, entry)));
        // The status line was drawn before this pane.
        if *tool_message != tool_message_before || target_moved || picks_clicked {
            ui.ctx().request_repaint();
        }
    }
}

fn click_zooms(cell: MapCell, root: usize) -> bool {
    match cell.kind {
        CellKind::File => false,
        CellKind::Folder { .. } | CellKind::Closed => true,
        CellKind::Rest { .. } => cell.node != root,
    }
}

// A box stands for both sides of its row, so it picks the left side or the only side.
fn click_row(
    picks: &mut ComparePicks,
    click: PickClick,
    views: [Option<&FileSystemView>; 2],
    entry: Option<&VisibleRowTwoFolderDiff>,
) -> bool {
    match entry {
        Some(entry) => picks.click(click, left_else_right(entry), row_files(views, entry)),
        None => picks.click(click, 0, [None, None]),
    }
}

fn file_sizes(views: [Option<&FileSystemView>; 2], state: &DiffState) -> [u64; 2] {
    let size = |view: Option<&FileSystemView>, id: Option<FsNodeId>| {
        view.zip(id)
            .and_then(|(view, id)| view.file_system.get_node(id))
            .filter(|node| node.is_file())
            .map_or(0, |node| node.size)
    };
    [
        size(views[0], state.first()),
        size(views[1], state.second()),
    ]
}

struct Look {
    ctx: egui::Context,
    bg: Color32,
    text: Color32,
    weak: Color32,
    size: Color32,
    roles: [Color32; CellState::ALL.len()],
    selected: Stroke,
    hovered: Stroke,
    font: FontId,
    line: f32,
    header: f32,
}

impl Look {
    fn new(ui: &egui::Ui, params: LayoutParams) -> Self {
        let visuals = ui.visuals();
        Self {
            ctx: ui.ctx().clone(),
            bg: visuals.extreme_bg_color,
            text: visuals.strong_text_color(),
            weak: visuals.weak_text_color(),
            size: visuals.strong_text_color().gamma_multiply(0.7),
            roles: CellState::ALL.map(|state| role_color(ui.ctx(), state.role())),
            selected: Stroke::new(2.0, visuals.selection.stroke.color),
            hovered: Stroke::new(1.0, visuals.strong_text_color()),
            font: egui::TextStyle::Small.resolve(ui.style()),
            line: ui.text_style_height(&egui::TextStyle::Small),
            header: params.header,
        }
    }

    fn base(&self, node: &MapNode) -> Color32 {
        match node.likeness {
            Some(ratio) => ratio_color(&self.ctx, ratio),
            None => self.roles[node.state as usize],
        }
    }

    fn tint(&self, color: Color32, strength: f32) -> Color32 {
        self.bg.lerp_to_gamma(color, strength)
    }

    fn text(&self, painter: &egui::Painter, rect: Rect, text: &str, color: Color32) -> f32 {
        let galley = painter.layout_no_wrap(text.to_owned(), self.font.clone(), color);
        let width = galley.size().x;
        let shown = rect.intersect(painter.clip_rect());
        painter
            .with_clip_rect(shown)
            .galley(shown.min + vec2(3.0, 1.0), galley, color);
        width
    }

    fn paint(
        &self,
        painter: &egui::Painter,
        tree: &MapTree,
        rows: &[VisibleRowTwoFolderDiff],
        cell: &MapCell,
    ) {
        let node = &tree.nodes[cell.node];
        let state = node.state;
        let base = self.base(node);
        let name = || format!("{}{}", state.name_prefix(), tree.name(rows, cell.node));
        match cell.kind {
            CellKind::File | CellKind::Closed => {
                let rect = cell.rect.shrink(0.5);
                painter.rect_filled(rect, 0.0, self.tint(base, state.fill_strength()));
                let size = node.sizes[0].max(node.sizes[1]);
                if cell.kind == CellKind::File {
                    self.paint_size_delta(painter, rect, node);
                }
                let shown = rect.intersect(painter.clip_rect());
                if shown.width() >= 28.0 && shown.height() >= self.line + 2.0 {
                    let name = if cell.kind == CellKind::Closed {
                        format!("{}/", name())
                    } else {
                        name()
                    };
                    self.text(painter, shown, &name, self.text);
                    if shown.height() >= 2.0 * self.line + 4.0 {
                        let below = shown.with_min_y(shown.min.y + self.line);
                        self.text(painter, below, &size_text(size), self.size);
                    }
                }
            }
            CellKind::Folder { header } => {
                let rect = cell.rect;
                painter.rect_filled(rect, 0.0, self.tint(base, 0.08));
                let border = Stroke::new(1.0, self.tint(base, 0.45));
                painter.rect_stroke(rect, 0.0, border, StrokeKind::Inside);
                if header {
                    let strip = rect.with_max_y(rect.min.y + self.header);
                    painter.rect_filled(strip, 0.0, self.tint(base, 0.3));
                    let width = self.text(painter, strip, &name(), self.text);
                    let name_x = strip.min.x.max(painter.clip_rect().min.x);
                    let after = strip.with_min_x(name_x + width + 6.0);
                    let size = node.sizes[0].max(node.sizes[1]);
                    self.text(painter, after, &size_text(size), self.size);
                }
            }
            CellKind::Rest { count } => {
                let rect = cell.rect.shrink(0.5);
                painter.rect_filled(
                    rect,
                    0.0,
                    self.tint(self.roles[CellState::Pending as usize], 0.2),
                );
                if rect.width() >= 28.0 && rect.height() >= self.line + 2.0 {
                    self.text(painter, rect, &format!("+{count}"), self.weak);
                }
            }
        }
    }

    fn paint_size_delta(&self, painter: &egui::Painter, rect: Rect, node: &MapNode) {
        let [left, right] = node.sizes;
        let pair = matches!(
            node.state,
            CellState::Different | CellState::Similar | CellState::Pending
        );
        if !pair || left == right || rect.width() < 8.0 || rect.height() < 8.0 {
            return;
        }
        let track = Rect::from_min_max(
            rect.left_bottom() + vec2(1.0, -3.0),
            rect.right_bottom() + vec2(-1.0, -1.0),
        );
        let share = left.min(right) as f32 / left.max(right) as f32;
        painter.rect_filled(track, 0.0, self.text.gamma_multiply(0.15));
        let bar = track.with_max_x(track.min.x + track.width() * share);
        painter.rect_filled(bar, 0.0, self.text.gamma_multiply(0.6));
    }
}

fn tooltip(
    ui: &mut egui::Ui,
    tree: &MapTree,
    rows: &[VisibleRowTwoFolderDiff],
    cell: MapCell,
    views: [Option<&FileSystemView>; 2],
    compare: &TreeCompare,
) {
    // All cells share one tooltip Area, which otherwise keeps the last cell's width (egui#5167).
    ui.set_max_width(ui.spacing().tooltip_width);
    let node = &tree.nodes[cell.node];
    if let CellKind::Rest { count } = cell.kind {
        ui.label(format!("{count} more entries, too small to show"));
        return;
    }
    let path = tree.path(rows, cell.node);
    ui.strong(if path.is_empty() { "Root" } else { path });
    let color = role_color(ui.ctx(), node.state.role());
    ui.label(RichText::new(node.state.label()).color(color));
    let row = node.row.map(|row| &rows[row]);
    let ids = row.map(|row| [row.diff_state.first(), row.diff_state.second()]);
    let nodes = row.map_or([None, None], |row| row_nodes(row, views));
    for (i, side) in [Side::Folder1, Side::Folder2].into_iter().enumerate() {
        let present = node.is_dir || ids.is_some_and(|ids| ids[i].is_some());
        let size = match nodes[i] {
            Some(file) if !node.is_dir && file.is_file() => meta_line(SideMeta::of(file), None),
            _ if present => size_text(node.sizes[i]),
            _ => "missing".to_owned(),
        };
        ui.label(format!("{side}: {size}"));
    }
    if let Some(ratio) = row.and_then(|row| row_ratio(row, views, compare)) {
        ui.label(format!("Likeness: {} %", percent(ratio)));
    }
    let preview = row
        .filter(|row| shows_where_it_differs(row, row_nodes(row, views), compare))
        .and_then(|row| PreviewPair::new(views, row));
    if let Some(pair) = preview {
        preview_ui(ui, pair);
    }
    if node.is_dir {
        ui.label(format!("{} files", node.files));
    }
}

fn row_nodes<'v>(
    row: &VisibleRowTwoFolderDiff,
    views: [Option<&'v FileSystemView>; 2],
) -> [Option<&'v FsNode>; 2] {
    let ids = [row.diff_state.first(), row.diff_state.second()];
    [0, 1].map(|side| {
        views[side]
            .zip(ids[side])
            .and_then(|(view, id)| view.file_system.get_node(id))
    })
}

fn shows_where_it_differs(
    row: &VisibleRowTwoFolderDiff,
    nodes: [Option<&FsNode>; 2],
    compare: &TreeCompare,
) -> bool {
    let [Some(left), Some(right)] = nodes else {
        return false;
    };
    if !left.is_file() || !right.is_file() {
        return false;
    }
    match row.diff_state {
        DiffState::Different(..) => true,
        DiffState::Similar(..) => compare.state_of(&row.rel_path, [left, right]).is_some(),
        _ => false,
    }
}

fn row_ratio(
    row: &VisibleRowTwoFolderDiff,
    views: [Option<&FileSystemView>; 2],
    compare: &TreeCompare,
) -> Option<f64> {
    let nodes = row_nodes(row, views);
    match likeness_cell(row, nodes, compare) {
        LikenessCell::Folder(ratio) => Some(ratio),
        LikenessCell::Same => Some(1.0),
        LikenessCell::Known(likeness) => likeness.ratio(),
        LikenessCell::Waiting | LikenessCell::Empty => None,
    }
}

fn state_legend(ui: &mut egui::Ui) {
    const GAP: f32 = 3.0;
    let bg = ui.visuals().extreme_bg_color;
    let text_color = ui.visuals().weak_text_color();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let side = ui.text_style_height(&egui::TextStyle::Small);
    for state in CellState::ALL {
        if state == CellState::Pending {
            continue;
        }
        let text = format!("{}{}", state.name_prefix(), state.label());
        let galley = ui.painter().layout_no_wrap(text, font.clone(), text_color);
        // One widget per entry, so the wrapped row breaks between entries.
        let size = vec2(side + GAP + galley.size().x, galley.size().y.max(side));
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let swatch = Rect::from_center_size(pos2(rect.left() + side / 2.0, rect.center().y), vec2(side, side));
        let color = role_color(ui.ctx(), state.role());
        let painter = ui.painter();
        painter.rect_filled(swatch, 0.0, bg.lerp_to_gamma(color, state.fill_strength()));
        painter.rect_stroke(swatch, 0.0, Stroke::new(1.0, color), StrokeKind::Inside);
        let text_at = pos2(swatch.right() + GAP, rect.center().y - galley.size().y / 2.0);
        painter.galley(text_at, galley, text_color);
    }
}

fn likeness_legend(ui: &mut egui::Ui) {
    const STEPS: u32 = 16;
    ui.weak("Likeness 0 %");
    let size = vec2(80.0, ui.text_style_height(&egui::TextStyle::Small));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut mesh = egui::Mesh::default();
    for step in 0..=STEPS {
        let ratio = step as f32 / STEPS as f32;
        let x = rect.left() + rect.width() * ratio;
        let color = ratio_color(ui.ctx(), ratio as f64);
        mesh.colored_vertex(pos2(x, rect.top()), color);
        mesh.colored_vertex(pos2(x, rect.bottom()), color);
        if step > 0 {
            let right = 2 * step;
            mesh.add_triangle(right - 2, right - 1, right);
            mesh.add_triangle(right - 1, right, right + 1);
        }
    }
    ui.painter().add(mesh);
    ui.weak("100 %");
    response.on_hover_text(
        "How alike the two sides of each box are, as in the tree's likeness bar \
         (Style: Difference colors). Boxes on one side only, not compared or measured yet \
         keep their diff-state color.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::compare_picks::{Pick, PickOpen};
    use crate::folder::tree_likeness::FolderLikeness;

    fn row(rel_path: &str, is_dir: bool, state: DiffState) -> VisibleRowTwoFolderDiff {
        VisibleRowTwoFolderDiff {
            rel_path: rel_path.to_owned(),
            is_dir,
            depth: rel_path.split('/').count() as u16,
            diff_state: state,
            file_kinds: [None, None],
            blueprints: [false, false],
            folder_likeness: None,
            manually_paired_with: None,
        }
    }

    fn file(rel_path: &str, state: DiffState) -> VisibleRowTwoFolderDiff {
        row(rel_path, false, state)
    }

    fn dir(rel_path: &str, state: DiffState) -> VisibleRowTwoFolderDiff {
        row(rel_path, true, state)
    }

    fn sizes_from(table: &[(&str, [u64; 2])]) -> impl Fn(&VisibleRowTwoFolderDiff) -> [u64; 2] {
        let table: HashMap<String, [u64; 2]> =
            table.iter().map(|(p, s)| (p.to_string(), *s)).collect();
        move |row| table.get(&row.rel_path).copied().unwrap_or([0, 0])
    }

    fn shape(tree: &MapTree, rows: &[VisibleRowTwoFolderDiff]) -> Vec<(String, u64, Vec<String>)> {
        let mut out: Vec<_> = (0..tree.nodes.len())
            .map(|node| {
                let children = tree.nodes[node]
                    .children
                    .iter()
                    .map(|&c| tree.path(rows, c).to_owned())
                    .collect();
                (
                    tree.path(rows, node).to_owned(),
                    tree.nodes[node].weight,
                    children,
                )
            })
            .collect();
        out.sort();
        out
    }

    fn node_at(tree: &MapTree, rows: &[VisibleRowTwoFolderDiff], path: &str) -> usize {
        (0..tree.nodes.len())
            .find(|&node| tree.path(rows, node) == path)
            .unwrap_or_else(|| panic!("no node {path}"))
    }

    fn area(rect: Rect) -> f64 {
        rect.width().max(0.0) as f64 * rect.height().max(0.0) as f64
    }

    fn aspect(rect: Rect) -> f64 {
        let (w, h) = (rect.width() as f64, rect.height() as f64);
        w.max(h) / w.min(h)
    }

    const SIZES: &[(&str, [u64; 2])] = &[
        ("a/big.bin", [600, 500]),
        ("a/b/x.txt", [100, 100]),
        ("a/b/y.txt", [0, 50]),
        ("c.txt", [0, 30]),
        ("d.txt", [20, 0]),
    ];

    fn nested_rows() -> Vec<VisibleRowTwoFolderDiff> {
        vec![
            dir("", DiffState::Different(0, 0)),
            dir("a", DiffState::Different(1, 1)),
            dir("a/b", DiffState::Different(2, 2)),
            file("a/b/x.txt", DiffState::Same(3, 3)),
            file("a/b/y.txt", DiffState::Different(4, 4)),
            file("a/big.bin", DiffState::Different(5, 5)),
            file("c.txt", DiffState::OnlyInSecond(6)),
            file("d.txt", DiffState::OnlyInFirst(7)),
        ]
    }

    #[test]
    fn squarify_areas_are_proportional_and_tile_the_rect() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(600.0, 400.0));
        let cases: &[&[f64]] = &[
            &[1.0],
            &[6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0],
            &[5.0, 5.0, 5.0, 5.0],
            &[100.0, 1.0, 1.0, 1.0],
            &[1e9, 1.0, 1.0],
            &[3.0, 2.0, 0.0, 0.0],
            &[1.0, 4.0, 2.0, 8.0],
        ];
        for &weights in cases {
            let rects = squarify(weights, rect);
            assert_eq!(rects.len(), weights.len(), "{weights:?}");
            let total: f64 = weights.iter().sum();
            let covered: f64 = rects.iter().map(|r| area(*r)).sum();
            assert!((covered - area(rect)).abs() < 1.0, "{weights:?}: {covered}");
            for (r, w) in rects.iter().zip(weights) {
                let expected = w / total * area(rect);
                assert!(
                    (area(*r) - expected).abs() <= 0.5 + expected * 1e-4,
                    "{weights:?}: {r:?} for {w}"
                );
                assert!(rect.expand(1e-3).contains_rect(*r), "{weights:?}: {r:?}");
            }
            for i in 0..rects.len() {
                for j in i + 1..rects.len() {
                    let overlap = area(rects[i].intersect(rects[j]));
                    assert!(overlap < 1e-2, "{weights:?}: {i} and {j} overlap");
                }
            }
        }
    }

    #[test]
    fn squarify_lays_out_the_paper_example_squarer_than_slicing() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(6.0, 4.0));
        let weights = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0];
        let rects = squarify(&weights, rect);

        assert_eq!(rects[0], Rect::from_min_max(pos2(0.0, 0.0), pos2(3.0, 2.0)));
        assert_eq!(rects[1], Rect::from_min_max(pos2(0.0, 2.0), pos2(3.0, 4.0)));
        let worst = rects.iter().map(|r| aspect(*r)).fold(0.0, f64::max);
        let sliced_worst = weights
            .iter()
            .map(|w| aspect(Rect::from_min_size(Pos2::ZERO, vec2(*w as f32 / 4.0, 4.0))))
            .fold(0.0, f64::max);
        assert!(worst < 3.0, "{worst}");
        assert!(worst < sliced_worst);
    }

    #[test]
    fn map_tree_from_rows_nested_and_flat_agree() {
        let nested = nested_rows();
        let files_only: Vec<_> = nested.iter().filter(|r| !r.is_dir).cloned().rev().collect();

        let tree = MapTree::build(&nested, sizes_from(SIZES));
        let flat = MapTree::build(&files_only, sizes_from(SIZES));

        assert_eq!(shape(&tree, &nested), shape(&flat, &files_only));
        let a = node_at(&tree, &nested, "a");
        assert_eq!(tree.nodes[a].weight, 600 + 100 + 50);
        assert_eq!(tree.nodes[a].sizes, [700, 650]);
        assert_eq!(tree.nodes[a].files, 3);
        assert_eq!(tree.nodes[ROOT].weight, 600 + 100 + 50 + 30 + 20);
        let children: Vec<_> = tree.nodes[ROOT]
            .children
            .iter()
            .map(|&c| tree.path(&nested, c))
            .collect();
        assert_eq!(children, ["a", "c.txt", "d.txt"], "largest first");
    }

    #[test]
    fn empty_files_and_folders_keep_a_weight() {
        let rows = vec![
            dir("", DiffState::Same(0, 0)),
            dir("empty", DiffState::Same(1, 1)),
            file("zero.txt", DiffState::Same(2, 2)),
        ];
        let tree = MapTree::build(&rows, |_| [0, 0]);

        assert_eq!(tree.nodes[node_at(&tree, &rows, "empty")].weight, 1);
        assert_eq!(tree.nodes[node_at(&tree, &rows, "zero.txt")].weight, 1);
        assert_eq!(tree.nodes[ROOT].weight, 2);
    }

    #[test]
    fn folders_missing_from_the_rows_take_their_state_from_their_files() {
        let rows = vec![
            file("mixed/a", DiffState::Same(0, 0)),
            file("mixed/b", DiffState::Different(1, 1)),
            file("same/a", DiffState::Same(2, 2)),
            file("same/b", DiffState::Similar(3, 3)),
            file("left/a", DiffState::OnlyInFirst(4)),
            file("left/b", DiffState::OnlyInFirst(5)),
            file("half/a", DiffState::OnlyInFirst(6)),
            file("half/b", DiffState::Pending(7, 7)),
            file("wait/a", DiffState::Pending(8, 8)),
            file("wait/b", DiffState::Similar(9, 9)),
        ];
        let tree = MapTree::build(&rows, |_| [1, 1]);
        let state = |path| tree.nodes[node_at(&tree, &rows, path)].state;

        assert_eq!(state("mixed"), CellState::Different);
        assert_eq!(state("same"), CellState::Similar);
        assert_eq!(state("left"), CellState::OnlyInFirst);
        assert_eq!(state("half"), CellState::Different);
        assert_eq!(state("wait"), CellState::Pending);
        assert_eq!(state(""), CellState::Different);
    }

    #[test]
    fn zoom_path_resolves_to_subtree_and_falls_back_when_missing() {
        let rows = nested_rows();
        let tree = MapTree::build(&rows, sizes_from(SIZES));
        let resolved = |zoom| tree.path(&rows, tree.resolve(&rows, zoom));

        assert_eq!(resolved(""), "");
        assert_eq!(resolved("a"), "a");
        assert_eq!(resolved("a/b"), "a/b");
        assert_eq!(resolved("a/b/gone"), "a/b");
        assert_eq!(resolved("a/b/x.txt"), "a/b", "files are not zoom roots");
        assert_eq!(resolved("gone/a"), "");
        assert_eq!(
            tree.ancestors(tree.resolve(&rows, "a/b")),
            [
                ROOT,
                node_at(&tree, &rows, "a"),
                node_at(&tree, &rows, "a/b")
            ]
        );
    }

    const PARAMS: LayoutParams = LayoutParams {
        header: 16.0,
        pad: 2.0,
        min_side: 4.0,
        visible: Rect::EVERYTHING,
    };

    #[test]
    fn hit_test_returns_deepest_cell_and_none_outside() {
        let rows = nested_rows();
        let tree = MapTree::build(&rows, sizes_from(SIZES));
        let rect = Rect::from_min_size(pos2(5.0, 5.0), vec2(800.0, 600.0));
        let cells = layout(&tree, ROOT, rect, PARAMS);
        let cell_of = |path| {
            let node = node_at(&tree, &rows, path);
            *cells.iter().find(|c| c.node == node).unwrap()
        };

        let big = cell_of("a/big.bin");
        assert_eq!(big.kind, CellKind::File);
        assert_eq!(
            cell_at(&cells, big.rect.center()).map(|i| cells[i]),
            Some(big)
        );
        let a = cell_of("a");
        assert_eq!(a.kind, CellKind::Folder { header: true });
        let in_header = pos2(a.rect.center().x, a.rect.top() + PARAMS.header / 2.0);
        assert_eq!(cell_at(&cells, in_header).map(|i| cells[i]), Some(a));
        assert!(
            cells
                .iter()
                .all(|c| rect.expand(1e-3).contains_rect(c.rect))
        );
        assert_eq!(cell_at(&cells, pos2(1.0, 1.0)), None);
        assert_eq!(cell_at(&cells, pos2(900.0, 300.0)), None);
    }

    #[test]
    fn lod_merges_cells_below_min_size_into_rest() {
        let mut rows = vec![file("huge.bin", DiffState::Different(0, 0))];
        rows.extend((0..50).map(|i| file(&format!("tiny_{i:02}"), DiffState::Same(i, i))));
        let tree = MapTree::build(&rows, |row| {
            if row.rel_path == "huge.bin" {
                [1_000_000, 0]
            } else {
                [1, 1]
            }
        });
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
        let cells = layout(&tree, ROOT, rect, PARAMS);

        assert_eq!(cells.len(), 2, "{cells:?}");
        assert_eq!(cells[0].node, node_at(&tree, &rows, "huge.bin"));
        assert_eq!(cells[1].kind, CellKind::Rest { count: 50 });
        assert_eq!(cells[1].node, ROOT);
        assert!(area(cells[1].rect) > 0.0);
    }

    #[test]
    fn a_folder_too_small_for_its_entries_is_one_closed_cell() {
        let rows = nested_rows();
        let tree = MapTree::build(&rows, sizes_from(SIZES));
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(8.0, 8.0));
        let cells = layout(&tree, ROOT, rect, PARAMS);
        let a = node_at(&tree, &rows, "a");

        let a_cell = cells.iter().find(|c| c.node == a).unwrap();
        assert_eq!(a_cell.kind, CellKind::Closed);
        assert!(cells.iter().all(|c| tree.nodes[c.node].parent != a));
    }

    #[test]
    fn layout_culled_to_a_visible_rect_keeps_exactly_the_cells_touching_it() {
        let mut rows = nested_rows();
        let mut sizes: HashMap<String, [u64; 2]> =
            SIZES.iter().map(|(p, s)| (p.to_string(), *s)).collect();
        for i in 0..200 {
            let path = format!("a/b/n_{i:03}");
            sizes.insert(path.clone(), [1 << (i % 20), 3]);
            rows.push(file(&path, DiffState::Same(i, i)));
        }
        let tree = MapTree::build(&rows, |row| {
            sizes.get(&row.rel_path).copied().unwrap_or_default()
        });
        let rect = Rect::from_min_size(pos2(-900.0, -300.0), vec2(4000.0, 3000.0));
        let full = layout(&tree, ROOT, rect, PARAMS);
        assert!(full.iter().any(|c| matches!(c.kind, CellKind::Rest { .. })));
        for visible in [
            Rect::from_min_size(pos2(10.0, 20.0), vec2(800.0, 600.0)),
            Rect::from_min_size(pos2(2500.3, 1200.7), vec2(37.0, 900.0)),
            Rect::from_min_size(pos2(-5000.0, -5000.0), vec2(10.0, 10.0)),
        ] {
            let culled = layout(&tree, ROOT, rect, LayoutParams { visible, ..PARAMS });
            let touching: Vec<_> = full
                .iter()
                .copied()
                .filter(|cell| cell.rect.intersects(visible))
                .collect();
            assert_eq!(culled, touching, "{visible:?}");
        }
    }

    #[test]
    fn map_view_zooms_about_the_pointer_and_always_covers_the_viewport() {
        let viewport = Rect::from_min_size(pos2(10.0, 30.0), vec2(800.0, 500.0));
        let fraction = |view: MapView, at: Pos2| {
            let shown = view.virtual_rect(viewport);
            (at - shown.min) / shown.size()
        };
        let covers = |view: MapView, viewport: Rect| {
            view.virtual_rect(viewport)
                .expand(1e-3)
                .contains_rect(viewport)
        };
        let pointers = [
            viewport.center(),
            viewport.min,
            viewport.max,
            pos2(100.0, 400.0),
            pos2(790.0, 40.0),
        ];
        for at in pointers {
            let mut view = MapView::default();
            for factor in [1.5, 3.0, 10.0, 0.7] {
                let before = fraction(view, at);
                view = view.zoomed_about(at, factor, viewport);
                assert!(
                    (fraction(view, at) - before).length() < 1e-4,
                    "{at:?} x{factor}"
                );
                assert!(covers(view, viewport), "{at:?} x{factor}: {view:?}");
            }
            assert_eq!(view.zoomed_about(at, 1e9, viewport).scale, MAX_SCALE);
            let out = view.zoomed_about(at, 0.5, viewport);
            assert!(covers(out, viewport), "{at:?}: {out:?}");
            assert_eq!(view.zoomed_about(at, 1e-9, viewport), MapView::default());

            let smaller = Rect::from_min_size(viewport.min, viewport.size() * 0.3);
            let larger = Rect::from_min_size(viewport.min, viewport.size() * 2.0);
            for resized in [smaller, larger] {
                let kept = view.clamped(resized);
                assert_eq!(kept.scale, view.scale);
                assert!(covers(kept, resized), "{at:?}: {kept:?} in {resized:?}");
            }
        }
    }

    struct MapHarness {
        _dirs: [tempfile::TempDir; 2],
        views: [Option<FileSystemView>; 2],
        rows: Vec<VisibleRowTwoFolderDiff>,
        map: TreeMap,
        cursor: TreeCursor,
        ctx: egui::Context,
        compare: TreeCompare,
        config: DiffToolConfig,
        open_file: OpenFileSettings,
        message: Option<ToolMessage>,
        root_requests: RootRequests,
        file_pairs: FilePairs,
        picks: ComparePicks,
        likeness: bool,
        time: f64,
        modifiers: egui::Modifiers,
        actions: Vec<FolderAction>,
    }

    impl MapHarness {
        fn new(files: &[(&str, usize)]) -> Self {
            use std::sync::Arc;
            use zcommon::kinds::KindTable;
            use zdiff_folder::{comparison::PairState, filter::PathFilter, fs::FileSystemModel};

            let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
            for dir in &dirs {
                for (path, size) in files {
                    let path = dir.path().join(path);
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(path, vec![b'x'; *size]).unwrap();
                }
            }
            let views = dirs.each_ref().map(|dir| {
                Some(FileSystemView::new(Arc::new(
                    FileSystemModel::new(dir.path()).unwrap(),
                )))
            });
            let rows = FileSystemView::build_two_folder_diff_rows(
                views[0].as_ref(),
                views[1].as_ref(),
                &PathFilter::default(),
                &KindTable::default(),
                &Default::default(),
                &[],
                |_, _| (Some(PairState::Different), None),
                |_, _| None,
            )
            .unwrap();
            Self {
                _dirs: dirs,
                views,
                rows,
                map: TreeMap::default(),
                cursor: TreeCursor::default(),
                ctx: egui::Context::default(),
                compare: TreeCompare::default(),
                config: DiffToolConfig {
                    tools: vec![zdiff_folder::external_diff_tool::DiffTool {
                        name: "Missing".to_string(),
                        exe_path: "zdiff-folder-test-missing-tool.exe".into(),
                        template: "{left} {right}".to_string(),
                        kinds: Vec::new(),
                    }],
                    rules: Vec::new(),
                    default_tool: "Missing".to_string(),
                    mark_undiffable: false,
                },
                open_file: OpenFileSettings::default(),
                message: None,
                root_requests: RootRequests::default(),
                file_pairs: FilePairs::default(),
                picks: ComparePicks::default(),
                likeness: false,
                time: 0.0,
                modifiers: egui::Modifiers::NONE,
                actions: Vec::new(),
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some(self.time),
                modifiers: self.modifiers,
                events,
                ..Default::default()
            };
            let [view_1, view_2] = &mut self.views;
            let _ = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    self.map.ui(
                        ui,
                        MapCtx {
                            file_system_1_view: view_1,
                            file_system_2_view: view_2,
                            rows: &self.rows,
                            rows_id: RowsId::default(),
                            likeness: self.likeness,
                            compare: &self.compare,
                            diff_tool_config: &self.config,
                            open_file: &self.open_file,
                            tool_message: &mut self.message,
                            root_requests: &mut self.root_requests,
                            file_pairs: &mut self.file_pairs,
                            compare_picks: &mut self.picks,
                            open_keys: None,
                            cursor: &mut self.cursor,
                            keyboard_taken: false,
                            actions: &self.actions,
                        },
                    );
                });
            });
        }

        fn cells(&self) -> &[MapCell] {
            &self.map.cells.as_ref().unwrap().1
        }

        fn viewport(&self) -> Rect {
            self.map.cells.as_ref().unwrap().0.params.visible
        }

        fn path_at(&self, pos: Pos2) -> &str {
            let tree = &self.map.tree.as_ref().unwrap().1;
            let cell = self.cells()[cell_at(self.cells(), pos).unwrap()];
            tree.path(&self.rows, cell.node)
        }

        fn point_on(&self, path: &str) -> Pos2 {
            let tree = &self.map.tree.as_ref().unwrap().1;
            let cell = self
                .cells()
                .iter()
                .find(|cell| {
                    !matches!(cell.kind, CellKind::Rest { .. })
                        && tree.path(&self.rows, cell.node) == path
                })
                .unwrap_or_else(|| panic!("no cell for {path}"));
            let shown = cell.rect.intersect(self.viewport());
            match cell.kind {
                CellKind::Folder { .. } => pos2(shown.center().x, cell.rect.top() + 1.0),
                _ => shown.center(),
            }
        }

        fn clicks_at(&mut self, pos: Pos2, button: egui::PointerButton, count: usize) {
            let modifiers = self.modifiers;
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            };
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            for _ in 0..count {
                self.frame(vec![event(true)]);
                self.frame(vec![event(false)]);
            }
            self.frame(Vec::new());
        }

        fn clicks(&mut self, path: &str, count: usize) {
            let pos = self.point_on(path);
            self.clicks_at(pos, egui::PointerButton::Primary, count);
        }

        fn zoom_at(&mut self, pos: Pos2, factor: f32) {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![egui::Event::Zoom(factor)]);
        }

        fn wheel_at(&mut self, pos: Pos2, delta: f32) {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, delta),
                modifiers: egui::Modifiers::NONE,
            }]);
            for _ in 0..10 {
                self.frame(Vec::new());
            }
        }

        fn drag(&mut self, from: Pos2, by: Vec2) {
            let event = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.frame(vec![event(from, true)]);
            for step in 1..=4 {
                self.frame(vec![egui::Event::PointerMoved(
                    from + by * step as f32 / 4.0,
                )]);
            }
            self.frame(vec![event(from + by, false)]);
            self.frame(Vec::new());
        }

        fn backspace(&mut self) {
            self.frame(vec![egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            self.frame(Vec::new());
        }

        fn click(&mut self, path: &str) {
            self.clicks(path, 1);
        }

        fn collapse(&mut self, path: &str) {
            let row = self.rows.iter().find(|row| row.rel_path == path).unwrap();
            let ids = [row.diff_state.first(), row.diff_state.second()];
            for (view, id) in self.views.iter_mut().zip(ids) {
                view.as_mut().unwrap().collapsed.insert(id.unwrap(), true);
            }
        }

        fn collapsed(&self, path: &str) -> [bool; 2] {
            let row = self.rows.iter().find(|row| row.rel_path == path).unwrap();
            let ids = [row.diff_state.first(), row.diff_state.second()];
            [0, 1].map(|side| {
                self.views[side]
                    .as_ref()
                    .unwrap()
                    .is_collapsed(ids[side].unwrap())
            })
        }
    }

    #[test]
    fn with_likeness_on_boxes_take_their_rows_likeness_and_lose_it_when_off() {
        let mut map = MapHarness::new(&[("a/x.txt", 3000), ("a/y.txt", 1000), ("b/z.txt", 2000)]);
        for row in &mut map.rows {
            match row.rel_path.as_str() {
                "a" => row.folder_likeness = Some(FolderLikeness::Known(0.25)),
                "b" => row.folder_likeness = Some(FolderLikeness::Unknown),
                "a/y.txt" => {
                    let DiffState::Different(left, right) = row.diff_state else {
                        unreachable!()
                    };
                    row.diff_state = DiffState::Same(left, right);
                }
                _ => {}
            }
        }
        let likeness = |map: &MapHarness| {
            let tree = &map.map.tree.as_ref().unwrap().1;
            ["a", "a/x.txt", "a/y.txt", "b", "b/z.txt"]
                .map(|path| tree.nodes[node_at(tree, &map.rows, path)].likeness)
        };

        map.frame(Vec::new());
        assert_eq!(likeness(&map), [None; 5]);

        map.likeness = true;
        map.frame(Vec::new());
        assert_eq!(likeness(&map), [Some(0.25), None, Some(1.0), None, None]);

        map.likeness = false;
        map.frame(Vec::new());
        assert_eq!(likeness(&map), [None; 5]);
    }

    #[test]
    fn only_differing_files_already_read_show_where_they_differ() {
        let mut map = MapHarness::new(&[("a/x.bin", 3000), ("same.bin", 1000), ("sim.bin", 1000)]);
        for row in &mut map.rows {
            let (Some(left), Some(right)) = (row.diff_state.first(), row.diff_state.second())
            else {
                continue;
            };
            match row.rel_path.as_str() {
                "same.bin" => row.diff_state = DiffState::Same(left, right),
                "sim.bin" => row.diff_state = DiffState::Similar(left, right),
                _ => {}
            }
        }
        let views = [map.views[0].as_ref(), map.views[1].as_ref()];
        let differs = |path: &str| {
            let row = map.rows.iter().find(|row| row.rel_path == path).unwrap();
            shows_where_it_differs(row, row_nodes(row, views), &map.compare)
        };

        assert!(differs("a/x.bin"));
        assert!(!differs("a"), "folders");
        assert!(!differs("same.bin"));
        assert!(
            !differs("sim.bin"),
            "a Similar pair before its compare is never read"
        );
    }

    #[test]
    fn clicks_select_files_zoom_into_folders_and_backspace_zooms_out() {
        let mut map = MapHarness::new(&[
            ("a/x.txt", 3000),
            ("a/sub/y.txt", 2000),
            ("a/sub/z.txt", 1000),
            ("big.bin", 4000),
        ]);
        map.collapse("a");
        map.collapse("a/sub");
        map.frame(Vec::new());

        map.click("big.bin");
        assert_eq!(map.cursor, TreeCursor::at("big.bin"));
        assert_eq!(map.map.zoom, "");

        map.click("a");
        assert_eq!(map.map.zoom, "a");
        assert_eq!(map.cursor, TreeCursor::at("a"));
        assert_eq!(
            map.collapsed("a"),
            [true, true],
            "a selected folder stays folded"
        );

        map.click("a/sub/y.txt");
        assert_eq!(map.cursor, TreeCursor::at("a/sub/y.txt"));
        assert_eq!(map.map.zoom, "a");
        assert_eq!(map.collapsed("a"), [false, false]);
        assert_eq!(map.collapsed("a/sub"), [false, false]);

        let backspace = egui::Event::Key {
            key: egui::Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        map.frame(vec![backspace]);
        assert_eq!(map.map.zoom, "");
        assert_eq!(map.cursor, TreeCursor::at("a/sub/y.txt"));
    }

    fn left(rel_path: &str) -> Pick {
        Pick {
            side: Side::Folder1,
            rel_path: rel_path.to_owned(),
        }
    }

    #[test]
    fn a_right_click_selects_without_zooming_and_a_ctrl_click_makes_the_selected_file_the_source() {
        let mut map = MapHarness::new(&[("a/x.txt", 3000), ("a/y.txt", 1000), ("b.bin", 4000)]);
        map.frame(Vec::new());

        let folder = map.point_on("a");
        map.clicks_at(folder, egui::PointerButton::Secondary, 1);
        assert_eq!(map.cursor, TreeCursor::at("a"));
        assert_eq!(map.map.zoom, "");
        assert_eq!(map.map.menu_row.as_deref(), Some("a"));
        let file = map.point_on("a/y.txt");
        map.clicks_at(file, egui::PointerButton::Secondary, 1);
        assert_eq!(map.cursor, TreeCursor::at("a/y.txt"));
        assert_eq!(map.map.menu_row.as_deref(), Some("a/y.txt"));

        map.modifiers = egui::Modifiers::COMMAND;
        map.click("a");
        assert_eq!(map.cursor, TreeCursor::at("a/y.txt"));
        assert_eq!(map.map.zoom, "", "a folder is not picked or zoomed into");
        map.click("b.bin");
        assert_eq!(map.cursor, TreeCursor::at("b.bin"));
        assert_eq!(map.message, None);
        assert_eq!(
            map.picks.open(),
            Some(PickOpen::Diff([left("a/y.txt"), left("b.bin")]))
        );

        map.modifiers = egui::Modifiers::NONE;
        map.click("a/y.txt");
        assert_eq!(map.cursor, TreeCursor::at("b.bin"), "a click on the Source keeps the picks");
        map.modifiers = egui::Modifiers::COMMAND;
        map.click("a/y.txt");
        assert!(map.picks.is_empty());
    }

    #[test]
    fn a_ctrl_click_on_an_outlined_box_unpicks_it_whichever_side_is_picked() {
        let mut map = MapHarness::new(&[("x.txt", 3000), ("y.txt", 1000)]);
        let [x, y] = [[Some("x.txt"); 2], [Some("y.txt"); 2]];
        map.frame(Vec::new());
        map.modifiers = egui::Modifiers::COMMAND;

        map.picks.click(PickClick::Plain, 1, x);
        map.picks.click(PickClick::Ctrl, 0, y);
        map.click("x.txt");
        assert!(map.picks.is_empty(), "the right side, picked in the tree");

        map.picks.click(PickClick::Plain, 0, x);
        map.picks.click(PickClick::CtrlAlt, 1, x);
        map.picks.click(PickClick::Ctrl, 0, y);
        map.click("x.txt");
        assert!(map.picks.is_empty(), "both sides, as Source and Base");

        map.click("x.txt");
        map.click("y.txt");
        assert_eq!(map.picks.open(), Some(PickOpen::Diff([left("x.txt"), left("y.txt")])));
    }

    #[test]
    fn a_ctrl_alt_click_on_a_box_picks_the_base_without_selecting_it_and_again_unpicks_it() {
        let mut map = MapHarness::new(&[("x.txt", 3000), ("y.txt", 1000), ("z.txt", 2000)]);
        map.frame(Vec::new());
        map.click("x.txt");
        map.modifiers = egui::Modifiers::COMMAND;
        map.click("y.txt");

        map.modifiers = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        map.click("z.txt");
        assert_eq!(map.cursor, TreeCursor::at("y.txt"));
        assert_eq!(
            map.picks.open(),
            Some(PickOpen::Merge([left("z.txt"), left("x.txt"), left("y.txt")]))
        );
        map.click("z.txt");
        assert_eq!(map.picks.open(), Some(PickOpen::Diff([left("x.txt"), left("y.txt")])));
    }

    #[test]
    fn a_double_click_on_the_source_or_target_box_opens_their_diff() {
        let mut map = MapHarness::new(&[("x.txt", 3000), ("y.txt", 1000)]);
        map.config = DiffToolConfig::default();
        let source_and_target = ["x.txt", "y.txt"]
            .map(|name| zdiff::universal_path::UniversalPath::Local(map._dirs[0].path().join(name)));
        map.frame(Vec::new());
        map.click("x.txt");
        map.modifiers = egui::Modifiers::COMMAND;
        map.click("y.txt");
        map.modifiers = egui::Modifiers::NONE;
        for path in ["x.txt", "y.txt"] {
            map.message = None;
            map.clicks(path, 2);
            let opened = map.message.take().and_then(|message| message.open_in_app);
            assert_eq!(opened.as_ref(), Some(&source_and_target), "{path}");
        }
    }

    #[test]
    fn a_zoomed_in_map_under_the_pointer_claims_the_mouse_back_button() {
        let mut map = MapHarness::new(&[("a/x.txt", 3000), ("a/y.txt", 1000), ("b.bin", 4000)]);
        map.collapse("a");
        map.frame(Vec::new());
        let pos = map.point_on("b.bin");
        map.frame(vec![egui::Event::PointerMoved(pos)]);
        assert!(!take_mouse_back_claim(&map.ctx), "not zoomed in");

        map.click("a");
        assert_eq!(map.map.zoom, "a");
        assert!(take_mouse_back_claim(&map.ctx));
        assert!(!take_mouse_back_claim(&map.ctx), "taken once per frame");

        map.frame(vec![egui::Event::PointerGone]);
        map.frame(Vec::new());
        assert!(!take_mouse_back_claim(&map.ctx), "pointer left the map");

        let back = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Extra1,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        map.frame(vec![egui::Event::PointerMoved(pos)]);
        map.frame(vec![back(true)]);
        map.frame(vec![back(false)]);
        assert_eq!(map.map.zoom, "");
        map.frame(Vec::new());
        assert!(!take_mouse_back_claim(&map.ctx), "zoomed out");
    }

    #[test]
    fn double_clicking_a_file_opens_its_diff_and_a_folder_zooms_one_level() {
        let mut map = MapHarness::new(&[("a/sub/y.txt", 2000), ("big.bin", 1000)]);
        map.frame(Vec::new());

        map.clicks("a", 2);
        assert_eq!(map.map.zoom, "a");
        assert_eq!(map.cursor, TreeCursor::at("a"));
        assert_eq!(map.message, None);

        map.frame(vec![egui::Event::Key {
            key: egui::Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        map.frame(Vec::new());
        map.clicks("big.bin", 2);
        assert_eq!(map.cursor, TreeCursor::at("big.bin"));
        let error = map.message.and_then(|message| message.error).unwrap();
        assert!(error.contains("diffing failed"), "{error}");
    }

    #[test]
    fn scrolling_zooms_in_until_merged_entries_become_boxes_and_back_out_to_fit() {
        let names: Vec<String> = (0..200).map(|i| format!("tiny_{i:03}")).collect();
        let mut files = vec![("huge.bin", 50_000)];
        files.extend(names.iter().map(|name| (name.as_str(), 1)));
        let mut map = MapHarness::new(&files);
        map.frame(Vec::new());
        let rest = map
            .cells()
            .iter()
            .find(|cell| matches!(cell.kind, CellKind::Rest { .. }))
            .expect("tiny files merged at fit")
            .rect
            .center();

        map.wheel_at(rest, 300.0);
        assert!(map.map.view.scale > 4.0, "{:?}", map.map.view);
        assert!(
            map.path_at(rest).starts_with("tiny_"),
            "{}",
            map.path_at(rest)
        );
        assert!(
            map.cells()
                .iter()
                .all(|cell| !matches!(cell.kind, CellKind::Rest { .. }))
        );

        map.wheel_at(rest, -3000.0);
        assert_eq!(map.map.view, MapView::default());
        assert!(
            map.cells()
                .iter()
                .any(|cell| matches!(cell.kind, CellKind::Rest { .. }))
        );
    }

    #[test]
    fn a_zoomed_map_pans_on_drag_and_fits_on_middle_click_backspace_and_folder_click() {
        let mut map = MapHarness::new(&[("a/x.txt", 3000), ("a/y.txt", 1000), ("b.bin", 5000)]);
        map.frame(Vec::new());
        let center = map.viewport().center();
        let at_center = map.path_at(center).to_owned();

        map.zoom_at(center, 2.0);
        let zoomed = map.map.view;
        assert_eq!(zoomed.scale, 2.0);
        assert_eq!(map.path_at(center), at_center);
        map.drag(center, vec2(-40.0, 0.0));
        assert!(map.map.view.pan.x < zoomed.pan.x, "{:?}", map.map.view);
        assert_eq!(map.map.view.pan.y, zoomed.pan.y);
        assert_eq!(map.cursor, TreeCursor::default());
        assert_eq!(map.map.zoom, "");
        assert_eq!(map.message, None);

        map.click("b.bin");
        assert_eq!(map.cursor, TreeCursor::at("b.bin"));
        assert_eq!(map.map.view.scale, 2.0);
        assert!(take_mouse_back_claim(&map.ctx));

        map.clicks_at(center, egui::PointerButton::Middle, 1);
        assert_eq!(map.map.view, MapView::default());

        map.zoom_at(center, 2.0);
        map.backspace();
        assert_eq!(map.map.view, MapView::default());
        assert_eq!(map.map.zoom, "");

        let header = map.point_on("a");
        map.zoom_at(header, 2.0);
        assert_eq!(map.map.view.scale, 2.0);
        map.clicks_at(header, egui::PointerButton::Primary, 1);
        assert_eq!(map.map.zoom, "a");
        assert_eq!(map.map.view, MapView::default());

        map.zoom_at(center, 3.0);
        map.backspace();
        assert_eq!(map.map.zoom, "a");
        assert_eq!(map.map.view, MapView::default());
        map.backspace();
        assert_eq!(map.map.zoom, "");
    }
}
