//! Debounced scheduler for transcript reflow on terminal resize.
//!
//! Terminal scrollback is not retained state — once we've written wrapped
//! lines into it, the terminal owns those rows. When the user resizes
//! width, the terminal's own rewrap is unreliable for our mixed content
//! (markdown tables, code-block rules, padded user bars). The reflow path
//! treats `app.conversation.transcript.transcript_cells` as authoritative, wipes terminal
//! scrollback, and re-emits at the new width.
//!
//! This module owns the *when*, not the *how*: when a resize lands we arm
//! a short debounce deadline; the run loop's tick fires the actual rebuild
//! once the deadline expires and no further resize has bumped it.
//!
//! Separately tracking observed width vs. last-rebuilt width matters
//! because terminals can settle on a final size *after* the rebuild that
//! handled the resize event. A follow-up tick samples the new width and
//! triggers one more pass if needed.

use std::time::{Duration, Instant};

/// Time between the last resize observation and the rebuild firing.
/// Short enough to feel instant, long enough that a continuous drag
/// resolves to a single rebuild at the final size.
pub(crate) const REFLOW_DEBOUNCE: Duration = Duration::from_millis(75);

#[derive(Debug, Default)]
pub(crate) struct ReflowState {
    /// Last terminal width any draw observed. `None` means we haven't
    /// seen the terminal yet — the first observation seeds state without
    /// scheduling work, because there's no prior emission to repair.
    last_observed_width: Option<u16>,
    /// Width at which scrollback was last rebuilt. Compared against the
    /// current observed width to decide whether another pass is needed.
    last_reflow_width: Option<u16>,
    /// Width the next pending rebuild will target. Distinct from
    /// `last_observed_width` so a settled-late terminal can still get one
    /// final pass.
    pending_width: Option<u16>,
    /// Deadline at which `pending_width` will fire. `None` when nothing
    /// is queued.
    pending_until: Option<Instant>,
    /// A resize fired while a turn was streaming. The streaming output's
    /// transient line wrapping needs to be replaced by the finalized
    /// markdown wrapping after the turn ends — this flag survives
    /// debounce expiry and is cleared by `take_stream_finish_needed`.
    pending_stream_finish: bool,
}

impl ReflowState {
    /// Record the latest observed width and report what changed about it.
    /// First observation initializes `last_reflow_width` too, so it
    /// doesn't trigger a redundant rebuild on the very first draw.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn note_width(&mut self, width: u16) -> WidthObservation {
        let previous = self.last_observed_width.replace(width);
        if previous.is_none() {
            self.last_reflow_width = Some(width);
        }
        WidthObservation {
            changed: previous.is_some_and(|p| p != width),
            initialized: previous.is_none(),
        }
    }

    /// True when the current width hasn't been rebuilt for yet (and
    /// isn't already queued).
    pub(crate) fn reflow_needed_for_width(&self, width: u16) -> bool {
        self.last_reflow_width != Some(width) && self.pending_width != Some(width)
    }

    /// Push the debounce deadline forward. Pass `Some(width)` for
    /// width-driven rebuilds; height-only reasons pass `None` so they
    /// don't suppress a later width repair in the same draw cycle.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn schedule(&mut self, target_width: Option<u16>) {
        if let Some(w) = target_width {
            self.pending_width = Some(w);
        }
        self.pending_until = Some(Instant::now() + REFLOW_DEBOUNCE);
    }

    /// Run the rebuild now — caller has decided the deadline has passed.
    /// Clears the pending deadline but leaves `pending_width` until a
    /// successful `mark_reflowed_width`.
    pub(crate) fn clear_pending(&mut self) {
        self.pending_until = None;
    }

    pub(crate) fn pending_until(&self) -> Option<Instant> {
        self.pending_until
    }

    /// True when there's a pending rebuild whose deadline has passed.
    /// The run-loop tick calls this to decide whether to invoke the
    /// reflow function.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn is_due(&self, now: Instant) -> bool {
        self.pending_until.is_some_and(|d| d <= now)
    }

    /// Record that scrollback now reflects `width`. Clears
    /// `pending_width` so a follow-up draw at the same width is a no-op.
    pub(crate) fn mark_reflowed_width(&mut self, width: u16) {
        self.last_reflow_width = Some(width);
        self.pending_width = None;
    }

    /// Flag that the resize landed while a turn was streaming. The
    /// stream-end path consumes this to force one more pass against the
    /// finalized markdown.
    pub(crate) fn mark_stream_time(&mut self) {
        self.pending_stream_finish = true;
    }

    /// Consume the stream-time flag. Called once the stream finalizes —
    /// the caller schedules an immediate rebuild if this returns true.
    pub(crate) fn take_stream_finish_needed(&mut self) -> bool {
        std::mem::take(&mut self.pending_stream_finish)
    }
}

/// What `note_width` saw. The two flags are independent: a first-ever
/// observation is `initialized: true, changed: false` because there was
/// no prior width to compare against.
pub(crate) struct WidthObservation {
    pub(crate) changed: bool,
    pub(crate) initialized: bool,
}
