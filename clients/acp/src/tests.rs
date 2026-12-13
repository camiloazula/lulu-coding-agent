#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

mod commands;
mod events;
mod model_picker;
mod notices;
mod router;
mod saves;
mod shell;
use agent::capabilities_core::Capability;
use agent::present;
use agent::AgentErrorSource;
use agent::ProviderName;
use agent_client_protocol::schema::v1::{SessionConfigKind, SessionConfigSelectOptions};
use std::time::Duration;

/// The effort levels a test provider declares under `effort_levels` (its
/// protocol's): lulu offers and sends an effort only for levels it can back
/// (#356), and a bare provider backs none.
fn declared_levels(protocol: agent::BackendProtocol) -> Vec<String> {
    agent::providers::effort_level_names(protocol)
        .into_iter()
        .map(String::from)
        .collect()
}

/// A config whose `openai` and `anthropic` providers declare their protocols'
/// levels.
fn declared_config() -> Config {
    let mut cfg = Config::default();
    for (provider, protocol) in [
        (ProviderName::openai(), agent::BackendProtocol::OpenAi),
        (ProviderName::anthropic(), agent::BackendProtocol::Anthropic),
    ] {
        cfg.providers.entry(provider).or_default().effort_levels = Some(declared_levels(protocol));
    }
    cfg
}

/// A server with no model and no agent behind it, and a prompt of `thread`
/// running on it, for a test that works below the protocol.
fn state_running(thread: &SessionId) -> (Arc<AcpState>, turn::Running, mpsc::Receiver<AgentOp>) {
    let (op_tx, op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    let running = state.mark_running(thread);
    (state, running, op_rx)
}

/// Session memory on a directory that is never created unless a test saves:
/// these tests must never touch the user's `~/.lulu/sessions`.
/// Where a unit test's state would save a default: a scratch file, never
/// the user's own config. No unit test saves one.
fn scratch_config() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("lulu-acp-tests-config-{}.yaml", std::process::id()))
}

fn test_memory() -> Arc<dyn agent::capabilities_core::SessionMemory> {
    Arc::new(capability_memory::FileMemory::at(
        std::env::temp_dir().join(format!("lulu-acp-tests-unused-{}", std::process::id())),
    ))
}

/// One of each `AgentEvent` variant, with the name of each. The match names
/// every variant, so a new one fails to compile here, in `is_turn_event` and
/// in the turn loop until it has a place.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn one_of_each_event() -> Vec<(&'static str, AgentEvent)> {
    let events = vec![
        AgentEvent::TextDelta { data: "a".into() },
        AgentEvent::ThinkingDelta { data: "b".into() },
        AgentEvent::ToolStart {
            name: "read".into(),
            label: agent::capabilities_core::tool_label("read", &serde_json::json!({})),
            args: serde_json::json!({}),
            call_id: "c1".into(),
        },
        AgentEvent::ToolArgsRewritten {
            call_id: "c1".into(),
            label: agent::capabilities_core::tool_label("read", &serde_json::json!({"path": "b"})),
            args: serde_json::json!({"path": "b"}),
        },
        AgentEvent::ToolCalling {
            verb: Some("Edit".into()),
        },
        AgentEvent::HookRunning {
            label: Some("Checking the call".into()),
        },
        AgentEvent::StreamQuiet {
            quiet_ms: Some(12_000),
        },
        AgentEvent::ToolProgress {
            call_id: "c1".into(),
            chunk: "line\n".into(),
            spent: false,
        },
        AgentEvent::ToolEnd {
            call_id: "c1".into(),
            result: "{}".into(),
            held: None,
        },
        AgentEvent::DraftRejected {
            capability: "grounding".into(),
            reason: "unsupported".into(),
            draft_solid_bytes: None,
        },
        AgentEvent::TurnIncomplete {
            ending: agent::TurnIncomplete {
                reason: agent::IncompleteReason::Stalled,
                promised: String::new(),
                recovery_spent: false,
            },
        },
        AgentEvent::RequestStart {
            n: 1,
            model: "m".into(),
            sent: Arc::new(agent::sent::RequestSent::of_system("sys")),
        },
        AgentEvent::RequestEnd {
            n: 1,
            ending: agent::RequestEnding::Answered,
            usage: agent::model::Usage::default(),
            cache_reported: true,
            usage_reported: false,
            first_token_ms: Some(5),
            stop: None,
            broke: None,
        },
        AgentEvent::UsageUpdate {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
        AgentEvent::Error {
            message: "boom".into(),
            source: AgentErrorSource::Run,
        },
        AgentEvent::Compacted {
            before: 4,
            after: 2,
            in_turn: false,
            summary: None,
        },
        AgentEvent::Compacting,
        AgentEvent::PromptCut {
            expected: 9,
            reported: 4,
        },
        AgentEvent::ThinkingCut {
            thought: 2_500,
            limit: 2_000,
            recovery: agent::ThinkingRecovery::ReasoningOff,
        },
        AgentEvent::ThinkingRepeat {
            thought: 1_200,
            looped: 300,
            recovery: agent::ThinkingRecovery::ReasoningOff,
        },
        AgentEvent::RepeatCut {
            dropped: 600,
            bytes: 2_400,
        },
        AgentEvent::ContextUsage {
            used_tokens: 1,
            window_tokens: 2,
            split: agent::ContextSplit::default(),
        },
        AgentEvent::SlashCommandsUpdated {
            commands: Vec::new(),
        },
        AgentEvent::SessionSaved {
            session_id: "s".into(),
        },
        AgentEvent::SessionSettingChanged {
            session_id: "s".into(),
            name: "effort".into(),
            value: "high".into(),
            was: None,
        },
        AgentEvent::SessionCleared,
        AgentEvent::Nudged {
            kind: agent::NudgeKind::EmptyReply,
            text: Some("Your last reply was empty.".into()),
            calls: Vec::new(),
        },
        AgentEvent::Shed {
            n: 2,
            results: 1,
            tokens: 100,
            calls: Vec::new(),
        },
        AgentEvent::ModelChanged {
            was: None,
            is: None,
        },
        AgentEvent::ToolsChanged {
            added: vec!["bash".into()],
            removed: Vec::new(),
            changed: Vec::new(),
        },
        AgentEvent::WorkingSetChanged {
            session_id: "s".into(),
            change: agent::capabilities_core::ChangeEvent {
                path: "a.rs".into(),
                file: None,
            },
        },
        AgentEvent::ApprovalRequest {
            approval_id: 1,
            tool_name: "bash".into(),
            label: agent::capabilities_core::tool_label("bash", &serde_json::json!({})),
            args: serde_json::json!({}),
            call_id: "c2".into(),
            session_rule: None,
            findings: Vec::new(),
        },
    ];
    events
        .into_iter()
        .map(|event| {
            let name = match &event {
                AgentEvent::TextDelta { .. } => "TextDelta",
                AgentEvent::ThinkingDelta { .. } => "ThinkingDelta",
                AgentEvent::ToolStart { .. } => "ToolStart",
                AgentEvent::ToolArgsRewritten { .. } => "ToolArgsRewritten",
                AgentEvent::ToolCalling { .. } => "ToolCalling",
                AgentEvent::HookRunning { .. } => "HookRunning",
                AgentEvent::StreamQuiet { .. } => "StreamQuiet",
                AgentEvent::ToolProgress { .. } => "ToolProgress",
                AgentEvent::ToolEnd { .. } => "ToolEnd",
                AgentEvent::DraftRejected { .. } => "DraftRejected",
                AgentEvent::TurnIncomplete { .. } => "TurnIncomplete",
                AgentEvent::RequestStart { .. } => "RequestStart",
                AgentEvent::RequestEnd { .. } => "RequestEnd",
                AgentEvent::UsageUpdate { .. } => "UsageUpdate",
                AgentEvent::Done { .. } => "Done",
                AgentEvent::TurnIdle => "TurnIdle",
                AgentEvent::Error { .. } => "Error",
                AgentEvent::Compacted { .. } => "Compacted",
                AgentEvent::Compacting => "Compacting",
                AgentEvent::PromptCut { .. } => "PromptCut",
                AgentEvent::ThinkingCut { .. } => "ThinkingCut",
                AgentEvent::ThinkingRepeat { .. } => "ThinkingRepeat",
                AgentEvent::RepeatCut { .. } => "RepeatCut",
                AgentEvent::ContextUsage { .. } => "ContextUsage",
                AgentEvent::SlashCommandsUpdated { .. } => "SlashCommandsUpdated",
                AgentEvent::SessionSaved { .. } => "SessionSaved",
                AgentEvent::SessionSettingChanged { .. } => "SessionSettingChanged",
                AgentEvent::SessionSettingKept { .. } => "SessionSettingKept",
                AgentEvent::SessionReset { .. } => "SessionReset",
                AgentEvent::SessionCleared => "SessionCleared",
                AgentEvent::WorkingSetChanged { .. } => "WorkingSetChanged",
                AgentEvent::ApprovalRequest { .. } => "ApprovalRequest",
                AgentEvent::Nudged { .. } => "Nudged",
                AgentEvent::Shed { .. } => "Shed",
                AgentEvent::ModelChanged { .. } => "ModelChanged",
                AgentEvent::ToolsChanged { .. } => "ToolsChanged",
            };
            (name, event)
        })
        .collect()
}
