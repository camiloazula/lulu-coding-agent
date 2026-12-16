//! The terminal's progress bar: each sequence, when it is sent and kept alive, and cleared.

use agent::turn::TurnStop;

use super::*;

const REMOVE: &str = "\x1b]9;4;0;\x1b\\";
const WORKING: &str = "\x1b]9;4;3;\x1b\\";
const WAITING: &str = "\x1b]9;4;4;100\x1b\\";
const FAILED: &str = "\x1b]9;4;2;100\x1b\\";

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// The bytes are pinned, so a bump of the crate that changes them fails
/// here and not in a terminal.
#[test]
fn each_bar_is_its_exact_sequence() {
    assert_eq!(sequence(Signal::Off), REMOVE);
    assert_eq!(sequence(Signal::Working), WORKING);
    assert_eq!(sequence(Signal::Waiting), WAITING);
    assert_eq!(sequence(Signal::Failed), FAILED);
}

#[test]
fn a_pipe_is_never_a_terminal_that_draws_it() {
    assert!(!supported(false));
}

#[test]
fn an_idle_prompt_sends_nothing_ever() {
    let mut reporter = Reporter::new(true);
    let start = Instant::now();
    for n in 0..100 {
        assert_eq!(reporter.next(Activity::Idle, start + secs(n)), None);
        assert_eq!(
            reporter.next(Activity::Stopped(TurnStop::ByYou), start + secs(n)),
            None
        );
    }
    assert_eq!(reporter.clear(), None);
}

#[test]
fn a_turn_sends_once_then_each_keep_alive_then_off() {
    let mut reporter = Reporter::new(true);
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    assert_eq!(
        reporter.next(Activity::Working, at(0)),
        Some(Signal::Working)
    );
    for ms in [80, 160, 500, 999] {
        assert_eq!(reporter.next(Activity::Working, at(ms)), None, "{ms}");
    }
    assert_eq!(
        reporter.next(Activity::Working, at(1000)),
        Some(Signal::Working),
        "the keep-alive"
    );
    assert_eq!(reporter.next(Activity::Working, at(1500)), None);
    assert_eq!(
        reporter.next(Activity::Working, at(2000)),
        Some(Signal::Working)
    );
    assert_eq!(reporter.next(Activity::Idle, at(2080)), Some(Signal::Off));
    assert_eq!(reporter.next(Activity::Idle, at(2160)), None);
    assert_eq!(reporter.next(Activity::Idle, at(9000)), None);
}

#[test]
fn a_change_is_sent_at_once_whatever_the_keep_alive() {
    let mut reporter = Reporter::new(true);
    let start = Instant::now();
    assert_eq!(
        reporter.next(Activity::Working, start),
        Some(Signal::Working)
    );
    assert_eq!(
        reporter.next(Activity::Waiting, start + Duration::from_millis(10)),
        Some(Signal::Waiting)
    );
    assert_eq!(
        reporter.next(Activity::Working, start + Duration::from_millis(20)),
        Some(Signal::Working)
    );
}

/// The red bar is sent once, kept alive while it shows and taken down once
/// when the SDK's rule ends it (when, and that it never comes back, is
/// pinned in `agent::turn`).
#[test]
fn a_failure_is_kept_alive_then_taken_down_once() {
    let mut reporter = Reporter::new(true);
    let start = Instant::now();
    let failed = Activity::Stopped(TurnStop::Failed);
    assert_eq!(
        reporter.next(Activity::Working, start),
        Some(Signal::Working)
    );
    let half = Duration::from_millis(500);
    assert_eq!(reporter.next(failed, start + secs(1)), Some(Signal::Failed));
    assert_eq!(reporter.next(failed, start + secs(1) + half), None);
    assert_eq!(
        reporter.next(failed, start + secs(2)),
        Some(Signal::Failed),
        "the keep-alive reaches the red bar too"
    );
    assert_eq!(reporter.next(failed, start + secs(5)), Some(Signal::Failed));
    assert_eq!(reporter.next(failed, start + secs(6)), Some(Signal::Off));
    for n in 7..30 {
        assert_eq!(
            reporter.next(failed, start + secs(n)),
            None,
            "nothing more is sent for the same failure"
        );
    }
}

#[test]
fn a_stop_by_you_clears_the_bar_and_is_never_red() {
    let mut reporter = Reporter::new(true);
    let start = Instant::now();
    reporter.next(Activity::Working, start);
    assert_eq!(
        reporter.next(Activity::Stopped(TurnStop::ByYou), start + secs(1)),
        Some(Signal::Off)
    );
}

#[test]
fn an_unsupported_terminal_is_never_sent_anything() {
    let mut reporter = Reporter::new(false);
    let start = Instant::now();
    for activity in [
        Activity::Working,
        Activity::Waiting,
        Activity::Stopped(TurnStop::Failed),
        Activity::Idle,
    ] {
        assert_eq!(reporter.next(activity, start), None);
        assert_eq!(reporter.next(activity, start + secs(60)), None);
    }
    assert_eq!(reporter.shown(), Signal::Off);
    assert_eq!(reporter.clear(), None);
}

#[test]
fn clearing_gives_the_bar_back_once() {
    let mut reporter = Reporter::new(true);
    let start = Instant::now();
    reporter.next(Activity::Waiting, start);
    assert_eq!(reporter.shown(), Signal::Waiting);
    assert_eq!(reporter.clear(), Some(Signal::Off));
    assert_eq!(reporter.shown(), Signal::Off);
    assert_eq!(reporter.clear(), None);
    assert_eq!(
        reporter.next(Activity::Waiting, start + Duration::from_millis(1)),
        Some(Signal::Waiting),
        "a bar sent after a clear is sent whole"
    );
}
