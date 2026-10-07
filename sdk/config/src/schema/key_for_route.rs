//! The key a provider holds, for an address someone typed.
//!
//! A provider's key was given for the address its config names. A caller that
//! wants to use it somewhere else (the provider form's `Test connection` asks
//! a typed address, before anything is saved) gets it only when that address is
//! the saved one: a stored key never goes to a server it was not stored for.

use model::{BackendProtocol, ProviderName};
use secrecy::SecretString;

use super::Config;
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
        cfg.providers.get_mut(&name).unwrap().key_withheld = Some(crate::schema::WithheldKey {
            file: "/work/.lulu/config.yaml".into(),
            changed: vec!["base_url"],
        });
        assert!(cfg
            .key_for_route(
                &name,
                BackendProtocol::OpenAi,
                Some("http://localhost:11434/v1")
            )
            .is_none());
    }
}
