//! Slash tests of the skills: a skill as a command, the skills panel and copy.

use super::*;
use crate::events::senders::LoopSenders;

fn skills_slash_commands(workspace_dirs: &[std::path::PathBuf]) -> Vec<SlashCommandSpec> {
    capability_skills::discover_for_profile(
        &agent::Config::default(),
        agent::config::DEFAULT_PROFILE,
        workspace_dirs,
        &[],
    )
    .into_iter()
    .map(|skill| {
        SlashCommandSpec::new(skill.name, skill.description)
            .input_hint("optional instructions")
            .model_turn()
    })
    .collect()
}

#[tokio::test]
async fn skill_slash_invocation_dispatches_as_chat() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![
            SlashCommandSpec::new("manual-test", "Manual smoke-test skill")
                .input_hint("optional instructions"),
        ],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    assert!(is_known_verb(&app, "manual-test"));
    let responder = tokio::spawn(async move {
        match op_rx.recv().await.unwrap() {
            AgentOp::Slash {
                verb, arg, reply, ..
            } => {
                assert_eq!(verb, "manual-test");
                assert_eq!(arg, "check the support file");
                reply
                    .send(Ok(SlashOutcome::Chat(
                        "Use the `manual-test` skill with these arguments:\n\ncheck the support file"
                            .to_string(),
                    )))
                    .unwrap();
            }
            other => panic!("expected agent slash dispatch, got {other:?}"),
        }
        match op_rx.recv().await.unwrap() {
            AgentOp::SlashCommands { reply, .. } => {
                reply.send(Vec::new()).unwrap();
            }
            other => panic!("expected command catalog refresh, got {other:?}"),
        }
        // The skill's turn is the conversation's first: its id comes first.
        match op_rx.recv().await.unwrap() {
            AgentOp::ReserveSessionId { reply, .. } => {
                reply.send(Ok("session-1".to_string())).unwrap();
            }
            other => panic!("expected a session reservation, got {other:?}"),
        }
        op_rx.recv().await.unwrap()
    });

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/manual-test check the support file",
    )
    .await;

    match responder.await.unwrap() {
        AgentOp::Chat { text, images, .. } => {
            assert!(images.is_empty());
            assert!(text.contains("Use the `manual-test` skill"));
            assert!(text.contains("check the support file"));
        }
        other => panic!("expected skill slash to dispatch chat, got {other:?}"),
    }
    assert!(app.turn.is_streaming);
}

#[test]
fn skill_slash_commands_appear_in_palette_when_capability_active() {
    let workspace = tempfile::tempdir().unwrap();
    write_project_skill(workspace.path(), "manual-test", "Manual smoke-test skill");
    let workspace_dirs = vec![workspace.path().to_path_buf()];
    let app = App::new_with_workspace_dirs(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        skills_slash_commands(&workspace_dirs),
        Arc::from(workspace_dirs),
    );

    let matches = palette(&app);
    assert!(matches.iter().any(|command| {
        command.name == "manual-test" && command.description == "Manual smoke-test skill"
    }));
}

#[test]
fn skill_slash_commands_are_disabled_with_capability() {
    let workspace = tempfile::tempdir().unwrap();
    write_project_skill(workspace.path(), "manual-test", "Manual smoke-test skill");
    let app = App::new_with_workspace_dirs(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
        Arc::from(vec![workspace.path().to_path_buf()]),
    );

    assert!(!is_known_verb(&app, "manual-test"));
    assert!(!palette(&app)
        .iter()
        .any(|command| command.name == "manual-test"));
}

#[tokio::test]
async fn skills_subcommands_open_panel_without_mutating_config() {
    let mut merged = agent::Config {
        model: Some("openai:project".parse().unwrap()),
        ..agent::Config::default()
    };
    merged
        .providers
        .entry(agent::ProviderName::openai())
        .or_default()
        .base_url = Some("http://project-only.invalid/v1".to_string());
    let global = agent::Config::default();
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(merged),
        Arc::new(global),
        None,
        Vec::new(),
    );

    skills_command::open(&mut app, "");

    assert!(matches!(app.panel, panels::ActivePanel::Skills(_)));
    assert!(app.settings.global_config.skills_trusted_pins().is_empty());
    assert!(app.conversation.transcript.pending_blocks.is_empty());
}

#[test]
fn copy_hands_the_clipboard_a_scrubbed_last_response() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    // A pasted shell line must not carry the escape sequence the TUI never
    // showed, nor a bidi override that reverses what the user reads.
    let transcript = &mut app.conversation.transcript;
    transcript.begin(Some(agent::turn::UserMessage {
        text: "the command?".to_string(),
        verb_len: None,
    }));
    transcript.apply(&agent::AgentEvent::TextDelta {
        data: "echo hi\x1b]0;pwned\x07\n\u{202e}rm -rf /".to_string(),
    });
    transcript.apply(&agent::AgentEvent::TurnIdle);
    match agent::commands::plan::copy("", &app.conversation.transcript) {
        agent::commands::plan::CopyAsk::Text { text, .. } => {
            assert_eq!(text, "echo hi]0;pwned\nrm -rf /");
        }
        other => panic!("expected text to copy, got {other:?}"),
    }
}

/// `/skills` runs the builtin even when the skills capability offers an
/// agent command of the same name and an argument follows: the sheet opens
/// at once and nothing waits on the agent (§10).
#[tokio::test]
async fn skills_with_an_argument_opens_the_sheet_and_asks_the_agent_nothing() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![SlashCommandSpec::new(
            "skills",
            "List or reload Agent Skills",
        )],
    );
    app.start_stream();
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/skills reload",
    )
    .await;
    assert!(matches!(app.panel, panels::ActivePanel::Skills(_)));
    assert!(op_rx.try_recv().is_err(), "no op is sent to the agent");
}
