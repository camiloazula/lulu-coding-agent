//! A call the run itself refuses to run is marked on its `ToolEnd`
//! ([`RunEvent::ToolEnd::held`]) with the guard that did it, so a frontend
//! shows lulu's notice and not a failure. The model's text is the guard's,
//! word for word: the marker is typed, nothing reads the text, and nothing
//! about what the model is told changes (`docs/design/weak-model-guards.md`,
//! "A call lulu held is shown as held").

use super::*;
use crate::Held;
use capabilities_core::ToolGates;

/// One call's end as the frontend received it.
struct Ended {
    call_id: String,
    result: String,
    held: Option<Held>,
}

/// Run `turns` against `dir` and collect every `ToolEnd` the frontend saw,
/// in order, with the run's result.
async fn ends_of(
    turns: Vec<Vec<StreamEvent>>,
    dir: &tempfile::TempDir,
    ctx: CapabilityContext,
) -> (Vec<Ended>, Vec<Message>) {
    ends_with(turns, dir, ctx, Vec::new()).await
}

/// [`ends_of`] with `extra` capabilities registered ([`runner_with`]).
async fn ends_with(
    turns: Vec<Vec<StreamEvent>>,
    dir: &tempfile::TempDir,
    ctx: CapabilityContext,
    extra: Vec<Arc<dyn Capability>>,
) -> (Vec<Ended>, Vec<Message>) {
    let (mut rx, handle) =
        runner_with(ScriptedModel::new(turns), dir, extra).run_stream(ctx, "go", vec![]);
    let mut ends = Vec::new();
    while let Some(event) = rx.recv().await {
        if let RunEvent::ToolEnd {
            call_id,
            result,
            held,
        } = event
        {
            ends.push(Ended {
                call_id,
                result,
                held,
            });
        }
    }
    let messages = handle.await.expect("joins").expect("the run ends");
    (ends, messages)
}

fn end<'a>(ends: &'a [Ended], call_id: &str) -> &'a Ended {
    ends.iter()
        .find(|end| end.call_id == call_id)
        .unwrap_or_else(|| panic!("no end for {call_id}"))
}

/// The model's result for a refusal: the envelope of `text`, whole.
fn model_text(text: &str) -> String {
    serde_json::json!({ "code": "error", "error": text }).to_string()
}

/// A read of lines already returned, after a streak of calls that found
/// nothing new, is held as `NoProgress`; the calls before it ran and are not
/// held. The model reads the guard's text, exactly as before.
#[tokio::test]
async fn a_read_of_what_the_model_has_is_held_as_no_progress() {
    let (dir, ctx) = seen_workspace(&[]);
    let limit = NO_PROGRESS_LIMIT as usize;
    let mut turns = stuck_turns("read", limit + 1);
    turns.push(text_turn("done"));

    let (ends, messages) = ends_of(turns, &dir, ctx).await;

    for call in std::iter::once("look".to_string()).chain((0..limit).map(|i| format!("rr{i}"))) {
        assert_eq!(end(&ends, &call).held, None, "{call} ran");
    }
    let held = end(&ends, &format!("rr{limit}"));
    assert_eq!(held.held, Some(Held::NoProgress));
    // What the model reads is the guard's text for it, unchanged...
    assert_eq!(held.result, model_text(&no_progress_refusal(limit)));
    // ...in the frontend's event and in the history alike.
    assert!(
        tool_results(&messages).contains(&held.result),
        "the history carries the same text"
    );
}

/// Past the stop, every gathering call is held as `GatheringStopped`.
#[tokio::test]
async fn a_read_after_the_stop_is_held_as_gathering_stopped() {
    let (dir, ctx) = seen_workspace(&[]);
    let stop = NO_PROGRESS_STOP as usize;
    let mut turns = stuck_turns("read", stop + 1);
    turns.push(text_turn("done"));

    let (ends, _) = ends_of(turns, &dir, ctx).await;

    let held = end(&ends, &format!("rr{stop}"));
    assert_eq!(held.held, Some(Held::GatheringStopped));
    assert_eq!(held.result, model_text(&gathering_stopped_refusal(stop)));
}

/// The same call again with nothing changed is held as `Repeated`.
#[tokio::test]
async fn a_repeated_call_is_held_as_a_repeat() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let turns = vec![
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("r2", "read", &read_args("notes.md")),
        text_turn("done"),
    ];

    let (ends, _) = ends_of(turns, &dir, ctx).await;

    assert_eq!(end(&ends, "r1").held, None);
    let held = end(&ends, "r2");
    assert_eq!(held.held, Some(Held::Repeated));
    assert_eq!(
        held.result,
        model_text(
            "repeated call: you already made this exact `read` call and nothing has changed \
             since, so it was not run again. Its result was: FILE notes.md (lines 1-1 of 1). \
             Use that, or make a different call."
        )
    );
}

/// An edit of a file whose last two edits failed, with no read since, is
/// held as `EditRetry`.
#[tokio::test]
async fn an_edit_that_waits_for_a_read_is_held_as_an_edit_retry() {
    let (dir, ctx) = workspace(&[("a.txt", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let edit =
        |old: &str| serde_json::json!({ "path": "a.txt", "old_str": old, "new_str": "omega" });
    let turns = vec![
        call_turn("r0", "read", &read_args("a.txt")),
        call_turn("e1", "edit", &edit("alpah").to_string()),
        call_turn("e2", "edit", &edit("alhpa").to_string()),
        call_turn("e3", "edit", &edit("alpha").to_string()),
        text_turn("done"),
    ];

    let (ends, _) = ends_of(turns, &dir, ctx).await;

    // The two edits that ran and failed are failures, not holds.
    assert_eq!(end(&ends, "e1").held, None);
    assert_eq!(end(&ends, "e2").held, None);
    let held = end(&ends, "e3");
    assert_eq!(held.held, Some(Held::EditRetry));
    assert_eq!(
        held.result,
        model_text("read a.txt before editing it again: your last two edits of it failed")
    );
}

/// What lulu does not refuse itself is no hold: a read that ran and found
/// nothing, and a call whose arguments cannot be read.
#[tokio::test]
async fn a_failed_tool_and_a_malformed_call_are_not_held() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\n")]);
    let turns = vec![
        call_turn("missing", "read", &read_args("no-such-file.md")),
        call_turn("broken", "read", "{\"path\": "),
        text_turn("done"),
    ];

    let (ends, _) = ends_of(turns, &dir, ctx).await;

    for call in ["missing", "broken"] {
        let ended = end(&ends, call);
        assert_eq!(ended.held, None, "{call}: {}", ended.result);
        assert!(ended.result.contains("\"code\":\"error\""), "{call}");
    }
}

/// A refusal of a weak-model gate of lulu's own arrives held, with its kind:
/// grounding's read-before-edit holds an edit of a file the model has not
/// read. The model reads the gate's `denied:` text, exactly as before.
#[tokio::test]
async fn an_edit_of_an_unread_file_is_held_as_read_first() {
    let (dir, ctx) = workspace(&[("a.txt", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let edit = serde_json::json!({ "path": "a.txt", "old_str": "alpha", "new_str": "omega" });
    let turns = vec![
        call_turn("e1", "edit", &edit.to_string()),
        text_turn("done"),
    ];

    let (ends, messages) = ends_of(turns, &dir, ctx).await;

    let held = end(&ends, "e1");
    assert_eq!(held.held, Some(Held::ReadFirst));
    assert_eq!(
        held.result,
        model_text(
            "denied: read `a.txt` before editing it, so your change is grounded in its current \
             contents. Call the `read` tool on it first, then retry the edit."
        )
    );
    assert!(tool_results(&messages).contains(&held.result));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "alpha\n"
    );
}

/// A gate's plain refusal (the permission gate's, a plugin's) is no hold: it
/// stays the `denied:` failure the person reads as theirs.
#[tokio::test]
async fn a_gate_refusal_that_is_not_lulus_is_not_held() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\n")]);
    let mut refuses = RecordingCap::new(Arc::new(HookMutex::new(Vec::new())));
    refuses.deny_tool = Some("read");
    let turns = vec![
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("done"),
    ];

    let (ends, _) = ends_with(turns, &dir, ctx, vec![Arc::new(refuses)]).await;

    let denied = end(&ends, "r1");
    assert_eq!(denied.held, None);
    assert_eq!(denied.result, model_text("denied: blocked by test"));
}

/// An edit that waits for the project guide and for a read of its file is one
/// refusal that asks for both, held as the guide's kind (its notice names what
/// was not read); once both are read the edit runs.
#[tokio::test]
async fn an_edit_that_waits_for_the_guide_and_for_a_read_is_one_refusal() {
    let (dir, ctx) = workspace(&[
        ("CLAUDE.md", "Guide-marker: be careful.\n"),
        ("a.txt", "alpha\n"),
    ]);
    set_session_mode(&ctx, Mode::Bypass);
    let cap = capability_workspace_context::register();
    cap.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Claude);
    cap.configure(&cfg);
    let edit =
        serde_json::json!({ "path": "a.txt", "old_str": "alpha", "new_str": "omega" }).to_string();
    let turns = vec![
        call_turn("e1", "edit", &edit),
        call_turn("g1", "read", &read_args("CLAUDE.md")),
        call_turn("e2", "edit", &edit),
        call_turn("r1", "read", &read_args("a.txt")),
        call_turn("e3", "edit", &edit),
        text_turn("done"),
    ];

    let (ends, _) = ends_with(turns, &dir, ctx, vec![cap]).await;

    let first = end(&ends, "e1");
    assert_eq!(
        first.held,
        Some(Held::GuideFirst(capabilities_core::GuideFiles::new(
            "CLAUDE.md"
        )))
    );
    let text = &first.result;
    assert!(
        text.contains("read the project guide `CLAUDE.md`")
            && text.contains("Also, ")
            && text.contains("a.txt"),
        "one refusal naming both: {text}"
    );
    // With the guide read, only the file's read is owed, and that is grounding's.
    assert_eq!(end(&ends, "e2").held, Some(Held::ReadFirst));
    assert_eq!(end(&ends, "e3").held, None);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).expect("fixture"),
        "omega\n"
    );
}

/// A gate that holds a call until a read, and a later one that refuses it
/// outright (a permission rule, a protected path): the refusal no read can lift
/// is what the model is told, not the wait.
#[tokio::test]
async fn a_hard_refusal_wins_over_a_hold_for_a_read() {
    struct WaitsForARead;
    struct Refuses;

    #[async_trait::async_trait]
    impl Capability for WaitsForARead {
        fn name(&self) -> &'static str {
            "waits-for-a-read"
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for WaitsForARead {
        async fn before_tool(
            &self,
            _ctx: &CapabilityContext,
            name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            if name == "write" {
                return ToolGate::hold(Held::ReadFirst, "read the guide first");
            }
            ToolGate::Proceed
        }
    }

    #[async_trait::async_trait]
    impl Capability for Refuses {
        fn name(&self) -> &'static str {
            "refuses"
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for Refuses {
        async fn before_tool(
            &self,
            _ctx: &CapabilityContext,
            name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            if name == "write" {
                return ToolGate::deny("protected path");
            }
            ToolGate::Proceed
        }
    }

    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let args = serde_json::json!({ "path": "out.txt", "content": "x\n" }).to_string();
    let turns = vec![call_turn("w1", "write", &args), text_turn("done")];

    let (ends, _) = ends_with(
        turns,
        &dir,
        ctx,
        vec![Arc::new(WaitsForARead), Arc::new(Refuses)],
    )
    .await;

    let refused = end(&ends, "w1");
    assert_eq!(refused.held, None, "a plain refusal is not a hold");
    assert!(
        refused.result.contains("protected path"),
        "{}",
        refused.result
    );
    assert!(!refused.result.contains("read the guide first"));
}
