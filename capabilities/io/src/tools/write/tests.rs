//! The `write` tool: a write that changes nothing, and one whose capture is cut.

use capabilities_core::ToolCode;

use super::*;
use crate::response::MAX_CAPTURE_CHARS;

/// Content the file already holds is an `ok` that says so and changes
/// nothing: the file is not touched (its time stands), there is no diff,
/// and `created` is false. Different content, or a file that is not there,
/// is written as before.
#[tokio::test]
async fn a_write_of_what_the_file_already_holds_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "one\ntwo\n").unwrap();
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    let out = run_write(
        &inner,
        &ChangeRecord::default(),
        "a.txt".into(),
        "one\ntwo\n".into(),
    )
    .await;
    assert_eq!(out.code, ToolCode::Ok);
    assert_eq!(
        out.summary,
        "UNCHANGED a.txt: it already has exactly this content"
    );
    assert!(capabilities_core::is_unchanged_result(&out.to_json()));
    let data = out.data.expect("the data");
    assert!(!data.created && data.before.is_none() && data.after.is_empty());
    assert!(data.unchanged, "the marker the frontends read");
    assert_eq!((data.bytes, data.line_count), (8, 2));
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        before
    );

    let changed = run_write(
        &inner,
        &ChangeRecord::default(),
        "a.txt".into(),
        "one\ntwo".into(),
    )
    .await;
    assert!(
        changed.summary.starts_with("UPDATED a.txt"),
        "{}",
        changed.summary
    );
    let created = run_write(
        &inner,
        &ChangeRecord::default(),
        "b.txt".into(),
        String::new(),
    )
    .await;
    assert!(
        created.summary.starts_with("CREATED b.txt"),
        "{}",
        created.summary
    );
}

#[tokio::test]
async fn a_write_whose_capture_is_cut_is_ok_for_the_model_and_the_write_stands() {
    let dir = tempfile::tempdir().unwrap();
    let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
    let big = "y".repeat(MAX_CAPTURE_CHARS + 10);
    let out = run_write(
        &inner,
        &ChangeRecord::default(),
        "big.txt".into(),
        big.clone(),
    )
    .await;
    assert_eq!(out.code, ToolCode::Ok, "{}", out.summary);
    let data = out.data.expect("a capped write keeps its data");
    assert!(data.truncated);
    assert_eq!(data.bytes, big.len());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("big.txt")).unwrap(),
        big
    );

    let small = run_write(
        &inner,
        &ChangeRecord::default(),
        "small.txt".into(),
        "a\n".into(),
    )
    .await;
    assert_eq!(small.code, ToolCode::Ok);
}
