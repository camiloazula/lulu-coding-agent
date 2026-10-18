//! The shell card (`app.md` §9.18): the `!cmd` runs that ask whether to be
//! saved into the conversation. A row for each run with its size and `open
//! in the pane`, the tail of the output of the latest one the conversation
//! does not hold yet, and Save into the conversation (primary) or Skip.

use agent::present;
use agent::shell::{tail, Run, Runs, GOES_WITH};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::{
    div, px, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use super::button::pill;
use crate::theme::Tokens;
use crate::views::{StepKey, Workspace};

pub(super) fn card(
    runs: &Runs,
    t: &Tokens,
    mono: &SharedString,
    sans: &SharedString,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = *t;
    let output = runs.unprinted().map(Run::output).unwrap_or_default();
    let shown = tail(&output);
    let output = (shown.more.is_some() || !shown.rows.is_empty()).then(|| {
        v_flex()
            .id("shell-output")
            .test_support()
            .font_family(mono.clone())
            .text_size(px(12.5))
            .text_color(t.hint)
            .children(
                shown
                    .more
                    .map(|more| div().child(format!("… {more} more lines"))),
            )
            .children(shown.rows.iter().map(|row| div().child((*row).to_string())))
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
        .font_family(sans.clone())
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(t.text)
        .child(
            h_flex()
                .items_baseline()
                .justify_between()
                .gap(px(12.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Shell"))
                .child(div().text_size(px(12.)).text_color(t.hint).child(GOES_WITH)),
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
                    cx.listener(|ws, _, _, cx| ws.save_shell(cx)),
                ))
                .child(pill(
                    "skip-shell",
                    "Skip",
                    false,
                    &t,
                    cx.listener(|ws, _, _, cx| ws.skip_shell(cx)),
                )),
        )
        .into_any_element()
}

/// One run: its icon, the command, and how much it printed.
fn row(
    at: usize,
    run: &Run,
    t: &Tokens,
    mono: &SharedString,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = *t;
    let (icon, colour) = if run.failed() {
        (IconName::CircleX, t.err)
    } else {
        (IconName::CircleCheck, t.ok)
    };
    h_flex()
        .id(("shell-run", at))
        .test_support()
        .items_center()
        .aria_label(run.command().to_string())
        .aria_value(run.size())
        .gap(px(10.))
        .font_family(mono.clone())
        .text_size(px(12.5))
        .child(Icon::new(icon).small().text_color(colour))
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
                        .on_click(cx.listener(|ws, _, window, cx| {
                            ws.open_step(StepKey::Call("local-command".to_string()), window, cx);
                        }))
                        .child("open in the pane")
                        .into_any_element()
                } else {
                    div().child("open in the pane").into_any_element()
                }),
        )
        .into_any_element()
}
