//! The running line over the content (`app.md` §7): 2 px along the strip's
//! bottom rule, over the centre column only, that says what the session in
//! front is doing to a reader who has scrolled up, or is far from the live
//! node in Trace. It shows the SDK's signal ([`agent::turn::Signal`], the same
//! rule as the terminal's progress bar): a band crossing again and again while
//! a turn runs, `warn` while a question waits, `err` for 5 s after a failure,
//! and nothing otherwise.
//!
//! It asks for frames continuously (the neurons under an empty session are the
//! one other thing that does, `views::neurons`), and it
//! is kept small: a view of its own, mounted cached, that asks for the next
//! frame only while the session in front runs a turn in the active window, on
//! a clock that moves, with no less motion asked for. Everywhere else a turn
//! that runs is a still line. A held clock never asks for a frame, so a test
//! that settles the window returns.

pub mod live_mark;

use std::time::Instant;

use agent::turn::Signal;
use gpui_kit::{
    canvas, div, point, px, size, Bounds, ContentMask, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window,
};

use super::SessionView;
use crate::theme::{tokens, Tokens};

/// How tall the line is, drawn over the strip's 1 px rule and the row above
/// it, so nothing moves when it comes and goes.
pub const HEIGHT: f32 = 2.;

/// One pass of the band, from entering at the left edge to leaving at the
/// right.
pub const PASS_MS: u64 = 2_200;

/// Where the band's four pieces meet, as shares of its width: `accent` rises
/// from nothing to 35 %, `glint` is at its heart, and it falls to nothing from
/// 65 % ([`Tokens::running_band`] gives their paint).
const STOPS: [f32; 5] = [0., 0.35, 0.5, 0.65, 1.];

/// What the line draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunLineLook {
    /// Nothing: the strip's plain rule.
    Nothing,
    /// The band that crosses.
    Band,
    /// A running turn held still: full width, `accent` at 45 %.
    Still,
    /// A question waits: full width, `warn`.
    Waiting,
    /// The turn failed: full width, `err`.
    Failed,
}

/// What the line draws for `signal`, moving or not ([`moves`]).
#[must_use]
pub const fn look(signal: Signal, moving: bool) -> RunLineLook {
    match signal {
        Signal::Off => RunLineLook::Nothing,
        Signal::Working if moving => RunLineLook::Band,
        Signal::Working => RunLineLook::Still,
        Signal::Waiting => RunLineLook::Waiting,
        Signal::Failed => RunLineLook::Failed,
    }
}

/// What, beside the signal, says whether the line may move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Motion {
    /// The session is in front of the active window.
    pub looking: bool,
    /// The clock is held.
    pub clock_still: bool,
    /// The system asks for less motion.
    pub reduce_motion: bool,
}

/// Whether the line moves, and so asks for frames: a turn runs in the session
/// in front of the active window (`looking`), the clock moves, and the system
/// asks for no less motion.
#[must_use]
pub const fn moves(signal: Signal, motion: Motion) -> bool {
    matches!(signal, Signal::Working)
        && motion.looking
        && !motion.clock_still
        && !motion.reduce_motion
}

/// The band `elapsed_ms` into the turn, over a column `column` wide: its left
/// edge and its width, a third of the column. A pure function of the time, so
/// a pass is the same whatever drew before it: it enters at the left edge
/// (its right edge at 0) and leaves at the right (its left edge at the
/// column's width) once each [`PASS_MS`].
#[must_use]
pub fn band_at(elapsed_ms: u64, column: f32) -> (f32, f32) {
    let width = column / 3.;
    let phase = (elapsed_ms % PASS_MS) as f32 / PASS_MS as f32;
    (-width + (column + width) * phase, width)
}

/// The line: the window's, over whichever session is in front.
pub struct RunLine {
    /// The session in front, which the line follows ([`Self::follow`]): held
    /// weakly, so a session closed is never kept by the line.
    front: Option<WeakEntity<SessionView>>,
    /// What draws the line again when the session in front changes.
    watch: Option<Subscription>,
    /// The moment the line is to wake to take a failure's red away, until
    /// it has woken.
    out: Option<Instant>,
    /// The wake-up itself.
    waking: Option<Task<()>>,
    /// How many times the line was drawn: a test reads it against the
    /// shell's and the session's.
    renders: u64,
    /// What it drew last.
    shown: RunLineLook,
}

impl RunLine {
    /// A line over no session yet.
    pub const fn new() -> Self {
        Self {
            front: None,
            watch: None,
            out: None,
            waking: None,
            renders: 0,
            shown: RunLineLook::Nothing,
        }
    }

    /// Follow `front`, the session now in front: the line is drawn again each
    /// time it changes.
    pub fn follow(&mut self, front: Option<Entity<SessionView>>, cx: &mut Context<Self>) {
        if self
            .front
            .as_ref()
            .map(|session_view| session_view.entity_id())
            == front.as_ref().map(Entity::entity_id)
        {
            return;
        }
        self.watch = front
            .as_ref()
            .map(|session_view| cx.observe(session_view, |_, _, cx| cx.notify()));
        self.front = front.as_ref().map(Entity::downgrade);
        self.out = None;
        self.waking = None;
        cx.notify();
    }

    /// How many times the line has been drawn.
    #[must_use]
    pub const fn renders(&self) -> u64 {
        self.renders
    }

    /// When the line wakes itself to take a failure's red away, if it will.
    #[must_use]
    pub const fn wakes_at(&self) -> Option<Instant> {
        self.out
    }

    /// Whether the line follows a session (one is in front and still open).
    #[must_use]
    pub fn follows(&self) -> bool {
        self.front
            .as_ref()
            .is_some_and(|session_view| session_view.upgrade().is_some())
    }

    /// What the line drew last.
    #[must_use]
    pub const fn shown(&self) -> RunLineLook {
        self.shown
    }

    /// Draw the line again when the failure that shows goes out. The wake
    /// forgets its moment before it draws, so a wake that came early is set
    /// again by that draw.
    fn wake_at(&mut self, at: Instant, cx: &mut Context<Self>) {
        if self.out == Some(at) {
            return;
        }
        let wait = at.saturating_duration_since(Instant::now());
        self.out = Some(at);
        self.waking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |line, cx| {
                line.out = None;
                cx.notify();
            });
        }));
    }
}

impl Default for RunLine {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for RunLine {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let tokens = *tokens(cx);
        let Some(front) = self.front.as_ref().and_then(WeakEntity::upgrade) else {
            self.shown = RunLineLook::Nothing;
            return line(RunLineLook::Nothing, 0, &tokens);
        };
        let (signal, moving, elapsed, still, goes_out) = {
            let session_view = front.read(cx);
            let signal = session_view.signal();
            let still = session_view.ticker().is_still();
            (
                signal,
                moves(
                    signal,
                    Motion {
                        looking: session_view.attention().is_looking(),
                        clock_still: still,
                        reduce_motion: cx.reduce_motion(),
                    },
                ),
                session_view.conversation.turn_elapsed_ms().unwrap_or(0),
                still,
                session_view.ticker().goes_out_at(),
            )
        };
        // A failure shows until its 5 s are up: nothing else may draw the
        // window then, so the line wakes itself once. A held clock never
        // moves on, and is never woken.
        if let Some(at) = goes_out.filter(|_| signal == Signal::Failed && !still) {
            self.wake_at(at, cx);
        } else {
            self.out = None;
            self.waking = None;
        }
        let look = look(signal, moving);
        self.shown = look;
        if look == RunLineLook::Band {
            // The next frame draws this view again, and only this view of the
            // session's: the line is mounted cached beside it.
            window.request_animation_frame();
        }
        line(look, elapsed, &tokens)
    }
}

/// The line, named for a test that reads where it is.
fn line(look: RunLineLook, elapsed: u64, tokens: &Tokens) -> gpui_kit::AnyElement {
    div()
        .id("run-line")
        .test_support()
        .size_full()
        .child(paint(look, elapsed, tokens))
        .into_any_element()
}

/// The line as drawn: nothing, a full-width colour, or the band at `elapsed`.
fn paint(look: RunLineLook, elapsed: u64, tokens: &Tokens) -> gpui_kit::AnyElement {
    let full = |colour| div().size_full().bg(colour).into_any_element();
    match look {
        RunLineLook::Nothing => div().size_full().into_any_element(),
        RunLineLook::Still => full(tokens.still_line()),
        RunLineLook::Waiting => full(tokens.warn),
        RunLineLook::Failed => full(tokens.err),
        RunLineLook::Band => {
            let pieces = tokens.running_band();
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    let column = bounds.size.width.as_f32();
                    let (left, width) = band_at(elapsed, column);
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        for (at, piece) in pieces.iter().enumerate() {
                            let from = left + width * STOPS[at];
                            let to = left + width * STOPS[at + 1];
                            let piece_bounds = Bounds::new(
                                point(bounds.origin.x + px(from), bounds.origin.y),
                                size(px(to - from), bounds.size.height),
                            );
                            window.paint_quad(gpui_kit::fill(piece_bounds, *piece));
                        }
                    });
                },
            )
            .size_full()
            .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 0.01
    }

    /// The band is a third of the column, enters with its right edge at the
    /// left edge, crosses in 2.2 s and starts again: the same at the same
    /// time, whatever came before.
    #[test]
    fn the_band_is_a_pure_function_of_the_time() {
        let column = 900.;
        let (left, width) = band_at(0, column);
        assert!(close(width, 300.), "{width}");
        assert!(close(left, -300.), "enters at the left edge: {left}");
        let (half, _) = band_at(PASS_MS / 2, column);
        assert!(close(half, 300.), "half way, centred: {half}");
        let (late, _) = band_at(PASS_MS - 1, column);
        assert!(
            late < column && late > column - 1.,
            "leaving at the right: {late}"
        );
        assert_eq!(band_at(PASS_MS, column), band_at(0, column), "again");
        assert_eq!(
            band_at(7 * PASS_MS + 123, column),
            band_at(123, column),
            "no state: the seventh pass is the first"
        );
        let (_, narrow) = band_at(0, 600.);
        assert!(close(narrow, 200.), "a third of whatever column: {narrow}");
        // Its pieces cover it, left to right, with the heart at the middle.
        assert_eq!((STOPS[0], STOPS[4]), (0., 1.));
        assert!(STOPS.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(close(STOPS[2], 0.5));
    }

    /// Frames are asked for only while a turn runs in the session in front of
    /// the active window, on a moving clock with no less motion asked for:
    /// never on a held clock, never for a question or a failure.
    #[test]
    fn only_a_running_turn_in_front_of_the_active_window_moves() {
        let looking = Motion {
            looking: true,
            ..Motion::default()
        };
        let held = Motion {
            clock_still: true,
            ..looking
        };
        let less = Motion {
            reduce_motion: true,
            ..looking
        };
        assert!(moves(Signal::Working, looking));
        assert!(
            !moves(Signal::Working, Motion::default()),
            "behind, or not in front"
        );
        assert!(!moves(Signal::Working, held), "a held clock");
        assert!(!moves(Signal::Working, less), "less motion");
        for signal in [Signal::Off, Signal::Waiting, Signal::Failed] {
            assert!(!moves(signal, looking), "{signal:?}");
        }
    }

    /// What each signal draws: a still line where a running turn does not
    /// move, the full width for a question and a failure, nothing when off.
    #[test]
    fn each_signal_draws_its_look() {
        assert_eq!(look(Signal::Working, true), RunLineLook::Band);
        assert_eq!(look(Signal::Working, false), RunLineLook::Still);
        for moving in [true, false] {
            assert_eq!(look(Signal::Off, moving), RunLineLook::Nothing);
            assert_eq!(look(Signal::Waiting, moving), RunLineLook::Waiting);
            assert_eq!(look(Signal::Failed, moving), RunLineLook::Failed);
        }
    }
}
