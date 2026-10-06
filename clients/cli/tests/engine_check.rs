//! `lulu engine check` end to end: the real binary,
//! pointed with `--base-url` at a loopback server replaying oMLX's recorded
//! answers, reports the engine, its limits, its count endpoint and its
//! refusal of an oversized request; with `--record` it writes those answers
//! back as live fixtures identical to the ones the adapter's tests read.

#![allow(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

use std::path::{Path, PathBuf};
use std::time::Duration;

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
             providers: {{anthropic: {{api_key: x, base_url: http://127.0.0.1:9, models: {{}}}}}}\n"
        ),
    )
    .expect("write config");
    let record = tempfile::tempdir().expect("record dir");

    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["engine", "check", "--base-url", &server, "--record"])
        .arg(record.path())
        .env("HOME", home.path())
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
