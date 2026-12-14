//! What the app keeps between launches: tabs, grouping, collapsed sections, old keys, size.

use super::*;

#[test]
fn what_was_saved_is_what_the_next_launch_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let state = WindowState {
        size: Some((1440., 900.)),
        pane_width: Some(512.),
        pane_open: true,
        pane_tab: Tab::Changes,
        sidebar_hidden: true,
        sidebar_width: Some(320.),
        workspaces: vec![PathBuf::from("/a"), PathBuf::from("/b")],
        collapsed: vec![PathBuf::from("/b")],
        pinned_collapsed: true,
        group_by: GroupBy::Time,
    };
    state.save(&path).unwrap();
    assert_eq!(WindowState::load(&path), state);
    assert!(!dir.path().join("app-state.json.tmp").exists());
}

#[test]
fn the_terminal_tab_is_kept_by_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(
        &path,
        r#"{"pane_open":true,"pane_tab":"terminal","workspaces":["/a"]}"#,
    )
    .unwrap();
    let state = WindowState::load(&path);
    assert_eq!(state.pane_tab, Tab::Terminal);
    state.save(&path).unwrap();
    assert_eq!(WindowState::load(&path).pane_tab, Tab::Terminal);
}

#[test]
fn a_tab_this_build_does_not_know_costs_only_the_tab() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(
        &path,
        r#"{"size":[1200.0,800.0],"pane_open":true,"pane_tab":"timeline","workspaces":["/a"]}"#,
    )
    .unwrap();
    let state = WindowState::load(&path);
    assert_eq!(state.pane_tab, Tab::Steps);
    assert!(state.pane_open);
    assert_eq!(state.size, Some((1200., 800.)));
    assert_eq!(state.workspaces, [PathBuf::from("/a")]);
}

#[test]
fn the_grouping_is_kept_and_one_this_build_does_not_know_costs_only_the_grouping() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(&path, r#"{"workspaces":["/a"],"group_by":"time"}"#).unwrap();
    assert_eq!(WindowState::load(&path).group_by, GroupBy::Time);
    for unknown in [r#""project""#, "3", "null", r#""""#] {
        std::fs::write(
            &path,
            format!(r#"{{"pane_open":true,"group_by":{unknown},"workspaces":["/a"]}}"#),
        )
        .unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.group_by, GroupBy::Workspace, "{unknown}");
        assert!(state.pane_open, "the rest is kept: {unknown}");
        assert_eq!(state.workspaces, [PathBuf::from("/a")]);
    }
    // Absent, it is the default, which is not written.
    std::fs::write(&path, r#"{"workspaces":["/a"]}"#).unwrap();
    let state = WindowState::load(&path);
    assert_eq!(state.group_by, GroupBy::Workspace);
    state.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("group_by"));
}

#[test]
fn a_collapsed_pinned_section_is_kept_and_an_open_one_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(&path, r#"{"workspaces":["/a"],"pinned_collapsed":true}"#).unwrap();
    let mut state = WindowState::load(&path);
    assert!(state.pinned_collapsed);
    state.pinned_collapsed = false;
    state.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("pinned"));
    assert!(!WindowState::load(&path).pinned_collapsed);
}

#[test]
fn the_collapsed_workspaces_are_kept_and_an_empty_list_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(&path, r#"{"workspaces":["/a","/b"],"collapsed":["/b"]}"#).unwrap();
    let state = WindowState::load(&path);
    assert_eq!(state.collapsed, [PathBuf::from("/b")]);
    state.save(&path).unwrap();
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("collapsed"));
    // What cannot be a list of paths is none, and the rest is kept.
    std::fs::write(&path, r#"{"workspaces":["/a"],"collapsed":"oops"}"#).unwrap();
    let state = WindowState::load(&path);
    assert_eq!(state.workspaces, [PathBuf::from("/a")]);
    assert!(state.collapsed.is_empty());
    // Absent, it is empty, and an empty list is not written.
    std::fs::write(&path, r#"{"workspaces":["/a"]}"#).unwrap();
    let state = WindowState::load(&path);
    assert!(state.collapsed.is_empty());
    state.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path)
        .unwrap()
        .contains("collapsed"));
}

#[test]
fn the_keys_an_earlier_build_kept_are_read_and_not_written_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(
        &path,
        r#"{"workspaces":["/a"],"show_all":["/a"],"order":["s-2","s-1"],"settings_size":[1100.0,760.0]}"#,
    )
    .unwrap();
    let state = WindowState::load(&path);
    assert_eq!(state.workspaces, [PathBuf::from("/a")]);
    state.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("show_all") && !text.contains("order") && !text.contains("settings_size"),
        "the file has none of these keys any more: {text}"
    );
}

#[test]
fn a_missing_or_broken_file_is_a_first_launch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    assert_eq!(WindowState::load(&path), WindowState::default());
    std::fs::write(&path, "{ not json").unwrap();
    assert_eq!(WindowState::load(&path), WindowState::default());
}

#[test]
fn a_size_a_window_cannot_have_is_dropped_and_the_rest_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(
        &path,
        r#"{"size":[0.0,900.0],"pane_width":-3.0,"pane_open":true,"pane_tab":"changes","sidebar_hidden":true,"sidebar_width":0.0,"workspaces":["/a"]}"#,
    )
    .unwrap();
    let state = WindowState::load(&path);
    assert_eq!(state.size, None);
    assert_eq!(state.pane_width, None);
    assert_eq!(state.sidebar_width, None);
    assert!(state.pane_open);
    assert_eq!(state.pane_tab, Tab::Changes);
    assert!(state.sidebar_hidden);
    assert_eq!(state.workspaces, [PathBuf::from("/a")]);
}
