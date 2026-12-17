//! What a turn that did not finish did before it stopped, read back from the
//! journal: one line per tool call that finished, so that the next message
//! (and the saved conversation) can say what ran, where the aborted run left
//! no messages of its own.

use super::render::render_event;
use super::{HistoryEvent, HistoryKind};

/// The most call lines a digest lists: the newest ones.
pub const DIGEST_LINES: usize = 12;

/// The most characters one line keeps.
pub const DIGEST_LINE_CHARS: usize = 200;

/// The status a `TurnCancelled` event carries when the stop ended the run's
/// background job ([`HistoryEvent::command`] is then the job's command).
pub const JOB_STOPPED: &str = "job_stopped";

/// What the digest says of a background job the stop killed, in place of the
/// `running` its starting call was journaled with.
const STOPPED_WITH_TURN: &str = "stopped with the turn";

/// What some runs did, as the journal recorded it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunDigest {
    /// Whether the journal holds any event of the runs. When it does not (a
    /// session with no journal, a journal that did not read), `calls == 0`
    /// says nothing of what ran.
    pub recorded: bool,
    /// How many calls finished in the runs.
    pub calls: usize,
    /// The newest [`DIGEST_LINES`] of them, oldest first, one line each, cut
    /// to [`DIGEST_LINE_CHARS`].
    pub lines: Vec<String>,
    /// How many earlier calls are not listed.
    pub omitted: usize,
}

impl RunDigest {
    /// The listed calls as a bulleted list, one per line, with a last line
    /// counting those left out. Any marker tag a line quotes is made inert
    /// ([`crate::defang`]). Empty when no line is listed.
    #[must_use]
    pub fn list(&self) -> String {
        let mut text = self
            .lines
            .iter()
            .map(|line| format!("- {}", crate::defang(line)))
            .collect::<Vec<_>>()
            .join("\n");
        if self.omitted > 0 && !text.is_empty() {
            let calls = if self.omitted == 1 { "call" } else { "calls" };
            text = format!("({} earlier {calls} not listed)\n{text}", self.omitted);
        }
        text
    }
}

/// What the calls that finished in `runs` did: the lines
/// [`HistoryKind::ToolCompleted`] events render to, the newest
/// [`DIGEST_LINES`] of them in the order they ran.
#[must_use]
pub fn run_digest(events: &[HistoryEvent], runs: &[String]) -> RunDigest {
    let of_runs = |event: &&HistoryEvent| runs.contains(&event.run_id);
    let recorded = events.iter().any(|event| runs.contains(&event.run_id));
    // The call that started a job a stop killed was journaled `running`; the
    // digest says what became of it. Each stop names its job's command, and
    // the call is the newest of that command before the stop: a later call of
    // the same command started another job, which the stop did not touch.
    let mut killed: Vec<usize> = Vec::new();
    for (at, stop) in events.iter().enumerate() {
        let Some(command) = Some(stop)
            .filter(|stop| stop.kind == HistoryKind::TurnCancelled && of_runs(stop))
            .filter(|stop| stop.status.as_deref() == Some(JOB_STOPPED))
            .and_then(|stop| stop.command.as_deref())
        else {
            continue;
        };
        let started = events[..at].iter().enumerate().rev().find(|(i, event)| {
            of_runs(event)
                && event.kind == HistoryKind::ToolCompleted
                && event.status.as_deref() == Some(super::RUNNING_STATUS)
                && event.command.as_deref() == Some(command)
                && !killed.contains(i)
        });
        killed.extend(started.map(|(i, _)| i));
    }
    let lines: Vec<String> = events
        .iter()
        .enumerate()
        .filter(|(_, event)| of_runs(event))
        .filter(|(_, event)| event.kind == HistoryKind::ToolCompleted)
        .filter_map(|(at, event)| {
            if killed.contains(&at) {
                let mut ended = event.clone();
                ended.status = Some(STOPPED_WITH_TURN.to_string());
                ended.summary = None;
                render_event(&ended)
            } else {
                render_event(event)
            }
        })
        .map(|line| one_line(&line))
        .collect();
    let calls = lines.len();
    let omitted = calls.saturating_sub(DIGEST_LINES);
    RunDigest {
        recorded,
        calls,
        lines: lines.into_iter().skip(omitted).collect(),
        omitted,
    }
}

/// The command of the background job a stop ended in one of `runs`, when the
/// journal's `TurnCancelled` line names one.
#[must_use]
pub fn stopped_job<'a>(events: &'a [HistoryEvent], runs: &[String]) -> Option<&'a str> {
    events
        .iter()
        .rev()
        .filter(|event| event.kind == HistoryKind::TurnCancelled)
        .filter(|event| runs.contains(&event.run_id))
        .filter(|event| event.status.as_deref() == Some(JOB_STOPPED))
        .find_map(|event| event.command.as_deref())
}

/// `line` on one line, cut to [`DIGEST_LINE_CHARS`] characters.
fn one_line(line: &str) -> String {
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= DIGEST_LINE_CHARS {
        return collapsed;
    }
    let mut cut: String = collapsed.chars().take(DIGEST_LINE_CHARS - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_collapsed_and_cut_to_its_bound() {
        assert_eq!(one_line("a  b\n\tc"), "a b c");
        let long = "é".repeat(DIGEST_LINE_CHARS + 50);
        let cut = one_line(&long);
        assert_eq!(cut.chars().count(), DIGEST_LINE_CHARS);
        assert!(cut.ends_with('…'));
        let exact = "x".repeat(DIGEST_LINE_CHARS);
        assert_eq!(one_line(&exact), exact);
    }
}
