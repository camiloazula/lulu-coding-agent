//! The index (`index.sqlite`): it says what replaying the logs says, reads
//! only what a log grew by, and never stands in the way of a save.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;

/// A message object as the log holds it.
fn msg(role: &str, text: &str) -> String {
    serde_json::json!({ "role": role, "parts": [{ "type": "text", "content": text }] }).to_string()
}

fn head(id: &str, at: &str) -> String {
    format!(
        r#"{{"type":"session","version":1,"id":"{id}","at":"{at}","cwd":"/w/{id}","model":"m"}}"#
    )
}

fn messages(at: &str, from: usize, items: &[String]) -> String {
    format!(
        r#"{{"type":"messages","at":"{at}","from":{from},"model":"m2","cwd":"/c","messages":[{}]}}"#,
        items.join(",")
    )
}

fn history(at: &str, items: &[String]) -> String {
    format!(
        r#"{{"type":"history","at":"{at}","messages":[{}]}}"#,
        items.join(",")
    )
}

fn mark(kind: &str, value: &str) -> String {
    format!(r#"{{"type":"{kind}","at":"2026-12-02T00:00:00Z","{kind}":{value}}}"#)
}

/// Write the log of `id` as `lines`, each ended by a newline.
fn write_log(dir: &Path, id: &str, lines: &[String]) {
    let mut text = lines.join("\n");
    text.push('\n');
    std::fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
}

/// Append `text` to the log of `id` as it is (no newline added), in place.
fn append_raw(dir: &Path, id: &str, text: &str) {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(dir.join(format!("{id}.jsonl")))
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

/// What the index's row of `id` says it covers: `indexed_to` and `fence`.
fn covered(dir: &Path, id: &str) -> (u64, Vec<u8>) {
    let conn = rusqlite::Connection::open(dir.join(index::INDEX_FILE)).unwrap();
    conn.query_row(
        "SELECT indexed_to, fence FROM sessions WHERE id = ?1",
        [id],
        |row| Ok((row.get::<_, i64>(0)? as u64, row.get(1)?)),
    )
    .unwrap()
}

fn log_bytes(dir: &Path, id: &str) -> Vec<u8> {
    std::fs::read(dir.join(format!("{id}.jsonl"))).unwrap()
}

/// Set the modified time of the log of `id`.
fn set_mtime(dir: &Path, id: &str, at: SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(dir.join(format!("{id}.jsonl")))
        .unwrap()
        .set_modified(at)
        .unwrap();
}

/// What a listing says of the log at `path` with no summary at all: the
/// whole file replayed into its messages, the turns and the
/// first-line title read from them.
fn plainly(path: &Path) -> Option<SessionMeta> {
    let content = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
    let stem = path.file_stem()?.to_str()?;
    let replayed = log::replay::<serde_json::Value>(stem, &content);
    let head = replayed.head.as_ref()?;
    let users: Vec<&serde_json::Value> = replayed
        .messages
        .iter()
        .filter(|message| message["role"] == "user")
        .collect();
    let first_line = users
        .first()
        .and_then(|message| {
            message["parts"]
                .as_array()?
                .iter()
                .find(|part| part["type"] == "text")?["content"]
                .as_str()
        })
        .and_then(|text| {
            let text = text
                .split("\n\nContext for this request:")
                .next()
                .unwrap_or(text);
            let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
            let mut title: String = line.chars().take(TITLE_MAX).collect();
            if line.chars().count() > TITLE_MAX {
                title.push('…');
            }
            Some(title)
        });
    Some(SessionMeta {
        id: head.id.clone(),
        timestamp: replayed.saved_at.clone().unwrap_or_default(),
        model: replayed.model.clone(),
        cwd: replayed.cwd.clone(),
        turns: users.len(),
        title: replayed
            .title
            .as_deref()
            .and_then(tidy_title)
            .or(first_line),
        archived: replayed.archived,
        pinned: replayed.pinned,
    })
}

const TITLE_MAX: usize = capabilities_core::TITLE_MAX_CHARS;

/// Every log in `dir` listed plainly, in the list's order: the last save newest
/// first (one whose time does not read last), a tie by id.
fn plain_list(dir: &Path) -> Vec<SessionMeta> {
    let mut metas: Vec<SessionMeta> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension()? == "jsonl").then_some(path)
        })
        .filter_map(|path| plainly(&path))
        .collect();
    let saved = |meta: &SessionMeta| chrono::DateTime::parse_from_rfc3339(&meta.timestamp).ok();
    metas.sort_by(|a, b| saved(b).cmp(&saved(a)).then(a.id.cmp(&b.id)));
    metas
}

/// The index, a replay of the logs through the store's own fallback, and a
/// plain replay of every message say the same about every session.
async fn assert_same(dir: &Path, indexed: &SessionStore, ids: &[&str]) {
    let replayed = SessionStore::without_index(dir.to_path_buf());
    for limit in [1, 3, 7, 100] {
        assert_eq!(
            indexed.list(limit).await,
            replayed.list(limit).await,
            "list({limit})"
        );
    }
    let plain = plain_list(dir);
    assert_eq!(indexed.list(1000).await, plain, "a plain replay's list");
    assert_eq!(indexed.pinned().await, replayed.pinned().await, "pinned");
    let mut plain_pins: Vec<SessionMeta> = plain
        .into_iter()
        .filter(|meta| meta.pinned.is_some())
        .collect();
    plain_pins.sort_by(|a, b| (a.pinned, &a.id).cmp(&(b.pinned, &b.id)));
    assert_eq!(indexed.pinned().await, plain_pins, "a plain replay's pins");
    for id in ids.iter().chain(&["missing"]) {
        let meta = indexed.meta(id).await;
        assert_eq!(meta, replayed.meta(id).await, "meta({id})");
        assert_eq!(
            meta,
            plainly(&dir.join(format!("{id}.jsonl"))),
            "plain meta({id})"
        );
    }
}

/// A corpus of every shape a log takes: the index says what replaying it
/// says, before and after each log grows (read on from the row), and with
/// lines a crash or a hand left.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
async fn the_index_and_a_replay_agree_over_every_kind_of_log() {
    let (sessions, store) = saved_store(&[]).await;
    let dir = sessions.path();
    let long = "a very long first line that goes on and on past what a list row can hold, and then some more";
    let corpus: Vec<(&str, Vec<String>)> = vec![
        (
            "plain",
            vec![
                head("plain", "2026-12-01T00:00:00Z"),
                messages(
                    "2026-12-01T00:00:01Z",
                    0,
                    &[msg("user", "hello"), msg("assistant", "hi")],
                ),
            ],
        ),
        (
            "replaced",
            vec![
                head("replaced", "2026-12-01T00:00:02Z"),
                messages("2026-12-01T00:00:03Z", 0, &[msg("user", "first")]),
                // From 0: the first user message is replaced, and the title
                // with it.
                messages(
                    "2026-12-01T00:00:04Z",
                    0,
                    &[msg("assistant", "x"), msg("user", "second")],
                ),
            ],
        ),
        (
            "cut",
            vec![
                head("cut", "2026-12-01T00:00:05Z"),
                messages(
                    "2026-12-01T00:00:06Z",
                    0,
                    &[msg("assistant", "a"), msg("user", "kept?")],
                ),
                messages("2026-12-01T00:00:07Z", 1, &[msg("user", "new")]),
            ],
        ),
        (
            "compacted",
            vec![
                head("compacted", "2026-12-01T00:00:08Z"),
                messages(
                    "2026-12-01T00:00:09Z",
                    0,
                    &[msg("user", "q1"), msg("assistant", "a1"), msg("user", "q2")],
                ),
                history("2026-12-01T00:00:10Z", &[msg("user", "summary")]),
                // Starts past what the log holds: skipped.
                messages("2026-12-01T00:00:11Z", 3, &[msg("user", "stale")]),
            ],
        ),
        (
            "named",
            vec![
                head("named", "2026-12-01T00:00:12Z"),
                messages("2026-12-01T00:00:13Z", 0, &[msg("user", long)]),
                mark("title", r#""  The   name ""#),
            ],
        ),
        (
            "unnamed",
            vec![
                head("unnamed", "2026-12-01T00:00:14Z"),
                messages(
                    "2026-12-01T00:00:15Z",
                    0,
                    &[msg(
                        "user",
                        "what does add return?\n\nContext for this request:\n\n# Workspace",
                    )],
                ),
                mark("title", r#""named""#),
                mark("title", "null"),
            ],
        ),
        (
            "archived",
            vec![
                head("archived", "2026-12-01T00:00:16Z"),
                messages("2026-12-01T00:00:17Z", 0, &[msg("user", "put away")]),
                mark("pinned", "5"),
                mark("archived", "true"),
            ],
        ),
        (
            "pin-in-archive",
            vec![
                head("pin-in-archive", "2026-12-01T00:00:18Z"),
                messages("2026-12-01T00:00:19Z", 0, &[msg("user", "p")]),
                mark("archived", "true"),
                // Pinned while archived: read as unpinned until restored.
                mark("pinned", "9"),
            ],
        ),
        (
            "pinned-a",
            vec![
                head("pinned-a", "2026-12-01T00:00:20Z"),
                messages("2026-12-01T00:00:21Z", 0, &[msg("user", "pa")]),
                mark("pinned", "7"),
            ],
        ),
        (
            "pinned-b",
            vec![
                head("pinned-b", "2026-12-01T00:00:22Z"),
                messages("2026-12-01T00:00:23Z", 0, &[msg("user", "pb")]),
                mark("pinned", "7"),
            ],
        ),
        (
            "headless",
            vec![
                "{\"type\":\"sess".to_string(),
                messages("2026-12-01T00:00:24Z", 0, &[msg("user", "no head")]),
            ],
        ),
        (
            "other-id",
            vec![
                head("someone-else", "2026-12-01T00:00:25Z"),
                messages("2026-12-01T00:00:26Z", 0, &[msg("user", "o")]),
            ],
        ),
        (
            "bad-time",
            vec![
                head("bad-time", "yesterday"),
                messages("not a time", 0, &[msg("user", "when?")]),
            ],
        ),
        (
            "same-time",
            vec![
                head("same-time", "2026-12-01T00:00:01Z"),
                messages("2026-12-01T00:00:01Z", 0, &[msg("user", "tie")]),
                "not json".to_string(),
                r#"{"type":"future","at":"x"}"#.to_string(),
            ],
        ),
        ("empty", vec![]),
        (
            // The newest save of all, in a log modified long before it (a
            // copy, a restore): no modified time keeps it off the list.
            "old-mtime",
            vec![
                head("old-mtime", "2030-01-01T00:00:00Z"),
                messages("2030-01-01T00:00:01Z", 0, &[msg("user", "from the future")]),
            ],
        ),
    ];
    store.index.trust_mtimes();
    let ids: Vec<&str> = corpus.iter().map(|(id, _)| *id).collect();
    for (id, lines) in &corpus {
        if lines.is_empty() {
            std::fs::write(dir.join(format!("{id}.jsonl")), "").unwrap();
        } else {
            write_log(dir, id, lines);
        }
    }
    set_mtime(
        dir,
        "old-mtime",
        UNIX_EPOCH + Duration::from_secs(1_000_000_000),
    );
    // Saved through the store too: its notes keep the index current.
    let mut writer = Writer::of(&store, "written").await;
    writer
        .save(&[Message::user("q1"), Message::assistant_text("a1")])
        .await;
    store.set_title("written", "by the store").await.unwrap();
    store.set_pinned("written", true).await.unwrap();
    let mut ids = ids;
    ids.push("written");
    assert_same(dir, &store, &ids).await;
    let (full, _) = store.index.reads();
    assert!(full >= corpus.len(), "each log was read whole once: {full}");

    // Each log grows: read on from where its row stopped.
    append_raw(
        dir,
        "plain",
        &format!(
            "{}\n",
            messages("2026-12-03T00:00:00Z", 2, &[msg("user", "more")])
        ),
    );
    append_raw(
        dir,
        "replaced",
        &format!(
            "{}\n",
            messages("2026-12-03T00:00:01Z", 0, &[msg("user", "third")])
        ),
    );
    append_raw(
        dir,
        "cut",
        &format!(
            "{}\n",
            messages("2026-12-03T00:00:02Z", 0, &[msg("assistant", "only")])
        ),
    );
    append_raw(dir, "archived", &format!("{}\n", mark("archived", "false")));
    append_raw(
        dir,
        "pin-in-archive",
        &format!("{}\n", mark("archived", "false")),
    );
    append_raw(dir, "named", &format!("{}\n", mark("title", "null")));
    append_raw(
        dir,
        "headless",
        &format!("{}\n", head("headless", "2026-12-03T00:00:03Z")),
    );
    append_raw(
        dir,
        "compacted",
        &format!(
            "{}\n",
            messages("2026-12-03T00:00:04Z", 1, &[msg("assistant", "ok")])
        ),
    );
    // A torn line, then one whole without a newline.
    append_raw(dir, "same-time", "{\"type\":\"title\",\"ti");
    append_raw(dir, "bad-time", &mark("title", r#""unterminated""#));
    writer
        .save(&[
            Message::user("q1"),
            Message::assistant_text("a1"),
            Message::user("q2"),
        ])
        .await;
    store.set_archived("written", true).await.unwrap();
    let (full_before, tail_before) = store.index.reads();
    assert_same(dir, &store, &ids).await;
    let (full_after, tail_after) = store.index.reads();
    assert_eq!(full_after, full_before, "nothing was read whole again");
    assert!(tail_after > tail_before, "the grown logs were read on");

    // The torn line is ended by the next append, then a line after it.
    append_raw(
        dir,
        "same-time",
        &format!("\n{}\n", mark("title", r#""t""#)),
    );
    append_raw(
        dir,
        "bad-time",
        &format!("\n{}\n", messages("2026-12-04T00:00:00Z", 1, &[])),
    );
    assert_same(dir, &store, &ids).await;
    let meta = store.meta("same-time").await.unwrap();
    assert_eq!(meta.title.as_deref(), Some("t"));
}

/// A log that grew is read from where its row stopped, and the row then
/// covers it to its last byte.
#[tokio::test]
async fn a_grown_log_is_read_on_and_the_row_covers_it_exactly() {
    let (sessions, store) = saved_store(&[]).await;
    store.index.trust_mtimes();
    // A save never opens the index: a list does.
    store.list(1).await;
    let dir = sessions.path();
    let mut writer = Writer::of(&store, "one").await;
    writer.save(&[Message::user("q1")]).await;
    let bytes = log_bytes(dir, "one");
    let (indexed_to, fence) = covered(dir, "one");
    assert_eq!(indexed_to, bytes.len() as u64);
    assert_eq!(fence, bytes[bytes.len().saturating_sub(64)..]);
    let (full, tail) = store.index.reads();

    store.set_title("one", "named").await.unwrap();
    writer
        .save(&[Message::user("q1"), Message::assistant_text("a1")])
        .await;
    let bytes = log_bytes(dir, "one");
    let (indexed_to, fence) = covered(dir, "one");
    assert_eq!(indexed_to, bytes.len() as u64);
    assert_eq!(fence, bytes[bytes.len() - 64..]);
    assert_eq!(
        store.index.reads(),
        (full, tail + 2),
        "two reads on, none whole"
    );
    let meta = store.meta("one").await.unwrap();
    assert_eq!((meta.title.as_deref(), meta.turns), (Some("named"), 1));
    // Nothing changed: nothing is read.
    store.list(10).await;
    assert_eq!(store.index.reads(), (full, tail + 2));
}

/// A log rewritten by a rename (a compaction) is another file: replayed
/// whole.
#[cfg(unix)]
#[tokio::test]
async fn a_log_rewritten_by_a_rename_is_replayed_whole() {
    let (sessions, store) = saved_store(&["one"]).await;
    store.index.trust_mtimes();
    let dir = sessions.path();
    assert_eq!(store.list(10).await.len(), 1);
    let (full, tail) = store.index.reads();
    let mut text = String::from_utf8(log_bytes(dir, "one")).unwrap();
    text.push_str(&mark("title", r#""rewritten""#));
    text.push('\n');
    let temporary = dir.join("one.jsonl.tmp-test");
    std::fs::write(&temporary, text).unwrap();
    std::fs::rename(&temporary, dir.join("one.jsonl")).unwrap();
    let listed = store.list(10).await;
    assert_eq!(listed[0].title.as_deref(), Some("rewritten"));
    assert_eq!(store.index.reads(), (full + 1, tail));
}

/// A log changed in place before the point its row reached, though longer
/// now, is not read on: its fence no longer holds, and it is replayed whole.
#[tokio::test]
async fn a_log_changed_in_place_trips_the_fence() {
    let (sessions, store) = saved_store(&[]).await;
    store.index.trust_mtimes();
    let dir = sessions.path();
    write_log(
        dir,
        "one",
        &[
            head("one", "2026-12-01T00:00:00Z"),
            messages("2026-12-01T00:00:01Z", 0, &[msg("user", "aaaa")]),
        ],
    );
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("aaaa")
    );
    let (full, tail) = store.index.reads();
    // The same file, written over from the start: longer, but not grown.
    let replaced = [
        head("one", "2026-12-01T00:00:00Z"),
        messages("2026-12-01T00:00:01Z", 0, &[msg("user", "bbbb")]),
        mark("archived", "true"),
    ];
    let mut text = replaced.join("\n");
    text.push('\n');
    {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join("one.jsonl"))
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }
    let meta = store.meta("one").await.unwrap();
    assert_eq!(meta.title.as_deref(), Some("bbbb"));
    assert!(meta.archived);
    assert_eq!(store.index.reads(), (full + 1, tail), "replayed whole");
    assert_same(dir, &store, &["one"]).await;
}

/// A log written over at the same length (a hand redating its records) did
/// not grow, though it changed: replayed whole, whatever its fence says.
#[tokio::test]
async fn a_log_written_over_at_the_same_length_is_replayed_whole() {
    let (sessions, store) = saved_store(&[]).await;
    let dir = sessions.path();
    let lines = |at: &str| {
        [
            head("one", at),
            messages(at, 0, &[msg("user", "the same tail")]),
        ]
    };
    // Modified times set by hand, an hour back and seconds apart, so a
    // coarse clock grain cannot make the two writes look like one.
    let then = SystemTime::now() - Duration::from_secs(3600);
    write_log(dir, "one", &lines("2026-12-01T00:00:00Z"));
    set_mtime(dir, "one", then);
    assert_eq!(
        store.meta("one").await.unwrap().timestamp,
        "2026-12-01T00:00:00Z"
    );
    let (full, tail) = store.index.reads();
    write_log(dir, "one", &lines("2026-11-01T00:00:00Z"));
    set_mtime(dir, "one", then + Duration::from_secs(5));
    assert_eq!(
        store.meta("one").await.unwrap().timestamp,
        "2026-11-01T00:00:00Z"
    );
    assert_eq!(store.index.reads(), (full + 1, tail));
}

/// A log changed at the same length with the very modified time its row
/// saw (a file system whose clock grain hides the change) is read again
/// while its row was written too soon after that time to trust it.
#[tokio::test]
async fn a_change_hidden_by_the_clock_grain_is_read_again() {
    let (sessions, store) = saved_store(&[]).await;
    store.index.set_grain(HOUR_NS);
    let dir = sessions.path();
    let lines = |at: &str| {
        [
            head("one", at),
            messages(at, 0, &[msg("user", "the same tail")]),
        ]
    };
    write_log(dir, "one", &lines("2026-12-01T00:00:00Z"));
    let seen = std::fs::metadata(dir.join("one.jsonl"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(
        store.meta("one").await.unwrap().timestamp,
        "2026-12-01T00:00:00Z"
    );
    // Written over in place, at the same length, the modified time put back.
    write_log(dir, "one", &lines("2026-11-01T00:00:00Z"));
    set_mtime(dir, "one", seen);
    assert_eq!(
        store.meta("one").await.unwrap().timestamp,
        "2026-11-01T00:00:00Z",
        "a row this fresh is not trusted"
    );
}

/// A save followed by lists, each soon after the last: the log is read
/// whole once, and its row, too fresh to trust, is read on from where it
/// stopped (its fences checked), not replayed.
#[tokio::test]
async fn a_save_then_lists_read_the_log_whole_at_most_once() {
    let (_sessions, store) = saved_store(&[]).await;
    store.list(1).await;
    save(&store, "one", &[Message::user("one")]).await;
    store.list(10).await;
    store.list(10).await;
    let (full, tail) = store.index.reads();
    assert!(full <= 1, "read whole {full} times");
    assert!(tail >= 1, "the fresh row was read on");
    assert_eq!(ids(store.list(10).await), ["one"]);
}

/// A clock grain no test outlasts: every row written in a test stays too
/// fresh to trust however slow the machine, unless the test ends its
/// window.
const HOUR_NS: i64 = 3_600 * 1_000_000_000;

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
            messages(at, 0, &[msg("user", "the same tail")]),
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
    let (a, b) = (run(first.clone(), "a"), run(second.clone(), "b"));
    a.await.unwrap();
    b.await.unwrap();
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
            let mut lines = vec![head(&id, &at), messages(&at, 0, &[msg("user", &id)])];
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
            removed.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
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
