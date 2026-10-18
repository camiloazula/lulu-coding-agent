//! A step is one row (`app.md` §9.6): its state's icon, the verb bold, the
//! target muted, the meta hint on the right. A path in the target is a link
//! that opens the file in the editor; hovering the row shows open and copy;
//! three reads are one row that unfolds; an edit's chevron shows its diff
//! (§9.7); a failure's reasons sit under it behind a rule.

use agent::capabilities_core::ToolIdentity;
use agent::model::LabelTarget;
use agent::present;
use agent::turn::{steps, Block, ToolStatus, Verb};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, percentage, px, AnyElement, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Transformation,
};

use super::button::{copy_path, icon_button, open_in_editor};
use super::diff::{self, EditInfo};
use super::Paint;
use crate::conversation::target_words;
use crate::views::pane::StepKey;

/// The ring (§5, `⠋`): one turn in eight ticks of the window's clock
/// (`Workspace::tick`, 80 ms like the TUI's), still when the clock is held.
/// It turns with that tick, not with a frame callback of its own: that would
/// draw the whole window at the display's rate for as long as the turn runs.
pub(in crate::views) fn ring(t: &crate::theme::Tokens, tick: u32) -> AnyElement {
    Icon::new(IconName::LoaderCircle)
        .small()
        .text_color(t.accent)
        .transform(Transformation::rotate(percentage(
            (tick % RING_TICKS) as f32 / RING_TICKS as f32,
        )))
        .into_any_element()
}

/// Ticks in one turn of the ring.
const RING_TICKS: u32 = 8;

/// The icon of a step in `status`, painted in its token (§5).
fn state_icon(p: &Paint, status: ToolStatus) -> AnyElement {
    let t = p.t;
    match status {
        ToolStatus::Running => ring(&t, p.tick),
        ToolStatus::Done => Icon::new(IconName::CircleCheck)
            .small()
            .text_color(t.ok)
            .into_any_element(),
        ToolStatus::Error => Icon::new(IconName::CircleX)
            .small()
            .text_color(t.err)
            .into_any_element(),
    }
}

/// The words on the right of a settled or running step: `+1 −1 · 12ms`,
/// `112 lines · 12ms`, `running 14s · output in the pane`.
fn meta_text(p: &Paint, block: &Block, edit: Option<&EditInfo>) -> String {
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
            present::whole_seconds(p.running.get(call_id).copied().unwrap_or_default() / 1_000)
        );
        if Verb::of(name) == Some(Verb::Run) {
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
fn counts(edit: &EditInfo) -> String {
    if edit.created {
        format!("+{}", edit.added)
    } else {
        format!("+{} −{}", edit.added, edit.removed)
    }
}

/// The verb of a step: the call's own, except that a `write` over a file
/// that was there says `Edit`, as `edit` declares it and the TUI's row says.
fn verb_of(name: &str, label: &agent::ToolLabel, edit: Option<&EditInfo>) -> String {
    let replaced = Verb::of(name) == Some(Verb::Create) && edit.is_some_and(|edit| !edit.created);
    if replaced {
        ToolIdentity::Edit.display().verb.into_owned()
    } else {
        label.verb.clone()
    }
}

/// [`meta_text`], with an edit's added and removed lines in their tokens.
fn meta(p: &Paint, block: &Block, edit: Option<&EditInfo>) -> AnyElement {
    let t = p.t;
    let Some(edit) = edit else {
        return div()
            .text_color(t.hint)
            .child(meta_text(p, block, None))
            .into_any_element();
    };
    let time = match block {
        Block::ToolCall { elapsed_ms, .. } => elapsed_ms.map(present::duration),
        _ => None,
    };
    h_flex()
        .gap(px(6.))
        .text_color(t.hint)
        .child(div().text_color(t.ok).child(format!("+{}", edit.added)))
        .when(!edit.created, |row| {
            row.child(div().text_color(t.err).child(format!("−{}", edit.removed)))
        })
        .children(time.map(|time| format!("{}{time}", present::FACT_SEPARATOR.trim_start())))
        .into_any_element()
}

/// The target, with a path as a link: it opens the file in the editor.
fn target(p: &Paint, ix: usize, block: &Block) -> AnyElement {
    let t = p.t;
    let Block::ToolCall { label, .. } = block else {
        return div().into_any_element();
    };
    let words: SharedString = target_words(&label.target).into();
    match &label.target {
        LabelTarget::Path(path) => {
            let (workspace, path) = (p.workspace.clone(), path.clone());
            div()
                .id(("link", ix))
                .cursor_pointer()
                .truncate()
                .underline()
                .text_decoration_color(t.hint)
                .hover(move |link| link.text_color(t.text))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    open_in_editor(&workspace, &path, cx);
                })
                .child(words)
                .into_any_element()
        }
        _ => div().truncate().child(words).into_any_element(),
    }
}

/// Open in editor and copy, which a row shows under the pointer. Keys for
/// both arrive with the keymap (#461); until then they are the pointer's.
fn hover_actions(p: &Paint, ix: usize, group: &SharedString, path: &str) -> AnyElement {
    let t = p.t;
    let (workspace, open_path, copy) = (p.workspace.clone(), path.to_string(), path.to_string());
    h_flex()
        .flex_none()
        .gap(px(2.))
        .ml(px(6.))
        .invisible()
        .group_hover(group.clone(), gpui_kit::Styled::visible)
        .child(icon_button(
            ("open", ix),
            Icon::new(IconName::ExternalLink),
            "Open in editor",
            &t,
            move |_, _, cx| {
                cx.stop_propagation();
                open_in_editor(&workspace, &open_path, cx);
            },
        ))
        .child(icon_button(
            ("copy", ix),
            Icon::new(IconName::Copy),
            "Copy path",
            &t,
            move |_, _, cx| {
                cx.stop_propagation();
                copy_path(cx, &copy);
            },
        ))
        .into_any_element()
}

/// The reasons under a failed step, or the output of your own `!cmd`: each
/// row behind a 2 px `line` rule (§5, `└`).
fn output_rows(p: &Paint, ix: usize, block: &Block) -> Option<AnyElement> {
    let t = p.t;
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
            .id(("output", ix))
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
            .border_color(t.line)
            .text_color(t.hint)
            .children(rows.into_iter().map(|(text, error)| {
                div()
                    .text_color(if error { t.err } else { t.hint })
                    .child(if text.is_empty() {
                        " ".to_string()
                    } else {
                        text
                    })
            }))
            .into_any_element(),
    )
}

/// A single step's row, with its diff and its output under it. `nested`:
/// it sits inside an unfolded run of reads, one level in.
pub(super) fn step_row(
    p: &Paint,
    ix: usize,
    turn: usize,
    block: &Block,
    nested: bool,
) -> AnyElement {
    let t = p.t;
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
    let waits = *status == ToolStatus::Running && p.waiting.as_deref() == Some(call_id.as_str());
    let edit = (*status == ToolStatus::Done)
        .then(|| p.edit(turn, call_id, name, result.as_deref()))
        .flatten();
    let key = (turn, call_id.clone());
    let diff_open = edit.is_some() && p.opened.diffs.contains(&key);
    let verb = verb_of(name, label, edit.as_deref());
    let group: SharedString = format!("step-{ix}").into();
    let path = matches!(label.target, LabelTarget::Path(_)).then(|| target_words(&label.target));
    let toggle = edit.is_some().then(|| {
        let id = call_id.clone();
        p.act(move |state| state.toggle_diff(turn, &id))
    });
    // A click on the row opens the step in the pane (§9.6); the chevron at
    // its end alone shows or hides the diff under it.
    let step_key = StepKey::Call(call_id.clone());
    let in_pane = p.pane_shown.as_ref() == Some(&step_key);
    let row = h_flex()
        .id(("step", ix))
        .test_support()
        .group(group.clone())
        .aria_label(format!("{verb} {}", target_words(&label.target)))
        .aria_value(if waits {
            present::WAITING_ON_YOU.to_string()
        } else {
            meta_text(p, block, edit.as_deref())
        })
        .aria_expanded(in_pane)
        .items_center()
        .gap(px(10.))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(4.))
        .font_family(p.mono.clone())
        .text_size(px(12.5))
        .line_height(px(20.))
        .when(nested, |row| row.ml(px(18.)))
        .hover(move |row| row.bg(t.raised))
        .when(in_pane, |row| row.bg(t.raised))
        .cursor_pointer()
        .on_click(p.open_step(step_key))
        .child(div().w(px(14.)).flex_none().child(if waits {
            Icon::new(IconName::CircleQuestionMark)
                .small()
                .text_color(t.warn)
                .into_any_element()
        } else {
            state_icon(p, *status)
        }))
        .child(
            div()
                .min_w(px(64.))
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(verb),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .text_color(t.muted)
                .child(target(p, ix, block))
                .when_some(path.as_deref(), |row, path| {
                    row.child(hover_actions(p, ix, &group, path))
                }),
        )
        .child(div().flex_none().child(if waits {
            div()
                .text_color(t.warn)
                .child(present::WAITING_ON_YOU)
                .into_any_element()
        } else {
            meta(p, block, edit.as_deref())
        }))
        .when_some(toggle, |row, toggle| {
            row.child(
                div()
                    .id(("diff-toggle", ix))
                    .test_support()
                    .aria_label("Show the diff")
                    .aria_expanded(diff_open)
                    .flex_none()
                    .rounded(px(4.))
                    .hover(move |chevron| chevron.bg(t.raised))
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        toggle(event, window, cx);
                    })
                    .child(
                        Icon::new(if diff_open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .small()
                        .text_color(t.hint),
                    ),
            )
        });
    let mut column = v_flex().gap(px(4.)).child(row);
    if diff_open {
        if let Some(edit) = &edit {
            let whole = p.opened.whole_diffs.contains(&key);
            let shown = edit.block(whole, &p.highlight, &t);
            let id = call_id.clone();
            column = column.child(diff::render(
                ("diff", ix),
                &shown,
                &t,
                &p.mono,
                p.act(move |state| state.open_whole_diff(turn, &id)),
            ));
        }
    }
    if let Some(rows) = output_rows(p, ix, block) {
        column = column.child(rows);
    }
    column
        .when(nested, |column| column.pl(px(0.)))
        .into_any_element()
}

/// Three or more reads in a row, folded into one (§9.6): `✓ Read 3 files ▸
/// 31ms`; a click unfolds them.
pub(super) fn fold_row(
    p: &Paint,
    ix: usize,
    turn: usize,
    at: usize,
    members: &[Block],
) -> AnyElement {
    let t = p.t;
    let open = p.opened.folds.contains(&(turn, at));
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
        .id(("fold", ix))
        .test_support()
        .aria_label(format!("{word} {noun}"))
        .aria_expanded(open)
        .cursor_pointer()
        .items_center()
        .gap(px(10.))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(4.))
        .font_family(p.mono.clone())
        .text_size(px(12.5))
        .line_height(px(20.))
        .hover(move |row| row.bg(t.raised))
        .on_click(p.act(move |state| state.toggle_fold(turn, at)))
        .child(
            div()
                .w(px(14.))
                .flex_none()
                .child(state_icon(p, ToolStatus::Done)),
        )
        .child(
            div()
                .min_w(px(64.))
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(word),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.muted)
                .child(noun),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(6.))
                .text_color(t.hint)
                .child(
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .small(),
                )
                .child(present::duration(total)),
        )
        .into_any_element()
}

/// `◇ Thought for 3s ▸` in hint; while it streams, `◇ Thinking…` and its
/// last three rows (§9.5). A click reads all of it in the pane.
pub(super) fn thought_row(
    p: &Paint,
    ix: usize,
    turn: usize,
    at: usize,
    text: &str,
    elapsed_ms: Option<u64>,
) -> AnyElement {
    let t = p.t;
    let key = StepKey::Block(turn, at);
    let in_pane = p.pane_shown.as_ref() == Some(&key);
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
    v_flex()
        .gap(px(4.))
        .child(
            h_flex()
                .id(("thought", ix))
                .test_support()
                .aria_label(words.clone())
                .aria_expanded(in_pane)
                .cursor_pointer()
                .items_center()
                .gap(px(10.))
                .mx(px(-8.))
                .px(px(8.))
                .rounded(px(4.))
                .font_family(p.mono.clone())
                .text_size(px(12.5))
                .line_height(px(20.))
                .text_color(t.hint)
                .hover(move |row| row.bg(t.raised))
                .when(in_pane, |row| row.bg(t.raised))
                .on_click(p.open_step(key))
                .child(
                    div()
                        .w(px(14.))
                        .flex_none()
                        .child(Icon::new(IconName::Sparkles).small().text_color(t.hint)),
                )
                .child(words)
                .child(Icon::new(IconName::ChevronRight).small()),
        )
        .when(!shown.is_empty(), |column| {
            column.child(
                v_flex()
                    .ml(px(6.))
                    .pl(px(14.))
                    .border_l_2()
                    .border_color(t.line)
                    .font_family(p.mono.clone())
                    .text_size(px(12.5))
                    .line_height(px(20.))
                    .text_color(t.hint)
                    .children(shown.iter().map(|line| div().child((*line).to_string()))),
            )
        })
        .into_any_element()
}
