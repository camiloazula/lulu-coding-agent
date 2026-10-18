//! What the list shows, row by row (`app.md` §9.4): a done turn that is not
//! the last folds to one row, an open turn is its message, its steps and its
//! answer, each a row of its own, so that a session of two thousand steps is
//! two thousand cheap rows and the list draws the few in view.
//!
//! Nothing here draws. A [`Row`] names a place in the [`Frame`] and carries
//! a stamp of what it shows, so the list can tell which rows to measure
//! again after an event, and the spacing that goes above it.

use std::collections::HashSet;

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
    /// Edits whose diff is shown, by turn and call id.
    pub diffs: HashSet<(usize, String)>,
    /// Diffs shown past their fold, by turn and call id.
    pub whole_diffs: HashSet<(usize, String)>,
    /// Thoughts read in full, as `(turn, block)`.
    pub thoughts: HashSet<(usize, usize)>,
}

/// A row's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// One of the start's notices, above the conversation.
    Notice(usize),
    /// A finished turn folded to one row.
    Folded(usize),
    /// A block of an open turn: `(turn, block)`.
    Block(usize, usize),
    /// A step inside an unfolded run of reads: `(turn, block, step)`.
    Member(usize, usize, usize),
    /// The question that waits on you.
    Waiting,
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
pub(super) fn plan(frame: &Frame, notices: usize, waiting: bool, opened: &Opened) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut push = |place: Place, stamp: u64, class: Class, prev: &mut Option<Class>| {
        let gap = prev.map_or(0., |prev| gap_between(prev, class));
        rows.push(Row { place, stamp, gap });
        *prev = Some(class);
    };
    let mut prev = None;
    for at in 0..notices {
        push(Place::Notice(at), at as u64, Class::Notice, &mut prev);
    }
    for (at, turn) in frame.turns.iter().enumerate() {
        if folded(frame, at, opened) {
            push(Place::Folded(at), 0, Class::Turn, &mut prev);
            continue;
        }
        for (index, entry) in turn.blocks.iter().enumerate() {
            let block = &*entry.block;
            if hidden(block) {
                continue;
            }
            let class = class_of(index, block);
            let stamp = entry.stamp ^ openness(at, index, block, opened);
            push(Place::Block(at, index), stamp, class, &mut prev);
            if let Block::Steps { steps } = block {
                if opened.folds.contains(&(at, index)) {
                    for (member, step) in steps.iter().enumerate() {
                        let stamp = super::frame::stamp(step) ^ openness(at, index, step, opened);
                        push(
                            Place::Member(at, index, member),
                            stamp,
                            Class::Step,
                            &mut prev,
                        );
                    }
                }
            }
        }
    }
    if waiting {
        push(Place::Waiting, 0, Class::Other, &mut prev);
    }
    rows
}

/// What the list does not draw: an answer with nothing in it.
fn hidden(block: &Block) -> bool {
    matches!(block, Block::Text { text } if text.trim().is_empty())
        || matches!(block, Block::Thinking { text, elapsed_ms: Some(_) } if text.trim().is_empty())
}

/// What the person has opened in a row, folded into its stamp.
fn openness(turn: usize, block: usize, shown: &Block, opened: &Opened) -> u64 {
    let mut bits = 0u64;
    if opened.turns.contains(&turn) {
        bits |= 1;
    }
    if opened.folds.contains(&(turn, block)) {
        bits |= 2;
    }
    if opened.thoughts.contains(&(turn, block)) {
        bits |= 4;
    }
    if let Some(id) = shown.call_id() {
        let key = (turn, id.to_string());
        if opened.diffs.contains(&key) {
            bits |= 8;
        }
        if opened.whole_diffs.contains(&key) {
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

/// The least that turns `old` into `new`: rows alike at both ends stay, a
/// middle of the same length is measured again where it differs, any other
/// middle is replaced.
pub(super) fn change(old: &[Row], new: &[Row]) -> Change {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_mid = prefix..old.len() - suffix;
    let new_mid = prefix..new.len() - suffix;
    if old_mid.is_empty() && new_mid.is_empty() {
        return Change {
            splice: None,
            remeasure: Vec::new(),
        };
    }
    if old_mid.len() == new_mid.len()
        && old[old_mid.clone()]
            .iter()
            .zip(&new[new_mid.clone()])
            .all(|(a, b)| a.place == b.place)
    {
        let remeasure = old_mid.filter(|at| old[*at] != new[*at]).collect();
        return Change {
            splice: None,
            remeasure,
        };
    }
    Change {
        splice: Some((old_mid, new_mid.len())),
        remeasure: Vec::new(),
    }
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
        let rows = plan(&frame, 0, false, &Opened::default());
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
        let rows = plan(&frame, 0, false, &opened);
        assert_eq!(rows[0].place, Place::Block(0, 0));
        assert_eq!(rows[1].place, Place::Block(0, 1));
        assert!(
            rows.iter().any(|row| row.place == Place::Folded(1)),
            "the other stays folded"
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
        let rows = plan(&frame, 0, false, &Opened::default());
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
        let shut = plan(&frame, 0, false, &Opened::default());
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
        let open = plan(&frame, 0, false, &opened);
        assert_eq!(open.len(), 7);
        assert_eq!(open[2].place, Place::Member(0, 1, 0));
        assert_ne!(open[1].stamp, shut[1].stamp, "the fold row changed");
    }

    #[test]
    fn rows_are_spaced_by_what_they_are() {
        let frame = three_turns();
        let rows = plan(&frame, 1, true, &Opened::default());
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
        assert_eq!(rows.last().unwrap().place, Place::Waiting);
    }

    #[test]
    fn an_event_changes_only_the_rows_it_touched() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&call("a", "Read", "a.rs"));
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        let before = plan(&frame, 0, false, &Opened::default());
        conversation.apply(&end("a"));
        frame.sync(&conversation.turns());
        let settled = plan(&frame, 0, false, &Opened::default());
        let c = change(&before, &settled);
        assert_eq!(c.splice, None);
        assert_eq!(c.remeasure, [1], "the step settled");
        conversation.apply(&text("Done."));
        frame.sync(&conversation.turns());
        let answered = plan(&frame, 0, false, &Opened::default());
        let c = change(&settled, &answered);
        assert_eq!(c.splice, Some((2..2, 1)), "one row appended");
        assert!(c.remeasure.is_empty());
        assert_eq!(change(&answered, &answered).splice, None);
    }
}
