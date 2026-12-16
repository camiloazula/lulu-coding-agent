//! Slash tests of the command catalog: known verbs, aliases, scopes and how a line is parsed.

use super::*;

#[test]
fn every_builtin_palette_command_is_known() {
    for command in COMMANDS {
        assert!(
            is_builtin_verb(command.name),
            "palette verb /{} not recognized",
            command.name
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
    assert_eq!(skills.builtin, agent::Builtin::Skills);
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
    // `run_slash` lowercases the verb, so detection must too.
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
    // `submit_input` passes only the first whitespace-delimited word.
    assert!(is_builtin_verb("session")); // verb extracted upstream
    assert!(is_builtin_verb("model"));
}
