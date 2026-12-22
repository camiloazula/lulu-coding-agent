//! The index file: when a row is written, opened, damaged, shared and pruned.

use super::*;

/// When the index's row of `id` says its log was read, and the log's
/// modified time it saw, as the database file holds them.
fn read_times(dir: &Path, id: &str) -> (i64, i64) {
    let conn = rusqlite::Connection::open(dir.join(index::INDEX_FILE)).unwrap();
    conn.query_row(
        "SELECT indexed_at_ns, log_mtime_ns FROM sessions WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .unwrap()
}

/// A save followed by many lists, pinned lists and metas inside the clock
/// grain (an app refreshing its sidebar): each reads the fresh row's tail
/// again, and none writes it. The first sync past the window writes it once;
/// the ones after skip it.
#[tokio::test]
async fn a_fresh_row_read_again_to_no_change_is_not_written() {
    let (sessions, store) = saved_store(&[]).await;
    store.index.set_grain(HOUR_NS);
    let dir = sessions.path();
    store.list(1).await;
    save(&store, "one", &[Message::user("one")]).await;
    let (read_at, mtime) = read_times(dir, "one");
    let written = store.index.written();
    let (full, tail) = store.index.reads();
    for _ in 0..6 {
        assert_eq!(ids(store.list(10).await), ["one"]);
        assert!(store.pinned().await.is_empty());
        let meta = store.meta("one").await.unwrap();
        assert_eq!((meta.title.as_deref(), meta.turns), (Some("one"), 1));
    }
    assert_eq!(store.index.written(), written, "no row written");
    assert_eq!(read_times(dir, "one").0, read_at, "the read time kept");
    let (full_now, tail_now) = store.index.reads();
    assert_eq!(full_now, full, "nothing read whole");
    assert_eq!(tail_now, tail + 18, "each sync read the tail again");

    // The window ends just after the row's read time, and that time passes.
    store
        .index
        .set_grain((read_at - mtime).saturating_add(1).max(1));
    tokio::time::sleep(Duration::from_millis(5)).await;
    assert_eq!(ids(store.list(10).await), ["one"]);
    assert_eq!(store.index.written(), written + 1, "written once");
    assert!(
        read_times(dir, "one").0 > read_at,
        "with the later read time"
    );
    let reads = store.index.reads();
    store.list(10).await;
    store.pinned().await;
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("one")
    );
    assert_eq!(store.index.written(), written + 1, "then never again");
    assert_eq!(store.index.reads(), reads, "and not read");
}

/// What is appended to a fresh row's log inside the clock grain is still
/// read, by a list and by a meta, and written; the read after it that finds
/// nothing new is not.
#[tokio::test]
async fn an_append_inside_the_grain_is_still_read_and_written() {
    let (sessions, store) = saved_store(&[]).await;
    store.index.set_grain(HOUR_NS);
    let dir = sessions.path();
    store.list(1).await;
    save(&store, "one", &[Message::user("one")]).await;
    store.list(10).await;
    let written = store.index.written();

    // Appended behind the store's back: no note.
    append_raw(dir, "one", &format!("{}\n", mark("title", r#""listed""#)));
    let listed = store.list(10).await;
    assert_eq!(listed[0].title.as_deref(), Some("listed"));
    assert_eq!(store.index.written(), written + 1);
    assert_eq!(covered(dir, "one").0, log_bytes(dir, "one").len() as u64);
    store.list(10).await;
    assert_eq!(
        store.index.written(),
        written + 1,
        "nothing new: not written"
    );

    append_raw(dir, "one", &format!("{}\n", mark("pinned", "3")));
    let meta = store.meta("one").await.unwrap();
    assert_eq!(meta.pinned, Some(3));
    assert_eq!(store.index.written(), written + 2);
    assert_eq!(ids(store.pinned().await), ["one"]);
    assert_eq!(
        store.index.written(),
        written + 2,
        "nothing new: not written"
    );
    assert_same(dir, &store, &["one"]).await;
}

/// A fresh row read again to no change, and so not written, is still not
/// trusted: a change of the same length behind the very modified time its
/// row saw (a coarse clock hiding it) is still read at the next sync.
#[tokio::test]
async fn a_row_not_written_stays_untrusted() {
    let (sessions, store) = saved_store(&[]).await;
    store.index.set_grain(HOUR_NS);
    let dir = sessions.path();
    let lines = |at: &str| {
        [
            head("one", at),
            messages(at, 0, &[message("user", "the same tail")]),
        ]
    };
    write_log(dir, "one", &lines("2026-12-01T00:00:00Z"));
    let seen = std::fs::metadata(dir.join("one.jsonl"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(store.list(10).await[0].timestamp, "2026-12-01T00:00:00Z");
    let written = store.index.written();
    store.list(10).await;
    assert_eq!(store.index.written(), written, "read again, not written");

    // Written over in place, at the same length, inside the head fence, the
    // modified time put back.
    write_log(dir, "one", &lines("2026-11-01T00:00:00Z"));
    set_mtime(dir, "one", seen);
    assert_eq!(
        store.list(10).await[0].timestamp,
        "2026-11-01T00:00:00Z",
        "the row left unwritten is not trusted"
    );
    assert_eq!(store.index.written(), written + 1);
}

/// A save never opens the index: a list does.
#[tokio::test]
async fn a_save_never_opens_the_index() {
    let (sessions, store) = saved_store(&["one"]).await;
    assert_eq!(store.index.opens(), 0);
    assert!(!sessions.path().join(index::INDEX_FILE).exists());
    assert_eq!(ids(store.list(10).await), ["one"]);
    assert_eq!(store.index.opens(), 1);
}

/// An index moved or removed while it is open is not written on: the next
/// list opens a new one at the path.
// Windows lets no one move or remove a file SQLite holds open.
#[cfg(unix)]
#[tokio::test]
async fn a_moved_index_is_opened_again() {
    let (sessions, store) = saved_store(&["one"]).await;
    let dir = sessions.path();
    store.list(10).await;
    assert_eq!(store.index.opens(), 1);
    for suffix in ["", "-wal", "-shm"] {
        let from = dir.join(format!("index.sqlite{suffix}"));
        if from.exists() {
            std::fs::rename(&from, dir.join(format!("moved{suffix}"))).unwrap();
        }
    }
    save(&store, "two", &[Message::user("two")]).await;
    assert_eq!(ids(store.list(10).await), ["two", "one"]);
    assert_eq!(store.index.opens(), 2, "opened again");
    assert!(dir.join(index::INDEX_FILE).exists());
    let conn = rusqlite::Connection::open(dir.join(index::INDEX_FILE)).unwrap();
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 2);
}

/// A save never waits on the index: while another use holds it (a list
/// rebuilding it), a save, a name and a pin return at once, and the next
/// list catches up.
#[tokio::test]
async fn a_save_never_waits_on_the_index() {
    let (_sessions, store) = saved_store(&["one"]).await;
    let held = store.index.hold();
    let quick = Duration::from_secs(1);
    tokio::time::timeout(quick, save(&store, "two", &[Message::user("two")]))
        .await
        .expect("the save did not wait");
    tokio::time::timeout(quick, store.set_title("two", "named"))
        .await
        .expect("the name did not wait")
        .unwrap();
    tokio::time::timeout(quick, store.set_pinned("two", true))
        .await
        .expect("the pin did not wait")
        .unwrap();
    drop(held);
    let listed = store.list(10).await;
    assert_eq!(ids(listed.clone()), ["two", "one"]);
    assert_eq!(listed[0].title.as_deref(), Some("named"));
    assert_eq!(ids(store.pinned().await), ["two"]);
}

/// A save's note takes the index when a thread panicked while it held it, as
/// it takes a free one: the row is written at once.
#[tokio::test]
async fn a_save_takes_an_index_left_poisoned() {
    let (_sessions, store) = saved_store(&["one"]).await;
    store.list(10).await;
    std::thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let _held = store.index.hold();
            std::panic::resume_unwind(Box::new("the holder fails"));
        });
        assert!(holder.join().is_err(), "the holder panicked");
    });
    let written = store.index.written();
    save(&store, "two", &[Message::user("two")]).await;
    assert!(store.index.written() > written, "the note wrote the row");
    assert_eq!(ids(store.list(10).await), ["two", "one"]);
}

/// A last line still being written is not taken until it is whole.
#[tokio::test]
async fn a_partial_last_line_is_read_once_it_is_complete() {
    let (sessions, store) = saved_store(&["one"]).await;
    let dir = sessions.path();
    assert!(store.meta("one").await.unwrap().title.is_some());
    let before = covered(dir, "one").0;
    append_raw(
        dir,
        "one",
        r#"{"type":"title","at":"2026-12-02T00:00:00Z","title":"half"#,
    );
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("one")
    );
    assert_eq!(
        covered(dir, "one").0,
        before,
        "the partial line is not taken"
    );
    append_raw(dir, "one", "way\"}\n");
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("halfway")
    );
    assert_eq!(covered(dir, "one").0, log_bytes(dir, "one").len() as u64);
    assert_same(dir, &store, &["one"]).await;
}

/// Logs another process saved or deleted without telling this index show up
/// and drop out at the next list.
#[tokio::test]
async fn logs_added_and_removed_elsewhere_show_up_and_drop_out() {
    let (sessions, store) = saved_store(&["old", "kept"]).await;
    let dir = sessions.path();
    assert_eq!(ids(store.list(10).await), ["kept", "old"]);
    let other = SessionStore::without_index(dir.to_path_buf());
    tokio::time::sleep(Duration::from_millis(5)).await;
    save(&other, "new", &[Message::user("new")]).await;
    other.delete("old", None).await.unwrap();
    assert_eq!(ids(store.list(10).await), ["new", "kept"]);
    assert!(store.meta("old").await.is_none());
    other.set_pinned("new", true).await.unwrap();
    assert_eq!(ids(store.pinned().await), ["new"]);
    std::fs::remove_file(dir.join("new.jsonl")).unwrap();
    assert!(store.meta("new").await.is_none());
    assert!(store.pinned().await.is_empty());
    assert_eq!(ids(store.list(10).await), ["kept"]);
}

/// An index file that is not a database is put aside and rebuilt; the list
/// is right all along.
#[tokio::test]
async fn a_damaged_index_is_put_aside_and_rebuilt() {
    let sessions = tempfile::TempDir::new().unwrap();
    let dir = sessions.path();
    let writer = SessionStore::without_index(dir.to_path_buf());
    save(&writer, "one", &[Message::user("one")]).await;
    std::fs::write(
        dir.join(index::INDEX_FILE),
        b"this is not a database at all",
    )
    .unwrap();
    // An older set put aside before: only the newest set is kept.
    for suffix in ["", "-wal"] {
        std::fs::write(
            dir.join(format!("index.sqlite.corrupt-20200101T000000.000Z{suffix}")),
            "",
        )
        .unwrap();
    }
    let store = SessionStore::new(dir.to_path_buf());
    assert_eq!(ids(store.list(10).await), ["one"]);
    let aside: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("index.sqlite.corrupt-"))
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert!(!aside[0].contains("2020"), "{aside:?}");
    let conn = rusqlite::Connection::open(dir.join(index::INDEX_FILE)).unwrap();
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 1, "rebuilt from the logs");
    save(&store, "two", &[Message::user("two")]).await;
    assert_eq!(store.list(10).await.len(), 2);
}

/// An index a newer build wrote is left as it is; this store replays.
#[tokio::test]
async fn a_newer_index_is_left_untouched() {
    let sessions = tempfile::TempDir::new().unwrap();
    let dir = sessions.path();
    let path = dir.join(index::INDEX_FILE);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE future (x); PRAGMA user_version = 99;")
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let store = SessionStore::new(dir.to_path_buf());
    save(&store, "one", &[Message::user("one")]).await;
    store.set_pinned("one", true).await.unwrap();
    assert_eq!(ids(store.list(10).await), ["one"]);
    assert_eq!(ids(store.pinned().await), ["one"]);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!dir.join("index.sqlite-wal").exists());
    assert_eq!(store.index.opens(), 1, "left off once found newer");
}

/// An index of this version whose table is not the one this build makes (a
/// column missing) is dropped and made again.
#[tokio::test]
async fn an_index_of_the_wrong_shape_is_rebuilt() {
    let (sessions, writer) = saved_store(&["one", "two"]).await;
    writer.list(10).await;
    drop(writer);
    let dir = sessions.path();
    let path = dir.join(index::INDEX_FILE);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("ALTER TABLE sessions DROP COLUMN head;")
            .unwrap();
    }
    let store = SessionStore::new(dir.to_path_buf());
    assert_eq!(ids(store.list(10).await), ["two", "one"]);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let has_head: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('sessions') WHERE name = 'head'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(has_head, 1, "made again whole");
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 2, "and filled from the logs");
}

/// An index that cannot be written (a directory in its place, or a
/// read-only file) fails no save, lists stay right, and it is not tried
/// again by every call.
#[tokio::test]
async fn an_unusable_index_fails_no_save() {
    let sessions = tempfile::TempDir::new().unwrap();
    let dir = sessions.path();
    std::fs::create_dir(dir.join(index::INDEX_FILE)).unwrap();
    let store = SessionStore::new(dir.to_path_buf());
    save(&store, "one", &[Message::user("one")]).await;
    store.set_title("one", "named").await.unwrap();
    assert_eq!(ids(store.list(10).await), ["one"]);
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("named")
    );
    assert!(store.delete("one", None).await.unwrap().is_some());
    assert!(store.list(10).await.is_empty());
    assert_eq!(store.index.opens(), 1, "off for this process");
}

#[cfg(unix)]
#[tokio::test]
async fn a_read_only_index_fails_no_save() {
    use std::os::unix::fs::PermissionsExt;
    let (sessions, store) = saved_store(&["one"]).await;
    let dir = sessions.path();
    store.list(10).await;
    drop(store);
    let path = dir.join(index::INDEX_FILE);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    let store = SessionStore::new(dir.to_path_buf());
    save(&store, "two", &[Message::user("two")]).await;
    store.set_pinned("two", true).await.unwrap();
    assert_eq!(ids(store.list(10).await), ["two", "one"]);
    assert_eq!(ids(store.pinned().await), ["two"]);
    assert!(store.meta("two").await.unwrap().pinned.is_some());
    assert_eq!(store.index.opens(), 1, "off for this process");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o400, "only group and other bits are taken away");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

/// An index file left readable by others is made owner-only at the next
/// open.
#[cfg(unix)]
#[tokio::test]
async fn an_open_index_is_tightened_to_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let (sessions, store) = saved_store(&["one"]).await;
    let dir = sessions.path();
    store.list(10).await;
    drop(store);
    let path = dir.join(index::INDEX_FILE);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let store = SessionStore::new(dir.to_path_buf());
    assert_eq!(ids(store.list(10).await), ["one"]);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

/// Two stores (two processes) saving and listing at once: every save lands,
/// and both end up listing the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_stores_saving_and_listing_at_once_agree() {
    let (sessions, first) = saved_store(&[]).await;
    let dir = sessions.path().to_path_buf();
    let second = SessionStore::new(dir.clone());
    let run = |store: SessionStore, who: &'static str| {
        tokio::spawn(async move {
            for n in 0..20 {
                let id = format!("{who}-{n}");
                let mut writer = Writer::of(&store, &id).await;
                writer.save(&[Message::user(id.clone())]).await;
                writer
                    .save(&[Message::user(id.clone()), Message::assistant_text("ok")])
                    .await;
                assert!(store.list(100).await.iter().any(|meta| meta.id == id));
                if n % 5 == 0 {
                    store.set_pinned(&id, true).await.unwrap();
                }
            }
        })
    };
    let (run_a, run_b) = (run(first.clone(), "a"), run(second.clone(), "b"));
    run_a.await.unwrap();
    run_b.await.unwrap();
    let listed = first.list(100).await;
    assert_eq!(listed.len(), 40);
    assert_eq!(second.list(100).await, listed);
    assert_eq!(first.pinned().await.len(), 8);
    assert_eq!(second.pinned().await, first.pinned().await);
    assert_eq!(
        SessionStore::without_index(dir).list(100).await,
        listed,
        "and a replay says the same"
    );
}

/// Past the cap, the prune removes the oldest saves, not the oldest
/// modified logs, and keeps a pinned and a held session; it never touches
/// the index's files. A store without the index ranks the same.
#[tokio::test]
async fn the_prune_follows_the_last_save_and_keeps_pinned_and_held() {
    for indexed in [true, false] {
        let sessions = tempfile::TempDir::new().unwrap();
        let dir = sessions.path();
        let base = chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z").unwrap();
        let now = SystemTime::now();
        let total = 503;
        for n in 0..total {
            let id = format!("s{n:03}");
            let at = (base + chrono::Duration::seconds(n)).to_rfc3339();
            let mut lines = vec![head(&id, &at), messages(&at, 0, &[message("user", &id)])];
            if n == 0 {
                lines.push(mark("pinned", "1"));
            }
            write_log(dir, &id, &lines);
            // The oldest save is the newest modified.
            let modified = now - Duration::from_secs(n as u64 * 10);
            std::fs::File::options()
                .write(true)
                .open(dir.join(format!("{id}.jsonl")))
                .unwrap()
                .set_modified(modified)
                .unwrap();
        }
        let store = if indexed {
            SessionStore::new(dir.to_path_buf())
        } else {
            SessionStore::without_index(dir.to_path_buf())
        };
        // The index's files, and one put aside: never pruned.
        store.list(1).await;
        std::fs::write(dir.join("index.sqlite.corrupt-1"), "").unwrap();
        let held = store.lock("s001").await.unwrap().unwrap();
        let removed = store.prune().await;
        assert_eq!(
            removed
                .iter()
                .map(|removed_meta| removed_meta.id.as_str())
                .collect::<Vec<_>>(),
            ["s002"],
            "indexed: {indexed}"
        );
        assert_eq!(removed[0].cwd.as_deref(), Some("/c"));
        for kept in ["s000", "s001", "s500", "s501", "s502"] {
            assert!(store.contains(kept), "{kept} (indexed: {indexed})");
        }
        assert!(dir.join("index.sqlite.corrupt-1").exists());
        if indexed {
            assert!(
                store.index.reads().0 >= total as usize,
                "ranked by the index"
            );
            assert!(dir.join(index::INDEX_FILE).exists());
            assert_eq!(store.list(1000).await.len(), total as usize - 1);
        }
        drop(held);
    }
}

/// The index is owner-only.
#[cfg(unix)]
#[tokio::test]
async fn the_index_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let (sessions, store) = saved_store(&["one"]).await;
    store.list(10).await;
    for name in ["index.sqlite", "index.sqlite-wal", "index.sqlite-shm"] {
        let path = sessions.path().join(name);
        if name == "index.sqlite" || path.exists() {
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{name}");
        }
    }
}
