//! The silent-stream watchdog: a request whose stream delivers no
//! output for too long is stopped.
//!
//! Output is what [`model::StreamEvent::is_output`] says it is: text, thinking
//! and tool-call pieces that carry something. A keepalive comment, an empty
//! delta, a usage update or the end of a call are not, so a server that
//! withholds a tool call until it is whole (and sends only keepalives meanwhile)
//! does not keep the request alive. Nothing here knows which server it is
//! talking to: the clock reads the events only.
//!
//! Two limits, as `docs/design/engines.md` ("The silent-stream watchdog")
//! has them. Once output has begun, the stream may be silent for the model's
//! `silence_secs`. Before the first output the engine is reading the prompt,
//! which takes longer the larger the prompt is, so the allowance grows with
//! the prompt's tokens and is capped by `hard_limit_secs` (the ceiling on any
//! silent wait, not on the time a stream that keeps delivering takes).
//!
//! [`StreamWatch`] is a pure state machine over [`tokio::time::Instant`], so a
//! test with the clock paused drives it exactly.

use std::time::Duration;

use model::{
    ModelSettings, DEFAULT_HARD_LIMIT_SECS, DEFAULT_SILENCE_SECS, FIRST_OUTPUT_SECS_PER_1K_TOKENS,
};
use tokio::time::Instant;

use super::cut_reply::RunCut;
use super::QUIET_NOTICE_AFTER;

/// How long one request's stream may be silent: once output has started, and
/// before it does. `None`: never cut for silence (the model's setting is `0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct StreamBudget {
    /// The silence allowed after the last output.
    pub(super) silence: Option<Duration>,
    /// The silence allowed before the first output.
    pub(super) first_output: Option<Duration>,
}

impl StreamBudget {
    /// No limit at all.
    pub(super) const OFF: Self = Self {
        silence: None,
        first_output: None,
    };

    /// The budget of a request of `prompt_tokens` tokens to a model with
    /// `settings`. The first output may take the silence limit plus
    /// [`FIRST_OUTPUT_SECS_PER_1K_TOKENS`] seconds for each 1,000 tokens of
    /// the prompt, up to the hard limit (never less than the silence limit
    /// itself); a hard limit of `0` sets no ceiling.
    pub(super) fn of(settings: &ModelSettings, prompt_tokens: usize) -> Self {
        let watchdog = settings.stream_watchdog.unwrap_or_default();
        let silence = watchdog.silence_secs.unwrap_or(DEFAULT_SILENCE_SECS);
        if silence == 0 {
            return Self::OFF;
        }
        let hard = watchdog.hard_limit_secs.unwrap_or(DEFAULT_HARD_LIMIT_SECS);
        let thousands = u64::try_from(prompt_tokens.div_ceil(1000)).unwrap_or(u64::MAX);
        let mut first =
            silence.saturating_add(FIRST_OUTPUT_SECS_PER_1K_TOKENS.saturating_mul(thousands));
        if hard > 0 {
            first = first.min(hard.max(silence));
        }
        Self {
            silence: Some(Duration::from_secs(silence)),
            first_output: Some(Duration::from_secs(first)),
        }
    }

    /// Whether any limit applies.
    pub(super) fn is_on(&self) -> bool {
        self.silence.is_some()
    }
}

/// One stream's clock.
#[derive(Debug)]
pub(super) struct StreamWatch {
    budget: StreamBudget,
    started: Instant,
    last_output: Option<Instant>,
    /// A quiet notice is out for the stretch of silence now running.
    quiet_noticed: bool,
}

impl StreamWatch {
    pub(super) fn new(budget: StreamBudget, now: Instant) -> Self {
        Self {
            budget,
            started: now,
            last_output: None,
            quiet_noticed: false,
        }
    }

    /// Whether the budget limits anything.
    pub(super) fn is_on(&self) -> bool {
        self.budget.is_on()
    }

    /// Output arrived at `now`. Returns `true` when a quiet notice was out, so
    /// the caller says the quiet is over before the output's own event.
    pub(super) fn output(&mut self, now: Instant) -> bool {
        self.last_output = Some(now);
        std::mem::take(&mut self.quiet_noticed)
    }

    /// Whether any output has arrived.
    pub(super) fn output_started(&self) -> bool {
        self.last_output.is_some()
    }

    /// How long the stream has been silent at `now`: since its last output, or
    /// since the request began.
    pub(super) fn silent_for(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.last_output.unwrap_or(self.started))
    }

    /// When the stream is to be stopped if nothing arrives first.
    pub(super) fn deadline(&self) -> Option<Instant> {
        match self.last_output {
            Some(last) => self.budget.silence.map(|silence| last + silence),
            None => self.budget.first_output.map(|first| self.started + first),
        }
    }

    /// When the quiet notice is due: [`QUIET_NOTICE_AFTER`] after the last
    /// output, once output has begun (a stream still reading its prompt is not
    /// "writing a call with no output"), and once per stretch.
    fn quiet_at(&self) -> Option<Instant> {
        if self.quiet_noticed {
            return None;
        }
        self.last_output.map(|last| last + QUIET_NOTICE_AFTER)
    }

    /// The next moment the clock needs the caller: the earlier of the deadline
    /// and the quiet notice. `None` when neither can come.
    pub(super) fn next_wake(&self) -> Option<Instant> {
        match (self.deadline(), self.quiet_at()) {
            (Some(deadline), Some(quiet)) => Some(deadline.min(quiet)),
            (one, other) => one.or(other),
        }
    }

    /// The cut, when the deadline has passed at `now`.
    pub(super) fn expired(&self, now: Instant) -> Option<RunCut> {
        let deadline = self.deadline()?;
        (now >= deadline).then(|| RunCut::Silent {
            waited: self.silent_for(now),
            output_started: self.output_started(),
        })
    }

    /// The milliseconds of quiet to announce, when the notice is due at `now`;
    /// the stretch is then marked noticed.
    pub(super) fn quiet_due(&mut self, now: Instant) -> Option<u64> {
        let at = self.quiet_at()?;
        if now < at {
            return None;
        }
        self.quiet_noticed = true;
        Some(u64::try_from(self.silent_for(now).as_millis()).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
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
}
