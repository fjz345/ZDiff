use std::{path::Path, process::Command};

use eframe::egui;
use serde::{Deserialize, Serialize};
use zdiff::universal_path::UniversalPath;
use zdiff_folder::{
    external_diff_tool::{split_args, wait_in_background},
    vcs_source::ContentSource,
};

use crate::{cli, folder::tools_window::resolve_tool_exe};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FileOpener {
    #[default]
    ZDiff,
    DefaultApp,
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenFileSettings {
    pub opener: FileOpener,
    pub program: String,
    pub arguments: String,
    pub double_click_opens_file: bool,
    pub new_window: bool,
}

impl Default for OpenFileSettings {
    fn default() -> Self {
        Self {
            opener: FileOpener::ZDiff,
            program: String::new(),
            arguments: format!("\"{PATH_PLACEHOLDER}\""),
            double_click_opens_file: true,
            new_window: false,
        }
    }
}

const PATH_PLACEHOLDER: &str = "{path}";

impl OpenFileSettings {
    pub fn blocked(&self, content: &ContentSource) -> Option<&'static str> {
        let on_disk = matches!(content, ContentSource::Disk);
        (self.opener != FileOpener::ZDiff && !on_disk)
            .then_some("Not a file on disk: only ZDiff opens git and depot revisions")
    }
}

pub fn default_app_command(path: &Path) -> Command {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut command = Command::new(program);
    command.arg(path);
    command
}

pub fn custom_command(settings: &OpenFileSettings, path: &Path) -> Result<Command, String> {
    if settings.program.trim().is_empty() {
        return Err("the custom command has no program".to_owned());
    }
    let program = resolve_tool_exe(Path::new(&settings.program)).map_err(|e| e.to_string())?;
    let path = path
        .to_str()
        .ok_or_else(|| format!("{} is not valid Unicode", path.display()))?;
    let args = command_arguments(&settings.arguments, path, cfg!(windows))?;
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The template carries its own quotes, like the diff tools' templates.
        for arg in &args {
            command.raw_arg(arg);
        }
    }
    #[cfg(not(windows))]
    command.args(&args);
    Ok(command)
}

fn command_arguments(template: &str, path: &str, raw: bool) -> Result<Vec<String>, String> {
    if !template.contains(PATH_PLACEHOLDER) {
        return Err(format!("the arguments have no {PATH_PLACEHOLDER}"));
    }
    if raw {
        return Ok(vec![template.replace(PATH_PLACEHOLDER, path)]);
    }
    let args = split_args(template).map_err(|e| e.to_string())?;
    Ok(args
        .iter()
        .map(|arg| arg.replace(PATH_PLACEHOLDER, path))
        .collect())
}

// Explorer exits with 1 even when it worked, so only a failed spawn is an error.
pub fn spawn(mut command: Command) -> Result<(), String> {
    log::info!("Opening file {command:?}");
    match command.spawn() {
        Ok(child) => {
            wait_in_background(child);
            Ok(())
        }
        Err(e) => Err(format!("{}: {e}", command.get_program().to_string_lossy())),
    }
}

pub fn spawn_new_window(pair: &[UniversalPath; 2]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("no path to this program: {e}"))?;
    let mut command = Command::new(exe);
    command.args(cli::new_window_args(pair));
    spawn(command)
}

pub fn options_ui(ui: &mut egui::Ui, settings: &mut OpenFileSettings) {
    ui.menu_button("Open Files With", |ui| {
        let opener = &mut settings.opener;
        ui.horizontal(|ui| {
            ui.radio_value(opener, FileOpener::ZDiff, "ZDiff")
                .on_hover_text("The file alone on its side, the other side empty");
            ui.checkbox(&mut settings.new_window, "New Window")
                .on_hover_text(
                    "Open Diffs in a New Window: diffs (whichever app opens files) and files that \
                     open in ZDiff open in a new ZDiff window, which never saves its state; this \
                     window stays on the folders",
                );
        });
        ui.radio_value(opener, FileOpener::DefaultApp, "Default App")
            .on_hover_text("The app the system opens this kind of file with");
        ui.radio_value(opener, FileOpener::Command, "Custom Command");
        ui.add_enabled_ui(*opener == FileOpener::Command, |ui| {
            ui.add(egui::TextEdit::singleline(&mut settings.program).hint_text("Program"));
            ui.add(egui::TextEdit::singleline(&mut settings.arguments).hint_text("Arguments"))
                .on_hover_text(format!("{PATH_PLACEHOLDER} is the file's path"));
        });
    });
    let double_click = &mut settings.double_click_opens_file;
    ui.checkbox(double_click, "Double-click Opens One-Sided Files")
        .on_hover_text(
            "Double-clicking the name of a file on one side only (− or +) opens that file. A \
             file on both sides always opens the diff",
        );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use zdiff_folder::vcs_source::{DepotContent, DepotRevisions, GitContent};

    #[test]
    fn only_zdiff_opens_a_git_or_depot_revision() {
        let git = ContentSource::Git(GitContent {
            model_root: PathBuf::from("root"),
            repo_root: PathBuf::from("repo"),
            dir: "src".into(),
            commit: Some("abc".into()),
        });
        let depot = ContentSource::Depot(DepotContent {
            model_root: PathBuf::from("root"),
            depot_folder: "//depot/main".into(),
            revisions: DepotRevisions::Files(Default::default()),
        });
        for opener in [
            FileOpener::ZDiff,
            FileOpener::DefaultApp,
            FileOpener::Command,
        ] {
            let settings = OpenFileSettings {
                opener,
                ..OpenFileSettings::default()
            };
            assert_eq!(settings.blocked(&ContentSource::Disk), None, "{opener:?}");
            for revision in [&git, &depot] {
                let blocked = settings.blocked(revision).is_some();
                assert_eq!(blocked, opener != FileOpener::ZDiff, "{opener:?}");
            }
        }
    }

    #[test]
    fn custom_arguments_put_the_path_in_the_template_whole_or_as_one_split_argument() {
        let path = r"C:\my ws\{path} a.txt";
        assert_eq!(
            command_arguments(r#"-n "{path}""#, path, true).unwrap(),
            [r#"-n "C:\my ws\{path} a.txt""#]
        );
        assert_eq!(
            command_arguments(r#"--goto "{path}":1 -w"#, "/my ws/a b.txt", false).unwrap(),
            ["--goto", "/my ws/a b.txt:1", "-w"]
        );
    }

    #[test]
    fn custom_arguments_without_the_path_or_with_an_open_quote_are_an_error() {
        for raw in [true, false] {
            let error = command_arguments("-n", "a.txt", raw).unwrap_err();
            assert!(error.contains("{path}"), "{error}");
        }
        assert!(command_arguments(r#""{path}"#, "a.txt", false).is_err());
    }

    #[test]
    fn a_custom_command_without_a_program_is_an_error() {
        let settings = OpenFileSettings {
            opener: FileOpener::Command,
            program: " ".to_owned(),
            ..OpenFileSettings::default()
        };
        let error = custom_command(&settings, Path::new("a.txt")).unwrap_err();
        assert!(error.contains("no program"), "{error}");
    }
}
