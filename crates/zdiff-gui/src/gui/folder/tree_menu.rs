use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use eframe::egui;
use zcommon_ui::keymap::Keymap;

use crate::folder::{folder_keymap::FolderAction, roots::Side};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Folder,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Hidden,
    Disabled(&'static str),
    Enabled,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RowMenu {
    pub open_diff: Item,
    pub open_file: Item,
    pub set_as_root: Item,
    pub set_as_folder: Item,
    pub open_in_explorer: Item,
    pub copy_path: Item,
}

/// `sides`: the row's entry in Folder 1 and Folder 2. None when the clicked side is empty.
pub fn row_menu(
    sides: [Option<Entry>; 2],
    clicked: Side,
    open_file_blocked: Option<&'static str>,
) -> Option<RowMenu> {
    let clicked_entry = match clicked {
        Side::Folder1 => sides[0],
        Side::Folder2 => sides[1],
    }?;
    let (set_as_root, set_as_folder) = match clicked_entry {
        Entry::File => (Item::Hidden, Item::Hidden),
        Entry::Folder if sides == [Some(Entry::Folder); 2] => (Item::Enabled, Item::Enabled),
        Entry::Folder => (
            Item::Disabled("Needs this folder on both sides"),
            Item::Enabled,
        ),
    };
    let (open_diff, open_file) = match clicked_entry {
        Entry::Folder => (Item::Hidden, Item::Hidden),
        Entry::File => (
            if sides == [Some(Entry::File); 2] {
                Item::Enabled
            } else {
                Item::Disabled("Needs this file on both sides")
            },
            open_file_blocked.map_or(Item::Enabled, Item::Disabled),
        ),
    };
    Some(RowMenu {
        open_diff,
        open_file,
        set_as_root,
        set_as_folder,
        open_in_explorer: Item::Enabled,
        copy_path: Item::Enabled,
    })
}

#[derive(Clone, Copy)]
pub struct RowMenuKeys<'a> {
    pub keymap: Option<&'a Keymap<FolderAction>>,
    pub opens_diff: bool,
    pub opens_file: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RowAction {
    OpenDiff,
    OpenFile,
    SetRoots([PathBuf; 2]),
    SetRoot(Side, PathBuf),
    OpenInExplorer(PathBuf),
    CopyPath,
}

pub fn show_row_menu(
    ui: &mut egui::Ui,
    menu: &RowMenu,
    paths: [Option<&Path>; 2],
    clicked: Side,
    keys: RowMenuKeys,
    row_items: impl FnOnce(&mut egui::Ui),
) -> Option<RowAction> {
    let mut action = None;
    let mut item = |ui: &mut egui::Ui,
                    item: Item,
                    text: &str,
                    shortcut: Option<String>,
                    on_click: &dyn Fn() -> RowAction| {
        let mut button = egui::Button::new(text);
        if let Some(shortcut) = shortcut {
            button = button.shortcut_text(shortcut);
        }
        let response = match item {
            Item::Hidden => return,
            Item::Disabled(reason) => ui
                .add_enabled(false, button)
                .on_disabled_hover_text(reason),
            Item::Enabled => ui.add(button),
        };
        if response.clicked() {
            action = Some(on_click());
        }
    };
    let path = |side: Side| {
        let path = match side {
            Side::Folder1 => paths[0],
            Side::Folder2 => paths[1],
        };
        path.expect("the menu only offers items for sides that exist")
            .to_path_buf()
    };
    let key_text = |action| keys.keymap?.first_shortcut_text(action);
    let open_diff_key = keys
        .opens_diff
        .then_some(FolderAction::OpenDiff)
        .and_then(key_text);
    item(ui, menu.open_diff, "Open Diff", open_diff_key, &|| {
        RowAction::OpenDiff
    });
    let open_file_key = keys
        .opens_file
        .then_some(FolderAction::OpenFile)
        .and_then(key_text);
    item(ui, menu.open_file, "Open File", open_file_key, &|| {
        RowAction::OpenFile
    });
    item(ui, menu.set_as_root, "Open Folder Pair", None, &|| {
        RowAction::SetRoots([path(Side::Folder1), path(Side::Folder2)])
    });
    item(ui, menu.set_as_folder, "Open as Left Folder", None, &|| {
        RowAction::SetRoot(Side::Folder1, path(clicked))
    });
    item(ui, menu.set_as_folder, "Open as Right Folder", None, &|| {
        RowAction::SetRoot(Side::Folder2, path(clicked))
    });
    row_items(ui);
    ui.separator();
    item(ui, menu.open_in_explorer, FILE_MANAGER.label(), None, &|| {
        RowAction::OpenInExplorer(path(clicked))
    });
    let copy_key = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::C);
    let copy_key = Some(ui.ctx().format_shortcut(&copy_key));
    item(ui, menu.copy_path, "Copy Path", copy_key, &|| {
        RowAction::CopyPath
    });
    action
}

pub type RootRequests = [Option<PathBuf>; 2];

pub fn apply_row_action(action: RowAction, root_requests: &mut RootRequests) {
    match action {
        RowAction::OpenDiff | RowAction::OpenFile | RowAction::CopyPath => {
            unreachable!("the row's cell handles it")
        }
        RowAction::SetRoots(paths) => *root_requests = paths.map(Some),
        RowAction::SetRoot(Side::Folder1, path) => root_requests[0] = Some(path),
        RowAction::SetRoot(Side::Folder2, path) => root_requests[1] = Some(path),
        RowAction::OpenInExplorer(path) => open_in_file_manager(&path),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileManager {
    Explorer,
    Finder,
    XdgOpen,
}

const FILE_MANAGER: FileManager = if cfg!(windows) {
    FileManager::Explorer
} else if cfg!(target_os = "macos") {
    FileManager::Finder
} else {
    FileManager::XdgOpen
};

impl FileManager {
    fn label(self) -> &'static str {
        match self {
            FileManager::Explorer => "Show in Explorer",
            FileManager::Finder => "Show in Finder",
            FileManager::XdgOpen => "Open in File Manager",
        }
    }

    fn command(self, path: &Path, is_dir: bool) -> (&'static str, Vec<OsString>) {
        match self {
            FileManager::Explorer => {
                let mut arg = OsString::from("/select,\"");
                arg.push(path);
                arg.push("\"");
                ("explorer.exe", vec![arg])
            }
            FileManager::Finder => ("open", vec!["-R".into(), path.into()]),
            FileManager::XdgOpen => {
                let folder = if is_dir {
                    path
                } else {
                    path.parent().unwrap_or(path)
                };
                ("xdg-open", vec![folder.into()])
            }
        }
    }
}

fn open_in_file_manager(path: &Path) {
    let (program, args) = FILE_MANAGER.command(path, path.is_dir());
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer parses /select itself and needs the quotes inside the argument, so no Rust quoting.
        for arg in &args {
            command.raw_arg(arg);
        }
    }
    #[cfg(not(windows))]
    command.args(&args);
    // Explorer exits with 1 even when it worked, so only a failed spawn is an error.
    match command.spawn() {
        Ok(child) => zdiff_folder::external_diff_tool::wait_in_background(child),
        Err(e) => log::error!(
            "{} failed for {}: {e}",
            FILE_MANAGER.label(),
            path.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_on_both_sides_offers_every_item_from_either_side() {
        let both = [Some(Entry::Folder), Some(Entry::Folder)];
        let expected = || RowMenu {
            open_diff: Item::Hidden,
            open_file: Item::Hidden,
            set_as_root: Item::Enabled,
            set_as_folder: Item::Enabled,
            open_in_explorer: Item::Enabled,
            copy_path: Item::Enabled,
        };
        assert_eq!(row_menu(both, Side::Folder1, None), Some(expected()));
        assert_eq!(row_menu(both, Side::Folder2, None), Some(expected()));
    }

    #[test]
    fn a_folder_on_one_side_disables_set_as_root() {
        for (sides, clicked) in [
            ([Some(Entry::Folder), None], Side::Folder1),
            ([None, Some(Entry::Folder)], Side::Folder2),
        ] {
            let menu = row_menu(sides, clicked, None).unwrap();
            assert!(matches!(menu.set_as_root, Item::Disabled(_)));
            assert_eq!(menu.set_as_folder, Item::Enabled);
            assert_eq!(menu.open_in_explorer, Item::Enabled);
            assert_eq!(menu.copy_path, Item::Enabled);
        }
    }

    #[test]
    fn clicking_the_empty_side_of_a_one_sided_row_opens_no_menu() {
        assert_eq!(
            row_menu([Some(Entry::Folder), None], Side::Folder2, None),
            None
        );
        assert_eq!(
            row_menu([None, Some(Entry::File)], Side::Folder1, None),
            None
        );
    }

    #[test]
    fn a_file_offers_its_diff_when_on_both_sides_and_itself_unless_blocked() {
        let expected = |open_diff, open_file| RowMenu {
            open_diff,
            open_file,
            set_as_root: Item::Hidden,
            set_as_folder: Item::Hidden,
            open_in_explorer: Item::Enabled,
            copy_path: Item::Enabled,
        };
        let both = [Some(Entry::File), Some(Entry::File)];
        let every_item = Some(expected(Item::Enabled, Item::Enabled));
        assert_eq!(row_menu(both, Side::Folder1, None), every_item);
        assert_eq!(row_menu(both, Side::Folder2, None), every_item);
        assert_eq!(
            row_menu([None, Some(Entry::File)], Side::Folder2, None),
            Some(expected(
                Item::Disabled("Needs this file on both sides"),
                Item::Enabled
            ))
        );
        assert_eq!(
            row_menu(both, Side::Folder1, Some("revision")),
            Some(expected(Item::Enabled, Item::Disabled("revision")))
        );
    }

    #[test]
    fn a_folder_facing_a_file_follows_the_clicked_side() {
        let sides = [Some(Entry::Folder), Some(Entry::File)];
        let folder = row_menu(sides, Side::Folder1, None).unwrap();
        assert!(matches!(folder.set_as_root, Item::Disabled(_)));
        assert_eq!(folder.set_as_folder, Item::Enabled);
        assert_eq!(folder.open_diff, Item::Hidden);
        assert_eq!(folder.open_file, Item::Hidden);
        let file = row_menu(sides, Side::Folder2, None).unwrap();
        assert_eq!(file.set_as_root, Item::Hidden);
        assert_eq!(file.set_as_folder, Item::Hidden);
        assert_eq!(file.copy_path, Item::Enabled);
        assert!(matches!(file.open_diff, Item::Disabled(_)));
        assert_eq!(file.open_file, Item::Enabled);
    }

    #[test]
    fn explorer_selects_the_item_with_the_quotes_inside_one_argument() {
        for is_dir in [false, true] {
            assert_eq!(
                FileManager::Explorer.command(Path::new(r"C:\my ws\a b.txt"), is_dir),
                (
                    "explorer.exe",
                    vec![OsString::from(r#"/select,"C:\my ws\a b.txt""#)]
                )
            );
        }
    }

    #[test]
    fn finder_reveals_the_item() {
        for is_dir in [false, true] {
            assert_eq!(
                FileManager::Finder.command(Path::new("/my ws/a b"), is_dir),
                (
                    "open",
                    vec![OsString::from("-R"), OsString::from("/my ws/a b")]
                )
            );
        }
    }

    #[test]
    fn xdg_open_opens_the_folder_of_a_file_or_the_folder_itself() {
        assert_eq!(
            FileManager::XdgOpen.command(Path::new("/my ws/src/a b.txt"), false),
            ("xdg-open", vec![OsString::from("/my ws/src")])
        );
        assert_eq!(
            FileManager::XdgOpen.command(Path::new("/my ws/src"), true),
            ("xdg-open", vec![OsString::from("/my ws/src")])
        );
    }
}
