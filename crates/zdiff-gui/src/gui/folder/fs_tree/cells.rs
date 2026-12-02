use super::*;

pub(super) fn on_row_item_clicked(
    file_system_1_view: Option<&FileSystemView>,
    file_system_2_view: Option<&FileSystemView>,
    entry: &VisibleRowTwoFolderDiff,
    config: &DiffToolConfig,
) -> Option<ToolMessage> {
    log::info!("on_row_iten_clicked");

    let path1 = entry.diff_state.first();
    let path2 = entry.diff_state.second();

    match (path1, path2) {
        (None, None) => panic!("should not have a row if both paths are none"),
        (None, Some(p)) | (Some(p), None) => {
            log::info!("nothing to diff, only in one tree {:?}", p);
            None
        }
        (Some(path1), Some(path2)) => {
            let mut message = ToolMessage::default();
            let Some(diff_tool) =
                config.choose_tool(&KindTable::default(), Path::new(&entry.rel_path))
            else {
                let error = format!(
                    "diffing failed: default diff tool {:?} is missing",
                    config.default_tool
                );
                log::error!("{error}");
                message.error = Some(error);
                return Some(message);
            };
            if config.mark_undiffable
                && let Some(reason) = cant_diff(entry.file_kinds, diff_tool)
            {
                let warning = format!("{}: opening anyway, {reason}", entry.rel_path);
                log::warn!("{warning}");
                message.warning = Some(warning);
            }
            let both_views = "rows with both sides are built from both views";
            let (left_model, right_model) = (
                &file_system_1_view.expect(both_views).file_system,
                &file_system_2_view.expect(both_views).file_system,
            );
            let side =
                |model: &FileSystemModel, id: FsNodeId| (model.content().clone(), model.path(id));
            let sides = [side(left_model, path1), side(right_model, path2)];
            if diff_tool.is_bundled() {
                open_in_app(&mut message, sides.map(Some), "diffing", &entry.rel_path);
                return Some(message);
            }
            let exe = match resolve_tool_exe(&diff_tool.exe_path) {
                Ok(exe) => exe,
                Err(err) => {
                    let error = format!("diffing failed: {err}");
                    log::error!("{error}");
                    message.error = Some(error);
                    return Some(message);
                }
            };
            if sides.iter().any(|(content, _)| is_revision(content)) {
                message.status = Some(format!("Fetching {}...", entry.rel_path));
                revision_open::spawn(RevisionOpen {
                    tool: diff_tool.clone(),
                    exe,
                    sides,
                    rel_path: entry.rel_path.clone(),
                    warning: message.warning.clone(),
                });
                return Some(message);
            }
            let [Some(left), Some(right)] = sides.each_ref().map(|(_, path)| path.to_str()) else {
                let error = format!(
                    "diffing failed: {} is not valid Unicode, so it can't be passed to {}",
                    entry.rel_path, diff_tool.name
                );
                log::error!("{error}");
                message.error = Some(error);
                return Some(message);
            };
            let (left_name, _) = folder_labels(entry.side_rel_path(0));
            let (_, right_name) = folder_labels(entry.side_rel_path(1));
            let result = open_diff_tool(
                &exe,
                diff_tool,
                &DiffPair {
                    left,
                    right,
                    left_name: &left_name,
                    right_name: &right_name,
                },
            );
            match result {
                Ok(child) => wait_in_background(child),
                Err(err) => {
                    // The spawn error doesn't name the program.
                    let error = format!(
                        "diffing failed: {} ({}): {err}",
                        diff_tool.name,
                        exe.display()
                    );
                    log::error!("{error}");
                    message.error = Some(error);
                }
            }
            (message != ToolMessage::default()).then_some(message)
        }
    }
}

// Every in-app open, a diff or a file alone, goes through here.
fn open_in_app(
    message: &mut ToolMessage,
    sides: [Option<(ContentSource, PathBuf)>; 2],
    what: &str,
    rel_path: &str,
) {
    match sides.map(|side| side.map_or(Ok(UniversalPath::default()), in_app_path)) {
        [Ok(left), Ok(right)] => message.open_in_app = Some([left, right]),
        [Err(err), _] | [_, Err(err)] => {
            let error = format!("{what} failed: {rel_path}: {err}");
            log::error!("{error}");
            message.error = Some(error);
        }
    }
}

pub(crate) fn in_app_path((content, path): (ContentSource, PathBuf)) -> io::Result<UniversalPath> {
    match content {
        ContentSource::Disk => Ok(UniversalPath::Local(path)),
        ContentSource::Git(content) => {
            git_node(&content, &path).map(|(file, revision)| UniversalPath::Git(file, revision))
        }
        ContentSource::Depot(content) => depot_node(&content, &path)
            .map(|(file, revision)| UniversalPath::Depot(file, Some(revision))),
    }
}

pub(crate) fn node_copy_path(view: &FileSystemView, id: FsNodeId) -> io::Result<UniversalPath> {
    let model = &view.file_system;
    let path = model.path(id);
    match model.content() {
        ContentSource::Depot(content) if model.get_node(id).is_some_and(FsNode::is_dir) => {
            let (folder, revision) = depot_folder_node(content, &path)?;
            Ok(UniversalPath::Depot(folder, revision))
        }
        content => in_app_path((content.clone(), path)),
    }
}

pub(crate) fn copy_side(
    picks: &ComparePicks,
    views: [Option<&FileSystemView>; 2],
    entry: &VisibleRowTwoFolderDiff,
) -> usize {
    picks
        .selected_side(row_files(views, entry), row_folders(views, entry))
        .unwrap_or_else(|| left_else_right(entry))
}

pub(crate) fn copy_row_side(
    ctx: &egui::Context,
    views: [Option<&FileSystemView>; 2],
    entry: &VisibleRowTwoFolderDiff,
    side: usize,
) {
    let ids = [entry.diff_state.first(), entry.diff_state.second()];
    let (view, id) = views[side]
        .zip(ids[side])
        .expect("the copied side has the row's node");
    match node_copy_path(view, id) {
        Ok(path) => clipboard::copy_paths(ctx, &[path]),
        Err(err) => log::error!("Copy failed: {err}"),
    }
}

pub(crate) fn picked_file<'a>(
    views: [Option<&'a FileSystemView>; 2],
    pick: &Pick,
) -> Option<(&'a FileSystemView, FsNodeId)> {
    let view = match pick.side {
        Side::Folder1 => views[0],
        Side::Folder2 => views[1],
    }?;
    let model = &view.file_system;
    let mut id = model.get_root_node_id();
    for name in pick.rel_path.split('/') {
        id = *model.get_node(id)?.children()?.iter().find(|&&child| {
            model
                .get_node(child)
                .is_some_and(|node| node.display_name() == name)
        })?;
    }
    model.get_node(id)?.is_file().then_some((view, id))
}

pub(crate) fn open_picks(
    views: [Option<&FileSystemView>; 2],
    open: &PickOpen,
    config: &DiffToolConfig,
) -> Option<ToolMessage> {
    match open {
        PickOpen::Diff(pair) => open_picked_diff(views, pair, config),
        PickOpen::Merge(trio) => Some(match picked_merge(views, trio) {
            Ok(request) => ToolMessage {
                open_merge: Some(request),
                ..ToolMessage::default()
            },
            Err(err) => {
                let error = format!("merging failed: {err}");
                log::error!("{error}");
                ToolMessage {
                    error: Some(error),
                    ..ToolMessage::default()
                }
            }
        }),
    }
}

// Always the in-app merge view: the external tool settings only describe diffs.
fn picked_merge(
    views: [Option<&FileSystemView>; 2],
    [base, source, target]: &[Pick; 3],
) -> Result<MergeRequest, String> {
    let path = |pick: &Pick| {
        let (view, id) = picked_file(views, pick)
            .ok_or_else(|| format!("{} is no longer there", pick.rel_path))?;
        let model = &view.file_system;
        in_app_path((model.content().clone(), model.path(id)))
            .map_err(|err| format!("{}: {err}", pick.rel_path))
    };
    let output = path(target)?;
    merge_pane::check_output(&output).map_err(|_| {
        format!(
            "the Target {} is the merge output, so it must be a file on disk",
            target.rel_path
        )
    })?;
    Ok(MergeRequest {
        base: Some(path(base)?),
        theirs: path(source)?,
        yours: output.clone(),
        output,
    })
}

// Opened as a manually paired row, whose two files may be in one view.
fn open_picked_diff(
    views: [Option<&FileSystemView>; 2],
    pair: &[Pick; 2],
    config: &DiffToolConfig,
) -> Option<ToolMessage> {
    let [Some((left_view, left)), Some((right_view, right))] =
        pair.each_ref().map(|pick| picked_file(views, pick))
    else {
        let error = format!(
            "diffing failed: {} or {} is no longer there",
            pair[0].rel_path, pair[1].rel_path
        );
        log::error!("{error}");
        return Some(ToolMessage {
            error: Some(error),
            ..ToolMessage::default()
        });
    };
    let kinds = KindTable::default();
    let entry = VisibleRowTwoFolderDiff {
        rel_path: pair[0].rel_path.clone(),
        is_dir: false,
        depth: 0,
        diff_state: DiffState::Different(left, right),
        file_kinds: pair
            .each_ref()
            .map(|pick| Some(kinds.kind(file_extension(&pick.rel_path)))),
        blueprints: [false, false],
        folder_likeness: None,
        manually_paired_with: Some(pair[1].rel_path.clone()),
    };
    on_row_item_clicked(Some(left_view), Some(right_view), &entry, config)
}

fn row_paths<'a>(
    views: [Option<&FileSystemView>; 2],
    entry: &'a VisibleRowTwoFolderDiff,
    kind: fn(&FsNode) -> bool,
) -> [Option<&'a str>; 2] {
    let ids = [entry.diff_state.first(), entry.diff_state.second()];
    [0, 1].map(|side| {
        let is_kind = side_node(views[side], ids[side]).is_some_and(kind);
        is_kind.then(|| entry.side_rel_path(side))
    })
}

pub(crate) fn row_files<'a>(
    views: [Option<&FileSystemView>; 2],
    entry: &'a VisibleRowTwoFolderDiff,
) -> [Option<&'a str>; 2] {
    row_paths(views, entry, FsNode::is_file)
}

pub(crate) fn row_folders<'a>(
    views: [Option<&FileSystemView>; 2],
    entry: &'a VisibleRowTwoFolderDiff,
) -> [Option<&'a str>; 2] {
    row_paths(views, entry, FsNode::is_dir)
}

pub(crate) fn left_else_right(entry: &VisibleRowTwoFolderDiff) -> usize {
    usize::from(entry.diff_state.first().is_none())
}

pub(crate) fn open_on_double_click(
    views: [Option<&FileSystemView>; 2],
    entry: &VisibleRowTwoFolderDiff,
    side: usize,
    config: &DiffToolConfig,
    settings: &OpenFileSettings,
) -> Option<ToolMessage> {
    let one_sided = entry.diff_state.first().is_none() || entry.diff_state.second().is_none();
    if one_sided && settings.double_click_opens_file {
        open_row_file(views, entry, side, settings)
    } else {
        on_row_item_clicked(views[0], views[1], entry, config)
    }
}

pub(crate) fn open_on_key(
    action: FolderAction,
    views: [Option<&FileSystemView>; 2],
    entry: &VisibleRowTwoFolderDiff,
    config: &DiffToolConfig,
    settings: &OpenFileSettings,
) -> Option<ToolMessage> {
    if action == FolderAction::OpenDiff {
        on_row_item_clicked(views[0], views[1], entry, config)
    } else {
        open_row_file(views, entry, left_else_right(entry), settings)
    }
}

pub(super) fn open_row_file(
    views: [Option<&FileSystemView>; 2],
    entry: &VisibleRowTwoFolderDiff,
    side: usize,
    settings: &OpenFileSettings,
) -> Option<ToolMessage> {
    let ids = [entry.diff_state.first(), entry.diff_state.second()];
    let (Some(view), Some(id)) = (views[side], ids[side]) else {
        log::info!("nothing to open, {} is not on that side", entry.rel_path);
        return None;
    };
    let model = &view.file_system;
    if model.get_node(id).is_some_and(|node| node.is_dir()) {
        log::info!("nothing to open, {} is a folder on that side", entry.rel_path);
        return None;
    }
    let (content, path) = (model.content().clone(), model.path(id));
    let mut message = ToolMessage::default();
    let launched = if let Some(reason) = settings.blocked(&content) {
        Err(reason.to_owned())
    } else {
        match settings.opener {
            FileOpener::ZDiff => {
                let mut sides = [None, None];
                sides[side] = Some((content, path));
                open_in_app(&mut message, sides, "opening", &entry.rel_path);
                Ok(())
            }
            FileOpener::DefaultApp => open_file::spawn(open_file::default_app_command(&path)),
            FileOpener::Command => {
                open_file::custom_command(settings, &path).and_then(open_file::spawn)
            }
        }
    };
    if let Err(err) = launched {
        let error = format!("opening failed: {}: {err}", entry.rel_path);
        log::error!("{error}");
        message.error = Some(error);
    }
    (message != ToolMessage::default()).then_some(message)
}

/// `flat_rel_path`: in flat mode, the row's relative path, drawn instead of the indented name and
/// without the expander, since rows of different folders sit next to each other.
pub(super) struct SideLabel<'a> {
    pub(super) view: Option<&'a FileSystemView>,
    pub(super) node_id: Option<FsNodeId>,
    pub(super) depth: FsNodeDepth,
    pub(super) is_dir: bool,
    pub(super) is_collapsed: bool,
    pub(super) color: Option<egui::Color32>,
    pub(super) row_height: f32,
    pub(super) flat_rel_path: Option<&'a str>,
    pub(super) list_rel_path: Option<&'a str>,
    pub(super) highlight: &'a [Range<usize>],
}

pub(super) fn render_diff_side(
    ui: &mut egui::Ui,
    label: &SideLabel,
    mut on_select: impl FnMut(),
    mut on_open: impl FnMut(),
    mut on_toggle: impl FnMut(),
) -> Option<egui::Response> {
    let SideLabel {
        view,
        node_id,
        depth,
        is_dir,
        is_collapsed,
        color,
        row_height,
        flat_rel_path,
        list_rel_path,
        highlight,
    } = *label;
    let name_text = |text: &str| {
        let text = RichText::new(text);
        let text = if is_dir { text.strong() } else { text };
        match color {
            Some(color) => text.color(color),
            None => text,
        }
    };
    // `highlight` is in `name`. Matched parts only get a background, so widths stay as measured.
    let name_label = |ui: &egui::Ui, prefix: &str, name: &str| -> egui::WidgetText {
        if highlight.is_empty() {
            return name_text(&format!("{prefix}{name}")).into();
        }
        let mut job = LayoutJob::default();
        let mut append = |text: &str, matched: bool| {
            if text.is_empty() {
                return;
            }
            let text = name_text(text);
            let text = if matched {
                text.background_color(FIND_MATCH_BG)
            } else {
                text
            };
            text.append_to(
                &mut job,
                ui.style(),
                egui::FontSelection::Default,
                ui.text_valign(),
            );
        };
        append(prefix, false);
        let mut at = 0;
        for range in highlight {
            append(&name[at..range.start], false);
            append(&name[range.clone()], true);
            at = range.end;
        }
        append(&name[at..], false);
        job.into()
    };
    let mut add_contents = |ui: &mut egui::Ui| {
        if let Some(rel_path) = flat_rel_path {
            if let (Some(v), Some(id)) = (view, node_id)
                && v.file_system.get_node(id).is_some()
            {
                let prefix = if is_dir { "📁 " } else { "" };
                let label_resp = ui
                    .label(name_label(ui, prefix, rel_path))
                    .interact(egui::Sense::click());
                if label_resp.clicked() {
                    on_select();
                }
                if label_resp.double_clicked() && !is_dir {
                    on_open();
                }
                return Some(label_resp);
            }
            return None;
        }

        ui.add_space((depth as f32) * TREE_INDENT);

        if let (Some(v), Some(id)) = (view, node_id)
            && let Some(node) = v.file_system.get_node(id)
        {
            if is_dir {
                // Openness: 0.0 is closed, 1.0 is open
                let openness = if is_collapsed { 0.0 } else { 1.0 };
                let (_rect, response) = ui.allocate_exact_size(
                    egui::vec2(EXPANDER_WIDTH, row_height),
                    egui::Sense::click(),
                );
                egui::collapsing_header::paint_default_icon(ui, openness, &response);

                if response.clicked() {
                    on_toggle();
                }

                let label_resp = ui
                    .label(name_label(ui, "📁 ", &node.display_name()))
                    .interact(egui::Sense::click());

                if label_resp.clicked() {
                    on_select();
                }
                if label_resp.double_clicked() {
                    on_toggle();
                }
                return Some(label_resp);
            } else {
                let mut label_resp = ui
                    .label(name_label(ui, "", &node.display_name()))
                    .interact(egui::Sense::click());
                if let Some(rel_path) = list_rel_path {
                    label_resp = label_resp.on_hover_text(rel_path);
                }

                if label_resp.clicked() {
                    on_select();
                }
                if label_resp.double_clicked() {
                    on_open();
                }
                return Some(label_resp);
            }
        }
        None
    };
    add_contents(ui)
}

/// Must match what `render_diff_side` draws for a name `text_width` wide.
pub(super) fn side_width(
    layout: RowLayout,
    depth: FsNodeDepth,
    is_dir: bool,
    text_width: f32,
    spacing: f32,
) -> f32 {
    let indent = match layout {
        RowLayout::Tree => depth as f32 * TREE_INDENT,
        RowLayout::RelPaths => return text_width,
        RowLayout::FileList => 0.0,
    };
    let expander = if is_dir {
        EXPANDER_WIDTH + spacing
    } else {
        0.0
    };
    indent + expander + text_width
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum RowLayout {
    Tree,
    /// Flat mode: relative paths in place of indented names.
    RelPaths,
    /// Diff only without parents: unindented names, the relative path in a tooltip.
    FileList,
}

/// Checks the kinds before choosing the tool, which allocates per rule, since this runs per drawn row.
pub(super) fn undiffable(
    entry: &VisibleRowTwoFolderDiff,
    config: &DiffToolConfig,
) -> Option<CantDiff> {
    if !config.mark_undiffable || entry.file_kinds.contains(&None) {
        return None;
    }
    let tool = config.choose_tool_quietly(&KindTable::default(), Path::new(&entry.rel_path))?;
    cant_diff(entry.file_kinds, tool)
}

#[derive(Clone, Copy)]
pub(super) enum CenterSlot {
    Tag(usize),
    State,
    Likeness,
}

/// Sized from the font, not the rows, so the center keeps its width as rows scroll by.
pub(super) struct CenterLayout {
    pub(super) tag: f32,
    pub(super) state: f32,
    pub(super) arrow_room: f32,
    pub(super) likeness: Option<f32>,
}

impl CenterLayout {
    pub(super) fn measure(ui: &egui::Ui, likeness_bar: bool) -> Self {
        let tag_font = egui::TextStyle::Monospace.resolve(ui.style());
        let header_font = egui::TextStyle::Button.resolve(ui.style());
        let (tag_glyph, header, state_symbol) = ui.fonts_mut(|f| {
            let mut width = |text: &str| {
                f.layout_no_wrap(
                    text.to_owned(),
                    header_font.clone(),
                    egui::Color32::PLACEHOLDER,
                )
                .size()
                .x
            };
            let header = ["≠ ⏶", "≠ ⏷"].map(&mut width);
            let state_symbol = width("≠");
            (
                f.glyph_width(&tag_font, 'M'),
                header[0].max(header[1]),
                state_symbol,
            )
        });
        let tag = 4.0 * tag_glyph;
        // The sort header is a selectable label, padded like a button. Its sort arrow's room is
        // kept on the left too, so the "≠" and the row symbols sit in the middle of the slot.
        let arrow_room = header - state_symbol;
        let state = (header + arrow_room + 2.0 * ui.spacing().button_padding.x)
            .max(ui.text_style_height(&egui::TextStyle::Body));
        Self {
            tag,
            state,
            arrow_room,
            likeness: likeness_bar.then_some(1.5 * tag),
        }
    }

    pub(super) fn state_symbol<R>(
        &self,
        ui: &mut egui::Ui,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        let height = ui.text_style_height(&egui::TextStyle::Body);
        ui.allocate_ui_with_layout(
            egui::vec2(self.state, height),
            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
            add,
        )
        .inner
    }

    pub(super) fn state_header<R>(
        &self,
        ui: &mut egui::Ui,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        let cursor = ui.cursor().min;
        let rect = egui::Rect::from_min_max(
            egui::pos2(cursor.x + self.arrow_room, cursor.y),
            ui.max_rect().right_bottom(),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), add)
            .inner
    }

    pub(super) fn slots(&self) -> impl Iterator<Item = (CenterSlot, f32)> {
        [
            (CenterSlot::Tag(0), self.tag),
            (CenterSlot::State, self.state),
        ]
        .into_iter()
        .chain(self.likeness.map(|width| (CenterSlot::Likeness, width)))
        .chain([(CenterSlot::Tag(1), self.tag)])
    }

    pub(super) fn width(&self, spacing: f32) -> f32 {
        self.slots().map(|(_, width)| width + spacing).sum::<f32>() - spacing
    }

    pub(super) fn show(&self, ui: &mut egui::Ui, mut add: impl FnMut(CenterSlot, &mut egui::Ui)) {
        // Selectable text would sit above the split strip and take its drag and double-click.
        ui.style_mut().interaction.selectable_labels = false;
        for (i, (slot, width)) in self.slots().enumerate() {
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(width, ui.available_height()),
                egui::Sense::hover(),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(i)
                    .max_rect(rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            add(slot, &mut child);
        }
    }
}

/// Fills `cell_x` and half the gaps around it, like egui_extras' stripes, so a tinted row has
/// no seams. A cell's own clip stops short of the gaps.
pub(super) fn fill_cell(ui: &egui::Ui, cell_x: egui::Rangef, color: egui::Color32) {
    let rect = egui::Rect::from_x_y_ranges(
        cell_x.expand(0.5 * ui.spacing().item_spacing.x),
        ui.clip_rect().y_range(),
    );
    egui::Painter::new(ui.ctx().clone(), ui.layer_id(), rect).rect_filled(rect, 0.0, color);
}

#[derive(Clone, Copy)]
pub(super) struct RowCell<'a> {
    pub(super) views: [Option<&'a FileSystemView>; 2],
    pub(super) entry: &'a VisibleRowTwoFolderDiff,
    pub(super) dimmed: bool,
    pub(super) pending: bool,
    pub(super) row_height: f32,
    pub(super) diff_tool_config: &'a DiffToolConfig,
    pub(super) open_file: &'a OpenFileSettings,
    pub(super) find_matcher: Option<&'a Matcher>,
    pub(super) match_path: bool,
    pub(super) meta: Option<RowMeta>,
    pub(super) pairing: Option<Pairing<'a>>,
    pub(super) picks: Option<&'a ComparePicks>,
    pub(super) open_keys: Option<&'a Keymap<FolderAction>>,
}

#[derive(Clone, Copy)]
pub(super) struct RowMeta {
    pub(super) totals: Option<FolderTotals>,
    pub(super) column: Option<MetaColumn>,
    pub(super) shown: [usize; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum SideStat {
    Missing,
    File(SideMeta),
    Folder { bytes: u64, files: u64 },
}

impl SideStat {
    fn of(node: Option<&FsNode>, totals: Option<FolderTotals>, side: usize) -> Self {
        match node {
            None => Self::Missing,
            Some(node) if node.is_file() => Self::File(SideMeta::of(node)),
            Some(_) => {
                let totals = totals.expect("folder_totals covers every row with a folder side");
                Self::Folder {
                    bytes: totals.bytes[side],
                    files: totals.files[side],
                }
            }
        }
    }
}

pub(super) fn meta_tooltip_lines(stats: [SideStat; 2], shown: [usize; 2]) -> [String; 2] {
    let [left, right] = shown.map(|side| stats[side]);
    [("Left", left, None), ("Right", right, Some(left))].map(|(column, stat, against)| {
        let text = match (stat, against) {
            (SideStat::Missing, _) => "missing".to_owned(),
            (SideStat::File(meta), Some(SideStat::File(left))) => meta_line(meta, Some(left)),
            (SideStat::File(meta), _) => meta_line(meta, None),
            (SideStat::Folder { bytes, files }, against) => {
                let noun = if files == 1 { "file" } else { "files" };
                let mut text = format!("{files} {noun}, {}", size_text(bytes));
                if let Some(SideStat::Folder { bytes: left, .. }) = against
                    && let Some(delta) = size_delta_text(left, bytes)
                {
                    text.push_str(&format!(" ({delta})"));
                }
                text
            }
        };
        format!("{column}: {text}")
    })
}

#[derive(Clone, Copy)]
pub(super) struct MetaColumn {
    size: f32,
    date: f32,
    gap: f32,
}

impl MetaColumn {
    pub(super) fn measure(ui: &egui::Ui) -> Self {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let date_sample = date_text(SystemTime::UNIX_EPOCH).unwrap_or_default();
        let [size, date] = ui.fonts_mut(|fonts| {
            ["1023.9 MB".to_owned(), date_sample].map(|text| {
                fonts
                    .layout_no_wrap(text, font.clone(), egui::Color32::PLACEHOLDER)
                    .size()
                    .x
            })
        });
        Self {
            size,
            date,
            gap: 2.0 * ui.spacing().item_spacing.x,
        }
    }

    pub(super) fn width(&self) -> f32 {
        self.gap + self.size + self.gap + self.date
    }

    fn paint(&self, ui: &egui::Ui, stat: SideStat, dimmed: bool) {
        let (bytes, date) = match stat {
            SideStat::Missing => return,
            SideStat::File(meta) => (meta.size, meta.modified.and_then(date_text)),
            SideStat::Folder { bytes, .. } => (bytes, None),
        };
        let font = egui::TextStyle::Body.resolve(ui.style());
        let opacity = if dimmed { 0.5 } else { 1.0 };
        let color = ui.visuals().weak_text_color().gamma_multiply(opacity);
        let date_left = ui.clip_rect().right() - self.date;
        let y = ui.max_rect().center().y;
        let painter = ui.painter();
        let size_right = egui::pos2(date_left - self.gap, y);
        painter.text(size_right, egui::Align2::RIGHT_CENTER, size_text(bytes), font.clone(), color);
        if let Some(date) = date {
            painter.text(egui::pos2(date_left, y), egui::Align2::LEFT_CENTER, date, font, color);
        }
    }
}

pub(super) struct SideCell {
    pub(super) click: Option<PickClick>,
    pub(super) toggle: bool,
    pub(super) action: Option<RowAction>,
    pub(super) pair_edit: Option<PairEdit>,
    pub(super) pick_edit: Option<PickEdit>,
}

/// Draws one side of a row that `two_folder_cursor_rows` doesn't hide. `click` is a click
/// with either button, a right-click counting as a plain one.
pub(super) fn render_side_cell(
    ui: &mut egui::Ui,
    row: &RowCell,
    side: usize,
    tool_message: &mut Option<ToolMessage>,
    layout: RowLayout,
    extra_menu: Option<&mut RowMenuItems<'_>>,
) -> SideCell {
    let RowCell {
        views,
        entry,
        dimmed,
        pending,
        row_height,
        diff_tool_config,
        open_file,
        find_matcher,
        match_path,
        meta,
        pairing,
        picks,
        open_keys,
    } = *row;
    let side_rel_path = entry.side_rel_path(side);
    let highlight = find_matcher.map_or_else(Vec::new, |matcher| {
        drawn_ranges(
            matcher,
            match_path,
            side_rel_path,
            layout == RowLayout::RelPaths,
        )
    });
    let rel_path = |shown: RowLayout| (layout == shown).then_some(side_rel_path);
    let flat_rel_path = rel_path(RowLayout::RelPaths);
    let list_rel_path = rel_path(RowLayout::FileList);
    let depth = if list_rel_path.is_some() {
        0
    } else {
        entry.depth
    };
    let ids = [entry.diff_state.first(), entry.diff_state.second()];
    let is_collapsed = match (views[side], ids[side]) {
        (Some(view), Some(id)) => view.is_collapsed(id),
        _ => false,
    };
    let nodes = [side_node(views[0], ids[0]), side_node(views[1], ids[1])];
    let stats = meta.map(|meta| [0, 1].map(|i| SideStat::of(nodes[i], meta.totals, i)));
    // Before the labels, so they are on top and keep their own clicks.
    let clip = ui.clip_rect();
    let cell_rect = egui::Rect::from_x_y_ranges(clip.x_range(), ui.max_rect().y_range());
    let cell = ui.interact(cell_rect, ui.id().with("side_cell"), egui::Sense::click());
    let files = row_files(views, entry);
    let modifiers = ui.input(|i| i.modifiers);
    let picking = picks.is_some() && modifiers.command;
    if let Some(role) = picks.and_then(|picks| picks.outline_role(side, files)) {
        // Names and Details dates run flush to the clip, so the outline goes in the gap outside it.
        let outside = egui::vec2(PICK_OUTLINE_GAP, 0.0);
        let mut painter = ui.painter().clone();
        painter.set_clip_rect(clip.expand2(outside));
        paint_pick_outline(&painter, cell_rect.expand2(outside), role);
    }
    if picking {
        // A quick second Ctrl+Click is a double-click, which would select a word of the name.
        ui.style_mut().interaction.selectable_labels = false;
    }
    if let (Some(column), Some(stats)) = (meta.and_then(|meta| meta.column), stats)
        && clip.width() >= 2.0 * column.width()
    {
        column.paint(ui, stats[side], dimmed);
        ui.set_clip_rect(clip.with_max_x(clip.right() - column.width()));
    }
    let double_click_open = || match picks.and_then(|picks| picks.open_row(files)) {
        Some(open) => open_picks(views, &open, diff_tool_config),
        None => open_on_double_click(views, entry, side, diff_tool_config, open_file),
    };
    let mut select = false;
    let mut toggle = false;
    let label = render_diff_side(
        ui,
        &SideLabel {
            view: views[side],
            node_id: ids[side],
            depth,
            is_dir: entry.is_dir,
            is_collapsed,
            color: if pending {
                Some(role_color(ui.ctx(), FolderRole::PendingDeletion))
            } else {
                dimmed.then(|| role_color(ui.ctx(), FolderRole::DimmedText))
            },
            row_height,
            flat_rel_path,
            list_rel_path: list_rel_path.filter(|_| stats.is_none()),
            highlight: &highlight,
        },
        || select = true,
        || {
            if !picking {
                *tool_message = double_click_open();
            }
        },
        || toggle = true,
    );
    let label = match meta.zip(stats) {
        Some((meta, stats)) => label.map(|label| {
            label.on_hover_ui(|ui| {
                ui.strong(if side_rel_path.is_empty() {
                    "Root"
                } else {
                    side_rel_path
                });
                for line in meta_tooltip_lines(stats, meta.shown) {
                    ui.label(line);
                }
            })
        }),
        None => label,
    };
    if let (Some(picks), Some(label)) = (picks, &label)
        && let Some(role) = picks.cell_role(side, files)
    {
        paint_role_pill(ui, label.rect, role);
    }

    if label.is_some() && cell.double_clicked() && !picking {
        if !entry.is_dir {
            *tool_message = double_click_open();
        } else if flat_rel_path.is_none() {
            toggle = true;
        }
    }

    // Labels take their own clicks, so the cell alone misses a right-click on the name.
    let response = label.map_or(cell.clone(), |label| cell | label);
    let row_menu = RowMenuCtx {
        views,
        entry,
        side,
        diff_tool_config,
        open_file,
        pairing,
        picks,
        open_keys,
    };
    let chosen = row_context_menu(&response, &row_menu, tool_message, extra_menu);
    let click = if response.secondary_clicked() {
        Some(PickClick::Plain)
    } else if !(select || response.clicked()) {
        None
    } else if picks.is_some() {
        pick_click(modifiers)
    } else {
        Some(PickClick::Plain)
    };
    SideCell {
        click,
        toggle,
        action: chosen.action,
        pair_edit: chosen.pair_edit,
        pick_edit: chosen.pick_edit,
    }
}

pub(crate) struct RowMenuCtx<'a> {
    pub(crate) views: [Option<&'a FileSystemView>; 2],
    pub(crate) entry: &'a VisibleRowTwoFolderDiff,
    pub(crate) side: usize,
    pub(crate) diff_tool_config: &'a DiffToolConfig,
    pub(crate) open_file: &'a OpenFileSettings,
    pub(crate) pairing: Option<Pairing<'a>>,
    pub(crate) picks: Option<&'a ComparePicks>,
    pub(crate) open_keys: Option<&'a Keymap<FolderAction>>,
}

#[derive(Default)]
pub(crate) struct RowMenuChoice {
    pub(crate) action: Option<RowAction>,
    pub(crate) pair_edit: Option<PairEdit>,
    pub(crate) pick_edit: Option<PickEdit>,
}

pub(crate) fn row_context_menu(
    response: &egui::Response,
    menu_ctx: &RowMenuCtx,
    tool_message: &mut Option<ToolMessage>,
    extra_menu: Option<&mut RowMenuItems<'_>>,
) -> RowMenuChoice {
    let RowMenuCtx {
        views,
        entry,
        side,
        diff_tool_config,
        open_file,
        pairing,
        picks,
        open_keys,
    } = *menu_ctx;
    let ids = [entry.diff_state.first(), entry.diff_state.second()];
    let nodes = [side_node(views[0], ids[0]), side_node(views[1], ids[1])];
    let menu_side = [Side::Folder1, Side::Folder2][side];
    let entries = nodes.map(|node| {
        node.map(|n| {
            if n.is_dir() {
                Entry::Folder
            } else {
                Entry::File
            }
        })
    });
    let mut chosen = RowMenuChoice::default();
    let open_file_blocked =
        views[side].and_then(|view| open_file.blocked(view.file_system.content()));
    if let Some(mut menu) = row_menu(entries, menu_side, open_file_blocked) {
        response.context_menu(|ui| {
            let files = row_files(views, entry);
            let picks_menu = picks.map(|picks| pick_menu(picks, side, files));
            let picks_open = picks_menu.as_ref().is_some_and(|menu| menu.open.is_some());
            if picks_open {
                menu.open_diff = Item::Hidden;
            }
            let paths = [0, 1].map(|i| {
                let (view, id) = (views[i]?, ids[i]?);
                Some(view.file_system.path(id))
            });
            let paths = [0, 1].map(|i| paths[i].as_deref());
            let key_opens_it = left_else_right(entry) == side;
            let diff_key = open_keys.and_then(|keys| keys.first_shortcut_text(FolderAction::OpenDiff));
            let open_item = picks_menu
                .as_ref()
                .and_then(|menu| show_pick_open_items(ui, menu, diff_key));
            let keys = RowMenuKeys {
                keymap: open_keys,
                opens_diff: !picks_open,
                opens_file: key_opens_it,
            };
            chosen.action = show_row_menu(ui, &menu, paths, menu_side, keys, |ui| {
                if let Some(pairing) = pairing {
                    let pair = pair_menu(entry, files, pairing, picks);
                    chosen.pair_edit = show_pair_menu(ui, &pair, &entry.rel_path);
                }
                if let Some(picks_menu) = &picks_menu {
                    chosen.pick_edit = show_pick_menu(ui, picks_menu);
                }
                if matches!(chosen.pair_edit, Some(PairEdit::Pair(_))) {
                    chosen.pick_edit = Some(PickEdit::Clear);
                }
                if let (Some(extra_menu), Some(id)) = (extra_menu, ids[side]) {
                    extra_menu(ui, id);
                }
            });
            match open_item {
                Some(PickOpenItem::Picks) => chosen.pick_edit = Some(PickEdit::Open),
                Some(PickOpenItem::LeftWithRight) => chosen.action = Some(RowAction::OpenDiff),
                None => {}
            }
            if chosen.action.is_none() && clipboard::copy_requested(ui.ctx(), false) {
                chosen.action = Some(RowAction::CopyPath);
                ui.close();
            }
        });
    }
    // Handled here, not by apply_row_action: the menu's click comes frames later, without the row.
    match chosen.action {
        Some(RowAction::OpenDiff) => {
            chosen.action = None;
            *tool_message = on_row_item_clicked(views[0], views[1], entry, diff_tool_config);
        }
        Some(RowAction::OpenFile) => {
            chosen.action = None;
            *tool_message = open_row_file(views, entry, side, open_file);
        }
        Some(RowAction::CopyPath) => {
            chosen.action = None;
            copy_row_side(&response.ctx, views, entry, side);
        }
        _ => {}
    }
    chosen
}

const PICK_OUTLINE_GAP: f32 = 3.0;

fn pick_color_role(role: PickRole) -> FolderRole {
    match role {
        PickRole::Base => FolderRole::PickBase,
        PickRole::Source => FolderRole::PickOutline,
        PickRole::Target => unreachable!("a Target is marked with the selection color"),
    }
}

pub(crate) fn paint_pick_outline(painter: &egui::Painter, cell: egui::Rect, role: PickRole) {
    use egui::emath::GuiRounding as _;
    let rect = cell
        .shrink(1.0)
        .round_to_pixel_center(painter.pixels_per_point());
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    let stroke = egui::Stroke::new(1.0, role_color(painter.ctx(), pick_color_role(role)));
    painter.extend(egui::Shape::dashed_line(&corners, stroke, 4.0, 3.0));
}

fn paint_role_pill(ui: &egui::Ui, name: egui::Rect, role: PickRole) {
    let fill = match role {
        PickRole::Base | PickRole::Source => role_color(ui.ctx(), pick_color_role(role)),
        // The selected row is filled with selection.bg_fill, which would hide the pill.
        PickRole::Target => ui.visuals().selection.stroke.color,
    };
    let text_color = if fill.intensity() > 0.5 {
        egui::Color32::BLACK
    } else {
        egui::Color32::WHITE
    };
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(role.name().to_owned(), font, text_color);
    let padding = egui::vec2(4.0, 1.0);
    let size = galley.size() + 2.0 * padding;
    let left = name.right() + ui.spacing().item_spacing.x;
    let rect = egui::Rect::from_min_size(egui::pos2(left, name.center().y - 0.5 * size.y), size);
    ui.painter().rect_filled(rect, 0.5 * size.y, fill);
    ui.painter().galley(rect.min + padding, galley, text_color);
}

const MANUAL_PAIR_GLYPH: &str = "🔗";

pub(super) struct CenterCell {
    pub(super) clicked: bool,
    pub(super) double_clicked: bool,
}

pub(super) fn render_center_cell(
    ui: &mut egui::Ui,
    row: &RowCell,
    center: &CenterLayout,
    compare: &TreeCompare,
    tolerance: &Tolerance,
    shown_sides: [usize; 2],
) -> CenterCell {
    let RowCell {
        views,
        entry,
        dimmed,
        pending: _,
        row_height,
        diff_tool_config,
        ..
    } = *row;
    // Before the slots, so their buttons and tooltips stay on top. A click-only sense leaves
    // the drag to the split strip below.
    let cell = ui.interact(
        ui.max_rect(),
        ui.id().with("center_cell"),
        egui::Sense::click(),
    );
    let nodes = [
        side_node(views[0], entry.diff_state.first()),
        side_node(views[1], entry.diff_state.second()),
    ];
    let undiffable = undiffable(entry, diff_tool_config);
    let opacity = if dimmed { 0.5 } else { 1.0 };
    let body_height = ui.text_style_height(&egui::TextStyle::Body);
    let cell_rect = ui.max_rect();
    let (mut slot_left, mut slots_right) = (cell_rect.left(), cell_rect.left());
    for (i, (slot, width)) in center.slots().enumerate() {
        let rect = egui::Rect::from_x_y_ranges(slot_left..=slot_left + width, cell_rect.y_range());
        (slot_left, slots_right) = (rect.right() + ui.spacing().item_spacing.x, rect.right());
        if let (CenterSlot::Tag(_), Some(reason)) = (slot, &undiffable) {
            let stroke = egui::Stroke::new(1.0_f32, ui.visuals().warn_fg_color);
            ui.painter()
                .rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
            ui.interact(rect, ui.id().with(("tag", i)), egui::Sense::hover())
                .on_hover_text(reason.to_string());
        }
        match slot {
            CenterSlot::Tag(column) => {
                let side = shown_sides[column];
                if let Some(kind) = entry.file_kinds[side] {
                    let (text, color) = if entry.blueprints[side] {
                        ("BP", role_color(ui.ctx(), FolderRole::BlueprintTag))
                    } else {
                        (kind.tag(), role_color(ui.ctx(), FolderRole::Tag(kind)))
                    };
                    let font = egui::TextStyle::Monospace.resolve(ui.style());
                    paint_centered(ui, rect, text, font, color.gamma_multiply(opacity));
                }
            }
            CenterSlot::State => {
                let symbol_rect =
                    egui::Rect::from_center_size(rect.center(), egui::vec2(width, body_height));
                if entry.manually_paired_with.is_some() {
                    let link_rect = egui::Rect::from_x_y_ranges(
                        symbol_rect.center().x + 0.5 * body_height..=symbol_rect.right(),
                        symbol_rect.y_range(),
                    );
                    let font = egui::TextStyle::Small.resolve(ui.style());
                    let color = ui.visuals().text_color().gamma_multiply(opacity);
                    paint_centered(ui, link_rect, MANUAL_PAIR_GLYPH, font, color);
                    ui.interact(link_rect, ui.id().with(("pair", i)), egui::Sense::hover())
                        .on_hover_text("Paired manually - right-click > Unpair");
                }
                let Some((symbol, role)) = diff_state_symbol(&entry.diff_state) else {
                    ui.put(symbol_rect, egui::Spinner::new().size(body_height))
                        .on_hover_text("not compared");
                    continue;
                };
                let font = egui::TextStyle::Body.resolve(ui.style());
                let color = role_color(ui.ctx(), role).gamma_multiply(opacity);
                paint_centered(ui, symbol_rect, symbol, font, color);
                if matches!(entry.diff_state, DiffState::Similar(..)) {
                    let (sides, likeness) = match nodes {
                        [Some(left), Some(right)] if !entry.is_dir => (
                            Some([left, right].map(SideMeta::of)),
                            compare
                                .likeness_of(&entry.rel_path, [left, right])
                                .and_then(PairLikeness::ratio),
                        ),
                        _ => (None, None),
                    };
                    ui.interact(
                        symbol_rect,
                        ui.id().with(("state", i)),
                        egui::Sense::hover(),
                    )
                    .on_hover_text(similar_tooltip(tolerance, sides, likeness));
                }
            }
            CenterSlot::Likeness => {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(i)
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                child.style_mut().interaction.selectable_labels = false;
                child.multiply_opacity(opacity);
                ui_likeness_cell(
                    &mut child,
                    likeness_cell(entry, nodes, compare),
                    row_height,
                    PreviewPair::new(views, entry),
                );
            }
        }
    }
    ui.advance_cursor_after_rect(egui::Rect::from_x_y_ranges(
        cell_rect.left()..=slots_right,
        cell_rect.y_range(),
    ));
    CenterCell {
        clicked: cell.clicked() || cell.secondary_clicked(),
        double_clicked: cell.double_clicked(),
    }
}

fn paint_centered(
    ui: &egui::Ui,
    rect: egui::Rect,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
}

pub(super) fn side_node(view: Option<&FileSystemView>, id: Option<FsNodeId>) -> Option<&FsNode> {
    view?.file_system.get_node(id?)
}

/// Each line sits under its folder's expander, in the children's indentation.
pub(super) fn paint_guides(ui: &egui::Ui, guides: &[Guide]) {
    let cell = ui.max_rect();
    // Spans the item spacing between rows, like the folder tint, so the lines have no gaps.
    let half_spacing = 0.5 * ui.spacing().item_spacing.y;
    let stroke = egui::Stroke::new(1.0_f32, role_color(ui.ctx(), FolderRole::GuideLine));
    for (k, guide) in guides.iter().enumerate() {
        let bottom = match guide {
            Guide::Blank => continue,
            Guide::Through => cell.bottom() + half_spacing,
            Guide::End => cell.center().y,
        };
        let x = cell.left() + (k + 1) as f32 * TREE_INDENT + 0.5 * EXPANDER_WIDTH;
        let x = ui.painter().round_to_pixel_center(x);
        ui.painter()
            .vline(x, (cell.top() - half_spacing)..=bottom, stroke);
    }
}

pub(crate) fn apply_cursor_request(
    file_system_1_view: Option<&mut FileSystemView>,
    file_system_2_view: Option<&mut FileSystemView>,
    rows: &[VisibleRowTwoFolderDiff],
    request: &CursorRequest,
    diff_tool_config: &DiffToolConfig,
    tool_message: &mut Option<ToolMessage>,
) {
    let Some(entry) = rows.iter().find(|row| row.rel_path == request.rel_path()) else {
        log::error!("cursor request for a row that isn't there: {request:?}");
        return;
    };
    match request {
        CursorRequest::Open(_) => {
            *tool_message = on_row_item_clicked(
                file_system_1_view.as_deref(),
                file_system_2_view.as_deref(),
                entry,
                diff_tool_config,
            );
        }
        // Set rather than toggled per side, so the sides end up agreeing.
        CursorRequest::Expand(_) | CursorRequest::Collapse(_) => {
            let collapse = matches!(request, CursorRequest::Collapse(_));
            let sides = [
                (file_system_1_view, entry.diff_state.first()),
                (file_system_2_view, entry.diff_state.second()),
            ];
            for (view, id) in sides {
                if let (Some(view), Some(id)) = (view, id) {
                    if collapse {
                        view.collapsed.insert(id, true);
                    } else {
                        view.collapsed.remove(&id);
                    }
                }
            }
        }
    }
}

/// The arrows and Enter without modifiers, in press order. Arrow repeats are kept, Enter
/// repeats are dropped: a held Enter would open the diff tool or flip a folder per repeat.
/// Modified arrows are left to other bindings.
pub(super) fn cursor_keys(input: &egui::InputState) -> Vec<egui::Key> {
    if !input.modifiers.is_none() {
        return Vec::new();
    }
    input
        .events
        .iter()
        .filter_map(|event| match event {
            egui::Event::Key {
                key:
                    key @ (egui::Key::ArrowDown
                    | egui::Key::ArrowUp
                    | egui::Key::ArrowLeft
                    | egui::Key::ArrowRight),
                pressed: true,
                ..
            } => Some(*key),
            egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                repeat: false,
                ..
            } => Some(egui::Key::Enter),
            _ => None,
        })
        .collect()
}
