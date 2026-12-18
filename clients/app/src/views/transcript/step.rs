//! A step is one row (`app.md` §9.6): its state's icon, the verb bold, the
//! target muted, the meta hint on the right. A path in the target is a link
//! that opens the file in the editor, unless the call failed (the file may
//! not be there): then it is plain code and only copy is offered; hovering
//! the row shows open and copy;
//! three reads are one row that unfolds; an edit's chevron shows its diff
//! (§9.7); a failure's reasons sit under it behind a rule.

use agent::capabilities_core::{split_job_label, ToolIdentity};
use agent::model::LabelTarget;
use agent::present;
use agent::turn::job::JobLink;
use agent::turn::trace::CallRef;
use agent::turn::{steps, Block, ToolStatus, Verb};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, Div, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::button::{icon_button, open_in_editor};
use super::diff::{self, EditFacts};
use super::RowPaint;
use crate::conversation::target_words;
use crate::icons::{self, Chrome, Glyph};
use crate::theme::{TextRole, Tokens, Type as _};
use crate::views::pane::StepKey;

/// The icon of a step in `status`, painted in its token (§5).
fn state_icon(paint: &RowPaint, status: ToolStatus) -> AnyElement {
    let tokens = paint.tokens;
    match status {
        ToolStatus::Running => icons::ring(&tokens, paint.tick),
        ToolStatus::Done => Glyph::Done.element(&tokens),
        ToolStatus::Error => Glyph::Failed.element(&tokens),
        // Held by lulu: a notice, in the notice's muted token, never the cross.
        ToolStatus::Held(_) => Glyph::Notice.element(&tokens),
    }
}

/// The words on the right of a settled or running step: `+1 −1 · 12ms`,
/// `112 lines · 12ms`, `running 14s · output in the pane`.
fn meta_text(paint: &RowPaint, block: &Block, edit: Option<&EditFacts>) -> String {
    let Block::ToolCall {
        call_id,
        name,
        status,
        result,
        elapsed_ms,
        ..
    } = block
    else {
        return String::new();
    };
    if *status == ToolStatus::Running {
        let mut words = format!(
            "running {}",
            present::whole_seconds(paint.running.get(call_id).copied().unwrap_or_default() / 1_000)
        );
        // A `wait` streams its job's lines to the pane as a Run does its own.
        if Verb::of(name) == Some(Verb::Run)
            || ToolIdentity::parse(name) == Some(ToolIdentity::Wait)
        {
            words.push_str(present::FACT_SEPARATOR);
            words.push_str("output in the pane");
        }
        return words;
    }
    match edit {
        Some(edit) => present::with_meta(
            &counts(edit),
            &elapsed_ms.map(present::duration).unwrap_or_default(),
        ),
        None => steps::meta(name, *status, result.as_deref(), *elapsed_ms),
    }
}

/// `+1 −1`, or `+12` for a new file, which has nothing removed (the TUI's
/// words, `diff_counts`).
fn counts(edit: &EditFacts) -> String {
    if edit.created {
        format!("+{}", edit.added)
    } else {
        format!("+{} −{}", edit.added, edit.removed)
    }
}

/// The verb of a step: the call's own, except that a `write` over a file
/// that was there says `Edit`, as `edit` declares it and the TUI's row says.
fn verb_of(
    name: &str,
    label: &agent::ToolLabel,
    edit: Option<&EditFacts>,
    result: Option<&str>,
) -> String {
    let replaced = Verb::of(name) == Some(Verb::Create) && edit.is_some_and(|edit| !edit.created);
    if replaced {
        ToolIdentity::Edit.display().verb.into_owned()
    } else {
        // A write that changed nothing creates nothing.
        present::settled_verb(name, &label.verb, result)
    }
}

/// [`meta_text`], with an edit's added and removed lines in their tokens.
fn meta(paint: &RowPaint, block: &Block, edit: Option<&EditFacts>) -> AnyElement {
    let tokens = paint.tokens;
    let Some(edit) = edit else {
        return div()
            .text_color(tokens.hint)
            .child(meta_text(paint, block, None))
            .into_any_element();
    };
    let time = match block {
        Block::ToolCall { elapsed_ms, .. } => elapsed_ms.map(present::duration),
        _ => None,
    };
    h_flex()
        .gap(px(6.))
        .text_color(tokens.hint)
        .child(
            div()
                .text_color(tokens.ok)
                .child(format!("+{}", edit.added)),
        )
        .when(!edit.created, |row| {
            row.child(
                div()
                    .text_color(tokens.err)
                    .child(format!("−{}", edit.removed)),
            )
        })
        .children(time.map(|time| format!("{}{time}", present::FACT_SEPARATOR.trim_start())))
        .into_any_element()
}

/// Whether a path in a step's target is a link, and the hover offers to open
/// it: not after a failed call, whose file may not exist (a read of a missing
/// file), where a link would do nothing when pressed. Decided on the call's
/// status, never by looking at the disk while drawing.
fn path_opens(status: ToolStatus) -> bool {
    status != ToolStatus::Error
}

/// The target, with a path as a link: it opens the file in the pane. A path
/// of a failed call is plain code (see [`path_opens`]).
fn target(paint: &RowPaint, row_index: usize, block: &Block) -> AnyElement {
    let tokens = paint.tokens;
    let Block::ToolCall {
        label,
        name,
        status,
        ..
    } = block
    else {
        return div().into_any_element();
    };
    let words: SharedString = target_words(&label.target).into();
    let command = Verb::of(name) == Some(Verb::Run);
    // A `wait` or a `stop` that names its job: the words before the command
    // in the UI face, the command in code as a Run's.
    if let Some((lead, job)) = job_words(name, label) {
        return h_flex()
            .min_w_0()
            .child(div().flex_none().whitespace_nowrap().child(lead))
            .child(
                div()
                    .truncate()
                    .code(TextRole::Ui, &paint.tokens, paint.faces.mono.clone())
                    .child(job.to_string()),
            )
            .into_any_element();
    }
    match &label.target {
        LabelTarget::Path(path) if path_opens(*status) => {
            let (view, path) = (paint.view.clone(), path.clone());
            div()
                .id(("link", row_index))
                .test_support()
                .cursor_pointer()
                .code(TextRole::Ui, &paint.tokens, paint.faces.mono.clone())
                .truncate()
                .underline()
                .text_decoration_color(tokens.hint)
                .hover(move |link| link.text_color(tokens.text))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = view.update(cx, |session_view, cx| {
                        session_view.open_file(&path, None, window, cx);
                    });
                })
                .child(words)
                .into_any_element()
        }
        target => div()
            .truncate()
            .when(
                command || matches!(target, LabelTarget::Path(_)),
                |target| target.code(TextRole::Ui, &paint.tokens, paint.faces.mono.clone()),
            )
            .child(words)
            .into_any_element(),
    }
}

/// The words before the command, and the command, of a `wait` or a `stop`
/// that names the job it is about.
fn job_words<'a>(name: &str, label: &'a agent::ToolLabel) -> Option<(&'static str, &'a str)> {
    split_job_label(ToolIdentity::parse(name)?, label)
}

/// The small tag a `bash` step that started a background job wears after its
/// command (§9.6).
fn background_tag(paint: &RowPaint, row_index: usize) -> AnyElement {
    let tokens = paint.tokens;
    div()
        .id(("background-tag", row_index))
        .test_support()
        .flex_none()
        .ml(px(8.))
        .px(px(6.))
        .rounded(px(4.))
        .border_1()
        .border_color(tokens.line)
        .slot(TextRole::Meta, &tokens)
        .text_color(tokens.hint)
        .aria_label(present::BACKGROUND)
        .child(present::BACKGROUND)
        .into_any_element()
}

/// What a step's row offers under the pointer: the copy control's key, the
/// row's hover group, the target the controls act on, whether it is a path,
/// and whether that path opens (not one of a failed call).
struct HoverOn<'a> {
    key: SharedString,
    group: &'a SharedString,
    target: &'a str,
    path: bool,
    opens: bool,
}

/// What a row shows under the pointer, after its target: open in editor for
/// a path that `opens` (not one of a failed call), and a copy of the target
/// (the path, or a command, §15). Keys for them arrive with the keymap;
/// until then they are the pointer's.
fn hover_actions(paint: &RowPaint, row_index: usize, on: HoverOn<'_>) -> AnyElement {
    let HoverOn {
        key,
        group,
        target,
        path,
        opens,
    } = on;
    let tokens = paint.tokens;
    let (workspace, open_path) = (paint.workspace.clone(), target.to_string());
    h_flex()
        .flex_none()
        .gap(px(2.))
        .ml(px(6.))
        .when(path && opens, |actions| {
            actions.child(
                div()
                    .invisible()
                    .group_hover(group.clone(), gpui_kit::Styled::visible)
                    .child(icon_button(
                        ("open", row_index),
                        Chrome::OpenInEditor.icon(),
                        "Open in editor",
                        &tokens,
                        move |_, _, cx| {
                            cx.stop_propagation();
                            open_in_editor(&workspace, &open_path, cx);
                        },
                    )),
            )
        })
        .child(paint.copier().control(
            group.clone(),
            key,
            if path { "Copy path" } else { "Copy" },
            target.to_string(),
        ))
        .into_any_element()
}

/// The reasons under a failed step, or the output of your own `!cmd`: each
/// row behind a 2 px `line` rule (§5, `└`).
fn output_rows(paint: &RowPaint, row_index: usize, block: &Block) -> Option<AnyElement> {
    let tokens = paint.tokens;
    let Block::ToolCall {
        name,
        status,
        result,
        ..
    } = block
    else {
        return None;
    };
    let rows = steps::output(name, *status, result.as_deref());
    if rows.is_empty() {
        return None;
    }
    Some(
        v_flex()
            .id(("output", row_index))
            .test_support()
            .aria_value(
                rows.iter()
                    .map(|(text, _)| text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
            .ml(px(6.))
            .pl(px(14.))
            .border_l_2()
            .border_color(tokens.line)
            .text_color(tokens.hint)
            .children(rows.into_iter().map(|(text, error)| {
                div()
                    .text_color(if error { tokens.err } else { tokens.hint })
                    .child(if text.is_empty() {
                        " ".to_string()
                    } else {
                        text
                    })
            }))
            .into_any_element(),
    )
}

/// A single step's row, the call `call`, with its diff and its output under
/// it. `nested`: it sits inside an unfolded run of reads, one level in.
pub(super) fn step_row(
    paint: &RowPaint,
    row_index: usize,
    call: &CallRef,
    block: &Block,
    nested: bool,
) -> AnyElement {
    let tokens = paint.tokens;
    let turn = call.turn;
    let Block::ToolCall {
        call_id,
        name,
        label,
        status,
        result,
        ..
    } = block
    else {
        return div().into_any_element();
    };
    // The call a question is about says so, where its ring would turn.
    let waits =
        *status == ToolStatus::Running && paint.waiting.as_deref() == Some(call_id.as_str());
    let edit = (*status == ToolStatus::Done)
        .then(|| paint.edit(call, name, result.as_deref()))
        .flatten();
    let diff_open = edit.is_some() && paint.opened.diffs.contains(call);
    let verb = verb_of(name, label, edit.as_deref(), result.as_deref());
    let group: SharedString = format!("step-{row_index}").into();
    let path = matches!(label.target, LabelTarget::Path(_));
    let words = job_words(name, label).map_or_else(
        || target_words(&label.target),
        |(_, command)| command.to_string(),
    );
    let started = matches!(paint.frame.jobs.of(call), Some(JobLink::Started { .. }));
    let copy_key: SharedString = format!("copy-step-{turn}-{call_id}-{}", call.nth).into();
    let toggle = edit.is_some().then(|| {
        let call = call.clone();
        paint.act(move |state| state.toggle_diff(&call))
    });
    // A click on the row opens the step in the pane (§9.6); the chevron at
    // its end alone shows or hides the diff under it.
    let step_key = StepKey::Call(call.clone());
    let in_pane = paint.pane_shown.as_ref() == Some(&step_key);
    let row = h_flex()
        .id(("step", row_index))
        .test_support()
        .group(group.clone())
        .aria_label(format!("{verb} {}", target_words(&label.target)))
        .aria_value(if waits {
            present::WAITING_ON_YOU.to_string()
        } else {
            meta_text(paint, block, edit.as_deref())
        })
        .aria_expanded(in_pane)
        .items_center()
        .gap(px(10.))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(4.))
        .slot(TextRole::Ui, &paint.tokens)
        .when(nested, |row| row.ml(px(18.)))
        .hover(move |row| row.bg(tokens.raised))
        .when(in_pane, |row| row.bg(tokens.raised))
        .cursor_pointer()
        .on_click(paint.open_step(step_key))
        .child(div().w(px(14.)).flex_none().child(if waits {
            Glyph::Waiting.element(&tokens)
        } else {
            state_icon(paint, *status)
        }))
        .child(
            div()
                .min_w(px(64.))
                .flex_none()
                .strong()
                .text_color(tokens.text)
                .child(verb),
        )
        .child(target_cell(
            paint,
            row_index,
            block,
            started,
            HoverOn {
                key: copy_key,
                group: &group,
                target: &words,
                path,
                opens: path_opens(*status),
            },
        ))
        .child(meta_cell(paint, block, edit.as_deref(), waits))
        .when_some(toggle, |row, toggle| {
            row.child(diff_chevron(row_index, diff_open, &tokens, toggle))
        });
    let mut column = v_flex().gap(px(4.)).child(row);
    if diff_open {
        if let Some(edit) = &edit {
            let whole = paint.opened.whole_diffs.contains(call);
            let shown = edit.block(whole, &paint.faces.highlight, &tokens);
            let id = call.clone();
            column = column.child(diff::render(
                ("diff", row_index),
                &shown,
                &tokens,
                &paint.faces.mono,
                paint.act(move |state| state.open_whole_diff(&id)),
            ));
        }
    }
    if let Some(rows) = output_rows(paint, row_index, block) {
        column = column.child(rows);
    }
    column
        .when(nested, |column| column.pl(px(0.)))
        .into_any_element()
}

/// A step's target, muted: the path or command, the tag of a job the call
/// started, and what the row offers under the pointer.
fn target_cell(
    paint: &RowPaint,
    row_index: usize,
    block: &Block,
    started: bool,
    on: HoverOn<'_>,
) -> Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .text_color(paint.tokens.muted)
        .child(target(paint, row_index, block))
        .when(started, |row| row.child(background_tag(paint, row_index)))
        .when(!on.target.trim().is_empty(), |row| {
            row.child(hover_actions(paint, row_index, on))
        })
}

/// The meta at a step's row's end: that the call waits on you, where a
/// question waits on it, its own meta otherwise.
fn meta_cell(paint: &RowPaint, block: &Block, edit: Option<&EditFacts>, waits: bool) -> Div {
    div()
        .flex_none()
        .slot(TextRole::Meta, &paint.tokens)
        .child(if waits {
            div()
                .text_color(paint.tokens.warn)
                .child(present::WAITING_ON_YOU)
                .into_any_element()
        } else {
            meta(paint, block, edit)
        })
}

/// The chevron at the end of the row of a step that made an edit: it alone
/// shows or hides the diff under the row.
fn diff_chevron(
    row_index: usize,
    diff_open: bool,
    tokens: &Tokens,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let tokens = *tokens;
    div()
        .id(("diff-toggle", row_index))
        .test_support()
        .aria_label("Show the diff")
        .aria_expanded(diff_open)
        .flex_none()
        .rounded(px(4.))
        .hover(move |chevron| chevron.bg(tokens.raised))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            toggle(event, window, cx);
        })
        .child(Glyph::fold(diff_open).icon(&tokens))
        .into_any_element()
}

/// Three or more reads in a row, folded into one (§9.6): `✓ Read 3 files ▸
/// 31ms`; a click unfolds them.
pub(super) fn fold_row(
    paint: &RowPaint,
    row_index: usize,
    turn: usize,
    at: usize,
    members: &[Block],
) -> AnyElement {
    let tokens = paint.tokens;
    let open = paint.opened.folds.contains(&(turn, at));
    let verb = members.first().and_then(|first| match first {
        Block::ToolCall { label, name, .. } => Some((label.verb.clone(), Verb::of(name))),
        _ => None,
    });
    let (word, noun) = verb
        .map(|(word, kind)| {
            let noun = kind
                .and_then(Verb::fold_noun)
                .map_or("steps", |(_, many)| many);
            (word, format!("{} {noun}", members.len()))
        })
        .unwrap_or_default();
    let total: u64 = members
        .iter()
        .filter_map(|member| match member {
            Block::ToolCall { elapsed_ms, .. } => *elapsed_ms,
            _ => None,
        })
        .sum();
    h_flex()
        .id(("fold", row_index))
        .test_support()
        .aria_label(format!("{word} {noun}"))
        .aria_expanded(open)
        .cursor_pointer()
        .items_center()
        .gap(px(10.))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(4.))
        .slot(TextRole::Ui, &paint.tokens)
        .hover(move |row| row.bg(tokens.raised))
        .on_click(paint.act(move |state| state.toggle_fold(turn, at)))
        .child(
            div()
                .w(px(14.))
                .flex_none()
                .child(state_icon(paint, ToolStatus::Done)),
        )
        .child(
            div()
                .min_w(px(64.))
                .flex_none()
                .strong()
                .text_color(tokens.text)
                .child(word),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(tokens.muted)
                .child(noun),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(6.))
                .text_color(tokens.hint)
                .child(Glyph::fold(open).icon(&tokens))
                .child(present::duration(total)),
        )
        .into_any_element()
}

/// `◇ Thought for 3s ▸` in hint; while it streams, `◇ Thinking…` and its
/// last three rows (§9.5). A click reads all of it in the pane.
pub(super) fn thought_row(
    paint: &RowPaint,
    row_index: usize,
    turn: usize,
    at: usize,
    text: &str,
    elapsed_ms: Option<u64>,
) -> AnyElement {
    let tokens = paint.tokens;
    let key = StepKey::Block(turn, at);
    let in_pane = paint.pane_shown.as_ref() == Some(&key);
    let words = elapsed_ms.map_or_else(
        || "Thinking…".to_string(),
        |ms| format!("Thought for {}", present::duration(ms)),
    );
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let shown: &[&str] = if elapsed_ms.is_none() {
        &lines[lines.len().saturating_sub(3)..]
    } else {
        &[]
    };
    let group: SharedString = format!("thought-{row_index}").into();
    v_flex()
        .gap(px(4.))
        .child(
            h_flex()
                .id(("thought", row_index))
                .test_support()
                .group(group.clone())
                .aria_label(words.clone())
                .aria_expanded(in_pane)
                .cursor_pointer()
                .items_center()
                .gap(px(10.))
                .mx(px(-8.))
                .px(px(8.))
                .rounded(px(4.))
                .slot(TextRole::Ui, &paint.tokens)
                .text_color(tokens.hint)
                .hover(move |row| row.bg(tokens.raised))
                .when(in_pane, |row| row.bg(tokens.raised))
                .on_click(paint.open_step(key))
                .child(
                    div()
                        .w(px(14.))
                        .flex_none()
                        .child(Glyph::Reasoning.icon(&tokens)),
                )
                .child(words)
                .child(Glyph::Folded.icon(&tokens))
                .when(!text.trim().is_empty(), |row| {
                    row.child(paint.copier().control(
                        group.clone(),
                        format!("copy-thought-{turn}-{at}").into(),
                        "Copy the reasoning",
                        text.to_string(),
                    ))
                }),
        )
        .when(!shown.is_empty(), |column| {
            column.child(
                v_flex()
                    .ml(px(6.))
                    .pl(px(14.))
                    .border_l_2()
                    .border_color(tokens.line)
                    .slot(TextRole::Ui, &paint.tokens)
                    .text_color(tokens.hint)
                    .children(shown.iter().map(|line| div().child((*line).to_string()))),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `wait` that names its job sets the command in code after its `for`;
    /// a `stop` is the command alone; the label of a step that names no job,
    /// and any other tool's, is plain words.
    #[test]
    fn a_wait_or_a_stop_that_names_its_job_splits_its_command_from_its_words() {
        use agent::capabilities_core::job_label;
        let wait = job_label(ToolIdentity::Wait, "just verify");
        assert_eq!(job_words("wait", &wait), Some(("for ", "just verify")));
        let stop = job_label(ToolIdentity::Stop, "just verify");
        assert_eq!(job_words("stop", &stop), Some(("", "just verify")));
        let unnamed = job_label(ToolIdentity::Wait, "");
        assert_eq!(job_words("wait", &unnamed), None);
        assert_eq!(job_words("bash", &wait), None);
        assert_eq!(job_words("not_a_tool", &wait), None);
    }

    #[test]
    fn a_path_is_a_link_unless_its_call_failed() {
        assert!(path_opens(ToolStatus::Running));
        assert!(path_opens(ToolStatus::Done));
        assert!(!path_opens(ToolStatus::Error));
    }
}
