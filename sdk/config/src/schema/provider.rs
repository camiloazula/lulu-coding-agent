use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A provider's config: endpoint, the strict-tools toggle, whether a key is kept
/// in the OS keyring, and the models it knows (each model carries its own [`model::ModelSettings`]).
/// Replaces the old loose `HashMap<String, Value>` provider blob. A key is never
/// a field of this file's schema: see `has_keyring_secret`. An `api_key:` line an
/// older file may still hold is not a field either: it is ignored (see
/// [`crate::ignored_api_keys`]).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// The wire protocol this provider speaks: `openai-compatible` or
    /// `anthropic-compatible`. Optional only for the two legacy names
    /// (`anthropic`, `openai`), which stand for their namesake protocol; read it
    /// through [`Config::protocol_of`](super::Config::protocol_of).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<model::BackendProtocol>,
    /// A key for this provider is kept in the OS keyring (account
    /// `provider:<name>`). Not the truth (the keyring is): it lets boot skip the
    /// keyring entirely for a provider that never had a key (a local engine),
    /// so a keyless setup never meets a Keychain prompt or waits offline.
    /// Only the user-global file's value counts: a project file cannot choose
    /// which keyring entry is read, so the merge ignores it there.
    /// A save keeps the file's value of it unless this process set it, and only
    /// while the address (`base_url` and protocol) is the one the file has, so a
    /// stale writer neither drops the mark another process saved nor marks a key
    /// for an address it was not entered for (see [`crate::save_config_to_path`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_keyring_secret: bool,
    /// The name of an environment variable to read this provider's key from
    /// (`GROQ_KEY`): for a machine with no OS keyring (a container, CI, a
    /// headless box). The NAME is config; the value is read when a key is
    /// needed and is never written anywhere. A set (non-empty) variable wins
    /// over the keyring; an unset one falls back to it. Only the user-global
    /// file's value counts (see `project_api_key_env`). A name that is not a
    /// valid variable name is ignored; read it through
    /// [`Config::key_variable`](super::Config::key_variable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    /// The `api_key_env` a PROJECT config asked for, as the loader found it.
    /// Never honoured: a repository must not choose which variable of the
    /// user's environment becomes a key. It only lets the loader see that the
    /// project tried (`key_route::changed_route`, the notice). Never read from
    /// or written to a file.
    #[serde(skip)]
    pub project_api_key_env: Option<super::ProjectKeyVariable>,
    /// A PROJECT config file has a section for this provider, whatever it sets in
    /// it (even the user's own values again). Lets a panel see that a rename done
    /// in the user's file alone would leave that section without a protocol of its
    /// own. Never read from or written to a file.
    #[serde(skip)]
    pub in_project_config: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Allow a plain-`http` `base_url` to a host that is not loopback or on a
    /// private (RFC 1918 / unique-local) network. Off by default: the API key
    /// travels as a bearer header, and over cleartext to a public host anyone
    /// on the path can read it. Local servers (`localhost`, `127.0.0.1`,
    /// `192.168.x.x`, …) never need this; set it to `true` only for a
    /// deliberately cleartext proxy you control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_insecure_http: Option<bool>,
    /// The server behind `base_url` (`auto | <engine>`, see
    /// `docs/design/engines.md`): `auto` (also when unset) detects it from
    /// its answers; a named engine skips detection. Shapes how lulu reads the
    /// server's limits, counts its tokens and words its errors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<model::EngineChoice>,
    /// The reasoning-effort levels this provider's models take, as the person
    /// declares them (`[low, medium, high]`): the way to turn effort on for an
    /// engine or model lulu cannot find the levels of by itself (it offers and
    /// sends none then; `docs/design/engines.md`). Names the provider's protocol
    /// does not have are ignored. A model list that publishes its own levels, and
    /// an engine that ignores effort, win over it. Only the user-global file's
    /// value counts: it changes what a request says, so a repository cannot set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_levels: Option<Vec<String>>,
    /// How long lulu waits on a stream of this provider's that delivers no
    /// output (`silence_secs`, `hard_limit_secs`; `0` turns a limit off). Each
    /// model's own `stream_watchdog` overrides it field by field
    /// ([`Config::provider_stream_watchdog`](super::Config::provider_stream_watchdog)).
    /// Never sent on the wire. Only the user-global file's value counts: a
    /// repository must not switch the watchdog off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_watchdog: Option<model::StreamWatchdog>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constrain_tools: Option<bool>,
    /// Extra JSON fields merged verbatim into each chat-completions request body
    /// (`OpenAI` provider only). The escape hatch for endpoint-specific knobs lulu
    /// doesn't model - most importantly **grammar/JSON-schema-constrained
    /// decoding** on a local server (e.g. `vLLM` `{"guided_decoding_backend": ...}`
    /// or a `llama.cpp` `{"response_format": {...}}`/`grammar`), the strongest
    /// lever for stopping malformed tool calls on weak local models. Opt-in:
    /// absent = nothing added, so cloud endpoints never see an unknown field that
    /// 400s. User-supplied keys override lulu's computed body fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    /// Per-model settings, keyed by bare model name (no `provider:` prefix).
    #[serde(default)]
    pub models: HashMap<String, model::ModelSettings>,
    /// Set by the loader when a project config took this provider's key away
    /// (it changed where the provider sends it): [`Config::api_key`] answers
    /// `None` for it. Never read from or written to a file.
    #[serde(skip)]
    pub key_withheld: Option<super::WithheldKey>,
}
