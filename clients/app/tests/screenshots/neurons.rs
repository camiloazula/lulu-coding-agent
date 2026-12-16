//! The neurons under an empty session (`docs/design/app.md` §9.16): they lie
//! under the session only while it is empty, they move on a moving clock in
//! front of the active window and draw only themselves and the shell when
//! they do, a key typed lights a cell, and a held clock or a window behind
//! another holds them still. The boards are the empty session's
//! (`sessions::empty_board`).

use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::views::neurons::FRAME;
use lulu_app::views::{SessionView, Shell};

use super::boards::repo;
use crate::Settle as _;

/// A window over one empty session, its clock held still or not.
fn window(
    cx: &mut HeadlessAppContext,
    still: bool,
) -> (WindowHandle<Root>, Entity<SessionView>, Entity<Shell>) {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    let folder = repo();
    let mut made = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut session_view = SessionView::new(None, None, facts, folder, window, cx);
                if still {
                    session_view.hold_clock_still();
                }
                session_view
            });
            let shell = Shell::over(workspace.clone(), window, cx);
            if still {
                shell.update(cx, |shell, _| shell.hold_clock_still());
            }
            made = Some((workspace, shell.clone()));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (session_view, shell) = made.unwrap();
    (handle, session_view, shell)
}

fn render(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.settle();
}

/// How many times the neurons, the shell and the session were drawn.
/// How many times the light, the shell and the session have been drawn, and
/// the resting cells drawn and built.
fn counts(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
    shell: &Entity<Shell>,
) -> [u64; 5] {
    cx.update(|cx| {
        let neurons = shell.read(cx).views().neurons().read(cx);
        let resting = neurons.resting().read(cx);
        [
            neurons.renders(),
            shell.read(cx).renders(),
            session_view.read(cx).renders(),
            resting.renders(),
            resting.builds(),
        ]
    })
}

/// `frames` of the field's frames, each drawn; the longest one took.
fn run(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, frames: u32) -> Duration {
    let mut worst = Duration::ZERO;
    for _ in 0..frames {
        let began = std::time::Instant::now();
        cx.advance_clock(FRAME + Duration::from_millis(1));
        cx.settle();
        cx.update_window(handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx)
        })
        .unwrap();
        cx.settle();
        worst = worst.max(began.elapsed());
    }
    worst
}

fn moving(cx: &mut HeadlessAppContext, shell: &Entity<Shell>) -> bool {
    cx.update(|cx| shell.read(cx).views().neurons().read(cx).is_moving())
}

fn lit(cx: &mut HeadlessAppContext, shell: &Entity<Shell>) -> usize {
    cx.update(|cx| {
        shell
            .read(cx)
            .views()
            .neurons()
            .read(cx)
            .field()
            .map_or(0, |field| {
                field.neurons.iter().filter(|n| n.lit > 0.).count()
            })
    })
}

/// In front of the active window on a moving clock the field moves, a frame
/// at a time, drawing itself and the shell and never the session; behind
/// another window it stands still and asks for nothing.
pub(crate) fn the_neurons_move_alone(mut cx: HeadlessAppContext) {
    let (handle, session_view, shell) = window(&mut cx, false);
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    render(&mut cx, handle);
    assert!(
        moving(&mut cx, &shell),
        "empty, in front, on a moving clock"
    );
    let before = counts(&mut cx, &session_view, &shell);
    let worst = run(&mut cx, handle, 30);
    let after = counts(&mut cx, &session_view, &shell);
    let [neurons, shell_drawn, session, resting, builds] =
        [0, 1, 2, 3, 4].map(|at| after[at] - before[at]);
    eprintln!(
        "the neurons, 30 frames: neurons {neurons} renders, shell {shell_drawn}, session {session}, resting cells drawn {resting} and built {builds}; worst frame {worst:?}"
    );
    let clock = cx.update(|cx| {
        shell
            .read(cx)
            .views()
            .neurons()
            .read(cx)
            .field()
            .map_or(0., |field| field.clock)
    });
    assert!(clock > 0.5, "the field moved on with the clock: {clock}");
    // What a frame costs is counted, not timed: the light is drawn each
    // frame, the resting cells come from their cache but when a depth has
    // drifted a quarter pixel (5 times in this second; the clock is the
    // test's, so always 5), and are never built again for the same size.
    assert!(neurons >= 28, "the field is drawn each frame: {neurons}");
    assert!(
        resting <= 10,
        "the resting cells come from their cache: drawn {resting} times in 30 frames"
    );
    assert_eq!(builds, 0, "and are built once for a size");
    // About 6 ms at worst on a debug build and 12 ms under coverage; a time
    // past this is a frame gone badly wrong, not a busy machine.
    assert!(
        worst < Duration::from_millis(25),
        "a frame of the field: {worst:?}"
    );
    assert!(
        shell_drawn >= neurons && shell_drawn <= neurons + 2,
        "the shell, on the way to the field, with each: {shell_drawn}"
    );
    // A second of frames: the session is drawn only by its own caret's
    // blink, never by the field.
    assert!(
        session <= 3,
        "the session is not drawn by the field: {session}"
    );

    // A key typed in the composer lights a cell.
    let quiet = cx.update(|cx| {
        shell
            .read(cx)
            .views()
            .neurons()
            .read(cx)
            .field()
            .map(|field| field.neurons.iter().map(|n| n.lit).collect::<Vec<_>>())
    });
    cx.update_window(handle.into(), |_, window, cx| window.input("h", cx))
        .unwrap();
    cx.settle();
    let typed = cx.update(|cx| {
        shell
            .read(cx)
            .views()
            .neurons()
            .read(cx)
            .field()
            .map(|field| field.neurons.iter().map(|n| n.lit).collect::<Vec<_>>())
    });
    let (quiet, typed) = (quiet.unwrap(), typed.unwrap());
    assert!(
        quiet.iter().zip(&typed).any(|(was, now)| now > was),
        "a key typed lights a cell"
    );

    // Behind another window: still, and no frame comes.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(false, cx)));
    render(&mut cx, handle);
    assert!(!moving(&mut cx, &shell), "behind another window");
    let before = counts(&mut cx, &session_view, &shell);
    run(&mut cx, handle, 10);
    let after = counts(&mut cx, &session_view, &shell);
    assert_eq!(before[0], after[0], "the field is not drawn again");
}

/// The field lies under the session only while it is empty: the first message
/// takes it away, and its frames stop.
pub(crate) fn the_neurons_go_with_the_first_message(mut cx: HeadlessAppContext) {
    let (handle, session_view, shell) = window(&mut cx, false);
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    render(&mut cx, handle);
    assert!(moving(&mut cx, &shell));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.begin_turn("hello", cx));
    });
    render(&mut cx, handle);
    run(&mut cx, handle, 2);
    assert!(
        !moving(&mut cx, &shell),
        "a session with a turn has no field"
    );
    assert!(
        !cx.update(|cx| shell.read(cx).views().neurons().read(cx).is_running()),
        "its frames stopped"
    );
}

/// On a held clock the field stands still with every sixth cell lit, the
/// same on every run: what the boards show.
pub(crate) fn a_held_clock_holds_the_neurons_still(mut cx: HeadlessAppContext) {
    let (handle, _ws, shell) = window(&mut cx, true);
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    render(&mut cx, handle);
    assert!(!moving(&mut cx, &shell));
    let count = cx.update(|cx| {
        shell
            .read(cx)
            .views()
            .neurons()
            .read(cx)
            .field()
            .map_or(0, |field| field.neurons.len())
    });
    assert!(count > 0, "the field was built for the window");
    assert_eq!(lit(&mut cx, &shell), count.div_ceil(6));
}
