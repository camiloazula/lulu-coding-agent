//! The Providers page of the settings sheet (§9.12, `/provider`): the
//! providers lulu talks to, as the Model tab picks from them.
//!
//! One link row per configured provider (its name, its protocol and base
//! URL, whether it has a key), then the action `Add provider`. `enter` opens
//! a provider's form and `Add provider` a new one ([`ProviderForm`]); `ctrl+d`
//! deletes the provider with its entry in the OS keyring, and clears the model
//! in use when it belonged to that provider.

use std::sync::Arc;

use agent::config::{ProviderName, Removal};
use agent::present::{provider_summaries, ProviderKey};
use agent::Config;

use super::model::provider_note;
use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::config_writer::ConfigWriter;
use crate::format::FACT_SEPARATOR;

pub(crate) mod form;
mod key_job;

use form::Outcome;
pub(crate) use form::ProviderForm;
pub(crate) use key_job::{KeyJob, Next, Settled};

/// A provider row's id starts with this, then the provider's name.
const PROVIDER: &str = "provider:";
/// The action row.
const ADD: &str = "add";

#[derive(Debug)]
pub(crate) struct ProvidersSheet {
    list: Sheet,
    /// A provider's form over the list.
    details: Option<ProviderForm>,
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

    /// The tab with `form` open over its list (a golden screen's).
    #[cfg(test)]
    pub(crate) fn with_form(mut self, form: ProviderForm) -> Self {
        self.details = Some(form);
        self
    }

    fn open(&mut self, provider: ProviderName, cfg: &Config) {
        self.details = Some(ProviderForm::edit(provider, cfg));
    }
}

/// Delete `provider`: its entry in the OS keyring first (a key the keyring
/// cannot give up keeps the provider, so no secret is left behind with
/// nothing to find it by), then its section; and the model in use goes
/// with it when it was this provider's. The last provider can go too: this
/// is the user's own action, so the write's fail-safes are told so. Whether it
/// was deleted comes with the action.
pub(super) fn delete_provider(
    provider: &ProviderName,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> (PanelAction, bool) {
    let Some(section) = global_cfg.providers.get(provider) else {
        return (
            PanelAction::Message(format!(
                "{provider} comes from this project's config; remove it there."
            )),
            false,
        );
    };
    // A keyring that cannot be reached must not make a provider
    // undeletable: it goes, and the message says its key may remain there.
    let mut remains = false;
    let section_marked = section.has_keyring_secret;
    // The entry as it is now, to put back exactly if the deletion cannot be
    // saved: whatever it holds (a key another process just entered, one bound to
    // another address) is not for this process to rewrite.
    let entry = section_marked.then(|| {
        writer
            .credentials()
            .get(&agent::credentials::provider_account(provider.as_str()))
    });
    if section_marked {
        match agent::credentials::write_provider_key(writer.credentials().as_ref(), provider, None)
        {
            Ok(()) => {}
            Err(agent::credentials::CredentialError::Unavailable(_)) => remains = true,
            Err(error) => {
                return (
                    PanelAction::Message(format!(
                        "Could not remove the key of {provider} from the OS keyring: {error}. \
                         It was not deleted."
                    )),
                    false,
                );
            }
        }
    }
    let forget = |config: &mut Config| {
        config.remove_provider(provider);
        config.set_resolved_key(provider, None);
        config.clear_effort(provider);
        config.clear_thinking(provider);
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
        // What the entry held goes back as it was read. Only when it could not be
        // read does the key held in memory stand in (never one from the
        // environment): bound to the address the provider had, which the
        // untouched global document still says. The user's own document holds
        // the key entered for the address it has; the merged view may hold one a
        // project withheld.
        let account = agent::credentials::provider_account(provider.as_str());
        let restored = !section_marked
            || remains
            || match entry {
                Some(Ok(Some(raw))) => writer.credentials().set(&account, &raw).is_ok(),
                // There was nothing to lose.
                Some(Ok(None)) | None => true,
                Some(Err(_)) => global_cfg
                    .resolved_keys
                    .get(provider)
                    .and_then(|key| {
                        agent::credentials::bound_key(
                            global_cfg,
                            provider,
                            agent::credentials::SecretString::from(
                                agent::credentials::ExposeSecret::expose_secret(key).to_string(),
                            ),
                        )
                        .ok()
                    })
                    .is_none_or(|bound| {
                        agent::credentials::write_provider_key(
                            writer.credentials().as_ref(),
                            provider,
                            Some(&bound),
                        )
                        .is_ok()
                    }),
            };
        let outcome = if restored {
            "It was not deleted."
        } else {
            "Its key could not be put back in the OS keyring."
        };
        return (
            PanelAction::Message(format!(
                "Could not save the deletion of {provider}: {error}. {outcome}"
            )),
            false,
        );
    }
    let cleared_model = cfg
        .model
        .as_ref()
        .is_some_and(|model| model.provider == *provider);
    *global_cfg = Arc::new(new_global);
    *cfg = Arc::new(new_cfg);
    writer.settle_documents(global_cfg, cfg);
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
    (PanelAction::ReloadConfigWithMessage(message), true)
}

/// Every provider, a link to its details, then `Add provider`.
fn rows(cfg: &Config) -> Vec<Row> {
    rows_from(provider_summaries(cfg), cfg)
}

/// [`rows`] for the given `summaries` of `cfg`'s providers.
fn rows_from(summaries: Vec<agent::present::ProviderSummary>, cfg: &Config) -> Vec<Row> {
    let mut rows: Vec<Row> = summaries
        .into_iter()
        .map(|provider| {
            let name = provider.name.as_str();
            let row = Row::link(&format!("{PROVIDER}{name}"), name, &provider.key_words())
                .describe(&format!(
                    "{}{FACT_SEPARATOR}{}",
                    provider.protocol, provider.endpoint
                ))
                .detail(&provider_note(&provider.name, cfg))
                .asking(&format!("Delete {name}"));
            match provider.key {
                ProviderKey::Set | ProviderKey::FromVariable => row,
                ProviderKey::NotSet => row.quiet(),
                ProviderKey::KeyringUnavailable | ProviderKey::NotUsed(_) => row.failing(),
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

impl ProvidersSheet {
    /// The list as `cfg` has it, with the cursor on the action when there is
    /// no provider to rest on.
    fn rebuild(&mut self, cfg: &Config) {
        self.list.set_rows(rows(cfg));
        if cfg.provider_names().is_empty() {
            self.list.set_focus(ADD);
        }
    }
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

    fn refresh(&mut self, cfg: &Config, _global_cfg: &Config) {
        self.list.set_rows(rows(cfg));
        if self.details.as_ref().is_some_and(|form| form.gone(cfg)) {
            self.details = None;
        }
        if let Some(details) = &mut self.details {
            details.refresh(cfg);
        }
    }

    fn key_write_settled(&mut self, settled: &Settled, cfg: &Config) {
        let created = self
            .details
            .as_mut()
            .and_then(|details| match details.settle(settled) {
                Outcome::Created(name) => Some(name),
                _ => None,
            });
        if created.is_some() {
            self.details = None;
        }
        // The list shows the config as it is now, whether or not the form that
        // started the write is still open.
        self.rebuild(cfg);
        if let Some(name) = created {
            self.list.set_focus(&format!("{PROVIDER}{name}"));
        }
        if let Some(details) = &mut self.details {
            details.refresh(cfg);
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
            let answer = details.answer(event, cfg, global_cfg, writer);
            match answer.outcome {
                Outcome::Stay => {}
                Outcome::Left | Outcome::Deleted => self.details = None,
                Outcome::Created(name) => {
                    self.details = None;
                    self.list.set_rows(rows(cfg));
                    self.list.set_focus(&format!("{PROVIDER}{name}"));
                }
            }
            self.rebuild(cfg);
            return answer.action;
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
            SheetEvent::Run(row) if row == ADD => {
                self.details = Some(ProviderForm::new_provider(cfg));
                PanelAction::None
            }
            SheetEvent::Delete(row) => match row.strip_prefix(PROVIDER).map(ProviderName::new) {
                Some(Ok(provider)) => delete_provider(&provider, cfg, global_cfg, writer).0,
                _ => PanelAction::None,
            },
            _ => PanelAction::None,
        };
        self.rebuild(cfg);
        action
    }
}

#[cfg(test)]
mod tests;
