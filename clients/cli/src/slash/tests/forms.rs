//! Slash tests of the forms: worktree deletion, and the skills and plugins forms and removal.

use super::*;
use crate::app::question::Confirmed;
use crate::events::senders::LoopSenders;
use crate::panels::plugins::testing::fixtures::scratch_home;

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
    let Confirmed::RemoveWorktree { workspace, name } = asked.action else {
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
    let mine = workspace.path().join(".lulu").join("skills").join("mine");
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

    skills_command::skills(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "remove theirs",
    )
    .await;
    assert!(app.confirmation.is_none(), "refused, not asked");
    assert!(said(&app).is_empty());
    assert!(workspace.path().join(".agents/skills/theirs").exists());

    skills_command::skills(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "remove mine",
    )
    .await;
    let asked = app.confirmation.clone().expect("a question");
    assert_eq!(asked.question, "Remove skill mine? Its folder is deleted.");
    assert_eq!(asked.detail, ".lulu/skills");
    assert!(mine.exists(), "nothing happens until you answer");
    let Confirmed::RemoveSkill(removal) = asked.action else {
        panic!("the question removes a skill");
    };
    assert_eq!(removal.dir, mine, "the skill asked about, by its folder");
    skills_command::remove(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        &removal,
    )
    .await;
    assert!(!mine.exists());

    skills_command::skills(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "off theirs",
    )
    .await;
    let theirs = workspace
        .path()
        .join(".agents")
        .join("skills")
        .join("theirs");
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
    skills_command::skills(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "folder add ./tools/",
    )
    .await;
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
        skills_command::skills(&mut app, &LoopSenders::for_test(&op_tx, &pending_tx), form).await;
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
    assert_eq!(plugins.builtin, agent::Builtin::Plugins);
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
    let plugin = workspace
        .path()
        .join(".lulu")
        .join("plugins")
        .join("cli-proj");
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
    // A trust keeps what it listed in the home.
    scratch_home();

    plugins_command::plugins(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "trust cli-proj",
    )
    .await;
    assert!(
        app.settings.config.plugins_trusted_pins().is_empty(),
        "nothing is pinned before the answer"
    );
    let asked = app.confirmation.take().expect("a question");
    assert_eq!(asked.question, "Trust plugin cli-proj");
    assert_eq!(asked.detail, ".lulu/plugins");
    let listed = app
        .conversation
        .transcript
        .pending_blocks
        .iter()
        .find_map(|block| match block {
            TurnBlock::System { text } => Some(text.clone()),
            _ => None,
        })
        .expect("what it would pin is listed");
    assert!(
        listed.starts_with("cli-proj, a project plugin in .lulu/plugins/cli-proj\n")
            && listed.ends_with(
                "Trust plugin cli-proj? Its hooks, skills and servers run without asking."
            ),
        "{listed}"
    );
    let Confirmed::TrustPlugin(ask) = asked.action else {
        panic!("the question trusts a plugin");
    };
    plugins_command::trust(&mut app, &LoopSenders::for_test(&op_tx, &pending_tx), &ask).await;
    let pins = app.settings.config.plugins_trusted_pins();
    assert_eq!(
        pins.keys().collect::<Vec<_>>(),
        [&format!("{}:cli-proj", workspace.path().display())]
    );

    plugins_command::plugins(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "off cli-proj",
    )
    .await;
    assert_eq!(
        app.settings.config.plugins_off(),
        [plugin.display().to_string()].into()
    );

    plugins_command::plugins(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "remove missing",
    )
    .await;
    assert!(
        app.confirmation.is_none(),
        "an unknown name is refused, not asked"
    );

    plugins_command::plugins(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "remove cli-proj",
    )
    .await;
    let asked = app.confirmation.clone().expect("a question");
    assert!(
        asked.question.starts_with("Remove plugin cli-proj?"),
        "{}",
        asked.question
    );
    assert_eq!(asked.detail, ".lulu/plugins");
    assert!(plugin.exists(), "nothing happens until you answer");
    let Confirmed::RemovePlugin(removal) = asked.action else {
        panic!("the question removes a plugin");
    };
    assert_eq!(removal.dir, plugin, "the plugin asked about, by its folder");
    plugins_command::remove(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        &removal,
    )
    .await;
    assert!(!plugin.exists());
    assert!(app.settings.config.plugins_off().is_empty());
    assert!(app.settings.config.plugins_trusted_pins().is_empty());
}
