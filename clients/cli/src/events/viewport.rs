use std::io::{self, Write};

use ratatui::{
    backend::{Backend, CrosstermBackend},
    layout::Rect,
};

use crate::app::App;
use crate::runtime::terminal::Terminal;
use crate::tui;

/// Sample the terminal's current size, record it on the reflow
/// scheduler, and arm a pending rebuild when the width changed (or the
/// height grew enough to expose rows the previous wrapping never
/// covered). Called on every resize event so a continuous drag coalesces
/// into a single rebuild at the final size — `ReflowState::schedule`
/// always pushes the deadline forward to "now + debounce".
pub(super) fn schedule_reflow_if_needed(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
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
pub(super) fn resize_viewport<B>(terminal: &mut Terminal<B>, app: &mut App) -> io::Result<()>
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
    let active_rows =
        u16::try_from(tui::active::active_lines(app, width as usize).len()).unwrap_or(u16::MAX);
    tui::compute_chrome(
        app,
        tui::input::visual_row_count(app, width),
        active_rows,
        tui::aside::height(app, width as usize),
    )
    .total
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ratatui::layout::Size;

    use super::{desired_chrome_height, viewport_height};
    use crate::app::App;

    fn app() -> App {
        App::new(
            Some(agent::ModelRef::new(
                agent::ProviderName::openai(),
                "test-model",
            )),
            Arc::new(agent::Config::default()),
            Arc::new(agent::Config::default()),
            None,
            Vec::new(),
        )
    }

    /// Streaming text taller than the screen keeps two rows above the live
    /// area, so a block that closes can be printed above it; the live area
    /// shows the text's last rows meanwhile.
    #[test]
    fn streaming_text_keeps_two_rows_above_the_live_area() {
        let screen = Size::new(80, 24);
        let mut app = app();
        app.start_stream();
        let idle = viewport_height(&mut app, screen);

        app.append_text(&"word ".repeat(1_000));
        assert!(desired_chrome_height(&mut app, 80) > 24);
        assert_eq!(viewport_height(&mut app, screen), 22);

        app.flush_active();
        assert_eq!(
            viewport_height(&mut app, screen),
            idle,
            "printed, the text leaves the live area"
        );
    }

    /// A block that closes is printed where the live area drew it: with the
    /// live area on the screen's last row, the viewport gives the block's
    /// rows back before printing, so the printed rows push it down again
    /// and no blank gap opens under the status line.
    #[test]
    fn a_closed_block_is_printed_where_it_was_drawn() {
        use crate::runtime::terminal::{tests::CaptureBackend, Terminal};
        let mut terminal = Terminal::with_options(CaptureBackend::new(80, 30)).unwrap();
        terminal.set_viewport_area(ratatui::layout::Rect::new(0, 29, 80, 1));
        let mut app = app();
        app.start_stream();
        app.append_text(&"word ".repeat(120));
        crate::events::flush_and_draw(&mut terminal, &mut app).unwrap();
        let drawn = terminal.viewport_area();
        assert_eq!(drawn.bottom(), 30, "{drawn:?}");

        app.append_text("\n\nNext");
        crate::events::flush_and_draw(&mut terminal, &mut app).unwrap();
        let after = terminal.viewport_area();
        assert!(after.height < drawn.height, "{drawn:?} → {after:?}");
        assert_eq!(after.bottom(), 30, "{drawn:?} → {after:?}");
    }

    /// Short streaming text asks only for its rows.
    #[test]
    fn short_streaming_text_sizes_the_live_area_to_its_rows() {
        let screen = Size::new(80, 24);
        let mut app = app();
        app.start_stream();
        app.conversation.last_pushed_was_blank = true;
        let idle = viewport_height(&mut app, screen);
        app.append_text("one line");
        assert_eq!(
            viewport_height(&mut app, screen),
            idle + 2,
            "the row and its blank row before the live line"
        );
    }
}
