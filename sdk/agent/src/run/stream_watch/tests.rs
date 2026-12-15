//! The silent-stream watchdog: its defaults and settings, its deadline, its notice.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use model::StreamWatchdog;

use super::*;

fn settings(silence: Option<u64>, hard: Option<u64>) -> ModelSettings {
    ModelSettings {
        stream_watchdog: Some(StreamWatchdog {
            silence_secs: silence,
            hard_limit_secs: hard,
        }),
        ..ModelSettings::default()
    }
}

fn secs(budget: StreamBudget) -> (Option<u64>, Option<u64>) {
    (
        budget.silence.map(|d| d.as_secs()),
        budget.first_output.map(|d| d.as_secs()),
    )
}

/// With no setting: 180 s of silence, and a first-output allowance of
/// 15 s per 1,000 tokens of prompt on top, up to 600 s.
#[test]
fn the_defaults_scale_the_first_output_with_the_prompt() {
    let of = |tokens| secs(StreamBudget::of(&ModelSettings::default(), tokens));
    assert_eq!(of(0), (Some(180), Some(180)));
    assert_eq!(of(1), (Some(180), Some(195)), "a started thousand counts");
    assert_eq!(of(4_000), (Some(180), Some(240)));
    assert_eq!(of(16_000), (Some(180), Some(420)));
    assert_eq!(of(28_000), (Some(180), Some(600)));
    assert_eq!(of(200_000), (Some(180), Some(600)), "the ceiling");
}

/// `silence_secs: 0` turns the watchdog off for the model; a hard limit
/// of `0` takes the ceiling away; a hard limit under the silence limit
/// never shortens the silence limit.
#[test]
fn the_settings_move_each_limit() {
    assert_eq!(
        StreamBudget::of(&settings(Some(0), None), 50_000),
        StreamBudget::OFF
    );
    assert!(!StreamBudget::OFF.is_on());
    assert_eq!(
        secs(StreamBudget::of(&settings(None, Some(0)), 100_000)),
        (Some(180), Some(180 + 15 * 100)),
        "no ceiling"
    );
    assert_eq!(
        secs(StreamBudget::of(&settings(Some(300), None), 4_000)),
        (Some(300), Some(360))
    );
    assert_eq!(
        secs(StreamBudget::of(&settings(Some(900), None), 4_000)),
        (Some(900), Some(900)),
        "the ceiling is never under the silence limit"
    );
    assert_eq!(
        secs(StreamBudget::of(&settings(None, Some(300)), 28_000)),
        (Some(180), Some(300))
    );
}

#[tokio::test(start_paused = true)]
async fn the_deadline_follows_the_last_output() {
    let start = Instant::now();
    let mut watch = StreamWatch::new(StreamBudget::of(&ModelSettings::default(), 4_000), start);
    assert_eq!(watch.deadline(), Some(start + Duration::from_secs(240)));
    assert_eq!(watch.quiet_at(), None, "no notice before any output");
    let at = start + Duration::from_secs(100);
    assert!(!watch.output(at));
    assert_eq!(watch.deadline(), Some(at + Duration::from_secs(180)));
    assert_eq!(watch.next_wake(), Some(at + QUIET_NOTICE_AFTER));
    assert_eq!(watch.expired(at + Duration::from_secs(179)), None);
    assert!(matches!(
        watch.expired(at + Duration::from_secs(180)),
        Some(RunCut::Silent { output_started: true, waited }) if waited == Duration::from_secs(180)
    ));
}

#[tokio::test(start_paused = true)]
async fn a_quiet_notice_comes_once_a_stretch_and_ends_with_the_output() {
    let start = Instant::now();
    let mut watch = StreamWatch::new(StreamBudget::of(&ModelSettings::default(), 0), start);
    watch.output(start);
    assert_eq!(watch.quiet_due(start + Duration::from_secs(9)), None);
    assert_eq!(
        watch.quiet_due(start + Duration::from_secs(10)),
        Some(10_000)
    );
    assert_eq!(
        watch.quiet_due(start + Duration::from_secs(20)),
        None,
        "once"
    );
    assert_eq!(watch.next_wake(), watch.deadline());
    assert!(
        watch.output(start + Duration::from_secs(21)),
        "the output says the quiet is over"
    );
    assert!(!watch.output(start + Duration::from_secs(22)));
    assert_eq!(
        watch.quiet_due(start + Duration::from_secs(32)),
        Some(10_000),
        "a new stretch has its own notice"
    );
}

#[tokio::test(start_paused = true)]
async fn a_watch_with_no_budget_never_wakes_before_output() {
    let start = Instant::now();
    let mut watch = StreamWatch::new(StreamBudget::OFF, start);
    assert!(!watch.is_on());
    assert_eq!(watch.next_wake(), None);
    watch.output(start);
    assert_eq!(watch.deadline(), None);
    assert_eq!(
        watch.next_wake(),
        Some(start + QUIET_NOTICE_AFTER),
        "the notice still comes"
    );
    assert_eq!(watch.expired(start + Duration::from_secs(10_000)), None);
}
