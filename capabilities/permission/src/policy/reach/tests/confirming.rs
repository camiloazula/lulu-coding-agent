//! What the disk check confirms: the modes it runs in, what is inside, how a
//! pattern matches, and the limits past which a line asks.

use super::*;

/// Auto and Bypass do not read the effect, so the disk check is not theirs.
#[test]
fn auto_and_bypass_still_run_a_read_through_a_link() {
    let workspace = plain_workspace();
    link_out(workspace.path(), "link");
    for line in ["cat link/hosts", "grep -R x .", "cat *"] {
        for mode in [Mode::Auto, Mode::Bypass] {
            assert_eq!(
                stance_in(mode, workspace.path(), line, None),
                Stance::Run,
                "{mode:?} {line}"
            );
        }
    }
}

/// A temporary folder counts as inside, as the guard counts it, through a link
/// too; a lulu folder that is a link out does not make its target inside.
#[test]
fn a_link_to_a_temporary_folder_runs_and_a_lulu_link_out_asks() {
    let workspace = plain_workspace();
    let root = workspace.path();
    let other = tempfile::tempdir().expect("another temporary folder");
    fs::write(other.path().join("note"), "x\n").expect("a file");
    symlink(other.path(), root.join("tmp-link")).expect("a link");
    runs(
        root,
        &["cat tmp-link/note", "cat tmp-link/*", "ls tmp-link"],
    );
    symlink("/etc", root.join(".lulu")).expect("a link");
    asks(root, &["cat .lulu/hosts", "ls .lulu"]);
}

/// A folder the disk will not list cannot be confirmed.
#[test]
fn a_folder_that_cannot_be_listed_asks() {
    use std::os::unix::fs::PermissionsExt;
    let workspace = plain_workspace();
    let root = workspace.path();
    let closed = root.join("closed");
    fs::create_dir(&closed).expect("a folder");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("closed");
    // A process that may list it anyway (root) has nothing to show.
    if fs::read_dir(&closed).is_err() {
        asks(root, &["cat closed/*", "cat closed/x", "cat */x"]);
    }
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).expect("opened");
}

/// More entries than there is room to look at is a line that cannot be
/// confirmed.
#[test]
fn a_pattern_over_too_many_entries_asks() {
    let workspace = plain_workspace();
    let inside = Inside::new(
        &Paths::new(
            workspace.path(),
            "/home/nobody",
            [workspace.path().to_path_buf()],
        ),
        Path::new("/nowhere/.lulu"),
    );
    let segments = segments_of("*.rs").expect("a pattern");
    let folder = resolve(workspace.path()).expect("the workspace");
    let mut looked_at = 0;
    assert!(expands_inside(
        &folder,
        &segments,
        &mut PatternWalk {
            inside: &inside,
            looked_at: &mut looked_at,
            depth: 0,
        }
    ));
    assert!(looked_at > 0, "the entries are counted");
    let mut nearly_full = MAX_ENTRIES - 1;
    assert!(!expands_inside(
        &folder,
        &segments,
        &mut PatternWalk {
            inside: &inside,
            looked_at: &mut nearly_full,
            depth: 0,
        }
    ));
}

/// What counts as inside: the workspace folders and the Lulu home as the disk
/// names them, and the temporary folders; the home folder and a folder named
/// like the workspace are not.
#[test]
fn inside_is_the_workspace_the_lulu_home_and_the_temporary_folders() {
    let workspace = plain_workspace();
    let root = resolve(workspace.path()).expect("the workspace");
    let paths = Paths::new(
        workspace.path(),
        "/lulu-home-folder",
        [workspace.path().to_path_buf()],
    );
    let inside = Inside::new(&paths, Path::new("/lulu-settings/.lulu"));
    assert!(inside.holds(&root.join("src/main.rs")));
    assert!(inside.holds(&root));
    assert!(inside.holds(Path::new("/lulu-settings/.lulu/config.yaml")));
    assert!(!inside.holds(Path::new("/lulu-settings/other")));
    assert!(!inside.holds(Path::new("/lulu-home-folder/.ssh/id_rsa")));
    assert!(!inside.holds(Path::new("/etc/hosts")));
    let folder = Inside(vec![PathBuf::from("/lulu-workspace")]);
    assert!(folder.holds(Path::new("/lulu-workspace/x")));
    assert!(
        !folder.holds(Path::new("/lulu-workspace-sibling/x")),
        "a prefix of a name is not a folder"
    );
    if !cfg!(windows) {
        // As the disk names them: `/tmp` is `/private/tmp` on a Mac.
        for folder in ["/tmp", "/var/tmp", "/var/folders"] {
            let place = resolve(&Path::new(folder).join("x")).expect(folder);
            assert!(inside.holds(&place), "{folder}");
        }
    }
}

/// A line the guard has no list of paths for cannot be confirmed.
#[test]
fn a_line_with_no_list_of_paths_is_not_confirmed() {
    let workspace = plain_workspace();
    let paths = Paths::new(
        workspace.path(),
        "/home/nobody",
        [workspace.path().to_path_buf()],
    );
    for line in ["mkdir build", "cat $f", "./script.sh", "cat a > b"] {
        assert!(
            !stays_inside(line, Shell::Posix, &paths, Path::new("/nowhere/.lulu")),
            "{line}"
        );
    }
    assert!(stays_inside(
        "cat src/main.rs",
        Shell::Posix,
        &paths,
        Path::new("/nowhere/.lulu")
    ));
}

/// The parts of a pattern, and which ones this module cannot follow.
#[test]
fn a_pattern_is_cut_into_parts() {
    use Segment::{Any, Deep, Name, Wild};
    let wild = |text: &str| Wild(text.chars().collect());
    assert_eq!(segments_of("*.rs"), Some(vec![wild("*.rs")]));
    assert_eq!(segments_of("*"), Some(vec![wild("*")]));
    assert_eq!(
        segments_of("*/x.rs"),
        Some(vec![wild("*"), Name("x.rs".into())])
    );
    assert_eq!(
        segments_of("**/x.rs"),
        Some(vec![Deep, Name("x.rs".into())])
    );
    assert_eq!(segments_of("A*.RS"), Some(vec![wild("A*.RS")]));
    // A `?` is a character in one locale and a byte in another.
    assert_eq!(segments_of("A?.RS"), Some(vec![Any { dots: false }]));
    assert_eq!(segments_of("?"), Some(vec![Any { dots: false }]));
    assert_eq!(
        segments_of("a//b"),
        Some(vec![Name("a".into()), Name("b".into())])
    );
    assert_eq!(segments_of("[ab]*"), Some(vec![Any { dots: false }]));
    assert_eq!(segments_of("[.]*"), Some(vec![Any { dots: true }]));
    assert_eq!(segments_of("\\.*"), Some(vec![Any { dots: true }]));
    assert_eq!(segments_of("a\\*b"), Some(vec![Any { dots: false }]));
    for pattern in ["***/x", "a/{b,c}", "@(a|b)/x", "a/(b)", "{a/b,c}"] {
        assert_eq!(segments_of(pattern), None, "{pattern}");
    }
}

/// `*` and plain characters of any case, not caring about a leading dot, and
/// never by length: a name is read a character at a time.
#[test]
fn a_wildcard_matches_names() {
    let matches = |pattern: &str, name: &str| {
        let pattern: Vec<char> = pattern.chars().collect();
        wild_matches(&pattern, OsStr::new(name))
    };
    for (pattern, name, want) in [
        ("*", "", true),
        ("*", "a", true),
        ("*", ".hidden", true),
        ("*.rs", "a.rs", true),
        ("*.rs", "a.rs.bak", false),
        ("*.rs", "A.RS", true),
        ("a*b*c", "aXbYbZc", true),
        ("a*b*c", "aXbYbZ", false),
        ("**", "x", true),
        ("a*", "ba", false),
        ("*a", "ab", false),
        (".*", ".git", true),
        (".*", "git", false),
        ("*\u{130}*", "\u{130}", true),
        ("*", "\u{130}", true),
        ("*a*a*a*a*b", &"a".repeat(60), false),
    ] {
        assert_eq!(matches(pattern, name), want, "{pattern} against {name}");
    }
}

/// `**` is `*` in a shell with no `globstar` (bash's default, and `sh` on a
/// Mac): one level, through a link. It asks for a link folder the recursive
/// reading would skip.
#[test]
fn a_double_star_is_also_read_as_a_single_one() {
    let workspace = plain_workspace();
    let root = workspace.path();
    fs::create_dir(root.join("other")).expect("a folder");
    symlink("/etc/hosts", root.join("other").join("hosts")).expect("a link");
    symlink("../other", root.join("src").join("alias")).expect("a link");
    asks(
        root,
        &[
            "cat src/**/hosts",
            "cat **/hosts",
            "cat src/**/*",
            "cat **/*",
        ],
    );
    // `src/**` lists `alias`, a folder inside, and reads no file through it.
    runs(root, &["cat src/**"]);
    // `**` below the root reaches `other`, whose `hosts` leads out.
    asks(root, &["cat **"]);
    // Without that link folder the same lines run.
    let plain = plain_workspace();
    runs(
        plain.path(),
        &["cat src/**/x.rs", "cat **/x.rs", "cat src/**", "cat **"],
    );
}

/// A name whose lower case is longer than itself (`İ` is two characters in
/// lower case) is one character for `?`.
#[test]
fn a_character_that_changes_length_in_case_is_one_character() {
    let workspace = plain_workspace();
    symlink("/etc", workspace.path().join("\u{130}")).expect("a link");
    asks(
        workspace.path(),
        &[
            "cat ?/hosts",
            "cat */hosts",
            "cat \u{130}/hosts",
            "cat *\u{130}*/hosts",
        ],
    );
}

/// A name that is not text is one the matcher cannot read: it may match any
/// pattern, and the real name is the one looked at.
#[test]
fn a_name_that_is_not_text_may_match() {
    use std::os::unix::ffi::OsStrExt;
    let bytes = OsStr::from_bytes(b"a\xffb");
    for pattern in ["*", "*.rs", "a*", "x*y"] {
        let pattern: Vec<char> = pattern.chars().collect();
        assert!(wild_matches(&pattern, bytes), "{pattern:?}");
    }
}

/// Linux names a file by any bytes (a Mac's disk refuses these names).
#[cfg(target_os = "linux")]
#[test]
fn a_link_with_a_name_that_is_not_text_asks() {
    use std::os::unix::ffi::OsStrExt;
    let workspace = plain_workspace();
    let root = workspace.path();
    symlink("/etc/hosts", root.join(OsStr::from_bytes(b"\xff"))).expect("a link");
    asks(root, &["cat *", "cat *.rs", "cat ?", "cat src/../*"]);
}

/// A name that was listed and is gone cannot be confirmed; a name a pattern
/// spells that is not there is no read.
#[test]
fn an_entry_that_is_gone_is_not_inside() {
    let workspace = plain_workspace();
    let inside = Inside(vec![resolve(workspace.path()).expect("the workspace")]);
    let folder = resolve(workspace.path()).expect("the workspace");
    assert!(checked_entry(&folder, OsStr::new("gone"), &inside, false).is_some());
    assert!(checked_entry(&folder, OsStr::new("gone"), &inside, true).is_none());
    assert!(checked_entry(&folder, OsStr::new("a.rs"), &inside, true).is_some());
}

/// A folder a pattern expands in that is not there has no match: it is judged
/// as a missing path, by its nearest folder that is.
#[test]
fn a_pattern_in_a_folder_that_is_not_there_runs() {
    let workspace = plain_workspace();
    let root = workspace.path();
    runs(
        root,
        &[
            "cat missing/*.rs",
            "cat missing/*/x",
            "cat src/missing/**",
            "cat a.rs/*",
        ],
    );
    link_out(root, "link");
    asks(root, &["cat link/missing/*.rs", "cat link/*.rs"]);
}

/// Each entry looked at is counted once, and the room is the line's, for all
/// its patterns together.
#[test]
fn each_entry_is_counted_once_for_the_whole_line() {
    let workspace = plain_workspace();
    let root = resolve(workspace.path()).expect("the workspace");
    let inside = Inside(vec![root.clone()]);
    let segments = segments_of("*").expect("a pattern");
    let mut looked_at = 0;
    assert!(expands_inside(
        &root,
        &segments,
        &mut PatternWalk {
            inside: &inside,
            looked_at: &mut looked_at,
            depth: 0,
        }
    ));
    // The listing, and `a.rs`, `b.md`, `docs` and `src`.
    assert_eq!(looked_at, 5, "the listing and its four entries");
    assert!(expands_inside(
        &root,
        &segments,
        &mut PatternWalk {
            inside: &inside,
            looked_at: &mut looked_at,
            depth: 0,
        }
    ));
    assert_eq!(looked_at, 10, "a second pattern spends from the same room");
    // Two patterns of one line: `*` here (a listing and 4 entries) and `docs/*` (a listing and 1).
    let paths = Paths::new(&root, "/home/nobody", [root.clone()]);
    let inside = Inside::new(&paths, Path::new("/nowhere/.lulu"));
    let reads = effect_paths("cat * docs/*", Shell::Posix, &paths).expect("a list");
    assert_eq!(reads.len(), 2);
    let with_room = |room: usize| {
        let mut spent = MAX_ENTRIES - room;
        reads
            .iter()
            .all(|read| read_stays_inside(read, &inside, &mut spent))
    };
    assert!(with_room(7));
    assert!(!with_room(6));
}

/// Only `Manual` reads a line's effect, so only there is the disk looked at:
/// the effect of the same line is `Beyond` there and what the guard said in
/// the other modes.
#[test]
fn the_disk_is_only_looked_at_in_default() {
    let workspace = plain_workspace();
    link_out(workspace.path(), "link");
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
    let effect_in = |mode: Mode| match judge(
        &ctx,
        mode,
        "bash",
        false,
        &serde_json::json!({ "command": "cat link/hosts" }),
    ) {
        Some(crate::policy::Judged::Shell { effect, .. }) => effect,
        other => panic!("a shell line is judged: {other:?}"),
    };
    use milo_guards::shell::{Effect, Reach};
    assert_eq!(effect_in(Mode::Manual), Effect::ReadsOnly(Reach::Beyond));
    assert_eq!(effect_in(Mode::Auto), Effect::ReadsOnly(Reach::Workspace));
    assert_eq!(effect_in(Mode::Bypass), Effect::ReadsOnly(Reach::Workspace));
}

/// A pattern with thousands of parts must not recurse its way off the stack
/// (it once ended the whole process): it is a line that cannot be confirmed.
/// The lines are built here, with no shell, and run on a thread with a small
/// stack. A stack that overflows aborts the whole test process, so that abort is
/// the failure signal: nothing here can catch it.
#[test]
fn a_pattern_with_too_many_parts_asks_without_overflowing() {
    let workspace = plain_workspace();
    fs::create_dir(workspace.path().join("empty")).expect("a folder");
    let root = workspace.path().to_path_buf();
    let deep_stars = format!("cat empty/{}x", "**/".repeat(6000));
    let dots = format!("cat *{}/x", "/.".repeat(20_000));
    let just_under = format!("cat src/{}x.rs", "*/".repeat(MAX_PARTS - 2));
    assert_eq!(
        segments_of(&"*/".repeat(MAX_PARTS)).map(|segment| segment.len()),
        Some(MAX_PARTS)
    );
    assert_eq!(segments_of(&"*/".repeat(MAX_PARTS + 1)), None);
    let stances = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            [deep_stars, dots, just_under].map(|line| stance_in(Mode::Manual, &root, &line, None))
        })
        .expect("a thread")
        .join()
        .expect("the thread panicked");
    assert_eq!(stances, [Stance::Ask, Stance::Ask, Stance::Run]);
}

/// Every visit is a look, an empty folder and `.` and `..` too, so a pattern of
/// `**` parts over a hundred empty folders ends when the room is spent, and
/// asks. The line is 63 parts and 100 folders. It once took seconds; the
/// count of looks, not a clock, shows the walk stops at the room.
///
/// The folders are 16 levels below the workspace, so neither line leaves it
/// before the room is spent. The `.` line takes `.` before `..` at each part,
/// so it climbs a level only once it has walked every way of staying below it.
/// With the folders at the top it climbed out at its third `..` to the
/// workspace's parent: a folder outside when the tempdir is under a home, or a
/// temporary folder with whatever the machine left in it, so the count was
/// 545, 960 or 20,001 by machine (960 on the Linux runner). Eight levels
/// already keep it in.
#[test]
fn an_empty_listing_is_a_look_too() {
    let workspace = plain_workspace();
    let root = resolve(workspace.path()).expect("the workspace");
    let below = "n/".repeat(16);
    for at in 0..100 {
        fs::create_dir_all(root.join(&below).join("e").join(format!("d{at}"))).expect("a folder");
    }
    let paths = Paths::new(&root, "/home/nobody", [root.clone()]);
    let inside = Inside::new(&paths, Path::new("/nowhere/.lulu"));
    let spent = |line: &str| {
        let reads = effect_paths(line, Shell::Posix, &paths).expect("a list");
        let mut looked_at = 0;
        let confirmed = reads
            .iter()
            .all(|read| read_stays_inside(read, &inside, &mut looked_at));
        (confirmed, looked_at)
    };
    let line = format!("cat {below}e/{}x", "**/".repeat(MAX_PARTS - 2));
    assert_eq!(stance_in(Mode::Manual, &root, &line, None), Stance::Ask);
    assert_eq!(spent(&line), (false, MAX_ENTRIES + 1), "the room is spent");
    // The same over `.` parts: each `.` and `..` it names is a look.
    let dots = format!("cat {below}e/*{}x", "/.*".repeat(MAX_PARTS - 2));
    assert_eq!(stance_in(Mode::Manual, &root, &dots, None), Stance::Ask);
    assert_eq!(spent(&dots), (false, MAX_ENTRIES + 1), "the room is spent");
}

/// A walk below a `**` nests once for each folder level, and a disk's folders
/// go deeper than a stack: past 256 levels the line cannot be confirmed.
#[test]
fn a_walk_past_256_levels_asks() {
    let chain = |levels: usize| {
        let workspace = plain_workspace();
        let deep = "a/".repeat(levels);
        fs::create_dir_all(workspace.path().join("t").join(&deep)).expect("a chain of folders");
        workspace
    };
    // The sizes are fixed, never the cap's own: a chain of 300 is a small disk.
    const { assert!(MAX_DEPTH < 300 && 128 < MAX_DEPTH) };
    let short = chain(10);
    runs(short.path(), &["cat t/**/x", "cat t/**"]);
    let long = chain(300);
    asks(long.path(), &["cat t/**/x", "cat t/**"]);
    // Just under the cap, with room to spare, still runs.
    let near = chain(128);
    runs(near.path(), &["cat t/**/x"]);
}

/// The disk answer for a path: links followed, the rest put back, and a link
/// that leads nowhere is not an answer.
#[test]
fn a_path_resolves_by_its_deepest_part_that_is_there() {
    let workspace = plain_workspace();
    let root = resolve(workspace.path()).expect("the workspace");
    symlink("src", workspace.path().join("alias")).expect("a link");
    symlink("/lulu-nowhere", workspace.path().join("dead")).expect("a link");
    assert_eq!(
        resolve(&root.join("src/main.rs")),
        Some(root.join("src/main.rs"))
    );
    assert_eq!(
        resolve(&root.join("alias/main.rs")),
        Some(root.join("src/main.rs"))
    );
    assert_eq!(
        resolve(&root.join("alias/gone/x")),
        Some(root.join("src/gone/x"))
    );
    assert_eq!(resolve(&root.join("a.rs/x")), Some(root.join("a.rs/x")));
    assert_eq!(resolve(&root.join("src/../docs")), Some(root.join("docs")));
    assert_eq!(resolve(&root.join("dead")), None);
    assert_eq!(resolve(&root.join("dead/x")), None);
}
