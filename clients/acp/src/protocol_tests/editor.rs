//! The editor's side of a scenario: what it collected, its terminal and its answers.

use agent_client_protocol::Responder;

use super::*;

/// How long a `<choice>_late` decision waits before the editor answers.
pub(super) const LATE_ANSWER_WAIT: Duration = Duration::from_millis(400);

/// What the client side collected while a scenario ran.
#[derive(Default)]
pub(super) struct ClientSide {
    pub(super) updates: Vec<SessionUpdate>,
    pub(super) permission_requests: Vec<RequestPermissionRequest>,
    /// How many updates the editor had when each permission request came, so
    /// a test can read the two in the order they arrived.
    pub(super) asked_after: Vec<usize>,
    pub(super) terminal: EditorTerminal,
}

/// The editor's terminal, as a scenario scripts it: by default a command
/// that ends at once with exit 0.
#[derive(Default)]
pub(super) struct EditorTerminal {
    /// `terminal/create` answers only after this long.
    pub(super) create_delay: Duration,
    /// The command never ends by itself: `terminal/wait_for_exit` answers
    /// once the terminal is killed.
    pub(super) hold: bool,
    /// What the editor was asked, in order: `create`, `wait`, `kill`,
    /// `release`.
    pub(super) asked: Vec<&'static str>,
}

impl ClientSide {
    pub(super) fn asked(&self, what: &'static str) -> bool {
        self.terminal.asked.contains(&what)
    }
}

/// `terminal/create`, answered after the terminal's `create_delay`.
pub(super) fn create_terminal(
    editor: Arc<StdMutex<ClientSide>>,
    responder: Responder<CreateTerminalResponse>,
    cx: &ConnectionTo<Agent>,
) -> Result<()> {
    cx.spawn(async move {
        let delay = {
            let mut editor = editor.lock().unwrap();
            editor.terminal.asked.push("create");
            editor.terminal.create_delay
        };
        tokio::time::sleep(delay).await;
        responder.respond(CreateTerminalResponse::new("editor-terminal"))
    })
}

/// `terminal/wait_for_exit`: at once with exit 0, or, for a terminal that
/// holds, once it is killed.
pub(super) fn wait_for_exit(
    editor: Arc<StdMutex<ClientSide>>,
    responder: Responder<WaitForTerminalExitResponse>,
    cx: &ConnectionTo<Agent>,
) -> Result<()> {
    cx.spawn(async move {
        let hold = {
            let mut editor = editor.lock().unwrap();
            editor.terminal.asked.push("wait");
            editor.terminal.hold
        };
        while hold && !editor.lock().unwrap().asked("kill") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let status = if hold {
            TerminalExitStatus::new().signal("SIGKILL".to_string())
        } else {
            TerminalExitStatus::new().exit_code(0_u32)
        };
        responder.respond(WaitForTerminalExitResponse::new(status))
    })
}

/// `terminal/kill`.
pub(super) fn kill_terminal(
    editor: &StdMutex<ClientSide>,
    responder: Responder<KillTerminalResponse>,
) -> Result<()> {
    editor.lock().unwrap().terminal.asked.push("kill");
    responder.respond(KillTerminalResponse::new())
}

/// `terminal/release`.
pub(super) fn release_terminal(
    editor: &StdMutex<ClientSide>,
    responder: Responder<ReleaseTerminalResponse>,
) -> Result<()> {
    editor.lock().unwrap().terminal.asked.push("release");
    responder.respond(ReleaseTerminalResponse::new())
}

/// The editor's answer to a permission request: `decision`, read as below.
pub(super) async fn answer_permission(
    editor: &StdMutex<ClientSide>,
    decision: &'static str,
    request: RequestPermissionRequest,
    responder: Responder<RequestPermissionResponse>,
) -> Result<()> {
    // `delete_then_<choice>` answers the first question `delete`
    // and every later one `<choice>`: `/resume delete`, then
    // what it asks about the session's worktree.
    let decision = {
        let mut sink = editor.lock().unwrap();
        let first = sink.permission_requests.is_empty();
        let seen = sink.updates.len();
        sink.asked_after.push(seen);
        sink.permission_requests.push(request);
        match decision.strip_prefix("delete_then_") {
            Some(_) if first => "delete",
            Some(choice) => choice,
            None => decision,
        }
    };
    // `<choice>_late` is the editor taking its time to answer.
    let decision = match decision.strip_suffix("_late") {
        Some(choice) => {
            tokio::time::sleep(LATE_ANSWER_WAIT).await;
            choice
        }
        None => decision,
    };
    // `error` is the editor answering with a JSON-RPC error.
    if decision == "error" {
        return responder.respond_with_internal_error("the editor failed");
    }
    // `cancelled` is the editor closing the question unanswered.
    let outcome = if decision == "cancelled" {
        RequestPermissionOutcome::Cancelled
    } else {
        RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(decision))
    };
    responder.respond(RequestPermissionResponse::new(outcome))
}
