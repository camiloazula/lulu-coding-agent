//! The editor's side of `lulu acp` on stdio: launch it, send requests, read what a prompt brings.

use super::*;

/// Longest a scenario may take before it counts as hung.
pub(super) const DEADLINE: Duration = Duration::from_mins(1);

/// `lulu acp` on stdio, speaking newline-delimited JSON-RPC.
pub(super) struct Editor {
    pub(super) child: Child,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
}

impl Editor {
    /// `lulu acp` with `home` as `HOME`, started in `cwd`, with the environment
    /// variables `env` set.
    pub(super) fn launch_with(home: &Path, cwd: &Path, env: &[(&str, &str)]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lulu"))
            .arg("acp")
            .envs(common::home_env(home))
            .env("LULU_KEYRING", "memory")
            .env_remove("OPENAI_API_KEY")
            .env_remove("ANTHROPIC_API_KEY")
            .envs(env.iter().copied())
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("start lulu acp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout")).lines();
        Self {
            child,
            stdin,
            stdout,
        }
    }

    async fn send(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.stdin
            .write_all(line.as_bytes())
            .await
            .expect("write to lulu");
        self.stdin.flush().await.expect("flush to lulu");
    }

    pub(super) async fn request(&mut self, id: u64, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
    }

    /// The next message lulu sends.
    async fn next(&mut self) -> Value {
        loop {
            let line = self
                .stdout
                .next_line()
                .await
                .expect("read from lulu")
                .expect("lulu closed stdout");
            if let Ok(message) = serde_json::from_str(&line) {
                return message;
            }
        }
    }

    /// Read until the response to request `id`, handing everything before it
    /// to `on_message`.
    pub(super) async fn response_to(
        &mut self,
        id: u64,
        mut on_message: impl FnMut(&Value),
    ) -> Value {
        loop {
            let message = self.next().await;
            if message["id"] == id && message.get("method").is_none() {
                return message;
            }
            on_message(&message);
        }
    }
}

/// What the editor saw of one prompt.
#[derive(Debug, Default)]
pub(super) struct Prompted {
    pub(super) permission_requested: bool,
    pub(super) tool_statuses: Vec<String>,
    pub(super) answer: String,
    /// Each `agent_message_chunk`, in order.
    pub(super) chunks: Vec<String>,
    pub(super) stop_reason: Option<String>,
}

/// Open a session in a project folder under `home`, send `prompt`, answer the
/// permission request with `decision`, and report what came back. The folder
/// is one a person opens: the sandbox refuses a workspace that holds the home
/// folder, and says so in a notice ahead of the first reply.
pub(super) async fn prompt_once(home: &Path, prompt: Value, decision: &str) -> Prompted {
    let work = home.join("work");
    std::fs::create_dir_all(&work).expect("the workspace");
    prompt_in(home, &work, vec![prompt], decision)
        .await
        .remove(0)
}

/// Start `lulu acp` in `cwd`, open one session, send each prompt in turn and
/// report what the editor saw of each.
pub(super) async fn prompt_in(
    home: &Path,
    cwd: &Path,
    prompts: Vec<Value>,
    decision: &str,
) -> Vec<Prompted> {
    prompt_in_env(home, cwd, prompts, decision, &[]).await
}

/// [`prompt_in`] with the environment variables `env` set for `lulu acp`.
pub(super) async fn prompt_in_env(
    home: &Path,
    cwd: &Path,
    prompts: Vec<Value>,
    decision: &str,
    env: &[(&str, &str)],
) -> Vec<Prompted> {
    let mut editor = Editor::launch_with(home, cwd, env);
    editor
        .request(
            1,
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                },
            }),
        )
        .await;
    let initialized = editor.response_to(1, |_| {}).await;
    assert!(initialized.get("result").is_some(), "{initialized}");

    editor
        .request(2, "session/new", json!({"cwd": cwd, "mcpServers": []}))
        .await;
    let session = editor.response_to(2, |_| {}).await;
    let session_id = session["result"]["sessionId"].clone();
    assert!(session_id.is_string(), "{session}");

    let mut all = Vec::new();
    for (index, prompt) in prompts.into_iter().enumerate() {
        let id = 3 + index as u64;
        editor
            .request(
                id,
                "session/prompt",
                json!({"sessionId": session_id, "prompt": prompt}),
            )
            .await;
        all.push(read_prompt(&mut editor, id, decision).await);
    }
    let _ = editor.child.start_kill();
    all
}

/// Read messages until the response to prompt `id`, answering permission
/// requests with `decision`.
pub(super) async fn read_prompt(editor: &mut Editor, id: u64, decision: &str) -> Prompted {
    let mut seen = Prompted::default();
    let response = loop {
        let message = editor.next().await;
        if message["id"] == id && message.get("method").is_none() {
            break message;
        }
        match message["method"].as_str() {
            Some("session/request_permission") => {
                seen.permission_requested = true;
                editor
                    .send(json!({
                        "jsonrpc": "2.0",
                        "id": message["id"],
                        "result": {"outcome": {"outcome": "selected", "optionId": decision}},
                    }))
                    .await;
            }
            Some("session/update") => {
                let update = &message["params"]["update"];
                match update["sessionUpdate"].as_str() {
                    Some("tool_call" | "tool_call_update") => {
                        if let Some(status) = update["status"].as_str() {
                            seen.tool_statuses.push(status.to_string());
                        }
                    }
                    Some("agent_message_chunk") => {
                        if let Some(text) = update["content"]["text"].as_str() {
                            seen.answer.push_str(text);
                            seen.chunks.push(text.to_string());
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    };
    seen.stop_reason = response["result"]["stopReason"]
        .as_str()
        .map(str::to_string);
    seen
}
