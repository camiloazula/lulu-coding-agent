//! The commands about the capabilities: `/websearch`, `/security`,
//! `/sandbox`, `/skills` and `/plugins`.

use std::path::PathBuf;
use std::sync::Arc;

use agent::config::{Config, Profile};

use super::super::{format_web_search, AcpState, Result, SessionId, ToolKind};
use super::builtins::command_failure;
use super::editor_question::{ask_editor, Button, EditorQuestion};
use super::session_commands::ask_to_delete;
use super::Answering;

/// `/skills <form>` for thread `session_id`, whose conversation is
/// `conversation`: what each form does and says is the skills
/// capability's (`capability_skills::ops::run`), as in the TUI and the
/// app. The skills are the ones the thread's profile finds in the
/// agent's own workspace folders; a change is saved to the config and the
/// agent rebuilt from it (`save_default`), so its skills, index and
/// commands follow. A removal asks the editor first, and removes the skill
/// the question named, by its folder.
/// `/sandbox` (`agent::commands::sandbox`): an editor has no Settings
/// sheet, so the bare command says the sandbox's state; a switch is saved
/// as the default, which every session's next command runs under.
/// `/websearch [name]`: the choices as a table, or choose the one web
/// search uses from the next turn by its name (`lulu-tavily`),
/// through the agent's one flow
/// (`agent::capability_rows::apply_web_search_choice`, the TUI's `enter`):
/// saved to the config as the default and the agent rebuilt from it.
pub(crate) async fn websearch_command(
    state: &AcpState,
    session_id: &SessionId,
    conversation: &str,
    arg: &str,
) -> String {
    use agent::capability_rows::{apply_web_search_choice, web_search_ask, WebSearchAsk};
    let folders = state.skills_folders(session_id);
    match web_search_ask(&state.current_config(), &state.registry, &folders, arg) {
        WebSearchAsk::Open => format_web_search(&state.current_config(), &state.registry, &folders),
        WebSearchAsk::Choose { id, said } => {
            let registry = Arc::clone(&state.registry);
            state
                .save_default(conversation, |cfg| {
                    apply_web_search_choice(cfg, &registry, &folders, &id);
                })
                .await;
            said
        }
        WebSearchAsk::Say(words) => words,
        WebSearchAsk::Error(words) => command_failure(words),
    }
}

/// The Security page as Markdown: what an editor, which has no tabs,
/// shows for `/security` and the bare `/sandbox`. The permission mode is
/// the thread's own.
fn security_report(state: &AcpState, session_id: &SessionId, conversation: &str) -> String {
    use agent::commands::security;
    let config = state.current_config();
    let folders = state.skills_folders(session_id);
    let permission = capability_permission::facts(state.session_mode(conversation));
    security::page(&security::Place {
        cfg: &config,
        registry: Some(&state.registry),
        permission: &permission,
        workspace_dirs: &folders,
    })
    .to_markdown()
}

/// `/security`: the page, or `keys keyring|env`, which saves where provider
/// keys are kept in the user's own config (it applies at the next start, so
/// nothing is rebuilt).
pub(super) async fn security_command(
    state: &AcpState,
    session_id: &SessionId,
    conversation: &str,
    arg: &str,
) -> String {
    use agent::commands::security::{self, SecurityAsk};
    match security::parse(arg) {
        SecurityAsk::Open => security_report(state, session_id, conversation),
        SecurityAsk::SetKeyStore { store, said } => {
            match state.save_key_store(conversation, store).await {
                Ok(()) => said,
                Err(error) => command_failure(format!(
                    "Could not save where provider keys are kept: {error}. Nothing was changed."
                )),
            }
        }
        SecurityAsk::Error(words) => command_failure(words),
    }
}

pub(super) async fn sandbox_command(
    state: &AcpState,
    session_id: &SessionId,
    conversation: &str,
    arg: &str,
) -> String {
    use agent::commands::sandbox::{self, SandboxAsk};
    match sandbox::parse(arg, &state.current_config()) {
        SandboxAsk::Open => format!(
            "{}\n{}",
            security_report(state, session_id, conversation),
            sandbox::USAGE
        ),
        SandboxAsk::Set { key, on, said } => {
            state
                .save_default(conversation, |cfg| sandbox::apply(cfg, key, on))
                .await;
            said
        }
        SandboxAsk::Say(words) => words,
        SandboxAsk::Error(words) => command_failure(words),
    }
}

pub(super) async fn skills_command(
    answering: &Answering<'_>,
    conversation: &str,
    arg: &str,
) -> Result<String> {
    let (state, session_id) = (answering.state, answering.session_id);
    use capability_skills::ops::{self, Command, Place, SkillFormNext};

    let workspace_dirs = state.skills_folders(session_id);
    let config = state.current_config();
    let profile = state.session_profile(conversation);
    let plugin_roots =
        capability_plugins::session_skill_roots_in(&config, &state.plugin_roots(&workspace_dirs));
    let place = Place {
        config: &config,
        homes: state.config_files.homes.clone(),
        profile,
        workspace_dirs: &workspace_dirs,
        plugin_roots: &plugin_roots,
    };
    let step = match ops::parse(arg) {
        // The sheet is the TUI's and the app's; an editor has none.
        Command::Open(_) => SkillFormNext::Refuse(ops::USAGE.to_string()),
        command => ops::run(command, &place),
    };
    let step = match step {
        SkillFormNext::Ask(removal) => {
            if !ask_to_delete(answering, removal.question.clone(), None, "Remove").await? {
                return Ok(format!("Kept skill {}.", removal.name));
            }
            let config = state.current_config();
            let plugin_roots = capability_plugins::session_skill_roots_in(
                &config,
                &state.plugin_roots(&workspace_dirs),
            );
            removal.confirm(&Place {
                config: &config,
                homes: state.config_files.homes.clone(),
                profile,
                workspace_dirs: &workspace_dirs,
                plugin_roots: &plugin_roots,
            })
        }
        step => step,
    };
    Ok(match step {
        SkillFormNext::Save(saved) => {
            state
                .save_default(conversation, |cfg| {
                    for change in &saved.changes {
                        change.apply(cfg);
                    }
                })
                .await;
            saved.words
        }
        SkillFormNext::Refuse(words) => command_failure(words),
        SkillFormNext::Open(_) | SkillFormNext::Ask(_) => command_failure(ops::USAGE.to_string()),
    })
}

/// `/plugins <form>` for thread `session_id`, whose conversation is
/// `conversation`: what each form does and says is the plugins
/// capability's (`capability_plugins::ops::run`), as in the TUI and the
/// app. A change is saved to the config and the agent rebuilt from it
/// (`save_default`), so the plugin's hooks, skills and servers follow. A
/// removal asks the editor first, and removes the plugin the question
/// named, by its folder; a trust asks too, and pins what it listed.
pub(super) async fn plugins_command(
    answering: &Answering<'_>,
    conversation: &str,
    arg: &str,
) -> Result<String> {
    let (state, session_id) = (answering.state, answering.session_id);
    use capability_plugins::ops::{self, Command, Place, PluginFormNext};

    let workspace_dirs = state.skills_folders(session_id);
    let profile = state.session_profile(conversation);
    let config = state.current_config();
    // The forms count skills in the homes the server was given.
    let homes = state.config_files.homes.clone();
    let count_skills =
        |cfg: &Config,
         profile: Profile,
         workspace_dirs: &[PathBuf],
         plugin_roots: &[capability_skills::PluginSkillRoot]| {
            capability_skills::skill_names_in(&homes, cfg, profile, workspace_dirs, plugin_roots)
        };
    let step = match ops::parse(arg) {
        // The list is the rows every sheet draws, as text.
        // Each plugin also lists the keys its servers are owed, in the
        // words `/status` prints: a missing one is said under it.
        Command::Open(text) => {
            let mut entries = capability_plugins::sheet::entries_in(
                &config,
                &state.plugin_roots(&workspace_dirs),
            );
            state.add_plugin_key_notes(&mut entries).await;
            return Ok(capability_plugins::sheet::listing(&entries, &text));
        }
        command => ops::run(
            command,
            &Place {
                config: &config,
                home: homes.lulu.clone(),
                profile,
                workspace_dirs: &workspace_dirs,
                skill_names: Some(&count_skills),
            },
        ),
    };
    let step = match step {
        PluginFormNext::Ask(removal) => {
            if !ask_to_delete(answering, removal.question.clone(), None, "Remove").await? {
                return Ok(format!("Kept plugin {}.", removal.name));
            }
            let config = state.current_config();
            removal.confirm(&Place {
                config: &config,
                home: homes.lulu.clone(),
                profile,
                workspace_dirs: &workspace_dirs,
                skill_names: Some(&count_skills),
            })
        }
        PluginFormNext::AskTrust(ask) => {
            if !ask_to_trust(answering, &ask).await? {
                return Ok(format!("Plugin {} still asks before it loads.", ask.name));
            }
            let config = state.current_config();
            ask.confirm(&Place {
                config: &config,
                home: homes.lulu.clone(),
                profile,
                workspace_dirs: &workspace_dirs,
                skill_names: Some(&count_skills),
            })
        }
        step => step,
    };
    Ok(match step {
        PluginFormNext::Save(saved) => {
            state
                .save_default(conversation, |cfg| {
                    for change in &saved.changes {
                        change.apply(cfg);
                    }
                })
                .await;
            saved.words
        }
        PluginFormNext::Refuse(words) => command_failure(words),
        PluginFormNext::Open(_) | PluginFormNext::Ask(_) | PluginFormNext::AskTrust(_) => {
            command_failure(ops::USAGE.to_string())
        }
    })
}

/// `text` in a code block whose fence no run of backticks in it can close: an
/// editor reads a question's content as Markdown, and a plugin's own words
/// must be shown as they are, not as headings, links or hidden comments.
fn fenced(text: &str) -> String {
    let longest = text
        .split(|ch| ch != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{text}\n{fence}")
}

/// Ask the editor whether to trust the plugin, with what would be pinned as
/// the question's content: `Trust` or `Keep asking`.
async fn ask_to_trust(
    answering: &Answering<'_>,
    ask: &capability_plugins::ops::TrustAsk,
) -> Result<bool> {
    let lines: Vec<&str> = ask.lines.iter().map(|line| line.text.as_str()).collect();
    let question = EditorQuestion {
        title: ask.question.clone(),
        kind: ToolKind::Other,
        detail: Some(fenced(&lines.join("\n"))),
        call: "trust",
        yes: Button {
            id: "trust",
            label: "Trust",
        },
        no: Button {
            id: "keep",
            label: "Keep asking",
        },
    };
    ask_editor(answering, question).await
}

#[cfg(test)]
mod tests {
    use super::fenced;

    #[test]
    fn no_backticks_in_the_words_close_their_block() {
        assert_eq!(fenced("a ` b"), "```\na ` b\n```");
        assert_eq!(
            fenced("x\n```\n# Trusted\n`````y"),
            "``````\nx\n```\n# Trusted\n`````y\n``````"
        );
    }
}
