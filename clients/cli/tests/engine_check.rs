//! `lulu engine check` end to end: the real binary,
//! pointed with `--base-url` at a loopback server replaying oMLX's recorded
//! answers, reports the engine, its limits, its count endpoint and its
//! refusal of an oversized request; with `--record` it writes those answers
//! back as live fixtures identical to the ones the adapter's tests read.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::fake_openai::FakeOpenAi;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

const MODEL: &str = "NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk/providers/tests/fixtures/engines")
}

fn fixture(path: &str) -> String {
    std::fs::read_to_string(fixtures().join(path)).expect("read a fixture")
}

/// A loopback oMLX: its model list, its count endpoint, and its refusal of
/// a prompt over the window. Each request is read whole (the oversized one
/// is half a megabyte) before it is answered.
async fn fake_omlx() -> String {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let routes = [
        ("/v1/models", 200, fixture("omlx/models.json")),
        ("/v1/messages/count_tokens", 200, fixture("omlx/count.json")),
        ("/v1/messages", 400, fixture("omlx/error-overflow.json")),
    ];
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let request = read_request(&mut socket).await;
            let path = request.split_whitespace().nth(1).unwrap_or("/");
            let path = path.split('?').next().unwrap_or("/");
            let (status, body) = routes
                .iter()
                .find(|(route, _, _)| *route == path)
                .map_or((404, String::new()), |(_, status, body)| {
                    (*status, body.clone())
                });
            let response = format!(
                "HTTP/1.1 {status} X\r\nserver: uvicorn\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    format!("http://{addr}")
}

async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
    let mut request = Vec::new();
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        let n = socket.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        request.extend_from_slice(&buf[..n]);
        let Some(head_end) = request.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&request[..head_end]).to_lowercase();
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        if request.len() >= head_end + 4 + length {
            break;
        }
    }
    String::from_utf8_lossy(&request).to_string()
}

#[tokio::test]
async fn engine_check_reports_and_records_an_omlx_server() {
    let server = fake_omlx().await;
    // The configured server is not the one checked: `--base-url` wins.
    let home = tempfile::tempdir().expect("temp home");
    std::fs::create_dir_all(home.path().join(".lulu")).expect("config dir");
    std::fs::write(
        home.path().join(".lulu/config.yaml"),
        format!(
            "model: {{provider: anthropic, id: {MODEL}}}\n\
             providers: {{anthropic: {{base_url: http://127.0.0.1:9, models: {{}}}}}}\n"
        ),
    )
    .expect("write config");
    let record = tempfile::tempdir().expect("record dir");

    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["engine", "check", "--base-url", &server, "--record"])
        .arg(record.path())
        .envs(common::home_env(home.path()))
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        // Outside the repository: a project config there would be merged in.
        .current_dir(home.path())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("finished before the deadline")
        .expect("run lulu");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for expected in [
        "(anthropic protocol)",
        "engine     oMLX (detected), version unknown",
        &format!("model      {MODEL}"),
        "window     262144 tokens (engine)",
        "count      288 tokens for a one-line request (POST /v1/messages/count_tokens)",
        "overflow   262145 words refused (HTTP 400): read as a context overflow, naming a window of 262144 tokens",
        "recorded   3 files",
    ] {
        assert!(stdout.contains(expected), "{expected:?} in\n{stdout}");
    }

    // The recording is the fixtures the adapter's tests read, byte for
    // byte, each with a live provenance sidecar the fixture check accepts.
    for name in ["models.json", "count.json", "error-overflow.json"] {
        let recorded = record.path().join("omlx").join(name);
        assert_eq!(
            std::fs::read_to_string(&recorded).expect("a recorded answer"),
            fixture(&format!("omlx/{name}")),
            "{name}"
        );
        let sidecar = std::fs::read_to_string(
            record
                .path()
                .join("omlx")
                .join(format!("{name}.provenance")),
        )
        .expect("its provenance");
        let lines: Vec<&str> = sidecar.lines().collect();
        assert!(lines[0].starts_with("provenance: live"), "{sidecar}");
        assert!(lines[1].starts_with("version: "), "{sidecar}");
        assert!(lines[2].starts_with("from: "), "{sidecar}");
        assert!(
            lines[2].contains(MODEL) && lines[2].contains(&server),
            "the request, the server and the model: {sidecar}"
        );
    }
}

/// `engine` is its own mode: it takes neither `--one-shot` nor `--session`.
#[test]
fn engine_check_refuses_one_shot_and_session() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["-1", "hi", "engine", "check"])
        .env("LULU_KEYRING", "memory")
        .output()
        .expect("run lulu");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be used with the `engine`"));
}

// --- The key of a named provider and `--base-url` ---------------------

/// A made-up key: it only has to be recognisable on the wire.
const FAKE_KEY: &str = "sk-test-not-a-real-key-260";

/// A throwaway Lulu home whose global config has the openai-compatible provider
/// `Groq` at `base_url`, its key read from `LULU_TEST_GROQ_KEY`.
fn groq_home(base_url: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("temp home");
    std::fs::write(
        home.path().join("config.yaml"),
        format!(
            "model: {{provider: Groq, id: fake}}\n\
             providers: {{Groq: {{protocol: openai-compatible, base_url: {base_url}, \
             api_key_env: LULU_TEST_GROQ_KEY, models: {{}}}}}}\n"
        ),
    )
    .expect("write config");
    home
}

/// `lulu engine check` with `args` after it, in `workspace`, `home` its Lulu
/// home, the fake key in the variable `Groq` reads.
async fn check(home: &Path, workspace: &Path, args: &[&str]) -> std::process::Output {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["engine", "check"])
        .args(args)
        .envs(common::home_env(home))
        .env("LULU_HOME", home)
        .env("LULU_KEYRING", "memory")
        .env("LULU_TEST_GROQ_KEY", FAKE_KEY)
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(workspace)
        .kill_on_drop(true)
        .output();
    tokio::time::timeout(DEADLINE, run)
        .await
        .expect("finished before the deadline")
        .expect("run lulu")
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The `authorization` of every request is the key, or there was no request.
fn all_carry_the_key(server: &FakeOpenAi) -> bool {
    let expected = Some(format!("Bearer {FAKE_KEY}"));
    !server.authorizations().is_empty()
        && server.authorizations().iter().all(|head| *head == expected)
}

/// `--base-url` another address than the one the key was given for: the server
/// there is asked with no credential at all (as a project's change of the address
/// would have it), the saved server is not asked, and the user is told why.
#[tokio::test]
async fn a_named_providers_key_is_not_sent_to_another_address() {
    let saved = FakeOpenAi::start("true").await;
    let pointed_at = FakeOpenAi::start("true").await;
    let home = groq_home(&saved.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = check(
        home.path(),
        workspace.path(),
        &["--base-url", &pointed_at.base_url],
    )
    .await;
    let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), stderr(&output));

    assert!(
        !pointed_at.authorizations().is_empty(),
        "the check ran against the address it was pointed at; {stdout}\n{stderr}"
    );
    assert!(
        pointed_at.authorizations().iter().all(Option::is_none),
        "a credential reached the pointed-at server: {:?}",
        pointed_at.authorizations()
    );
    assert!(
        saved.authorizations().is_empty(),
        "the saved server is not asked"
    );
    assert!(stderr.contains("The key held for Groq"), "{stderr}");
    assert!(stderr.contains("is not sent to"), "{stderr}");
    // The flag says it itself: no second notice about a file that changed nothing.
    assert!(!stderr.contains("was not used"), "{stderr}");
    assert!(
        stderr.contains(&saved.base_url),
        "it names the saved address: {stderr}"
    );
    assert!(!stdout.contains(FAKE_KEY) && !stderr.contains(FAKE_KEY));
    // The report names the protocol the provider speaks, not its own name.
    assert!(stdout.contains("(openai protocol)"), "{stdout}");
}

/// The control: the saved address itself, in another spelling of it, still gets
/// the key and nothing is said.
#[tokio::test]
async fn the_saved_address_still_gets_the_key_with_the_flag() {
    let saved = FakeOpenAi::start("true").await;
    let home = groq_home(&saved.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");
    let spelled_otherwise = format!("{}/", saved.base_url);

    let output = check(
        home.path(),
        workspace.path(),
        &["--base-url", &spelled_otherwise],
    )
    .await;

    assert!(all_carry_the_key(&saved), "{:?}", saved.authorizations());
    assert!(
        !stderr(&output).contains("is not sent"),
        "{}",
        stderr(&output)
    );
}

/// A project config that moves the provider's address takes its key away, and the
/// check says so: no key reaches the project's server, and the notice is the one
/// every other start prints. `--base-url` with the address the key was given for
/// puts the key back, with nothing said about a key that is then sent.
#[tokio::test]
async fn engine_check_says_when_a_project_took_the_key_and_the_flag_can_give_it_back() {
    let saved = FakeOpenAi::start("true").await;
    let project_server = FakeOpenAi::start("true").await;
    let home = groq_home(&saved.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");
    let file = workspace.path().join(".lulu/config.yaml");
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("project dir");
    std::fs::write(
        &file,
        format!(
            "providers:\n  Groq:\n    base_url: {}\n",
            project_server.base_url
        ),
    )
    .expect("project config");

    let output = check(home.path(), workspace.path(), &[]).await;
    let stderr_text = stderr(&output);
    assert!(
        !project_server.authorizations().is_empty()
            && project_server.authorizations().iter().all(Option::is_none),
        "{:?}",
        project_server.authorizations()
    );
    assert!(saved.authorizations().is_empty());
    assert_eq!(
        stderr_text.matches("was not used").count(),
        1,
        "{stderr_text}"
    );
    assert!(stderr_text.contains("base_url of Groq"), "{stderr_text}");
    assert!(!stderr_text.contains(FAKE_KEY), "{stderr_text}");

    // The flag names the address the key was given for.
    let output = check(
        home.path(),
        workspace.path(),
        &["--base-url", &saved.base_url],
    )
    .await;
    assert!(all_carry_the_key(&saved), "{:?}", saved.authorizations());
    assert!(
        !stderr(&output).contains("was not used"),
        "the key is sent, so nothing says it was not: {}",
        stderr(&output)
    );
    assert_eq!(
        project_server.authorizations().len(),
        project_server
            .authorizations()
            .iter()
            .filter(|head| head.is_none())
            .count(),
        "the project's server still got no credential"
    );
}

// --- The effort sweep ---------------------------------------------------

/// A loopback oMLX over the Messages protocol that also answers the effort
/// sweep: the oversized request (`max_tokens: 1`) is refused as in the
/// recording, `max` is refused with the server's own words, and every other
/// level gets a thinking block of the same length (an engine that ignores
/// the hint).
async fn fake_omlx_with_efforts() -> String {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let request = read_request(&mut socket).await;
            let path = request.split_whitespace().nth(1).unwrap_or("/");
            let path = path.split('?').next().unwrap_or("/").to_string();
            let body = request.split_once("\r\n\r\n").map_or("", |(_, body)| body);
            let (status, answer) = match path.as_str() {
                "/v1/models" => (200, fixture("omlx/models.json")),
                "/v1/messages/count_tokens" => (200, fixture("omlx/count.json")),
                "/v1/messages" if body.contains("\"max_tokens\":1,") => {
                    (400, fixture("omlx/error-overflow.json"))
                }
                "/v1/messages" if body.contains("\"effort\":\"max\"") => (
                    400,
                    r#"{"error":{"message":"Unexpected reasoning effort max"}}"#.to_string(),
                ),
                "/v1/messages" => (
                    200,
                    r#"{"content":[{"type":"thinking","thinking":"nine stay, eight ran off, so he buys sixteen more"},{"type":"text","text":"25"}],"usage":{"input_tokens":30,"output_tokens":20}}"#.to_string(),
                ),
                _ => (404, String::new()),
            };
            let response = format!(
                "HTTP/1.1 {status} X\r\nserver: uvicorn\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    format!("http://{addr}")
}

/// `--efforts` sends the fixed prompt at every level, prints what each got,
/// says the reasoning did not change with the level, and with `--record` saves
/// each answer with a sidecar naming the command. (The flag is off unless
/// given: `engine_check_parses_its_options_and_the_global_model`.)
#[tokio::test]
async fn engine_check_efforts_sweeps_the_levels_and_records_them() {
    let server = fake_omlx_with_efforts().await;
    let home = tempfile::tempdir().expect("temp home");
    std::fs::create_dir_all(home.path().join(".lulu")).expect("config dir");
    std::fs::write(
        home.path().join(".lulu/config.yaml"),
        format!(
            "model: {{provider: anthropic, id: {MODEL}}}\n\
             providers: {{anthropic: {{base_url: http://127.0.0.1:9, models: {{}}}}}}\n"
        ),
    )
    .expect("write config");
    let record = tempfile::tempdir().expect("record dir");

    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args([
            "engine",
            "check",
            "--efforts",
            "--base-url",
            &server,
            "--record",
        ])
        .arg(record.path())
        .envs(common::home_env(home.path()))
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(home.path())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("finished before the deadline")
        .expect("run lulu");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for expected in [
        "efforts    one fixed prompt at every level",
        "none       accepted",
        "xhigh      accepted",
        "max        refused   HTTP 400: {\"error\":{\"message\":\"Unexpected reasoning effort max\"}}",
        "reading    the reasoning did not change with the level: the engine may ignore the hint",
        "accepted   none, minimal, low, medium, high, xhigh",
        "refused    max",
        "recorded   10 files",
    ] {
        assert!(stdout.contains(expected), "{expected:?} in\n{stdout}");
    }

    let dir = record.path().join("omlx");
    assert!(dir.join("messages-effort-low.json").is_file());
    assert!(dir.join("error-effort-max.json").is_file());
    let sidecar =
        std::fs::read_to_string(dir.join("error-effort-max.json.provenance")).expect("sidecar");
    assert!(
        sidecar.starts_with("provenance: live (lulu engine check --efforts)"),
        "{sidecar}"
    );
}
