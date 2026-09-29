//! Folding reads and searches (design spec §9.6): three or more in a row are
//! one row, `✓ Read    3 files  ▸`.
//!
//! Scrollback cannot be redrawn, so a settled read is not printed at once:
//! it waits in `held_steps`, drawn in the live area, while the run may still
//! add to it (the turn is running and nothing else has started, or the step
//! running now has the same verb). Anything else releases the run: three or
//! more as one [`TurnBlock::Steps`], fewer one row each.

use crate::app::App;
use crate::turn::step::{self, Verb, FOLD_AT};
use crate::turn::{ToolStatus, TurnBlock};

/// The blocks to print now, in order: `blocks` with each settled read or
/// search moved into the held run, and the run itself once it has ended.
pub(crate) fn settle(app: &mut App, blocks: Vec<TurnBlock>) -> Vec<TurnBlock> {
    let mut out = Vec::new();
    for block in blocks {
        match step::fold_verb(&block) {
            Some(verb) if held_verb(app).is_none_or(|held| held == verb) => {
                app.conversation.held_steps.push(block);
            }
            Some(_) => {
                release(app, &mut out);
                app.conversation.held_steps.push(block);
            }
            None => {
                release(app, &mut out);
                out.push(block);
            }
        }
    }
    if !may_grow(app) {
        release(app, &mut out);
    }
    out
}

/// The held run as the live area draws it: folded once it is long enough.
pub(crate) fn held(app: &App) -> Vec<TurnBlock> {
    let steps = &app.conversation.held_steps;
    if steps.len() >= FOLD_AT {
        vec![TurnBlock::Steps {
            steps: steps.clone(),
        }]
    } else {
        steps.clone()
    }
}

fn held_verb(app: &App) -> Option<Verb> {
    app.conversation
        .held_steps
        .first()
        .and_then(step::fold_verb)
}

/// Whether the next thing the run does can still join the held run.
fn may_grow(app: &App) -> bool {
    let Some(verb) = held_verb(app) else {
        return false;
    };
    app.turn.is_streaming
        && match &app.conversation.active_block {
            None => true,
            Some(TurnBlock::ToolCall {
                name,
                status: ToolStatus::Running,
                ..
            }) => Verb::of(name) == Some(verb),
            Some(_) => false,
        }
}

fn release(app: &mut App, out: &mut Vec<TurnBlock>) {
    let steps = std::mem::take(&mut app.conversation.held_steps);
    if steps.len() >= FOLD_AT {
        out.push(TurnBlock::Steps { steps });
    } else {
        out.extend(steps);
    }
}

#[cfg(test)]
mod tests;
