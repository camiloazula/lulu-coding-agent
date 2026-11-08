//! `cargo run -p http-host -- --model PROVIDER:ID [--base-url URL]
//! [--storage DIR] [ADDR]`: serve `POST /turn` on `ADDR` (default
//! `127.0.0.1:8787`; it must be a loopback address) with that model, the
//! local file and shell tools over the current directory, and the permission
//! gate.
//!
//! The agent is described in code through `agent::Agent::builder`: no
//! configuration file is read, and what the agent stores goes under
//! `--storage`, or a temporary directory removed on exit. The provider's API
//! key comes from its environment variable (`OPENAI_API_KEY`,
//! `ANTHROPIC_API_KEY`); a local server needs none.
//! The host keeps no session, so each turn runs in the `manual` permission
//! mode (`http_host::host_config`): every writable call (bar a shell line
//! that only reads inside the workspace) ends the run deferred for the client
//! to decide.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent::{Agent, AgentBuilder, BackendProtocol, ModelRef, ProviderConfig};
use anyhow::{anyhow, bail, Context};
use capability_io::LocalIo;

const DEFAULT_ADDR: &str = "127.0.0.1:8787";

const USAGE: &str = "usage: http-host --model PROVIDER:ID [--base-url URL] \
[--protocol openai-compatible|anthropic-compatible] [--storage DIR] [ADDR]";

/// The command line.
#[derive(Debug)]
struct Args {
    addr: SocketAddr,
    model: ModelRef,
    base_url: Option<String>,
    /// The wire protocol of `--model`'s provider; only the names `anthropic`
    /// and `openai` can leave it out.
    protocol: Option<BackendProtocol>,
    storage: Option<PathBuf>,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> anyhow::Result<Args> {
    let mut addr = None;
    let mut model = None;
    let mut base_url = None;
    let mut protocol = None;
    let mut storage = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| {
            args.next()
                .ok_or_else(|| anyhow!("{flag} needs a value\n{USAGE}"))
        };
        match arg.as_str() {
            "--model" => {
                let text = value("--model")?;
                model = Some(
                    text.parse::<ModelRef>()
                        .map_err(|error| anyhow!("`{text}` is not a model: {error}"))?,
                );
            }
            "--base-url" => base_url = Some(value("--base-url")?),
            "--protocol" => {
                let text = value("--protocol")?;
                protocol = Some(
                    text.parse::<BackendProtocol>()
                        .map_err(|error| anyhow!("{error}\n{USAGE}"))?,
                );
            }
            "--storage" => storage = Some(PathBuf::from(value("--storage")?)),
            flag if flag.starts_with('-') => bail!("unknown option `{flag}`\n{USAGE}"),
            _ if addr.is_none() => addr = Some(arg),
            _ => bail!("unexpected argument `{arg}`\n{USAGE}"),
        }
    }
    let addr = addr.unwrap_or_else(|| DEFAULT_ADDR.to_string());
    let addr: SocketAddr = addr
        .parse()
        .with_context(|| format!("`{addr}` is not an address such as {DEFAULT_ADDR}"))?;
    // The host has no authentication: whoever reaches it runs tools in this
    // directory. Keep it on this machine.
    if !addr.ip().is_loopback() {
        bail!("refusing to listen on {addr}: use a loopback address such as 127.0.0.1 or [::1]");
    }
    Ok(Args {
        addr,
        model: model.ok_or_else(|| anyhow!("name the model with --model\n{USAGE}"))?,
        base_url,
        protocol,
        storage,
    })
}

/// The host's agent, in code: local file and shell tools over the current
/// directory, the permission gate, the model at its endpoint, and storage
/// under `storage`.
fn host_agent(args: &Args, storage: &Path) -> AgentBuilder {
    let mut builder = Agent::builder()
        .config(http_host::host_config())
        .capability(LocalIo::new())
        .capability_arc(capability_permission::register())
        .storage_dir(storage);
    if args.base_url.is_some() || args.protocol.is_some() {
        builder = builder.provider(
            args.model.provider.clone(),
            ProviderConfig {
                protocol: args.protocol,
                base_url: args.base_url.clone(),
                ..ProviderConfig::default()
            },
        );
    }
    builder.model(args.model.clone())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // First: the host is also the launcher of the sandbox its `bash`
    // commands run in (`docs/design/sandbox.md`).
    capability_io::sandbox::enter();
    let args = parse_args(std::env::args().skip(1))?;
    // With no `--storage`, a temporary directory that lives as long as the
    // host.
    let temporary = match &args.storage {
        Some(_) => None,
        None => Some(tempfile::tempdir().context("cannot create a storage directory")?),
    };
    let storage = args
        .storage
        .clone()
        .or_else(|| temporary.as_ref().map(|dir| dir.path().to_path_buf()))
        .context("no storage directory")?;

    let builder = host_agent(&args, &storage);
    // Assembly runs capability factories; keep it off the async workers.
    let bundle = tokio::task::spawn_blocking(move || builder.build())
        .await
        .context("agent build task failed")?
        .map_err(|error| anyhow!("cannot build the agent: {error}"))?;

    let listener = tokio::net::TcpListener::bind(args.addr)
        .await
        .with_context(|| format!("cannot listen on {}", args.addr))?;
    eprintln!(
        "http-host: serving POST http://{}{} with {}, storing under {}",
        listener.local_addr()?,
        http_host::TURN_PATH,
        args.model,
        storage.display()
    );
    let bundle = Arc::new(bundle);
    // Serve until Ctrl-C, then release the capabilities' resources (the io
    // capability's shell processes) through the bundle.
    tokio::select! {
        served = http_host::serve(listener, bundle.clone()) => served?,
        signal = tokio::signal::ctrl_c() => signal?,
    }
    bundle
        .shutdown(agent::ShutdownBoundary::AgentShutdown)
        .await;
    drop(temporary);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> anyhow::Result<Args> {
        parse_args(args.iter().map(ToString::to_string))
    }

    #[test]
    fn the_command_line_names_the_model_endpoint_storage_and_address() {
        let args = parse(&[
            "--model",
            "openai:local-model",
            "--base-url",
            "http://127.0.0.1:8000/v1",
            "--storage",
            "/tmp/host",
            "[::1]:9000",
        ])
        .expect("a full command line");
        assert_eq!(args.model.to_string(), "openai:local-model");
        assert_eq!(args.base_url.as_deref(), Some("http://127.0.0.1:8000/v1"));
        assert_eq!(args.storage.as_deref(), Some(Path::new("/tmp/host")));
        assert_eq!(args.addr.to_string(), "[::1]:9000");

        let defaults = parse(&["--model", "openai:local-model"]).expect("a model alone");
        assert_eq!(defaults.addr.to_string(), DEFAULT_ADDR);
        assert!(defaults.base_url.is_none() && defaults.storage.is_none());
    }

    /// A provider with its own name says which protocol it speaks.
    #[test]
    fn a_named_provider_carries_its_protocol_into_the_agent() {
        let storage = tempfile::tempdir().expect("a storage directory");
        // `--protocol` alone is enough to declare the provider.
        let args = parse(&[
            "--model",
            "Local Llama:m",
            "--protocol",
            "openai-compatible",
        ])
        .expect("a command line");
        assert_eq!(args.protocol, Some(BackendProtocol::OpenAi));
        let bundle = host_agent(&args, storage.path())
            .build()
            .expect("the agent builds");
        let name = agent::ProviderName::new("Local Llama").unwrap();
        assert_eq!(
            bundle.config.protocol_of(&name),
            Some(BackendProtocol::OpenAi)
        );
        let error = parse(&["--model", "openai:m", "--protocol", "grpc"])
            .expect_err("an unknown protocol")
            .to_string();
        assert!(
            error.contains("grpc") && error.contains("openai-compatible"),
            "{error}"
        );
    }

    #[test]
    fn the_command_line_refuses_what_it_cannot_serve() {
        for (args, expected) in [
            (&["127.0.0.1:1"][..], "--model"),
            (&["--model", "nonsense"][..], "is not a model"),
            (&["--model"][..], "needs a value"),
            (
                &["--model", "openai:m", "0.0.0.0:80"][..],
                "refusing to listen",
            ),
            (
                &["--model", "openai:m", "--port", "1"][..],
                "unknown option",
            ),
            (
                &["--model", "openai:m", "127.0.0.1:1", "x"][..],
                "unexpected argument",
            ),
        ] {
            let error = parse(args).expect_err("refused").to_string();
            assert!(error.contains(expected), "{args:?}: {error}");
        }
    }

    #[test]
    fn the_host_agent_builds_from_code_with_temporary_storage() {
        let storage = tempfile::tempdir().expect("a storage directory");
        let args = parse(&[
            "--model",
            "openai:local-model",
            "--base-url",
            "http://127.0.0.1:8000/v1",
        ])
        .expect("a command line");
        let bundle = host_agent(&args, storage.path())
            .build()
            .expect("the agent builds");
        assert_eq!(
            bundle.storage().map(agent::StorageDirs::root),
            Some(storage.path())
        );
        assert_eq!(bundle.capability_count(), 2);
        assert_eq!(bundle.model.as_ref(), Some(&args.model));
        // Only what the command line gave: no configuration file was read.
        assert_eq!(bundle.config.providers.len(), 1);
        assert_eq!(
            bundle.config.providers[&agent::ProviderName::openai()]
                .base_url
                .as_deref(),
            Some("http://127.0.0.1:8000/v1")
        );
        assert!(bundle.config.model.is_none());
    }
}
