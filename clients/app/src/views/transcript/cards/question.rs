//! The question card (`app.md` §9.11): a `warn` border, the title by verb
//! with the mode's reason and `why am I asked?`, what the call would do (a
//! diff through the transcript's block, `$ command in dir`, or one line), and
//! the three choices as buttons with their letters. It has the keyboard
//! while it is up: `y`, `a`, `n`, `↑↓` and `enter`, and `esc` is the safe
//! choice.

use std::rc::Rc;

use agent::present::{self, FileChange};
use agent::question::{ApprovalChoice, PermissionMode, Preview, Prompt, COMMAND_ROWS};
use capability_permission::Mode;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::super::diff::{self, EditFacts};
use crate::icons::Glyph;
use crate::keymap::{question_key, KeyName, QuestionKey};
use crate::theme::{highlight_theme, TextRole, Tokens, Type as _};
use crate::views::SessionView;

/// The question card's own state: the focus that gives it the keyboard,
/// and what it shows of the question it has met.
pub(super) struct QuestionCard {
    /// What has the keyboard while a question waits and nothing else is open
    /// over it: the question's card, so that `y a n`, the arrows and `esc`
    /// reach it (the composer is disabled).
    pub(super) focus: FocusHandle,
    /// `why am I asked?` is open.
    pub(super) why: bool,
    /// The question the card has met (by approval id), so what is made for a
    /// new one is made once.
    pub(super) met: Option<u64>,
    /// The diff the open question previews.
    pub(super) preview: Option<Rc<EditFacts>>,
    /// The question's diff shows past its fold.
    pub(super) whole: bool,
}

impl QuestionCard {
    pub(super) fn new(cx: &mut Context<SessionView>) -> Self {
        Self {
            focus: cx.focus_handle(),
            why: false,
            met: None,
            preview: None,
            whole: false,
        }
    }

    /// A new conversation: nothing of the question it met stays.
    pub(super) fn reset(&mut self) {
        self.why = false;
        self.met = None;
        self.preview = None;
        self.whole = false;
    }
}

/// The letter a choice is answered with.
pub(super) const fn letter(choice: ApprovalChoice) -> char {
    match choice {
        ApprovalChoice::AllowOnce => 'y',
        ApprovalChoice::AllowForSession => 'a',
        ApprovalChoice::Deny => 'n',
    }
}

/// The choice a letter answers with, if it is one the question offers.
pub(super) fn choice_for(prompt: &Prompt, key: char) -> Option<ApprovalChoice> {
    prompt
        .choices()
        .into_iter()
        .find(|choice| letter(*choice) == key)
}

/// The permission mode, as a question words its reason.
fn permission_mode(mode: Mode) -> PermissionMode {
    match mode {
        Mode::Manual => PermissionMode::Manual,
        Mode::Auto => PermissionMode::Auto,
        Mode::Bypass => PermissionMode::Bypass,
    }
}

/// The diff an edit's question previews, made once for the question.
pub(super) fn preview_of(prompt: &Prompt) -> Option<Rc<EditFacts>> {
    match &prompt.preview {
        Preview::File {
            path,
            before,
            after,
        } => Some(EditFacts::from_change(FileChange {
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
    let first = chars.next().map(|ch| ch.to_uppercase().collect::<String>());
    format!(
        "{}{}. Change the mode in the tray to be asked less, or more.",
        first.unwrap_or_default(),
        chars.as_str()
    )
}

pub(super) fn card(
    prompt: &Prompt,
    question: &QuestionCard,
    mode: Mode,
    tokens: &Tokens,
    mono: &SharedString,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let focus = &question.focus;
    let why = question.why;
    let preview = question.preview.clone();
    let whole = question.whole;
    let tokens = *tokens;
    let title = prompt.title();
    let reason = prompt.reason(permission_mode(mode));
    v_flex()
        .id("question")
        .test_support()
        .key_context("Question")
        .track_focus(focus)
        .on_key_down(
            cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                session_view.question_key(event, window, cx);
            }),
        )
        .aria_label(title.clone())
        .gap(px(10.))
        .px(px(14.))
        .py(px(12.))
        .bg(tokens.surface)
        .border_1()
        .border_color(tokens.warn)
        .rounded(px(10.))
        .slot(TextRole::Body, &tokens)
        .text_color(tokens.text)
        .child(head(&title, reason.as_deref(), &tokens, cx))
        .when_some(reason.filter(|_| why), |card, reason| {
            card.child(
                div()
                    .id("why-words")
                    .test_support()
                    .slot(TextRole::Meta, &tokens)
                    .text_color(tokens.muted)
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
                    .code(TextRole::Meta, &tokens, mono.clone())
                    .text_color(tokens.hint)
                    .children(
                        prompt
                            .reading_rows()
                            .iter()
                            .map(|row| div().whitespace_nowrap().child(row.clone())),
                    ),
            )
        })
        .child(body(prompt, preview, whole, &tokens, mono, cx))
        .child(choices(prompt, &tokens, cx))
        .into_any_element()
}

/// `⊘ Edit a file?` in `warn`, and on the right what asks and why.
fn head(
    title: &str,
    reason: Option<&str>,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl gpui_kit::IntoElement {
    let tokens = *tokens;
    h_flex()
        .items_baseline()
        .justify_between()
        .gap(px(12.))
        .child(
            h_flex()
                .gap(px(8.))
                .text_color(tokens.warn)
                .strong()
                .child(Glyph::Waiting.icon(&tokens))
                .child(title.to_string()),
        )
        .when_some(reason, |row, reason| {
            row.child(
                h_flex()
                    .gap(px(4.))
                    .slot(TextRole::Meta, &tokens)
                    .text_color(tokens.hint)
                    .child(format!("{reason} ·"))
                    .child(
                        div()
                            .id("why")
                            .test_support()
                            .cursor_pointer()
                            .aria_label("Why am I asked?")
                            .hover(move |link| link.text_color(tokens.text))
                            .on_click(cx.listener(|session_view, _, _, cx| {
                                session_view.transcript.cards.question.why =
                                    !session_view.transcript.cards.question.why;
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
    preview: Option<Rc<EditFacts>>,
    whole: bool,
    tokens: &Tokens,
    mono: &SharedString,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let tokens = *tokens;
    match &prompt.preview {
        Preview::File { .. } => match preview {
            Some(info) => {
                let theme = highlight_theme(cx);
                let shown = info.block(whole, &theme, &tokens);
                diff::render(
                    "question-diff",
                    &shown,
                    &tokens,
                    mono,
                    cx.listener(|session_view, _, _, cx| {
                        session_view.transcript.cards.question.whole = true;
                        cx.notify();
                    }),
                )
            }
            None => div().into_any_element(),
        },
        Preview::Command { lines, dir } => v_flex()
            .id("question-command")
            .test_support()
            .code(TextRole::Body, &tokens, mono.clone())
            .children(
                lines
                    .iter()
                    .take(COMMAND_ROWS)
                    .enumerate()
                    .map(|(at, line)| {
                        h_flex()
                            .gap(px(8.))
                            .child(div().text_color(tokens.muted).child(if at == 0 {
                                "$"
                            } else {
                                " "
                            }))
                            .child(div().strong().text_color(tokens.text).child(line.clone()))
                    }),
            )
            .when(lines.len() > COMMAND_ROWS, |col| {
                col.child(
                    div()
                        .pl(px(16.))
                        .text_color(tokens.hint)
                        .child(format!("… {} more lines", lines.len() - COMMAND_ROWS)),
                )
            })
            .child(
                div()
                    .pl(px(16.))
                    .text_color(tokens.hint)
                    .child(format!("in {dir}")),
            )
            // What made the gate judge the line risky, one row each.
            .children(prompt.risk_rows().into_iter().enumerate().map(|(at, row)| {
                div()
                    .id(("question-risk", at))
                    .test_support()
                    .aria_label(row.clone())
                    .pl(px(16.))
                    .text_color(tokens.warn)
                    .child(row)
            }))
            .into_any_element(),
        Preview::Summary(words) => div()
            .id("question-summary")
            .test_support()
            .slot(TextRole::Body, &tokens)
            .text_color(tokens.muted)
            .child(words.clone())
            .into_any_element(),
    }
}

/// The choices, one under the other: the label, its letter on the right, the
/// focused one bold on `raised`.
fn choices(
    prompt: &Prompt,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl gpui_kit::IntoElement {
    let tokens = *tokens;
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
                        ApprovalChoice::AllowOnce => present::ALLOW_ONCE.to_string(),
                        ApprovalChoice::AllowForSession => {
                            prompt.allow_for_session().unwrap_or_default()
                        }
                        ApprovalChoice::Deny => present::DENY_AND_SAY_WHY.to_string(),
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
                        .when(current, |row| row.bg(tokens.raised).strong())
                        .hover(move |row| row.bg(tokens.raised))
                        .on_click(cx.listener(move |session_view, _, window, cx| {
                            session_view.answer_question(choice, window, cx);
                        }))
                        .child(label)
                        .child(
                            div()
                                .text_color(tokens.hint)
                                .regular()
                                .child(letter(choice).to_string()),
                        )
                }),
        )
}

impl SessionView {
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
        if KeyName::Escape.is(keystroke) {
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
        let chosen = match question_key(keystroke) {
            QuestionKey::Move { down } => {
                prompt.move_focus(down);
                cx.notify();
                None
            }
            QuestionKey::Enter => Some(prompt.focused()),
            QuestionKey::Letter(key) => choice_for(prompt, key),
            QuestionKey::Other => None,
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
        assert_eq!(choice_for(&prompt, 'y'), Some(ApprovalChoice::AllowOnce));
        assert_eq!(
            choice_for(&prompt, 'a'),
            Some(ApprovalChoice::AllowForSession)
        );
        assert_eq!(choice_for(&prompt, 'n'), Some(ApprovalChoice::Deny));
        assert_eq!(choice_for(&prompt, 'x'), None);
    }

    #[test]
    fn a_choice_the_question_does_not_offer_is_not_answered() {
        let prompt = ask(None);
        assert_eq!(choice_for(&prompt, 'a'), None, "no rule to keep");
    }

    #[test]
    fn the_letters_are_the_ones_the_keymap_lists() {
        let row = crate::keymap::BINDINGS
            .iter()
            .find(|binding| binding.context == crate::keymap::Context::Question)
            .expect("the question's row");
        for choice in [
            ApprovalChoice::AllowOnce,
            ApprovalChoice::AllowForSession,
            ApprovalChoice::Deny,
        ] {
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
