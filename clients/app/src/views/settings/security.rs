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

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use agent::capability_rows::SettingFieldKind;
use agent::commands::security::{
    self, Page, Place, SecurityRowKind as RowKind, KEYS_ROW, MODE_GROUP, MODE_ROW, SANDBOX_GROUP,
};
use agent::config::KeyStore;
use agent::present::{saved_as_default, SessionSetting};
use agent::{Config, Registry};
use capability_permission::{facts, Mode, PermissionConfigExt as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::kit::{self, Tone};
use super::{SettingsSheet, TextBox};
use crate::theme::{dimmed, TextRole, Tokens, Type as _};

/// A fact the page states: its name and what it is on the left, its value on
/// the right. Plain, not a row the search names: it has no switch to find.
fn fact(
    id: impl Into<ElementId>,
    label: &str,
    value: &str,
    description: &str,
    tokens: &Tokens,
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
                .child(
                    div()
                        .text_color(tokens.text)
                        .strong()
                        .child(label.to_string()),
                )
                .children((!description.is_empty()).then(|| {
                    div()
                        .slot(TextRole::Meta, tokens)
                        .text_color(tokens.muted)
                        .child(description.to_string())
                })),
        )
        .child(
            div()
                .flex_none()
                .max_w(px(380.))
                .text_color(tokens.muted)
                .child(value.to_string()),
        )
        .into_any_element()
}

/// What the page was built from: when none of it is different, the page is
/// the one built, and nothing is read from the disk to draw it again.
struct Built {
    /// The config in force, as the saver held it.
    config: Arc<Config>,
    /// The agent's registry the sandbox's settings are read from.
    registry: Option<Arc<Registry>>,
    /// The session in front's mode and folder.
    at: At,
}

/// The session in front: its permission mode and its folder.
#[derive(Clone, PartialEq, Eq)]
struct At {
    mode: Mode,
    folder: Option<PathBuf>,
}

/// The page's own state.
#[derive(Default)]
pub(super) struct SecurityPageState {
    /// The page, and what it was built from.
    page: Option<(Built, Rc<Page>)>,
}

impl SecurityPageState {
    /// Build the page again at the next draw.
    pub(super) fn forget(&mut self) {
        self.page = None;
    }
}

impl SettingsSheet {
    /// The session in front: the mode it runs in now (its own choice, not the
    /// saved default) and the folder it works in. With none in front, the
    /// saved default mode and no folder.
    fn security_at(&self, cfg: &Config, cx: &gpui_kit::App) -> At {
        self.backend
            .workspace
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade)
            .map_or_else(
                || At {
                    mode: cfg.default_permission_mode(),
                    folder: None,
                },
                |session_view| {
                    let session_view = session_view.read(cx);
                    At {
                        mode: session_view.facts.mode(),
                        folder: Some(session_view.folder().to_path_buf()),
                    }
                },
            )
    }

    /// The page for the session in front. Built when something it reads has
    /// changed (the config, the registry, the session's mode or folder, or a
    /// save forgot it) and kept until then: building it reads the disk (the
    /// protected places are resolved through the file system).
    fn security_built(&mut self, cx: &gpui_kit::App) -> Rc<Page> {
        let shared = self.backend.saver.config_shared();
        let registry = self
            .backend
            .integrations
            .as_ref()
            .map(|integrations| integrations.registry.clone());
        let at = self.security_at(&shared, cx);
        if let Some((built, page)) = &self.security.page {
            let same_registry = match (&built.registry, &registry) {
                (Some(was), Some(now)) => Arc::ptr_eq(was, now),
                (None, None) => true,
                _ => false,
            };
            if Arc::ptr_eq(&built.config, &shared) && same_registry && built.at == at {
                return Rc::clone(page);
            }
        }
        // The folders the session works in: its project's, the one it started
        // in first, as the agent was given them (`Fleet::sources`).
        let folders: Vec<PathBuf> = at.folder.as_ref().map_or_else(Vec::new, |folder| {
            agent::project::Project::find(&self.backend.saver.global(), folder).sources(folder)
        });
        let permission = facts(at.mode);
        let page = Rc::new(security::page(&Place {
            cfg: &shared,
            registry: registry.as_deref(),
            permission: &permission,
            workspace_dirs: &folders,
        }));
        self.security.page = Some((
            Built {
                config: shared,
                registry,
                at,
            },
            Rc::clone(&page),
        ));
        page
    }

    /// The mode chosen on this page: the session in front takes it at once
    /// and it is saved as the default, as the composer's mode choice does;
    /// with no session in front it is the saved default alone.
    fn choose_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let front = self
            .backend
            .workspace
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade);
        if let Some(front) = front {
            front.update(cx, |session_view, cx| session_view.set_mode(mode, cx));
            // The page says which mode is in force: draw it again.
            cx.notify();
        } else {
            let message = saved_as_default(SessionSetting::Mode, mode.as_str(), None);
            self.save_default(
                Some(message),
                move |cfg| cfg.set_permission_mode(mode.as_str()),
                cx,
            );
        }
    }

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
        self.security.forget();
        self.backend.config_saved(&config, cx);
        self.say(Tone::Ok, security::key_store_saved(store), cx);
    }
}

/// What one frame of the Security page shows: the page as built for the
/// session in front, and the boxes of its text settings, keyed as the field
/// book keys them.
pub(super) struct SecurityShown {
    page: Rc<Page>,
    boxes: HashMap<String, Entity<InputState>>,
}

impl SecurityShown {
    /// What the page shows now: built again if what it reads has changed,
    /// with each text setting's box brought, in the page's order.
    pub(super) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let page: Rc<Page> = settings.security_built(cx);
        let mut boxes = HashMap::new();
        for row in page.groups.iter().flat_map(|group| &group.rows) {
            if let RowKind::Setting(SettingFieldKind::Text { stored, default }) = &row.kind {
                let input_id = format!("i.{}", row.id);
                let placeholder = agent::present::Unset::Default(Some(default)).render();
                let state = settings.field(
                    TextBox {
                        id: &input_id,
                        value: stored.as_deref().unwrap_or_default(),
                        placeholder: &placeholder,
                        masked: false,
                    },
                    window,
                    cx,
                );
                boxes.insert(input_id, state);
            }
        }
        Self { page, boxes }
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(super) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let mut body = Vec::new();
        for (at, group) in self.page.groups.iter().enumerate() {
            // The sandbox's and the mode's rows are what the search finds, so
            // their headings are not; the other three are.
            body.push(if matches!(group.title, SANDBOX_GROUP | MODE_GROUP) {
                kit::heading_plain(group.title, tokens)
            } else {
                kit::heading(group.title, tokens).into_any_element()
            });
            if let Some(note) = &group.note {
                body.push(kit::note(
                    ("security-note", at),
                    note.clone(),
                    Tone::Muted,
                    tokens,
                ));
            }
            let mut listed = Vec::new();
            for row in &group.rows {
                match &row.kind {
                    // A setting that has no effect while the sandbox is off:
                    // dimmed, and nothing to press or type in. It keeps its
                    // saved value, and the page says when it applies.
                    RowKind::Setting(SettingFieldKind::Boolean { on }) if row.dormant => {
                        listed.push(
                            dimmed(div())
                                .child(kit::row(
                                    ElementId::from(row.id.clone()),
                                    &row.label,
                                    kit::switch_disabled(
                                        (ElementId::from("setting-switch"), row.id.clone()),
                                        *on,
                                        &row.label,
                                        tokens,
                                    ),
                                    Some(&row.description),
                                    tokens,
                                ))
                                .into_any_element(),
                        );
                    }
                    RowKind::Setting(SettingFieldKind::Boolean { on }) => {
                        let id = row.id.clone();
                        listed.push(kit::row(
                            ElementId::from(row.id.clone()),
                            &row.label,
                            kit::switch(
                                (ElementId::from("setting-switch"), row.id.clone()),
                                *on,
                                &row.label,
                                tokens,
                                SettingsSheet::on_switch(cx, move |settings, _, cx| {
                                    settings.flip_setting(&id, cx);
                                }),
                            ),
                            Some(&row.description),
                            tokens,
                        ));
                    }
                    RowKind::Setting(SettingFieldKind::Text { .. }) => {
                        let input_id = format!("i.{}", row.id);
                        let state = &self.boxes[&input_id];
                        let hint = Some((row.description.clone(), Tone::Hint));
                        if row.dormant {
                            listed.push(
                                dimmed(div())
                                    .child(kit::field(
                                        ElementId::from(row.id.clone()),
                                        &row.label,
                                        kit::input_box_disabled(
                                            state,
                                            input_id,
                                            row.label.clone(),
                                            tokens,
                                        ),
                                        hint,
                                        tokens,
                                    ))
                                    .into_any_element(),
                            );
                            continue;
                        }
                        listed.push(kit::field(
                            ElementId::from(row.id.clone()),
                            &row.label,
                            kit::input_box_keyed(state, input_id, row.label.clone(), tokens),
                            hint,
                            tokens,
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
                            tokens,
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
                            tokens,
                            cx.listener(move |settings, _, _, cx| {
                                settings.choose_mode(choice, cx);
                            }),
                        ));
                    }
                    RowKind::Fact(value) => {
                        listed.push(fact(
                            (ElementId::from("security-fact"), row.id.clone()),
                            &row.label,
                            value,
                            &row.description,
                            tokens,
                        ));
                    }
                }
            }
            if !listed.is_empty() {
                body.push(kit::rows(listed, tokens));
            }
            // What the dimmed rows above wait for (`DORMANT_NOTE`).
            if let Some(footnote) = group.footnote {
                body.push(kit::note(
                    ("security-footnote", at),
                    footnote,
                    Tone::Muted,
                    tokens,
                ));
            }
        }
        kit::page(&settings.scroll, "security", "Security", body, tokens)
    }
}

#[cfg(test)]
impl SettingsSheet {
    /// Where the Security page as last built is, for a test that asks
    /// whether a frame built it again.
    pub(super) fn security_page_at(&self) -> Option<*const ()> {
        self.security
            .page
            .as_ref()
            .map(|(_, page)| Rc::as_ptr(page).cast::<()>())
    }
}
