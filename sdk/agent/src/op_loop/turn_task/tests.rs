use super::*;
use crate::{CapabilityContext, Runner};
use capabilities_core::{Hooks, ToolGates};
use model::Usage;
use std::time::Duration;

mod forwarder;
mod questions;

/// A bundle around `runner` with no memory capability: turns run over an empty
/// conversation and nothing is saved.
fn bundle(runner: Runner<CapabilityContext, String>) -> Arc<AgentBundle> {
    Arc::new(
        AgentBundle::new(
            Arc::new(runner),
            Arc::new(config::Config::default()),
            None,
            None,
            Vec::new(),
        )
        .expect("test bundle has unambiguous singleton resources"),
    )
}

fn request(session_id: &str) -> TurnRequest {
    TurnRequest {
        session_id: session_id.to_string(),
        run_id: crate::bundle::tool_offload::new_run_id(),
        text: "go".to_string(),
        images: Vec::new(),
        approval: Arc::new(capabilities_core::DeniedApproval),
        cleanup_tracker: capabilities_core::AsyncCleanupTracker::default(),
        retry: false,
    }
}

/// A stream that floods the agent-event channel and then stays open. With
/// the old detached forwarding task this leaves a sender blocked behind the
/// agent-event channel when the outer turn is aborted.
struct FloodModel;

#[async_trait::async_trait]
impl model::Model for FloodModel {
    fn name(&self) -> &'static str {
        "flood-model"
    }

    async fn complete(
        &self,
        _request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        std::future::pending().await
    }

    fn stream(&self, _request: model::CompletionRequest) -> model::BoxStream {
        use futures::StreamExt as _;

        let deltas = futures::stream::iter(
            (0..512).map(|n| Ok(model::StreamEvent::TextDelta(format!("delta-{n}")))),
        );
        Box::pin(deltas.chain(futures::stream::pending()))
    }
}

/// Calls one tool, once.
struct OneCallModel;

#[async_trait::async_trait]
impl model::Model for OneCallModel {
    fn name(&self) -> &'static str {
        "one-call-model"
    }

    async fn complete(
        &self,
        _request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        std::future::pending().await
    }

    fn stream(&self, _request: model::CompletionRequest) -> model::BoxStream {
        let frames = [
            model::StreamEvent::ToolCallStart {
                id: "c1".into(),
                name: "write_it".into(),
            },
            model::StreamEvent::ToolCallArgsDelta {
                id: "c1".into(),
                fragment: "{}".into(),
            },
            model::StreamEvent::ToolCallEnd { id: "c1".into() },
            model::StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(model::StopReason::ToolUse),
            },
        ];
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

/// Defers every call, as a gate with no channel to the user does.
struct DeferEverything;

impl crate::Capability for DeferEverything {
    fn name(&self) -> &'static str {
        "defer-everything"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for DeferEverything {
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> capabilities_core::ToolGate {
        capabilities_core::ToolGate::Defer(Vec::new())
    }
}

#[tokio::test]
async fn a_deferred_run_is_an_error_for_the_inline_frontend() {
    let tool = model::Tool::from_def(
        model::ToolDef::new(
            "write_it",
            "writes",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        |_ctx: CapabilityContext, _args: serde_json::Value| async {
            Ok::<String, String>("{}".to_string())
        },
    );
    let turn = TurnTask {
        bundle: bundle(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(OneCallModel))
                .system_prompt("test")
                .tool(tool)
                .capabilities(vec![Arc::new(DeferEverything)])
                .build()
                .expect("test agent has a model"),
        ),
        request: request(""),
        questions: None,
    };
    let (event_tx, _event_rx) = mpsc::channel(64);

    let Err(error) = turn.run(event_tx).await else {
        panic!("a deferred run must not settle as a turn");
    };
    assert!(
        error.to_string().contains("deferred 1 tool call"),
        "{error}"
    );
}

#[tokio::test]
async fn aborting_turn_cannot_forward_deltas_after_reset_boundary() {
    let turn = TurnTask {
        bundle: bundle(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(FloodModel))
                .system_prompt("test")
                .build()
                .expect("test agent has a model"),
        ),
        request: request("test-session"),
        questions: None,
    };

    // Capacity one deterministically parks the event forwarder on its first
    // delta while the request's start occupies the channel.
    let (event_tx, mut event_rx) = mpsc::channel(1);
    let reset_tx = event_tx.clone();
    let handle = tokio::spawn(turn.run(event_tx));
    tokio::time::timeout(Duration::from_secs(2), async {
        while event_rx.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the turn's first event should reach the agent event channel");
    // Give the producer enough polls to queue more deltas behind the
    // blocked forwarder before cancellation.
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }

    handle.abort();
    let Err(join_error) = handle.await else {
        panic!("turn should be aborted");
    };
    assert!(
        join_error.is_cancelled(),
        "abort must cancel the whole turn task"
    );

    // Queue the same kind of boundary the agent emits after clearing a
    // session while the channel is still full. A detached forwarder was
    // already waiting for that slot and would win it, placing a stale delta
    // before (and then more after) SessionCleared.
    let reset = tokio::spawn(async move {
        reset_tx
            .send(AgentEvent::SessionCleared)
            .await
            .expect("test receiver stays open");
    });
    // The one event in the channel is the turn's first, its request's
    // start; the forwarder was parked on the delta after it.
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::RequestStart { n: 1, .. })
    ));
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), event_rx.recv())
            .await
            .expect("reset marker should not be blocked by a stale forwarder"),
        Some(AgentEvent::SessionCleared)
    ));
    reset.await.expect("reset sender task should finish");

    assert!(
        tokio::time::timeout(Duration::from_millis(100), event_rx.recv())
            .await
            .expect("event channel should close once reset is delivered")
            .is_none(),
        "no stale turn delta may cross the reset boundary"
    );
}

#[tokio::test]
async fn forwarder_flushes_the_draft_before_the_rejection_notice() {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    // `[Call` could open a leaked `[Calling tool …]` marker, so the filter
    // holds it back until the notice forces a flush.
    for event in [
        RunEvent::TextDelta("draft [Call".to_string()),
        RunEvent::FinishRejected {
            capability: "grounding".to_string(),
            reason: "unsupported claim\nmore detail".to_string(),
            draft_bytes: None,
        },
        RunEvent::TextDelta("final".to_string()),
    ] {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;

    let mut before = String::new();
    let mut after = String::new();
    let mut notice = None;
    while let Some(event) = event_rx.recv().await {
        match event {
            AgentEvent::TextDelta { data } if notice.is_none() => before.push_str(&data),
            AgentEvent::TextDelta { data } => after.push_str(&data),
            AgentEvent::DraftRejected {
                capability, reason, ..
            } => {
                notice = Some((capability, reason));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert_eq!(before, "draft [Call", "the whole draft precedes the notice");
    assert_eq!(
        notice,
        Some((
            "grounding".to_string(),
            "unsupported claim\nmore detail".to_string()
        ))
    );
    assert_eq!(after, "final", "the filter is clean for the retry");
}

/// Announces a read on every request and never makes the call.
struct AlwaysStallsModel;

#[async_trait::async_trait]
impl model::Model for AlwaysStallsModel {
    fn name(&self) -> &'static str {
        "always-stalls-model"
    }

    async fn complete(
        &self,
        _request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        std::future::pending().await
    }

    fn stream(&self, _request: model::CompletionRequest) -> model::BoxStream {
        let frames = [
            model::StreamEvent::TextDelta("Let me read the remaining crates:".into()),
            model::StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            },
        ];
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

/// A turn that stalls after its nudge settles incomplete: it has no answer,
/// and the frontend hears why after the narration it streamed.
#[tokio::test]
async fn a_stalled_turn_settles_incomplete_with_the_notice_after_its_text() {
    let turn = TurnTask {
        bundle: bundle(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(AlwaysStallsModel))
                .system_prompt("test")
                .build()
                .expect("test agent has a model"),
        ),
        request: request(""),
        questions: None,
    };
    let (event_tx, mut event_rx) = mpsc::channel(64);

    let settled = turn
        .run(event_tx)
        .await
        .expect("an incomplete turn settles");

    assert_eq!(settled.output(), "", "an incomplete turn has no answer");
    assert_eq!(
        settled.incomplete(),
        Some(&crate::TurnIncomplete {
            reason: crate::IncompleteReason::Stalled,
            promised: "Let me read the remaining crates:".to_string(),
            recovery_spent: false,
        })
    );
    let mut events = Vec::new();
    while let Ok(event) = event_rx.try_recv() {
        events.push(event);
    }
    let Some(AgentEvent::TurnIncomplete { ending }) = events.last() else {
        panic!("the notice is the turn's last event: {events:?}");
    };
    assert_eq!(ending.reason, crate::IncompleteReason::Stalled);
    assert_eq!(ending.promised, "Let me read the remaining crates:");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::TextDelta { .. })),
        "the narration streamed before the notice: {events:?}"
    );
}

#[tokio::test]
async fn forwarder_flushes_the_narration_before_the_incomplete_notice() {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        RunEvent::TextDelta("Let me read [Call".to_string()),
        RunEvent::TurnIncomplete(crate::TurnIncomplete {
            reason: crate::IncompleteReason::Truncated,
            promised: "read".to_string(),
            recovery_spent: false,
        }),
    ] {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;

    let mut text = String::new();
    let mut notice = None;
    while let Some(event) = event_rx.recv().await {
        match event {
            AgentEvent::TextDelta { data } => {
                assert!(notice.is_none(), "no text after the notice");
                text.push_str(&data);
            }
            AgentEvent::TurnIncomplete { ending } => {
                notice = Some((ending.reason, ending.promised));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert_eq!(text, "Let me read [Call");
    assert_eq!(
        notice,
        Some((crate::IncompleteReason::Truncated, "read".to_string()))
    );
}

/// Each response's counted request moves the gauge during the turn, and a
/// silent cut reaches the frontends as its own event.
#[tokio::test]
async fn forwarder_moves_the_gauge_per_response_and_relays_a_cut() {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        RunEvent::RequestCounted {
            tokens: 1_200,
            window: 32_768,
            split: crate::ContextSplit {
                system: 100,
                tools: 300,
                messages: 800,
            },
        },
        RunEvent::PromptCut {
            expected: 9_100,
            reported: 4_000,
        },
        RunEvent::ThinkingCut {
            thought: 2_500,
            limit: 2_000,
            recovery: crate::ThinkingRecovery::ReasoningOff,
        },
        RunEvent::ThinkingRepeat {
            thought: 1_200,
            looped: 300,
            recovery: crate::ThinkingRecovery::ReasoningOff,
        },
        RunEvent::RepeatCut {
            dropped: 600,
            bytes: 2_400,
        },
        RunEvent::RequestCounted {
            tokens: 9_100,
            window: 32_768,
            split: crate::ContextSplit {
                messages: 9_100,
                ..crate::ContextSplit::default()
            },
        },
    ] {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;

    let mut seen = Vec::new();
    while let Some(event) = event_rx.recv().await {
        seen.push(match event {
            AgentEvent::ContextUsage {
                used_tokens,
                window_tokens,
                split,
            } => format!(
                "gauge {used_tokens}/{window_tokens} {}+{}+{}",
                split.system, split.tools, split.messages
            ),
            AgentEvent::PromptCut { expected, reported } => format!("cut {reported}/{expected}"),
            AgentEvent::ThinkingCut { thought, limit, .. } => {
                format!("thought {thought}/{limit}")
            }
            AgentEvent::ThinkingRepeat {
                thought, looped, ..
            } => {
                format!("looped {looped}/{thought}")
            }
            AgentEvent::RepeatCut { dropped, bytes } => format!("repeat {dropped}/{bytes}"),
            other => panic!("unexpected event: {other:?}"),
        });
    }
    assert_eq!(
        seen,
        [
            "gauge 1200/32768 100+300+800",
            "cut 4000/9100",
            "thought 2500/2000",
            "looped 300/1200",
            // No text had reached the frontends, so none of it is the loop.
            "repeat 600/0",
            "gauge 9100/32768 0+0+9100"
        ]
    );
}

/// The run counts a loop in raw stream bytes, but the frontends hold the
/// text the leak filter let through: the count is translated, so a loop whose
/// copies carry a leaked closing tag does not make a frontend cut into the
/// reply it keeps.
#[tokio::test]
async fn a_repeat_cut_counts_in_the_filtered_text_the_frontends_hold() {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    // What reached the frontends: "keep\n" and "LOOP\n" (the closing tag
    // is stripped). The loop is the raw "LOOP</think>\n": 13 bytes.
    for event in [
        RunEvent::TextDelta("keep\n".into()),
        RunEvent::TextDelta("LOOP</think>\n".into()),
        RunEvent::RepeatCut {
            dropped: 3,
            bytes: 13,
        },
    ] {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;

    let mut text = String::new();
    let mut cut = None;
    while let Some(event) = event_rx.recv().await {
        match event {
            AgentEvent::TextDelta { data } => text.push_str(&data),
            AgentEvent::RepeatCut { bytes, .. } => cut = Some(bytes),
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert_eq!(text, "keep\nLOOP\n");
    assert_eq!(cut, Some(5), "the loop as the frontends hold it");
    // A frontend cutting that many bytes keeps exactly the reply before it.
    let mut held = text;
    crate::present::drop_tail(&mut held, 5);
    assert_eq!(held, "keep\n");
}

/// A leaked marker split across pieces is held by the live filter until it is
/// whole and then stripped, as a marker in one piece is: the count follows
/// what the frontends actually got, which is worked out over the pieces as
/// they arrived.
#[tokio::test]
async fn a_repeat_cut_counts_a_marker_that_was_split_across_pieces() {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        RunEvent::TextDelta("[Calling tool:".into()),
        RunEvent::TextDelta(" read_file]\n".into()),
        RunEvent::TextDelta("LOOP\n".into()),
        RunEvent::RepeatCut {
            dropped: 1,
            bytes: 5,
        },
    ] {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;

    let mut text = String::new();
    let mut cut = None;
    while let Some(event) = event_rx.recv().await {
        match event {
            AgentEvent::TextDelta { data } => text.push_str(&data),
            AgentEvent::RepeatCut { bytes, .. } => cut = Some(bytes),
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert_eq!(text, "\nLOOP\n", "the marker is gone, however it was split");
    assert_eq!(cut, Some(5), "the loop as the frontends hold it");
    let mut held = text;
    crate::present::drop_tail(&mut held, 5);
    assert_eq!(held, "\n");
}

/// The reply before a loop stands, and so does the part of it the filter still
/// held back (a mention of a tag that never closed): it reaches the frontends
/// before the cut, not with the loop.
#[tokio::test]
async fn a_repeat_cut_sends_the_held_text_of_the_reply_it_keeps() {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        RunEvent::TextDelta("The <thinking> tag. Answer A.\n".into()),
        RunEvent::TextDelta("LOOP\n".into()),
        RunEvent::RepeatCut {
            dropped: 1,
            bytes: 5,
        },
    ] {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;

    let mut text = String::new();
    let mut cut = None;
    while let Some(event) = event_rx.recv().await {
        match event {
            AgentEvent::TextDelta { data } => text.push_str(&data),
            AgentEvent::RepeatCut { bytes, .. } => cut = Some(bytes),
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert_eq!(text, "The  tag. Answer A.\n");
    assert_eq!(cut, Some(0), "none of the loop reached the frontends");
}

/// The byte lengths `cut` leaves of eight `a`s, a character and `count`
/// `b`s, for a two-, a three- and a four-byte character and each `count`
/// from `from` to `to`: a cut counted from the end goes across the character
/// somewhere in the range, and somewhere ends at it.
fn kept_tail(cut: impl Fn(&str) -> usize, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let text = format!("aaaaaaaa{character}{}", "b".repeat(count));
                    cut(&text).to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The text shown before a loop's last raw bytes is cut before a character
/// across the cut.
#[test]
fn the_text_before_a_tail_is_cut_before_a_character_across_the_cut() {
    let shown = |text: &str| {
        let mut shown = ShownText::new();
        shown.push(text);
        shown.shown_before_tail(4).len()
    };
    assert_eq!(
        kept_tail(shown, 0, 4),
        "é 6 7 8 8 10, € 7 8 8 8 11, 😀 8 8 8 8 12"
    );
}
