//! The keys an MCP server is owed, as fields (`app.md` §10, Integrations and
//! Plugins): `agent::server_keys` is the row model and the one write; this
//! draws a key as a masked box over the note `/status` prints, with the
//! address to get it at under it and **Forget** beside a key that is kept,
//! under the plugin on the Plugins page, under the server on the MCP servers
//! page, and under the plugin on the Web search page.
//!
//! The key is typed into a masked box that starts empty and is written when
//! the box is left (`enter` or focus away); the box then empties, so the key is
//! never on screen. The keyring is written on a thread of its own, off the
//! window's: the book answers through the bridge, and the page says `saving`
//! until it has.

use agent::capabilities_core::ServerSecrets;
use agent::server_keys::{find_row, key_rows, KeyBook, KeyRow, KEY_ROW};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, ElementId, IntoElement as _, ParentElement as _, Styled as _,
    Window,
};

use super::kit::{self, Kind, Tone};
use super::SettingsSheet;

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
        key_rows(declared, &self.key_book())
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

    /// **Forget** on a key that is kept.
    fn forget_server_key(&mut self, row_id: &str, cx: &mut Context<Self>) {
        self.edit_key(row_id, String::new(), cx);
    }

    /// The fields of `rows`, one after the other: each key's masked box (its
    /// note in the box while it is empty, the address to get the key at under
    /// it) and, for a key that is kept, **Forget**.
    pub(super) fn key_fields(
        &mut self,
        rows: &[KeyRow],
        t: &crate::theme::Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        rows.iter()
            .map(|row| self.key_field(row, t, window, cx))
            .collect()
    }

    fn key_field(
        &mut self,
        row: &KeyRow,
        t: &crate::theme::Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.id();
        let state = self.field(&format!("i.{id}"), "", &row.value_text(), true, window, cx);
        // What is under the box: the address to get the key at, or, for a key
        // the server cannot be called without, what is missing.
        let detail = match (row.hint(), row.blocks_calls()) {
            (Some(hint), true) => Some((format!("{} · {hint}", row.value_text()), Tone::Err)),
            (None, true) => Some((row.value_text(), Tone::Err)),
            (Some(hint), false) => Some((hint, Tone::Hint)),
            (None, false) => None,
        };
        let field = kit::field(
            (ElementId::from("server-key"), id.clone()),
            row.label(),
            kit::input_box(&state, row.label().to_string()),
            detail,
            t,
        );
        if !row.is_set() {
            return field;
        }
        let forget = id.clone();
        h_flex()
            .items_start()
            .gap(px(10.))
            .child(v_flex().flex_1().min_w_0().child(field))
            .child(div().pt(px(26.)).child(kit::button(
                (ElementId::from("server-key-forget"), id),
                "Forget",
                Kind::Plain,
                t,
                cx.listener(move |settings, _, _, cx| settings.forget_server_key(&forget, cx)),
            )))
            .into_any_element()
    }
}

/// Whether a field's id is a key's box.
#[must_use]
pub(super) fn is_key_field(field: &str) -> bool {
    field.starts_with(KEY_ROW)
}
