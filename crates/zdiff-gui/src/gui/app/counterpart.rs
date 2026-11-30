use std::path::Path;
use zdiff::universal_path::{DepotRev, UniversalPath};

use crate::{
    file::FileProcessor,
    p4::{P4Command, P4Runner, existing_depot_files, is_delete_action, list_shelf},
};

// Each group pairs with the other one; the first of its extensions that exists wins.
const PAIRED_EXTENSIONS: &[(&[&str], &[&str])] = &[
    (
        &["cpp", "cc", "cxx", "c++", "c", "mm", "m", "cu"],
        &["h", "hpp", "hh", "hxx", "h++", "inl", "ipp", "cuh"],
    ),
    (&["hlsl"], &["hlsli"]),
    (&["ml"], &["mli"]),
    (&["fs"], &["fsi"]),
    (&["py"], &["pyi"]),
];

const SWAPPED_FOLDERS: &[(&str, &str)] = &[
    ("Public", "Private"),
    ("Classes", "Private"),
    ("include", "src"),
    ("Inc", "Src"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CounterpartRefusal {
    NoFile,
    NotPaired(UniversalPath),
    Missing(UniversalPath),
    P4(String),
}

impl std::fmt::Display for CounterpartRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CounterpartRefusal::NoFile => f.write_str("no file is open"),
            CounterpartRefusal::NotPaired(path) => {
                write!(f, "{path} is not a header or source file")
            }
            CounterpartRefusal::Missing(path) => {
                write!(f, "no header or source counterpart of {path} was found")
            }
            CounterpartRefusal::P4(e) => f.write_str(e),
        }
    }
}

struct Counterparts<'a> {
    folders: Vec<String>,
    stem: &'a str,
    extensions: &'static [&'static str],
}

impl Counterparts<'_> {
    fn of(path: &str) -> Option<Counterparts<'_>> {
        let (folder, name) = path.split_at(path.rfind(['/', '\\']).map_or(0, |i| i + 1));
        let (stem, extension) = name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty())?;
        let extension = extension.to_ascii_lowercase();
        let extensions = PAIRED_EXTENSIONS.iter().find_map(|&(one, other)| {
            if one.contains(&extension.as_str()) {
                Some(other)
            } else if other.contains(&extension.as_str()) {
                Some(one)
            } else {
                None
            }
        })?;
        Some(Counterparts {
            folders: folder_variants(folder),
            stem,
            extensions,
        })
    }

    fn in_folder<'s>(&'s self, folder: &'s str) -> impl Iterator<Item = String> + 's {
        self.extensions
            .iter()
            .map(move |extension| format!("{folder}{}.{extension}", self.stem))
    }

    fn all(&self) -> impl Iterator<Item = String> + '_ {
        self.folders.iter().flat_map(|folder| self.in_folder(folder))
    }

    // The listed spelling: a case-insensitive server lists a.H for a.h.
    fn first_listed<'f>(&self, folder: &str, listed: &'f [String]) -> Option<&'f String> {
        self.in_folder(folder)
            .find_map(|candidate| listed.iter().find(|file| file.eq_ignore_ascii_case(&candidate)))
    }

    fn on_disk(&self) -> Option<String> {
        self.all().find(|file| Path::new(file).is_file())
    }
}

// The file's own folder first, then each swappable folder of its path, nearest first.
fn folder_variants(folder: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut start = 0;
    for (end, _) in folder.match_indices(['/', '\\']) {
        segments.push(start..end);
        start = end + 1;
    }
    let mut variants = vec![folder.to_owned()];
    for segment in segments.into_iter().rev() {
        let name = &folder[segment.clone()];
        for &(one, other) in SWAPPED_FOLDERS {
            let swapped = match name {
                _ if name == one => other,
                _ if name == other => one,
                _ => continue,
            };
            let (before, after) = (&folder[..segment.start], &folder[segment.end..]);
            variants.push(format!("{before}{swapped}{after}"));
        }
    }
    variants
}

fn path_text(path: &UniversalPath) -> String {
    match path {
        UniversalPath::Depot(file, _) => file.clone(),
        UniversalPath::Local(file) | UniversalPath::Git(file, _) => {
            file.to_string_lossy().into_owned()
        }
    }
}

fn with_file(path: &UniversalPath, file: String) -> UniversalPath {
    match path {
        UniversalPath::Local(_) => UniversalPath::Local(file.into()),
        UniversalPath::Git(_, rev) => UniversalPath::Git(file.into(), rev.clone()),
        UniversalPath::Depot(..) => unreachable!("depot counterparts come from p4"),
    }
}

fn paired<'a>(path: &UniversalPath, text: &'a str) -> Result<Counterparts<'a>, CounterpartRefusal> {
    Counterparts::of(text).ok_or_else(|| CounterpartRefusal::NotPaired(path.clone()))
}

fn resolve(
    path: &UniversalPath,
    p4: &impl P4Runner,
) -> Result<Option<UniversalPath>, CounterpartRefusal> {
    if path.is_empty() {
        return Ok(None);
    }
    let text = path_text(path);
    let counterparts = paired(path, &text)?;
    let found = match path {
        UniversalPath::Local(_) | UniversalPath::Git(..) => {
            counterparts.on_disk().map(|file| with_file(path, file))
        }
        UniversalPath::Depot(_, Some(DepotRev::Shelf(change))) => {
            in_shelf(&counterparts, *change, p4)?
        }
        // A #n is a revision of this file only, so the counterpart opens at head.
        UniversalPath::Depot(_, rev) => {
            in_depot(&counterparts, rev.filter(|rev| !matches!(rev, DepotRev::Rev(_))), p4)?
        }
    };
    match found {
        Some(found) => Ok(Some(found)),
        None => Err(CounterpartRefusal::Missing(path.clone())),
    }
}

// One wildcard query per folder rather than one per candidate extension.
fn in_depot(
    counterparts: &Counterparts,
    rev: Option<DepotRev>,
    p4: &impl P4Runner,
) -> Result<Option<UniversalPath>, CounterpartRefusal> {
    let rev_text = rev.map_or_else(String::new, |rev| rev.to_string());
    for folder in &counterparts.folders {
        let pattern = format!("{folder}{}.*{rev_text}", counterparts.stem);
        let listed = existing_depot_files(p4, &pattern).map_err(CounterpartRefusal::P4)?;
        if let Some(file) = counterparts.first_listed(folder, &listed) {
            return Ok(Some(UniversalPath::Depot(file.clone(), rev)));
        }
    }
    Ok(None)
}

fn in_shelf(
    counterparts: &Counterparts,
    change: u32,
    p4: &impl P4Runner,
) -> Result<Option<UniversalPath>, CounterpartRefusal> {
    let shelved: Vec<String> = list_shelf(p4, change)
        .map_err(CounterpartRefusal::P4)?
        .into_iter()
        .filter(|file| !is_delete_action(Some(&file.action)))
        .map(|file| file.depot_file)
        .collect();
    let found = counterparts
        .folders
        .iter()
        .find_map(|folder| counterparts.first_listed(folder, &shelved));
    Ok(found.map(|file| UniversalPath::Depot(file.clone(), Some(DepotRev::Shelf(change)))))
}

pub(super) fn switch_header_source(
    file_1: &mut FileProcessor,
    file_2: &mut FileProcessor,
    p4: &impl P4Runner,
) -> Result<(), CounterpartRefusal> {
    let paths = [file_1.get_full_path(), file_2.get_full_path()];
    if paths.iter().all(UniversalPath::is_empty) {
        return Err(CounterpartRefusal::NoFile);
    }
    let counterparts = [resolve(&paths[0], p4)?, resolve(&paths[1], p4)?];
    for (file, counterpart) in [file_1, file_2].into_iter().zip(counterparts) {
        if let Some(counterpart) = counterpart {
            file.restore_path(counterpart, None);
        }
    }
    Ok(())
}

pub(super) fn run_switch_header_source(file_1: &mut FileProcessor, file_2: &mut FileProcessor) {
    let p4 = P4Command::new(false).for_file(file_1.get_full_path());
    match switch_header_source(file_1, file_2, &p4) {
        Ok(()) => log::info!(
            "Switched to the header/source counterparts {} | {}",
            file_1.get_full_path(),
            file_2.get_full_path()
        ),
        Err(refusal @ CounterpartRefusal::P4(_)) => {
            log::error!("Can not switch header/source: {refusal}")
        }
        Err(refusal) => log::info!("Can not switch header/source: {refusal}"),
    }
}

#[derive(Debug, Default)]
pub struct HeaderSourceCheck {
    checked: Option<([UniversalPath; 2], Result<(), String>)>,
}

impl HeaderSourceCheck {
    pub(super) fn observe_pair(&mut self, path_1: &UniversalPath, path_2: &UniversalPath) {
        if let Some(([checked_1, checked_2], _)) = &self.checked
            && checked_1 == path_1
            && checked_2 == path_2
        {
            return;
        }
        let paths = [path_1.clone(), path_2.clone()];
        let checked = check_on_disk(&paths).map_err(|refusal| refusal.to_string());
        self.checked = Some((paths, checked));
    }

    pub(super) fn refusal(&self) -> Option<&str> {
        match &self.checked {
            Some((_, Err(refusal))) => Some(refusal),
            _ => None,
        }
    }
}

// Depot sides are asked on the switch only: p4 is too slow to ask for every pair shown.
fn check_on_disk(paths: &[UniversalPath; 2]) -> Result<(), CounterpartRefusal> {
    if paths.iter().all(UniversalPath::is_empty) {
        return Err(CounterpartRefusal::NoFile);
    }
    for path in paths.iter().filter(|path| !path.is_empty()) {
        let text = path_text(path);
        let counterparts = paired(path, &text)?;
        if !path.is_depot() && counterparts.on_disk().is_none() {
            return Err(CounterpartRefusal::Missing(path.clone()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::p4::FakeP4;
    use std::path::PathBuf;
    use zdiff::universal_path::GitRev;

    fn candidates(path: &str) -> Vec<String> {
        Counterparts::of(path).map_or_else(Vec::new, |c| c.all().collect())
    }

    fn with_extensions(stem: &str, extensions: &[&str]) -> Vec<String> {
        extensions.iter().map(|e| format!("{stem}.{e}")).collect()
    }

    const HEADERS: [&str; 8] = ["h", "hpp", "hh", "hxx", "h++", "inl", "ipp", "cuh"];
    const SOURCES: [&str; 8] = ["cpp", "cc", "cxx", "c++", "c", "mm", "m", "cu"];

    #[test]
    fn sources_and_headers_pair_group_to_group_in_preference_order() {
        for source in SOURCES {
            assert_eq!(
                candidates(&format!("ws/a.{source}")),
                with_extensions("ws/a", &HEADERS),
                "{source}"
            );
        }
        for header in HEADERS {
            assert_eq!(
                candidates(&format!(r"C:\ws\a.{header}")),
                with_extensions(r"C:\ws\a", &SOURCES),
                "{header}"
            );
        }
        assert_eq!(candidates("a.CPP"), with_extensions("a", &HEADERS));
        assert_eq!(candidates("a.b.H"), with_extensions("a.b", &SOURCES));
        for (one, other) in [("hlsl", "hlsli"), ("ml", "mli"), ("fs", "fsi"), ("py", "pyi")] {
            assert_eq!(candidates(&format!("a.{one}")), [format!("a.{other}")]);
            assert_eq!(candidates(&format!("a.{other}")), [format!("a.{one}")]);
        }
    }

    #[test]
    fn names_without_a_paired_extension_have_none() {
        for path in ["", "a", ".h", "dir/.cpp", "v1.2/readme", "x.cpp/readme", "a.txt", "a.rs"] {
            assert_eq!(candidates(path), Vec::<String>::new(), "{path:?}");
        }
    }

    #[test]
    fn swapped_folders_come_after_the_own_folder_nearest_first() {
        let folders = |path| Counterparts::of(path).unwrap().folders;
        assert_eq!(
            folders("//depot/Src/Mod/Private/Sub/a.cpp"),
            [
                "//depot/Src/Mod/Private/Sub/",
                "//depot/Src/Mod/Public/Sub/",
                "//depot/Src/Mod/Classes/Sub/",
                "//depot/Inc/Mod/Private/Sub/",
            ]
        );
        assert_eq!(folders(r"C:\p\include\a.h"), [r"C:\p\include\", r"C:\p\src\"]);
        assert_eq!(folders("Public/a.h"), ["Public/", "Private/"]);
        assert_eq!(folders("Classes/a.h"), ["Classes/", "Private/"]);
        assert_eq!(folders("src/private/a.h"), ["src/private/", "include/private/"]);
        assert_eq!(folders("a.h"), [""]);
        assert_eq!(
            candidates("Private/a.cpp")[HEADERS.len()..HEADERS.len() + 2],
            ["Public/a.h", "Public/a.hpp"]
        );
    }

    fn no_p4() -> FakeP4<impl Fn(&[&str]) -> Result<String, String>> {
        FakeP4::new(|_: &[&str]| panic!("p4 must not run"))
    }

    fn side(path: UniversalPath) -> FileProcessor {
        let mut file = FileProcessor::new();
        file.restore_path(path, None);
        file
    }

    fn files(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|name| {
                let path = dir.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, name).unwrap();
                path
            })
            .collect()
    }

    fn local(path: &Path) -> UniversalPath {
        UniversalPath::Local(path.to_path_buf())
    }

    #[test]
    fn both_local_sides_switch_and_lose_their_labels_without_running_p4() {
        let dir = tempfile::tempdir().unwrap();
        let paths = files(dir.path(), &["a.cpp", "a.h", "b.cpp", "b.h"]);
        let mut left = side(local(&paths[0]));
        left.set_label(Some("Shelf base".to_owned()));
        let mut right = side(local(&paths[2]));
        assert_eq!(switch_header_source(&mut left, &mut right, &no_p4()), Ok(()));
        assert_eq!(left.get_full_path(), local(&paths[1]));
        assert_eq!(right.get_full_path(), local(&paths[3]));
        assert_eq!(left.label(), None);

        assert_eq!(switch_header_source(&mut left, &mut right, &no_p4()), Ok(()));
        assert_eq!(left.get_full_path(), local(&paths[0]));
        assert_eq!(right.get_full_path(), local(&paths[2]));
    }

    #[test]
    fn a_side_without_a_counterpart_changes_neither_side() {
        let dir = tempfile::tempdir().unwrap();
        let paths = files(dir.path(), &["a.cpp", "a.h", "b.cpp", "b.txt"]);
        for (right_path, refusal) in [
            (&paths[2], CounterpartRefusal::Missing(local(&paths[2]))),
            (&paths[3], CounterpartRefusal::NotPaired(local(&paths[3]))),
        ] {
            let mut left = side(local(&paths[0]));
            left.set_label(Some("Shelf base".to_owned()));
            let mut right = side(local(right_path));
            assert_eq!(
                switch_header_source(&mut left, &mut right, &no_p4()),
                Err(refusal)
            );
            assert_eq!(left.get_full_path(), local(&paths[0]));
            assert_eq!(left.label(), Some("Shelf base"));
            assert_eq!(right.get_full_path(), local(right_path));
        }
    }

    #[test]
    fn an_empty_side_stays_empty() {
        let dir = tempfile::tempdir().unwrap();
        let paths = files(dir.path(), &["a.cpp", "a.h"]);
        let mut left = side(UniversalPath::default());
        let mut right = side(local(&paths[0]));
        assert_eq!(switch_header_source(&mut left, &mut right, &no_p4()), Ok(()));
        assert_eq!(left.get_full_path(), UniversalPath::default());
        assert_eq!(right.get_full_path(), local(&paths[1]));

        let mut right = side(UniversalPath::default());
        assert_eq!(
            switch_header_source(&mut left, &mut right, &no_p4()),
            Err(CounterpartRefusal::NoFile)
        );
    }

    #[test]
    fn the_first_existing_extension_wins_then_a_swapped_folder() {
        let dir = tempfile::tempdir().unwrap();
        let paths = files(
            dir.path(),
            &["a.cpp", "a.hpp", "a.h", "Private/b.cpp", "Public/b.hpp", "Classes/b.h"],
        );
        let mut left = side(local(&paths[0]));
        let mut right = side(local(&paths[3]));
        assert_eq!(switch_header_source(&mut left, &mut right, &no_p4()), Ok(()));
        assert_eq!(left.get_full_path(), local(&paths[2]));
        assert_eq!(right.get_full_path(), local(&paths[4]));
    }

    #[test]
    fn a_git_side_keeps_its_revision() {
        let dir = tempfile::tempdir().unwrap();
        let paths = files(dir.path(), &["a.cpp", "a.h"]);
        let rev = GitRev::Rev("HEAD~3".to_owned());
        let mut left = side(UniversalPath::Git(paths[0].clone(), rev.clone()));
        let mut right = side(UniversalPath::default());
        assert_eq!(switch_header_source(&mut left, &mut right, &no_p4()), Ok(()));
        assert_eq!(left.get_full_path(), UniversalPath::Git(paths[1].clone(), rev));
    }

    fn fstat_record(depot_file: &str, head_action: &str) -> String {
        format!("... depotFile {depot_file}\n... headAction {head_action}\n\n")
    }

    fn fstat_call(pattern: &str) -> Vec<String> {
        ["-ztag", "fstat", "-T", "depotFile,headAction", pattern]
            .map(str::to_owned)
            .to_vec()
    }

    #[test]
    fn a_depot_side_opens_the_counterpart_fstat_lists_at_head_or_at_the_change() {
        let p4 = FakeP4::new(|args: &[&str]| {
            Ok(match args[4] {
                "//depot/m/Private/a.*" => {
                    fstat_record("//depot/m/Private/a.cpp", "edit")
                        + &fstat_record("//depot/m/Private/a.h", "delete")
                }
                "//depot/m/Public/a.*" => fstat_record("//depot/m/Public/a.H", "add"),
                "//depot/m/b.*@123" => {
                    fstat_record("//depot/m/b.cpp", "edit")
                        + &fstat_record("//depot/m/b.hpp", "edit")
                }
                _ => String::new(),
            })
        });
        let mut left = side(UniversalPath::new("//depot/m/Private/a.cpp#5"));
        let mut right = side(UniversalPath::new("//depot/m/b.cpp@123"));
        assert_eq!(switch_header_source(&mut left, &mut right, &p4), Ok(()));
        assert_eq!(left.get_full_path(), UniversalPath::new("//depot/m/Public/a.H"));
        assert_eq!(right.get_full_path(), UniversalPath::new("//depot/m/b.hpp@123"));
        assert_eq!(
            p4.calls(),
            [
                fstat_call("//depot/m/Private/a.*"),
                fstat_call("//depot/m/Public/a.*"),
                fstat_call("//depot/m/b.*@123"),
            ]
        );
    }

    #[test]
    fn a_depot_side_with_no_listed_counterpart_changes_neither_side() {
        let p4 = FakeP4::new(|_: &[&str]| Ok(fstat_record("//depot/m/a.cpp", "edit")));
        let dir = tempfile::tempdir().unwrap();
        let paths = files(dir.path(), &["b.cpp", "b.h"]);
        let mut left = side(UniversalPath::new("//depot/m/a.cpp"));
        let mut right = side(local(&paths[0]));
        assert_eq!(
            switch_header_source(&mut left, &mut right, &p4),
            Err(CounterpartRefusal::Missing(UniversalPath::new(
                "//depot/m/a.cpp"
            )))
        );
        assert_eq!(right.get_full_path(), local(&paths[0]));
    }

    #[test]
    fn a_shelved_side_opens_the_counterpart_shelved_in_the_same_change() {
        let describe = "... change 7\n\
                        ... desc Fix.\n\
                        ... depotFile0 //depot/m/a.cpp\n\
                        ... action0 edit\n\
                        ... rev0 4\n\
                        ... depotFile1 //depot/m/a.h\n\
                        ... action1 add\n\
                        ... rev1 1\n\
                        ... depotFile2 //depot/m/b.h\n\
                        ... action2 delete\n\
                        ... rev2 2\n\n";
        let p4 = FakeP4::new(|_: &[&str]| Ok(describe.to_owned()));
        let mut left = side(UniversalPath::new("//depot/m/a.cpp@=7"));
        let mut right = side(UniversalPath::default());
        assert_eq!(switch_header_source(&mut left, &mut right, &p4), Ok(()));
        assert_eq!(left.get_full_path(), UniversalPath::new("//depot/m/a.h@=7"));
        assert_eq!(
            p4.calls(),
            [["-ztag", "describe", "-S", "-s", "7"].map(str::to_owned).to_vec()]
        );

        let mut left = side(UniversalPath::new("//depot/m/b.cpp@=7"));
        assert_eq!(
            switch_header_source(&mut left, &mut right, &p4),
            Err(CounterpartRefusal::Missing(UniversalPath::new(
                "//depot/m/b.cpp@=7"
            )))
        );
    }

    #[test]
    fn a_failing_p4_changes_neither_side() {
        let p4 = FakeP4::new(|_: &[&str]| Err("connect failed".to_string()));
        for path in ["//depot/m/a.cpp", "//depot/m/a.cpp@=7"] {
            let mut left = side(UniversalPath::new("//depot/m/b.cpp"));
            left.set_label(Some("Shelf base".to_owned()));
            let mut right = side(UniversalPath::new(path));
            let refusal = switch_header_source(&mut left, &mut right, &p4).unwrap_err();
            assert!(
                matches!(&refusal, CounterpartRefusal::P4(e) if e.contains("connect failed")),
                "{refusal:?}"
            );
            assert_eq!(left.get_full_path(), UniversalPath::new("//depot/m/b.cpp"));
            assert_eq!(left.label(), Some("Shelf base"));
            assert_eq!(right.get_full_path(), UniversalPath::new(path));
        }
    }

    #[test]
    fn the_toolbar_check_reads_local_sides_once_per_pair_and_leaves_depot_sides_to_the_switch() {
        let dir = tempfile::tempdir().unwrap();
        let paths = files(dir.path(), &["a.cpp", "a.h", "b.cpp", "c.txt"]);
        let depot = UniversalPath::new("//depot/m/d.cpp");
        let mut check = HeaderSourceCheck::default();
        check.observe_pair(&local(&paths[0]), &depot);
        assert_eq!(check.refusal(), None);

        check.observe_pair(&local(&paths[0]), &UniversalPath::new("//depot/m/d.txt"));
        assert!(check.refusal().is_some_and(|r| r.contains("d.txt")));
        check.observe_pair(&UniversalPath::default(), &UniversalPath::default());
        assert_eq!(check.refusal(), Some("no file is open"));
        check.observe_pair(&local(&paths[3]), &UniversalPath::default());
        assert!(check.refusal().is_some_and(|r| r.contains("c.txt")));

        check.observe_pair(&local(&paths[0]), &local(&paths[2]));
        let missing = check.refusal().map(str::to_owned);
        assert!(missing.as_ref().is_some_and(|r| r.contains("b.cpp")));
        files(dir.path(), &["b.h"]);
        check.observe_pair(&local(&paths[0]), &local(&paths[2]));
        assert_eq!(check.refusal().map(str::to_owned), missing);
        check.observe_pair(&local(&paths[2]), &local(&paths[0]));
        assert_eq!(check.refusal(), None);
    }
}
