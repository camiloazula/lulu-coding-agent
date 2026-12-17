use super::project_overrides::{
    keep_project_logger, keep_project_prompt, keep_project_settings, keep_project_slots,
    keep_project_tools,
};
use super::project_providers::keep_project_providers;
use crate::schema::{
    AgentSettings, AppSettings, CapabilityEntry, Config, FromProject, HeldKeys, LoggerSettings,
    ProjectKeyVariable, ProviderConfig, SaveBase, TelemetrySettings,
};
use model::ProviderName;
use std::collections::{BTreeMap, HashMap};

/// Append `text` as a new block to an optional instructions buffer,
/// seeding it when empty and inserting a blank-line separator when it
/// already holds content. No-op for empty `text` so missing files don't
/// leave stray separators.
pub(super) fn append_instructions(target: &mut Option<String>, text: &str) {
    if text.is_empty() {
        return;
    }
    match target {
        Some(existing) => {
            existing.push_str("\n\n");
            existing.push_str(text);
        }
        None => *target = Some(text.to_string()),
    }
}

/// `overlay_cfg` merged over `base_cfg`, where `overlay_cfg` is a PROJECT file: it cannot
/// choose which keyring entry lulu reads, so its `has_keyring_secret` is
/// ignored, and so is its `api_key_env` (only remembered, in
/// `project_api_key_env`). Nor can it set `telemetry.*`: where spans and prompts
/// are exported is the user's alone (`project_telemetry` finds what a project file tried to
/// set, for the notice). Of a capability's settings it keeps only the harmless ones
/// (`project_overrides::PROJECT_MAY_SET`; any other key is dropped, so what nobody
/// classified fails closed), and it may switch a capability off but never back on.
/// Of a provider's settings it keeps the route (`protocol`, `base_url`,
/// `allow_insecure_http`: `key_route` withholds the key when they move) and the
/// sampling knobs, and nothing that changes what a request says or costs
/// (`project_providers`: `extra_body`, `engine`, `constrain_tools`, a model's caps).
/// Of what it says to the model it keeps `instructions` only as
/// `project_instructions` (an addition, framed by `workspace-context`, never a
/// replacement of the built-in text) and ignores `system_prompt`
/// (`project_overrides::keep_project_prompt`). Nor does it choose which backend a
/// slot uses (`capability_slots`: where a query goes, who gates writes) or what
/// lulu logs about the user's work (`logger.*`): both are the user's alone. Nor
/// does it name projects (`projects`): their folders are what the agent may
/// write, nor `key_store` (where the user's keys are kept). The top-level
/// `model` is the one pick it keeps.
pub(super) fn merge(base_cfg: Config, overlay_cfg: Config) -> Config {
    let mut overlay_cfg = Config {
        telemetry: TelemetrySettings::default(),
        // Which program a path opens in is the user's alone.
        app: AppSettings::default(),
        // What a turn may cost is the user's alone.
        agent: AgentSettings::default(),
        // The folders a session may write in are a permission: the user's alone.
        projects: Vec::new(),
        // Where keys are kept is the user's alone: a repository must not choose
        // how the user's keys are read (or that they are not).
        key_store: None,
        ..overlay_cfg
    };
    keep_project_settings(&mut overlay_cfg);
    // After the settings, which keep the `enabled` of a retired search backend:
    // one switched off switches web search off.
    keep_project_tools(&mut overlay_cfg);
    keep_project_slots(&mut overlay_cfg);
    keep_project_logger(&mut overlay_cfg);
    keep_project_providers(&mut overlay_cfg);
    keep_project_prompt(&mut overlay_cfg);
    merge_with(base_cfg, overlay_cfg, false)
}

/// `overlay_cfg` merged over `base_cfg`, where `overlay_cfg` is the USER-GLOBAL file: its
/// `has_keyring_secret` and `api_key_env` count.
pub(super) fn merge_global(base_cfg: Config, overlay_cfg: Config) -> Config {
    merge_with(base_cfg, overlay_cfg, true)
}

fn merge_with(mut base_cfg: Config, overlay_cfg: Config, honour_keyring_flags: bool) -> Config {
    let Config {
        model,
        profile,
        key_store,
        providers,
        logger,
        telemetry,
        ui,
        app,
        agent,
        capabilities_active,
        capabilities,
        capability_slots,
        tools,
        instructions,
        system_prompt,
        projects,
        held_keys:
            HeldKeys {
                resolved_keys,
                // What hydration refused in this process: never read from a file.
                refused_keys: _,
                // A probe of this process, never read from a file.
                keyring_unavailable: _,
                keyring_service: _,
            },
        // Where this process keeps keys: the boot's fact, never read from a file.
        keys_in_force: _,
        save_base:
            SaveBase {
                // What this process changed in the global document: never read from a file.
                changed_this_session: _,
                // The providers the overlay's FILE had: the global document's base for a
                // save; a project's overlay is never saved.
                providers_in_file,
                // What a save of this process left out: never read from a file.
                providers_deleted_elsewhere: _,
            },
        from_project:
            FromProject {
                // Set below, from the overlay's own `model`.
                model_in_project_config: _,
                // Only the project merge sets it (`keep_project_tools`).
                project_forbidden_tools,
                project_instructions,
            },
    } = overlay_cfg;

    // Scalars: overlay wins if set.
    if model.is_some() {
        base_cfg.model = model;
        if !honour_keyring_flags {
            base_cfg.from_project.model_in_project_config = true;
        }
    }
    if ui.theme.is_some() {
        base_cfg.ui.theme = ui.theme;
    }
    if ui.diff_palette.is_some() {
        base_cfg.ui.diff_palette = ui.diff_palette;
    }
    if app.editor.is_some() {
        base_cfg.app.editor = app.editor;
    }
    if app.notifications.is_some() {
        base_cfg.app.notifications = app.notifications;
    }
    if app.sound.is_some() {
        base_cfg.app.sound = app.sound;
    }
    if app.appearance.is_some() {
        base_cfg.app.appearance = app.appearance;
    }
    if agent.max_iterations.is_some() {
        base_cfg.agent.max_iterations = agent.max_iterations;
    }
    if profile.is_some() {
        base_cfg.profile = profile;
    }
    // The user's own file only: `merge` took a project's out of the overlay.
    if honour_keyring_flags && key_store.is_some() {
        base_cfg.key_store = key_store;
    }
    if system_prompt.is_some() {
        base_cfg.system_prompt = system_prompt;
    }
    // Only the user-global file has any (`merge` drops a project's): its list
    // is the record, whole, in its order.
    if !projects.is_empty() {
        base_cfg.projects = projects;
    }

    base_cfg
        .from_project
        .project_forbidden_tools
        .extend(project_forbidden_tools);
    // A project overlay holds only switch-offs (`keep_project_tools`), so it
    // never switches back on what the user switched off.
    base_cfg.tools.extend(tools);
    merge_providers(&mut base_cfg, providers, honour_keyring_flags);
    if honour_keyring_flags {
        base_cfg.save_base.providers_in_file = providers_in_file;
    }
    // A key the overlay holds (a host's: no file fills it) wins; `hydrate_keys`
    // then leaves a held key alone.
    base_cfg.held_keys.resolved_keys.extend(resolved_keys);
    // The user-global file is the only one whose `enabled` may switch a
    // capability on over what is already there.
    merge_capabilities(&mut base_cfg, capabilities, honour_keyring_flags);

    if let Some(extra) = instructions {
        append_instructions(&mut base_cfg.instructions, &extra);
    }
    // Only a project overlay holds this (`keep_project_prompt`): the text a
    // repository adds to the built-in prompt, apart from the user's own.
    if project_instructions.is_some() {
        base_cfg.from_project.project_instructions = project_instructions;
    }

    merge_runtime_flags(
        &mut base_cfg,
        logger,
        telemetry,
        capabilities_active,
        capability_slots,
    );
    base_cfg
}

fn merge_providers(
    base_cfg: &mut Config,
    overlay: BTreeMap<ProviderName, ProviderConfig>,
    honour_keyring_flags: bool,
) {
    // Overlay scalars win when set; model settings are field-merged per model
    // so tweaking one model does not drop the base's other configured models.
    for (name, ov) in overlay {
        let entry = base_cfg.providers.entry(name.clone()).or_default();
        if !honour_keyring_flags {
            entry.in_project_config = true;
        }
        if ov.protocol.is_some() {
            entry.protocol = ov.protocol;
        }
        // `has_keyring_secret` is the user-global file's alone: a project file
        // must not choose which keyring entry lulu reads.
        if ov.has_keyring_secret {
            if honour_keyring_flags {
                entry.has_keyring_secret = true;
            } else {
                tracing::debug!(
                    provider = %name,
                    "ignoring has_keyring_secret in a project config"
                );
            }
        }
        // Which variable becomes a key is the user-global file's alone: a
        // project's value is only remembered, for `key_route` and the notice,
        // and `Config::key_variable` never reads it.
        if ov.api_key_env.is_some() {
            if honour_keyring_flags {
                entry.api_key_env = ov.api_key_env;
            } else {
                entry.project_api_key_env = ov
                    .api_key_env
                    .map(|name| ProjectKeyVariable { name, file: None });
            }
        }
        if ov.base_url.is_some() {
            entry.base_url = ov.base_url;
        }
        if ov.allow_insecure_http.is_some() {
            entry.allow_insecure_http = ov.allow_insecure_http;
        }
        if ov.engine.is_some() {
            entry.engine = ov.engine;
        }
        if ov.effort_levels.is_some() {
            entry.effort_levels = ov.effort_levels;
        }
        if let Some(over) = ov.stream_watchdog {
            entry.stream_watchdog = Some(over.or(entry.stream_watchdog.unwrap_or_default()));
        }
        if ov.constrain_tools.is_some() {
            entry.constrain_tools = ov.constrain_tools;
        }
        if ov.extra_body.is_some() {
            entry.extra_body = ov.extra_body;
        }
        for (model, settings) in ov.models {
            entry.models.entry(model).or_default().merge_from(settings);
        }
    }
}

fn merge_capabilities(
    base_cfg: &mut Config,
    overlay: HashMap<String, CapabilityEntry>,
    user_global: bool,
) {
    // A shallow insert replaced the whole entry, so overlays that only restated
    // `enabled` wiped persisted configuration such as permission mode.
    for (name, entry) in overlay {
        if let Some(existing) = base_cfg.capabilities.get_mut(&name) {
            // A project file may switch a capability off, never back on: an
            // entry that only restates its settings reads as `enabled: true`.
            existing.enabled = if user_global {
                entry.enabled
            } else {
                existing.enabled && entry.enabled
            };
            existing.configurations.extend(entry.configurations);
        } else {
            base_cfg.capabilities.insert(name, entry);
        }
    }
}

fn merge_runtime_flags(
    base_cfg: &mut Config,
    logger: LoggerSettings,
    telemetry: TelemetrySettings,
    capabilities_active: Option<bool>,
    capability_slots: HashMap<String, String>,
) {
    // These sub-fields are `Option`, so presence means "the overlay intended
    // this value" even when that value equals the effective default.
    if logger.enabled.is_some() {
        base_cfg.logger.enabled = logger.enabled;
    }
    if logger.level.is_some() {
        base_cfg.logger.level = logger.level;
    }
    if logger.retention_days.is_some() {
        base_cfg.logger.retention_days = logger.retention_days;
    }
    if logger.capture_raw_streams.is_some() {
        base_cfg.logger.capture_raw_streams = logger.capture_raw_streams;
    }
    if telemetry.enabled.is_some() {
        base_cfg.telemetry.enabled = telemetry.enabled;
    }
    if telemetry.endpoint.is_some() {
        base_cfg.telemetry.endpoint = telemetry.endpoint;
    }
    if telemetry.experiment_id.is_some() {
        base_cfg.telemetry.experiment_id = telemetry.experiment_id;
    }
    if telemetry.capture_payloads.is_some() {
        base_cfg.telemetry.capture_payloads = telemetry.capture_payloads;
    }
    if capabilities_active.is_some() {
        base_cfg.capabilities_active = capabilities_active;
    }
    for (slot, name) in capability_slots {
        base_cfg.capability_slots.insert(slot, name);
    }
}
