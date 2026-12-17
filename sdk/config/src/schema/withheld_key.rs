//! A provider's key that a project config took away from it.
//!
//! A project's `.lulu/config.yaml` is untrusted: it may restate a provider the
//! user's own config set up, and change where that provider's requests go. The
//! key the provider holds (OS keyring, or the environment variable of the
//! legacy names) was given for the address the user chose, so a project that
//! moves it does not get the key. The loader records on the provider's section
//! that it withheld the key (`crate::loader`'s `key_route`, the one place that
//! decides), and [`Config::api_key`](super::Config::api_key) answers `None`
//! for such a provider, whatever the source of the key.

use std::path::PathBuf;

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
    /// [`Config::key_source`](super::Config::key_source) would use existed in
    /// the user's own config or in the merged one (the test of
    /// [`Config::withheld_keys_in_use`](super::Config::withheld_keys_in_use)).
    /// Decided when the mark is made, against both: after a project changes the
    /// protocol of a legacy name, the merged config no longer reads that name's
    /// variable, so it alone cannot say.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Config, ProviderConfig};
    use model::{BackendProtocol, ProviderName};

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
