//! The transcript (`app.md` §9.4): the turn reducer's turns
//! (`agent::turn::Transcript::turns`), each your message behind the `accent`
//! bar, then what the agent did, in the reducer's order: the answer as
//! Markdown (`TextView`), its steps as rows, notices and problems, and the
//! footer, in `agent::present`'s words.
//! Content is 880 px wide at most, left-aligned with a 40 px gutter.
//! Folding a finished turn to one row is #454's.

use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _};
use gpui_kit::{
    div, px, relative, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use agent::present::{self, Problem};
use agent::turn::{Block, Failure, ToolStatus, TurnView};

use super::Workspace;
use crate::conversation::target_words;
use crate::theme::{mono, tokens, Tokens};

/// The widest the transcript's content gets.
const CONTENT_WIDTH: f32 = 880.;
/// The left gutter.
const GUTTER: f32 = 40.;

pub(super) fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let t = *tokens(cx);
    let turns: Vec<AnyElement> = ws
        .conversation
        .turns()
        .iter()
        .enumerate()
        .map(|(at, turn)| render_turn(at, turn, &t, cx))
        .collect();
    // The start's one-time notices (§9.9), above the conversation.
    let notices: Vec<AnyElement> = ws
        .notices
        .iter()
        .map(|words| {
            notice_row(
                Icon::new(IconName::Info).text_color(t.muted),
                words.clone(),
                t.muted,
            )
        })
        .collect();
    let waiting = ws.conversation.waiting.as_ref().map(|label| {
        notice_row(
            Icon::new(gpui_kit::assets::IconName::CircleQuestionMark).text_color(t.warn),
            format!(
                "Waiting on you: {label}. This window cannot answer a question yet; Stop ends the turn."
            ),
            t.muted,
        )
    });
    div()
        .id("transcript")
        .test_support()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&ws.scroll)
        .child(
            v_flex()
                .max_w(px(CONTENT_WIDTH + GUTTER))
                .pl(px(GUTTER))
                .pr(px(24.))
                .pt(px(24.))
                .pb(px(16.))
                .gap(px(20.))
                .children(notices)
                .children(turns)
                .children(waiting),
        )
}

fn render_turn(
    at: usize,
    turn: &TurnView<'_>,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let blocks: Vec<AnyElement> = turn
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(block_at, block)| render_block(at, block_at, block, t, cx))
        .collect();
    v_flex()
        .id(("turn", at))
        .test_support()
        .gap(px(10.))
        .children(blocks)
        .into_any_element()
}

/// One block of the reducer's, drawn; `None` for what the app does not draw
/// yet (the reasoning row is #454's).
fn render_block(
    turn: usize,
    at: usize,
    block: &Block,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    Some(match block {
        // Your message, behind a 3 px `accent` bar (§5).
        Block::UserBar { text, .. } => h_flex()
            .items_start()
            .gap(px(12.))
            .child(div().w(px(3.)).h_full().min_h(px(20.)).bg(t.accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.))
                    .line_height(relative(1.6))
                    .text_color(t.text)
                    .child(text.clone()),
            )
            .into_any_element(),
        Block::Text { text } => div()
            .id(SharedString::from(format!("answer-{turn}-{at}")))
            .test_support()
            .pl(px(15.))
            .child(
                TextView::markdown(
                    SharedString::from(format!("answer-md-{turn}-{at}")),
                    SharedString::from(text.clone()),
                )
                .selectable(true),
            )
            .into_any_element(),
        Block::ToolCall { .. } => step_row(block, t, cx)?,
        // Three or more reads in a row, folded by the reducer; drawn one row
        // each until #454 draws the fold.
        Block::Steps { steps } => v_flex()
            .gap(px(10.))
            .children(steps.iter().filter_map(|step| step_row(step, t, cx)))
            .into_any_element(),
        Block::RejectedDraft {
            capability, reason, ..
        } => notice_row(
            Icon::new(IconName::Info).text_color(t.muted),
            format!(
                "{capability} rejected this draft: {}",
                agent::first_line(reason)
            ),
            t.muted,
        ),
        Block::System { text } => notice_row(
            Icon::new(IconName::Info).text_color(t.muted),
            text.clone(),
            t.muted,
        ),
        // The footer.
        Block::Stats {
            in_tok,
            out_tok,
            elapsed_ms,
        } => div()
            .pl(px(15.))
            .text_size(px(12.))
            .text_color(t.hint)
            .child(present::footer(
                *elapsed_ms,
                u64::from(*in_tok),
                u64::from(*out_tok),
            ))
            .into_any_element(),
        Block::Cancelled { elapsed_ms } => notice_row(
            Icon::new(IconName::CircleX).text_color(t.hint),
            present::stopped_by_you(*elapsed_ms),
            t.hint,
        ),
        Block::Incomplete { ending } => problem_block(
            false,
            Problem::incomplete(ending).title(),
            &present::sentence(&ending.detail()),
            t,
        ),
        Block::Failed { failure, message } => {
            let problem = match failure {
                Failure::Run => Problem::Failed,
                Failure::OutOfMemory => Problem::OutOfMemory,
                Failure::Session => Problem::NotRun,
            };
            problem_block(true, problem.title(), &present::sentence(message), t)
        }
        // The TUI's words for it (`turn/render/problem.rs`).
        Block::AgentGone => problem_block(
            true,
            Problem::AgentGone.title(),
            "Exit and restart lulu.",
            t,
        ),
        Block::Error { text } => problem_block(
            true,
            agent::first_line(text),
            &present::sentence(&text.lines().skip(1).collect::<Vec<_>>().join(" ")),
            t,
        ),
        Block::Thinking { .. } => return None,
    })
}

/// A step's row (§9.6): its state's icon, the verb bold, the target muted.
fn step_row(block: &Block, t: &Tokens, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let Block::ToolCall { label, status, .. } = block else {
        return None;
    };
    let (icon, colour) = match status {
        ToolStatus::Running => (IconName::LoaderCircle, t.accent),
        ToolStatus::Done => (IconName::CircleCheck, t.ok),
        ToolStatus::Error => (IconName::CircleX, t.err),
    };
    Some(
        h_flex()
            .pl(px(15.))
            .gap(px(8.))
            .font_family(mono(cx))
            .text_size(px(12.5))
            .child(Icon::new(icon).small().text_color(colour))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.text)
                    .child(label.verb.clone()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(t.muted)
                    .child(target_words(&label.target)),
            )
            .into_any_element(),
    )
}

/// A problem block (§9.10): its icon and bold title in its colour, the
/// cause under it.
fn problem_block(failed: bool, title: &str, cause: &str, t: &Tokens) -> AnyElement {
    let (icon, colour) = if failed {
        (IconName::CircleX, t.err)
    } else {
        (IconName::TriangleAlert, t.warn)
    };
    v_flex()
        .pl(px(15.))
        .gap(px(4.))
        .child(
            h_flex()
                .gap(px(8.))
                .child(Icon::new(icon).small().text_color(colour))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(colour)
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .pl(px(22.))
                .text_size(px(13.))
                .text_color(t.muted)
                .child(cause.to_string()),
        )
        .into_any_element()
}

/// A line in muted after its icon (§9.9).
fn notice_row(icon: Icon, words: String, colour: gpui_kit::Hsla) -> AnyElement {
    h_flex()
        .pl(px(15.))
        .gap(px(8.))
        .text_size(px(13.))
        .text_color(colour)
        .child(icon.small())
        .child(words)
        .into_any_element()
}
