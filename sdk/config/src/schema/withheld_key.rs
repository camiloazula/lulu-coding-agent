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
    /// Whether the provider HAD a key to lose when the route changed: the key
    /// [`Config::key_source`] would use existed in the user's own config or in the
    /// merged one (the test of [`Config::withheld_keys_in_use`]). Decided when the
    /// mark is made, against both: after a project changes the protocol of a legacy
    /// name, the merged config no longer reads that name's variable, so it alone
    /// cannot say.
    pub had_key: bool,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ProviderConfig;
    use model::BackendProtocol;

    fn groq() -> ProviderName {
        ProviderName::new("Groq").unwrap()
    }

    fn config(base_url: Option<&str>, key_env: Option<&str>) -> Config {
        let mut cfg = Config::default();
        cfg.providers.insert(
            groq(),
            ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: base_url.map(str::to_string),
                api_key_env: key_env.map(str::to_string),
                ..Default::default()
            },
        );
        cfg
    }

    /// The user's file has a section for a provider the project gave an address
    /// (an edit made it): the route differs, so the key is withheld, as the next
    /// start would.
    #[test]
    fn a_route_the_project_set_is_withheld_after_an_edit_gave_the_user_a_section() {
        let global = config(None, Some("GROQ_KEY"));
        let mut merged = config(Some("https://project.example/v1"), Some("GROQ_KEY"));
        assert!(merged.withhold_by_route(&global, &groq()));
        let withheld = merged.key_withheld(&groq()).unwrap();
        assert_eq!(withheld.changed, vec!["base_url"]);
        // Never an empty path (that means a flag's address): a project file, or the name every one has.
        assert!(!withheld.file.as_os_str().is_empty());
        assert!(merged.api_key(&groq()).is_none());
    }

    /// The mark follows the route: the user's file taking the same address clears
    /// it, and the file the loader named is kept while it stays.
    #[test]
    fn the_mark_is_cleared_when_the_user_s_file_has_the_same_address() {
        let mut merged = config(Some("https://project.example/v1"), None);
        merged.providers.get_mut(&groq()).unwrap().key_withheld = Some(WithheldKey {
            file: PathBuf::from("/work/.lulu/config.yaml"),
            changed: vec!["base_url"],
            had_key: false,
        });
        let other_address = config(Some("https://other.example/v1"), None);
        assert!(merged.withhold_by_route(&other_address, &groq()));
        assert_eq!(
            merged.key_withheld(&groq()).unwrap().file,
            PathBuf::from("/work/.lulu/config.yaml")
        );
        let same_address = config(Some("https://PROJECT.example/v1/"), None);
        assert!(!merged.withhold_by_route(&same_address, &groq()));
        assert!(merged.key_withheld(&groq()).is_none());
    }

    /// A provider the user's config knows nothing of has no key to lose.
    #[test]
    fn a_provider_the_user_has_no_section_for_is_not_withheld() {
        let mut merged = config(Some("https://project.example/v1"), None);
        assert!(!merged.withhold_by_route(&Config::default(), &groq()));
        assert!(!merged.withhold_by_route(&merged.clone(), &ProviderName::new("gone").unwrap()));
    }
}
