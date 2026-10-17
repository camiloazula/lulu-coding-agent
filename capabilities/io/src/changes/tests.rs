use super::*;

fn bytes(text: &str) -> Content {
    Content::from_bytes(text.as_bytes().to_vec())
}

fn base_of(record: &ChangeRecord, key: &Path) -> Content {
    record.get(key).expect("tracked").base
}

#[tokio::test]
async fn the_first_write_fixes_the_base_from_what_was_read_else_what_was_on_disk() {
    let record = ChangeRecord::default();
    let read = Path::new("/w/read.txt");
    record.saw(read, b"as read");
    record.saw(read, b"a later read does not replace the first");
    record
        .wrote(read.to_path_buf(), bytes("changed outside"))
        .await;
    assert_eq!(base_of(&record, read), bytes("as read"));

    let unread = Path::new("/w/unread.txt");
    record.wrote(unread.to_path_buf(), bytes("on disk")).await;
    record
        .wrote(unread.to_path_buf(), bytes("after the first write"))
        .await;
    assert_eq!(base_of(&record, unread), bytes("on disk"));
    assert_eq!(record.get(unread).unwrap().writes, 2);

    let created = Path::new("/w/created.txt");
    record.wrote(created.to_path_buf(), Content::Absent).await;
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
        .wrote(
            big.to_path_buf(),
            Content::from_bytes(vec![0; MAX_BASE_BYTES + 1]),
        )
        .await;
    assert_eq!(base_of(&record, big), Content::Unavailable);
    assert_eq!(
        Content::from_bytes(vec![1; MAX_BASE_BYTES]).kept_bytes(),
        MAX_BASE_BYTES
    );
}

#[tokio::test]
async fn the_record_is_saved_and_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let relative = PathBuf::from(".lulu/sessions/s/changes.json");
    let record = ChangeRecord::saved_at(dir.path().to_path_buf(), relative.clone());
    record
        .wrote(
            PathBuf::from("/w/a.txt"),
            Content::Bytes(Arc::new(vec![0, 159, 146, 150])),
        )
        .await;
    record
        .wrote(PathBuf::from("/w/b.txt"), Content::Absent)
        .await;
    record
        .wrote(PathBuf::from("/w/b.txt"), Content::Absent)
        .await;

    let loaded = ChangeRecord::saved_at(dir.path().to_path_buf(), relative);
    let (before, after) = (record.tracked(), loaded.tracked());
    assert_eq!(before.len(), 2);
    for (before, after) in before.iter().zip(&after) {
        assert_eq!(
            (&before.path, &before.base, before.writes),
            (&after.path, &after.base, after.writes)
        );
    }
    assert_eq!(
        base_of(&loaded, Path::new("/w/a.txt")),
        Content::Bytes(Arc::new(vec![0, 159, 146, 150])),
        "bytes that are not text survive"
    );
}

#[test]
fn a_saved_copy_that_cannot_be_used_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    let relative = PathBuf::from("changes.json");
    for text in ["not json", r#"{"version":99,"files":[]}"#] {
        std::fs::write(dir.path().join(&relative), text).unwrap();
        let record = ChangeRecord::saved_at(dir.path().to_path_buf(), relative.clone());
        assert!(record.tracked().is_empty(), "{text}");
    }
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
    std::fs::write(dir.path().join("f.txt"), "x").unwrap();
    assert_eq!(Content::read_now(&dir.path().join("f.txt")), bytes("x"));
    assert_eq!(Content::read_now(&dir.path().join("gone")), Content::Absent);
    assert_eq!(Content::read_now(dir.path()), Content::Unavailable);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("f.txt"), dir.path().join("link")).unwrap();
        assert_eq!(
            Content::read_now(&dir.path().join("link")),
            Content::Unavailable
        );
    }
}
