use super::*;

const WSL2: &str = "5.15.167.4-microsoft-standard-WSL2\n";

fn mounts(wsl_conf: &str) -> Vec<PathBuf> {
    wsl_drive_mounts(wsl_conf)
}

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

#[test]
fn both_wsl_kernels_are_wsl() {
    assert!(is_wsl("4.4.0-19041-Microsoft", &[]));
    assert!(is_wsl(WSL2, &[]));
}

#[test]
fn another_kernel_is_not_wsl_without_a_marker() {
    assert!(!is_wsl("6.8.0-49-generic", &[]));
    assert!(!is_wsl("", &[]));
}

#[test]
fn a_wsl_file_makes_a_machine_wsl() {
    for marker in WSL_MARKERS {
        assert!(is_wsl("6.8.0-49-generic", &[marker]), "{marker}");
    }
}

#[test]
fn no_conf_names_only_mnt() {
    assert_eq!(mounts(""), paths(&["/mnt"]));
}

#[test]
fn wsl_conf_names_the_root_and_mnt() {
    let wsl_conf = "[boot]\nsystemd=true\n\n[Automount]\n  # where\n  Root = /windir/\n";
    assert_eq!(mounts(wsl_conf), paths(&["/mnt", "/windir"]));
    assert_eq!(
        mounts("[automount]\nroot = \"/drives\"\n"),
        paths(&["/mnt", "/drives"])
    );
    assert_eq!(
        mounts("[automount]\nenabled = false\nroot = /d\n"),
        paths(&["/mnt", "/d"])
    );
}

#[test]
fn a_root_that_is_not_the_automount_one_is_not_named() {
    for wsl_conf in [
        "[boot]\nroot = /elsewhere\n[automount]\noptions = metadata\n",
        "[automount]\n# root = /commented\n",
        "[automount]\nroot = windir\n",
        "[automount]\nroot =\n",
        "",
    ] {
        assert_eq!(mounts(wsl_conf), paths(&["/mnt"]), "{wsl_conf:?}");
    }
}

#[test]
fn an_inline_comment_is_not_part_of_the_root() {
    assert_eq!(
        mounts("[automount]\nroot = /w # the drives\n"),
        paths(&["/mnt", "/w"])
    );
    assert_eq!(
        mounts("[automount]\nroot = \"/a b\" # quoted\n"),
        paths(&["/mnt", "/a b"])
    );
    assert_eq!(mounts("[automount]\nroot = # none\n"), paths(&["/mnt"]));
}

#[test]
fn every_root_is_named_once() {
    let wsl_conf = "[automount]\nroot = /a\nroot = /b\n[automount]\nroot = /a/\nroot = /mnt\n";
    assert_eq!(mounts(wsl_conf), paths(&["/mnt", "/a", "/b"]));
}

#[test]
fn a_section_line_may_end_in_a_comment() {
    assert_eq!(
        mounts("[automount] # drives\nroot = /w\n"),
        paths(&["/mnt", "/w"])
    );
    assert_eq!(
        mounts("[ AUTOMOUNT ]# x\nroot = /w\n[boot] # y\nroot = /v\n"),
        paths(&["/mnt", "/w"])
    );
}

#[test]
fn a_byte_order_mark_does_not_hide_the_first_section() {
    assert_eq!(
        mounts("\u{feff}[automount]\nroot = /w\n"),
        paths(&["/mnt", "/w"])
    );
}

#[test]
fn a_custom_root_leaves_mnt_named() {
    assert_eq!(
        mounts("[automount]\nroot = /windir\n"),
        paths(&["/mnt", "/windir"])
    );
}

#[test]
fn a_drive_as_git_bash_spells_it_has_a_windows_spelling() {
    for (path, windows) in [
        ("/c/Users/me/x.rs", Some("C:/Users/me/x.rs")),
        ("/cygdrive/d/data", Some("D:/data")),
        ("/proc/cygdrive/c/x", Some("C:/x")),
        ("/c", Some("C:/")),
        ("/tmp/x", None),
        ("/cc/x", None),
        ("c/x", None),
        ("C:/x", None),
        ("//server/share", None),
    ] {
        assert_eq!(windows_drive_spelling(path).as_deref(), windows, "{path}");
    }
}

#[test]
fn a_line_s_path_is_placed_on_windows_only_where_its_text_says() {
    use BashPathOnWindows::{Drive, Relative, Unplaced};

    let drive = |path: &str| Drive(path.to_string());
    for (written, read) in [
        ("/c/Users/me/repo", drive("C:/Users/me/repo")),
        ("/cygdrive/d/x", drive("D:/x")),
        ("C:/Users/me", drive("C:/Users/me")),
        (r"C:\Users\me", drive(r"C:\Users\me")),
        ("/c/a/../b", drive("C:/a/../b")),
        ("sub/dir", Relative),
        ("..", Relative),
        ("/tmp/x", Unplaced),
        ("/", Unplaced),
        (r"\Users\me", Unplaced),
        ("//server/share", Unplaced),
        (r"\\server\share", Unplaced),
        (r"\\?\C:\x", Unplaced),
        ("/c/../d/x", Unplaced),
        ("D:build", Unplaced),
        ("C:", Unplaced),
        ("sub/C:/x", Unplaced),
        ("C:/x::$INDEX_ALLOCATION", Unplaced),
    ] {
        assert_eq!(bash_path_on_windows(written), read, "{written}");
    }
}
