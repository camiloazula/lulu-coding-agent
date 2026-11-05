//! The question card (`app.md` §9.11): a `warn` border, the title by verb
//! with the mode's reason and `why am I asked?`, what the call would do (a
//! diff through the transcript's block, `$ command in dir`, or one line), and
//! the three choices as buttons with their letters. It has the keyboard
//! while it is up: `y`, `a`, `n`, `↑↓` and `enter`, and `esc` is the safe
//! choice.

use std::rc::Rc;

use agent::present::{self, FileChange};
use agent::question::{Choice, Gate, Preview, Prompt, COMMAND_ROWS};
use capability_permission::Mode;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement as _, KeyDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::super::diff::{self, EditInfo};
use crate::icons::Glyph;
use crate::theme::{highlight_theme, Tokens};
use crate::views::Workspace;

/// The letter a choice is answered with.
pub(super) const fn letter(choice: Choice) -> &'static str {
    match choice {
        Choice::AllowOnce => "y",
        Choice::AllowForSession => "a",
        Choice::Deny => "n",
    }
}

/// The choice a letter answers with, if it is one the question offers.
pub(super) fn choice_for(prompt: &Prompt, key: &str) -> Option<Choice> {
    prompt
        .choices()
        .into_iter()
        .find(|choice| letter(*choice) == key)
}

/// The permission mode, as a question words its reason.
fn gate(mode: Mode) -> Gate {
    match mode {
        Mode::Manual => Gate::Manual,
        Mode::Auto => Gate::Auto,
        Mode::Bypass => Gate::Bypass,
    }
}

/// The diff an edit's question previews, made once for the question.
pub(super) fn preview_of(prompt: &Prompt) -> Option<Rc<EditInfo>> {
    match &prompt.preview {
        Preview::File {
            path,
            before,
            after,
        } => Some(EditInfo::from_change(FileChange {
            path: path.clone(),
            before: before.clone(),
            after: after.clone(),
        })),
        Preview::Command { .. } | Preview::Summary(_) => None,
    }
}

/// `why am I asked?`, opened: the reason, said as a sentence.
fn why_words(reason: &str) -> String {
    let mut chars = reason.chars();
    let first = chars.next().map(|c| c.to_uppercase().collect::<String>());
    format!(
        "{}{}. Change the mode in the tray to be asked less, or more.",
        first.unwrap_or_default(),
        chars.as_str()
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn card(
    prompt: &Prompt,
    focus: &FocusHandle,
    why: bool,
    preview: Option<Rc<EditInfo>>,
    whole: bool,
    mode: Mode,
    t: &Tokens,
    mono: &SharedString,
    sans: &SharedString,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = *t;
    let title = prompt.title();
    let reason = prompt.reason(gate(mode));
    v_flex()
        .id("question")
        .test_support()
        .key_context("Question")
        .track_focus(focus)
        .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
            ws.question_key(event, window, cx);
        }))
        .aria_label(title.clone())
        .gap(px(10.))
        .px(px(14.))
        .py(px(12.))
        .bg(t.surface)
        .border_1()
        .border_color(t.warn)
        .rounded(px(10.))
        .font_family(sans.clone())
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(t.text)
        .child(head(&title, reason.as_deref(), &t, cx))
        .when_some(reason.filter(|_| why), |card, reason| {
            card.child(
                div()
                    .id("why-words")
                    .test_support()
                    .text_size(px(12.))
                    .text_color(t.muted)
                    .child(why_words(&reason)),
            )
        })
        // How the guard read the command, under `why am I asked?`: its
        // own account, one row per line, in the command's face.
        .when(why && !prompt.reading_rows().is_empty(), |card| {
            card.child(
                v_flex()
                    .id("question-reading")
                    .test_support()
                    .aria_label(prompt.reading_rows().join("\n"))
                    .font_family(mono.clone())
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(t.hint)
                    .children(
                        prompt
                            .reading_rows()
                            .iter()
                            .map(|row| div().whitespace_nowrap().child(row.clone())),
                    ),
            )
        })
        .child(body(prompt, preview, whole, &t, mono, cx))
        .child(choices(prompt, &t, cx))
        .into_any_element()
}

/// `⊘ Edit a file?` in `warn`, and on the right what asks and why.
fn head(
    title: &str,
    reason: Option<&str>,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> impl gpui_kit::IntoElement {
    let t = *t;
    h_flex()
        .items_baseline()
        .justify_between()
        .gap(px(12.))
        .child(
            h_flex()
                .gap(px(8.))
                .text_color(t.warn)
                .font_weight(FontWeight::SEMIBOLD)
                .child(Glyph::Waiting.icon(&t))
                .child(title.to_string()),
        )
        .when_some(reason, |row, reason| {
            row.child(
                h_flex()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(t.hint)
                    .child(format!("{reason} ·"))
                    .child(
                        div()
                            .id("why")
                            .test_support()
                            .cursor_pointer()
                            .aria_label("Why am I asked?")
                            .hover(move |link| link.text_color(t.text))
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.transcript.cards.why = !ws.transcript.cards.why;
                                cx.notify();
                            }))
                            .child("why am I asked?"),
                    ),
            )
        })
}

/// What the call would do.
fn body(
    prompt: &Prompt,
    preview: Option<Rc<EditInfo>>,
    whole: bool,
    t: &Tokens,
    mono: &SharedString,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = *t;
    match &prompt.preview {
        Preview::File { .. } => match preview {
            Some(info) => {
                let theme = highlight_theme(cx);
                let shown = info.block(whole, &theme, &t);
                diff::render(
                    "question-diff",
                    &shown,
                    &t,
                    mono,
                    cx.listener(|ws, _, _, cx| {
                        ws.transcript.cards.whole = true;
                        cx.notify();
                    }),
                )
            }
            None => div().into_any_element(),
        },
        Preview::Command { lines, dir } => v_flex()
            .id("question-command")
            .test_support()
            .font_family(mono.clone())
            .text_size(px(12.5))
            .children(
                lines
                    .iter()
                    .take(COMMAND_ROWS)
                    .enumerate()
                    .map(|(at, line)| {
                        h_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_color(t.muted)
                                    .child(if at == 0 { "$" } else { " " }),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.text)
                                    .child(line.clone()),
                            )
                    }),
            )
            .when(lines.len() > COMMAND_ROWS, |col| {
                col.child(
                    div()
                        .pl(px(16.))
                        .text_color(t.hint)
                        .child(format!("… {} more lines", lines.len() - COMMAND_ROWS)),
                )
            })
            .child(
                div()
                    .pl(px(16.))
                    .text_color(t.hint)
                    .child(format!("in {dir}")),
            )
            // What made the gate judge the line risky, one row each.
            .children(prompt.risk_rows().into_iter().enumerate().map(|(at, row)| {
                div()
                    .id(("question-risk", at))
                    .test_support()
                    .aria_label(row.clone())
                    .pl(px(16.))
                    .text_color(t.warn)
                    .child(row)
            }))
            .into_any_element(),
        Preview::Summary(words) => div()
            .id("question-summary")
            .test_support()
            .font_family(mono.clone())
            .text_size(px(12.5))
            .text_color(t.muted)
            .child(words.clone())
            .into_any_element(),
    }
}

/// The choices, one under the other: the label, its letter on the right, the
/// focused one bold on `raised`.
fn choices(prompt: &Prompt, t: &Tokens, cx: &mut Context<Workspace>) -> impl gpui_kit::IntoElement {
    let t = *t;
    let focused = prompt.focused();
    v_flex()
        .id("choices")
        .gap(px(2.))
        .children(
            prompt
                .choices()
                .into_iter()
                .enumerate()
                .map(|(at, choice)| {
                    let current = choice == focused;
                    let label = match choice {
                        Choice::AllowOnce => present::ALLOW_ONCE.to_string(),
                        Choice::AllowForSession => prompt.allow_for_session().unwrap_or_default(),
                        Choice::Deny => present::DENY_AND_SAY_WHY.to_string(),
                    };
                    h_flex()
                        .id(("choice", at))
                        .test_support()
                        .aria_label(label.clone())
                        .aria_selected(current)
                        .justify_between()
                        .items_center()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .when(current, |row| {
                            row.bg(t.raised).font_weight(FontWeight::SEMIBOLD)
                        })
                        .hover(move |row| row.bg(t.raised))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.answer_question(choice, window, cx);
                        }))
                        .child(label)
                        .child(
                            div()
                                .text_color(t.hint)
                                .font_weight(FontWeight::NORMAL)
                                .child(letter(choice)),
                        )
                }),
        )
}

impl Workspace {
    /// A key pressed while the question's card has the keyboard.
    pub(in crate::views) fn question_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        // `esc` walks the ladder, which closes what is open over the question
        // first; no other key is the question's while something is open: a
        // letter typed into a filter must never answer it.
        if keystroke.key == "escape" {
            if self.escape(window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.surface_open(cx) {
            return;
        }
        if keystroke.modifiers.control || keystroke.modifiers.alt || keystroke.modifiers.platform {
            return;
        }
        let Some(prompt) = self.conversation.question.as_mut() else {
            return;
        };
        let chosen = match keystroke.key.as_str() {
            "up" | "down" => {
                prompt.move_focus(keystroke.key == "down");
                cx.notify();
                None
            }
            "enter" => Some(prompt.focused()),
            key => choice_for(prompt, key),
        };
        cx.stop_propagation();
        if let Some(choice) = chosen {
            self.answer_question(choice, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(rule: Option<&str>) -> Prompt {
        Prompt::new(
            1,
            "bash".to_string(),
            serde_json::json!({"command": "ls"}),
            rule.map(str::to_string),
            std::path::Path::new("/w"),
        )
    }

    #[test]
    fn each_choice_is_answered_with_its_letter() {
        let prompt = ask(Some("ls"));
        assert_eq!(choice_for(&prompt, "y"), Some(Choice::AllowOnce));
        assert_eq!(choice_for(&prompt, "a"), Some(Choice::AllowForSession));
        assert_eq!(choice_for(&prompt, "n"), Some(Choice::Deny));
        assert_eq!(choice_for(&prompt, "x"), None);
    }

    #[test]
    fn a_choice_the_question_does_not_offer_is_not_answered() {
        let prompt = ask(None);
        assert_eq!(choice_for(&prompt, "a"), None, "no rule to keep");
    }

    #[test]
    fn the_letters_are_the_ones_the_keymap_lists() {
        let row = crate::keymap::BINDINGS
            .iter()
            .find(|binding| binding.context == crate::keymap::Context::Question)
            .expect("the question's row");
        for choice in [Choice::AllowOnce, Choice::AllowForSession, Choice::Deny] {
            assert!(row.typed.contains(letter(choice)), "{choice:?}");
        }
    }

    #[test]
    fn why_is_the_reason_said_as_a_sentence() {
        assert_eq!(
            why_words("manual mode asks before edits"),
            "Manual mode asks before edits. Change the mode in the tray to be asked less, or more."
        );
    }
}
