use std::io::{self, Write};

use ratatui::{
    backend::{Backend, CrosstermBackend},
    layout::Rect,
};

use crate::app::App;
use crate::runtime::terminal::InlineTerminal;
use crate::tui;

/// Sample the terminal's current size, record it on the reflow
/// scheduler, and arm a pending rebuild when the width changed (or the
/// height grew enough to expose rows the previous wrapping never
/// covered). Called on every resize event so a continuous drag coalesces
/// into a single rebuild at the final size — `ReflowState::schedule`
/// always pushes the deadline forward to "now + debounce".
pub(super) fn schedule_reflow_if_needed(
    terminal: &mut InlineTerminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    let size = terminal.size()?;
    let observation = app.conversation.reflow.note_width(size.width);
    if observation.initialized {
        // First-ever sample. There's nothing emitted at a different
        // width to rebuild, and the scheduler has already pinned
        // `last_reflow_width` to this value.
        return Ok(());
    }
    if !observation.changed && !app.conversation.reflow.reflow_needed_for_width(size.width) {
        return Ok(());
    }
    if app.turn.is_streaming {
        // A reflow that races a streaming turn could push the partial
        // markdown into scrollback at the wrong width. Mark stream-time
        // so the stream-end path forces one final pass once the
        // finalized blocks have landed in `transcript_cells`.
        app.conversation.reflow.mark_stream_time();
    }
    app.conversation.reflow.schedule(Some(size.width));
    Ok(())
}

/// Compute the desired inline-viewport height for this frame and pick a y.
///
/// Anchor rule: **keep the current top** whenever the chrome still fits
/// in the new screen. The chrome floats right below the conversation
/// because `insert_before` advances `viewport.y` by exactly the number
/// of rows it pushes above the viewport — so the input sits where the
/// last emitted history line left it, not pinned to the screen edge.
///
/// Only when the top would push the chrome off-screen do we anchor to
/// the bottom (shrink case). Growing the screen leaves the chrome at
/// its current `y` even if that's now mid-screen; the user can see the
/// blank rows below if they want a roomier prompt, and any subsequent
/// `insert_before` will fill that space naturally.
///
/// Terminal-screen resizes route through `reanchor_for_resize`, which
/// wipes everything from the higher of the two viewport tops down to
/// the fresh screen bottom and forces a full repaint. Stable-screen
/// viewport changes go through `set_viewport_area`, which invalidates
/// the previous buffer on every actual rect change so leftover chrome
/// rules from a prior position can't survive as ghosts.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn resize_viewport<B>(terminal: &mut InlineTerminal<B>, app: &mut App) -> io::Result<()>
where
    B: Backend<Error = io::Error> + Write,
{
    let prev_screen = terminal.last_known_screen_size();
    let screen = terminal.size()?;
    let screen_changed = screen != prev_screen;
    let h = viewport_height(app, screen);
    let current = terminal.viewport_area();
    let top = current.y;
    let y = if top.saturating_add(h) <= screen.height {
        top
    } else {
        screen.height.saturating_sub(h)
    };
    let area = Rect::new(0, y, screen.width, h);
    if screen_changed {
        terminal.reanchor_for_resize(area)?;
    } else {
        terminal.set_viewport_area(area);
    }
    Ok(())
}

/// Rows kept above the live area while it draws streaming assistant text,
/// which can grow past the screen (§9.8). Printing a closed block
/// (`insert_before`) scrolls the rows above the viewport, and a terminal's
/// scroll region needs at least two; the live area shows the text's last
/// rows meanwhile.
const ROOM_ABOVE_LIVE_TEXT: u16 = 2;

/// The inline viewport's height on `screen`: what the chrome wants, at most
/// the screen, and while assistant text streams, short of the screen by
/// [`ROOM_ABOVE_LIVE_TEXT`]. The screen's rows are kept on the app first:
/// an open sheet takes its share of them (§9.12), here and when drawn.
pub(crate) fn viewport_height(app: &mut App, screen: ratatui::layout::Size) -> u16 {
    app.screen_rows = Some(screen.height);
    let wanted = desired_chrome_height(app, screen.width);
    let room = if matches!(
        app.conversation.transcript.active_block,
        Some(crate::turn::TurnBlock::Text { .. })
    ) {
        ROOM_ABOVE_LIVE_TEXT
    } else {
        0
    };
    wanted.min(screen.height.saturating_sub(room)).max(1)
}

/// The rows the chrome wants at `width`. An open sheet reads its rows again
/// first (see `SheetOwner::refresh`), so a model list that came in since the
/// last frame makes the viewport taller in this one.
pub(crate) fn desired_chrome_height(app: &mut App, width: u16) -> u16 {
    app.refresh_panel();
    // Single source of truth for chrome math — `tui::render` reads the
    // same struct to lay out chunks inside the viewport we size here. The
    // composer's height depends on how many visual rows it soft-wraps to at
    // this width, so the viewport grows/shrinks in lock-step with the input.
    let active_rows = u16::try_from(tui::active_rows::active_lines(app, width as usize).len())
        .unwrap_or(u16::MAX);
    tui::compute_chrome(
        app,
        tui::input_box::visual_row_count(app, width),
        active_rows,
        tui::aside_card::height(app, width as usize),
    )
    .total
}

#[cfg(test)]
mod tests;
