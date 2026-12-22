use super::store::is_digest;
use super::*;
use capabilities_core::workspace_fs::slash_spelled;

fn bytes(text: &str) -> Content {
    Content::from_bytes(text.as_bytes().to_vec())
}

fn base_of(record: &ChangeRecord, key: &Path) -> Content {
    let tracked = record.get(key).expect("tracked");
    record.base_content(&tracked.base)
}

/// The record of a write of `text` to `key`: begun, then settled.
async fn write(record: &ChangeRecord, key: &str, before: Content, text: &str) {
    let key = Path::new(key);
    record.begin(key, before).await;
    record.settle(key, Seen::of_bytes(text.as_bytes())).await;
}

#[tokio::test]
async fn the_first_write_fixes_the_base_from_what_was_read_else_what_was_on_disk() {
    let record = ChangeRecord::default();
    let read = Path::new("/w/read.txt");
    record.saw(read, b"as read");
    record.saw(read, b"a later read does not replace the first");
    write(&record, "/w/read.txt", bytes("changed outside"), "new").await;
    assert_eq!(base_of(&record, read), bytes("as read"));

    let unread = Path::new("/w/unread.txt");
    write(&record, "/w/unread.txt", bytes("on disk"), "one").await;
    write(&record, "/w/unread.txt", bytes("one"), "two").await;
    assert_eq!(base_of(&record, unread), bytes("on disk"));
    assert_eq!(record.get(unread).unwrap().writes, 2);

    let created = Path::new("/w/created.txt");
    write(&record, "/w/created.txt", Content::Absent, "x").await;
    assert_eq!(base_of(&record, created), Content::Absent);

    // A read after the file is tracked, and a read of a file never written,
    // change nothing in the record.
    record.saw(unread, b"ignored");
    record.saw(Path::new("/w/only-read.txt"), b"x");
    assert_eq!(record.tracked().len(), 3);
}

#[tokio::test]
async fn a_base_over_the_cap_is_listed_without_its_content() {
    let record = ChangeRecord::default();
    let big = Path::new("/w/big.bin");
    record.saw(big, &vec![0; MAX_BASE_BYTES + 1]);
    record
        .begin(big, Content::from_bytes(vec![0; MAX_BASE_BYTES + 1]))
        .await;
    assert_eq!(record.get(big).unwrap().base, RecordedBase::Unavailable);
    assert_eq!(
        Content::from_bytes(vec![1; MAX_BASE_BYTES]).kept_bytes(),
        MAX_BASE_BYTES
    );
}

#[tokio::test]
async fn the_status_count_comes_from_the_record_alone() {
    let record = ChangeRecord::default();
    write(&record, "/w/m.txt", bytes("a"), "b").await;
    write(&record, "/w/a.txt", Content::Absent, "x").await;
    // Put back: the base again.
    write(&record, "/w/same.txt", bytes("s"), "t").await;
    record
        .settle(Path::new("/w/same.txt"), Seen::of_bytes(b"s"))
        .await;
    // Created, then removed.
    write(&record, "/w/gone.txt", Content::Absent, "x").await;
    record.settle(Path::new("/w/gone.txt"), Seen::Absent).await;
    // Removed.
    record.begin(Path::new("/w/d.txt"), bytes("d")).await;
    record.settle(Path::new("/w/d.txt"), Seen::Absent).await;
    // A write cut short is claimed: it may have changed the file.
    record.begin(Path::new("/w/cut.txt"), bytes("c")).await;

    let mut kinds = record.recorded_kinds();
    kinds.sort_by_key(|kind| kind.letter());
    assert_eq!(
        kinds,
        [
            ChangeKind::Added,
            ChangeKind::Deleted,
            ChangeKind::Modified,
            ChangeKind::Modified
        ]
    );
}

#[tokio::test]
async fn a_first_write_that_fails_leaves_no_trace_and_a_later_one_restores_what_was_known() {
    let dir = tempfile::tempdir().unwrap();
    let record = ChangeRecord::saved_at(dir.path().to_path_buf(), "changes".into());
    let key = dir.path().join("a.txt");

    let began = record.begin(&key, bytes("one")).await;
    record.undo(&key, began).await;
    assert!(record.get(&key).is_none(), "the file was never touched");
    let reloaded = ChangeRecord::saved_at(dir.path().to_path_buf(), "changes".into());
    assert!(reloaded.get(&key).is_none(), "nor is it in the saved copy");

    write(&record, key.to_str().unwrap(), bytes("one"), "two").await;
    let began = record.begin(&key, bytes("two")).await;
    record.undo(&key, began).await;
    assert_eq!(record.recorded_kinds(), [ChangeKind::Modified]);
    assert_eq!(record.get(&key).unwrap().writes, 2);
}

#[tokio::test]
async fn the_record_is_saved_as_a_journal_and_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let saved = PathBuf::from(".lulu/sessions/s/changes");
    let record = ChangeRecord::saved_at(dir.path().to_path_buf(), saved.clone());
    let (file_a, file_b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    let binary = Arc::new(vec![0, 159, 146, 150]);
    write(
        &record,
        file_a.to_str().unwrap(),
        Content::Bytes(binary.clone()),
        "new",
    )
    .await;
    write(&record, file_b.to_str().unwrap(), Content::Absent, "x").await;
    write(&record, file_b.to_str().unwrap(), Content::Absent, "y").await;

    let loaded = ChangeRecord::saved_at(dir.path().to_path_buf(), saved.clone());
    let (before, after) = (record.tracked(), loaded.tracked());
    assert_eq!(before.len(), 2);
    for (before, after) in before.iter().zip(&after) {
        assert_eq!(
            (&before.path, &before.base, before.writes),
            (&after.path, &after.base, after.writes)
        );
    }
    assert_eq!(
        base_of(&loaded, &file_a),
        Content::Bytes(binary),
        "bytes that are not text survive, read back from their own file"
    );
    assert_eq!(loaded.recorded_kinds(), record.recorded_kinds());

    // One small line per step, and a base is written once: three writes of
    // two files add six lines and one content file.
    let folder = dir.path().join(&saved);
    let index = std::fs::read_to_string(folder.join(INDEX_FILE)).unwrap();
    assert_eq!(index.lines().count(), 6, "{index}");
    let contents = std::fs::read_dir(&folder)
        .unwrap()
        .filter(|entry| is_digest(&entry.as_ref().unwrap().file_name().to_string_lossy()))
        .count();
    assert_eq!(contents, 1);
}

#[test]
fn a_saved_copy_that_cannot_be_used_is_skipped_line_by_line() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("changes");
    std::fs::create_dir_all(&folder).unwrap();
    let inside = dir.path().join("ok.txt");
    let digest = "a".repeat(64);
    // Outside the workspace and absolute: a drive on Windows.
    let secret = if cfg!(windows) {
        "C:/etc/passwd"
    } else {
        "/etc/passwd"
    };
    let lines = [
        "not json".to_string(),
        // A path outside the workspace, such as a forged entry for a secret.
        format!(r#"{{"op":"begin","path":"{secret}","base":"absent"}}"#),
        format!(r#"{{"op":"begin","path":"{secret}","base":null}}"#),
        // Not a path under a root, not normalised, not absolute.
        format!(
            r#"{{"op":"begin","path":"{}/../escape","base":"absent"}}"#,
            slash_spelled(dir.path())
        ),
        r#"{"op":"begin","path":"relative.txt","base":"absent"}"#.to_string(),
        // A digest that is not one (it would name another file).
        format!(
            r#"{{"op":"begin","path":"{}","base":{{"blob":{{"sha":"../../x","len":1}}}}}}"#,
            slash_spelled(&inside)
        ),
        // Good.
        format!(
            r#"{{"op":"begin","path":"{}","base":{{"blob":{{"sha":"{digest}","len":1}}}}}}"#,
            slash_spelled(&inside)
        ),
        format!(
            r#"{{"op":"settle","path":"{}","seen":{{"sha":"{digest}"}}}}"#,
            slash_spelled(&inside)
        ),
        // A settle for a path the record does not know.
        format!(
            r#"{{"op":"settle","path":"{}/unknown.txt","seen":"absent"}}"#,
            slash_spelled(dir.path())
        ),
    ];
    std::fs::write(folder.join(INDEX_FILE), lines.join("\n")).unwrap();

    let record = ChangeRecord::saved_at(dir.path().to_path_buf(), "changes".into());
    let tracked = record.tracked();
    assert_eq!(tracked.len(), 1, "{tracked:?}");
    assert_eq!(tracked[0].path, inside);
    // Its content file is missing, so the base cannot be brought back.
    assert_eq!(record.base_content(&tracked[0].base), Content::Unavailable);
}

#[test]
fn a_content_file_that_does_not_match_its_digest_is_not_used() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("changes");
    std::fs::create_dir_all(&folder).unwrap();
    let store = Store {
        workspace: dir.path().to_path_buf(),
        dir: "changes".into(),
        roots: vec![dir.path().to_path_buf()],
    };
    let sha = sha256_hex(b"real");
    std::fs::write(folder.join(&sha), b"forged").unwrap();
    assert!(store.read_blob(&sha).is_none());
    std::fs::write(folder.join(&sha), b"real").unwrap();
    assert_eq!(store.read_blob(&sha).unwrap().as_slice(), b"real");
}

#[test]
fn kinds_and_line_counts_compare_a_file_with_its_base() {
    let (one, two) = (bytes("a\nb\n"), bytes("a\nB\nc\n"));
    assert_eq!(kind_of(&one, &one), None);
    assert_eq!(kind_of(&one, &two), Some(ChangeKind::Modified));
    assert_eq!(kind_of(&Content::Absent, &Content::Absent), None);
    assert_eq!(kind_of(&Content::Absent, &one), Some(ChangeKind::Added));
    assert_eq!(kind_of(&one, &Content::Absent), Some(ChangeKind::Deleted));
    assert_eq!(
        kind_of(&Content::Unavailable, &one),
        Some(ChangeKind::Modified),
        "a base that was not kept cannot show the file unchanged"
    );
    assert_eq!(line_counts(&one, &two), (2, 1));
    assert_eq!(line_counts(&Content::Absent, &two), (3, 0));
    assert_eq!(line_counts(&one, &Content::Absent), (0, 2));
    assert_eq!(line_counts(&Content::Unavailable, &two), (0, 0));
}

#[test]
fn what_is_on_disk_is_read_without_following_a_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let roots = vec![dir.path().to_path_buf()];
    std::fs::write(dir.path().join("f.txt"), "x").unwrap();
    assert_eq!(
        Content::read_now(&roots, &dir.path().join("f.txt")),
        bytes("x")
    );
    assert_eq!(
        Content::read_now(&roots, &dir.path().join("gone")),
        Content::Absent
    );
    assert_eq!(Content::read_now(&roots, dir.path()), Content::Unavailable);
    // A path outside the workspace is read: only a write the gate allowed
    // tracks one, and a saved line naming one is dropped on load
    // (`a_saved_copy_that_cannot_be_used_is_skipped_line_by_line`).
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("notes"), "s").unwrap();
    assert_eq!(
        Content::read_now(&roots, &outside.path().join("notes")),
        bytes("s")
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("f.txt"), dir.path().join("link")).unwrap();
        assert_eq!(
            Content::read_now(&roots, &dir.path().join("link")),
            Content::Unavailable
        );
    }
}

#[tokio::test]
async fn a_saved_sessions_paths_are_read_without_an_agent() {
    let dir = tempfile::tempdir().unwrap();
    let record = ChangeRecord::saved_at(dir.path().to_path_buf(), "changes".into());
    let (file_b, file_a, gone) = (
        dir.path().join("b.txt"),
        dir.path().join("src").join("a.rs"),
        dir.path().join("gone.txt"),
    );
    write(&record, file_b.to_str().unwrap(), bytes("one"), "two").await;
    write(
        &record,
        file_a.to_str().unwrap(),
        Content::Absent,
        "fn a() {}",
    )
    .await;
    let began = record.begin(&gone, bytes("x")).await;
    record.undo(&gone, began).await;

    assert_eq!(
        recorded_paths(dir.path(), Path::new("changes")),
        [PathBuf::from("b.txt"), PathBuf::from("src").join("a.rs")],
        "sorted, relative, and a write that failed before it changed anything is not there"
    );
    assert!(
        recorded_paths(dir.path(), Path::new("nothing-here")).is_empty(),
        "a session with no record has no paths"
    );
}
