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
    entries.iter().map(|e| e.rel_path.as_str()).collect()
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

// -- the dialog ----------------------------------------------------------

/// A picker opened as a dialog on the `@` ending `text`.
fn dialog(text: &str) -> Picker {
    let mut picker = picker();
    assert!(picker.open_dialog(text, text.chars().count()));
    picker
}

fn picked(picker: &Picker) -> Vec<&str> {
    picker
        .picked()
        .iter()
        .map(|one| one.path.as_str())
        .collect()
}

#[test]
fn an_edit_that_typed_the_at_starts_a_mention_and_a_moved_caret_does_not() {
    // Typed, at the start and after a space.
    assert_eq!(
        Picker::started_by_edit("", "@", 1),
        Some((0, String::new()))
    );
    assert_eq!(
        Picker::started_by_edit("see ", "see @", 5),
        Some((4, String::new()))
    );
    // Pasted whole: the query is what follows.
    assert_eq!(
        Picker::started_by_edit("", "@src/ma", 7),
        Some((0, "src/ma".to_string()))
    );
    // Before a word that was already there.
    assert_eq!(
        Picker::started_by_edit("a b", "a @b", 3),
        Some((2, String::new()))
    );
    // An address is not a mention.
    assert_eq!(Picker::started_by_edit("me", "me@", 3), None);
    // The caret moved into a mention that was there: no edit.
    assert_eq!(Picker::started_by_edit("@a.rs ", "@a.rs ", 5), None);
    // Typing on in a mention that was there does not start it again.
    assert_eq!(Picker::started_by_edit("@a", "@ab", 3), None);
    assert_eq!(Picker::started_by_edit("x @a", "x @a.", 5), None);
}

#[test]
fn opening_as_a_dialog_seeds_the_filter_with_what_follows_the_at() {
    let picker = dialog("see @sr");
    assert!(picker.is_dialog());
    assert_eq!(picker.query(), "sr");
    assert_eq!(labels(&picker)[0], "src/");
    assert!(picker.picked().is_empty());
    let mut closed = Picker::default();
    assert!(!closed.open_dialog("no mention", 4), "no @, no dialog");
}

#[test]
fn typing_and_backspace_edit_its_own_filter_and_the_focus_goes_to_the_first_row() {
    let mut picker = dialog("@");
    picker.move_focus(2);
    picker.type_str("src/");
    assert_eq!(picker.query(), "src/");
    assert_eq!(labels(&picker), ["src/tui/", "src/main.rs"]);
    assert_eq!(picker.focus(), 0);
    assert!(picker.backspace());
    assert_eq!(picker.query(), "src");
    picker.type_str("");
    for _ in 0..3 {
        assert!(picker.backspace());
    }
    assert_eq!(picker.query(), "");
    assert!(!picker.backspace(), "nothing left to remove");
}

#[test]
fn rows_are_selected_in_order_and_stay_selected_while_the_filter_changes() {
    let mut picker = dialog("@");
    // `my dir/`, `src/`, `README.md`.
    picker.toggle(2);
    picker.toggle(1);
    assert_eq!(picked(&picker), ["README.md", "src"]);
    assert!(picker.is_picked("src"));
    picker.type_str("main");
    assert_eq!(
        picked(&picker),
        ["README.md", "src"],
        "kept across a filter"
    );
    picker.toggle(0);
    assert_eq!(picked(&picker), ["README.md", "src", "src/main.rs"]);
    picker.toggle(0);
    assert_eq!(
        picked(&picker),
        ["README.md", "src"],
        "a second press lets go"
    );
}

#[test]
fn a_folder_is_gone_into_and_out_of() {
    let mut picker = dialog("@");
    assert!(picker.into_folder(), "my dir/ is the first row");
    assert_eq!(picker.query(), "my dir/");
    assert_eq!(labels(&picker), ["my dir/a b.md"]);
    assert!(!picker.into_folder(), "a file is not gone into");
    picker.up();
    assert_eq!(picker.query(), "");
    picker.type_str("src/");
    picker.up();
    assert_eq!(picker.query(), "", "up from the folder src/ is the top");
}

#[test]
fn up_goes_to_the_folder_above_whether_or_not_something_is_typed_in_it() {
    let up = |typed: &str| {
        let mut picker = dialog("@");
        picker.type_str(typed);
        picker.up();
        picker.query().to_string()
    };
    assert_eq!(up("clients/cli/"), "clients/");
    assert_eq!(up("clients/cli/sr"), "clients/");
    assert_eq!(up("src/ma"), "");
    assert_eq!(up("src/"), "");
    assert_eq!(up("tui"), "");
    assert_eq!(up(""), "");
}

#[test]
fn enter_writes_everything_selected_in_place_of_the_whole_mention() {
    let text = "compare @ and more";
    let mut picker = picker();
    assert!(picker.open_dialog(text, 9));
    picker.toggle(2); // README.md
    picker.toggle(1); // src/
    let Entered::Wrote(done) = picker.enter(text) else {
        panic!("the selection is written");
    };
    // In the order selected, a folder with its slash, the tail kept (it
    // already starts with a space), the caret after the last mention.
    assert_eq!(done.text, "compare @README.md @src/ and more");
    assert_eq!(done.cursor, "compare @README.md @src/".chars().count());
    assert!(!picker.is_dialog(), "writing closes it");
    // At the end of the text a space follows, to keep typing.
    let mut end = dialog("go @");
    end.toggle(2);
    let Entered::Wrote(done) = end.enter("go @") else {
        panic!()
    };
    assert_eq!(done.text, "go @README.md ");
    assert_eq!(done.cursor, 14);
}

#[test]
fn enter_replaces_the_mention_through_its_end_when_it_opened_in_the_middle_of_it() {
    // Opened with the caret after `@sr`; the word goes on as `c`.
    let text = "see @src now";
    let mut picker = picker();
    assert!(picker.open_dialog(text, 7));
    assert_eq!(picker.query(), "sr");
    picker.type_str("c/m");
    let Entered::Wrote(done) = picker.enter(text) else {
        panic!("src/main.rs is the focused row");
    };
    assert_eq!(
        done.text, "see @src/main.rs now",
        "the rest of the word went with the mention"
    );
}

#[test]
fn enter_with_nothing_selected_writes_the_focused_file_and_goes_into_a_folder() {
    let text = "@";
    let mut picker = dialog(text);
    assert_eq!(picker.enter(text), Entered::WentInto, "my dir/ is a folder");
    assert_eq!(picker.query(), "my dir/");
    let Entered::Wrote(done) = picker.enter(text) else {
        panic!("a file is written");
    };
    assert_eq!(
        done.text, "@my\\ dir/a\\ b.md ",
        "a space and a backslash escaped"
    );
    let mut none = dialog(text);
    none.type_str("zzzz");
    assert_eq!(none.enter(text), Entered::Nothing);
    assert!(none.is_dialog(), "nothing to write keeps it open");
}

#[test]
fn a_selected_folder_is_written_with_its_slash() {
    let text = "@";
    let mut picker = dialog(text);
    picker.toggle(1); // src/
    let Entered::Wrote(done) = picker.enter(text) else {
        panic!()
    };
    assert_eq!(done.text, "@src/ ");
}

#[test]
fn tab_writes_the_focused_file_alone_against_the_caret() {
    let text = "@READ";
    let mut picker = dialog(text);
    picker.toggle(0);
    let Entered::Wrote(done) = picker.tab(text) else {
        panic!("README.md is the focused file");
    };
    assert_eq!(done.text, "@README.md", "no space, the selection ignored");
    assert_eq!(done.cursor, 10);
}

#[test]
fn a_double_press_writes_exactly_that_row_whatever_else_is_selected() {
    let text = "@";
    let mut picker = dialog(text);
    picker.toggle(2); // README.md
    let Entered::Wrote(done) = picker.write_row(text, 2) else {
        panic!()
    };
    assert_eq!(done.text, "@README.md ");
    let mut again = dialog(text);
    again.toggle(2);
    assert_eq!(
        again.write_row(text, 1),
        Entered::WentInto,
        "src/ is gone into"
    );
}

#[test]
fn leaving_writes_back_what_was_typed_after_the_at() {
    let text = "see @";
    let mut picker = dialog(text);
    picker.type_str("sr");
    let done = picker.leave("see @", true).expect("it was open");
    assert_eq!(done.text, "see @sr");
    assert_eq!(done.cursor, 7);
    assert!(!picker.is_dialog());
    // A filter with a space is written escaped.
    let mut spaced = dialog("@");
    spaced.type_str("my dir/a");
    assert_eq!(spaced.leave("@", true).unwrap().text, "@my\\ dir/a");
    // Without keeping the `@`, the whole mention goes; the tail stays.
    let mut bare = dialog("x @");
    assert_eq!(bare.leave("x @ tail", false).unwrap().text, "x  tail");
}

#[test]
fn it_ignores_the_text_while_a_dialog_is_open_and_lists_again_when_files_arrive() {
    let mut picker = Picker::default();
    assert!(picker.open_dialog("@", 1));
    assert!(labels(&picker).is_empty(), "no files read yet");
    assert_eq!(picker.follow("elsewhere", 0), Follow::Same);
    assert!(picker.is_dialog());
    picker.set_index(vec![entry("a.rs", false)]);
    assert_eq!(labels(&picker), ["a.rs"], "the rows follow the files");
}

#[test]
fn a_dialog_lists_more_rows_than_the_terminal() {
    let many: Vec<FileEntry> = (0..300)
        .map(|at| entry(&format!("file-{at:03}.rs"), false))
        .collect();
    let mut picker = Picker::default();
    picker.set_index(many);
    assert!(picker.open_dialog("@file", 5));
    assert_eq!(picker.rows().len(), DIALOG_LIMIT);
    let mut inline = Picker::default();
    inline.set_index(
        (0..300)
            .map(|at| entry(&format!("file-{at:03}.rs"), false))
            .collect(),
    );
    inline.follow("@file", 5);
    assert_eq!(
        inline.rows().len(),
        LIMIT,
        "the terminal's list is unchanged"
    );
}

#[test]
fn a_dialogs_folder_row_counts_the_files_below_it_and_a_file_row_carries_its_size() {
    let mut picker = Picker::default();
    picker.set_index(vec![
        entry("app", true),
        entry("app/src", true),
        FileEntry {
            len: 4198,
            ..entry("app/a.rs", false)
        },
        entry("app/src/b.rs", false),
        entry("apple.rs", false),
    ]);
    assert!(picker.open_dialog("@app", 4));
    let rows = picker.rows();
    let below = |path: &str| {
        rows.iter()
            .find(|row| row.path == path)
            .map(|row| row.below)
    };
    assert_eq!(below("app"), Some(2));
    assert_eq!(below("app/src"), Some(1));
    assert_eq!(below("apple.rs"), Some(0));
    let mut inside = Picker::default();
    inside.set_index(vec![FileEntry {
        len: 4198,
        ..entry("app/a.rs", false)
    }]);
    assert!(inside.open_dialog("@app/", 5));
    assert_eq!(inside.rows()[0].len, 4198);
}
