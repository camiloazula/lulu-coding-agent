//! The shell that is chosen, its flavor, and that it runs a line.

use super::*;

#[test]
fn bash_is_the_shell_when_it_exists() {
    // The login shell is the user's, not the tool's: the model writes bash.
    assert_eq!(choose_shell(true, Some("/bin/zsh".into())), "/bin/bash");
    assert_eq!(choose_shell(true, None), "/bin/bash");
}

#[test]
fn without_bash_the_login_shell_then_sh() {
    assert_eq!(choose_shell(false, Some("/bin/zsh".into())), "/bin/zsh");
    assert_eq!(choose_shell(false, None), "/bin/sh");
    assert_eq!(choose_shell(false, Some("  ".into())), "/bin/sh");
    assert_eq!(choose_shell(false, Some(String::new())), "/bin/sh");
}

#[test]
fn the_flavor_is_read_from_the_file_name() {
    assert_eq!(ShellFlavor::of("/bin/bash"), ShellFlavor::Bash);
    assert_eq!(ShellFlavor::of("bash"), ShellFlavor::Bash);
    assert_eq!(ShellFlavor::of("/usr/bin/zsh"), ShellFlavor::Zsh);
    assert_eq!(ShellFlavor::of("/bin/sh"), ShellFlavor::Other);
    assert_eq!(ShellFlavor::of("/usr/local/bin/fish"), ShellFlavor::Other);
    assert_eq!(
        ShellFlavor::of(r"C:\Program Files\Git\bin\bash.exe"),
        ShellFlavor::Bash
    );
    assert_eq!(ShellFlavor::of("C:/Git/bin/BASH.EXE"), ShellFlavor::Bash);
}

/// The shell this machine has runs a line: on Windows, the Git Bash found.
#[test]
fn the_shell_found_runs_a_line() {
    let program = shell_program().expect("a shell");
    let output = std::process::Command::new(&program)
        .args(["-c", "echo ok"])
        .output()
        .expect("the shell starts");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "ok\n", "{program}");
}
