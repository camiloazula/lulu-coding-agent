//! The Changes tab (`app.md` §14): a row per file the session's tools wrote
//! (`M`, `A` or `D`, the path, `+N −M`), the chosen file's diff against its
//! base through the transcript's diff block, and under it Open in editor,
//! Revert file (it asks) and Commit N files….

use std::rc::Rc;

use agent::capabilities_core::ChangeKind;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::actions::Queued;
use super::widgets::{button, Look};
use super::Compared;
use crate::review::ChangeRow;
use crate::theme::{highlight_theme, mono, Tokens};
use crate::views::transcript::{render_diff, DiffBlock};
use crate::views::Workspace;

use agent::turn::diff::Extent;

/// The tab's body.
pub(super) fn tab(
    ws: &mut Workspace,
    _window: &mut Window,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let rows = ws.pane.rows.clone();
    if rows.is_empty() {
        return super::empty(
            "No files changed. The files this session's tools write or edit are listed here.",
            t,
        );
    }
    let chosen = ws.pane.chosen.clone();
    let mono = mono(cx);
    let list = v_flex()
        .id("changes")
        .test_support()
        .gap(px(2.))
        .mb(px(12.))
        .children(rows.iter().enumerate().map(|(ix, row)| {
            file_row(ix, row, chosen.as_deref() == Some(row.path.as_str()), t, cx)
        }));

    let diff = ws.pane.compared.as_ref().map(|compared| {
        let block = drawn(compared, t, cx);
        render_diff("pane-diff", &block, t, &mono, |_, _, _| {})
    });
    let kind = chosen
        .as_ref()
        .and_then(|path| rows.iter().find(|row| &row.path == path))
        .map(|row| row.kind);
    let actions = actions(ws, kind, rows.len(), t, cx);

    div()
        .flex_1()
        .min_h_0()
        .child(
            div()
                .id("pane-body")
                .test_support()
                .size_full()
                .overflow_y_scroll()
                .px(px(16.))
                .py(px(14.))
                .child(list)
                .children(diff)
                .child(actions),
        )
        .into_any_element()
}

/// One file: its letter in its colour, its path, its counts.
fn file_row(
    ix: usize,
    row: &ChangeRow,
    current: bool,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = *t;
    let colour = match row.kind {
        ChangeKind::Modified => t.warn,
        ChangeKind::Added => t.ok,
        ChangeKind::Deleted => t.err,
    };
    let path = row.path.clone();
    h_flex()
        .id(("change", ix))
        .test_support()
        .aria_label(row.path.clone())
        .aria_value(format!("{} {}", row.letter, row.counts()))
        .aria_expanded(current)
        .items_center()
        .gap(px(10.))
        .px(px(8.))
        .py(px(5.))
        .rounded(px(4.))
        .cursor_pointer()
        .font_family(mono(cx))
        .text_size(px(12.5))
        .hover(move |row| row.bg(t.raised))
        .when(current, |row| row.bg(t.raised))
        .on_click(cx.listener(move |ws, _, _, cx| ws.choose_file(&path, cx)))
        .child(
            div()
                .w(px(12.))
                .flex_none()
                .font_weight(FontWeight::BOLD)
                .text_color(colour)
                .child(row.letter.to_string()),
        )
        .child(div().flex_1().min_w_0().truncate().child(row.path.clone()))
        .child(
            h_flex()
                .flex_none()
                .gap(px(6.))
                .text_color(t.hint)
                .child(div().text_color(t.ok).child(format!("+{}", row.added)))
                .when(row.kind != ChangeKind::Added, |counts| {
                    counts.child(div().text_color(t.err).child(format!("−{}", row.removed)))
                }),
        )
        .into_any_element()
}

/// The chosen file's diff for the theme in force, built once.
fn drawn(compared: &Compared, t: &Tokens, cx: &Context<Workspace>) -> Rc<DiffBlock> {
    if let Some((dark, block)) = &*compared.drawn.borrow() {
        if *dark == t.dark {
            return block.clone();
        }
    }
    let block = Rc::new(DiffBlock::build(
        &compared.change,
        Extent::Whole,
        &highlight_theme(cx),
        t,
    ));
    *compared.drawn.borrow_mut() = Some((t.dark, block.clone()));
    block
}

/// Open in editor, Revert file and Commit N files…; or, once Revert is
/// pressed, the question.
fn actions(
    ws: &Workspace,
    kind: Option<ChangeKind>,
    count: usize,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = *t;
    let busy = ws.pane_run_blocked();
    // A revert or a commit asked during a turn says so on its button.
    let queued = ws.pane.queued.as_ref();
    let revert_label = if queued.is_some_and(Queued::is_revert) {
        "Revert queued"
    } else {
        "Revert file"
    };
    let commit_label = if queued.is_some_and(|queued| !queued.is_revert()) {
        "Commit queued".to_string()
    } else {
        format!("Commit {count} file{}…", if count == 1 { "" } else { "s" })
    };
    if let Some(path) = &ws.pane.asking {
        let created = kind == Some(ChangeKind::Added);
        let discards = ws
            .pane
            .compared
            .as_ref()
            .and_then(|compared| crate::review::discards(compared.outside));
        let words = if created {
            format!("Remove {path}? The session created it.")
        } else {
            format!("Put {path} back to what the session first saw?")
        };
        return v_flex()
            .id("revert-ask")
            .test_support()
            .gap(px(10.))
            .pt(px(12.))
            .child(div().text_color(t.text).child(words))
            .children(discards.map(|words| {
                div()
                    .id("revert-discards")
                    .test_support()
                    .text_color(t.warn)
                    .child(words)
            }))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(button(
                        "revert-confirm",
                        if created {
                            "Remove file"
                        } else {
                            "Revert file"
                        },
                        Look::Danger,
                        true,
                        &t,
                        cx.listener(|ws, _, _, cx| ws.revert_asked(cx)),
                    ))
                    .child(button(
                        "revert-cancel",
                        "Cancel",
                        Look::Plain,
                        true,
                        &t,
                        cx.listener(|ws, _, _, cx| {
                            ws.pane.asking = None;
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element();
    }
    let has_file = kind.is_some();
    let can_open = has_file && kind != Some(ChangeKind::Deleted);
    h_flex()
        .id("changes-actions")
        .test_support()
        .gap(px(8.))
        .pt(px(12.))
        .child(button(
            "open-in-editor",
            "Open in editor",
            Look::Plain,
            can_open,
            &t,
            cx.listener(|ws, _, _, cx| ws.open_chosen(cx)),
        ))
        .child(button(
            "revert-file",
            revert_label,
            Look::Plain,
            has_file && !busy,
            &t,
            cx.listener(|ws, _, _, cx| ws.ask_revert(cx)),
        ))
        .child(div().flex_1())
        .child(button(
            "commit",
            commit_label,
            Look::Primary,
            !busy,
            &t,
            cx.listener(|ws, _, window, cx| ws.open_commit(window, cx)),
        ))
        .into_any_element()
}
