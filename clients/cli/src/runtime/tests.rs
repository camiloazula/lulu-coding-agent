//! The TUI's entry: an opened session, termination, and which exit code or error wins.

use crate::app::App;

use super::{
    announce_resumed, finish_with_teardown, run_until_termination, terminal::TerminationSignal,
    RunOutcome,
};

#[test]
fn a_session_opened_at_startup_says_what_the_tui_shows_of_it() {
    let app = |session: Option<&str>| {
        App::new(
            None,
            std::sync::Arc::new(agent::Config::default()),
            std::sync::Arc::new(agent::Config::default()),
            session.map(str::to_string),
            Vec::new(),
        )
    };
    let said = |app: &App| {
        app.conversation
            .transcript
            .pending_blocks
            .iter()
            .filter_map(|block| match block {
                crate::turn::TurnBlock::System { text } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<String>>()
    };

    let mut resumed = app(Some("3fa2c1"));
    announce_resumed(&mut resumed);
    assert_eq!(said(&resumed), [agent::present::session_loaded("3fa2c1")]);

    let mut fresh = app(None);
    announce_resumed(&mut fresh);
    assert!(said(&fresh).is_empty(), "a new session has nothing to say");
}

#[tokio::test]
async fn termination_returns_without_waiting_for_the_run_loop() {
    let run = std::future::pending();

    let outcome = run_until_termination(run, std::future::ready(TerminationSignal::Interrupt))
        .await
        .expect("termination should return cleanly");

    assert_eq!(outcome, RunOutcome::Signalled(TerminationSignal::Interrupt));
}

#[tokio::test]
async fn completed_run_loop_error_takes_precedence() {
    let error = run_until_termination(
        std::future::ready(Err(anyhow::anyhow!("run loop failed"))),
        std::future::ready(TerminationSignal::Interrupt),
    )
    .await
    .expect_err("a completed run-loop error must not be hidden");

    assert_eq!(error.to_string(), "run loop failed");
}

#[test]
fn outcomes_preserve_conventional_signal_exit_codes() {
    assert_eq!(RunOutcome::Completed.exit_code(), 0);
    assert_eq!(
        RunOutcome::Signalled(TerminationSignal::Hangup).exit_code(),
        129
    );
    assert_eq!(
        RunOutcome::Signalled(TerminationSignal::Interrupt).exit_code(),
        130
    );
    assert_eq!(
        RunOutcome::Signalled(TerminationSignal::Terminate).exit_code(),
        143
    );
}

#[test]
fn signal_exit_survives_a_terminal_teardown_error() {
    let outcome = finish_with_teardown(
        Ok(RunOutcome::Signalled(TerminationSignal::Interrupt)),
        Err(anyhow::anyhow!("clear failed")),
    )
    .expect("signal outcome should be preserved");

    assert_eq!(outcome.exit_code(), 130);
}

#[test]
fn run_error_is_not_masked_by_a_teardown_error() {
    let error = finish_with_teardown(
        Err(anyhow::anyhow!("run failed")),
        Err(anyhow::anyhow!("teardown failed")),
    )
    .unwrap_err();

    assert_eq!(error.to_string(), "run failed");
}
