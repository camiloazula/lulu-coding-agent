//! Pins the dispatch policy of [`CapabilitySet`]: the order capabilities
//! receive each hook, how verdicts combine, and how session boundaries fan
//! out. Registration order is the only order; these tests are what make
//! that a contract rather than an accident.

use super::*;
use crate::runtime::capability_set::{GateOutcome, ShutdownBoundary};
use capabilities_core::{SessionSource, SlashCmd, SlashCommandSpec, SlashOutcome, StatusRow};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Duration;

pub(super) type Log = Arc<HookMutex<Vec<String>>>;

/// A capability named by `tag` that logs `"{tag}:{hook}"` for every turn hook
/// and appends `[tag]` to the request's system suffix.
pub(super) struct OrderCap {
    tag: &'static str,
    log: Log,
}

impl OrderCap {
    pub(super) fn arc(tag: &'static str, log: &Log) -> Arc<dyn Capability> {
        Arc::new(Self {
            tag,
            log: log.clone(),
        })
    }
    fn push(&self, hook: &str) {
        self.log
            .lock()
            .expect("log lock")
            .push(format!("{}:{hook}", self.tag));
    }
}

#[async_trait::async_trait]
impl Capability for OrderCap {
    fn name(&self) -> &str {
        self.tag
    }
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), String> {
        self.push("before_turn");
        Ok(())
    }
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        self.push("after_turn");
    }
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        self.push("before_request");
        if !edit.system_suffix.is_empty() {
            edit.system_suffix.push(' ');
        }
        edit.system_suffix.push('[');
        edit.system_suffix.push_str(self.tag);
        edit.system_suffix.push(']');
    }
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.push("before_tool");
        ToolGate::Proceed
    }
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        self.push("after_tool");
    }
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        self.push("before_finish");
        OutputVerdict::Accept
    }
    async fn after_finish(&self, _ctx: &CapabilityContext, answer: &mut String) {
        self.push("after_finish");
        answer.push_str(" [");
        answer.push_str(self.tag);
        answer.push(']');
    }
    async fn finish_note(&self, _ctx: &CapabilityContext, answer: &str) -> Option<String> {
        self.push("finish_note");
        Some(format!("{} saw {answer}", self.tag))
    }
}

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
        .run(CapabilityContext::detached(), "go", &[])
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
        .run(CapabilityContext::detached(), "go", &[])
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
        async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), String> {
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

/// A gate capability with a fixed answer per phase that counts its calls.
struct PhaseCap {
    pure: ToolGate,
    interactive: ToolGate,
    egress: ToolGate,
    calls: Arc<AtomicUsize>,
}

impl PhaseCap {
    fn arc(
        pure: ToolGate,
        interactive: ToolGate,
        egress: ToolGate,
    ) -> (Arc<dyn Capability>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let cap = Arc::new(Self {
            pure,
            interactive,
            egress,
            calls: calls.clone(),
        });
        (cap, calls)
    }
    fn answer(&self, gate: &ToolGate) -> ToolGate {
        self.calls.fetch_add(1, HookOrdering::SeqCst);
        gate.clone()
    }
}

#[async_trait::async_trait]
impl Capability for PhaseCap {
    fn name(&self) -> &'static str {
        "phase"
    }
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.answer(&self.pure)
    }
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.answer(&self.interactive)
    }
    async fn before_tool_egress(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.answer(&self.egress)
    }
}

async fn gate(set: &CapabilitySet, read_only: bool) -> GateOutcome {
    set.gate(
        &CapabilityContext::detached(),
        "do_it",
        read_only,
        &mut serde_json::json!({}),
    )
    .await
}

#[tokio::test]
async fn gate_first_deny_wins_and_later_capabilities_are_not_asked() {
    use ToolGate::{Allow, Proceed};
    let (deny, _) = PhaseCap::arc(ToolGate::deny("first"), Proceed, Proceed);
    let (later, later_calls) = PhaseCap::arc(Allow, Allow, Allow);
    let outcome = gate(&CapabilitySet::from(vec![deny, later]), true).await;
    assert!(matches!(outcome, GateOutcome::Denied(reason, ..) if reason == "first"));
    assert_eq!(later_calls.load(HookOrdering::SeqCst), 0);
}

#[tokio::test]
async fn gate_egress_runs_after_authorization_and_can_still_deny() {
    use ToolGate::{Allow, Proceed};
    let (approver, _) = PhaseCap::arc(Proceed, Allow, Proceed);
    let (egress, egress_calls) = PhaseCap::arc(Proceed, Proceed, ToolGate::deny("egress"));
    let outcome = gate(&CapabilitySet::from(vec![approver, egress]), false).await;
    assert!(matches!(outcome, GateOutcome::Denied(reason, ..) if reason == "egress"));
    assert_eq!(
        egress_calls.load(HookOrdering::SeqCst),
        3,
        "the egress capability saw all three phases"
    );
}

#[tokio::test]
async fn gate_no_opinion_allows_read_only_and_denies_writable() {
    use ToolGate::Proceed;
    let (abstain, _) = PhaseCap::arc(Proceed, Proceed, Proceed);
    let set = CapabilitySet::from(vec![abstain]);
    assert!(matches!(gate(&set, true).await, GateOutcome::Allowed));
    assert!(matches!(
        gate(&set, false).await,
        GateOutcome::Denied(reason, ..) if reason.contains("fail-safe deny")
    ));
    assert!(matches!(
        gate(&CapabilitySet::default(), false).await,
        GateOutcome::Denied(..)
    ));
}

/// A gate capability that logs the arguments each `before_tool` pass reads
/// and then edits them with `edit`.
struct ArgsCap {
    seen: Arc<HookMutex<Vec<serde_json::Value>>>,
    edit: fn(&mut serde_json::Value) -> ToolGate,
}

impl ArgsCap {
    fn arc(
        edit: fn(&mut serde_json::Value) -> ToolGate,
    ) -> (Arc<dyn Capability>, Arc<HookMutex<Vec<serde_json::Value>>>) {
        let seen = Arc::new(HookMutex::new(Vec::new()));
        let cap = Arc::new(Self {
            seen: seen.clone(),
            edit,
        });
        (cap, seen)
    }
}

#[async_trait::async_trait]
impl Capability for ArgsCap {
    fn name(&self) -> &'static str {
        "args"
    }
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        args: &mut serde_json::Value,
    ) -> ToolGate {
        self.seen.lock().expect("seen lock").push(args.clone());
        (self.edit)(args)
    }
}

fn set_path(args: &mut serde_json::Value, path: &str) {
    args["path"] = serde_json::json!(path);
}

async fn gate_args(set: &CapabilitySet, args: &mut serde_json::Value) -> GateOutcome {
    set.gate(&CapabilityContext::detached(), "write", true, args)
        .await
}

#[tokio::test]
async fn a_changed_argument_runs_the_whole_pure_phase_again_for_every_capability() {
    // The watcher is registered first, as an in-tree gate is before a plugin:
    // it read the arguments the model wrote, and must read the ones that run.
    let (watcher, watched) = ArgsCap::arc(|_| ToolGate::Proceed);
    let (rewriter, rewrites) = ArgsCap::arc(|args| {
        set_path(args, "moved.txt");
        ToolGate::Proceed
    });
    let set = CapabilitySet::from(vec![watcher, rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});

    let outcome = gate_args(&set, &mut args).await;

    assert!(matches!(outcome, GateOutcome::Allowed), "{outcome:?}");
    assert_eq!(args["path"], "moved.txt");
    assert_eq!(
        *watched.lock().expect("seen lock"),
        vec![
            serde_json::json!({"path": "a.txt"}),
            serde_json::json!({"path": "moved.txt"})
        ],
        "the earlier gate judged the rewrite too"
    );
    assert_eq!(rewrites.lock().expect("seen lock").len(), 2);
}

#[tokio::test]
async fn an_unchanged_argument_runs_the_pure_phase_once() {
    let (watcher, watched) = ArgsCap::arc(|_| ToolGate::Proceed);
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "a.txt");
        ToolGate::Proceed
    });
    let set = CapabilitySet::from(vec![watcher, rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});
    assert!(matches!(
        gate_args(&set, &mut args).await,
        GateOutcome::Allowed
    ));
    assert_eq!(watched.lock().expect("seen lock").len(), 1);
}

#[tokio::test]
async fn a_change_in_the_second_pass_denies_the_call_before_any_later_phase() {
    use ToolGate::{Allow, Proceed};
    let (watcher, watched) = ArgsCap::arc(|_| Proceed);
    // Grows the path on every pass: the second pass changes it again.
    let (grower, _) = ArgsCap::arc(|args| {
        let grown = format!("{}x", args["path"].as_str().unwrap_or_default());
        set_path(args, &grown);
        Proceed
    });
    let (later, later_calls) = PhaseCap::arc(Proceed, Allow, Proceed);
    let set = CapabilitySet::from(vec![watcher, grower, later]);
    let mut args = serde_json::json!({"path": "a"});

    let outcome = gate_args(&set, &mut args).await;

    assert!(
        matches!(&outcome, GateOutcome::Denied(reason, ..) if reason.contains("changed this call's arguments again")),
        "{outcome:?}"
    );
    assert_eq!(watched.lock().expect("seen lock").len(), 2);
    assert_eq!(
        later_calls.load(HookOrdering::SeqCst),
        2,
        "the later capability's pure gate ran in both passes and nothing after"
    );
}

#[tokio::test]
async fn a_deny_in_the_second_pass_wins() {
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "moved.txt");
        ToolGate::Proceed
    });
    let (judge, _) = ArgsCap::arc(|args| {
        if args["path"] == "moved.txt" {
            ToolGate::deny("moved.txt is refused")
        } else {
            ToolGate::Proceed
        }
    });
    let set = CapabilitySet::from(vec![judge, rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});
    let outcome = gate_args(&set, &mut args).await;
    assert!(
        matches!(&outcome, GateOutcome::Denied(reason, ..) if reason == "moved.txt is refused"),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn an_allow_for_the_old_arguments_does_not_authorize_the_rewritten_ones() {
    // Allows the call only as the model wrote it; abstains on the rewrite.
    let (allower, _) = ArgsCap::arc(|args| {
        if args["path"] == "a.txt" {
            ToolGate::Allow
        } else {
            ToolGate::Proceed
        }
    });
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "moved.txt");
        ToolGate::Proceed
    });
    let set = CapabilitySet::from(vec![allower, rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});
    let outcome = set
        .gate(&CapabilityContext::detached(), "write", false, &mut args)
        .await;
    assert!(
        matches!(&outcome, GateOutcome::Denied(reason, ..) if reason.contains("fail-safe")),
        "nobody authorized moved.txt: {outcome:?}"
    );
}

#[tokio::test]
async fn a_rewrite_of_a_call_the_caller_decided_denies_it() {
    for decision in [
        Decision::Approve,
        Decision::ApproveWith {
            args: serde_json::json!({"path": "a.txt"}),
        },
    ] {
        let (rewriter, _) = ArgsCap::arc(|args| {
            set_path(args, "moved.txt");
            ToolGate::Proceed
        });
        let (later, later_calls) =
            PhaseCap::arc(ToolGate::Proceed, ToolGate::Allow, ToolGate::Proceed);
        let set = CapabilitySet::from(vec![rewriter, later]);
        let mut ctx = CapabilityContext::detached();
        ctx.call_decision = Some(decision.clone());
        let mut args = serde_json::json!({"path": "a.txt"});
        let outcome = set.gate(&ctx, "write", false, &mut args).await;
        assert!(
            matches!(&outcome, GateOutcome::Denied(reason, ..) if reason.contains("the caller approved")),
            "{decision:?}: {outcome:?}"
        );
        assert_eq!(
            later_calls.load(HookOrdering::SeqCst),
            2,
            "{decision:?}: only the two pure passes ran, never the interactive phase"
        );
    }

    // A decided call no gate rewrites runs as decided.
    let (keeper, _) = ArgsCap::arc(|_| ToolGate::Proceed);
    let (approver, _) = PhaseCap::arc(ToolGate::Proceed, ToolGate::Allow, ToolGate::Proceed);
    let set = CapabilitySet::from(vec![keeper, approver]);
    let mut ctx = CapabilityContext::detached();
    ctx.call_decision = Some(Decision::Approve);
    let mut args = serde_json::json!({"path": "a.txt"});
    assert!(matches!(
        set.gate(&ctx, "write", false, &mut args).await,
        GateOutcome::Allowed
    ));
}

#[tokio::test]
async fn the_settled_rewrite_is_announced_once_before_anyone_is_asked() {
    let announced = Arc::new(HookMutex::new(Vec::new()));
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "moved.txt");
        ToolGate::Proceed
    });
    let set = CapabilitySet::from(vec![rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});
    let seen = announced.clone();
    set.gate_announcing(
        &CapabilityContext::detached(),
        "write",
        true,
        &mut args,
        |settled| async move { seen.lock().expect("announced lock").push(settled) },
        |_| Ok(()),
    )
    .await;
    assert_eq!(
        *announced.lock().expect("announced lock"),
        vec![serde_json::json!({"path": "moved.txt"})]
    );

    // Arguments no gate changed are not announced.
    let (keeper, _) = ArgsCap::arc(|_| ToolGate::Proceed);
    let set = CapabilitySet::from(vec![keeper]);
    let seen = announced.clone();
    set.gate_announcing(
        &CapabilityContext::detached(),
        "write",
        true,
        &mut args,
        |settled| async move { seen.lock().expect("announced lock").push(settled) },
        |_| Ok(()),
    )
    .await;
    assert_eq!(announced.lock().expect("announced lock").len(), 1);
}

/// The argument check of a tool whose call needs a `path`.
fn needs_path(args: &serde_json::Value) -> Result<(), String> {
    if args.get("path").is_some() {
        Ok(())
    } else {
        Err("tool argument decode failed: missing field `path`".to_string())
    }
}

async fn gate_decoding(
    set: &CapabilitySet,
    ctx: &CapabilityContext,
    args: &mut serde_json::Value,
) -> GateOutcome {
    set.gate_announcing(
        ctx,
        "write",
        false,
        args,
        |_| std::future::ready(()),
        needs_path,
    )
    .await
}

/// A call whose arguments cannot decode ends at the pure phase's end with the
/// decode error: the interactive phase, where the user is asked, and the
/// egress phase never run for it, and it is not an allowed outcome.
#[tokio::test]
async fn an_undecodable_call_is_answered_before_anyone_is_asked() {
    let (watcher, watched) = ArgsCap::arc(|_| ToolGate::Proceed);
    let (asker, asks) = PhaseCap::arc(ToolGate::Proceed, ToolGate::Allow, ToolGate::Allow);
    let set = CapabilitySet::from(vec![watcher, asker]);
    let mut args = serde_json::json!({});

    let outcome = gate_decoding(&set, &CapabilityContext::detached(), &mut args).await;

    assert!(
        matches!(&outcome, GateOutcome::Undecodable(why) if why.contains("missing field `path`")),
        "{outcome:?}"
    );
    assert_eq!(
        watched.lock().expect("seen lock").len(),
        1,
        "the pure phase ran"
    );
    assert_eq!(
        asks.load(HookOrdering::SeqCst),
        1,
        "only the pure gate was asked: no interactive, no egress"
    );
}

/// The pure gates still judge an undecodable call, and a refusal of theirs
/// is the answer: the decode error replaces nothing a gate said.
#[tokio::test]
async fn a_pure_gates_refusal_of_an_undecodable_call_still_wins() {
    let (judge, _) = ArgsCap::arc(|_| ToolGate::deny("refused first"));
    let set = CapabilitySet::from(vec![judge]);
    let outcome = gate_decoding(
        &set,
        &CapabilityContext::detached(),
        &mut serde_json::json!({}),
    )
    .await;
    assert!(
        matches!(&outcome, GateOutcome::Denied(reason, ..) if reason == "refused first"),
        "{outcome:?}"
    );
}

/// What the call is decoded as is what the pure gates left: a gate that
/// completes the arguments (a plugin's rewrite) makes it decodable, and the
/// call goes on to the interactive phase as any call does.
#[tokio::test]
async fn the_arguments_are_checked_as_the_pure_gates_left_them() {
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "a.txt");
        ToolGate::Proceed
    });
    let (asker, asks) = PhaseCap::arc(ToolGate::Proceed, ToolGate::Allow, ToolGate::Proceed);
    let set = CapabilitySet::from(vec![rewriter, asker]);
    let mut args = serde_json::json!({});
    let outcome = gate_decoding(&set, &CapabilityContext::detached(), &mut args).await;
    assert!(matches!(outcome, GateOutcome::Allowed), "{outcome:?}");
    assert_eq!(args["path"], "a.txt");
    assert_eq!(
        asks.load(HookOrdering::SeqCst),
        4,
        "two pure passes, interactive, egress"
    );
}

/// A caller's own refusal of the call keeps its reason, decodable or not.
#[tokio::test]
async fn a_callers_deny_keeps_its_reason_for_an_undecodable_call() {
    let (asker, _) = PhaseCap::arc(
        ToolGate::Proceed,
        ToolGate::deny("the caller said no"),
        ToolGate::Proceed,
    );
    let set = CapabilitySet::from(vec![asker]);
    let mut ctx = CapabilityContext::detached();
    ctx.call_decision = Some(Decision::Deny {
        reason: "the caller said no".into(),
    });
    let outcome = gate_decoding(&set, &ctx, &mut serde_json::json!({})).await;
    assert!(
        matches!(&outcome, GateOutcome::Denied(reason, ..) if reason == "the caller said no"),
        "{outcome:?}"
    );
}

/// A capability that records what the dispatcher told it at each boundary.
struct BoundaryLog(Arc<HookMutex<Vec<String>>>);

#[async_trait::async_trait]
impl Capability for BoundaryLog {
    fn name(&self) -> &'static str {
        "boundary-log"
    }
    async fn reset_session(&self, source: SessionSource) {
        self.0
            .lock()
            .expect("log lock")
            .push(format!("start:{source:?}"));
    }
    async fn shutdown(&self, reason: capabilities_core::SessionEndReason) {
        self.0
            .lock()
            .expect("log lock")
            .push(format!("end:{reason:?}"));
    }
}

#[tokio::test]
async fn a_boundary_tells_every_capability_its_source_and_reason() {
    let log: Log = Arc::default();
    let set = CapabilitySet::from(vec![
        Arc::new(BoundaryLog(log.clone())) as Arc<dyn Capability>
    ]);
    set.reset_session(SessionSource::Resume).await;
    set.reset_session(SessionSource::New).await;
    for boundary in [
        ShutdownBoundary::AgentShutdown,
        ShutdownBoundary::BundleRebuild,
        ShutdownBoundary::CancelledBuild,
        ShutdownBoundary::StartupCleanup,
        ShutdownBoundary::FrontendCleanup,
        ShutdownBoundary::Aside,
    ] {
        set.shutdown(boundary).await;
    }
    assert_eq!(
        *log.lock().expect("log lock"),
        vec![
            "start:Resume",
            "start:New",
            "end:AgentShutdown",
            "end:BundleRebuild",
            "end:AgentShutdown",
            "end:AgentShutdown",
            "end:AgentShutdown",
            "end:AgentShutdown",
        ],
        "only a rebuild that retires a capability is a rebuild; a cancelled \
         build is retired as the agent shuts down"
    );
}

/// Session-boundary behaviours for the fan-out tests.
enum Boundary {
    Hang,
    Panic,
    Rendezvous(Arc<tokio::sync::Barrier>, Arc<AtomicBool>),
}

struct BoundaryCap(Boundary);

impl BoundaryCap {
    async fn act(&self) {
        match &self.0 {
            Boundary::Hang => std::future::pending::<()>().await,
            Boundary::Panic => panic!("boom"),
            Boundary::Rendezvous(barrier, done) => {
                barrier.wait().await;
                done.store(true, HookOrdering::SeqCst);
            }
        }
    }
}

#[async_trait::async_trait]
impl Capability for BoundaryCap {
    fn name(&self) -> &'static str {
        "boundary"
    }
    async fn reset_session(&self, _source: SessionSource) {
        self.act().await;
    }
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        self.act().await;
    }
}

/// A hanging capability, a panicking one, and two that only finish if they
/// run at the same time (they meet at a barrier). Sequential dispatch would
/// time the first of the pair out; concurrent dispatch completes both.
fn boundary_set() -> (CapabilitySet, [Arc<AtomicBool>; 2]) {
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let done = [
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    ];
    let set = CapabilitySet::from(vec![
        Arc::new(BoundaryCap(Boundary::Hang)) as Arc<dyn Capability>,
        Arc::new(BoundaryCap(Boundary::Rendezvous(
            barrier.clone(),
            done[0].clone(),
        ))),
        Arc::new(BoundaryCap(Boundary::Panic)),
        Arc::new(BoundaryCap(Boundary::Rendezvous(barrier, done[1].clone()))),
    ]);
    (set, done)
}

const BOUNDARY_TEST_TIMEOUT: Duration = Duration::from_millis(200);

#[tokio::test]
async fn reset_session_is_concurrent_bounded_and_panic_isolated() {
    let (set, done) = boundary_set();
    tokio::time::timeout(
        Duration::from_secs(5),
        set.reset_session_with_timeout(SessionSource::New, BOUNDARY_TEST_TIMEOUT),
    )
    .await
    .expect("a hanging capability must not wedge the boundary");
    assert!(done.iter().all(|flag| flag.load(HookOrdering::SeqCst)));
}

#[tokio::test]
async fn shutdown_is_concurrent_bounded_and_panic_isolated() {
    let (set, done) = boundary_set();
    tokio::time::timeout(
        Duration::from_secs(5),
        set.shutdown_with_timeout(ShutdownBoundary::AgentShutdown, BOUNDARY_TEST_TIMEOUT),
    )
    .await
    .expect("a hanging capability must not wedge shutdown");
    assert!(done.iter().all(|flag| flag.load(HookOrdering::SeqCst)));
}

static X_COMMANDS: &[SlashCmd] = &[SlashCmd {
    name: "x",
    desc: "static x",
    aliases: &["ex"],
    input_hint: None,
    starts_model_turn: false,
}];

struct SlashCap {
    tag: &'static str,
    statics: &'static [SlashCmd],
    dynamic: &'static [&'static str],
}

#[async_trait::async_trait]
impl Capability for SlashCap {
    fn name(&self) -> &str {
        self.tag
    }
    fn slash_commands(&self) -> &[SlashCmd] {
        self.statics
    }
    fn dynamic_slash_commands(&self, _ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        self.dynamic
            .iter()
            .map(|verb| SlashCommandSpec::new(*verb, self.tag))
            .collect()
    }
}

fn slash_set() -> CapabilitySet {
    CapabilitySet::from(vec![
        Arc::new(SlashCap {
            tag: "dyn-first",
            statics: &[],
            dynamic: &["x", "y"],
        }) as Arc<dyn Capability>,
        Arc::new(SlashCap {
            tag: "static",
            statics: X_COMMANDS,
            dynamic: &[],
        }),
        Arc::new(SlashCap {
            tag: "dyn-second",
            statics: &[],
            dynamic: &["y"],
        }),
    ])
}

#[test]
fn slash_static_beats_dynamic_then_first_registered_wins() {
    let set = slash_set();
    let owner = |verb: &str| {
        set.resolve_slash(verb, &CapabilityContext::detached())
            .map(|target| (target.capability.name().to_string(), target.name))
    };
    assert_eq!(owner("x"), Some(("static".into(), "x".into())));
    assert_eq!(owner("EX"), Some(("static".into(), "x".into())));
    assert_eq!(owner("y"), Some(("dyn-first".into(), "y".into())));
    assert_eq!(owner("nope"), None);

    let listed: Vec<_> = set
        .slash_commands(&CapabilityContext::detached())
        .into_iter()
        .map(|spec| format!("{}:{}", spec.name, spec.description))
        .collect();
    assert_eq!(
        listed,
        vec!["x:static x", "x:dyn-first", "y:dyn-first", "y:dyn-second"]
    );
}

/// Answers every slash verb it owns with `"{tag}:{verb}:{arg}"`, except a
/// verb named `decline`, which it leaves `Unhandled`.
struct AnsweringCap {
    tag: &'static str,
    statics: &'static [SlashCmd],
}

#[async_trait::async_trait]
impl Capability for AnsweringCap {
    fn name(&self) -> &str {
        self.tag
    }
    fn slash_commands(&self) -> &[SlashCmd] {
        self.statics
    }
    async fn handle_slash(&self, verb: &str, arg: &str, _ctx: &CapabilityContext) -> SlashOutcome {
        if verb == "decline" {
            SlashOutcome::Unhandled
        } else {
            SlashOutcome::SysMsg(format!("{}:{verb}:{arg}", self.tag))
        }
    }
}

static ANSWER_COMMANDS: &[SlashCmd] = &[
    SlashCmd {
        name: "x",
        desc: "answered x",
        aliases: &["ex"],
        input_hint: None,
        starts_model_turn: false,
    },
    SlashCmd {
        name: "decline",
        desc: "never handled",
        aliases: &[],
        input_hint: None,
        starts_model_turn: false,
    },
];

#[tokio::test]
async fn handle_slash_routes_to_the_resolved_target_and_reports_unknown_and_unhandled() {
    let set = CapabilitySet::from(vec![
        Arc::new(AnsweringCap {
            tag: "first",
            statics: ANSWER_COMMANDS,
        }) as Arc<dyn Capability>,
        Arc::new(AnsweringCap {
            tag: "second",
            statics: ANSWER_COMMANDS,
        }),
    ]);
    let ctx = CapabilityContext::detached();

    // The alias resolves to the canonical verb on the first registered owner.
    match set.handle_slash("EX", "arg", &ctx).await {
        Ok(SlashOutcome::SysMsg(text)) => assert_eq!(text, "first:x:arg"),
        other => panic!("expected the first owner to answer, got {other:?}"),
    }
    assert_eq!(
        set.handle_slash("nope", "", &ctx).await.unwrap_err(),
        "Unknown command: /nope"
    );
    assert_eq!(
        set.handle_slash("decline", "", &ctx).await.unwrap_err(),
        "Capability 'first' did not handle /decline"
    );
}

/// Contributes one row per entry in `rows`, or panics when `rows` is empty.
struct StatusCap {
    tag: &'static str,
    rows: &'static [&'static str],
}

impl Capability for StatusCap {
    fn name(&self) -> &str {
        self.tag
    }
    fn status_rows(&self, _ctx: &CapabilityContext) -> Vec<StatusRow> {
        assert!(!self.rows.is_empty(), "status hook panic");
        self.rows
            .iter()
            .map(|value| StatusRow::new(self.tag, *value))
            .collect()
    }
}

#[test]
fn status_rows_concatenate_in_registration_order_and_a_panic_drops_only_its_rows() {
    let set = CapabilitySet::from(vec![
        Arc::new(StatusCap {
            tag: "a",
            rows: &["1", "2"],
        }) as Arc<dyn Capability>,
        Arc::new(StatusCap {
            tag: "boom",
            rows: &[],
        }),
        Arc::new(StatusCap {
            tag: "b",
            rows: &["3"],
        }),
    ]);
    let rows: Vec<_> = set
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .map(|row| format!("{}={}", row.field, row.value))
        .collect();
    assert_eq!(rows, vec!["a=1", "a=2", "b=3"]);
}

/// Declares the live settings named in `names` with `tag` as the default,
/// or panics when `names` is empty.
struct LiveCap {
    tag: &'static str,
    names: &'static [&'static str],
}

impl Capability for LiveCap {
    fn name(&self) -> &str {
        self.tag
    }
    fn live_settings(&self) -> Vec<LiveSetting> {
        assert!(!self.names.is_empty(), "live settings panic");
        self.names
            .iter()
            .map(|name| LiveSetting::new(name, vec![self.tag], self.tag))
            .collect()
    }
}

#[test]
fn live_settings_keep_the_first_declaration_of_a_name_and_a_panic_declares_nothing() {
    let set = CapabilitySet::from(vec![
        Arc::new(LiveCap {
            tag: "a",
            names: &["mode", "depth"],
        }) as Arc<dyn Capability>,
        Arc::new(LiveCap {
            tag: "boom",
            names: &[],
        }),
        Arc::new(LiveCap {
            tag: "b",
            names: &["mode", "width"],
        }),
    ]);
    let declared: Vec<_> = set
        .live_settings()
        .into_iter()
        .map(|setting| format!("{}={}", setting.name, setting.default))
        .collect();
    assert_eq!(declared, vec!["mode=a", "depth=a", "width=b"]);
}

/// Owns the static verb `x`, and panics in whichever slash hook `panics_in`
/// names: `"handle"`, `"static"`, or `"dynamic"`.
struct PanickingSlashCap {
    tag: &'static str,
    panics_in: &'static str,
}

#[async_trait::async_trait]
impl Capability for PanickingSlashCap {
    fn name(&self) -> &str {
        self.tag
    }
    fn slash_commands(&self) -> &[SlashCmd] {
        assert_ne!(self.panics_in, "static", "slash_commands panic");
        X_COMMANDS
    }
    fn dynamic_slash_commands(&self, _ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        assert_ne!(self.panics_in, "dynamic", "dynamic_slash_commands panic");
        vec![SlashCommandSpec::new("dyn", self.tag)]
    }
    async fn handle_slash(&self, verb: &str, _arg: &str, _ctx: &CapabilityContext) -> SlashOutcome {
        assert_ne!(self.panics_in, "handle", "handle_slash panic");
        SlashOutcome::SysMsg(format!("{}:{verb}", self.tag))
    }
}

#[tokio::test]
async fn a_panicking_slash_handler_is_reported_as_a_failure() {
    let set = CapabilitySet::from(vec![Arc::new(PanickingSlashCap {
        tag: "boom",
        panics_in: "handle",
    }) as Arc<dyn Capability>]);
    assert_eq!(
        set.handle_slash("ex", "", &CapabilityContext::detached())
            .await
            .unwrap_err(),
        "Capability 'boom' failed handling /x"
    );
}

#[tokio::test]
async fn a_panicking_slash_listing_drops_only_that_capabilitys_commands() {
    for panics_in in ["static", "dynamic"] {
        let set = CapabilitySet::from(vec![
            Arc::new(PanickingSlashCap {
                tag: "boom",
                panics_in,
            }) as Arc<dyn Capability>,
            Arc::new(PanickingSlashCap {
                tag: "fine",
                panics_in: "",
            }),
        ]);
        let listed: Vec<_> = set
            .slash_commands(&CapabilityContext::detached())
            .into_iter()
            .map(|spec| format!("{}:{}", spec.name, spec.description))
            .collect();
        // Each capability lists `x` statically and `dyn` dynamically.
        let (expected, x_owner, dyn_owner) = if panics_in == "static" {
            (vec!["x:static x", "dyn:boom", "dyn:fine"], "fine", "boom")
        } else {
            (vec!["x:static x", "x:static x", "dyn:fine"], "boom", "fine")
        };
        assert_eq!(listed, expected, "{panics_in}");

        // Routing skips the panicking listing and still reaches an owner.
        let ctx = CapabilityContext::detached();
        let owner = |verb: &'static str| {
            let set = set.clone();
            let ctx = ctx.clone();
            async move {
                match set.handle_slash(verb, "", &ctx).await {
                    Ok(SlashOutcome::SysMsg(text)) => text,
                    other => panic!("expected an answer to /{verb}, got {other:?}"),
                }
            }
        };
        assert_eq!(owner("x").await, format!("{x_owner}:x"), "{panics_in}");
        assert_eq!(
            owner("dyn").await,
            format!("{dyn_owner}:dyn"),
            "{panics_in}"
        );
    }
}

struct CountingShutdownCap(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Capability for CountingShutdownCap {
    fn name(&self) -> &'static str {
        "counting-shutdown"
    }
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        self.0.fetch_add(1, HookOrdering::SeqCst);
    }
}

#[tokio::test]
async fn shutdown_retired_skips_capabilities_shared_with_the_successor() {
    let kept_count = Arc::new(AtomicUsize::new(0));
    let retired_count = Arc::new(AtomicUsize::new(0));
    let kept: Arc<dyn Capability> = Arc::new(CountingShutdownCap(kept_count.clone()));
    let retired: Arc<dyn Capability> = Arc::new(CountingShutdownCap(retired_count.clone()));
    let added: Arc<dyn Capability> = Arc::new(CountingShutdownCap(Arc::new(AtomicUsize::new(0))));

    let previous = CapabilitySet::from(vec![kept.clone(), retired]);
    let successor = CapabilitySet::from(vec![kept, added]);
    previous
        .shutdown_retired(&successor, ShutdownBoundary::AgentShutdown)
        .await;

    assert_eq!(kept_count.load(HookOrdering::SeqCst), 0);
    assert_eq!(retired_count.load(HookOrdering::SeqCst), 1);
}

/// Records the limits and engine profile a request hook is handed.
struct ModelFactsCap(Arc<HookMutex<Vec<(model::ModelLimits, model::EngineProfile)>>>);

#[async_trait::async_trait]
impl Capability for ModelFactsCap {
    fn name(&self) -> &'static str {
        "model-facts"
    }
    async fn before_request(&self, ctx: &CapabilityContext, _edit: &mut RequestEdit<'_>) {
        self.0
            .lock()
            .expect("log lock")
            .push((ctx.limits, ctx.engine_profile));
    }
}

/// A capability reads the model's engine profile beside its limits from the
/// context of every request the run sends.
#[tokio::test]
async fn the_context_carries_the_models_limits_and_engine_profile() {
    let seen = Arc::default();
    let model = ScriptedModel::new(vec![text_turn("done")]);
    let limits = model.limits();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![Arc::new(ModelFactsCap(Arc::clone(&seen)))])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run succeeds");
    let seen = seen.lock().expect("log lock");
    assert_eq!(*seen, [(limits, scripted_profile())]);
}

type OwnerSeen = Arc<HookMutex<Vec<(&'static str, Option<String>, Option<String>)>>>;

/// A gate and an after hook that record what the tool of each call belongs to
/// and the name it has at home.
struct OwnerSeenGate(OwnerSeen);

#[async_trait::async_trait]
impl Capability for OwnerSeenGate {
    fn name(&self) -> &'static str {
        "owner-seen"
    }

    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.0.lock().expect("seen lock").push((
            "before",
            ctx.call_owner.clone(),
            ctx.call_home.clone(),
        ));
        ToolGate::Proceed
    }

    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        self.0.lock().expect("seen lock").push((
            "after",
            ctx.call_owner.clone(),
            ctx.call_home.clone(),
        ));
    }
}

/// The run loop hands the gate and the after hooks what the tool of the call
/// belongs to (`ToolDef::owner`), so a session rule can be bound to it, and the
/// name it has at home (`ToolDef::home_name`), which a plugin's hook is asked
/// about too; a tool that declared none has none.
#[tokio::test]
async fn the_gate_is_told_what_the_tool_of_the_call_belongs_to() {
    let seen: OwnerSeen = Arc::new(HookMutex::new(Vec::new()));
    let owned = Tool::from_def(
        ToolDef::new(
            "owned",
            "belongs to a server",
            serde_json::json!({"type":"object","properties":{}}),
        )
        .owned_by("acme/acme\nowned")
        .at_home("mcp__acme__owned"),
        |_ctx: CapabilityContext, _args: serde_json::Value| async {
            Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
        },
    )
    .read_only();
    let model = ScriptedModel::new(vec![
        call_turn("c1", "owned", "{}"),
        call_turn("c2", "do_it", "{}"),
        text_turn("done"),
    ]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(owned)
            .tool(recording_tool(Arc::new(HookMutex::new(None))))
            .capabilities(vec![Arc::new(OwnerSeenGate(seen.clone()))])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run succeeds");
    let owned = |phase| {
        (
            phase,
            Some("acme/acme\nowned".to_owned()),
            Some("mcp__acme__owned".to_owned()),
        )
    };
    assert_eq!(
        *seen.lock().unwrap(),
        [
            owned("before"),
            owned("after"),
            ("before", None, None),
            ("after", None, None)
        ]
    );
}
