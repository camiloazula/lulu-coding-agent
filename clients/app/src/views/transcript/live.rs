//! The live area (`app.md` §9.4, §7): under the transcript, while a turn
//! runs, its line (the ring, the word for what the turn does with the light
//! crossing it, the time and the tokens, and Stop), and the messages queued
//! behind it, each with edit and remove.

use agent::present;
use gpui_kit::assets::IconName;
use gpui_kit::component::shimmer::ShimmerText;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::{
    div, px, AnyElement, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, TestSupportExt as _, Window,
};

use super::button::icon_button;
use super::turn::at_paths;
use crate::theme::Tokens;
use crate::views::Workspace;

/// What the turn is doing, for its line.
pub(super) struct LiveLine {
    pub word: &'static str,
    pub elapsed_ms: u64,
    pub tokens: u32,
}

/// The line, then the queue: `None` when a turn does not run and nothing
/// waits behind it.
pub(super) fn area(
    ws: &Workspace,
    t: &Tokens,
    mono: &SharedString,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let line = ws.conversation.running().then(|| LiveLine {
        word: ws.conversation.live().phase.label(),
        elapsed_ms: ws.conversation.turn_elapsed_ms().unwrap_or_default(),
        tokens: ws.conversation.live().out_tokens,
    });
    if line.is_none() && ws.queue.is_empty() {
        return None;
    }
    let still = ws.is_clock_still();
    let view = cx.weak_entity();
    Some(
        v_flex()
            .id("live")
            .test_support()
            .gap(px(10.))
            .pl(px(super::GUTTER))
            .pr(px(24.))
            .pb(px(8.))
            .max_w(px(super::CONTENT_WIDTH + super::GUTTER + 24.))
            .font_family(mono.clone())
            .text_size(px(12.5))
            .line_height(px(20.))
            .children(line.map(|line| live_line(&line, t, still, view.clone())))
            .children(
                ws.queue
                    .iter()
                    .enumerate()
                    .map(|(at, text)| queued(at, text, t, view.clone())),
            )
            .into_any_element(),
    )
}

fn live_line(
    line: &LiveLine,
    t: &Tokens,
    still: bool,
    view: gpui_kit::WeakEntity<Workspace>,
) -> AnyElement {
    let t = *t;
    let ring = if still {
        Icon::new(IconName::LoaderCircle)
            .small()
            .text_color(t.accent)
            .into_any_element()
    } else {
        Spinner::new()
            .icon(Icon::new(IconName::LoaderCircle))
            .small()
            .color(t.accent)
            .into_any_element()
    };
    let word = if still {
        div().child(line.word).into_any_element()
    } else {
        ShimmerText::new(line.word)
            .id("live-word")
            .highlight_color(t.glint)
            .into_any_element()
    };
    let mut facts = vec![present::duration(line.elapsed_ms)];
    if line.tokens > 0 {
        facts.push(format!(
            "{} tokens",
            present::tokens(u64::from(line.tokens))
        ));
    }
    h_flex()
        .id("liveline")
        .test_support()
        .items_center()
        .gap(px(10.))
        .child(ring)
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(t.accent)
                .child(word),
        )
        .child(
            div()
                .text_color(t.hint)
                .child(facts.join(present::FACT_SEPARATOR)),
        )
        .child(
            div()
                .id("stop")
                .test_support()
                .flex()
                .items_center()
                .h(px(22.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(t.line)
                .bg(t.surface)
                .text_size(px(12.))
                .text_color(t.text)
                .cursor_pointer()
                .hover(move |button| button.bg(t.raised))
                .aria_label("Stop the turn")
                .child("Stop")
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, Workspace::stop);
                }),
        )
        .into_any_element()
}

/// `↳ then update @docs/design/tui.md`, and the icons that edit it or take
/// it out.
fn queued(at: usize, text: &str, t: &Tokens, view: gpui_kit::WeakEntity<Workspace>) -> AnyElement {
    let t = *t;
    let marks: Vec<_> = at_paths(text)
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(t.tag_path),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect();
    let (edit_view, remove_view) = (view.clone(), view);
    h_flex()
        .id(("queued", at))
        .test_support()
        .items_center()
        .gap(px(10.))
        .text_color(t.hint)
        .child(Icon::new(IconName::CornerDownRight).small())
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(StyledText::new(first_line(text)).with_highlights(marks)),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(2.))
                .child(icon_button(
                    ("edit-queued", at),
                    Icon::new(IconName::Pencil),
                    "Edit the queued message",
                    &t,
                    move |_, window, cx| {
                        let _ = edit_view.update(cx, |ws, cx| ws.edit_queued(at, window, cx));
                    },
                ))
                .child(icon_button(
                    ("remove-queued", at),
                    Icon::new(IconName::X),
                    "Remove the queued message",
                    &t,
                    move |_, _, cx| {
                        let _ = remove_view.update(cx, |ws, cx| ws.remove_queued(at, cx));
                    },
                )),
        )
        .into_any_element()
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}

impl Workspace {
    /// Hold `text` to be sent when the running turn ends (`enter` while a
    /// turn runs). Sending the queue is the composer's.
    pub fn queue_message(&mut self, text: String, cx: &mut Context<Self>) {
        self.queue.push(text);
        cx.notify();
    }

    /// Take the queued message `at` out of the queue and into the composer,
    /// ahead of what is typed there.
    pub(super) fn edit_queued(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if at >= self.queue.len() {
            return;
        }
        let queued = self.queue.remove(at);
        let typed = self.composer.read(cx).value().to_string();
        let text = if typed.trim().is_empty() {
            queued
        } else {
            format!("{queued}\n{typed}")
        };
        self.composer
            .update(cx, |state, cx| state.set_value(text, window, cx));
        cx.notify();
    }

    /// Drop the queued message `at`.
    pub(super) fn remove_queued(&mut self, at: usize, cx: &mut Context<Self>) {
        if at < self.queue.len() {
            self.queue.remove(at);
            cx.notify();
        }
    }
}
