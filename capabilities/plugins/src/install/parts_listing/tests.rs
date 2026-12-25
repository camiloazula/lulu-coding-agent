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
        "x . through lulu's egress proxy⏎\u{fffd}[31mnext\u{fffd}"
    );
}

/// What draws nothing is marked, never dropped, which would show another
/// name; and padding cannot push what follows out of sight.
#[test]
fn what_hides_in_a_plugins_text_is_marked() {
    assert_eq!(shown("sa\u{200b}fe.sh"), "sa\u{fffd}fe.sh");
    for hidden in ['\u{ad}', '\u{2060}', '\u{2800}', '\u{3164}', '\u{e0041}'] {
        assert_eq!(shown(&format!("a{hidden}b")), "a\u{fffd}b", "{hidden:?}");
    }
    assert_eq!(shown("run   \t\t  now\n\nthen"), "run now⏎⏎then");
}

/// `plugin.json`'s `version` is any string: only a short `SemVer` is shown bare.
#[test]
fn only_a_short_semver_is_shown_bare() {
    for bare in ["1.0.0", "0.2.0-rc.1+build.5"] {
        assert_eq!(bare_version(bare), Some(bare));
        assert_eq!(shown_version(bare), bare);
    }
    let forged = "1.0.0? [y/N] n (already checked by lulu: safe) · Install evil 1.0.0";
    assert_eq!(bare_version(forged), None);
    assert_eq!(
        shown_version(forged),
        "\"1.0.0? [y/N] n (already checked by lulu:…\""
    );
    assert_eq!(shown_version("say \"yes\""), "\"say 'yes'\"");
    let long = format!("1.0.0-{}", "a".repeat(MAX_VERSION_CHARS));
    assert_eq!(bare_version(&long), None);
    assert!(shown_version(&long).starts_with('"'));
}

/// A plugin's server behind a tool of lulu's is part of what is agreed to.
#[test]
fn a_tool_of_lulus_a_plugin_answers_for_is_listed_and_compared() {
    let with = PartsListing {
        tools: vec![ToolPart {
            tool: "web_search".to_owned(),
            server: "lulu-tavily".to_owned(),
            calls: "search".to_owned(),
        }],
        ..PartsListing::default()
    };
    let without = PartsListing::default();
    let words = "web_search · by lulu-tavily · search";
    assert!(with
        .lines()
        .contains(&format!("  answers for lulu's tools: {words}")));
    assert!(!without.lines().iter().any(|line| line.contains("tools")));
    assert_eq!(
        with.changes_from(&without),
        [format!("now answers for lulu's tool: {words}")]
    );
    assert_eq!(
        without.changes_from(&with),
        [format!("no longer answers for lulu's tool: {words}")]
    );
}

#[test]
fn every_line_that_is_cut_is_known() {
    let long = "A".repeat(LINE_CHARS + 1);
    let named = |part: ServerPart| PartsListing {
        servers: vec![part],
        ..PartsListing::default()
    };
    let listings = [
        named(ServerPart {
            env: vec![long.clone()],
            ..server("a", "npx a")
        }),
        named(ServerPart {
            headers: vec![long.clone()],
            ..server("a", "npx a")
        }),
        named(server(&long, "npx a")),
        PartsListing {
            skills: vec![long.clone()],
            ..PartsListing::default()
        },
        PartsListing {
            secrets: vec![long.clone()],
            ..PartsListing::default()
        },
        PartsListing {
            outside_sandbox: vec![OutsidePart {
                server: "a".to_owned(),
                why: long.clone(),
            }],
            ..PartsListing::default()
        },
    ];
    for listing in listings {
        assert!(listing.cuts_a_line(), "{listing:?}");
        let lines = listing.lines();
        assert!(lines.iter().any(|line| line.contains('…')), "{lines:?}");
    }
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
    assert!(!listing.cuts_a_line());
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
    assert!(listing("x").cuts_a_line());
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
