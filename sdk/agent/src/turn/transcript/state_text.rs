//! The whole of a transcript's state as text, for the tests that pin what a
//! reset leaves: every field by today's name, its instants as milliseconds
//! after the clock's origin and its maps in sorted order, so the text is the
//! same on every run and stays the same while fields move into parts.
use std::fmt::Write as _;
use std::time::Instant;

use super::Transcript;

impl Transcript {
    /// Every field of the transcript, one `name: value` line each.
    pub(in crate::turn) fn state_text(&self) -> String {
        let origin = self.clock.origin.0;
        let ms = |at: Instant| at.saturating_duration_since(origin).as_millis().to_string();
        let ms_of = |at: Option<Instant>| at.map_or_else(|| "-".to_string(), ms);
        let sorted = |keys: Vec<&String>| {
            let mut keys = keys;
            keys.sort();
            format!("{keys:?}")
        };
        let live = &self.live;
        let mut text = String::new();
        let mut line = |name: &str, value: String| {
            let _ = writeln!(text, "{name}: {value}");
        };
        line("pending_blocks", format!("{:?}", self.pending_blocks));
        line("transcript_cells", self.transcript_cells.len().to_string());
        line("active_block", format!("{:?}", self.active_block));
        line("running_steps", format!("{:?}", self.running_steps));
        line("held_steps", format!("{:?}", self.held_steps));
        line("live.streaming", live.streaming.to_string());
        line("live.began", ms_of(live.began));
        line("live.phase", live.phase.label().to_string());
        line("live.phase_at", ms(live.phase_at));
        line("live.out_tokens", live.out_tokens.to_string());
        line("live.redo", format!("{:?}", live.redo));
        line("live.stopped", format!("{:?}", live.stopped));
        line("live.started", sorted(self.calls.started.keys().collect()));
        line(
            "live.announced",
            sorted(self.calls.announced.keys().collect()),
        );
        line("live.settled", sorted(self.calls.settled.iter().collect()));
        line("live.work", format!("{:?}", self.calls.work));
        line(
            "live.models_own",
            sorted(self.calls.models_own.keys().collect()),
        );
        line("live.thinking_began", ms_of(live.thinking_began));
        line(
            "last_response",
            format!("{:?}", self.reply_so_far.last_response),
        );
        line(
            "copy_continues",
            self.reply_so_far.copy_continues.to_string(),
        );
        line("reply_turn", format!("{:?}", self.reply_so_far.reply_turn));
        line("next_id", self.next_id.to_string());
        line("taken_cap", self.taken_cap.to_string());
        line("at", ms_of(self.clock.at));
        line("dropped", self.dropped.to_string());
        for (index, mark) in self.marks.iter().enumerate() {
            line(
                &format!("marks[{index}]"),
                format!(
                    "start {} message {:?} began {} ended {} closed_at {:?} saved {} not_kept {}",
                    mark.start,
                    mark.message,
                    ms(mark.began),
                    ms_of(mark.ended),
                    mark.closed_at,
                    mark.saved,
                    mark.not_kept.len(),
                ),
            );
        }
        line("marks", self.marks.len().to_string());
        line(
            "narration_solid",
            self.reply_so_far.narration_solid.to_string(),
        );
        let counts = self.line_counts.lock().map_or(0, |counts| counts.len());
        line("line_counts", counts.to_string());
        line("node_ids", self.book.node_ids.to_string());
        line("active_part", format!("{:?}", self.book.active_part));
        line("early", self.early.is_some().to_string());
        line("session", format!("{:?}", self.book.session));
        line("provider", format!("{:?}", self.book.provider));
        line(
            "window_runs",
            sorted(self.book.window_runs.keys().collect()),
        );
        line(
            "window_marked",
            sorted(self.book.window_marked.iter().collect()),
        );
        line("restored", sorted(self.restored.keys().collect()));
        text
    }
}
