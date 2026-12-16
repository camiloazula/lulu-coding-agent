//! The project dialog: creating, editing, the primary folder, refusals, and what it writes.

use super::*;

fn defined(primary: &Path, other: &Path) -> Config {
    Config {
        projects: vec![ProjectConfig {
            name: "lulu".to_string(),
            folders: vec![primary.to_path_buf(), other.to_path_buf()],
            guides: None,
        }],
        ..Config::default()
    }
}

#[test]
fn a_folder_with_no_project_creates_one_named_after_it() {
    let draft = Draft::of(&Config::default(), Path::new("/work/coco-mcp"));
    assert!(!draft.editing);
    assert_eq!(draft.name, "coco-mcp");
    assert_eq!(draft.folders, [PathBuf::from("/work/coco-mcp")]);
    assert_eq!(
        (draft.title(), draft.confirm()),
        ("Create project", "Create")
    );
}

#[test]
fn a_worktree_of_the_primary_is_the_primarys_dialog_even_with_no_record() {
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("coco");
    let tree = primary.join(".lulu/worktrees/3fa2c1d0");
    std::fs::create_dir_all(&tree).unwrap();
    let draft = Draft::of(&Config::default(), &tree);
    assert_eq!(draft.folders, std::slice::from_ref(&primary));
    assert_eq!(
        draft.name, "coco",
        "named after the primary, not the worktree"
    );
    assert!(!draft.editing);
}

#[test]
fn a_projects_primary_edits_its_record() {
    let (lulu, guards) = (Path::new("/work/lulu"), Path::new("/work/guards"));
    let draft = Draft::of(&defined(lulu, guards), lulu);
    assert!(draft.editing);
    assert_eq!(draft.name, "lulu");
    assert_eq!(draft.folders, [lulu.to_path_buf(), guards.to_path_buf()]);
    assert_eq!((draft.title(), draft.confirm()), ("Edit project", "Save"));
}

#[test]
fn the_first_folder_added_is_the_primary_and_the_rest_follow_it_once() {
    let mut draft = Draft {
        name: "mine".to_string(),
        ..Draft::default()
    };
    draft.add(&Config::default(), PathBuf::from("/work/a"));
    assert_eq!(draft.name, "mine", "a name typed is kept");
    draft.add(&Config::default(), PathBuf::from("/work/b"));
    draft.add(&Config::default(), PathBuf::from("/work/b"));
    assert_eq!(
        draft.folders,
        [PathBuf::from("/work/a"), PathBuf::from("/work/b")]
    );

    let mut empty = Draft::default();
    empty.add(&Config::default(), PathBuf::from("/work/c"));
    assert_eq!(empty.name, "c", "no name typed: the folder's");

    let (lulu, guards) = (Path::new("/work/lulu"), Path::new("/work/guards"));
    let mut found = Draft::default();
    found.add(&defined(lulu, guards), lulu.to_path_buf());
    assert!(found.editing, "a primary with a record edits it");
    assert_eq!(found.folders.len(), 2);
}

#[test]
fn open_project_cannot_open_until_its_main_folder_is_chosen() {
    let none = Config::default();
    let mut draft = Draft::opening();
    assert!(!draft.can_confirm());
    draft.choose_main(&none, PathBuf::from("/work/a"));
    assert!(draft.can_confirm());
    // The other folders and a name are the dialog's; Choose… again starts
    // over with the folder chosen, still Open project's.
    draft.add(&none, PathBuf::from("/work/b"));
    draft.choose_main(&none, PathBuf::from("/work/c"));
    assert_eq!(draft.folders, [PathBuf::from("/work/c")]);
    assert_eq!(draft.name, "c");
    assert!(draft.opening && !draft.writes_record());
    // Create and Edit are always ready.
    assert!(Draft::default().can_confirm());
}

#[test]
fn the_primary_cannot_be_removed_and_the_others_can() {
    let mut draft = Draft::of(&Config::default(), Path::new("/work/a"));
    draft.add(&Config::default(), PathBuf::from("/work/b"));
    draft.remove(0);
    draft.remove(5);
    assert_eq!(draft.folders.len(), 2);
    draft.remove(1);
    assert_eq!(draft.folders, [PathBuf::from("/work/a")]);
}

#[test]
fn only_a_change_of_folders_changes_what_new_sessions_get() {
    let (lulu, guards) = (Path::new("/work/lulu"), Path::new("/work/guards"));
    let mut renamed = Draft::of(&defined(lulu, guards), lulu);
    renamed.name = "lulu, renamed".to_string();
    assert!(!renamed.folders_changed(), "a rename alone");
    renamed.remove(1);
    assert!(renamed.folders_changed());
    let named = Draft::of(&Config::default(), lulu);
    assert!(
        !named.folders_changed(),
        "naming a folder alone gives it no other folder"
    );
}

#[test]
fn a_refusal_is_said_in_the_sdks_words_and_a_change_clears_it() {
    let mut draft = Draft::of(&Config::default(), Path::new("/work/a"));
    draft.name = "  ".to_string();
    let mut config = Config::default();
    let refused = agent::project::set(&mut config, draft.record()).unwrap_err();
    draft.refused(&refused);
    assert_eq!(
        draft.error.as_deref(),
        Some("The project is not saved: it has no name.")
    );
    assert!(config.projects.is_empty());
    draft.add(&Config::default(), PathBuf::from("/work/b"));
    assert_eq!(draft.error, None);
}

/// Open project: no folder, then the primary picked and opened as it is,
/// writes nothing; a name or a folder changed writes the record; a primary
/// with a record is filled in and, opened as it is, writes nothing either.
#[test]
fn open_project_writes_a_record_only_when_something_was_changed() {
    let none = Config::default();
    let mut draft = Draft::opening();
    assert_eq!((draft.title(), draft.confirm()), ("Open project", "Open"));
    assert!(draft.folders.is_empty() && !draft.editing);

    draft.add(&none, PathBuf::from("/work/coco-mcp"));
    assert_eq!(draft.name, "coco-mcp", "named after the folder");
    assert!(draft.opening, "still the Open dialog");
    assert!(!draft.writes_record(), "the folder alone: nothing written");

    // A folder added: the record is written.
    let mut more = draft.clone();
    more.add(&none, PathBuf::from("/work/guards"));
    assert!(more.writes_record());
    // A name given, one folder.
    let mut named = draft.clone();
    named.name = "coco".to_string();
    assert!(named.writes_record());
    // A name spaced as it was is not a change.
    let mut spaced = draft.clone();
    spaced.name = " coco-mcp ".to_string();
    assert!(!spaced.writes_record());

    // A primary that has a record: filled in, Open's button, and written
    // only for a change.
    let (lulu, guards) = (Path::new("/work/lulu"), Path::new("/work/guards"));
    let mut found = Draft::opening();
    found.add(&defined(lulu, guards), lulu.to_path_buf());
    assert!(found.editing && found.opening);
    assert_eq!(found.name, "lulu");
    assert_eq!(found.folders, [lulu, guards]);
    assert_eq!((found.title(), found.confirm()), ("Open project", "Open"));
    assert!(!found.writes_record());
    found.remove(1);
    assert!(found.writes_record(), "a folder taken off");

    // Create and Edit always write.
    assert!(Draft::of(&none, Path::new("/work/x")).writes_record());
    assert!(Draft::of(&defined(lulu, guards), lulu).writes_record());
}
