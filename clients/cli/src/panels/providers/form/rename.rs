//! What a rename in the provider form needs besides the config edit: whether a
//! project config also sets the provider (then the rename is refused).

use agent::config::{Config, ProviderName};

/// Whether this project's config (`cfg`, the merged view) touches `name`: it has
/// a section for it (even one restating the user's own), or it sets anything
/// about it that the user's own config (`global`) does not: any field of the
/// section (an address, a protocol, `allow_insecure_http`, an engine, the tool
/// and body settings, a model's settings, the `api_key_env` it asked for), or
/// the model in use. A rename done only in the global file would leave the
/// project's section under the old name with no protocol of its own, and the
/// project config would then fail to load. One helper, so a field added to a
/// provider's section is covered the day it is added: the sections are compared
/// as they would be written.
pub(super) fn project_sets_provider(cfg: &Config, global: &Config, name: &ProviderName) -> bool {
    let section = |config: &Config| {
        let mut value = config
            .providers
            .get(name)
            .and_then(|section| serde_json::to_value(section).ok())
            .unwrap_or(serde_json::Value::Null);
        // The protocol is compared as it resolves: a project restating what the
        // name already says changes nothing.
        if let Some(fields) = value.as_object_mut() {
            fields.remove("protocol");
        }
        value
    };
    let in_project =
        |check: fn(&agent::ProviderConfig) -> bool| cfg.providers.get(name).is_some_and(check);
    // The model in use is on this provider and is not the user's own choice (the
    // project names the provider, or another model on it), or a project file
    // sets `model` at all while the one in use is on it (even the user's own
    // value again): on the next start its `model` would name a provider that
    // no longer exists.
    let on_it = cfg
        .model
        .as_ref()
        .is_some_and(|model| model.provider == *name);
    let model_is_the_projects = on_it && (cfg.model != global.model || cfg.model_in_project_config);
    cfg.protocol_of(name) != global.protocol_of(name)
        || section(cfg) != section(global)
        || in_project(|section| section.project_api_key_env.is_some())
        || in_project(|section| section.in_project_config)
        || model_is_the_projects
}
