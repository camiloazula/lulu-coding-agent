//! Did a project config change where a provider's key goes?
//!
//! A provider's key (OS keyring, or the environment variable of the legacy
//! names) is given for the address the user's own config chose. A project's
//! `.lulu/config.yaml` is a cloned repository's file: if it restates a provider
//! with another `base_url` or `protocol`, or lets the key travel in cleartext
//! (`allow_insecure_http`), the key would go as the repository chose.
//! [`changed_route`] is the ONE place that decides whether it did, and
//! [`withhold_keys`] records the answer on the merged config's provider sections.
//! A setting that decides where or how a key goes (a per-provider key variable,
//! say) is added to `changed_route`; where a key can come FROM is
//! `Config::has_key_source` and `Config::key_source`, and nowhere else.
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

use std::path::Path;

use model::ProviderName;

use crate::schema::{Config, WithheldKey};

/// The settings of `name` (as a file spells them) that the project changed
/// from `global` to `merged` and that decide where its key is sent. Empty: the
/// key goes where it always went, or there is no key to send.
pub(super) fn changed_route(
    global: &Config,
    merged: &Config,
    name: &ProviderName,
) -> Vec<&'static str> {
    if !global.has_key_source(name) {
        return Vec::new();
    }
    let mut changed = Vec::new();
    if !same_address(
        global.provider_base_url(name).as_deref(),
        merged.provider_base_url(name).as_deref(),
    ) {
        changed.push("base_url");
    }
    if global.protocol_of(name) != merged.protocol_of(name) {
        changed.push("protocol");
    }
    if merged.allow_insecure_http(name) && !global.allow_insecure_http(name) {
        changed.push("allow_insecure_http");
    }
    changed
}

/// Record on each provider of `merged` whose route the project file at `file`
/// changed from `global` that its key is withheld, with what changed
/// ([`WithheldKey`]); [`Config::api_key`] then answers `None` for it.
pub(super) fn withhold_keys(global: &Config, merged: &mut Config, file: &Path) {
    let names: Vec<ProviderName> = merged.providers.keys().cloned().collect();
    for name in names {
        let changed = changed_route(global, merged, &name);
        if let (false, Some(section)) = (changed.is_empty(), merged.providers.get_mut(&name)) {
            section.key_withheld = Some(WithheldKey {
                file: file.to_path_buf(),
                changed,
            });
        }
    }
}

/// Whether two `base_url`s (`None`: the official endpoint) are the same place.
fn same_address(global: Option<&str>, merged: Option<&str>) -> bool {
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
