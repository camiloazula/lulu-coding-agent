//! Settings › Security (§10 `/security`, `/sandbox`): the sandbox's switches,
//! the permission mode, and what the guards, the protected places and the key
//! store are. The rows and their words are the SDK's
//! (`agent::commands::security`), the same the app's Security section and an
//! editor's report use; this sheet only draws them and saves a change through
//! the writers the other pages use: a sandbox setting through
//! [`capability_rows::set_setting`] (the io capability's own settings, saved
//! to the global config and applied from the next command), the mode as
//! [`PanelAction::SetPermissionMode`] (the one path that asks the agent).

use std::sync::Arc;

use agent::capability_rows::{self, build_rows, SettingFieldKind, SETTING};
use agent::commands::security::{self, Place, SecurityRowKind, KEYS_ROW, MODE_ROW, TURN_ON_FIRST};
use agent::config::KeyStore;
use agent::config_writer::{apply_config_change, ConfigWriter};
use agent::{Config, Registry};
use capability_permission::{facts, Mode};

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::format::Unset;

/// Settings › Security.
#[derive(Debug)]
pub(crate) struct SecuritySheet {
    sheet: Sheet,
    /// The agent's registry: the io capability's settings are read from it.
    registry: Arc<Registry>,
    workspace_dirs: Arc<[std::path::PathBuf]>,
    mode: Mode,
    nodes: Vec<capability_rows::CapabilityRow>,
}

impl SecuritySheet {
    pub(crate) fn new(
        cfg: &Config,
        registry: Arc<Registry>,
        workspace_dirs: Arc<[std::path::PathBuf]>,
        mode: Mode,
    ) -> Self {
        let nodes = build_rows(cfg, &registry);
        let rows = Self::rows(cfg, &registry, &workspace_dirs, mode, &nodes);
        let mut sheet = Sheet::new("Security", Scope::Saved, rows)
            .with_note("Sandbox changes apply from the next command; where keys are kept, from the next start.");
        // Open on the sandbox switch, not on whichever row is chosen.
        sheet.set_focus(&capability_rows::setting_id(
            agent::capabilities_core::sandbox::CAPABILITY,
            agent::capabilities_core::sandbox::SANDBOX,
        ));
        Self {
            sheet,
            registry,
            workspace_dirs,
            mode,
            nodes,
        }
    }

    /// The rows of the SDK's page. `nodes` are the capability rows of `cfg`
    /// and `registry`, built once by the caller (which also saves a setting
    /// through them).
    fn rows(
        cfg: &Config,
        registry: &Registry,
        workspace_dirs: &[std::path::PathBuf],
        mode: Mode,
        nodes: &[capability_rows::CapabilityRow],
    ) -> Vec<Row> {
        let permission = facts(mode);
        let page = security::page_with(
            &Place {
                cfg,
                registry: Some(registry),
                permission: &permission,
                workspace_dirs,
            },
            Some(nodes),
        );
        let mut rows = Vec::new();
        for group in &page.groups {
            if let Some(note) = &group.note {
                // A sentence under the heading: nothing to stop on.
                rows.push(
                    Row::fact(&format!("note:{}", group.title), note, None)
                        .inert()
                        .in_group(group.title),
                );
            }
            rows.extend(group.rows.iter().filter_map(|row| {
                let drawn = match &row.kind {
                    SecurityRowKind::Setting(SettingFieldKind::Boolean { on }) => {
                        Row::toggle(&row.id, &row.label, *on).detail(&row.description)
                    }
                    SecurityRowKind::Setting(SettingFieldKind::Text { stored, default }) => {
                        Row::value(
                            &row.id,
                            &row.label,
                            stored.as_deref(),
                            Unset::Default(Some(default)),
                        )
                        .detail(&row.description)
                    }
                    // No sandbox setting is a secret.
                    SecurityRowKind::Setting(SettingFieldKind::Secret { .. }) => return None,
                    SecurityRowKind::Choice { chosen } => {
                        Row::choice(&row.id, &row.label, *chosen).describe(&row.description)
                    }
                    // The cursor stops on a fact, as it does on `/skills`'
                    // folders: the list follows the cursor, so a fact the
                    // cursor skipped would leave every row after it (the
                    // Keys' choices) off the screen. `enter` does nothing.
                    SecurityRowKind::Fact(value) => Row::fact(&row.id, &row.label, Some(value))
                        .describe(&row.description)
                        .fixed(),
                };
                Some(drawn.dormant(row.dormant).in_group(group.title))
            }));
            // A sentence after the rows (the sandbox's settings that do
            // nothing while it is off): nothing to stop on.
            if let Some(footnote) = group.footnote {
                rows.push(
                    Row::fact(&format!("footnote:{}", group.title), footnote, None)
                        .inert()
                        .in_group(group.title),
                );
            }
        }
        rows
    }

    /// Read the config and the session's mode again into the rows.
    fn rebuild(&mut self, cfg: &Config) {
        self.nodes = build_rows(cfg, &self.registry);
        let rows = Self::rows(
            cfg,
            &self.registry,
            &self.workspace_dirs,
            self.mode,
            &self.nodes,
        );
        self.sheet.set_rows(rows);
    }

    /// Show what [`capability_rows::set_setting`] did: a refused entry is a
    /// notice with the SDK's reason, and nothing was written.
    fn setting_changed(
        &mut self,
        change: capability_rows::SettingChange,
        cfg: &Config,
    ) -> PanelAction {
        match change {
            capability_rows::SettingChange::Rejected(reason) => PanelAction::Message(reason),
            other if other.changed() => {
                self.rebuild(cfg);
                PanelAction::ReloadConfig
            }
            _ => PanelAction::None,
        }
    }
}

impl SecuritySheet {
    /// Where provider keys are kept, chosen: saved to the user's own config
    /// and said to apply at the next start. The agent is not reloaded (it
    /// reads nothing of it), and the sheet shows the saved choice beside what
    /// is in force.
    fn key_store_chosen(
        &mut self,
        store: KeyStore,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if cfg.key_store() == store {
            return PanelAction::None;
        }
        apply_config_change(cfg, global_cfg, writer, |config| {
            security::apply_key_store(config, store);
        });
        self.rebuild(cfg);
        PanelAction::Message(security::key_store_saved(store))
    }
}

impl SheetOwner for SecuritySheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match event {
            SheetEvent::Close => PanelAction::Close,
            SheetEvent::Dormant(_) => PanelAction::Message(TURN_ON_FIRST.to_string()),
            SheetEvent::Toggle(row) if row.starts_with(SETTING) => {
                let change =
                    capability_rows::set_setting(&self.nodes, &row, None, cfg, global_cfg, writer);
                self.setting_changed(change, cfg)
            }
            SheetEvent::Save { row, value } => {
                let change = capability_rows::set_setting(
                    &self.nodes,
                    &row,
                    Some(&value),
                    cfg,
                    global_cfg,
                    writer,
                );
                self.setting_changed(change, cfg)
            }
            SheetEvent::Choose(id) => {
                if let Some(store) = id.strip_prefix(KEYS_ROW).and_then(KeyStore::parse) {
                    return self.key_store_chosen(store, cfg, global_cfg, writer);
                }
                id.strip_prefix(MODE_ROW)
                    .and_then(Mode::parse)
                    .map_or(PanelAction::None, |mode| PanelAction::SetPermissionMode {
                        mode,
                    })
            }
            _ => PanelAction::None,
        }
    }
}

#[cfg(test)]
mod tests;
