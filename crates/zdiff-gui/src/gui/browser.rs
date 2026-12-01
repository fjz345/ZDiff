use std::{sync::Arc, time::SystemTime};

use eframe::egui;
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};
use zcommon::job::Job;
use zcommon::path::split_path;
use zcommon_ui::pathbar::{PathBarAction, path_bar};
use zdiff::universal_path::UniversalPath;

use crate::meta_text::{date_text, size_text};
use crate::p4::{P4Command, P4Runner, parse_dirs, parse_head_files};

const MIN_NAME_WIDTH: f32 = 150.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserColumns {
    pub size: bool,
    pub modified: bool,
    pub created: bool,
}

impl Default for BrowserColumns {
    fn default() -> Self {
        Self {
            size: true,
            modified: true,
            created: false,
        }
    }
}

impl BrowserColumns {
    fn shown(&mut self, column: BrowserColumn) -> &mut bool {
        match column {
            BrowserColumn::Size => &mut self.size,
            BrowserColumn::Modified => &mut self.modified,
            BrowserColumn::Created => &mut self.created,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowserColumn {
    Size,
    Modified,
    Created,
}

impl BrowserColumn {
    const ALL: [Self; 3] = [Self::Size, Self::Modified, Self::Created];

    fn header(self) -> &'static str {
        match self {
            Self::Size => "Size",
            Self::Modified => "Date modified",
            Self::Created => "Date created",
        }
    }

    fn text(self, entry: &BrowserEntry) -> Option<String> {
        match self {
            Self::Size => entry.size.map(size_text),
            Self::Modified => entry.modified.and_then(date_text),
            Self::Created => entry.created.and_then(date_text),
        }
    }

    fn width(self, ui: &egui::Ui) -> f32 {
        let sample = match self {
            Self::Size => "1023.9 MB".to_owned(),
            Self::Modified | Self::Created => {
                date_text(SystemTime::UNIX_EPOCH).unwrap_or_default()
            }
        };
        let font = egui::TextStyle::Body.resolve(ui.style());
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

fn entries_table(
    ui: &mut egui::Ui,
    columns: &mut BrowserColumns,
    parent_rows: usize,
    entries: &[BrowserEntry],
) -> Option<usize> {
    let row_height =
        ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
    let spacing = ui.spacing().item_spacing.x;
    let width = ui.available_width() - ui.spacing().scroll.allocated_width();
    let candidates: Vec<_> = BrowserColumn::ALL
        .into_iter()
        .filter(|&column| *columns.shown(column))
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
    let mut clicked = None;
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
                for column in BrowserColumn::ALL {
                    ui.checkbox(columns.shown(column), column.header());
                }
            });
            // The menu closes on Esc without consuming it; the pane would close the browser too.
            if menu.is_some() {
                response
                    .ctx
                    .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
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
                        if let Some(text) = entry.and_then(|entry| column.text(entry)) {
                            column.cell(ui, egui::RichText::new(text).weak());
                        }
                    });
                }
                if row.response().clicked() {
                    clicked = Some(index);
                }
            });
        });
    clicked
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
}

pub trait FolderSource: Send + Sync {
    fn list(&self, folder: &str) -> Result<Vec<BrowserEntry>, String>;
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
            });
        }
        Ok(entries)
    }
}

pub struct DepotFolder;

impl FolderSource for DepotFolder {
    fn list(&self, folder: &str) -> Result<Vec<BrowserEntry>, String> {
        let p4 = P4Command::new(false).for_file(UniversalPath::Depot(folder.to_owned(), None));
        depot_listing(folder, &p4)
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

pub fn parent_folder(folder: &str) -> Option<String> {
    let mut segments = split_path(folder);
    segments.pop()?;
    segments.pop().map(|parent| parent.path)
}

#[derive(Debug, PartialEq, Eq)]
pub enum BrowserAction {
    Pick(String),
    Close,
}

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
}

impl FolderBrowser {
    pub fn open(ctx: &egui::Context, folder: String, source: Arc<dyn FolderSource>) -> Self {
        let ctx = ctx.clone();
        let mut browser = Self {
            folder: String::new(),
            source,
            listing: Listing::Loading,
            job: Job::new(move || ctx.request_repaint()),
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
        self.folder = folder;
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

    fn poll(&mut self) {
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
        let segments = split_path(&self.folder);
        ui.horizontal(|ui| {
            let height = ui.spacing().interact_size.y;
            let bar_width = ui.available_width() - height - ui.spacing().item_spacing.x;
            let bar = ui
                .allocate_ui(egui::vec2(bar_width, height), |ui| {
                    path_bar(
                        ui,
                        "folder_browser_path_bar",
                        &segments,
                        0,
                        |i| i + 1 < segments.len(),
                        None,
                        false,
                    )
                })
                .inner;
            match bar {
                Some(PathBarAction::Segment(i)) => target = Some(segments[i].path.clone()),
                Some(PathBarAction::Commit(text)) => {
                    target = Some(text.trim().trim_matches('"').to_owned())
                }
                None => {}
            }
            if ui
                .add_sized([height, height], egui::Button::new("✖"))
                .on_hover_text("Close (Esc)")
                .clicked()
            {
                action = Some(BrowserAction::Close);
            }
        });
        ui.separator();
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
                match entries_table(ui, columns, parent_rows, entries) {
                    Some(row) if row < parent_rows => target = parent,
                    Some(row) => clicked = Some(entries[row - parent_rows].clone()),
                    None => {}
                }
            }
        }
        let ctx = ui.ctx().clone();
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
        sync::Arc,
        time::{Duration, SystemTime},
    };

    use eframe::egui;
    use zdiff::universal_path::UniversalPath;

    use super::{
        BrowserAction, BrowserEntry, FolderBrowser, LocalFolder, depot_listing, listing,
        parent_folder,
    };
    use crate::p4::FakeP4;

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
}
