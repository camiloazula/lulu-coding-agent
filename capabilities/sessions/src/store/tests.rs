#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

fn lines(dir: &Path, id: &str) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join(format!("{id}.jsonl")))
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn kinds(dir: &Path, id: &str) -> Vec<String> {
    lines(dir, id)
        .iter()
        .map(|line| line["type"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// A store and a save under its lock, the tip kept as a holder keeps it.
struct Writer {
    store: SessionStore,
    lock: SessionLock,
    tip: Option<LogTip>,
}

impl Writer {
    async fn of(store: &SessionStore, id: &str) -> Self {
        Self {
            store: store.clone(),
            lock: store.lock(id).await.unwrap().expect("not held"),
            tip: None,
        }
    }

    async fn save(&mut self, messages: &[Message]) {
        let id = self.lock.id().to_string();
        self.tip = Some(
            self.store
                .save(&self.lock, messages, "m", "/w", &id, self.tip.take())
                .await
                .unwrap(),
        );
    }
}

async fn save(store: &SessionStore, id: &str, messages: &[Message]) {
    Writer::of(store, id).await.save(messages).await;
}

async fn saved_store(ids: &[&str]) -> (tempfile::TempDir, SessionStore) {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    for id in ids {
        save(&store, id, &[Message::user(*id)]).await;
    }
    (sessions, store)
}

fn ids(metas: Vec<SessionMeta>) -> Vec<String> {
    metas.into_iter().map(|m| m.id).collect()
}

fn append_line(dir: &Path, id: &str, line: &str) {
    let path = dir.join(format!("{id}.jsonl"));
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(line);
    std::fs::write(path, text).unwrap();
}

#[test]
fn log_path_rejects_traversal() {
    for bad in ["../../etc/passwd", "..", "a/b", "foo.bar", "with space", ""] {
        assert!(
            matches!(log_path(bad), Err(SessionError::InvalidId(_))),
            "expected {bad:?} to be rejected"
        );
    }
    let path = log_path("20260529-120000-my_project-1").expect("valid id");
    assert!(path.ends_with("20260529-120000-my_project-1.jsonl"));
}

#[tokio::test]
async fn a_first_save_writes_the_session_record_then_the_messages() {
    let (sessions, store) = saved_store(&[]).await;
    let mut writer = Writer::of(&store, "one").await;
    writer
        .save(&[Message::user("hi"), Message::assistant_text("hello")])
        .await;
    let written = lines(sessions.path(), "one");
    assert_eq!(written[0]["type"], "session");
    assert_eq!(written[0]["id"], "one");
    assert_eq!(written[0]["version"], log::LOG_VERSION);
    assert_eq!(written[1]["type"], "messages");
    assert_eq!(written[1]["from"], 0);
    assert_eq!(written[1]["messages"].as_array().unwrap().len(), 2);
    assert_eq!(written[1]["cwd"], "/w");
    assert_eq!(store.load("one").await.unwrap().len(), 2);
}

/// A turn's save appends its new messages as one record: the log grows by a
/// line and what was there is never rewritten.
#[tokio::test]
async fn a_save_appends_only_the_new_messages() {
    let (sessions, store) = saved_store(&[]).await;
    let mut writer = Writer::of(&store, "one").await;
    let mut conversation = vec![Message::user("q1"), Message::assistant_text("a1")];
    writer.save(&conversation).await;
    let before = std::fs::read_to_string(sessions.path().join("one.jsonl")).unwrap();

    conversation.extend([Message::user("q2"), Message::assistant_text("a2")]);
    writer.save(&conversation).await;
    let after = std::fs::read_to_string(sessions.path().join("one.jsonl")).unwrap();
    assert!(after.starts_with(&before), "nothing written is rewritten");
    let written = lines(sessions.path(), "one");
    assert_eq!(written.len(), 3);
    assert_eq!(written[2]["type"], "messages");
    assert_eq!(written[2]["from"], 2);
    assert_eq!(written[2]["messages"].as_array().unwrap().len(), 2);

    // A save with nothing new writes nothing.
    writer.save(&conversation).await;
    assert_eq!(lines(sessions.path(), "one").len(), 3);

    // A writer that knows nothing of the log (the lock taken again) replays
    // it once and still appends only what is new.
    drop(writer);
    let mut again = Writer::of(&store, "one").await;
    conversation.push(Message::user("q3"));
    again.save(&conversation).await;
    let written = lines(sessions.path(), "one");
    assert_eq!(written.len(), 4);
    assert_eq!(written[3]["from"], 4);
    assert_eq!(store.load("one").await.unwrap().len(), 5);
}

/// A compaction saves a shorter list: the whole conversation is written as a
/// `history` record, and a load returns it.
#[tokio::test]
async fn a_compaction_writes_history_and_a_load_returns_it() {
    let (sessions, store) = saved_store(&[]).await;
    let mut writer = Writer::of(&store, "one").await;
    let long: Vec<Message> = (0..6).map(|n| Message::user(format!("turn {n}"))).collect();
    writer.save(&long).await;
    let compacted = vec![Message::user("summary"), Message::user("turn 5")];
    writer.save(&compacted).await;
    assert_eq!(
        kinds(sessions.path(), "one"),
        ["session", "messages", "history"]
    );
    let loaded = store.load("one").await.unwrap();
    assert_eq!(
        loaded.iter().map(Message::text_content).collect::<Vec<_>>(),
        ["summary", "turn 5"]
    );

    // The next turn appends onto the compacted conversation.
    let mut next = compacted.clone();
    next.push(Message::assistant_text("ok"));
    writer.save(&next).await;
    let written = lines(sessions.path(), "one");
    assert_eq!(written.last().unwrap()["type"], "messages");
    assert_eq!(written.last().unwrap()["from"], 2);
    assert_eq!(store.load("one").await.unwrap().len(), 3);
}

/// A crash mid-append leaves the last line torn: it is skipped, and the next
/// append starts on a line of its own so it is not swallowed.
#[tokio::test]
async fn a_torn_last_line_is_skipped_and_the_next_append_starts_a_new_line() {
    let (sessions, store) = saved_store(&[]).await;
    let mut writer = Writer::of(&store, "one").await;
    writer.save(&[Message::user("q1")]).await;
    append_line(
        sessions.path(),
        "one",
        "{\"type\":\"messages\",\"at\":\"2026-",
    );
    assert_eq!(
        store.load("one").await.unwrap().len(),
        1,
        "the torn line is skipped"
    );

    writer
        .save(&[Message::user("q1"), Message::assistant_text("a1")])
        .await;
    let text = std::fs::read_to_string(sessions.path().join("one.jsonl")).unwrap();
    assert!(text.ends_with('\n'));
    assert_eq!(lines(sessions.path(), "one").len(), 3, "session, two saves");
    assert_eq!(store.load("one").await.unwrap().len(), 2);
    store.set_title("one", "named").await.unwrap();
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("named")
    );
}

#[tokio::test]
async fn a_line_that_does_not_read_is_skipped_and_old_json_files_are_not_read() {
    let (sessions, store) = saved_store(&["one"]).await;
    append_line(
        sessions.path(),
        "one",
        "not json\n{\"type\":\"future\",\"at\":\"x\"}\n",
    );
    assert_eq!(store.load("one").await.unwrap().len(), 1);

    std::fs::write(
        sessions.path().join("legacy.json"),
        r#"{"id":"legacy","timestamp":"t","model":"m","cwd":"/","messages":[]}"#,
    )
    .unwrap();
    assert!(store.meta("legacy").await.is_none());
    assert_eq!(ids(store.list(10).await), ["one"]);
    assert!(matches!(
        store.load("legacy").await.unwrap_err(),
        SessionError::NotFound(_)
    ));
}

#[tokio::test]
async fn old_messages_with_dropped_fields_still_load() {
    let (sessions, store) = saved_store(&[]).await;
    let log = [
        r#"{"type":"session","version":1,"id":"old","at":"2026-07-02T00:00:00Z","cwd":"/tmp","model":"m"}"#,
        r#"{"type":"messages","at":"2026-07-02T00:00:00Z","from":0,"messages":[{"role":"user","parts":[{"type":"text","content":"hello from an older log"}],"cancelled":false}]}"#,
    ]
    .join("\n");
    std::fs::write(sessions.path().join("old.jsonl"), log + "\n").unwrap();
    let messages = store.load("old").await.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text_content(), "hello from an older log");
}

#[tokio::test]
async fn list_reports_titles_and_turns_newest_first() {
    let (_sessions, store) = saved_store(&["older"]).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let prompt = "what does add return?\n\nContext for this request:\n\n# Workspace";
    save(
        &store,
        "newer",
        &[Message::user(prompt), Message::assistant_text("42")],
    )
    .await;

    let listed = store.list(10).await;
    assert_eq!(ids(listed.clone()), ["newer", "older"]);
    assert_eq!(listed[0].title.as_deref(), Some("what does add return?"));
    assert_eq!(listed[0].turns, 1);
    assert_eq!(ids(store.list(1).await), ["newer"]);
    assert!(store.list(0).await.is_empty());
}

/// The context lulu appends to a prompt is a labelled block, and no part of
/// a title.
#[tokio::test]
async fn a_title_stops_at_the_labelled_context() {
    let (_sessions, store) = saved_store(&[]).await;
    let prompt =
        "what does sub return?\n\n<lulu_notice kind=\"context\">\n# Workspace\n</lulu_notice>";
    save(&store, "labelled", &[Message::user(prompt)]).await;
    let listed = store.list(10).await;
    assert_eq!(listed[0].title.as_deref(), Some("what does sub return?"));
}

#[tokio::test]
async fn meta_reads_the_one_session_asked_for() {
    let (_sessions, store) = saved_store(&[]).await;
    let lock = store.lock("one").await.unwrap().unwrap();
    store
        .save(&lock, &[Message::user("first")], "m", "/a", "one", None)
        .await
        .unwrap();
    save(&store, "two", &[Message::user("second")]).await;

    let meta = store.meta("one").await.expect("was saved");
    assert_eq!((meta.id.as_str(), meta.cwd.as_str()), ("one", "/a"));
    assert_eq!(meta.title.as_deref(), Some("first"));
    assert!(store.meta("gone").await.is_none());
    assert!(store.meta("../one").await.is_none());
}

#[tokio::test]
async fn a_session_is_called_its_first_message_until_it_is_named() {
    let (sessions, store) = saved_store(&[]).await;
    let mut writer = Writer::of(&store, "one").await;
    writer.save(&[Message::user("fix the bridge")]).await;
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("fix the bridge"),
        "nothing named it: what it was"
    );

    store
        .set_title("one", "  The   bridge\nrewrite ")
        .await
        .unwrap();
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("The bridge rewrite")
    );

    // A save of the conversation (every turn does one) keeps the name, also
    // for a store opened again on the same directory.
    writer
        .save(&[
            Message::user("fix the bridge"),
            Message::assistant_text("ok"),
        ])
        .await;
    let reopened = SessionStore::new(sessions.path().to_path_buf());
    assert_eq!(
        reopened.meta("one").await.unwrap().title.as_deref(),
        Some("The bridge rewrite")
    );

    // Words with nothing in them take the name back.
    reopened.set_title("one", "   ").await.unwrap();
    assert_eq!(
        reopened.meta("one").await.unwrap().title.as_deref(),
        Some("fix the bridge")
    );
    assert!(matches!(
        store.set_title("gone", "x").await.unwrap_err(),
        SessionError::NotFound(_)
    ));
    assert!(!sessions.path().join("gone.jsonl").exists());
    assert!(matches!(
        store.set_title("../one", "x").await.unwrap_err(),
        SessionError::NotFound(_)
    ));
}

/// Naming, archiving and pinning append a line each but move nothing in the
/// list: it ranks by the last save.
#[tokio::test]
async fn naming_pinning_and_archiving_leave_the_place_in_the_list() {
    let (sessions, store) = saved_store(&["older"]).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    save(&store, "newer", &[Message::user("second")]).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    store.set_title("older", "renamed").await.unwrap();
    store.set_pinned("older", true).await.unwrap();
    store.set_archived("older", true).await.unwrap();
    store.set_archived("older", false).await.unwrap();
    assert_eq!(ids(store.list(10).await), ["newer", "older"]);
    assert_eq!(ids(store.list(1).await), ["newer"]);
    assert_eq!(
        kinds(sessions.path(), "older"),
        ["session", "messages", "title", "pinned", "archived", "pinned", "archived"]
    );
}

#[tokio::test]
async fn a_session_is_archived_until_it_is_taken_back_and_a_save_keeps_the_mark() {
    let (sessions, store) = saved_store(&[]).await;
    let mut writer = Writer::of(&store, "one").await;
    writer.save(&[Message::user("fix the bridge")]).await;
    assert!(!store.meta("one").await.unwrap().archived);

    store.set_archived("one", true).await.unwrap();
    store.set_archived("one", true).await.unwrap();
    assert!(store.meta("one").await.unwrap().archived);
    assert!(
        store.list(10).await[0].archived,
        "the listing reports it and does not filter"
    );

    writer
        .save(&[
            Message::user("fix the bridge"),
            Message::assistant_text("ok"),
        ])
        .await;
    let reopened = SessionStore::new(sessions.path().to_path_buf());
    assert!(reopened.meta("one").await.unwrap().archived);

    reopened.set_archived("one", false).await.unwrap();
    assert!(!reopened.meta("one").await.unwrap().archived);
    assert!(matches!(
        store.set_archived("gone", true).await.unwrap_err(),
        SessionError::NotFound(_)
    ));
}

/// A pin's place is the time it was pinned: an earlier pin is lower, a pin
/// keeps its place, and pins of one instant sort by id.
#[tokio::test]
async fn pins_go_in_the_order_they_were_made_and_a_tie_sorts_by_id() {
    let (sessions, store) = saved_store(&["a", "b", "c"]).await;
    assert_eq!(store.meta("a").await.unwrap().pinned, None);

    let before = pin_place();
    store.set_pinned("c", true).await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    store.set_pinned("a", true).await.unwrap();
    let placed = store.meta("c").await.unwrap().pinned;
    assert!(placed.is_some_and(|at| at >= before && at <= pin_place()));
    // Pinning a pinned session leaves it where it is.
    store.set_pinned("c", true).await.unwrap();
    assert_eq!(store.meta("c").await.unwrap().pinned, placed);
    assert_eq!(ids(store.pinned().await), ["c", "a"]);

    // Taken off and put back, a pin goes last.
    store.set_pinned("c", false).await.unwrap();
    store.set_pinned("c", false).await.unwrap();
    assert_eq!(store.meta("c").await.unwrap().pinned, None);
    tokio::time::sleep(Duration::from_millis(5)).await;
    store.set_pinned("c", true).await.unwrap();
    assert_eq!(ids(store.pinned().await), ["a", "c"]);

    // Two pins of one instant: by id.
    for id in ["b", "a"] {
        append_line(
            sessions.path(),
            id,
            "{\"type\":\"pinned\",\"at\":\"2026-12-02T00:00:00Z\",\"pinned\":7}\n",
        );
    }
    assert_eq!(ids(store.pinned().await), ["a", "b", "c"]);
}

#[tokio::test]
async fn archiving_takes_the_pin_off_and_pinning_takes_a_session_out_of_the_archive() {
    let (sessions, store) = saved_store(&["one"]).await;
    store.set_pinned("one", true).await.unwrap();
    store.set_archived("one", true).await.unwrap();
    let meta = store.meta("one").await.unwrap();
    assert!(meta.archived);
    assert_eq!(meta.pinned, None);
    let written = lines(sessions.path(), "one");
    let n = written.len();
    assert_eq!(written[n - 2]["type"], "archived");
    assert_eq!(written[n - 1]["type"], "pinned");
    assert!(written[n - 1]["pinned"].is_null());
    // Restoring does not pin it again.
    store.set_archived("one", false).await.unwrap();
    assert_eq!(store.meta("one").await.unwrap().pinned, None);

    store.set_archived("one", true).await.unwrap();
    store.set_pinned("one", true).await.unwrap();
    let meta = store.meta("one").await.unwrap();
    assert!(!meta.archived);
    assert!(meta.pinned.is_some());

    // A crash between `archived: true` and `pinned: null` still reads as
    // unpinned.
    append_line(
        sessions.path(),
        "one",
        "{\"type\":\"archived\",\"at\":\"2026-12-02T00:00:00Z\",\"archived\":true}\n",
    );
    assert_eq!(store.meta("one").await.unwrap().pinned, None);
    assert!(store.pinned().await.is_empty());
}

#[tokio::test]
async fn delete_reports_the_recorded_workspace_and_removes_the_files_beside() {
    let (sessions, store) = saved_store(&[]).await;
    let lock = store.lock("gone").await.unwrap().unwrap();
    store
        .save(
            &lock,
            &[Message::user("hi")],
            "m",
            "/work/space",
            "gone",
            None,
        )
        .await
        .unwrap();
    drop(lock);
    std::fs::write(sessions.path().join("gone.trace"), "").unwrap();

    let removed = store
        .delete("gone", None)
        .await
        .unwrap()
        .expect("was saved");
    assert_eq!(removed.cwd.as_deref(), Some("/work/space"));
    assert!(!store.contains("gone"));
    for leftover in ["gone.jsonl", "gone.lock", "gone.trace"] {
        assert!(!sessions.path().join(leftover).exists(), "{leftover}");
    }
    assert!(store.delete("gone", None).await.unwrap().is_none());
    assert!(matches!(
        store.load("gone").await.unwrap_err(),
        SessionError::NotFound(_)
    ));
}

#[tokio::test]
async fn a_log_naming_another_id_reports_no_workspace() {
    let (sessions, store) = saved_store(&[]).await;
    let log = r#"{"type":"session","version":1,"id":"different","at":"2026-07-02T00:00:00Z","cwd":"/elsewhere","model":"m"}"#;
    std::fs::write(sessions.path().join("expected.jsonl"), format!("{log}\n")).unwrap();
    let removed = store.delete("expected", None).await.unwrap().unwrap();
    assert_eq!(
        removed.cwd, None,
        "another session's workspace is never named"
    );
}

/// The writer lock is one holder's: another handle (another process, or
/// another memory in this one) cannot take it or delete the session until it
/// is let go; naming needs no writer lock.
#[tokio::test]
async fn a_held_lock_keeps_other_writers_out_until_it_is_let_go() {
    let (sessions, store) = saved_store(&["one"]).await;
    let held = store.lock("one").await.unwrap().expect("free");
    let other = SessionStore::new(sessions.path().to_path_buf());
    assert!(other.lock("one").await.unwrap().is_none());
    assert!(other.claim_id("one").await.unwrap().is_none());
    assert!(matches!(
        other.delete("one", None).await.unwrap_err(),
        SessionError::Busy(id) if id == "one"
    ));
    other.set_title("one", "named").await.unwrap();
    assert!(matches!(
        other
            .save(&held, &[], "m", "/w", "two", None)
            .await
            .unwrap_err(),
        SessionError::LockMismatch
    ));

    drop(held);
    let taken = other.lock("one").await.unwrap().expect("let go");
    assert!(other.delete("one", Some(taken)).await.unwrap().is_some());
}

#[tokio::test]
async fn a_claim_is_the_lock_on_an_id_with_no_log() {
    let (sessions, store) = saved_store(&["saved"]).await;
    assert!(
        store.claim_id("saved").await.unwrap().is_none(),
        "a log excludes the id"
    );
    let claim = store.claim_id("fresh").await.unwrap().expect("free");
    assert!(
        store.claim_id("fresh").await.unwrap().is_none(),
        "one creator"
    );
    assert!(!store.contains("fresh"));
    drop(claim);
    // A claim dropped unsaved leaves no claim: the id can be claimed again,
    // and the prune takes its lock file.
    let again = store.claim_id("fresh").await.unwrap().expect("let go");
    drop(again);
    assert!(sessions.path().join("fresh.lock").exists());
    store.prune().await;
    assert!(!sessions.path().join("fresh.lock").exists());
}

/// A lock file removed under a process that had opened it is never trusted:
/// taking it again finds the file at the path is another.
#[cfg(unix)]
#[test]
fn a_lock_on_a_removed_file_is_not_the_lock_at_the_path() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("one.lock");
    let first = lock::try_take(&path).unwrap().unwrap();
    std::fs::remove_file(&path).unwrap();
    // The removed file is still locked, but the path names a new one.
    let second = lock::try_take(&path)
        .unwrap()
        .expect("the new file is free");
    assert!(lock::try_take(&path).unwrap().is_none());
    drop((first, second));
}

#[tokio::test]
async fn prune_keeps_held_sessions_and_removes_orphan_lock_files() {
    let (sessions, store) = saved_store(&["pinned-oldest", "held-oldest"]).await;
    store.set_pinned("pinned-oldest", true).await.unwrap();
    let held = store.lock("held-oldest").await.unwrap().unwrap();
    let busy = store.claim_id("reserved").await.unwrap().unwrap();
    std::fs::write(sessions.path().join("orphan.lock"), "").unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    for n in 0..=500 {
        save(&store, &format!("s{n}"), &[Message::user("x")]).await;
    }
    let removed = store.prune().await;
    assert!(!removed.is_empty(), "past the cap the oldest go");
    assert!(removed
        .iter()
        .all(|r| r.id != "pinned-oldest" && r.id != "held-oldest"));
    assert!(store.contains("pinned-oldest"));
    assert!(store.contains("held-oldest"));
    assert!(
        !sessions.path().join("orphan.lock").exists(),
        "nobody held it"
    );
    assert!(
        sessions.path().join("reserved.lock").exists(),
        "a claim is held"
    );
    drop((held, busy));
}

#[tokio::test]
async fn a_stray_trace_record_goes_at_the_next_prune() {
    let (sessions, store) = saved_store(&["kept"]).await;
    let stray = sessions.path().join("lost.trace");
    std::fs::write(&stray, "").unwrap();
    std::fs::write(sessions.path().join("kept.trace"), "").unwrap();
    store.prune().await;
    assert!(!stray.exists());
    assert!(sessions.path().join("kept.trace").exists());
}

/// Session logs and locks must not be world-readable, nor their directory.
#[cfg(unix)]
#[tokio::test]
async fn the_log_its_lock_and_the_directory_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let sessions = tempfile::TempDir::new().unwrap();
    let dir = sessions.path().join("sessions");
    let store = SessionStore::new(dir.clone());
    save(&store, "one", &[Message::user("hi")]).await;
    store.set_title("one", "named").await.unwrap();
    let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(dir.clone()), 0o700);
    assert_eq!(mode(dir.join("one.jsonl")), 0o600);
    assert_eq!(mode(dir.join("one.lock")), 0o600);
}

/// A `/retry` replaces the last exchange: the save appends from the first
/// message that differs, `n - 2`, and nothing before it is written again.
#[tokio::test]
async fn a_retry_appends_only_the_changed_tail() {
    let (sessions, store) = saved_store(&[]).await;
    let mut writer = Writer::of(&store, "one").await;
    let mut conversation = vec![
        Message::user("q1"),
        Message::assistant_text("a1"),
        Message::user("q2"),
        Message::assistant_text("a2"),
    ];
    writer.save(&conversation).await;
    conversation.truncate(2);
    conversation.extend([Message::user("q2 again"), Message::assistant_text("a2'")]);
    writer.save(&conversation).await;
    let written = lines(sessions.path(), "one");
    let last = written.last().unwrap();
    assert_eq!(last["type"], "messages");
    assert_eq!(last["from"], 2);
    assert_eq!(last["messages"].as_array().unwrap().len(), 2);
    let loaded = store.load("one").await.unwrap();
    assert_eq!(
        loaded.iter().map(Message::text_content).collect::<Vec<_>>(),
        ["q1", "a1", "q2 again", "a2'"]
    );
    // A shorter conversation that keeps a prefix writes an empty tail.
    conversation.truncate(3);
    writer.save(&conversation).await;
    let last = lines(sessions.path(), "one").last().cloned().unwrap();
    assert_eq!(
        (last["type"].as_str(), last["from"].as_u64()),
        (Some("messages"), Some(3))
    );
    assert_eq!(store.load("one").await.unwrap().len(), 3);
}

/// A `messages` record that starts past what the log holds (written over a
/// `history` by a writer that knew an older log) is unreadable: skipped, never
/// spliced in.
#[tokio::test]
async fn a_stale_from_after_history_is_skipped() {
    let (sessions, store) = saved_store(&[]).await;
    let log = [
        r#"{"type":"session","version":1,"id":"one","at":"2026-12-02T00:00:00Z","cwd":"/w","model":"m"}"#,
        r#"{"type":"messages","at":"2026-12-02T00:00:01Z","from":0,"messages":[{"role":"user","parts":[{"type":"text","content":"a"}]},{"role":"user","parts":[{"type":"text","content":"b"}]},{"role":"user","parts":[{"type":"text","content":"c"}]},{"role":"user","parts":[{"type":"text","content":"d"}]}]}"#,
        r#"{"type":"history","at":"2026-12-02T00:00:02Z","messages":[{"role":"user","parts":[{"type":"text","content":"summary"}]}]}"#,
        r#"{"type":"messages","at":"2026-12-02T00:00:03Z","from":4,"messages":[{"role":"user","parts":[{"type":"text","content":"stale"}]}]}"#,
    ]
    .join("\n");
    std::fs::write(sessions.path().join("one.jsonl"), log + "\n").unwrap();
    let loaded = store.load("one").await.unwrap();
    assert_eq!(
        loaded.iter().map(Message::text_content).collect::<Vec<_>>(),
        ["summary"]
    );
    // The writer that replays it appends onto what it reads.
    let mut writer = Writer::of(&store, "one").await;
    writer
        .save(&[Message::user("summary"), Message::assistant_text("ok")])
        .await;
    let last = lines(sessions.path(), "one").last().cloned().unwrap();
    assert_eq!(last["from"], 1);
    assert_eq!(store.load("one").await.unwrap().len(), 2);
}

/// A first line torn by a crash leaves the log with no `session` record: the
/// next save writes one, and the session lists again.
#[tokio::test]
async fn a_torn_head_gets_a_session_record_at_the_next_save() {
    let (sessions, store) = saved_store(&[]).await;
    std::fs::write(sessions.path().join("one.jsonl"), "{\"type\":\"sess").unwrap();
    assert!(store.meta("one").await.is_none(), "no head, no session");
    let mut writer = Writer::of(&store, "one").await;
    writer.save(&[Message::user("hello")]).await;
    assert_eq!(kinds(sessions.path(), "one"), ["session", "messages"]);
    let meta = store.meta("one").await.expect("listed again");
    assert_eq!(meta.title.as_deref(), Some("hello"));
    // Known now: the next save writes no second head.
    writer
        .save(&[Message::user("hello"), Message::assistant_text("hi")])
        .await;
    assert_eq!(
        kinds(sessions.path(), "one"),
        ["session", "messages", "messages"]
    );
}

/// Messages with tool calls, a signed thought and an image digest the same
/// after a round trip through the log: a writer that replays it appends only
/// what is new.
#[tokio::test]
async fn every_kind_of_part_digests_the_same_after_a_replay() {
    use model::{Part, Role};
    let (sessions, store) = saved_store(&[]).await;
    let conversation = vec![
        Message::user_with_images(
            "what is this?",
            vec![Part::Image {
                media_type: "image/png".into(),
                data: "AAAA".into(),
            }],
        ),
        Message::new(
            Role::Assistant,
            vec![
                Part::Thinking {
                    content: "look first".into(),
                    signature: "sig-123".into(),
                },
                Part::ToolCall {
                    id: "call-1".into(),
                    name: "read".into(),
                    args: serde_json::json!({ "path": "a.rs", "lines": [1, 2], "z": null, "a": 1.5 }),
                },
            ],
        ),
        Message::new(
            Role::User,
            vec![Part::ToolResult {
                call_id: "call-1".into(),
                content: "fn main() {}".into(),
            }],
        ),
        Message::assistant_text("A program."),
    ];
    let mut writer = Writer::of(&store, "one").await;
    writer.save(&conversation).await;
    drop(writer);
    let mut again = Writer::of(&store, "one").await;
    let mut next = conversation.clone();
    next.push(Message::user("thanks"));
    again.save(&next).await;
    let last = lines(sessions.path(), "one").last().cloned().unwrap();
    assert_eq!(
        (last["type"].as_str(), last["from"].as_u64()),
        (Some("messages"), Some(4))
    );
}

/// Two stores (two processes) appending to one log at once: every line is
/// whole and none is lost, the log's own lock keeping them apart.
#[tokio::test]
async fn two_stores_appending_at_once_lose_and_tear_no_line() {
    let (sessions, store) = saved_store(&["one"]).await;
    let other = SessionStore::new(sessions.path().to_path_buf());
    let name = |store: SessionStore, who: &'static str| {
        tokio::spawn(async move {
            for n in 0..25 {
                store.set_title("one", &format!("{who} {n}")).await.unwrap();
            }
        })
    };
    let (a, b) = (name(store.clone(), "a"), name(other, "b"));
    a.await.unwrap();
    b.await.unwrap();
    let text = std::fs::read_to_string(sessions.path().join("one.jsonl")).unwrap();
    assert!(text
        .lines()
        .all(|line| serde_json::from_str::<serde_json::Value>(line).is_ok()));
    assert_eq!(
        text.lines()
            .filter(|line| line.contains("\"title\""))
            .count(),
        50
    );
}

/// A log grown past twice its compact size and past the floor is rewritten
/// compactly, its marks kept; an append after it lands on the new file.
#[cfg(unix)]
#[tokio::test]
async fn a_grown_log_is_rewritten_compactly_and_keeps_its_marks() {
    let (sessions, store) = saved_store(&[]).await;
    let mut writer = Writer::of(&store, "one").await;
    let big = "x".repeat(40 * 1024);
    writer.save(&[Message::user("first")]).await;
    store.set_title("one", "named").await.unwrap();
    store.set_pinned("one", true).await.unwrap();
    let pinned = store.meta("one").await.unwrap().pinned;
    // Each save replaces the answer: the log grows by it every time.
    for n in 0..12 {
        writer
            .save(&[
                Message::user("first"),
                Message::assistant_text(format!("{n}{big}")),
            ])
            .await;
    }
    let path = sessions.path().join("one.jsonl");
    let size = std::fs::metadata(&path).unwrap().len();
    // Twelve saves of ~41 KiB each would be ~490 KiB appended.
    assert!(size < REWRITE_FLOOR, "rewritten: {size} bytes");
    let meta = store.meta("one").await.unwrap();
    assert_eq!(meta.title.as_deref(), Some("named"));
    assert_eq!(meta.pinned, pinned);
    assert_eq!(store.load("one").await.unwrap().len(), 2);
    assert_eq!(kinds(sessions.path(), "one")[0], "session");
    assert!(kinds(sessions.path(), "one").contains(&"history".to_string()));
    // A mark after the rewrite lands on the file at the path.
    store.set_title("one", "renamed").await.unwrap();
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("renamed")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}

/// A mark on a log removed under it says the session is not found.
#[tokio::test]
async fn a_mark_on_a_removed_log_is_not_found() {
    let (sessions, store) = saved_store(&["one"]).await;
    std::fs::remove_file(sessions.path().join("one.jsonl")).unwrap();
    assert!(matches!(
        store.set_pinned("one", true).await.unwrap_err(),
        SessionError::NotFound(_)
    ));
    assert!(!sessions.path().join("one.jsonl").exists());
}

/// A delete waits a moment for a holder that is letting go (an agent
/// finishing its last save as it stops) before it says busy.
#[tokio::test]
async fn a_delete_waits_for_a_holder_letting_go() {
    let (_sessions, store) = saved_store(&["one"]).await;
    let held = store.lock("one").await.unwrap().unwrap();
    let letting_go = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(held);
    });
    assert!(store.delete("one", None).await.unwrap().is_some());
    letting_go.await.unwrap();
}

/// While the writer saves past the rewrite floor again and again, another
/// store names the session over and over. The rewrite holds the append lock
/// from its read to its rename, so no name lands on the file a rewrite is
/// about to replace: each name acknowledged is still the log's title once the
/// saves running when it was written (and any rewrite among them) have
/// settled, and the conversation is whole.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn marks_from_another_store_survive_a_rewrite() {
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Arc;
    let (sessions, store) = saved_store(&[]).await;
    let mut writer = Writer::of(&store, "one").await;
    writer.save(&[Message::user("first")]).await;
    let other = SessionStore::new(sessions.path().to_path_buf());
    let stop = Arc::new(AtomicBool::new(false));
    let saves = Arc::new(AtomicUsize::new(0));
    let naming = {
        let (stop, saves) = (Arc::clone(&stop), Arc::clone(&saves));
        tokio::spawn(async move {
            let mut n = 0u32;
            while !stop.load(Ordering::Relaxed) {
                let name = format!("name {n}");
                other.set_title("one", &name).await.unwrap();
                // Acknowledged: wait out the save running now and the next,
                // then the log must still say it.
                let seen = saves.load(Ordering::SeqCst);
                while saves.load(Ordering::SeqCst) < seen + 2 && !stop.load(Ordering::Relaxed) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                let said = other.meta("one").await.and_then(|meta| meta.title);
                assert_eq!(said.as_deref(), Some(name.as_str()), "a name was lost");
                n += 1;
            }
            n
        })
    };
    let big = "x".repeat(40 * 1024);
    let mut last = Vec::new();
    for n in 0..150 {
        last = vec![
            Message::user("first"),
            Message::assistant_text(format!("{n}{big}")),
        ];
        writer.save(&last).await;
        saves.fetch_add(1, Ordering::SeqCst);
    }
    stop.store(true, Ordering::Relaxed);
    let named = naming.await.unwrap();
    assert!(named >= 3, "the names ran alongside the saves: {named}");
    assert!(
        kinds(sessions.path(), "one").contains(&"history".to_string()),
        "it was rewritten"
    );
    let text = std::fs::read_to_string(sessions.path().join("one.jsonl")).unwrap();
    assert!(text
        .lines()
        .all(|line| serde_json::from_str::<serde_json::Value>(line).is_ok()));
    // The log holds the last conversation saved, message for message (a
    // load cuts a long text for the model, so the raw records are compared).
    let held = log::replay::<serde_json::Value>("one", &text).messages;
    let saved: Vec<serde_json::Value> = last
        .iter()
        .map(|message| serde_json::to_value(message).unwrap())
        .collect();
    assert_eq!(held, saved);
}

/// An append that finds the log removed while it waited for the append lock
/// (a mark that passed the existence check, then lost the race to a delete)
/// says not found, makes no log and leaves no append lock behind.
#[test]
fn an_append_to_a_log_removed_while_it_waited_is_not_found() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("one.jsonl");
    std::fs::write(&path, "{}\n").unwrap();
    // Hold the append lock, as another append would.
    let sidecar = secure_storage::open_private_lock(&log::append_lock_path(&path)).unwrap();
    sidecar.lock().unwrap();
    let waiting = {
        let path = path.clone();
        std::thread::spawn(move || log::append(&path, false, |_| Ok(("{}\n".to_string(), ()))))
    };
    std::thread::sleep(Duration::from_millis(100));
    std::fs::remove_file(&path).unwrap();
    drop(sidecar);
    let error = waiting.join().unwrap().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(!path.exists());
    assert!(!log::append_lock_path(&path).exists());
    // One removed before it asked is not found at once.
    let error = log::append(&path, false, |_| Ok((String::new(), ()))).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}

/// Two deletes of one session at once, from two stores: one removes it, the
/// other finds nothing, neither fails, and no lock file is left.
#[tokio::test]
async fn two_deletes_racing_remove_once_and_leave_no_lock_file() {
    for _ in 0..10 {
        let (sessions, store) = saved_store(&["one"]).await;
        let other = SessionStore::new(sessions.path().to_path_buf());
        let (a, b) = tokio::join!(store.delete("one", None), other.delete("one", None));
        let removed = [a.unwrap(), b.unwrap()];
        assert_eq!(removed.iter().filter(|r| r.is_some()).count(), 1);
        for leftover in ["one.jsonl", "one.lock", "one.jsonl.lock"] {
            assert!(!sessions.path().join(leftover).exists(), "{leftover}");
        }
    }
}

/// Archived, a crash before its `pinned: null`, then restored: the old pin
/// does not come back.
#[tokio::test]
async fn a_pin_does_not_come_back_after_a_crash_between_archive_and_unpin() {
    let (sessions, store) = saved_store(&["one"]).await;
    append_line(
        sessions.path(),
        "one",
        "{\"type\":\"pinned\",\"at\":\"2026-12-02T00:00:00Z\",\"pinned\":5}\n\
         {\"type\":\"archived\",\"at\":\"2026-12-02T00:00:01Z\",\"archived\":true}\n\
         {\"type\":\"archived\",\"at\":\"2026-12-02T00:00:02Z\",\"archived\":false}\n",
    );
    let meta = store.meta("one").await.unwrap();
    assert!(!meta.archived);
    assert_eq!(meta.pinned, None);
}

mod indexed;
