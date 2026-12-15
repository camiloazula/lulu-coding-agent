//! The shell card (`app.md` §9.18): the `!cmd` runs that ask whether to be
//! saved into the conversation. A row for each run with its size and `open
//! in the pane`, the tail of the output of the latest one, and Save into the
//! conversation (primary) or Skip. The tail is shown whether or not the run's
//! row is in the conversation yet: a printed step is one row without its
//! output in the app, so the card is where the output is in front of the
//! choice (unlike the TUI, whose printed row shows the output in full).

use agent::present;
use agent::shell::{tail, Runs, ShellRun, GOES_WITH};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::card_button::pill;
use crate::icons::Glyph;
use crate::theme::{TextRole, Tokens, Type as _};
use crate::views::{SessionView, StepKey};

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn card(
    runs: &Runs,
    t: &Tokens,
    mono: &SharedString,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let t = *t;
    let output = runs
        .asking()
        .last()
        .map(ShellRun::output)
        .unwrap_or_default();
    let shown = tail(&output);
    let output = (shown.more.is_some() || !shown.rows.is_empty()).then(|| {
        v_flex()
            .id("shell-output")
            .test_support()
            .code(TextRole::Ui, &t, mono.clone())
            .text_color(t.hint)
            .children(
                shown
                    .more
                    .map(|more| div().child(format!("… {more} more lines"))),
            )
            .children(shown.rows.iter().enumerate().map(|(at, row)| {
                div()
                    .id(("shell-output-row", at))
                    .test_support()
                    .aria_label((*row).to_string())
                    .child((*row).to_string())
            }))
    });
    v_flex()
        .id("shell-card")
        .test_support()
        .gap(px(10.))
        .aria_label("Shell")
        .px(px(14.))
        .py(px(12.))
        .bg(t.surface)
        .border_1()
        .border_color(t.line)
        .rounded(px(10.))
        .slot(TextRole::Ui, &t)
        .text_color(t.text)
        .child(
            h_flex()
                .items_baseline()
                .justify_between()
                .gap(px(12.))
                .child(div().strong().child("Shell"))
                .child(
                    div()
                        .slot(TextRole::Meta, &t)
                        .text_color(t.hint)
                        .child(GOES_WITH),
                ),
        )
        .children(
            runs.asking()
                .iter()
                .enumerate()
                .map(|(at, run)| row(at, run, &t, mono, cx)),
        )
        .children(output)
        .child(
            h_flex()
                .gap(px(8.))
                .child(pill(
                    "save-shell",
                    "Save into the conversation",
                    true,
                    &t,
                    cx.listener(|session_view, _, _, cx| session_view.save_shell(cx)),
                ))
                .child(pill(
                    "skip-shell",
                    "Skip",
                    false,
                    &t,
                    cx.listener(|session_view, _, _, cx| session_view.skip_shell(cx)),
                )),
        )
        .into_any_element()
}

/// One run: its icon, the command, and how much it printed.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn row(
    at: usize,
    run: &ShellRun,
    t: &Tokens,
    mono: &SharedString,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let t = *t;
    let glyph = if run.failed() {
        Glyph::Failed
    } else {
        Glyph::Done
    };
    h_flex()
        .id(("shell-run", at))
        .test_support()
        .items_center()
        .aria_label(run.command().to_string())
        .aria_value(run.size())
        .gap(px(10.))
        .code(TextRole::Ui, &t, mono.clone())
        .child(glyph.icon(&t))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.muted)
                .child(run.command().replace('\n', " ")),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(4.))
                .text_color(t.hint)
                .child(run.size())
                .child(present::FACT_SEPARATOR.trim().to_string())
                // The pane opens the run's step once its row is in the
                // conversation; one that waited out a turn is not there yet.
                .child(if run.printed {
                    div()
                        .id(("open-run", at))
                        .test_support()
                        .cursor_pointer()
                        .aria_label("Open the run in the pane")
                        .hover(move |link| link.text_color(t.text))
                        .on_click({
                            // The run's own step: its id is no other step's.
                            let id = run.block.call_id().unwrap_or_default().to_string();
                            cx.listener(move |session_view, _, window, cx| {
                                let key = session_view.transcript.steps().into_iter().find_map(
                                    |(key, _)| match key {
                                        StepKey::Call(call) if call.id == id => {
                                            Some(StepKey::Call(call))
                                        }
                                        _ => None,
                                    },
                                );
                                if let Some(key) = key {
                                    session_view.open_step(key, window, cx);
                                }
                            })
                        })
                        .child("open in the pane")
                        .into_any_element()
                } else {
                    div().child("open in the pane").into_any_element()
                }),
        )
        .into_any_element()
}
