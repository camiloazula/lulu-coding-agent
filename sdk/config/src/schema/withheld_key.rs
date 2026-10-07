//! A provider's key that a project config took away from it.
//!
//! A project's `.lulu/config.yaml` is untrusted: it may restate a provider the
//! user's own config set up, and change where that provider's requests go. The
//! key the provider holds (OS keyring, or the environment variable of the
//! legacy names) was given for the address the user chose, so a project that
//! moves it does not get the key. The loader records on the provider's section
//! that it withheld the key (`crate::loader`'s `key_route`, the one place that
//! decides), and [`Config::api_key`] answers `None` for such a provider,
//! whatever the source of the key.

use std::path::PathBuf;

use model::ProviderName;

use super::Config;

/// Why a provider runs without its key: the project file and the settings it
/// changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithheldKey {
    /// The project config file that changed them. Empty when no file did: the
    /// key was withheld from an address a flag of this run chose
    /// (`Config::override_base_url`), which its caller says itself.
    pub file: PathBuf,
    /// The settings of the provider the project changed, as the file spells
    /// them (`base_url`, `protocol`).
    pub changed: Vec<&'static str>,
}

/// An `api_key_env` a project config asked for: never honoured, kept so the
/// loader and the notice can see the project tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectKeyVariable {
    /// The text the project file gave, unchecked: it may hold anything, so a
    /// frontend never shows it.
    pub name: String,
    /// The project config file that gave it (set by the loader).
    pub file: Option<PathBuf>,
}

impl Config {
    /// Why `provider` has no key, when a project config took it away.
    #[must_use]
    pub fn key_withheld(&self, provider: &ProviderName) -> Option<&WithheldKey> {
        self.providers.get(provider)?.key_withheld.as_ref()
    }

    /// The withheld providers that HAD a key to lose: the ones worth a notice.
    /// A provider counts when the key it would have used ([`Config::key_source`]:
    /// held, or in the variable its name and protocol read) exists in the user's
    /// own config `global` (the baseline: where the key was meant to go) or in
    /// this merged one. A legacy name whose protocol the project changed reads no
    /// variable in this config any more, but `global` still does, so the env key
    /// the project took is announced; a name already on the other protocol in
    /// `global` never read it, so nothing was lost. A provider with no key (a
    /// local server) loses nothing.
    #[must_use]
    pub fn withheld_keys_in_use(&self, global: &Config) -> Vec<(&ProviderName, &WithheldKey)> {
        self.providers
            .iter()
            .filter_map(|(name, section)| Some((name, section.key_withheld.as_ref()?)))
            .filter(|(name, _)| {
                self.key_source(name).is_some() || global.key_source(name).is_some()
            })
            .collect()
    }

    /// The providers a project config asked an `api_key_env` for that lulu
    /// ignored without saying so through a withheld key: the user's own config
    /// (`global`) does not name that variable, and the provider has no key the
    /// withheld notice already announces (a provider the project added, or one
    /// with no key). The setting itself is never honoured.
    #[must_use]
    pub fn ignored_project_key_variables(
        &self,
        global: &Config,
    ) -> Vec<(&ProviderName, &ProjectKeyVariable)> {
        let announced: Vec<&ProviderName> = self
            .withheld_keys_in_use(global)
            .into_iter()
            .filter(|(_, withheld)| withheld.changed.contains(&"api_key_env"))
            .map(|(name, _)| name)
            .collect();
        self.providers
            .iter()
            .filter_map(|(name, section)| Some((name, section.project_api_key_env.as_ref()?)))
            .filter(|(name, asked)| {
                let own = global
                    .providers
                    .get(*name)
                    .and_then(|section| section.api_key_env.as_deref());
                own != Some(asked.name.as_str()) && !announced.contains(name)
            })
            .collect()
    }
}
