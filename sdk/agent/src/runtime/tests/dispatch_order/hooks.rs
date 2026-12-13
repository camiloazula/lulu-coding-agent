//! Dispatch tests of the turn and request hooks: registration order, and a panic or failure.

use super::*;
use capabilities_core::{FinishHooks, Hooks, TurnAbort, TurnHooks};

fn system_text(messages: &[Message]) -> String {
    let first = messages.first().expect("request has a system message");
    assert_eq!(first.role, Role::System);
    first.text_content()
}

#[tokio::test]
async fn before_request_edits_apply_in_registration_order() {
    let log: Log = Arc::default();
    let model = ScriptedModel::new(vec![text_turn("done")]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![OrderCap::arc("a", &log), OrderCap::arc("b", &log)])
            .build()
            .expect("test agent has a model"),
    );

    let (preview, _tools) = agent
        .preview_request(&CapabilityContext::detached(), &[])
        .await;
    assert!(
        system_text(&preview).ends_with("[a] [b]"),
        "preview: b must see a's edit, got {:?}",
        system_text(&preview)
    );

    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run succeeds");
    let sent = requests.lock().expect("requests lock");
    assert!(
        system_text(&sent[0].messages).ends_with("[a] [b]"),
        "live request: b must see a's edit, got {:?}",
        system_text(&sent[0].messages)
    );
}

#[tokio::test]
async fn turn_hooks_run_forward_and_after_turn_runs_in_reverse() {
    let log: Log = Arc::default();
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen))
            .capabilities(vec![OrderCap::arc("a", &log), OrderCap::arc("b", &log)])
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run succeeds");

    // `after_finish` is a pipeline: b sees the answer a left. `finish_note`
    // follows it: each capability's note is about the tidied answer, and the
    // notes go under it in registration order.
    assert_eq!(
        result.end,
        RunEnd::Output("done [a] [b]\n\na saw done [a] [b]\n\nb saw done [a] [b]".into())
    );
    assert_eq!(
        *log.lock().expect("log lock"),
        vec![
            "a:before_turn",
            "b:before_turn",
            "a:before_request",
            "b:before_request",
            "a:before_tool",
            "b:before_tool",
            "a:after_tool",
            "b:after_tool",
            "a:before_request",
            "b:before_request",
            "a:before_finish",
            "b:before_finish",
            "a:after_finish",
            "b:after_finish",
            "a:finish_note",
            "b:finish_note",
            "b:after_turn",
            "a:after_turn",
        ]
    );
}

#[tokio::test]
async fn a_panicking_or_empty_finish_note_is_no_note_and_skips_no_peer() {
    struct Notes(&'static str, Option<&'static str>, bool);
    #[async_trait::async_trait]
    impl Capability for Notes {
        fn name(&self) -> &str {
            self.0
        }
        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                finish: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl FinishHooks for Notes {
        async fn finish_note(&self, _ctx: &CapabilityContext, _answer: &str) -> Option<String> {
            assert!(!self.2, "boom");
            self.1.map(str::to_string)
        }
    }

    let set = CapabilitySet::from(vec![
        Arc::new(Notes("first", Some("one"), false)) as Arc<dyn Capability>,
        Arc::new(Notes("panics", Some("never"), true)),
        Arc::new(Notes("blank", Some("  \n"), false)),
        Arc::new(Notes("none", None, false)),
        Arc::new(Notes("last", Some("two"), false)),
    ]);
    assert_eq!(
        set.finish_notes(&CapabilityContext::detached(), "answer")
            .await,
        ["one", "two"]
    );
}

#[tokio::test]
async fn after_turn_is_reverse_order_and_a_panic_does_not_skip_peers() {
    struct PanicAfterTurn;
    #[async_trait::async_trait]
    impl Capability for PanicAfterTurn {
        fn name(&self) -> &'static str {
            "panics"
        }
        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                turn: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl TurnHooks for PanicAfterTurn {
        async fn after_turn(&self, _ctx: &CapabilityContext) {
            panic!("boom");
        }
    }

    let log: Log = Arc::default();
    let set = CapabilitySet::from(vec![
        OrderCap::arc("a", &log),
        OrderCap::arc("b", &log),
        Arc::new(PanicAfterTurn),
    ]);
    set.after_turn(&CapabilityContext::detached(), "after_turn")
        .await;
    assert_eq!(
        *log.lock().expect("log lock"),
        vec!["b:after_turn", "a:after_turn"]
    );
}

#[tokio::test]
async fn before_turn_stops_at_the_first_failure_and_names_it() {
    struct FailStart;
    #[async_trait::async_trait]
    impl Capability for FailStart {
        fn name(&self) -> &'static str {
            "fails"
        }
        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                turn: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl TurnHooks for FailStart {
        async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), TurnAbort> {
            Err("no socket".into())
        }
    }

    let log: Log = Arc::default();
    let set = CapabilitySet::from(vec![
        OrderCap::arc("a", &log),
        Arc::new(FailStart),
        OrderCap::arc("b", &log),
    ]);
    let abort = set
        .before_turn(&CapabilityContext::detached())
        .await
        .expect_err("the failing capability aborts the turn");
    assert_eq!(abort.capability, "fails");
    assert_eq!(abort.reason, "no socket");
    assert_eq!(*log.lock().expect("log lock"), vec!["a:before_turn"]);
}
