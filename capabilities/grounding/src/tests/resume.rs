//! The unshown-citation rule in a resumed session: the record of what the tools
//! showed is rebuilt from the session's journal. Session 1ead766d read
//! `source.rs:200-270` in its second turn; resumed in a new process, its fourth
//! turn's `grep` showed line 493 of the file, and the answer's honest
//! `source.rs:200-270` was sent back as never shown.

use super::*;
use async_trait::async_trait;
use capabilities_core::history::{self, HistoryEvent, HistoryKind, ReadCoverage};
use capabilities_core::{
    FinishHooks, MemoryError, SessionLayout, SessionMemory, SessionMeta, SessionState, ToolGates,
    ToolResultHooks, TurnHooks,
};
use model::Message;
use serde_json::json;
use std::fmt::Write as _;
use std::path::Path;

const SESSION: &str = "20261208-130513-resume-1ead766d";
const SOURCE: &str = "capabilities/plugins/src/source.rs";
const REVIEW: &str = "clients/app/src/review.rs";

/// Session memory that only knows where a session's files live.
struct Layouts;

#[async_trait]
impl SessionMemory for Layouts {
    async fn reserve_session_id(&self, _cwd: &Path) -> Result<String, MemoryError> {
        Ok(SESSION.into())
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
    async fn list_sessions(&self, _limit: usize) -> Vec<SessionMeta> {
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
        SessionLayout::under(Path::new(".lulu/sessions"), session_id)
    }
}

fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp workspace");
    for (path, total) in [(SOURCE, 529), (REVIEW, 410)] {
        let mut text = String::new();
        for n in 1..=total {
            let _ = writeln!(text, "// line {n}");
        }
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// A context of the session in a process: a fresh session state, as a new
/// process has.
fn context(dir: &Path) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.to_path_buf()]);
    ctx.session.id = Arc::from(SESSION);
    ctx.session.memory = Some(Arc::new(Layouts));
    ctx.session.state = SessionState::new();
    ctx
}

fn layout() -> SessionLayout {
    Layouts.layout(SESSION).expect("a layout")
}

/// Journal `event` as the run loop does after a call.
fn journal(dir: &Path, event: &HistoryEvent) {
    history::append_event_nofollow(dir, &layout(), event).expect("journaled");
}

fn tool_event(tool: &str) -> HistoryEvent {
    let mut event = HistoryEvent::new(SESSION, "run-earlier", 1, HistoryKind::ToolCompleted);
    event.tool = Some(tool.to_string());
    event.status = Some("ok".to_string());
    event
}

fn read_event(path: &str, total: usize, ranges: &[(usize, usize)]) -> HistoryEvent {
    let mut event = tool_event("read");
    event.path = Some(path.to_string());
    event.coverage = Some(ReadCoverage {
        ranges: ranges.to_vec(),
        total,
    });
    event
}

/// What the earlier process ran: the user's request, and a read of
/// `source.rs:200-270`.
fn the_earlier_turn(dir: &Path) {
    journal(
        dir,
        &HistoryEvent::new(SESSION, "run-earlier", 0, HistoryKind::UserRequest),
    );
    journal(dir, &read_event(SOURCE, 529, &[(200, 270)]));
}

/// The resumed turn's search, which shows line 493 of `source.rs` and line
/// 277 of `review.rs`.
async fn the_resumed_search(capability: &GroundingCapability, ctx: &CapabilityContext) {
    capability.before_turn(ctx).await.unwrap();
    let mut args = json!({ "pattern": "Command::new" });
    let _ = capability
        .before_tool(ctx, "text_search", true, &mut args)
        .await;
    let hits = format!(
        "{SOURCE}:493:        let mut quick = Command::new(\"sh\");\n\
         {REVIEW}:277:        Command::new(\"git\")"
    );
    let mut result = json!({
        "code": "ok",
        "summary": "2 hits",
        "data": {"hits": hits, "total": 2}
    })
    .to_string();
    capability
        .after_tool(ctx, "text_search", &args, &mut result)
        .await;
}

#[tokio::test]
async fn a_read_before_the_resume_backs_its_citation() {
    let dir = workspace();
    the_earlier_turn(dir.path());
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    the_resumed_search(&capability, &ctx).await;
    let answer = "The plugin source is fetched with a pinned revision (`source.rs:200-270`), \
                  and a quick check spawns `sh` (`source.rs:493`).";
    assert!(
        matches!(
            capability.before_finish(&ctx, answer).await,
            OutputVerdict::Accept
        ),
        "the read before the resume shows 200-270"
    );
    assert_eq!(capability.finish_note(&ctx, answer).await, None);
}

#[tokio::test]
async fn lines_no_call_showed_are_still_sent_back_after_a_resume() {
    let dir = workspace();
    the_earlier_turn(dir.path());
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    the_resumed_search(&capability, &ctx).await;
    let answer = "A fallback runs the source's build script (`source.rs:400-420`).";
    let message = match capability.before_finish(&ctx, answer).await {
        OutputVerdict::Retry(message) => message,
        OutputVerdict::Accept => panic!("400-420 was never shown"),
    };
    assert!(
        message.contains(
            "`source.rs:400-420` (the answer): the tools showed you only lines 200-270 and 493 \
             of `capabilities/plugins/src/source.rs`."
        ),
        "{message}"
    );
}

/// A shell line before the resume may have printed any file, and the
/// journal keeps no output of it: lines it may have shown are not sent back.
/// A search is held to the folder it searched.
#[tokio::test]
async fn lines_a_call_before_the_resume_may_have_shown_are_not_sent_back() {
    let dir = workspace();
    the_earlier_turn(dir.path());
    let mut search = tool_event("text_search");
    search.path = Some("clients".to_string());
    journal(dir.path(), &search);
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    the_resumed_search(&capability, &ctx).await;
    let answer = "The review card commits with `git` (`review.rs:260-300`).";
    assert!(
        matches!(
            capability.before_finish(&ctx, answer).await,
            OutputVerdict::Accept
        ),
        "the search of clients/ may have shown 260-300"
    );
    let unsearched = "A fallback runs the source's build script (`source.rs:400-420`).";
    assert!(matches!(
        capability.before_finish(&ctx, unsearched).await,
        OutputVerdict::Retry(_)
    ));

    let dir = workspace();
    the_earlier_turn(dir.path());
    let mut grep = tool_event("bash");
    grep.command = Some("grep -rn 'Command::new' capabilities".to_string());
    journal(dir.path(), &grep);
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    the_resumed_search(&capability, &ctx).await;
    assert!(matches!(
        capability.before_finish(&ctx, unsearched).await,
        OutputVerdict::Accept
    ));
}

/// A shell line before the resume may have shown only what its programs
/// print: one that prints no file, or other files, leaves the record's
/// partial read of `source.rs` held to; one that may print any file (a test
/// run) does not.
#[tokio::test]
async fn a_shell_line_before_the_resume_counts_for_what_it_may_have_printed() {
    let unread = "A fallback runs the source's build script (`source.rs:400-420`).";
    let head = "The file opens with the source's imports (`source.rs:40`).";
    for (command, may_have_shown) in [
        ("git status --short && git log --oneline -3", false),
        (
            "ls capabilities/plugins/src && wc -l capabilities/plugins/src/*.rs",
            false,
        ),
        ("sed -n '1,120p' clients/app/src/review.rs", false),
        ("grep -rn 'Command::new' clients", false),
        ("sort < clients/app/src/review.rs | uniq -c", false),
        ("git status -sb && git log --stat -3", false),
        ("cat capabilities/plugins/src/source.rs", true),
        ("head -80 < capabilities/plugins/src/source.rs", true),
        ("grep -n Command < capabilities/plugins/src/source.rs", true),
        ("git log -p -3", true),
        ("git status -v", true),
        ("git add -p", true),
        ("cargo test -p plugins 2>&1 | tail -40", true),
    ] {
        let dir = workspace();
        the_earlier_turn(dir.path());
        let mut shell = tool_event("bash");
        shell.command = Some(command.to_string());
        journal(dir.path(), &shell);
        let ctx = context(dir.path());
        let capability = GroundingCapability::new();
        the_resumed_search(&capability, &ctx).await;
        for answer in [unread, head] {
            let verdict = capability.before_finish(&ctx, answer).await;
            if may_have_shown {
                assert!(matches!(verdict, OutputVerdict::Accept), "{command}");
            } else {
                assert!(matches!(verdict, OutputVerdict::Retry(_)), "{command}");
            }
        }
    }
}

/// The record is rebuilt once, when the process first runs a turn of the
/// session: a new session's journal holds no call, and what the journal
/// gains afterwards is this process's own calls, which the record has.
#[tokio::test]
async fn the_record_is_rebuilt_once_a_process() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
    read(&capability, &ctx, SOURCE, 529).await;
    the_earlier_turn(dir.path());
    capability.before_turn(&ctx).await.unwrap();
    assert!(
        matches!(
            capability
                .before_finish(&ctx, "The quick check spawns `sh` (`source.rs:440-460`).")
                .await,
            OutputVerdict::Accept
        ),
        "the read of this process stands"
    );
    assert!(
        matches!(
            capability
                .before_finish(&ctx, "It pins the revision (`source.rs:200-270`).")
                .await,
            OutputVerdict::Retry(_)
        ),
        "the journal is not read again"
    );
}

/// A read of lines 430-470 of `path`, this process's own.
async fn read(capability: &GroundingCapability, ctx: &CapabilityContext, path: &str, total: usize) {
    let mut args = json!({ "path": path });
    let _ = capability.before_tool(ctx, "read", true, &mut args).await;
    let mut result = json!({
        "code": "ok",
        "summary": format!("FILE {path}"),
        "data": {"path": path, "lines": total, "excerpt_ranges": [[430, 470]]}
    })
    .to_string();
    capability.after_tool(ctx, "read", &args, &mut result).await;
}
