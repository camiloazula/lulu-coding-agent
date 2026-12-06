//! What the log says of a configured server nothing listens on: one warning
//! from lulu, naming the server and its address.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Mutex, OnceLock, PoisonError};

use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::Layer;

use super::wait_for_refresh;
use crate::manager::configure_mcp_state;
use crate::McpCapability;

/// Every event logged since the capture was installed, as its level and
/// fields. Discovery runs on the capability's own runtime, so a per-thread
/// subscriber would not see it: the capture is the process's one subscriber,
/// and a test reads the events of its own server by the server's name.
static EVENTS: Mutex<Vec<(tracing::Level, BTreeMap<String, String>)>> = Mutex::new(Vec::new());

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
        let mut fields = BTreeMap::new();
        event.record(&mut Collect(&mut fields));
        EVENTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((*event.metadata().level(), fields));
    }
}

fn install_capture() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Capture))
            .expect("no other test installs a global subscriber");
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_nothing_listens_on_is_warned_about_once_with_its_name_and_address() {
    install_capture();
    // A port that was free a moment ago: nothing listens on it now.
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let url = format!("http://127.0.0.1:{port}");
    let cfg: config::Config = serde_yaml::from_str(&format!(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        quiet-gateway:
          transport: http
          url: {url}
"
    ))
    .unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;

    let ours: Vec<_> = EVENTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(_, fields)| fields.get("mcp.server").map(String::as_str) == Some("quiet-gateway"))
        .cloned()
        .collect();
    assert_eq!(ours.len(), 1, "one line for the server: {ours:?}");
    let (level, fields) = &ours[0];
    assert_eq!(*level, tracing::Level::WARN);
    assert_eq!(fields["address"], url);
    let message = &fields["message"];
    assert!(message.contains("quiet-gateway"), "{message}");
    assert!(message.contains(&url), "{message}");
    assert!(message.contains("not available"), "{message}");

    // The status row still carries the reason, as before.
    let statuses = capability.server_statuses();
    assert!(
        statuses[0].status.starts_with("error: "),
        "{}",
        statuses[0].status
    );
}
