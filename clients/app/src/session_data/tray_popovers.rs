//! The tray's popovers, built from the agent's facts (`app.md` §9.12): the
//! mode, the provider, the model, the reasoning and the profile, each a
//! [`PopoverSheet`]. The
//! words are the SDK's: `agent::choices` for the Effort groups and what a
//! profile reads, `Mode::blurb`, `agent::model_ops::provider_note` and
//! `agent::present` for the engine facts. Nothing here draws or touches a
//! window.

use agent::capabilities_core::RecoverPoisonedLock;
use agent::config::{Config, Profile};
use agent::model_facts::ModelFacts;
use agent::model_ops::{provider_note, ModelList, ModelListState};
use agent::provider_ops::ProviderProblem;
use agent::providers::resolver::host_of;
use agent::sheet::Filtering;
use agent::{choices, ModelRef, ProviderName, StatusReport};
use capability_permission::Mode;
use capability_skills::sheet::Entry as SkillEntry;
use lulu_sdk::capabilities::plugins::sheet::Entry as PluginEntry;

use crate::facts::Facts;
use crate::popover_rows::{ChoiceScope, PopoverRow, PopoverSheet};

/// What a model row's id starts with, then the model (`openai:gpt-4o`).
pub const MODEL: &str = "model:";
/// What the row of a provider that lists no model starts with, then the
/// provider.
pub const PROVIDER: &str = "provider:";

/// The id of the corner link to the Providers section of Settings.
pub const PROVIDERS_LINK: &str = "providers";

/// `/mode`: the three modes, the one in use chosen.
pub fn mode(current: Mode) -> PopoverSheet {
    let rows = Mode::ALL
        .iter()
        .map(|mode| {
            PopoverRow::choice(mode.as_str(), mode.title(), *mode == current).describe(mode.blurb())
        })
        .collect();
    PopoverSheet::new("Mode", ChoiceScope::Saved, Filtering::Off, rows)
}

/// `/profile`: the profiles, the one in use chosen, each saying what it reads.
pub fn profile(current: Profile) -> PopoverSheet {
    let rows = Profile::ALL
        .iter()
        .map(|profile| {
            PopoverRow::choice(profile.as_str(), profile.title(), *profile == current)
                .describe(profile.description())
                .detail(&choices::profile_reads(*profile))
        })
        .collect();
    PopoverSheet::new("Profile", ChoiceScope::Saved, Filtering::Off, rows)
}

/// `/effort` and `/thinking`: the Effort tab's two groups for the model in
/// use, thinking and effort, with the rows the engine locks. Each choice is
/// named by its title (`Low`, `Extra`); a locked row is left out while
/// another can be chosen, and with one group left the rows have no heading.
pub fn effort(facts: &Facts) -> PopoverSheet {
    let choices = choices::reasoning(
        &facts.effort_levels(),
        &facts.effort(),
        facts.effort_unavailable(),
        facts.thinking().as_deref(),
    );
    let open = choices.iter().any(|choice| choice.locked.is_none());
    let kept: Vec<_> = choices
        .into_iter()
        .filter(|choice| !open || choice.locked.is_none())
        .collect();
    let grouped = kept.iter().any(|choice| choice.group != kept[0].group);
    let rows = kept
        .into_iter()
        .map(|choice| {
            let label = agent::present::effort_title(&choice.label);
            let row = match choice.locked {
                Some(why) => PopoverRow::locked(&choice.id, &label).describe(why),
                None => PopoverRow::choice(&choice.id, &label, choice.chosen),
            };
            if grouped {
                row.in_group(choice.group)
            } else {
                row
            }
        })
        .collect();
    PopoverSheet::new("Effort", ChoiceScope::Saved, Filtering::Off, rows)
        .with_note(choices::REASONING_NOTE)
        .with_empty("no model yet: choose one on the Model popover")
}

/// `/model`: the models of one provider, `browsing_provider` (the provider of the
/// model in use, or the one chosen on the provider menu), as a plain list
/// with the one in use chosen: the model the session runs, which is the
/// configured default until one is swapped in. A provider that does not work
/// (`remembered`: its config says so or the window last heard it failed; or its
/// list failed) has one row saying why, and
/// one that lists no model says that it loads or lists none; both link to
/// its form in Settings.
pub fn model(
    cfg: &Config,
    current_model: Option<&ModelRef>,
    browsing_provider: Option<&ProviderName>,
    lists: &[ModelList],
    remembered: Option<&ProviderProblem>,
) -> PopoverSheet {
    let Some(provider) = browsing_provider else {
        return PopoverSheet::new("Model", ChoiceScope::Saved, Filtering::Words, Vec::new())
            .with_empty("no providers yet: add one in Providers");
    };
    let state = lists.iter().find(|list| &list.provider == provider);
    let state = state.map(|list| list.state.lock().recover_poisoned());
    let reason = |words: &str| {
        PopoverRow::link(&provider_id(provider), "Provider")
            .describe(words)
            .value("fix in Providers")
            .detail(&provider_note(provider, cfg))
    };
    // What the window knows of the provider (its config, and what it last heard
    // of it) comes before what the list says.
    let failed = remembered
        .cloned()
        .or_else(|| state.as_deref().and_then(ModelListState::problem).cloned());
    let rows = match (failed, state.as_deref()) {
        (Some(why), _) => vec![reason(&why.summary).failing()],
        (None, Some(ModelListState::Loaded(models))) if !models.is_empty() => models
            .iter()
            .map(|bare| {
                let reference = ModelRef::new(provider.clone(), bare.clone());
                let chosen = current_model == Some(&reference);
                let row = PopoverRow::choice(&model_id(&reference), bare, chosen);
                if chosen {
                    row.describe(&agent::present::model_fact_summary(&ModelFacts::for_model(
                        &reference, cfg,
                    )))
                    .detail(&limits_line(&reference, cfg))
                } else {
                    row
                }
            })
            .collect(),
        (None, Some(ModelListState::Loaded(_))) => vec![reason("no models")],
        (None, Some(ModelListState::Loading | ModelListState::Error(_)) | None) => {
            vec![reason("loading models…")]
        }
    };
    PopoverSheet::new("Model", ChoiceScope::Saved, Filtering::Words, rows)
        .with_corner("Providers…", PROVIDERS_LINK)
        .with_empty("no models")
}

/// The provider menu: every configured provider, the one whose models the
/// model menu lists chosen, and one that does not work (`problem` says why)
/// failing, its reason the row's words; last, a link to Providers in
/// Settings.
pub fn provider(
    cfg: &Config,
    current_provider: Option<&ProviderName>,
    problem: impl Fn(&ProviderName) -> Option<ProviderProblem>,
) -> PopoverSheet {
    let mut rows: Vec<PopoverRow> = cfg
        .provider_names()
        .iter()
        .map(|name| {
            let row = PopoverRow::choice(
                &provider_id(name),
                name.as_str(),
                current_provider == Some(name),
            );
            match problem(name) {
                Some(why) => row.describe(&why.summary).failing(),
                None => row.describe(&group_title(name, cfg)),
            }
        })
        .collect();
    rows.push(PopoverRow::link(PROVIDERS_LINK, "Providers…").in_group(PROVIDERS_LINK));
    PopoverSheet::new("Provider", ChoiceScope::Saved, Filtering::Off, rows)
}

/// The model a row names, if it is a model row.
pub fn model_of(id: &str) -> Option<ModelRef> {
    id.strip_prefix(MODEL)?.parse().ok()
}

/// The provider a provider row names.
pub fn provider_of(id: &str) -> Option<ProviderName> {
    ProviderName::new(id.strip_prefix(PROVIDER)?).ok()
}

/// A model row's id.
fn model_id(model: &ModelRef) -> String {
    format!("{MODEL}{model}")
}

/// The id of the row a provider without models shows.
fn provider_id(provider: &ProviderName) -> String {
    format!("{PROVIDER}{provider}")
}

/// A provider's group heading: its name, and where it lives when it has an
/// address (`openai · 127.0.0.1:8080`).
fn group_title(provider: &ProviderName, cfg: &Config) -> String {
    let name = provider.as_str().to_string();
    match cfg.provider_base_url(provider).as_deref().map(host_of) {
        Some(host) if !host.is_empty() => format!("{name} · {host}"),
        _ => name,
    }
}

/// The model in use's engine and limits on the detail line, in the words of
/// `/status`: the engine, the window, the input limit and the reply room.
fn limits_line(model: &ModelRef, cfg: &Config) -> String {
    let rows = agent::present::model_fact_rows(&ModelFacts::for_model(model, cfg));
    let facts: Vec<String> = ["Engine", "Window", "Input limit", "Reply room"]
        .into_iter()
        .filter_map(|field| {
            rows.iter()
                .find(|row| row.field == field)
                .map(|row| format!("{} {}", field.to_lowercase(), row.value))
        })
        .collect();
    format!(
        "Engine and limits: {}",
        facts.join(agent::present::FACT_SEPARATOR)
    )
}

/// The id of `/clear`'s row that does it; the other keeps the conversation.
pub const CLEAR: &str = "clear";
/// The id of `/clear`'s row that keeps the conversation.
pub const KEEP: &str = "keep";

/// `/clear` while a turn runs: ending the conversation stops it, so it asks,
/// and the safe row, keep, has the focus.
pub fn clear_ask() -> PopoverSheet {
    let rows = vec![
        PopoverRow::choice(KEEP, "Keep the conversation", false).describe("The turn goes on"),
        PopoverRow::choice(CLEAR, "Clear the conversation", false)
            .describe("Stops the turn and starts a new conversation"),
    ];
    let mut sheet = PopoverSheet::new("Clear", ChoiceScope::Asks, Filtering::Off, rows);
    sheet.focus_on(KEEP);
    sheet
}

/// The Add menu's rows (§9.1): what the composer's `+` opens.
pub const ADD_FILES: &str = "add-files";
pub const ADD_FOLDER: &str = "add-folder";
pub const ADD_COMMANDS: &str = "add-commands";
pub const ADD_SKILLS: &str = "add-skills";
pub const ADD_PLUGINS: &str = "add-plugins";
/// What a plugin row's id starts with, then the plugin's folder.
pub const PLUGIN: &str = "plugin:";
/// The Plugins submenu's way to Settings › Plugins.
pub const PLUGINS_LINK: &str = "manage-plugins";
/// The Plugins submenu's row when no plugin is found.
pub const NO_PLUGINS: &str = "no-plugins";

/// The id of a workspace's row in the workspace menu: this, then its folder.
pub const WORKSPACE: &str = "workspace:";

/// The id of the workspace menu's way to open a folder.
pub const OPEN_FOLDER: &str = "open-folder";

/// The folder of the workspace a row of the workspace menu is: a row is
/// addressed by it, not by its place in a list that changes.
#[must_use]
pub fn workspace_of(id: &str) -> Option<&str> {
    id.strip_prefix(WORKSPACE)
}

/// The welcome's workspace menu: each workspace open in the sidebar with its
/// branch on the right (`rows` are name, folder and branch), the one the
/// session is in chosen, and under a rule Open project… with its key.
pub fn workspaces(rows: &[(String, String, Option<String>)], at: Option<usize>) -> PopoverSheet {
    let mut list: Vec<PopoverRow> = rows
        .iter()
        .enumerate()
        .map(|(place, (name, folder, branch))| {
            PopoverRow::choice(&format!("{WORKSPACE}{folder}"), name, Some(place) == at)
                .describe(folder)
                .value(branch.as_deref().unwrap_or_default())
        })
        .collect();
    let key = crate::keymap::for_act(crate::keymap::Act::OpenWorkspace)
        .map(crate::keymap::Binding::label)
        .unwrap_or_default();
    list.push(
        PopoverRow::choice(OPEN_FOLDER, "Open project…", false)
            .value(&key)
            .in_group(OPEN_FOLDER),
    );
    PopoverSheet::new("Project", ChoiceScope::Saved, Filtering::Off, list)
}

/// The composer's Add menu: files or photos (with their key), a folder, the
/// slash commands, and the skills and the plugins, each a submenu.
pub fn add() -> PopoverSheet {
    let files_key = crate::keymap::for_act(crate::keymap::Act::AttachFiles)
        .map(crate::keymap::Binding::label)
        .unwrap_or_default();
    let rows = vec![
        PopoverRow::choice(ADD_FILES, "Add files or photos", false).value(&files_key),
        PopoverRow::choice(ADD_FOLDER, "Add folder", false),
        PopoverRow::choice(ADD_COMMANDS, "Slash commands", false),
        PopoverRow::choice(ADD_SKILLS, "Skills", false),
        PopoverRow::choice(ADD_PLUGINS, "Plugins", false),
    ];
    PopoverSheet::new("Add", ChoiceScope::Saved, Filtering::Off, rows).quiet()
}

/// The Add menu's Plugins submenu: a switch for each plugin the session
/// finds (one that cannot be switched is locked, its state its tooltip),
/// then the way to Settings › Plugins under a rule.
pub fn plugins(entries: &[PluginEntry]) -> PopoverSheet {
    let mut rows: Vec<PopoverRow> = entries
        .iter()
        .map(|entry| {
            let id = plugin_id(&entry.dir);
            if entry.actions.can_switch {
                PopoverRow::toggle(&id, &entry.name, entry.on).describe(&entry.description)
            } else {
                PopoverRow::locked(&id, &entry.name).describe(&entry.state_words())
            }
        })
        .collect();
    if rows.is_empty() {
        rows.push(PopoverRow::locked(NO_PLUGINS, "No plugins"));
    }
    rows.push(PopoverRow::link(PLUGINS_LINK, "Manage plugins…").in_group(PLUGINS_LINK));
    PopoverSheet::new("Plugins", ChoiceScope::Saved, Filtering::Off, rows).quiet()
}

/// A plugin row's id: its folder, which no two plugins share.
pub fn plugin_id(dir: &std::path::Path) -> String {
    format!("{PLUGIN}{}", dir.display())
}

/// What a skill row's id starts with, then the skill's root and name.
pub const SKILL: &str = "skill:";
/// The Skills submenu's way to Settings › Skills.
pub const SKILLS_LINK: &str = "manage-skills";
/// The Skills submenu's row when no skill is found.
pub const NO_SKILLS: &str = "no-skills";

/// The Add menu's Skills submenu: a switch for each skill the session finds,
/// project ones first as Settings › Skills lists them, what it does its
/// tooltip, then the way to Settings › Skills under a rule.
pub fn skills(entries: &[SkillEntry]) -> PopoverSheet {
    let mut rows: Vec<PopoverRow> = entries
        .iter()
        .map(|entry| {
            PopoverRow::toggle(&skill_id(entry), &entry.skill.name, entry.on)
                .describe(&entry.skill.description)
        })
        .collect();
    if rows.is_empty() {
        rows.push(PopoverRow::locked(NO_SKILLS, "No skills"));
    }
    rows.push(PopoverRow::link(SKILLS_LINK, "Manage skills…").in_group(SKILLS_LINK));
    PopoverSheet::new("Skills", ChoiceScope::Saved, Filtering::Off, rows).quiet()
}

/// A skill row's id: its root and its name, which no two skills share.
pub fn skill_id(entry: &SkillEntry) -> String {
    format!("{SKILL}{}", entry.id())
}

/// `/status` before the agent has answered.
pub fn status_loading() -> PopoverSheet {
    PopoverSheet::new("Status", ChoiceScope::ReadOnly, Filtering::Off, Vec::new())
        .with_empty("reading the status…")
}

/// `/status` with no report: `why` says so, in the SDK's words.
pub fn status_unavailable(why: &str) -> PopoverSheet {
    PopoverSheet::new("Status", ChoiceScope::ReadOnly, Filtering::Off, Vec::new()).with_empty(why)
}

/// `/status`: the report's groups, each fact a labelled row, then the
/// warnings. Read only; it opens on the first warning, when there is one.
pub fn status(report: &StatusReport) -> PopoverSheet {
    let mut rows = Vec::new();
    for (group, facts) in report.groups() {
        rows.extend(facts.iter().map(|fact| {
            PopoverRow::fact(
                &format!("{group}/{}", fact.field),
                &agent::text::label(&fact.field),
                &fact.value,
            )
            .in_group(group)
        }));
    }
    rows.extend(report.warnings.iter().enumerate().map(|(at, warning)| {
        PopoverRow::fact(&format!("warning/{at}"), "Warning", warning)
            .failing()
            .in_group("Warnings")
    }));
    let mut sheet = PopoverSheet::new("Status", ChoiceScope::ReadOnly, Filtering::Off, rows)
        .with_note(report.note());
    sheet.focus_on("warning/0");
    sheet
}

#[cfg(test)]
mod tests;
