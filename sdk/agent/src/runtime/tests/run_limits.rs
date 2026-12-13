//! Tests of the run's limits, one file per topic, and the fixtures two of them share.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use capabilities_core::ToolGates;

mod limits;
mod max_tokens;
mod polls;
mod report;

/// A tool that returns `body` each time, and counts how often it ran.
fn fixed_tool(
    name: &'static str,
    read_only: bool,
    body: String,
    ran: Arc<std::sync::atomic::AtomicU32>,
) -> Tool<CapabilityContext> {
    let tool = Tool::from_def(
        ToolDef::new(name, "test tool", serde_json::json!({"type": "object"})),
        move |_deps: CapabilityContext, _args| {
            let (body, ran) = (body.clone(), ran.clone());
            Box::pin(async move {
                ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(body)
            })
        },
    );
    if read_only {
        tool.read_only()
    } else {
        tool
    }
}

/// A capability that allows every call, so a writable tool runs.
struct AllowEverything;
#[async_trait::async_trait]
impl Capability for AllowEverything {
    fn name(&self) -> &'static str {
        "allow-everything"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for AllowEverything {
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        ToolGate::Allow
    }
}

fn tool_results_of(request: &CompletionRequest) -> Vec<String> {
    request
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect()
}
