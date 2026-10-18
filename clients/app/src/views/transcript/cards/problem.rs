//! The buttons after a problem (`app.md` §9.10): the ways forward the TUI
//! offers as `enter` and as commands (`agent::present::Problem::ways`), the
//! first one primary. They are on the last problem of the conversation while
//! nothing runs; an older one has been answered by what came after it.

use agent::present::{Problem, Way};
use agent::turn::{Block, Failure};
use gpui_kit::component::h_flex;
use gpui_kit::{px, AnyElement, IntoElement as _, ParentElement as _, Styled as _};

use super::super::frame::Frame;
use super::super::Paint;
use super::button::pill;

/// The problem a block is, if it is one a turn ends in.
pub(in crate::views) fn problem_of(block: &Block) -> Option<Problem> {
    match block {
        Block::Incomplete { ending } => Some(Problem::incomplete(ending)),
        Block::Failed { failure, .. } => Some(match failure {
            Failure::Run => Problem::Failed,
            Failure::OutOfMemory => Problem::OutOfMemory,
            Failure::Session => Problem::NotRun,
        }),
        Block::AgentGone => Some(Problem::AgentGone),
        _ => None,
    }
}

/// The turn and block of the last problem of the conversation: the one whose
/// buttons are drawn. A problem ends its turn (what follows in the turn is
/// its footer, a notice, a `!cmd` run), and a turn that begins after it, to
/// resume or retry, answers it.
pub(in crate::views) fn latest(frame: &Frame) -> Option<(usize, usize)> {
    let turn = frame.turns.len().checked_sub(1)?;
    let at = frame.turns[turn]
        .blocks
        .iter()
        .rposition(|entry| problem_of(&entry.block).is_some())?;
    Some((turn, at))
}

/// The row of buttons for `ways`, the first primary, under the problem it
/// answers; indented to sit under its cause.
pub(in crate::views) fn bar(p: &Paint, ix: usize, ways: &'static [Way]) -> AnyElement {
    let t = p.t;
    let view = p.view.clone();
    h_flex()
        .pl(px(22.))
        .gap(px(8.))
        .children(ways.iter().enumerate().map(|(at, way)| {
            let way = *way;
            let view = view.clone();
            pill(
                ("way", ix * 8 + at),
                way.label(),
                at == 0,
                &t,
                move |_, window, cx| {
                    let _ = view.update(cx, |ws, cx| ws.take_way(way, window, cx));
                },
            )
        }))
        .into_any_element()
}
