//! The keys an MCP server is owed, as fields (`app.md` §10, Integrations and
//! Plugins): `agent::server_keys` is the row model and the one write; this
//! draws a key as a masked box under its label, with the key's state in a
//! word and the address to get it at under the box, and **Forget** beside a
//! key that is kept: under the plugin on the Plugins page (which labels the
//! box itself), under the server on the MCP servers page, and under the plugin
//! on the Web search page. The words `/status` prints (`key missing: <label>`)
//! are for where nothing names the key beside them; here the label does.
//!
//! Where the person left the OS keyring off (`key_store: env`) a key is read
//! from lulu's environment and there is nothing to type: the field is one
//! read-only line that says where it comes from and whether it is set (`From
//! $BRAVE_API_KEY · set`, or `From $BRAVE_API_KEY · not set — export it before
//! starting lulu`), with no box, no eye and no **Forget**. A plugin's key is
//! read from no variable until the person allows it: its line says `Not read
//! until you allow it: Use $BRAVE_API_KEY` and the button of that name writes
//! the mapping to their own config (the one consent), after which `Stop
//! using $BRAVE_API_KEY` takes it back.
//!
//! The key is typed into a masked box that starts empty and is written when
//! the box is left (`enter` or focus away); the box then empties, so the key is
//! never on screen. The keyring is written on a thread of its own, off the
//! window's: the book answers through the bridge, and the page says `saving`
//! until it has.

use std::collections::HashMap;

use agent::server_keys::{KeyRow, KeyState, KEY_ROW};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, ElementId, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::kit::{self, ButtonPurpose, Tone};
use super::{SettingsSheet, TextBox};
use crate::theme::{TextRole, Type as _};

/// The masked boxes of a list of keys, brought for one frame and keyed as
/// the field book keys them (`i.` and the row's id), with whether each key's
/// label is drawn over its box. A key read from the environment has no box.
pub(super) struct KeyBoxes {
    labelled: bool,
    boxes: HashMap<String, Entity<InputState>>,
}

impl KeyBoxes {
    /// The boxes of `rows`, for fields that each draw their key's label over
    /// the box: the empty box says what to do with it.
    pub(super) fn labelled(
        settings: &mut SettingsSheet,
        rows: &[KeyRow],
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        Self::of(settings, rows, true, window, cx)
    }

    /// The boxes of `rows`, for a place that labels them itself (a plugin's
    /// opened row): the empty box names its key instead.
    pub(super) fn unlabelled(
        settings: &mut SettingsSheet,
        rows: &[KeyRow],
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        Self::of(settings, rows, false, window, cx)
    }

    fn of(
        settings: &mut SettingsSheet,
        rows: &[KeyRow],
        labelled: bool,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let mut boxes = HashMap::new();
        for row in rows.iter().filter(|row| !row.read_only()) {
            // The empty box says what to do with it under a label that names
            // the key, and names the key where no label does. It never says
            // the key's state: the line under it does, once.
            let asks = match (labelled, row.is_set()) {
                (true, true) => PASTE_NEW,
                (true, false) => PASTE,
                (false, _) => row.label(),
            };
            let id = format!("i.{}", row.id());
            let state = settings.field(
                TextBox {
                    id: &id,
                    value: "",
                    placeholder: asks,
                    masked: true,
                },
                window,
                cx,
            );
            boxes.insert(id, state);
        }
        Self { labelled, boxes }
    }

    /// The fields of `rows`, one after the other: each key's masked box (its
    /// label over it when labelled), the key's state and the address to get
    /// it at under the box, and, for a key that is kept, **Forget** beside it.
    pub(super) fn draw(
        &self,
        settings: &SettingsSheet,
        rows: &[KeyRow],
        tokens: &crate::theme::Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> Vec<AnyElement> {
        rows.iter()
            .map(|row| self.key_field(settings, row, tokens, cx))
            .collect()
    }

    fn key_field(
        &self,
        settings: &SettingsSheet,
        row: &KeyRow,
        tokens: &crate::theme::Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let id = row.id();
        let labelled = self.labelled;
        if row.read_only() {
            return Self::key_line(row, labelled, tokens, cx);
        }
        let state = &self.boxes[&format!("i.{id}")];
        let forget = row.is_set().then(|| {
            let forget = id.clone();
            kit::button(
                (ElementId::from("server-key-forget"), id.clone()),
                "Forget",
                ButtonPurpose::Plain,
                tokens,
                cx.listener(move |settings, _, _, cx| settings.forget_server_key(&forget, cx)),
            )
        });
        let control = h_flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().child(kit::secret_box(
                state,
                row.label().to_string(),
                row.label().to_string(),
                settings.reach_of(&format!("i.{id}")),
                tokens,
                cx,
            )))
            .children(forget);
        // Under the box: the key's state, then the address to get one at; in
        // `err` when the server cannot be called for want of it.
        let words = match row.hint() {
            Some(hint) => format!("{} · {hint}", row.state_words()),
            None => row.state_words(),
        };
        let tone = if row.blocks_calls() || row.state == KeyState::Unreadable {
            Tone::Err
        } else {
            Tone::Hint
        };
        let field: ElementId = (ElementId::from("server-key"), id).into();
        if labelled {
            return kit::field(field, row.label(), control, Some((words, tone)), tokens);
        }
        v_flex()
            .id(field.clone())
            .test_support()
            .gap(px(6.))
            .child(control)
            .child(
                div()
                    .id((field, "note"))
                    .test_support()
                    .aria_label(words.clone())
                    .slot(TextRole::Meta, tokens)
                    .text_color(tone.colour(tokens))
                    .child(words),
            )
            .into_any_element()
    }

    /// A key read from the environment, as one read-only line: where it comes
    /// from and whether it is set, in `err` while the server cannot be called
    /// for want of it, and the address to get it at under the line. Nothing to
    /// type, show or forget.
    fn key_line(
        row: &KeyRow,
        labelled: bool,
        tokens: &crate::theme::Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let id = row.id();
        let words = row.state_words();
        let tone = if row.blocks_calls() || row.variable().is_none() && row.awaiting().is_none() {
            Tone::Err
        } else if row.is_set() {
            Tone::Text
        } else {
            Tone::Muted
        };
        // A plugin's key waits for the person: the button is their consent,
        // and the allowance they gave can be taken back.
        let action = row
            .use_label()
            .map(|label| (label, true))
            .or_else(|| row.stop_label().map(|label| (label, false)))
            .map(|(label, allow)| {
                let row_id = id.clone();
                kit::button(
                    (ElementId::from("server-key-use"), id.clone()),
                    &label,
                    ButtonPurpose::Plain,
                    tokens,
                    cx.listener(move |settings, _, _, cx| {
                        settings.use_server_key(&row_id, allow, cx);
                    }),
                )
            });
        let field: ElementId = (ElementId::from("server-key"), id).into();
        let line = div()
            .id((field.clone(), "line"))
            .test_support()
            .aria_label(words.clone())
            .slot(TextRole::Ui, tokens)
            .text_color(tone.colour(tokens))
            .child(words);
        let line = h_flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().child(line))
            .children(action);
        let hint = row.hint();
        if labelled {
            return kit::field(
                field,
                row.label(),
                line,
                hint.map(|hint| (hint, Tone::Hint)),
                tokens,
            );
        }
        v_flex()
            .id(field.clone())
            .test_support()
            .gap(px(6.))
            .child(line)
            .children(hint.map(|hint| kit::note((field, "hint"), hint, Tone::Hint, tokens)))
            .into_any_element()
    }
}

/// What a key's empty box says under its label: what to do with it.
const PASTE: &str = "Paste the key";
/// The same for a key that is kept: a new one replaces it.
const PASTE_NEW: &str = "Paste a new key";

/// Whether a field's id is a key's box.
#[must_use]
pub(super) fn is_key_field(field: &str) -> bool {
    field.starts_with(KEY_ROW)
}
