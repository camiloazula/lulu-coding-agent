//! The index (`index.sqlite`): it says what replaying the logs says, reads
//! only what a log grew by, and never stands in the way of a save.
use super::*;

mod index_file;

/// A message object as the log holds it.
fn message(role: &str, text: &str) -> String {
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
            let line = text
                .lines()
                .map(str::trim)
                .find(|text_line| !text_line.is_empty())?;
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
    metas.sort_by(|left, right| saved(right).cmp(&saved(left)).then(left.id.cmp(&right.id)));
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
    plain_pins.sort_by(|left, right| (left.pinned, &left.id).cmp(&(right.pinned, &right.id)));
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
/// The logs the index and a replay must agree over: every kind of record,
/// in the orders that matter, and logs a reader must survive; written in
/// this order.
fn corpus() -> Vec<(&'static str, Vec<String>)> {
    [conversations(), marked(), odd()].concat()
}

/// Logs that hold a conversation: written once, replaced, cut, compacted.
fn conversations() -> Vec<(&'static str, Vec<String>)> {
    vec![
        (
            "plain",
            vec![
                head("plain", "2026-12-01T00:00:00Z"),
                messages(
                    "2026-12-01T00:00:01Z",
                    0,
                    &[message("user", "hello"), message("assistant", "hi")],
                ),
            ],
        ),
        (
            "replaced",
            vec![
                head("replaced", "2026-12-01T00:00:02Z"),
                messages("2026-12-01T00:00:03Z", 0, &[message("user", "first")]),
                // From 0: the first user message is replaced, and the title
                // with it.
                messages(
                    "2026-12-01T00:00:04Z",
                    0,
                    &[message("assistant", "x"), message("user", "second")],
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
                    &[message("assistant", "a"), message("user", "kept?")],
                ),
                messages("2026-12-01T00:00:07Z", 1, &[message("user", "new")]),
            ],
        ),
        (
            "compacted",
            vec![
                head("compacted", "2026-12-01T00:00:08Z"),
                messages(
                    "2026-12-01T00:00:09Z",
                    0,
                    &[
                        message("user", "q1"),
                        message("assistant", "a1"),
                        message("user", "q2"),
                    ],
                ),
                history("2026-12-01T00:00:10Z", &[message("user", "summary")]),
                // Starts past what the log holds: skipped.
                messages("2026-12-01T00:00:11Z", 3, &[message("user", "stale")]),
            ],
        ),
    ]
}

/// Logs with marks: a title set and cleared, archived, pinned.
fn marked() -> Vec<(&'static str, Vec<String>)> {
    let long = "a very long first line that goes on and on past what a list row can hold, and then some more";
    vec![
        (
            "named",
            vec![
                head("named", "2026-12-01T00:00:12Z"),
                messages("2026-12-01T00:00:13Z", 0, &[message("user", long)]),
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
                    &[message(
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
                messages("2026-12-01T00:00:17Z", 0, &[message("user", "put away")]),
                mark("pinned", "5"),
                mark("archived", "true"),
            ],
        ),
        (
            "pin-in-archive",
            vec![
                head("pin-in-archive", "2026-12-01T00:00:18Z"),
                messages("2026-12-01T00:00:19Z", 0, &[message("user", "p")]),
                mark("archived", "true"),
                // Pinned while archived: read as unpinned until restored.
                mark("pinned", "9"),
            ],
        ),
        (
            "pinned-a",
            vec![
                head("pinned-a", "2026-12-01T00:00:20Z"),
                messages("2026-12-01T00:00:21Z", 0, &[message("user", "pa")]),
                mark("pinned", "7"),
            ],
        ),
        (
            "pinned-b",
            vec![
                head("pinned-b", "2026-12-01T00:00:22Z"),
                messages("2026-12-01T00:00:23Z", 0, &[message("user", "pb")]),
                mark("pinned", "7"),
            ],
        ),
    ]
}

/// Logs a reader must survive: no head, another id, bad times, lines that
/// are not records, an empty log, a log modified long before its save.
fn odd() -> Vec<(&'static str, Vec<String>)> {
    vec![
        (
            "headless",
            vec![
                "{\"type\":\"sess".to_string(),
                messages("2026-12-01T00:00:24Z", 0, &[message("user", "no head")]),
            ],
        ),
        (
            "other-id",
            vec![
                head("someone-else", "2026-12-01T00:00:25Z"),
                messages("2026-12-01T00:00:26Z", 0, &[message("user", "o")]),
            ],
        ),
        (
            "bad-time",
            vec![
                head("bad-time", "yesterday"),
                messages("not a time", 0, &[message("user", "when?")]),
            ],
        ),
        (
            "same-time",
            vec![
                head("same-time", "2026-12-01T00:00:01Z"),
                messages("2026-12-01T00:00:01Z", 0, &[message("user", "tie")]),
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
                messages(
                    "2030-01-01T00:00:01Z",
                    0,
                    &[message("user", "from the future")],
                ),
            ],
        ),
    ]
}

/// Write `corpus` into `dir`, then save, name and pin `written` through
/// `store`, whose notes keep the index current: the ids written, in order,
/// and the writer of `written`.
async fn write_corpus(
    dir: &Path,
    store: &SessionStore,
    corpus: &[(&'static str, Vec<String>)],
) -> (Vec<&'static str>, Writer) {
    let mut ids: Vec<&'static str> = corpus.iter().map(|(id, _)| *id).collect();
    for (id, lines) in corpus {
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
    let mut writer = Writer::of(store, "written").await;
    writer
        .save(&[Message::user("q1"), Message::assistant_text("a1")])
        .await;
    store.set_title("written", "by the store").await.unwrap();
    store.set_pinned("written", true).await.unwrap();
    ids.push("written");
    (ids, writer)
}

/// Each log of the corpus grows by a record of its kind; `same-time` by a
/// torn line, `bad-time` by one whole without a newline.
fn grow_every_log(dir: &Path) {
    append_raw(
        dir,
        "plain",
        &format!(
            "{}\n",
            messages("2026-12-03T00:00:00Z", 2, &[message("user", "more")])
        ),
    );
    append_raw(
        dir,
        "replaced",
        &format!(
            "{}\n",
            messages("2026-12-03T00:00:01Z", 0, &[message("user", "third")])
        ),
    );
    append_raw(
        dir,
        "cut",
        &format!(
            "{}\n",
            messages("2026-12-03T00:00:02Z", 0, &[message("assistant", "only")])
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
            messages("2026-12-03T00:00:04Z", 1, &[message("assistant", "ok")])
        ),
    );
    append_raw(dir, "same-time", "{\"type\":\"title\",\"ti");
    append_raw(dir, "bad-time", &mark("title", r#""unterminated""#));
}

#[tokio::test]
async fn the_index_and_a_replay_agree_over_every_kind_of_log() {
    let (sessions, store) = saved_store(&[]).await;
    let dir = sessions.path();
    let corpus = corpus();
    store.index.trust_mtimes();
    let (ids, mut writer) = write_corpus(dir, &store, &corpus).await;
    assert_same(dir, &store, &ids).await;
    let (full, _) = store.index.reads();
    assert!(full >= corpus.len(), "each log was read whole once: {full}");

    // Each log grows: read on from where its row stopped.
    grow_every_log(dir);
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
            messages("2026-12-01T00:00:01Z", 0, &[message("user", "aaaa")]),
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
        messages("2026-12-01T00:00:01Z", 0, &[message("user", "bbbb")]),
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
            messages(at, 0, &[message("user", "the same tail")]),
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
            messages(at, 0, &[message("user", "the same tail")]),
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
