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
                .save(
                    &self.lock,
                    ToSave {
                        messages,
                        model_name: "m",
                        cwd: "/w",
                        session_id: &id,
                        tip: self.tip.take(),
                    },
                )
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
    metas.into_iter().map(|meta| meta.id).collect()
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
        .save(
            &lock,
            ToSave {
                messages: &[Message::user("first")],
                model_name: "m",
                cwd: "/a",
                session_id: "one",
                tip: None,
            },
        )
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
            ToSave {
                messages: &[Message::user("hi")],
                model_name: "m",
                cwd: "/work/space",
                session_id: "gone",
                tip: None,
            },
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

mod indexed;
mod save_span;
mod writers;
