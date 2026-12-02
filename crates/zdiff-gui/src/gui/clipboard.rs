use std::path::{Path, PathBuf};

use eframe::egui::{self, text_selection::LabelSelectionState};
use zdiff::universal_path::UniversalPath;

const LINE_END: &str = if cfg!(windows) { "\r\n" } else { "\n" };

#[derive(Debug, PartialEq)]
struct Payload {
    text: String,
    files: Vec<PathBuf>,
}

fn payload(paths: &[UniversalPath]) -> Payload {
    Payload {
        text: paths
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(LINE_END),
        files: paths
            .iter()
            .filter_map(UniversalPath::as_path)
            .map(Path::to_path_buf)
            .collect(),
    }
}

pub fn copy_requested(ctx: &egui::Context, keyboard_taken: bool) -> bool {
    !keyboard_taken
        && ctx.input(|i| i.events.iter().any(|event| matches!(event, egui::Event::Copy)))
        && !ctx.plugin::<LabelSelectionState>().lock().has_selection()
        && ctx.memory(|memory| memory.top_modal_layer()).is_none()
}

pub fn copy_paths(ctx: &egui::Context, paths: &[UniversalPath]) {
    assert!(!paths.is_empty(), "nothing to copy");
    let absolute = |local: &Path| std::path::absolute(local).unwrap_or_else(|_| local.into());
    let paths: Vec<_> = paths
        .iter()
        .map(|path| match path {
            UniversalPath::Local(local) => UniversalPath::Local(absolute(local)),
            other => other.clone(),
        })
        .collect();
    set_clipboard(ctx, payload(&paths));
}

#[cfg(all(windows, not(test)))]
fn set_clipboard(ctx: &egui::Context, payload: Payload) {
    if let Err(err) = set_windows_clipboard(&payload) {
        log::error!("Copy: {err}; copying the paths as text only");
        ctx.copy_text(payload.text);
    }
}

#[cfg(all(not(windows), not(test)))]
fn set_clipboard(ctx: &egui::Context, payload: Payload) {
    ctx.copy_text(payload.text);
}

#[cfg(test)]
thread_local! {
    static COPIED: std::cell::RefCell<Vec<Payload>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn set_clipboard(_ctx: &egui::Context, payload: Payload) {
    COPIED.with_borrow_mut(|copied| copied.push(payload));
}

#[cfg(test)]
pub fn take_copied() -> Vec<(String, Vec<PathBuf>)> {
    COPIED
        .take()
        .into_iter()
        .map(|payload| (payload.text, payload.files))
        .collect()
}

// One open for both formats: arboard and egui empty the clipboard on every set.
#[cfg(all(windows, not(test)))]
fn set_windows_clipboard(payload: &Payload) -> Result<(), String> {
    use clipboard_win::{Clipboard, options::NoClear, raw};

    let files: Option<Vec<&str>> = payload.files.iter().map(|file| file.to_str()).collect();
    let _open =
        Clipboard::new_attempts(10).map_err(|err| format!("opening the clipboard: {err}"))?;
    raw::empty().map_err(|err| format!("emptying the clipboard: {err}"))?;
    match files {
        Some(files) if !files.is_empty() => {
            raw::set_file_list(&files).map_err(|err| format!("setting the file list: {err}"))?
        }
        Some(_) => {}
        None => {
            log::warn!("Copy: a path is not valid Unicode, so the files are copied as text only")
        }
    }
    raw::set_string_with(&payload.text, NoClear).map_err(|err| format!("setting the text: {err}"))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use eframe::egui;
    use zdiff::universal_path::{DepotRev, GitRev, UniversalPath};

    use super::{LINE_END, Payload, copy_requested, payload};

    fn local(path: &str) -> UniversalPath {
        UniversalPath::Local(PathBuf::from(path))
    }

    fn copy_requested_with(modal_open: bool) -> bool {
        let ctx = egui::Context::default();
        let draw_modal = |ctx: &egui::Context| {
            if modal_open {
                egui::Modal::new(egui::Id::new("modal")).show(ctx, |ui| ui.label("Sure?"));
            }
        };
        let _ = ctx.run(egui::RawInput::default(), draw_modal);
        let mut requested = false;
        let copy = egui::RawInput {
            events: vec![egui::Event::Copy],
            ..Default::default()
        };
        let _ = ctx.run(copy, |ctx| {
            requested = copy_requested(ctx, false);
            draw_modal(ctx);
        });
        requested
    }

    #[test]
    fn a_copy_is_not_requested_while_a_modal_is_open() {
        assert!(copy_requested_with(false));
        assert!(!copy_requested_with(true));
    }

    #[test]
    fn one_local_path_is_a_file_and_its_unquoted_path_without_a_line_end() {
        assert_eq!(
            payload(&[local("C:\\a b\\c.txt")]),
            Payload {
                text: "C:\\a b\\c.txt".to_owned(),
                files: vec![PathBuf::from("C:\\a b\\c.txt")],
            }
        );
    }

    #[test]
    fn several_local_paths_are_files_and_one_line_each_in_order() {
        assert_eq!(
            payload(&[local("C:\\b.txt"), local("C:\\dir"), local("C:\\a.txt")]),
            Payload {
                text: ["C:\\b.txt", "C:\\dir", "C:\\a.txt"].join(LINE_END),
                files: ["C:\\b.txt", "C:\\dir", "C:\\a.txt"].map(PathBuf::from).to_vec(),
            }
        );
    }

    #[test]
    fn depot_and_git_paths_are_text_only() {
        let depot = UniversalPath::Depot("//depot/a.txt".to_owned(), Some(DepotRev::Rev(3)));
        let shelf = UniversalPath::Depot("//depot/b.txt".to_owned(), Some(DepotRev::Shelf(12)));
        let git = UniversalPath::Git(PathBuf::from("C:\\repo\\c.txt"), GitRev::Rev("abc".into()));
        let paths = [depot, local("C:\\d.txt"), shelf, git.clone()];

        let copied = payload(&paths);

        let lines = ["//depot/a.txt#3", "C:\\d.txt", "//depot/b.txt@=12", &git.to_string()];
        assert_eq!(copied.text, lines.join(LINE_END));
        assert_eq!(copied.files, [PathBuf::from("C:\\d.txt")]);
    }
}
