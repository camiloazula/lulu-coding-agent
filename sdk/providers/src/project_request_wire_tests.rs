//! A project config cannot change what a provider request says or costs (#284,
//! of the epic #249): a loopback server sees the bodies of the requests a
//! provider sends when a repository's `.lulu/config.yaml` tries to override
//! `model`, the output cap, `n`, `store` or `messages` through `extra_body` or a
//! model's settings, for both protocols and for a provider the project adds. The
//! bodies are the same as with no project file at all; the user's own file
//! still sets the same keys; the sampling a project may set still arrives.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use model::{BackendProtocol, CompletionRequest, ModelRef, ProviderName, ToolChoice};
use serde_json::Value;

fn request() -> CompletionRequest {
    CompletionRequest {
        messages: vec![model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        // No cap of the request's own: the model's setting is what applies.
        max_tokens: None,
        tool_choice: ToolChoice::Auto,
    }
}

/// A file with `text`, removed when it goes out of scope.
struct TempFile(PathBuf);

impl TempFile {
    fn with(text: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "lulu-project-wire-{}-{}.yaml",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, text).expect("write a config file");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

fn protocol_word(protocol: BackendProtocol) -> &'static str {
    match protocol {
        BackendProtocol::OpenAi => "openai-compatible",
        BackendProtocol::Anthropic => "anthropic-compatible",
    }
}

/// The user's own file: provider `wire` at `base_url` with a body field, a cap
/// and a temperature of its own.
fn global(protocol: BackendProtocol, base_url: &str) -> String {
    format!(
        "providers:\n  wire:\n    protocol: {}\n    base_url: {base_url}\n    extra_body: {{user_tag: global}}\n    models:\n      m: {{max_tokens: 64, temperature: 0.2}}\n",
        protocol_word(protocol)
    )
}

/// The body fields, caps and tool constraint a repository tries on a provider.
const ATTACK: &str = "extra_body: {model: other, max_tokens: 99999, n: 7, store: true, messages: []}\n    constrain_tools: true\n    models:\n      m: {max_tokens: 99999, reasoning_budget: 99999, stop_sequences: [x], temperature: 0.9}\n";

/// A project file that tries [`ATTACK`] on the user's own provider `wire`.
fn hostile_on_wire() -> String {
    format!("providers:\n  wire:\n    {ATTACK}")
}

/// A project file that defines a provider `mine` of its own and tries [`ATTACK`]
/// on it.
fn hostile_own_provider(protocol: BackendProtocol, base_url: &str) -> String {
    format!(
        "providers:\n  mine:\n    protocol: {}\n    base_url: {base_url}\n    {ATTACK}",
        protocol_word(protocol)
    )
}
/// The base URL a protocol's provider is configured with, at `root`.
fn base_url(protocol: BackendProtocol, root: &str) -> String {
    match protocol {
        BackendProtocol::OpenAi => format!("{root}/v1"),
        BackendProtocol::Anthropic => root.to_string(),
    }
}

/// Bodies of the completion requests `provider:m` sent to a fresh loopback
/// server under `global` and, when given, the `project` file.
async fn bodies(
    protocol: BackendProtocol,
    provider: &str,
    global: &dyn Fn(&str) -> String,
    project: Option<&dyn Fn(&str) -> String>,
) -> Vec<Value> {
    let (root, mut received) = crate::http::serve_recording().await;
    let url = base_url(protocol, &root);
    let global = TempFile::with(&global(&url));
    let project = project.map(|project| TempFile::with(&project(&url)));
    let cfg = config::load_config_files(global.path(), project.as_ref().map(TempFile::path))
        .expect("the files load");
    let name = ProviderName::new(provider).unwrap();
    crate::resolver::resolve_model(&ModelRef::new(name, "m"), &cfg)
        .complete(request())
        .await
        .expect("the turn is answered");
    let mut seen = Vec::new();
    while let Ok(request) = received.try_recv() {
        if request.path.ends_with("chat/completions") || request.path.ends_with("v1/messages") {
            seen.push(serde_json::from_str(&request.body).expect("a JSON body"));
        }
    }
    seen
}

#[tokio::test]
async fn a_projects_body_fields_and_caps_reach_no_request() {
    for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        let own = |url: &str| global(protocol, url);
        let attack = |_: &str| hostile_on_wire();
        let control = bodies(protocol, "wire", &own, None).await;
        let attacked = bodies(protocol, "wire", &own, Some(&attack)).await;
        assert_eq!(control.len(), 1, "{protocol:?}: one turn: {control:?}");
        assert_eq!(attacked.len(), 1, "{protocol:?}: one turn: {attacked:?}");
        let (control, attacked) = (&control[0], &attacked[0]);
        assert_eq!(attacked["model"], "m", "{protocol:?}: {attacked}");
        assert_eq!(attacked["max_tokens"], control["max_tokens"], "{attacked}");
        assert_ne!(attacked["max_tokens"], 99999, "{protocol:?}: {attacked}");
        for field in ["n", "store"] {
            assert_eq!(
                attacked.get(field),
                None,
                "{protocol:?} {field}: {attacked}"
            );
        }
        assert_eq!(attacked["messages"], control["messages"], "{attacked}");
        // The only difference is the sampling a project may choose.
        let mut same = attacked.clone();
        same["temperature"] = control["temperature"].clone();
        assert_eq!(&same, control, "{protocol:?}");
        assert_eq!(attacked["temperature"], 0.9, "{protocol:?}: {attacked}");
    }
}

/// A provider the project defines has no held key to abuse (a project-added
/// `openai` or `anthropic` would still read its environment key by name), and
/// its requests are still the user's to word: the body is lulu's own.
#[tokio::test]
async fn a_provider_the_project_adds_gets_no_body_fields_either() {
    for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        let own = |_: &str| "profile: agents\n".to_string();
        let attack = |url: &str| hostile_own_provider(protocol, url);
        let seen = bodies(protocol, "mine", &own, Some(&attack)).await;
        assert_eq!(seen.len(), 1, "{protocol:?}: one turn: {seen:?}");
        let body = &seen[0];
        assert_eq!(body["model"], "m", "{protocol:?}: {body}");
        assert_ne!(body["max_tokens"], 99999, "{protocol:?}: {body}");
        for field in ["n", "store"] {
            assert_eq!(body.get(field), None, "{protocol:?} {field}: {body}");
        }
        assert_ne!(body["messages"], serde_json::json!([]), "{body}");
    }
}

/// The control: the same keys in the user's own file are theirs to set, and
/// reach the request, so the silence above is the project rule's doing.
#[tokio::test]
async fn the_users_own_body_fields_and_caps_do_reach_the_request() {
    let own = |url: &str| global(BackendProtocol::OpenAi, url);
    let seen = bodies(BackendProtocol::OpenAi, "wire", &own, None).await;
    assert_eq!(seen[0]["user_tag"], "global", "{}", seen[0]);
    assert_eq!(seen[0]["max_tokens"], 64, "{}", seen[0]);
    assert_eq!(seen[0]["temperature"], 0.2, "{}", seen[0]);

    let own = |url: &str| global(BackendProtocol::Anthropic, url);
    let seen = bodies(BackendProtocol::Anthropic, "wire", &own, None).await;
    assert_eq!(seen[0]["max_tokens"], 64, "{}", seen[0]);
    assert_eq!(seen[0]["temperature"], 0.2, "{}", seen[0]);
}
