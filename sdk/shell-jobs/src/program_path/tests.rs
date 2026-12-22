//! The lookup of a program by name, on folders and files that are only said
//! to be there.

use super::*;

/// What `name` is found as when `files` are the files there, under two
/// folders of `PATH`, `first` and `second`, with `pathext`.
fn found(name: &str, files: &[(&str, &str)], pathext: Option<&str>) -> Option<PathBuf> {
    let folder = |name: &str| std::env::temp_dir().join(name);
    let there: Vec<PathBuf> = files
        .iter()
        .map(|(at, file)| folder(at).join(file))
        .collect();
    let path = std::env::join_paths([folder("first"), folder("second")]).unwrap();
    program_on_path(name, Some(&path), pathext.map(OsStr::new), |file| {
        there.iter().any(|one| one == file)
    })
}

fn at(folder: &str, file: &str) -> PathBuf {
    std::env::temp_dir().join(folder).join(file)
}

#[test]
fn a_bare_name_is_found_with_an_ending_in_the_order_pathext_gives() {
    // npm leaves a shell script with no ending beside the batch file.
    let npm = [
        ("second", "npx"),
        ("second", "npx.cmd"),
        ("second", "npx.ps1"),
    ];
    assert_eq!(found("npx", &npm, None), Some(at("second", "npx.cmd")));
    let both = [("first", "node.cmd"), ("first", "node.exe")];
    assert_eq!(found("node", &both, None), Some(at("first", "node.exe")));
    assert_eq!(
        found("node", &both, Some(".CMD;.EXE")),
        Some(at("first", "node.cmd"))
    );
    // The first folder that holds one wins over the ending.
    let apart = [("first", "node.cmd"), ("second", "node.exe")];
    assert_eq!(found("node", &apart, None), Some(at("first", "node.cmd")));
}

#[test]
fn a_name_with_an_ending_is_looked_for_as_written() {
    let files = [("first", "node.exe.cmd"), ("second", "node.exe")];
    assert_eq!(
        found("node.exe", &files, None),
        Some(at("second", "node.exe"))
    );
    // A dot that ends no program is part of the name.
    let dotted = [("first", "python3.12.exe")];
    assert_eq!(
        found("python3.12", &dotted, None),
        Some(at("first", "python3.12.exe"))
    );
}

#[test]
fn what_is_not_started_by_name_is_not_found() {
    // A script `PATHEXT` lists and Windows cannot start alone.
    let script = [("first", "tool.js")];
    assert_eq!(found("tool", &script, Some(".JS;.EXE")), None);
    // A path is its own answer.
    let inside = [("first", "bin/tool.exe")];
    assert_eq!(found("bin/tool", &inside, None), None);
    assert_eq!(found("absent", &[], None), None);
    // A folder of `PATH` that is not absolute is wherever the caller stands.
    let relative = std::env::join_paths(["here"]).unwrap();
    assert_eq!(
        program_on_path("tool", Some(&relative), None, |_| true),
        None
    );
    assert_eq!(program_on_path("tool", None, None, |_| true), None);
}

#[test]
fn a_programs_file_takes_the_systems_ending_when_only_that_is_there() {
    let folder = tempfile::tempdir().unwrap();
    let ended = format!("hook{}", std::env::consts::EXE_SUFFIX);
    std::fs::write(folder.path().join(&ended), "").unwrap();

    assert_eq!(program_file(folder.path(), "hook"), ended);
    assert_eq!(program_file(folder.path(), "absent"), "absent");
}

/// `cmd.exe` looks for a program in the folder it starts in first: a planted
/// one must not be found there.
#[cfg(windows)]
#[test]
fn cmd_does_not_start_a_program_planted_in_its_folder() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("planted.bat"), "@echo off\r\n").unwrap();
    let mut command = std::process::Command::new("cmd");
    command.args(["/c", "planted"]).current_dir(folder.path());
    assert!(command.status().unwrap().success(), "found in the folder");

    no_current_folder_search(&mut command);

    assert!(!command.status().unwrap().success());
}
