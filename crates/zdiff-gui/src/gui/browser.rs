use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use eframe::egui;
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};
use zcommon::hash::HashService;
use zcommon::job::Job;
use zcommon::path::split_path;
use zcommon_ui::pathbar::{PathBarAction, path_bar};
use zdiff::universal_path::UniversalPath;

use crate::clipboard;
use crate::meta_text::{date_text, size_text};
use crate::p4::{
    P4Command, P4Runner, depot_folder_of_local, escape_local_path, parse_dirs, parse_head_files,
};

const MIN_NAME_WIDTH: f32 = 150.0;
const HASH_WORKERS: usize = 2;
const HASH_POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserColumns {
    pub size: bool,
    pub modified: bool,
    pub created: bool,
    pub permissions: bool,
    pub depot_path: bool,
    pub hash: bool,
}

impl Default for BrowserColumns {
    fn default() -> Self {
        Self {
            size: true,
            modified: true,
            created: false,
            permissions: false,
            depot_path: false,
            hash: false,
        }
    }
}

impl BrowserColumns {
    fn shown(&mut self, column: BrowserColumn) -> &mut bool {
        match column {
            BrowserColumn::Size => &mut self.size,
            BrowserColumn::Modified => &mut self.modified,
            BrowserColumn::Created => &mut self.created,
            BrowserColumn::Permissions => &mut self.permissions,
            BrowserColumn::DepotPath => &mut self.depot_path,
            BrowserColumn::Hash => &mut self.hash,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowserColumn {
    Size,
    Modified,
    Created,
    Permissions,
    DepotPath,
    Hash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DepotPaths<'a> {
    Listed,
    Pending,
    Unmapped,
    Under(&'a str),
}

impl DepotPaths<'_> {
    fn of(self, entry: &BrowserEntry) -> Option<String> {
        match self {
            Self::Listed => Some(entry.path.clone()),
            Self::Pending | Self::Unmapped => None,
            Self::Under(folder) => Some(format!("{folder}/{}", escape_local_path(&entry.name))),
        }
    }
}

struct ColumnData<'a> {
    depot_paths: DepotPaths<'a>,
    hashes: Option<&'a HashService>,
    hash_requested: bool,
}

impl ColumnData<'_> {
    fn hash(&mut self, entry: &BrowserEntry) -> Option<String> {
        let hashes = self.hashes.filter(|_| !entry.is_dir)?;
        let hash = hashes.get_hash(&entry.path);
        if hash.is_none() {
            self.hash_requested |= hashes.request(&entry.path);
        }
        hash.map(|hash| hash.to_string())
    }
}

fn mode_text(mode: u32) -> String {
    let kind = match mode & 0o170000 {
        0o100000 => '-',
        0o040000 => 'd',
        0o120000 => 'l',
        0o010000 => 'p',
        0o140000 => 's',
        0o020000 => 'c',
        0o060000 => 'b',
        _ => '?',
    };
    let mut text = String::from(kind);
    for (shift, special_bit, special) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
        let bits = mode >> shift;
        text.push(if bits & 4 != 0 { 'r' } else { '-' });
        text.push(if bits & 2 != 0 { 'w' } else { '-' });
        text.push(match (mode & special_bit != 0, bits & 1 != 0) {
            (false, true) => 'x',
            (false, false) => '-',
            (true, true) => special,
            (true, false) => special.to_ascii_uppercase(),
        });
    }
    text
}

impl BrowserColumn {
    const ALL: [Self; 6] = [
        Self::Size,
        Self::Modified,
        Self::Created,
        Self::Permissions,
        Self::DepotPath,
        Self::Hash,
    ];

    fn header(self) -> &'static str {
        match self {
            Self::Size => "Size",
            Self::Modified => "Date modified",
            Self::Created => "Date created",
            Self::Permissions => "Permissions",
            Self::DepotPath => "Depot path",
            Self::Hash => "Hash",
        }
    }

    fn offered(self, depot_paths: DepotPaths) -> bool {
        let local = depot_paths != DepotPaths::Listed;
        match self {
            Self::Size | Self::Modified | Self::Created => true,
            Self::Permissions => cfg!(unix) && local,
            Self::DepotPath => depot_paths != DepotPaths::Unmapped,
            Self::Hash => local,
        }
    }

    fn text(self, entry: &BrowserEntry, data: &mut ColumnData) -> Option<String> {
        match self {
            Self::Size => entry.size.map(size_text),
            Self::Modified => entry.modified.and_then(date_text),
            Self::Created => entry.created.and_then(date_text),
            Self::Permissions => entry.mode.map(mode_text),
            Self::DepotPath => data.depot_paths.of(entry),
            Self::Hash => data.hash(entry),
        }
    }

    fn width(self, ui: &egui::Ui) -> f32 {
        let sample = match self {
            Self::Size => "1023.9 MB".to_owned(),
            Self::Modified | Self::Created => {
                date_text(SystemTime::UNIX_EPOCH).unwrap_or_default()
            }
            Self::Permissions => mode_text(0o100755),
            Self::DepotPath => "//depot/main/folder/file_name.ext".to_owned(),
            Self::Hash => "0123456789abcdef".to_owned(),
        };
        let style = match self {
            Self::Hash => egui::TextStyle::Monospace,
            _ => egui::TextStyle::Body,
        };
        let font = style.resolve(ui.style());
        ui.fonts_mut(|fonts| {
            [sample, self.header().to_owned()]
                .map(|text| {
                    fonts
                        .layout_no_wrap(text, font.clone(), egui::Color32::PLACEHOLDER)
                        .size()
                        .x
                })
                .into_iter()
                .fold(0.0, f32::max)
        })
    }

    fn cell(self, ui: &mut egui::Ui, text: egui::RichText) {
        if self == Self::Size {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(text)
            });
        } else {
            ui.label(text);
        }
    }
}

fn fitting_columns(
    width: f32,
    spacing: f32,
    columns: impl IntoIterator<Item = (BrowserColumn, f32)>,
) -> Vec<(BrowserColumn, f32)> {
    let mut name_width = width;
    columns
        .into_iter()
        .take_while(|(_, column_width)| {
            name_width -= column_width + spacing;
            name_width >= MIN_NAME_WIDTH
        })
        .collect()
}

#[derive(Default)]
struct RowInput {
    clicked: Option<usize>,
    hovered: Option<usize>,
    menu: Option<usize>,
    copy: Option<usize>,
    compare: Option<String>,
}

fn consume_menu_escape(ctx: &egui::Context) {
    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
}

fn entries_table(
    ui: &mut egui::Ui,
    columns: &mut BrowserColumns,
    data: &mut ColumnData,
    shown_folder: &str,
    parent: Option<&str>,
    entries: &[BrowserEntry],
) -> RowInput {
    let parent_rows = usize::from(parent.is_some());
    let row_height =
        ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
    let spacing = ui.spacing().item_spacing.x;
    let width = ui.available_width() - ui.spacing().scroll.allocated_width();
    let depot_paths = data.depot_paths;
    let offered = |column: BrowserColumn| column.offered(depot_paths);
    let candidates: Vec<_> = BrowserColumn::ALL
        .into_iter()
        .filter(|&column| offered(column) && *columns.shown(column))
        .map(|column| (column, column.width(ui)))
        .collect();
    let shown = fitting_columns(width, spacing, candidates);
    let name_width = width
        - shown
            .iter()
            .map(|(_, column_width)| column_width + spacing)
            .sum::<f32>();
    let mut table = TableBuilder::new(ui)
        .id_salt("folder_browser_table")
        .striped(false)
        .resizable(false)
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(name_width.max(0.0)));
    for (_, column_width) in &shown {
        table = table.column(Column::exact(*column_width).clip(true));
    }
    let mut input = RowInput::default();
    table
        .header(row_height, |mut header| {
            header.col(|ui| {
                ui.strong("Name");
            });
            for (column, _) in &shown {
                header.col(|ui| column.cell(ui, egui::RichText::new(column.header()).strong()));
            }
            let response = header.response();
            let menu = response.context_menu(|ui| {
                for column in BrowserColumn::ALL.into_iter().filter(|&column| offered(column)) {
                    ui.checkbox(columns.shown(column), column.header());
                }
            });
            // The menu closes on Esc without consuming it; the pane would close the browser too.
            if menu.is_some() {
                consume_menu_escape(&response.ctx);
            }
        })
        .body(|body| {
            body.rows(row_height, parent_rows + entries.len(), |mut row| {
                let index = row.index();
                let entry = index.checked_sub(parent_rows).map(|i| &entries[i]);
                row.col(|ui| {
                    ui.label(match entry {
                        None => "📁 ..".to_owned(),
                        Some(entry) if entry.is_dir => format!("📁 {}", entry.name),
                        Some(entry) => entry.name.clone(),
                    });
                });
                for (column, _) in &shown {
                    row.col(|ui| {
                        if let Some(text) = entry.and_then(|entry| column.text(entry, data)) {
                            let label = egui::RichText::new(&text).weak();
                            if *column == BrowserColumn::Hash {
                                ui.label(label.monospace()).on_hover_text(text);
                            } else {
                                column.cell(ui, label);
                            }
                        }
                    });
                }
                let response = row.response();
                if response.clicked() {
                    input.clicked = Some(index);
                }
                if response.hovered() {
                    input.hovered = Some(index);
                }
                let menu = response.context_menu(|ui| {
                    let copy_key = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::C);
                    let copy_key = ui.ctx().format_shortcut(&copy_key);
                    let copy_path = egui::Button::new("Copy Path").shortcut_text(copy_key);
                    if ui.add(copy_path).clicked() {
                        input.copy = Some(index);
                    }
                    let folder = compared_folder(shown_folder, parent, entry);
                    if compare_folder_item(ui, folder) {
                        input.compare = Some(folder.to_owned());
                    }
                });
                if menu.is_some() {
                    input.menu = Some(index);
                    consume_menu_escape(&response.ctx);
                }
            });
        });
    input
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub mode: Option<u32>,
}

pub trait FolderSource: Send + Sync {
    fn list(&self, folder: &str) -> Result<Vec<BrowserEntry>, String>;

    fn is_depot(&self) -> bool {
        false
    }

    fn depot_folder(&self, _folder: &str) -> Option<String> {
        None
    }
}

#[cfg(unix)]
fn unix_mode(meta: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    Some(meta.mode())
}

#[cfg(not(unix))]
fn unix_mode(_: &std::fs::Metadata) -> Option<u32> {
    None
}

pub struct LocalFolder;

impl FolderSource for LocalFolder {
    fn list(&self, folder: &str) -> Result<Vec<BrowserEntry>, String> {
        let error = |e: std::io::Error| format!("{folder}: {e}");
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(folder).map_err(error)? {
            let path = entry.map_err(error)?.path();
            // Follows links, so a linked folder or junction is entered like a folder.
            let meta = std::fs::metadata(&path).ok();
            let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
            entries.push(BrowserEntry {
                name: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                is_dir,
                path: path.to_string_lossy().into_owned(),
                size: meta.as_ref().filter(|_| !is_dir).map(std::fs::Metadata::len),
                modified: meta.as_ref().and_then(|meta| meta.modified().ok()),
                created: meta.as_ref().and_then(|meta| meta.created().ok()),
                mode: meta.as_ref().and_then(unix_mode),
            });
        }
        Ok(entries)
    }
}

pub struct WorkspaceFolder;

impl FolderSource for WorkspaceFolder {
    fn list(&self, folder: &str) -> Result<Vec<BrowserEntry>, String> {
        LocalFolder.list(folder)
    }

    fn depot_folder(&self, folder: &str) -> Option<String> {
        let folder = Path::new(folder);
        // p4 runs in the folder, so it finds the P4CONFIG file of the workspace it is in.
        let p4 = P4Command::new(false).for_file(UniversalPath::Local(folder.join("...")));
        p4.check_server_reachable(Duration::from_secs(1))
            .and_then(|()| depot_folder_of_local(&p4, folder))
            .inspect_err(|e| log::debug!("{} has no depot path: {e}", folder.display()))
            .ok()
    }
}

pub struct DepotFolder;

impl FolderSource for DepotFolder {
    fn list(&self, folder: &str) -> Result<Vec<BrowserEntry>, String> {
        let p4 = P4Command::new(false).for_file(UniversalPath::Depot(folder.to_owned(), None));
        depot_listing(folder, &p4)
    }

    fn is_depot(&self) -> bool {
        true
    }
}

fn depot_listing(folder: &str, p4: &impl P4Runner) -> Result<Vec<BrowserEntry>, String> {
    let children = format!("{}/*", folder.trim_end_matches('/'));
    let dirs = parse_dirs(&p4.run(&["-ztag", "dirs", &children])?);
    let files = parse_head_files(&p4.run(&["-ztag", "files", &children])?);
    let entry = |path: String, is_dir: bool, modified: Option<SystemTime>| BrowserEntry {
        name: path.rsplit('/').next().unwrap_or_default().to_owned(),
        path,
        is_dir,
        size: None,
        modified,
        created: None,
        mode: None,
    };
    Ok(dirs
        .into_iter()
        .map(|path| entry(path, true, None))
        .chain(
            files
                .into_iter()
                .map(|file| entry(file.depot_file, false, file.time)),
        )
        .collect())
}

/// Folders first, then files, each by name ignoring case.
pub fn listing(source: &dyn FolderSource, folder: &str) -> Result<Vec<BrowserEntry>, String> {
    let mut entries = source.list(folder)?;
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

fn copy_path(source: &dyn FolderSource, path: &str) -> UniversalPath {
    if source.is_depot() {
        UniversalPath::Depot(path.to_owned(), None)
    } else {
        UniversalPath::Local(PathBuf::from(path))
    }
}

fn compared_folder<'a>(
    shown: &'a str,
    parent: Option<&'a str>,
    entry: Option<&'a BrowserEntry>,
) -> &'a str {
    match entry {
        Some(entry) if entry.is_dir => &entry.path,
        Some(_) => shown,
        None => parent.expect("only a folder with a parent has the .. row"),
    }
}

fn compare_folder_item(ui: &mut egui::Ui, folder: &str) -> bool {
    let name = split_path(folder)
        .pop()
        .map_or_else(|| folder.to_owned(), |segment| segment.name);
    ui.button(format!("{COMPARE_FOLDER} \"{name}\""))
        .on_hover_text(folder)
        .clicked()
}

pub fn parent_folder(folder: &str) -> Option<String> {
    let mut segments = split_path(folder);
    segments.pop()?;
    segments.pop().map(|parent| parent.path)
}

#[derive(Debug, PartialEq, Eq)]
pub enum BrowserAction {
    Pick(String),
    CompareFolder(UniversalPath),
    Close,
}

const COMPARE_FOLDER: &str = "Compare Folder";

type ListingResult = Result<Vec<BrowserEntry>, String>;

enum Listing {
    Loading,
    Done(ListingResult),
}

pub struct FolderBrowser {
    folder: String,
    source: Arc<dyn FolderSource>,
    listing: Listing,
    job: Job<ListingResult>,
    depot_job: Job<(String, Option<String>)>,
    depot_folders: HashMap<String, Option<String>>,
    hashes: Option<HashService>,
    hovered: Option<String>,
}

fn drop_in_background(hashes: HashService) {
    // Dropping joins the workers, which first finish the file they are hashing.
    std::thread::spawn(move || drop(hashes));
}

impl Drop for FolderBrowser {
    fn drop(&mut self) {
        if let Some(hashes) = self.hashes.take() {
            drop_in_background(hashes);
        }
    }
}

impl FolderBrowser {
    pub fn open(ctx: &egui::Context, folder: String, source: Arc<dyn FolderSource>) -> Self {
        let repaint = |ctx: &egui::Context| {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let mut browser = Self {
            folder: String::new(),
            source,
            listing: Listing::Loading,
            job: Job::new(repaint(ctx)),
            depot_job: Job::new(repaint(ctx)),
            depot_folders: HashMap::new(),
            hashes: None,
            hovered: None,
        };
        browser.navigate_to(folder);
        browser
    }

    pub fn folder(&self) -> &str {
        &self.folder
    }

    pub fn navigate(&mut self, _ctx: &egui::Context, folder: String) {
        self.navigate_to(folder);
    }

    fn navigate_to(&mut self, folder: String) {
        self.load(&folder);
        self.look_up_depot_folder(&folder);
        if let Some(hashes) = self.hashes.take() {
            drop_in_background(hashes);
        }
        self.folder = folder;
        self.hovered = None;
    }

    pub fn copy_hovered(&mut self, ctx: &egui::Context) {
        let Some(hovered) = self.hovered.take() else {
            return;
        };
        if clipboard::copy_requested(ctx, ctx.wants_keyboard_input()) {
            clipboard::copy_paths(ctx, &[copy_path(&*self.source, &hovered)]);
            ctx.input_mut(|i| i.events.retain(|event| !matches!(event, egui::Event::Copy)));
        }
    }

    fn look_up_depot_folder(&mut self, folder: &str) {
        self.depot_job.cancel();
        if self.source.is_depot() || self.depot_folders.contains_key(folder) {
            return;
        }
        let (folder, source) = (folder.to_owned(), self.source.clone());
        self.depot_job.start(move |job| {
            let depot_folder = source.depot_folder(&folder);
            job.send((folder, depot_folder));
        });
    }

    /// A folder is entered; a file is picked.
    pub fn activate(&mut self, ctx: &egui::Context, entry: &BrowserEntry) -> Option<BrowserAction> {
        if entry.is_dir {
            self.navigate(ctx, entry.path.clone());
            None
        } else {
            Some(BrowserAction::Pick(entry.path.clone()))
        }
    }

    fn depot_paths(&self) -> DepotPaths<'_> {
        if self.source.is_depot() {
            return DepotPaths::Listed;
        }
        match self.depot_folders.get(&self.folder) {
            None => DepotPaths::Pending,
            Some(None) => DepotPaths::Unmapped,
            Some(Some(folder)) => DepotPaths::Under(folder),
        }
    }

    fn folder_hashes(&mut self) -> &HashService {
        self.hashes
            .get_or_insert_with(|| HashService::new(HASH_WORKERS))
    }

    fn poll(&mut self) {
        for (folder, depot_folder) in self.depot_job.poll() {
            self.depot_folders.insert(folder, depot_folder);
        }
        if !matches!(self.listing, Listing::Loading) {
            return;
        }
        let mut results = self.job.poll();
        if results.is_empty() && !self.job.is_running() {
            results = self.job.poll();
        }
        match results.pop() {
            Some(result) => self.listing = Listing::Done(result),
            None if !self.job.is_running() => {
                self.listing = Listing::Done(Err(format!(
                    "{}: listing stopped without a result",
                    self.folder
                )))
            }
            None => {}
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, columns: &mut BrowserColumns) -> Option<BrowserAction> {
        self.poll();
        let mut action = None;
        let mut target = None;
        let mut clicked = None;
        let mut hovered = None;
        let mut copy = None;
        let mut compare = None;
        let segments = split_path(&self.folder);
        ui.horizontal(|ui| {
            let height = ui.spacing().interact_size.y;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_sized([height, height], egui::Button::new("✖"))
                    .on_hover_text("Close (Esc)")
                    .clicked()
                {
                    action = Some(BrowserAction::Close);
                }
                let hint = format!("Show a folder diff with {} on this side", self.folder);
                if ui.button(COMPARE_FOLDER).on_hover_text(hint).clicked() {
                    compare = Some(self.folder.clone());
                }
                let bar = path_bar(
                    ui,
                    "folder_browser_path_bar",
                    &segments,
                    0,
                    |i| i + 1 < segments.len(),
                    None,
                    false,
                );
                match bar {
                    Some(PathBarAction::Segment(i)) => target = Some(segments[i].path.clone()),
                    Some(PathBarAction::Commit(text)) => {
                        target = Some(text.trim().trim_matches('"').to_owned())
                    }
                    None => {}
                }
            });
        });
        ui.separator();
        // First, so the rows drawn over it take their own clicks.
        let background = ui.interact(
            ui.available_rect_before_wrap(),
            ui.id().with("folder_browser_background"),
            egui::Sense::click(),
        );
        let menu = background.context_menu(|ui| {
            if compare_folder_item(ui, &self.folder) {
                compare = Some(self.folder.clone());
            }
        });
        if menu.is_some() {
            consume_menu_escape(ui.ctx());
        }
        let hashing = columns.hash && BrowserColumn::Hash.offered(self.depot_paths());
        if hashing {
            self.folder_hashes();
        }
        let parent = parent_folder(&self.folder);
        let listed = matches!(self.listing, Listing::Done(Ok(_)));
        if !listed
            && let Some(parent) = &parent
            && ui.selectable_label(false, "📁 ..").clicked()
        {
            target = Some(parent.clone());
        }
        match &self.listing {
            Listing::Loading => {
                ui.spinner();
            }
            Listing::Done(Err(error)) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            Listing::Done(Ok(entries)) => {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                ui.style_mut().interaction.selectable_labels = false;
                let parent_rows = usize::from(parent.is_some());
                let hashes = self.hashes.as_ref().filter(|_| hashing);
                let mut data = ColumnData {
                    depot_paths: self.depot_paths(),
                    hashes,
                    hash_requested: false,
                };
                // Read before the rows: a hash that finishes while they draw still gets a frame.
                let hashes_busy = hashes.is_some_and(|hashes| {
                    hashes.count_hash_queue() + hashes.count_active_hashes() > 0
                });
                let input = entries_table(
                    ui,
                    columns,
                    &mut data,
                    &self.folder,
                    parent.as_deref(),
                    entries,
                );
                let row_path = |row: usize| match row.checked_sub(parent_rows) {
                    None => parent.clone(),
                    Some(i) => Some(entries[i].path.clone()),
                };
                hovered = input.menu.or(input.hovered).and_then(row_path);
                copy = input.copy.and_then(row_path);
                compare = compare.or(input.compare);
                match input.clicked {
                    Some(row) if row < parent_rows => target = parent,
                    Some(row) => clicked = Some(entries[row - parent_rows].clone()),
                    None => {}
                }
                if hashes_busy || data.hash_requested {
                    ui.ctx().request_repaint_after(HASH_POLL);
                }
            }
        }
        let ctx = ui.ctx().clone();
        if let Some(path) = copy {
            clipboard::copy_paths(&ctx, &[copy_path(&*self.source, &path)]);
        }
        if let Some(folder) = compare {
            action = action.or(Some(BrowserAction::CompareFolder(copy_path(
                &*self.source,
                &folder,
            ))));
        }
        self.hovered = hovered.or_else(|| ui.ui_contains_pointer().then(|| self.folder.clone()));
        if let Some(entry) = clicked {
            action = action.or(self.activate(&ctx, &entry));
        }
        if let Some(folder) = target {
            self.navigate(&ctx, folder);
        }
        action
    }

    #[cfg(test)]
    fn wait(&mut self) -> &ListingResult {
        while matches!(self.listing, Listing::Loading) {
            self.poll();
            std::thread::yield_now();
        }
        match &self.listing {
            Listing::Done(result) => result,
            Listing::Loading => unreachable!(),
        }
    }

    fn load(&mut self, folder: &str) {
        let (folder, source) = (folder.to_owned(), self.source.clone());
        self.job.start(move |job| {
            job.send(listing(&*source, &folder));
        });
        self.listing = Listing::Loading;
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::{Arc, Mutex, mpsc},
        time::{Duration, Instant, SystemTime},
    };

    use eframe::egui;
    use zcommon::hash::hash_file_mmap;
    use zdiff::universal_path::UniversalPath;

    use super::{
        BrowserAction, BrowserColumn, BrowserEntry, ColumnData, DepotFolder, DepotPaths,
        FolderBrowser, FolderSource, LocalFolder, WorkspaceFolder, compared_folder, copy_path,
        depot_listing, listing, mode_text, parent_folder, unix_mode,
    };
    use crate::p4::FakeP4;

    fn until<T>(mut poll: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(value) = poll() {
                return value;
            }
            assert!(Instant::now() < deadline, "timed out");
            std::thread::yield_now();
        }
    }

    fn settled_depot_paths(browser: &mut FolderBrowser) -> DepotPaths<'_> {
        until(|| {
            browser.poll();
            (browser.depot_paths() != DepotPaths::Pending).then_some(())
        });
        browser.depot_paths()
    }

    struct InWorkspace(&'static str);

    impl FolderSource for InWorkspace {
        fn list(&self, folder: &str) -> Result<Vec<BrowserEntry>, String> {
            LocalFolder.list(folder)
        }

        fn depot_folder(&self, _folder: &str) -> Option<String> {
            Some(self.0.to_owned())
        }
    }

    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in ["b.txt", "A.txt", "c.rs"] {
            fs::write(dir.path().join(name), name).unwrap();
        }
        for name in ["zeta", "Beta", "alpha"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        dir
    }

    fn entry(dir: &tempfile::TempDir, name: &str, is_dir: bool) -> BrowserEntry {
        let path = dir.path().join(name);
        let meta = fs::metadata(&path).unwrap();
        BrowserEntry {
            name: name.to_owned(),
            path: path.to_string_lossy().into_owned(),
            is_dir,
            size: (!is_dir).then(|| meta.len()),
            modified: meta.modified().ok(),
            created: meta.created().ok(),
            mode: unix_mode(&meta),
        }
    }

    #[test]
    fn local_listing_has_folders_first_then_files_each_sorted() {
        let dir = tree();
        let folder = dir.path().to_string_lossy();
        assert_eq!(
            listing(&LocalFolder, &folder).unwrap(),
            [
                entry(&dir, "alpha", true),
                entry(&dir, "Beta", true),
                entry(&dir, "zeta", true),
                entry(&dir, "A.txt", false),
                entry(&dir, "b.txt", false),
                entry(&dir, "c.rs", false),
            ]
        );
    }

    #[test]
    fn a_local_file_has_its_size_and_dates_and_a_folder_only_its_dates() {
        let dir = tree();
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        fs::File::options()
            .write(true)
            .open(dir.path().join("c.rs"))
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let entries = listing(&LocalFolder, &dir.path().to_string_lossy()).unwrap();
        let file = entries.iter().find(|entry| entry.name == "c.rs").unwrap();
        assert_eq!(file.size, Some(4));
        assert_eq!(file.modified, Some(modified));
        let created = |name: &str| fs::metadata(dir.path().join(name)).unwrap().created().ok();
        assert_eq!(file.created, created("c.rs"));

        let folder = entries.iter().find(|entry| entry.name == "alpha").unwrap();
        assert_eq!(folder.size, None);
        assert!(folder.modified.is_some());
        assert_eq!(folder.created, created("alpha"));
    }

    #[test]
    fn local_listing_of_a_missing_folder_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let error = listing(&LocalFolder, &missing.to_string_lossy()).unwrap_err();
        assert!(error.contains(&*missing.to_string_lossy()), "{error}");
    }

    fn depot_entry(path: &str, is_dir: bool) -> BrowserEntry {
        BrowserEntry {
            name: path.rsplit('/').next().unwrap().to_owned(),
            path: path.to_owned(),
            is_dir,
            size: None,
            modified: None,
            created: None,
            mode: None,
        }
    }

    #[test]
    fn a_depot_file_is_modified_at_its_head_revision_time() {
        let p4 = FakeP4::new(|args: &[&str]| match args[1] {
            "files" => Ok("... depotFile //depot/main/a.txt\n... action edit\n... time 1700000000\n".into()),
            _ => Ok("... dir //depot/main/src\n".into()),
        });
        let entries = depot_listing("//depot/main", &p4).unwrap();
        assert_eq!(
            entries,
            [
                depot_entry("//depot/main/src", true),
                BrowserEntry {
                    modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
                    ..depot_entry("//depot/main/a.txt", false)
                },
            ]
        );
    }

    #[test]
    fn depot_listing_has_the_folders_and_the_files_at_head() {
        let p4 = FakeP4::new(|args: &[&str]| match args[1] {
            "dirs" => Ok("... dir //depot/main/src\n\n".to_owned()),
            "files" => Ok("... depotFile //depot/main/a b.txt\n\
                           ... rev 2\n\
                           ... action edit\n\
                           \n\
                           ... depotFile //depot/main/gone.txt\n\
                           ... rev 3\n\
                           ... action delete\n\
                           \n"
            .to_owned()),
            _ => panic!("unexpected p4 {args:?}"),
        });
        assert_eq!(
            depot_listing("//depot/main", &p4).unwrap(),
            [
                depot_entry("//depot/main/src", true),
                depot_entry("//depot/main/a b.txt", false),
            ]
        );
        assert_eq!(
            p4.calls(),
            [
                ["-ztag", "dirs", "//depot/main/*"],
                ["-ztag", "files", "//depot/main/*"],
            ]
        );
    }

    #[test]
    fn an_empty_depot_folder_lists_nothing_and_a_p4_error_is_the_listing_error() {
        let empty = FakeP4::new(|_: &[&str]| Ok(String::new()));
        assert_eq!(depot_listing("//depot/main", &empty).unwrap(), []);

        let failing = FakeP4::new(|_: &[&str]| Err("Connect to server failed".to_owned()));
        let error = depot_listing("//depot/main", &failing).unwrap_err();
        assert!(error.contains("Connect to server failed"), "{error}");
    }

    #[test]
    fn a_local_or_workspace_entry_copies_as_a_local_path_and_a_depot_entry_as_its_depot_path() {
        let local = UniversalPath::Local(r"C:\ws\a b.txt".into());
        assert_eq!(copy_path(&LocalFolder, r"C:\ws\a b.txt"), local);
        assert_eq!(copy_path(&WorkspaceFolder, r"C:\ws\a b.txt"), local);
        assert_eq!(
            copy_path(&DepotFolder, "//depot/main/src"),
            UniversalPath::Depot("//depot/main/src".into(), None)
        );
    }

    #[test]
    fn a_picked_depot_file_has_no_revision() {
        let p4 = FakeP4::new(|args: &[&str]| match args[1] {
            "files" => Ok("... depotFile //depot/main/a.txt\n... rev 7\n... action edit\n".into()),
            _ => Ok(String::new()),
        });
        let entries = depot_listing("//depot/main", &p4).unwrap();
        assert_eq!(
            UniversalPath::from(entries[0].path.as_str()),
            UniversalPath::Depot("//depot/main/a.txt".into(), None)
        );
    }

    #[test]
    fn parent_folder_is_the_previous_segment() {
        assert_eq!(parent_folder(r"C:\ws\src"), Some(r"C:\ws".to_owned()));
        assert_eq!(parent_folder(r"C:\ws"), Some(r"C:\".to_owned()));
        assert_eq!(parent_folder(r"C:\"), None);
        assert_eq!(
            parent_folder("//depot/main/src"),
            Some("//depot/main".to_owned())
        );
    }

    #[test]
    fn a_folder_is_entered_and_a_file_is_picked() {
        let dir = tree();
        let ctx = egui::Context::default();
        let mut browser = FolderBrowser::open(
            &ctx,
            dir.path().to_string_lossy().into_owned(),
            Arc::new(LocalFolder),
        );
        let entries = browser.wait().clone().unwrap();
        assert_eq!(browser.activate(&ctx, &entries[0]), None);
        assert_eq!(browser.folder, entries[0].path);
        assert_eq!(browser.wait().as_ref().unwrap(), &[]);

        let file = entry(&dir, "c.rs", false);
        assert_eq!(
            browser.activate(&ctx, &file),
            Some(BrowserAction::Pick(file.path.clone()))
        );
    }

    #[test]
    fn a_row_menu_compares_a_folder_row_a_file_rows_shown_folder_or_the_parent() {
        let dir = tree();
        let shown = dir.path().to_string_lossy().into_owned();
        let parent = parent_folder(&shown);
        let parent = parent.as_deref();
        let folder = entry(&dir, "alpha", true);
        let file = entry(&dir, "c.rs", false);
        assert_eq!(compared_folder(&shown, parent, Some(&folder)), folder.path);
        assert_eq!(compared_folder(&shown, parent, Some(&file)), shown);
        assert_eq!(compared_folder(&shown, parent, None), parent.unwrap());
    }

    #[test]
    fn permissions_read_like_ls() {
        assert_eq!(mode_text(0o100644), "-rw-r--r--");
        assert_eq!(mode_text(0o100755), "-rwxr-xr-x");
        assert_eq!(mode_text(0o040750), "drwxr-x---");
        assert_eq!(mode_text(0o120777), "lrwxrwxrwx");
        assert_eq!(mode_text(0o010600), "prw-------");
        assert_eq!(mode_text(0o140600), "srw-------");
        assert_eq!(mode_text(0o020620), "crw--w----");
        assert_eq!(mode_text(0o060660), "brw-rw----");
        assert_eq!(mode_text(0o000644), "?rw-r--r--");
        assert_eq!(mode_text(0o104755), "-rwsr-xr-x");
        assert_eq!(mode_text(0o104644), "-rwSr--r--");
        assert_eq!(mode_text(0o102711), "-rwx--s--x");
        assert_eq!(mode_text(0o102644), "-rw-r-Sr--");
        assert_eq!(mode_text(0o041777), "drwxrwxrwt");
        assert_eq!(mode_text(0o041776), "drwxrwxrwT");
    }

    #[cfg(unix)]
    #[test]
    fn a_local_entry_has_its_unix_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tree();
        fs::set_permissions(dir.path().join("c.rs"), fs::Permissions::from_mode(0o640)).unwrap();
        let entries = listing(&LocalFolder, &dir.path().to_string_lossy()).unwrap();
        let mode = |name: &str| {
            let entry = entries.iter().find(|entry| entry.name == name).unwrap();
            mode_text(entry.mode.unwrap())
        };
        assert_eq!(mode("c.rs"), "-rw-r-----");
        assert!(mode("alpha").starts_with('d'), "{}", mode("alpha"));
    }

    #[test]
    fn optional_columns_are_offered_by_where_the_folder_is() {
        use BrowserColumn::*;
        let offered = |depot_paths: DepotPaths| {
            BrowserColumn::ALL
                .into_iter()
                .filter(|column| column.offered(depot_paths))
                .collect::<Vec<_>>()
        };
        let permissions: &[BrowserColumn] = if cfg!(unix) { &[Permissions] } else { &[] };
        let local = [&[Size, Modified, Created][..], permissions, &[Hash]].concat();
        let workspace = [&[Size, Modified, Created][..], permissions, &[DepotPath, Hash]].concat();
        assert_eq!(offered(DepotPaths::Unmapped), local);
        assert_eq!(offered(DepotPaths::Under("//depot/main")), workspace);
        assert_eq!(offered(DepotPaths::Pending), workspace);
        assert_eq!(
            offered(DepotPaths::Listed),
            [Size, Modified, Created, DepotPath]
        );
    }

    #[test]
    fn a_workspace_folder_has_depot_paths_under_its_depot_folder_and_a_depot_folder_its_own() {
        let dir = tree();
        let ctx = egui::Context::default();
        let folder = dir.path().to_string_lossy().into_owned();
        let mut browser =
            FolderBrowser::open(&ctx, folder.clone(), Arc::new(InWorkspace("//depot/ws/src")));
        let depot_paths = settled_depot_paths(&mut browser);
        assert_eq!(depot_paths, DepotPaths::Under("//depot/ws/src"));
        let of = |name: &str, is_dir: bool| depot_paths.of(&entry(&dir, name, is_dir));
        assert_eq!(of("alpha", true).as_deref(), Some("//depot/ws/src/alpha"));
        assert_eq!(of("c.rs", false).as_deref(), Some("//depot/ws/src/c.rs"));
        assert_eq!(
            depot_paths.of(&depot_entry("/ws/src/a@1#2.txt", false)).as_deref(),
            Some("//depot/ws/src/a%401%232.txt")
        );

        let mut outside = FolderBrowser::open(&ctx, folder, Arc::new(LocalFolder));
        assert_eq!(settled_depot_paths(&mut outside), DepotPaths::Unmapped);

        let depot_file = depot_entry("//depot/main/a.txt", false);
        assert_eq!(
            DepotPaths::Listed.of(&depot_file).as_deref(),
            Some("//depot/main/a.txt")
        );
    }

    struct SlowWorkspace {
        release: Mutex<mpsc::Receiver<()>>,
        returned: Mutex<mpsc::Sender<()>>,
    }

    impl FolderSource for SlowWorkspace {
        fn list(&self, _folder: &str) -> Result<Vec<BrowserEntry>, String> {
            Ok(Vec::new())
        }

        fn depot_folder(&self, folder: &str) -> Option<String> {
            if folder == "/slow" {
                self.release.lock().unwrap().recv().unwrap();
                self.returned.lock().unwrap().send(()).unwrap();
            }
            Some(format!("//depot{folder}"))
        }
    }

    #[test]
    fn a_depot_folder_found_after_leaving_its_folder_is_dropped() {
        let (release, released) = mpsc::channel();
        let (returned_tx, returned) = mpsc::channel();
        let source = SlowWorkspace {
            release: Mutex::new(released),
            returned: Mutex::new(returned_tx),
        };
        let ctx = egui::Context::default();
        let mut browser = FolderBrowser::open(&ctx, "/slow".to_owned(), Arc::new(source));
        browser.navigate(&ctx, "/fast".to_owned());
        release.send(()).unwrap();
        returned.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(
            settled_depot_paths(&mut browser),
            DepotPaths::Under("//depot/fast")
        );
        std::thread::sleep(Duration::from_millis(50));
        browser.poll();
        assert!(!browser.depot_folders.contains_key("/slow"));
    }

    #[test]
    fn a_shown_file_is_hashed_in_the_background_and_forgotten_on_leaving_its_folder() {
        let dir = tree();
        let ctx = egui::Context::default();
        let mut browser = FolderBrowser::open(
            &ctx,
            dir.path().to_string_lossy().into_owned(),
            Arc::new(LocalFolder),
        );
        browser.wait();
        let file = entry(&dir, "c.rs", false);
        let hash_of = |browser: &mut FolderBrowser, entry: &BrowserEntry| {
            let mut data = ColumnData {
                depot_paths: DepotPaths::Unmapped,
                hashes: Some(browser.folder_hashes()),
                hash_requested: false,
            };
            (data.hash(entry), data.hash_requested)
        };
        assert_eq!(hash_of(&mut browser, &file), (None, true));
        let hash = until(|| hash_of(&mut browser, &file).0);
        assert_eq!(hash, hash_file_mmap(&file.path).unwrap().to_string());
        assert_eq!(
            hash_of(&mut browser, &entry(&dir, "alpha", true)),
            (None, false)
        );

        browser.navigate(&ctx, dir.path().join("alpha").to_string_lossy().into_owned());
        assert_eq!(browser.folder_hashes().get_hash(&file.path), None);
    }
}
