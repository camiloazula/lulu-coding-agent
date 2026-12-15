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

use agent::capabilities_core::{SecretEnv, ServerSecrets};
use agent::server_keys::{find_row, key_rows, KeyBook, KeyRow, KeyState, KEY_ROW};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, ElementId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::kit::{self, ButtonPurpose, Tone};
use super::SettingsSheet;
use crate::theme::{TextRole, Type as _};

impl SettingsSheet {
    /// The book of the keys servers are owed.
    pub(super) fn key_book(&self) -> KeyBook {
        self.backend.saver.server_keys()
    }

    /// Have the book wake the window when an answer lands (a read of a key
    /// finished), through the bridge's channel, so the page draws it.
    pub(super) fn watch_keys(&self, cx: &mut Context<Self>) {
        let (tx, mut rx) = crate::bridge::channel::<()>();
        self.key_book().on_change(move || {
            let _ = tx.send(());
        });
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while rx.next().await.is_some() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The keys every server declares: those of the servers the user
    /// configured, then the plugins' (once each).
    pub(super) fn declared_keys(&mut self, cx: &gpui_kit::App) -> Vec<ServerSecrets> {
        let mut declared = agent::mcp_config::server_secrets(&self.backend.saver.global());
        for entry in &self.plugins_found(cx).entries {
            for secrets in &entry.secrets {
                if !declared.iter().any(|held| held.server == secrets.server) {
                    declared.push(secrets.clone());
                }
            }
        }
        declared
    }

    /// The key rows of the servers `declared` lists, as the book knows them.
    pub(super) fn keys_of(&self, declared: &[ServerSecrets]) -> Vec<KeyRow> {
        key_rows(
            declared,
            &self.key_book(),
            &SecretEnv::of_config(&self.backend.saver.global()),
        )
    }

    /// A key written or forgotten: the keyring is answered off the window's
    /// thread, and the page says what happened.
    fn edit_key(&mut self, row_id: &str, typed: String, cx: &mut Context<Self>) {
        let declared = self.declared_keys(cx);
        let rows = self.keys_of(&declared);
        let Some(row) = find_row(&rows, row_id).cloned() else {
            return;
        };
        let book = self.key_book();
        let work = self
            .backend
            .bridge
            .run(async move { book.edit(&row, &typed).await });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |settings, cx| match outcome {
                Ok(said) if said.failed => settings.say(Tone::Err, said.text, cx),
                Ok(said) => settings.say(Tone::Muted, said.text, cx),
                Err(failed) => settings.say(Tone::Err, failed.to_string(), cx),
            });
        })
        .detach();
        cx.notify();
    }

    /// A key's box was left holding `typed`: write it (an empty box is no
    /// edit: the box is empty until a key is typed in it).
    pub(super) fn save_server_key(&mut self, row_id: &str, typed: &str, cx: &mut Context<Self>) {
        if typed.trim().is_empty() {
            return;
        }
        self.edit_key(row_id, typed.to_string(), cx);
    }

    /// **Use $VAR** (`allow`) or **Stop using $VAR** on a plugin's key where
    /// the keyring is off: the person's one act that lets lulu read the key
    /// from its environment, written to their own config; the servers start
    /// again with it.
    fn use_server_key(&mut self, row_id: &str, allow: bool, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let declared = self.declared_keys(cx);
        let rows = self.keys_of(&declared);
        let Some(row) = find_row(&rows, row_id).cloned() else {
            return;
        };
        if allow && row.awaiting().is_none() || !allow && !row.can_stop_using() {
            return;
        }
        let said = if allow {
            row.allowed_words()
        } else {
            row.stopped_words()
        };
        self.backend.saver.change(|cfg| {
            if allow {
                row.allow(cfg);
            } else {
                row.stop_using(cfg);
            }
        });
        self.saved(Some(said), Vec::new(), cx);
    }

    /// **Forget** on a key that is kept.
    fn forget_server_key(&mut self, row_id: &str, cx: &mut Context<Self>) {
        self.edit_key(row_id, String::new(), cx);
    }

    /// The fields of `rows`, one after the other: each key's label over its
    /// masked box, the key's state and the address to get it at under the
    /// box, and, for a key that is kept, **Forget** beside it.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn key_fields(
        &mut self,
        rows: &[KeyRow],
        t: &crate::theme::Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        rows.iter()
            .map(|row| self.key_field(row, true, t, window, cx))
            .collect()
    }

    /// [`Self::key_fields`] with no label over each box, for a place that
    /// labels them itself (a plugin's opened row): the empty box names its
    /// key instead.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn key_boxes(
        &mut self,
        rows: &[KeyRow],
        t: &crate::theme::Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        rows.iter()
            .map(|row| self.key_field(row, false, t, window, cx))
            .collect()
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn key_field(
        &mut self,
        row: &KeyRow,
        labelled: bool,
        t: &crate::theme::Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.id();
        if row.read_only() {
            return self.key_line(row, labelled, t, cx);
        }
        // The empty box says what to do with it under a label that names the
        // key, and names the key where no label does. It never says the key's
        // state: the line under it does, once.
        let asks = match (labelled, row.is_set()) {
            (true, true) => PASTE_NEW,
            (true, false) => PASTE,
            (false, _) => row.label(),
        };
        let state = self.field(&format!("i.{id}"), "", asks, true, window, cx);
        let forget = row.is_set().then(|| {
            let forget = id.clone();
            kit::button(
                (ElementId::from("server-key-forget"), id.clone()),
                "Forget",
                ButtonPurpose::Plain,
                t,
                cx.listener(move |settings, _, _, cx| settings.forget_server_key(&forget, cx)),
            )
        });
        let control = h_flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().child(kit::secret_box(
                &state,
                row.label().to_string(),
                row.label().to_string(),
                self.reach_of(&format!("i.{id}")),
                t,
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
            return kit::field(field, row.label(), control, Some((words, tone)), t);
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
                    .slot(TextRole::Meta, t)
                    .text_color(tone.colour(t))
                    .child(words),
            )
            .into_any_element()
    }
}

impl SettingsSheet {
    /// A key read from the environment, as one read-only line: where it comes
    /// from and whether it is set, in `err` while the server cannot be called
    /// for want of it, and the address to get it at under the line. Nothing to
    /// type, show or forget.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn key_line(
        &self,
        row: &KeyRow,
        labelled: bool,
        t: &crate::theme::Tokens,
        cx: &mut Context<Self>,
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
                    t,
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
            .slot(TextRole::Ui, t)
            .text_color(tone.colour(t))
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
                t,
            );
        }
        v_flex()
            .id(field.clone())
            .test_support()
            .gap(px(6.))
            .child(line)
            .children(hint.map(|hint| kit::note((field, "hint"), hint, Tone::Hint, t)))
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
