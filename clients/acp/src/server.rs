use agent::ModelRef;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::{
    mpsc, on_receive_dispatch, on_receive_notification, on_receive_request, util, AcpState, Agent,
    AgentCapabilities, AgentEvent, AgentOp, CancelNotification, Client, Config, ConnectionTo,
    ContentBlock, ContentChunk, Dispatch, Error, GlobalConfig, Implementation, InitializeRequest,
    InitializeResponse, ListSessionsRequest, ListSessionsResponse, LoadSessionRequest,
    LoadSessionResponse, Mode, NewSessionRequest, NewSessionResponse, PromptCapabilities,
    PromptRequest, PromptResponse, ProtocolVersion, Result, SessionCapabilities,
    SessionConfigOptionValue, SessionInfo, SessionListCapabilities, SessionMode, SessionModeState,
    SetSessionConfigOptionRequest, SetSessionConfigOptionResponse, SetSessionModeRequest,
    SetSessionModeResponse, Stdio, TextContent,
};

pub(super) fn text_chunk(text: impl Into<String>) -> ContentChunk {
    ContentChunk::new(ContentBlock::Text(TextContent::new(text.into())))
}

/// lulu's advertised agent capabilities: accepts image + embedded-resource
/// prompt content; no `session/load`, no audio, no ACP-side MCP.
fn agent_capabilities() -> AgentCapabilities {
    AgentCapabilities::new()
        .prompt_capabilities(PromptCapabilities::new().image(true).embedded_context(true))
        // Sessions persist under the Lulu home's `sessions`: an editor can list
        // them and reopen one, which replays its transcript (`history`).
        .load_session(true)
        .session_capabilities(SessionCapabilities::new().list(SessionListCapabilities::new()))
}

/// How many saved sessions `session/list` offers, newest first.
const SESSION_LIST_LIMIT: usize = 200;

/// Human `(name, description)` for a lulu permission mode: the name every
/// frontend shows (`Mode::title`), so the editor's picker says what the TUI
/// and the app say.
pub(super) fn mode_label(mode: Mode) -> (&'static str, &'static str) {
    (mode.title(), mode.blurb())
}

/// lulu's permission modes as an ACP `SessionModeState` — an editor without
/// config options renders these and drives `session/set_mode`. Editors that
/// take config options get the same modes as the `mode` option instead (Zed
/// shows only config options once an agent provides any). `current` is the
/// session's own mode; a change reaches the agent's permission gate on the
/// very next tool call, for that session only, with no rebuild.
fn permission_mode_state(current: Mode) -> SessionModeState {
    let available = Mode::ALL
        .into_iter()
        .map(|mode| {
            let (name, description) = mode_label(mode);
            SessionMode::new(mode.as_str(), name).description(description.to_string())
        })
        .collect();
    SessionModeState::new(current.as_str(), available)
}

/// What the client's boot hands the ACP server besides the agent's channels.
pub struct ServeConfig {
    /// The runtime config (global overlaid with the project's), keys fetched.
    pub config: Arc<Config>,
    /// The user-global config ACP settings are saved to.
    pub global_config: Arc<Config>,
    /// One-time notices from the boot, shown at the start of the first reply.
    pub startup_notices: Vec<String>,
    /// The agent's workspace folders, as its capabilities read them: where
    /// `/skills` finds, writes and switches skills, so a form acts on the
    /// skills the agent offers whatever folder the editor opened a thread in.
    pub workspace_dirs: Vec<PathBuf>,
    /// Where the keys MCP servers are owed are kept: the store a session
    /// writes keys to (in memory mode one that refuses and says why). With
    /// none, the config options list no key.
    pub credentials: Option<Arc<dyn agent::credentials::CredentialStore>>,
}

/// Run the ACP agent loop over stdio until the client disconnects. `op_tx` /
/// `event_rx` are a started agent's channels (built by the caller with the
/// same bootstrap the TUI uses). Drives the JSON-RPC I/O to completion on the
/// current tokio task. `registry` is the one the agent was built from, so
/// `/capabilities` lists exactly what that agent can load.
pub async fn serve(
    op_tx: mpsc::Sender<AgentOp>,
    event_rx: mpsc::Receiver<AgentEvent>,
    model: Option<ModelRef>,
    settings: ServeConfig,
    memory: Arc<dyn agent::capabilities_core::SessionMemory>,
    registry: Arc<agent::Registry>,
) -> Result<()> {
    let state = AcpState::new(
        op_tx,
        event_rx,
        model,
        settings.config,
        GlobalConfig::new(settings.global_config, agent::config::user_config_path()),
        memory,
        registry,
    );
    // One-time notices from the boot (an ignored `api_key:` line, the keyring
    // warnings): shown once, at the start of the first reply.
    state.set_startup_notices(settings.startup_notices);
    state.set_workspace_dirs(settings.workspace_dirs);
    if let Some(store) = settings.credentials {
        state.set_server_keys(agent::server_keys::KeyBook::new(store));
    }
    serve_on(Stdio::new(), state).await
}

/// [`serve`] over any transport: stdio in production, an in-memory channel
/// in the protocol tests, which speak the same JSON-RPC to the same
/// handlers.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) async fn serve_on(
    transport: impl agent_client_protocol::ConnectTo<Agent> + 'static,
    state: Arc<AcpState>,
) -> Result<()> {
    let (s_load, s_list) = (state.clone(), state.clone());
    let (s_init, s_new, s_mode, s_prompt, s_cancel, s_config) = (
        state.clone(),
        state.clone(),
        state.clone(),
        state.clone(),
        state.clone(),
        state,
    );

    Agent
        .builder()
        .name("lulu")
        .on_receive_request(
            async move |init: InitializeRequest, responder, _cx: ConnectionTo<Client>| {
                s_init
                    .client_terminal
                    .store(init.client_capabilities.terminal, Ordering::Relaxed);
                // Version negotiation: echo the client's version if we support
                // it, else our latest — never claim a version above ours.
                let version = init.protocol_version.min(ProtocolVersion::LATEST);
                responder.respond(
                    InitializeResponse::new(version)
                        .agent_capabilities(agent_capabilities())
                        .agent_info(Implementation::new("lulu", env!("CARGO_PKG_VERSION"))),
                )
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: NewSessionRequest, responder, cx: ConnectionTo<Client>| {
                let (id, commands) = s_new.new_session(&request.cwd).await;
                s_new.read_server_keys().await;
                let conversation = id.0.to_string();
                responder.respond(
                    NewSessionResponse::new(id.clone())
                        .modes(permission_mode_state(s_new.session_mode(&conversation)))
                        .config_options(s_new.options_for_client(&conversation)),
                )?;
                s_new.activate_session(id.clone(), request.cwd, cx.clone());
                s_new.advertise_commands(&cx, &id, commands)
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: LoadSessionRequest, responder, cx: ConnectionTo<Client>| {
                // Reopen a saved session: every later op for the thread names
                // its id and the agent reads the conversation from session
                // memory each turn, the client gets the messages replayed as
                // updates
                // (what ACP asks of `session/load`), then the same session
                // state a new session starts with. Spawned off the dispatch
                // loop like a prompt, since it waits behind a running turn.
                let state = s_load.clone();
                let session_id = request.session_id;
                let cwd = request.cwd;
                let load_cx = cx.clone();
                cx.spawn(async move {
                    let cx = load_cx;
                    let _prompt = state.prompt.lock().await;
                    let id = session_id.0.to_string();
                    // A session the editor remembers but the store never
                    // saved (no turn happened, or the id predates persistent
                    // ids) reopens empty under that id rather than as a dead
                    // thread; any other failure to read it is an error.
                    let messages = match state.memory.load_transcript(&id).await {
                        Ok(messages) => messages,
                        Err(agent::capabilities_core::MemoryError::NotFound(_)) => {
                            tracing::info!(session = %id, "no saved session; reopening empty");
                            if let Err(error) = state.reset_agent_session(&id).await {
                                return responder.respond_with_error(util::internal_error(error));
                            }
                            Vec::new()
                        }
                        Err(error) => {
                            return responder.respond_with_error(
                                Error::invalid_params()
                                    .data(format!("cannot read session `{id}`: {error}")),
                            );
                        }
                    };
                    let mut restored = None;
                    if !messages.is_empty() {
                        match state.load_agent_session(&id).await {
                            Ok(said) => restored = said,
                            Err(error) => {
                                return responder.respond_with_error(util::internal_error(error));
                            }
                        }
                    }
                    // The folder the session ran in: its diffs name paths there.
                    // A relative one (a save whose working directory was
                    // unknown) names none, so the request's folder holds.
                    let saved_cwd = state
                        .memory
                        .session_meta(&id)
                        .await
                        .map(|meta| PathBuf::from(meta.cwd))
                        .filter(|cwd| cwd.is_absolute());
                    state.activate_session(session_id.clone(), cwd, cx.clone());
                    // What each turn did is in the session's trace record, not in
                    // the transcript: the replay shows a recorded turn's steps.
                    let recorded =
                        agent::turn::trace::Recorded::read(&state.memory.load_trace(&id).await);
                    state.replay_history(
                        &cx,
                        &session_id,
                        &messages,
                        saved_cwd.as_deref(),
                        &recorded,
                    )?;
                    // An editor reopening the thread of an archived
                    // conversation takes it out of the archive, and is told.
                    if let Some(said) = restored {
                        state.emit_agent_text(&cx, &session_id, said)?;
                    }
                    let commands = state.refresh_commands(&id).await;
                    state.advertise_commands(&cx, &session_id, commands)?;
                    state.read_server_keys().await;
                    state.refresh_live_models().await;
                    responder.respond(
                        LoadSessionResponse::new()
                            .modes(permission_mode_state(state.session_mode(&id)))
                            .config_options(state.options_for_client(&id)),
                    )
                })
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: ListSessionsRequest, responder, _cx: ConnectionTo<Client>| {
                // Saved sessions, archived ones left out: the pinned first, in
                // pin order, then the newest. An editor that names its
                // directory gets that workspace's, its worktrees' with them,
                // however many newer sessions other workspaces have. The
                // cursor is unused: the list is short enough to send whole.
                let memory = s_list.memory.as_ref();
                let sessions = match request.cwd.as_deref() {
                    Some(wanted) => {
                        agent::sessions::pinned_first_in(memory, wanted, SESSION_LIST_LIMIT).await
                    }
                    None => agent::sessions::pinned_first(memory, SESSION_LIST_LIMIT).await,
                };
                let infos = sessions
                    .into_iter()
                    .map(|meta| {
                        SessionInfo::new(meta.id, PathBuf::from(&meta.cwd))
                            .title(meta.title)
                            .updated_at(meta.timestamp)
                    })
                    .collect();
                responder.respond(ListSessionsResponse::new(infos))
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: SetSessionModeRequest, responder, cx: ConnectionTo<Client>| {
                // Keep the dispatch loop free while the agent confirms the
                // change. It applies mid-turn, so this waits for no prompt:
                // permission replies and session/cancel stay routable.
                let state = s_mode.clone();
                let requested = request.mode_id.0.to_string();
                let conversation = state.conversation_for(&request.session_id);
                cx.spawn(async move {
                    let Some(mode) = Mode::parse(&requested) else {
                        return responder.respond_with_error(
                            Error::invalid_params()
                                .data(format!("unknown permission mode `{requested}`")),
                        );
                    };
                    if let Err(error) = state.apply_permission_mode(&conversation, mode).await {
                        return responder.respond_with_error(util::internal_error(error));
                    }
                    responder.respond(SetSessionModeResponse::default())
                })
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: SetSessionConfigOptionRequest,
                        responder,
                        cx: ConnectionTo<Client>| {
                let session_id = request.session_id.clone();
                let value = match request.value {
                    SessionConfigOptionValue::ValueId { value } => value.0.to_string(),
                    SessionConfigOptionValue::Boolean { value } => value.to_string(),
                    _ => String::new(),
                };
                let config_id = request.config_id.0.to_string();
                let state = s_config.clone();
                let config_cx = cx.clone();
                let conversation = state.conversation_for(&session_id);
                // Waiting for the prompt boundary inside an `on_*` handler
                // blocks ACP's single dispatch loop. Spawn the transaction so
                // permission responses and cancellation remain live.
                cx.spawn(async move {
                    // The mode, effort and profile apply mid-turn (live settings,
                    // like `session/set_mode`); every other option waits for
                    // the prompt boundary.
                    let _prompt = if config_id.starts_with(agent::server_keys::KEY_ROW)
                        || matches!(
                            config_id.as_str(),
                            "mode" | "effort" | "thinking" | "profile"
                        ) {
                        None
                    } else {
                        Some(state.prompt.lock().await)
                    };
                    if let Err(error) = state
                        .set_config_option(&conversation, &config_id, value)
                        .await
                    {
                        return responder.respond_with_error(error);
                    }
                    let commands = state.refresh_commands(&conversation).await;
                    state.advertise_commands(&config_cx, &session_id, commands)?;
                    // Reply with refreshed options so a model change also swaps
                    // the reasoning-effort choices to the new provider.
                    responder.respond(SetSessionConfigOptionResponse::new(
                        state.options_for_client(&conversation),
                    ))
                })
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: PromptRequest, responder, cx: ConnectionTo<Client>| {
                // Run the turn OFF the single serial dispatch loop. A prompt is
                // long-running and awaits the client's `session/request_permission`
                // responses; awaiting it inline would block the very loop that
                // must route that response (deadlock) and starve `session/cancel`.
                // `cx.spawn` moves the turn onto the SDK's task actor; the handler
                // returns immediately and the spawned task replies via `responder`
                // when the turn settles.
                //
                // The prompt joins the queue here, on the dispatch loop, not in
                // the task: `cx.spawn` only enqueues the task, and the next
                // message, a `session/cancel` for this prompt, is handled
                // before it is polled.
                let state = s_prompt.clone();
                let turn_cx = cx.clone();
                let waiting = state.queue_prompt(&request.session_id);
                cx.spawn(async move {
                    match state.run_prompt(&request, &turn_cx, waiting).await {
                        Ok(stop) => responder.respond(PromptResponse::new(stop)),
                        Err(e) => responder.respond_with_error(e),
                    }
                })
            },
            on_receive_request!(),
        )
        .on_receive_notification(
            async move |notif: CancelNotification, _cx: ConnectionTo<Client>| {
                s_cancel.cancel_prompt(&notif.session_id).await;
                Ok(())
            },
            on_receive_notification!(),
        )
        .on_receive_dispatch(
            async move |message: Dispatch, cx: ConnectionTo<Client>| {
                match message {
                    // The client's answer to a request lulu sent (a permission
                    // decision, a terminal call) comes through here too: hand
                    // it to the waiting request. Answering it with an error
                    // instead was what turned every Allow and Reject in the
                    // editor into "unhandled message".
                    Dispatch::Response(result, router) => match result {
                        Ok(value) => router.route(value),
                        Err(error) => router.route_with_error(error),
                    },
                    Dispatch::Request(_, responder) => {
                        responder.respond_with_error(Error::method_not_found())
                    }
                    Dispatch::Notification(_) => {
                        let _ = cx;
                        Ok(())
                    }
                }
            },
            on_receive_dispatch!(),
        )
        .connect_to(transport)
        .await
}
