//! The rail's tests: its sizes, the dots and their window, the pointer and the caption.
use agent::turn::trace::TurnStanding;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::Styled as _;

use super::rail_shown::{facts_of, message_words};
use super::*;
use crate::theme::{TextRole, TextSize, Tokens};
use crate::views::trace::geometry::{Viewport, CAPTION_GAP};

/// A table of the pointer's steps on a rail not drawn, and what changed.
#[test]
fn the_pointer_on_the_rail_changes_it_once() {
    let mut rail = RailState::new();
    assert!(rail.hover(true) && !rail.hover(true));
    assert!(rail.is_hovered());
    assert!(rail.pass() && !rail.pass());
    assert!(rail.scrub(0., true).is_none(), "nothing is held");
    assert!(rail.press(0.).is_none(), "not drawn: no dot");
    assert!(rail.hover(true));
    rail.put_away();
    assert!(!rail.is_hovered() && !rail.is_scrubbing());
    rail.release();
    assert!(!rail.is_scrubbing());
}

fn default_metrics() -> RailMetrics {
    RailMetrics::at(TextSize::DEFAULT)
}

const AREA: Viewport = Viewport {
    width: 900.,
    height: 600.,
};

/// At the default size: every dot is 6 px, 12 px apart with an 8 px
/// floor; every size grows with the text, and the floor always clears
/// the dot, so dots never touch. The gutter and the room are what the
/// old ticks took, at every size.
#[test]
fn the_sizes_follow_the_text() {
    let metrics = default_metrics();
    assert_eq!((metrics.dot, metrics.pitch, metrics.floor), (6., 12., 8.));
    assert_eq!(metrics.gutter(), 66., "the transcript's right margin");
    assert_eq!(metrics.room(), 76., "the plane's room");
    assert_eq!(metrics.ground_w(), 48.);
    assert_eq!(metrics.caption_w, 274.);
    assert!(RailMetrics::at(TextSize::MAX).gutter() > metrics.gutter());
    let (small, large) = (
        RailMetrics::at(TextSize::MIN),
        RailMetrics::at(TextSize::MAX),
    );
    assert!(small.dot <= metrics.dot && metrics.dot <= large.dot);
    assert!(small.pitch <= metrics.pitch && metrics.pitch < large.pitch);
    assert!(small.caption_w < metrics.caption_w && metrics.caption_w < large.caption_w);
    for metrics in [small, metrics, large] {
        assert!(
            metrics.dot < metrics.floor && metrics.floor <= metrics.pitch,
            "{metrics:?}: no overlap"
        );
        assert!(
            metrics.right >= Scrollbar::width().as_f32(),
            "clear of the scrollbar"
        );
    }
}

/// Nothing outside the rail reflows: the gutter and the room are what
/// the old ticks' reach, 26 px and 32 px grown at the default size, made
/// them, at every text size.
#[test]
fn the_gutter_and_the_room_are_what_they_were() {
    for px in TextSize::RANGE {
        let size = TextSize::new(px).expect("in range");
        let metrics = RailMetrics::at(size);
        let letter = TextRole::Ui.size_at(size) / TextRole::Ui.size_at(TextSize::DEFAULT);
        let right = Scrollbar::width().as_f32() + space::XS;
        let reach = (26. * letter).round();
        let grown = (32. * letter).round();
        assert_eq!(
            metrics.gutter(),
            right + reach + space::XS + space::SMALL + ROW_REACH,
            "{px} px text: the gutter"
        );
        assert_eq!(
            metrics.room(),
            right + grown + 2. * space::SMALL + space::SMALL,
            "{px} px: the room"
        );
    }
}

/// Every dot's diameter is an even number of pixels at every text size,
/// so its centre is on a whole pixel and it draws crisp.
#[test]
fn the_diameter_is_even_at_every_size() {
    for px in TextSize::RANGE {
        let metrics = RailMetrics::at(TextSize::new(px).expect("in range"));
        assert!(
            metrics.dot > 0. && metrics.dot % 2. == 0.,
            "{px} px text: {}",
            metrics.dot
        );
        assert!(
            metrics.caption_w % 2. == 0.,
            "{px} px text: {}",
            metrics.caption_w
        );
        assert!(
            metrics.dot < metrics.floor,
            "{px} px text: dots clear each other"
        );
    }
}

/// At every text size the rail at rest lies wholly inside the rows'
/// gutter, its zone too, and clear of the rows' hover boxes (which
/// reach 8 px past the words); its zone is clear of the scrollbar.
#[test]
fn the_rail_at_rest_lies_inside_the_gutter() {
    for size in [TextSize::MIN, TextSize::DEFAULT, TextSize::MAX] {
        let metrics = RailMetrics::at(size);
        let layout = Layout::of(5, 2, None, AREA, &metrics).unwrap();
        let rows_reach = AREA.width - metrics.gutter() + ROW_REACH;
        assert!(
            layout.zone.x >= rows_reach,
            "{size:?}: the zone at {}",
            layout.zone.x
        );
        assert!(
            layout.column - metrics.dot / 2. > layout.zone.x,
            "{size:?}: the dot in its zone"
        );
        assert!(
            layout.column + metrics.dot / 2. < layout.zone.right(),
            "{size:?}: the dot in its zone's right"
        );
        assert!(layout.zone.right() <= AREA.width - Scrollbar::width().as_f32());
        assert!(layout.ground.right() <= AREA.width - Scrollbar::width().as_f32());
        assert!(
            layout.ground.x < layout.zone.x,
            "{size:?}: under the pointer the hit area is wider"
        );
    }
}

/// A few turns are 12 px apart, centred down the area, their centres on
/// one line clear of the scrollbar; one turn has no rail.
#[test]
fn a_few_turns_are_evenly_spaced_and_centred() {
    let metrics = default_metrics();
    assert!(Layout::of(1, 0, None, AREA, &metrics).is_none(), "one turn");
    let layout = Layout::of(5, 2, None, AREA, &metrics).unwrap();
    assert_eq!(layout.shown, 0..5);
    assert_eq!(layout.pitch, 12.);
    let span = 4. * 12. + 2.;
    assert_eq!(layout.top, ((AREA.height - span) / 2.).round());
    assert_eq!(layout.y_of(1), Some(layout.top + 12.));
    assert!(layout.zone.right() <= AREA.width - Scrollbar::width().as_f32());
    assert_eq!(layout.column, layout.ground.x + layout.ground.width / 2.);
    assert!(layout.zone.y >= metrics.reserve, "under the controls");
    assert!(
        layout.zone.bottom() <= AREA.height - metrics.reserve,
        "over the foot"
    );
    assert_eq!(layout.fade(0), None, "nothing fades in a whole rail");
}

/// The current turn's dot never fades, even at the open end of a
/// window held under the pointer, or in a very short area.
#[test]
fn the_current_dot_never_fades() {
    let metrics = default_metrics();
    let held = Layout::of(400, 10, Some(10), AREA, &metrics).unwrap();
    assert_eq!(held.shown.start, 10, "held where it starts");
    assert_eq!(held.fade(10), None, "current, at the open end");
    assert_eq!(held.fade(11), Some(1));
    let short = Layout::of(
        400,
        50,
        None,
        Viewport {
            width: 900.,
            height: 140.,
        },
        &metrics,
    )
    .unwrap();
    assert!(short.shown.len() < 2 * FADE, "{:?}", short.shown);
    assert_eq!(short.fade(50), None);
}

/// The spacing tightens as turns come, down to the floor; past it the
/// rail is a window round the current turn, which it follows, its open
/// ends fading in three steps.
#[test]
fn a_long_session_tightens_then_shows_a_window() {
    let metrics = default_metrics();
    let short = Layout::of(12, 0, None, AREA, &metrics).unwrap();
    assert_eq!(short.pitch, metrics.pitch, "a few turns keep their spacing");
    let tight = Layout::of(30, 0, None, AREA, &metrics).unwrap();
    assert!(tight.pitch < metrics.pitch && tight.pitch >= metrics.floor);
    assert_eq!(tight.shown, 0..30);
    assert!(29. * tight.pitch + metrics.thick <= metrics.tallest());

    let long = Layout::of(400, 200, None, AREA, &metrics).unwrap();
    assert_eq!(long.pitch, metrics.floor);
    assert_eq!(
        long.shown,
        180..221,
        "a window of 41, the current turn in its middle"
    );
    // Never taller than the window, however long the session or tall
    // the area.
    for count in [2, 30, 41, 42, 400] {
        let tall = Viewport {
            width: 900.,
            height: 2_000.,
        };
        let layout = Layout::of(count, count / 2, None, tall, &metrics).unwrap();
        let span = (layout.shown.len() - 1) as f32 * layout.pitch + metrics.thick;
        assert!(
            span <= metrics.tallest() && layout.shown.len() <= WINDOW,
            "{count}"
        );
    }
    assert!(long.shown.start > 0 && long.shown.end < 400);
    assert_eq!(long.fade(long.shown.start), Some(0), "the end faintest");
    assert_eq!(long.fade(long.shown.start + 2), Some(2));
    assert_eq!(long.fade(long.shown.start + 3), None);
    assert_eq!(long.fade(long.shown.end - 1), Some(0));
    assert_eq!(long.fade(200), None);
    // At the session's start the window starts there: no fade at the
    // top, which is not open.
    let first = Layout::of(400, 0, None, AREA, &metrics).unwrap();
    assert_eq!(first.shown.start, 0);
    assert_eq!(first.fade(0), None);
    assert_eq!(first.fade(first.shown.end - 1), Some(0));
    // And at its end, the window ends there.
    let last = Layout::of(400, 399, None, AREA, &metrics).unwrap();
    assert_eq!(last.shown.end, 400);
    // Held where it starts while the pointer is on it.
    let held = Layout::of(400, 399, Some(10), AREA, &metrics).unwrap();
    assert_eq!(held.shown.start, 10);
}

/// A pointer's place is the nearest dot's turn: between two the
/// nearer, past either end the end's, in a window from its start.
#[test]
fn a_pointer_finds_the_nearest_dot() {
    let metrics = default_metrics();
    let layout = Layout::of(5, 0, None, AREA, &metrics).unwrap();
    let at = |turn: usize| layout.y_of(turn).unwrap() + 1.;
    assert_eq!(layout.turn_at(at(3)), 3);
    assert_eq!(layout.turn_at(at(1) + 5.), 1, "nearer the first");
    assert_eq!(layout.turn_at(at(1) + 7.), 2, "nearer the second");
    assert_eq!(layout.turn_at(-100.), 0, "over the rail");
    assert_eq!(layout.turn_at(5_000.), 4, "under it");
    let long = Layout::of(400, 200, None, AREA, &metrics).unwrap();
    assert_eq!(long.turn_at(0.), long.shown.start);
    assert_eq!(long.turn_at(AREA.height), long.shown.end - 1);
    let mid = long.y_of(200).unwrap() + 1.;
    assert_eq!(long.turn_at(mid), 200);
}

/// The current turn is the one at the view's middle (the nearer across
/// a gap), and every turn met by the view is on screen.
#[test]
fn the_middle_turn_is_current_and_the_met_ones_on_screen() {
    // Turn 2's rows hold the middle of a view from 0 to 600.
    let spans = [
        (1, -80., 120.),
        (2, 130., 200.),
        (2, 200., 380.),
        (3, 390., 700.),
    ];
    let seen = Seen::of(spans, 0., 600.).unwrap();
    assert_eq!(seen.current, 2);
    assert_eq!(seen.on_screen, 1..4);
    // A gap at the middle: the nearer.
    let gap = [(0, 0., 280.), (1, 330., 600.)];
    assert_eq!(Seen::of(gap, 0., 600.).unwrap().current, 0);
    let gap = [(0, 0., 260.), (1, 310., 600.)];
    assert_eq!(Seen::of(gap, 0., 600.).unwrap().current, 1);
    // What is out of view does not count; nothing in view is nothing.
    let out = [(0, -300., -10.), (4, 0., 600.), (5, 610., 900.)];
    assert_eq!(
        Seen::of(out, 0., 600.),
        Some(Seen {
            current: 4,
            on_screen: 4..5
        })
    );
    assert_eq!(Seen::of([(0, -300., -10.)], 0., 600.), None);
}

/// The SDK's standing inks a dot and wins over the greys: the current
/// turn is `text`, the others on screen `muted`, the rest `hint`.
#[test]
fn a_dot_is_inked_by_its_standing_then_by_where_it_is() {
    let tokens = Tokens::dark();
    assert_eq!(
        ink(
            TurnStanding::Quiet,
            Sight {
                current: true,
                on_screen: true
            }
        )
        .colour(&tokens),
        tokens.text
    );
    assert_eq!(
        ink(
            TurnStanding::Quiet,
            Sight {
                current: false,
                on_screen: true
            }
        )
        .colour(&tokens),
        tokens.muted
    );
    assert_eq!(
        ink(
            TurnStanding::Quiet,
            Sight {
                current: false,
                on_screen: false
            }
        )
        .colour(&tokens),
        tokens.hint
    );
    for current in [true, false] {
        assert_eq!(
            ink(
                TurnStanding::Running,
                Sight {
                    current,
                    on_screen: true
                }
            )
            .colour(&tokens),
            tokens.accent
        );
        assert_eq!(
            ink(
                TurnStanding::Waiting,
                Sight {
                    current,
                    on_screen: false
                }
            )
            .colour(&tokens),
            tokens.warn
        );
        assert_eq!(
            ink(
                TurnStanding::Failed,
                Sight {
                    current,
                    on_screen: true
                }
            )
            .colour(&tokens),
            tokens.err
        );
    }
}

/// The caption sits to the rail's left, level with its dot, inside the
/// column and between the rows kept free at the top and foot.
#[test]
fn the_caption_sits_left_of_the_rail_and_inside() {
    let metrics = default_metrics();
    let layout = Layout::of(5, 0, None, AREA, &metrics).unwrap();
    let caption_height = caption_h(true, TextSize::DEFAULT);
    let y = layout.y_of(2).unwrap();
    let (at, caption_width) = caption_at(y, layout.ground, caption_height, AREA, &metrics).unwrap();
    assert_eq!(
        caption_width, metrics.caption_w,
        "its own width where there is room"
    );
    assert_eq!(
        at.x + caption_width + CAPTION_GAP,
        layout.ground.x,
        "to its left"
    );
    assert!(
        (at.y + caption_height / 2. - (y + 1.)).abs() <= 1.,
        "level with the dot"
    );
    // At the top and the foot of a short area: held between the rows
    // kept free.
    let short = Viewport {
        width: 900.,
        height: 200.,
    };
    let (top, _) = caption_at(-50., layout.ground, caption_height, short, &metrics).unwrap();
    assert_eq!(top.y, metrics.reserve);
    let tall = Viewport {
        width: 900.,
        height: 400.,
    };
    let (foot, _) = caption_at(500., layout.ground, caption_height, tall, &metrics).unwrap();
    assert_eq!(foot.y + caption_height, 400. - metrics.reserve);
}

/// In the narrowest column at the largest text size the caption gives
/// up width, never covering the rail or leaving the column; with less
/// room than half its width it is not shown.
#[test]
fn a_narrow_column_narrows_the_caption_or_drops_it() {
    let metrics = RailMetrics::at(TextSize::MAX);
    let least = Viewport {
        width: 360.,
        height: 600.,
    };
    let layout = Layout::of(5, 0, None, least, &metrics).unwrap();
    let caption_height = caption_h(true, TextSize::MAX);
    let y = layout.y_of(1).unwrap();
    let (at, caption_width) =
        caption_at(y, layout.ground, caption_height, least, &metrics).unwrap();
    assert!(
        caption_width < metrics.caption_w,
        "narrowed: {caption_width} of {}",
        metrics.caption_w
    );
    assert!(at.x >= CAPTION_GAP, "inside the column");
    assert!(
        at.x + caption_width + CAPTION_GAP <= layout.ground.x,
        "clear of the rail"
    );
    let narrower = Viewport {
        width: 220.,
        height: 600.,
    };
    let layout = Layout::of(5, 0, None, narrower, &metrics).unwrap();
    let y = layout.y_of(1).unwrap();
    assert_eq!(
        caption_at(y, layout.ground, caption_height, narrower, &metrics),
        None
    );
}

/// A message that runs past its two lines is cut with `…`: GPUI draws the
/// mark only for an element that has a text overflow, and `line_clamp`
/// alone sets none.
#[test]
fn a_long_message_is_cut_with_an_ellipsis() {
    let tokens = Tokens::dark();
    let mut words = message_words("a long message", &tokens);
    let style = words.text_style();
    assert_eq!(style.line_clamp, Some(CAPTION_LINES));
    let overflow = format!("{:?}", style.text_overflow);
    assert!(
        overflow.contains("Truncate") && overflow.contains('…'),
        "cut with an ellipsis: {overflow}"
    );
}

/// A card shorter than its box holds to the box's top when the box was
/// held at the area's top (a dot near it), to its foot when held at the
/// foot, and is level with the dot otherwise: never below its dot.
#[test]
fn a_short_card_holds_to_the_edge_its_box_was_held_at() {
    let metrics = default_metrics();
    let caption_height = caption_h(true, TextSize::DEFAULT);
    let layout = Layout::of(5, 0, None, AREA, &metrics).unwrap();
    let hold = |y: f32, area: Viewport| caption_hold(y, caption_height, area, &metrics);
    let mid = layout.y_of(2).unwrap();
    assert_eq!(hold(mid, AREA), CaptionEdge::Middle);
    // A dot whose level box would reach into the rows kept free at the top.
    let near = metrics.reserve + 2.;
    assert_eq!(hold(near, AREA), CaptionEdge::Top);
    let (top, _) = caption_at(near, layout.ground, caption_height, AREA, &metrics).unwrap();
    assert_eq!(top.y, metrics.reserve, "the box is held at the top");
    // A one-line card is a line shorter than its box: centred it would
    // start half a line below the box's top, under its dot; held to the
    // top it starts at the box's top, level with or above the dot.
    let line = TextRole::Ui.line_at(TextSize::DEFAULT);
    assert!(top.y + line / 2. > near, "a centred card starts too low");
    assert!(top.y <= near, "held to the top it does not");
    let tall = Viewport {
        width: 900.,
        height: 400.,
    };
    assert_eq!(hold(500., tall), CaptionEdge::Foot);
    assert_eq!(hold(200., tall), CaptionEdge::Middle);
}

/// A caption's footer says a turn failed or waits on you, in the SDK's
/// words; a running turn's title says it, and a quiet turn says nothing
/// there but its facts.
#[test]
fn a_caption_says_a_failed_or_waiting_turn() {
    assert_eq!(said_of(TurnStanding::Failed), Some("failed"));
    assert_eq!(said_of(TurnStanding::Waiting), Some("waiting on you"));
    assert_eq!(said_of(TurnStanding::Running), None);
    assert_eq!(said_of(TurnStanding::Quiet), None);
    let tokens = Tokens::dark();
    assert_eq!(
        ink(
            TurnStanding::Failed,
            Sight {
                current: false,
                on_screen: false
            }
        )
        .colour(&tokens),
        tokens.err
    );
    assert_eq!(
        ink(
            TurnStanding::Waiting,
            Sight {
                current: false,
                on_screen: false
            }
        )
        .colour(&tokens),
        tokens.warn
    );
}

/// The footer's facts are the title's after `Turn N`, whole; a title that
/// is only the number has none.
#[test]
fn the_facts_follow_the_turns_number() {
    assert_eq!(
        facts_of("Turn 3 · 1.2s · 19k → 140"),
        Some("1.2s · 19k → 140")
    );
    assert_eq!(facts_of("Turn 5 · running"), Some("running"));
    assert_eq!(facts_of("Turn 2"), None);
    assert_eq!(facts_of("Turn 2 · "), None);
}

/// Only the greys give way to `text` under the pointer: a turn's own
/// colour (running, waiting, failed) stays.
#[test]
fn only_a_grey_dot_takes_text_under_the_pointer() {
    for (standing, current, on_screen, grey) in [
        (TurnStanding::Quiet, true, true, true),
        (TurnStanding::Quiet, false, true, true),
        (TurnStanding::Quiet, false, false, true),
        (TurnStanding::Running, false, true, false),
        (TurnStanding::Waiting, true, true, false),
        (TurnStanding::Failed, false, false, false),
    ] {
        assert_eq!(ink(standing, Sight { current, on_screen }).is_grey(), grey);
    }
}

/// The caption is short: its message takes at most two lines over one
/// footer line, a turn with no message one line less; about 270 px wide
/// at the default size, and never wider than the room left of the rail.
#[test]
fn the_caption_is_short() {
    let size = TextSize::DEFAULT;
    let (long, none) = (caption_h(true, size), caption_h(false, size));
    assert_eq!(
        long - none,
        TextRole::Ui.line_at(size),
        "a second line of the message"
    );
    assert!(long < 100., "two lines and a footer, in a card: {long} px");
    assert!((260. ..=280.).contains(&default_metrics().caption_w));
    let layout = Layout::of(5, 0, None, AREA, &default_metrics()).unwrap();
    assert_eq!(
        caption_across(layout.ground, &default_metrics()),
        Some(default_metrics().caption_w)
    );
}

/// A turn the rail went to is current while the view stays where it
/// came to and the turn is on screen; a move gives the middle back.
#[test]
fn a_turn_gone_to_stays_current_until_the_view_moves() {
    let state = RailState::new();
    let seen = Seen {
        current: 5,
        on_screen: 2..7,
    };
    let here = ReadingSpot::List(10, 0.);
    assert_eq!(state.current(&seen, here), 5);
    state.aim.set(Some(RailAim { turn: 3, at: None }));
    assert_eq!(state.current(&seen, here), 3, "on its way");
    state.aim.set(Some(RailAim {
        turn: 3,
        at: Some(here),
    }));
    assert_eq!(state.current(&seen, here), 3, "the view stayed");
    let off = Seen {
        current: 5,
        on_screen: 4..7,
    };
    assert_eq!(state.current(&off, here), 5, "no longer on screen");
    assert_eq!(
        state.current(&seen, ReadingSpot::List(11, 0.)),
        5,
        "it moved"
    );
    assert_eq!(state.aim.get(), None);
    assert_eq!(state.current(&seen, here), 5);
}
