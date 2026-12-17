//! What one frame of an open MCP server's form shows: the server, its state,
//! the boxes of its fields and the keys it is owed; and the form drawn from
//! them. A server a plugin bundles has no fields of its own: its form is its
//! status and its keys.

use std::collections::HashMap;

use agent::mcp_config::{self, ServerForm, ServerFormKind, ServerState};
use agent::server_keys::KeyRow;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::{mcp_key, MCP_TRUSTED};
use crate::theme::Tokens;
use crate::views::settings::keys::KeyBoxes;
use crate::views::settings::kit::{self, ButtonPurpose, Tone};
use crate::views::settings::{SettingsSheet, TextBox};

/// What one frame of an open server's form shows.
pub(super) struct ServerFormShown {
    /// The server's form; `None` for a server a plugin bundles.
    form: Option<ServerForm>,
    /// The name people read of a server a plugin bundles.
    name: String,
    state: ServerState,
    /// The keys the server is owed, and their boxes.
    keys: Vec<KeyRow>,
    key_boxes: KeyBoxes,
    /// The boxes of the form's text and seconds fields, keyed as the field
    /// book keys them.
    boxes: HashMap<String, Entity<InputState>>,
}

impl ServerFormShown {
    /// What the form of a server of the config's shows now: the box of each
    /// of its text and seconds fields, in the form's order, then its keys'.
    pub(super) fn of(
        settings: &mut SettingsSheet,
        form: ServerForm,
        state: ServerState,
        keys: Vec<KeyRow>,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let mut boxes = HashMap::new();
        for field in &form.fields {
            let (input_id, placeholder, masked) = match &field.kind {
                ServerFormKind::Text {
                    field: typed,
                    secret,
                } => (
                    format!("i.{}", mcp_key(*typed)),
                    agent::present::Unset::NotSet.render(),
                    *secret,
                ),
                ServerFormKind::Seconds {
                    field: typed,
                    default_words,
                    ..
                } => (
                    format!("i.{}", mcp_key(*typed)),
                    agent::present::Unset::Default(Some(default_words)).render(),
                    false,
                ),
                ServerFormKind::Transport { .. }
                | ServerFormKind::Trusted { .. }
                | ServerFormKind::Delete { .. } => continue,
            };
            let state = settings.field(
                TextBox {
                    id: &input_id,
                    value: &field.value,
                    placeholder: &placeholder,
                    masked,
                },
                window,
                cx,
            );
            boxes.insert(input_id, state);
        }
        let key_boxes = KeyBoxes::labelled(settings, &keys, window, cx);
        Self {
            form: Some(form),
            name: String::new(),
            state,
            keys,
            key_boxes,
            boxes,
        }
    }

    /// What the form of the server called `name` that a plugin bundles shows
    /// now: the boxes of its keys.
    pub(super) fn of_plugin_server(
        settings: &mut SettingsSheet,
        name: String,
        state: ServerState,
        keys: Vec<KeyRow>,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let key_boxes = KeyBoxes::labelled(settings, &keys, window, cx);
        Self {
            form: None,
            name,
            state,
            keys,
            key_boxes,
            boxes: HashMap::new(),
        }
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(super) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let Some(form) = &self.form else {
            return self.draw_plugin_server(settings, tokens, cx);
        };
        let asking = settings.mcp_servers.asking_delete;
        let status = settings.mcp_status(&self.state, crate::theme::mono(cx), tokens, cx);
        let mut fields: Vec<AnyElement> = Vec::new();
        let mut delete_words = String::new();
        for (at, field) in form.fields.iter().enumerate() {
            match &field.kind {
                ServerFormKind::Text {
                    field: typed,
                    secret,
                } => {
                    let input_id = format!("i.{}", mcp_key(*typed));
                    let state = &self.boxes[&input_id];
                    let control = if *secret {
                        let reach = settings.reach_of(&input_id);
                        kit::secret_box(state, input_id, field.label.clone(), reach, tokens, cx)
                            .into_any_element()
                    } else {
                        kit::input_box_keyed(state, input_id, field.label.clone(), tokens)
                            .into_any_element()
                    };
                    fields.push(kit::field(
                        mcp_key(*typed),
                        &field.label,
                        control,
                        (!field.detail.is_empty()).then(|| (field.detail.clone(), Tone::Hint)),
                        tokens,
                    ));
                }
                ServerFormKind::Transport { transport, chosen } => {
                    let (id, next) = (form.id.clone(), *transport);
                    fields.push(kit::choice(
                        ("mcp-transport", at),
                        &field.label,
                        &field.detail,
                        *chosen,
                        tokens,
                        cx.listener(move |settings, _, _, cx| {
                            if settings.refuse_while_busy(cx) {
                                return;
                            }
                            let saver = settings.backend.saver.clone();
                            let changed = saver.with_docs(|cfg, global, writer| {
                                mcp_config::set_transport(&id, next, cfg, global, writer)
                            });
                            if changed {
                                settings.resync_fields("i.mcp");
                                settings.mcp_changed(mcp_config::transport_notice(next), cx);
                            }
                        }),
                    ));
                }
                ServerFormKind::Trusted { on } => {
                    let id = form.id.clone();
                    fields.push(kit::rows(
                        vec![kit::row(
                            MCP_TRUSTED,
                            &field.label,
                            kit::switch(
                                ("mcp-trusted", at),
                                *on,
                                &field.label,
                                tokens,
                                SettingsSheet::on_switch(cx, move |settings, _, cx| {
                                    if settings.refuse_while_busy(cx) {
                                        return;
                                    }
                                    let saver = settings.backend.saver.clone();
                                    let words = saver.with_docs(|cfg, global, writer| {
                                        mcp_config::toggle_trusted(&id, cfg, global, writer)
                                    });
                                    settings.mcp_changed(words, cx);
                                }),
                            ),
                            Some(&field.detail),
                            tokens,
                        )],
                        tokens,
                    ));
                }
                ServerFormKind::Seconds { field: typed, .. } => {
                    let state = &self.boxes[&format!("i.{}", mcp_key(*typed))];
                    fields.push(kit::field(
                        mcp_key(*typed),
                        &format!("{} ({})", field.label, mcp_config::SECONDS_UNIT),
                        kit::input_box_keyed(
                            state,
                            format!("i.{}", mcp_key(*typed)),
                            field.label.clone(),
                            tokens,
                        ),
                        Some((field.detail.clone(), Tone::Hint)),
                        tokens,
                    ));
                }
                ServerFormKind::Delete { asking: words } => delete_words.clone_from(words),
            }
        }
        let key_fields = self.key_boxes.draw(settings, &self.keys, tokens, cx);
        let bar = if asking {
            h_flex()
                .gap(px(10.))
                .items_center()
                .child(
                    div()
                        .text_color(tokens.err)
                        .child(format!("{delete_words}?")),
                )
                .child(div().flex_1())
                .child(kit::button(
                    "mcp-delete-confirm",
                    "Delete",
                    ButtonPurpose::Danger,
                    tokens,
                    cx.listener(|settings, _, _, cx| settings.delete_mcp(cx)),
                ))
                .child(kit::button(
                    "mcp-delete-keep",
                    "Keep",
                    ButtonPurpose::Plain,
                    tokens,
                    cx.listener(|settings, _, _, cx| {
                        settings.mcp_servers.asking_delete = false;
                        cx.notify();
                    }),
                ))
        } else {
            h_flex().child(div().flex_1()).child(kit::button(
                "mcp-delete",
                "Delete server…",
                ButtonPurpose::Danger,
                tokens,
                cx.listener(|settings, _, _, cx| {
                    settings.mcp_servers.asking_delete = true;
                    cx.notify();
                }),
            ))
        };
        v_flex()
            .id("mcp-form")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(28.))
            .py(px(22.))
            .gap(px(14.))
            .overflow_y_scroll()
            .track_scroll(&settings.scroll)
            .child(kit::title(mcp_config::form_title(&form.id), tokens))
            .child(status)
            .child(v_flex().gap(px(12.)).children(fields))
            .children((!key_fields.is_empty()).then(|| v_flex().gap(px(12.)).children(key_fields)))
            .child(bar)
            .into_any_element()
    }

    /// The form of the server called `name` (a name people read, not its id)
    /// that a plugin bundles: the plugin owns its command, so the form is its
    /// status and the keys it is owed. Where to change
    /// the rest is said under them.
    fn draw_plugin_server(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let name = &self.name;
        let status = settings.mcp_status(&self.state, crate::theme::mono(cx), tokens, cx);
        let key_fields = self.key_boxes.draw(settings, &self.keys, tokens, cx);
        v_flex()
            .id("mcp-form")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(28.))
            .py(px(22.))
            .gap(px(14.))
            .overflow_y_scroll()
            .track_scroll(&settings.scroll)
            .child(kit::title(mcp_config::form_title(name), tokens))
            .child(status)
            .child(v_flex().gap(px(12.)).children(key_fields))
            .child(kit::note(
                "mcp-plugin-note",
                "This server comes with a plugin: its command is on the Plugins page.",
                Tone::Hint,
                tokens,
            ))
            .into_any_element()
    }
}
