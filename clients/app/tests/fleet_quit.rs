//! Quitting ends a folder's MCP servers even when no agent is left to do it
//! (every session was closed): a browser plugin's server, and the Chrome it
//! started, do not outlive the app (`fleet.rs`, `Fleet::shutdown`).
//!
//! The MCP capability publishes the servers the user's global config names,
//! so this runs as a program of its own: it makes a temporary folder the Lulu
//! home before anything reads one, writes the server there, and never reads
//! the developer's own `~/.lulu`.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    reason = "a test: a failed step fails it loudly"
)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent::capabilities_core::Capability;
use agent::{Config, StorageDirs};
use lulu_app::bridge::Bridge;
use lulu_app::fleet::Fleet;
use lulu_app::settings::Saver;

fn main() {
    // First, as in the app's own `main` (`docs/design/sandbox.md`).
    lulu_sdk::capabilities::io::sandbox::enter();
    quitting_with_no_agent_left_still_ends_the_mcp_servers();
    println!("fleet_quit: ok");
}

fn quitting_with_no_agent_left_still_ends_the_mcp_servers() {
    let here = tempfile::tempdir().unwrap();
    let home = here.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    StorageDirs::set_lulu_home_override(&home).expect("nothing picked a Lulu home first");
    let storage = StorageDirs::at(&home);
    let config = config_at(&home);
    let saver = Arc::new(Saver::new(
        config.clone(),
        config.clone(),
        agent::config_writer::ConfigWriter::new(home.join("saved.yaml")),
    ));

    let bridge = Bridge::new().unwrap();
    let mcp = capability_mcp::McpCapability::shared();
    let configured = Arc::clone(&mcp);
    bridge
        .block_on_for(Duration::from_mins(1), async move {
            configured.configure(&config);
        })
        .unwrap();
    assert_eq!(mcp.server_statuses().len(), 1, "the server is configured");

    let fleet = Fleet::new(
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        Arc::clone(&mcp),
        saver,
        storage,
        here.path(),
    );
    assert_eq!(fleet.running(), 0);
    bridge
        .block_on_for(
            Duration::from_mins(1),
            async move { fleet.shutdown().await },
        )
        .unwrap();
    assert!(mcp.server_statuses().is_empty(), "the servers were ended");
}

/// The Lulu home's global config: a model the agent never reaches, and one
/// MCP server nothing listens on.
fn config_at(home: &Path) -> Config {
    let file = home.join("config.yaml");
    std::fs::write(
        &file,
        "model: {provider: openai, id: fake}\n\
         providers: {openai: {base_url: 'http://127.0.0.1:9/v1', models: {}}}\n\
         capabilities:\n  mcp:\n    configurations:\n      servers:\n        \
         gateway: {transport: http, url: 'http://127.0.0.1:1'}\n",
    )
    .unwrap();
    agent::config::load_config_files(&file, None).unwrap()
}
