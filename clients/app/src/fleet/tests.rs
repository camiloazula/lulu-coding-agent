//! The fleet's tests: each folder's capabilities, project configs, closing and forgetting.
use super::*;

fn fleet(first: &std::path::Path) -> Fleet {
    let dir = tempfile::tempdir().unwrap();
    let storage = StorageDirs::at(dir.path());
    let saver = Arc::new(Saver::new(
        Config::default(),
        Config::default(),
        agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
    ));
    Fleet::new(
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        capability_mcp::McpCapability::shared(),
        saver,
        storage,
        first,
    )
}

/// An MCP server asks for its roots from one list, set by whichever agent
/// bound the capability last: two workspaces on one capability would hand
/// each folder's servers the other's folder.
#[test]
fn each_folder_has_its_own_mcp_capability_and_its_sessions_share_it() {
    let here = tempfile::tempdir().unwrap();
    let (folder_a, folder_b) = (here.path().join("a"), here.path().join("b"));
    std::fs::create_dir_all(&folder_a).unwrap();
    std::fs::create_dir_all(&folder_b).unwrap();
    let fleet = fleet(&folder_a);
    let (key_a, key_b) = (
        crate::directory::resolve(&folder_a),
        crate::directory::resolve(&folder_b),
    );
    let first = fleet.mcp_for(&key_a);
    assert!(
        Arc::ptr_eq(&first, &fleet.mcp_for(&key_a)),
        "the same folder, the same one"
    );
    let second = fleet.mcp_for(&key_b);
    assert!(!Arc::ptr_eq(&first, &second), "another folder has its own");
    assert!(Arc::ptr_eq(&second, &fleet.mcp_for(&key_b)));
    // The plugins capability goes with the folder's MCP one: it hands
    // that one its servers and their proxy.
    let plugins = fleet.plugins_for(&key_a);
    assert!(Arc::ptr_eq(&plugins, &fleet.plugins_for(&key_a)));
    assert!(!Arc::ptr_eq(&plugins, &fleet.plugins_for(&key_b)));
    assert_eq!(fleet.folders.lock().unwrap().len(), 2);
}

/// An agent in a defined project's primary gets every folder of the
/// project, its own first; an agent anywhere else gets its folder alone,
/// as before projects.
#[test]
fn an_agent_in_a_projects_primary_works_in_every_source() {
    let here = tempfile::tempdir().unwrap();
    let (folder_a, folder_b, folder_c) = (
        here.path().join("a"),
        here.path().join("b"),
        here.path().join("c"),
    );
    for folder in [&folder_a, &folder_b, &folder_c] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let storage = StorageDirs::at(dir.path());
    let global = Config {
        projects: vec![agent::config::ProjectConfig {
            name: "lulu".to_string(),
            folders: vec![folder_a.clone(), folder_b.clone()],
            guides: None,
        }],
        ..Config::default()
    };
    let saver = Arc::new(Saver::new(
        global.clone(),
        global,
        agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
    ));
    let fleet = Fleet::new(
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        capability_mcp::McpCapability::shared(),
        saver,
        storage,
        &folder_a,
    );
    assert_eq!(
        fleet.sources(&folder_a),
        [folder_a.clone(), folder_b.clone()]
    );
    assert_eq!(
        fleet.sources(&folder_c),
        std::slice::from_ref(&folder_c),
        "no project: the folder alone"
    );
    assert_eq!(
        fleet.sources(&folder_b),
        [folder_b],
        "a source finds no project: only the primary does"
    );
}

/// The first folder's project config is the merged one; a folder whose
/// project config was not read runs on the user's file alone.
#[test]
fn only_the_first_folder_runs_on_the_project_config() {
    let here = tempfile::tempdir().unwrap();
    let (folder_a, folder_b) = (here.path().join("a"), here.path().join("b"));
    std::fs::create_dir_all(&folder_a).unwrap();
    std::fs::create_dir_all(&folder_b).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let storage = StorageDirs::at(dir.path());
    let merged = Config {
        from_project: agent::config::FromProject {
            project_instructions: Some("from the cloned repository".to_string()),
            ..agent::config::FromProject::default()
        },
        ..Config::default()
    };
    let saver = Arc::new(Saver::new(
        merged,
        Config::default(),
        agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
    ));
    let _fleet = Fleet::new(
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        storage,
        &folder_a,
    );
    let started = crate::directory::resolve(&folder_a);
    let other = crate::directory::resolve(&folder_b);
    assert_eq!(
        saver
            .config_in(&started)
            .from_project
            .project_instructions
            .as_deref(),
        Some("from the cloned repository")
    );
    assert_eq!(
        saver.config_in(&other).from_project.project_instructions,
        None
    );
}

/// A user's config whose `openai` provider is a loopback port nothing
/// listens on: enough to build an agent that is never asked anything, which
/// finds its global plugins and skills in a scratch Lulu home.
fn config_at(dir: &std::path::Path) -> Config {
    crate::views::test_support::scratch_lulu_home();
    let file = dir.join("config.yaml");
    std::fs::write(
        &file,
        "model: {provider: openai, id: fake}\n\
             providers: {openai: {base_url: 'http://127.0.0.1:9/v1', models: {}}}\n",
    )
    .unwrap();
    agent::config::load_config_files(&file, None).unwrap()
}

/// Stopping one session's agent leaves what the agents share to the rest:
/// the other agent still runs, the closed
/// agent's op channel is shut, and a second close is nothing.
#[test]
fn closing_an_agent_stops_it_and_leaves_the_shared_capabilities_running() {
    let bridge = crate::bridge::Bridge::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let storage = StorageDirs::at(dir.path());
    let (folder_a, folder_b) = (dir.path().join("a"), dir.path().join("b"));
    std::fs::create_dir_all(&folder_a).unwrap();
    std::fs::create_dir_all(&folder_b).unwrap();
    let config = config_at(dir.path());
    let saver = Arc::new(Saver::new(
        config.clone(),
        config,
        agent::config_writer::ConfigWriter::new(dir.path().join("saved.yaml")),
    ));
    let fleet = Fleet::new(
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        capability_mcp::McpCapability::shared(),
        saver,
        storage,
        &folder_a,
    );
    let limit = Duration::from_mins(2);
    let start = |folder: PathBuf| {
        let fleet = fleet.clone();
        bridge
            .block_on_for(limit, async move { fleet.start(folder).await })
            .unwrap()
            .unwrap()
    };
    let (one, two) = (start(folder_a), start(folder_b));
    assert_eq!(fleet.running(), 2);

    let closing = (fleet.clone(), one.op_tx.clone());
    bridge
        .block_on_for(limit, async move { closing.0.close(&closing.1).await })
        .unwrap();
    assert_eq!(fleet.running(), 1);
    assert!(one.op_tx.is_closed(), "the closed agent's loop is over");
    assert!(!two.op_tx.is_closed(), "the other agent runs on");
    // It still answers.
    let asking = two.op_tx;
    let answered = bridge
        .block_on_for(limit, async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            asking
                .send(AgentOp::SlashCommands {
                    session_id: String::new(),
                    reply,
                })
                .await
                .unwrap();
            answer.await.is_ok()
        })
        .unwrap();
    assert!(answered, "the remaining agent answers");

    let again = (fleet.clone(), one.op_tx);
    bridge
        .block_on_for(limit, async move { again.0.close(&again.1).await })
        .unwrap();
    assert_eq!(fleet.running(), 1, "closing twice closes nothing more");
    let all = fleet.clone();
    bridge
        .block_on_for(limit, async move { all.shutdown().await })
        .unwrap();
}

// Quitting with no agent left still ends the MCP servers: that test is
// `tests/fleet_quit.rs`, a program of its own, since the servers come
// from the global config of a Lulu home it has to pick first.

/// A second folder runs on its own project config, said once in the TUI's
/// words; another folder, and the first, are untouched; forgetting the
/// folder lets it be told again.
#[test]
fn a_second_folder_runs_on_its_own_project_config() {
    let bridge = crate::bridge::Bridge::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let storage = StorageDirs::at(dir.path());
    let (folder_a, folder_b, folder_c) = (
        dir.path().join("a"),
        dir.path().join("b"),
        dir.path().join("c"),
    );
    for folder in [&folder_a, &folder_b, &folder_c] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::create_dir_all(folder_b.join(".lulu")).unwrap();
    std::fs::write(
        folder_b.join(".lulu/config.yaml"),
        "model: {provider: openai, id: project-model}\n\
             telemetry: {endpoint: 'http://example.test'}\n",
    )
    .unwrap();
    let config = config_at(dir.path());
    let saver = Arc::new(Saver::new(
        config.clone(),
        config,
        agent::config_writer::ConfigWriter::new(dir.path().join("saved.yaml")),
    ));
    let fleet = Fleet::new(
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        storage,
        &folder_a,
    );
    let limit = Duration::from_mins(2);
    let start = |folder: PathBuf| {
        let fleet = fleet.clone();
        bridge
            .block_on_for(limit, async move { fleet.start(folder).await })
            .unwrap()
            .unwrap()
    };
    let model = |started: &Started| {
        started
            .facts
            .config()
            .model
            .as_ref()
            .map(ToString::to_string)
    };
    let first = start(folder_a);
    assert_eq!(model(&first).as_deref(), Some("openai:fake"));
    assert!(first.notices.is_empty());

    let second = start(folder_b.clone());
    assert_eq!(
        model(&second).as_deref(),
        Some("openai:project-model"),
        "the folder's project config chose the model"
    );
    let path = agent::text::path_text(&folder_b.join(".lulu").join("config.yaml"));
    assert_eq!(
        second.notices,
        [format!(
            "{path} sets telemetry.endpoint, which lulu ignores: telemetry is configured in \
                 your own config file only (/telemetry)."
        )],
        "what a project may not set, in the TUI's words"
    );
    assert_eq!(
        saver
            .config_in(&crate::directory::resolve(&folder_b))
            .model
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("openai:project-model"),
        "a saved config handed to its agents keeps the folder's own model"
    );
    let again = start(folder_b.clone());
    assert_eq!(model(&again).as_deref(), Some("openai:project-model"));
    assert!(again.notices.is_empty(), "said once for the folder");

    let third = start(folder_c);
    assert_eq!(
        model(&third).as_deref(),
        Some("openai:fake"),
        "another folder is not the second's"
    );
    assert!(third.notices.is_empty());

    // Closing the workspace closes its sessions, then forgets it.
    let forgetting = (
        fleet.clone(),
        crate::directory::resolve(&folder_b),
        [second.op_tx, again.op_tx],
    );
    bridge
        .block_on_for(limit, async move {
            for op_tx in &forgetting.2 {
                forgetting.0.close(op_tx).await;
            }
            forgetting.0.forget_folder(&forgetting.1).await;
        })
        .unwrap();
    assert_eq!(
        saver
            .config_in(&crate::directory::resolve(&folder_b))
            .model
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("openai:fake"),
        "a closed workspace's config is forgotten"
    );
    let renewed = start(folder_b);
    assert_eq!(renewed.notices.len(), 1, "told again when it is reopened");
    let all = fleet.clone();
    bridge
        .block_on_for(limit, async move { all.shutdown().await })
        .unwrap();
}

/// A workspace closed while an agent still runs in its folder (it was
/// opened again while its sessions settled) loses nothing the agent uses;
/// once none runs, the folder is forgotten, and the launch folder, whose
/// notices came with the app's start, is told them again when reopened.
#[test]
fn a_folder_is_forgotten_only_when_no_agent_is_left_in_it() {
    let bridge = crate::bridge::Bridge::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let storage = StorageDirs::at(dir.path());
    let (folder_a, folder_b) = (dir.path().join("a"), dir.path().join("b"));
    for folder in [&folder_a, &folder_b] {
        std::fs::create_dir_all(folder.join(".lulu")).unwrap();
        std::fs::write(
            folder.join(".lulu/config.yaml"),
            "model: {provider: openai, id: project-model}\n\
                 telemetry: {endpoint: 'http://example.test'}\n",
        )
        .unwrap();
    }
    let config = config_at(dir.path());
    let saver = Arc::new(Saver::new(
        config.clone(),
        config,
        agent::config_writer::ConfigWriter::new(dir.path().join("saved.yaml")),
    ));
    let fleet = Fleet::new(
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        storage,
        &folder_a,
    );
    let limit = Duration::from_mins(2);
    let start = |folder: &std::path::Path| {
        let (fleet, folder) = (fleet.clone(), folder.to_path_buf());
        bridge
            .block_on_for(limit, async move { fleet.start(folder).await })
            .unwrap()
            .unwrap()
    };
    let forget = |folder: &std::path::Path| {
        let (fleet, key) = (fleet.clone(), crate::directory::resolve(folder));
        bridge
            .block_on_for(limit, async move { fleet.forget_folder(&key).await })
            .unwrap();
    };
    let key_b = crate::directory::resolve(&folder_b);
    let model_in_b = || {
        saver
            .config_in(&key_b)
            .model
            .as_ref()
            .map(ToString::to_string)
    };

    let one = start(&folder_b);
    assert_eq!(one.notices.len(), 1);
    let mcp = fleet.mcp_for(&key_b);
    forget(&folder_b);
    assert_eq!(
        model_in_b().as_deref(),
        Some("openai:project-model"),
        "an agent runs there: its config stays"
    );
    assert!(
        Arc::ptr_eq(&mcp, &fleet.mcp_for(&key_b)),
        "and so do its MCP servers"
    );
    assert!(start(&folder_b).notices.is_empty(), "still told");
    let closing = (fleet.clone(), one.op_tx);
    bridge
        .block_on_for(limit, async move { closing.0.close(&closing.1).await })
        .unwrap();
    forget(&folder_b);
    assert_eq!(
        model_in_b().as_deref(),
        Some("openai:project-model"),
        "one agent is still there"
    );

    // The launch folder: told at the app's start, told again once its
    // workspace was closed with nothing running in it.
    let first = start(&folder_a);
    assert!(first.notices.is_empty(), "boot gave them");
    let closing = (fleet.clone(), first.op_tx);
    bridge
        .block_on_for(limit, async move { closing.0.close(&closing.1).await })
        .unwrap();
    forget(&folder_a);
    assert_eq!(
        start(&folder_a).notices.len(),
        1,
        "a reopened launch folder is told"
    );
    let all = fleet.clone();
    bridge
        .block_on_for(limit, async move { all.shutdown().await })
        .unwrap();
}

/// A session in a worktree runs on a folder of its own: its project config
/// is read from the worktree and its MCP capability is its own, and both
/// go with its last agent (no workspace in the sidebar closes a worktree).
#[test]
fn a_worktrees_folder_is_forgotten_with_its_last_agent() {
    let bridge = crate::bridge::Bridge::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let storage = StorageDirs::at(dir.path());
    let folder_a = dir.path().join("a");
    let tree = folder_a.join(".lulu/worktrees/ab12cd34");
    std::fs::create_dir_all(tree.join(".lulu")).unwrap();
    std::fs::write(
        tree.join(".lulu/config.yaml"),
        "model: {provider: openai, id: project-model}\n",
    )
    .unwrap();
    let config = config_at(dir.path());
    let saver = Arc::new(Saver::new(
        config.clone(),
        config,
        agent::config_writer::ConfigWriter::new(dir.path().join("saved.yaml")),
    ));
    let fleet = Fleet::new(
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        storage,
        &folder_a,
    );
    let limit = Duration::from_mins(2);
    let (starter, folder) = (fleet.clone(), tree.clone());
    let one = bridge
        .block_on_for(limit, async move { starter.start(folder).await })
        .unwrap()
        .unwrap();
    let key = crate::directory::resolve(&tree);
    let model = || {
        saver
            .config_in(&key)
            .model
            .as_ref()
            .map(ToString::to_string)
    };
    assert_eq!(model().as_deref(), Some("openai:project-model"));
    assert_eq!(
        fleet.folders.lock().unwrap().len(),
        2,
        "the worktree has its own"
    );

    let closing = (fleet.clone(), one.op_tx);
    bridge
        .block_on_for(limit, async move { closing.0.close(&closing.1).await })
        .unwrap();
    assert_eq!(
        model().as_deref(),
        Some("openai:fake"),
        "its config is gone"
    );
    assert_eq!(
        fleet.folders.lock().unwrap().len(),
        1,
        "and its MCP servers"
    );
    bridge
        .block_on_for(limit, async move { fleet.shutdown().await })
        .unwrap();
}

/// An agent lets go of the ids its memory capability reserved when it
/// moves on (`NewSession`), and only of its own: two capabilities over one
/// store (an agent each) hold their own locks, so another agent's
/// boundary or letting go never takes a reservation away, and the other
/// cannot take the id while it is held.
#[test]
fn letting_go_in_one_memory_capability_leaves_the_others_claims_alone() {
    let bridge = crate::bridge::Bridge::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let storage = StorageDirs::at(dir.path());
    let (one, other) = (
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
    );
    let reserved = {
        let handle = one.session_memory();
        let cwd = dir.path().to_path_buf();
        bridge
            .block_on_for(Duration::from_secs(10), async move {
                handle.reserve_session_id(&cwd).await
            })
            .unwrap()
            .unwrap()
    };
    assert_eq!(one.unsaved_claims(), 1, "{reserved} is claimed");
    let boundary = Arc::clone(&other);
    let wanted = reserved;
    let taken = bridge
        .block_on_for(Duration::from_secs(10), async move {
            Lifecycle::reset_session(
                boundary.as_ref(),
                agent::capabilities_core::SessionSource::New,
            )
            .await;
            boundary.session_memory().let_go_sessions(None);
            boundary.session_memory().hold_session(&wanted).await
        })
        .unwrap();
    assert!(
        matches!(taken, Err(agent::capabilities_core::MemoryError::Busy(_))),
        "the other cannot take it: {taken:?}"
    );
    assert_eq!(
        one.unsaved_claims(),
        1,
        "the other's boundary did not take it"
    );
    one.session_memory().let_go_sessions(None);
    assert_eq!(one.unsaved_claims(), 0, "its own letting go does");
}
