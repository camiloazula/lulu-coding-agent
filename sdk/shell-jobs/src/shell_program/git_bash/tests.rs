//! The order Git Bash is looked for in, and the two `bash.exe` never taken.
//! Windows spellings with `/`, which every platform splits.

use super::*;

const SYSTEM_BASH: &str = "C:/Windows/System32/bash.exe";
const STORE_BASH: &str = "C:/Users/me/AppData/Local/Microsoft/WindowsApps/bash.exe";

fn machine(path: &[&str]) -> Machine {
    Machine {
        chosen: None,
        path: path.iter().map(PathBuf::from).collect(),
        program_folders: vec![
            PathBuf::from("C:/Program Files"),
            PathBuf::from("C:/Users/me/AppData/Local/Programs"),
        ],
        system_root: PathBuf::from(r"C:\Windows"),
    }
}

fn found(machine: &Machine, files: &[&str]) -> Option<PathBuf> {
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    find(machine, |path| files.iter().any(|file| file == path))
}

#[test]
fn the_users_choice_is_first() {
    let mut machine = machine(&["D:/Git/cmd"]);
    machine.chosen = Some(PathBuf::from("E:/msys64/usr/bin/bash.exe"));
    let files = [
        "E:/msys64/usr/bin/bash.exe",
        "D:/Git/cmd/git.exe",
        "D:/Git/bin/bash.exe",
    ];
    assert_eq!(
        found(&machine, &files),
        Some(PathBuf::from("E:/msys64/usr/bin/bash.exe"))
    );
}

#[test]
fn a_choice_that_is_no_bash_is_passed_over() {
    let mut machine = machine(&[]);
    let installed = "C:/Program Files/Git/bin/bash.exe";
    for chosen in [
        "E:/gone/bash.exe",
        "E:/tools/zsh.exe",
        "tools/bash.exe",
        SYSTEM_BASH,
        STORE_BASH,
    ] {
        machine.chosen = Some(PathBuf::from(chosen));
        let files = [
            installed,
            "E:/tools/zsh.exe",
            "tools/bash.exe",
            SYSTEM_BASH,
            STORE_BASH,
        ];
        assert_eq!(
            found(&machine, &files),
            Some(PathBuf::from(installed)),
            "{chosen}"
        );
    }
}

#[test]
fn the_bash_beside_git_on_path_is_next() {
    for folder in ["D:/Git/cmd", "D:/Git/bin", "D:/Git/mingw64/bin"] {
        let machine = machine(&[folder]);
        let git = format!("{folder}/git.exe");
        let files = [
            git.as_str(),
            "D:/Git/bin/bash.exe",
            "C:/Program Files/Git/bin/bash.exe",
        ];
        assert_eq!(
            found(&machine, &files),
            Some(PathBuf::from("D:/Git/bin/bash.exe")),
            "{folder}"
        );
    }
}

#[test]
fn then_the_program_folders_then_path() {
    let machine = machine(&["D:/tools", "D:/msys/usr/bin"]);
    let both = [
        "D:/msys/usr/bin/bash.exe",
        "C:/Users/me/AppData/Local/Programs/Git/bin/bash.exe",
    ];
    assert_eq!(found(&machine, &both), Some(PathBuf::from(both[1])));
    assert_eq!(found(&machine, &both[..1]), Some(PathBuf::from(both[0])));
}

#[test]
fn the_wsl_launcher_and_the_store_stub_are_never_taken() {
    let machine = machine(&[
        "c:/WINDOWS/system32",
        "C:/Users/me/AppData/Local/Microsoft/WindowsApps",
        ".",
    ]);
    let files = ["c:/WINDOWS/system32/bash.exe", STORE_BASH, "./bash.exe"];
    assert_eq!(found(&machine, &files), None);
}

#[test]
fn a_machine_without_git_has_none() {
    assert_eq!(found(&machine(&["D:/tools"]), &[]), None);
}
