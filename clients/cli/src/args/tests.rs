//! The command line: the flags, the subcommands' options and the help.

use super::*;

/// `-m` takes a configured provider's name, spaces included (the shell
/// delivers `"Work OpenAI:gpt-5.5"` as one argument), and ids keep their
/// own colons.
#[test]
fn the_model_flag_accepts_a_provider_name_with_spaces() {
    let cli = Cli::try_parse_from(["lulu", "-m", "Work OpenAI:gpt-5.5"]).unwrap();
    let model = cli.model.expect("a model");
    assert_eq!(model.provider.as_str(), "Work OpenAI");
    assert_eq!(model.id, "gpt-5.5");
    let ollama = parse_model_id("Local Ollama:qwen2.5-coder:14b").unwrap();
    assert_eq!(ollama.id, "qwen2.5-coder:14b");
    let error = parse_model_id("bad/name:m").unwrap_err().to_string();
    assert!(error.contains("bad/name"), "{error}");
}

#[test]
fn worktree_starts_a_session_and_goes_with_no_subcommand_or_saved_session() {
    let plain = Cli::try_parse_validated_from(["lulu", "--worktree"]).expect("a start");
    assert!(plain.worktree);
    assert!(
        !Cli::try_parse_validated_from(["lulu"])
            .expect("a start")
            .worktree
    );
    let one_shot = Cli::try_parse_validated_from(["lulu", "--worktree", "-1", "hi"])
        .expect("a one-shot in a worktree");
    assert!(one_shot.worktree && one_shot.one_shot.is_some());
    for bad in [
        vec!["lulu", "--worktree", "acp"],
        vec!["lulu", "--worktree", "engine", "check"],
        vec!["lulu", "--worktree", "--session", "abc"],
    ] {
        assert!(
            Cli::try_parse_validated_from(bad.clone()).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn model_accepts_supported_ids_in_both_positions() {
    // A bare name is REJECTED now — it used to silently mean Anthropic.
    assert!(Cli::try_parse_validated_from(["lulu", "--model", "claude-local"]).is_err());

    let acp = Cli::try_parse_validated_from(["lulu", "acp", "--model", "openai:gpt-5"])
        .expect("the global model option works after the ACP subcommand");
    assert_eq!(acp.model, Some("openai:gpt-5".parse().unwrap()));
    assert!(matches!(acp.command, Some(Command::Acp)));
}

#[test]
fn model_rejects_an_invalid_provider_name_and_an_empty_id() {
    // Any valid name is a provider (it is resolved against the config when
    // the model is used), so `groq:llama` parses.
    assert!(Cli::try_parse_validated_from(["lulu", "--model", "groq:llama"]).is_ok());
    for model in ["bad/name:llama", "openai:", "model with spaces"] {
        let error = Cli::try_parse_validated_from(["lulu", "--model", model])
            .expect_err("invalid model syntax must fail during CLI parsing");
        assert_eq!(error.kind(), ErrorKind::ValueValidation);
        assert_eq!(error.exit_code(), 2);
    }
}

#[test]
fn acp_rejects_one_shot_and_session_modes() {
    for args in [
        vec!["lulu", "--one-shot", "hello", "acp"],
        vec!["lulu", "--session", "saved-id", "acp"],
    ] {
        let error = Cli::try_parse_validated_from(args)
            .expect_err("ACP must not silently override another launch mode");
        assert_eq!(error.kind(), ErrorKind::ArgumentConflict);
        assert_eq!(error.exit_code(), 2);
        assert!(error.to_string().contains("cannot be used with"));
    }
}

#[test]
fn permission_mode_parses_every_mode_and_needs_one_shot() {
    for mode in capability_permission::Mode::ALL {
        let cli = Cli::try_parse_validated_from([
            "lulu",
            "--permission-mode",
            mode.as_str(),
            "-1",
            "hello",
        ])
        .expect("every permission mode parses with --one-shot");
        assert_eq!(cli.permission_mode, Some(mode));
    }

    let unknown = Cli::try_parse_validated_from(["lulu", "--permission-mode", "yolo", "-1", "x"])
        .expect_err("an unknown mode is rejected");
    assert_eq!(unknown.kind(), ErrorKind::ValueValidation);
    assert!(unknown.to_string().contains("manual, auto, bypass"));

    let alone = Cli::try_parse_validated_from(["lulu", "--permission-mode", "manual"])
        .expect_err("the flag only applies to a one-shot run");
    assert_eq!(alone.kind(), ErrorKind::MissingRequiredArgument);
}

#[test]
fn one_shot_accepts_a_hyphen_leading_prompt() {
    let cli = Cli::try_parse_validated_from(["lulu", "--one-shot", "--summarize"])
        .expect("prompt text beginning with a hyphen is data, not another option");
    assert_eq!(cli.one_shot.as_deref(), Some("--summarize"));
}

/// `lulu engine check` takes the global `-m` for its model, its own
/// `--base-url`, `--record` and `--efforts` (off unless asked).
#[test]
fn engine_check_parses_its_options_and_the_global_model() {
    let cli = Cli::try_parse_validated_from([
        "lulu",
        "-m",
        "openai:qwen3",
        "engine",
        "check",
        "--base-url",
        "http://127.0.0.1:8080/v1",
        "--record",
        "fixtures",
        "--efforts",
    ])
    .expect("a full engine check");
    assert_eq!(cli.model.map(|model| model.id), Some("qwen3".to_string()));
    let Some(Command::Engine(EngineCommand::Check {
        base_url,
        record,
        efforts,
    })) = cli.command
    else {
        panic!("the engine check command");
    };
    assert_eq!(base_url.as_deref(), Some("http://127.0.0.1:8080/v1"));
    assert_eq!(record, Some(std::path::PathBuf::from("fixtures")));
    assert!(efforts);
    let plain = Cli::try_parse_validated_from(["lulu", "engine", "check"]).expect("a check");
    let Some(Command::Engine(EngineCommand::Check { efforts, .. })) = plain.command else {
        panic!("the engine check command");
    };
    assert!(!efforts, "the sweep costs tokens: only when asked");
    assert!(Cli::try_parse_validated_from(["lulu", "--session", "s", "engine", "check"]).is_err());
}

/// `lulu keys forget` takes its own `--service`, `--yes` and the providers
/// as typed names; `--home` is the global option; a session or a one-shot
/// prompt does not mix with it.
#[test]
fn keys_forget_parses_its_options_and_provider_names() {
    let cli = Cli::try_parse_validated_from([
        "lulu",
        "--home",
        "/sandbox",
        "keys",
        "forget",
        "-y",
        "--service",
        "lulu-coding-agent:/sandbox",
        "Local Ollama",
        "anthropic",
    ])
    .expect("a full keys forget");
    assert_eq!(cli.home, Some(std::path::PathBuf::from("/sandbox")));
    let Some(Command::Keys(KeysCommand::Forget {
        service,
        yes,
        providers,
    })) = cli.command
    else {
        panic!("the keys forget command");
    };
    assert_eq!(service.as_deref(), Some("lulu-coding-agent:/sandbox"));
    assert!(yes);
    let (providers, accounts) = keys_forget::split_named(&providers);
    let names: Vec<&str> = providers.iter().map(agent::ProviderName::as_str).collect();
    assert_eq!(names, ["Local Ollama", "anthropic"]);
    assert!(accounts.is_empty());
    for bad in [
        vec!["lulu", "keys", "forget", "a:b"],
        vec!["lulu", "--session", "s", "keys", "forget"],
        vec!["lulu", "-1", "hi", "keys", "forget"],
        vec!["lulu", "-m", "openai:x", "keys", "forget"],
        vec!["lulu", "keys"],
    ] {
        assert!(
            Cli::try_parse_validated_from(bad.clone()).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn help_is_concise_and_acp_discovers_the_global_model_option() {
    let root_help = Cli::command().term_width(72).render_help().to_string();
    assert!(root_help.contains("acp     Run as an ACP agent over stdio"));
    assert!(root_help.contains("engine  Check the server behind a provider"));
    assert!(root_help.contains("keys    Manage the provider keys and server secrets kept in"));
    assert!(!root_help.contains("JSON-RPC server"));
    assert!(root_help.lines().all(|line| line.chars().count() <= 72));

    let error = Cli::try_parse_from(["lulu", "acp", "--help"])
        .expect_err("help exits through clap's display-help result");
    // Read with its line breaks folded: clap wraps the help to the terminal,
    // stdin's when the output is a file, and a narrow one splits the sentence.
    let acp_help = error
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(acp_help.contains("Agent Client Protocol JSON-RPC server"));
    assert!(acp_help.contains("--model <MODEL>"));
}
