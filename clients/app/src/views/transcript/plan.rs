//! What the list shows, row by row (`app.md` §9.4): a done turn that is not
//! the last folds to one row, an open turn is its message, its steps and its
//! answer, each a row of its own, so that a session of two thousand steps is
//! two thousand cheap rows and the list draws the few in view.
//!
//! Nothing here draws. A [`Row`] names a place in the [`Frame`] and carries
//! a stamp of what it shows, so the list can tell which rows to measure
//! again after an event, and the spacing that goes above it.

use std::collections::HashSet;

use agent::turn::trace::CallRef;
use agent::turn::Block;

use super::frame::{Frame, FrameTurn};

/// What the person has opened, against the default of a transcript that
/// shows the least that is still honest.
#[derive(Debug, Default, Clone)]
pub(super) struct Opened {
    /// Finished turns that are not the last, unfolded by a click.
    pub turns: HashSet<usize>,
    /// Folds of three or more reads, as `(turn, block)`.
    pub folds: HashSet<(usize, usize)>,
    /// Edits whose diff is shown, by their call.
    pub diffs: HashSet<CallRef>,
    /// Diffs shown past their fold, by their call.
    pub whole_diffs: HashSet<CallRef>,
}

/// A row's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// One of the start's notices, above the conversation.
    Notice(usize),
    /// What a saved session keeps, said once above its first replayed turn.
    Saved,
    /// A finished turn folded to one row.
    Folded(usize),
    /// A block of an open turn: `(turn, block)`.
    Block(usize, usize),
    /// A step inside an unfolded run of reads: `(turn, block, step)`.
    Member(usize, usize, usize),
}

/// One row of the list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Row {
    pub place: Place,
    /// Of what it shows (the block's stamp, with what is open in it): the
    /// row is the same only if the stamp is.
    pub stamp: u64,
    /// The space above it, in pixels.
    pub gap: f32,
    /// Where it sits in the band of an earlier turn that was unfolded, if it
    /// is in one.
    pub band: Option<Band>,
}

/// A row's part of the band an unfolded earlier turn is drawn in (§15): the
/// band starts with the turn's first row and ends with its last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Band {
    /// The turn's first row: the band's top.
    First,
    Middle,
    /// The turn's last row: the band's foot.
    Last,
    /// The turn's one row: the whole band.
    Only,
}

/// The space between two turns, and above a turn's first row.
const BETWEEN_TURNS: f32 = 18.;
/// Between one step and the next.
const BETWEEN_STEPS: f32 = 6.;
/// Between anything else in a turn.
const BETWEEN: f32 = 12.;

/// A finished turn that is not the last and ended well folds by default.
pub(super) fn foldable(frame: &Frame, at: usize) -> bool {
    frame
        .turns
        .get(at)
        .is_some_and(|turn| turn.done && at + 1 < frame.turns.len() && !turn.problem)
}

/// Whether turn `at` is drawn as one row.
pub(super) fn folded(frame: &Frame, at: usize, opened: &Opened) -> bool {
    foldable(frame, at) && !opened.turns.contains(&at)
}

/// The rows of the list, top to bottom.
pub(super) fn plan(frame: &Frame, notices: usize, opened: &Opened) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let push =
        |rows: &mut Vec<Row>, place: Place, stamp: u64, class: Class, prev: &mut Option<Class>| {
            let gap = prev.map_or(0., |prev| gap_between(prev, class));
            rows.push(Row {
                place,
                stamp,
                gap,
                band: None,
            });
            *prev = Some(class);
        };
    let mut prev = None;
    for at in 0..notices {
        push(
            &mut rows,
            Place::Notice(at),
            at as u64,
            Class::Notice,
            &mut prev,
        );
    }
    for (at, turn) in frame.turns.iter().enumerate() {
        // Over each run of saved turns with no record of their steps.
        if turn.saved && (at == 0 || !frame.turns[at - 1].saved) {
            push(&mut rows, Place::Saved, 0, Class::Notice, &mut prev);
        }
        if folded(frame, at, opened) {
            push(&mut rows, Place::Folded(at), 0, Class::Turn, &mut prev);
            continue;
        }
        let start = rows.len();
        for (index, entry) in turn.blocks.iter().enumerate() {
            let block = &*entry.block;
            if hidden(block) {
                continue;
            }
            let class = class_of(index, block);
            let stamp = entry.stamp ^ openness(at, index, entry.calls.first(), opened);
            push(&mut rows, Place::Block(at, index), stamp, class, &mut prev);
            if let Block::Steps { steps } = block {
                if opened.folds.contains(&(at, index)) {
                    for (member, step) in steps.iter().enumerate() {
                        let stamp = super::frame::stamp(step)
                            ^ openness(at, index, entry.calls.get(member), opened);
                        push(
                            &mut rows,
                            Place::Member(at, index, member),
                            stamp,
                            Class::Step,
                            &mut prev,
                        );
                    }
                }
            }
        }
        // An earlier turn that was unfolded is drawn in a band, so that it
        // reads apart from the last one, which is always open.
        if foldable(frame, at) {
            band(&mut rows[start..]);
        }
    }
    rows
}

/// Mark `rows`, one turn's, as its band: top, middle and foot.
fn band(rows: &mut [Row]) {
    let last = rows.len().saturating_sub(1);
    for (at, row) in rows.iter_mut().enumerate() {
        row.band = Some(match (at == 0, at == last) {
            (true, true) => Band::Only,
            (true, false) => Band::First,
            (false, true) => Band::Last,
            (false, false) => Band::Middle,
        });
    }
}

/// What the list does not draw: an answer with nothing in it.
fn hidden(block: &Block) -> bool {
    matches!(block, Block::Text { text } if text.trim().is_empty())
        || matches!(block, Block::Thinking { text, elapsed_ms: Some(_) } if text.trim().is_empty())
}

/// What the person has opened in a row, folded into its stamp.
fn openness(turn: usize, block: usize, call: Option<&CallRef>, opened: &Opened) -> u64 {
    let mut bits = 0u64;
    if opened.turns.contains(&turn) {
        bits |= 1;
    }
    if opened.folds.contains(&(turn, block)) {
        bits |= 2;
    }
    if let Some(call) = call {
        if opened.diffs.contains(call) {
            bits |= 8;
        }
        if opened.whole_diffs.contains(call) {
            bits |= 16;
        }
    }
    bits.wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Notice,
    /// A folded turn, or the person's message that opens one.
    Turn,
    Step,
    Other,
}

fn class_of(index: usize, block: &Block) -> Class {
    match block {
        Block::UserBar { .. } if index == 0 => Class::Turn,
        Block::ToolCall { .. } | Block::Steps { .. } | Block::Thinking { .. } => Class::Step,
        Block::System { .. } | Block::RejectedDraft { .. } => Class::Notice,
        _ => Class::Other,
    }
}

fn gap_between(above: Class, row: Class) -> f32 {
    match (above, row) {
        (_, Class::Turn) => BETWEEN_TURNS,
        (Class::Step, Class::Step) | (Class::Notice, Class::Notice) => BETWEEN_STEPS,
        (Class::Turn, _) => BETWEEN,
        _ => BETWEEN,
    }
}

/// How the rows of a list that held `old` become `new`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Change {
    /// Rows of the old list taken out, and how many replace them.
    pub splice: Option<(std::ops::Range<usize>, usize)>,
    /// Rows that stay but show something else now: measure them again.
    pub remeasure: Vec<usize>,
}

/// The least that turns `old` into `new`: rows alike at both ends stay, the
/// rows that open the middle in the same places are measured again where
/// they differ (a fold's row whose chevron turned), and the rest of the
/// middle is replaced. A row measured again keeps the reader's place in it;
/// a row replaced does not.
pub(super) fn change(old: &[Row], new: &[Row]) -> Change {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    let kept = old[prefix..old_end]
        .iter()
        .zip(&new[prefix..new_end])
        .take_while(|(a, b)| a.place == b.place)
        .count();
    let remeasure = (prefix..prefix + kept)
        .filter(|at| old[*at] != new[*at])
        .collect();
    let start = prefix + kept;
    let splice = (start < old_end || start < new_end).then(|| (start..old_end, new_end - start));
    Change { splice, remeasure }
}

/// A turn's message, cut to what a folded row has room for.
pub(super) fn message_words(turn: &FrameTurn) -> &str {
    turn.message.as_deref().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use agent::AgentEvent;

    use super::*;
    use crate::conversation::Conversation;

    fn text(data: &str) -> AgentEvent {
        AgentEvent::TextDelta {
            data: data.to_string(),
        }
    }

    fn call(id: &str, verb: &str, path: &str) -> AgentEvent {
        AgentEvent::ToolStart {
            name: "read".to_string(),
            label: agent::ToolLabel {
                verb: verb.to_string(),
                target: agent::model::LabelTarget::Path(path.to_string()),
            },
            args: serde_json::json!({}),
            call_id: id.to_string(),
        }
    }

    fn end(id: &str) -> AgentEvent {
        AgentEvent::ToolEnd {
            call_id: id.to_string(),
            result: "{\"code\":\"ok\",\"data\":{\"lines\":3}}".to_string(),
            held: None,
        }
    }

    fn finish(conversation: &mut Conversation) {
        conversation.apply(&AgentEvent::Done {
            input_tokens: 10,
            output_tokens: 5,
        });
        conversation.apply(&AgentEvent::TurnIdle);
    }

    /// Two finished turns and a third running, as a frame.
    fn three_turns() -> Frame {
        let mut conversation = Conversation::default();
        for question in ["first", "second"] {
            conversation.begin(question.to_string());
            conversation.apply(&text("Answered."));
            finish(&mut conversation);
        }
        conversation.begin("third".to_string());
        conversation.apply(&call("a", "Read", "a.rs"));
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        frame
    }

    #[test]
    fn a_finished_turn_that_is_not_the_last_folds_and_the_last_stays_open() {
        let frame = three_turns();
        let rows = plan(&frame, 0, &Opened::default());
        assert_eq!(rows[0].place, Place::Folded(0));
        assert_eq!(rows[1].place, Place::Folded(1));
        assert_eq!(rows[2].place, Place::Block(2, 0), "the message");
        assert_eq!(rows[3].place, Place::Block(2, 1), "the step");
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn a_click_unfolds_a_turn_into_its_blocks() {
        let frame = three_turns();
        let mut opened = Opened::default();
        opened.turns.insert(0);
        let rows = plan(&frame, 0, &opened);
        assert_eq!(rows[0].place, Place::Block(0, 0));
        assert_eq!(rows[1].place, Place::Block(0, 1));
        assert!(
            rows.iter().any(|row| row.place == Place::Folded(1)),
            "the other stays folded"
        );
    }

    #[test]
    fn an_unfolded_earlier_turn_is_one_band_and_the_last_turn_is_in_none() {
        let frame = three_turns();
        let mut opened = Opened::default();
        opened.turns.insert(0);
        let rows = plan(&frame, 0, &opened);
        let first: Vec<Option<Band>> = rows
            .iter()
            .filter(|row| matches!(row.place, Place::Block(0, _)))
            .map(|row| row.band)
            .collect();
        assert!(first.len() >= 2, "the message and its answer: {first:?}");
        assert_eq!(first[0], Some(Band::First));
        assert_eq!(first[first.len() - 1], Some(Band::Last));
        assert!(first[1..first.len() - 1]
            .iter()
            .all(|band| *band == Some(Band::Middle)));
        assert!(
            rows.iter()
                .filter(|row| !matches!(row.place, Place::Block(0, _)))
                .all(|row| row.band.is_none()),
            "a folded turn and the last turn have no band"
        );
        let shut = plan(&frame, 0, &Opened::default());
        assert!(shut.iter().all(|row| row.band.is_none()));
    }

    #[test]
    fn a_saved_session_says_what_it_keeps_once_above_its_turns() {
        let mut conversation = Conversation::default();
        conversation.replay(
            crate::conversation::saved_turns(&[
                agent::model::Message::user("first"),
                agent::model::Message::assistant_text("One."),
                agent::model::Message::user("second"),
                agent::model::Message::assistant_text("Two."),
            ]),
            &agent::turn::trace::Recorded::default(),
        );
        conversation.begin("now".to_string());
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        let rows = plan(&frame, 1, &Opened::default());
        let places: Vec<Place> = rows.iter().map(|row| row.place).collect();
        assert_eq!(
            places[..4],
            [
                Place::Notice(0),
                Place::Saved,
                Place::Folded(0),
                Place::Folded(1)
            ]
        );
        assert_eq!(
            places
                .iter()
                .filter(|place| **place == Place::Saved)
                .count(),
            1
        );
    }

    #[test]
    fn a_turn_with_a_problem_stays_open() {
        let mut conversation = Conversation::default();
        conversation.begin("first".to_string());
        conversation.apply(&AgentEvent::Error {
            message: "connection refused".to_string(),
            source: agent::AgentErrorSource::Run,
        });
        conversation.apply(&AgentEvent::TurnIdle);
        conversation.begin("second".to_string());
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        assert!(frame.turns[0].done && frame.turns[0].problem);
        assert!(!foldable(&frame, 0));
        let rows = plan(&frame, 0, &Opened::default());
        assert_eq!(rows[0].place, Place::Block(0, 0));
    }

    #[test]
    fn three_reads_are_one_row_and_unfold_into_three() {
        let mut conversation = Conversation::default();
        conversation.begin("read them".to_string());
        for (id, path) in [("a", "a.rs"), ("b", "b.rs"), ("c", "c.rs")] {
            conversation.apply(&call(id, "Read", path));
            conversation.apply(&end(id));
        }
        conversation.apply(&text("Read."));
        finish(&mut conversation);
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        let shut = plan(&frame, 0, &Opened::default());
        let places: Vec<Place> = shut.iter().map(|row| row.place).collect();
        assert_eq!(
            places,
            [
                Place::Block(0, 0),
                Place::Block(0, 1),
                Place::Block(0, 2),
                Place::Block(0, 3)
            ]
        );
        let mut opened = Opened::default();
        opened.folds.insert((0, 1));
        let open = plan(&frame, 0, &opened);
        assert_eq!(open.len(), 7);
        assert_eq!(open[2].place, Place::Member(0, 1, 0));
        assert_ne!(open[1].stamp, shut[1].stamp, "the fold row changed");
        // The fold's row stays a row, measured again, so a reader whose view
        // starts inside it keeps their place; its reads come in below it.
        let opening = change(&shut, &open);
        assert_eq!(opening.remeasure, [1]);
        assert_eq!(opening.splice, Some((2..2, 3)));
        let closing = change(&open, &shut);
        assert_eq!(closing.remeasure, [1]);
        assert_eq!(closing.splice, Some((2..5, 0)));
    }

    #[test]
    fn rows_are_spaced_by_what_they_are() {
        let frame = three_turns();
        let rows = plan(&frame, 1, &Opened::default());
        assert_eq!(
            rows[0].gap.to_bits(),
            0f32.to_bits(),
            "the first row has nothing above it"
        );
        assert_eq!(
            rows[1].gap.to_bits(),
            BETWEEN_TURNS.to_bits(),
            "a turn after a notice"
        );
        assert_eq!(rows[2].gap.to_bits(), BETWEEN_TURNS.to_bits());
        assert_eq!(
            rows[4].gap.to_bits(),
            BETWEEN.to_bits(),
            "the first step under the message"
        );
    }

    #[test]
    fn an_event_changes_only_the_rows_it_touched() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&call("a", "Read", "a.rs"));
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        let before = plan(&frame, 0, &Opened::default());
        conversation.apply(&end("a"));
        frame.sync(&conversation.turns());
        let settled = plan(&frame, 0, &Opened::default());
        let c = change(&before, &settled);
        assert_eq!(c.splice, None);
        assert_eq!(c.remeasure, [1], "the step settled");
        conversation.apply(&text("Done."));
        frame.sync(&conversation.turns());
        let answered = plan(&frame, 0, &Opened::default());
        let c = change(&settled, &answered);
        assert_eq!(c.splice, Some((2..2, 1)), "one row appended");
        assert!(c.remeasure.is_empty());
        assert_eq!(change(&answered, &answered).splice, None);
    }
}
