//! The shutdown: a signal during a headless mode and the shutdown timeout's exit code.

use super::*;

#[tokio::test]
async fn headless_modes_surface_termination_instead_of_waiting_forever() {
    let signal = run_headless_until_termination(
        std::future::pending::<()>(),
        std::future::ready(runtime::terminal::TerminationSignal::Interrupt),
    )
    .await
    .unwrap_err();

    assert_eq!(signal.exit_code(), 130);
}

#[tokio::test]
async fn completed_headless_mode_wins_when_result_and_signal_are_ready() {
    let result = run_headless_until_termination(
        std::future::ready(42),
        std::future::ready(runtime::terminal::TerminationSignal::Interrupt),
    )
    .await;

    assert_eq!(result, Ok(42));
}

#[test]
fn application_shutdown_timeout_preserves_initial_signal_code() {
    use runtime::terminal::TerminationSignal;

    assert_eq!(application_shutdown_timeout_exit_code(None), 1);
    assert_eq!(
        application_shutdown_timeout_exit_code(Some(TerminationSignal::Hangup)),
        129
    );
    assert_eq!(
        application_shutdown_timeout_exit_code(Some(TerminationSignal::Interrupt)),
        130
    );
    assert_eq!(
        application_shutdown_timeout_exit_code(Some(TerminationSignal::Terminate)),
        143
    );
}
