//! The file pane's tests: its tabs, a link to a line, a line's text, and what it won't show.

use super::*;

/// A file open in the pane that could not be shown: no editor needed.
fn unshown(path: &str) -> Viewer {
    Viewer {
        path: path.to_string(),
        line: None,
        shown: FileContent::Problem {
            why: "it is a test".to_string(),
            there: false,
        },
    }
}

/// A file opened again keeps its tab; closing the one shown shows the
/// one before it, else the first; the arrows stop at the ends.
#[test]
fn open_files_keep_their_tabs_and_a_close_shows_a_neighbour() {
    let mut files = OpenFiles::default();
    assert_eq!(files.open(unshown("a.rs")), 0);
    assert_eq!(files.open(unshown("b.rs")), 1);
    assert_eq!(files.open(unshown("a.rs")), 0, "its own tab again");
    files.show(1);
    assert_eq!(files.beside(true), None, "the last");
    assert_eq!(files.beside(false), Some(0));
    assert!(files.close(1));
    assert_eq!(files.front(), Some(0));
    assert!(files.close(0));
    assert_eq!((files.front(), files.len()), (None, 0));
    assert!(!files.close(0), "nothing there");
}

#[test]
fn a_link_names_a_line_after_a_colon_of_digits() {
    assert_eq!(split_line("src/lib.rs:42"), ("src/lib.rs", Some(42)));
    assert_eq!(split_line("src/lib.rs"), ("src/lib.rs", None));
    assert_eq!(split_line("src/lib.rs:"), ("src/lib.rs:", None));
    assert_eq!(split_line("src/lib.rs:0"), ("src/lib.rs:0", None));
    assert_eq!(split_line("src/lib.rs:+4"), ("src/lib.rs:+4", None));
    assert_eq!(split_line("c:x.rs"), ("c:x.rs", None));
}

#[test]
fn a_line_is_its_text_without_its_break() {
    let text = "one\r\ntwo\nthree";
    assert_eq!(line_range(text, 0), Some(0..3));
    assert_eq!(line_range(text, 1), Some(5..8));
    assert_eq!(line_range(text, 2), Some(9..14));
    assert_eq!(line_range(text, 3), None);
}

#[test]
fn what_the_pane_does_not_show_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let own = dunce::canonicalize(dir.path()).unwrap();
    std::fs::write(own.join("lib.rs"), "fn main() {}\n").unwrap();
    std::fs::write(own.join("logo.png"), b"\x89PNG\r\n\x1a\n\0\0\0").unwrap();
    std::fs::write(own.join("latin1.txt"), b"caf\xe9").unwrap();
    let big = vec![b'a'; usize::try_from(MOST_BYTES).unwrap() + 1];
    std::fs::write(own.join("big.txt"), big).unwrap();
    std::fs::write(own.join("long.txt"), "\n".repeat(MOST_LINES + 1)).unwrap();
    std::fs::create_dir(own.join("src")).unwrap();

    assert_eq!(
        read(&own, "lib.rs"),
        Read::Text {
            text: "fn main() {}\n".to_string(),
            lines: 1
        }
    );
    let why = |path: &str| match read(&own, path) {
        Read::Problem { why, there } => (why, there),
        Read::Text { .. } => panic!("{path} was shown"),
    };
    assert_eq!(why("gone.rs"), ("it is not there".to_string(), false));
    assert_eq!(why("logo.png"), ("it is binary".to_string(), true));
    assert_eq!(why("latin1.txt"), ("it is binary".to_string(), true));
    assert_eq!(
        why("big.txt"),
        ("it is 1.0 MB, over 1 MB".to_string(), true)
    );
    assert_eq!(
        why("long.txt"),
        (
            format!("it has {} lines, over {MOST_LINES}", MOST_LINES + 1),
            true
        )
    );
    assert_eq!(
        why("src"),
        ("it is not a file of the project".to_string(), false)
    );
    assert_eq!(why("../outside.rs"), ("it is not there".to_string(), false));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let locked = own.join("locked.rs");
        std::fs::write(&locked, "x").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads it anyway; everyone else is refused.
        if std::fs::read(&locked).is_err() {
            assert_eq!(why("locked.rs"), ("permission denied".to_string(), true));
        }
    }
}
