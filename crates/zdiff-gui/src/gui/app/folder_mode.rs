use eframe::egui;
use zdiff::universal_path::UniversalPath;

use super::{ZApp, state::AppStateCtx};
use crate::{
    file::FileProcessor,
    folder::view::root_of_side,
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
