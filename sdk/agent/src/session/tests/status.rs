//! Session tests of `/status`, the status snapshot, the context text and headless slash commands.

use super::*;

#[tokio::test]
async fn status_slash_is_listed_and_renders_report() {
    let mut agent = test_agent_with_text_model("ok", 8192);
    let (event_tx, _event_rx) = mpsc::channel(1);
    let (_op_tx, mut op_rx) = mpsc::channel(1);

    assert!(agent
        .slash_command_list("")
        .iter()
        .any(|command| command.name == "status"));

    let outcome = agent
        .run_slash("", "status", "", &mut op_rx, &event_tx)
        .await
        .expect("status slash succeeds");
    let capabilities_core::SlashOutcome::SysMsg(text) = outcome else {
        panic!("status should render a system message");
    };

    assert!(text.contains("## Project"));
    assert!(text.contains("## Model"));
    assert!(text.contains("## Checks"));
    assert!(!text.contains("# /status"));
}

#[tokio::test]
async fn status_snapshot_op_reads_the_live_bundle_workspace_and_model() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let root =
        std::env::temp_dir().join(format!("lulu-agent-status-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let agent = test_agent_with_text_model_in("ok", 8192, vec![root.clone()]);
    let (op_tx, _event_rx, _agent_task) = agent.start();
    let (reply, response) = tokio::sync::oneshot::channel();

    op_tx
        .send(AgentOp::StatusSnapshot {
            session_id: String::new(),
            reply,
        })
        .await
        .unwrap();
    let report = response.await.unwrap();

    let row = |field: &str| {
        report
            .workspace
            .iter()
            .find(|row| row.field == field)
            .map(|row| row.value.as_str())
    };
    assert_eq!(
        row("cwd"),
        root.file_name().and_then(std::ffi::OsStr::to_str)
    );
    // `id` is the canonical `provider:id` rendering of the selection; the bare
    // name is reported separately as `model`.
    assert!(report
        .model
        .iter()
        .any(|row| row.field == "id" && row.value == "openai:text-test-model"));
    assert!(report
        .model
        .iter()
        .any(|row| row.field == "model" && row.value == "text-test-model"));

    op_tx.send(AgentOp::Shutdown).await.unwrap();
    std::fs::remove_dir_all(root).ok();
}

/// Reports the provider the agent's detached context carried, proving
/// `/status` rows come from the bundle with live run state.
struct StatusRowCap;

impl capabilities_core::Capability for StatusRowCap {
    fn name(&self) -> &'static str {
        "status-row-test"
    }

    fn status_rows(
        &self,
        ctx: &capabilities_core::CapabilityContext,
    ) -> Vec<capabilities_core::StatusRow> {
        vec![capabilities_core::StatusRow::new(
            "seen provider",
            ctx.model
                .provider
                .as_ref()
                .map_or("none", ProviderName::as_str),
        )]
    }
}

#[tokio::test]
async fn status_snapshot_includes_capability_rows_from_the_bundle() {
    let agent = test_agent_with_capability(Arc::new(StatusRowCap));
    let report = agent.bundle.status_report("").await;

    assert_eq!(
        report.capabilities,
        vec![
            capabilities_core::StatusRow::new("profile", "agents"),
            capabilities_core::StatusRow::new("seen provider", "none")
        ]
    );
    let markdown = report.to_markdown();
    assert!(markdown.contains("## Capabilities"));
    assert!(markdown.contains("| seen provider | none |"));
}

/// `/context`, the text a headless frontend (ACP, one-shot) shows, carries
/// the plan beside the breakdown, from the bundle's own model.
#[tokio::test]
async fn the_context_text_shows_what_each_part_of_a_request_may_take() {
    let agent = test_agent();
    let markdown = agent.bundle.context_breakdown("").await.to_markdown();
    assert!(markdown.contains("| Plan | May take |"), "{markdown}");
    for field in ["Reply room", "Thinking allowance", "Tool result cap"] {
        assert!(
            markdown.contains(&format!("| {field} |")),
            "{field} in {markdown}"
        );
    }
}

const MOCK_SLASH: &[capabilities_core::SlashCmd] = &[capabilities_core::SlashCmd {
    name: "mock",
    desc: "Run the mock command",
    aliases: &["m"],
    input_hint: Some("value"),
    starts_model_turn: false,
}];

struct DynamicSlashCap;

#[async_trait::async_trait]
impl capabilities_core::Capability for DynamicSlashCap {
    fn name(&self) -> &'static str {
        "dynamic-slash-test"
    }

    fn kind(&self) -> capabilities_core::CapabilityKind {
        capabilities_core::CapabilityKind::Mandatory
    }

    fn hooks(&self) -> capabilities_core::Hooks<'_> {
        capabilities_core::Hooks {
            slash: Some(self),
            ..capabilities_core::Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl capabilities_core::SlashCommands for DynamicSlashCap {
    fn slash_commands(&self) -> &[capabilities_core::SlashCmd] {
        MOCK_SLASH
    }

    fn dynamic_slash_commands(
        &self,
        _ctx: &capabilities_core::CapabilityContext,
    ) -> Vec<capabilities_core::SlashCommandSpec> {
        vec![
            capabilities_core::SlashCommandSpec::new("dynamic", "Run a dynamic command")
                .input_hint("optional instructions")
                .model_turn(),
        ]
    }

    async fn handle_slash(
        &self,
        verb: &str,
        arg: &str,
        _ctx: &capabilities_core::CapabilityContext,
    ) -> capabilities_core::SlashOutcome {
        match verb {
            "mock" => capabilities_core::SlashOutcome::SysMsg(format!("mock: {arg}")),
            "dynamic" => capabilities_core::SlashOutcome::Chat(format!("chat: {arg}")),
            _ => capabilities_core::SlashOutcome::Unhandled,
        }
    }
}

#[tokio::test]
async fn headless_slash_metadata_and_chat_outcome_are_preserved() {
    let registry = Arc::new(capabilities_core::Registry::new());
    capabilities_core::register_capability(&registry, |_| Arc::new(DynamicSlashCap));
    let mut agent = test_agent_with_window_and_registry(8_192, Some(registry));
    let commands = agent.slash_command_list("");

    let mock = commands
        .iter()
        .find(|command| command.name == "mock")
        .expect("static command should be listed");
    assert_eq!(mock.aliases, ["m"]);
    assert_eq!(mock.input_hint.as_deref(), Some("value"));
    let dynamic = commands
        .iter()
        .find(|command| command.name == "dynamic")
        .expect("dynamic command should be listed");
    assert_eq!(dynamic.input_hint.as_deref(), Some("optional instructions"));
    assert!(dynamic.starts_model_turn);
    assert!(!mock.starts_model_turn);

    let (event_tx, _event_rx) = mpsc::channel(1);
    let (_op_tx, mut op_rx) = mpsc::channel(1);
    let outcome = agent
        .run_slash("", "dynamic", "details", &mut op_rx, &event_tx)
        .await
        .expect("dynamic slash should succeed");
    assert!(matches!(
        outcome,
        capabilities_core::SlashOutcome::Chat(ref text) if text == "chat: details"
    ));

    let outcome = agent
        .run_slash("", "m", "alias", &mut op_rx, &event_tx)
        .await
        .expect("static alias should resolve to its canonical handler");
    assert!(matches!(
        outcome,
        capabilities_core::SlashOutcome::SysMsg(ref text) if text == "mock: alias"
    ));
}
