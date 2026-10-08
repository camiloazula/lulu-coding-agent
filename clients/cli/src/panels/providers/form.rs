//! The provider form (§9.12, Settings › Providers): one provider's fields,
//! for a new provider (held until `Create provider`) or an existing one (each
//! field saved on `enter`), with the protocol and engine pickers under it.
//!
//! The Providers tab opens it from a row and from `Add provider`; the Model
//! tab's `ctrl+e` opens it too. It saves through `apply_config_change` and the
//! OS keyring: a key is written to the keyring first and recorded in the file
//! only as a mark, so a keyring that refuses leaves everything as it was.

use std::sync::Arc;

use agent::config::{BackendProtocol, Config, ProviderName};
use agent::credentials::{
    bound_key, key_address, provider_account, same_key_address, ExposeSecret, SecretString,
};
use agent::model::{Engine, EngineChoice};

use super::key_job::{commit_creation, Edit, KeyJob, Settled};
use crate::config_writer::ConfigWriter;
use crate::format::Unset;
use crate::panels::sheet::{Row, Scope, Sheet, SheetEvent};
use crate::panels::{apply_config_change, PanelAction, SettingsTab};
use connection_test::Test;

mod connection_test;
mod rename;

/// Said when a keyring that holds one entry for two spellings of a name lost
/// the key in a rename and would not take it back.
const LOST_KEY: &str = " The OS keyring lost its key: enter it again in /provider.";

/// The form's row ids.
pub(crate) const NAME: &str = "name";
pub(crate) const PROTOCOL: &str = "protocol";
pub(crate) const BASE_URL: &str = "base-url";
pub(crate) const API_KEY: &str = "api-key";
pub(crate) const API_KEY_ENV: &str = "api-key-env";
pub(crate) const STRICT_TOOLS: &str = "strict-tools";
pub(crate) const ENGINE: &str = "engine";
pub(crate) const TEST_CONNECTION: &str = "test-connection";
const CREATE: &str = "create";
pub(crate) const DELETE: &str = "delete";
/// A protocol picker row's id starts with this, then the protocol.
const PROTOCOL_CHOICE: &str = "protocol:";
/// An engine picker row's id starts with this, then `auto` or the engine.
const ENGINE_CHOICE: &str = "engine:";
const AUTO: &str = "auto";

/// What the owner of the form does after an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The form stays open.
    Stay,
    /// `esc` left it.
    Left,
    /// A new provider was created: the form is done and the list focuses it.
    Created(ProviderName),
    /// The provider was deleted: the form is done.
    Deleted,
}

/// A form's answer to a sheet event.
#[derive(Debug)]
pub(crate) struct Answer {
    pub(crate) action: PanelAction,
    pub(crate) outcome: Outcome,
}

impl Answer {
    fn stay(action: PanelAction) -> Self {
        Self {
            action,
            outcome: Outcome::Stay,
        }
    }
}

/// A provider that does not exist yet: what has been typed so far.
#[derive(Debug)]
struct Draft {
    name: Option<ProviderName>,
    protocol: BackendProtocol,
    base_url: Option<String>,
    /// Typed before the provider exists; held in memory only, zeroized on drop.
    key: Option<SecretString>,
    /// The `api_key_env` typed so far (a valid variable name).
    key_env: Option<String>,
    /// `None`: the endpoint's default.
    strict: Option<bool>,
    engine: EngineChoice,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            name: None,
            protocol: BackendProtocol::OpenAi,
            base_url: None,
            key: None,
            key_env: None,
            strict: None,
            engine: EngineChoice::Auto,
        }
    }
}

#[derive(Debug)]
enum Mode {
    New(Draft),
    Edit(ProviderName),
}

/// A picker over the form.
#[derive(Debug)]
enum Sub {
    Protocol(Sheet),
    Engine(Sheet),
}

#[derive(Debug)]
pub(crate) struct ProviderForm {
    mode: Mode,
    form: Sheet,
    sub: Option<Sub>,
    /// The tab the trail names when it is not the one the form sits on.
    trail_tab: Option<SettingsTab>,
    /// A key is being written to the OS keyring off the event loop: the key
    /// row says so and the form changes nothing until it answers.
    saving: bool,
    /// `Test connection`: the server asked for its models, and its answer.
    test: Test,
}

/// What the form shows, from a draft or from the config.
struct View {
    name: Option<String>,
    protocol: Option<BackendProtocol>,
    base_url: Option<String>,
    key_set: bool,
    /// The variable the key in use comes from now (an existing provider's
    /// `api_key_env`, set), and whether a key is held beside it: that one is
    /// then not the key in use.
    from_variable: Option<String>,
    key_held: bool,
    /// The `api_key_env` as the file spells it (it may be no valid name).
    key_env: Option<String>,
    /// A project config took the key away: its file and what it changed, as a
    /// phrase (sanitised). The key and the variable are not used here.
    withheld: Option<String>,
    /// The withheld provider has a key to lose: only then is the key row a
    /// warning.
    key_lost: bool,
    /// The keyring's key for this provider was found and not used: why.
    refused: Option<agent::credentials::KeyRefusal>,
    strict: bool,
    engine: EngineChoice,
}

impl ProviderForm {
    /// The form of a provider that does not exist yet.
    pub(crate) fn new_provider(cfg: &Config) -> Self {
        let mode = Mode::New(Draft::default());
        let mut form =
            Sheet::new("New provider", Scope::Saved, rows(&mode, cfg, false)).going_back();
        form.set_focus(NAME);
        Self {
            mode,
            form,
            sub: None,
            trail_tab: None,
            saving: false,
            test: Test::default(),
        }
    }

    /// The form of the configured provider `provider`.
    pub(crate) fn edit(provider: ProviderName, cfg: &Config) -> Self {
        let mode = Mode::Edit(provider);
        let form = Sheet::new(&title(&mode), Scope::Saved, rows(&mode, cfg, false)).going_back();
        Self {
            mode,
            form,
            sub: None,
            trail_tab: None,
            saving: false,
            test: Test::default(),
        }
    }

    /// Name `tab` in the trail of the form and its pickers: opened from the
    /// Model tab it still reads `Settings › Providers › Groq`.
    pub(crate) fn under_tab(mut self, tab: SettingsTab) -> Self {
        self.form = self.form.under_tab(tab);
        self.trail_tab = Some(tab);
        self
    }

    /// The provider being edited (`None` for a new one).
    pub(crate) fn provider(&self) -> Option<&ProviderName> {
        match &self.mode {
            Mode::Edit(provider) => Some(provider),
            Mode::New(_) => None,
        }
    }

    /// Whether the edited provider is no longer configured (deleted or renamed
    /// elsewhere): the form has nothing to show.
    pub(crate) fn gone(&self, cfg: &Config) -> bool {
        self.provider()
            .is_some_and(|provider| !cfg.providers.contains_key(provider))
    }

    pub(crate) fn sheet(&self) -> &Sheet {
        match &self.sub {
            Some(Sub::Protocol(sheet) | Sub::Engine(sheet)) => sheet,
            None => &self.form,
        }
    }

    pub(crate) fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.sub {
            Some(Sub::Protocol(sheet) | Sub::Engine(sheet)) => sheet,
            None => &mut self.form,
        }
    }

    /// Read the rows again as `cfg` stands now.
    pub(crate) fn refresh(&mut self, cfg: &Config) {
        self.form.set_title(&title(&self.mode));
        // While a key is written the hint row offers no edit: nothing changes
        // until the keyring answers.
        self.form.set_busy(self.saving);
        let mut form_rows = rows(&self.mode, cfg, self.saving);
        self.test.show(&mut form_rows);
        self.form.set_rows(form_rows);
        match (&mut self.sub, &self.mode) {
            (Some(Sub::Protocol(sheet)), mode) => {
                let chosen = view(mode, cfg).protocol;
                sheet.set_rows(protocol_rows(chosen));
            }
            (Some(Sub::Engine(sheet)), mode) => {
                let view = view(mode, cfg);
                sheet.set_rows(engine_rows(view.protocol, view.engine));
            }
            (None, _) => {}
        }
    }

    /// The key write this form started ended as `settled` says: the key row
    /// stops saying `saving…`, and a creation that went through is the form's
    /// outcome. A write that was another form's (this one was left, and
    /// another opened) is none of its business.
    pub(crate) fn settle(&mut self, settled: &Settled) -> Outcome {
        let mine = match &self.mode {
            Mode::Edit(provider) => provider == &settled.provider,
            Mode::New(draft) => draft.name.as_ref() == Some(&settled.provider),
        };
        if !mine {
            return Outcome::Stay;
        }
        self.saving = false;
        // The key it asked with may be another one now.
        self.test.forget();
        if settled.created {
            Outcome::Created(settled.provider.clone())
        } else {
            Outcome::Stay
        }
    }

    fn open_protocol(&mut self, cfg: &Config) {
        let chosen = view(&self.mode, cfg).protocol;
        let mut sheet = Sheet::new("Protocol", Scope::Saved, protocol_rows(chosen))
            .going_back()
            .beneath(&[&title(&self.mode)]);
        if let Some(tab) = self.trail_tab {
            sheet = sheet.under_tab(tab);
        }
        if let Some(protocol) = chosen {
            sheet.set_focus(&protocol_choice_id(protocol));
        }
        self.sub = Some(Sub::Protocol(sheet));
    }

    fn open_engine(&mut self, cfg: &Config) {
        let view = view(&self.mode, cfg);
        let mut sheet = Sheet::new(
            "Engine",
            Scope::Saved,
            engine_rows(view.protocol, view.engine),
        )
        .going_back()
        .beneath(&[&title(&self.mode)]);
        if let Some(tab) = self.trail_tab {
            sheet = sheet.under_tab(tab);
        }
        sheet.set_focus(&engine_choice_id(view.engine));
        self.sub = Some(Sub::Engine(sheet));
    }

    /// Answer `event`. The form's own state and the config move as the event
    /// says; the rows are read again after.
    pub(crate) fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Answer {
        // What the test asked about is changing: its answer no longer holds.
        if matches!(
            &event,
            SheetEvent::Save { .. } | SheetEvent::Choose(_) | SheetEvent::Toggle(_)
        ) {
            self.test.forget();
        }
        let answer = match (&self.sub, event) {
            (_, SheetEvent::Close) => Answer::stay(PanelAction::Close),
            (Some(_), SheetEvent::Back) => {
                self.sub = None;
                Answer::stay(PanelAction::None)
            }
            (None, SheetEvent::Back) => Answer {
                action: PanelAction::None,
                outcome: Outcome::Left,
            },
            // A key is being written: nothing else changes until the keyring
            // answers (the run loop refuses these keys before they get here).
            _ if self.saving => Answer::stay(PanelAction::None),
            (Some(Sub::Protocol(_)), SheetEvent::Choose(row)) => {
                let action = row
                    .strip_prefix(PROTOCOL_CHOICE)
                    .and_then(|name| name.parse::<BackendProtocol>().ok())
                    .map_or(PanelAction::None, |protocol| {
                        self.sub = None;
                        self.set_protocol(protocol, cfg, global_cfg, writer)
                    });
                Answer::stay(action)
            }
            (Some(Sub::Engine(_)), SheetEvent::Choose(row)) => {
                let action = parse_engine_choice(&row).map_or(PanelAction::None, |engine| {
                    self.sub = None;
                    self.set_engine(engine, cfg, global_cfg, writer)
                });
                Answer::stay(action)
            }
            (None, SheetEvent::Open(row)) if row == PROTOCOL => {
                self.open_protocol(cfg);
                Answer::stay(PanelAction::None)
            }
            (None, SheetEvent::Open(row)) if row == ENGINE => {
                self.open_engine(cfg);
                Answer::stay(PanelAction::None)
            }
            (None, SheetEvent::Toggle(row)) if row == STRICT_TOOLS => {
                Answer::stay(self.toggle_strict_tools(cfg, global_cfg, writer))
            }
            (None, SheetEvent::Save { row, value }) => {
                Answer::stay(self.save_field(&row, &value, cfg, global_cfg, writer))
            }
            (None, SheetEvent::Run(row)) if row == TEST_CONNECTION => {
                Answer::stay(self.run_test(cfg))
            }
            (None, SheetEvent::Run(row)) if row == CREATE => self.create(cfg, global_cfg, writer),
            (None, SheetEvent::Run(row)) if row == DELETE => self.delete(cfg, global_cfg, writer),
            _ => Answer::stay(PanelAction::None),
        };
        self.refresh(cfg);
        answer
    }

    /// A protocol chosen: a new provider keeps it in its draft; an existing one
    /// saves it, and an engine that does not serve it goes back to `auto`.
    fn set_protocol(
        &mut self,
        protocol: BackendProtocol,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match &mut self.mode {
            Mode::New(draft) => {
                draft.protocol = protocol;
                if draft
                    .engine
                    .named()
                    .is_some_and(|engine| !agent::providers::engine::serves(engine, protocol))
                {
                    draft.engine = EngineChoice::Auto;
                }
                PanelAction::None
            }
            Mode::Edit(provider) => {
                if cfg.protocol_of(provider) == Some(protocol) {
                    return PanelAction::None;
                }
                // With no base URL the provider talks to its protocol's own
                // cloud: its key must never be sent to another vendor's.
                if let Some(message) =
                    cloud_guard(provider, protocol, cfg.provider_base_url(provider))
                {
                    return PanelAction::Message(message);
                }
                let provider = provider.clone();
                self.repoint(
                    &provider.clone(),
                    Edit::new(move |config| {
                        // Only a real change claims the mark: confirming what is
                        // there says nothing about where the key goes.
                        if config.protocol_of(&provider) != Some(protocol) {
                            config.claim_key_mark(&provider);
                        }
                        let section = config.provider_mut(&provider);
                        section.protocol = Some(protocol);
                        if section
                            .engine
                            .and_then(EngineChoice::named)
                            .is_some_and(|engine| {
                                !agent::providers::engine::serves(engine, protocol)
                            })
                        {
                            section.engine = None;
                        }
                    }),
                    cfg,
                    global_cfg,
                    writer,
                )
            }
        }
    }

    /// An engine chosen; one chosen with an empty base URL fills it with the
    /// engine's usual address.
    fn set_engine(
        &mut self,
        choice: EngineChoice,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match &mut self.mode {
            Mode::New(draft) => {
                draft.engine = choice;
                if draft.base_url.is_none() {
                    draft.base_url = choice
                        .named()
                        .and_then(|engine| {
                            agent::providers::engine::preset_base_url(engine, draft.protocol)
                        })
                        .map(str::to_string);
                }
                PanelAction::None
            }
            Mode::Edit(provider) => {
                // Whether the base URL is empty is the merged config's answer,
                // the one the person sees: a project's base URL is not
                // overwritten in the global file behind it.
                let preset = choice
                    .named()
                    .filter(|_| cfg.provider_base_url(provider).is_none())
                    .zip(cfg.protocol_of(provider))
                    .and_then(|(engine, protocol)| {
                        agent::providers::engine::preset_base_url(engine, protocol)
                    });
                let provider = provider.clone();
                self.repoint(
                    &provider.clone(),
                    Edit::new(move |config| {
                        // Claimed before the address moves, and only if it does.
                        if preset.is_some_and(|url| {
                            config.provider_base_url(&provider).as_deref() != Some(url)
                        }) {
                            config.claim_key_mark(&provider);
                        }
                        let section = config.provider_mut(&provider);
                        section.engine = choice.named().map(EngineChoice::Named);
                        if let Some(url) = preset {
                            section.base_url = Some(url.to_string());
                        }
                    }),
                    cfg,
                    global_cfg,
                    writer,
                )
            }
        }
    }

    fn toggle_strict_tools(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match &mut self.mode {
            Mode::New(draft) => {
                let current = draft.strict.unwrap_or_else(|| {
                    agent::providers::strict_tools_default(draft.base_url.is_some())
                });
                draft.strict = Some(!current);
                PanelAction::None
            }
            Mode::Edit(provider) => {
                let on = !strict_tools(provider, cfg);
                apply_config_change(cfg, global_cfg, writer, |config| {
                    config.provider_mut(provider).constrain_tools = Some(on);
                });
                PanelAction::ReloadConfig
            }
        }
    }

    /// `enter` in the field editor: the field's new text.
    fn save_field(
        &mut self,
        row: &str,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let value = value.trim();
        match row {
            NAME => self.save_name(value, cfg, global_cfg, writer),
            BASE_URL => self.save_base_url(value, cfg, global_cfg, writer),
            API_KEY => self.save_key(value, cfg, global_cfg),
            API_KEY_ENV => self.save_key_env(value, cfg, global_cfg, writer),
            _ => PanelAction::None,
        }
    }

    fn save_name(
        &mut self,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let name = match ProviderName::new(value) {
            Ok(name) => name,
            Err(error) => return PanelAction::Message(format!("Provider name: {error}.")),
        };
        if cfg.providers.contains_key(&name) || global_cfg.providers.contains_key(&name) {
            if self.provider() == Some(&name) {
                return PanelAction::None;
            }
            return PanelAction::Message(format!("A provider named {name} already exists."));
        }
        match &mut self.mode {
            Mode::New(draft) => {
                draft.name = Some(name);
                PanelAction::None
            }
            Mode::Edit(old) => {
                let old = old.clone();
                self.rename(&old, name, cfg, global_cfg, writer)
            }
        }
    }

    /// Rename `old` to `new`: the keyring entry moves first (copied, read back),
    /// then the config (the provider, the model in use, the saved effort) is
    /// written; the old keyring entry goes last. Any step that fails puts the
    /// earlier ones back and says so.
    fn rename(
        &mut self,
        old: &ProviderName,
        new: ProviderName,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(section) = global_cfg.providers.get(old) else {
            return PanelAction::Message(format!(
                "{old} comes from this project's config; rename it there."
            ));
        };
        // A project that also sets this provider (or the model on it) keeps the
        // old name there: renaming here would leave it pointing at nothing.
        if rename::project_sets_provider(cfg, global_cfg, old) {
            return PanelAction::Message(format!(
                "{old} is also set in this project's config: rename it there first."
            ));
        }
        let store = writer.credentials().as_ref();
        let old_account = provider_account(old.as_str());
        let new_account = provider_account(new.as_str());
        let marked = section.has_keyring_secret;
        // The key as it was copied under the new account, to put it back where a
        // store that holds one entry for two spellings loses it
        // ([`rename::drop_entry`]).
        let mut moved: Option<SecretString> = None;
        if marked {
            // The keyring's entry is the truth: another process may have changed
            // the key since this one read it. The session's copy is the fallback.
            // Two narrow residuals are known and left: if this one read fails once
            // after another process stored a newer key, the older session copy is
            // what gets copied (and may overwrite the newer one); and a store that
            // answers wrong bytes once on this first read gets those bytes copied.
            // The entry is copied AS IT IS, with the address it records: a key
            // not entered for this provider's address stays refused under the new
            // name, and is never made to match by the move. The session's copy is
            // bound to the address the section has.
            let held = global_cfg.resolved_keys.get(old).and_then(|held| {
                let held = SecretString::from(held.expose_secret().to_string());
                bound_key(global_cfg, old, held)
                    .ok()
                    .and_then(|bound| bound.encode().ok())
            });
            let key = match store.get(&old_account) {
                Ok(Some(found)) => Some(found),
                Ok(None) => held,
                Err(error) => match held {
                    Some(held) => Some(held),
                    None => {
                        return PanelAction::Message(format!(
                            "Could not read the key of {old} from the OS keyring: {error}. \
                             It was not renamed."
                        ));
                    }
                },
            };
            if let Some(key) = key {
                // A write that failed wrote nothing: there is nothing to take
                // back, and on a keyring that holds one entry for two spellings
                // deleting "the new entry" would delete the key's only copy.
                if store.set(&new_account, &key).is_err() {
                    return PanelAction::Message(format!(
                        "Could not copy its key to the OS keyring under the new name. {old} was not \
                         renamed."
                    ));
                }
                let verified = store
                    .get(&new_account)
                    .ok()
                    .flatten()
                    .is_some_and(|back| back.expose_secret() == key.expose_secret());
                if !verified {
                    let lost = rename::discard_bad_copy(store, &new_account, &old_account, &key)
                        == rename::Dropped::KeyLost;
                    return PanelAction::Message(format!(
                        "Could not copy its key to the OS keyring under the new name. {old} was not \
                         renamed.{}",
                        if lost { LOST_KEY } else { "" }
                    ));
                }
                moved = Some(key);
            }
        }
        let mut new_cfg = (**cfg).clone();
        new_cfg.rename_provider(old, &new);
        let mut new_global = (**global_cfg).clone();
        new_global.rename_provider(old, &new);
        writer.save_removing(new_global.clone(), agent::config::Removal::NONE);
        if let Err(error) = writer.flush_checked() {
            // The write may still land: neither keyring entry is touched, and the
            // file may name either provider.
            if matches!(error, crate::config_writer::FlushError::TimedOut(_)) {
                return PanelAction::Message(format!(
                    "The save of the rename of {old} did not finish ({error}). It may or may \
                     not have been renamed; if its key is missing, enter it again in /provider."
                ));
            }
            // The file still has the old provider: the new entry goes.
            let lost = moved.as_ref().is_some_and(|key| {
                rename::drop_entry(store, &new_account, &old_account, key)
                    == rename::Dropped::KeyLost
            });
            return PanelAction::Message(format!(
                "Could not save the rename of {old}: {error}. It was not renamed.{}",
                if lost { LOST_KEY } else { "" }
            ));
        }
        *global_cfg = Arc::new(new_global);
        *cfg = Arc::new(new_cfg);
        writer.settle_documents(global_cfg, cfg);
        let mut message = format!("Renamed provider {old} to {new}.");
        if let Some(key) = &moved {
            match rename::drop_entry(store, &old_account, &new_account, key) {
                rename::Dropped::Done => {}
                rename::Dropped::NotDeleted => {
                    message.push_str(" Its old keyring entry could not be removed.");
                }
                rename::Dropped::KeyLost => message.push_str(LOST_KEY),
            }
        }
        self.mode = Mode::Edit(new.clone());
        PanelAction::ProviderRenamed {
            from: old.clone(),
            to: new,
            message,
        }
    }

    /// Re-point `provider` (`edit` changes its address or protocol). A provider
    /// with a saved key keeps it: the key's entry is rewritten for the new
    /// address off the event loop, the edit is saved when that is done, and a
    /// save that fails puts the old address back ([`KeyJob::repoint`]). The key
    /// is only ever used where its entry says it was entered, so the order of the
    /// two writes can leave a key unused but never sent to the wrong server.
    ///
    /// With no saved key, or a keyring known to be unreachable, the edit is made
    /// at once, as for any setting: an unreachable keyring leaves the entry at the
    /// old address, and the next start says the key is to be entered again.
    fn repoint(
        &mut self,
        provider: &ProviderName,
        edit: Edit,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let saved = global_cfg
            .providers
            .get(provider)
            .is_some_and(|section| section.has_keyring_secret);
        if saved && !cfg.keyring_unavailable() {
            let from = key_address(global_cfg, provider);
            let to = {
                let mut after = (**global_cfg).clone();
                edit.apply(&mut after);
                after.inherit_protocols(cfg);
                key_address(&after, provider)
            };
            if let (Some(from), Some(to)) = (from, to) {
                if !same_key_address(&from, &to) {
                    self.saving = true;
                    return PanelAction::WriteKey(Box::new(KeyJob::repoint(
                        provider.clone(),
                        from,
                        to,
                        edit,
                    )));
                }
            }
        }
        apply_config_change(cfg, global_cfg, writer, |config| edit.apply(config));
        if saved && cfg.keyring_unavailable() {
            return PanelAction::ReloadConfigWithMessage(format!(
                "The OS keyring is unavailable, so the saved key of {provider} stays recorded for \
                 its old address: enter it again in /provider once the keyring is back."
            ));
        }
        PanelAction::ReloadConfig
    }

    fn save_base_url(
        &mut self,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let named = match &self.mode {
            Mode::New(draft) => draft.name.clone(),
            Mode::Edit(provider) => Some(provider.clone()),
        };
        if !value.is_empty() {
            // Refused here with the words the resolver would use at the first
            // request: a plain `http` URL outside the local network.
            let stand_in = ProviderName::new("new provider").ok();
            let provider = named.as_ref().or(stand_in.as_ref());
            if let Some(provider) = provider {
                let allow = cfg.allow_insecure_http(provider);
                if let Err(message) =
                    agent::providers::resolver::check_base_url_transport(provider, value, allow)
                {
                    return PanelAction::Message(message);
                }
            }
        }
        let value = (!value.is_empty()).then(|| value.to_string());
        match &mut self.mode {
            Mode::New(draft) => {
                draft.base_url = value;
                PanelAction::None
            }
            Mode::Edit(provider) => {
                // Clearing it would send the provider's key to its protocol's
                // own cloud, which a custom provider is not.
                if value.is_none() {
                    if let Some(protocol) = cfg.protocol_of(provider) {
                        if let Some(message) = cloud_guard(provider, protocol, None) {
                            return PanelAction::Message(message);
                        }
                    }
                }
                let provider = provider.clone();
                self.repoint(
                    &provider.clone(),
                    Edit::new(move |config| {
                        // Only a real change claims the mark: the editor opens
                        // filled, so confirming it unchanged is not a re-pointing.
                        if config.provider_base_url(&provider) != value {
                            config.claim_key_mark(&provider);
                        }
                        config.provider_mut(&provider).base_url.clone_from(&value);
                    }),
                    cfg,
                    global_cfg,
                    writer,
                )
            }
        }
    }

    /// An empty key keeps the saved one (never cleared by accident). A key goes
    /// to the OS keyring first, off the event loop (a [`KeyJob`]); when it
    /// cannot be written nothing changes and the sheet stays open with the
    /// reason.
    fn save_key(&mut self, value: &str, cfg: &Config, global_cfg: &Config) -> PanelAction {
        if value.is_empty() {
            return PanelAction::None;
        }
        let named = match &self.mode {
            Mode::New(draft) => draft.name.clone(),
            Mode::Edit(provider) => Some(provider.clone()),
        };
        if cfg.keyring_unavailable() {
            let for_note = named.or_else(|| ProviderName::new("this provider").ok());
            return PanelAction::Message(for_note.map_or_else(String::new, |provider| {
                cfg.keyring_unavailable_note(&provider)
            }));
        }
        let key = SecretString::from(value.to_string());
        match &mut self.mode {
            Mode::New(draft) => {
                draft.key = Some(key);
                PanelAction::None
            }
            Mode::Edit(provider) => {
                // A provider with no protocol could not have its mark saved, so
                // its key would sit in the keyring and never be fetched.
                if let Err(error) = agent::credentials::ensure_recordable(cfg, provider) {
                    return PanelAction::Message(format!(
                        "Could not save the API key for {provider}: {error}."
                    ));
                }
                // Bound to the address the file will have for it: the global
                // document, which holds the mark. A provider only a project file
                // declares gets a section there that takes its protocol along (see
                // `apply_config_change`), without the address.
                let mut document = global_cfg.clone();
                document.provider_mut(provider);
                document.inherit_protocols(cfg);
                // The form shows the address the project gave. A key is saved for
                // the address in the user's own file, and outside this project
                // that is where it would go: when the two differ the key is not
                // stored (it would be bound to an address the person never saw).
                let own = key_address(&document, provider);
                if !own
                    .zip(key_address(cfg, provider))
                    .is_some_and(|(own, shown)| same_key_address(&own, &shown))
                {
                    let file = cfg.key_withheld(provider).map_or_else(
                        || "a project config".to_string(),
                        |withheld| crate::sanitize::path_text(&withheld.file),
                    );
                    let words = format!(
                        "Set the Base URL here first: this provider's address comes from {file}; \
                         a key is saved for the address in your own config."
                    );
                    return PanelAction::Message(
                        crate::sanitize::sanitize_text(&words).into_owned(),
                    );
                }
                let bound = match bound_key(&document, provider, key) {
                    Ok(bound) => bound,
                    Err(error) => {
                        return PanelAction::Message(format!(
                            "Could not save the API key for {provider}: {error}."
                        ));
                    }
                };
                let provider = provider.clone();
                self.saving = true;
                PanelAction::WriteKey(Box::new(KeyJob::record(provider, bound)))
            }
        }
    }

    /// The variable the key is read from: a valid name (or empty, to clear it).
    /// Only the name is saved, in the config file; the value is never read here.
    fn save_key_env(
        &mut self,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if !value.is_empty() && !agent::config::is_key_variable_name(value) {
            return PanelAction::Message(
                "API key variable: use letters, digits and `_`, not starting with a digit, and not a \
                 system variable such as PATH or HOME."
                    .to_string(),
            );
        }
        let value = (!value.is_empty()).then(|| value.to_string());
        match &mut self.mode {
            Mode::New(draft) => {
                draft.key_env = value;
                PanelAction::None
            }
            Mode::Edit(provider) => {
                apply_config_change(cfg, global_cfg, writer, |config| {
                    config
                        .providers
                        .entry(provider.clone())
                        .or_default()
                        .api_key_env
                        .clone_from(&value);
                });
                // The name is the user's, saved in their own file, for the address
                // that file gives. A provider whose address only a project file sets
                // has none there, and the next start withholds the variable like a
                // key; no reload re-reads the files before that, so the same route
                // test decides here (not whether the file has a section: any other
                // edit gives it one), and the session withholds it too.
                let withheld = Arc::make_mut(cfg).withhold_by_route(global_cfg, provider);
                match withheld
                    .then(|| crate::boot_keys::withheld_key_notice_for(cfg, global_cfg, provider))
                    .flatten()
                {
                    Some(notice) => PanelAction::ReloadConfigWithMessage(notice),
                    None => PanelAction::ReloadConfig,
                }
            }
        }
    }

    /// `Create provider`: validate the draft, write the key to the keyring,
    /// then the provider's section.
    fn create(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Answer {
        let Mode::New(draft) = &self.mode else {
            return Answer::stay(PanelAction::None);
        };
        let refuse = |words: &str| Answer::stay(PanelAction::Message(words.to_string()));
        let Some(name) = draft.name.clone() else {
            return refuse("Name the provider first.");
        };
        if cfg.providers.contains_key(&name) || global_cfg.providers.contains_key(&name) {
            return refuse(&format!("A provider named {name} already exists."));
        }
        // The engine's usual address stands in for a base URL not typed.
        let base_url = draft.base_url.clone().or_else(|| {
            draft
                .engine
                .named()
                .and_then(|engine| {
                    agent::providers::engine::preset_base_url(engine, draft.protocol)
                })
                .map(str::to_string)
        });
        // The two names with an official cloud need none.
        if base_url.is_none() && name.legacy_protocol() != Some(draft.protocol) {
            return refuse(
                "A base URL is needed: the server this provider talks to (or pick an engine \
                 with a usual address).",
            );
        }
        let protocol = draft.protocol;
        let key_env = draft.key_env.clone();
        let engine = draft.engine.named().map(EngineChoice::Named);
        let strict = (protocol == BackendProtocol::OpenAi)
            .then_some(draft.strict)
            .flatten();
        let section = agent::config::schema::ProviderConfig {
            protocol: Some(protocol),
            base_url,
            api_key_env: key_env,
            engine,
            constrain_tools: strict,
            ..Default::default()
        };
        // A key typed before the provider existed goes to the keyring first,
        // off the event loop; the file follows when the keyring has taken it
        // ([`KeyJob`]). Without one the file is the only write.
        if let Some(key) = &draft.key {
            if cfg.keyring_unavailable() {
                return Answer::stay(PanelAction::Message(cfg.keyring_unavailable_note(&name)));
            }
            let key = SecretString::from(key.expose_secret().to_string());
            // Bound to the address the new section has.
            let mut document = Config::default();
            document.add_provider(name.clone(), section.clone());
            let bound = match bound_key(&document, &name, key) {
                Ok(bound) => bound,
                Err(error) => {
                    return refuse(&format!("Could not save the API key for {name}: {error}."));
                }
            };
            self.saving = true;
            return Answer::stay(PanelAction::WriteKey(Box::new(KeyJob::create(
                name, section, bound,
            ))));
        }
        if let Err(error) = commit_creation(&name, &section, None, cfg, global_cfg, writer) {
            return refuse(&format!(
                "Could not save {name}: {error}. Nothing was created."
            ));
        }
        Answer {
            action: PanelAction::ReloadConfigWithMessage(format!("Created provider {name}.")),
            outcome: Outcome::Created(name),
        }
    }

    fn delete(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Answer {
        let Mode::Edit(provider) = &self.mode else {
            return Answer::stay(PanelAction::None);
        };
        let provider = provider.clone();
        let (action, deleted) = super::delete_provider(&provider, cfg, global_cfg, writer);
        Answer {
            action,
            outcome: if deleted {
                Outcome::Deleted
            } else {
                Outcome::Stay
            },
        }
    }
}

/// Why `provider` may not be left without a base URL on `protocol`: it has
/// no cloud of its own there (only `anthropic` and `openai` do, on their own
/// protocol), so an empty one would send its key to another vendor's server.
/// `None` when a base URL is set or the provider is that vendor's.
fn cloud_guard(
    provider: &ProviderName,
    protocol: BackendProtocol,
    base_url: Option<String>,
) -> Option<String> {
    if base_url.is_some() || provider.legacy_protocol() == Some(protocol) {
        return None;
    }
    let vendor = match protocol {
        BackendProtocol::OpenAi => "OpenAI",
        BackendProtocol::Anthropic => "Anthropic",
    };
    Some(format!(
        "Set a base URL first: without one, {provider} talks to {vendor}'s own cloud."
    ))
}

/// Why a named engine is not the server requests reach: with no base URL a
/// provider talks to its protocol's own cloud, which no engine but that
/// cloud's is. `None` when the engine is `auto`, a base URL is set, or the
/// engine is that cloud's.
fn engine_without_address(
    engine: EngineChoice,
    protocol: Option<BackendProtocol>,
    base_url: Option<&str>,
) -> Option<String> {
    let engine = engine.named()?;
    let (vendor, cloud) = match protocol? {
        BackendProtocol::OpenAi => ("OpenAI", Engine::OpenAi),
        BackendProtocol::Anthropic => ("Anthropic", Engine::Anthropic),
    };
    if base_url.is_some() || engine == cloud {
        return None;
    }
    let named = if engine == Engine::Generic {
        "a server of your own".to_string()
    } else {
        engine.label().to_string()
    };
    Some(format!(
        "No base URL, so requests go to {vendor}'s own cloud, not to {named}. Set the Base URL."
    ))
}

/// The form's title: the provider's name, or `New provider`.
fn title(mode: &Mode) -> String {
    match mode {
        Mode::New(_) => "New provider".to_string(),
        Mode::Edit(provider) => provider.to_string(),
    }
}

/// Whether the provider speaks the `OpenAI` protocol: the one with strict tool
/// calls. A protocol is the provider's setting, never read from its name.
fn is_openai(protocol: Option<BackendProtocol>) -> bool {
    protocol == Some(BackendProtocol::OpenAi)
}

/// Whether `provider`'s tool calls are constrained to their schemas: the
/// saved choice, else the default for its endpoint.
pub(crate) fn strict_tools(provider: &ProviderName, cfg: &Config) -> bool {
    let custom_endpoint = cfg.provider_base_url(provider).is_some();
    cfg.constrain_tools(provider)
        .unwrap_or_else(|| agent::providers::strict_tools_default(custom_endpoint))
}

/// How the form reads an environment variable: the process's, or a test's own.
pub(crate) type EnvReader<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The process's environment.
fn process_env(var: &str) -> Option<String> {
    std::env::var(var).ok()
}

fn view(mode: &Mode, cfg: &Config) -> View {
    view_in(mode, cfg, &process_env)
}

/// [`view`] reading variables through `env`.
fn view_in(mode: &Mode, cfg: &Config, env: EnvReader) -> View {
    match mode {
        Mode::New(draft) => View {
            name: draft.name.as_ref().map(ToString::to_string),
            protocol: Some(draft.protocol),
            base_url: draft.base_url.clone(),
            key_set: draft.key.is_some(),
            from_variable: None,
            key_held: false,
            key_env: draft.key_env.clone(),
            withheld: None,
            key_lost: false,
            refused: None,
            strict: draft.strict.unwrap_or_else(|| {
                agent::providers::strict_tools_default(draft.base_url.is_some())
            }),
            engine: draft.engine,
        },
        Mode::Edit(provider) => View {
            name: Some(provider.to_string()),
            protocol: cfg.protocol_of(provider),
            base_url: cfg.provider_base_url(provider),
            key_set: cfg.api_key(provider).is_some(),
            from_variable: cfg.key_from_variable_in(provider, env).map(str::to_string),
            key_held: cfg.resolved_keys.contains_key(provider),
            key_env: cfg
                .providers
                .get(provider)
                .and_then(|section| section.api_key_env.clone()),
            withheld: cfg.key_withheld(provider).map(|withheld| {
                let words = format!(
                    "{} changes the {}",
                    crate::sanitize::path_text(&withheld.file),
                    crate::boot_keys::settings_words(&withheld.changed)
                );
                crate::sanitize::sanitize_text(&words).into_owned()
            }),
            key_lost: cfg.key_withheld_in_use_in(provider, env).is_some(),
            refused: cfg.refused_keys.get(provider).copied(),
            strict: strict_tools(provider, cfg),
            engine: cfg.provider_engine(provider),
        },
    }
}

/// The form's rows. The provider is `provider` for the notes about its key;
/// `saving` says its key is being written, which the key row shows.
fn rows(mode: &Mode, cfg: &Config, saving: bool) -> Vec<Row> {
    rows_in(mode, cfg, saving, &process_env)
}

/// [`rows`] reading variables through `env`.
fn rows_in(mode: &Mode, cfg: &Config, saving: bool, env: EnvReader) -> Vec<Row> {
    let view = view_in(mode, cfg, env);
    let creating = matches!(mode, Mode::New(_));
    let provider_for_notes = match mode {
        Mode::Edit(provider) => ProviderName::new(provider.as_str()).ok(),
        Mode::New(draft) => draft
            .name
            .clone()
            .or_else(|| ProviderName::new("this provider").ok()),
    };
    let unavailable = cfg.keyring_unavailable();
    let key = if saving {
        Unset::Saving
    } else if view.key_set {
        Unset::Secret
    } else if unavailable {
        Unset::KeyringUnavailable
    } else {
        Unset::NotSet
    };
    let key_row = Row::value(API_KEY, "API key", None, key).secret();
    let key_row = if unavailable {
        // Without a keyring a key cannot be kept: say where one can come from.
        let note = provider_for_notes
            .as_ref()
            .map(|provider| cfg.keyring_unavailable_note(provider))
            .unwrap_or_default();
        let row = key_row.detail(&note);
        if view.key_set {
            row
        } else {
            row.failing()
        }
    } else if creating {
        let account = view
            .name
            .as_deref()
            .map_or_else(|| "provider:<name>".to_string(), provider_account);
        key_row.detail(&format!(
            "Typed fresh; a saved key is never shown. Saved to the OS keyring as {account}, never to config.yaml."
        ))
    } else {
        key_row
            .detail("Typed fresh; a saved key is never shown. Saving it empty keeps the saved key.")
    };
    // A key a project config took away is not used here, though one is saved:
    // the row would otherwise say only `not set`.
    let key_row = match (&view.withheld, view.key_lost) {
        (Some(words), true) => key_row
            .detail(&format!(
                "Not used in this project: {words}. A key is used only with the address your \
                 own config gives; set the address here, or give this project a provider of \
                 its own."
            ))
            .failing(),
        _ => key_row,
    };
    // A saved key the keyring's entry says is for another address (or that cannot
    // be read) is not used either: say why, where the person is looking.
    let key_row = match view.refused {
        Some(refusal) if !view.key_set => key_row
            .detail(match refusal {
                agent::credentials::KeyRefusal::OtherAddress => {
                    "The saved key was entered for another address, so it is not used; enter \
                     it again."
                }
                agent::credentials::KeyRefusal::Unreadable => {
                    "The saved key could not be read, so it is not used; enter it again."
                }
                agent::credentials::KeyRefusal::NewerLulu => {
                    "The saved key was written by a newer lulu, so it is not used; update \
                     lulu, or enter it again."
                }
            })
            .failing(),
        _ => key_row,
    };
    // A set variable is the key in use, whatever else is saved: say so, never the
    // value.
    let key_row = match (&view.from_variable, saving) {
        (Some(variable), false) => variable_key_row(variable, view.key_held),
        _ => key_row,
    };
    // A provider with no cloud of its own has no default address: it needs one.
    let has_cloud = match (&view.name, view.protocol) {
        (Some(name), Some(protocol)) => {
            ProviderName::new(name)
                .ok()
                .and_then(|name| name.legacy_protocol())
                == Some(protocol)
        }
        _ => false,
    };
    let base_url_unset = if has_cloud {
        Unset::Default(None)
    } else {
        Unset::NotSet
    };
    let mut rows = vec![
        Row::value(NAME, "Name", view.name.as_deref(), Unset::NotSet).detail(if creating {
            "What you pick this provider by: letters, digits, spaces, `.`, `_` and `-`."
        } else {
            "Renaming moves its key, its models, its saved effort and the model in use with it."
        }),
        Row::link(PROTOCOL, "Protocol", protocol_words(view.protocol))
            .detail("The wire protocol of the server: OpenAI's or Anthropic's."),
        Row::value(
            BASE_URL,
            "Base URL",
            view.base_url.as_deref(),
            base_url_unset,
        )
        .detail("Any server speaking this provider's protocol; empty is the protocol's own."),
        key_row,
        key_env_row(&view),
    ];
    if is_openai(view.protocol) {
        rows.push(
            Row::toggle(STRICT_TOOLS, "Strict tool calls", view.strict)
                .detail("Constrain each tool call to its schema; off sends native tool calls."),
        );
    }
    let engine_row = Row::link(ENGINE, "Engine", &engine_words(view.engine)).detail(
        "The server behind the base URL: auto detects it from its answers; naming one skips detection.",
    );
    rows.push(
        match engine_without_address(view.engine, view.protocol, view.base_url.as_deref()) {
            Some(words) => engine_row.detail(&words).failing(),
            None => engine_row,
        },
    );
    rows.push(
        Row::action(TEST_CONNECTION, "Test connection", false)
            .detail("Asks the server for its models with this key and address; nothing is saved."),
    );
    match mode {
        Mode::New(_) => rows.push(
            Row::action(CREATE, "Create provider", false)
                .detail("Writes the provider to config.yaml and its key to the OS keyring.")
                .set_apart(),
        ),
        Mode::Edit(provider) => rows.push(
            Row::action(DELETE, "Delete this provider", true)
                .asking(&format!("Delete provider {provider}")),
        ),
    }
    rows
}

/// The API key row while the set variable `variable` is the key in use: it says
/// so (`from $NAME`, or `overridden by $NAME` when a key is saved beside it), never
/// the value.
pub(crate) fn variable_key_row(variable: &str, held: bool) -> Row {
    let (words, detail) = if held {
        (
            format!("overridden by ${variable}"),
            format!(
                "A key saved here is kept, but the set variable ${variable} is the key in use \
                 while it is set."
            ),
        )
    } else {
        (
            format!("from ${variable}"),
            format!(
                "The key is the value of ${variable} (never shown). A key saved here is kept \
                 and used when the variable is not set."
            ),
        )
    };
    Row::value(API_KEY, "API key", Some(&words), Unset::NotSet)
        .secret()
        .detail(&detail)
}

/// The `API key variable` row: the NAME of the variable the key is read from
/// (plain text, not secret: only the name is ever saved).
fn key_env_row(view: &View) -> Row {
    let shown = view
        .key_env
        .as_deref()
        .map(|name| crate::sanitize::sanitize_text(name).into_owned());
    let valid = view
        .key_env
        .as_deref()
        .is_none_or(agent::config::is_key_variable_name);
    let withheld = view.withheld.as_ref().map(|words| {
        format!(
            "Not used in this project: {words}, so the variable is not read here until your own \
             config gives the address. Only the name is saved, in your own config file."
        )
    });
    let detail = if let (true, Some(words)) = (valid, withheld.as_deref()) {
        words
    } else if valid {
        "Read the key from this environment variable when it is set; it wins over the keyring. \
         Only the name is saved."
    } else {
        "Not a usable variable name (letters, digits and `_`, not starting with a digit, not a \
         system variable such as PATH or HOME): it is ignored."
    };
    let row = Row::value(
        API_KEY_ENV,
        "API key variable",
        shown.as_deref(),
        Unset::NotSet,
    )
    .detail(detail);
    if valid {
        row
    } else {
        row.failing()
    }
}

/// The rows of `provider`'s form, for the palette.
pub(crate) fn rows_for(provider: &ProviderName, cfg: &Config) -> Vec<Row> {
    rows(&Mode::Edit(provider.clone()), cfg, false)
}

/// [`rows_for`] reading variables through `env`, so a test can set one without
/// touching the process's environment.
#[cfg(test)]
pub(crate) fn rows_for_in(provider: &ProviderName, cfg: &Config, env: EnvReader) -> Vec<Row> {
    rows_in(&Mode::Edit(provider.clone()), cfg, false, env)
}

fn protocol_words(protocol: Option<BackendProtocol>) -> &'static str {
    protocol.map_or("none", BackendProtocol::config_str)
}

fn protocol_choice_id(protocol: BackendProtocol) -> String {
    format!("{PROTOCOL_CHOICE}{}", protocol.config_str())
}

/// The protocol picker: every protocol, each with what speaks it.
fn protocol_rows(chosen: Option<BackendProtocol>) -> Vec<Row> {
    BackendProtocol::ALL
        .into_iter()
        .map(|protocol| {
            let detail = match protocol {
                BackendProtocol::OpenAi => {
                    "OpenAI, and the servers that copy its API: Ollama, llama.cpp, vLLM, LM Studio, OpenRouter, Groq."
                }
                BackendProtocol::Anthropic => "Anthropic, and the servers that copy its API.",
            };
            Row::choice(
                &protocol_choice_id(protocol),
                protocol.config_str(),
                chosen == Some(protocol),
            )
            .detail(detail)
        })
        .collect()
}

/// A provider's engine as the picker names it: `auto`, or the engine.
fn engine_words(choice: EngineChoice) -> String {
    choice
        .named()
        .map_or_else(|| AUTO.to_string(), |engine| engine.label().to_string())
}

/// The picker row id of `choice`.
fn engine_choice_id(choice: EngineChoice) -> String {
    let name = choice.named().map_or(AUTO, Engine::as_str);
    format!("{ENGINE_CHOICE}{name}")
}

fn parse_engine_choice(row: &str) -> Option<EngineChoice> {
    let name = row.strip_prefix(ENGINE_CHOICE)?;
    if name == AUTO {
        return Some(EngineChoice::Auto);
    }
    name.parse::<Engine>().ok().map(EngineChoice::Named)
}

/// The engine picker's rows: `auto`, then every engine that serves the
/// provider's protocol, each with the address it is usually on.
pub(crate) fn engine_rows(protocol: Option<BackendProtocol>, chosen: EngineChoice) -> Vec<Row> {
    let mut rows = vec![Row::choice(
        &engine_choice_id(EngineChoice::Auto),
        AUTO,
        chosen == EngineChoice::Auto,
    )
    .detail("Detect the engine from the server's own answers when the model loads.")];
    let Some(protocol) = protocol else {
        return rows;
    };
    for engine in Engine::ALL
        .into_iter()
        .filter(|engine| agent::providers::engine::serves(*engine, protocol))
    {
        let choice = EngineChoice::Named(engine);
        let row = Row::choice(&engine_choice_id(choice), engine.label(), chosen == choice);
        let row = match agent::providers::engine::preset_base_url(engine, protocol) {
            Some(url) => row
                .aside(url)
                .detail(&format!("Skip detection; an empty base URL takes {url}.")),
            None => row.detail("Skip detection."),
        };
        rows.push(row);
    }
    rows
}
