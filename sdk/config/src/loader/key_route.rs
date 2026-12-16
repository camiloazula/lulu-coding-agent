//! Did a project config change where a provider's key goes?
//!
//! A provider's key (OS keyring, or the environment variable of the legacy
//! names) is given for the address the user's own config chose. A project's
//! `.lulu/config.yaml` is a cloned repository's file: if it restates a provider
//! with another `base_url` or `protocol`, or lets the key travel in cleartext
//! (`allow_insecure_http`), the key would go as the repository chose.
//! [`changed_route`] is the ONE place that decides whether it did, and
//! [`withhold_keys`] records the answer on the merged config's provider sections.
//! A setting that decides where or how a key goes is added to `changed_route`;
//! where a key can come FROM is `Config::has_key_source` and
//! `Config::key_source`, and nowhere else.
//!
//! The rule, for each provider of the merged view:
//!
//! - A provider the project ADDS (`Config::has_key_source` is false for the global
//!   config: no section there, no environment variable of its name) has no key to
//!   leak: unchanged. A legacy name (`anthropic`, `openai`) with no global
//!   section still reads its environment variable, and is compared against the
//!   defaults.
//! - `protocol` is compared as the resolved protocol, so a project restating
//!   what the global file or the name already says changes nothing.
//! - `base_url` is compared after normalising the spelling that does not change
//!   the destination: surrounding whitespace, the case of the scheme and host,
//!   a default port (`:80` for `http`, `:443` for `https`) and trailing slashes
//!   of a plain path. Anything else is a different address: a different path or
//!   host, an address where the global config had none (the official endpoint),
//!   or a different query. A file that spells the same address the global one
//!   does keeps the key; every real change drops it.
//! - `allow_insecure_http` counts only when the project turns it ON where the
//!   global config had it off: that lets a key leave over cleartext `http` to a
//!   public host. Turning it off, or restating it, changes nothing.
//! - `api_key_env` (which environment variable becomes the key) counts when the
//!   project names one the user's own config does not: the variable would be
//!   read into a key sent to the address the provider has, so the provider's key
//!   sources are withheld like for an address change. The project's value is
//!   never honoured either way (`Config::key_variable` reads the user's alone),
//!   so a provider the project ADDS gets no variable: it has no key to leak, and
//!   an `api_key_env: AWS_SECRET_ACCESS_KEY` of the project's would send a secret
//!   of the user's environment to an address the project chose.

use std::path::Path;

use model::ProviderName;

use crate::schema::{Config, WithheldKey};

/// The settings of `provider` (as a file spells them) that the project changed
/// from `global_cfg` to `merged_cfg` and that decide where its key is sent. Empty: the
/// key goes where it always went, or there is no key to send.
pub(crate) fn changed_route(
    global_cfg: &Config,
    merged_cfg: &Config,
    provider: &ProviderName,
) -> Vec<&'static str> {
    if !global_cfg.has_key_source(provider) {
        return Vec::new();
    }
    let mut changed = Vec::new();
    if !same_address(
        global_cfg.provider_base_url(provider).as_deref(),
        merged_cfg.provider_base_url(provider).as_deref(),
    ) {
        changed.push("base_url");
    }
    if global_cfg.protocol_of(provider) != merged_cfg.protocol_of(provider) {
        changed.push("protocol");
    }
    if merged_cfg.allow_insecure_http(provider) && !global_cfg.allow_insecure_http(provider) {
        changed.push("allow_insecure_http");
    }
    if asks_for_another_variable(global_cfg, merged_cfg, provider) {
        changed.push("api_key_env");
    }
    changed
}

/// Record on each provider of `merged_cfg` whose route the project file at `file`
/// changed from `global_cfg` that its key is withheld, with what changed
/// ([`WithheldKey`]); [`Config::api_key`] then answers `None` for it.
pub(super) fn withhold_keys(global_cfg: &Config, merged_cfg: &mut Config, file: &Path) {
    withhold_keys_in(global_cfg, merged_cfg, file, &|var| std::env::var(var).ok());
}

/// [`withhold_keys`] reading variables through `env`.
pub(super) fn withhold_keys_in(
    global_cfg: &Config,
    merged_cfg: &mut Config,
    file: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) {
    let names: Vec<ProviderName> = merged_cfg.providers.keys().cloned().collect();
    for name in names {
        let changed = changed_route(global_cfg, merged_cfg, &name);
        if let Some(asked) = merged_cfg
            .providers
            .get_mut(&name)
            .and_then(|section| section.project_api_key_env.as_mut())
        {
            asked.file = Some(file.to_path_buf());
        }
        // Decided against both configs now, as `Config::withheld_keys_in_use` does:
        // a key in the keyring is not hydrated yet, and `key_withheld_in_use` asks
        // again for it.
        let had_key = global_cfg.key_source_in(&name, env).is_some()
            || merged_cfg.key_source_in(&name, env).is_some();
        if let (false, Some(section)) = (changed.is_empty(), merged_cfg.providers.get_mut(&name)) {
            section.key_withheld = Some(WithheldKey {
                file: file.to_path_buf(),
                changed,
                had_key,
            });
        }
    }
}

/// Whether the project named a key variable for `provider` that the user's own config
/// does not: a project restating the user's own `api_key_env` changes nothing.
fn asks_for_another_variable(
    global_cfg: &Config,
    merged_cfg: &Config,
    provider: &ProviderName,
) -> bool {
    let asked = merged_cfg
        .providers
        .get(provider)
        .and_then(|section| section.project_api_key_env.as_ref())
        .map(|asked| asked.name.as_str());
    asked.is_some_and(|asked| {
        global_cfg
            .providers
            .get(provider)
            .and_then(|section| section.api_key_env.as_deref())
            != Some(asked)
    })
}

/// `url` as a comparison key: the spelling that does not change where it points
/// folded away, so two spellings of one place are the same address.
pub(crate) fn address_spelling(url: &str) -> String {
    normalised(url)
}

/// Whether two `base_url`s (`None`: the official endpoint) are the same place.
pub(crate) fn same_address(global: Option<&str>, merged: Option<&str>) -> bool {
    match (global, merged) {
        (None, None) => true,
        (Some(global), Some(merged)) => normalised(global) == normalised(merged),
        _ => false,
    }
}

/// `url` with the spellings that do not change where it points folded away; see
/// the module's rule. Text that is not `scheme://...` is compared as written
/// (bar whitespace and trailing slashes).
fn normalised(url: &str) -> String {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.trim_end_matches('/').to_string();
    };
    let scheme = scheme.to_ascii_lowercase();
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    // A userinfo is compared as written: only a plain host is folded.
    let authority = if authority.contains('@') {
        authority.to_string()
    } else {
        let host = authority.to_ascii_lowercase();
        let default_port = match scheme.as_str() {
            "http" => ":80",
            "https" => ":443",
            _ => "",
        };
        match host.strip_suffix(default_port) {
            Some(bare) if !default_port.is_empty() => bare.to_string(),
            _ => host,
        }
    };
    // A query or fragment is part of the address as written.
    let tail = if tail.contains(['?', '#']) {
        tail
    } else {
        tail.trim_end_matches('/')
    };
    format!("{scheme}://{authority}{tail}")
}

#[cfg(test)]
mod tests;
