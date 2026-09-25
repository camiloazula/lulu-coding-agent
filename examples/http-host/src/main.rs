//! `cargo run -p http-host [ADDR]`: serve `POST /turn` on `ADDR` (default
//! `127.0.0.1:8787`) with the model from lulu's configuration, the local
//! file and shell tools over the current directory, and the permission gate.
//! The permission mode is never changed, so every writable call ends the run
//! deferred for the client to decide.

use std::sync::Arc;

use agent::{build_agent, BuildAgentOptions, Capability, Registry};
use anyhow::{anyhow, Context};
use capability_io::LocalIo;

const DEFAULT_ADDR: &str = "127.0.0.1:8787";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| DEFAULT_ADDR.to_string());

    let registry = Arc::new(Registry::new());
    registry.register(|_cfg| Arc::new(LocalIo::new()) as Arc<dyn Capability>);
    registry.register(|_cfg| capability_permission::register());
    let options = BuildAgentOptions {
        registry: Some(registry),
        ..BuildAgentOptions::default()
    };
    // Assembly reads the config file and runs capability factories; keep it
    // off the async workers.
    let bundle = tokio::task::spawn_blocking(move || build_agent(options))
        .await
        .context("agent build task failed")?
        .map_err(|error| anyhow!("cannot build the agent: {error}"))?;
    if bundle.model.is_none() {
        eprintln!("http-host: no model is configured; select one in `lulu` first");
    }

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("cannot listen on {addr}"))?;
    eprintln!(
        "http-host: serving POST http://{}{}",
        listener.local_addr()?,
        http_host::TURN_PATH
    );
    let bundle = Arc::new(bundle);
    // Serve until Ctrl-C, then release the capabilities' resources (the io
    // capability's shell processes) through the bundle.
    tokio::select! {
        served = http_host::serve(listener, bundle.clone()) => served?,
        signal = tokio::signal::ctrl_c() => signal?,
    }
    bundle.shutdown("exit").await;
    Ok(())
}
