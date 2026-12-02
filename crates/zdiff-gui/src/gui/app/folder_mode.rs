use std::{collections::HashSet, path::Path};

use eframe::egui;
use zdiff::universal_path::{DepotRev, UniversalPath};

use super::{ZApp, state::AppStateCtx};
use crate::{
    browser::parent_folder,
    file::{FileProcessor, SideKind},
    folder::view::root_of_side,
    ui_egui::active_side::ActiveSide,
    viewer::{folder_pair, folder_side_errors},
};

pub(super) fn folder_key(path: &UniversalPath) -> String {
    match path {
        UniversalPath::Depot(folder, _) => folder.clone(),
        UniversalPath::Local(folder) | UniversalPath::Git(folder, _) => {
            folder.to_string_lossy().into_owned()
        }
    }
}

pub(super) fn load_errors(
    file_1: &mut FileProcessor,
    file_2: &mut FileProcessor,
) -> [Option<String>; 2] {
    let held = folder_side_errors([file_1.kind(), file_2.kind()], false);
    [(file_1, held[0]), (file_2, held[1])].map(|(file, held)| {
        if held {
            let path = file.get_path_as_string();
            Some(format!("{path} is a folder, the other side is a file"))
        } else {
            file.load_error().map(str::to_owned)
        }
    })
}

impl AppStateCtx {
    pub(super) fn resolve_folder_pair(&mut self, merge_open: bool) -> bool {
        let kinds = [self.file_1.kind(), self.file_2.kind()];
        let keys = [self.file_1.get_full_path(), self.file_2.get_full_path()]
            .map(|path| folder_key(&path));
        let known = keys.each_ref().map(|key| self.known_folders.contains(key));
        let folders = !merge_open && folder_pair(kinds, known);
        let held = folder_side_errors(kinds, folders);
        self.file_1.hold_load(folders || held[0]);
        self.file_2.hold_load(folders || held[1]);
        if folders {
            let shown = keys.into_iter().filter(|key| !key.is_empty());
            self.known_folders.extend(shown);
        }
        folders
    }
}

pub(super) fn compare_folder(
    file_1: &mut FileProcessor,
    file_2: &mut FileProcessor,
    known_folders: &mut HashSet<String>,
    side: ActiveSide,
    folder: UniversalPath,
) {
    let (this, other) = match side {
        ActiveSide::Left => (file_1, file_2),
        ActiveSide::Right => (file_2, file_1),
    };
    let other_path = other.get_full_path();
    let folderish =
        other.kind() == SideKind::Folder || known_folders.contains(&folder_key(&other_path));
    let partner = folder_partner(&other_path, folderish, other.label().is_some());
    if partner != other_path {
        other.restore_path(partner.clone(), None);
    }
    this.restore_path(folder.clone(), None);
    let sides = [folder, partner]
        .into_iter()
        .filter(|side| !side.is_empty());
    known_folders.extend(sides.map(|side| folder_key(&side)));
}

fn folder_partner(other: &UniversalPath, folderish: bool, labelled: bool) -> UniversalPath {
    if folderish || other.is_empty() {
        return other.clone();
    }
    if labelled {
        return UniversalPath::default();
    }
    let parent = |file: &Path| file.parent().map(Path::to_path_buf).unwrap_or_default();
    match other {
        UniversalPath::Local(file) => UniversalPath::Local(parent(file)),
        UniversalPath::Git(file, rev) => UniversalPath::Git(parent(file), rev.clone()),
        UniversalPath::Depot(file, rev) => UniversalPath::Depot(
            parent_folder(file).unwrap_or_default(),
            rev.filter(|rev| !matches!(rev, DepotRev::Rev(_))),
        ),
    }
}

impl ZApp {
    pub(super) fn poll_folder(
        &mut self,
        ctx: &egui::Context,
        state: &mut AppStateCtx,
        map_claims_back: bool,
    ) {
        let sides = [state.file_1.get_full_path(), state.file_2.get_full_path()];
        self.folder.set_roots(sides.each_ref().map(root_of_side));
        let blocked = self.shortcuts_blocked();
        self.folder.poll(ctx, map_claims_back, blocked);
        if self.folder.refresh_requested() {
            self.refresh_folders(&mut state.file_1, &mut state.file_2);
        }
        self.frame_stats.mark("Folder polling");
    }

    pub(super) fn capturing_shortcut(&self) -> bool {
        self.keymap_editor.is_capturing() || self.folder_keymap_editor.is_capturing()
    }

    pub(super) fn shortcuts_blocked(&self) -> bool {
        self.capturing_shortcut() || self.file_change.is_some()
    }

    pub(super) fn refresh_folders(
        &mut self,
        file_1: &mut FileProcessor,
        file_2: &mut FileProcessor,
    ) {
        // A side's cached kind goes stale when its folder was deleted or replaced by a file.
        Self::refresh_file_contents(file_1, file_2);
        // Files opened from the folders are cached by size and mtime, which an edit can keep.
        file_1.forget_cached_loads();
        file_2.forget_cached_loads();
        self.folder.refresh();
    }

    pub(super) fn apply_folder_root_requests(&mut self, state: &mut AppStateCtx) {
        let files = [&mut state.file_1, &mut state.file_2];
        for (file, root) in files.into_iter().zip(self.folder.take_root_requests()) {
            if let Some(root) = root {
                file.restore_path(UniversalPath::from(root), None);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn idle_showing_folder(folder: crate::folder::view::FolderView) -> ZApp {
        use super::state::AppState;

        assert!(
            folder.roots().iter().any(Option::is_some),
            "without a root the sides are no folder pair"
        );
        let mut state = AppStateCtx::default();
        for (file, root) in [&mut state.file_1, &mut state.file_2]
            .into_iter()
            .zip(folder.roots())
        {
            let side = root.map(UniversalPath::from).unwrap_or_default();
            state.known_folders.insert(folder_key(&side));
            file.restore_path(side, None);
        }
        let mut app = ZApp::new();
        app.folder = folder;
        app.state = Some(AppState::Idle(state));
        app
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use zdiff::universal_path::UniversalPath;

    use super::{AppStateCtx, compare_folder};
    use crate::ui_egui::active_side::ActiveSide;

    fn with_sides(left: &str, right: &str) -> AppStateCtx {
        let mut state = AppStateCtx::default();
        state.file_1.restore_path(UniversalPath::new(left), None);
        state.file_2.restore_path(UniversalPath::new(right), None);
        state
    }

    fn sides(state: &mut AppStateCtx) -> [String; 2] {
        [state.file_1.get_full_path(), state.file_2.get_full_path()].map(|side| side.to_string())
    }

    fn compare(state: &mut AppStateCtx, side: ActiveSide, folder: UniversalPath) {
        let AppStateCtx {
            file_1,
            file_2,
            known_folders,
            ..
        } = state;
        compare_folder(file_1, file_2, known_folders, side, folder);
    }

    #[test]
    fn a_compared_folder_pairs_with_the_folder_of_the_other_sides_file() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        for (folder, file) in [(&old, "a.rs"), (&new, "b.rs")] {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join(file), "x").unwrap();
        }
        let mut state = AppStateCtx::default();
        state.file_1.restore_path(old.join("a.rs").into(), None);
        state.file_2.restore_path(new.join("b.rs").into(), None);

        compare(&mut state, ActiveSide::Left, old.clone().into());

        assert_eq!(
            [state.file_1.get_full_path(), state.file_2.get_full_path()],
            [old.into(), new.into()]
        );
        assert!(state.resolve_folder_pair(false));
    }

    #[test]
    fn the_other_sides_depot_or_git_file_becomes_its_folder_at_the_same_change() {
        let mut state = with_sides("//depot/main/a.rs#3", "//depot/dev/b.rs#2");
        compare(
            &mut state,
            ActiveSide::Right,
            UniversalPath::new("//depot/dev/src"),
        );
        assert_eq!(sides(&mut state), ["//depot/main", "//depot/dev/src"]);
        assert!(state.resolve_folder_pair(false));

        let mut state = with_sides("//depot/main/a.rs@1234", r"C:\ws\b.rs");
        compare(&mut state, ActiveSide::Right, UniversalPath::new(r"C:\ws"));
        assert_eq!(sides(&mut state), ["//depot/main@1234", r"C:\ws"]);

        let src = std::path::Path::new("ws").join("src");
        let git = |path: &std::path::Path| format!("{}@git:origin/main", path.display());
        let mut state = with_sides("a.rs", &git(&src.join("b.rs")));
        compare(&mut state, ActiveSide::Left, UniversalPath::new("ws"));
        assert_eq!(sides(&mut state), ["ws".to_owned(), git(&src)]);
    }

    #[test]
    fn a_labelled_other_side_is_emptied_and_an_empty_or_folder_one_is_kept() {
        let mut state = with_sides(r"C:\ws\a.rs", r"C:\Temp\p4v\b.rs#3");
        state.file_2.set_label(Some("b.rs#3 (depot)".to_owned()));
        compare(&mut state, ActiveSide::Left, UniversalPath::new(r"C:\ws"));
        assert_eq!(sides(&mut state), [r"C:\ws", ""]);
        assert!(state.resolve_folder_pair(false));

        let mut state = with_sides("", r"C:\ws\b.rs");
        compare(&mut state, ActiveSide::Right, UniversalPath::new(r"C:\ws"));
        assert_eq!(sides(&mut state), ["", r"C:\ws"]);

        let mut state = with_sides("//depot/main/a.rs", "//depot/dev");
        state.known_folders.insert("//depot/dev".to_owned());
        state.file_2.set_label(Some("dev".to_owned()));
        compare(
            &mut state,
            ActiveSide::Left,
            UniversalPath::new("//depot/main"),
        );
        assert_eq!(sides(&mut state), ["//depot/main", "//depot/dev"]);
        assert_eq!(state.file_2.label(), Some("dev"));
        assert!(state.resolve_folder_pair(false));
    }
}
