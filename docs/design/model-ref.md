# Structured model selection (`ModelRef`)

Status: implemented.

The `model::BackendProtocol` enum is the wire protocol (`anthropic` or `openai`); user-named providers arrive with `ProviderName` in a later change (epic #172).

## Problem

"Which model" is carried as a flat `provider:model` string and recovered by
`split_once(':')`. The provider is *data we already have* at every point where
the string is built — we discard it and then guess it back. Three distinct
failure modes, all observed:

1. **Model names legitimately contain colons.** Ollama uses `qwen3:latest`,
   and other local servers ship ids such as `qwen2.5-14b-instruct-gpu:4`. A bare
   name passed to a prefix parser has its own colon read as the provider
   separator.

2. **There is a silent-guess arm.** `Provider::parse` ends in
   `Self::from_id(value).or(Ok(Self::Anthropic))`, so any colon-free unrecognised
   string became `Anthropic`. This shipped the *Anthropic* reasoning-effort value
   on OpenAI requests. (Both the arm and `Provider::parse` are since deleted.)

3. **The same string type means two different things.** `Config.model`,
   `bundle.model_name` and ACP's `current_model()` hold `provider:model`, while
   `CapabilityContext.model_name` and `Model::name()` hold the **bare** name. Two
   call sites invoked the same parser on the two different forms; the bare-name
   site panicked on a colon-bearing id.

Fixing these one at a time (as the thinking-capability fix did, by carrying
`BackendProtocol` on the request context) treats instances. The class is fixed by never
encoding the provider into a string that later needs parsing.

## The shape

```yaml
# ~/.lulu/config.yaml
model:
  provider: openai        # a serde enum, not a free-form string
  id: qwen2.5-coder-14b-instruct-generic-gpu

providers:
  openai:
    models:
      qwen2.5-coder-14b-instruct-generic-gpu:   # key stays the BARE id
        context_window: 28672
        max_tokens: 2048
```

Note the config tree is *already* structured this way — models are nested under
their provider and keyed by bare id. The top-level flat string was a redundant
second encoding of a relationship the document already expressed.

Backed by one typed value in `sdk/model`:

```rust
/// Which model to talk to: a provider and that provider's own model id.
/// The single currency for model SELECTION across config, CLI, TUI and ACP.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "UncheckedModelRef")]
pub struct ModelRef {
    pub provider: BackendProtocol,
    pub id: String,
}
```

The `try_from` is load-bearing, not decoration — see *One invariant, every
construction path* below.

`BackendProtocol` gains `#[derive(Serialize, Deserialize)]` with
`#[serde(rename_all = "lowercase")]`, making the existing enum the single source
of truth for valid providers — an unknown provider becomes a **load-time serde
error naming the valid values**, not a runtime default.

## Where strings survive, and why that is correct

Three boundaries genuinely require a string. Each is a *rendering* of `ModelRef`,
not a parse-and-guess:

| Boundary | Why |
|---|---|
| `-m/--model` flag | shells pass strings |
| ACP wire | `SessionConfigOption::select("model", …)` and the `session/set_config_option` handler (`set_config_option`) in `clients/acp/src/settings.rs` are protocol-defined strings — not ours to change |
| `SessionMeta.model` / `SessionFile.model` | a historical label of what ran, not a selector (`capabilities/sessions/src/store.rs`) |

So `ModelRef` gets `Display` (canonical `provider:id`) and `FromStr`, with one
rule that removes the ambiguity:

> **`FromStr` requires an explicit `provider:` prefix and splits on the FIRST
> colon only.**

With the prefix mandatory, `openai:qwen3:latest` unambiguously yields
`(OpenAi, "qwen3:latest")` — the remaining colons belong to the id, by
construction. A bare name is a hard error that shows the required spelling
(`ModelRefParseError::MissingProvider` gives `provider:model` and an example; the
list of valid providers appears only when a prefix IS present but unrecognised).
The `.or(Ok(Anthropic))` arm is deleted.

This is the structured-I/O principle already stated in the repo: structure is
authoritative, the string is a rendering.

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
- **Live client identity** — "what is this client actually talking to?" → stays
  on the model object, because a test double or out-of-tree model may correspond
  to no config entry at all.

Request-time capability hooks need the *second*, so they take the provider from
the model via `CapabilityContext::provider`. The authority for that is the new
`Model::provider() -> Option<BackendProtocol>`. `Model::system()` was NOT removed — it
survives on the trait as a defaulted *rendering* of `provider()`, because the
OpenTelemetry `gen_ai.system` attribute value must be a string. So there is one
source of truth and one rendering of it, rather than two accessors that can
disagree.

`InstrumentedModel` wraps every production model and the trait requires decorators
to forward default-bodied methods by hand, so a missed `provider()` forward would
make the context `None` for every real run — that forward is pinned by a test.

## No compatibility shim

The flat spelling is **not accepted**. A field that reads two ways is exactly
where the next parsing bug hides, and the flat form is the one that cannot be
taken apart reliably. `Config::model` deserializes from the map only.

That decision has one sharp edge which is handled deliberately. `parse_file`
typed-parses the whole document, so a single unreadable field fails the entire
file — and `load_config` then falls back to `Config::default()`: no providers, no
API keys, no model, reported only to a rotating file logger. A user upgrading with
an old config would have seen `Model: none`, an empty `/model`, and a first turn
that 401s, with nothing saying their config stopped parsing.

So the flat form is refused by a hand-written visitor
(`sdk/config/src/schema/model_ref_compat.rs`) whose whole job is the error
message: it names the old shape and prints the replacement, including the id with
its own colons intact. Rejecting is the policy; rejecting *silently* was never
the policy.

For a value with a recognised `provider:` prefix the replacement is exact. For a
BARE name it deliberately is not filled in — the message asks which provider
serves that id. Suggesting one would either repeat the old Anthropic guess or
silently contradict it, and guessing is what this change exists to remove.

`#[serde(untagged)]` is deliberately avoided: it discards the inner error and
reports only `data did not match any variant`, so `provider: openia` would look
like the whole `model:` key was malformed.

`SessionMeta.model` / `SessionFile.model` stay `String` — that field is a record
of what ran, not a selector, so nothing on disk changed.

## Losing the selection is guarded, because it is irreversible

`save_config_to_path` already refused a runtime write that would drop every
provider (`ConfigError::ProviderWipe`). The model needed the same guard: if a
config fails to load once, the selection degrades to `None`, and the next settings
save would persist that loss with nothing left to recover on the following start.

- `ConfigError::ModelWipe` refuses a write that takes the file from "has a model"
  to "none". Removing it deliberately still works by editing the file.
- `Config::model` is `skip_serializing_if = "Option::is_none"`, so an unset
  selection is **omitted** rather than written as `model: null` — a null on disk
  reads like deliberate intent and is exactly the shape a lost-state write leaves.
- The CLI's hot-reload path refuses the same transition, mirroring the provider
  guard it sits next to. Guarding only the write left the live half open: an
  external edit that parses but drops `model:` would swap `None` into the running
  config, land the rebuild on `unconfigured_model()`, and then make the writer
  guard reject unrelated settings saves.

## Ergonomics

The common case grows from one line to three. That is the cost of the shape, and
it buys the elimination of a whole class of bug: three lines that cannot be
misread beat one line that can.

Strings survive only where a boundary forces one, and each parses strictly, once:
the `-m` flag, `/model <id>`, and ACP's `session/set_config_option`. Because the
`provider:` prefix is mandatory there, `openai:qwen3:latest` is unambiguous.

## What this deleted

Whole failure modes, not just call sites:

- `Provider::parse`, `Provider::split_model_id`, `Provider::validate_model_id`,
  `config::schema::model_access::split_model_id`, `capability_thinking::provider_of`
- `providers::ResolveModelError` — `resolve_model` is now **infallible**, so
  `BuildAgentError::ModelResolution` is gone too. An unroutable provider used to
  be discovered deep in the runtime at bundle-build time; it is now impossible to
  construct.
- `status_report`'s `ModelProvider` enum, whose `Unsupported` variant described a
  state a `ModelRef` cannot be in, along with the `unsupported` / `invalid` /
  `unset` rows it fed.
- The empty-string "no model" sentinel, which resolved to *Anthropic with an empty
  model name* — a live client aimed at nothing. Replaced by
  `providers::unconfigured_model()`, which fails with
  "no model is selected — choose one with /model (or set `model:` in config)".
- The tests that asserted on now-unrepresentable states (unsupported provider at
  resolve, at rebuild and at `SetModel`; bare-name-defaults-to-Anthropic). Each
  rejection they covered is now asserted at the parse boundary that owns it, in
  `model::provider`'s tests.

`providers` is keyed by `BackendProtocol` too, so the credential accessors
(`api_key`, `provider_base_url`, `constrain_tools`, `provider_extra_body`) take
the enum. A `&str` provider key was the same failure mode: `api_key("openia")`
silently returned `None`.

`Model::system() -> &'static str` became `Model::provider() -> Option<BackendProtocol>`,
with the OTel `gen_ai.system` attribute derived from it.
