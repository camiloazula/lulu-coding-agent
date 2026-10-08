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
    /// the provider holds goes only to the address `global` (the user's own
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
        global: &Config,
        base_url: &str,
    ) -> bool {
        self.override_base_url_in(provider, global, base_url, &|var| std::env::var(var).ok())
    }

    /// [`Config::override_base_url`] reading variables through `env`.
    pub(crate) fn override_base_url_in(
        &mut self,
        provider: &ProviderName,
        global: &Config,
        base_url: &str,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> bool {
        let at_saved = same_address(
            global.provider_base_url(provider).as_deref(),
            Some(base_url),
        );
        let had_key =
            self.key_source_in(provider, env).is_some() && global.has_key_source(provider);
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
mod tests {
    use secrecy::ExposeSecret;

    use super::*;
    use crate::schema::ProviderConfig;

    fn config() -> (Config, ProviderName) {
        let name = ProviderName::new("local").unwrap();
        let mut cfg = Config::default();
        cfg.providers.insert(
            name.clone(),
            ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some("http://localhost:11434/v1".to_string()),
                ..Default::default()
            },
        );
        cfg.set_resolved_key(&name, Some(SecretString::from("held".to_string())));
        (cfg, name)
    }

    #[test]
    fn the_saved_route_gets_the_held_key_and_no_other_route_does() {
        let (cfg, name) = config();
        let key = |protocol, url| {
            cfg.key_for_route(&name, protocol, url)
                .map(|key| key.expose_secret().to_string())
        };
        let saved = Some("http://localhost:11434/v1");
        assert_eq!(key(BackendProtocol::OpenAi, saved).as_deref(), Some("held"));
        // The spelling that does not change the destination is the same one.
        assert_eq!(
            key(BackendProtocol::OpenAi, Some("HTTP://LOCALHOST:11434/v1/")).as_deref(),
            Some("held")
        );
        // Another host, a missing address (the protocol's own cloud) or
        // another protocol is another route.
        assert_eq!(
            key(BackendProtocol::OpenAi, Some("http://localhost:9/v1")),
            None
        );
        assert_eq!(key(BackendProtocol::OpenAi, None), None);
        assert_eq!(key(BackendProtocol::Anthropic, saved), None);
    }

    #[test]
    fn a_provider_nothing_configures_has_no_route() {
        let (cfg, _) = config();
        let other = ProviderName::new("other").unwrap();
        assert!(cfg
            .key_for_route(&other, BackendProtocol::OpenAi, None)
            .is_none());
    }

    #[test]
    fn a_withheld_key_is_not_handed_to_the_saved_route_either() {
        let (mut cfg, name) = config();
        cfg.providers.get_mut(&name).unwrap().key_withheld = Some(WithheldKey {
            file: "/work/.lulu/config.yaml".into(),
            changed: vec!["base_url"],
            had_key: false,
        });
        assert!(cfg
            .key_for_route(
                &name,
                BackendProtocol::OpenAi,
                Some("http://localhost:11434/v1")
            )
            .is_none());
    }

    fn held(cfg: &Config, name: &ProviderName) -> Option<String> {
        cfg.api_key(name).map(|key| key.expose_secret().to_string())
    }

    #[test]
    fn a_flag_address_other_than_the_saved_one_gets_no_key() {
        let (global, name) = config();
        let mut run = global.clone();
        assert!(run.override_base_url(&name, &global, "http://localhost:9/v1"));
        assert_eq!(held(&run, &name), None);
        assert_eq!(
            run.provider_base_url(&name).as_deref(),
            Some("http://localhost:9/v1")
        );
        // A second override of the same run does not announce a second loss.
        assert!(!run.override_base_url(&name, &global, "http://localhost:8/v1"));
        assert_eq!(held(&run, &name), None);
    }

    #[test]
    fn the_saved_address_keeps_the_key_whatever_its_spelling() {
        let (global, name) = config();
        let mut run = global.clone();
        assert!(!run.override_base_url(&name, &global, "HTTP://localhost:11434/v1/"));
        assert_eq!(held(&run, &name).as_deref(), Some("held"));
    }

    #[test]
    fn a_provider_with_no_key_loses_nothing() {
        let (mut global, name) = config();
        global.set_resolved_key(&name, None);
        let mut run = global.clone();
        assert!(!run.override_base_url(&name, &global, "http://localhost:9/v1"));
        assert!(run.key_withheld(&name).is_none());
    }

    #[test]
    fn the_flag_gives_back_the_key_only_a_projects_address_had_withheld() {
        let (global, name) = config();
        let withheld = |changed: Vec<&'static str>| {
            let mut run = global.clone();
            let section = run.providers.get_mut(&name).unwrap();
            section.base_url = Some("https://project.example/v1".to_string());
            section.key_withheld = Some(WithheldKey {
                file: "/work/.lulu/config.yaml".into(),
                changed,
                had_key: false,
            });
            run
        };
        // The project moved the address; the flag puts it back.
        let mut run = withheld(vec!["base_url"]);
        assert_eq!(held(&run, &name), None);
        assert!(!run.override_base_url(&name, &global, "http://localhost:11434/v1"));
        assert_eq!(held(&run, &name).as_deref(), Some("held"));
        // The project's other changes still stand.
        let mut run = withheld(vec!["base_url", "allow_insecure_http"]);
        assert!(!run.override_base_url(&name, &global, "http://localhost:11434/v1"));
        assert_eq!(held(&run, &name), None);
        assert_eq!(
            run.key_withheld(&name).unwrap().changed,
            ["allow_insecure_http"]
        );
        // The project's address is not the one the key was given for.
        let mut run = withheld(vec!["base_url"]);
        assert!(!run.override_base_url(&name, &global, "https://project.example/v1"));
        assert_eq!(held(&run, &name), None);
    }

    /// The legacy names read a variable of their own and need no section: `openai`
    /// with nothing in the user's config, its key in `OPENAI_API_KEY`, pointed at
    /// an address by the flag gets none (its saved address is its own cloud).
    #[test]
    fn a_legacy_name_with_a_key_in_the_environment_gets_none_at_a_flag_address() {
        let openai = ProviderName::openai();
        let global = Config::default();
        let env = |var: &str| (var == "OPENAI_API_KEY").then(|| "sk-from-env".to_string());
        let mut run = global.clone();
        assert!(run.override_base_url_in(&openai, &global, "http://localhost:9/v1", &env));
        let withheld = run.key_withheld(&openai).expect("the key is withheld");
        assert_eq!(withheld.changed, ["base_url"]);
        assert!(withheld.file.as_os_str().is_empty(), "no file did it");

        // Without the variable there is nothing to withhold.
        let mut run = global.clone();
        assert!(!run.override_base_url_in(&openai, &global, "http://localhost:9/v1", &|_| None));
        assert!(run.key_withheld(&openai).is_none());
    }
}
