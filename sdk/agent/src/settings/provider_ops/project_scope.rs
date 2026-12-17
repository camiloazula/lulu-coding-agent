//! What a rename in the provider form needs besides the config edit: whether a
//! project config also sets the provider (then the rename is refused).

use config::{Config, ProviderName};

/// Whether this project's config (`cfg`, the merged view) touches `provider`: it has
/// a section for it (even one restating the user's own), or it sets anything
/// about it that the user's own config (`global_cfg`) does not: any field of the
/// section (an address, a protocol, `allow_insecure_http`, an engine, the tool
/// and body settings, a model's settings, the `api_key_env` it asked for), or
/// the model in use. A rename done only in the global file would leave the
/// project's section under the old name with no protocol of its own, and the
/// project config would then fail to load. One helper, so a field added to a
/// provider's section is covered the day it is added: the sections are compared
/// as they would be written.
pub(super) fn project_sets_provider(
    cfg: &Config,
    global_cfg: &Config,
    provider: &ProviderName,
) -> bool {
    let section = |each_cfg: &Config| {
        let mut value = each_cfg
            .providers
            .get(provider)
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
        |check: fn(&crate::ProviderConfig) -> bool| cfg.providers.get(provider).is_some_and(check);
    // The model in use is on this provider and is not the user's own choice (the
    // project names the provider, or another model on it), or a project file
    // sets `model` at all while the one in use is on it (even the user's own
    // value again): on the next start its `model` would name a provider that
    // no longer exists.
    let on_it = cfg
        .model
        .as_ref()
        .is_some_and(|model| model.provider == *provider);
    let model_is_the_projects =
        on_it && (cfg.model != global_cfg.model || cfg.from_project.model_in_project_config);
    cfg.protocol_of(provider) != global_cfg.protocol_of(provider)
        || section(cfg) != section(global_cfg)
        || in_project(|section| section.project_api_key_env.is_some())
        || in_project(|section| section.in_project_config)
        || model_is_the_projects
}
