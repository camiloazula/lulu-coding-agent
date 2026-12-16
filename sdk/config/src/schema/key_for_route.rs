//! The key a provider holds, for an address someone typed.
//!
//! A provider's key was given for the address its config names. A caller that
//! wants to use it somewhere else (the provider form's `Test connection` asks
//! a typed address, before anything is saved) gets it only when that address is
//! the saved one: a stored key never goes to a server it was not stored for.

use model::{BackendProtocol, ProviderName};
use secrecy::SecretString;

use super::{Config, WithheldKey};
use crate::loader::key_route::same_address;

impl Config {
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
            file: std::path::PathBuf::new(),
            changed: vec!["base_url"],
            had_key: true,
        });
        true
    }
}

#[cfg(test)]
mod tests;
