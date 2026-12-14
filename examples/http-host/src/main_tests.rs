//! The host's command line: the model, its endpoint, storage and address, and refusals.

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
