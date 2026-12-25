//! The scenario harness: a live server, the fake agent behind it, the editor in front.

use super::editor::{
    answer_permission, create_terminal, kill_terminal, release_terminal, wait_for_exit,
};
use super::*;

pub(super) struct Harness {
    /// The agent's event channel: a scenario sends what the agent would.
    /// Weak, so a scenario that makes the agent go away closes the channel.
    pub(super) events: mpsc::WeakSender<AgentEvent>,
    pub(super) seen: Arc<StdMutex<Seen>>,
    pub(super) client: Arc<StdMutex<ClientSide>>,
    pub(super) store: Arc<dyn agent::capabilities_core::SessionMemory>,
    /// The server's state, to see what its prompts do (how many wait).
    pub(super) state: Arc<AcpState>,
    pub(super) dir: TempDir,
}

pub(super) struct TempDir(pub(super) PathBuf);

impl TempDir {
    pub(super) fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        // The clock alone is not unique: macOS reports microseconds, so
        // two tests starting together would share (and delete) one dir.
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "lulu-acp-proto-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run `scenario` as the editor against a live server: the fake agent
/// behind it playing `script`, the client's permission answers fixed to
/// `decision`. Returns what both sides saw once the scenario has returned.
pub(super) async fn run<R: Send + 'static>(
    script: Script,
    decision: &'static str,
    model: Option<&str>,
    scenario: impl AsyncFnOnce(ConnectionTo<Agent>, &Harness) -> Result<R> + Send + 'static,
) -> (R, Harness) {
    run_with(script, alpha_config(), decision, model, scenario).await
}

/// The configuration [`run`] starts the server with: the test provider and
/// its one model, `openai:alpha`.
pub(super) fn alpha_config() -> Config {
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig {
        effort_levels: Some(openai_levels()),
        ..Default::default()
    };
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    cfg
}

/// [`run`] over `cfg`, the configuration the server starts with.
pub(super) async fn run_with<R: Send + 'static>(
    script: Script,
    cfg: Config,
    decision: &'static str,
    model: Option<&str>,
    scenario: impl AsyncFnOnce(ConnectionTo<Agent>, &Harness) -> Result<R> + Send + 'static,
) -> (R, Harness) {
    run_registered(
        script,
        cfg,
        Arc::new(agent::Registry::new()),
        decision,
        model,
        scenario,
    )
    .await
}

/// [`run_with`] over `registry`, the capabilities the server reads settings
/// from (the page of `/security` lists io's sandbox switches from it).
pub(super) async fn run_registered<R: Send + 'static>(
    script: Script,
    cfg: Config,
    registry: Arc<agent::Registry>,
    decision: &'static str,
    model: Option<&str>,
    scenario: impl AsyncFnOnce(ConnectionTo<Agent>, &Harness) -> Result<R> + Send + 'static,
) -> (R, Harness) {
    let (harness, client_side, server) = serve(script, cfg, registry, model);
    let client = harness.client.clone();
    let (updates_sink, requests_sink) = (client.clone(), client.clone());
    let (terminal_create, terminal_wait) = (client.clone(), client.clone());
    let (terminal_kill, terminal_release) = (client.clone(), client);
    // A hung scenario fails. The limit is over the 30 s one step may take, and
    // a scenario over a real repository starts some twenty `git` processes,
    // which a loaded Windows runner is slow at.
    let result = tokio::time::timeout(
        Duration::from_mins(1),
        Client
            .builder()
            .on_receive_notification(
                async move |notification: SessionNotification, _cx: ConnectionTo<Agent>| {
                    updates_sink
                        .lock()
                        .unwrap()
                        .updates
                        .push(notification.update);
                    Ok(())
                },
                on_receive_notification!(),
            )
            // The editor's terminal, for a client that offers one (see
            // `EditorTerminal`). Each answer is its own task, so a wait that
            // is held does not stop the kill that ends it from being read.
            .on_receive_request(
                async move |_: CreateTerminalRequest, responder, cx: ConnectionTo<Agent>| {
                    create_terminal(terminal_create.clone(), responder, &cx)
                },
                on_receive_request!(),
            )
            .on_receive_request(
                async move |_: WaitForTerminalExitRequest, responder, cx: ConnectionTo<Agent>| {
                    wait_for_exit(terminal_wait.clone(), responder, &cx)
                },
                on_receive_request!(),
            )
            .on_receive_request(
                async move |_: KillTerminalRequest, responder, _cx: ConnectionTo<Agent>| {
                    kill_terminal(&terminal_kill, responder)
                },
                on_receive_request!(),
            )
            .on_receive_request(
                async move |_: ReleaseTerminalRequest, responder, _cx: ConnectionTo<Agent>| {
                    release_terminal(&terminal_release, responder)
                },
                on_receive_request!(),
            )
            .on_receive_request(
                async move |request: RequestPermissionRequest,
                            responder,
                            _cx: ConnectionTo<Agent>| {
                    answer_permission(&requests_sink, decision, request, responder).await
                },
                on_receive_request!(),
            )
            .connect_with(client_side, async move |cx| {
                let out = scenario(cx, &harness).await?;
                Ok((out, harness))
            }),
    )
    .await
    .expect("the scenario finishes within its budget")
    .expect("the scenario succeeds");
    let unscripted = result.1.seen.lock().unwrap().unscripted.clone();
    assert!(
        unscripted.is_empty(),
        "prompts with no turn: {unscripted:?}"
    );
    server.abort();
    result
}

/// The server side of a scenario: the fake agent playing `script`, and the
/// server over `cfg` and `registry` serving one end of a duplex channel.
/// Returns the harness, the editor's end and the server's task.
fn serve(
    script: Script,
    mut cfg: Config,
    registry: Arc<agent::Registry>,
    model: Option<&str>,
) -> (Harness, Channel, tokio::task::JoinHandle<Result<()>>) {
    use capability_permission::PermissionConfigExt;
    let dir = TempDir::new();
    let store: Arc<dyn agent::capabilities_core::SessionMemory> = Arc::new(
        capability_memory::FileMemory::at(dir.0.join("session-records")),
    );
    let (op_tx, op_rx) = mpsc::channel(16);
    let (event_tx, event_rx) = mpsc::channel(16);
    let events = event_tx.downgrade();
    cfg.set_permission_mode(script.mode());
    let seen = FakeAgent::spawn(script, op_rx, event_tx);
    let cfg = Arc::new(cfg);
    // A saved default lands in the scenario's own folder.
    let global_config = GlobalConfig {
        homes: skill_homes(&dir.0),
        ..GlobalConfig::new(cfg.clone(), dir.0.join("config.yaml"))
    };
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: model.map(|model| model.parse().unwrap()),
        cfg,
        global_config,
        memory: store.clone(),
        registry,
    });
    let (agent_side, client_side) = Channel::duplex();
    let server = tokio::spawn(serve_on(agent_side, state.clone()));
    let harness = Harness {
        events,
        seen,
        client: Arc::new(StdMutex::new(ClientSide::default())),
        store,
        state,
        dir,
    };
    (harness, client_side, server)
}

pub(super) async fn initialize_and_open(cx: &ConnectionTo<Agent>, cwd: &Path) -> Result<SessionId> {
    let init = cx
        .send_request(InitializeRequest::new(ProtocolVersion::LATEST))
        .block_task()
        .await?;
    assert!(init.agent_capabilities.load_session);
    let session = cx
        .send_request(NewSessionRequest::new(cwd.to_path_buf()))
        .block_task()
        .await?;
    Ok(session.session_id)
}

/// Send `text` as a prompt in thread `session_id` and wait for its answer.
pub(super) async fn prompt(
    cx: &ConnectionTo<Agent>,
    session_id: &SessionId,
    text: &str,
) -> Result<()> {
    cx.send_request(PromptRequest::new(
        session_id.clone(),
        vec![ContentBlock::Text(TextContent::new(text.to_string()))],
    ))
    .block_task()
    .await?;
    Ok(())
}

/// Save a one-message transcript in `harness`'s store; returns its id.
pub(super) async fn saved_session(harness: &Harness) -> Result<String> {
    let cwd = harness.dir.0.clone();
    let id = harness
        .store
        .reserve_session_id(&cwd)
        .await
        .map_err(|error| util::internal_error(error.to_string()))?;
    harness
        .store
        .save_transcript(
            &id,
            &[Message::user("earlier")],
            "openai:alpha",
            &cwd.to_string_lossy(),
        )
        .await
        .map_err(|error| util::internal_error(error.to_string()))?;
    Ok(id)
}

/// Write a project plugin `name` (a manifest and nothing else) in `workspace`.
pub(super) fn write_project_plugin(workspace: &Path, name: &str) -> PathBuf {
    write_plugin(&workspace.join(".lulu/plugins"), name)
}

/// The home the scenario's server keeps its plugins in: a folder of the
/// scenario's own, so the machine's `~/.lulu` is never read.
pub(super) fn lulu_home(dir: &Path) -> agent::StorageDirs {
    agent::StorageDirs::at(dir.join("lulu-home"))
}

/// The user's home directory as the scenario's server has it: a folder of
/// the scenario's own, so no skill folder of the machine's (`~/.claude`,
/// `~/.agents`) is read.
pub(super) fn user_home(dir: &Path) -> PathBuf {
    dir.join("user-home")
}

/// Both homes the scenario's server reads skills and plugins under.
pub(super) fn skill_homes(dir: &Path) -> capability_skills::SkillHomes {
    capability_skills::SkillHomes {
        lulu: lulu_home(dir),
        user: Some(user_home(dir)),
    }
}

/// Write the skill `name` (a `SKILL.md` and nothing else) in the skills
/// folder `folder`.
pub(super) fn write_skill(folder: &Path, name: &str) {
    let dir = folder.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {name}\n---\nBody\n"),
    )
    .unwrap();
}

/// Write a global plugin `name` (a manifest and nothing else) in the
/// scenario's home.
pub(super) fn write_global_plugin(dir: &Path, name: &str) -> PathBuf {
    write_plugin(&lulu_home(dir).plugins_dir(), name)
}

fn write_plugin(plugins: &Path, name: &str) -> PathBuf {
    let dir = plugins.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        format!(
            r#"{{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"{name}"}}"#
        ),
    )
    .unwrap();
    dir
}

/// The `OpenAI` protocol's levels, declared by the test providers: lulu offers
/// and sends an effort only for levels it can back.
pub(super) fn openai_levels() -> Vec<String> {
    agent::providers::effort_level_names(agent::BackendProtocol::OpenAi)
        .into_iter()
        .map(String::from)
        .collect()
}
