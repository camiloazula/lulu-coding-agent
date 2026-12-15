//! The viewport: streaming text above the live area, and a closed block where it was drawn.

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
    use crate::runtime::terminal::{tests::CaptureBackend, InlineTerminal};
    let mut terminal = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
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
