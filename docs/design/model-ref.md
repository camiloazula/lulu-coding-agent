# Structured model selection (`ModelRef`) and named providers

Status: implemented. Epic #172 (named providers) rewrote the provider half of
this design; the structured-selection half is unchanged in spirit.

## Two words that used to be one

lulu has two **wire protocols** and any number of **providers** on top of them:

- `model::BackendProtocol` is the wire protocol: `Anthropic` (config spelling
  `anthropic-compatible`) or `OpenAi` (`openai-compatible`). It is a closed enum.
  Protocol logic (how a request is shaped, which effort levels exist, which
  engines can serve an endpoint) keys on its variants.
- `model::ProviderName` is the name a *user* gave a configured provider:
  `Local Ollama`, `Work OpenAI`, `Groq`. It is user data. It is 1–64 characters
  from `[A-Za-z0-9 ._-]`, has no leading or trailing space, never contains `:`
  (the colon separates a provider from a model id in `Groq:llama-3.3-70b`), and is
  case-sensitive. Deserializing validates, so a bad key in a hand-edited config is
  a load error that names it. Code never branches on a name string, with one
  exception: `ProviderName::legacy_protocol` (below).

```yaml
# ~/.lulu/config.yaml
model:
  provider: Groq            # the provider's NAME
  id: llama-3.3-70b-versatile

providers:
  openai:                   # a default name: no `protocol` needed (it means openai-compatible)
    has_keyring_secret: true  # the key itself is in the OS keyring, never in this file
  Groq:
    protocol: openai-compatible
    base_url: https://api.groq.com/openai/v1
    api_key_env: GROQ_KEY      # read the key from this variable (the name only; it wins over the keyring)
    models:
      llama-3.3-70b-versatile:   # key stays the BARE id
        max_tokens: 2048
  Work Claude:
    protocol: anthropic-compatible
    base_url: https://claude.example/v1
```

`Config.providers` is a `BTreeMap<ProviderName, ProviderConfig>`. A provider's
protocol is `Config::protocol_of(name)`: its entry's `protocol`, else the protocol
the two default names `anthropic` and `openai` stand for (so `model: openai:gpt-5`
needs no `protocol`), else `None`. A provider with an entry whose protocol is `None` is a
**load-time error** naming it (`provider "Groq" has no protocol; set protocol:
openai-compatible or anthropic-compatible`); the check runs on the merged
global ⊕ project view, so a project file may restate a global provider without
repeating its protocol, and a save refuses a document that would not load back.
A name with no entry at all is only an error when something tries to use it
(`providers::resolver::protocol_for`: "no provider named …", listing the
configured ones).

The top-level `model:` is the one pick a project config keeps (a cost lever by design, inside the
user's own caps): a provider it names that neither config file defines fails at the first request with
the configured names, except `anthropic` and `openai`, which reach their official endpoints with
your environment key; nothing else changes (#287).

`Config::provider_names()` lists the configured names: the Providers tab owns the
list, so a name with no entry is not offered (`anthropic` and `openai` still
resolve with no entry, by their names alone).

Two things stay keyed by **name**, not protocol: a provider's own settings (key,
`base_url`, engine, `constrain_tools`, `extra_body`, models) and the chosen
reasoning effort (`capabilities.thinking.configurations[<name>]`, with the legacy
keys unchanged). Two things stay keyed by **protocol and endpoint**, never name,
so two names at one endpoint share them: engine detection and learned limits
(`providers::engine::EndpointKey`, `context_window::CacheKey`).

Keys never leave a provider: the `ANTHROPIC_API_KEY` / `OPENAI_API_KEY`
environment fallbacks apply only to the providers *named* `anthropic` / `openai`
(`config::api_key_env_var`), so an `OpenAI` key is never sent to a `Groq`
endpoint; any provider may name a variable of its own (`api_key_env`). A key in
the OS keyring is bound to the address it was entered for, and a project config
cannot move it (SECURITY.md, "What a project's config may set").

## Problem the structured selection solves

"Which model" used to be carried as a flat `provider:model` string and recovered
by `split_once(':')`. The provider is *data we already have* at every point where
the string is built — we discarded it and then guessed it back. Three failure
modes, all observed:

1. **Model names legitimately contain colons.** Ollama uses `qwen3:latest`, and
   other local servers ship ids such as `qwen2.5-14b-instruct-gpu:4`. A bare name
   passed to a prefix parser has its own colon read as the provider separator.
2. **There was a silent-guess arm.** A colon-free unrecognised string became
   `Anthropic`, which shipped the *Anthropic* reasoning-effort value on OpenAI
   requests. (The arm is deleted.)
3. **The same string type meant two things.** `Config.model` held `provider:model`
   while `CapabilityContext.model_name` and `Model::name()` held the **bare**
   name, and two call sites invoked one parser on both.

The class is fixed by never encoding the provider into a string that later needs
parsing.

## The shape

```rust
/// Which model to talk to: a provider's name and that provider's own model id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "UncheckedModelRef")]
pub struct ModelRef {
    pub provider: ProviderName,
    pub id: String,
}
```

The `try_from` is load-bearing, see *One invariant, every construction path*.

## Where strings survive, and why that is correct

A few boundaries genuinely require a string. Each is a *rendering* of
`ModelRef`, not a parse-and-guess:

| Boundary | Why |
|---|---|
| `-m/--model` flag | shells pass strings (quote a name with spaces: `-m "Work OpenAI:gpt-5.5"`) |
| `/model <id>` | takes the rest of the line, so a name with spaces needs no quoting |
| ACP wire | `SessionConfigOption::select("model", …)` and `session/set_config_option` (`clients/acp/src/settings.rs`) are protocol-defined strings |
| `SessionMeta.model` / `SessionFile.model` | a historical label of what ran, not a selector |

`ModelRef` has `Display` (canonical `name:id`) and `FromStr`, with one rule that
removes the ambiguity:

> **`FromStr` requires an explicit `name:` prefix and splits on the FIRST colon
> only.**

`openai:qwen3:latest` is provider `openai` and id `qwen3:latest`;
`Work OpenAI:gpt-5.5` is provider `Work OpenAI` and id `gpt-5.5`. A bare name is
a hard error that shows the required spelling
(`ModelRefParseError::MissingProvider`); an invalid prefix names itself
(`ModelRefParseError::InvalidProvider`). Whitespace is allowed in the provider
name and refused in the id. A *valid* name need not be configured to parse: a
name with no provider entry fails where it is used, with the configured names
listed.

## One invariant, every construction path

`FromStr` rejects an empty or whitespace-bearing id, and **deserialization applies
the same rule**: `ModelRef` is `#[serde(try_from = "UncheckedModelRef")]`, so a
hand-edited `id: ""` is a load-time error rather than a client that asks a
provider for the empty model and fails much later as a bare 400.

- `ModelRef::try_new` — validating constructor; `FromStr` and `Deserialize` both
  go through it.
- `ModelRef::new` — infallible, for ids the caller already trusts (a literal in
  code, or a provider's own model listing).

## Two seams that answer different questions

Keep these distinct; collapsing them is what created the bug.

- **Selection** — "which model did the user pick?" → `ModelRef`, owned by config
  and the frontends.
- **Live client identity** — "what is this client actually talking to?" → stays on
  the model object, because a test double or out-of-tree model may correspond to
  no config entry at all.

Request-time hooks need the *second*, so the model object answers two questions:

- `Model::protocol() -> Option<BackendProtocol>` — the wire protocol it speaks
  (effort levels, request shape). `Model::system()` is a defaulted *rendering* of
  it (`anthropic` / `openai`), because the OpenTelemetry `gen_ai.system` attribute
  value must be a string.
- `Model::provider() -> Option<&ProviderName>` — the configured provider it was
  built for (`resolve_model` sets it), the key of per-provider state such as the
  chosen effort. `CapabilityContext::provider` carries it.

`InstrumentedModel` wraps every production model and the trait requires decorators
to forward default-bodied methods by hand, so a missed forward would make the
context `None` for every real run — both forwards are pinned by a test.

`resolve_model` stays **infallible**: a selection that cannot be routed (an
unknown name, a provider with no protocol, a cleartext endpoint) resolves to a
handle whose every request fails with the fix, instead of an error type every
caller would thread.

## No compatibility shim for the flat `model:` string

The flat spelling is **not accepted**. A field that reads two ways is exactly
where the next parsing bug hides. `Config::model` deserializes from the map only.

`parse_file` typed-parses the whole document, so a single unreadable field fails
the entire file — and `load_config` then falls back to `Config::default()`: no
providers, no API keys, no model, reported only to a rotating file logger. So the
flat form is refused by a hand-written visitor
(`sdk/config/src/schema/model_ref_compat.rs`) whose whole job is the error message:
it names the old shape and prints the replacement, including the id with its own
colons intact. For a value whose prefix is a valid provider name the replacement
is exact; for a bare name (or a prefix that cannot be a name) it asks which
configured provider serves that id, and never guesses one.

`#[serde(untagged)]` is deliberately avoided: it discards the inner error and
reports only `data did not match any variant`.

## Losing the selection is guarded, because it is irreversible

`save_config_to_path` refuses a runtime write that would drop every provider
(`ConfigError::ProviderWipe`) or take the file from "has a model" to "none"
(`ConfigError::ModelWipe`), and a write whose providers would not load back
(`ConfigError::UnresolvedProtocol`). Removing a model deliberately still works by
editing the file. `Config::model` is `skip_serializing_if = "Option::is_none"`,
so an unset selection is omitted rather than written as `model: null`. The CLI's
hot-reload path refuses the same transitions.

## What this deleted

- `Provider::parse`, `split_model_id`, `validate_model_id` and the Anthropic
  fallback; `providers::ResolveModelError` (so `BuildAgentError::ModelResolution`);
  `status_report`'s `ModelProvider` enum.
- The empty-string "no model" sentinel, replaced by
  `providers::unconfigured_model()`.
- The enum-keyed provider map and `BackendProtocol::from_id`: an unknown *protocol*
  string is a serde error naming `openai-compatible` and `anthropic-compatible`,
  and an unknown *provider name* is no longer a parse error at all.

The credential accessors (`api_key`, `provider_base_url`, `constrain_tools`,
`provider_extra_body`, `allow_insecure_http`, `provider_engine`) take
`&ProviderName`; `Config::provider_names()` replaces every `ALL` loop.
