//! The Markdown board (`docs/design/app.md` §9.8, §11): one answer with every
//! element once, drawn in the app's own scale, and the check that the
//! transcript's column and the composer share one measure (§7).

use crate::Settle as _;
use std::path::Path;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, HeadlessAppContext, WindowHandle};
use lulu_app::views::Workspace;

use super::boards::{capture, done, play, read, read_end, repo, rows_of, text, wait, Beat};

/// What the model answers: a heading of each size and the elements between
/// them, each once. The first paragraph wraps around two inline code spans,
/// one of them a file of the workspace (so a link); `####` draws as `###`.
pub(crate) const ANSWER: &str = "# How a call crosses the bridge\n\n\
The bridge hands a call to the runtime as a future and waits on a oneshot, so the window never blocks. Events come back over a `futures` channel and nothing touches an `Entity` off the window's thread, which keeps the runtime free of the window; the one file that builds the channel is `clients/cli/src/tui/mod.rs`, and a long line wraps.\n\n\
## The hand-over\n\n\
```rust\nlet sent = link.bridge.run(async move { op_tx.send(op).await });\n```\n\n\
### What it guarantees\n\n\
- A call is **never dropped** while the runtime lives.\n\
\x20\x20- The window waits on a oneshot.\n\
\x20\x20\x20\x20- A closed window drops the oneshot.\n\
- Events keep their order.\n\n\
1. Send the op.\n\
2. Wait for the oneshot.\n\n\
#### And below that\n\n\
See [the design page](https://example.com/docs/bridge) for the rest.\n\n\
> A turn's rules live once, in the SDK; a frontend only shows them.\n\n\
---\n\n\
| Part | Owns |\n| --- | --- |\n| Bridge | the runtime |\n| Window | the entities |\n";

/// Open a window of `width` × `height` on the board's workspace and play the
/// first turn of `events` into it.
pub(crate) fn open(
    cx: &mut HeadlessAppContext,
    width: f32,
    height: f32,
    events: Vec<Beat>,
) -> (WindowHandle<Root>, gpui_kit::Entity<Workspace>) {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = lulu_app::facts::Facts::new(agent::Config::default(), Some(model));
    let folder = repo();
    let mut entity = None;
    let handle = cx
        .open_window(size(px(width), px(height)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut ws = Workspace::new(None, None, facts, folder, window, cx);
                ws.hold_clock_still();
                ws.set_sessions(super::boards::sessions(), Some("s-0".to_string()));
                ws
            });
            entity = Some(workspace.clone());
            let shell = lulu_app::views::Shell::over(workspace, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let ws = entity.unwrap();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.begin_turn("how does a call cross the bridge?", cx);
        });
    });
    play(cx, handle, &ws, events);
    (handle, ws)
}

/// The Markdown board: the answer above, finished.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let beats = vec![
        Beat::Events(vec![text(ANSWER)]),
        wait(9_400),
        Beat::Events(done(6_100, 412)),
    ];
    let (handle, ws) = open(&mut cx, 1100., 1000., beats);
    for _ in 0..2 {
        cx.settle();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    let count = cx.update(|cx| ws.read(cx).transcript.row_count());
    assert_eq!(rows_of(&mut cx, handle, "answer", count).len(), 1);
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-markdown", dark),
    );
}

/// The answer, a step, the live area and the composer's box start on the
/// same line, at every width of the window (§7); the live area and the
/// composer end on the same line, and the transcript's rows at the turn
/// rail's gutter before it. The transcript's column is not capped.
pub(crate) fn the_column_and_the_composer_share_a_measure(mut cx: HeadlessAppContext) {
    let mut answers = Vec::new();
    for width in [1100., 1800.] {
        let beats = vec![Beat::Events(vec![
            read("c1", "clients/cli/src/tui/mod.rs"),
            read_end("c1", 12),
            text("The answer is a paragraph long enough to fill the line it is on, and then it wraps, which it can only do at the column's edge when the column is as wide as the composer. "),
        ])];
        let (handle, ws) = open(&mut cx, width, 900., beats);
        // A queued message is a row of the live area; the turn is running.
        cx.update(|cx| ws.update(cx, |ws, cx| ws.queue_message("and then?".to_string(), cx)));
        for _ in 0..2 {
            cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
        let count = cx.update(|cx| ws.read(cx).transcript.row_count());
        let answer_at = rows_of(&mut cx, handle, "answer", count)[0];
        let step_at = rows_of(&mut cx, handle, "step", count)[0];
        let edges = cx
            .update_window(handle.into(), |_, window, _| {
                let edges = |bounds: gpui_kit::Bounds<gpui_kit::Pixels>| {
                    (
                        bounds.origin.x.as_f32(),
                        (bounds.origin.x + bounds.size.width).as_f32(),
                    )
                };
                (
                    edges(window.find("composer").bounds()),
                    edges(window.find(("answer", answer_at)).bounds()),
                    edges(window.find(("step", step_at)).bounds()),
                    edges(window.find("liveline").bounds()),
                    edges(window.find(("queued", 0usize)).bounds()),
                )
            })
            .unwrap();
        let (composer, answer, step, live, queued) = edges;
        // The transcript's rows end at the turn rail's gutter, the live area
        // where the composer does.
        let gutter =
            lulu_app::views::rail::Metrics::at(lulu_app::theme::TextSize::DEFAULT).gutter();
        let rows_end = composer.1 + 16. - gutter;
        // A step's row reaches 8 px past its content on each side, which is
        // where its hover tint is drawn.
        for (name, (left, right), reach, end) in [
            ("answer", answer, 0., rows_end),
            ("step", step, 8., rows_end),
            ("live line", live, 0., composer.1),
            ("queued row", queued, 0., composer.1),
        ] {
            assert!(
                (left + reach - composer.0).abs() < 0.5 && (right - reach - end).abs() < 0.5,
                "{name} spans {left}..{right} at {width} px, the composer {}..{}, the rows end at {end}",
                composer.0,
                composer.1
            );
        }
        answers.push(answer.1 - answer.0);
    }
    // The old cap was 880 px; at 1800 the window leaves the column 1508 (the
    // sidebar is 260 wide there and a rail of 72 at 1100), and the answer is
    // that less 16 px at its left and the turn rail's 66 px gutter at its
    // right: 946 px at 1100, 1426 at 1800.
    assert!(
        answers[0] > 900. && answers[1] > 1400.,
        "the column is as wide as the window leaves it: {answers:?}"
    );
}
