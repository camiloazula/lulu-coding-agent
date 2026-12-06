//! What the log says of a configured server nothing listens on, or one that
//! went away: one warning from lulu, naming the server and its address.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::Layer;

use capabilities_core::Capability as _;

use super::{fixture_config, wait_for_refresh};
use crate::manager::{configure_mcp_state, publish_refresh_result, McpManager, McpState};
use crate::server_config::parse_server_configs;
use crate::transport::{run_mcp_on_manager, warn_unavailable};
use crate::McpCapability;

/// Every warning logged since the capture was installed, as its fields.
/// Discovery runs on the capability's own runtime, so a per-thread subscriber
/// would not see it: the capture is the process's one subscriber, and a test
/// reads the events of its own server by the server's name. Only warnings are
/// kept, so it does not grow with every debug event of every test.
static WARNINGS: Mutex<Vec<BTreeMap<String, String>>> = Mutex::new(Vec::new());

struct Collect<'a>(&'a mut BTreeMap<String, String>);

impl Visit for Collect<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
}

struct Capture;

impl<S: tracing::Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        if *event.metadata().level() != tracing::Level::WARN {
            return;
        }
        let mut fields = BTreeMap::new();
        event.record(&mut Collect(&mut fields));
        WARNINGS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(fields);
    }
}

fn install_capture() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Capture))
            .expect("no other test installs a global subscriber");
    });
}

/// The warnings about the server named `name`.
fn warnings_about(name: &str) -> Vec<BTreeMap<String, String>> {
    WARNINGS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|fields| fields.get("mcp.server").map(String::as_str) == Some(name))
        .cloned()
        .collect()
}

/// A port that was free a moment ago: nothing listens on it now.
fn nothing_listens() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn http_config(name: &str, url: &str) -> config::Config {
    serde_yaml::from_str(&format!(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        {name}:
          transport: http
          url: {url}
"
    ))
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_nothing_listens_on_is_warned_about_once_with_its_name_and_address() {
    install_capture();
    let port = nothing_listens();
    // A token in the user info and one in the query: neither is for the log.
    let url = format!("http://user:hunter2@127.0.0.1:{port}/mcp?token=SECRET-TOKEN");
    let capability = McpCapability::default();
    configure_mcp_state(
        &http_config("quiet-gateway", &url),
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;

    let ours = warnings_about("quiet-gateway");
    assert_eq!(ours.len(), 1, "one line for the server: {ours:?}");
    let fields = &ours[0];
    let shown = format!("http://127.0.0.1:{port}/mcp");
    assert_eq!(fields["address"], shown);
    let message = &fields["message"];
    assert!(message.contains("quiet-gateway"), "{message}");
    assert!(message.contains(&shown), "{message}");
    assert!(message.contains("not available"), "{message}");
    for (name, value) in fields {
        for secret in ["hunter2", "SECRET-TOKEN"] {
            assert!(!value.contains(secret), "{secret} in {name}: {value}");
        }
    }

    // The status row still carries the reason, as before.
    let statuses = capability.server_statuses();
    assert!(
        statuses[0].status.starts_with("error: "),
        "{}",
        statuses[0].status
    );
}

/// A discovery that a newer configuration replaced says nothing of its
/// servers: they may be up.
#[test]
fn a_discovery_a_newer_config_replaced_says_nothing_about_its_servers() {
    install_capture();
    let manager = McpManager::new();
    let state = std::sync::RwLock::new(McpState::default());
    let stale = parse_server_configs(&http_config("stale-gateway", "http://127.0.0.1:1"));
    let current = parse_server_configs(&http_config("current-gateway", "http://127.0.0.1:2"));
    let stale_job = manager.begin_configure(&state, stale, true, true).unwrap();
    let current_job = manager
        .begin_configure(&state, current, true, true)
        .unwrap();
    let failed = |server: &str| {
        let mut inventory = crate::Inventory::default();
        inventory
            .errors
            .insert(server.to_string(), "connection refused".to_string());
        inventory
    };

    assert!(!publish_refresh_result(
        &state,
        &stale_job,
        Ok(failed("stale-gateway"))
    ));
    assert!(warnings_about("stale-gateway").is_empty());

    assert!(publish_refresh_result(
        &state,
        &current_job,
        Ok(failed("current-gateway"))
    ));
    assert_eq!(warnings_about("current-gateway").len(), 1);
}

/// A bare "connection closed" says nothing of why; the transport's own reason
/// is in a log line lulu's logger leaves out unless asked.
#[test]
fn a_bare_connection_closed_points_at_the_transports_own_reason() {
    install_capture();
    warn_unavailable(
        "closing-gateway",
        "http://127.0.0.1:9/mcp",
        "connection closed: initialize response",
    );
    warn_unavailable(
        "refusing-gateway",
        "http://127.0.0.1:9/mcp",
        "HTTP 500: broken",
    );

    let closing = warnings_about("closing-gateway");
    assert!(
        closing[0]["message"].contains("logger.level: info,rmcp=error"),
        "{closing:?}"
    );
    let refusing = warnings_about("refusing-gateway");
    assert!(!refusing[0]["message"].contains("rmcp"), "{refusing:?}");
}

/// A server that drops its connection mid-session is said once when the next
/// request finds it so and connects again: the transport worker's own error
/// for it is not in the log.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_connection_is_said_once_when_the_next_request_connects_again() {
    install_capture();
    let capability = McpCapability::default();
    let cfg = fixture_config();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    assert!(warnings_about("fixture")
        .iter()
        .all(|fields| !fields["message"].contains("dropped")));

    capability.manager.close_and_keep("fixture").await;
    let server_cfg = parse_server_configs(&cfg)
        .remove("fixture")
        .expect("fixture server config");
    for _ in 0..2 {
        let server_cfg = server_cfg.clone();
        tokio::time::timeout(
            Duration::from_secs(10),
            run_mcp_on_manager(
                capability.manager.clone(),
                move |manager, generation| async move {
                    manager
                        .peer_for_generation("fixture", &server_cfg, generation)
                        .await
                        .map(|_| ())
                },
            ),
        )
        .await
        .expect("connects again in time")
        .expect("connects again");
    }

    let dropped: Vec<_> = warnings_about("fixture")
        .into_iter()
        .filter(|fields| fields["message"].contains("dropped its connection"))
        .collect();
    assert_eq!(dropped.len(), 1, "said once: {dropped:?}");
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}
