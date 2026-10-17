//! The transcript (`app.md` §9.4): each turn your message behind the
//! `accent` bar, then what the agent did, in order: the answer as Markdown
//! (`TextView`), its steps as rows, notices and problems, and the footer.
//! Content is 880 px wide at most, left-aligned with a 40 px gutter.
//! Folding a finished turn to one row is #454's.

use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _};
use gpui_kit::{
    div, px, relative, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use super::Workspace;
use crate::conversation::{Block, StepState, Turn};
use crate::theme::{mono, tokens, Tokens};

/// The widest the transcript's content gets.
const CONTENT_WIDTH: f32 = 880.;
/// The left gutter.
const GUTTER: f32 = 40.;

pub(super) fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let t = *tokens(cx);
    let turns: Vec<AnyElement> = ws
        .conversation
        .turns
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

fn render_turn(at: usize, turn: &Turn, t: &Tokens, cx: &mut Context<Workspace>) -> AnyElement {
    let blocks: Vec<AnyElement> = turn
        .blocks
        .iter()
        .enumerate()
        .map(|(block_at, block)| render_block(at, block_at, block, t, cx))
        .collect();
    v_flex()
        .id(("turn", at))
        .test_support()
        .gap(px(10.))
        .child(
            // Your message, behind a 3 px `accent` bar (§5).
            h_flex()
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
                        .child(turn.prompt.clone()),
                ),
        )
        .children(blocks)
        .children(turn.footer.as_ref().map(|footer| {
            div()
                .pl(px(15.))
                .text_size(px(12.))
                .text_color(t.hint)
                .child(footer.clone())
        }))
        .into_any_element()
}

fn render_block(
    turn: usize,
    at: usize,
    block: &Block,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    match block {
        Block::Answer(text) => div()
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
        Block::Step(step) => {
            let (icon, colour) = match step.state {
                StepState::Running => (IconName::LoaderCircle, t.accent),
                StepState::Done => (IconName::CircleCheck, t.ok),
                StepState::Failed => (IconName::CircleX, t.err),
            };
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
                        .child(step.verb.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(t.muted)
                        .child(step.target.clone()),
                )
                .into_any_element()
        }
        Block::Notice(words) => notice_row(
            Icon::new(IconName::Info).text_color(t.muted),
            words.clone(),
            t.muted,
        ),
        Block::Problem {
            failed,
            title,
            cause,
        } => {
            let (icon, colour) = if *failed {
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
                                .child(title.clone()),
                        ),
                )
                .child(
                    div()
                        .pl(px(22.))
                        .text_size(px(13.))
                        .text_color(t.muted)
                        .child(cause.clone()),
                )
                .into_any_element()
        }
    }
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
