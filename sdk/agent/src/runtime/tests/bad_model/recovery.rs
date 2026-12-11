//! The way back from an unfinished turn (#58), with the session around the
//! run: turns go through the bundle's conversation layer over the real
//! memory capability, so what is loaded, resumed and saved is what a user of
//! `lulu` gets. The next message resumes an unfinished turn whatever its
//! words; a second stall gives up; errored and cancelled turns resume the
//! same way; `/retry` starts the question over.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;
use crate::{AgentBundle, TurnEnd, TurnError, TurnRequest};
use capability_permission::PermissionConfigExt as _;

const QUESTION: &str = "what is in notes.md?";

/// What opens the note on a resumed turn, and what names it.
const RESUME_OPEN: &str = "<lulu_notice kind=\"unfinished_turn\">";
const RESUME_KIND: &str = "kind=\"unfinished_turn\"";

/// A session over a fresh workspace holding `notes.md`: the bad-model runner
/// plus the memory capability, whose transcripts stay in the workspace.
struct Session {
    dir: tempfile::TempDir,
    bundle: AgentBundle,
    id: String,
    requests: Arc<Mutex<Vec<CompletionRequest>>>,
}

impl Session {
    fn new(model: ScriptedModel, id: &str) -> Self {
        Self::in_mode(model, id, None)
    }

    /// [`Self::new`] with the permission mode the config names (`bypass`
    /// lets the scripted model run a command that changes the machine).
    fn in_mode(model: ScriptedModel, id: &str, mode: Option<&str>) -> Self {
        Self::capped(model, id, mode, 60)
    }

    /// [`Self::in_mode`] with the turn's step limit set to `cap`.
    fn capped(model: ScriptedModel, id: &str, mode: Option<&str>, cap: u32) -> Self {
        Self::built(model, id, mode, cap, None)
    }

    /// [`Self::in_mode`] with the shell's foreground budget, and so a
    /// `wait`, `secs` long.
    fn with_foreground(model: ScriptedModel, id: &str, mode: &str, secs: u64) -> Self {
        Self::built(model, id, Some(mode), 60, Some(secs))
    }

    fn built(
        model: ScriptedModel,
        id: &str,
        mode: Option<&str>,
        cap: u32,
        foreground_secs: Option<u64>,
    ) -> Self {
        let dir = tempfile::tempdir().expect("temp workspace");
        std::fs::write(dir.path().join("notes.md"), "alpha-marker\n").expect("fixture");
        let requests = model.requests.clone();
        let mut io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
            .expect("a workspace root")
            .without_sandbox();
        if let Some(secs) = foreground_secs {
            io = io.with_foreground_secs(secs);
        }
        let memory = capability_memory::MemoryCapability::with_file_backend(
            dir.path().join(".session-records"),
        );
        let mut builder = Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(cap);
        for tool in io.tools() {
            builder = builder.tool(tool);
        }
        let permission = PermissionCapability::default();
        if let Some(mode) = mode {
            let mut cfg = config::Config::default();
            cfg.set_permission_mode(mode);
            permission.configure(&cfg);
        }
        let runner = Arc::new(
            builder
                .capabilities(vec![
                    Arc::new(io) as Arc<dyn Capability>,
                    capability_sanitizer::register(),
                    Arc::new(memory),
                    capability_grounding::register(),
                    Arc::new(permission),
                ])
                .build()
                .expect("test agent has a model"),
        );
        let bundle = AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(model::ModelRef::new(
                model::ProviderName::openai(),
                "scripted",
            )),
            None,
            vec![dir.path().to_path_buf()],
        )
        .expect("test bundle has unambiguous singleton resources");
        Self {
            dir,
            bundle,
            id: id.to_string(),
            requests,
        }
    }

    fn request(&self, text: &str, retry: bool) -> TurnRequest {
        TurnRequest {
            session_id: self.id.clone(),
            run_id: crate::tool_offload::new_run_id(),
            text: text.to_string(),
            images: Vec::new(),
            approval: Arc::new(capabilities_core::DeniedApproval),
            cleanup_tracker: capabilities_core::AsyncCleanupTracker::default(),
            retry,
        }
    }

    /// Run one turn and save it, as the session layer does: a settled turn
    /// is recorded, a failed run is recorded with its marker.
    async fn turn(&self, text: &str, retry: bool) -> Option<Ended> {
        self.run(self.request(text, retry)).await
    }

    /// [`Self::turn`] for a message that carries images.
    async fn turn_with_images(&self, text: &str, images: Vec<Part>) -> Option<Ended> {
        let mut request = self.request(text, false);
        request.images = images;
        self.run(request).await
    }

    async fn run(&self, request: TurnRequest) -> Option<Ended> {
        let text = request.text.clone();
        let text = text.as_str();
        let run_id = request.run_id.clone();
        match self.bundle.run_turn(request, None).await {
            Ok(TurnEnd::Settled(settled)) => {
                let kept = Ended {
                    output: settled.output().to_string(),
                    incomplete: settled.incomplete().cloned(),
                };
                let record = self.bundle.record_turn(settled).await;
                self.save(record).await;
                Some(kept)
            }
            Ok(TurnEnd::Deferred(_)) => panic!("nothing here defers"),
            Err(TurnError::Agent(_)) => {
                let record = self
                    .bundle
                    .record_errored_turn(&self.id, &run_id, text, Vec::new())
                    .await
                    .expect("the conversation reads");
                self.save(record).await;
                None
            }
            Err(error) => panic!("the conversation loads: {error}"),
        }
    }

    /// Start a turn, give up on it, and record it cancelled, as the session
    /// layer does when the user presses Esc.
    async fn cancelled_turn(&self, text: &str) {
        self.cancelled_turn_after(text, std::time::Duration::from_millis(200))
            .await;
    }

    /// [`Self::cancelled_turn`] with the stop made after `wait`: a turn that
    /// starts a background job needs more than the job's 2 s grace.
    async fn cancelled_turn_after(&self, text: &str, wait: std::time::Duration) {
        let request = self.request(text, false);
        let run_id = request.run_id.clone();
        let cleanup = request.cleanup_tracker.clone();
        let run = self.bundle.run_turn(request, None);
        assert!(
            tokio::time::timeout(wait, run).await.is_err(),
            "the hanging turn is cancelled"
        );
        cleanup.wait().await;
        self.bundle.end_run_jobs(&self.id, &run_id).await;
        let record = self
            .bundle
            .record_cancelled_turn(&self.id, &run_id, text, Vec::new(), None)
            .await
            .expect("the conversation reads");
        self.save(record).await;
    }

    async fn save(&self, record: crate::TurnRecord) {
        assert!(matches!(self.bundle.save_turn(record).await, Some(Ok(_))));
    }

    /// Every request the model has received so far.
    fn requests(&self) -> Vec<CompletionRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// The saved conversation's messages, as text.
    async fn transcript(&self) -> Vec<String> {
        let memory = self.bundle.session_memory().expect("memory is loaded");
        memory
            .load_transcript(&self.id)
            .await
            .expect("the conversation was saved")
            .iter()
            .map(Message::text_content)
            .collect()
    }

    fn journal(&self) -> Vec<history::HistoryEvent> {
        let memory = self.bundle.session_memory().expect("memory is loaded");
        let layout = memory.layout(&self.id).expect("valid test session id");
        history::read_events_nofollow(self.dir.path(), &layout).expect("journal reads")
    }
}

/// How a turn ended: its answer, or why it stopped.
struct Ended {
    output: String,
    incomplete: Option<TurnIncomplete>,
}

impl Ended {
    fn output(&self) -> &str {
        &self.output
    }

    fn incomplete(&self) -> Option<&TurnIncomplete> {
        self.incomplete.as_ref()
    }
}

/// What the user's message of `request` says, without the context the
/// capabilities add for that request alone.
fn last_message(request: &CompletionRequest) -> String {
    let text = request
        .messages
        .last()
        .map(Message::text_content)
        .unwrap_or_default();
    let header = format!("\n\n{}", capabilities_core::TAIL_CONTEXT_OPEN);
    text.split(&header).next().unwrap_or_default().to_string()
}

/// Whether any message of `request` contains `needle`.
fn mentions(request: &CompletionRequest, needle: &str) -> bool {
    request
        .messages
        .iter()
        .any(|message| message.text_content().contains(needle))
}

/// The tail says nothing the request already says (#677): the first request
/// of a fresh turn carries no task-state block (the question is the message
/// right above it, and nothing else is observed yet), and the next carries
/// what the turn read, not the question again.
#[tokio::test]
async fn a_fresh_turn_does_not_repeat_its_question_in_the_tail() {
    let session = Session::new(
        ScriptedModel::new(vec![
            call_turn("r1", "read", &read_args("notes.md")),
            text_turn("notes.md says alpha-marker."),
        ]),
        "20261106-fresh-turn-tail",
    );
    let ended = session.turn(QUESTION, false).await.expect("it settles");
    assert_eq!(ended.output(), "notes.md says alpha-marker.");

    let requests = session.requests();
    assert_eq!(requests.len(), 2);
    assert!(
        !mentions(&requests[0], "# Current task state"),
        "the first request repeats the question: {:?}",
        requests[0].messages.last().map(Message::text_content)
    );
    assert_eq!(last_message(&requests[0]), QUESTION);
    let second = &requests[1];
    assert!(mentions(second, "# Current task state"), "{second:?}");
    assert!(
        mentions(second, "- Inspected files: notes.md"),
        "{second:?}"
    );
    assert!(!mentions(second, "Latest user request"), "{second:?}");
}

/// A failing command of thousands of characters is not repeated in the tail
/// of every request after it: the task state shows its first line, once, and
/// the block stays small. The journal keeps the command whole.
#[tokio::test]
async fn a_failed_multi_line_command_is_one_short_line_in_the_tail() {
    let mut command = String::from("ls first-line-marker && false\n");
    while command.len() < 6_000 {
        command.push_str("# padding-marker that a model pasted into a script\n");
    }
    // The last line decides the exit status: the command fails.
    command.push_str("false\n");
    let session = Session::in_mode(
        ScriptedModel::new(vec![
            call_turn(
                "b1",
                "bash",
                &serde_json::json!({ "command": command }).to_string(),
            ),
            call_turn("r1", "read", &read_args("notes.md")),
            call_turn("b2", "bash", r#"{"command":"echo second-marker"}"#),
            text_turn("done"),
        ]),
        "20261110-failed-command-tail",
        Some("bypass"),
    );
    let ended = session.turn(QUESTION, false).await.expect("it settles");
    assert_eq!(ended.output(), "done");

    let requests = session.requests();
    assert_eq!(requests.len(), 4);
    let tail = tail_of(&requests[3]);
    assert_eq!(
        tail.matches("ls first-line-marker && false…").count(),
        1,
        "the first line, once: {tail}"
    );
    assert!(
        tail.contains("- Failed commands:\n  - ls first-line-marker && false…\n"),
        "{tail}"
    );
    assert!(
        tail.contains("- Passed commands:\n  - echo second-marker"),
        "{tail}"
    );
    assert!(!tail.contains("padding-marker"), "{tail}");
    assert!(
        tail.chars().count() < 1_000,
        "{} characters: {tail}",
        tail.chars().count()
    );
    // The events file has the command whole (a `history_lookup` of it shows
    // the cut of about 160 characters the event records).
    let journaled = session
        .journal()
        .into_iter()
        .find_map(|event| event.command.filter(|c| c.contains("padding-marker")))
        .expect("the command is journaled");
    assert_eq!(journaled, command);
}

/// Two stalls: the nudge, then the turn ends incomplete.
fn stall_twice() -> Vec<Vec<StreamEvent>> {
    vec![
        text_turn("Let me read the remaining crates:"),
        text_turn("I'll read the key crates next."),
    ]
}

/// After a stall, one message of any wording resumes the turn: the model no
/// longer sees its stalled turn, but a note on it (what it said, the files it
/// read) and the question restated. It must call a tool when the message only
/// asks to go on, and chooses freely when it is about something else. The
/// saved conversation keeps the user's own words.
#[tokio::test]
async fn the_next_message_resumes_a_stalled_turn_whatever_its_words() {
    for (words, first_choice) in [
        ("?", ToolChoice::Auto),
        ("and the other file?", ToolChoice::Auto),
        ("what is your session id?", ToolChoice::Auto),
        ("go on", ToolChoice::Required),
        ("Continue.", ToolChoice::Required),
    ] {
        let mut turns = vec![call_turn("r1", "read", &read_args("notes.md"))];
        turns.extend(stall_twice());
        turns.push(call_turn("r2", "read", &read_args("notes.md")));
        turns.push(text_turn("notes.md says alpha-marker."));
        let session = Session::new(ScriptedModel::new(turns), "20260926-resume-any-words");

        let first = session.turn(QUESTION, false).await.expect("it settles");
        let ending = first.incomplete().expect("the stall ends incomplete");
        assert!(!ending.recovery_spent, "{words}: the first strike");

        let resumed = session.turn(words, false).await.expect("it settles");
        assert_eq!(resumed.output(), "notes.md says alpha-marker.", "{words}");

        let requests = session.requests();
        assert_eq!(requests.len(), 5, "{words}");
        let opening = &requests[3];
        assert_eq!(opening.tool_choice, first_choice, "{words}");
        assert_eq!(
            requests[4].tool_choice,
            ToolChoice::Auto,
            "{words}: only the first request is forced"
        );
        let message = last_message(opening);
        assert!(message.starts_with(RESUME_OPEN), "{message}");
        // The note's call-order sentence follows the choice.
        let (said, unsaid) = if first_choice == ToolChoice::Required {
            (
                "Do not announce your next step: make the tool call now, then answer.",
                "is new: answer it",
            )
        } else {
            (
                "The user's message follows this note and is new: answer it, and make a tool call \
                 only if it needs one.",
                "make the tool call now",
            )
        };
        assert!(message.contains(said), "{words}: {message}");
        assert!(!message.contains(unsaid), "{words}: {message}");
        assert!(
            message.contains("it said \"I'll read the key crates next.\" but made no tool call"),
            "{message}"
        );
        assert!(
            message.contains("Files you already read for it: `notes.md`."),
            "{message}"
        );
        assert!(
            message.contains(&format!("The question you were answering: {QUESTION}")),
            "{message}"
        );
        assert!(
            message.ends_with(&format!("</lulu_notice>\n\n{words}")),
            "{message}"
        );
        // The note restates the question, so the tail does not.
        assert!(
            !mentions(opening, "Latest user request"),
            "{words}: the question is said twice"
        );
        // The stalled turn is out of sight: neither its narration, nor its
        // marker, nor the question as a message of its own.
        for gone in ["<turn_incomplete", "Let me read the remaining crates:"] {
            assert!(!mentions(opening, gone), "{words}: {gone} is still sent");
        }
        assert_eq!(
            opening
                .messages
                .iter()
                .filter(|m| m.role == Role::User)
                .count(),
            1,
            "{words}: the question is restated once, in the note"
        );

        let transcript = session.transcript().await;
        assert_eq!(transcript.len(), 4, "{words}: {transcript:?}");
        assert_eq!(transcript[0], QUESTION);
        assert!(
            transcript[1].starts_with("<turn_incomplete"),
            "{transcript:?}"
        );
        assert_eq!(transcript[2], words, "the user's own words are saved");
        assert_eq!(transcript[3], "notes.md says alpha-marker.");

        let journal = session.journal();
        let recovered: Vec<_> = journal
            .iter()
            .filter(|event| event.kind == history::HistoryKind::TurnRecovered)
            .collect();
        assert_eq!(recovered.len(), 1, "{journal:?}");
        assert_eq!(recovered[0].summary.as_deref(), Some(QUESTION));
        let asked = journal
            .iter()
            .find(|event| event.kind == history::HistoryKind::UserRequest)
            .expect("the question is journaled");
        assert_eq!(
            recovered[0].target.as_deref(),
            Some(asked.run_id.as_str()),
            "it names the run it resumed"
        );
    }
}

/// A resumed turn that stalls again is the second strike: it ends with the
/// plain give-up notice, and the message after it is an ordinary turn, with
/// no note and no forced call. Nothing loops.
#[tokio::test]
async fn a_second_stall_gives_up_and_the_next_message_does_not_resume() {
    let mut turns = stall_twice();
    turns.extend(stall_twice());
    turns.push(text_turn("Here is what I know."));
    let session = Session::new(ScriptedModel::new(turns), "20260926-two-strikes");

    let first = session.turn(QUESTION, false).await.expect("it settles");
    assert!(!first.incomplete().expect("incomplete").recovery_spent);

    let again = session.turn("continue", false).await.expect("it settles");
    let ending = again.incomplete().expect("the resumed turn stalls too");
    assert!(ending.recovery_spent, "the second strike");
    let notice = ending.notice();
    assert!(
        notice.starts_with("Stopped again before finishing"),
        "{notice}"
    );
    for choice in ["/retry", "rephrase", "stronger model"] {
        assert!(notice.contains(choice), "{notice}");
    }

    let after = session.turn("continue", false).await.expect("it settles");
    assert_eq!(after.output(), "Here is what I know.");
    let requests = session.requests();
    assert_eq!(requests.len(), 5);
    assert_eq!(
        requests
            .iter()
            .map(|request| request.tool_choice)
            .collect::<Vec<_>>(),
        [
            ToolChoice::Auto,
            ToolChoice::Required,
            ToolChoice::Required,
            ToolChoice::Required,
            ToolChoice::Auto,
        ],
        "the first turn's nudge, the resume and its nudge, then a plain turn"
    );
    assert!(last_message(&requests[2]).starts_with(RESUME_OPEN));
    assert_eq!(
        last_message(&requests[4]),
        "continue",
        "no note after giving up"
    );
    assert!(!mentions(&requests[4], RESUME_KIND));
}

/// A turn whose run failed is saved with its question and resumes the same
/// way: the note says it failed, the question is restated, a call is forced.
#[tokio::test]
async fn an_errored_turn_resumes_the_same_way() {
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("never streamed"),
        call_turn("r2", "read", &read_args("notes.md")),
        text_turn("notes.md says alpha-marker."),
    ])
    .failing(&[1]);
    let session = Session::new(model, "20260926-errored-resume");

    assert!(
        session.turn(QUESTION, false).await.is_none(),
        "the run fails"
    );
    let transcript = session.transcript().await;
    assert_eq!(
        transcript[0], QUESTION,
        "the failed turn keeps its question"
    );
    assert!(
        transcript[1].starts_with("<turn_errored>"),
        "{transcript:?}"
    );

    let resumed = session.turn("try again", false).await.expect("it settles");
    assert_eq!(resumed.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let opening = &requests[2];
    assert_eq!(opening.tool_choice, ToolChoice::Required, "it continues");
    let message = last_message(opening);
    assert!(
        message.contains("it failed with an error (") && message.contains("went away"),
        "{message}"
    );
    assert!(message.contains("`notes.md`"), "{message}");
    assert!(message.contains(QUESTION), "{message}");
    assert!(!mentions(opening, "<turn_errored>"));
}

/// A cancelled turn resumes the same way.
#[tokio::test]
async fn a_cancelled_turn_resumes_the_same_way() {
    let model = ScriptedModel::new(vec![
        text_turn("never streamed"),
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("notes.md says alpha-marker."),
    ])
    .hanging(&[0]);
    let session = Session::new(model, "20260926-cancelled-resume");

    session.cancelled_turn(QUESTION).await;
    let resumed = session.turn("go on", false).await.expect("it settles");
    assert_eq!(resumed.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let opening = &requests[1];
    assert_eq!(opening.tool_choice, ToolChoice::Required);
    let message = last_message(opening);
    assert!(message.contains("the user cancelled it"), "{message}");
    assert!(message.contains(QUESTION), "{message}");
    assert!(!mentions(opening, "<turn_cancelled>"));
}

/// What a stopped turn did before the stop is kept: the saved marker names
/// the calls that finished (the aborted run left no messages), the next
/// request carries the same lines in its note, and a later turn still reads
/// them in the history.
#[tokio::test]
async fn what_a_stopped_turn_read_is_kept_in_its_marker_and_the_note() {
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("never streamed"),
        text_turn("notes.md says alpha-marker."),
        text_turn("Nothing more to add."),
    ])
    .hanging(&[1]);
    let session = Session::new(model, "20261210-stopped-work");

    session.cancelled_turn(QUESTION).await;

    let transcript = session.transcript().await;
    assert_eq!(transcript.len(), 2, "{transcript:?}");
    let marker = &transcript[1];
    assert!(marker.starts_with("<turn_cancelled>"), "{marker}");
    assert!(
        marker.contains("What it did before the stop:\n- read notes.md -> ok"),
        "{marker}"
    );
    assert!(marker.contains("no assistant answer was completed or saved"));
    assert!(!marker.contains("background job"), "no job was started");

    let resumed = session.turn("go on", false).await.expect("it settles");
    assert_eq!(resumed.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let note = last_message(&requests[2]);
    assert!(note.starts_with(RESUME_OPEN), "{note}");
    assert!(
        note.contains("What you did before it stopped, oldest first:\n- read notes.md -> ok"),
        "{note}"
    );
    assert!(
        !mentions(&requests[2], "<turn_cancelled>"),
        "the marker is out of sight"
    );

    // The next turn after that reads the saved marker in the history.
    session.turn("and now?", false).await.expect("it settles");
    let requests = session.requests();
    let later = requests.last().expect("a request");
    assert!(
        mentions(later, "What it did before the stop:\n- read notes.md -> ok"),
        "{:?}",
        later
            .messages
            .iter()
            .map(Message::text_content)
            .collect::<Vec<_>>()
    );
}

/// A turn that failed keeps what it did the same way.
#[tokio::test]
async fn what_a_failed_turn_did_is_kept_in_its_marker() {
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("never streamed"),
    ])
    .failing(&[1]);
    let session = Session::new(model, "20261210-failed-work");

    assert!(session.turn(QUESTION, false).await.is_none());

    let transcript = session.transcript().await;
    assert!(
        transcript[1].starts_with("<turn_errored>"),
        "{transcript:?}"
    );
    assert!(
        transcript[1].contains("What it did before it failed:\n- read notes.md -> ok"),
        "{}",
        transcript[1]
    );
}

/// Stopping a turn that started a background job ends the job, with its
/// group, and the journal's cancelled line names it.
#[tokio::test]
async fn a_cancelled_turn_ends_the_job_it_started_and_the_journal_names_it() {
    use capabilities_core::jobs::JobBoard;
    use capabilities_core::process::group_alive;
    let job = "echo $$ > group; sleep 300 & sleep 300";
    let model = ScriptedModel::new(vec![
        call_turn(
            "b1",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed"),
    ])
    .hanging(&[1]);
    let session = Session::in_mode(model, "20261210-cancelled-job", Some("bypass"));

    // The background grace is 2 s: the stop is made on the second request.
    session
        .cancelled_turn_after(QUESTION, std::time::Duration::from_secs(5))
        .await;

    let group: i32 = std::fs::read_to_string(session.dir.path().join("group"))
        .expect("the job wrote its group")
        .trim()
        .parse()
        .expect("a group id");
    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
    assert!(board.running().is_none(), "the job ended with its turn");
    for _ in 0..200 {
        if !group_alive(group) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!group_alive(group), "its whole group is gone");
    let news = board.take_news(&["any".to_string()]);
    assert!(
        news.own.is_empty() && news.other.is_empty(),
        "its end is no news"
    );

    let cancelled = session
        .journal()
        .into_iter()
        .find(|event| event.kind == history::HistoryKind::TurnCancelled)
        .expect("the stop is journaled");
    assert_eq!(cancelled.command.as_deref(), Some(job), "{cancelled:?}");
    assert_eq!(cancelled.status.as_deref(), Some("job_stopped"));

    // The saved marker says so too, so the model does not wait for it.
    let transcript = session.transcript().await;
    assert!(
        transcript[1].contains("It had started a background job, `echo $$ > group;"),
        "{}",
        transcript[1]
    );
}

/// The note names the job a stop ended only when the stop that ended the turn
/// is the one that ended it: r1 is stopped (its job is killed), r2 starts the
/// same command again and fails (the job runs on), and r3's note does not say
/// the stop killed a job, though the journal still holds r1's stop. What the
/// digest lists says which call's job died.
#[tokio::test]
async fn a_later_run_that_started_the_job_again_is_not_told_the_old_stop_killed_it() {
    use capabilities_core::jobs::JobBoard;
    let job = "sleep 300";
    let model = ScriptedModel::new(vec![
        call_turn(
            "b1",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed"),
        call_turn(
            "b2",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed either"),
        // The answer is held once for the job that runs, and given again.
        text_turn("The job still runs."),
        text_turn("The job still runs."),
    ])
    .hanging(&[1])
    .failing(&[3]);
    let session = Session::in_mode(model, "20261210-stop-then-restart", Some("bypass"));

    session
        .cancelled_turn_after(QUESTION, std::time::Duration::from_secs(5))
        .await;
    assert!(
        session.turn("go on", false).await.is_none(),
        "the second run failed"
    );
    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
    assert_eq!(
        board.running().map(|running| running.command),
        Some(job.to_string()),
        "the failed run's job runs on"
    );

    let resumed = session.turn("go on", false).await.expect("it settles");
    assert_eq!(resumed.output(), "The job still runs.");
    let requests = session.requests();
    let note = last_message(&requests[4]);
    assert!(note.starts_with(RESUME_OPEN), "{note}");
    assert!(
        !note.contains("the stop killed it"),
        "the stop of r1 is not what ended r2: {note}"
    );
    assert!(
        note.contains("-> stopped with the turn"),
        "r1's call is the one that died: {note}"
    );
    assert!(
        note.contains("-> running"),
        "r2's call started a job that runs on: {note}"
    );
    board.kill_now();
}

/// A failed turn leaves its job running for the next message to resume, and
/// the resumed run has an id of its own; the two are one user turn, so
/// stopping the resumed run ends the job the failed run started, with its
/// group, and the journal and the saved marker name it.
#[tokio::test]
async fn stopping_the_resumed_run_ends_the_job_a_failed_run_left() {
    use capabilities_core::jobs::JobBoard;
    use capabilities_core::process::group_alive;
    let job = "echo $$ > group; sleep 300 & sleep 300";
    let model = ScriptedModel::new(vec![
        call_turn(
            "b1",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed"),
        text_turn("never streamed either"),
    ])
    .failing(&[1])
    .hanging(&[2]);
    let session = Session::in_mode(model, "20261210-resumed-stop-job", Some("bypass"));

    let failed = session.request(QUESTION, false);
    let failed_run = failed.run_id.clone();
    assert!(session.run(failed).await.is_none(), "the first run failed");
    let group: i32 = std::fs::read_to_string(session.dir.path().join("group"))
        .expect("the job wrote its group")
        .trim()
        .parse()
        .expect("a group id");
    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
    let kept = board.running().expect("a failed turn keeps its job");
    assert_eq!(kept.run_id, failed_run);
    assert!(group_alive(group), "the job runs on");

    // The next message resumes the turn under a new run id, and is stopped.
    let resumed = session.request("go on", false);
    let resumed_run = resumed.run_id.clone();
    assert_ne!(resumed_run, failed_run);
    let cleanup = resumed.cleanup_tracker.clone();
    let run = session.bundle.run_turn(resumed, None);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(500), run)
            .await
            .is_err(),
        "the hanging resumed run is stopped"
    );
    // The run's own teardown did it: nothing else has been called yet.
    cleanup.wait().await;
    assert!(board.running().is_none(), "the job ended with the turn");
    for _ in 0..200 {
        if !group_alive(group) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!group_alive(group), "its whole group is gone");
    let news = board.take_news(&[resumed_run.clone(), failed_run.clone()]);
    assert!(
        news.own.is_empty() && news.other.is_empty(),
        "its end is no news"
    );

    let cancelled = session
        .journal()
        .into_iter()
        .find(|event| {
            event.kind == history::HistoryKind::TurnCancelled && event.run_id == resumed_run
        })
        .expect("the stop is journaled under the resumed run");
    assert_eq!(cancelled.command.as_deref(), Some(job), "{cancelled:?}");
    assert_eq!(cancelled.status.as_deref(), Some("job_stopped"));

    // The session layer's own call finds nothing more to end, and the marker
    // it records says what the stop ended.
    assert!(session
        .bundle
        .end_run_jobs(&session.id, &resumed_run)
        .await
        .is_empty());
    let record = session
        .bundle
        .record_cancelled_turn(&session.id, &resumed_run, "go on", Vec::new(), None)
        .await
        .expect("the conversation reads");
    session.save(record).await;
    let transcript = session.transcript().await;
    assert!(
        transcript
            .iter()
            .any(|message| message.contains("It had started a background job, `echo $$ > group;")),
        "{transcript:?}"
    );
}

/// The session layer's late call ends the failed run's job too, when the
/// stop landed after the run loop returned: the same set of runs.
#[tokio::test]
async fn the_late_stop_of_a_resumed_run_ends_the_failed_runs_job_too() {
    use capabilities_core::jobs::JobBoard;
    use capabilities_core::process::group_alive;
    let job = "echo $$ > group; sleep 300 & sleep 300";
    let model = ScriptedModel::new(vec![
        call_turn(
            "b1",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed"),
    ])
    .failing(&[1]);
    let session = Session::in_mode(model, "20261210-late-stop-job", Some("bypass"));
    let failed = session.request(QUESTION, false);
    let failed_run = failed.run_id.clone();
    assert!(session.run(failed).await.is_none(), "the first run failed");
    let group: i32 = std::fs::read_to_string(session.dir.path().join("group"))
        .expect("the job wrote its group")
        .trim()
        .parse()
        .expect("a group id");
    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
    // A run that resumes the turn, as the run's start records it.
    board.join_turn("resumed-run", std::slice::from_ref(&failed_run));

    // A run of another turn ends nothing.
    assert!(session
        .bundle
        .end_run_jobs(&session.id, "another-run")
        .await
        .is_empty());
    assert!(group_alive(group));
    let ended = session
        .bundle
        .end_run_jobs(&session.id, "resumed-run")
        .await;
    assert_eq!(ended, [job]);
    assert!(!group_alive(group), "its whole group is gone");
    assert!(board.running().is_none());
}

/// A job that runs until the file `go` exists, writing `line` as it ends.
fn until_go(line: &str) -> String {
    format!("while [ ! -f go ]; do sleep 0.1; done; echo {line}")
}

fn background_call(id: &str, command: &str) -> Vec<StreamEvent> {
    call_turn(
        id,
        "bash",
        &serde_json::json!({ "command": command, "background": true }).to_string(),
    )
}

/// Whether the model was sent a `job_ended` note in `request`, and what it
/// says.
fn job_ended_notes(request: &CompletionRequest) -> Vec<String> {
    request
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::Text { content } if content.contains("kind=\"job_ended\"") => {
                Some(content.to_string())
            }
            _ => None,
        })
        .collect()
}

/// A turn that fails keeps its job for the next message, and the run that
/// resumes the turn has a new id of its own yet hears how the job ended: the
/// job is its turn's.
#[tokio::test]
async fn a_failed_turns_job_survives_and_the_resuming_run_hears_of_its_end() {
    use capabilities_core::jobs::JobBoard;
    let model = ScriptedModel::new(vec![
        background_call("b1", &until_go("built-ok")),
        text_turn("never streamed"),
        text_turn("The build is running."),
        text_turn("The build finished."),
    ])
    .failing(&[1]);
    let session = Session::in_mode(model, "20261210-failed-job", Some("bypass"));

    assert!(session.turn(QUESTION, false).await.is_none(), "it failed");

    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
    let job = board.running().expect("a failed turn keeps its job");
    assert_eq!(job.id, 1);
    // It ends while nobody is running a turn.
    std::fs::write(session.dir.path().join("go"), "").expect("the job's file");
    for _ in 0..200 {
        if board.ended() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(board.ended(), 1, "the job ended");

    let resumed = session.turn("go on", false).await.expect("it settles");
    assert_eq!(resumed.output(), "The build finished.");
    let requests = session.requests();
    let notes = job_ended_notes(requests.last().expect("a request"));
    assert_eq!(notes.len(), 1, "told once: {notes:?}");
    assert!(notes[0].contains("built-ok"), "{}", notes[0]);
    // A later turn is not told again.
    session.turn("and now?", false).await.expect("it settles");
    let again = job_ended_notes(session.requests().last().expect("a request"));
    assert!(again.is_empty(), "said once: {again:?}");
}

/// A later run that `wait`s on an earlier run's job and times out is told when
/// the job ends, as the run that started it would be.
#[tokio::test]
async fn a_later_run_that_waited_on_an_earlier_runs_job_is_told_when_it_ends() {
    let model = ScriptedModel::new(vec![
        // Turn one starts the job, and its answer is held for it once.
        background_call("b1", &until_go("built-ok")),
        text_turn("The build is running."),
        text_turn("It runs; I will check on it later."),
        // Turn two waits (the budget is 1 s: it times out), ends the job, and
        // answers.
        call_turn("w1", "wait", "{}"),
        call_turn(
            "g1",
            "bash",
            &serde_json::json!({ "command": "touch go; sleep 1" }).to_string(),
        ),
        // The job's end reaches the run with the results of that call, and
        // the answer follows it.
        text_turn("The build is done."),
    ]);
    let session = Session::with_foreground(model, "20261210-waited-job", "bypass", 2);

    session.turn(QUESTION, false).await.expect("it settles");
    let requests = session.requests();
    assert!(
        job_ended_notes(requests.last().expect("a request")).is_empty(),
        "the job still runs"
    );

    let second = session.turn("how is the build?", false).await;
    assert_eq!(second.expect("it settles").output(), "The build is done.");
    let requests = session.requests();
    let waited = requests
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
        .any(|part| {
            matches!(part, Part::ToolResult { call_id, content }
                if call_id == "w1" && content.contains("still running"))
        });
    assert!(waited, "the wait timed out");
    let notes = job_ended_notes(requests.last().expect("a request"));
    assert_eq!(notes.len(), 1, "told once: {notes:?}");
    assert!(notes[0].contains("built-ok"), "{}", notes[0]);
}

/// `/retry` runs the last question again from scratch: the question as the
/// message, none of its earlier attempts in sight, no note, no forced call.
/// It works after the second strike too, and starts the count over.
#[tokio::test]
async fn retry_runs_the_last_question_from_scratch() {
    let mut turns = stall_twice();
    turns.extend(stall_twice());
    turns.push(text_turn("notes.md says alpha-marker."));
    let session = Session::new(ScriptedModel::new(turns), "20260926-retry");
    assert!(
        session.bundle.retry_question(&session.id).await.is_none(),
        "nothing to retry yet"
    );

    session.turn(QUESTION, false).await.expect("it settles");
    session.turn("go on", false).await.expect("it settles");
    let (question, images) = session
        .bundle
        .retry_question(&session.id)
        .await
        .expect("the question can be retried");
    assert_eq!(question, QUESTION, "the question, not the resuming message");
    assert!(images.is_empty());

    let retried = session.turn(&question, true).await.expect("it settles");
    assert_eq!(retried.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let opening = requests.last().expect("the retry asked the model");
    assert_eq!(opening.tool_choice, ToolChoice::Auto);
    assert_eq!(last_message(opening), QUESTION);
    assert_eq!(
        opening
            .messages
            .iter()
            .filter(|m| m.role != Role::System)
            .count(),
        1,
        "the attempts are out of sight: {:?}",
        opening.messages
    );
    assert_eq!(
        session
            .journal()
            .iter()
            .filter(|event| event.kind == history::HistoryKind::TurnRecovered)
            .count(),
        1,
        "only the message after the stall resumed; the retry did not"
    );
}

/// A resume that does not require a call is still the first strike: stalling
/// again gives up, and the message after that is an ordinary turn.
#[tokio::test]
async fn a_second_stall_after_a_free_resume_still_gives_up() {
    let mut turns = stall_twice();
    turns.extend(stall_twice());
    turns.push(text_turn("Here is what I know."));
    let session = Session::new(ScriptedModel::new(turns), "20261206-free-resume-strikes");

    let first = session.turn(QUESTION, false).await.expect("it settles");
    assert!(!first.incomplete().expect("incomplete").recovery_spent);

    let again = session
        .turn("and the other file?", false)
        .await
        .expect("it settles");
    let ending = again.incomplete().expect("the resumed turn stalls too");
    assert!(ending.recovery_spent, "the second strike");
    let requests = session.requests();
    assert_eq!(requests[2].tool_choice, ToolChoice::Auto, "a free resume");
    assert!(last_message(&requests[2]).starts_with(RESUME_OPEN));

    let after = session
        .turn("and the third file?", false)
        .await
        .expect("it settles");
    assert_eq!(after.output(), "Here is what I know.");
    let requests = session.requests();
    assert!(
        !mentions(&requests[4], RESUME_KIND),
        "nothing resumes the turn after the second strike"
    );
}

/// "continue" with an image is a new message (it brings something), so the
/// turn resumes with the note and a free choice, and the image rides with it.
#[tokio::test]
async fn continue_with_an_image_does_not_require_a_call() {
    let mut turns = stall_twice();
    turns.push(call_turn("r2", "read", &read_args("notes.md")));
    turns.push(text_turn("notes.md says alpha-marker."));
    let session = Session::new(ScriptedModel::new(turns), "20261206-continue-image");
    session.turn(QUESTION, false).await.expect("it settles");

    let image = Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    };
    let resumed = session
        .turn_with_images("continue", vec![image])
        .await
        .expect("it settles");
    assert_eq!(resumed.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let opening = &requests[2];
    assert!(last_message(opening).starts_with(RESUME_OPEN));
    assert_eq!(opening.tool_choice, ToolChoice::Auto, "an image is new");
}

/// A turn that ended at the step limit with a report is not resumed with a
/// forced call, and the model that answers the next message reads the report
/// the user read: the turn's own messages are out of its view, so the note
/// carries it.
#[tokio::test]
async fn the_turn_after_a_capped_turn_sees_its_report() {
    for words in ["go on", "and what about the other file?"] {
        let session = Session::capped(
            ScriptedModel::new(vec![
                call_turn("r1", "read", &read_args("notes.md")),
                text_turn("Found: notes.md says alpha-marker. Left: the other files."),
                text_turn("Going on from the report."),
            ]),
            "20261206-capped-report",
            None,
            1,
        );
        let first = session.turn(QUESTION, false).await.expect("it settles");
        let ending = first
            .incomplete()
            .expect("the cap ends the turn incomplete");
        assert_eq!(ending.reason, IncompleteReason::IterationCap);

        let second = session.turn(words, false).await.expect("it settles");
        assert_eq!(second.output(), "Going on from the report.", "{words}");

        let requests = session.requests();
        let opening = requests.last().expect("a request");
        assert_eq!(
            opening.tool_choice,
            ToolChoice::Auto,
            "{words}: a call is not forced after a report"
        );
        let message = last_message(opening);
        assert!(
            message.contains("Found: notes.md says alpha-marker. Left: the other files."),
            "{words}: {message}"
        );
        assert!(!message.contains("make the tool call now"), "{message}");
        assert!(!message.contains("<turn_incomplete"), "{message}");
    }
}
