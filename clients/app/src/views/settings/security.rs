//! Settings › Security (`app.md` §10): the sandbox's switches, the permission
//! mode, and what the guards, the protected places and the key store are, in
//! the words of the SDK's page (`agent::commands::security`), the same the
//! terminal's Security tab and an editor's report show.
//!
//! The sandbox's switches are the io capability's own settings, so a change
//! is saved by the one writer the Capabilities page uses
//! (`capability_rows::set_setting`, through `flip_setting` and the field the
//! page's `leave_field` routes by its `i.set:` id); the mode is the
//! Permissions page's choice, saved the same way. What the page only states
//! (the guards, the folders, the keyring) is a plain row under its heading:
//! nothing in it can be changed, so the search takes you to the heading.

use agent::capability_rows::SettingFieldKind;
use agent::commands::security::{
    self, Kind as RowKind, Page, Place, KEYS_ROW, MODE_GROUP, MODE_ROW, SANDBOX_GROUP,
};
use agent::config::KeyStore;
use agent::present::{saved_as_default, Setting};
use capability_permission::{facts, Mode, PermissionConfigExt as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::kit::{self, Tone};
use super::SettingsSheet;
use crate::facts::Facts;
use crate::theme::{Slot, Tokens, Type as _};

/// A fact the page states: its name and what it is on the left, its value on
/// the right. Plain, not a row the search names: it has no switch to find.
fn fact(
    id: impl Into<ElementId>,
    label: &str,
    value: &str,
    description: &str,
    t: &Tokens,
) -> AnyElement {
    h_flex()
        .id(id)
        .test_support()
        .items_center()
        .gap(px(16.))
        .aria_label(label.to_string())
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(div().text_color(t.text).strong().child(label.to_string()))
                .children((!description.is_empty()).then(|| {
                    div()
                        .slot(Slot::Meta, t)
                        .text_color(t.muted)
                        .child(description.to_string())
                })),
        )
        .child(
            div()
                .flex_none()
                .max_w(px(380.))
                .text_color(t.muted)
                .child(value.to_string()),
        )
        .into_any_element()
}

impl SettingsSheet {
    /// Where provider keys are kept, chosen: saved to the user's own config and
    /// said to apply at the next start. The agent is not rebuilt (it reads
    /// nothing of it): the page shows the saved choice, and what is in force
    /// beside it while the two differ.
    fn choose_key_store(&mut self, store: KeyStore, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) || self.backend.saver.config().key_store() == store {
            return;
        }
        let config = self
            .backend
            .saver
            .change(|cfg| security::apply_key_store(cfg, store));
        self.backend.config_saved(&config, cx);
        self.say(Tone::Ok, security::key_store_saved(store), cx);
    }

    pub(super) fn security_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let config = self.backend.saver.config();
        let mode = Facts::new(config.clone(), None).mode();
        let permission = facts(mode);
        let registry = self
            .backend
            .integrations
            .as_ref()
            .map(|integrations| integrations.registry.clone());
        let folders = self.skills_at(cx).folders;
        let page: Page = security::page(&Place {
            cfg: &config,
            registry: registry.as_deref(),
            permission: &permission,
            workspace_dirs: &folders,
        });

        let mut body = Vec::new();
        for (at, group) in page.groups.iter().enumerate() {
            // The sandbox's and the mode's rows are what the search finds, so
            // their headings are not; the other three are.
            body.push(if matches!(group.title, SANDBOX_GROUP | MODE_GROUP) {
                kit::heading_plain(group.title, t)
            } else {
                kit::heading(group.title, t).into_any_element()
            });
            if let Some(note) = &group.note {
                body.push(kit::note(
                    ("security-note", at),
                    note.clone(),
                    Tone::Muted,
                    t,
                ));
            }
            let mut listed = Vec::new();
            for row in &group.rows {
                match &row.kind {
                    RowKind::Setting(SettingFieldKind::Boolean { on }) => {
                        let id = row.id.clone();
                        listed.push(kit::row(
                            ElementId::from(row.id.clone()),
                            &row.label,
                            kit::switch(
                                (ElementId::from("setting-switch"), row.id.clone()),
                                *on,
                                &row.label,
                                t,
                                SettingsSheet::on_switch(cx, move |settings, _, cx| {
                                    settings.flip_setting(&id, cx);
                                }),
                            ),
                            Some(&row.description),
                            t,
                        ));
                    }
                    RowKind::Setting(SettingFieldKind::Text { stored, default }) => {
                        let input_id = format!("i.{}", row.id);
                        let placeholder = agent::present::Unset::Default(Some(default)).render();
                        let state = self.field(
                            &input_id,
                            stored.as_deref().unwrap_or_default(),
                            &placeholder,
                            false,
                            window,
                            cx,
                        );
                        listed.push(kit::field(
                            ElementId::from(row.id.clone()),
                            &row.label,
                            kit::input_box_keyed(&state, input_id, row.label.clone(), t),
                            Some((row.description.clone(), Tone::Hint)),
                            t,
                        ));
                    }
                    // No sandbox setting is a secret.
                    RowKind::Setting(SettingFieldKind::Secret { .. }) => {}
                    RowKind::Choice { chosen } if row.id.starts_with(KEYS_ROW) => {
                        let Some(store) = row.id.strip_prefix(KEYS_ROW).and_then(KeyStore::parse)
                        else {
                            continue;
                        };
                        body.push(kit::choice(
                            ("security-keys", store as usize),
                            &row.label,
                            &row.description,
                            *chosen,
                            t,
                            cx.listener(move |settings, _, _, cx| {
                                settings.choose_key_store(store, cx);
                            }),
                        ));
                    }
                    RowKind::Choice { chosen } => {
                        let Some(choice) = row.id.strip_prefix(MODE_ROW).and_then(Mode::parse)
                        else {
                            continue;
                        };
                        body.push(kit::choice(
                            ("security-mode", choice as usize),
                            &row.label,
                            &row.description,
                            *chosen,
                            t,
                            cx.listener(move |settings, _, _, cx| {
                                let message =
                                    saved_as_default(Setting::Mode, choice.as_str(), None);
                                settings.save_default(
                                    Some(message),
                                    move |cfg| cfg.set_permission_mode(choice.as_str()),
                                    cx,
                                );
                            }),
                        ));
                    }
                    RowKind::Fact(value) => {
                        listed.push(fact(
                            (ElementId::from("security-fact"), row.id.clone()),
                            &row.label,
                            value,
                            &row.description,
                            t,
                        ));
                    }
                }
            }
            if !listed.is_empty() {
                body.push(kit::rows(listed, t));
            }
        }
        kit::page(&self.scroll, "security", "Security", body, t)
    }
}
