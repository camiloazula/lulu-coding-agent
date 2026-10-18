//! The live area (`app.md` §9.4, §7): under the transcript, while a turn
//! runs, its line (the ring, the word for what the turn does with the light
//! crossing it, the time and the tokens, and Stop), and the messages queued
//! behind it, each with edit and remove.

use agent::present;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::{
    div, px, AnyElement, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, TestSupportExt as _, Window,
};

use super::button::icon_button;
use super::step::ring;
use super::turn::at_paths;
use crate::theme::Tokens;
use crate::views::Workspace;

/// What the turn is doing, for its line.
pub(super) struct LiveLine {
    pub word: &'static str,
    pub elapsed_ms: u64,
    pub tokens: u32,
    /// How long the word has been the word: the light sweeps from then.
    pub word_ms: u64,
    /// A question waits on you: the light stops.
    pub waiting: bool,
}

/// The line, then the queue: `None` when a turn does not run and nothing
/// waits behind it.
pub(super) fn area(
    ws: &Workspace,
    t: &Tokens,
    mono: &SharedString,
    tick: u32,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let line = ws.conversation.running().then(|| LiveLine {
        word: ws.conversation.live().phase.label(),
        elapsed_ms: ws.conversation.turn_elapsed_ms().unwrap_or_default(),
        tokens: ws.conversation.live().out_tokens,
        word_ms: ws.conversation.phase_ms(),
        waiting: ws.conversation.waiting.is_some(),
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
            .children(line.map(|line| live_line(&line, t, still, tick, view.clone())))
            .children(
                ws.queue
                    .iter()
                    .enumerate()
                    .map(|(at, text)| queued(at, text, t, view.clone())),
            )
            .into_any_element(),
    )
}

/// Milliseconds the light takes to move one letter (the window's tick).
const GLINT_STEP_MS: u64 = 80;
/// Letters the light is wide, and the blank run it sweeps before it comes
/// round again.
const GLINT_WIDTH: usize = 3;
const GLINT_GAP: usize = 6;

/// The byte ranges of `word` the light covers `word_ms` after the word
/// appeared: it enters from the left, crosses and leaves, so a new word
/// always begins its own sweep. Nothing while a question waits.
pub(super) fn glint(word: &str, word_ms: u64, waiting: bool) -> Vec<std::ops::Range<usize>> {
    if waiting {
        return Vec::new();
    }
    let letters = word.chars().count();
    let head = usize::try_from(word_ms / GLINT_STEP_MS).unwrap_or(usize::MAX)
        % (letters + GLINT_WIDTH + GLINT_GAP);
    word.char_indices()
        .enumerate()
        .filter(|(at, _)| *at <= head && head < *at + GLINT_WIDTH)
        .map(|(_, (byte, c))| byte..byte + c.len_utf8())
        .collect()
}

fn live_line(
    line: &LiveLine,
    t: &Tokens,
    still: bool,
    tick: u32,
    view: gpui_kit::WeakEntity<Workspace>,
) -> AnyElement {
    let t = *t;
    let ring = if still {
        Icon::new(IconName::LoaderCircle)
            .small()
            .text_color(t.accent)
            .into_any_element()
    } else {
        ring(&t, tick)
    };
    let lit = if still {
        Vec::new()
    } else {
        glint(line.word, line.word_ms, line.waiting)
    };
    let marks: Vec<_> = lit
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(t.glint),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect();
    let word = StyledText::new(line.word).with_highlights(marks);
    let mut facts = vec![present::whole_seconds(line.elapsed_ms / 1_000)];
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

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(word: &str, ms: u64, waiting: bool) -> Vec<String> {
        glint(word, ms, waiting)
            .into_iter()
            .map(|range| word[range].to_string())
            .collect()
    }

    #[test]
    fn a_new_word_starts_its_sweep_at_its_first_letter() {
        assert_eq!(lit("Running", 0, false), ["R"]);
        assert_eq!(lit("Running", 80, false), ["R", "u"]);
        assert_eq!(lit("Running", 3 * 80, false), ["u", "n", "n"]);
    }

    #[test]
    fn the_light_leaves_the_word_and_comes_round_again() {
        // Past the last letter plus the light's width: nothing is lit.
        assert!(lit("Running", 10 * 80, false).is_empty());
        let round = (7 + GLINT_WIDTH + GLINT_GAP) as u64 * GLINT_STEP_MS;
        assert_eq!(lit("Running", round, false), ["R"]);
    }

    #[test]
    fn the_light_stops_while_a_question_waits() {
        assert!(lit("Running", 240, true).is_empty());
    }
}
