//! The Providers page of the settings sheet (§9.12, `/provider`): the
//! providers lulu talks to, as the Model tab picks from them.
//!
//! One link row per configured provider (its name, its protocol and base
//! URL, whether it has a key), then the action `Add provider`. `enter` opens
//! a provider's details, which are the Model tab's (API key, base URL, strict
//! tool calls, the engine picker); `ctrl+d` deletes the provider with its
//! entry in the OS keyring, and clears the model in use when it belonged to
//! that provider.

use std::sync::Arc;

use agent::config::{ProviderName, Removal};
use agent::present::{provider_summaries, ProviderKey};
use agent::Config;

use super::model::{provider_note, ModelSheet};
use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::config_writer::ConfigWriter;
use crate::format::FACT_SEPARATOR;

/// A provider row's id starts with this, then the provider's name.
const PROVIDER: &str = "provider:";
/// The action row.
const ADD: &str = "add";

#[derive(Debug)]
pub(crate) struct ProvidersSheet {
    list: Sheet,
    /// A provider's details over the list: the Model tab's own sub-screens.
    details: Option<ModelSheet>,
}

impl ProvidersSheet {
    pub(crate) fn new(cfg: &Config) -> Self {
        let mut list = Sheet::new("Providers", Scope::SavedWithKeys, rows(cfg)).deleting();
        // Nothing to open yet: start on the action.
        if cfg.provider_names().is_empty() {
            list.set_focus(ADD);
        }
        Self {
            list,
            details: None,
        }
    }

    fn open(&mut self, provider: ProviderName, cfg: &Config) {
        self.details = Some(ModelSheet::provider_details(provider, cfg));
    }

    /// Delete `provider`: its entry in the OS keyring first (a key the keyring
    /// cannot give up keeps the provider, so no secret is left behind with
    /// nothing to find it by), then its section; and the model in use goes
    /// with it when it was this provider's. The last provider can go too: this
    /// is the user's own action, so the write's fail-safes are told so.
    fn delete(
        &mut self,
        provider: &ProviderName,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(section) = global_cfg.providers.get(provider) else {
            return PanelAction::Message(format!(
                "{provider} comes from this project's config; remove it there."
            ));
        };
        // A keyring that cannot be reached must not make a provider
        // undeletable: it goes, and the message says its key may remain there.
        let mut remains = false;
        let section_marked = section.has_keyring_secret;
        if section_marked {
            match agent::credentials::write_provider_key(
                writer.credentials().as_ref(),
                provider,
                None,
            ) {
                Ok(()) => {}
                Err(agent::credentials::CredentialError::Unavailable(_)) => remains = true,
                Err(error) => {
                    return PanelAction::Message(format!(
                        "Could not remove the key of {provider} from the OS keyring: {error}. \
                         It was not deleted."
                    ));
                }
            }
        }
        let forget = |config: &mut Config| {
            config.providers.remove(provider);
            config.set_resolved_key(provider, None);
            config.clear_effort(provider);
            if config
                .model
                .as_ref()
                .is_some_and(|model| model.provider == *provider)
            {
                config.model = None;
            }
        };
        let mut new_cfg = (**cfg).clone();
        forget(&mut new_cfg);
        let mut new_global = (**global_cfg).clone();
        let removal = Removal {
            every_provider: new_global.providers.len() == 1,
            model: new_global
                .model
                .as_ref()
                .is_some_and(|model| model.provider == *provider),
        };
        forget(&mut new_global);
        writer.save_removing(new_global.clone(), removal);
        // The one place a panel waits for the write: a deletion that did not
        // reach the file must not look done.
        if let Err(error) = writer.flush() {
            // The file still has the provider, marked as having a key: put the
            // key back so that is true, rather than leave a mark with nothing
            // behind it.
            // Only the key held in memory goes back, never one from the
            // environment.
            let held = cfg.resolved_keys.get(provider).map(|key| {
                agent::credentials::SecretString::from(
                    agent::credentials::ExposeSecret::expose_secret(key).to_string(),
                )
            });
            let restored = !section_marked
                || remains
                || held.is_none_or(|key| {
                    agent::credentials::write_provider_key(
                        writer.credentials().as_ref(),
                        provider,
                        Some(&key),
                    )
                    .is_ok()
                });
            let outcome = if restored {
                "It was not deleted."
            } else {
                "Its key could not be put back in the OS keyring."
            };
            return PanelAction::Message(format!(
                "Could not save the deletion of {provider}: {error}. {outcome}"
            ));
        }
        let cleared_model = cfg
            .model
            .as_ref()
            .is_some_and(|model| model.provider == *provider);
        *global_cfg = Arc::new(new_global);
        *cfg = Arc::new(new_cfg);
        self.list.set_rows(rows(cfg));
        if cfg.provider_names().is_empty() {
            self.list.set_focus(ADD);
        }
        let mut message = format!("Deleted provider {provider}.");
        if cleared_model {
            // No model selected is the state a fresh install starts in; the
            // agent is rebuilt into it.
            message.push_str(" It served the model in use: pick another in the Model tab.");
        }
        if remains {
            message.push_str(
                " The OS keyring is unavailable, so its key may remain there: \
                 remove it from the keyring itself.",
            );
        }
        PanelAction::ReloadConfigWithMessage(message)
    }
}

/// Every provider, a link to its details, then `Add provider`.
fn rows(cfg: &Config) -> Vec<Row> {
    let mut rows: Vec<Row> = provider_summaries(cfg)
        .into_iter()
        .map(|provider| {
            let name = provider.name.as_str();
            let row = Row::link(&format!("{PROVIDER}{name}"), name, provider.key.words())
                .describe(&format!(
                    "{}{FACT_SEPARATOR}{}",
                    provider.protocol, provider.endpoint
                ))
                .detail(&provider_note(&provider.name, cfg))
                .asking(&format!("Delete {name}"));
            match provider.key {
                ProviderKey::Set => row,
                ProviderKey::NotSet => row.quiet(),
                ProviderKey::KeyringUnavailable => row.failing(),
            }
        })
        .collect();
    let detail = if rows.is_empty() {
        "No providers yet. Add one to get started."
    } else {
        "A server that speaks the OpenAI or the Anthropic protocol."
    };
    rows.push(
        Row::action(ADD, "Add provider", false)
            .detail(detail)
            .set_apart()
            .undeletable(),
    );
    rows
}

impl SheetOwner for ProvidersSheet {
    fn sheet(&self) -> &Sheet {
        self.details
            .as_ref()
            .map_or(&self.list, |details| details.sheet())
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.details {
            Some(details) => details.sheet_mut(),
            None => &mut self.list,
        }
    }

    fn refresh(&mut self, cfg: &Config, global_cfg: &Config) {
        self.list.set_rows(rows(cfg));
        if let Some(details) = &mut self.details {
            details.refresh(cfg, global_cfg);
        }
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if let Some(details) = &mut self.details {
            let action = details.answer(event, cfg, global_cfg, writer);
            if !details.details_open() {
                self.details = None;
            }
            self.list.set_rows(rows(cfg));
            return action;
        }
        let action = match event {
            SheetEvent::Close => PanelAction::Close,
            SheetEvent::Open(row) => {
                if let Some(name) = row.strip_prefix(PROVIDER) {
                    if let Ok(provider) = ProviderName::new(name) {
                        self.open(provider, cfg);
                    }
                }
                PanelAction::None
            }
            SheetEvent::Run(row) if row == ADD => PanelAction::Message(
                "Adding providers arrives in the next change; edit config.yaml for now."
                    .to_string(),
            ),
            SheetEvent::Delete(row) => match row.strip_prefix(PROVIDER).map(ProviderName::new) {
                Some(Ok(provider)) => self.delete(&provider, cfg, global_cfg, writer),
                _ => PanelAction::None,
            },
            _ => PanelAction::None,
        };
        self.list.set_rows(rows(cfg));
        action
    }
}

#[cfg(test)]
mod tests;
