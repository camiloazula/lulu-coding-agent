//! The whole of a transcript's state as text, for the tests that pin what a
//! reset leaves: every field by today's name and every value it holds, its
//! instants as milliseconds after the clock's origin and its maps in sorted
//! order, so the text is the same on every run and stays the same while
//! fields move into parts.
use std::fmt::Debug;
use std::fmt::Write as _;
use std::time::{Instant, SystemTime};

use super::Transcript;

impl Transcript {
    /// Every field of the transcript, one `name: value` line each.
    pub(in crate::turn) fn state_text(&self) -> String {
        let origin = self.clock.origin.0;
        let ms = |at: Instant| at.saturating_duration_since(origin).as_millis();
        let ms_of =
            |at: Option<Instant>| at.map_or_else(|| "-".to_string(), |at| ms(at).to_string());
        let wall_ms = |wall: SystemTime| {
            wall.duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |since| since.as_millis())
        };
        let live = &self.live;
        let mut text = String::new();
        let mut line = |name: &str, value: String| {
            let _ = writeln!(text, "{name}: {value}");
        };
        line("pending_blocks", format!("{:?}", self.pending_blocks));
        line("transcript_cells", format!("{:?}", self.transcript_cells));
        line("active_block", format!("{:?}", self.active_block));
        line("running_steps", format!("{:?}", self.running_steps));
        line("held_steps", format!("{:?}", self.held_steps));
        line("live.streaming", live.streaming.to_string());
        line("live.began", ms_of(live.began));
        line("live.phase", live.phase.label().to_string());
        line("live.phase_at", ms(live.phase_at).to_string());
        line("live.out_tokens", live.out_tokens.to_string());
        line("live.redo", format!("{:?}", live.redo));
        line("live.stopped", format!("{:?}", live.stopped));
        line(
            "live.started",
            sorted(live.started.iter().map(|(id, call)| {
                let at = ms(call.at);
                format!("{id}: {} {:?} {} at {at}", call.name, call.label, call.args)
            })),
        );
        line(
            "live.announced",
            sorted(live.announced.iter().map(|(id, call)| {
                let since = ms_of(call.since);
                format!(
                    "{id}: {} {:?} {} since {since}",
                    call.name, call.label, call.args
                )
            })),
        );
        line("live.settled", sorted_debug(live.settled.iter()));
        line("live.work", format!("{:?}", live.work));
        line(
            "live.models_own",
            sorted(
                live.models_own
                    .iter()
                    .map(|(id, (label, args))| format!("{id}: {label:?} {args}")),
            ),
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
                    "start {} message {:?} began {} ended {} closed_at {:?} saved {} wall {}",
                    mark.start,
                    mark.message,
                    ms(mark.began),
                    ms_of(mark.ended),
                    mark.closed_at,
                    mark.saved,
                    wall_ms(mark.wall),
                ),
            );
            line(
                &format!("marks[{index}].log"),
                format!("{:?}", mark.log.timed(ms)),
            );
            line(
                &format!("marks[{index}].not_kept"),
                sorted_debug(mark.not_kept.iter()),
            );
        }
        line("marks", self.marks.len().to_string());
        line(
            "narration_solid",
            self.reply_so_far.narration_solid.to_string(),
        );
        let counts = self.line_counts.lock().map_or_else(
            |_| "poisoned".to_string(),
            |counts| sorted_debug(counts.iter()),
        );
        line("line_counts", counts);
        line("node_ids", self.book.node_ids.to_string());
        line("active_part", format!("{:?}", self.book.active_part));
        line("sent", self.sent.state_text());
        line(
            "early",
            format!("{:?}", self.early.as_ref().map(|log| log.timed(ms))),
        );
        line("session", format!("{:?}", self.book.session));
        line("provider", format!("{:?}", self.book.provider));
        line(
            "window_runs",
            sorted(
                self.book.window_runs.iter().map(|(id, (name, label, at))| {
                    format!("{id}: {name} {label:?} at {}", ms(*at))
                }),
            ),
        );
        line(
            "window_marked",
            sorted_debug(self.book.window_marked.iter()),
        );
        line("restored", sorted_debug(self.restored.iter()));
        text
    }
}

/// `entries` sorted: a map's or a set's in the same order on every run.
fn sorted(entries: impl Iterator<Item = String>) -> String {
    let mut entries: Vec<String> = entries.collect();
    entries.sort();
    format!("[{}]", entries.join(", "))
}

/// Each of `entries` as its `Debug` text, sorted ([`sorted`]).
fn sorted_debug<T: Debug>(entries: impl Iterator<Item = T>) -> String {
    sorted(entries.map(|entry| format!("{entry:?}")))
}
