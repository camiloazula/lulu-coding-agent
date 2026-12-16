//! A server's key changed in the store while it runs: restarts and kept connections.

use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext, Lifecycle};
use config::credentials::{CredentialError, CredentialStore, MemoryStore, SecretString};
use serde_json::{json, Value};

use super::secrets::{
    capability_with, counted_config, echo, starts, token, token_secret, Token, ACCOUNT, FIRST,
    SECOND,
};
use crate::server_config::parse_server_configs;

fn keep(store: &dyn CredentialStore, value: &str) {
    store
        .set(ACCOUNT, &SecretString::from(value.to_owned()))
        .unwrap();
}

// A key changed while the server runs: each gated request reads the store
// again and uses a connection whose keys match it. The values below are test
// values, and every comparison is an equality that never prints one.

/// A store whose reads can be made to fail or to wait, over a working one.
#[derive(Default)]
struct Flaky {
    inner: MemoryStore,
    failing: std::sync::atomic::AtomicBool,
    /// While set, a read waits until it is cleared.
    stalled: std::sync::Mutex<bool>,
    unstalled: std::sync::Condvar,
    /// How long each read takes, so reads of requests made together overlap.
    slow: std::sync::Mutex<std::time::Duration>,
}

impl Flaky {
    fn slow(&self, each: std::time::Duration) {
        *self.slow.lock().unwrap() = each;
    }

    fn fail(&self, failing: bool) {
        self.failing
            .store(failing, std::sync::atomic::Ordering::SeqCst);
    }

    fn stall(&self, stalled: bool) {
        *self.stalled.lock().unwrap() = stalled;
        self.unstalled.notify_all();
    }
}

impl CredentialStore for Flaky {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        let mut stalled = self.stalled.lock().unwrap();
        while *stalled {
            stalled = self.unstalled.wait(stalled).unwrap();
        }
        drop(stalled);
        let slow = *self.slow.lock().unwrap();
        std::thread::sleep(slow);
        if self.failing.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(CredentialError::Backend("scripted failure".to_owned()));
        }
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.inner.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

fn optional_token_secret() -> Value {
    json!([{"env": "FIXTURE_TOKEN", "label": "Fixture token", "optional": true}])
}

/// A required key changed while the server runs: the next call reaches a
/// server started again with the new value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_required_key_changed_while_the_server_runs_is_used_from_the_next_call() {
    let store = Arc::new(MemoryStore::new());
    keep(&*store, FIRST);
    let (cfg, file) = counted_config("changed", &token_secret());
    let capability = capability_with(store.clone(), &cfg).await;
    assert_eq!(token(&capability).await, Ok(Token::First));
    assert_eq!(token(&capability).await, Ok(Token::First));
    assert_eq!(
        starts(&file),
        1,
        "an unchanged key never restarts the server"
    );

    keep(&*store, SECOND);
    assert_eq!(token(&capability).await, Ok(Token::Second));
    assert_eq!(starts(&file), 2, "the server was started again once");
    assert_eq!(token(&capability).await, Ok(Token::Second));
    assert_eq!(starts(&file), 2);
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key set: Fixture token"]
    );
    let mut quoted = format!("401 for {SECOND}");
    redaction::scrub_text(&mut quoted);
    assert!(
        quoted == "401 for [redacted:stored_secret]",
        "the new value is learned by the redaction engine"
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// An optional key set while a server without it runs: the next call
/// reaches a server started again with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_optional_key_set_while_the_server_runs_is_used_from_the_next_call() {
    let store = Arc::new(MemoryStore::new());
    let (cfg, file) = counted_config("optional-set", &optional_token_secret());
    let capability = capability_with(store.clone(), &cfg).await;
    assert_eq!(token(&capability).await, Ok(Token::Unset));
    assert_eq!(starts(&file), 1);

    keep(&*store, FIRST);
    assert_eq!(token(&capability).await, Ok(Token::First));
    assert_eq!(starts(&file), 2);
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key set: Fixture token"]
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A required key forgotten while the server runs: the next call is refused
/// with the missing-key line, before it reaches any server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_required_key_forgotten_while_the_server_runs_refuses_the_next_call() {
    let store = Arc::new(MemoryStore::new());
    keep(&*store, FIRST);
    let (cfg, file) = counted_config("forgotten", &token_secret());
    let capability = capability_with(store.clone(), &cfg).await;
    assert_eq!(token(&capability).await, Ok(Token::First));

    store.delete(ACCOUNT).unwrap();
    let refused = echo(&capability, "env:FIXTURE_TOKEN").await.unwrap_err();
    assert_eq!(
        refused,
        "Fixture token is not set, so lulu did not call `echo` on the MCP server `fixture`: \
         set it in Settings › Integrations › fixture, or run \
         `lulu keys set \"mcp:fixture:FIXTURE_TOKEN\"` (get the Fixture token at \
         https://example.com/keys)."
    );
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key missing: Fixture token"]
    );
    assert_eq!(
        starts(&file),
        2,
        "the server with the forgotten key was closed and started again without it"
    );
    // Refused again with no restart: the running server has no key, as the
    // store does.
    assert!(echo(&capability, "env:FIXTURE_TOKEN").await.is_err());
    assert_eq!(starts(&file), 2);
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// An optional key forgotten while the server runs: the next call reaches a
/// server started again without the variable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_optional_key_forgotten_while_the_server_runs_is_unset_from_the_next_call() {
    let store = Arc::new(MemoryStore::new());
    keep(&*store, FIRST);
    let (cfg, file) = counted_config("optional-forgotten", &optional_token_secret());
    let capability = capability_with(store.clone(), &cfg).await;
    assert_eq!(token(&capability).await, Ok(Token::First));

    store.delete(ACCOUNT).unwrap();
    assert_eq!(token(&capability).await, Ok(Token::Unset));
    assert_eq!(starts(&file), 2);
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["no key (optional): Fixture token"]
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A store that fails a read says nothing about the keys: the running
/// connection serves the call, even when the value did change, and the change
/// is used once the store answers again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_read_that_fails_keeps_the_running_connection() {
    let store = Arc::new(Flaky::default());
    keep(&*store, FIRST);
    let (cfg, file) = counted_config("failing", &token_secret());
    let capability = capability_with(store.clone(), &cfg).await;
    assert_eq!(token(&capability).await, Ok(Token::First));

    keep(&*store, SECOND);
    store.fail(true);
    assert_eq!(
        token(&capability).await,
        Ok(Token::First),
        "a failed read is never a forgotten key"
    );
    assert_eq!(starts(&file), 1, "a failed read never restarts the server");
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key set: Fixture token"]
    );

    store.fail(false);
    assert_eq!(token(&capability).await, Ok(Token::Second));
    assert_eq!(starts(&file), 2);
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Two calls at once after a change: the server is started again once, and
/// both reach it with the new value.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_calls_at_once_after_a_change_restart_the_server_once() {
    let store = Arc::new(MemoryStore::new());
    keep(&*store, FIRST);
    let (cfg, file) = counted_config("concurrent", &token_secret());
    let capability = capability_with(store.clone(), &cfg).await;
    assert_eq!(token(&capability).await, Ok(Token::First));
    assert_eq!(starts(&file), 1);

    keep(&*store, SECOND);
    let (one, two) = tokio::join!(token(&capability), token(&capability));
    assert_eq!(one, Ok(Token::Second));
    assert_eq!(two, Ok(Token::Second));
    assert_eq!(starts(&file), 2, "the server was started again once");
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Two calls at once after a change, while the store is slow enough that
/// their reads overlap: the second waits for the first's read and reads the
/// store itself, so neither is served by the connection the first closes,
/// and the server is started again once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_calls_whose_reads_overlap_both_reach_the_restarted_server() {
    let store = Arc::new(Flaky::default());
    keep(&*store, FIRST);
    let (cfg, file) = counted_config("overlapping", &token_secret());
    let capability = capability_with(store.clone(), &cfg).await;
    assert_eq!(token(&capability).await, Ok(Token::First));
    assert_eq!(starts(&file), 1);

    keep(&*store, SECOND);
    store.slow(std::time::Duration::from_millis(300));
    let (one, two) = tokio::join!(token(&capability), token(&capability));
    assert_eq!(one, Ok(Token::Second));
    assert_eq!(two, Ok(Token::Second));
    assert_eq!(starts(&file), 2, "the server was started again once");
    store.slow(std::time::Duration::ZERO);
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A request that judged a connection stale after another request already
/// started the server again uses the new connection and never closes it,
/// even when what it read differs from what the new one was started with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_never_closes_a_connection_another_request_made() {
    let store = Arc::new(MemoryStore::new());
    keep(&*store, FIRST);
    let (cfg, file) = counted_config("fresh", &token_secret());
    let capability = capability_with(store.clone(), &cfg).await;
    assert_eq!(token(&capability).await, Ok(Token::First));
    let stale = capability.manager.running_serial("fixture").unwrap();

    keep(&*store, SECOND);
    assert_eq!(token(&capability).await, Ok(Token::Second));
    assert_eq!(starts(&file), 2);
    let fresh = capability.manager.running_serial("fixture").unwrap();
    assert_ne!(stale, fresh);

    // A late request that judged the first connection stale, with a read
    // that matches neither connection.
    let server_cfg = parse_server_configs(&cfg).remove("fixture").unwrap();
    let late = crate::transport::run_mcp_on_manager(
        capability.manager.clone(),
        move |manager, generation| async move {
            manager
                .restart_for_keys(
                    "fixture",
                    &server_cfg,
                    generation,
                    stale,
                    &crate::secrets::Held::default(),
                )
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        },
    );
    tokio::time::timeout(std::time::Duration::from_secs(10), late)
        .await
        .expect("the late restart did not return")
        .unwrap();
    assert_eq!(starts(&file), 2, "the fresh connection was kept");
    assert_eq!(capability.manager.running_serial("fixture"), Some(fresh));
    assert_eq!(token(&capability).await, Ok(Token::Second));
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A recheck beside one still reading waits for it (within its own bound)
/// and then reads the store itself: both see the change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recheck_beside_a_running_one_waits_for_it_and_sees_the_change() {
    use crate::secrets::{Recheck, ServerKeys};
    let keys = ServerKeys::default();
    let store = Arc::new(Flaky::default());
    keep(&*store, FIRST);
    keys.set_store(Some(store.clone()));
    let secrets: Vec<capabilities_core::SecretFromStore> =
        serde_json::from_value(token_secret()).unwrap();
    let spawn = keys
        .for_spawn(
            "fixture",
            &secrets,
            &capabilities_core::ServerEnv::unmapped("fixture"),
            |_| false,
            false,
        )
        .await;
    drop(spawn.env);
    let held = spawn.keyed.held;

    keep(&*store, SECOND);
    store.slow(std::time::Duration::from_millis(300));
    let (one, two) = tokio::join!(keys.recheck("fixture", &held), async {
        // Started while the first read runs.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        keys.recheck("fixture", &held).await
    });
    assert!(matches!(one, Recheck::Changed(_)), "{one:?}");
    assert!(matches!(two, Recheck::Changed(_)), "{two:?}");
    store.slow(std::time::Duration::ZERO);
}

/// A read that outlasts the recheck's bound keeps the running connection,
/// and while it still runs the next recheck does not start another; once it
/// ends, the store is read again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_read_that_does_not_answer_in_time_keeps_the_running_connection() {
    use crate::secrets::{Recheck, ServerKeys};
    let keys = ServerKeys::default();
    let store = Arc::new(Flaky::default());
    keep(&*store, FIRST);
    keys.set_store(Some(store.clone()));
    let secrets: Vec<capabilities_core::SecretFromStore> =
        serde_json::from_value(token_secret()).unwrap();
    let spawn = keys
        .for_spawn(
            "fixture",
            &secrets,
            &capabilities_core::ServerEnv::unmapped("fixture"),
            |_| false,
            false,
        )
        .await;
    drop(spawn.env);
    let held = spawn.keyed.held;
    assert_eq!(keys.recheck("fixture", &held).await, Recheck::Same);

    keep(&*store, SECOND);
    store.stall(true);
    // A failed assertion below must not leave a read waiting forever, which
    // the test's runtime would wait for as it drops.
    struct Unstall(Arc<Flaky>);
    impl Drop for Unstall {
        fn drop(&mut self) {
            self.0.stall(false);
        }
    }
    let unstall = Unstall(Arc::clone(&store));
    let started = std::time::Instant::now();
    assert_eq!(keys.recheck("fixture", &held).await, Recheck::Unknown);
    assert!(started.elapsed() >= crate::secrets::RECHECK_TIMEOUT);
    let again = std::time::Instant::now();
    assert_eq!(
        keys.recheck("fixture", &held).await,
        Recheck::Unknown,
        "a read still running is not joined by another"
    );
    assert!(again.elapsed() < crate::secrets::RECHECK_TIMEOUT);

    drop(unstall);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match keys.recheck("fixture", &held).await {
            Recheck::Changed(_) => break,
            Recheck::Unknown if std::time::Instant::now() < deadline => {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            other => panic!("the change was not seen: {other:?}"),
        }
    }
}

/// A small MCP server over streamable HTTP, answering JSON: `initialize`,
/// `tools/list` (one `echo` tool) and `tools/call`. Each call's
/// `Authorization` header is kept, in order, for the test to compare.
async fn http_mcp_server() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&calls);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let head_end = loop {
                    let Ok(read) = stream.read(&mut chunk).await else {
                        return;
                    };
                    if read == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..read]);
                    if let Some(at) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
                        break at + 4;
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                let header = |name: &str| {
                    head.lines().find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.trim()
                            .eq_ignore_ascii_case(name)
                            .then(|| value.trim().to_owned())
                    })
                };
                let length: usize = header("content-length")
                    .and_then(|length| length.parse().ok())
                    .unwrap_or(0);
                while buf.len() < head_end + length {
                    let Ok(read) = stream.read(&mut chunk).await else {
                        return;
                    };
                    if read == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..read]);
                }
                let reply = |status: &str, body: &str| {
                    format!(
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                };
                let response = if head.starts_with("POST") {
                    let request: Value = serde_json::from_slice(&buf[head_end..head_end + length])
                        .unwrap_or_default();
                    let method = request["method"].as_str().unwrap_or_default();
                    match request.get("id") {
                        None => reply("202 Accepted", ""),
                        Some(id) => {
                            let result = match method {
                                "initialize" => json!({
                                    "protocolVersion": request["params"]["protocolVersion"],
                                    "capabilities": {"tools": {}},
                                    "serverInfo": {"name": "lulu-test-http", "version": "1"},
                                }),
                                "tools/list" => json!({"tools": [{
                                    "name": "echo",
                                    "description": "Echo.",
                                    "inputSchema": {"type": "object"},
                                }]}),
                                "tools/call" => {
                                    seen.lock()
                                        .unwrap()
                                        .push(header("authorization").unwrap_or_default());
                                    json!({"content": [{"type": "text", "text": "ok"}]})
                                }
                                _ => json!({}),
                            };
                            reply(
                                "200 OK",
                                &json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string(),
                            )
                        }
                    }
                } else {
                    reply("405 Method Not Allowed", "")
                };
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    (url, calls)
}

/// An HTTP server's `bearer_token_env` from the store: a token changed
/// while the server runs is sent from the next request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bearer_token_changed_in_the_store_is_sent_from_the_next_request() {
    let (url, calls) = http_mcp_server().await;
    let store = Arc::new(MemoryStore::new());
    let account = "mcp:gateway:GATEWAY_TOKEN";
    store
        .set(account, &SecretString::from(FIRST.to_owned()))
        .unwrap();
    let cfg: config::Config = serde_json::from_value(json!({
        "capabilities": {"mcp": {"configurations": {"servers": {"gateway": {
            "transport": "http",
            "url": url,
            "bearer_token_env": "GATEWAY_TOKEN",
            "startup_timeout_secs": 5,
            "tool_timeout_secs": 5,
        }}}}}
    }))
    .unwrap();
    let capability = capability_with(store.clone(), &cfg).await;
    let call = || async {
        let tools = capability.tools();
        let call_tool = tools
            .iter()
            .find(|tool| tool.def.name == "mcp_call_tool")
            .unwrap();
        (call_tool.handler)(
            CapabilityContext::detached(),
            json!({"server": "gateway", "tool": "echo", "arguments": {}}),
        )
        .await
    };
    let sent = |at: usize, value: &str| {
        calls.lock().unwrap().get(at).map(String::as_str) == Some(&*format!("Bearer {value}"))
    };
    call().await.unwrap();
    assert!(sent(0, FIRST), "the first call carried the stored token");

    store
        .set(account, &SecretString::from(SECOND.to_owned()))
        .unwrap();
    call().await.unwrap();
    assert!(sent(1, SECOND), "the next call carried the new token");
    call().await.unwrap();
    assert!(sent(2, SECOND));
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}
