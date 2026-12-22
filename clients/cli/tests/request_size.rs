//! The static floor of a request: what `lulu` sends on every request of every
//! turn before the conversation adds anything, pinned so that a change that
//! grows it shows in review.
//!
//! The real binary runs one-shot against the loopback fake
//! (`common/fake_openai.rs`) in a workspace holding a `CLAUDE.md`, with the
//! `claude` profile, and the first request it sends is taken apart: the system
//! message (the base prompt, the workspace block, the tool-search note) and
//! the `tools` array. Each part's size in bytes is held against a constant,
//! within [`MARGIN_PERCENT`] either way: a prompt, a description or a schema
//! that grows or shrinks past it fails here, and the change updates the
//! constant in the same pull request, where the reviewer sees the new size.
//!
//! The workspace is a temporary folder whose path differs from run to run, so
//! the working-directory line is measured with the path written as
//! [`WORKSPACE`]; the date is always ten bytes, and the session's id (it holds
//! the time and the folder's name) is written as [`SESSION_ID`], one as long as
//! a one-shot run makes for a folder with a ten-character name.
//!
//! Bytes are a proxy. Tokens are what a model pays for, and only an engine can
//! count them through its chat template, so the same file holds a manual check
//! (`#[ignore]`d): `just request-size` sends each part to a live engine's
//! `count_tokens` endpoint and prints each part's bytes and tokens, the four
//! parts that section names.
//!
//! ```text
//! just request-size
//! ```
//!
//! `PROMPTBENCH_BASE_URL` is the engine (default oMLX at
//! `http://localhost:8000/v1`; plain `http` only) and `MODEL=openai:<id>` its
//! model (default Nemotron 3.5 Lightning, the test model). The endpoint is
//! `<base_url>/messages/count_tokens`, Anthropic's shape, which oMLX serves.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]
mod common;

use std::path::Path;
use std::time::Duration;

use agent::capabilities_core::workspace_fs::slash_spelled;
use common::fake_openai::{home_with, FakeOpenAi};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The system message's bytes, with the workspace path as [`WORKSPACE`].
/// Windows adds the line that says `bash` is Git Bash there.
const SYSTEM_BYTES: usize = 4_759 + if cfg!(windows) { 100 } else { 0 };
/// The tool-search note's bytes, inside the system message: the hidden tools
/// by name.
const NOTE_BYTES: usize = 491;
/// The `tools` array's bytes, as compact JSON: the advertised schemas.
const TOOLS_BYTES: usize = 5_162;
/// How far a part may move from its constant, either way, before this fails.
const MARGIN_PERCENT: usize = 1;

/// What the session-id line says instead of the run's own id: 59 bytes, the
/// length of the id a one-shot run makes in a folder with a ten-character name.
const SESSION_ID: &str = "20261206-003416-workspace1-07a9f4db8dba40a1adf04d35200f7f38";
/// The session-id line's label, in the workspace block.
const SESSION_LABEL: &str = "- Session id: ";

/// What the working-directory line says instead of the temporary folder.
const WORKSPACE: &str = "/workspace";
/// Where the workspace block starts in the system message.
const WORKSPACE_HEADING: &str = "# Workspace context";
/// Where the tool-search note starts (`capabilities/tool-search`).
const NOTE_START: &str = "More tools, not loaded yet";
/// Longest the one-shot run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

const DEFAULT_MODEL: &str = "NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit";
const DEFAULT_BASE_URL: &str = "http://localhost:8000/v1";

/// The first request's static parts.
struct Floor {
    /// The base system prompt: identity, workflow, tool results, rules.
    prompt: String,
    /// The workspace block: date, session id, folder, branch, guide.
    workspace: String,
    /// The tool-search note.
    note: String,
    /// The `tools` array as sent (chat completions' shape).
    tools: Vec<Value>,
}

impl Floor {
    fn system(&self) -> String {
        format!("{}{}{}", self.prompt, self.workspace, self.note)
    }

    fn tools_bytes(&self) -> usize {
        Value::Array(self.tools.clone()).to_string().len()
    }

    /// How many lines of the note name hidden tools.
    fn note_lines(&self) -> usize {
        self.note
            .lines()
            .filter(|line| line.starts_with("- "))
            .count()
    }
}

/// Run `lulu` one-shot in a workspace holding a `CLAUDE.md` against the
/// loopback fake and take apart the first request it sends.
async fn first_request() -> Floor {
    // The fake's answer is a call to read the guide: nothing that writes.
    let fake = FakeOpenAi::start_calling("read", &json!({"path": "CLAUDE.md"})).await;
    let home = home_with(&format!(
        "model: {{provider: openai, id: fake}}\n\
         profile: claude\n\
         providers: {{openai: {{base_url: {}, models: {{}}}}}}\n",
        fake.base_url
    ));
    let workspace = tempfile::tempdir().expect("a workspace");
    std::fs::write(
        workspace.path().join("CLAUDE.md"),
        "# Guide\n\nRun `cargo test` before a change is done.\n",
    )
    .expect("write the guide");
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["-1", "read the guide"])
        .envs(common::home_env(home.path()))
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(workspace.path())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu");
    let requests = fake.requests();
    let first = requests.first().unwrap_or_else(|| {
        panic!(
            "lulu sent no request; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    let system = first["messages"][0]["content"]
        .as_str()
        .expect("the first message is the system prompt, as text");
    assert_eq!(first["messages"][0]["role"], "system", "{first}");
    let system = normalise_session(&normalise_workspace(system, workspace.path()));
    split(&system, first["tools"].as_array().expect("a tools array"))
}

/// `system` with the workspace's path, as lulu found it, written [`WORKSPACE`].
fn normalise_workspace(system: &str, workspace: &Path) -> String {
    let canonical = dunce::canonicalize(workspace).expect("the workspace's real path");
    let mut out = system.to_string();
    for path in [canonical.as_path(), workspace] {
        // As the prompt spells a folder: with `/` on Windows too.
        out = out.replace(&slash_spelled(path), WORKSPACE);
    }
    assert!(
        out.contains(&format!("Working directory: {WORKSPACE}")),
        "the working directory is named: {out}"
    );
    out
}

/// `system` with the session's id written [`SESSION_ID`]: the block names it,
/// and each run makes its own.
fn normalise_session(system: &str) -> String {
    let at = system
        .find(SESSION_LABEL)
        .unwrap_or_else(|| panic!("the workspace block names the session: {system}"))
        + SESSION_LABEL.len();
    let end = system[at..].find('\n').map_or(system.len(), |n| at + n);
    format!("{}{SESSION_ID}{}", &system[..at], &system[end..])
}

/// The system message cut at the workspace block and at the note; each cut's
/// blank line goes with the part after it, so the parts add up to the whole.
fn split(system: &str, tools: &[Value]) -> Floor {
    let workspace_at = system
        .find(WORKSPACE_HEADING)
        .unwrap_or_else(|| panic!("the system message has a workspace block: {system}"));
    let note_at = system
        .find(NOTE_START)
        .unwrap_or_else(|| panic!("the system message has a tool-search note: {system}"));
    assert!(workspace_at < note_at, "the note comes last: {system}");
    let back = |at: usize| system[..at].trim_end_matches('\n').len();
    let (workspace_at, note_at) = (back(workspace_at), back(note_at));
    Floor {
        prompt: system[..workspace_at].to_string(),
        workspace: system[workspace_at..note_at].to_string(),
        note: system[note_at..].to_string(),
        tools: tools.to_vec(),
    }
}

/// Whether `measured` is within [`MARGIN_PERCENT`] of `pinned`.
fn within_margin(measured: usize, pinned: usize) -> bool {
    measured.abs_diff(pinned) * 100 <= pinned * MARGIN_PERCENT
}

#[tokio::test]
async fn the_static_floor_stays_the_size_it_was_reviewed_at() {
    let floor = first_request().await;
    assert!(
        floor.workspace.contains("`CLAUDE.md`"),
        "the workspace block names the guide: {}",
        floor.workspace
    );
    let measured = [
        ("system message", floor.system().len(), SYSTEM_BYTES),
        ("tool-search note", floor.note.len(), NOTE_BYTES),
        ("tools array", floor.tools_bytes(), TOOLS_BYTES),
    ];
    let off: Vec<String> = measured
        .iter()
        .filter(|(_, bytes, pinned)| !within_margin(*bytes, *pinned))
        .map(|(part, bytes, pinned)| format!("{part}: {bytes} bytes, pinned at {pinned}"))
        .collect();
    assert!(
        off.is_empty(),
        "the static floor moved more than {MARGIN_PERCENT}%: {}. If the change \
         means it, set the constants in clients/cli/tests/request_size.rs to the \
         new sizes (and run `just request-size` for the tokens); the review sees \
         the difference.\n\nsystem message:\n{}\n\ntools: {}",
        off.join("; "),
        floor.system(),
        Value::Array(floor.tools),
    );
}

#[test]
fn the_margin_is_a_percentage_either_way() {
    assert!(within_margin(1_000, 1_000));
    assert!(within_margin(1_010, 1_000));
    assert!(within_margin(990, 1_000));
    assert!(!within_margin(1_011, 1_000));
    assert!(!within_margin(989, 1_000));
}

#[test]
fn the_parts_add_up_to_the_system_message() {
    let system = format!(
        "You are LULU.\n\n{WORKSPACE_HEADING}\n- Working directory: /w\n\n{NOTE_START} here:\n- a: b\n"
    );
    let floor = split(&system, &[]);
    assert_eq!(floor.system(), system);
    assert_eq!(floor.prompt, "You are LULU.");
    assert!(
        floor.workspace.starts_with("\n\n# Workspace"),
        "{:?}",
        floor.workspace
    );
    assert!(
        floor.note.starts_with(&format!("\n\n{NOTE_START}")),
        "{:?}",
        floor.note
    );
    assert_eq!(floor.note_lines(), 1);
}

// ── The live count (`just request-size`) ─────────────────────────────────

/// The engine to count on, from the environment.
struct Engine {
    model: String,
    /// `host:port`, from a plain-`http` base URL.
    authority: String,
    /// The base URL's path (`/v1`).
    path: String,
}

impl Engine {
    fn from_env() -> Self {
        let model = std::env::var("MODEL")
            .ok()
            .filter(|model| !model.is_empty())
            .map_or_else(
                || DEFAULT_MODEL.to_string(),
                |model| {
                    model
                        .strip_prefix("openai:")
                        .expect("MODEL must be `openai:<id>`: a local engine")
                        .to_string()
                },
            );
        let base_url = std::env::var("PROMPTBENCH_BASE_URL")
            .ok()
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let rest = base_url
            .strip_prefix("http://")
            .expect("PROMPTBENCH_BASE_URL must be plain http://: a local engine");
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        Self {
            model,
            authority: authority.to_string(),
            path: format!("/{}", path.trim_end_matches('/')),
        }
    }

    /// The tokens a request of `system` and `tools`, and one empty user
    /// message, costs on this engine.
    async fn count(&self, system: &str, tools: &[Value]) -> u64 {
        let mut body = json!({
            "model": self.model,
            "messages": [{"role": "user", "content": ""}],
        });
        if !system.is_empty() {
            body["system"] = json!(system);
        }
        if !tools.is_empty() {
            body["tools"] = json!(tools.iter().map(anthropic_tool).collect::<Vec<_>>());
        }
        let answer = self.post("messages/count_tokens", &body).await;
        answer["input_tokens"]
            .as_u64()
            .unwrap_or_else(|| panic!("the engine counted no tokens: {answer}"))
    }

    /// POST `body` to `<base>/<route>` over plain HTTP/1.1 and read the JSON
    /// answer.
    async fn post(&self, route: &str, body: &Value) -> Value {
        let body = body.to_string();
        let mut socket = tokio::net::TcpStream::connect(&self.authority)
            .await
            .unwrap_or_else(|error| panic!("connect to {}: {error}", self.authority));
        let head = format!(
            "POST {}/{route} HTTP/1.1\r\nhost: {}\r\ncontent-type: application/json\r\n\
             content-length: {}\r\nconnection: close\r\n\r\n",
            self.path,
            self.authority,
            body.len()
        );
        socket
            .write_all(format!("{head}{body}").as_bytes())
            .await
            .expect("send the request");
        let mut raw = Vec::new();
        socket.read_to_end(&mut raw).await.expect("read the answer");
        let raw = String::from_utf8_lossy(&raw);
        let (status, rest) = raw.split_once("\r\n").expect("a status line");
        assert!(status.contains(" 200 "), "{status}: {rest}");
        let (_, answer) = rest.split_once("\r\n\r\n").expect("a body");
        serde_json::from_str(answer.trim())
            .or_else(|_| serde_json::from_str(&dechunk(answer)))
            .unwrap_or_else(|error| panic!("the answer is JSON ({error}): {answer}"))
    }
}

/// A chunked HTTP body's content.
fn dechunk(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some((size, after)) = rest.split_once("\r\n") {
        let Ok(size) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        if size == 0 || after.len() < size {
            break;
        }
        out.push_str(&after[..size]);
        rest = after[size..].trim_start_matches("\r\n");
    }
    out
}

/// A chat-completions `tools` entry in the messages shape, for `count_tokens`.
fn anthropic_tool(tool: &Value) -> Value {
    let function = &tool["function"];
    json!({
        "name": function["name"],
        "description": function["description"],
        "input_schema": function["parameters"],
    })
}

/// Thousands with a comma, as the printed table writes them.
fn thousands(n: impl std::fmt::Display) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Each part's tokens on a live engine, as what it adds to the request before
/// it, so the rows add up to the floor: the empty request, plus the base
/// prompt, plus the workspace block, plus the note, plus the tool schemas.
#[tokio::test]
#[ignore = "needs a live engine with a count_tokens endpoint: just request-size"]
async fn request_size_on_a_live_engine() {
    let engine = Engine::from_env();
    let floor = first_request().await;
    let with_workspace = format!("{}{}", floor.prompt, floor.workspace);
    let system = floor.system();

    let empty = engine.count("", &[]).await;
    let prompt = engine.count(&floor.prompt, &[]).await;
    let workspace = engine.count(&with_workspace, &[]).await;
    let note = engine.count(&system, &[]).await;
    let whole = engine.count(&system, &floor.tools).await;

    let tools = floor.tools.len();
    let tool_bytes = floor.tools_bytes();
    let floor_bytes = system.len() + tool_bytes;
    let rows = [
        (
            "System prompt (identity, workflow, tool results, rules)".to_string(),
            floor.prompt.len(),
            prompt - empty,
        ),
        (
            "Workspace block (date, folder, branch, guide)".to_string(),
            floor.workspace.len(),
            workspace - prompt,
        ),
        (
            format!(
                "Tool-search note ({} lines naming hidden tools)",
                floor.note_lines()
            ),
            floor.note.len(),
            note - workspace,
        ),
        (
            format!("{tools} tool schemas, as the chat template renders them"),
            tool_bytes,
            whole - note,
        ),
    ];
    println!(
        "\nThe static floor on {} (count_tokens, the empty request's {empty} subtracted):\n",
        engine.model
    );
    println!("| Part | Bytes | Tokens |");
    println!("|---|---|---|");
    for (part, bytes, tokens) in rows {
        println!("| {part} | {} | {} |", thousands(bytes), thousands(tokens));
    }
    println!(
        "| **Static floor** | {} | **{}** |",
        thousands(floor_bytes),
        thousands(whole - empty)
    );
}
