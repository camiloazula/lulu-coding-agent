//! Slash tests of chips: an agent command's expanded arguments and a chip glued to the verb.

use super::*;
use crate::events::senders::LoopSenders;

/// A skill's arguments get their pastes back; the verb is what was typed, so a
/// paste can never be the command (§9.1).
#[tokio::test]
async fn an_agent_command_gets_its_arguments_expanded() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![SlashCommandSpec::new(
            "manual-test",
            "Manual smoke-test skill",
        )],
    );
    let pasted: String = (1..=9)
        .map(|n| format!("step {n}\n"))
        .collect::<Vec<_>>()
        .concat();
    app.paste_into_input(&pasted);
    let typed = format!("/manual-test follow {}", app.composer.input_buf);
    app.composer.input_buf.clear();
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let expected = format!("follow {pasted}");
    let responder = tokio::spawn(async move {
        match op_rx.recv().await.unwrap() {
            AgentOp::Slash { arg, reply, .. } => {
                assert_eq!(arg, expected.trim_end());
                reply
                    .send(Err(agent::SlashError::Unknown {
                        verb: "follow".to_string(),
                    }))
                    .unwrap();
            }
            other => panic!("expected agent slash dispatch, got {other:?}"),
        }
    });
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        &typed,
    )
    .await;
    responder.await.unwrap();
}

/// A chip glued to the verb is no command: the verb is split from the typed
/// text, so the paste is never dispatched (§9.1), with or without a space.
#[tokio::test]
async fn a_chip_glued_to_the_verb_is_an_unknown_command() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
    );
    app.paste_into_input(&"quit\n".repeat(9));
    let chip = app.composer.input_buf.clone();
    app.composer.input_buf.clear();
    for typed in [format!("/compact{chip}"), format!("/aside{chip}")] {
        let (op_tx, mut op_rx) = mpsc::channel(1);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let action = run_slash(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx),
            &typed,
        )
        .await;
        assert!(matches!(action, SlashAction::Continue), "{typed}");
        assert!(!app.aside.is_open(), "{typed}: no card");
        drop(op_tx);
        assert!(op_rx.recv().await.is_none(), "{typed}: nothing sent");
        assert!(
            app.conversation
                .transcript
                .pending_blocks
                .iter()
                .any(|block| matches!(
                    block,
                    TurnBlock::Error { text, .. } if text.starts_with("Unknown command")
                )),
            "{typed}: {:?}",
            app.conversation.transcript.pending_blocks
        );
    }
}
