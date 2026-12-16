//! What each request was sent (`crate::conversation::sent`): the run says it with the
//! request's start, after redaction, each block by the capability that added
//! it, and carries a text only when the session had not sent its version
//! before (a session that starts over sends it all again).

use std::sync::atomic::AtomicU32;

use crate::conversation::sent::{RequestSent, Source};

use super::*;
use capabilities_core::RequestHooks;

/// A capability that adds a block to the system prompt (the same all turn,
/// or with the secret when `secret`) and one at the end of every request,
/// numbered, so the end changes on each.
struct Adds {
    secret: bool,
    requests: AtomicU32,
}

impl Capability for Adds {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "adds"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            request: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl RequestHooks for Adds {
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let n = self
            .requests
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let key = if self.secret {
            format!(" key {}", fake_anthropic_key())
        } else {
            String::new()
        };
        edit.append_system_context(&format!("# Standing\nthe same all turn{key}"));
        edit.append_tail_context(&format!("request {n}{key}"));
    }
}

fn adds(secret: bool) -> Arc<dyn Capability> {
    Arc::new(Adds {
        secret,
        requests: AtomicU32::new(0),
    })
}

fn noop() -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |_ctx: CapabilityContext, _args| Box::pin(async { Ok::<_, String>("ok".to_string()) }),
    )
    .read_only()
}

/// What each request of one turn on `ctx` was sent: the model calls `noop`
/// once, then answers.
async fn sent_in_a_turn(
    capabilities: Vec<Arc<dyn Capability>>,
    ctx: CapabilityContext,
) -> Vec<Arc<RequestSent>> {
    sent_on("You are lulu.", capabilities, ctx).await
}

/// [`sent_in_a_turn`] with the run's own system prompt `system`.
async fn sent_on(
    system: &str,
    capabilities: Vec<Arc<dyn Capability>>,
    ctx: CapabilityContext,
) -> Vec<Arc<RequestSent>> {
    let model = ScriptedModel::new(vec![call_turn("c1", "noop", "{}"), text_turn("done")]);
    let runner = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt(system)
            .tool(noop())
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = runner.run_stream(ctx, "go", vec![]);
    let mut sent = Vec::new();
    while let Some(event) = rx.recv().await {
        if let RunEvent::RequestStart { sent: what, .. } = event {
            sent.push(what);
        }
    }
    let _ = handle.await;
    sent
}

/// The first request carries every text, each block by who added it; the
/// second carries only the end that changed. A run on the same session
/// carries nothing it sent before; a session that starts over (its state
/// dropped, as a resume or `/clear` drops it) carries it all again.
#[tokio::test]
async fn a_request_carries_only_what_the_session_has_not_sent() {
    let ctx = CapabilityContext::detached();
    let first_turn = sent_in_a_turn(vec![adds(false)], ctx.clone()).await;
    let [first, second] = first_turn.as_slice() else {
        panic!("two requests: {first_turn:#?}");
    };
    assert_eq!(first.system.text.as_deref(), Some("You are lulu."));
    assert_eq!(
        first
            .blocks
            .iter()
            .map(|block| &block.source)
            .collect::<Vec<_>>(),
        [&Source::Capability("adds".into())]
    );
    assert_eq!(
        first.blocks[0].text.as_deref(),
        Some("# Standing\nthe same all turn")
    );
    assert_eq!(first.tools[0].name.as_ref(), "noop");
    assert!(first.tools[0].tool.is_some());
    assert_eq!(first.tail[0].text.as_deref(), Some("request 1"));
    let ours = second
        .tail
        .iter()
        .find(|block| block.source == Source::Capability("adds".into()))
        .expect("the capability's end");
    assert_eq!(ours.text.as_deref(), Some("request 2"), "the end changed");
    assert_eq!(second.system.version, first.system.version);
    assert!(
        second.system.text.is_none(),
        "an unchanged prompt is not carried"
    );
    assert!(second.blocks[0].text.is_none());
    assert!(second.tools[0].tool.is_none());

    // The same session: nothing it sent before rides again.
    let again = sent_in_a_turn(vec![adds(false)], ctx.clone()).await;
    assert!(again[0].system.text.is_none());
    assert!(again[0].blocks[0].text.is_none());
    assert!(again[0].tools[0].tool.is_none());

    // A session that starts over has nothing to compare with.
    let mut fresh = ctx;
    fresh.session.state = capabilities_core::SessionState::default();
    let over = sent_in_a_turn(vec![adds(false)], fresh).await;
    assert!(over[0].system.text.is_some());
    assert!(over[0].blocks[0].text.is_some());
    assert!(over[0].tools[0].tool.is_some());
}

/// What the run records is what the model was sent: a secret in the run's
/// own system prompt, and one a capability put in the system prompt and at
/// the request's end, is redacted there before the run takes it, and no
/// piece holds it.
#[tokio::test]
async fn what_is_recorded_is_the_redacted_text() {
    let key = fake_anthropic_key();
    let sent = sent_on(
        &format!("You are lulu. The key is {key}."),
        vec![adds(true)],
        CapabilityContext::detached(),
    )
    .await;
    for request in &sent {
        let texts = std::iter::once(request.system.text.as_deref())
            .chain(request.blocks.iter().map(|block| block.text.as_deref()))
            .chain(request.tail.iter().map(|block| block.text.as_deref()))
            .flatten();
        for text in texts {
            assert!(!text.contains(&key), "the raw key was recorded: {text}");
        }
        let debug = format!("{request:?}");
        assert!(!debug.contains(&key), "the raw key was recorded: {debug}");
    }
    let system = sent[0].system.text.as_deref().unwrap_or_default();
    assert!(
        system.starts_with("You are lulu. The key is [redacted:"),
        "{system}"
    );
    let block = sent[0].blocks[0].text.as_deref().unwrap_or_default();
    assert!(block.contains("[redacted:"), "{block}");
    let tail = sent[0].tail[0].text.as_deref().unwrap_or_default();
    assert!(tail.contains("[redacted:"), "{tail}");
}
