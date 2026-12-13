//! The running line over the content (`docs/design/app.md` §7, §11): its
//! three boards on a held clock (a running turn's still line, a question
//! waiting with the pane open beside, a failed turn under Trace), where it
//! lies and how wide it is, and what it costs: it alone asks for frames, and
//! only while a turn runs in front of the active window on a moving clock.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::Path;
use std::time::{Duration, Instant};

use agent::{AgentErrorSource, AgentEvent};
use gpui_kit::component::{Root, TITLE_BAR_HEIGHT};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::scene::{self, Scene, Tool};
use lulu_app::views::run_line::{Look, HEIGHT};
use lulu_app::views::{SessionView, Shell, Tab, View};

use super::boards::{capture, play, read, read_end, repo, text, thought, wait, Beat};
use super::cards::{approval, SHELL_RS};
use crate::Settle as _;

/// A window `width` wide over one scripted session with `rows` in its
/// sidebar, its clock held still or not.
fn window(
    cx: &mut HeadlessAppContext,
    width: f32,
    still: bool,
    rows: Vec<lulu_app::sessions::SessionRow>,
) -> (WindowHandle<Root>, Entity<SessionView>, Entity<Shell>) {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    let folder = repo();
    let mut made = None;
    let handle = cx
        .open_window(size(px(width), px(900.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut ws = SessionView::new(None, None, facts, folder, window, cx);
                if still {
                    ws.hold_clock_still();
                }
                ws.set_sessions(rows, Some("s-0".to_string()));
                ws
            });
            let shell = Shell::over(workspace.clone(), window, cx);
            if still {
                shell.update(cx, |shell, _| shell.hold_clock_still());
            }
            made = Some((workspace, shell.clone()));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (ws, shell) = made.unwrap();
    (handle, ws, shell)
}

fn render(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// What the line drew last, and where it lies.
fn line(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    shell: &Entity<Shell>,
) -> (Look, gpui_kit::Bounds<gpui_kit::Pixels>) {
    let look = cx.update(|cx| shell.read(cx).views().run_line().read(cx).shown());
    let bounds = cx
        .update_window(handle.into(), |_, window, _| {
            window.find("run-line").bounds()
        })
        .unwrap();
    (look, bounds)
}

/// The line lies over the strip's rule, its last 2 px, from the sidebar's
/// edge, `width` wide.
fn assert_over_the_rule(bounds: gpui_kit::Bounds<gpui_kit::Pixels>, left: f32, width: f32) {
    let strip = TITLE_BAR_HEIGHT.as_f32();
    assert!(
        (bounds.origin.y.as_f32() - (strip - HEIGHT)).abs() < 0.5
            && (bounds.size.height.as_f32() - HEIGHT).abs() < 0.5,
        "over the strip's rule: {bounds:?}"
    );
    assert!(
        (bounds.origin.x.as_f32() - left).abs() < 0.5,
        "from the sidebar's edge ({left}): {bounds:?}"
    );
    assert!(
        (bounds.size.width.as_f32() - width).abs() < 0.5,
        "{width} wide: {bounds:?}"
    );
}

fn distance(a: [u8; 3], b: [u8; 3]) -> u32 {
    a.iter().zip(b).map(|(a, b)| u32::from(a.abs_diff(b))).sum()
}

/// What the picture shows along the strip's rule: its own row and the row
/// above it (2 px, four device rows at 2x) are the line's colour across the
/// column, from `left` and `width` wide, and the rule beyond it (over a pane
/// beside the column, when `beyond`) is `line`, the plain rule. Each of the
/// line's colours is opaque, so every row reads the same.
fn assert_drawn_over_the_rule(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    look: Look,
    left: f32,
    width: f32,
    beyond: bool,
) {
    use lulu_app::theme::Role;
    let bytes = super::theme::bytes;
    let t = cx.update(|cx| *lulu_app::theme::tokens(cx));
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    let scale = cx
        .update_window(handle.into(), |_, window, _| {
            image.width() as f32 / window.viewport_size().width.as_f32()
        })
        .unwrap();
    let strip = TITLE_BAR_HEIGHT.as_f32();
    let pixel = |x: f32, y: f32| {
        let p = image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
        [p[0], p[1], p[2]]
    };
    let rule = bytes(t.of(Role::Line));
    // Every device row of the 2 px: the rule's own and the one above it.
    let rows: Vec<f32> = (0..(HEIGHT * scale) as u32)
        .map(|n| strip - HEIGHT + n as f32 / scale)
        .collect();
    for at in [0.1, 0.5, 0.9] {
        let x = left + width * at;
        for &y in &rows {
            let p = pixel(x, y);
            let wanted = match look {
                Look::Waiting => bytes(t.of(Role::Warn)),
                Look::Failed => bytes(t.of(Role::Err)),
                Look::Still => bytes(t.still_line()),
                Look::Nothing | Look::Band => unreachable!("boards hold the clock"),
            };
            assert!(
                distance(p, wanted) <= 12,
                "{look:?} at ({x}, {y}): {p:?}, not {wanted:?}: one colour over every row"
            );
        }
    }
    if beyond {
        // Over the pane, past the column's edge, the rule is plain.
        let p = pixel(left + width + 24., strip - 1. + 0.5 / scale);
        assert!(
            distance(p, rule) <= 12,
            "the pane's rule is plain: {p:?}, not {rule:?}"
        );
    }
}

/// A few reads of the turn that runs.
fn reading() -> Vec<Beat> {
    vec![
        Beat::Events(vec![thought("The reducer folds events into blocks.")]),
        wait(1_200),
        Beat::Events(vec![read("c1", "sdk/agent/src/turn/activity.rs")]),
        wait(20),
        Beat::Events(vec![read_end("c1", 120)]),
        Beat::Events(vec![read(
            "c2",
            "clients/cli/src/runtime/terminal/progress_bar.rs",
        )]),
        wait(4_000),
    ]
}

fn light(cx: &mut HeadlessAppContext, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
}

/// A running turn on a held clock: the still line, full width over the
/// column, `accent` at 45 %. On a held clock it never asks for a frame.
pub(crate) fn running_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    light(&mut cx, dark);
    let (handle, ws, shell) = window(&mut cx, 1100., true, super::boards::sessions());
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.begin_turn("how does the progress bar decide red?", cx);
        });
    });
    play(&mut cx, handle, &ws, reading());
    render(&mut cx, handle);
    let (look, bounds) = line(&mut cx, handle, &shell);
    assert_eq!(look, Look::Still, "a held clock holds the band still");
    let sidebar = cx.update(|cx| ws.read(cx).sidebar_width());
    assert_over_the_rule(bounds, sidebar, 1100. - sidebar);
    assert_drawn_over_the_rule(&mut cx, handle, look, sidebar, 1100. - sidebar, false);
    let asked = cx
        .update_window(handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx)
        })
        .unwrap();
    assert_eq!(asked, 0, "a held clock asks for no frame");
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-line-running", dark),
    );
}

/// A question waits, with the pane open beside the column: full width of the
/// column in `warn`, ending at the pane's edge, which keeps its plain rule.
pub(crate) fn waiting_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    light(&mut cx, dark);
    let (handle, ws, shell) = window(&mut cx, 1440., true, super::boards::sessions());
    let file = super::boards::repo_dir().join(SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "hint(\"esc\", \"leave out\")\n").unwrap();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.begin_turn("the card should say esc skip", cx);
        });
    });
    play(
        &mut cx,
        handle,
        &ws,
        vec![
            Beat::Events(vec![read("c1", SHELL_RS)]),
            wait(10),
            Beat::Events(vec![read_end("c1", 212)]),
            Beat::Events(vec![super::boards::edit("c4", SHELL_RS), approval(7, "c4")]),
        ],
    );
    render(&mut cx, handle);
    let sidebar = cx.update(|cx| ws.read(cx).sidebar_width());
    let (look, bounds) = line(&mut cx, handle, &shell);
    assert_eq!(look, Look::Waiting);
    assert_over_the_rule(bounds, sidebar, 1440. - sidebar);
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_pane(Tab::Steps, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    let pane = cx.update(|cx| ws.read(cx).pane_shown_width(1440.));
    let (look, bounds) = line(&mut cx, handle, &shell);
    assert_eq!(look, Look::Waiting);
    assert_over_the_rule(bounds, sidebar, 1440. - sidebar - pane);
    assert_drawn_over_the_rule(&mut cx, handle, look, sidebar, 1440. - sidebar - pane, true);
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-line-waiting", dark),
    );
}

/// A turn that failed, under the Trace view: full width in `err`. On a held
/// clock its 5 s never pass, and nothing is set to wake the line.
pub(crate) fn failed_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    light(&mut cx, dark);
    let (handle, ws, shell) = window(&mut cx, 1100., true, super::boards::sessions());
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("run the screenshot tests", cx)));
    let mut beats = reading();
    beats.push(Beat::Events(vec![text("Reading the bar's rule first.")]));
    beats.push(Beat::Events(vec![
        AgentEvent::Error {
            message: "the model's server went away".to_string(),
            source: AgentErrorSource::Run,
        },
        AgentEvent::TurnIdle,
    ]));
    play(&mut cx, handle, &ws, beats);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(&mut cx, handle);
    let (look, bounds) = line(&mut cx, handle, &shell);
    assert_eq!(look, Look::Failed, "under Trace as under Chat");
    let sidebar = cx.update(|cx| ws.read(cx).sidebar_width());
    assert_over_the_rule(bounds, sidebar, 1100. - sidebar);
    assert_drawn_over_the_rule(&mut cx, handle, look, sidebar, 1100. - sidebar, false);
    assert_eq!(
        cx.update(|cx| shell.read(cx).views().run_line().read(cx).wakes_at()),
        None,
        "a held clock is never woken"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-line-failed", dark),
    );
}

/// Where the pane is the column (expanded), the line spans
/// it whole; beside it, it stops at the pane's edge; with the sidebar hidden it
/// starts at the window's edge; idle, it draws nothing. Each is drawn, and the
/// rule under it read.
pub(crate) fn the_line_spans_the_column(mut cx: HeadlessAppContext) {
    let (handle, ws, shell) = window(&mut cx, 1100., true, super::boards::sessions());
    render(&mut cx, handle);
    assert_eq!(line(&mut cx, handle, &shell).0, Look::Nothing, "idle");
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("a turn", cx)));
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_pane(Tab::Steps, window, cx);
            ws.set_pane_expanded(true, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let sidebar = cx.update(|cx| ws.read(cx).sidebar_width());
    let (look, bounds) = line(&mut cx, handle, &shell);
    assert_eq!(look, Look::Still);
    assert_over_the_rule(bounds, sidebar, 1100. - sidebar);
    assert_drawn_over_the_rule(&mut cx, handle, look, sidebar, 1100. - sidebar, false);

    // At 1440 px the pane sits beside the column, and the line stops at it.
    let (handle, ws, shell) = window(&mut cx, 1440., true, super::boards::sessions());
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("a turn", cx)));
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_pane(Tab::Steps, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    let sidebar = cx.update(|cx| ws.read(cx).sidebar_width());
    let pane = cx.update(|cx| ws.read(cx).pane_shown_width(1440.));
    let (look, bounds) = line(&mut cx, handle, &shell);
    assert_over_the_rule(bounds, sidebar, 1440. - sidebar - pane);
    assert_drawn_over_the_rule(&mut cx, handle, look, sidebar, 1440. - sidebar - pane, true);

    // Expanded, the pane is the column at any width.
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.set_pane_expanded(true, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    let (look, bounds) = line(&mut cx, handle, &shell);
    assert_over_the_rule(bounds, sidebar, 1440. - sidebar);
    assert_drawn_over_the_rule(&mut cx, handle, look, sidebar, 1440. - sidebar, false);

    // With the sidebar hidden it runs from the window's edge.
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.set_pane_expanded(false, window, cx));
        window.dispatch_action(
            Box::new(lulu_app::keymap::Do(lulu_app::keymap::Act::ToggleSidebar)),
            cx,
        );
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(cx.update(|cx| ws.read(cx).sidebar_width()), 0., "hidden");
    let pane = cx.update(|cx| ws.read(cx).pane_shown_width(1440.));
    let (look, bounds) = line(&mut cx, handle, &shell);
    assert_over_the_rule(bounds, 0., 1440. - pane);
    assert_drawn_over_the_rule(&mut cx, handle, look, 0., 1440. - pane, true);
}

/// While a turn runs on a moving clock, the line asks for every frame and the
/// shell is drawn on each: the sidebar's and the side panel's toggles still
/// answer the mouse, as they do between turns.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn the_toggles_answer_while_a_turn_runs(mut cx: HeadlessAppContext) {
    let (handle, ws, shell) = window(&mut cx, 1440., false, super::boards::sessions());
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    // Turns before this one: the rail is drawn beside the chat.
    for n in 0..3 {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(&format!("turn {n}"), cx)));
        let mut beats = reading();
        beats.push(Beat::Events(vec![text("Done."), AgentEvent::TurnIdle]));
        play(&mut cx, handle, &ws, beats);
    }
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("a turn", cx)));
    play(&mut cx, handle, &ws, reading());
    render(&mut cx, handle);
    assert_eq!(line(&mut cx, handle, &shell).0, Look::Band, "running");
    assert!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find("turn-rail")
            .is_some())
            .unwrap(),
        "the rail is drawn"
    );
    // As a hand does it: the pointer comes to rest on the button (its tooltip
    // shows), presses, wobbles a pixel over a few of the line's frames, and
    // lets go.
    let click = |cx: &mut HeadlessAppContext, id: &'static str| {
        use gpui_kit::{
            InputEvent as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        };
        let at = cx
            .update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.find(id).bounds().center()
            })
            .unwrap();
        let frames = |cx: &mut HeadlessAppContext, n: u32| {
            for _ in 0..n {
                // The model writes as the frames go by.
                cx.update(|cx| {
                    ws.update(cx, |ws, cx| {
                        ws.apply_events(vec![text("and the bar turns red when ")], cx);
                    });
                });
                cx.advance_clock(Duration::from_millis(16));
                cx.settle();
                // The line's frame, drawn as the window draws it: only what is
                // dirty, the session from its cache.
                cx.update_window(handle.into(), |_, window, cx| {
                    window.simulate_next_frame(cx);
                })
                .unwrap();
                cx.settle();
            }
        };
        let send = |cx: &mut HeadlessAppContext, event: gpui_kit::PlatformInput| {
            cx.update_window(handle.into(), |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .unwrap();
            cx.settle();
        };
        let mv = |position, pressed_button| {
            MouseMoveEvent {
                position,
                pressed_button,
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input()
        };
        send(cx, mv(at, None));
        frames(cx, 45);
        // The keyboard is used with the pointer at rest on the button.
        cx.update_window(handle.into(), |_, window, cx| {
            window.input("more words", cx);
        })
        .unwrap();
        frames(cx, 3);
        send(
            cx,
            MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: gpui_kit::Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
        );
        frames(cx, 2);
        let wobble = at + gpui_kit::point(px(1.), px(0.));
        send(cx, mv(wobble, Some(MouseButton::Left)));
        frames(cx, 3);
        send(
            cx,
            MouseUpEvent {
                button: MouseButton::Left,
                position: wobble,
                modifiers: gpui_kit::Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input(),
        );
        frames(cx, 2);
    };
    click(&mut cx, "pane-toggle");
    assert!(
        cx.update(|cx| ws.read(cx).pane_open()),
        "the side panel opens"
    );
    click(&mut cx, "pane-toggle");
    assert!(!cx.update(|cx| ws.read(cx).pane_open()), "and closes");
    click(&mut cx, "sidebar-toggle");
    assert!(
        cx.update(|cx| shell.read(cx).dock().is_hidden()),
        "the sidebar hides"
    );
    click(&mut cx, "show-sidebar");
    assert!(
        !cx.update(|cx| shell.read(cx).dock().is_hidden()),
        "and shows"
    );

    // A question waits on the same turn.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(vec![approval(9, "c2")], cx)));
    render(&mut cx, handle);
    assert_eq!(line(&mut cx, handle, &shell).0, Look::Waiting, "waiting");
    click(&mut cx, "pane-toggle");
    assert!(
        cx.update(|cx| ws.read(cx).pane_open()),
        "the side panel opens (waiting)"
    );
    click(&mut cx, "pane-toggle");
    assert!(
        !cx.update(|cx| ws.read(cx).pane_open()),
        "and closes (waiting)"
    );
    click(&mut cx, "sidebar-toggle");
    assert!(
        cx.update(|cx| shell.read(cx).dock().is_hidden()),
        "the sidebar hides (waiting)"
    );
    click(&mut cx, "show-sidebar");
    assert!(
        !cx.update(|cx| shell.read(cx).dock().is_hidden()),
        "and shows (waiting)"
    );
}

/// The turn failed, its error and its end.
fn failure() -> Vec<AgentEvent> {
    vec![
        AgentEvent::Error {
            message: "boom".to_string(),
            source: AgentErrorSource::Run,
        },
        AgentEvent::TurnIdle,
    ]
}

/// On a moving clock: a failure's red goes out when its 5 s are up, by the
/// line's own wake; the line follows the session brought to the front, where
/// a failure older than 5 s shows nothing; and once the last session closes,
/// the line follows none and is not drawn. Real time passes here (5 s), as
/// the conversation's clock is the wall clock.
pub(crate) fn the_red_goes_out_and_the_line_follows_the_front(mut cx: HeadlessAppContext) {
    let (handle, a, shell) = window(&mut cx, 1440., false, super::boards::sessions());
    let b = cx
        .update_window(handle.into(), |_, window, cx| {
            let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
            let facts = Facts::new(agent::Config::default(), Some(model));
            let folder = super::boards::repo_dir();
            let b = cx.new(|cx| SessionView::new(None, None, facts, folder.clone(), window, cx));
            shell.update(cx, |shell, cx| {
                shell.adopt(b.clone(), folder, window, cx);
                shell.switch_to(0, window, cx);
                // Behind another window, so no frame is asked for meanwhile.
                shell.set_active(false, cx);
            });
            b
        })
        .unwrap();
    for ws in [&a, &b] {
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.begin_turn("a turn that fails", cx);
                ws.apply_events(failure(), cx);
            });
        });
    }
    render(&mut cx, handle);
    assert_eq!(line(&mut cx, handle, &shell).0, Look::Failed, "a's red");
    let goes_out = cx.update(|cx| a.read(cx).ticker().goes_out_at());
    assert!(goes_out.is_some());
    assert_eq!(
        cx.update(|cx| shell.read(cx).views().run_line().read(cx).wakes_at()),
        goes_out
    );

    // The 5 s pass: the wake draws the line, and the red is gone.
    let five = agent::turn::FAILED_FOR + Duration::from_millis(100);
    std::thread::sleep(five);
    cx.advance_clock(five);
    cx.settle();
    assert_eq!(
        cx.update(|cx| shell.read(cx).views().run_line().read(cx).shown()),
        Look::Nothing,
        "the wake drew the line without its red"
    );
    assert_eq!(
        cx.update(|cx| shell.read(cx).views().run_line().read(cx).wakes_at()),
        None,
        "the wake forgot its moment"
    );

    // b to the front: its failure is older than 5 s and shows nothing; a turn
    // of b's is what the line shows next.
    cx.update_window(handle.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        line(&mut cx, handle, &shell).0,
        Look::Nothing,
        "b's old failure"
    );
    cx.update(|cx| b.update(cx, |ws, cx| ws.begin_turn("again", cx)));
    render(&mut cx, handle);
    assert_eq!(
        line(&mut cx, handle, &shell).0,
        Look::Still,
        "the line follows b (still: the window is behind another)"
    );

    // The last sessions close: the line follows none and is not drawn.
    cx.update(|cx| b.update(cx, |ws, cx| ws.apply_events(vec![AgentEvent::TurnIdle], cx)));
    cx.update_window(handle.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.close_front_workspace(window, cx));
    })
    .unwrap();
    cx.settle();
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| shell.read(cx).sessions().count()),
        0,
        "all closed"
    );
    assert!(
        !cx.update(|cx| shell.read(cx).views().run_line().read(cx).follows()),
        "the line holds no session"
    );
    assert!(
        !cx.update_window(handle.into(), |_, window, _| window
            .try_find("run-line")
            .is_some())
            .unwrap(),
        "nothing is drawn"
    );
}

/// Draws while a turn runs, over `frames` frames of a display at `hz`: how
/// many times the line, the shell and the session were drawn, how many of
/// the frames drew anything, and the time those frames took. A test window
/// draws itself as it settles what it was told (the tick's notification, the
/// frame the line asked for), so a frame is timed whole: the clock moving
/// on, what it wakes, and the draw that follows.
struct Cost {
    line: u64,
    mark: u64,
    shell: u64,
    session: u64,
    draws: u32,
    spent: Duration,
    worst: Duration,
}

fn cost(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
    shell: &Entity<Shell>,
    frames: u32,
    hz: u32,
) -> Cost {
    let line_entity = cx.update(|cx| shell.read(cx).views().run_line().clone());
    let mark_entity = cx.update(|cx| shell.read(cx).views().live_mark().clone());
    let counts = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            (
                line_entity.read(cx).renders(),
                mark_entity.read(cx).renders(),
                shell.read(cx).renders(),
                ws.read(cx).renders(),
            )
        })
    };
    let before = counts(cx);
    let step = Duration::from_secs(1) / hz;
    let (mut draws, mut spent, mut worst) = (0, Duration::ZERO, Duration::ZERO);
    let mut last = before;
    for _ in 0..frames {
        let began = Instant::now();
        cx.advance_clock(step);
        cx.settle();
        cx.update_window(handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx)
        })
        .unwrap();
        cx.settle();
        let took = began.elapsed();
        let now = counts(cx);
        if now != last {
            draws += 1;
            spent += took;
            worst = worst.max(took);
        }
        last = now;
    }
    Cost {
        line: last.0 - before.0,
        mark: last.1 - before.1,
        shell: last.2 - before.2,
        session: last.3 - before.3,
        draws,
        spent,
        worst,
    }
}

/// How many frames the window asks for once the frame asked for before a
/// change is delivered and drawn: what the line asks for in its new state.
fn asked_after(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> usize {
    cx.update_window(handle.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        window.simulate_next_frame(cx)
    })
    .unwrap()
}

/// A sidebar of sixty saved sessions: what the shell draws again on each of
/// its frames.
fn crowded() -> Vec<lulu_app::sessions::SessionRow> {
    let list: Vec<(String, String, String)> = (0..60)
        .map(|n| {
            (
                format!("s-{n}"),
                format!("Session number {n} about the bridge and the reducer"),
                format!("{}h ago", n + 1),
            )
        })
        .collect();
    let borrowed: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    super::sessions::saved(&borrowed)
}

/// What the line costs while a turn runs, measured on a moving clock over a
/// simulated second at 60 and at 120 Hz, beside the same second with the line
/// held still (the window behind another), where only the 80 ms tick draws:
/// the line and the shell around it are drawn at the display's rate, the
/// session only at the tick. The numbers go to stderr; the test holds the
/// structure, and a ceiling on a frame of a debug build.
pub(crate) fn only_the_line_asks_for_frames(mut cx: HeadlessAppContext) {
    let (handle, ws, shell) = window(&mut cx, 1440., false, crowded());
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.begin_turn("how does the progress bar decide red?", cx);
        });
    });
    play(&mut cx, handle, &ws, reading());
    render(&mut cx, handle);
    assert!(
        cx.update(|cx| ws.read(cx).attention().is_looking()),
        "in front of the active window"
    );
    assert_eq!(line(&mut cx, handle, &shell).0, Look::Band);
    assert_eq!(
        asked_after(&mut cx, handle),
        2,
        "running in front of the active window, the line and the critter on it each ask for the next frame"
    );

    for hz in [60, 120] {
        let moving = cost(&mut cx, handle, &ws, &shell, hz, hz);
        eprintln!(
            "the running line at {hz} Hz, a second: line {} renders, critter {}, shell {}, session {}; {} draws, {:?} in all, worst {:?}",
            moving.line,
            moving.mark,
            moving.shell,
            moving.session,
            moving.draws,
            moving.spent,
            moving.worst
        );
        assert!(
            moving.line + 2 >= u64::from(hz),
            "the line is drawn at the display's rate: {}",
            moving.line
        );
        assert!(
            moving.mark + 2 >= u64::from(hz),
            "so is the critter, a view of its own: {}",
            moving.mark
        );
        assert!(
            moving.session <= 14,
            "the session is drawn at the tick, never at the frame rate: {}",
            moving.session
        );
        // The shell is on the way from the window's root to the line, so it is
        // drawn on each of the line's frames, the sidebar and the strip with it
        // (`app.md` §5, "The ring turns with the window's tick", says why it
        // stays there).
        assert!(
            (u64::from(hz)..=u64::from(hz) + 14).contains(&moving.shell),
            "the shell is drawn once with each of the line's frames and the tick's: {}",
            moving.shell
        );
        // About 2 ms a frame on a debug build, on a Mac or CI's runner; five
        // times that on average is the line gone wrong, not a busy machine.
        // One frame alone can wait on a shared runner (11 ms once on CI's,
        // with 3 ms the mean), so the worst is held to a stall, not to jank.
        let draws = moving.draws.max(1);
        assert!(
            moving.spent / draws < Duration::from_millis(10),
            "a frame of the line, on average: {:?}",
            moving.spent / draws
        );
        assert!(
            moving.worst < Duration::from_millis(50),
            "a frame of the line: {:?}",
            moving.worst
        );
    }

    // Behind another window: the still line, no frames; the tick still draws.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(false, cx)));
    render(&mut cx, handle);
    assert_eq!(
        line(&mut cx, handle, &shell).0,
        Look::Still,
        "behind another window"
    );
    let asked = asked_after(&mut cx, handle);
    assert_eq!(asked, 0, "behind another window, no frame is asked for");
    let tick = cost(&mut cx, handle, &ws, &shell, 120, 120);
    eprintln!(
        "the tick alone, a second: line {} renders, shell {}, session {}; {} draws, {:?} in all, worst {:?}",
        tick.line, tick.shell, tick.session, tick.draws, tick.spent, tick.worst
    );
    assert!(tick.draws <= 14, "only the tick draws: {}", tick.draws);

    // A question: still, full width, no frames, the tick still ticking.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(vec![approval(9, "c2")], cx)));
    render(&mut cx, handle);
    assert_eq!(line(&mut cx, handle, &shell).0, Look::Waiting);
    let asked = asked_after(&mut cx, handle);
    assert_eq!(asked, 0, "a question asks for no frame");

    // A failure on a moving clock: red, and one wake-up set for its end.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(
                vec![
                    AgentEvent::Error {
                        message: "boom".to_string(),
                        source: AgentErrorSource::Run,
                    },
                    AgentEvent::TurnIdle,
                ],
                cx,
            );
        });
    });
    render(&mut cx, handle);
    assert_eq!(line(&mut cx, handle, &shell).0, Look::Failed);
    let goes_out = cx.update(|cx| ws.read(cx).ticker().goes_out_at());
    assert!(goes_out.is_some());
    assert_eq!(
        cx.update(|cx| shell.read(cx).views().run_line().read(cx).wakes_at()),
        goes_out,
        "one wake-up, at the failure's end"
    );
    let asked = asked_after(&mut cx, handle);
    assert_eq!(asked, 0, "a failure asks for no frame");
}

/// What the critter on the line drew last, and where its box is.
fn mark(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    shell: &Entity<Shell>,
) -> Option<lulu_app::views::live_mark::Shown> {
    render(cx, handle);
    cx.update(|cx| shell.read(cx).views().live_mark().read(cx).shown().cloned())
}

/// One frame of a display at 120 Hz, as the window asks for it.
fn frame(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.advance_clock(Duration::from_millis(8));
    cx.settle();
    cx.update_window(handle.into(), |_, window, cx| {
        window.simulate_next_frame(cx)
    })
    .unwrap();
    cx.settle();
}

/// Feed `events` to the session and say which scene the critter plays.
fn scene_after(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
    shell: &Entity<Shell>,
    events: Vec<AgentEvent>,
) -> Scene {
    cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(events, cx)));
    mark(cx, handle, shell).expect("a turn runs").pose.scene
}

fn calling(verb: Option<&str>) -> Vec<AgentEvent> {
    vec![AgentEvent::ToolCalling {
        verb: verb.map(str::to_string),
    }]
}

/// The critter on the running line is 44 px wide in a box of the scene's
/// size, with the word and the time centred on it; each phase of the turn
/// plays its own scene, and a call plays the tool of its verb.
pub(crate) fn the_live_mark_is_the_critter_and_each_phase_plays_its_scene(
    mut cx: HeadlessAppContext,
) {
    let (handle, ws, shell) = window(&mut cx, 1440., false, crowded());
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    assert!(
        mark(&mut cx, handle, &shell).is_none(),
        "no turn, no critter"
    );
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.begin_turn("how does the progress bar decide red?", cx);
        });
    });
    let shown = mark(&mut cx, handle, &shell).expect("the turn begins reading");
    assert_eq!(shown.pose.scene, Scene::Reading);
    assert!(
        shown.moving,
        "in front of the active window, on a moving clock"
    );

    // The box: the scene's stage, 53.4 by 40.9 px, round a critter 44 px
    // wide; the word and the time are centred on the critter's middle.
    let (slot, line) = cx
        .update_window(handle.into(), |_, window, _| {
            (
                window.find("live-mark").bounds(),
                window.find("liveline").bounds(),
            )
        })
        .unwrap();
    let (width, height) = scene::stage_px();
    assert!((slot.size.width.as_f32() - width).abs() < 0.5, "{slot:?}");
    assert!((slot.size.height.as_f32() - height).abs() < 0.5, "{slot:?}");
    let critter = slot.size.width.as_f32() * scene::MARK_UNITS / scene::STAGE[2];
    assert!(
        (critter - 44.).abs() < 0.5,
        "the critter is 44 px wide: {critter}"
    );
    let middle = slot.origin.y.as_f32() + scene::middle();
    assert!(
        (middle - line.center().y.as_f32()).abs() < 0.5,
        "centred on the critter: {middle} in {line:?}"
    );
    assert!(
        line.size.height.as_f32() > 44.,
        "the line grew for the scene: {line:?}"
    );

    // Each phase picks its scene.
    let mut run = |events| scene_after(&mut cx, handle, &ws, &shell, events);
    assert_eq!(
        run(vec![thought("The reducer folds events.")]),
        Scene::Thinking
    );
    assert_eq!(
        run(vec![text(" ")]),
        Scene::Working,
        "nothing names the phase"
    );
    assert_eq!(
        run(vec![text("It folds them into blocks.")]),
        Scene::Writing
    );
    assert_eq!(
        run(calling(Some("Search"))),
        Scene::Calling(Tool::Search),
        "a call for a search"
    );
    assert_eq!(run(calling(Some("Fetch"))), Scene::Calling(Tool::Fetch));
    assert_eq!(run(calling(Some("Create"))), Scene::Calling(Tool::Edit));
    assert_eq!(run(calling(Some("Read"))), Scene::Calling(Tool::Read));
    assert_eq!(run(calling(Some("Run"))), Scene::Calling(Tool::Run));
    assert_eq!(
        run(calling(None)),
        Scene::Calling(Tool::Run),
        "a call that says no verb takes the wrench"
    );
    assert_eq!(run(vec![read("c1", "a.rs")]), Scene::Running);
    assert_eq!(run(vec![read_end("c1", 20)]), Scene::Reading);
    assert_eq!(run(vec![AgentEvent::Compacting]), Scene::Compacting);
    assert_eq!(
        run(vec![AgentEvent::HookRunning {
            label: Some("Formatting".to_string()),
        }]),
        Scene::Hook,
        "whatever the plugin calls it"
    );

    // A call with another verb begins its own scene again: the word, and so
    // its age, is the same `Calling`, but the pencil does not come up in a
    // hand that held a page half way through its loop.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(vec![AgentEvent::HookRunning { label: None }], cx);
        });
    });
    scene_after(&mut cx, handle, &ws, &shell, calling(Some("Read")));
    std::thread::sleep(Duration::from_millis(400));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(calling(Some("Read")), cx)));
    let page = mark(&mut cx, handle, &shell).unwrap().pose;
    assert!(page.at > 0.1, "the page's scene is {} of the way", page.at);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(calling(Some("Edit")), cx)));
    let pencil = mark(&mut cx, handle, &shell).unwrap().pose;
    assert_eq!(pencil.scene, Scene::Calling(Tool::Edit));
    assert!(
        pencil.at < 0.05,
        "the pencil's scene begins at its start: {}",
        pencil.at
    );
}

/// The critter moves with the clock, smoothly: the pose a frame draws is the
/// scene's at the phase's age, so two frames a moment apart are two poses.
/// With less motion asked for, on a held clock, behind another window and
/// while a question waits it stands still, and no frame is asked for.
pub(crate) fn the_live_mark_moves_with_the_clock_and_stands_still_without_it(
    mut cx: HeadlessAppContext,
) {
    let (handle, ws, shell) = window(&mut cx, 1440., false, crowded());
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.begin_turn("how does the progress bar decide red?", cx);
        });
    });
    let first = mark(&mut cx, handle, &shell).unwrap();
    assert!(first.moving);
    std::thread::sleep(Duration::from_millis(200));
    frame(&mut cx, handle);
    let second = mark(&mut cx, handle, &shell).unwrap();
    assert!(second.moving);
    assert!(
        second.pose.at > first.pose.at,
        "the loop moved on: {} to {}",
        first.pose.at,
        second.pose.at
    );
    assert_ne!(
        first.pose.layers, second.pose.layers,
        "and so did the critter"
    );
    assert_eq!(
        second.pose,
        scene::at_position(Scene::Reading, second.pose.at),
        "a pose is the scene's at a time, nothing else"
    );

    // Less motion asked for: the scene's still frame, and no frame asked for.
    cx.update(|cx| cx.set_reduce_motion(true));
    let calm = mark(&mut cx, handle, &shell).unwrap();
    assert!(!calm.moving);
    assert_eq!(calm.pose, scene::pose(Scene::Reading, None));
    assert_eq!(asked_after(&mut cx, handle), 0, "no frame for the critter");
    std::thread::sleep(Duration::from_millis(200));
    frame(&mut cx, handle);
    assert_eq!(
        mark(&mut cx, handle, &shell).unwrap().pose,
        calm.pose,
        "it stays where it was"
    );
    // A call's tool is in the box on the still frame.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| ws.apply_events(calling(Some("Fetch")), cx));
    });
    let tool = mark(&mut cx, handle, &shell).unwrap();
    let names: Vec<_> = tool.pose.layers.iter().map(|layer| layer.name).collect();
    assert!(names.contains(&"tool:Fetch"), "{names:?}");
    assert_eq!(
        names
            .iter()
            .filter(|name| name.starts_with("tool:"))
            .count(),
        1
    );
    cx.update(|cx| cx.set_reduce_motion(false));
    assert!(
        mark(&mut cx, handle, &shell).unwrap().moving,
        "and moves again"
    );

    // The window behind another stands still too, and a question takes the
    // line's place and the critter with it.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(false, cx)));
    let behind = mark(&mut cx, handle, &shell).unwrap();
    assert!(!behind.moving, "behind another window");
    assert_eq!(asked_after(&mut cx, handle), 0);
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(vec![approval(9, "c2")], cx)));
    assert!(
        mark(&mut cx, handle, &shell).is_none(),
        "a question gives the line's place to its card"
    );
    assert!(
        !cx.update_window(handle.into(), |_, window, _| window
            .try_find("live-mark")
            .is_some())
            .unwrap(),
        "no box for the critter"
    );

    // A held clock: the still frame, whatever the window.
    let (handle, ws, shell) = window(&mut cx, 1440., true, Vec::new());
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("hold on", cx)));
    let held = mark(&mut cx, handle, &shell).unwrap();
    assert!(!held.moving, "a held clock");
    assert_eq!(held.pose, scene::pose(Scene::Reading, None));
    assert_eq!(asked_after(&mut cx, handle), 0);

    // On a held clock, where nothing else draws the session, a critter standing still is painted again when the session lays its
    // box out somewhere else without telling the view (a view inside the
    // session was notified, not the session): and not when it is laid out
    // where the critter was painted.
    let slot = cx.update(|cx| ws.read(cx).live_slot());
    let at = slot.peek().expect("the line is drawn");
    let mark_view = cx.update(|cx| shell.read(cx).views().live_mark().clone());
    // The view is told it has to paint again by a notify to it.
    let told = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let counter = told.clone();
    let _watch = cx.update(|cx| cx.observe(&mark_view, move |_, _| counter.set(counter.get() + 1)));
    cx.update(|cx| slot.place(at, cx));
    cx.settle();
    assert_eq!(told.get(), 0, "the same place: nothing to paint again");
    let mut moved = at;
    moved.origin.y += px(30.);
    cx.update(|cx| slot.place(moved, cx));
    cx.settle();
    render(&mut cx, handle);
    cx.settle();
    assert_eq!(told.get(), 1, "another place: the critter is painted again");
}
