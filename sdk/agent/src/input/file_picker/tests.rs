use super::*;

fn entry(path: &str, is_dir: bool) -> FileEntry {
    FileEntry {
        rel_path: path.to_string(),
        name: path.rsplit('/').next().unwrap().to_string(),
        is_dir,
        len: 0,
    }
}

fn tree() -> Vec<FileEntry> {
    vec![
        entry("src", true),
        entry("src/main.rs", false),
        entry("src/tui", true),
        entry("src/tui/mod.rs", false),
        entry("README.md", false),
        entry("my dir", true),
        entry("my dir/a b.md", false),
    ]
}

fn paths(entries: &[FileEntry]) -> Vec<&str> {
    entries
        .iter()
        .map(|entry| entry.rel_path.as_str())
        .collect()
}

#[test]
fn scan_root_uses_the_explicit_workspace_containing_cwd() {
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    let cwd = two.path().join("src");
    std::fs::create_dir(&cwd).unwrap();
    let roots = [one.path().to_path_buf(), two.path().to_path_buf()];

    assert_eq!(resolve_scan_root(&roots, &cwd), two.path().to_path_buf());
}

#[test]
fn scan_root_falls_back_to_primary_explicit_workspace_then_cwd() {
    let primary = tempfile::tempdir().unwrap();
    let detached = tempfile::tempdir().unwrap();
    let cwd = detached.path();

    assert_eq!(
        resolve_scan_root(&[primary.path().to_path_buf()], cwd),
        primary.path().to_path_buf()
    );
    assert_eq!(resolve_scan_root(&[], cwd), cwd);
}

#[test]
fn a_scan_lists_folders_first_and_skips_hidden_and_build_folders() {
    let dir = tempfile::tempdir().unwrap();
    for folder in ["src", "target", ".git", "my dir"] {
        std::fs::create_dir(dir.path().join(folder)).unwrap();
    }
    std::fs::write(dir.path().join("src/main.rs"), "").unwrap();
    std::fs::write(dir.path().join("target/out"), "").unwrap();
    std::fs::write(dir.path().join(".hidden"), "").unwrap();
    std::fs::write(dir.path().join("README.md"), "").unwrap();

    let found = scan_files(dir.path());
    assert_eq!(
        paths(&found),
        ["my dir", "src", "README.md", "src/main.rs"],
        "folders first, then the files; target, .git and dotfiles are left out"
    );
    assert!(found[0].is_dir && !found[3].is_dir);
}

#[test]
fn a_scan_leaves_out_a_nested_worktree_of_the_same_repository() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let admin = root.join(".git/worktrees/one");
    let copy = root.join("copies/one");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", copy.join(".git").display()),
    )
    .unwrap();
    std::fs::write(copy.join(".git"), "gitdir: ../../.git/worktrees/one\n").unwrap();
    std::fs::write(copy.join("copy.rs"), "").unwrap();
    std::fs::write(root.join("main.rs"), "").unwrap();

    let found = scan_files(root);
    assert_eq!(paths(&found), ["copies", "main.rs"]);
}

#[test]
fn an_empty_query_lists_the_top_level_folders_first() {
    let found = query_files(&tree(), "", LIMIT);
    assert_eq!(paths(&found), ["my dir", "src", "README.md"]);
}

#[test]
fn a_query_ending_in_a_slash_lists_that_folder() {
    let found = query_files(&tree(), "src/", LIMIT);
    assert_eq!(paths(&found), ["src/tui", "src/main.rs"]);
    let filtered = query_files(&tree(), "src/ma", LIMIT);
    assert_eq!(paths(&filtered), ["src/main.rs"]);
    let spaced = query_files(&tree(), "my dir/", LIMIT);
    assert_eq!(paths(&spaced), ["my dir/a b.md"]);
}

#[test]
fn a_bare_query_matches_the_whole_tree_names_first_then_the_shallower() {
    let found = query_files(&tree(), "mod", LIMIT);
    assert_eq!(paths(&found), ["src/tui/mod.rs"]);
    let found = query_files(&tree(), "tui", LIMIT);
    assert_eq!(paths(&found), ["src/tui", "src/tui/mod.rs"]);
    assert_eq!(query_files(&tree(), "s", 2).len(), 2, "the limit cuts it");
}

#[test]
fn the_fragment_the_caret_is_in_is_the_mention_and_its_query() {
    assert_eq!(
        detect_at_mention("look at @src/ma", 15),
        Some((8, "src/ma".into()))
    );
    assert_eq!(detect_at_mention("look at @", 9), Some((8, String::new())));
    assert_eq!(detect_at_mention("no mention", 10), None);
    assert_eq!(
        detect_at_mention("@src/main.rs and", 16),
        None,
        "a space ends the fragment"
    );
    assert_eq!(
        detect_at_mention("@src/main.rs and", 5),
        Some((0, "src/".into())),
        "the caret inside it narrows on what is before it"
    );
    assert_eq!(detect_at_mention("@a", 0), None);
    assert_eq!(
        detect_at_mention("é @x", 4),
        Some((2, "x".into())),
        "chars, not bytes"
    );
    assert_eq!(detect_at_mention("me@home", 7), None, "an address");
    assert_eq!(detect_at_mention("a@", 2), None);
}

#[test]
fn an_escaped_space_stays_in_the_fragment() {
    assert_eq!(
        detect_at_mention("@my\\ dir/a", 10),
        Some((0, "my dir/a".into()))
    );
    assert_eq!(detect_at_mention("@my\\ dir/ b", 11), None);
}

#[test]
fn a_row_says_where_the_query_sits_in_the_path() {
    let row = pick(&entry("src/tui/mod.rs", false), "src/mo");
    assert_eq!(row.label, "src/tui/mod.rs");
    assert_eq!(row.lead, "src/tui/".len());
    assert_eq!(row.hits, [8, 9], "after a slash, in the name");
    assert!(!row.is_dir);

    let row = pick(&entry("src/tui", true), "tui");
    assert_eq!(row.label, "src/tui/", "a folder ends in a slash");
    assert_eq!(row.hits, [4, 5, 6]);
    assert!(row.is_dir);

    let row = pick(&entry("src/main.rs", false), "");
    assert!(row.hits.is_empty(), "an empty query matches nothing bold");
    let row = pick(&entry("README.md", false), "adm");
    assert_eq!(row.lead, 0);
    assert_eq!(row.hits, [2, 3, 4], "the query whole, never letters apart");
}

#[test]
fn a_file_is_completed_as_a_mention_with_its_spaces_escaped() {
    let file = entry("my dir/a b.md", false);
    let done = complete("see @my", 4, 7, &file, true);
    assert_eq!(done.text, "see @my\\ dir/a\\ b.md ");
    assert_eq!(done.cursor, done.text.chars().count());
    assert!(!done.reopens);
    // The mention it wrote is one the loader reads.
    assert_eq!(
        capabilities_core::attach::unescape("my\\ dir/a\\ b.md"),
        "my dir/a b.md"
    );

    let tab = complete("see @my", 4, 7, &file, false);
    assert_eq!(
        tab.text, "see @my\\ dir/a\\ b.md",
        "tab leaves the caret against it"
    );
}

#[test]
fn a_folder_is_completed_with_a_slash_and_the_picker_goes_into_it() {
    let dir = entry("src", true);
    let done = complete("@s and more", 0, 2, &dir, true);
    assert_eq!(done.text, "@src/ and more");
    assert_eq!(done.cursor, 5);
    assert!(done.reopens);
}

#[test]
fn text_after_the_caret_is_kept() {
    let file = entry("README.md", false);
    let done = complete("@RE tail", 0, 3, &file, false);
    assert_eq!(done.text, "@README.md tail");
    assert_eq!(done.cursor, 10);
}

#[test]
fn a_folder_listing_is_bounded_like_a_query() {
    let mut all = vec![entry("assets", true)];
    all.extend((0..50).map(|n| entry(&format!("assets/img{n:02}.png"), false)));
    let found = query_files(&all, "assets/", LIMIT);
    assert_eq!(found.len(), LIMIT);
    assert_eq!(found[0].rel_path, "assets/img00.png");
    assert_eq!(
        query_files(&all, "assets/img4", LIMIT).len(),
        10,
        "narrowing finds the rest"
    );
    let top: Vec<FileEntry> = (0..50).map(|n| entry(&format!("f{n:02}"), false)).collect();
    assert_eq!(
        query_files(&top, "", LIMIT).len(),
        LIMIT,
        "so is the top level"
    );
}

#[test]
fn a_file_with_a_leading_tilde_is_mentioned_so_the_loader_reads_it_there() {
    assert_eq!(mention("~$plan.docx"), "@\\~$plan.docx");
    assert_eq!(
        detect_at_mention("@\\~$pl", 6),
        Some((0, "~$pl".into())),
        "the fragment is read back to the name"
    );
    let done = complete("@~", 0, 2, &entry("~$plan.docx", false), true);
    assert_eq!(done.text, "@\\~$plan.docx ");
}

fn picker() -> Picker {
    let mut picker = Picker::default();
    picker.set_index(vec![
        entry("src", true),
        entry("src/main.rs", false),
        entry("src/tui", true),
        entry("README.md", false),
        entry("my dir", true),
        entry("my dir/a b.md", false),
    ]);
    picker
}

fn labels(picker: &Picker) -> Vec<String> {
    picker.rows().iter().map(|row| row.label.clone()).collect()
}

#[test]
fn an_at_opens_it_on_the_top_level_and_the_first_open_says_so() {
    let mut picker = picker();
    assert_eq!(picker.follow("hello", 5), Follow::Same);
    assert!(!picker.is_open());
    assert_eq!(picker.follow("hello @", 7), Follow::Opened);
    assert!(picker.is_open());
    assert_eq!(labels(&picker), ["my dir/", "src/", "README.md"]);
    assert_eq!(picker.follow("hello @s", 8), Follow::Same, "already open");
    assert_eq!(labels(&picker), ["src/", "src/main.rs", "src/tui/"]);
    assert_eq!(picker.query(), "s");
}

#[test]
fn a_picker_with_no_files_read_is_closed_until_they_arrive() {
    let mut picker = Picker::default();
    assert_eq!(picker.follow("@s", 2), Follow::Opened);
    assert!(!picker.is_open(), "nothing to list yet");
    picker.set_index(vec![entry("src", true)]);
    picker.follow("@s", 2);
    assert!(picker.is_open());
}

#[test]
fn typing_starts_at_the_first_row_and_moving_stays_where_it_is() {
    let mut picker = picker();
    picker.follow("@", 1);
    picker.move_focus(1);
    assert_eq!(picker.focused(), Some("src"));
    picker.follow("@", 1);
    assert_eq!(picker.focused(), Some("src"), "the same text is not typing");
    picker.follow("@m", 2);
    assert_eq!(picker.focus(), 0);
    picker.move_focus(10);
    assert_eq!(picker.focus(), picker.rows().len() - 1, "stops at the end");
    picker.move_focus(-10);
    assert_eq!(picker.focus(), 0, "stops at the start");
}

#[test]
fn the_caret_leaving_the_mention_closes_it() {
    let mut picker = picker();
    picker.follow("@sr and", 3);
    assert!(picker.is_open());
    picker.follow("@sr and", 7);
    assert!(!picker.is_open(), "the caret is past a space");
}

#[test]
fn tab_inserts_a_file_against_the_caret_and_enter_adds_a_space() {
    let mut picker = picker();
    picker.follow("see @src/ma", 11);
    assert_eq!(picker.focused(), Some("src/main.rs"));
    let tab = picker.choose("see @src/ma", 11, false).unwrap();
    assert_eq!(tab.text, "see @src/main.rs");
    assert_eq!(tab.cursor, 16);
    let enter = picker.choose("see @src/ma", 11, true).unwrap();
    assert_eq!(enter.text, "see @src/main.rs ");
    assert_eq!(enter.cursor, 17);
}

/// What the TUI always did: a file chosen with `tab` leaves `@path` against
/// the caret, which is still a mention, so the picker goes on listing the file
/// until the text moves on; `enter`'s space ends the mention and closes it.
#[test]
fn a_file_chosen_stays_listed_until_the_text_moves_on() {
    let mut picker = picker();
    picker.follow("@src/ma", 7);
    let tab = picker.choose("@src/ma", 7, false).unwrap();
    assert!(!tab.reopens);
    picker.follow(&tab.text, tab.cursor);
    assert!(picker.is_open(), "still the mention");
    assert_eq!(labels(&picker), ["src/main.rs"]);
    let enter = picker.choose(&tab.text, tab.cursor, true).unwrap();
    assert_eq!(enter.text, "@src/main.rs ");
    picker.follow(&enter.text, enter.cursor);
    assert!(!picker.is_open(), "the space closed it");
}

#[test]
fn a_path_with_spaces_is_chosen_as_a_mention_the_loader_reads() {
    let mut picker = picker();
    picker.follow("@my\\ dir/", 9);
    assert_eq!(labels(&picker), ["my dir/a b.md"]);
    let done = picker.choose("@my\\ dir/", 9, true).unwrap();
    assert_eq!(done.text, "@my\\ dir/a\\ b.md ");
}

#[test]
fn a_folder_goes_in_and_the_picker_lists_inside_it() {
    let mut picker = picker();
    picker.follow("@sr", 3);
    let folder = picker.choose("@sr", 3, true).unwrap();
    assert_eq!(folder.text, "@src/");
    assert!(folder.reopens);
    picker.follow(&folder.text, folder.cursor);
    assert_eq!(labels(&picker), ["src/tui/", "src/main.rs"]);
}

#[test]
fn esc_closes_it_until_the_text_changes() {
    let mut picker = picker();
    picker.follow("@s", 2);
    picker.close("@s");
    assert!(!picker.is_open());
    picker.follow("@s", 2);
    assert!(!picker.is_open(), "the same text stays shut");
    picker.follow("@sr", 3);
    assert!(picker.is_open());
}

#[test]
fn a_picker_made_for_drawing_lists_what_it_was_given() {
    let picker = Picker::listing(
        "src/",
        vec![entry("src/tui", true), entry("src/main.rs", false)],
    );
    assert!(picker.is_open());
    assert_eq!(labels(&picker), ["src/tui/", "src/main.rs"]);
    assert!(
        picker.rows()[1].hits.is_empty(),
        "nothing typed after the slash"
    );
}

/// A project of two folders on disk: the primary with `src/main.rs`, the
/// library beside it with `src/parser.rs` and `notes.md`.
fn two_folders() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let parent = tempfile::tempdir().unwrap();
    let primary = parent.path().join("app");
    let library = parent.path().join("lib");
    for (folder, file, text) in [
        (&primary, "src/main.rs", "fn main() {}"),
        (&library, "src/parser.rs", "pub fn parse() {}"),
        (&library, "notes.md", "the library's notes"),
    ] {
        let path = folder.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let primary = dunce::canonicalize(&primary).unwrap();
    let library = dunce::canonicalize(&library).unwrap();
    (parent, primary, library)
}

fn project_picker(primary: &Path, library: &Path) -> Picker {
    let mut picker = Picker::default();
    picker.set_scan(scan_project(
        primary,
        &[primary.to_path_buf(), library.to_path_buf()],
    ));
    picker
}

/// An absolute path as a mention writes it: with `/` on Windows too.
fn mentioned(path: &Path) -> String {
    let text = path.display().to_string();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text
    }
}

#[test]
fn a_project_is_scanned_in_each_folder_and_the_primary_once() {
    let (_parent, primary, library) = two_folders();
    let scan = scan_project(
        &primary,
        &[primary.clone(), library.clone(), library.clone()],
    );
    assert_eq!(paths(&scan.files), ["src", "src/main.rs"]);
    assert_eq!(scan.sources.len(), 1, "the library once, not the primary");
    assert_eq!(scan.sources[0].0, library);
    assert_eq!(
        paths(&scan.sources[0].1),
        ["src", "notes.md", "src/parser.rs"]
    );
    assert_eq!(
        scan_project(&primary, std::slice::from_ref(&primary)).sources,
        []
    );
}

#[test]
fn a_file_only_in_another_folder_is_found_and_written_by_its_absolute_path() {
    let (_parent, primary, library) = two_folders();
    let mut picker = project_picker(&primary, &library);
    picker.follow("see @pars", 9);
    assert!(picker.is_open());
    // Listed under the folder's name, the primary's rows first (none here).
    assert_eq!(labels(&picker), ["lib/src/parser.rs"]);
    let wanted = library.join("src").join("parser.rs");
    assert_eq!(picker.focused(), Some(mentioned(&wanted).as_str()));
    assert_eq!(
        picker.rows()[0].lead,
        "lib/src/".chars().count(),
        "its folders are the muted part"
    );
    let done = picker.choose("see @pars", 9, true).unwrap();
    assert_eq!(done.text, format!("see @{} ", mentioned(&wanted)));

    // What the text then holds is what the loader reads: the file, from
    // wherever the session runs.
    let (expanded, _) = crate::input::at_expand::expand_at_refs(&done.text, &primary);
    assert!(expanded.contains("pub fn parse() {}"), "{expanded}");
}

#[test]
fn the_primary_comes_first_and_each_other_folder_is_a_row_with_no_query() {
    let (_parent, primary, library) = two_folders();
    let mut picker = project_picker(&primary, &library);
    picker.follow("@", 1);
    assert_eq!(labels(&picker), ["src/", "lib/"]);
    // A name both folders have: the primary's rows come before the library's.
    picker.follow("@src", 4);
    assert_eq!(
        labels(&picker),
        ["src/", "src/main.rs", "lib/src/", "lib/src/parser.rs"]
    );

    // The folder's row goes into the folder, and lists it.
    picker.follow("@", 1);
    picker.move_focus(1);
    let done = picker.choose("@", 1, true).unwrap();
    assert!(done.reopens);
    assert_eq!(done.text, format!("@{}/", mentioned(&library)));
    picker.follow(&done.text, done.cursor);
    assert_eq!(labels(&picker), ["lib/src/", "lib/notes.md"]);
    // And inside its folders, by the path as written.
    let inside = format!("@{}/src/", library.display());
    picker.follow(&inside, inside.chars().count());
    assert_eq!(labels(&picker), ["lib/src/parser.rs"]);
}

#[test]
fn rows_of_another_folder_leave_room_in_the_limit_after_the_primarys() {
    let parent = tempfile::tempdir().unwrap();
    let (primary, library) = (parent.path().join("a"), parent.path().join("b"));
    std::fs::create_dir_all(&primary).unwrap();
    std::fs::create_dir_all(&library).unwrap();
    for n in 0..LIMIT + 5 {
        std::fs::write(primary.join(format!("note{n:02}.md")), "").unwrap();
    }
    std::fs::write(library.join("note-lib.md"), "").unwrap();
    let (primary, library) = (
        dunce::canonicalize(&primary).unwrap(),
        dunce::canonicalize(&library).unwrap(),
    );
    let mut picker = project_picker(&primary, &library);
    picker.follow("@note", 5);
    assert_eq!(picker.rows().len(), LIMIT, "the limit holds");
    assert!(
        picker.rows().iter().all(|row| !row.label.starts_with("b/")),
        "the primary's rows filled it"
    );
}

#[test]
fn a_project_of_one_folder_lists_what_it_did() {
    let (_parent, primary, _library) = two_folders();
    let mut one = Picker::default();
    one.set_scan(scan_project(&primary, std::slice::from_ref(&primary)));
    let mut before = Picker::default();
    before.set_index(scan_files(&primary));
    for query in ["@", "@m", "@src/", "@main"] {
        let end = query.chars().count();
        one.follow(query, end);
        before.follow(query, end);
        assert_eq!(one.rows(), before.rows(), "{query}");
    }
}
