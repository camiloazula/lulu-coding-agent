//! What a read of a path that is not there says: its twin, a near miss, the folder.

use super::*;

/// What a `read` of `path` says when nothing is there (the plain error is
/// `not found`).
async fn said_of(inner: &Arc<Inner>, path: &str) -> String {
    let out = run_read(inner, &ChangeRecord::default(), path.into(), None, None).await;
    assert_eq!(out.code, ToolCode::Error);
    assert_eq!(out.summary, "file not found");
    out.error.expect("an error says why")
}

fn touch(dir: &TempDir, path: &str) {
    let at = dir.0.join(path);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, "x\n").unwrap();
}

/// The read of `path`, a missing module whose twin is there: the twin's
/// content, with `data.path` the twin and a summary that says so.
async fn read_in_place_of(inner: &Arc<Inner>, path: &str, twin: &str) {
    let out = run_read(inner, &ChangeRecord::default(), path.into(), None, None).await;
    assert_eq!(out.code, ToolCode::Ok, "{:?}", out.error);
    assert!(
        out.summary.starts_with(&format!(
            "No file at that path; \"{twin}\" is that module, read in its place. FILE {twin} "
        )),
        "{}",
        out.summary
    );
    let data = out.data.expect("the twin's content");
    assert_eq!(data.path, twin);
    assert!(data.excerpt.contains("1: x"), "{}", data.excerpt);
}

#[tokio::test]
async fn a_module_asked_as_mod_rs_reads_the_file_that_is_there() {
    let (inner, dir) = workspace();
    touch(&dir, "src/runtime.rs");
    touch(&dir, "src/runtime/turn.rs");
    read_in_place_of(&inner, "src/runtime/mod.rs", "src/runtime.rs").await;
}

#[tokio::test]
async fn a_module_asked_as_a_file_reads_its_mod_rs() {
    let (inner, dir) = workspace();
    touch(&dir, "src/turn/mod.rs");
    read_in_place_of(&inner, "src/turn.rs", "src/turn/mod.rs").await;
}

#[tokio::test]
async fn the_twin_is_named_as_the_file_tools_take_the_path() {
    let (inner, dir) = workspace();
    touch(&dir, "src/runtime.rs");
    let absolute = dir.0.join("src/runtime/mod.rs").display().to_string();
    // Relative to the workspace, however the path was asked.
    read_in_place_of(&inner, &absolute, "src/runtime.rs").await;
}

/// A range asked of the missing module is the range of its twin.
#[tokio::test]
async fn a_range_of_a_missing_module_is_the_range_of_its_twin() {
    let (inner, dir) = workspace();
    std::fs::create_dir_all(dir.0.join("src")).unwrap();
    std::fs::write(dir.0.join("src/views.rs"), lines(10)).unwrap();
    let out = run_read(
        &inner,
        &ChangeRecord::default(),
        "src/views/mod.rs".into(),
        Some(3),
        Some(4),
    )
    .await;
    assert_eq!(out.code, ToolCode::Ok, "{:?}", out.error);
    let data = out.data.expect("the twin's lines");
    assert_eq!(data.path, "src/views.rs");
    assert_eq!(data.excerpt, "3: line 3\n4: line 4");
}

#[tokio::test]
async fn a_near_miss_names_the_sibling() {
    let (inner, dir) = workspace();
    touch(&dir, "src/tool_dispatch.rs");
    touch(&dir, "src/unrelated.rs");
    assert_eq!(
        said_of(&inner, "src/tool_dispatches.rs").await,
        "No file at that path. Similar names in that folder: \"src/tool_dispatch.rs\"."
    );
    // The same stem with another extension is near as well.
    touch(&dir, "docs/guide.md");
    assert_eq!(
        said_of(&inner, "docs/guide.txt").await,
        "No file at that path. Similar names in that folder: \"docs/guide.md\"."
    );
}

#[tokio::test]
async fn two_close_names_come_best_first_and_in_a_stable_order() {
    let (inner, dir) = workspace();
    // Asked: `turn_loop.rs`. The same stem ranks above one edit, and two
    // names of one rank go by name.
    touch(&dir, "src/turn_loops.rs");
    touch(&dir, "src/turn_loop.py");
    touch(&dir, "src/turn_loop.md");
    let said = said_of(&inner, "src/turn_loop.rs").await;
    assert_eq!(
        said,
        "No file at that path. Similar names in that folder: \"src/turn_loop.md\", \
             \"src/turn_loop.py\"."
    );
    assert_eq!(said_of(&inner, "src/turn_loop.rs").await, said);
}

#[tokio::test]
async fn a_folder_close_in_name_is_named_with_a_slash() {
    let (inner, dir) = workspace();
    touch(&dir, "src/runtime/turn.rs");
    assert_eq!(
        said_of(&inner, "src/runtime.rs").await,
        "No file at that path. Similar names in that folder: \"src/runtime/\"."
    );
}

#[tokio::test]
async fn nothing_close_lists_the_folder() {
    let (inner, dir) = workspace();
    touch(&dir, "src/alpha.rs");
    touch(&dir, "src/omega.rs");
    touch(&dir, "src/views/mod.rs");
    assert_eq!(
        said_of(&inner, "src/tool_dispatch.rs").await,
        "No file at that path, and no close name. \"src\" holds: \"alpha.rs\", \
             \"omega.rs\", \"views/\"."
    );
    // A name too short to compare by edits lists the folder as well.
    touch(&dir, "src/lib.rs");
    assert_eq!(
        said_of(&inner, "src/abc.rs").await,
        "No file at that path, and no close name. \"src\" holds: \"alpha.rs\", \
             \"lib.rs\", \"omega.rs\", \"views/\"."
    );
}

/// A folder that is not there lists the nearest one above it.
#[tokio::test]
async fn a_missing_folder_lists_the_nearest_folder_above_it() {
    let (inner, dir) = workspace();
    touch(&dir, "src/lib.rs");
    touch(&dir, "src/agent/turn.rs");
    assert_eq!(
        said_of(&inner, "src/agent/runtime/loop.rs").await,
        "No file at that path, and no folder \"src/agent/runtime\". The nearest folder \
             there, \"src/agent\", holds: \"turn.rs\"."
    );
    assert_eq!(
        said_of(&inner, "nowhere/deeper/lib.rs").await,
        "No file at that path, and no folder \"nowhere/deeper\". The nearest folder there, \
             \".\", holds: \"src/\"."
    );
}

/// A folder of more names than fit an error lists the first ones and
/// says how many more there are.
#[tokio::test]
async fn a_long_listing_is_cut_to_the_error_and_counts_the_rest() {
    let (inner, dir) = workspace();
    for n in 0..100 {
        touch(&dir, &format!("src/file_{n:03}.txt"));
    }
    let said = said_of(&inner, "src/zz.rs").await;
    assert!(said.len() <= capabilities_core::MAX_ERROR_BYTES, "{said}");
    assert!(
        said.starts_with(
            "No file at that path, and no close name. \"src\" holds: \"file_000.txt\", "
        ),
        "{said}"
    );
    let shown = said.matches("file_").count();
    assert!(
        said.ends_with(&format!(" and {} more.", 100 - shown)),
        "{said}"
    );
}

#[tokio::test]
async fn hidden_and_ignored_names_are_not_offered() {
    let (inner, dir) = workspace();
    touch(&dir, "src/.tool_dispatch.rs");
    touch(&dir, "src/tool_dispatch.rs");
    std::fs::write(dir.0.join("src/.gitignore"), "tool_dispatch.rs\n").unwrap();
    assert_eq!(said_of(&inner, "src/tool_dispatches.rs").await, "not found");
}

/// The hint is kept to the error size: a name is dropped from the end
/// until it fits, and one that cannot fit is not written cut.
#[tokio::test]
async fn the_hint_is_never_longer_than_an_error_may_be() {
    let (inner, dir) = workspace();
    // Two names of 150 characters in a folder of 100 do not fit one
    // error together; the first does.
    let folder = "d".repeat(100);
    let first = format!("{}a.rs", "n".repeat(150));
    let second = format!("{}b.rs", "n".repeat(150));
    touch(&dir, &format!("{folder}/{first}"));
    touch(&dir, &format!("{folder}/{second}"));
    let said = said_of(&inner, &format!("{folder}/{}c.rs", "n".repeat(150))).await;
    assert!(said.len() <= capabilities_core::MAX_ERROR_BYTES, "{said}");
    assert_eq!(
        said,
        format!("No file at that path. Similar names in that folder: \"{folder}/{first}\".")
    );
    // Not even one name fits: the plain error.
    let folder = "e".repeat(200);
    let long = format!("{}a.rs", "n".repeat(250));
    touch(&dir, &format!("{folder}/{long}"));
    assert_eq!(
        said_of(&inner, &format!("{folder}/{}b.rs", "n".repeat(250))).await,
        "not found"
    );
}

#[tokio::test]
async fn nothing_outside_the_workspace_is_named() {
    let (inner, _dir) = workspace();
    let beside = TempDir::new();
    touch(&beside, "src/runtime.rs");
    touch(&beside, "src/tool_dispatch.rs");
    let asked = |path: &str| beside.0.join(path).display().to_string();
    assert_eq!(
        said_of(&inner, &asked("src/runtime/mod.rs")).await,
        "not found"
    );
    assert_eq!(
        said_of(&inner, &asked("src/tool_dispatches.rs")).await,
        "not found"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_folder_or_file_is_not_named() {
    let (inner, dir) = workspace();
    let beside = TempDir::new();
    touch(&beside, "tool_dispatch.rs");
    touch(&beside, "runtime.rs");
    std::os::unix::fs::symlink(&beside.0, dir.0.join("linked")).unwrap();
    assert_eq!(
        said_of(&inner, "linked/tool_dispatches.rs").await,
        "not found"
    );
    assert_eq!(said_of(&inner, "linked/runtime/mod.rs").await, "not found");
    // A link to a file is not a file to name either: it is not read as
    // the module's twin, and the listing of the folder it is in does not
    // list it (the folder holds `real/` and the links).
    touch(&dir, "real/runtime.rs");
    std::os::unix::fs::symlink(dir.0.join("real/runtime.rs"), dir.0.join("agent.rs")).unwrap();
    assert_eq!(
        said_of(&inner, "agent/mod.rs").await,
        "No file at that path, and no folder \"agent\". The nearest folder there, \".\", \
             holds: \"real/\"."
    );
}

/// A link ends the look: the folder it is in is not listed in its place,
/// and what it leads to is not climbed past to the folder above.
#[cfg(unix)]
#[tokio::test]
async fn a_linked_folder_inside_the_workspace_is_not_listed() {
    let (inner, dir) = workspace();
    touch(&dir, "real/secret.rs");
    touch(&dir, "top.rs");
    std::os::unix::fs::symlink(dir.0.join("real"), dir.0.join("alias")).unwrap();
    assert_eq!(said_of(&inner, "alias/gone/x.rs").await, "not found");
}

/// A twin that is under the workspace's `.lulu` is not read in the place of
/// a path that does not name it.
#[tokio::test]
async fn a_twin_in_the_lulu_folder_is_not_read() {
    let (inner, dir) = workspace();
    touch(&dir, ".lulu/mod.rs");
    assert_eq!(said_of(&inner, ".lulu.rs").await, "not found");
}

/// A twin with a hidden part below the workspace root is not read in the
/// place of the path asked (the gate judged that path, not this one): it is
/// named, for a `read` of its own.
#[tokio::test]
async fn a_hidden_twin_is_named_and_not_read() {
    let (inner, dir) = workspace();
    touch(&dir, ".hidden/views.rs");
    touch(&dir, "src/.turn/mod.rs");
    touch(&dir, "src/.quiet.rs");
    assert_eq!(
        said_of(&inner, ".hidden/views/mod.rs").await,
        "No file at that path, but \".hidden/views.rs\" is there. Read that."
    );
    assert_eq!(
        said_of(&inner, "src/.turn.rs").await,
        "No file at that path, but \"src/.turn/mod.rs\" is there. Read that."
    );
    assert_eq!(
        said_of(&inner, "src/.quiet/mod.rs").await,
        "No file at that path, but \"src/.quiet.rs\" is there. Read that."
    );
    // The name it gives is one a `read` of reads.
    let out = run_read(
        &inner,
        &ChangeRecord::default(),
        ".hidden/views.rs".into(),
        None,
        None,
    )
    .await;
    assert_eq!(out.code, ToolCode::Ok);
}

/// A twin that cannot be read in its place says why, in its own words,
/// after a note that names it.
#[tokio::test]
async fn a_twin_that_cannot_be_read_gives_its_own_error() {
    let (inner, dir) = workspace();
    std::fs::create_dir_all(dir.0.join("src")).unwrap();
    std::fs::write(dir.0.join("src/views.rs"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
    let own = run_read(
        &inner,
        &ChangeRecord::default(),
        "src/views.rs".into(),
        None,
        None,
    )
    .await;
    assert_eq!(own.code, ToolCode::Error, "{own:?}");
    let own_error = own.error.clone().expect("its own error");
    let out = run_read(
        &inner,
        &ChangeRecord::default(),
        "src/views/mod.rs".into(),
        None,
        None,
    )
    .await;
    assert_eq!(out.code, ToolCode::Error);
    assert_eq!(out.summary, own.summary);
    assert_eq!(
        out.error.expect("an error says why"),
        format!(
            "No file at that path; \"src/views.rs\" is that module, and reading it \
                 failed: {own_error}"
        )
    );
}

/// When the note and the twin's error do not fit an error together, the
/// note is dropped and the twin's error is whole.
#[tokio::test]
async fn the_note_is_dropped_before_the_twins_error_is_cut() {
    let (inner, dir) = workspace();
    let folder = ["d".repeat(150), "e".repeat(150)].join("/");
    std::fs::create_dir_all(dir.0.join(&folder)).unwrap();
    std::fs::write(dir.0.join(format!("{folder}/views.rs")), [0xff, 0xfe]).unwrap();
    let own = run_read(
        &inner,
        &ChangeRecord::default(),
        format!("{folder}/views.rs"),
        None,
        None,
    )
    .await;
    let own_error = own.error.expect("its own error");
    let out = run_read(
        &inner,
        &ChangeRecord::default(),
        format!("{folder}/views/mod.rs"),
        None,
        None,
    )
    .await;
    assert_eq!(out.code, ToolCode::Error);
    assert_eq!(out.error.expect("an error says why"), own_error);
}

/// A path too long to leave room for the read's own words is left out of
/// the note: the note is whole, and `data.path` names the file.
#[tokio::test]
async fn a_long_twin_path_keeps_the_note_whole() {
    let (inner, dir) = workspace();
    let folder = "d".repeat(150);
    touch(&dir, &format!("{folder}/views.rs"));
    let out = run_read(
        &inner,
        &ChangeRecord::default(),
        format!("{folder}/views/mod.rs"),
        None,
        None,
    )
    .await;
    assert_eq!(out.code, ToolCode::Ok, "{:?}", out.error);
    assert!(
        out.summary.starts_with(
            "No file at that path; the other file of that module is read in its place. FILE "
        ),
        "{}",
        out.summary
    );
    assert_eq!(
        out.data.expect("the twin").path,
        format!("{folder}/views.rs")
    );
}

#[tokio::test]
async fn a_saved_output_path_is_never_helped() {
    let (inner, dir) = workspace();
    touch(&dir, ".lulu/sessions/s1/tool-cache/run-1-call_1.txt");
    touch(&dir, ".lulu/sessions/s1/transcript.rs");
    assert_eq!(
        said_of(&inner, ".lulu/sessions/s1/tool-cache/run-1-call_2.txt").await,
        "not found"
    );
    assert_eq!(
        said_of(&inner, ".lulu/sessions/s1/transcripts.rs").await,
        "not found"
    );
}

/// An app worktree is `<repo>/.lulu/worktrees/<name>`: the `.lulu` above
/// the workspace root is not the session data the guard keeps clear of.
#[tokio::test]
async fn a_workspace_below_a_lulu_folder_is_helped() {
    let home = TempDir::new();
    let root = home.0.join(".lulu/worktrees/x");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/runtime.rs"), "x\n").unwrap();
    let inner = Arc::new(Inner::unsandboxed(vec![root]));
    read_in_place_of(&inner, "src/runtime/mod.rs", "src/runtime.rs").await;
    // The close names of that layout are not checked: `walk_nofollow`
    // applies the `.gitignore` of `.lulu` above the root, which is `*`.
}

#[cfg(unix)]
#[tokio::test]
async fn a_name_with_a_quote_in_it_is_escaped() {
    let (inner, dir) = workspace();
    touch(&dir, "src/tool\"dispatch.rs");
    assert_eq!(
        said_of(&inner, "src/tool_dispatch.rs").await,
        "No file at that path. Similar names in that folder: \"src/tool\\\"dispatch.rs\"."
    );
}

#[tokio::test]
async fn a_file_that_is_there_is_read_not_named() {
    let (inner, dir) = workspace();
    touch(&dir, "src/runtime.rs");
    touch(&dir, "src/runtime/mod.rs");
    let out = run_read(
        &inner,
        &ChangeRecord::default(),
        "src/runtime/mod.rs".into(),
        None,
        None,
    )
    .await;
    assert_eq!(out.code, ToolCode::Ok);
}
