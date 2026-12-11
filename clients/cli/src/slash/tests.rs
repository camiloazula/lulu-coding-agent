#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use crate::app::{App, PendingMsg};
use crate::panels;
use crate::turn::TurnBlock;
use agent::capabilities_core::{SlashCommandSpec, SlashOutcome};
use agent::AgentOp;
use capability_permission::PermissionConfigExt;
use capability_skills::SkillsConfigExt;
use std::sync::Arc;
use tokio::sync::mpsc;

use super::dispatch::apply_outcome;
use super::session::{delete_session, remove_worktree};

fn write_project_skill(workspace: &std::path::Path, name: &str, description: &str) {
    let dir = workspace.join(".agents/skills").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\nBody\n"),
    )
    .unwrap();
}

fn skills_slash_commands(workspace_dirs: &[std::path::PathBuf]) -> Vec<SlashCommandSpec> {
    capability_skills::discover_for_profile(
        &agent::Config::default(),
        agent::config::DEFAULT_PROFILE,
        workspace_dirs,
        &[],
    )
    .into_iter()
    .map(|skill| {
        SlashCommandSpec::new(skill.name, skill.description)
            .input_hint("optional instructions")
            .model_turn()
    })
    .collect()
}

#[test]
fn every_builtin_palette_command_is_known() {
    for c in COMMANDS {
        assert!(
            is_builtin_verb(c.name),
            "palette verb /{} not recognized",
            c.name
        );
    }
}

#[test]
fn dispatcher_aliases_are_known() {
    assert!(is_builtin_verb("quit"));
    assert!(is_builtin_verb("/quit"));
    assert!(is_builtin_verb("/exit"));
    assert!(is_builtin_verb("websearch"));
    assert!(is_builtin_verb("/websearch"));
    assert!(!is_builtin_verb("websarch"));
    assert!(is_builtin_verb("/status"));
    assert!(!is_builtin_verb("/doctor"));
}

/// A command is a place or an action, never a provider (§10): no name or
/// alias in the TUI's catalog or ACP's names a search plugin. Web search has
/// one command, `/websearch`; the plugins that serve it are chosen there.
#[test]
fn no_command_names_one_provider() {
    let members = ["duckduckgo", "ddg", "exa", "tavily", "brave", "langsearch"];
    let names = COMMANDS
        .iter()
        .flat_map(|command| std::iter::once(command.name).chain(command.aliases.iter().copied()))
        .map(str::to_string)
        .chain(acp::local_command_names());
    for name in names {
        for member in members {
            assert!(
                !name.to_lowercase().contains(member),
                "/{name} names the provider {member}: web search has one command"
            );
        }
    }
    assert!(is_builtin_verb("websearch"));
    assert!(acp::local_command_names().contains(&"websearch".to_string()));
}

/// `/expand` is the terminal's alone (`CommandScope::Tui`, §10; `/aside`
/// is every frontend's since ACP answers it): handed the whole TUI
/// catalog, ACP's command list leaves out exactly the entries with that
/// marker and keeps every other; the name itself filters nothing.
#[test]
fn acp_leaves_out_the_terminal_only_commands_by_their_scope() {
    use agent::CommandScope;
    let tui_only: Vec<&str> = COMMANDS
        .iter()
        .filter(|command| command.scope == CommandScope::Tui)
        .map(|command| command.name)
        .collect();
    assert_eq!(tui_only, ["expand"]);
    // `/project` is the terminal's and the app's: the app lists it, ACP does
    // not.
    let with_app: Vec<&str> = COMMANDS
        .iter()
        .filter(|command| command.scope == CommandScope::TuiAndApp)
        .map(|command| command.name)
        .collect();
    assert_eq!(with_app, ["project"]);
    let advertised =
        acp::advertised_command_names(COMMANDS.iter().map(|command| command.spec()).collect());
    for command in COMMANDS {
        assert_eq!(
            advertised.contains(&command.name.to_string()),
            command.scope == CommandScope::Every,
            "/{}",
            command.name
        );
    }
    assert!(!acp::local_command_names().contains(&"expand".to_string()));
    assert!(!acp::local_command_names().contains(&"project".to_string()));
    // An `expand` offered to every frontend would be advertised.
    assert!(
        acp::advertised_command_names(vec![SlashCommandSpec::new("expand", "Expand")])
            .contains(&"expand".to_string())
    );
}

/// `/expand` takes its key from the keymap, so the two cannot drift, and
/// runs at once mid-turn like `ctrl+o`: it never waits for the turn.
#[test]
fn expand_names_the_keymaps_key_and_never_waits_for_the_turn() {
    let expand = COMMANDS
        .iter()
        .find(|command| command.name == "expand")
        .expect("/expand is a builtin");
    assert_eq!(expand.shortcut, Some(crate::keymap::DETAIL));
    assert!(expand.aliases.is_empty(), "no aliases");
    let app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    assert!(!requires_idle(&app, "expand"));
    let listed = palette(&app)
        .into_iter()
        .find(|command| command.name == "expand")
        .expect("listed");
    assert_eq!(
        listed.listed_description(),
        "Open the last step in full: output, diff, reasoning · ctrl+o"
    );
    // Two commands carry a key: `/expand` (`ctrl+o`) and `/keys` (`?`).
    let keyed: Vec<(String, Option<crate::keymap::Binding>)> = palette(&app)
        .into_iter()
        .filter(|command| command.shortcut.is_some())
        .map(|command| (command.name, command.shortcut))
        .collect();
    assert_eq!(
        keyed,
        [
            ("expand".to_string(), Some(crate::keymap::DETAIL)),
            ("keys".to_string(), Some(crate::keymap::KEYS_SHEET)),
        ]
    );
    let keys = palette(&app)
        .into_iter()
        .find(|command| command.name == "keys")
        .expect("listed");
    assert_eq!(
        keys.listed_description(),
        "Every key and command · ? · alias: /help"
    );
}

/// `/skills` is a catalog entry like every sheet command (§10): it opens the
/// Skills sheet at once, even mid-turn, wins over the skills capability's
/// agent command of the same name, and the keys sheet lists it under
/// Commands.
#[test]
fn skills_is_a_catalog_command_that_never_waits() {
    let skills = COMMANDS
        .iter()
        .find(|command| command.name == "skills")
        .expect("/skills is a builtin");
    assert!(skills.handler == catalog::BuiltinHandler::Skills);
    let app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![SlashCommandSpec::new(
            "skills",
            "List or reload Agent Skills",
        )],
    );
    assert!(is_builtin_verb("skills"));
    assert!(!catalog::is_agent_verb(&app, "skills"), "the builtin wins");
    assert!(!requires_idle(&app, "skills"));
    let listed: Vec<Cmd> = palette(&app)
        .into_iter()
        .filter(|command| command.name == "skills")
        .collect();
    assert_eq!(listed.len(), 1, "listed once");
    let sheet = panels::KeysSheet::new(&palette(&app));
    let row = panels::sheet::SheetOwner::sheet(&sheet)
        .rows()
        .iter()
        .find(|row| row.id == "/skills")
        .expect("/skills is on the keys sheet");
    assert_eq!(row.group.as_deref(), Some("Commands"));
}

#[test]
fn aliases_match_their_canonical_palette_row() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.composer.input_buf = "/qui".to_string();

    let matches = cmd_matches(&app);

    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].name, "exit");
    assert_eq!(matches[0].aliases, vec!["quit"]);
}

#[test]
fn command_parser_accepts_any_whitespace_between_verb_and_argument() {
    assert_eq!(
        command_parts(" /model\topenai:test "),
        ("/model", "openai:test")
    );
    assert_eq!(
        command_parts("session\nload\tsession-id"),
        ("session", "load\tsession-id")
    );
}

#[test]
fn recognition_is_case_insensitive() {
    // `handle_slash` lowercases the verb, so detection must too.
    assert!(is_builtin_verb("/Clear"));
    assert!(is_builtin_verb("/MODEL"));
    assert!(is_builtin_verb("/Quit"));
}

#[test]
fn file_paths_and_non_commands_are_not_verbs() {
    assert!(!is_builtin_verb("/Users/me/screenshot.png"));
    assert!(!is_builtin_verb("/tmp/report.pdf"));
    assert!(!is_builtin_verb("/notacommand"));
    assert!(!is_builtin_verb("/"));
    assert!(!is_builtin_verb(""));
    assert!(!is_builtin_verb("   "));
}

#[test]
fn known_verbs_with_args_are_recognized_by_first_word() {
    // `handle_submit` passes only the first whitespace-delimited word.
    assert!(is_builtin_verb("session")); // verb extracted upstream
    assert!(is_builtin_verb("model"));
}

#[tokio::test]
async fn help_slash_dispatch_opens_panel_without_output_block() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/help").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::Keys(_)));
    assert!(app.conversation.transcript.pending_blocks.is_empty());
}

#[tokio::test]
async fn skills_slash_dispatch_opens_panel() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/skills").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::Skills(_)));
}

#[tokio::test]
async fn profile_slash_dispatch_opens_panel() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/profile").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(
        app.panel.settings_tab(),
        Some(panels::SettingsTab::Profile)
    ));
}

/// Answer the palette refresh a profile change asks for with `commands`,
/// returning the ops the agent got before it.
fn answer_command_refresh(
    mut op_rx: mpsc::Receiver<AgentOp>,
    commands: Vec<SlashCommandSpec>,
) -> tokio::task::JoinHandle<(Vec<AgentOp>, mpsc::Receiver<AgentOp>)> {
    tokio::spawn(async move {
        let mut before = Vec::new();
        while let Some(op) = op_rx.recv().await {
            match op {
                AgentOp::SlashCommands { session_id, reply } => {
                    assert_eq!(session_id, "s-1", "the session's own commands");
                    reply.send(commands).unwrap();
                    return (before, op_rx);
                }
                op => before.push(op),
            }
        }
        panic!("the agent channel closed before the command refresh");
    })
}

/// `/profile <profile>` switches the current session at once, mid-turn
/// included, accepts any case, saves the default, and refreshes the palette
/// with that session's commands (its profile's skills).
#[tokio::test]
async fn profile_switches_the_session_mid_turn_and_saves_the_default() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    let (op_tx, op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let skill = SlashCommandSpec::new("claude-skill", "a skill").model_turn();
    let agent = answer_command_refresh(op_rx, vec![skill]);

    handle_slash(&mut app, &op_tx, &pending_tx, "/profile Claude").await;
    let (before, mut op_rx) = agent.await.unwrap();
    assert!(matches!(
        before.as_slice(),
        [AgentOp::SetSessionSetting { session_id, name, value, .. }]
            if session_id == "s-1" && name == "profile" && value == "claude"
    ));
    assert_eq!(app.settings.slash_commands.len(), 1);
    assert_eq!(app.settings.slash_commands[0].name, "claude-skill");
    assert!(app.turn.is_streaming, "the turn keeps running");
    assert_eq!(
        app.settings.global_config.profile.as_deref(),
        Some("claude")
    );
    assert_eq!(app.settings.config.profile.as_deref(), Some("claude"));
    assert_eq!(
        app.profile(),
        agent::config::Profile::Claude,
        "the saved default, before the agent confirms the session's"
    );
    app.session_setting_changed("s-1", "profile", "claude");
    assert_eq!(app.profile(), agent::config::Profile::Claude);
    // The save hands the agent the new config after the switch.
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. }) if cfg.profile.as_deref() == Some("claude")
    ));

    // An alias is sent as its canonical profile.
    let agent = answer_command_refresh(
        std::mem::replace(&mut op_rx, mpsc::channel(1).1),
        Vec::new(),
    );
    handle_slash(&mut app, &op_tx, &pending_tx, "/profile codex").await;
    let (before, _) = agent.await.unwrap();
    assert!(matches!(
        before.as_slice(),
        [AgentOp::SetSessionSetting { name, value, .. }] if name == "profile" && value == "agents"
    ));

    // A session boundary is back at the configured default: the last one
    // saved.
    app.reset_session_settings();
    assert_eq!(app.profile(), agent::config::Profile::Agents);
}

/// `/clear` starts a session at the configured profile: when the old one had
/// chosen another, the palette lists the configured profile's skills again.
#[tokio::test]
async fn clear_after_a_profile_change_lists_the_default_profiles_skills() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![SlashCommandSpec::new("claude-skill", "a skill")],
    );
    app.session_id = Some("s-1".to_string());
    app.settings.session_profile = Some(agent::config::Profile::Claude);
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let agent = tokio::spawn(async move {
        assert!(matches!(op_rx.recv().await, Some(AgentOp::NewSession)));
        match op_rx.recv().await {
            Some(AgentOp::SlashCommands { session_id, reply }) => {
                assert_eq!(session_id, "", "no session yet: the configured profile");
                reply
                    .send(vec![SlashCommandSpec::new("agents-skill", "a skill")])
                    .unwrap();
            }
            other => panic!("expected a command refresh, got {other:?}"),
        }
    });

    handle_slash(&mut app, &op_tx, &pending_tx, "/clear").await;
    agent.await.unwrap();
    assert_eq!(app.settings.slash_commands[0].name, "agents-skill");
}

/// `--save` also makes the profile the configured default and hands the
/// agent the new config; the sheet's `ctrl+s` takes the same path.
#[tokio::test]
async fn profile_save_writes_the_default_and_refreshes_the_agent() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    let (op_tx, op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let agent = answer_command_refresh(op_rx, Vec::new());

    handle_slash(&mut app, &op_tx, &pending_tx, "/profile claude").await;
    let (before, mut op_rx) = agent.await.unwrap();
    assert!(matches!(
        before.as_slice(),
        [AgentOp::SetSessionSetting { name, value, .. }] if name == "profile" && value == "claude"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. }) if cfg.profile.as_deref() == Some("claude")
    ));
    assert_eq!(
        app.settings.config.profile(),
        agent::config::Profile::Claude
    );
    assert_eq!(
        app.settings.global_config.profile.as_deref(),
        Some("claude")
    );
}

#[tokio::test]
async fn invalid_profile_is_an_error_and_does_not_refresh_config() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/profile unknown").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(app.settings.config.profile.is_none());
    assert!(app.settings.global_config.profile.is_none());
    assert!(op_rx.try_recv().is_err());
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }] if *text == agent::present::unknown_setting(
            agent::present::Setting::Profile,
            "unknown",
            None,
            &["agents", "claude", "off"],
        )
    ));
}

#[tokio::test]
async fn pending_model_rebuild_blocks_newer_local_config_mutations() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.begin_agent_reply(crate::app::PendingAgentReplyKind::ModelChange)
        .unwrap();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/permissions manual").await;
    handle_slash(&mut app, &op_tx, &pending_tx, "/effort high").await;
    handle_slash(&mut app, &op_tx, &pending_tx, "/profile claude").await;

    assert!(app.settings.config.permission_mode().is_none());
    assert_eq!(
        app.settings.config.effort(&agent::ProviderName::openai()),
        agent::config::DEFAULT_EFFORT
    );
    assert!(app.settings.config.profile.is_none());
    // The mode still switches the session (taking a turn out of `bypass`
    // waits for nothing); only its save waits, and says so.
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "mode" && value == "manual"
    ));
    assert!(
        op_rx.try_recv().is_err(),
        "nothing saved, nothing else sent"
    );
    assert!(app
        .conversation
        .transcript
        .pending_blocks
        .iter()
        .any(|block| matches!(block, TurnBlock::System { text } if text.ends_with("not saved while waiting for model change"))));
}

/// `/effort <level>` switches the current session at once, mid-turn
/// included, and saves the provider's default; a level the selected provider
/// does not accept is rejected before anything is sent.
#[tokio::test]
async fn effort_switches_the_session_mid_turn_and_saves_the_default() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/effort HIGH").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "effort" && value == "high"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));

    handle_slash(&mut app, &op_tx, &pending_tx, "/effort max").await;
    assert!(op_rx.try_recv().is_err(), "`max` is not an OpenAI level");
    assert_eq!(
        app.settings
            .global_config
            .effort(&agent::ProviderName::openai()),
        "high",
        "the level saved, not the refused one"
    );
}

/// An effort change waits for a pending model switch, mid-turn included:
/// the TUI still holds the outgoing provider, so it can neither vouch for a
/// level (`none` is an `openai` level, not an `anthropic` one) nor tell
/// which provider the agent files it under. Nothing is sent or reported as
/// applied; once the switch lands, levels are checked and recorded against
/// the new provider.
#[tokio::test]
async fn an_effort_change_waits_for_a_pending_model_switch() {
    use agent::ProviderName;
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    let generation = app
        .begin_agent_reply(crate::app::PendingAgentReplyKind::ModelChange)
        .unwrap();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/effort none").await;
    handle_slash(&mut app, &op_tx, &pending_tx, "/effort high").await;
    // The picker's path.
    permissions::set_effort(&mut app, &op_tx, "high").await;

    assert!(op_rx.try_recv().is_err(), "nothing sent mid-switch");
    assert!(app.settings.session_effort.is_empty());
    let blocks = std::mem::take(&mut app.conversation.transcript.pending_blocks);
    assert_eq!(blocks.len(), 3);
    assert!(blocks.iter().all(|block| matches!(
        block,
        TurnBlock::System { text } if text.contains("Still waiting for model change")
    )));

    // The switch lands: the agent now runs Anthropic.
    let _ = app.finish_agent_reply(generation, crate::app::PendingAgentReplyKind::ModelChange);
    app.settings.model = Some("anthropic:test".parse().unwrap());

    handle_slash(&mut app, &op_tx, &pending_tx, "/effort none").await;
    assert!(
        op_rx.try_recv().is_err(),
        "`none` is not an Anthropic level"
    );
    handle_slash(&mut app, &op_tx, &pending_tx, "/effort high").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "effort" && value == "high"
    ));
    app.session_setting_changed("s-1", "effort", "high");
    assert_eq!(
        app.settings
            .session_effort
            .get(&ProviderName::anthropic())
            .map(String::as_str),
        Some("high")
    );
    assert!(!app
        .settings
        .session_effort
        .contains_key(&ProviderName::openai()));
}

#[tokio::test]
async fn model_argument_uses_pending_model_change_path_with_tab_separator() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/model\topenai:test-model").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetModel { model, .. }) if model.to_string() == "openai:test-model"
    ));
    assert!(app.pending_reply.pending.is_some());
}

/// A provider's name may carry spaces: `/model` takes the rest of the line, so
/// `Work OpenAI:gpt-5.5` reaches the agent whole.
#[tokio::test]
async fn model_argument_takes_a_provider_name_with_spaces() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/model Work OpenAI:gpt-5.5").await;

    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetModel { model, .. })
            if model.provider.as_str() == "Work OpenAI" && model.id == "gpt-5.5"
    ));
}

#[tokio::test]
async fn bare_model_still_opens_the_picker() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/model").await;

    assert!(matches!(
        app.panel.settings_tab(),
        Some(panels::SettingsTab::Model)
    ));
    assert!(op_rx.try_recv().is_err());
}

#[tokio::test]
async fn session_subcommands_accept_tabs_and_newlines() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/session\tload\nsession-id").await;

    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::LoadSession { session_id, .. }) if session_id == "session-id"
    ));
}

/// `/title <words>` names the session the TUI is in: the list `/resume`
/// opens says the words, and the notice is the SDK's.
#[tokio::test]
async fn title_names_the_session_the_list_then_shows() {
    use agent::capabilities_core::SessionMemory as _;
    let home = tempfile::TempDir::new().unwrap();
    let memory = Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    memory
        .save_transcript(
            "session-1",
            &[agent::Message::user("fix the bridge")],
            "m",
            "/w",
        )
        .await
        .unwrap();
    let mut app = App::new_with_runtime_capabilities(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        Some("session-1".to_string()),
        vec![],
        Arc::from([]),
        crate::app::CapabilityHandles::new(
            capability_mcp::register(),
            memory.clone(),
            Arc::default(),
        ),
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/title  Bridge   rewrite").await;

    assert_eq!(
        memory
            .session_meta("session-1")
            .await
            .unwrap()
            .title
            .as_deref(),
        Some("Bridge rewrite")
    );
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == "Session titled: Bridge rewrite"
    ));
    assert!(op_rx.try_recv().is_err(), "the agent is not asked");

    app.conversation.transcript.pending_blocks.clear();
    handle_slash(&mut app, &op_tx, &pending_tx, "/title").await;
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }] if text == agent::present::TITLE_USAGE
    ));
    assert_eq!(
        memory
            .session_meta("session-1")
            .await
            .unwrap()
            .title
            .as_deref(),
        Some("Bridge rewrite")
    );
}

/// Before the first message is saved there is nothing to name, and the
/// notice says what to do.
#[tokio::test]
async fn title_before_anything_is_saved_says_to_send_a_message() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/title A name").await;

    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }] if text == agent::present::TITLE_NOTHING_SAVED
    ));
}

/// An app talking to session `current`, with saved sessions `(id, first
/// message)` in a file memory under `home`.
async fn app_with_sessions(
    home: &tempfile::TempDir,
    current: Option<&str>,
    saved: &[(&str, &str)],
) -> (App, Arc<capability_memory::FileMemory>) {
    use agent::capabilities_core::SessionMemory as _;
    let memory = Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    for (id, first) in saved {
        memory
            .save_transcript(id, &[agent::Message::user(*first)], "m", "/w")
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    let app = App::new_with_runtime_capabilities(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        current.map(str::to_string),
        vec![],
        Arc::from([]),
        crate::app::CapabilityHandles::new(
            capability_mcp::register(),
            memory.clone(),
            Arc::default(),
        ),
    );
    (app, memory)
}

fn sheet_ids(app: &App) -> Vec<String> {
    match &app.panel {
        panels::ActivePanel::Session(sheet) => sheet
            .session_ids()
            .into_iter()
            .map(str::to_string)
            .collect(),
        _ => panic!("the sessions sheet is not open"),
    }
}

/// `/archive` puts the session the TUI is in away and starts a new id, as
/// `/clear` does: the screen is cleared, the agent is reset, the session is
/// kept and marked, and `/resume` no longer lists it.
#[tokio::test]
async fn archive_puts_the_session_away_and_starts_a_new_one() {
    use agent::capabilities_core::SessionMemory as _;
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) =
        app_with_sessions(&home, Some("session-1"), &[("session-1", "fix the bridge")]).await;
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/archive").await;

    assert_eq!(action, SlashAction::ClearScreen);
    assert!(matches!(op_rx.try_recv().unwrap(), AgentOp::NewSession));
    assert!(
        app.session_id.is_none(),
        "a new id is reserved by the next message"
    );
    assert!(memory.session_meta("session-1").await.unwrap().archived);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }]
            if text == "Archived fix the bridge. Started a new conversation."
    ));

    app.conversation.transcript.pending_blocks.clear();
    handle_slash(&mut app, &op_tx, &pending_tx, "/resume").await;
    assert!(sheet_ids(&app).is_empty(), "left out of /resume");
}

/// While the session's turn runs, `/archive` says why and does nothing; a
/// session not saved yet is told to send a message first.
#[tokio::test]
async fn archive_is_refused_while_a_turn_runs_and_needs_a_saved_session() {
    use agent::capabilities_core::SessionMemory as _;
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) =
        app_with_sessions(&home, Some("session-1"), &[("session-1", "fix the bridge")]).await;
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    app.turn.is_streaming = true;
    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/archive").await;
    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if *text == agent::present::session_in_use("session-1")
    ));
    assert!(!memory.session_meta("session-1").await.unwrap().archived);
    assert!(op_rx.try_recv().is_err(), "no reset");
    assert_eq!(app.session_id.as_deref(), Some("session-1"));

    app.turn.is_streaming = false;
    app.conversation.transcript.pending_blocks.clear();
    app.session_id = None;
    handle_slash(&mut app, &op_tx, &pending_tx, "/archive").await;
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == agent::present::ARCHIVE_NOTHING_SAVED
    ));
}

/// `/resume` lists what is not archived; `/resume --archived` lists the
/// archived alone, in a sheet of their own.
#[tokio::test]
async fn resume_leaves_archived_sessions_out_and_archived_lists_them_alone() {
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) =
        app_with_sessions(&home, None, &[("kept", "kept"), ("away", "away")]).await;
    agent::sessions::archive(memory.as_ref(), "away", true, false).await;
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/resume").await;
    assert_eq!(sheet_ids(&app), ["kept"]);
    handle_slash(&mut app, &op_tx, &pending_tx, "/session list").await;
    assert_eq!(sheet_ids(&app), ["kept"]);

    handle_slash(&mut app, &op_tx, &pending_tx, "/resume --archived").await;
    assert_eq!(sheet_ids(&app), ["away"]);
    handle_slash(&mut app, &op_tx, &pending_tx, "/resume list --archived").await;
    assert_eq!(sheet_ids(&app), ["away"]);
}

/// `/resume` lists the pinned sessions first, in the order they were pinned,
/// however old; the `--archived` sheet is not touched by pins.
#[tokio::test]
async fn resume_lists_the_pinned_sessions_first_in_pin_order() {
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) = app_with_sessions(
        &home,
        None,
        &[("old", "old"), ("mid", "mid"), ("new", "new")],
    )
    .await;
    agent::sessions::pin(memory.as_ref(), "mid", true).await;
    agent::sessions::pin(memory.as_ref(), "old", true).await;
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/resume").await;
    assert_eq!(sheet_ids(&app), ["mid", "old", "new"]);
    handle_slash(&mut app, &op_tx, &pending_tx, "/resume list").await;
    assert_eq!(sheet_ids(&app), ["mid", "old", "new"]);

    handle_slash(&mut app, &op_tx, &pending_tx, "/resume --archived").await;
    assert!(sheet_ids(&app).is_empty());
}

/// The palette's recent sessions leave archived ones out: typing an
/// archived session's words finds nothing to load, a kept one's loads it.
#[tokio::test]
async fn the_palette_leaves_archived_sessions_out() {
    use crossterm::event::{KeyCode, KeyEvent};
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) =
        app_with_sessions(&home, None, &[("kept", "keptwords"), ("away", "awaywords")]).await;
    agent::sessions::archive(memory.as_ref(), "away", true, false).await;
    for (typed, loads) in [("awaywords", false), ("keptwords", true)] {
        session::open_palette(&mut app).await;
        let (mut cfg, mut global) = (
            app.settings.config.clone(),
            app.settings.global_config.clone(),
        );
        let writer = agent::config_writer::ConfigWriter::test_sink();
        for ch in typed.chars() {
            app.panel.handle_key(
                KeyEvent::from(KeyCode::Char(ch)),
                &mut cfg,
                &mut global,
                &writer,
            );
        }
        let action = app.panel.handle_key(
            KeyEvent::from(KeyCode::Enter),
            &mut cfg,
            &mut global,
            &writer,
        );
        assert_eq!(
            matches!(action, panels::PanelAction::LoadSession(_)),
            loads,
            "{typed}"
        );
    }
}

#[tokio::test]
async fn session_subcommands_are_case_insensitive_like_acp() {
    let home = tempfile::TempDir::new().unwrap();
    let mut app = App::new_with_runtime_capabilities(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
        Arc::from([]),
        crate::app::CapabilityHandles::new(
            capability_mcp::register(),
            Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf())),
            Arc::default(),
        ),
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/session LIST").await;

    assert!(matches!(app.panel, panels::ActivePanel::Session(_)));
}

#[tokio::test]
async fn mcp_slash_dispatch_opens_panel() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/mcp").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(
        app.panel.settings_tab(),
        Some(panels::SettingsTab::Integrations)
    ));
}

#[tokio::test]
async fn status_slash_dispatch_opens_result_panel() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("status-session".to_string());
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let responder = tokio::spawn(async move {
        let AgentOp::StatusSnapshot { session_id, reply } = op_rx.recv().await.unwrap() else {
            panic!("expected agent status snapshot request");
        };
        // The status names the TUI's conversation, so its rows are that
        // session's own (its reasoning effort among them).
        assert_eq!(session_id, "status-session");
        reply
            .send(agent::StatusReport {
                workspace: vec![agent::StatusRow {
                    field: "cwd".to_string(),
                    value: "workspace".to_string(),
                }],
                model: Vec::new(),
                limits: Vec::new(),
                openai: Vec::new(),
                capabilities: Vec::new(),
                checks: Vec::new(),
                warnings: Vec::new(),
            })
            .unwrap();
    });

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/status").await;
    responder.await.unwrap();

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::Status(_)));
    assert!(app.conversation.transcript.pending_blocks.is_empty());
}

#[tokio::test]
async fn unknown_slash_dispatch_is_an_error_row() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/wat").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::None));
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }]
            if text == "Unknown command: /wat. Type /keys to see every command."
    ));
}

#[tokio::test]
async fn exit_slash_returns_quit_action() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/exit").await;

    assert_eq!(action, SlashAction::Quit);
    assert!(op_rx.try_recv().is_err());
}

#[tokio::test]
async fn clear_slash_resets_view_and_requests_screen_clear() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        Some("session-1".to_string()),
        vec![],
    );
    app.conversation
        .transcript
        .pending_blocks
        .push(TurnBlock::UserBar {
            text: "old prompt".to_string(),
            verb_len: None,
        });
    app.push_transcript_cell(TurnBlock::System {
        text: "old transcript".to_string(),
    });
    app.conversation.transcript.active_block = Some(TurnBlock::Text {
        text: "streaming".to_string(),
    });
    app.conversation.last_pushed_was_blank = false;
    app.conversation.last_pushed_kind = Some(crate::turn::BlockKind::Text);
    app.conversation.transcript.last_response = "old response".to_string();
    app.turn.pending_user_msgs.push_back(PendingMsg {
        text: "queued".to_string(),
        images: Vec::new(),
    });
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/clear").await;

    assert_eq!(action, SlashAction::ClearScreen);
    assert!(matches!(op_rx.try_recv().unwrap(), AgentOp::NewSession));
    assert!(app.conversation.transcript.transcript_cells.is_empty());
    assert!(app.conversation.transcript.active_block.is_none());
    assert!(app.conversation.last_pushed_was_blank);
    assert!(app.conversation.last_pushed_kind.is_none());
    assert!(app.conversation.transcript.last_response.is_empty());
    assert!(app.turn.pending_user_msgs.is_empty());
    assert!(app.session_id.is_none());
    assert!(matches!(app.panel, panels::ActivePanel::None));
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == "Conversation cleared."
    ));
}

#[tokio::test]
async fn clear_slash_sends_one_atomic_reset_while_streaming() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        Some("old-session".to_string()),
        vec![],
    );
    app.start_stream();
    app.conversation.transcript.active_block = Some(TurnBlock::Text {
        text: "old answer".to_string(),
    });
    let (op_tx, mut op_rx) = mpsc::channel(2);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/clear").await;

    assert_eq!(action, SlashAction::ClearScreen);
    assert!(matches!(op_rx.try_recv().unwrap(), AgentOp::NewSession));
    assert!(op_rx.try_recv().is_err());
    assert!(app.turn.suppress_agent_events_until_session_cleared);
    assert!(app.turn.is_streaming);
    assert!(app.conversation.transcript.active_block.is_none());
    assert!(app.session_id.is_none());
}

#[tokio::test]
async fn clear_preserves_authoritative_model_reply_but_invalidates_session_reply() {
    let mut model_app = App::new(
        Some("openai:old".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let generation = model_app
        .begin_agent_reply(crate::app::PendingAgentReplyKind::ModelChange)
        .unwrap();
    let (op_tx, mut op_rx) = mpsc::channel(2);
    session::clear(&mut model_app, &op_tx).await;
    assert!(matches!(op_rx.try_recv(), Ok(AgentOp::NewSession)));
    assert!(model_app
        .pending_reply
        .pending
        .is_some_and(|pending| { pending.generation == generation && !pending.abandoned }));

    let mut session_app = App::new(
        Some("openai:old".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let generation = session_app
        .begin_agent_reply(crate::app::PendingAgentReplyKind::SessionLoad)
        .unwrap();
    session::clear(&mut session_app, &op_tx).await;
    assert!(session_app
        .pending_reply
        .pending
        .is_some_and(|pending| pending.generation == generation && pending.abandoned));
    assert_ne!(session_app.pending_reply.generation, generation);
}

/// A result is a notice (`→`), or an error (`✗`) when it failed: never a
/// tool row (§9.6, §9.9).
#[test]
fn results_are_notices_and_failures_are_errors() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );

    sys_msg(&mut app, "For reference.");
    outcome(&mut app, true, "Done.");
    outcome(&mut app, false, "Failed.");
    error_msg(&mut app, "Broken.");

    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [
            TurnBlock::System { text: a },
            TurnBlock::System { text: b },
            TurnBlock::Error { text: c },
            TurnBlock::Error { text: d },
        ] if a == "For reference." && b == "Done." && c == "Failed." && d == "Broken."
    ));
}

/// `/permissions <mode>` switches the session, mid-turn and with a prompt
/// on screen alike, and saves the default: the agent is asked, then handed
/// the saved config, and the waiting prompt stays.
#[tokio::test]
async fn permissions_change_the_session_and_save_the_default() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        7,
        "write",
        serde_json::json!({}),
    ));
    let (op_tx, mut op_rx) = mpsc::channel(4);

    permissions::mode(&mut app, &op_tx, "bypass").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "mode" && value == "bypass"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. }) if cfg.permission_mode().as_deref() == Some("bypass")
    ));
    assert_eq!(
        app.settings.config.permission_mode().as_deref(),
        Some("bypass")
    );
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some("bypass")
    );
    assert!(app.turn.approval_prompt.is_some(), "the prompt still waits");

    permissions::mode(&mut app, &op_tx, "auto").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { value, .. }) if value == "auto"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some("auto")
    );
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::System { text }) if text == "Saved as default: permission mode auto"
    ));
}

#[tokio::test]
async fn an_unknown_mode_lists_the_three_modes() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );

    let (op_tx, mut op_rx) = mpsc::channel(1);
    permissions::mode(&mut app, &op_tx, "cycle").await;
    assert!(op_rx.try_recv().is_err(), "nothing reaches the agent");

    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }]
            if text.contains("manual, auto, bypass") && !text.contains("bypass, cycle")
    ));
}

#[tokio::test]
async fn turn_driving_command_send_failure_finishes_with_error() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, op_rx) = mpsc::channel(1);
    drop(op_rx);

    apply_outcome(
        &mut app,
        &op_tx,
        "skill-test",
        SlashOutcome::Chat("use the skill".to_string()),
    )
    .await;

    assert!(!app.turn.is_streaming);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::Error { text }) if text.contains("agent is unavailable")
    ));
}

/// `/retry` asks the agent to run the conversation's last question again,
/// under the conversation's id, and starts the stream its turn fills. It
/// waits for a turn in flight, since it starts one.
#[tokio::test]
async fn retry_starts_a_turn_over_the_last_question() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("20260926-retry".to_string());
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/retry").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(app.turn.is_streaming, "the retried turn streams");
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::Retry { session_id }) if session_id == "20260926-retry"
    ));
    assert!(requires_idle(&app, "retry"));
    assert!(palette(&app).iter().any(|command| command.name == "retry"));

    // With the agent gone, the stream closes on an error row.
    let (op_tx, op_rx) = mpsc::channel(1);
    drop(op_rx);
    let mut app = App::new(
        None,
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    handle_slash(&mut app, &op_tx, &pending_tx, "/retry").await;
    assert!(!app.turn.is_streaming);
}

/// `/provider` and its alias `/providers` open Settings › Providers (§10), and
/// the palette finds each provider as a row of that tab.
#[tokio::test]
async fn provider_opens_the_providers_tab() {
    let mut cfg = agent::Config::default();
    crate::app::with_cloud_providers(&mut cfg);
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(cfg.clone()),
        Arc::new(cfg),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    for command in ["/provider", "/providers"] {
        app.panel = panels::ActivePanel::None;
        handle_slash(&mut app, &op_tx, &pending_tx, command).await;
        assert_eq!(
            app.panel.settings_tab(),
            Some(panels::SettingsTab::Providers),
            "{command}"
        );
        let ids: Vec<String> = app
            .panel
            .sheet()
            .unwrap()
            .rows()
            .iter()
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(ids, ["provider:anthropic", "provider:openai", "add"]);
    }
    assert!(is_builtin_verb("provider") && is_builtin_verb("providers"));
}

/// `/websearch` opens Settings › Integrations on the web search section
/// (§10): with no search plugin installed, on the one row that says so.
/// The old provider commands are gone.
#[tokio::test]
async fn websearch_opens_the_web_search_section() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    app.settings.capabilities.registry = Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ));
    handle_slash(&mut app, &op_tx, &pending_tx, "/websearch").await;
    assert_eq!(
        app.panel.settings_tab(),
        Some(panels::SettingsTab::Integrations)
    );
    let focused = app
        .panel
        .sheet()
        .and_then(|sheet| sheet.focused().map(|row| row.id.clone()));
    assert_eq!(focused.as_deref(), Some("web-search-none"));
    for provider in ["/ddg", "/duckduckgo", "/exa", "/tavily", "/langsearch"] {
        assert!(!is_builtin_verb(provider), "{provider}");
    }
}

#[tokio::test]
async fn skill_slash_invocation_dispatches_as_chat() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![
            SlashCommandSpec::new("manual-test", "Manual smoke-test skill")
                .input_hint("optional instructions"),
        ],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    assert!(is_known_verb(&app, "manual-test"));
    let responder = tokio::spawn(async move {
        match op_rx.recv().await.unwrap() {
            AgentOp::Slash {
                verb, arg, reply, ..
            } => {
                assert_eq!(verb, "manual-test");
                assert_eq!(arg, "check the support file");
                reply
                    .send(Ok(SlashOutcome::Chat(
                        "Use the `manual-test` skill with these arguments:\n\ncheck the support file"
                            .to_string(),
                    )))
                    .unwrap();
            }
            other => panic!("expected agent slash dispatch, got {other:?}"),
        }
        match op_rx.recv().await.unwrap() {
            AgentOp::SlashCommands { reply, .. } => {
                reply.send(Vec::new()).unwrap();
            }
            other => panic!("expected command catalog refresh, got {other:?}"),
        }
        // The skill's turn is the conversation's first: its id comes first.
        match op_rx.recv().await.unwrap() {
            AgentOp::ReserveSessionId { reply, .. } => {
                reply.send(Ok("session-1".to_string())).unwrap();
            }
            other => panic!("expected a session reservation, got {other:?}"),
        }
        op_rx.recv().await.unwrap()
    });

    handle_slash(
        &mut app,
        &op_tx,
        &pending_tx,
        "/manual-test check the support file",
    )
    .await;

    match responder.await.unwrap() {
        AgentOp::Chat { text, images, .. } => {
            assert!(images.is_empty());
            assert!(text.contains("Use the `manual-test` skill"));
            assert!(text.contains("check the support file"));
        }
        other => panic!("expected skill slash to dispatch chat, got {other:?}"),
    }
    assert!(app.turn.is_streaming);
}

#[test]
fn skill_slash_commands_appear_in_palette_when_capability_active() {
    let workspace = tempfile::tempdir().unwrap();
    write_project_skill(workspace.path(), "manual-test", "Manual smoke-test skill");
    let workspace_dirs = vec![workspace.path().to_path_buf()];
    let app = App::new_with_workspace_dirs(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        skills_slash_commands(&workspace_dirs),
        Arc::from(workspace_dirs),
    );

    let matches = palette(&app);
    assert!(matches
        .iter()
        .any(|cmd| { cmd.name == "manual-test" && cmd.desc == "Manual smoke-test skill" }));
}

#[test]
fn skill_slash_commands_are_disabled_with_capability() {
    let workspace = tempfile::tempdir().unwrap();
    write_project_skill(workspace.path(), "manual-test", "Manual smoke-test skill");
    let app = App::new_with_workspace_dirs(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
        Arc::from(vec![workspace.path().to_path_buf()]),
    );

    assert!(!is_known_verb(&app, "manual-test"));
    assert!(!palette(&app).iter().any(|cmd| cmd.name == "manual-test"));
}

#[tokio::test]
async fn skills_subcommands_open_panel_without_mutating_config() {
    let mut merged = agent::Config {
        model: Some("openai:project".parse().unwrap()),
        ..agent::Config::default()
    };
    merged
        .providers
        .entry(agent::ProviderName::openai())
        .or_default()
        .base_url = Some("http://project-only.invalid/v1".to_string());
    let global = agent::Config::default();
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(merged),
        Arc::new(global),
        None,
        Vec::new(),
    );

    skills::open(&mut app, "");

    assert!(matches!(app.panel, panels::ActivePanel::Skills(_)));
    assert!(app.settings.global_config.skills_trusted_pins().is_empty());
    assert!(app.conversation.transcript.pending_blocks.is_empty());
}

#[test]
fn copy_hands_the_clipboard_a_scrubbed_last_response() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    // A pasted shell line must not carry the escape sequence the TUI never
    // showed, nor a bidi override that reverses what the user reads.
    let transcript = &mut app.conversation.transcript;
    transcript.begin(Some(agent::turn::UserMessage {
        text: "the command?".to_string(),
        verb_len: None,
    }));
    transcript.apply(&agent::AgentEvent::TextDelta {
        data: "echo hi\x1b]0;pwned\x07\n\u{202e}rm -rf /".to_string(),
    });
    transcript.apply(&agent::AgentEvent::TurnIdle);
    match agent::commands::plan::copy("", &app.conversation.transcript) {
        agent::commands::plan::CopyAsk::Text { text, .. } => {
            assert_eq!(text, "echo hi]0;pwned\nrm -rf /");
        }
        other => panic!("expected text to copy, got {other:?}"),
    }
}

/// `/skills` runs the builtin even when the skills capability offers an
/// agent command of the same name and an argument follows: the sheet opens
/// at once and nothing waits on the agent (§10).
#[tokio::test]
async fn skills_with_an_argument_opens_the_sheet_and_asks_the_agent_nothing() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![SlashCommandSpec::new(
            "skills",
            "List or reload Agent Skills",
        )],
    );
    app.start_stream();
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    handle_slash(&mut app, &op_tx, &pending_tx, "/skills reload").await;
    assert!(matches!(app.panel, panels::ActivePanel::Skills(_)));
    assert!(op_rx.try_recv().is_err(), "no op is sent to the agent");
}

/// An app on the `openai` provider, whose config names an engine (a
/// thinking switch is recorded for it, or not) and declares the effort levels
/// lulu can then back (#356: it offers and sends none it cannot back).
fn thinking_app(engine: Option<agent::model::Engine>) -> App {
    thinking_app_declaring(engine, Some(["none", "low", "medium", "high", "xhigh"]))
}

/// [`thinking_app`] with `levels` declared under the provider (`None`: none).
fn thinking_app_declaring(engine: Option<agent::model::Engine>, levels: Option<[&str; 5]>) -> App {
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        agent::ProviderName::openai(),
        agent::ProviderConfig {
            engine: engine.map(agent::model::EngineChoice::Named),
            effort_levels: levels.map(|levels| levels.map(String::from).to_vec()),
            ..Default::default()
        },
    );
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(cfg.clone()),
        Arc::new(cfg),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app
}

/// The notices and errors the transcript holds, in order.
fn system_rows(app: &App) -> Vec<String> {
    app.conversation
        .transcript
        .pending_blocks
        .iter()
        .filter_map(|block| match block {
            TurnBlock::System { text } | TurnBlock::Error { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// `/thinking on|off` turns the session's thinking on or off where the
/// engine has a switch: the agent is asked at once, the effort level is not
/// touched, and the status row follows what the agent confirms in the words
/// every frontend uses.
#[tokio::test]
async fn thinking_turns_off_and_on_apart_from_the_effort() {
    let mut app = thinking_app(Some(agent::model::Engine::LlamaCpp));
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    assert_eq!(app.reasoning_words(), "Thinking: on · Effort: low");

    handle_slash(&mut app, &op_tx, &pending_tx, "/thinking OFF").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "thinking" && value == "off"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    assert!(
        op_rx.try_recv().is_err(),
        "the effort is not asked to change"
    );
    app.session_setting_changed("s-1", "thinking", "off");
    assert_eq!(app.reasoning_words(), "Thinking: off");
    assert_eq!(app.effort_level(), "low", "the level is kept");
    assert_eq!(
        system_rows(&app),
        ["Saved as default: thinking off for openai".to_string()]
    );

    // `/effort <level>` while thinking is off is accepted, and shown again
    // once thinking is on.
    handle_slash(&mut app, &op_tx, &pending_tx, "/effort high").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "effort" && value == "high"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    app.session_setting_changed("s-1", "effort", "high");
    assert_eq!(app.reasoning_words(), "Thinking: off");
    assert_eq!(
        system_rows(&app).last().map(String::as_str),
        Some("Saved as default: effort high for openai; it applies when thinking is on")
    );
    handle_slash(&mut app, &op_tx, &pending_tx, "/thinking on").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "thinking" && value == "on"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    app.session_setting_changed("s-1", "thinking", "on");
    assert_eq!(app.reasoning_words(), "Thinking: on · Effort: high");

    // A word that is neither state is refused before anything is sent.
    handle_slash(&mut app, &op_tx, &pending_tx, "/thinking maybe").await;
    assert!(op_rx.try_recv().is_err());
    assert!(system_rows(&app)
        .last()
        .is_some_and(|row| row.contains("Unknown thinking 'maybe'")));
}

/// `/thinking off` saves the state for the provider, beside its effort,
/// without touching the saved effort.
#[tokio::test]
async fn thinking_saves_and_leaves_the_saved_effort() {
    let mut app = thinking_app(Some(agent::model::Engine::LlamaCpp));
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    handle_slash(&mut app, &op_tx, &pending_tx, "/effort high").await;
    handle_slash(&mut app, &op_tx, &pending_tx, "/thinking off").await;
    let provider = agent::ProviderName::openai();
    assert_eq!(app.settings.config.thinking(&provider), "off");
    assert_eq!(app.settings.config.effort(&provider), "high");
    assert!(system_rows(&app)
        .iter()
        .any(|row| row == "Saved as default: thinking off for openai"));
    let mut sent = Vec::new();
    while let Ok(op) = op_rx.try_recv() {
        sent.push(op);
    }
    assert!(sent
        .iter()
        .any(|op| matches!(op, AgentOp::RefreshConfig { .. })));
}

/// Where the engine records no thinking switch, `/thinking` says so for
/// either state, and the status row shows only the effort.
#[tokio::test]
async fn thinking_reports_that_an_engine_has_no_switch() {
    let mut app = thinking_app(None);
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    for command in ["/thinking off", "/thinking on", "/thinking off"] {
        handle_slash(&mut app, &op_tx, &pending_tx, command).await;
    }
    assert!(op_rx.try_recv().is_err(), "nothing is sent");
    assert_eq!(
        system_rows(&app),
        vec![agent::present::THINKING_UNSUPPORTED.to_string(); 3]
    );
    assert_eq!(app.reasoning_words(), "Effort: low");
    assert_eq!(
        app.settings.config.thinking(&agent::ProviderName::openai()),
        agent::config::DEFAULT_THINKING,
        "nothing is saved"
    );
}

/// #356: an engine that ignores the effort hint (oMLX, measured) has no effort
/// to show or set: its words are only the thinking switch, `/effort <level>`
/// says why and sends nothing, and the settings tab's levels are a locked row.
#[tokio::test]
async fn an_engine_that_ignores_effort_has_no_effort_to_set() {
    for engine in [agent::model::Engine::Omlx, agent::model::Engine::MlxLm] {
        an_engine_that_ignores_effort_has_none_to_set(engine).await;
    }
}

async fn an_engine_that_ignores_effort_has_none_to_set(engine: agent::model::Engine) {
    let mut app = thinking_app(Some(engine));
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    assert_eq!(app.reasoning_words(), "Thinking: on", "{engine}");
    assert_eq!(
        app.settings_context().effort_unavailable,
        Some(agent::EffortUnavailable::Unsupported)
    );
    assert!(app.settings_context().effort_levels.is_empty());

    handle_slash(&mut app, &op_tx, &pending_tx, "/effort high").await;
    assert!(op_rx.try_recv().is_err(), "no level is sent");
    assert_eq!(
        system_rows(&app).last().map(String::as_str),
        Some(agent::present::EFFORT_IGNORED)
    );

    // Thinking still works there.
    handle_slash(&mut app, &op_tx, &pending_tx, "/thinking off").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "thinking" && value == "off"
    ));
}

/// An engine that reads effort keeps its levels in the context.
#[test]
fn an_engine_that_reads_effort_offers_its_levels() {
    let app = thinking_app(Some(agent::model::Engine::LlamaCpp));
    assert_eq!(app.settings_context().effort_unavailable, None);
    assert!(!app.settings_context().effort_levels.is_empty());
}

/// An app on an `openai` provider at `endpoint` whose model list published
/// `levels` for model `id` (seeded in place of the background read).
fn listed_app(endpoint: &str, id: &str, levels: Vec<&'static str>) -> App {
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        agent::ProviderName::openai(),
        agent::ProviderConfig {
            base_url: Some(endpoint.to_string()),
            ..Default::default()
        },
    );
    // The key is the endpoint the provider resolves to (`OpenAI` gets its `/v1`).
    agent::providers::engine::seed_listed_effort_levels(
        agent::BackendProtocol::OpenAi,
        &agent::providers::resolver::resolved_base_url(&agent::ProviderName::openai(), &cfg),
        id,
        levels,
    );
    let mut app = App::new(
        Some(format!("openai:{id}").parse().unwrap()),
        Arc::new(cfg.clone()),
        Arc::new(cfg),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app
}

/// #356, line 2: the levels offered are the model's published ones, `/effort`
/// refuses the others naming the ones it has, and a level kept from another
/// model of the provider shows as the nearest the model takes (the level the
/// request sends), not as itself.
#[tokio::test]
async fn the_effort_levels_are_the_models_published_ones() {
    let mut app = listed_app(
        "http://127.0.0.1:9/tui-effort-listed",
        "alpha",
        vec!["low", "medium", "xhigh"],
    );
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let context = app.settings_context();
    assert_eq!(context.effort_levels, ["low", "medium", "xhigh"]);
    assert_eq!(context.effort_unavailable, None);

    handle_slash(&mut app, &op_tx, &pending_tx, "/effort max").await;
    assert!(
        op_rx.try_recv().is_err(),
        "a level the model lacks is not sent"
    );
    let refusal = system_rows(&app).last().cloned().unwrap_or_default();
    assert!(
        refusal.contains("low, medium, xhigh") && !refusal.contains("none"),
        "{refusal}"
    );

    // `high` kept from another model: shown as the level the request sends.
    app.session_setting_changed("s-1", "effort", "high");
    assert_eq!(app.effort_level(), "medium");
    assert!(app.reasoning_words().contains("Effort: medium"));

    handle_slash(&mut app, &op_tx, &pending_tx, "/effort xhigh").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "effort" && value == "xhigh"
    ));
}

/// A model whose list says it takes no effort is "unavailable", said as such
/// (not "no model"), and nothing is sent.
#[tokio::test]
async fn a_model_whose_list_says_it_takes_no_effort_has_none_to_set() {
    let mut app = listed_app("http://127.0.0.1:9/tui-effort-none", "plain", Vec::new());
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let context = app.settings_context();
    assert!(context.effort_levels.is_empty());
    assert_eq!(
        context.effort_unavailable,
        Some(agent::EffortUnavailable::Unsupported)
    );

    handle_slash(&mut app, &op_tx, &pending_tx, "/effort high").await;
    assert!(op_rx.try_recv().is_err());
    assert_eq!(
        system_rows(&app).last().map(String::as_str),
        Some(agent::present::EFFORT_IGNORED)
    );
}

/// #356, line 4: an engine that reads the hint but whose levels lulu cannot
/// tell (nothing published, nothing declared) offers no effort and says how to
/// get one; declaring levels under the provider turns it on.
#[tokio::test]
async fn an_undeclared_engine_offers_no_effort_until_the_person_declares_levels() {
    let mut app = thinking_app_declaring(Some(agent::model::Engine::LlamaCpp), None);
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let context = app.settings_context();
    assert!(context.effort_levels.is_empty());
    assert_eq!(
        context.effort_unavailable,
        Some(agent::EffortUnavailable::Unknown)
    );
    assert_eq!(app.reasoning_words(), "Thinking: on");

    handle_slash(&mut app, &op_tx, &pending_tx, "/effort high").await;
    assert!(op_rx.try_recv().is_err(), "nothing is sent");
    assert_eq!(
        system_rows(&app).last().map(String::as_str),
        Some(agent::present::EFFORT_UNKNOWN)
    );

    let declared = thinking_app(Some(agent::model::Engine::LlamaCpp));
    let context = declared.settings_context();
    assert_eq!(
        context.effort_levels,
        ["none", "low", "medium", "high", "xhigh"]
    );
    assert_eq!(context.effort_unavailable, None);
}

/// A skill's arguments get their pastes back; the verb is what was typed, so a
/// paste can never be the command (§9.1).
#[tokio::test]
async fn an_agent_command_gets_its_arguments_expanded() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![SlashCommandSpec::new(
            "manual-test",
            "Manual smoke-test skill",
        )],
    );
    let pasted: String = (1..=9)
        .map(|n| format!("step {n}\n"))
        .collect::<Vec<_>>()
        .concat();
    app.paste_into_input(&pasted);
    let typed = format!("/manual-test follow {}", app.composer.input_buf);
    app.composer.input_buf.clear();
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let expected = format!("follow {pasted}");
    let responder = tokio::spawn(async move {
        match op_rx.recv().await.unwrap() {
            AgentOp::Slash { arg, reply, .. } => {
                assert_eq!(arg, expected.trim_end());
                reply.send(Err("no".to_string())).unwrap();
            }
            other => panic!("expected agent slash dispatch, got {other:?}"),
        }
    });
    handle_slash(&mut app, &op_tx, &pending_tx, &typed).await;
    responder.await.unwrap();
}

/// A chip glued to the verb is no command: the verb is split from the typed
/// text, so the paste is never dispatched (§9.1), with or without a space.
#[tokio::test]
async fn a_chip_glued_to_the_verb_is_an_unknown_command() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
    );
    app.paste_into_input(&"quit\n".repeat(9));
    let chip = app.composer.input_buf.clone();
    app.composer.input_buf.clear();
    for typed in [format!("/compact{chip}"), format!("/aside{chip}")] {
        let (op_tx, mut op_rx) = mpsc::channel(1);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let action = handle_slash(&mut app, &op_tx, &pending_tx, &typed).await;
        assert!(matches!(action, SlashAction::Continue), "{typed}");
        assert!(!app.aside.is_open(), "{typed}: no card");
        drop(op_tx);
        assert!(op_rx.recv().await.is_none(), "{typed}: nothing sent");
        assert!(
            app.conversation
                .transcript
                .pending_blocks
                .iter()
                .any(|block| matches!(
                    block,
                    TurnBlock::Error { text, .. } if text.starts_with("Unknown command")
                )),
            "{typed}: {:?}",
            app.conversation.transcript.pending_blocks
        );
    }
}

fn git_in(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=T"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// Save a one-message session that ran in `cwd`.
async fn save_in(memory: &capability_memory::FileMemory, id: &str, cwd: &std::path::Path) {
    use agent::capabilities_core::SessionMemory as _;
    memory
        .save_transcript(
            id,
            &[agent::Message::user("work")],
            "m",
            &cwd.to_string_lossy(),
        )
        .await
        .unwrap();
}

fn said(app: &App) -> Vec<String> {
    app.conversation
        .transcript
        .pending_blocks
        .iter()
        .filter_map(|block| match block {
            TurnBlock::System { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Deleting a session that ran in a worktree of its own takes the worktree with
/// it by the rule every frontend shares: a clean one goes unasked (the branch
/// stays); one with files not committed asks in the card's words, `enter`
/// deletes it and `esc` keeps it; one another saved session works in stays,
/// and says so.
#[tokio::test]
async fn deleting_a_session_in_a_worktree_follows_the_one_rule() {
    use agent::capabilities_core::SessionMemory as _;
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) = app_with_sessions(&home, None, &[]).await;
    let (op_tx, _op_rx) = mpsc::channel(4);
    let repo = tempfile::tempdir().unwrap();
    git_in(repo.path(), &["init", "-q", "-b", "main"]);
    git_in(repo.path(), &["commit", "-q", "--allow-empty", "-m", "one"]);

    // Clean: removed without a word, the branch kept.
    let clean = agent::worktree::add(repo.path(), "clean000").unwrap();
    save_in(&memory, "s-clean", &clean.folder).await;
    delete_session(&mut app, &op_tx, "s-clean").await;
    assert!(!clean.folder.exists());
    assert!(app.confirmation.is_none());
    assert_eq!(said(&app), ["Session deleted: s-clean"]);
    let branches = std::process::Command::new("git")
        .current_dir(repo.path())
        .args(["branch", "--list", "lulu/clean000"])
        .output()
        .unwrap();
    assert!(!branches.stdout.is_empty(), "the branch is kept");

    // Files not committed: asked, in the card's words.
    app.conversation.transcript.pending_blocks.clear();
    let dirty = agent::worktree::add(repo.path(), "dirty000").unwrap();
    std::fs::write(dirty.folder.join("new.txt"), "x").unwrap();
    save_in(&memory, "s-dirty", &dirty.folder).await;
    delete_session(&mut app, &op_tx, "s-dirty").await;
    let asked = app.confirmation.clone().expect("a question");
    assert_eq!(asked.question, "Delete the worktree of s-dirty?");
    assert_eq!(
        asked.detail,
        "Uncommitted: new.txt. Remove deletes them; the branch is kept."
    );
    assert!(dirty.folder.exists(), "nothing happens until you answer");
    let crate::app::question::Confirmed::RemoveWorktree { workspace, name } = asked.action else {
        panic!("the worktree is what is asked about");
    };
    remove_worktree(&mut app, workspace, name).await;
    assert!(!dirty.folder.exists());
    assert!(said(&app)
        .iter()
        .any(|line| line == "Removed the worktree; lulu/dirty000 is kept."));

    // Another saved session works in it: it stays, and says so.
    app.conversation.transcript.pending_blocks.clear();
    app.confirmation = None;
    let shared = agent::worktree::add(repo.path(), "shared00").unwrap();
    save_in(&memory, "s-one", &shared.folder).await;
    save_in(&memory, "s-two", &shared.folder).await;
    delete_session(&mut app, &op_tx, "s-one").await;
    assert!(shared.folder.exists());
    assert!(said(&app)
        .iter()
        .any(|line| line == agent::present::WORKTREE_IN_USE));
    assert!(memory.session_meta("s-two").await.is_some());
}

/// `/skills remove <name>` asks first for a skill in lulu's own folder, and a
/// skill in another agent's folder is refused before any question; `/skills
/// off <name>` writes the switch and says so once the agent reloads.
#[tokio::test]
async fn skills_remove_asks_first_and_never_for_another_agents_skill() {
    let workspace = tempfile::tempdir().unwrap();
    write_project_skill(workspace.path(), "theirs", "Theirs");
    let mine = workspace.path().join(".lulu/skills/mine");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(
        mine.join("SKILL.md"),
        "---\nname: mine\ndescription: Mine\n---\nBody\n",
    )
    .unwrap();
    let workspace_dirs = vec![workspace.path().to_path_buf()];
    let mut app = App::new_with_workspace_dirs(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
        Arc::from(workspace_dirs),
    );
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    skills::skills(&mut app, &op_tx, &pending_tx, "remove theirs").await;
    assert!(app.confirmation.is_none(), "refused, not asked");
    assert!(said(&app).is_empty());
    assert!(workspace.path().join(".agents/skills/theirs").exists());

    skills::skills(&mut app, &op_tx, &pending_tx, "remove mine").await;
    let asked = app.confirmation.clone().expect("a question");
    assert_eq!(asked.question, "Remove skill mine? Its folder is deleted.");
    assert_eq!(asked.detail, ".lulu/skills");
    assert!(mine.exists(), "nothing happens until you answer");
    let crate::app::question::Confirmed::RemoveSkill(removal) = asked.action else {
        panic!("the question removes a skill");
    };
    assert_eq!(removal.dir, mine, "the skill asked about, by its folder");
    skills::remove(&mut app, &op_tx, &pending_tx, &removal).await;
    assert!(!mine.exists());

    skills::skills(&mut app, &op_tx, &pending_tx, "off theirs").await;
    let theirs = workspace.path().join(".agents/skills/theirs");
    assert!(app
        .settings
        .config
        .skills_off()
        .contains(&theirs.display().to_string()));
}

/// `/skills folder add <path>` writes the folder to the config and reloads
/// the agent from it, saying the capability's words once it has; a form the
/// capability refuses writes nothing, sends nothing and says why as an error.
#[tokio::test]
async fn skills_folder_forms_save_and_reload_or_refuse_in_words() {
    let workspace = tempfile::tempdir().unwrap();
    let workspace_dirs = vec![workspace.path().to_path_buf()];
    let mut app = App::new_with_workspace_dirs(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
        Arc::from(workspace_dirs),
    );
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let errors = |app: &App| -> Vec<String> {
        app.conversation
            .transcript
            .pending_blocks
            .iter()
            .filter_map(|block| match block {
                TurnBlock::Error { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    };

    // Save: the config holds the folder, and the agent is handed it.
    skills::skills(&mut app, &op_tx, &pending_tx, "folder add ./tools/").await;
    let kept = |app: &App| -> Vec<(String, bool)> {
        app.settings
            .config
            .skills_folders()
            .into_iter()
            .map(|folder| (folder.path, folder.on))
            .collect()
    };
    assert_eq!(kept(&app), [("tools".to_string(), true)]);
    let Ok(AgentOp::ReloadConfig { cfg, .. }) = op_rx.try_recv() else {
        panic!("the agent reloads from the saved config");
    };
    assert_eq!(cfg.skills_folders().len(), 1);
    assert!(errors(&app).is_empty());

    // Refuse: nothing is written or sent, and the capability says why.
    for (form, words) in [
        ("folder add ../x", "`..` is not allowed"),
        ("folder add tools", "listed already"),
        (
            "folder remove .agents/skills",
            "turn it off with /skills folder off",
        ),
        ("folder on nowhere/else", "not a listed skills folder"),
        ("folder add", "Usage: /skills"),
    ] {
        skills::skills(&mut app, &op_tx, &pending_tx, form).await;
        let said = errors(&app).pop().unwrap_or_default();
        assert!(said.contains(words), "{form}: {said}");
        assert_eq!(kept(&app), [("tools".to_string(), true)], "{form}");
        assert!(op_rx.try_recv().is_err(), "{form} sends nothing");
    }
}

/// `/plugins` is a catalog command like `/skills`: it wins over the plugins
/// capability's agent command of the same name, is listed once, and its forms
/// are the plugins capability's (`capability_plugins::ops`).
#[test]
fn plugins_is_a_catalog_command_that_never_waits() {
    let plugins = COMMANDS
        .iter()
        .find(|command| command.name == "plugins")
        .expect("/plugins is a builtin");
    assert!(plugins.handler == catalog::BuiltinHandler::Plugins);
    let app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![SlashCommandSpec::new("plugins", "List plugins")],
    );
    assert!(is_builtin_verb("plugins"));
    assert!(!catalog::is_agent_verb(&app, "plugins"), "the builtin wins");
    assert!(!requires_idle(&app, "plugins"));
    let listed: Vec<Cmd> = palette(&app)
        .into_iter()
        .filter(|command| command.name == "plugins")
        .collect();
    assert_eq!(listed.len(), 1, "listed once");
    assert!(
        listed[0].usage.contains("remove <name>"),
        "{}",
        listed[0].usage
    );
}

/// `/plugins trust`, `off` and `remove` write the config through the TUI's
/// writer and say so once the agent reloads; `remove` asks first, and a
/// yes removes the folder the question named.
#[tokio::test]
async fn plugins_forms_write_the_config_and_remove_asks_first() {
    use lulu_sdk::capabilities::plugins::PluginsConfigExt as _;

    let workspace = tempfile::tempdir().unwrap();
    let plugin = workspace.path().join(".lulu/plugins/cli-proj");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(
        plugin.join("plugin.json"),
        r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"cli-proj"}"#,
    )
    .unwrap();
    let workspace_dirs = vec![workspace.path().to_path_buf()];
    let mut app = App::new_with_workspace_dirs(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
        Arc::from(workspace_dirs),
    );
    let (op_tx, _op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    plugins::plugins(&mut app, &op_tx, &pending_tx, "trust cli-proj").await;
    let pins = app.settings.config.plugins_trusted_pins();
    assert_eq!(
        pins.keys().collect::<Vec<_>>(),
        [&format!("{}:cli-proj", workspace.path().display())]
    );

    plugins::plugins(&mut app, &op_tx, &pending_tx, "off cli-proj").await;
    assert_eq!(
        app.settings.config.plugins_off(),
        [plugin.display().to_string()].into()
    );

    plugins::plugins(&mut app, &op_tx, &pending_tx, "remove missing").await;
    assert!(
        app.confirmation.is_none(),
        "an unknown name is refused, not asked"
    );

    plugins::plugins(&mut app, &op_tx, &pending_tx, "remove cli-proj").await;
    let asked = app.confirmation.clone().expect("a question");
    assert!(
        asked.question.starts_with("Remove plugin cli-proj?"),
        "{}",
        asked.question
    );
    assert_eq!(asked.detail, ".lulu/plugins");
    assert!(plugin.exists(), "nothing happens until you answer");
    let crate::app::question::Confirmed::RemovePlugin(removal) = asked.action else {
        panic!("the question removes a plugin");
    };
    assert_eq!(removal.dir, plugin, "the plugin asked about, by its folder");
    plugins::remove(&mut app, &op_tx, &pending_tx, &removal).await;
    assert!(!plugin.exists());
    assert!(app.settings.config.plugins_off().is_empty());
    assert!(app.settings.config.plugins_trusted_pins().is_empty());
}
