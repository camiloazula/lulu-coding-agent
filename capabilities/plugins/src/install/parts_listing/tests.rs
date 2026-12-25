//! What differs between two listings, and between two folders' files.

use tempfile::TempDir;

use super::*;

fn server(name: &str, starts: &str) -> ServerPart {
    ServerPart {
        name: name.to_owned(),
        starts: starts.to_owned(),
        guarded: false,
        env: Vec::new(),
        headers: Vec::new(),
    }
}

#[test]
fn a_plugins_words_hold_no_control_and_no_mark_of_lulus() {
    assert_eq!(
        plugin_words("x · through lulu's egress proxy\n\u{1b}[31mnext\u{202e}"),
        "x . through lulu's egress proxy [31mnext"
    );
}

#[test]
fn a_listing_says_each_part_and_none_where_there_is_none() {
    let listing = PartsListing {
        servers: vec![
            server("a", "npx a"),
            ServerPart {
                guarded: true,
                env: vec!["A".to_owned(), "B".to_owned()],
                headers: vec!["X-Key".to_owned()],
                ..server("b", "npx b")
            },
        ],
        skills: vec!["one".to_owned(), "two".to_owned()],
        ..PartsListing::default()
    };
    assert_eq!(
        listing.lines(),
        [
            "  hooks: none",
            "  servers: a · npx a",
            "  servers: b · npx b · through lulu's egress proxy · env: A, B · headers: X-Key",
            "  outside the OS sandbox: none",
            "  skills: one, two",
            "  asks for a key: none",
        ]
    );
    assert!(!listing.cuts_a_command());
}

/// A command past what a line shows is cut, is still compared whole, and the
/// plan is told to say so.
#[test]
fn a_command_too_long_to_show_is_known() {
    let long = format!("sh -c {}", " ".repeat(LINE_CHARS));
    let listing = |end: &str| PartsListing {
        servers: vec![server("a", &format!("{long}{end}"))],
        ..PartsListing::default()
    };
    assert!(listing("x").cuts_a_command());
    assert_eq!(listing("x").changes_from(&listing("y")).len(), 2);
}

#[test]
fn files_that_differ_are_counted_and_the_first_twenty_named() {
    let dir = TempDir::new().unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    write("keep", "same");
    write("edit", "before");
    write("gone", "x");
    let before = FileDigests::of(dir.path()).unwrap();
    assert_eq!(
        before.changes_from(&before).words(),
        "0 changed, 0 added, 0 removed"
    );
    write("edit", "after");
    std::fs::remove_file(dir.path().join("gone")).unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    for at in 0..21 {
        write(&format!("sub/new{at:02}"), "x");
    }
    let words = FileDigests::of(dir.path())
        .unwrap()
        .changes_from(&before)
        .words();
    assert!(
        words.starts_with("1 changed, 21 added, 1 removed: edit, gone, sub/new00, "),
        "{words}"
    );
    assert!(words.ends_with("sub/new17, and 3 more"), "{words}");
}
