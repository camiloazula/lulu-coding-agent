//! The Providers page of the settings sheet (§9.12, `/provider`): the
//! providers lulu talks to, as the Model tab picks from them.
//!
//! One link row per configured provider (its name, its protocol and base
//! URL, whether it has a key), then the action `Add provider`. `enter` opens
//! a provider's form and `Add provider` a new one ([`ProviderForm`]); `ctrl+d`
//! deletes the provider with its entry in the OS keyring, and clears the model
//! in use when it belonged to that provider.

use std::sync::Arc;

use agent::config::ProviderName;
use agent::model_ops::provider_note;
use agent::present::{provider_summaries, ActionWords, ProviderKey};
use agent::provider_ops::{delete_consequence, delete_provider, not_yours_words};
use agent::Config;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::format::FACT_SEPARATOR;
use agent::config_writer::ConfigWriter;

pub(crate) mod form;

pub(crate) use agent::provider_ops::KeyJobEnd;
use form::Outcome;
pub(crate) use form::ProviderForm;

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
                .asking(&format!("Delete {name}"))
                .noting(&delete_consequence(&provider.name, cfg));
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
    /// The provider whose deletion the open question asks about, in the list or
    /// in a provider's form.
    fn asked_to_delete(&self) -> Option<ProviderName> {
        let asked = self.sheet().asked()?;
        match &self.details {
            Some(form) if asked == form::DELETE => form.provider().cloned(),
            Some(_) => None,
            None => ProviderName::new(asked.strip_prefix(PROVIDER)?).ok(),
        }
    }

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

    /// A provider only this project's config declares is not the user's to
    /// delete: say so instead of asking.
    fn refuse_question(&mut self, global_cfg: &Config) -> Option<PanelAction> {
        let provider = self.asked_to_delete()?;
        if global_cfg.providers.contains_key(&provider) {
            return None;
        }
        self.sheet_mut().drop_question();
        Some(PanelAction::Message(not_yours_words(&provider)))
    }

    fn key_write_settled(&mut self, settled: &KeyJobEnd, cfg: &Config) {
        let outcome = self
            .details
            .as_mut()
            .map_or(Outcome::Stay, |details| details.settle(settled));
        let deleted = outcome == Outcome::Deleted;
        let created = match outcome {
            Outcome::Created(name) => Some(name),
            _ => None,
        };
        // A deleted provider's form is done, as a created one's.
        if created.is_some() || deleted {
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
                Some(Ok(provider)) => PanelAction::from(
                    delete_provider(&provider, cfg, global_cfg, writer, ActionWords::Tui).0,
                ),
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
