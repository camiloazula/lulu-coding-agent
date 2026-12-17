//! The provider keys a config holds for this process, and the OS keyring as
//! this process found it: a part of [`Config`] that is never saved, with the
//! methods that hold, carry and find a provider's key.

use std::collections::BTreeMap;
use std::path::PathBuf;

use model::{BackendProtocol, ProviderName};
use secrecy::{ExposeSecret, SecretString};

use super::{
    api_key_env_var, is_key_variable_name, Config, ProjectKeyVariable, WithheldKey, SECRET_ENV_VARS,
};
use crate::loader::key_route::same_address;

/// The keys of [`Config::held_keys`](super::Config::held_keys): what this
/// process holds and refused, and whether and where it reaches the OS keyring.
/// Each describes this process, so none is read from or written to a file.
#[derive(Clone, Default)]
pub struct HeldKeys {
    /// The provider keys this process holds: hydrated from the OS keyring at
    /// boot ([`crate::credentials::hydrate_keys`]), handed over by an embedding
    /// host. NEVER serialized (`serde(skip)` is the guarantee no write path can
    /// emit a key), never printed by `Debug` (names only). Read through
    /// [`Config::api_key`](super::Config::api_key); change through
    /// [`Config::set_resolved_key`](super::Config::set_resolved_key) or
    /// [`crate::credentials::set_provider_key`]. Public only because a struct
    /// with a private field cannot be built with `..Default::default()` by
    /// another crate, which every client and test does.
    pub resolved_keys: BTreeMap<ProviderName, SecretString>,
    /// The providers whose saved key was found in the keyring and NOT used: it
    /// was entered for another address, or is not in the format lulu writes
    /// (see [`crate::credentials::KeyRefusal`]). Set by hydration, cleared when
    /// a key is held for the provider again. Never saved. Public for the same
    /// reason as `resolved_keys`.
    pub refused_keys: BTreeMap<ProviderName, crate::credentials::KeyRefusal>,
    /// Whether the OS keyring could not be asked when keys were fetched (none
    /// on this machine, not running, locked without a prompt), as far as this
    /// process has found out; sticky across a reload. Not saved: it describes
    /// this process. Frontends say so beside a missing key. Public only because
    /// a struct with a private field cannot be built with
    /// `..Default::default()` by another crate; read it through
    /// [`Config::keyring_unavailable`](super::Config::keyring_unavailable).
    pub keyring_unavailable: bool,
    /// The OS keyring service this process keeps provider keys in, when it uses
    /// one (`/status` shows it: every home has its own, and the entries of a
    /// deleted sandbox can be found by it). Not saved.
    pub keyring_service: Option<String>,
}

impl Config {
    /// Hold `key` as this provider's key for this process, or forget it with
    /// `None`. Touches no keyring and no file.
    pub fn set_resolved_key(&mut self, provider: &ProviderName, key: Option<SecretString>) {
        match key {
            Some(key) => {
                self.held_keys.refused_keys.remove(provider);
                self.held_keys.resolved_keys.insert(provider.clone(), key);
            }
            None => {
                self.held_keys.resolved_keys.remove(provider);
            }
        }
    }

    /// Whether the OS keyring is known not to answer; `false` until a read
    /// fails, a refused write says so, or the selected model needs a key and a
    /// probe finds no keyring.
    #[must_use]
    pub fn keyring_unavailable(&self) -> bool {
        self.held_keys.keyring_unavailable
    }

    /// Record the keyring probe ([`crate::credentials::hydrate_keys`] does).
    pub fn set_keyring_unavailable(&mut self, unavailable: bool) {
        self.held_keys.keyring_unavailable = unavailable;
    }

    /// Keep the keys `old_cfg` holds that this config holds none for: a config just
    /// re-read from disk has fetched what the keyring gave, and must not lose a
    /// key the process already had (set this session, handed over by a host, or
    /// one the keyring cannot give right now).
    pub fn carry_keys_from(&mut self, old_cfg: &Config) {
        self.carry_keys_where(old_cfg, |_| true);
    }

    /// [`Config::carry_keys_from`] for the keys of the providers `keep` accepts.
    /// The merged config keeps only the names the NEW user-global config still
    /// has a key source for (`new_global.has_key_source`): a provider the user
    /// deleted from their own file mid-session, which a project file now defines
    /// with an address of its own, must not inherit the session's key for the
    /// old one.
    ///
    /// A key is carried only while the provider has the address it had in `old_cfg`
    /// (another process may have re-pointed it in the file): a key held for one
    /// address is not carried to another, and a provider either document does not
    /// know has no address to compare, so nothing is carried for it (a section
    /// deleted and added again, at whatever address, is not the one the key was
    /// entered for).
    pub fn carry_keys_where(&mut self, old_cfg: &Config, keep: impl Fn(&ProviderName) -> bool) {
        self.held_keys.keyring_unavailable |= old_cfg.held_keys.keyring_unavailable;
        // Where this process keeps keys is the boot's fact, not the file's.
        if old_cfg.keys_in_force.is_some() {
            self.keys_in_force = old_cfg.keys_in_force;
        }
        if self.held_keys.keyring_service.is_none() {
            self.held_keys
                .keyring_service
                .clone_from(&old_cfg.held_keys.keyring_service);
        }
        for (name, key) in &old_cfg.held_keys.resolved_keys {
            let same_address = matches!(
                (
                    crate::credentials::key_address(old_cfg, name),
                    crate::credentials::key_address(self, name),
                ),
                (Some(was), Some(is)) if crate::credentials::same_key_address(&was, &is)
            );
            if keep(name) && same_address && !self.held_keys.resolved_keys.contains_key(name) {
                self.held_keys.resolved_keys.insert(
                    name.clone(),
                    SecretString::from(key.expose_secret().to_string()),
                );
            }
        }
    }

    /// The names of the providers this process holds a key for.
    pub fn resolved_key_names(&self) -> impl Iterator<Item = &ProviderName> {
        self.held_keys.resolved_keys.keys()
    }

    /// Record a key change in this config: hold `key` (or forget it) and keep
    /// `has_keyring_secret` in step. The keyring is written by
    /// [`crate::credentials::set_provider_key`], which calls this.
    pub fn apply_key_change(&mut self, provider: &ProviderName, key: Option<SecretString>) {
        let present = key.is_some();
        self.set_resolved_key(provider, key);
        let section = self.providers.entry(provider.clone()).or_default();
        section.has_keyring_secret = present;
        self.record_claim(provider);
        self.save_base
            .changed_this_session
            .entered
            .insert(provider.clone());
    }

    /// The provider's key: see [`Config::key_source`]; none when a project
    /// config moved where the provider sends it (see
    /// [`WithheldKey`](super::WithheldKey)).
    pub fn api_key(&self, provider: &ProviderName) -> Option<SecretString> {
        if self.key_withheld(provider).is_some() {
            return None;
        }
        self.key_source(provider)
    }

    /// The key `provider` would use if no project config had withheld it: the
    /// variable its `api_key_env` names when that is set and not empty (it wins
    /// over the keyring), else the held key (the keyring's, a host's or one
    /// typed this session), else the environment variable its name and protocol
    /// read. The one place that knows where a key can come from (with
    /// [`Config::has_key_source`]); [`Config::api_key`] and the notice of a
    /// withheld key both ask it.
    pub(crate) fn key_source(&self, provider: &ProviderName) -> Option<SecretString> {
        self.key_source_in(provider, &|var| std::env::var(var).ok())
    }

    /// [`Config::key_source`] reading variables through `env` (tests give it a
    /// map instead of the process's environment).
    pub(crate) fn key_source_in(
        &self,
        provider: &ProviderName,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Option<SecretString> {
        if let Some(key) = self
            .key_variable(provider)
            .and_then(|var| read_env(env, var))
        {
            return Some(key);
        }
        if let Some(key) = self
            .held_keys
            .resolved_keys
            .get(provider)
            .filter(|key| !key.expose_secret().is_empty())
        {
            return Some(SecretString::from(key.expose_secret().to_string()));
        }
        self.env_key_var(provider)
            .and_then(|var| read_env(env, var))
    }

    /// The environment variable `provider`'s `api_key_env` names, when it is a
    /// valid name ([`is_key_variable_name`]; an invalid one is ignored, see
    /// [`Config::invalid_key_variables`]). Only the user-global file's value is
    /// ever in the section: a project's is kept apart
    /// (`ProviderConfig::project_api_key_env`) and never read here.
    #[must_use]
    pub fn key_variable(&self, provider: &ProviderName) -> Option<&str> {
        self.providers
            .get(provider)?
            .api_key_env
            .as_deref()
            .filter(|name| is_key_variable_name(name))
    }

    /// The variable `provider`'s key comes from right now: its `api_key_env`,
    /// when that is a valid name, the variable is set and not empty, and no
    /// project config withheld the key. What `/status` and `/provider` say
    /// (`from $NAME`, never the value).
    #[must_use]
    pub fn key_from_variable(&self, provider: &ProviderName) -> Option<&str> {
        self.key_from_variable_in(provider, &|var| std::env::var(var).ok())
    }

    /// [`Config::key_from_variable`] reading variables through `env`.
    #[must_use]
    pub fn key_from_variable_in(
        &self,
        provider: &ProviderName,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Option<&str> {
        if self.key_withheld(provider).is_some() {
            return None;
        }
        self.key_variable(provider)
            .filter(|var| read_env(env, var).is_some())
    }

    /// The providers whose `api_key_env` is not a valid variable name: it is
    /// ignored, and worth a notice. The bad text itself is never shown.
    #[must_use]
    pub fn invalid_key_variables(&self) -> Vec<&ProviderName> {
        self.providers
            .iter()
            .filter(|(_, section)| {
                section
                    .api_key_env
                    .as_deref()
                    .is_some_and(|name| !is_key_variable_name(name))
            })
            .map(|(name, _)| name)
            .collect()
    }

    /// Every environment variable that carries a credential, for each place
    /// that starts a process the model controls: the static [`SECRET_ENV_VARS`]
    /// plus the variable each provider's `api_key_env` names in the user's own
    /// config. A project's request is NOT here: lulu never reads that variable, so
    /// scrubbing it protects nothing, and a repository could otherwise name `PATH`
    /// and have it stripped from the shell tool's environment.
    #[must_use]
    pub fn secret_env_vars(&self) -> Vec<String> {
        let mut vars: Vec<String> = SECRET_ENV_VARS
            .iter()
            .map(|var| (*var).to_string())
            .collect();
        for section in self.providers.values() {
            if let Some(name) = section
                .api_key_env
                .as_deref()
                .filter(|name| is_key_variable_name(name))
            {
                if !vars.iter().any(|known| known == name) {
                    vars.push(name.to_string());
                }
            }
        }
        for name in self.server_secret_env_vars() {
            if !vars.contains(&name) {
                vars.push(name);
            }
        }
        vars
    }

    /// The variables a server's secret is read from where the OS keyring is
    /// off by choice (`key_store: env`): each mapped one (`secret_env` under
    /// the `mcp` capability, the user's own config: the one a plugin's secret
    /// is allowed to read is among them, and no other variable is ever read for
    /// a plugin), each one a server the user configured declares in its
    /// `secrets`, and the ones an HTTP server the user configured takes its
    /// bearer token and headers from (`bearer_token_env`, `headers_from`). They
    /// hold credentials lulu hands to a server, so a command the model runs
    /// must not read them back. Where the keyring is used they are not
    /// credentials of lulu's, and none is named.
    fn server_secret_env_vars(&self) -> Vec<String> {
        if !self.keyring_off_by_choice() {
            return Vec::new();
        }
        let Some(entry) = self.capabilities.get("mcp") else {
            return Vec::new();
        };
        let mapped = entry
            .configurations
            .get("secret_env")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flat_map(|servers| servers.values())
            .filter_map(serde_json::Value::as_object)
            .flat_map(|variables| variables.values())
            .filter_map(serde_json::Value::as_str);
        let declared = entry
            .configurations
            .get("servers")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flat_map(|servers| servers.values())
            .filter_map(|server| server.get("secrets")?.as_array())
            .flatten()
            .filter_map(|secret| secret.get("env")?.as_str());
        let http = entry
            .configurations
            .get("servers")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flat_map(|servers| servers.values())
            .flat_map(|server| {
                let token = server
                    .get("bearer_token_env")
                    .and_then(|name| name.as_str());
                let headers = server
                    .get("headers_from")
                    .and_then(serde_json::Value::as_object)
                    .into_iter()
                    .flat_map(|headers| headers.values())
                    .filter_map(serde_json::Value::as_str);
                token.into_iter().chain(headers)
            });
        mapped
            .chain(declared)
            .chain(http)
            .filter(|name| is_key_variable_name(name))
            .map(str::to_owned)
            .collect()
    }

    /// Whether `provider` has any way to come by a key in this config: a
    /// section of its own (a key may be kept for it in the OS keyring, and its
    /// `api_key_env` lives in the section too) or an environment variable of
    /// its name. A name with neither has no key to
    /// leak, whatever a project file does to it.
    #[must_use]
    pub fn has_key_source(&self, provider: &ProviderName) -> bool {
        self.providers.contains_key(provider) || api_key_env_var(provider).is_some()
    }

    /// The environment variable `provider`'s key falls back to: the legacy
    /// name's variable AND only while the provider still speaks that name's
    /// protocol. A provider named `openai` that was pointed at an
    /// Anthropic-compatible endpoint must not send `OPENAI_API_KEY` there.
    #[must_use]
    pub fn env_key_var(&self, provider: &ProviderName) -> Option<&'static str> {
        api_key_env_var(provider)
            .filter(|_| self.protocol_of(provider) == provider.legacy_protocol())
    }

    // The key a provider holds, for an address someone typed. A provider's key
    // was given for the address its config names. A caller that wants to use it
    // somewhere else (the provider form's `Test connection` asks a typed address,
    // before anything is saved) gets it only when that address is the saved one:
    // a stored key never goes to a server it was not stored for.
    /// The key `provider` holds ([`Config::api_key`]), when a request on
    /// `protocol` to `base_url` (`None`: the protocol's own cloud) is the route
    /// its config saved: the same protocol and the same address (spelled as the
    /// project-config check compares them). For any other route, `None`.
    #[must_use]
    pub fn key_for_route(
        &self,
        provider: &ProviderName,
        protocol: BackendProtocol,
        base_url: Option<&str>,
    ) -> Option<SecretString> {
        if self.protocol_of(provider) != Some(protocol) {
            return None;
        }
        if !same_address(self.provider_base_url(provider).as_deref(), base_url) {
            return None;
        }
        self.api_key(provider)
    }

    /// Point `provider` at `base_url` for this run only (`lulu engine check
    /// --base-url`), the key rule of a project config applied to a flag: the key
    /// the provider holds goes only to the address `global_cfg` (the user's own
    /// config) saved it for. Another address gets none, the key is withheld
    /// like a project's change of address withholds it, and `true` comes back
    /// when that took a key away (the caller says so). The saved address itself
    /// keeps the key, and so gives back one a project's own change of the
    /// address had withheld: the flag restores what the key was given for (a
    /// project's change of the protocol, a variable or `allow_insecure_http`
    /// still withholds it).
    pub fn override_base_url(
        &mut self,
        provider: &ProviderName,
        global_cfg: &Config,
        base_url: &str,
    ) -> bool {
        self.override_base_url_in(provider, global_cfg, base_url, &|var| {
            std::env::var(var).ok()
        })
    }

    /// [`Config::override_base_url`] reading variables through `env`.
    pub(crate) fn override_base_url_in(
        &mut self,
        provider: &ProviderName,
        global_cfg: &Config,
        base_url: &str,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> bool {
        let at_saved = same_address(
            global_cfg.provider_base_url(provider).as_deref(),
            Some(base_url),
        );
        let had_key =
            self.key_source_in(provider, env).is_some() && global_cfg.has_key_source(provider);
        let section = self.providers.entry(provider.clone()).or_default();
        section.base_url = Some(base_url.to_string());
        if at_saved {
            if let Some(withheld) = section.key_withheld.as_mut() {
                withheld.changed.retain(|setting| *setting != "base_url");
                if withheld.changed.is_empty() {
                    section.key_withheld = None;
                }
            }
            return false;
        }
        if !had_key || section.key_withheld.is_some() {
            return false;
        }
        section.key_withheld = Some(WithheldKey {
            file: PathBuf::new(),
            changed: vec!["base_url"],
            had_key: true,
        });
        true
    }

    /// Bring the withheld mark of `provider` in line with the route test after an
    /// in-session edit: the test the loader applies at the next start
    /// (`key_route::changed_route`), between the user's own config `global_cfg` (as it
    /// stands now) and this merged one. A route that differs withholds the key
    /// (the file is the one the loader named, else the working directory's
    /// project config); one that no longer differs clears the mark. `true` when
    /// the key is withheld.
    ///
    /// Without it, a provider that only a project file gives an address would,
    /// once an edit had given the user's file a section for it, be sent a key (or
    /// a variable's value) for the rest of the session that the next start
    /// withholds.
    pub fn withhold_by_route(&mut self, global_cfg: &Config, provider: &ProviderName) -> bool {
        let changed = crate::loader::key_route::changed_route(global_cfg, self, provider);
        let had_key =
            self.key_source(provider).is_some() || global_cfg.key_source(provider).is_some();
        let Some(section) = self.providers.get_mut(provider) else {
            return false;
        };
        if changed.is_empty() {
            section.key_withheld = None;
            return false;
        }
        let file = section
            .key_withheld
            .as_ref()
            .map(|withheld| withheld.file.clone())
            .or_else(crate::loader::project_config_path)
            // No project file is found from the working directory: the name every
            // project file has. An empty path is not that; it means a flag's address
            // (`Config::override_base_url`), which its caller says itself.
            .unwrap_or_else(|| PathBuf::from(".lulu/config.yaml"));
        section.key_withheld = Some(WithheldKey {
            file,
            changed,
            had_key,
        });
        true
    }

    /// Why `provider` has no key, when a project config took it away.
    #[must_use]
    pub fn key_withheld(&self, provider: &ProviderName) -> Option<&WithheldKey> {
        self.providers.get(provider)?.key_withheld.as_ref()
    }

    /// [`Config::key_withheld`] for a provider that HAS a key to lose (the key
    /// [`Config::key_source`] would use exists): what a form is worth a warning
    /// about. A keyless local provider is withheld too, and loses nothing.
    #[must_use]
    pub fn key_withheld_in_use(&self, provider: &ProviderName) -> Option<&WithheldKey> {
        self.key_withheld_in_use_in(provider, &|var| std::env::var(var).ok())
    }

    /// [`Config::key_withheld_in_use`] reading variables through `env`.
    #[must_use]
    pub fn key_withheld_in_use_in(
        &self,
        provider: &ProviderName,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Option<&WithheldKey> {
        self.key_withheld(provider)
            .filter(|withheld| withheld.had_key || self.key_source_in(provider, env).is_some())
    }

    /// The withheld providers that HAD a key to lose: the ones worth a notice.
    /// A provider counts when the key it would have used ([`Config::key_source`]:
    /// held, or in the variable its name and protocol read) exists in the user's
    /// own config `global_cfg` (the baseline: where the key was meant to go) or in
    /// this merged one. A legacy name whose protocol the project changed reads no
    /// variable in this config any more, but `global_cfg` still does, so the env key
    /// the project took is announced; a name already on the other protocol in
    /// `global_cfg` never read it, so nothing was lost. A provider with no key (a
    /// local server) loses nothing.
    #[must_use]
    pub fn withheld_keys_in_use(&self, global_cfg: &Config) -> Vec<(&ProviderName, &WithheldKey)> {
        self.providers
            .iter()
            .filter_map(|(name, section)| Some((name, section.key_withheld.as_ref()?)))
            .filter(|(name, _)| {
                self.key_source(name).is_some() || global_cfg.key_source(name).is_some()
            })
            .collect()
    }

    /// The providers a project config asked an `api_key_env` for that lulu
    /// ignored without saying so through a withheld key: the user's own config
    /// (`global_cfg`) does not name that variable, and the provider has no key the
    /// withheld notice already announces (a provider the project added, or one
    /// with no key). The setting itself is never honoured.
    #[must_use]
    pub fn ignored_project_key_variables(
        &self,
        global_cfg: &Config,
    ) -> Vec<(&ProviderName, &ProjectKeyVariable)> {
        let announced: Vec<&ProviderName> = self
            .withheld_keys_in_use(global_cfg)
            .into_iter()
            .filter(|(_, withheld)| withheld.changed.contains(&"api_key_env"))
            .map(|(name, _)| name)
            .collect();
        self.providers
            .iter()
            .filter_map(|(name, section)| Some((name, section.project_api_key_env.as_ref()?)))
            .filter(|(name, asked)| {
                let own = global_cfg
                    .providers
                    .get(*name)
                    .and_then(|section| section.api_key_env.as_deref());
                own != Some(asked.name.as_str()) && !announced.contains(name)
            })
            .collect()
    }
}

/// The value of the variable `var` (read through `env`) as a key: set and not
/// empty.
fn read_env(env: &dyn Fn(&str) -> Option<String>, var: &str) -> Option<SecretString> {
    env(var)
        .filter(|key| !key.is_empty())
        .map(SecretString::from)
}

#[cfg(test)]
mod tests;
