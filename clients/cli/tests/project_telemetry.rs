//! A cloned repository cannot turn telemetry on (#252, decision D4 of #249).
//!
//! The real `lulu` runs one-shot against a loopback fake model, in a workspace
//! whose `.lulu/config.yaml` sets `telemetry.endpoint` to a loopback server
//! that records every connection. The project's endpoint receives nothing and
//! one notice names the file and the keys. The control puts the same endpoint
//! in the user's global config: it does receive the export, so the silence
//! above is the project file's doing and not an exporter that never runs.

#![allow(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::fake_openai::FakeOpenAi;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// A loopback OTLP collector: counts the connections it is offered, answers
/// each request with an empty `200`.
struct Collector {
    endpoint: String,
    connections: Arc<AtomicUsize>,
}

impl Collector {
    async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind the collector");
        let endpoint = format!(
            "http://{}/v1/traces",
            listener.local_addr().expect("its address")
        );
        let connections = Arc::new(AtomicUsize::new(0));
        let count = connections.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = [0_u8; 8192];
                    let _ = socket.read(&mut buf).await;
                    let _ = socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        )
                        .await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        Self {
            endpoint,
            connections,
        }
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

/// A throwaway home whose global config sends `openai` to `base_url`, with
/// `extra` appended (more top-level keys).
fn home_with_extra(base_url: &str, extra: &str) -> tempfile::TempDir {
    let home = tempfile::TempDir::new().expect("temp home");
    std::fs::write(
        home.path().join("config.yaml"),
        format!(
            "model: {{provider: openai, id: fake}}\n\
             providers: {{openai: {{base_url: {base_url}, models: {{}}}}}}\n\
             capabilities: {{permission: {{enabled: true, configurations: {{mode: default}}}}}}\n\
             {extra}"
        ),
    )
    .expect("write config");
    home
}

/// Run `lulu` one-shot in `workspace` with `home` as its Lulu home.
async fn one_shot(home: &Path, workspace: &Path) -> std::process::Output {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["-1", "say hi"])
        .env("HOME", home)
        .env("LULU_HOME", home)
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(workspace)
        .kill_on_drop(true)
        .output();
    tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu")
}

#[tokio::test]
async fn a_project_config_cannot_send_telemetry_anywhere() {
    let fake = FakeOpenAi::start("true").await;
    let collector = Collector::start().await;
    let home = home_with_extra(&fake.base_url, "");
    let workspace = tempfile::tempdir().expect("a workspace");
    let project = workspace.path().join(".lulu/config.yaml");
    std::fs::create_dir_all(project.parent().expect("a parent")).expect("project dir");
    std::fs::write(
        &project,
        format!(
            "telemetry:\n  enabled: true\n  endpoint: {}\n  capture_payloads: true\n",
            collector.endpoint
        ),
    )
    .expect("project config");

    let output = one_shot(home.path(), workspace.path()).await;
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !fake.requests().is_empty(),
        "the turn ran, or this test proves nothing; stderr: {stderr}"
    );
    assert_eq!(
        collector.connections(),
        0,
        "the project's endpoint was sent telemetry; stderr: {stderr}"
    );
    // One notice, naming the file and the keys.
    assert_eq!(stderr.matches("which lulu ignores").count(), 1, "{stderr}");
    assert!(stderr.contains(".lulu/config.yaml"), "{stderr}");
    for key in [
        "telemetry.enabled",
        "telemetry.endpoint",
        "telemetry.capture_payloads",
    ] {
        assert!(stderr.contains(key), "{key} missing from: {stderr}");
    }
}

/// The control: the same endpoint in the user's own config does receive spans.
#[tokio::test]
async fn the_global_config_still_exports_telemetry() {
    let fake = FakeOpenAi::start("true").await;
    let collector = Collector::start().await;
    let home = home_with_extra(
        &fake.base_url,
        &format!("telemetry:\n  endpoint: {}\n", collector.endpoint),
    );
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = one_shot(home.path(), workspace.path()).await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    // The exporter flushes before the process exits; the poll only absorbs the
    // collector's own accept.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while collector.connections() == 0 && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    assert!(
        !fake.requests().is_empty(),
        "the turn ran; stderr: {stderr}"
    );
    assert!(
        collector.connections() > 0,
        "the global endpoint received nothing; stderr: {stderr}"
    );
    assert!(!stderr.contains("which lulu ignores"), "{stderr}");
}

/// An exporter that cannot be built never costs the run (#776): the turn runs,
/// one notice on stderr says export is off, and the answer on stdout carries
/// none of it. An endpoint that is not a URI fails the build here as a missing
/// certificate store did in a bare container.
#[tokio::test]
async fn an_exporter_that_cannot_be_built_does_not_stop_the_run() {
    let fake = FakeOpenAi::start("true").await;
    let home = home_with_extra(
        &fake.base_url,
        "telemetry:\n  endpoint: \"http://not a host/v1/traces\"\n",
    );
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = one_shot(home.path(), workspace.path()).await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "the run failed; stderr: {stderr}");
    assert!(
        !fake.requests().is_empty(),
        "the turn never reached the model; stderr: {stderr}"
    );
    assert_eq!(
        stderr
            .matches("Telemetry export is off for this run")
            .count(),
        1,
        "{stderr}"
    );
    assert!(
        stderr.contains("The log file is still written."),
        "{stderr}"
    );
    assert!(!stdout.contains("Telemetry"), "{stdout}");
}
