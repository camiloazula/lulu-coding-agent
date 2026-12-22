//! The two repeat watches of one stream, the thinking's ([`ThoughtWatch`]) and
//! the reply's ([`RepeatWatch`]), and what they leave for the request's report
//! ([`WatchReport`]).

use super::repetition::RepeatWatch;
use super::thought_watch::ThoughtWatch;
use super::watch_report::{
    LoopFound, WatchOff, WatchOffWhy, WatchReport, WatchView, WatchedStream, REPEAT_RULES,
    SAMPLE_CHARS,
};

/// The watches on one stream. Each stream is a watch of its own: the
/// thinking's starts empty and reads none of the text, as the text's reads
/// none of the thinking.
pub(super) struct RepeatWatches {
    pub(super) text: RepeatWatch,
    pub(super) thinking: ThoughtWatch,
    /// The bytes of the reply a length-limit continuation carries, which the
    /// text watch counts and the report does not.
    prior_len: usize,
    /// The thinking allowance in tokens, and the request's `max_tokens`, as
    /// the report states them.
    think_limit: Option<usize>,
    max_tokens: Option<u32>,
    /// How many bytes of text and of thought had arrived when the first
    /// call began, after which neither is watched.
    call_began: Option<(usize, usize)>,
    /// The loop that stopped the stream, once one did.
    fired: Option<LoopFound>,
}

impl RepeatWatches {
    /// The watches for a stream that continues `prior` (empty otherwise).
    pub(super) fn new(prior: &str, think_limit: Option<usize>, max_tokens: Option<u32>) -> Self {
        Self {
            text: RepeatWatch::after(prior),
            thinking: ThoughtWatch::new(),
            prior_len: prior.len(),
            think_limit,
            max_tokens,
            call_began: None,
            fired: None,
        }
    }

    /// The first call of the reply began, with `text_bytes` of text and
    /// `thought_bytes` of thought before it. Neither exact loop is read from
    /// here; the thought's other layers go on.
    pub(super) fn call_began(&mut self, text_bytes: usize, thought_bytes: usize) {
        self.call_began.get_or_insert((text_bytes, thought_bytes));
        self.thinking.call_began();
    }

    /// The reply became a loop: `keep` bytes of the stream's own text are
    /// what is kept, and `loop_text` is the rest.
    pub(super) fn text_looped(&mut self, keep: usize, loop_text: &str) {
        self.fired = self.found(WatchedStream::Text, keep, loop_text);
    }

    /// The thinking became a loop: `keep` bytes of it are what is kept, and
    /// `loop_text` is the rest.
    pub(super) fn thought_looped(&mut self, keep: usize, loop_text: &str) {
        self.fired = self.found(WatchedStream::Thinking, keep, loop_text);
    }

    fn found(&self, stream: WatchedStream, at: usize, loop_text: &str) -> Option<LoopFound> {
        let hit = match stream {
            WatchedStream::Text => self.text.fired(),
            WatchedStream::Thinking => self.thinking.fired(),
        }?;
        Some(LoopFound {
            stream,
            rule: hit.rule,
            at,
            period: hit.period,
            copies: hit.copies,
            sample: loop_text.chars().take(SAMPLE_CHARS).collect(),
            cut: loop_text.chars().nth(SAMPLE_CHARS).is_some(),
        })
    }

    /// What the watches saw of a stream that delivered `thought_bytes` of
    /// thought and `text_bytes` of text.
    pub(super) fn report(&self, thought_bytes: usize, text_bytes: usize) -> WatchReport {
        let (text_off, thought_off) = self.call_began.unzip();
        WatchReport {
            rules: REPEAT_RULES,
            think_limit: self.think_limit,
            max_tokens: self.max_tokens,
            thought_bytes,
            text_bytes,
            thinking: (thought_bytes > 0).then(|| view_of(self.thinking.view(), 0, thought_off)),
            text: (text_bytes > 0).then(|| view_of(self.text.view(), self.prior_len, text_off)),
            fired: self.fired.clone(),
        }
    }
}

/// What a watch saw (`view`), its byte counts read from the stream's own
/// start (`carried` bytes before it that the watch also read), and the byte
/// at which the first call began, when one did and the watch was not off
/// already.
fn view_of(mut view: WatchView, carried: usize, call_at: Option<usize>) -> WatchView {
    if let Some(peak) = &mut view.stale {
        peak.streak_at = peak.streak_at.saturating_sub(carried);
        peak.tally_at = peak.tally_at.saturating_sub(carried);
        peak.chorus_at = peak.chorus_at.saturating_sub(carried);
        peak.template_at = peak.template_at.saturating_sub(carried);
    }
    if let Some(off) = &mut view.off {
        off.at = off.at.saturating_sub(carried);
    } else {
        view.off = call_at.map(|at| WatchOff {
            why: WatchOffWhy::CallBegun,
            at,
        });
    }
    view
}
