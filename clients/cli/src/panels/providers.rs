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
use agent::present::{provider_summaries, ProviderKey};
use agent::Config;

use super::model::provider_note;
use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::format::FACT_SEPARATOR;
use agent::config_writer::ConfigWriter;

pub(crate) mod form;
mod key_job;

use form::Outcome;
pub(crate) use form::ProviderForm;
pub(crate) use key_job::{KeyAnswer, KeyJob, Next, Settled};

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

/// Said when a provider only this project's config declares is asked to go.
fn not_yours_words(provider: &ProviderName) -> String {
    format!("{provider} comes from this project's config; remove it there.")
}

/// Delete `provider`: its entry in the OS keyring first (a key the keyring
/// cannot give up keeps the provider, so no secret is left behind with
/// nothing to find it by), then its section; and the model in use goes
/// with it when it was this provider's. The last provider can go too: this
/// is the user's own action, so the write's fail-safes are told so. Whether it
/// was deleted comes with the action.
///
/// A provider with a saved key is deleted as a key write
/// ([`KeyJob::remove`]): the keyring can wait on the person, so it runs off the
/// event loop, and the deletion has not happened when this answers (`false`
/// with a [`PanelAction::WriteKey`]). One without a key touches no keyring and
/// is deleted at once.
pub(super) fn delete_provider(
    provider: &ProviderName,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> (PanelAction, bool) {
    let Some(section) = global_cfg.providers.get(provider) else {
        return (PanelAction::Message(not_yours_words(provider)), false);
    };
    if section.has_keyring_secret {
        return (
            PanelAction::WriteKey(Box::new(KeyJob::remove(provider.clone()))),
            false,
        );
    }
    match key_job::commit_deletion(provider, cfg, global_cfg, writer) {
        Ok(cleared_model) => (
            PanelAction::ReloadConfigWithMessage(key_job::deleted_words(
                provider,
                cleared_model,
                false,
            )),
            true,
        ),
        // The write may still land: nothing is put back.
        Err(error @ agent::config_writer::FlushError::TimedOut(_)) => (
            PanelAction::Message(format!(
                "The save of the deletion of {provider} did not finish ({error}). It may or may \
                 not have been deleted."
            )),
            false,
        ),
        Err(error) => (
            PanelAction::Message(format!(
                "Could not save the deletion of {provider}: {error}. It was not deleted."
            )),
            false,
        ),
    }
}

/// What deleting `provider` from the user's own config does not undo, for its
/// question: `anthropic` and `openai` still resolve with no section (their
/// cloud, no saved key: the "configured providers" rule), and a provider this
/// project's config also declares is back the next time the config is read. A
/// provider only the project declares is not asked about at all
/// ([`ProvidersSheet::handle_key`]). Empty when nothing stays.
pub(super) fn delete_consequence(provider: &ProviderName, cfg: &Config) -> String {
    let legacy = provider.legacy_protocol().is_some();
    let project = cfg
        .providers
        .get(provider)
        .is_some_and(|section| section.in_project_config);
    match (legacy, project) {
        (true, true) => "Still resolves: this project declares it too.",
        (true, false) => "Still resolves: cloud default, no saved key.",
        (false, true) => "Back next start: this project declares it.",
        (false, false) => "",
    }
    .to_string()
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

    fn key_write_settled(&mut self, settled: &Settled, cfg: &Config) {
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
