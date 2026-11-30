//! The running line over the content (`docs/design/app.md` §7, §11): its
//! three boards on a held clock (a running turn's still line, a question
//! waiting with the pane open beside, a failed turn under Trace), where it
//! lies and how wide it is, and what it costs: it alone asks for frames, and
//! only while a turn runs in front of the active window on a moving clock.

use std::path::Path;
use std::time::{Duration, Instant};

use agent::{AgentErrorSource, AgentEvent};
use gpui_kit::component::{Root, TITLE_BAR_HEIGHT};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::views::run_line::{Look, HEIGHT};
use lulu_app::views::{Shell, Tab, View, Workspace};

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
) -> (WindowHandle<Root>, Entity<Workspace>, Entity<Shell>) {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    let folder = repo();
    let mut made = None;
    let handle = cx
        .open_window(size(px(width), px(900.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut ws = Workspace::new(None, None, facts, folder, window, cx);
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
    let look = cx.update(|cx| shell.read(cx).run_line().read(cx).shown());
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
    assert_eq!(
        cx.update(|cx| shell.read(cx).run_line().read(cx).wakes_at()),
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

/// Where the pane is the column (under 1280 px, or expanded), the line spans
/// it whole; beside it, it stops at the pane's edge; idle, it draws nothing.
pub(crate) fn the_line_spans_the_column(mut cx: HeadlessAppContext) {
    let (handle, ws, shell) = window(&mut cx, 1100., true, super::boards::sessions());
    render(&mut cx, handle);
    assert_eq!(line(&mut cx, handle, &shell).0, Look::Nothing, "idle");
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("a turn", cx)));
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_pane(Tab::Steps, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    let sidebar = cx.update(|cx| ws.read(cx).sidebar_width());
    let (look, bounds) = line(&mut cx, handle, &shell);
    assert_eq!(look, Look::Still);
    assert_over_the_rule(bounds, sidebar, 1100. - sidebar);
    assert_eq!(
        cx.update(|cx| ws.read(cx).column_width(1100.)),
        1100. - sidebar,
        "under 1280 px the pane is the column"
    );
    assert_eq!(
        cx.update(|cx| ws.read(cx).column_width(1440.))
            + cx.update(|cx| ws.read(cx).pane_shown_width(1440.)),
        1440. - sidebar,
        "beside, the pane's width is left out"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.set_pane_expanded(true, window, cx));
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| ws.read(cx).column_width(1440.)),
        1440. - sidebar,
        "expanded, the pane is the column at any width"
    );
}

/// Draws while a turn runs, over `frames` frames of a display at `hz`: how
/// many times the line, the shell and the session were drawn, how many draws
/// the window made (one only when something asked: a notification or a
/// frame the line asked for), and the time they took.
struct Cost {
    line: u64,
    shell: u64,
    session: u64,
    draws: u32,
    spent: Duration,
    worst: Duration,
}

fn cost(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<Workspace>,
    shell: &Entity<Shell>,
    frames: u32,
    hz: u32,
) -> Cost {
    let asked = std::rc::Rc::new(std::cell::Cell::new(false));
    let line_entity = cx.update(|cx| shell.read(cx).run_line().clone());
    let watches = {
        let (a, b, c) = (asked.clone(), asked.clone(), asked.clone());
        cx.update(|cx| {
            vec![
                cx.observe(ws, move |_, _| a.set(true)),
                cx.observe(shell, move |_, _| b.set(true)),
                cx.observe(&line_entity, move |_, _| c.set(true)),
            ]
        })
    };
    let counts = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            (
                line_entity.read(cx).renders(),
                shell.read(cx).renders(),
                ws.read(cx).renders(),
            )
        })
    };
    let before = counts(cx);
    let step = Duration::from_secs(1) / hz;
    let (mut draws, mut spent, mut worst) = (0, Duration::ZERO, Duration::ZERO);
    for _ in 0..frames {
        cx.advance_clock(step);
        cx.settle();
        cx.update_window(handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx)
        })
        .unwrap();
        if asked.replace(false) {
            let began = Instant::now();
            cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let took = began.elapsed();
            draws += 1;
            spent += took;
            worst = worst.max(took);
        }
    }
    drop(watches);
    let after = counts(cx);
    Cost {
        line: after.0 - before.0,
        shell: after.1 - before.1,
        session: after.2 - before.2,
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
        cx.update(|cx| ws.read(cx).is_looking()),
        "in front of the active window"
    );
    assert_eq!(line(&mut cx, handle, &shell).0, Look::Band);
    assert_eq!(
        asked_after(&mut cx, handle),
        1,
        "running in front of the active window, the line asks for the next frame"
    );

    for hz in [60, 120] {
        let moving = cost(&mut cx, handle, &ws, &shell, hz, hz);
        eprintln!(
            "the running line at {hz} Hz, a second: line {} renders, shell {}, session {}; {} draws, {:?} in all, worst {:?}",
            moving.line, moving.shell, moving.session, moving.draws, moving.spent, moving.worst
        );
        assert!(
            moving.line + 2 >= u64::from(hz),
            "the line is drawn at the display's rate: {}",
            moving.line
        );
        assert!(
            moving.session <= 14,
            "the session is drawn at the tick, never at the frame rate: {}",
            moving.session
        );
        // The shell is on the way from the window's root to the line, so it is
        // drawn on each of the line's frames, the sidebar and the strip with it
        // (`app-trace-proposal.md` §10 says why it stays there).
        assert!(
            moving.shell >= u64::from(hz),
            "the shell is drawn with the line: {}",
            moving.shell
        );
        assert!(
            moving.worst < Duration::from_millis(25),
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
    let goes_out = cx.update(|cx| ws.read(cx).signal_goes_out_at());
    assert!(goes_out.is_some());
    assert_eq!(
        cx.update(|cx| shell.read(cx).run_line().read(cx).wakes_at()),
        goes_out,
        "one wake-up, at the failure's end"
    );
    let asked = asked_after(&mut cx, handle);
    assert_eq!(asked, 0, "a failure asks for no frame");
}
