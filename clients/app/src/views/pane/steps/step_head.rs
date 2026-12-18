//! A step's head on the Steps tab: its row on the title rule, with where it
//! is in the walk, and the links to the other steps of its background job.

use agent::capabilities_core::ToolIdentity;
use agent::model::LabelTarget;
use agent::present;
use agent::turn::job::JobLink;
use agent::turn::{Block, ToolStatus};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use crate::conversation::target_words;
use crate::icons::TraceNodeKind;
use crate::icons::{self, Glyph};
use crate::theme::{space, TextRole, Tokens, Type};
use crate::views::pane::page::{call_row, CallRow};
use crate::views::pane::StepKey;
use crate::views::SessionView;

/// Most of a job's `wait` and `stop` steps its `bash` step lists; the rest are
/// counted.
const WAITS_LISTED: usize = 3;

/// What links a step to the others of its background job (`agent::turn::job`),
/// under its title: a `wait` or a `stop` the `bash` step that started the job
/// (`Started by`), a `bash` step the `wait` and `stop` steps about its job
/// (`Waited on by`). Each is a row that opens its step. Nothing when the other
/// steps are not in the conversation.
pub(super) fn job_links(
    link: &JobLink,
    steps: &[(StepKey, &Block)],
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let row = |call: &agent::turn::trace::CallRef| -> Option<CallRow> {
        let key = StepKey::Call(call.clone());
        let (_, Block::ToolCall { name, label, .. }) =
            steps.iter().find(|(step, _)| *step == key)?
        else {
            return None;
        };
        let run = ToolIdentity::parse(name) == Some(ToolIdentity::Bash);
        Some(CallRow {
            key,
            kind: if run {
                TraceNodeKind::Run
            } else {
                TraceNodeKind::Tool
            },
            word: label.verb.clone(),
            title: target_words(&label.target),
            meta: None,
        })
    };
    let (title, rows, more) = match link {
        JobLink::About { started_by, .. } => {
            let rows: Vec<CallRow> = started_by.iter().filter_map(row).collect();
            (present::STARTED_BY, rows, 0)
        }
        JobLink::Started { waited_by, .. } => {
            let rows: Vec<CallRow> = waited_by
                .iter()
                .take(WAITS_LISTED)
                .filter_map(row)
                .collect();
            (
                present::WAITED_BY,
                rows,
                waited_by.len().saturating_sub(WAITS_LISTED),
            )
        }
    };
    if rows.is_empty() {
        return None;
    }
    Some(
        v_flex()
            .id("pane-job")
            .test_support()
            .flex_none()
            .px(px(space::LARGE - space::SMALL))
            .pt(px(space::XS))
            .child(
                div()
                    .px(px(space::SMALL))
                    .slot(TextRole::Meta, tokens)
                    .strong()
                    .text_color(tokens.muted)
                    .child(title),
            )
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(at, row)| call_row(at, row, tokens, cx)),
            )
            .when(more > 0, |section| {
                section.child(
                    div()
                        .px(px(space::SMALL))
                        .slot(TextRole::Meta, tokens)
                        .text_color(tokens.hint)
                        .child(format!("+{more} more")),
                )
            })
            .into_any_element(),
    )
}

/// The title rule: the step's row, where it is in the walk at its end.
pub(super) fn head(
    block: &Block,
    place: &str,
    running: &[(String, u64)],
    tick: u32,
    tokens: &Tokens,
) -> AnyElement {
    let (icon, verb, target, meta): (AnyElement, String, String, String) = match block {
        Block::ToolCall {
            call_id,
            name,
            label,
            status,
            result,
            ..
        } => {
            let icon = match status {
                ToolStatus::Running => icons::ring(tokens, tick),
                ToolStatus::Done => Glyph::Done.element(tokens),
                ToolStatus::Error => Glyph::Failed.element(tokens),
                ToolStatus::Held(_) => Glyph::Notice.element(tokens),
            };
            let meta = running
                .iter()
                .find(|(id, _)| id == call_id)
                .filter(|_| *status == ToolStatus::Running)
                .map(|(_, ms)| format!("running {}", present::whole_seconds(ms / 1_000)))
                .or_else(|| {
                    matches!(status, ToolStatus::Held(_)).then(|| present::HELD_META.to_string())
                })
                .unwrap_or_default();
            let target = match &label.target {
                LabelTarget::None => String::new(),
                _ => target_words(&label.target),
            };
            let verb = present::settled_verb(name, &label.verb, result.as_deref());
            (icon, verb, target, meta)
        }
        Block::Thinking { elapsed_ms, .. } => (
            Glyph::Reasoning.element(tokens),
            elapsed_ms.map_or_else(
                || "Thinking…".to_string(),
                |ms| format!("Thought for {}", present::duration(ms)),
            ),
            String::new(),
            String::new(),
        ),
        Block::RejectedDraft {
            capability, reason, ..
        } => (
            Glyph::Retried.element(tokens),
            format!("{capability} rejected this draft"),
            agent::first_line(reason).to_string(),
            String::new(),
        ),
        _ => (
            div().into_any_element(),
            String::new(),
            String::new(),
            String::new(),
        ),
    };
    h_flex()
        .id("pane-head")
        .test_support()
        .aria_value(SharedString::from(place.to_string()))
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(16.))
        .py(px(12.))
        .border_b_1()
        .border_color(tokens.line)
        .slot(TextRole::Ui, tokens)
        .child(div().w(px(14.)).flex_none().child(icon))
        .child(
            div()
                .flex_none()
                .strong()
                .text_color(tokens.text)
                .child(verb),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(tokens.muted)
                .child(target),
        )
        .child(div().flex_none().text_color(tokens.hint).child(meta))
        .child(
            div()
                .id("pane-counter")
                .test_support()
                .flex_none()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .child(SharedString::from(place.to_string())),
        )
        .into_any_element()
}
