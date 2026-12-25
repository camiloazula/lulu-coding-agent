//! The marks the Plugins page draws with: a section's title, a labelled
//! line, words beside their buttons, a plugin's tile and pill, its titles,
//! a labelled button, an install's report, and an inline panel.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, Hsla as Paint, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use lulu_sdk::capabilities::plugins::sheet::PillTone;

use super::{Report, LABEL, REPORT_ID, TILE};
use crate::theme::{space, TextRole, TextSize, Tokens, Type as _};
use crate::views::settings::kit::{self, Tone};

/// A section's title row: its heading, and a quiet note at the right.
pub(super) fn section_title(heading: &str, aside: Option<String>, tokens: &Tokens) -> AnyElement {
    h_flex()
        .items_baseline()
        .justify_between()
        .gap(px(space::MEDIUM))
        .child(div().flex_none().child(kit::heading(heading, tokens)))
        .children(aside.map(|aside| {
            div()
                .min_w_0()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .truncate()
                .child(aside)
        }))
        .into_any_element()
}

/// Which of `of` colours `name` takes: FNV-1a, which does not change between
/// runs or builds the way a `HashMap`'s hasher does, its high half folded
/// into the low one: FNV-1a's low bits depend on the low bits of each byte
/// only, so `% 8` alone gives most names of one shape one colour.
pub(super) fn tint_index(name: &str, of: usize) -> usize {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    (hash ^ (hash >> 16)) as usize % of
}

/// What a label is lowered by beside a value that starts with a control (a
/// box, a button), so the label's words sit level with the control's.
pub(super) fn control_lead(size: TextSize) -> f32 {
    (space::control(size) - TextRole::Meta.line_at(size)) / 2.
}

/// One line of a plugin's opened row: its label in `hint` in a column of its
/// own, lowered by `lead`, then what it says, which takes the rest of the
/// width and wraps there.
pub(super) fn line(label: &str, lead: f32, value: AnyElement, tokens: &Tokens) -> AnyElement {
    h_flex()
        .items_start()
        .gap(px(space::MEDIUM))
        .child(
            div()
                .w(px(LABEL))
                .flex_none()
                .pt(px(lead))
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .child(label.to_string()),
        )
        .child(div().flex_1().min_w_0().child(value))
        .into_any_element()
}

/// Words with the buttons that act on them at the right of the same line; in
/// a narrow window the buttons go under the words. The words keep a
/// control's height either way, so the line's label sits level with them.
pub(super) fn beside(words: AnyElement, buttons: Vec<AnyElement>, tokens: &Tokens) -> AnyElement {
    h_flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(space::SMALL))
        .child(
            h_flex()
                .min_w_0()
                .min_h(px(space::control(tokens.size)))
                .items_center()
                .child(words),
        )
        .child(
            h_flex()
                .flex_none()
                .items_center()
                .gap(px(space::SMALL))
                .children(buttons),
        )
        .into_any_element()
}

/// The two letters on a plugin's tile: the first letter of each of the name's
/// first two parts (`lulu-brave` is `LB`, `redact.paths` is `RP`), so the
/// plugins of one family do not all wear its letter. A name of one part has
/// one letter, and a name with no letter or digit in it (a folder the loader
/// rejected may be named anything) wears its first character.
pub(super) fn initials(name: &str) -> String {
    let letters: String = name
        .split(|ch: char| !ch.is_alphanumeric())
        .filter_map(|part| part.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        // One letter may be two in capitals (`ß`): the tile has room for two.
        .take(2)
        .collect();
    if letters.is_empty() {
        name.chars().take(1).collect()
    } else {
        letters
    }
}

/// A plugin's tile: its [`initials`] on a square tinted by its name.
pub(super) fn tile(name: &str, tokens: &Tokens) -> AnyElement {
    let tint = tokens.tint(tint_index(name, Tokens::TINTS));
    div()
        .flex_none()
        .size(px(TILE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(tokens.wash(tint))
        .text_color(tint)
        .slot(TextRole::Meta, tokens)
        .strong()
        .child(initials(name))
        .into_any_element()
}

/// A small badge: a state beside a name, or a version.
pub(super) fn pill_element(
    id: (&'static str, usize),
    text: &str,
    tone: PillTone,
    tokens: &Tokens,
) -> AnyElement {
    let (word, fill) = match tone {
        PillTone::Quiet => (tokens.muted, tokens.raised),
        PillTone::Attention => (tokens.warn, tokens.wash(tokens.warn)),
        PillTone::Failed => (tokens.err, tokens.wash(tokens.err)),
    };
    div()
        .id(id)
        .test_support()
        .aria_label(text.to_string())
        .flex_none()
        .slot(TextRole::Meta, tokens)
        .px(px(8.))
        .rounded(px(10.))
        .bg(fill)
        .text_color(word)
        .child(text.to_string())
        .into_any_element()
}

/// The name, in `colour`, with its badge, over a one-line description that
/// ends in an ellipsis when it is long.
pub(super) fn titles(
    name: &str,
    colour: Paint,
    pill: Option<AnyElement>,
    description: &str,
    tokens: &Tokens,
) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(
            h_flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(
                    div()
                        .text_color(colour)
                        .strong()
                        .truncate()
                        .child(name.to_string()),
                )
                .children(pill),
        )
        .when(!description.is_empty(), |titles| {
            titles.child(
                div()
                    .slot(TextRole::Meta, tokens)
                    .text_color(tokens.muted)
                    .truncate()
                    .child(description.to_string()),
            )
        })
        .into_any_element()
}

/// A 30 px button with an icon before its label.
pub(super) fn labelled_button(
    id: impl Into<gpui_kit::ElementId>,
    icon: Option<gpui_kit::component::Icon>,
    label: &str,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let raised = tokens.raised;
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(space::control(tokens.size)))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .text_color(tokens.text)
        .strong()
        .cursor_pointer()
        .hover(move |button| button.bg(raised))
        .aria_label(label.to_string())
        .children(icon)
        .child(label.to_string())
        .on_click(on_click)
        .into_any_element()
}

/// The lines of an install's report: what the capability says, in `err` when
/// the plugin's check failed or nothing was installed.
pub(super) fn report_lines(report: &Report, tokens: &Tokens) -> AnyElement {
    // A report quotes the plugin and git: what a reader would obey, or would
    // not see, goes.
    let shown = |line: &str| agent::capabilities_core::strip_hidden(line).into_owned();
    let (lines, tone) = match report {
        Report::Added { lines, failed } => (
            lines.iter().map(|line| shown(line)).collect(),
            if *failed { Tone::Err } else { Tone::Muted },
        ),
        Report::Refused(why) => (vec![shown(why)], Tone::Err),
    };
    v_flex()
        .id("plugins-report")
        .test_support()
        .gap(px(2.))
        .children(
            lines
                .into_iter()
                .enumerate()
                .map(|(at, line)| kit::note((REPORT_ID, at), line, tone, tokens)),
        )
        .into_any_element()
}

/// An inline panel under the header: a title, a field, the choice of where,
/// its buttons and, when there is one, a report.
pub(super) struct InlinePanel {
    pub(super) id: &'static str,
    pub(super) title: &'static str,
    pub(super) field: AnyElement,
    pub(super) choices: Vec<AnyElement>,
    pub(super) buttons: gpui_kit::Div,
    pub(super) report: Option<AnyElement>,
}

/// Draw an inline panel in `tokens`.
pub(super) fn panel(panel: InlinePanel, tokens: &Tokens) -> AnyElement {
    let InlinePanel {
        id,
        title,
        field,
        choices,
        buttons,
        report,
    } = panel;
    v_flex()
        .id(id)
        .test_support()
        .gap(px(space::MEDIUM))
        .p(px(space::LARGE))
        .rounded(px(10.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .child(div().strong().child(title.to_string()))
        .child(field)
        .child(v_flex().gap(px(2.)).children(choices))
        .child(buttons)
        .children(report)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn a_tile_wears_the_first_letter_of_the_names_first_two_parts() {
        for (name, letters) in [
            ("lulu-brave", "LB"),
            ("lulu-chrome", "LC"),
            ("redact-paths", "RP"),
            ("x.y-z", "XY"),
            ("turn", "T"),
            ("a--b", "AB"),
            ("ßx-y", "SS"),
            ("---", "-"),
            ("", ""),
        ] {
            assert_eq!(initials(name), letters, "{name}");
        }
    }

    #[test]
    fn a_tile_keeps_its_colour_between_runs() {
        // FNV-1a over the name: these indexes are what every build gives.
        assert_eq!(tint_index("", 8), 1);
        assert_eq!(tint_index("lulu-chrome", 8), tint_index("lulu-chrome", 8));
        for name in ["a", "lulu-chrome", "redact-paths", "turn-log", "x.y-z"] {
            assert!(tint_index(name, 8) < 8, "{name}");
        }
        let spread: HashSet<usize> = (0..40)
            .map(|n| tint_index(&format!("plugin-{n}"), 8))
            .collect();
        assert!(spread.len() >= 5, "{spread:?}");
        // Names whose bytes differ only above their low three bits (`a`, `i`,
        // `q` and `y` all end in `001`) do not all take one colour, as
        // FNV-1a's low bits alone would give them.
        let shapes: HashSet<usize> = ["ab", "ib", "qb", "yb"]
            .into_iter()
            .map(|name| tint_index(name, 8))
            .collect();
        assert!(shapes.len() >= 3, "{shapes:?}");
    }
}
