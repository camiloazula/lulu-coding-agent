//! A `!cmd` and its cancel, and a cancel against a queued or a running prompt.

use super::*;

/// The calls a `!cmd` made, in order: each `tool_call` and `tool_call_update`
/// as `(kind, id, title)`, the title being the one that update set.
fn bang_calls(updates: &[SessionUpdate]) -> Vec<(&'static str, String, Option<String>)> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCall(call) => Some((
                "call",
                call.tool_call_id.0.to_string(),
                Some(call.title.clone()),
            )),
            SessionUpdate::ToolCallUpdate(update) => Some((
                "call_update",
                update.tool_call_id.0.to_string(),
                update.fields.title.clone(),
            )),
            _ => None,
        })
        .collect()
}

/// A `!cmd` is one call that starts `in_progress` and ends in an update to
/// the same id, `completed`, titled with the SDK's words and the time, whether
/// the editor has a terminal or not.
#[tokio::test]
async fn a_bang_command_is_one_call_that_starts_and_ends_on_either_path() {
    for terminal in [false, true] {
        let ((), harness) = run(
            Script::new(),
            "allow",
            Some("openai:alpha"),
            async move |cx, harness| {
                cx.send_request(
                    InitializeRequest::new(ProtocolVersion::LATEST)
                        .client_capabilities(ClientCapabilities::new().terminal(terminal)),
                )
                .block_task()
                .await?;
                let session = cx
                    .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                    .block_task()
                    .await?;
                cx.send_request(PromptRequest::new(
                    session.session_id,
                    vec![ContentBlock::Text(TextContent::new("!pwd".to_string()))],
                ))
                .block_task()
                .await?;
                Ok(())
            },
        )
        .await;
        let client = harness.client.lock().unwrap();
        let calls = bang_calls(&client.updates);
        let kinds: Vec<&str> = calls.iter().map(|(kind, ..)| *kind).collect();
        assert_eq!(kinds, ["call", "call_update"], "terminal: {terminal}");
        assert_eq!(calls[0].1, calls[1].1, "one call, terminal: {terminal}");
        assert_eq!(calls[0].2.as_deref(), Some("Run pwd"), "{terminal}");
        let ended = calls[1].2.as_deref().unwrap_or_default();
        assert!(ended.starts_with("Run pwd · "), "{ended}");
        let id = &calls[0].1;
        assert_eq!(
            call_statuses(&client.updates, id),
            ["in_progress", "completed"],
            "terminal: {terminal}"
        );
    }
}

/// Initialize the editor, with or without a terminal, and open a thread in
/// `folder`.
async fn open_thread(cx: &ConnectionTo<Agent>, terminal: bool, folder: &Path) -> Result<SessionId> {
    cx.send_request(
        InitializeRequest::new(ProtocolVersion::LATEST)
            .client_capabilities(ClientCapabilities::new().terminal(terminal)),
    )
    .block_task()
    .await?;
    new_thread(cx, folder).await
}

/// Open another thread in `folder`.
async fn new_thread(cx: &ConnectionTo<Agent>, folder: &Path) -> Result<SessionId> {
    Ok(cx
        .send_request(NewSessionRequest::new(folder.to_path_buf()))
        .block_task()
        .await?
        .session_id)
}

/// Type `!cmd` into thread `session`, and send `session/cancel` for thread
/// `cancels` once `running` says the command runs. Gives how the prompt
/// ended, within a budget a hung prompt does not outlast.
async fn bang_then_cancel(
    cx: &ConnectionTo<Agent>,
    session: &SessionId,
    cancels: &SessionId,
    command: String,
    running: impl Fn() -> bool,
) -> Result<StopReason> {
    let prompt = cx
        .send_request(PromptRequest::new(
            session.clone(),
            vec![ContentBlock::Text(TextContent::new(command))],
        ))
        .block_task();
    let cancel = async {
        while !running() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        cx.send_notification(CancelNotification::new(cancels.clone()))
    };
    let (response, sent) =
        tokio::join!(tokio::time::timeout(Duration::from_secs(5), prompt), cancel);
    sent?;
    Ok(response
        .expect("the prompt ends well before the 2 minutes of a `!cmd`'s timeout")?
        .stop_reason)
}

/// Whether `pid` is a process that still runs.
fn process_runs(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Wait for `pid` to be gone, which a kill needs a moment for.
async fn gone_soon(pid: &str) -> bool {
    for _ in 0..100 {
        if !process_runs(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

/// A `session/cancel` while the fallback runs a `!cmd` kills the shell and what
/// it started (the command is no `exec`: its `sleep` is a grandchild), ends the
/// call `failed` with the SDK's words for a stopped step, and ends the prompt
/// `cancelled`, long before the 2 minutes of the command's timeout.
#[tokio::test]
async fn a_cancel_stops_a_bang_command_the_fallback_runs() {
    let started = std::time::Instant::now();
    let ((stop, pids), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let (shell, child) = (harness.dir.0.join("shell"), harness.dir.0.join("child"));
            let command = format!(
                "!echo $$ > {}; sleep 30 & echo $! > {}; wait",
                shell.display(),
                child.display()
            );
            let thread = open_thread(&cx, false, &harness.dir.0).await?;
            let stop = bang_then_cancel(&cx, &thread, &thread, command, || {
                std::fs::read_to_string(&child).is_ok_and(|pid| pid.ends_with('\n'))
            })
            .await?;
            let pid = |file: &Path| std::fs::read_to_string(file).unwrap().trim().to_string();
            Ok((stop, [pid(&shell), pid(&child)]))
        },
    )
    .await;
    assert_eq!(stop, StopReason::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
    for pid in &pids {
        assert!(
            gone_soon(pid).await,
            "{pid} is killed, the shell and its grandchild alike"
        );
    }
    let client = harness.client.lock().unwrap();
    let calls = bang_calls(&client.updates);
    let kinds: Vec<&str> = calls.iter().map(|(kind, ..)| *kind).collect();
    assert_eq!(kinds, ["call", "call_update"]);
    assert_eq!(
        call_statuses(&client.updates, &calls[0].1),
        ["in_progress", "failed"]
    );
    let ended = calls[1].2.as_deref().unwrap_or_default();
    assert!(ended.starts_with("Run echo "), "{ended}");
    assert_eq!(
        last_call_text(&client.updates).as_deref(),
        Some(agent::present::STEP_STOPPED)
    );
}

/// The text the last `tool_call_update` that carries one shows.
fn last_call_text(updates: &[SessionUpdate]) -> Option<String> {
    updates.iter().rev().find_map(|update| match update {
        SessionUpdate::ToolCallUpdate(update) => {
            update
                .fields
                .content
                .iter()
                .flatten()
                .find_map(|content| match content {
                    ToolCallContent::Content(content) => match &content.content {
                        ContentBlock::Text(text) => Some(text.text.clone()),
                        _ => None,
                    },
                    _ => None,
                })
        }
        _ => None,
    })
}

/// A `session/cancel` while the editor's terminal runs a `!cmd` asks the
/// editor to kill it and then to release it, ends the call `failed` with the
/// title of a stopped step, and ends the prompt `cancelled`. The second case
/// cancels while the terminal is still being created: the cancel lands before
/// the wait begins and still stops it.
#[tokio::test]
async fn a_cancel_stops_a_bang_command_the_editors_terminal_runs() {
    for (create_delay, started) in [
        (Duration::ZERO, "wait"),
        (Duration::from_millis(300), "create"),
    ] {
        let (stop, harness) = run(
            Script::new(),
            "allow",
            Some("openai:alpha"),
            async move |cx, harness| {
                {
                    let mut client = harness.client.lock().unwrap();
                    client.terminal.hold = true;
                    client.terminal.create_delay = create_delay;
                }
                let client = harness.client.clone();
                let thread = open_thread(&cx, true, &harness.dir.0).await?;
                let stop = bang_then_cancel(&cx, &thread, &thread, "!sleep 30".into(), || {
                    client.lock().unwrap().asked(started)
                })
                .await?;
                Ok(stop)
            },
        )
        .await;
        assert_eq!(stop, StopReason::Cancelled, "{started}");
        let client = harness.client.lock().unwrap();
        // The wait request goes out before the cancel is seen, but a cancel
        // that was already in lets the kill overtake it on the wire.
        let asked = &client.terminal.asked;
        assert_eq!(asked.first(), Some(&"create"), "{asked:?}");
        assert_eq!(asked.last(), Some(&"release"), "{asked:?}");
        assert_eq!(asked.iter().filter(|ask| **ask == "kill").count(), 1);
        assert!(asked.contains(&"wait"), "{asked:?}");
        let calls = bang_calls(&client.updates);
        let kinds: Vec<&str> = calls.iter().map(|(kind, ..)| *kind).collect();
        assert_eq!(kinds, ["call", "call_update"], "{started}");
        assert_eq!(
            call_statuses(&client.updates, &calls[0].1),
            ["in_progress", "failed"],
            "{started}"
        );
        let ended = calls[1].2.as_deref().unwrap_or_default();
        assert!(ended.starts_with("Run sleep 30 · "), "{ended}");
    }
}

/// A `session/cancel` names a thread: with `!cmd` running in thread A, a cancel
/// for thread B leaves it running to its end, and a cancel for A stops it.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_for_another_thread_does_not_stop_a_bang_command() {
    let ((first, second), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let started = harness.dir.0.join("started");
            let ready = || std::fs::read_to_string(&started).is_ok_and(|text| text.ends_with('\n'));
            let (a, b) = (TempDir::new(), TempDir::new());
            let thread_a = open_thread(&cx, false, &a.0).await?;
            let thread_b = new_thread(&cx, &b.0).await?;
            let command = format!("!echo up > {}; sleep 1; echo finished", started.display());
            // B's cancel arrives while A's command runs.
            let first = bang_then_cancel(&cx, &thread_a, &thread_b, command, ready).await?;
            std::fs::remove_file(&started).unwrap();
            let command = format!("!echo up > {}; exec sleep 30", started.display());
            let second = bang_then_cancel(&cx, &thread_a, &thread_a, command, ready).await?;
            Ok((first, second))
        },
    )
    .await;
    assert_eq!(first, StopReason::EndTurn);
    assert_eq!(second, StopReason::Cancelled);
    let client = harness.client.lock().unwrap();
    let calls = bang_calls(&client.updates);
    let ids: Vec<&String> = calls
        .iter()
        .filter(|(kind, ..)| *kind == "call")
        .map(|(_, id, _)| id)
        .collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(
        call_statuses(&client.updates, ids[0]),
        ["in_progress", "completed"]
    );
    assert_eq!(
        call_statuses(&client.updates, ids[1]),
        ["in_progress", "failed"]
    );
}

/// Send `text` as thread `session`'s prompt now, and give the future of how it
/// ends.
fn send_prompt(
    cx: &ConnectionTo<Agent>,
    session: &SessionId,
    text: String,
) -> impl std::future::Future<Output = Result<StopReason>> {
    let response = cx
        .send_request(PromptRequest::new(
            session.clone(),
            vec![ContentBlock::Text(TextContent::new(text))],
        ))
        .block_task();
    async move { Ok(response.await?.stop_reason) }
}

/// Wait, polling, until `ready`; a scenario that never gets there fails here
/// and not at the end of the 10 seconds it runs in.
async fn until(what: &str, ready: impl Fn() -> bool) {
    let waited = tokio::time::timeout(Duration::from_secs(5), async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "never got to: {what}");
}

/// A `!cmd` that has begun when `started` exists and ends when `release` does.
fn held_command(started: &Path, release: &Path) -> String {
    format!(
        "!echo up > {}; while [ ! -e {} ]; do sleep 0.02; done",
        started.display(),
        release.display()
    )
}

/// How `prompt` ended, within a budget a hung one does not outlast.
async fn ends(prompt: impl std::future::Future<Output = Result<StopReason>>) -> StopReason {
    tokio::time::timeout(Duration::from_secs(5), prompt)
        .await
        .expect("the prompt ends")
        .expect("the prompt is answered")
}

/// A `session/cancel` for a thread whose prompt waits behind another thread's
/// `!cmd` ends that prompt `cancelled` at once, with A's command still
/// running, and it never runs: no command, no call, and A ends as it would.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_ends_a_queued_prompt_without_running_it() {
    let ((a, b), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let dir = &harness.dir.0;
            let (started, release) = (dir.join("started"), dir.join("release"));
            let thread_a = open_thread(&cx, false, dir).await?;
            let thread_b = new_thread(&cx, dir).await?;
            let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
            until("A's command runs", || started.exists()).await;
            let b = send_prompt(
                &cx,
                &thread_b,
                format!("!touch {}", dir.join("b-ran").display()),
            );
            until("B waits", || harness.state.queued_prompts() == 1).await;
            cx.send_notification(CancelNotification::new(thread_b))?;
            // A's command is held until `release`, so B ends before A does or
            // not within the bound.
            let b = ends(b).await;
            std::fs::write(&release, "").unwrap();
            Ok((ends(a).await, b))
        },
    )
    .await;
    assert_eq!(b, StopReason::Cancelled);
    assert_eq!(a, StopReason::EndTurn);
    assert!(!harness.dir.0.join("b-ran").exists(), "B never ran");
    let client = harness.client.lock().unwrap();
    let kinds: Vec<&str> = bang_calls(&client.updates)
        .iter()
        .map(|(kind, ..)| *kind)
        .collect();
    assert_eq!(kinds, ["call", "call_update"], "A's call alone");
    assert_eq!(harness.state.queued_prompts(), 0);
}

/// A cancel lasts as long as the wait it came in. After one, B's next prompt
/// queues and runs like any other, and the boot's notices, which the cancelled
/// prompt did not take, are shown by the one that runs.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_does_not_carry_over_to_the_next_prompt() {
    let (texts, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let dir = &harness.dir.0;
            let (started, release) = (dir.join("started"), dir.join("release"));
            let thread_a = open_thread(&cx, false, dir).await?;
            let thread_b = new_thread(&cx, dir).await?;
            let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
            until("A's command runs", || started.exists()).await;
            harness
                .state
                .set_startup_notices(vec!["a boot notice".into()]);
            let touch = format!("!touch {}", dir.join("b-ran").display());
            let first = send_prompt(&cx, &thread_b, touch.clone());
            until("B waits", || harness.state.queued_prompts() == 1).await;
            cx.send_notification(CancelNotification::new(thread_b.clone()))?;
            assert_eq!(ends(first).await, StopReason::Cancelled);
            let seen = message_texts(&harness.client.lock().unwrap().updates);
            let second = send_prompt(&cx, &thread_b, touch);
            until("B waits again", || harness.state.queued_prompts() == 1).await;
            std::fs::write(&release, "").unwrap();
            assert_eq!(ends(a).await, StopReason::EndTurn);
            assert_eq!(ends(second).await, StopReason::EndTurn);
            Ok(seen)
        },
    )
    .await;
    assert!(texts.is_empty(), "the cancelled prompt showed {texts:?}");
    assert!(harness.dir.0.join("b-ran").exists(), "the new prompt ran");
    let shown = message_texts(&harness.client.lock().unwrap().updates);
    assert_eq!(shown, ["a boot notice\n\n"], "once, by the prompt that ran");
}

/// A cancel for a thread with nothing running and nothing queued does nothing,
/// and is not kept for a prompt that comes later: not when the agent is idle,
/// nor when only another thread's prompt runs.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_with_nothing_queued_is_not_kept() {
    let ((idle, busy), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let dir = &harness.dir.0;
            let (started, release) = (dir.join("started"), dir.join("release"));
            let thread_a = open_thread(&cx, false, dir).await?;
            let thread_b = new_thread(&cx, dir).await?;
            let touch = |name: &str| format!("!touch {}", dir.join(name).display());
            cx.send_notification(CancelNotification::new(thread_b.clone()))?;
            let idle = ends(send_prompt(&cx, &thread_b, touch("idle"))).await;
            let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
            until("A's command runs", || started.exists()).await;
            cx.send_notification(CancelNotification::new(thread_b.clone()))?;
            let busy = send_prompt(&cx, &thread_b, touch("busy"));
            until("B waits", || harness.state.queued_prompts() == 1).await;
            std::fs::write(&release, "").unwrap();
            assert_eq!(ends(a).await, StopReason::EndTurn);
            Ok((idle, ends(busy).await))
        },
    )
    .await;
    assert_eq!((idle, busy), (StopReason::EndTurn, StopReason::EndTurn));
    assert!(harness.dir.0.join("idle").exists());
    assert!(harness.dir.0.join("busy").exists());
}

/// A `session/cancel` sent right behind its prompt, before anything has
/// polled the server to see it queued, still finds the prompt: the request
/// handler queues it as the request arrives. Both with nothing running and
/// with A's `!cmd` running, B ends `cancelled` and never runs.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_right_behind_its_prompt_still_cancels_it() {
    let ((idle, busy, a), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let dir = &harness.dir.0;
            let (started, release) = (dir.join("started"), dir.join("release"));
            let thread_a = open_thread(&cx, false, dir).await?;
            let thread_b = new_thread(&cx, dir).await?;
            let touch = |name: &str| format!("!touch {}", dir.join(name).display());
            let idle = send_prompt(&cx, &thread_b, touch("idle"));
            cx.send_notification(CancelNotification::new(thread_b.clone()))?;
            let idle = ends(idle).await;
            let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
            until("A's command runs", || started.exists()).await;
            let busy = send_prompt(&cx, &thread_b, touch("busy"));
            cx.send_notification(CancelNotification::new(thread_b))?;
            let busy = ends(busy).await;
            std::fs::write(&release, "").unwrap();
            Ok((idle, busy, ends(a).await))
        },
    )
    .await;
    assert_eq!(
        (idle, busy, a),
        (
            StopReason::Cancelled,
            StopReason::Cancelled,
            StopReason::EndTurn
        )
    );
    assert!(!harness.dir.0.join("idle").exists(), "B never ran");
    assert!(!harness.dir.0.join("busy").exists(), "B never ran");
}

/// A cancel names a thread: of two prompts queued behind A's `!cmd`, from B
/// and from C, the one for B is skipped and C's runs in its turn.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_skips_only_the_queued_prompt_of_its_thread() {
    let ((a, b, c), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let dir = &harness.dir.0;
            let (started, release) = (dir.join("started"), dir.join("release"));
            let thread_a = open_thread(&cx, false, dir).await?;
            let thread_b = new_thread(&cx, dir).await?;
            let thread_c = new_thread(&cx, dir).await?;
            let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
            until("A's command runs", || started.exists()).await;
            let touch = |name: &str| format!("!touch {}", dir.join(name).display());
            let b = send_prompt(&cx, &thread_b, touch("b-ran"));
            until("B waits", || harness.state.queued_prompts() == 1).await;
            let c = send_prompt(&cx, &thread_c, touch("c-ran"));
            until("C waits", || harness.state.queued_prompts() == 2).await;
            cx.send_notification(CancelNotification::new(thread_b))?;
            let b = ends(b).await;
            std::fs::write(&release, "").unwrap();
            Ok((ends(a).await, b, ends(c).await))
        },
    )
    .await;
    assert_eq!(
        (a, b, c),
        (
            StopReason::EndTurn,
            StopReason::Cancelled,
            StopReason::EndTurn
        )
    );
    assert!(!harness.dir.0.join("b-ran").exists(), "B never ran");
    assert!(harness.dir.0.join("c-ran").exists(), "C ran in its turn");
}

/// Hold a prompt of `thread` after it started and before its first step, send
/// `session/cancel` for the thread there, wait until the server has handled it
/// (its `Cancel` is at the agent), then let the prompt go on. Gives how the
/// prompt ended.
async fn cancelled_before_its_first_step(
    cx: &ConnectionTo<Agent>,
    harness: &Harness,
    thread: &SessionId,
    text: String,
) -> Result<StopReason> {
    let held = harness.state.before_first_step.lock().await;
    let prompt = send_prompt(cx, thread, text);
    until("the prompt starts", || {
        harness.state.running_thread().as_ref() == Some(thread)
    })
    .await;
    let before = harness.seen.lock().unwrap().cancels;
    cx.send_notification(CancelNotification::new(thread.clone()))?;
    until("the cancel reaches the agent", || {
        harness.seen.lock().unwrap().cancels > before
    })
    .await;
    drop(held);
    Ok(ends(prompt).await)
}

/// A `session/cancel` that finds the prompt running but before its first step
/// ends it `cancelled` with nothing started: no `Chat` sent to the agent, no
/// `!cmd` run (in the editor's terminal or by the fallback), no `/aside` asked,
/// no `/compact` or `/clear` sent to the agent.
#[tokio::test]
async fn a_cancel_before_the_first_step_starts_nothing() {
    for terminal in [false, true] {
        let (stops, harness) = run(
            Script::new(),
            "allow",
            Some("openai:alpha"),
            async move |cx, harness| {
                let dir = &harness.dir.0;
                let thread = open_thread(&cx, terminal, dir).await?;
                let mut stops = Vec::new();
                for text in [
                    "say hi".to_string(),
                    format!("!touch {}", dir.join("ran").display()),
                    "/aside why?".to_string(),
                    "/compact".to_string(),
                    "/clear".to_string(),
                ] {
                    stops.push(cancelled_before_its_first_step(&cx, harness, &thread, text).await?);
                }
                Ok(stops)
            },
        )
        .await;
        assert_eq!(stops, [StopReason::Cancelled; 5], "terminal: {terminal}");
        assert!(!harness.dir.0.join("ran").exists(), "terminal: {terminal}");
        let seen = harness.seen.lock().unwrap();
        assert!(seen.chats.is_empty(), "{:?}", seen.chats);
        assert_eq!(seen.cancels, 5, "one for each prompt");
        assert!(seen.slashes.is_empty(), "{:?}", seen.slashes);
        let client = harness.client.lock().unwrap();
        assert!(
            client.terminal.asked.is_empty(),
            "{:?}",
            client.terminal.asked
        );
        assert!(bang_calls(&client.updates).is_empty(), "no call is shown");
        assert!(message_texts(&client.updates).is_empty());
    }
}

/// A prompt whose turn works until the agent is sent a `Cancel`.
const HELD_TURN: &str = "work until stopped";

/// "Working.", then nothing until the turn is cancelled.
fn held_turn() -> Turn {
    let working = Turn::says("Working.").then(Turn::awaits_cancel());
    working.then(Turn::stopped())
}

/// A cancel that comes after the first step keeps its path: the `Chat` is at
/// the agent and the turn stops on the agent's `Cancel`.
#[tokio::test]
async fn a_cancel_after_the_chat_still_stops_the_turn() {
    let (stop, harness) = run(
        Script::new().on(HELD_TURN, held_turn()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let thread = open_thread(&cx, false, &harness.dir.0).await?;
            let prompt = send_prompt(&cx, &thread, HELD_TURN.to_string());
            until("the turn runs", || {
                !harness.seen.lock().unwrap().chats.is_empty()
            })
            .await;
            cx.send_notification(CancelNotification::new(thread))?;
            Ok(ends(prompt).await)
        },
    )
    .await;
    assert_eq!(stop, StopReason::Cancelled);
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.chats, [HELD_TURN]);
    assert_eq!(seen.cancels, 1);
}

/// A `!cmd` runs in the folder of its own thread: with two threads open, the
/// one opened last does not take the other's commands.
#[tokio::test]
async fn a_bang_command_runs_in_the_folder_of_its_own_thread() {
    let (wanted, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, _| {
            let (first_dir, second_dir) = (TempDir::new(), TempDir::new());
            let first = initialize_and_open(&cx, &first_dir.0).await?;
            cx.send_request(NewSessionRequest::new(second_dir.0.clone()))
                .block_task()
                .await?;
            cx.send_request(PromptRequest::new(
                first,
                vec![ContentBlock::Text(TextContent::new("!pwd".to_string()))],
            ))
            .block_task()
            .await?;
            Ok(first_dir.0.canonicalize().unwrap())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let shown: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCallUpdate(update) => update
                .fields
                .content
                .iter()
                .flatten()
                .find_map(|content| match content {
                    ToolCallContent::Content(content) => match &content.content {
                        ContentBlock::Text(text) => Some(text.text.trim_end().to_string()),
                        _ => None,
                    },
                    _ => None,
                }),
            _ => None,
        })
        .collect();
    assert_eq!(shown, [wanted.to_string_lossy().into_owned()]);
}
