use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{
    Capability, CapabilityContext, ChangeKind, MemoryError, Provided, SessionLayout, SessionMemory,
    SessionState, WorkingSet, WorkingSetError,
};
use model::Message;

use crate::LocalIo;

/// Session memory that only knows where a session's files live.
struct Layouts;

#[async_trait]
impl SessionMemory for Layouts {
    async fn reserve_session_id(&self, _cwd: &std::path::Path) -> Result<String, MemoryError> {
        Ok("s1".into())
    }
    async fn save_transcript(
        &self,
        _session_id: &str,
        _messages: &[Message],
        _model: &str,
        _cwd: &str,
    ) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn list_sessions(&self, _limit: usize) -> Vec<capabilities_core::SessionMeta> {
        Vec::new()
    }
    async fn set_title(&self, _session_id: &str, _title: &str) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn set_archived(&self, _session_id: &str, _archived: bool) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn set_pinned(&self, _session_id: &str, _pinned: bool) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        Err(MemoryError::NotFound(session_id.into()))
    }
    async fn delete_session(&self, _session_id: &str) -> Result<bool, MemoryError> {
        Ok(false)
    }
    fn layout(&self, session_id: &str) -> Option<SessionLayout> {
        SessionLayout::under(std::path::Path::new(".lulu/sessions"), session_id)
    }
}

struct Session {
    dir: tempfile::TempDir,
    io: LocalIo,
}

impl Session {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
            .unwrap()
            .without_sandbox();
        Self { dir, io }
    }

    /// A context for session `id`, with `state` as its capability state: a
    /// resumed session is the same id and files with a fresh state.
    fn ctx(&self, state: SessionState) -> CapabilityContext {
        let mut ctx = CapabilityContext::detached();
        ctx.session.id = Arc::from("s1");
        ctx.session.state = state;
        ctx.session.workspace_dirs = Arc::from([self.dir.path().to_path_buf()]);
        ctx.session.memory = Some(Arc::new(Layouts));
        ctx
    }

    fn file(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }

    fn put(&self, name: &str, content: &str) {
        std::fs::write(self.file(name), content).unwrap();
    }

    fn text(&self, name: &str) -> String {
        std::fs::read_to_string(self.file(name)).unwrap()
    }

    async fn call(&self, ctx: &CapabilityContext, tool: &str, args: serde_json::Value) -> String {
        let tools = self.io.tools();
        let tool = tools.iter().find(|listed| listed.def.name == tool).unwrap();
        (tool.handler)(ctx.clone(), args).await.unwrap()
    }

    async fn rows(&self, ctx: &CapabilityContext) -> Vec<(String, ChangeKind, usize, usize, u32)> {
        Provided::of(&self.io)
            .take::<dyn WorkingSet>()
            .unwrap()
            .changes(ctx)
            .await
            .into_iter()
            .map(|file| (file.path, file.kind, file.added, file.removed, file.writes))
            .collect()
    }

    fn status(&self, ctx: &CapabilityContext) -> String {
        self.io
            .status_rows(ctx)
            .into_iter()
            .find(|row| row.field == "changed files")
            .unwrap()
            .value
    }
}

/// The scripted session every test below builds on: a read, a rewrite, a new
/// file and an edit by tools; a `bash` write and an outside edit that are not
/// the session's.
async fn script(session: &Session, ctx: &CapabilityContext) {
    session.put("a.txt", "one\ntwo\n");
    session.put("keep.txt", "alpha\nbeta\n");
    session.put("untouched.txt", "same\n");
    session.put("outside.txt", "before\n");
    session
        .call(ctx, "read", serde_json::json!({"path": "a.txt"}))
        .await;
    session
        .call(
            ctx,
            "write",
            serde_json::json!({"path": "a.txt", "content": "one\nTWO\nthree\n"}),
        )
        .await;
    session
        .call(
            ctx,
            "write",
            serde_json::json!({"path": "new.txt", "content": "x\n"}),
        )
        .await;
    session
        .call(
            ctx,
            "edit",
            serde_json::json!({"path": "keep.txt", "old_str": "beta", "new_str": "gamma"}),
        )
        .await;
    session
        .call(
            ctx,
            "bash",
            serde_json::json!({"command": "echo hi > bashed.txt"}),
        )
        .await;
    session.put("outside.txt", "after\n");
}

#[tokio::test]
async fn a_scripted_sessions_record_matches_its_writes() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    script(&session, &ctx).await;

    assert_eq!(
        session.rows(&ctx).await,
        [
            ("a.txt".to_string(), ChangeKind::Modified, 2, 1, 1),
            ("keep.txt".to_string(), ChangeKind::Modified, 1, 1, 1),
            ("new.txt".to_string(), ChangeKind::Added, 1, 0, 1),
        ],
        "the files the tools wrote, not the bash run's or the outside edit"
    );
    assert_eq!(session.status(&ctx), "3 (2 modified, 1 added)");
}

#[tokio::test]
async fn a_file_has_the_content_the_session_first_saw_as_its_base() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    session.put("a.txt", "one\ntwo\n");
    session
        .call(&ctx, "read", serde_json::json!({"path": "a.txt"}))
        .await;
    // Changed outside the session after it read the file, before it wrote.
    session.put("a.txt", "one\nOUTSIDE\n");
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "a.txt", "content": "new\n"}),
        )
        .await;
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "a.txt", "content": "newer\n"}),
        )
        .await;

    let sides = Provided::of(&session.io)
        .take::<dyn WorkingSet>()
        .unwrap()
        .sides(&ctx, "a.txt")
        .await
        .unwrap();
    assert_eq!(sides.base.as_deref(), Some(b"one\ntwo\n".as_slice()));
    assert_eq!(sides.current.as_deref(), Some(b"newer\n".as_slice()));
    assert_eq!(session.rows(&ctx).await[0].4, 2, "both writes are counted");

    // A file the session never read has the content just before its write.
    session.put("b.txt", "kept\n");
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "b.txt", "content": "changed\n"}),
        )
        .await;
    let sides = Provided::of(&session.io)
        .take::<dyn WorkingSet>()
        .unwrap()
        .sides(&ctx, "b.txt")
        .await
        .unwrap();
    assert_eq!(sides.base.as_deref(), Some(b"kept\n".as_slice()));
}

#[tokio::test]
async fn a_revert_restores_the_base_and_is_itself_recorded() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    script(&session, &ctx).await;
    let working_set = Provided::of(&session.io).take::<dyn WorkingSet>().unwrap();

    let plan = working_set.revert_plan(&ctx, "a.txt").await.unwrap();
    assert_eq!(
        (plan.path.as_str(), plan.content.as_str()),
        ("a.txt", "one\ntwo\n")
    );
    working_set.revert(&ctx, "a.txt").await.unwrap();
    assert_eq!(session.text("a.txt"), "one\ntwo\n");
    assert_eq!(
        session
            .rows(&ctx)
            .await
            .iter()
            .map(|row| row.0.as_str())
            .collect::<Vec<_>>(),
        ["keep.txt", "new.txt"],
        "a file put back is no longer a change"
    );

    // The revert counted as a write: the next change shows two before it.
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "a.txt", "content": "again\n"}),
        )
        .await;
    let rows = session.rows(&ctx).await;
    assert_eq!(
        rows[0],
        ("a.txt".to_string(), ChangeKind::Modified, 1, 2, 3)
    );
    let sides = working_set.sides(&ctx, "a.txt").await.unwrap();
    assert_eq!(sides.base.as_deref(), Some(b"one\ntwo\n".as_slice()));

    // Reverting a file the session created removes it, and that is recorded.
    working_set.revert(&ctx, "new.txt").await.unwrap();
    assert!(!session.file("new.txt").exists());
    assert_eq!(session.status(&ctx), "2 (2 modified)");
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "new.txt", "content": "z\n"}),
        )
        .await;
    assert!(session.rows(&ctx).await.contains(&(
        "new.txt".to_string(),
        ChangeKind::Added,
        1,
        0,
        3
    )));
}

#[tokio::test]
async fn a_tracked_file_that_is_gone_is_deleted_and_a_revert_brings_it_back() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    session.put("a.txt", "one\n");
    session
        .call(
            &ctx,
            "edit",
            serde_json::json!({"path": "a.txt", "old_str": "one", "new_str": "two"}),
        )
        .await;
    session
        .call(&ctx, "bash", serde_json::json!({"command": "rm a.txt"}))
        .await;

    assert_eq!(
        session.rows(&ctx).await,
        [("a.txt".to_string(), ChangeKind::Deleted, 0, 1, 1)]
    );
    // `/status` counts from the record, which a `bash` run did not touch.
    assert_eq!(session.status(&ctx), "1 (1 modified)");
    Provided::of(&session.io)
        .take::<dyn WorkingSet>()
        .unwrap()
        .revert(&ctx, "a.txt")
        .await
        .unwrap();
    assert_eq!(session.text("a.txt"), "one\n");
    assert_eq!(session.status(&ctx), "none");
}

#[tokio::test]
async fn a_revert_has_nothing_to_do_for_an_unknown_or_unchanged_file() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    session.put("a.txt", "one\n");
    session.put("b.txt", "one\n");
    session.put("c.txt", "one\n");
    // Written, then written back: the file is tracked and holds its base.
    for content in ["two\n", "one\n"] {
        session
            .call(
                &ctx,
                "write",
                serde_json::json!({"path": "b.txt", "content": content}),
            )
            .await;
    }
    // A write of what the file already holds touches nothing, so tracks nothing.
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "c.txt", "content": "one\n"}),
        )
        .await;
    let working_set = Provided::of(&session.io).take::<dyn WorkingSet>().unwrap();

    assert_eq!(
        working_set.revert(&ctx, "a.txt").await,
        Err(WorkingSetError::NotTracked("a.txt".into()))
    );
    assert_eq!(
        working_set.revert(&ctx, "c.txt").await,
        Err(WorkingSetError::NotTracked("c.txt".into()))
    );
    assert_eq!(
        working_set.revert_plan(&ctx, "b.txt").await,
        Err(WorkingSetError::Unchanged("b.txt".into())),
        "a write that left the content as it was is not a change"
    );
    assert_eq!(session.status(&ctx), "none");
}

#[tokio::test]
async fn a_resumed_session_keeps_its_working_set() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    script(&session, &ctx).await;
    let before = session.rows(&ctx).await;

    // `/resume`: the same session id and files, in a process with no state.
    let resumed = session.ctx(SessionState::new());
    assert_eq!(session.rows(&resumed).await, before);
    assert_eq!(session.status(&resumed), "3 (2 modified, 1 added)");
    let sides = Provided::of(&session.io)
        .take::<dyn WorkingSet>()
        .unwrap()
        .sides(&resumed, "a.txt")
        .await
        .unwrap();
    assert_eq!(sides.base.as_deref(), Some(b"one\ntwo\n".as_slice()));

    // A revert after the resume is recorded too.
    Provided::of(&session.io)
        .take::<dyn WorkingSet>()
        .unwrap()
        .revert(&resumed, "new.txt")
        .await
        .unwrap();
    let again = session.ctx(SessionState::new());
    assert_eq!(session.status(&again), "2 (2 modified)");
}

#[tokio::test]
async fn a_session_with_no_writes_says_none_and_each_session_has_its_own_record() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    assert_eq!(session.status(&ctx), "none");
    session.put("a.txt", "one\n");
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "a.txt", "content": "two\n"}),
        )
        .await;
    assert_eq!(session.status(&ctx), "1 (1 modified)");
    // Another session's state (a detached context has none saved) is empty.
    let other = CapabilityContext::detached();
    assert_eq!(session.status(&other), "none");
}

/// With two workspace folders (a project's sources), `/status` counts the
/// session's writes in both, and the record, kept under the first, still
/// holds both when the session is resumed.
#[tokio::test]
async fn the_status_row_counts_writes_in_every_folder() {
    let session = Session::new();
    let other = tempfile::tempdir().unwrap();
    let io = LocalIo::with_workspace(vec![
        session.dir.path().to_path_buf(),
        other.path().to_path_buf(),
    ])
    .unwrap()
    .without_sandbox();
    let ctx = |state| {
        let mut ctx = session.ctx(state);
        ctx.session.workspace_dirs =
            Arc::from([session.dir.path().to_path_buf(), other.path().to_path_buf()]);
        ctx
    };
    let status = |ctx: &CapabilityContext| {
        io.status_rows(ctx)
            .into_iter()
            .find(|row| row.field == "changed files")
            .unwrap()
            .value
    };
    let first = ctx(SessionState::new());
    let tools = io.tools();
    let write = tools
        .iter()
        .find(|listed| listed.def.name == "write")
        .unwrap();
    for path in [
        "a.txt".to_string(),
        other.path().join("b.txt").display().to_string(),
    ] {
        (write.handler)(
            first.clone(),
            serde_json::json!({"path": path, "content": "x\n"}),
        )
        .await
        .unwrap();
    }
    assert!(other.path().join("b.txt").exists());
    assert_eq!(status(&first), "2 (2 added)");
    assert!(!other.path().join(".lulu").exists(), "kept under the first");
    assert_eq!(status(&ctx(SessionState::new())), "2 (2 added)", "resumed");
}

#[tokio::test]
async fn a_write_that_fails_leaves_nothing_in_the_record() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    // A folder where the file would go: the write cannot replace it.
    std::fs::create_dir(session.file("folder")).unwrap();
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "folder", "content": "x\n"}),
        )
        .await;
    assert!(session.file("folder").is_dir(), "the write failed");
    session
        .call(
            &ctx,
            "edit",
            serde_json::json!({"path": "missing.txt", "old_str": "a", "new_str": "b"}),
        )
        .await;
    assert_eq!(session.status(&ctx), "none");
    assert!(session.rows(&ctx).await.is_empty());
    let resumed = session.ctx(SessionState::new());
    assert_eq!(session.status(&resumed), "none", "nor was it saved");
    assert!(session.rows(&resumed).await.is_empty());
}

/// The saved record sits where the session's own `write` tool can reach it,
/// so what it names is checked against the workspace when it is loaded.
#[tokio::test]
async fn a_saved_record_cannot_claim_a_file_outside_the_workspace() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    script(&session, &ctx).await;
    let index = session.file(".lulu/sessions/s1/changes/index.jsonl");
    let mut text = std::fs::read_to_string(&index).unwrap();
    text.push_str("{\"op\":\"begin\",\"path\":\"/etc/hosts\",\"base\":\"absent\"}\n");
    text.push_str("{\"op\":\"begin\",\"path\":\"/etc/passwd\",\"base\":\"unavailable\"}\n");
    std::fs::write(&index, text).unwrap();

    let resumed = session.ctx(SessionState::new());
    assert_eq!(session.status(&resumed), "3 (2 modified, 1 added)");
    let paths: Vec<String> = session
        .rows(&resumed)
        .await
        .into_iter()
        .map(|row| row.0)
        .collect();
    assert_eq!(paths, ["a.txt", "keep.txt", "new.txt"]);
    let working_set = Provided::of(&session.io).take::<dyn WorkingSet>().unwrap();
    assert_eq!(
        working_set.sides(&resumed, "/etc/hosts").await,
        Err(WorkingSetError::NotTracked("/etc/hosts".into()))
    );
}

/// A revert puts back the file as the session read it, so it also drops a
/// change made outside the session: between the read and the first write, or
/// after the last write. Both are found from the record and the disk, and a
/// file the session alone changed has none.
#[tokio::test]
async fn what_a_revert_would_discard_that_is_not_the_sessions_is_found() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    let working_set = Provided::of(&session.io).take::<dyn WorkingSet>().unwrap();
    let write = |name: &'static str, content: &'static str| serde_json::json!({"path": name, "content": content});

    // Changed in an editor between the read and the first write.
    session.put("drift.txt", "one\n");
    session
        .call(&ctx, "read", serde_json::json!({"path": "drift.txt"}))
        .await;
    session.put("drift.txt", "editor\n");
    session
        .call(&ctx, "write", write("drift.txt", "session\n"))
        .await;
    // Written by the session alone, then changed in an editor.
    session.put("late.txt", "one\n");
    session
        .call(&ctx, "write", write("late.txt", "session\n"))
        .await;
    session.put("late.txt", "editor\n");
    // Written by the session alone.
    session.put("clean.txt", "one\n");
    session
        .call(&ctx, "write", write("clean.txt", "session\n"))
        .await;
    // Created by the session, then edited outside.
    session
        .call(&ctx, "write", write("new.txt", "session\n"))
        .await;
    session.put("new.txt", "editor\n");

    let outside = |sides: capabilities_core::FileSides| sides.outside;
    let sides = |name: &'static str| {
        let working_set = working_set.clone();
        let ctx = ctx.clone();
        async move { outside(working_set.sides(&ctx, name).await.unwrap()) }
    };
    let drift = sides("drift.txt").await;
    assert_eq!(
        (drift.before_first_write, drift.since_last_write),
        (true, false)
    );
    let late = sides("late.txt").await;
    assert_eq!(
        (late.before_first_write, late.since_last_write),
        (false, true)
    );
    assert!(!sides("clean.txt").await.any());
    assert!(sides("new.txt").await.since_last_write);

    // The mark is saved with the record: a resumed session still has it.
    let resumed = session.ctx(SessionState::new());
    let sides = working_set.sides(&resumed, "drift.txt").await.unwrap();
    assert!(sides.outside.before_first_write);
}

/// A subscriber hears each write and each revert, as a row of the Changes
/// tab; a path the revert puts back, or that leaves the record, comes with no
/// row. Nobody is told twice of what they did not ask for, and a record
/// nobody listens to works nothing out.
#[tokio::test]
async fn a_subscriber_hears_every_write_and_revert() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    let working_set = Provided::of(&session.io).take::<dyn WorkingSet>().unwrap();
    session.put("a.txt", "one\ntwo\n");
    // Before anyone listens: not announced.
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "early.txt", "content": "x\n"}),
        )
        .await;
    let mut heard = working_set.subscribe(&ctx).await;
    assert!(heard.try_recv().is_err());

    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "a.txt", "content": "one\nTWO\nthree\n"}),
        )
        .await;
    let event = heard.recv().await.unwrap();
    assert_eq!(event.path, "a.txt");
    let file = event.file.expect("the file differs from its base");
    assert_eq!(
        (file.kind, file.added, file.removed, file.writes),
        (ChangeKind::Modified, 2, 1, 1)
    );

    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "b.txt", "content": "b\n"}),
        )
        .await;
    let event = heard.recv().await.unwrap();
    assert_eq!(
        event.file.map(|file| (file.path, file.kind)),
        Some(("b.txt".to_string(), ChangeKind::Added))
    );

    // Reverts are writes of the session's too.
    working_set.revert(&ctx, "a.txt").await.unwrap();
    let event = heard.recv().await.unwrap();
    assert_eq!((event.path.as_str(), event.file), ("a.txt", None));
    working_set.revert(&ctx, "b.txt").await.unwrap();
    let event = heard.recv().await.unwrap();
    assert_eq!((event.path.as_str(), event.file), ("b.txt", None));
    assert!(heard.try_recv().is_err(), "one event per change");

    // A write that fails drops its path from the record, and says so.
    session.put("c.txt", "c\n");
    std::fs::create_dir(session.file("dir")).unwrap();
    let tools = session.io.tools();
    let write = tools
        .iter()
        .find(|listed| listed.def.name == "write")
        .unwrap();
    let _ = (write.handler)(
        ctx.clone(),
        serde_json::json!({"path": "dir", "content": "x"}),
    )
    .await;

    // The stream ends with the record (what was still to be told comes first,
    // and says no file differs).
    ctx.session.state.clear();
    drop(ctx);
    while let Some(event) = heard.recv().await {
        assert_eq!(event.file, None, "{event:?}");
    }
}

/// A revert puts the base back, and with it drops the editor's change the
/// first write found: when the model writes the file again, the next revert
/// has nothing outside the session to warn of. The mark is saved as well.
#[tokio::test]
async fn a_revert_clears_what_it_discarded_from_the_warning() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    let working_set = Provided::of(&session.io).take::<dyn WorkingSet>().unwrap();
    session.put("a.txt", "one\n");
    session
        .call(&ctx, "read", serde_json::json!({"path": "a.txt"}))
        .await;
    session.put("a.txt", "editor\n");
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "a.txt", "content": "session\n"}),
        )
        .await;
    let outside = working_set.sides(&ctx, "a.txt").await.unwrap().outside;
    assert!(outside.before_first_write);

    working_set.revert(&ctx, "a.txt").await.unwrap();
    session
        .call(
            &ctx,
            "write",
            serde_json::json!({"path": "a.txt", "content": "again\n"}),
        )
        .await;
    let outside = working_set.sides(&ctx, "a.txt").await.unwrap().outside;
    assert!(!outside.any(), "{outside:?}");

    let resumed = session.ctx(SessionState::new());
    let outside = working_set.sides(&resumed, "a.txt").await.unwrap().outside;
    assert!(!outside.any(), "a resumed record agrees: {outside:?}");
}

/// A tool's write does not wait for the comparison: the file is read and
/// compared a moment later, once for the writes that came meanwhile, and what
/// is told in the end is the file as it stands.
#[tokio::test]
async fn a_burst_of_writes_to_one_file_is_told_as_it_ends() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::new());
    let working_set = Provided::of(&session.io).take::<dyn WorkingSet>().unwrap();
    session.put("a.txt", "base\n");
    let mut heard = working_set.subscribe(&ctx).await;
    for n in 1..=5 {
        session
            .call(
                &ctx,
                "write",
                serde_json::json!({"path": "a.txt", "content": format!("v{n}\n")}),
            )
            .await;
    }
    let mut told = 0;
    let last = loop {
        let event = heard.recv().await.unwrap();
        told += 1;
        let file = event.file.expect("the file differs from its base");
        if file.writes == 5 {
            break file;
        }
    };
    assert!(told < 5, "the burst is not told write by write: {told}");
    assert_eq!((last.path.as_str(), last.added), ("a.txt", 1));
}

/// The `read` tool itself, with the session's layout from its context: a saved
/// output asked for under another folder is refused with the path to pass,
/// and that path is then read.
#[tokio::test]
async fn read_answers_a_saved_output_asked_for_elsewhere_with_its_path() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::default());
    let spill = ".lulu/sessions/s1/tool-cache/run-1-call_1.txt";
    std::fs::create_dir_all(session.file(".lulu/sessions/s1/tool-cache")).unwrap();
    session.put(spill, "saved line\n");
    let elsewhere = tempfile::tempdir().unwrap();
    let asked = elsewhere.path().join(spill).display().to_string();

    let refused = session
        .call(&ctx, "read", serde_json::json!({"path": asked}))
        .await;
    assert!(
        refused.contains(&format!("Pass path \\\"{spill}\\\".")),
        "{refused}"
    );
    let read = session
        .call(&ctx, "read", serde_json::json!({"path": spill}))
        .await;
    assert!(read.contains("saved line"), "{read}");
}
