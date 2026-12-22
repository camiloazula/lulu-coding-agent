# Engines, limits and token counts

The spec for how lulu learns the size of the server behind a `base_url`,
holds back room for the reply, and counts tokens.

One file per engine, under `docs/design/engines/`, holds the research: what
the engine serves, how to recognise it, where each limit lives, how it
enforces them, how it counts, its exact error bodies and its request quirks.
Every claim there cites a docs
URL or a source path at the release named at its top. This file is the
summary and the design built on it.

The sections from "Engine profiles" to "Stopping a repeating reply"
describe one `EngineProfile` per engine with the source of every
fact, one `WindowPlan` for how a window is split, the plan shown in every
frontend, a request that says what it means (off, effort, capped) and an
adapter per engine that writes it, thinking and effort as two settings, a
thinking allowance with a client-side cut-off, and an early stop for a
repeating reply.

Researched 2026-10-02 from docs and source. Nothing was installed; the oMLX
already running here was queried read-only for a few recordings. Each engine
is supported at its **latest stable release** only; an adapter has no version
branches.

## The three numbers

Lulu used one number, the "context window", for three different things:

| Number | What it is | Where it comes from |
|---|---|---|
| **Training maximum** | What the model could take in principle | The model's config (`max_position_embeddings`, GGUF `<arch>.context_length`, `n_ctx_train`). Never the limit by itself. |
| **Enforced window** | What the server accepts right now | The engine: a loaded context length, `--max-model-len`, `num_ctx`, a slot's `n_ctx`. Often far below the training maximum. |
| **Practical limit** | What the machine can serve | RAM and the engine's memory guard. No engine reports it in tokens; the person caps it with `context_window`, and a refusal for memory teaches lulu an input limit for the model (below). |

Beside them sits the **output cap**: the most one reply may generate, and its
default when a request sends no `max_tokens`.

When the server refuses a request for memory (`ServerOutOfMemory`), lulu
learns an input limit for that endpoint and model a tenth under the refused
request's size (`LimitSource::Memory`, "learned from an out-of-memory
refusal"). It caps the input whatever the window's source, so shedding and
the in-turn compaction keep the next requests under it (the after-turn pass
compacts at nine tenths of the limit); a second refusal lowers it. It
is forgotten when a request larger than the refused one succeeds (the
machine had room after all, by the server's own count) and when the model
or its settings change; a rebuild for anything else keeps it. The
problem's cause says so: "lulu will keep requests under about N tokens for
this model; set context_window in /model settings to keep it". `/model`,
`/status` and ACP's `/settings` show it as the input limit, and a request
it refuses says so. It takes effect only while the window is known (an
unknown window leaves the budget unbounded), and the cause names it only
then. It is kept per endpoint and model in the process, not per
conversation: the memory is the machine's, and every session on that model
shares it.

## How engines enforce a window

The window is shared by the prompt and the reply on every engine below. What
an engine does when a request does not fit falls into these kinds, and lulu
must handle all of them:

| Kind | Engines | What lulu must do |
|---|---|---|
| **Rejects the prompt alone, up front** | oMLX, llama.cpp, Splash, Anthropic | Generation can then run past the window where the engine does not stop there (oMLX never does; llama.cpp, Splash and Anthropic do, see the last row). Keep `prompt + max_tokens ≤ window` itself. |
| **Rejects prompt + `max_tokens`, up front** | vLLM, SGLang, OpenRouter | Send a `max_tokens` that fits, or every request near the end fails. |
| **Rejects up front, rule open** | OpenAI (whether `max_completion_tokens` counts is not measured) | As the strict kind. |
| **Cuts the prompt silently** | Ollama (drops oldest messages, then shifts), OpenRouter (compresses on endpoints ≤ 8k unless opted out), LM Studio (per-model policy), SGLang with `--allow-auto-truncate` | Stay under the window with margin; compare the reported `usage.prompt_tokens` with lulu's own count to notice a cut. |
| **No limit at all** | mlx_lm.server, vllm-mlx | The window is only what the person configures. Measured on `mlx_lm.server`: a prompt 17,571 tokens over the model's window was taken whole and a reply ran on past it. |
| **Stops generating at the window** | llama.cpp (context shift off), Splash (a reply's budget is at most what its prompt leaves of the window; it clamps `max_tokens` to that), Anthropic (`stop_reason: "model_context_window_exceeded"`) | A reply cut by the window looks like one cut by `max_tokens`. |

## Engines and decisions

The eleven engines lulu supports. "Adapter" means a module in
`sdk/providers/src/engine/` that knows the engine. Every other server is
`Generic`, under either wire protocol (see "Anything else is generic" below).

| Engine | Release read | Recognised by | Enforced window | Count endpoint (whole request; used only by an adapter) | Handling |
|---|---|---|---|---|---|
| [oMLX](engines/omlx.md) | 0.7.0 | `owned_by: "omlx"` | `/v1/models` → `max_model_len` (= `/v1/models/status` → `max_context_window`) | `POST /v1/messages/count_tokens` | Adapter |
| [Ollama](engines/ollama.md) | 0.35.0 | `GET /` → `Ollama is running`, confirmed by the `/api/ps` shape (`owned_by: "library"` is only a hint) | `/api/ps` → `models[].context_length`, only once loaded | none | Adapter |
| [LM Studio](engines/lmstudio.md) | 0.4.25 | `/api/v1/models` shape (`loaded_instances`) | `/api/v1/models` → `loaded_instances[].config.context_length` | none over HTTP | Adapter |
| [llama.cpp server](engines/llamacpp.md) | v0.5.0; live b11960 | `Server: llama.cpp`, `owned_by: "llamacpp"` | `/props` → `default_generation_settings.n_ctx` (per slot; `?model=` in router mode) | `POST /v1/messages/count_tokens`, `POST /v1/chat/completions/input_tokens` | Adapter, measured live; also covers llamafile |
| [mlx_lm.server](engines/mlx-lm.md) | 0.32.0 | `Server: BaseHTTP/…`, bare model items | none (no limit enforced) | none | Adapter: unknown (`None`) unless configured |
| [vLLM](engines/vllm.md) | v0.30.0; live 0.31.0 | `owned_by: "vllm"` | `/v1/models` → `max_model_len` | `POST /tokenize` (chat), `POST /v1/messages/count_tokens` | Adapter, measured live |
| [SGLang](engines/sglang.md) | v0.5.21 (spec); Metal dev build measured | `owned_by: "sglang"`, `GET /` → `SGLang is running` | `/v1/models` → `max_model_len`, tightened by `/server_info` `max_req_input_len` | `POST /tokenize` (chat), `POST /v1/messages/count_tokens` | Adapter |
| [Splash](engines/splash.md) | 1.8.0 (source and docs, one live check 2026-12-09) | `owned_by: "splash"` | `/v1/models` → `max_model_len` (the served id and each alias) | `POST /v1/chat/completions/count_tokens`, `POST /v1/messages/count_tokens` | Adapter, facts documented; model list, counts, window and `Server` header seen live (2026-12-09) |
| [Anthropic](engines/anthropic.md) | API, 2026-10-02 | the official endpoint | `/v1/models` → `max_input_tokens`, `max_tokens` | `POST /v1/messages/count_tokens` (an estimate) | Adapter |
| [OpenAI](engines/openai.md) | API, 2026-10-02 | the official endpoint | not in the API: a built-in table | `POST /v1/responses/input_tokens` (Responses shape) | Adapter, a built-in table |
| [OpenRouter](engines/openrouter.md) | API v1, 2026-10-02 | model items with `canonical_slug` + `top_provider` | per routed endpoint: `/api/v1/models/{author}/{slug}/endpoints` → `context_length` | none | Adapter |
| [Others](engines/others.md) | — | — | — | — | **llamafile**: llama.cpp's own server, so the llama.cpp adapter. **Lemonade**: generic already reads its `context_length`. **Docker Model Runner**: generic; its only number (`dmr.context_window`) is the packaged default, not the runtime size, so no window unless configured. **vllm-mlx**: generic; it has no window to read. **TabbyAPI**: generic, not named: a rolling release with no tags, so no stable API to build on |

**Anything else is generic.** Eleven engines have an adapter: Ollama, llama.cpp
(which also covers llamafile), LM Studio, vLLM, SGLang, Splash, oMLX, mlx_lm,
Anthropic, OpenAI and OpenRouter. Every other server is `Generic`, and no new
engine is named until one has been measured, with one exception: Splash is
named from its source and docs (`engines/splash.md`), with every
fact in its profile *documented*; one live check (2026-12-09) saw its model
list, counts, window and `Server` header. LiteLLM, TGI, KoboldCpp, LocalAI
and Jan are not engines lulu names: `engine: litellm` (or any of the other
four) does not parse, and the error lists the engines that are valid.

The generic path serves any unknown server:

- discovery prefers an entry carrying a window (a window-less Ollama-style
  `/api/tags` item does not hide a `/props` `n_ctx`);
- the window is learned from an overflow error that names it;
- the generic probes include `/info` and `/props`, and the key list puts
  `max_total_tokens` ahead of `max_input_tokens` (the window, not the input
  limit one below it);
- the shared overflow rule learns the wordings those servers use, including a
  gateway's own overflow class (`litellm.ContextWindowExceededError`).

A server shaped like one of the five is handled as `Generic`, and its window
is read wherever the generic path can. Detection recognises LocalAI's
well-known document, only so a LocalAI that answers Ollama's root text is not
taken for Ollama: it stays `Generic`.

## Design

### `ModelLimits` and `LimitSource`

`Model::limits() -> ModelLimits` is a model's limits, with no `0` sentinel for
an unknown window:

```rust
pub struct ModelLimits {
    pub window: Option<Limit>,     // prompt + reply, as enforced
    pub input: Option<Limit>,      // a separate prompt limit (Anthropic, SGLang's scheduler)
    pub output_cap: Option<Limit>, // the most one reply may generate
}

pub struct Limit { pub tokens: usize, pub source: LimitSource }

pub enum LimitSource { Configured, Engine, CloudFacts, Advertised, TrainingMax }
```

Each limit carries its own source (`/model` shows each with where it came
from), and an unknown limit is `None` (no `Unknown` source). As built in
`model::limits`; the providers resolve them in
`providers::context_window::resolve_limits`. A reader that takes the window
as a token count gets it from `ModelLimits::window_tokens`, `0` for unknown.

Precedence for each number: configured > engine-enforced > official-cloud
facts > advertised > the generic adapter's guess (`TrainingMax`); none is unknown.
What each source means:

- **`Engine`**: a limit the server itself enforces and reports — oMLX's
  `max_model_len`, llama.cpp's slot `n_ctx`, vLLM's `max_model_len`,
  Ollama's loaded `context_length`, an overflow error that names the window,
  and Anthropic's `/v1/models` `max_input_tokens` (the API enforces it).
  OpenRouter's smallest `context_length` among the model's live endpoints is
  `Engine` too: it is the routed endpoint's own window.
- **`CloudFacts`**: lulu's built-in table, for a cloud that publishes limits
  only in its docs (OpenAI).
- **`Advertised`**: a number a gateway publishes without enforcing it:
  OpenRouter's catalog `context_length`.
  Shown as unverified, like `TrainingMax`.
- **`TrainingMax`**: a model's training maximum, used only by the generic
  adapter when nothing better exists. Never reported as `Engine`, even when
  an engine enforces the same number (oMLX's window equals it by default;
  that one is `Engine` because the engine reports it as its window).

As built (`agent::model_facts` and `present::model_fact_rows`). What
`/model` shows is built from config alone: `providers::model_limits` gives
the limits the live model reports. The engine is one of four:

- named in config;
- the official cloud's own;
- detected (`providers::detected_engine`);
- not detected yet.

Each limit carries its source in words: set in config, reported by the
engine, published by the provider, advertised (not enforced), the model's
training maximum, or learned from an out-of-memory refusal. The input
budget is `WindowPlan::usable_input`. Beside a
window the engine itself reports comes the engine's own setting for it
(`providers::engine::window_knob`). The TUI shows these rows under
`/model` › `Engine and limits`, `/status` under a `Limits` group, ACP's
`/settings` after its settings table, and one-shot `lulu -1 /status` in the
Markdown report. A provider's details end with an `Engine` picker (`auto`
plus every engine), saved to the global config. Naming an engine fills an
empty base URL with its usual address (`providers::engine::preset_base_url`).
Lulu never changes an engine's settings: the knob row only says where the
window is set. It shows while the window is the engine's own and below the
model's training maximum, which `ModelLimits::training_max` carries beside
the window where the engine's answer names it (below) and which has a
`Training maximum` row of its own before the knob (a long setting beside it
would cut the number off); where no engine answer names a maximum the knob
shows as before, and it is left out for a window at or above the maximum.
The picker lists the engines
that serve the provider's protocol (`providers::engine::serves`). An
engine named in config is used but never shown as detected, and back on
`auto` the endpoint is detected again. A provider's details flag a named
engine with no base URL (the provider then still talks to its protocol's own
cloud). An open `Engine and limits` sheet rereads its facts on each key and
takes the title of the model in use then.

### `model::Engine` and the adapters

`model::Engine` is the canonical identity of the server behind a `base_url`
(`ALL`, `as_str`, like `model::BackendProtocol`): `Generic`, `Omlx`, `Ollama`,
`LmStudio`, `LlamaCpp`, `MlxLm`, `Vllm`, `Sglang`, `Splash`, `Anthropic`, `OpenAi`,
`OpenRouter`. Config:
`engine: auto | <engine>` in each provider section, `auto` by default.

An adapter, in `sdk/providers/src/engine/<engine>.rs`:

- **recognises** the engine from answers it already has (the model list, its
  headers) or one cheap, distinctive request;
- **reports limits** for a model, with `LimitSource::Engine` only for an
  enforced value;
- **counts** a whole request when the engine can, applying its chat template
  (raw-text tokenizers are never used for a request's size);
- **classifies errors** ahead of the shared rule (oMLX's
  `prefill_memory_exceeded`, OpenRouter's `metadata.error_type`);
- **adjusts requests** for the engine's quirks (OpenRouter's compression
  opt-out, mlx_lm's `stream_options.include_usage`).

As built (`providers::engine::adapter`): an adapter is two functions per
engine rather than a trait object, `limits` (the enforced window from the
engine's own endpoint) and `count_path` (the endpoint that counts a whole
request in a protocol). They run after detection, in the same background
task (the one the first turn after a load waits for, see "Detection"), and
what they read is remembered for the endpoint and model; the gauge
refreshes when it names a window, or when the engine was detected here
(a frontend offers settings by engine). The session reads the limits again
after a turn while the window is unknown or a training maximum, or when a
response reported a prompt larger than it: Ollama and LM Studio name the
window only once the first request loaded the model, and a server that was
not up at load (no answer, or a server error on its model list) is detected
then. Never for a configured window; an
advertised one (a gateway's list) only on a prompt beyond it. Three
answered turns that learn no window leave it alone until the model or its
settings change, or a response reports a prompt beyond it. Tier 1:

- **oMLX**: `/v1/models` → `max_model_len`; counts on the Anthropic path
  (`/v1/messages/count_tokens`).
- **Ollama**: `/api/ps` → a loaded model's `context_length`; unknown until
  loaded. `POST /api/show` is asked beside it (it does not load the model):
  `model_info["<architecture>.context_length"]` is carried as the training
  maximum of a loaded model, and its `thinking` object is kept for every model
  it answers for (below, "The clouds' per-model thinking"). No count
  endpoint.
- **LM Studio**: `/api/v1/models` → a loaded instance's `context_length`;
  only `max_context_length`, labelled `TrainingMax`, while nothing is loaded.
  Loaded, the model's `max_context_length` is carried as its training maximum.
- **llama.cpp**: `/props?model=` (router mode), else `/props` → a slot's
  `n_ctx`; counts on both paths (`/v1/messages/count_tokens`,
  `/v1/chat/completions/input_tokens`). `/v1/models` → the model's
  `meta.n_ctx_train` is carried as its training maximum.
- **mlx_lm.server**: nothing to read; the window is what config says.

Their errors read through the shared wording: Ollama's Metal "failed to
allocate" and llama.cpp's full KV pool ("Context size has been exceeded.")
are out of memory, LM Studio's "does not fit in context length" an overflow.
mlx_lm's "generation thread died" stays a plain HTTP failure. oMLX is read
from `/v1/models`, not `/v1/models/status`, which wants the admin key.
Beyond the model list, adapters read only from hosts detection may probe.
No training maximum is carried for oMLX (only `/v1/models/status`, which wants
the admin key), vLLM, `SGLang` (neither serves it over HTTP) or `mlx_lm.server`.
`count_request_tokens` is called through `Model::count_tokens` ("Counting"),
and Ollama's margin is not a fixed fraction but the comparison of what was
sent with `usage.prompt_tokens` ("Silent truncation").

As built (with `engine::cloud` and `engine::gateway`). Tier 2 and
the gateway:

- **vLLM** and **`SGLang`**: their model list gives `max_model_len`. A `LoRA`
  item has no length of its own and serves its `parent`'s. On a local
  `SGLang`, `/server_info` `max_req_input_len` becomes the prompt limit
  (`ModelLimits::input`) when it is below the window. Both count on the
  Anthropic path and on the chat form of `/tokenize`, which answers
  `count`. `count_path` became `count_endpoint`, which also names that
  field.
- **Anthropic** cloud: its model list (`?limit=1000`, following
  `after_id` for up to five pages) gives `max_input_tokens` as the window
  and `max_tokens` as the output cap, both `Engine`. They replace the
  published table, so Opus 5.5 reads 1M rather than the table's 200k. Its
  count endpoint gets the Anthropic headers (`x-api-key`,
  `anthropic-version`), as every adapter request does under that
  protocol.
- **`OpenAI`** cloud: nothing is read. The facts tables of both clouds
  moved unchanged into `engine::cloud`. Its count endpoint takes the
  Responses shape only, so it is not offered.
- **OpenRouter**: the smallest `context_length`, `max_prompt_tokens`
  (when below the window) and `max_completion_tokens` among the model's
  endpoints that are up (`status` 0) are `Engine`. Its catalog's windows
  are only `Advertised` (see below). Every request to it carries the
  `context-compression` opt-out (`engine::adjust_request`), unless the
  request already names that plugin. Its typed `metadata.error_type`
  (and the Messages skin's `error_type`) is read as an error code.

A session reads the model list before it knows the engine, so the generic
reading first takes the gateway's catalog windows as enforced. Once the
engine is known, detected or named in config (`engine::remember_engine`),
they are relabelled `Advertised` (`context_window::relabel_listed_windows`),
but only where the cached window is still the listed number: a window an
overflow has measured since is kept. Later lists keep the label
(`engine::listed_source`). An adapter's reading still merges by authority,
so a re-read never undoes a measured window with a weaker number. The
clouds and gateways keep their limits in their public API, so
those reads are not gated on a local host. A count request drops the
fields that shape only the reply (`stream`, `max_tokens`, sampling), which
a count endpoint does not take.

### Engine profiles

`providers::engine::engine_profile(engine)` is the table of what lulu knows
about each engine (`model::EngineProfile`, in `sdk/providers/src/engine/profile.rs`).
Every field is a `Fact`: **measured** (a `live` fixture or a dated measurement
in this file), **documented** (the engine's file in `docs/design/engines/`),
or **unknown**, which has no value. **Unknown means the request is not changed**:
nothing reads an unknown fact to change a request, and `Generic` is all
unknown. The fields:

| Field | Meaning |
|---|---|
| `enforcement` | what it does with a prompt that does not fit: rejects the prompt, rejects prompt + `max_tokens`, cuts the prompt, or has no window |
| `stops_at_window` | a reply ends at the window (llama.cpp, Anthropic) rather than running past it |
| `silent_cut` | drops part of a long prompt silently: never, only when configured (LM Studio's policy, SGLang's flag, OpenRouter's compression), or always (Ollama) |
| `counts_requests` | a count endpoint of its own for a whole request (the adapter's `count_endpoint`; a test pins both together) |
| `cost` | the reply reports `cached_tokens`; the reported prompt count includes the cached prefix. Per protocol where an engine differs (oMLX reports the cache over Chat Completions only): the engine's row is the Chat Completions one and `profile_on` / `profile_for` give the facts as they hold over the API asked |
| `thinking` | a request can turn thinking `off`, give it a `token_limit`, an `effort` hint is honoured, and `toggle`: thinking on/off is its own switch, not an effort level (`/thinking` reads it; unknown means it reports that, never a guess) |

Only oMLX, vLLM, `mlx_lm`, llama.cpp and SGLang have measured facts in the profile (llama.cpp, every field, on 2026-10-29, "Measured" in `engines/llamacpp.md`, over both APIs and two chat templates; SGLang on one model: its window, overflow and count were checked on both routes and are measured; its stop at the window was checked on Chat Completions only, so it stays unknown). The promotion rule: a fact goes in the profile as measured when the run checked it on every API route the profile covers (Chat Completions, and Messages where the engine serves it), and a fact that depends on the chat template needs a second model. Ollama's run was over Chat Completions only, so its row stays documented, and its thinking facts need a second model too (its per-model `/api/show` control, documented 2026-12-10, is read apart from the row: see "The clouds' per-model thinking"). Ollama's live run (one model over Chat Completions: its cut, its prompt count, its cached prefix, its `none`) is recorded in `engines/ollama.md`, and its profile row stays documented until a second model confirms it. oMLX, every field: its prompt refusal
and count endpoint (`live` fixtures), `cached_tokens` (2026-10-03; measured
true over Chat Completions and false over Messages, per protocol), its
thinking row (2026-10-05) and the rest on 2026-10-10 ("Measured" in
`engines/omlx.md`). vLLM, every field, on 2026-10-08 ("Measured" in
`engines/vllm.md`). `mlx_lm`, every field, on 2026-10-10 ("Measured" in
`engines/mlx-lm.md`). Cost is unknown on every other engine. Splash's row is documented in every field but
cost (unknown), from its source (`engines/splash.md`); the live check of
2026-12-09 measured none of its thinking rows. Thinking is documented for
`SGLang` and Splash, the effort hint only for Ollama's engine row (its `none` turned thinking off on one model; the per-model control it publishes is read per model, see "The clouds' per-model thinking" below),
and unknown elsewhere.

### Detection

`auto` detects once per endpoint, in the background with a short timeout,
and caches the answer. A failure leaves the engine `Generic`. As built:
every engine in the table is recognised (`providers::engine::detect`).
Detection runs after the window preload, in the
same tracked task, so a model switch cancels it and it never delays the
window. Nothing else waits for it, with one exception: the first turn after a
load (the start, a model switch, a rebuild) waits up to 2 s (the adapters'
own request timeout) for that whole reading, detection and the adapter's
limits and effort levels, so its request already carries the engine's
thinking fields, cap and off switch; a reading that takes longer goes on in
the background and the turn goes out as it is. It waits for an endpoint left
to detection and for one an engine is named for in config (the task still
reads its window and levels), and never for an official cloud. Later turns
never wait, and neither does the reading after a turn
(`op_loop::chat_turn::await_first_reading`, pinned by
`sdk/agent/src/op_loop/tests/first_reading.rs`). Probes go to a loopback or
private-network `base_url` (10/8, 172.16/12, 192.168/16, `.local`). Rules the
research forces:

1. **Shape, never status.** LM Studio answers `200` to unknown paths;
   SGLang emulates Ollama's `/api/tags` and `/api/show`; TabbyAPI emulates
   llama.cpp's `/props`. A probe counts only when its body has the engine's
   own shape.
2. **The model list first.** `GET /v1/models` is fetched anyway; its
   `owned_by` (`omlx`, `llamacpp`, `vllm`, `sglang`, `splash`, `library`) settles most
   engines without another request. Headers next (`Server: llama.cpp`).
   Distinctive endpoints last (`/.well-known/localai.json`,
   `/api/v1/models`). Ollama's own probe (`GET /` → `Ollama is running`)
   runs only after the servers that emulate it are ruled out: `owned_by`
   `docker` or `sglang`, and `/.well-known/localai.json` (which settles
   `Generic`). An unloaded Ollama answers
   `/api/ps` with an empty `models`, so that shape alone proves nothing.
3. **Never a port or a model name.** The official clouds are known by their
   official endpoint, as today (`official_cloud`).
4. **Discovery prefers an entry that carries a window** over one that does
   not, whatever order the probes answered in.
5. Native probes go only to a loopback or private-network `base_url`, or to
   an engine named in config.

### Learning from errors

An overflow error that names the window is a measurement: llama.cpp's
`exceed_context_size_error` carries `n_ctx`; vLLM says "maximum context length
is N"; SGLang "the model's context length (M tokens)"; oMLX "max context
window of N"; a proxy may relay another engine's text. The generic adapter
records such a number as the endpoint's window (`LimitSource::Engine`), so the
next request is budgeted correctly even where nothing advertised it.

As built: `ModelError::ContextOverflow` carries the window its wording
named (`engine::generic::overflow_window`: llama.cpp's `n_ctx`, or the number
after the phrase vLLM, `SGLang`, oMLX, LM Studio, llama.cpp and others word
it with), and
both protocols remember it for the endpoint and model.

### Holding back the reply

Room for the reply is the `max_tokens` lulu sends, never a fraction. Every
engine needs it: the strict ones reject a request whose `max_tokens` does not
fit, and the prompt-only ones let a reply run past the window. Defaults when
a request sends none differ wildly (oMLX 32768, mlx_lm 512,
llama.cpp unlimited, vLLM/SGLang the rest of the window, Ollama 10 ×
`num_ctx`), so lulu always sends one. Anthropic's
`stop_reason: "model_context_window_exceeded"` means the window, not
`max_tokens`, ended the reply.

As built (`capabilities_core::budget::WindowPlan`):

- **The reply** is a configured `max_tokens`; else a fifth of the window,
  never below 8192 (or a quarter of a small window) nor above 32,768, then
  clamped to any known output cap. An unknown window gets 8192.
- **The input budget** (`usable_input`) is the window, or a separate input
  limit, less the reply. Budgeting never holds back more than half the window,
  so even a configured reply as large as the window leaves the prompt room.
- **Each request's `max_tokens`** (`max_tokens_for`) is the whole reply while
  the prompt leaves room, then what the window has left. A prompt past
  `hard_input`, which leaves less than a 1024-token answer (or the whole reply,
  if that is smaller), is never sent: the turn ends "context full", pointing
  at `/compact` and `/model` settings. Compaction triggers at 90% of the
  window or `hard_input`, whichever is lower, so it fires first. Under a
  separate input limit below the window, the limit is the ceiling the shares
  are of: the soft, proactive and compaction thresholds (70%, 80%, 90%)
  are of the limit, so they keep their headroom before it instead of all
  landing on it. A limit at or above the window changes nothing.
- **A reasoning request** asks for the answer's room plus a thinking allowance:
  its thinking counts against `max_tokens`, so the
  plan adds the allowance to the reply it holds back for the answer, instead
  of asking for the whole output cap. The allowance is the model's
  `reasoning_budget` (config, beside `context_window`; `/model` › Model
  settings), else a quarter of the whole output cap (at most half the window;
  the plain reply where there is no cap). The sum never passes the engine's
  own cap on a reply nor half the window (`WindowPlan::reasoning_reply` and
  `reasoning_allowance`). Where the engine's profile records a cap on
  thinking (oMLX, measured on both APIs; vLLM; llama.cpp), the allowance goes through it:
  `Reasoning::Capped { tokens: allowance, effort }` is, on oMLX, `thinking:
  {type: enabled, budget_tokens}` over Messages and `thinking_budget:
  allowance` over Chat Completions, and carries no level there (oMLX
  ignores the hint). Where the profile records the hint as honoured too (vLLM,
  and llama.cpp over Chat Completions: its Messages converter drops the level,
  so the budget goes alone there), the person's level goes beside the cap (`effort`,
  `bundle::effort::request_reasoning`): the level as the backend's own
  `reasoning_effort` or `output_config.effort`, the cap as the engine's
  budget, two fields on the wire. The level goes out only where lulu can back
  one (a published or declared level, "The effort levels" below), as for an
  effort alone. A level of `none` goes beside the cap like any other: where it
  turns thinking off the budget is moot, and where the engine drops it
  (gpt-oss over llama.cpp thinks at its default) the budget still bounds the
  thinking. Each engine's level and budget were measured apart,
  not together. The client-side cut-off (below) holds the stream
  half as long again as the cap, as a backstop.
  Anywhere else the request is the plain one, with the `max_tokens` the plan sets. On a
  cloud that is effort-based this asks for less than the whole cap (OpenAI's
  gpt-5 class 128,000 becomes 64,768, an Anthropic model with a 64,000 cap
  48,768), and hidden reasoning is bounded only by `max_tokens`; a person who
  wants more sets `reasoning_budget`. A configured `max_tokens` is the
  answer's room: with no `reasoning_budget` it is the whole reply, with one the
  budget comes on top.
- **Requests that name no `max_tokens`** (a capability's own call) get
  `providers::UNSET_MAX_TOKENS`, 8192, where one must be sent: Anthropic
  requires it, and a local server's own default may be tiny or unbounded. The
  official OpenAI cloud gets `max_completion_tokens` and otherwise none.
- **The cloud tables carry output caps** where they sit below the default
  reply, and every cap for a reasoning request: OpenAI's gpt-6 and gpt-5.6
  (window 1,050,000, input 922,000, output 128,000), gpt-5.5 (128,000),
  gpt-4.1 (32,768), the gpt-4o class (16,384); Anthropic's current Opus,
  Sonnet and Fable 128k; Haiku, Sonnet 4/4.5 and Opus 4.5 64k; Opus 4/4.1
  32,000; Claude 3 models 8192.
- **Anthropic's `model_context_window_exceeded`** is read as `max_tokens`: an
  unfinished reply, continued the same way.

### Window plan

`capabilities_core::budget::WindowPlan` is the one place that decides how a
window is split. `WindowPlan::compute(&ModelLimits, &EngineProfile)` returns
the reply and the reasoning reply, every threshold (soft, proactive, compaction
trigger, usable and hard input), the project guide's byte cap and the offload
budgets of a tool result and of a deliverable, and how many spilled outputs the
memory recall lists (`recall_entries`: one per 8,192 tokens, between 3 and 10,
10 for an unknown window). The fractions (the reply
share, the guide fraction, the spill eighth, the shed and compaction fractions) and the recall's per-entry count are
private constants beside it; no other share of the window, or count scaled by
it, is hard-coded. The model reports its profile (`Model::engine_profile`)
and the capability and maintenance contexts carry it beside the limits.

The gauge and the agent read one profile. The model reports the profile
of the engine its endpoint cache holds, and a frontend reading config alone
(`ModelFacts::profile_of`, which the plan, the TUI gauge
(`App::engine_profile`), ACP and the thinking switch all use) reads the same engine, seen over the same API. Building a model
(`resolve_model`) settles in that cache what config already says (an engine it
names, or the official cloud's own; an engine it named before and no longer
does is dropped), so no number or fact differs before the background detection
has run; a detection is kept. A test builds the model and compares (`bundle/model_facts.rs`).
They can still differ where a model is not built from the config read (a
refused cleartext endpoint, which sends nothing; a config change the agent
applies when the running turn ends) and between two providers that share an
endpoint but whose config says different things of its engine (building the
auto one drops the cached engine the other named). The adapters that read the
cache (the request adjustments, the token count, the thinking body) see a
named or cloud engine from the first request too, not once detection has run.
No number differs either way, since the plan reads no engine fact.

No engine fact changes a number (the plan differs per engine only where a
recorded measurement says it should), so every engine's
plan is the plan of its limits alone. A golden test
(`sdk/agent/src/window_plan_tests.rs`) pins the numbers for every engine
over eight windows and five limit shapes.

### The plan is shown

What each part of a request may take is shown beside the limits, in the same
words in every frontend (`present::plan_rows`, three rows):

| Row | Value | From the plan |
|---|---|---|
| Reply room | `4,096 tokens` | `reply`: the `max_tokens` a request asks for when the prompt leaves room |
| Thinking allowance | `2,048 tokens`, or `none beyond the reply room` | `reasoning_allowance`: the room a reasoning request adds to `max_tokens` for thinking, and the bound the client puts on it only where nothing on the request controls the thinking: the engine has an off switch and no level goes on the wire, or the person set a `reasoning_budget` the engine cannot take (below). `none` when the caps leave no room (for example a configured `max_tokens` with no `reasoning_budget`, or an engine output cap no larger than the reply): thinking still runs, sharing the reply room, and what bounds it is the backstop (three quarters of the reply, below) and the repeat watch, with the engine's own `max_tokens` after them |
| Tool result cap | `4,000 characters each, more goes to a file` | `offload_chars`: the length past which a tool result spills to a file; it counts characters, and a `read` is never moved |

They follow the limits in `/model`'s `Engine and limits`, `/status` (TUI sheet,
one-shot and ACP, all from `status_report`) and ACP's `/settings` (all
`present::model_fact_rows`, which carries the plan in `ModelFacts::plan`), and
sit under the window in `/context` (the TUI sheet's `Plan` group; the Markdown
of the headless `/context` as a second table, `ContextBreakdown::plan`). What a
part has *used* is the existing figures: `/context`'s used total and its parts;
the thinking and reply rows are limits, not meters, because no part of a turn is
metered apart from the request's own size and the turn's total.

### The reasoning instruction

`CompletionRequest::reasoning` (`model::Reasoning`) says what a request means
to do about the model's reasoning: `Off`, `Effort(level)` (the provider's own value, verbatim)
or `Capped { tokens, effort }` (a cap, with the level beside it where the
engine honours both); `None` is no instruction (an auxiliary call). The run loop
makes it from the session's effort (`bundle::effort::request_reasoning`): the `off`
level, the retry after a reply that was only reasoning, and a turn's
ceiling after a stop for thinking too long (`bundle::effort::Ceiling::Off`) are `Off`;
a ceiling of one level (`Ceiling::Level`) lowers the level the request carries. The providers write the wire from it:
an effort level, alone or beside a cap, goes out as `reasoning_effort` (Chat
Completions) or `output_config.effort` (Messages); `Off`, a `Capped` with no
level and `None` write no effort field (the engine adapters, below, write the
engine's own off and cap). A
test per protocol pins the bodies.

### The engine writes the thinking setting

The reasoning instruction of the request is written into the body by the
engine's adapter (`providers::engine::thinking`, beside `adjust_request`), and
**only from a fact the engine's profile holds**: an engine with no
recorded fact, or an instruction the profile has no fact for, sends the plain
request. For oMLX (its thinking row, measured 2026-10-05):

| API | Instruction | Written |
|---|---|---|
| Chat Completions | `Off` | `chat_template_kwargs: {enable_thinking: false}`, alone (with the top-level `enable_thinking` too, oMLX answers 422) |
| Chat Completions | `Capped(n)` | `thinking_budget: n`, with thinking left on (measured 2026-10-10: the server stops the thinking at the budget and the model closes its own think block; a person's own `thinking_budget` is kept, and none is written beside a person's own `enable_thinking: false`, which on some output parsers would make the budget processor force the close sequence into the answer; a server that refuses the field gets the request again without it) |
| Messages | `Off` | `thinking: {type: disabled}` |
| Messages | `Capped(n)` | `thinking: {type: enabled, budget_tokens: n}` |
| either | effort level | nothing: oMLX ignores `reasoning_effort` and `output_config.effort`, so a request to it carries no level (the backends leave it out where the engine's profile records the hint as ignored; the request keeps its reasoning, so the reply room and the thinking cut-off still follow it), and its frontends offer no effort |

`Off` stays the template flag on Chat Completions even though, on a
Nemotron-class template, the model sometimes writes a draft answer ahead of the
real one that a stream shows as answer text (10% to 20% of streams across
three samples at lulu's default temperature, 17 of 110 pooled, about 15%):
the flag is right on every other model measured, and a
stream's draft cannot be cut without guessing (the server hides the stray tag,
and a guessed cut cuts legitimate replies). The clean way to bound thinking there is the cap (a
`reasoning_budget` of about 256 and up: a budget of 64 cost two of four models
some answers), which the adapter writes (`engines/omlx.md`, "Thinking cap
on Chat Completions"). The cap is sent once the engine is known (named in
config, or found by the background detection, which the first turn after a
load waits for, 2 s at most: a server too slow for that gets that request
with none), sized by the model's
`reasoning_budget` or else the default allowance (a quarter of the output cap:
8,192 tokens on oMLX, 2,048 when the window is unknown). `reasoning_budget` is
set in the home config or `/model` only; a project's config strips it.

The adapter writes on top of the body a configured `extra_body` leaves: its
flag joins a person's own `chat_template_kwargs`, and a person who sets the
flag themselves (either form) keeps their value and nothing is written. **Fails soft**: when the engine answers HTTP 400 or 422 whose
words name a field the adapter wrote, the request is sent once more without the
adapter's fields and one line is logged, so a wrong adapter costs one extra
request, not a failed turn; any other error, or a second rejection, is the
turn's. The same off switch serves `thinking off` and the length-limit
retry: a reply that was only reasoning is asked again with `Off`, which
on oMLX, vLLM, Splash and llama.cpp, and over Chat Completions on `mlx_lm` and `SGLang`
is their own switch and elsewhere the plain request with no effort hint
(`sdk/agent/src/run/tests/engine_off_switch.rs` pins the bodies through a real provider, on both protocols and on a re-sent retry).

### The other engines' thinking rows

The thinking adapters of the engines other than oMLX were written from their
specs, with no live run: each fact was tagged *documented* in
`providers::engine::profile` with the doc that states it
(`docs/design/engines/<engine>.md`, which cites the source file and line), and
where a spec says nothing the field stays *unknown* and the request is
the plain one. Where a spec states a control only indirectly, the row follows the
literal statement and no more. vLLM's row (below) and `mlx_lm`'s ("Measured" in
`engines/mlx-lm.md`) have been measured.

| Engine | off | effort | toggle | cap | Written for `Off` (Chat Completions only) |
|---|---|---|---|---|---|
| llama.cpp | **measured** | **measured** | **measured** | **measured** | `reasoning_effort: "none"` with `thinking_budget_tokens: 0`; `Capped(n)` is `thinking_budget_tokens: n` (see "llama.cpp, measured" below). Written from the specs first (`"none"` alone, which gpt-oss's template ignores), then measured |
| `mlx_lm` | **measured** | **measured** *no* | **measured** | **measured** *no* | `chat_template_kwargs: {enable_thinking: false}` (the only control, `server.py` 550-557; `reasoning_effort` and the budget fields are ignored; measured, see "Measured" in `engines/mlx-lm.md`) |
| Splash | documented | documented | documented | documented | The same fields as vLLM's, from its source and docs (`engines/splash.md`): `reasoning_effort: "none"` and `Capped(n)` as `thinking_token_budget: n` on Chat Completions; `thinking: {type: disabled}` and `{type: enabled, budget_tokens: n}` (from 1,024 up, below `max_tokens`) on Messages. Over Messages an omitted `thinking` is off on Splash, so lulu always writes it for a request that thinks, and the level rides beside it as `output_config.effort`: a cap that can be written (from 1,024 up, below `max_tokens`) is `{type: enabled, budget_tokens: n}`; with no cap (the allowance is 0, the cap is under 1,024 or not below `max_tokens`) it is `{type: adaptive}`, which reasons at the level, bounded by `max_tokens`; `Off` is `{type: disabled}`. Not run row by row |
| `SGLang` | documented | documented | documented | documented *no* | `reasoning_effort: "none"` (it sets `enable_thinking=false`, `protocol.py` 899-911; turned thinking off on one model). Messages `budget_tokens` is accepted and not enforced (`anthropic/serving.py`) |
| vLLM | **measured** | **measured** | **measured** | **measured** | `reasoning_effort: "none"`; `Capped(n)` is `thinking_token_budget: n` (see "vLLM, measured" below). Written from the specs first (nothing: `none` was not stated), then measured |
| Ollama | unknown | documented | unknown | unknown | the engine's row records nothing: on one model `reasoning_effort: "none"` turns thinking off and the other levels turn it on; not a fact for every model, see "Measured" in `engines/ollama.md`. Per model, `/api/show` fills it (below): `Off` is `reasoning_effort: "none"` for a model that lists `false` beside another value in `thinking.values`, or that lists the `thinking` capability with no `thinking` object |
| LM Studio | unknown | unknown | unknown | unknown | nothing: its controls are on its native API (`/api/v1/chat` `reasoning`), not on Chat Completions |
| Anthropic, OpenAI, OpenRouter | unknown | unknown | unknown | unknown | nothing (see below) |

`toggle` means the off instruction can be sent without touching the effort
level the person chose: a template flag of its own, or a dedicated value of
the effort field (`none`) sent in place of the level. A person's own
`reasoning_effort`, `enable_thinking` or
`chat_template_kwargs.enable_thinking` is left as they set it. No cap is
written anywhere (none is documented). The same fail-soft retry covers
every row (the tests' error bodies are made up to name the field; no engine's
real wording is recorded).

#### vLLM, measured

vLLM's row was measured on 2026-10-08 (0.31.0, `RedHatAI/Qwen3.8-27B-INT4`,
`engines/vllm.md` "Measured"), and the adapter writes it:

| API | Instruction | Written |
|---|---|---|
| Chat Completions | `Off` | `reasoning_effort: "none"` (0 reasoning tokens, 3 of 3 on the fixed prompt) |
| Chat Completions | `Capped(n)` | `thinking_token_budget: n` (stopped at n-1 reasoning tokens for 100 and 400, none for 0, then the answer); a server launched without a reasoning parser refuses it by name and the fail-soft retry sends the plain request |
| Messages | `Off` | `thinking: {type: disabled}` |
| Messages | `Capped(n)` | `thinking: {type: enabled, budget_tokens: n}` when n is 1,024 or more and below `max_tokens` (vLLM answers 400 otherwise), else nothing |
| either | effort level | the usual `reasoning_effort` / `output_config.effort`; beside a cap (`Capped` with a level) both go out, the level in that field and the cap as above |

Effort is honoured coarsely: `low` and `medium` think about a fifth as long as
the template's `xhigh` default on a long think. **The levels a model takes are
its chat template's:** this model's lists `none`, `low`, `medium` and `xhigh`
and answers 400 to `high` and `max`, and lulu's default level (`low`) is fine
while a person's `/effort high` on it is a 400 that is not retried (an effort
level is the person's own, not a field the adapter wrote). lulu does not
read the list from the server.

#### llama.cpp, measured

llama.cpp's row was measured on 2026-10-29 (b11960, `ornith-1.5:35b` with a
Qwen-style template and `gpt-oss-20b` with the harmony one,
`engines/llamacpp.md` "Measured"), and the adapter writes it:

| API | Instruction | Written |
|---|---|---|
| Chat Completions | `Off` | `reasoning_effort: "none"` with `thinking_budget_tokens: 0` (`"none"` alone turns thinking off only where the template reads `enable_thinking`; the budget of 0 did on both templates, in all 66 replies probed across both APIs) |
| Chat Completions | `Capped(n)` | `thinking_budget_tokens: n` from 256 up, else nothing (held on the Qwen-style template; loosely on gpt-oss, where a budget of 64 answered 500 in 4 of 16 and 256 never did) |
| Messages | `Off` | `thinking: {type: enabled, budget_tokens: 0}` (the converter maps only `enabled`; `{type: disabled}` is dropped and the model thinks) |
| Messages | `Capped(n)` | `thinking: {type: enabled, budget_tokens: n}` from 256 up, else nothing |
| Chat Completions | effort level | the usual `reasoning_effort`; beside a cap both go out (`reasoning_effort` with `thinking_budget_tokens`, the budget from 256 up). The template decides (gpt-oss's honours `low`, `medium`, `high`: about 74 reasoning tokens at `low`, 1,507 at `high`; the Qwen-style one reads none) |
| Messages | effort level | nothing: the converter drops `output_config.effort`, so the profile records the hint as ignored over Messages (`thinking::effort_on`) and a Messages provider is offered and sent no level |

The engine publishes each model's levels in `/props`
(`chat_template_caps.reasoning_effort_levels`), and lulu reads them with the
window (step 2 of "The effort levels", below). The list says what the template
renders, not what the model was trained on: llama.cpp lists every level among
`minimal, low, medium, high, xhigh, max` whose render differs from an unknown
level's, so a template that writes any string into its prompt (gpt-oss's
harmony) lists all six where three are real. **A list that names every level
probed is read as no answer**: it says the model reads a level, not which, so
the person's declaration applies (for gpt-oss, `effort_levels: [low, medium,
high]`), and without one the model is unknown. Taking it as published would
offer `xhigh`, which thinks between `medium` and `high`, and would override a
declaration, since a published list wins. `[]` with `supports_reasoning_effort:
false` (a Qwen-style template) is a model with no effort control; any other
list is read like every engine's (`effort_levels::llama_cpp_effort_levels`).
Two limits to know. The rule is tied to the probe set of b11960: a build that
probes fewer levels would have harmony list five of six, read as a real list.
And `[]` is the probe's verdict too, so a template that reads the level only on
some branch could read as having no effort control, which a declaration does
not override (a published list wins, as for every engine). The list is kept
only from an answer that names the model's window (a router's bare `/props`
reads 0), under the model the requests name, and an answer that says nothing
usable forgets what an earlier one kept: llama-server serves any name with the
model it has loaded, so a restart with another model must not keep the first
one's levels.

**The switch is per API.** The specs of `SGLang` and `mlx_lm` state a thinking
control for Chat Completions only, so over Messages their adapters write
nothing, and a provider speaking Messages to `SGLang` reports no off switch
(`providers::engine::profile_on`, which claims the switch only where the
adapter writes `Off` on that API, so the claim and the body cannot disagree).
`thinking off` is refused there and the client-side cut-off has no off switch to recover with (it tells the model). oMLX,
vLLM, Splash and llama.cpp have one on both APIs; over
Chat Completions `mlx_lm` and `SGLang` have one too:
`thinking off` is allowed on them and the cut-off can turn thinking off there (where no level of the model goes on the wire). The
`effort` fact is per API too where one API drops the hint the other passes on
(`thinking::effort_on`): llama.cpp's Messages converter drops
`output_config.effort` (measured), so over Messages it reads as ignored
and no level is offered or sent. Elsewhere it stays the engine's, as its spec
states it for Chat Completions; Splash keeps it over Messages too, where the
level goes beside `thinking` (`output_config.effort` with `thinking: enabled`, or `adaptive` where no cap can be written).

**The clouds stay unknown in the engine table on purpose.** Their specs do
record thinking controls, but per model, and a profile is per engine:
Anthropic's Opus 5.5 answers 400 to `thinking: {type: disabled}` and to
`{type: enabled, budget_tokens}` (thinking is always on there) while older
models take both, OpenAI's `reasoning_effort` values differ by model
(`gpt-6-astra` has no `none`), and OpenRouter's `reasoning` object has a
`mandatory` flag per model. Writing a per-engine fact would send a rejected
request and a retry on every step for those models. The per-model reading
below is what fills the gap.

### The clouds' per-model thinking

Anthropic and OpenRouter publish the control in their model lists (and Ollama in `/api/show`, below the table), so lulu
reads it from there (`providers::engine::listed_thinking`) and keeps it per
endpoint and model, tagged *documented* (the API's published answer, not a
live run). The list is read in the background when a model is loaded,
with the limits reading that already fetches it (`read_engine_limits`):
Anthropic's `GET /v1/models` page that names the model gives the whole page's
entries at no extra request; OpenRouter's catalog (`GET /api/v1/models`, the
list detection already reads) is fetched once per endpoint, because a model
already in the cache needs no second read. A failed or slow read (2 seconds,
like every adapter read) leaves the model unknown and changes nothing: the
read is fail-soft and never on the path of a turn.

| Cloud | The list says | Off | Cap | Effort | Written |
|---|---|---|---|---|---|
| Anthropic | `enabled` supported, and no effort control (Haiku 4.5) | documented | documented | documented *no* | Messages: `Off` is `thinking: {type: disabled}`, `Capped(n)` is `{type: enabled, budget_tokens: n}` |
| Anthropic | `enabled` supported, and an effort control (Sonnet 4.6) | documented | documented *no* | documented | Messages: `Off` only; effort stays the knob, so `Capped` is the plain request |
| Anthropic | `enabled` unsupported (Opus 5.5: `adaptive` only) | documented *no* | documented *no* | as listed | nothing: the plain request |
| OpenRouter | `reasoning.mandatory: false` | documented | unknown (the object lists none) | `reasoning.supported_efforts` non-empty | Chat Completions: `Off` is `reasoning: {enabled: false}` |
| OpenRouter | `reasoning.mandatory: true` | documented *no* | unknown | as listed | nothing: the plain request |
| either | no capability in the entry, entry not listed, list not read | unknown | unknown | unknown | nothing: the plain request |
| OpenAI | its list publishes **no** capability (`reasoning_effort` values are on the model pages only) | unknown | unknown | unknown | nothing: stays unknown |
| Ollama | `/api/show` `thinking.values` lists `false` beside `true` (boolean model) | documented | unknown (no budget field) | documented *no* | Chat Completions: `Off` is `reasoning_effort: "none"`; no level is offered |
| Ollama | `values` lists `false` and named levels | documented | unknown | documented | Chat Completions: `Off` is `reasoning_effort: "none"`; the named levels are offered |
| Ollama | `values` lists named levels, no `false` (gpt-oss) | documented *no* | unknown | documented | nothing for `Off`; the named levels are offered |
| Ollama | `values` is `[true]` or `[false]` | documented *no* | unknown | documented *no* | nothing: the plain request, no level offered |
| Ollama | no usable `thinking` object, `capabilities` lists `thinking`, `/api/version` 0.34.3 or later (Ollama 0.40.18 on `qwen35moe`) | documented | unknown | the engine's row (documented), no level published | Chat Completions: `Off` is `reasoning_effort: "none"`; no level of its own, the person's declared levels apply |
| Ollama | no `thinking` object and no `thinking` capability, or a version before 0.34.3 or unread (which has no object for any model, gpt-oss included) | unknown | unknown | unknown | nothing: the plain request |

Ollama is read from `POST /api/show` (`thinking: {values, default}`, `ShowResponse.Thinking`, first in v0.34.3), not from a model list, and by the same rule: kept per endpoint and model (replaced or forgotten by the next answer, since a tag pulled again is another model), fail soft, tagged *documented*, over Chat Completions only. `/api/show` and `/api/version` are asked beside `/api/ps` in the limits reading (two extra requests, in parallel with `/api/ps`; the first turn's wait for the engine reading, up to 2 seconds, includes them); neither loads the model, so a model `/api/ps` does not list has its controls and no window. A reading whose `/api/version` failed and whose `/api/show` has no usable `thinking` object decides nothing: what an earlier reading kept for the model stays. `default` is not stored: nothing reads it, so a boolean model that defaults off thinks less than asked while lulu's thinking is on. A person's own `reasoning` or `reasoning_effort` is kept. A model whose `capabilities` list `thinking` but whose answer has no usable `thinking` object gets the switch alone, only from an Ollama whose `/api/version` is 0.34.3 or later (before it no model has the object, gpt-oss included, so a missing one says nothing; an unread version is an older one): Ollama's OpenAI route maps `reasoning_effort: "none"` to `think: false` for every model (`openai/openai.go`, `ThinkingFromReasoningEffort`), and `none` turned thinking off in the one run on record (`ornith-1.5:35b`, `qwen35moe`); it is *documented* because that run covers one model family, and a model that ignores `none` costs one wasted request (the client-side cut-off asks again without thinking, and a model that thinks anyway goes on the told path and the backstop, with `max_tokens` after it); a template that ignores `.Think` streams its thinking as content, bounded by the text's repeat watch and `max_tokens` (`engines/ollama.md`, "Known risk"). A `thinking` object that lists a value still wins. The page of the engine has the derivation (`engines/ollama.md`, "Thinking per model").
The profile a model reports (`Model::engine_profile`, and
`providers::engine::profile_for` for a frontend with only config) carries its
own list entry, so everything that reads the profile follows it with no new
rule: `thinking off` is offered for a model that has the switch and refused
with the usual reason for one that does not, the client-side cut-off
can recover with it, and a `Capped` request goes through its cap. The adapter
writes only from that fact, keeps a person's own `thinking` (Anthropic) or
`reasoning` / `reasoning_effort` (OpenRouter) as set, and fails soft like
every adapter: a 400 that names the field costs one extra request.

**The effort levels.** lulu offers and sends a reasoning effort only for
levels it can back, and finds them in this order
(`providers::engine::effort_levels_of`, which the frontends and the backends
both go by): (1) an engine whose profile says it ignores the hint (oMLX
and `mlx_lm`, measured, and llama.cpp over Messages), or a model whose own
thinking control says it takes no effort (Ollama's boolean-only models), takes
none; (2) the levels the model's own list
published (for Ollama, the level names in `/api/show` `thinking.values`; a boolean-only model takes none whatever is declared); (3) the levels the person declared under the provider
(`effort_levels: [low, medium, high]`, the user's own config only: it decides
whether an effort field is sent at all, so a project file cannot set it, and
names the protocol does not have are ignored); (4) otherwise nothing. The
protocol's levels (`providers::effort_level_names`) are only the grammar a
published or declared level is checked against, never an offer: no level list is
written into lulu from a spec. A model with no answer is *unknown*: no picker,
no `effort` option in ACP, no effort in the words, a locked row in the Effort
tab, `/effort` says how to get one (`present::EFFORT_UNKNOWN`: declare levels, or
run `lulu engine check --efforts`), and the backends send no effort field. A
model that is *unsupported* (its engine ignores the hint, or its list says it has
no effort control) says so instead (`present::EFFORT_IGNORED`). Both are
`agent::effort_unavailable`, not "no model".

Anthropic's list says which levels a model takes
(`capabilities.effort.{low,medium,high,xhigh,max}.supported`), and lulu keeps that
beside the thinking control, per endpoint and model
(`providers::engine::effort_levels`, read by the same fail-soft background read,
so a model is unknown until it has been read). `agent::effort_levels_for(cfg,
model)` is what a frontend offers. The backends send `effort_for_wire`: for a
level the model does not take, the nearest one it does (the strongest below it,
else the weakest above, `providers::engine::clamp`), so a level stored for
another model or chosen before the list arrived never reaches the wire as a 400
(`agent::effort_shown` shows that same level). OpenRouter publishes its levels
per model in the catalog (`reasoning.supported_efforts`, read with the catalog,
once per endpoint) and LM Studio in `GET /api/v1/models`
(`capabilities.reasoning.allowed_options`, read with its window): both are kept
to the levels the `OpenAI` protocol names (a published level it has no name for,
such as `minimal` or `max`, is not offered, because it could not be sent). One
rule for both: an empty published list is a model with no effort control; a list
with nothing the protocol names is no answer (for LM Studio a model whose options
are only `off` and `on`: those are the native `/api/v1/chat` `reasoning` field's
values, and what the OpenAI-compatible endpoint lulu sends `reasoning_effort` to
does with it for such a model is not measured), so that model is unknown; a list that is only `none` once
the rest is dropped is no answer either, since every chosen level would move to
`none`, which turns thinking off. llama.cpp publishes the loaded model's levels
in `/props` (`chat_template_caps`, read with its window over Chat Completions
and kept under the model the requests name) by the same rule, with one more:
a list of every level its probe tries is no answer (see "llama.cpp, measured" above).

Two limits to know. A model picked by an Anthropic alias (`claude-sonnet-4-5`)
is not in the list, which holds dated ids, so the adapter asks for that one model
(`GET /v1/models/{id}`) and keeps the answer under the id that was typed. And the
engine cache is keyed by endpoint, so two providers at one address that name
different engines can disagree about it: the backend goes by the engine resolved
last, the frontends by each provider's own config.

What a verification records (`lulu engine check --efforts`, below) is how an
engine's answer reaches step (1) or a profile's levels; until then the person's
declaration is the way to turn an effort on, and it is the person's statement,
not lulu's guess.

Things to know:

- **Effort stays the knob where the model has one.** A cap recorded for such a
  model would add a fixed thinking budget to its `output_config.effort`, so a
  cap is recorded only for a model that lists no effort control: a model
  with both `enabled` and an effort control takes the off switch and keeps
  `output_config.effort`.
- **`Capped(n)` is written only when the API would take it:** `n` at least
  1,024 and under `max_tokens`, and the body carries no forced `tool_choice`
  (`any` or `tool`), `temperature` other than 1, `top_k` or `top_p` under 0.95,
  which Anthropic rejects beside `enabled` thinking. Otherwise the request is
  the plain one (no thinking field), so the client-side cut-off, which counts from `n`,
  never disagrees with a budget the API was sent.
- **A model that takes the cap thinks by default.** With `thinking` on (the
  default) such a model (Haiku 4.5) gets a budget of the plan's allowance on
  every request. `thinking off` turns that off.
- **The list can arrive mid-turn:** a first `Capped` step after steps sent with
  an effort level may carry a `tool_use` turn with no leading thinking block,
  which Anthropic answers with a 400 naming `thinking`; the fail-soft retry
  absorbs it at one extra request.
- The client-side cut-off is armed for these models too, since their profile
  records an off switch (`has_off_switch`).

### Thinking on/off is its own setting

Two live settings, both kept per provider *name* in the session and saved as
a per-name default: `effort`, the level (the provider's own values,
`none` among OpenAI's; **`off` is not a level** and is gone from the lists),
and `thinking`, `on` or `off` (saved beside the effort as
`capabilities.thinking-switch.configurations.<provider>`; `on` until saved).
A request carries the effort only while thinking is on (`bundle::effort::request_reasoning`);
with thinking off, on an engine whose profile records an independent toggle
and an off switch (`ThinkingControl::has_off_switch`), it says `Off` and the
engine's adapter writes it. The toggle never touches the stored level,
so turning thinking on restores it, and `/effort <level>` while thinking is
off is stored and applies then. Where the profile records no off switch
(unknown on LM Studio, on OpenAI, on Anthropic, OpenRouter and Ollama until their model list or `/api/show` is read or for a model whose entry lists none, and on every engine over Messages but oMLX and a listed Anthropic model), setting thinking `off` is refused
with that reason rather than mapped onto some effort level, and a stored
`off` is ignored. A leftover `effort = "off"` in a saved config is an
invalid level and falls back to the default, with no migration. The TUI and
ACP surfaces of these two settings: `/thinking` and `/effort` are two commands, the Effort tab has a Thinking group above the levels (a locked row where there is no switch), ACP lists a `thinking` option before `effort` only where the engine has one, and `/status` and ACP's `/settings` show `Thinking: on · Effort: low`, `Thinking: off` or `Effort: low` (`/thinking` itself opens the sheet or prints the state), where the TUI's status row and the app's tray show the brief form (`On`, `Off`, `Low`), and nothing for effort on a provider with no effort levels (no status segment, no `/settings` row).

### The client-side thinking cut-off

No engine is left to think without end, but where the engine controls its
own thinking lulu does not second-guess it. While a reply streams, the run loop
counts the bytes of `ThinkingDelta` at the prose rate
(`model::estimate::PROSE_BYTES_PER_TOKEN`) and stops reading when they pass the
request's limit, and a `RepeatWatch` reads the same thinking for a loop
(below), on every engine. The rule is the same on every engine, and the agent
names none: **where the engine can control the thinking of a request, lulu adds
no allowance cut of its own; its own cut is a fallback for a request nothing
controls, it sticks for the rest of the turn, and repeated cuts end the turn.**
The engine controls a request when it is `Reasoning::Capped` (built only from
the profile's cap fact), or when the request's effort level really goes on the
wire for this model: `Model::effort_step(level)` is `Some` (the per-model effort
fact is not false, and the model's list or the person's declared levels name
levels). A person's `reasoning_budget` wins over all of it: it is sent where
the engine takes a budget (the cap), and held client-side where it cannot be.
The two safety nets stay everywhere: the repeat watch, and the backstop on the
length of the thinking.

What the limit is, and how the run goes on after the stop, is
`run::stream::thinking_stop::thinking_guard`, from the request's reasoning, the
profile's off switch, the model's `effort_step` for the request's level and
the plan (`WindowPlan::reasoning_budget_set` says whether the allowance is the
person's budget or the default quarter of the reply):

| Request | Limit | Recovery on a stop |
|---|---|---|
| Off, or none | backstop | `Told` |
| `Capped`, off switch | 1.5 x the cap, else the backstop (the more of the two, even past `max_tokens`) | `ReasoningOff` |
| `Capped`, no off switch | backstop | `Told` |
| Effort, the person set a `reasoning_budget` | the allowance (= the budget) or the backstop, whichever is less | the ladder at the allowance; at the backstop `ReasoningOff` where there is an off switch, else the ladder (a budget past the backstop is the backstop) |
| Effort, level on the wire, no budget set | backstop only | `ReasoningOff` where there is an off switch, else the ladder |
| Effort, no level on the wire, a re-ask can differ (an off switch) | the allowance, else the backstop | the ladder at the allowance; `ReasoningOff` at the backstop |
| Effort, nothing to lower | backstop | `Told` |

The ladder for an effort request: `ThinkingRecovery::SteppedDown { to }` where
`effort_step` names a level below the one sent, else `ReasoningOff` where the
profile has the off switch, else `Told`. A `Capped` request never steps down a
level: it goes `Off`. So a person's budget on an engine with no cap, no levels
and no off switch is cut at the budget and told. A stop at the backstop skips
the ladder where the engine has the off switch and the request had reasoning
on: a thought that ran past three quarters of the whole reply is not cured by
a level down, so the recovery is `ReasoningOff` whatever level is below
(`thinking_guard` returns both: its `recovery` is the one of a stop at its
limit, and its `repeat_recovery` is the ladder (`thinking_repeat_recovery`),
which a stop of the loop guard keeps, since a loop is no reason to turn the
thinking off where a level down may do).

`effort_step` is the model's own fact, from the same answer the wire level
comes from (`providers::engine::effort_levels::step_for_wire`): `sent` is the
chosen level, or the nearest level the model takes, and `below` the strongest
level it takes under `sent` (never `none`, which turns thinking off). It is
`None` where no level goes out (the engine ignores the hint, the model's list
says it takes none, nothing is listed or declared). The decorators
(`InstrumentedModel`, `RedactingModel`) forward it, since a missed forward reads
as no level on the wire and quietly brings the allowance cut back.

The backstop is three quarters of the plan's whole reply for the kind of
request, thinking and answer together (`WindowPlan::thinking_backstop`: the
`reasoning_reply` for a request that reasons, the `reply` for one that does
not; 7,680 tokens of the incident's 10,240), or the request's own
`max_tokens` where that is less. Lulu counts thinking at the prose rate, bytes
over four, and an engine counts tokens, so a backstop equal to `max_tokens` was
never reached first: the engine's own length limit ended the stream, with the
thought spent and no answer said. Three quarters leaves the answer a quarter
of the reply and is reached while the engine still has room, so the cut is the
run's, with its recovery, and not a stop at the length limit. That holds only
while the engine's own rate is at least three bytes a token (a quarter held
back, over a count of four): text that runs at two to three bytes a token, as
Chinese, Japanese and Korean do, may still reach the engine's length limit
first, and then the answer nudge below takes it up. The backstop is a last
line behind the repeat watch, which is what finds a loop; it only spares the
last tokens of a runaway thought. It is not the thinking room `max_tokens`
leaves beyond the answer's (`WindowPlan::thinking_room`), and not three
quarters of a `max_tokens` that has shrunk: late in a turn `max_tokens`
shrinks to little more than the answer's room (1,692 and 1,024 tokens), and a
healthy thought that fits in it, with a short call after it, would be cut,
asked again with still less room and cut again; so the plan's share is the cap
only where `max_tokens` is more. A `Capped` request has one and a half times
its cap where that is more (the count is of bytes, not tokens), even past
`max_tokens`: a cap near `max_tokens` has a limit the engine's length limit
reaches first, and the run adds no cut there. A request with no `max_tokens`
has no length limit, and only the repeat watch reads its thinking.

The person's `reasoning_budget` can be more than the backstop: a budget of
16,384 tokens on a reply room of 4,096 asks for 20,480, whose backstop is
15,360. The limit is the lesser of the two, so a budget past the backstop is
never reached before it, and a stop there is a stop at the backstop: reasoning
off where the engine has the switch, else the ladder. A budget under the
backstop is the limit, with the ladder, as before.

A stop at the backstop drops the stream before its `Done`, so the reply never
reaches the length continuation (`continue_after_max_tokens`), and the one
continuation a turn has (`max_tokens_continues`) is not spent by it; the text
carried from a reply cut at the length limit stays with a continuation the
backstop stopped. Where the engine ends the reply first (its length limit,
inside the backstop) a reply of thinking alone gets the answer nudge
(`NudgeKind::LengthAnswer`) and the next request is `Off`, as it did.

**A cut sticks.** A stop whose recovery lowers the reasoning (`SteppedDown`,
`ReasoningOff`) sets `NextRequest::thinking_ceiling` (`bundle::effort::Ceiling`:
`Unlowered`, `Level(level)` or `Off`), and every later request of the turn is
built under it, including re-sends and the rebuild after an in-turn compaction;
a new turn starts unlowered, and so does the run that resumes a deferred
approval (`RunInput::Resume`): it is a fresh run, with the ceiling unlowered and
the stop count at 0. Under a `Level` ceiling the request carries the
weaker of the session's level and the ceiling, by position in the effort
setting's values (also beside a cap): a `/effort` to a weaker level mid-turn is
used, a stronger one is held at the ceiling, and `/thinking off` still gives
`Off`. Only a stop for the length (`ThinkingCut`) sets the ceiling. A stop of
the loop guard (`ThinkingRepeat`) lowers the next request only (the one-shot
`NextRequest::once_ceiling`, which the length-limit retry also uses for `Off`), and
the next thought starts from the session's effort again.

**Repeated cuts end the turn.** `RetryBudgets::thinking_stops` counts, for the
turn and never reset, the stops whose recovery lowers the reasoning (either
kind), outside the final report. The third (`THINKING_STOP_LIMIT`) ends the
turn incomplete (`ThinkingRecovery::Ended`, `IncompleteReason::ThinkingStopped`):
lowering is not a cure for a model that thinks past the limit at every level it
is given. The told stops keep their own rule (two in a row, below).

The partial reply is thrown away before anything is recorded (no half tool call,
no text in the transcript, no thinking block). With a lowering recovery the next
request of the same step carries the lowered effort or `Reasoning::Off` (the
ceiling above, which survives a rebuild or re-send of the request) and the same
tool choice, and nothing is said to the model; a model that thinks past the limit
even then is stopped (at the backstop once it is `Off`, and told, below), so the
length limit is not the only bound on it. Text streamed before the
cut is marked a draft (`FinishRejected`, "the reply was stopped while the model was still
thinking") like any rejected reply, but only the stopped stream's own text
(`draft_bytes`): a first part of the reply cut at the length limit and continued
(or text the run asked again after: a nudged announcement, a re-issued
malformed call, a structured-output repair) stands on every frontend, provisionally
until the answer is accepted, while a `before_finish` veto, which judges the
whole answer, names no part and takes it all back, the first part included
(every frontend holds it revocably). The run names the
cut itself (`ThinkingCut`, `present::thinking_cut`: *The model thought for 2.5k tokens,
past its 2k limit; lowered the effort to high for the rest of this turn*, or
*; turned thinking off for the rest of this turn*, with the limit that was
applied; where the run told the model instead, it ends *; stopped it and told
the model to act or answer*, and *; stopped it and ended the turn* or *;
stopped it and asked again* where the stop ended the turn or came during the
final report): a notice in the TUI, an agent message in ACP, a line on stderr in
one-shot and a `thinking_cut` frame in the HTTP host. A cut holds for the
rest of the turn, not for one step: cut per step, the next step asks to think
again at full effort. On `qwen4:latest` on Ollama (its list
published `low`..`xhigh`), with the cut per step, thinking passed the 2,048-token allowance
(the quarter of an 8,192-token reply) on five requests in one turn, each cut,
asked again with thinking off for 150 to 200 tokens, and then the next step
asked for `xhigh` again: the turn never finished, and a change of `/effort`
did not matter, because the limit was the allowance and not the level. Its
uncut thoughts ran 185 to 1,599 tokens, and the level was a control the engine
had. So the level asked for is left to the engine (it goes on the wire),
and where a cut is made it sticks.

A thought that streams after answer text is not allowed to show that text as
the answer (a cut always fires during thinking, so this is the cut's own
shape). The TUI's rejected-draft row collects the draft back past the thought
that follows it (the thought stays, behind the row; the draft may already be
printed), and ACP holds a thought that arrives behind non-blank held text until
the text is settled (a message, or a draft that goes to the thoughts), so a
draft is never sent as a message because a thought came after it. Text, a
thought, then more text in one rejected reply is one draft: ACP holds text,
thoughts and notices in the order they came and a rejection takes back the text
of every piece; the TUI looks past a live thought (or a repeat-cut notice) to
the printed text before it; one-shot never prints held text a rejection takes.

**A thought that repeats itself is stopped before its limit.** The same
limit arms a `ThoughtWatch` (`run::stream::thought_watch`) on the thinking
deltas: its own watch, reading none of the text, as the text's reads none of
the thinking. On 2026-11-06 (`Ornith-1.5-35B-A3B-MLX-4bit` on oMLX, asked which
search engine it had used) the model's thinking said the same three sentences
again and again for the whole default allowance, 8,192 tokens at about 50 tokens
a second, nearly three minutes, before the engine's cap closed the think
block; the limit was the loop's only end. On 2026-12-19 a thought ran to the
engine's length limit (10,240 tokens, 153 s) with no guard firing: the loop the
text's rule reads is a block of lines coming round exactly, and a thought loops
in other ways. A thought is read more eagerly than a reply, since a false cut
throws away a hidden thought and asks again where a false cut of a reply loses
its end, and it is read with none of the reply's exemptions: nobody asks for a
refrain, a fixture or a tool call in a thought, so there is no fence, table or
tool-call exemption in the two layers that are new. Three layers read every
character of the raw thought:

1. **The exact loop** is the text's rule unchanged (`RepeatWatch`: a block of
   lines coming round a third time, back to back, with its fence and tool-call
   exemptions, so a thought quoting itself once is read on, pasted lines that
   differ in a path or a number are not a block coming round, and one line of
   sixty characters said three times running is a loop in a thought as in an
   answer; a change to the rule is a decision about both streams). It gives
   the precise cut point for exact copies and still catches the one-word
   ``- `eval` `` loop. It is not read once a tool call has begun in the
   stream, as the text's is not.
2. **The stale meter** (`run::stream::stale_meter`) reads words, not lines. A
   word is a lowercase run of letters and `_`, or a run of digits, of at most 16
   characters (a longer run goes on as the next word, so a flood with no break
   in it, `aaaa…`, `hahaha…` or base64, is the same words again and again);
   punctuation, markdown and whitespace are dropped; each character of Han,
   kana, Hangul, Thai, Lao, Khmer and Myanmar is a word of its own, and counts
   as half a word. A number is the word it is, so a trace, a table of cases and
   a log say something in every row; only a count, a number one above one of the
   last six numbers said, is one word whatever its value (`Attempt 7` after
   `Attempt 6`, the lines of a list numbered 1 to 60, the rows of a loop with a
   counter in it). Each four words in a row, a gram, is hashed and counted (no
   more than 65,536 different grams are kept, and past that the counts start
   again). Four bars read the text, and any of them cuts:
   - **the streak**: 100 words in a row, each closing a gram the thought had said
     four times already. Nothing new may stand in it, so it is the same lines
     again, whatever the line breaks, the blank lines and a counter do. A walk
     over files with a sentence for each never makes it: the name in each row is
     a gram not said before.
   - **the tally**: a word whose gram was said three times already adds one, any
     other (a gram said once or twice too) takes three away, never under
     nothing, and at 300 it cuts. It reads the loops that say a little that is
     new in each copy (a name, a phrasing taking turns), and needs them to go
     on: a walk, a table or a quote ends before the bar, and where one gram in
     four or more is not yet said three times it does not rise at all.
   - **the chorus**: the same, a line at a time. A complete line with a word in
     it (its words as above, numbers as written) is hashed and counted. A line
     of three words or more that the thought had said three times already adds
     one to the score; a line of any length never said before, a heading or a
     name as well, takes one off; a line said once or twice, and a short line
     said again, leaves it as it is, never under nothing, and at 35 it cuts. It reads what the other two
     cannot: a short block of fixed lines that comes round with a thing or two
     that is new in each copy (a name, a path, a counter by two, a hash, a
     guessed number), where the new words are too few for the tally and the
     fixed lines never stand together for the streak. It needs the fixed lines to
     outnumber the new ones: three fixed lines and one new add two a copy, two and
     one add one, and one fixed line and one new take each other off, so the
     chorus does not read that: a walk with one fixed line under each heading is
     never cut by it, whatever the length of the heading.
   - **the template**: the copy of one fixed line and one line that is new only
     where a name stands, which the chorus cannot read. A line is cut at its
     whitespace into spaced words (a path, a hyphenated name and `a.b(c)` are one
     each, the marks around one are dropped, case is folded, and each character
     of a script written without spaces is one of its own, half a word). A spaced
     word the thought had said fewer than three times, and any number, is a
     **hole**, and holes in a row are one. The spaced words left, in their order,
     with the holes blank, are the line's **skeleton**, and a line has one only
     with three words or more left and one or two holes: a heading that is a
     name or a path has none. A line said fewer than three times whose skeleton
     the thought had said three times already is a **template line**: the
     sentence said before, with a new name, path or number in it, or a new
     phrase, one of words the thought has not said before. Each skeleton has a
     score of its own. A template line adds one to its skeleton's when a
     **fixed line**, any line the thought had said three times already, a short
     one too, was said since the last template line: the pair came round again.
     A line never said that is no template line takes one off each, never under
     nothing. The bar's score is the highest any skeleton has, or a third of
     what all have together when that is more (one count, to which each pair
     adds one and from which such a new line takes one), and at 40 it cuts: so
     each sentence of a row is counted once a row, a walk before a loop does
     not put the loop's cut off, and sentences that take turns reach the bar
     with 120 pairs between them. A list of rows that are all template lines,
     with no fixed line among them, never adds to it. No more than 32,768
     different spaced words and 16,384 skeletons are kept, and past that the
     counts, and the skeletons' scores, start again.

   A word is judged when the character that ends it arrives, and a line when its
   newline does, so the verdict and where it cuts do not depend on how the stream
   is cut into pieces. A letter, a digit of any script (`１`, `①`, `²`, `٣`) and
   a numeral are in a word, and a word is at most 16 characters or 32 bytes, so a
   flood of `Ⅻ` or `🅰` is words as a flood of `a` is. The meter
   reads what the exact rule cannot: a counter in each copy, one word swapped
   per copy, three lines in any order, a spiral of fixed lines with changing lines between them, a few phrasings
   taking turns, a name or a spelled number that is new in each copy, a loop
   after an unclosed fence or inside a tool call written as text, a block with a
   table row in it or of more than 4 KB, one unended line that is JSON so far or
   has an escape in it, one run of letters or digits with no break, and text in
   a script with no spaces. It has no floor of words to wait for and no condition
   on new words: a short thought that loops is cut as soon as a hundred of its
   words are the same ones said four times.
3. **The wordless run** is 2 KB in a row with no letter or digit: whitespace,
   and the floods the meter has no word in (`....`, `***`, `✅✅`, `- - -`).

The layers decide by where, not by which was asked first: of two that could
decide on one piece of the stream, the one whose deciding character is earlier
wins, and the exact rule wins a tie, so the rule named and the place cut are
the same however the stream is split. The meter and the wordless run read on
after a tool call has begun; a thought that loops there is as costly, and the
stop drops the half-reply as the limit's does. The bar the thresholds are held to is in
`run/stream/thought_watch/tests/` (`bar.rs`, `spares.rs`, `limits.rs`), over a
corpus kept in files (`run/tests/thoughts/`, its README, and `expected.tsv`
with what each file does). Of its 109 files, 79 are thoughts that are not loops
(a trace, a log,
a diff and a table of cases, deep paths, numbered files, grep output, a walk
with a template or the same verdict or one fixed line under each heading,
`cargo test` and `jest` output, server-sent events, a
quoted result, draft, plan, block of code or glossary said again with a remark
between, text in Chinese, Japanese and Korean, and thoughts written by hand),
and none is cut: the streak stays at 60 words of its 100, the tally at 150 of its
300, the chorus at 20 lines of its 35 and the template bar at 20 lines of its 40
(eleven rows come inside the line and are only held to not being cut: the same
24-word verdict about 20 files, the tags `v1.N.0` thirty times, four that the
chorus reads at 22 to 28: `cargo test --workspace` of 37 crates, half of them
without tests, `jest` over 25 files, 20 drafted tests in a fence, and a review of
30 files with three fixed lines and two sentences for each; and five that the
template bar reads at 31 to 34: 40 server-sent events that differ by one word, a
question about each of 37 crates answered `No.`, a sentence about each of them
over one fixed line, two sentences about each over two, and two over the same
one); the 58 real thoughts of the engine
fixtures are not cut either, the worst at 6 on the streak, 8 on the tally and
nothing on the other two bars. Every one of 84
loops is cut, in any size of piece: within 2.5 KB of its start where the streak
reads it, within 3.2 KB where the chorus or the tally reads a short block that
says a thing or two that is new in each copy, within 4.6 KB where the template
bar reads a copy of one fixed line and one template line (in the 46th copy, 2.8
to 4.4 KB in), also where two or three fixed lines take turns over it, within
6.5 KB where a copy holds two such pairs, within 6.2, 9.5 and 11 KB where two,
three and five sentences take turns under one fixed line, within 8.5 KB where
the tally reads
one that says more (a paraphrase spiral, which picks one of five phrasings of
each of three ideas, within 9.5 KB), a flood of nothing at its 2 KB, one of
letters or digits of three or four bytes at 3.6 KB and one unit of 37 letters at
4.1 KB. Loops that add something to each copy are the slow ones, from 2 to 11 KB,
and the restarted list of the Nemotron recording 11 KB after its third pass. The
repository's own markdown and Rust, run through the watch by hand
(`just thought-watch`), is not cut: at the last run the worst file was at 47
words of the streak, 122 of the tally, 17 lines of the chorus and 7 of the
template bar.
The limits are these.

- A thought is cut, not being a loop: the same 300 words or more said a fourth
  time, or 100 words or more said a fifth (a 130-word plan restated five
  times), with a remark between (up to three sayings are never cut, however
  long the passage; and fewer words when the passage repeats itself, as grep
  output or a log does: a real grep of 25 lines, about 220 words, is cut at its
  fourth quoting); a walk that says the same remark about each of many files,
  and the more of each row the path repeats (the crate's directory is said again
  on every row of real paths) the fewer words and rows it takes, as a band of
  words a row by rows: 22 words about 35 rows, 16 words about 85, 13 words
  about 190, and a remark of 10 words or fewer never, up to 300 rows (three
  remarks of 12 words in turn: 100 rows are not cut and 200 are); a checklist
  with two fixed lines under each heading, after about 37 headings, or with
  three, after about 20, whether a heading is a path or only a crate's name
  (with one fixed line under each heading that is a name or a path, however
  many headings, it is not cut; a heading that is a sentence is the template
  bar's, below); rows that differ only by a counter or a clock
  (`10.0.0.N up` fifty times, a nightly log of 31 days of which only the date
  changes), from about a hundred words after the fourth row; pure counting past
  about a hundred numbers; a licence text under each of five crates. A thought
  quoting one of these whole costs one retry. A list of tags that count up
  (`v1.N.0`) is inside the line at thirty (98 of the streak's 100 words) and cut
  at forty.
- A thought is cut, not being a loop, because the chorus reads fixed lines said
  for each of many things as a loop, and this is an accepted cost: a false cut
  in a thought costs one re-ask, and the bar is not moved for them. They are
  the output or the draft of something that says the same few lines about each
  of many things: `cargo test --workspace` where 20 crates or more have no
  tests (each prints `running 0 tests` and `test result: ok. 0 passed…` twice;
  cut in the 20th crate, and not cut where half the crates have tests); `jest`
  with the same two generic test names over many files (cut at the 39th file,
  not at 25); drafted tests in a fence with four boilerplate lines each (cut
  at the 25th, not at 20, which the chorus reads at 25 of 35); a todo list of
  six items restated 14 times with two remarks between; a function of 30
  lines redrafted six times with two lines changed each time; the same three
  lines of code quoted 15 times with a fixed lead-in.
- A thought is cut, not being a loop, because the template bar reads one fixed
  line and one sentence with a new name in it as a loop, which by its words it
  is, and this is an accepted cost too: a walk whose heading is a sentence
  (`Now let me look at X.`) with one fixed line under it, cut from about the
  44th such row, counted over the whole thought and not one walk (the 37 crates
  of this workspace are not, at 31 of 40); a question about each of many files
  answered `No.` (cut at the 47th); 60 compile errors of one kind with the same
  help line (at the 46th); an access log with the same health check between
  requests (at the 47th); 60 server-sent events of Anthropic's shape that differ
  by one word (at the 47th; 40 are not cut, at 34 of 40); a number search
  (`Try k = 47: 9973 mod 47 = 9.` and `Not zero.`), at about the 47th
  candidate; and boilerplate code with the same line over each declaration
  (`@Column(nullable = false)` over `private final String name;`), at about the
  46th. A walk with two or three such sentences in each row is cut at about the
  46th row too, with four at about the 36th and with five at about the 30th,
  whether the fixed lines of a row differ or not, since all of them together
  reach the bar with 120 pairs. A heading that is a name or a path, with a word
  or two around it (`### name`, `name:`, `Checking name now.`), has no
  skeleton, and such a walk with one fixed line under it is never cut, up to
  200 rows.
- A template line that was said once or twice already still adds one (only a
  line never said takes one off), so redrafts add up: a Go function of 18
  `if err != nil` blocks, each returning its own message, stands at 11 on the
  template bar after one draft and 25 after two, and is cut in the third, there
  by the chorus, which reaches its 35 before the template bar its 40.
- A loop whose changing line takes turns between sentences is cut later than
  one that says one sentence, each being counted alone: under one fixed line,
  two sentences in about the 91st copy (6 KB in), three in about the 136th (9
  KB), and five in about the 150th (10.5 KB), where the third of all of them
  gets there first; eight in about the 168th (12 KB). The tally cuts such a loop
  earlier where its fixed line is long. The same holds for a changing sentence
  with a common word in it that varies, which makes a skeleton for each word.
- A loop is not read: an endless list in which every short line names a new
  thing, and any text of which more than one gram in four is new at every copy
  (a free paraphrase), because nothing in it is said again; a copy of one fixed
  line and one new one that the template bar has no skeleton for, the changing
  line having fewer than three words said before (`Maybe lulu-X.`, `What about
  lulu-X?`), three or more holes set apart, or only words said before, in a new
  order or choice, as a changing phrase of ordinary words is (`Maybe it also
  counts the stale README in the docs folder.`, other words each copy); the
  fixed sentence and the new one on a single line; the same with no line said
  exactly again (a counter in each), with a whole new sentence in each copy, or
  with a wholly new line beside the sentence in every copy, which takes off what
  the pair adds; a list that goes on in one line; random digits, in groups or
  with no space never, and one at a time with a space only past 60 KB. Those are
  stopped by the length limit.

The
recovery is the thinking cut-off's: the half-reply is thrown away, the next
request of the step goes a level down or carries `Reasoning::Off`, for that
request only, and the same tool choice (or, where nothing can be lowered, is
told, below), text streamed first is marked a draft. It is named apart
(`ThinkingRepeat`, `present::thinking_repeat`: *The model's thinking began to
repeat itself after 1.2k tokens, about 300 of them the loop; asked again
without thinking*, or *...; asked again at the medium effort*, or *...; stopped
it and told the model to act or answer*), a
notice in the TUI, an agent message in ACP, a line on stderr in one-shot. The
watch is armed on every engine and every request, whether or not a limit is:
an Ollama model (`ornith-1.5:35b`, with no off switch) looped on one
paragraph ("Let me look at the areas I haven't examined. Let me check the io
tool files I haven't seen...", separated by blank lines) and nothing would end
it were the watch armed only where a limit is. The report of the request
([sessions](sessions.md#what-a-turn-did-is-kept-beside-the-transcript)) names
the layer that cut (`paragraph`, `short_block`, `unended_line`, `blank_run`,
`stale_streak`, `stale_tally`, `stale_chorus`, `stale_template`, `wordless`) and the most each
bar of the meter counted, and where (`StalePeak`: the streak and the tally in
words, the chorus and the template bar in lines, whether or not one was reached, so a report of a
thought that was not cut says how near it came). `just thought-watch`, with `THOUGHT_WATCH_RECORD` naming a session's
trace record, replays both meter policies over the whole thoughts it holds, and
over the repository's own markdown and Rust
(`run/stream/thought_watch/tests/replay.rs`), to tune the thresholds on real
thoughts.

**A stop the model is told of.** Where the run cannot ask again differently
(`ThinkingRecovery::Told`), the next request is the one that was stopped, with a
note added in the user's role, labelled as lulu's
(`NudgeKind::ThinkingStopped`, `<lulu_notice kind="thinking_stopped">`; the
notice follows the user message or tool result before it, with no assistant
message between):

> Your last reply was stopped: its thinking repeated the same passage over and
> over, and none of it was kept. Do not go over it again. Make the next tool call
> now, or give your answer.

For a stop past the backstop the same sentence says *it thought for about
{thought} tokens without a tool call or an answer* in place of the first clause.
Nothing of the half-reply is recorded: an assistant message of `(no output)`
stands where it was, so that the note is not a second user message in a row
(strict alternating-role chat templates reject two), as for a reply cut with
no call. The next request keeps the tool choice and the reasoning the stopped
one had. Where the stopped reply continues one cut at the length limit, whose
text stands, the note says *none of that thinking was kept. What you wrote
before it stands.* and asks to *finish your answer*. It shares the limit of
the replies cut while a call was written (`CUT_REPLY_LIMIT`): a second
stop of this kind in a row, with no whole reply between, ends the turn incomplete
(`IncompleteReason::ThinkingStopped`, *its thinking was stopped repeatedly,
for repeating itself or running too long, and its last attempt made no call
and gave no answer*; a stopped thought after a cut call, or the other way round, is the
mixed `cut_off`), the results of the calls that ran kept; the ending stop's own
notice says so (`ThinkingRecovery::Ended`: *stopped it and ended the turn*, not
*told the model*); a request that ended whole starts the count again. While the
turn is asked for its final report (`final_report`) a stop is neither told nor
counted (`ThinkingRecovery::Again`: *stopped it and asked again*): the note
would speak of a tool call with the tools withdrawn, and an ending would skip
the summary the run writes; the request goes again as it was, and the report's
own request limit (`REPORT_REQUEST_LIMIT`) ends the turn on that summary (a
stop that lowers the reasoning during the report lowers it and is not counted
either). A stop that lowers the reasoning neither counts here nor resets the
count (it has its own, above), so an engine with an off switch whose model
ignores it is stopped at the allowance (asked again with `Off`, for the rest of
the turn), stopped again at the backstop (told), and a third time ends the turn:
three requests, never more. A thought that
counts up through each copy (a rising number in every line) is not a block
coming round to the exact rule, and the stale meter's streak cuts it, a count being
one word (`run/tests/recorded_loop.rs` pins both).

The cut stream never reaches its `Done`. Its thinking and any text streamed
before the cut are counted in the turn's usage as output at the prose rate when
the engine reported less (call arguments are not). Its input is the stream's own when
it reported it before the cut (a Messages `message_start` does, and is counted
once); a Chat Completions stream typically reports usage only at the end, so
the turn's usage takes the corrected estimate of the request that was sent
(the ratio the server taught, not a report: it teaches nothing back). A
repeat cut folds the same way.

### Stopping a repeating reply

A weak local model sometimes says one paragraph again and again until the
length limit ends it (the 2026-10-04 session; it was not kept, and the tests
script replies of the shapes below; one real loop, recorded on 2026-10-08, is a
shape the watch does not read, also below). The same stream check that counts
thinking also watches the text
(`run::stream::repetition::RepeatWatch`). The unit is a block of lines
coming round, back to back, with the same lines between its copies each time.
Lines are compared by their words as said: only the quotes and one sentence
mark (`. , ; : ! ?`, an ellipsis) at a word's edge are folded (`Done.`, `Done!`
and `"Done"` are one word); case, the markdown and code markers (`*`, `_`, the backtick, `~`, brackets,
braces, `<` and `>`) and digits are kept. A cut of a reply cannot be retried, so lines
that may say different things are different lines: `Config.toml`, `config.toml`
and `CONFIG.TOML` bullets, `Content-Type:` and `content-type:` header lines,
`Self` and `self`, TypeScript `name?:`, `name:` and `name!:`, `*it*`, `_it_`
and `**it**`, `PASS`, `pass` and `Pass` are not copies of one another (folding
case or markers would cut such lists, and folding digits cut rotas and answer
keys). A blank line outside a
fence is not a line of a block, so copies that differ only in the blank lines
between them (one, three, none, with no pattern) are one block; the cut does
not take a heading back over a blank line. Three shapes of a block coming
round are read, and a fourth of blank space (below). A line of prose of at
least 60 non-space characters, outside a fenced code block and not a table row,
said a third time. A block of lines each too short to count alone (the
smallest block that repeats, of at most 4 KB and 256 lines, in at least five
different words, no table row) three times running when it says 60
characters; a lighter block, one that says fewer than 60 characters (a log
line, a refrain), takes twelve copies, since it is also a log, a list or a
refrain. (A block of short lines
that is more than 4 KB is not read: its lines are not long enough to be a
paragraph's, and it is a table or a listing more than a thought said again.
The search runs at each line that ends and costs one comparison of 64-bit line
hashes for each size of block it tries, 256 at most, however long the lines.) A block in fewer than five
different words (a bullet of one name, a `}`, a rule; not a table row, not
only blank lines) takes a hundred copies back to back, a thousand in a
fence (a table of 512 zeros, one to a line, is not cut): on 2026-12-08
(session 1ead766d, `Tiel-Coder-35B-A3B` on oMLX) the thinking listed names
to search for and then said ``- `eval` `` again and
again, 40,960 tokens over 226 seconds, until the length limit, which no shape
above reads. A list of one item asked for thirty times, the braces that close
deeply nested code, a table of empty rows, a test run's output for many crates
and a fixture of zeros are its look-alikes. And a line that never
ends, whose tail is a unit of that size said five times (searched every 16
bytes in its last 8 KB, a unit of up to a fifth of it (a fiftieth in a fence), so the verdict does not depend on how the stream is cut
into pieces; a table row is not searched, nor is a line that is encoded data:
one that is JSON so far (it opens with `{` or `[`, its strings close, every
bare token is a number or `true`, `false`, `null`, `NaN`, `Infinity` or
`-Infinity`, its brackets nest and close in order, and nothing follows its
value: a minified array of five equal objects is not cut, but `[Let me check
this again. [Let me check…` has a word outside a string and is), or has a `\n`
or `\"` escape in it, since a tool call written as JSON text carries its file
as one such line. Only strict JSON is read: other one-line data that starts
with `[` or `{` is searched like prose, a Python repr (`'` quotes, `True`,
`None`: five equal records are cut at the fifth copy), a Rust `Debug` print, a
JavaScript literal with bare keys, JSON with comments, two objects glued
together, a value nested more than 64 deep or a number of more than 40
characters. A line that opens with
a backtick or a tilde is searched like any other). Inside a fenced block every
shape needs fifty copies, and so does a block with a line of fenced code in it
and no line of prose long enough to count of its own (three identical short
code blocks in a row are not a loop; a block with such a line is found by it at
three copies, a code block in it or not), since a fixture,
placeholder markup, a quoted traceback, a requested log or a list of identical
entries repeats there for good reasons, and a cut there costs the rest of the
answer (the fence is read as open to the cut) where a loop let run is only
stopped by the length limit, hundreds of copies on (fifty copies of the
smallest unit is about 3 KB against a reply budget of 2048 tokens on an 8K
window and up to 32,768; the price is that a block of more than about a
fiftieth of the budget, 160 bytes to 2.6 KB (twice that with the one
continuation), looped inside a fence is never cut, and a unit of more than
about 160 bytes on one unended line is not found). A fence is opened (on a
list item's or a quote's line too; a backtick line with a backtick in its info
string is inline code, not a fence, and a list item's line that mentions
fences in prose, `- ``` starts a code block`, opens none) and closed as
CommonMark has it: it closes only on a bare line of the same character with a
run at least as long as the opener's, so a `~~~` fence holds a backtick one
and a four-backtick fence a three-backtick one, and an info-string line
(```` ```rust ````) is content; the lines inside a fence are not read for list
or quote markers (a quoted fence reads its quote's). A block that repeats one
short line twice is sized by its different lines, so it takes the twelve
copies a light block does. A quoted fence also ends where its quote does (a
line that is not quoted, bar a bare marker, which is read as its close). A
continuation whose first line is a bare marker, with the carried text ending
inside a fence, may be a model restarting its code block or closing it (the
nudge says to continue exactly where it stopped): it cannot be told, so the
rest of that stream takes the copies of a fence whichever it was (the limit
falls anywhere, so the carried text may end in the middle of a line: the
continuation's first line is then the one that ends it, and its own first line
the next). A fence that
holds a tool call written as text is not watched, whatever fences the file it
writes holds, until the call has closed and a bare fence of the opener's kind
closes the block, or the closing tag has a run of the fence's character as long
as its opener glued to it. A call written as text, in a fence or not, closes at
a line that ends with its closing tag (`</function>`, `</tool_call>`) while no
`<parameter=` is open (counted against `</parameter>`, as the tool recovery
reads a parameter's value up to its closing tag): a tag in the middle of a
line, said in passing, or at the end of a line of a file the call writes, does
not close it. The reply is read again after it, and a line of its own stands
where the call was (where its fence closed, for a call in a fence), so a
paragraph said before a call, between two and after is not a block coming
round across them. A call, in a fence or not, that has
gone 8 KB with no closing tag is read as a fence is: every shape takes the
copies of a fence (fifty, a thousand for a light block, an unended line fifty
units), and so does a run of whitespace in it, since a file written does not
run to 8 KB without ending and a loop in its argument is not hurt by being let
run to fifty copies (the same reading `unsure` gives the rest of a stream after
an ambiguous marker). Three equal long lines in a file a call writes are not a
loop, open or closed. The same
line said again elsewhere in a reply (a log line in unfenced test output, a
bullet shared by three entries) is not a loop, and nothing between the copies
is dropped. What the rule cannot tell is a loop from text the person asked to
have repeated, said in full that many times.

A fourth shape is not a block coming round: 2 KB of whitespace back to back
(blank lines, spaces, tabs), in a fence or out of one, outside a tool call
written as text (and inside one that has gone 8 KB with no closing tag). In a Terminal-Bench run Nemotron 3.5 Lightning on oMLX
wrote 163,624 newlines and nothing else, 40,960 tokens over ten minutes of a
fifteen-minute task, until the length limit; a line of nothing but spaces is
never searched by the shapes above. The run kept the newlines as text, the
estimate counted them at 54k tokens, the chat template sent the server none,
and every later report read as a silent cut that shed all the tool output.
Cut at the run's start, the reply keeps what it said before it and the flood
reaches neither the conversation nor the estimate. Code keeps a few blank
lines and a few dozen spaces of indentation; the repository's markdown and the
look-alike tests keep the limit honest.

The values (60 characters, the third copy) are conservative choices, not
fitted to data. The data only guards them: the repository's own markdown (the
files in `docs/`, the crates' folders and at the top, the longest real
prose to hand) is fed through the watch in a test and must never trip it; the
replies kept in a developer's session store were run through it once
with the same result (that store is not committed), and the repository's
sources, config files and fixtures (783 files, once, by hand, on the final
rule) none trips it but the loop fixtures. The shapes above are pinned by
fixtures written by hand to those shapes
(`run/tests/looping_replies/`). A watch that cuts a legitimate reply is
worse than a blind one, so each
shape has a test that its look-alike is left alone.

The reply has a second reader that never cuts. The stale meter of a thought
(above), with the reply's policy (the same four bars, numbers kept as they are,
no count folded: a rota of 120 days peaks at 8 on the streak, 8 on the tally and 0 on the chorus and the template bar), reads the words and
the lines of the finished prose lines: not those in a fence, in a tool call
written as text or in a table row. What its four bars counted at most, and
where, is in the
request's report (`WatchView.stale`), so that a loop of the kind no rule above
reads can be seen in the record, and the cost of one that would have been cut
can be read before it is. A reply cut has no retry, so the meter cuts only if
the records show a real loop the exact rule missed and no peak at a bar of an
answer that was accepted.

The one real looping reply kept (recorded on 2026-10-08, Nemotron 3.5
Lightning asked for 400 rare words, numbered; the two streams and the prompt in
`looping_replies/recorded_nemotron_list_restart_req{1,5}.txt` and its README) is
a blind spot, pinned as one in `run/tests/recorded_loop.rs`. The list is
restarted from 1 four times with prose that differs each time between the
restarts (the lists themselves are the same from the second restart on), so no
block of lines comes round three times; and its continuation is two lines
taking turns under a rising number, so no line is said twice. No rule
reads it: one that compared numbered items without their numbers cut a rota,
an answer key, a checklist said under several headings, the same tickets in
four orders, and its fixes met a new class of legitimate reply each review
round. The
recording is kept as a fixture.

A second blind spot is kept on purpose: copies whose list marker changes (`-`,
then `*`, then `1.`) are different lines, since the marker is a word of the line
(a bullet and a numbered item may say different things); `tests/holes.rs` pins
it. A model that loops by changing its bullet each time is not cut by this
rule.

A loop whose copies straddle a length-limit continuation is seen: the stream
that continues a cut-off reply is watched as one reply with the text before it
(`RepeatWatch::after`). Only the continuation is cut, all of it when the loop
began in the earlier text: the carried text stays as it was (the length limit
fell mid-line, so it ends mid-line, as it would had the continuation not run,
and it holds whatever copies the shape allows before a loop). The event's byte
count is then what the continuation said, so every frontend, whatever it holds
of the first stream (a thought may have come between), cuts exactly that. The
run's own history for such a turn ends in an empty assistant message (the saved
pair uses the answer, which is the carried text; the malformed-call retry
backfills a placeholder). A
stream in which a tool call has begun is still not watched (see below): the
call is the point of that reply, and a stream dropped mid-call would leave it
half made.

On a loop the run drops the stream (an engine stops generating when its
connection closes), cuts the reply back to where the block's second copy began
(taking back a heading the block opens with), and goes on as with a finished
reply: the stream ends with no stop reason, so the continuation for a reply
cut at the length limit does not run, and the gates (`before_finish`) judge
the shortened reply. It says so once (`RepeatCut`, `present::repeat_cut`: *The
reply began to repeat itself; it was stopped and about 600 tokens of the loop
dropped*), a notice in the TUI, an agent message in ACP, a line on stderr in
one-shot and a `repeat_cut` frame in the HTTP host. The event also carries the
loop's size in bytes (the session layer translates the run's count of raw
stream bytes into the text its leak filter let through, so a loop that carried
leaked markup does not make a frontend cut into the reply it keeps), so a
frontend that still holds the text cuts it back (`present::drop_tail`):
one-shot's stdout and ACP's message end where the loop began, and the TUI's
`/copy` too. The TUI takes the loop off its screen as it does a rejected
draft's text (the loop's bytes that are not whitespace are found from the end
of the held text; printed paragraphs are reprinted without it), so the notice
stands for it. ACP queues the notice behind
the held text so that a gate rejecting the text afterwards still finds it to
reject (the notice follows the draft); the TUI's rejected-draft row sees past
a trailing notice for the same reason. The watch stops once a tool call has
begun in the stream, whether a native call or one written as text (a line
opening `<function=…>` or `<tool_call>`, outside inline code, where it is a mention; one in a
fenced block stands that block down): the call is the point of that reply, and its arguments
(a file's lines) may repeat. A call opened after a loop in the same reply does
not undo the cut of that loop. What the cut stream spent is counted as for the
thinking cut-off, text and thinking together. What the two watches saw of each
request (whether one went off and where, the line said most, what the stale meter's
four bars counted at most and where, the rule that cut a loop and its first 200 characters) is sent with the request's end and kept
in the trace record, beside the whole thought of a request that ended badly
([sessions](sessions.md#what-a-turn-did-is-kept-beside-the-transcript)).

### The silent-stream watchdog

A request has no wall-clock limit of its own. The transport has a safety-net
idle timeout (see "The transport's idle timeout" below), but a
server that sends a keepalive comment every ten seconds never trips it. On
2026-12-08 (session 1ead766d, a model on oMLX 0.7.3 with MTP decoding) a
model opened `<tool_call><function=bash><parameter=command>grep -rn
--include=*.rs -E "` and looped inside the argument without closing it; the
server withholds a call's text until its envelope closes, so lulu saw only
keepalives for 409 s and 421 s, about 81,500 characters each, then a length
cut it read as a dropped stream and sent again. Nothing here is that server's:
the watchdog reads the stream's events and no more.

**What counts as output** is `StreamEvent::is_output`: a non-empty text,
thinking or signature piece, a call's start, or a non-empty piece of a call's
arguments. A comment line, an empty delta (`{"delta":{}}`,
`{"delta":{"content":""}}`), a usage update, a call's end and the stream's
`Done` do not. The decoders yield nothing for the first two, so a server's
keepalive of either kind never reaches the clock.

**The budget** (`run/stream/stream_watch.rs`, `StreamBudget::of`):

| | Default | Setting |
|---|---|---|
| Silence once output has begun | 180 s | `silence_secs`; `0` turns the watchdog off for the model |
| Before the first output | 180 s plus 15 s per started 1,000 tokens of the request, capped at the hard limit (never under the silence limit) | |
| Hard limit | 600 s | `hard_limit_secs`; `0` sets no ceiling |

The size is lulu's own count of the request (the session's corrected
estimate), so a 4,000-token prompt may wait 240 s for its first token, a
16,000-token one 420 s, and 28,000 or more 600 s. The hard limit caps any
*silent* wait; a stream that keeps delivering output (a model reasoning for
fifteen minutes, a long answer) is never cut for its length. 600 s matches the
shell's own hard limit (`capabilities/io/src/state.rs`). The deadline is
re-armed by each output event.

```yaml
providers:
  local:
    stream_watchdog: {silence_secs: 300}       # every model of the provider
    models:
      slow-reasoner:
        stream_watchdog: {silence_secs: 0}      # this model is never cut
```

The model's fields override the provider's one at a time. The setting is read
from the global config only (a repository's config cannot turn the watchdog
off), is never sent to the server, and there is no field for it in `/model`.
Lengthen or turn it off for a server that hides its reasoning instead of
streaming it, or whose first token takes longer than the allowance.

**When the clock runs out** the stream is dropped (which closes the
connection) and the request ends `Stopped`. The reply is read as a cut one
([weak-model-guards.md](weak-model-guards.md), "A reply cut while a call was
written"): the calls that arrived whole run, the rest are dropped, and the
model is told, so the next request is not the one that was cut. Two cuts in a
row end the turn incomplete (`cut_off`). The transport's own `Timeout` while
the watchdog is on reads the same way (a silence cut, same recovery); with the
watchdog off for the model the transport's error ends the turn as before.

**The transport's idle timeout** (`STREAM_IDLE_TIMEOUT` in
`providers/src/http/client.rs`, applied as the client's read timeout and in the
SSE reader) is 30 minutes. It is a safety net, and the watchdog owns silence:
a server that sends no bytes while it reads a prompt must not be cut by the
transport before the budget the watchdog allows (default up to 600 s) is
spent. It was two minutes, which cut every first-output allowance over 120 s
and capped a `silence_secs: 300`. It mainly catches a server that is alive but
stuck (the operating system's TCP keepalive already catches a dead host). A
`silence_secs` or `hard_limit_secs` above 30 minutes is still bounded by it,
and with the watchdog off (`silence_secs: 0`) a stream with no bytes waits
30 minutes before the transport ends it as `Timeout` (the turn ends
as an error). A test pins that the constant stays above the longest
default budget.

**The compaction summary call** (`Model::complete`, whose events the run does
not see, so the watchdog cannot watch it) has a cap on the whole call, prefill
and writing, which is stricter than the watchdog's (`capabilities/compaction/
src/compactor.rs`, `summary_wait`). It is the first-output allowance for the
summary prompt's size, worked as for a stream (the silence limit plus 15 s per
started 1,000 tokens, capped at the hard limit, default 600 s, with `0` for no
cap), plus the time the summary's 2,000 tokens take at a floor of 5 tokens a
second (`SLOW_FLOOR_TOKENS_PER_SEC`, 400 s): 595 s for a small prompt at the
defaults, at most 1,000 s. With `silence_secs: 0` (the watchdog off for the
model) there is no cap. A call that gets no answer in that time falls back to
the mechanical compaction, as a failed one does, instead of holding the turn
for as long as the transport allows.

**Quiet stretches are shown.** Once output has begun, ten seconds without any
(`QUIET_NOTICE_AFTER`) sends `RunEvent::StreamQuiet { quiet_ms: Some(ms) }`
once; `None` is sent before the output that ends the stretch. Nothing is sent
while the request is still waiting for its first output (the engine reading its
prompt), where the row already says so.

**Looping arguments.** The text watch above is off once a call has begun. The
arguments of a call have a watch of their own (`run/stream/args_repeat.rs`): they
end in one unit said at least eight times back to back over at least 512
bytes. It is not applied to a call that writes a file (`write`, `edit`), to a
`bash` call that holds a here-document (`<<`), or to a tool lulu does not know
by identity.

**Length cuts reach the run.** Both decoders end a stream that the server
stopped at its length limit (`finish_reason: length`, `stop_reason:
max_tokens`) in `Done { stop: Some(MaxTokens) }` even with calls begun. An end
of stream with a call open and no stop reason is still `Truncated`.

Not covered: `Model::complete` (a capability's own call, the compaction's
summary) has no watchdog.

### Counting

After the first response, a request's count is the reported
`usage.input_tokens` plus an estimate of what was appended since. As built
(`capabilities_core::budget::RequestCount`), that is one ratio per model,
reported ÷ estimated, kept in the session's state and applied to every
estimate: to the request just sent it gives back the reported size, to a
grown one the reported size plus its growth, scaled. Only a plausible report
is learned from (see "Silent truncation"); one far above the estimate is
clamped at four times.
The run sizes every budget check with it, and the conversation layer
corrects the between-turns breakdown the same way, so the gauge, `/context`
and the compaction trigger read the same tokens. Near a
threshold the run asks for an exact count, and only an adapter answers: oMLX,
llama.cpp, vLLM, SGLang, Splash and Anthropic, through the whole-request endpoints in
the table. The generic adapter counts nothing, so a server with no adapter is never
asked for a count. A count
call may load a model (oMLX), so it is made only near a threshold.

As built: `Model::count_tokens` returns `None` by default. Both
providers build the prompt as they would send it (messages and tools, plus
Anthropic's system block) and pass it to `engine::count_request_tokens`.
The decorators forward it, and the redacting one scrubs it first. The run
asks for a count when a counted request lies within 10% of a threshold, on
either side (`WindowPlan::near`, `EXACT_COUNT_MARGIN`):

- the request as assembled, near the shed or the refusal threshold;
- the history, when its estimate would refuse it;
- the conversation's next request, near the compaction trigger
  (`AgentBundle::history_maintenance`).

The count waits at most two seconds (`EXACT_COUNT_TIMEOUT`) and goes out
scrubbed, carrying the request's reasoning effort. A count that fails, is
late or answers zero is ignored, and after two such failures in a row the
session stops asking for that model (`RequestCount::exact_counts_available`),
so a slow engine never costs every request the wait; a response that
reports its size (the server is awake) starts the asking again. The compaction check
uses the plan the maintainer decides on (the window alone). Its answer rebases the session's counter outright
(`RequestCount::rebase`: an exact count cannot be a cut), so every check
after it uses it. The Anthropic cloud's count is used after all: it is
Anthropic's own estimate of what it bills, and it errs high, which is the
safe side near a threshold.

### Silent truncation

Some engines cut the prompt instead of rejecting it (Ollama,
OpenRouter, LM Studio, SGLang with auto-truncate). Neither defence needs to
know the engine, so both live in the run, not in an adapter, and cover
generic engines too:

- **a margin**: the input budget stays below the window by the reserve the
  plan already keeps, so a correctly counted request never reaches
  the cut;
- **a cut check**: a reported `usage.prompt_tokens` well below lulu's own
  count of the request it just sent means the engine dropped part of the
  conversation. The sign, with or without history: a report under half of
  what was sent (the estimate overcounts by at most ~1.7x, so no honest
  tokenizer runs that low). The run names it once (`PromptCut`, a notice in every frontend, on stderr
  in one-shot) and sheds every stale tool result in the turn, so the next
  request is one the server reads whole. A cut teaches the ratio nothing, so
  the budget never shrinks to hide one.
- **its limit**: shedding reaches only the turn's own tool output. A cut
  inside the carried history repeats every response until the engine's
  window is known (its adapter) and compaction can act on it.
  And an engine that cuts at a fixed size while the request grows a little
  each step reports a slowly falling ratio, learned until it crosses the
  floor: the budget runs at no less than half strength until the cut is
  named. Judging each step's growth is not done: it named an honest oMLX
  server a cut in dogfood, since a chat template that drops earlier reasoning makes
  a request grow in the estimate far more than in the server's count.
- **what is counted**: the floor only holds if the estimate counts what goes
  on the wire. lulu does not replay thinking ("Thinking is not
  replayed"): only Anthropic's signed blocks are ever sent, so the estimate
  counts a thinking part only when it is signed (`model::estimate`).
  Counting every thinking part would misfire: a Terminal-Bench run on Nemotron 3.5 Lightning reasoned its
  way to about 14k estimated tokens of thinking against 8k of everything
  else: from the 31st request on, every honest report sat under half the
  estimate, was named a cut, and every iteration shed all the tool output.

### Limits during a session

The limits read at load can be wrong later in a session: the conversation
outgrows the window inside one turn, the server names the window only once
a model is loaded, or the machine holds less than the window promises.
Three things keep a session going.

**Compaction inside a turn.** Where the request cycle would refuse a
request "context full" after shedding, and the carried conversation is the
larger part of the request, it compacts once instead. This applies at the
pre-hook floor and the post-hook check. The floor measures the request as the
working copy can send it, the carried conversation's tool output included:
shedding goes down to every body once there are more
than the three it keeps, so a conversation over the limit only because of
many old reads is shed and sent, not compacted; a few large ones are kept
and compacted as before. A server overflow on a request lulu thought fits
(`ContextOverflow`) sheds first too; with nothing left to shed, it takes
the turn's one compaction and retries, and a second overflow ends the turn. "The carried conversation is the larger part" is measured
on that same shed copy (`carried_is_larger`), so old tool output that
shedding frees does not spend the summary on a conversation that would not
make room. A server overflow weighs the carried conversation as it was sent
(`carried_is_larger_unshed`): lulu thought that request fit, nothing shed the
carried conversation, and a retry only sheds the turn's tail, so a shed copy
would skip a pass the retry needs.

- **How:** the session's history maintainer compacts the saved
  conversation in the store (`HistoryMaintenanceTrigger::InTurn`). The run
  then carries the compacted conversation, keeps the turn's own messages,
  and builds the request again.
- **Limits:** at most once a turn. A second refusal ends "context full".
  When a pass ran (its `Compacting` notice was sent) and the turn ends
  "context full" all the same, the refusal says what became of it, and leads
  with the other ways out (`/clear` for a new conversation, `/compact`,
  `context_window`).
  A summary that failed or changed nothing reads `present::COMPACTION_TRIED`;
  one that compacted reads `present::COMPACTED_STILL_FULL` ("compacted ... and
  the request is still too large"), also for a refusal later in the turn,
  after the turn's own messages grew. This holds for a refusal before sending
  and for a server overflow that ends the turn after a pass (it ends as
  "context full" too, not as the bare overflow). A refusal with no pass to run
  reads as before. These are the refusal's own words, so every frontend shows
  them as it shows the rest.
- **The iteration cap:** every retry goes round the run loop again and
  spends one of the turn's `max_iterations`: the server-overflow retries
  (after shedding, after the compaction), the re-send of a broken stream and
  the re-ask after a thinking cut-off. The cap bounds the run loop's
  requests (a transport's own retries, the summary call and the engine's
  exact count are not iterations). Only a request rebuilt before it is sent,
  the in-turn compaction of a refusal, shares its iteration. At the cap the
  turn asks for a report instead of failing
  ([Weak-model guards](weak-model-guards.md#the-turn-that-runs-out-asks-for-a-report)).
- **Resumed or retried turns:** they carry a view with the unfinished runs
  left out, and keep leaving them out of the compacted conversation.
- **Saving:** the turn is recorded onto the conversation saved after the
  run.
- **Frontends:** they say it as an after-turn compaction
  (`AgentEvent::Compacted { in_turn: true }`). One-shot prints it on
  stderr.

**Reading the limits again after a turn.** After a turn that
reached the server, the session reads the limits again in the background,
as at load. It does so while the window is unknown or a training maximum,
or when a response reported a prompt larger than the window
(`RequestCount`'s note).

- **Reading:** it detects first, so a server that was not up at load is
  found. A server that answers its model list with a 5xx is not remembered
  as generic.
- **Never:** for a configured window. An advertised one (a gateway's list)
  is read again only on a prompt beyond it.
- **Display:** the gauge and `/model` follow what is learned.

**The memory limit learned from a refusal.** A request the server
refuses for memory leaves an input limit a tenth under its counted size
(`LimitSource::Memory`), described under "The three numbers".

- **Scope:** kept per endpoint and model in the process.
- **Lowered** by a second refusal.
- **Forgotten** when the model or its settings change, or when a larger
  request the server reads whole succeeds.
- **Never under the smallest request:** measured on the request as
  assembled, its system message (the prompt and what the capabilities add,
  the guide among them), the text of its newest message and the tools it
  carries (not the ones tool search defers); compaction and shedding take
  only the rest. A refusal of a request hardly larger teaches no limit, and
  a limit learned before goes: the server is short of memory for the model
  (oMLX's "does not fit"), not for the conversation, and its words are the
  error. A limit already under it is forgotten and the request sent: kept,
  it would refuse every request unsent, and no larger one could succeed to
  forget it.
- **Display:** the out-of-memory cause says what lulu will keep requests
  under. "context full" names the limit when it binds. `/model`, `/status`
  and ACP's `/settings` show it as the input limit.

## Measurements

Bytes per token on lulu's own kinds of text, counted by oMLX 0.7.0's
`/v1/messages/count_tokens` on the installed models (one user message, the
empty-message count subtracted):

| Text | Nemotron 3.5 Lightning | Ornith 1.5 | Qwen 3.8 Distill |
|---|---|---|---|
| System prompt (`SYSTEM_INSTRUCTIONS.md`) | 4.32 | 4.23 | 4.23 |
| Rust code (`run_loop.rs`) | 5.08 | 4.86 | 4.86 |
| JSON (`cargo metadata`) | 3.54 | 3.79 | 3.79 |
| Prose (`README.md`) | 3.93 | 3.95 | 3.95 |
| Search output (`rg -n`) | 3.10 | 3.38 | 3.38 |

The raw numbers (bytes; tokens with the empty-message count subtracted):

| Text | Bytes | Nemotron tokens | Ornith / Qwen tokens |
|---|---|---|---|
| System prompt | 2,066 | 478 | 488 |
| Rust code | 21,397 | 4,205 | 4,396 |
| JSON | 60,000 | 16,918 | 15,815 |
| Prose | 19,289 | 4,898 | 4,881 |
| Search output | 37,465 | 12,073 | 11,076 |

Ornith 1.5 and Qwen 3.8 Distill give identical counts: they share one
tokenizer (the Qwen 3.5 MoE family's). Nemotron has its own.

Each message adds about 8 tokens of chat-template framing: 7.5 on Nemotron
and 8.0 on Ornith (one message against five, single-letter content).

Tool schemas were not measured on their own; they are JSON, which the
`cargo metadata` sample stands in for (3.5–3.8).

`model::estimate` divides **bytes** (`str::len`) by 3 (`BYTES_PER_TOKEN`, below
the lowest measured, 3.10) and charges 8 tokens a message (the highest
measured), so a request with no reported base overestimates. Dividing by 4 and
charging 4 a message would **underestimate** the tool output that fills a long
turn (search results and JSON run 3.1–3.8 bytes a token) and the framing. A token share turned into a byte budget
for an injected guide, which is prose, uses the prose rate
(`PROSE_BYTES_PER_TOKEN`, 4).


### A reasoning model at a small window (2026-10-08)

A bench run recorded a 9B reasoning model cut off at the reply limit:
on Ornith 1.5 9B at `context_window` 24,576, 8 of its 9 failed bench runs ended
"the reply was cut off at the length limit twice". Measured again with the
prompt bench (`just promptbench`, `MODEL=openai:Ornith-1.5-9B-MLX-4bit`,
`PROMPTBENCH_TASKS=edit,rename`, 2 runs a task) on oMLX, 4-bit, on a build
(`f5c46ee6`) that has the length-limit retry and the thinking cut-off, with the plan as it is (reply 6,144, thinking allowance 1,536,
reasoning reply 7,680):

| task | passed | ended cut off | requests a run | wall s a run |
|---|---|---|---|---|
| `edit` | 2/2 | 0 | 9.5 | 79 |
| `rename` | 1/2 | 0 | 14.0 | 870 |

None of the 4 runs ended cut off, which is consistent with the retry and the
cut-off. "Ended cut off" is read from the bench's failure text (the turn's
incomplete reason); a cut-off the retry recovered from leaves only a log line
("asking the model to continue"), which this count does not look for. The
`rename` run that failed was killed at the bench's 15-minute limit after 16
requests: the model is slow there (4 to 190 s a request, 6 s to the first
token; whether its thinking is what takes the time was not measured), which the
reply budget does not change. So the budget stays as it is (a number
differs per model only where a measurement asks for it). 24,576 is the only
window measured: `edit` finished there 2 of 2 and `rename` 1 of 2.

The bench also counts failed `edit` calls from the session journal (a column
of its table). It counts the calls to `edit` (the journal records the tool
that ran, so a call under an alias such as `str_replace_editor` is one too)
that ran or were denied and came back an error; a call with unparseable
arguments and a repeat the run refused never reach the journal and are not
counted, and a denial such as "read it before editing it" is. On Nemotron 3.5
Lightning at 24,576 (all four tasks, 2 runs) it was 1 failed call in 8 runs.
A worked `edit` example
(`old_str` copied from a `read`'s numbered line, number left off) was tried
on `edit`, `fix` and `rename`, 2 runs a task: 1 failed call in 6 runs
against 1 in 6 for the same three tasks without it, and 5/6 passed in both
(the example arm's one miss was a "context full", the baseline's a changed
file, neither an `edit` call). That is two runs a task, not the rename A/B at
4 a side, so it shows no difference, not no effect. What the journal sees
sits at its floor on this model: it would show a prompt that makes `edit`
worse, hardly one that makes it better. The example is not adopted.


### Thinking is not replayed (2026-11-06)

On the `OpenAI` transport an earlier step's `Part::Thinking` is not re-sent.
Re-sending every one as `<thinking>…</thinking>` text while reasoning was on
(plain text while it was off) would make a long turn of a reasoning model carry
every stale chain of thought, in a tag the model never writes. Measured with the prompt
bench (`just promptbench`, all four tasks, `context_window` 24,576, 4 runs a
task, so 16 runs an arm) on oMLX 0.7.3, with reasoning on as lulu sets it for
these models (`capped`), and three arms behind a switch the bench set:

- **all**: every step's thinking replayed;
- **last**: only the newest assistant message keeps its thinking;
- **none**: no step's thinking is sent, the newest's included.

| model | replay | passed | requests a run | last request prompt tokens | cached share | failed edits a run | wall s a run |
|---|---|---|---|---|---|---|---|
| Nemotron 3.5 Lightning | all | 16/16 | 10.6 | 7,974 | 68% | 2.4 | 59 |
| Nemotron 3.5 Lightning | last | 16/16 | 10.2 | 7,580 | 62% | 2.5 | 72 |
| Nemotron 3.5 Lightning | none | 16/16 | 10.1 | 7,353 | 66% | 2.2 | 44 |
| Qwen3.8 Distill | all | 13/16 | 8.8 | 6,971 | 66% | 2.4 | 35 |
| Qwen3.8 Distill | last | 14/16 | 9.6 | 6,588 | 63% | 2.5 | 32 |
| Qwen3.8 Distill | none | 14/16 | 8.1 | 5,903 | 66% | 2.6 | 23 |

"Last request prompt tokens" is the mean, over an arm's runs, of the input
tokens the server reported for a run's final request: what the turn had
grown to. Leaving the thinking out passed as often as replaying it on both
models (Nemotron passed every run in all three arms; Qwen's misses are three
"re-issued the same refused tool call" stops under **all**, one under
**last**, and one `edit` that changed a file it should not have under
**last** and two under **none**). It cut the final request by 8% on Nemotron
and 15% on Qwen. **last** costs the server's prompt cache: the message that
loses its thinking on the next step is the one the cache had just stored, so
its prefix breaks every step (68% to 62% on Nemotron, 66% to 63% on Qwen).
**none** sends every assistant message the same way from its first request
on and keeps the share where **all** had it. So **none** is the only
behaviour, with no setting: `request::encode_messages` sends no
`Part::Thinking`, and a step that was only thinking (a reply cut off at the
length limit mid-reasoning) goes as `(no output)` (`model::NO_OUTPUT`), so the
roles still alternate. The Anthropic transport keeps its signed blocks, as its API
requires; the durable history keeps no thinking.

Wall time is the weakest column. The server was shared: an editor session
used Ornith 1.5 on it, and another worktree's gate was building, during
Nemotron's **all** and **last** rounds (two runs that the server's memory
guard aborted were run again, one Nemotron **all** and one Qwen **none**;
they are not counted as failures). Nemotron's **none** rounds ran afterwards,
on a quieter machine, so its 44 s is not comparable to the other two arms.
Nemotron's **all** and **last** ran interleaved, run by run, and Qwen's three
arms did too, in an order that rotated each round, so within those the arms
met the same conditions.


### A window under the model's limit (2026-11-06)

A local model is said to answer worse well before its window is full, and
lulu sheds old tool output at 80% of the prompt ceiling and compacts at 90%
(`WindowPlan`). Whether a lower ceiling helps was measured, not assumed, with
the prompt bench's `wide` task (`PROMPTBENCH_TASKS=wide`,
`clients/cli/tests/promptbench/wide.rs`): fourteen region files of 237 lines,
each holding two constants that its `code()` joins, and a `known_region` to
write that names the fourteen codes; a test the fixture never shows judges
it. Reading the regions whole costs some 35k tokens, so the prompt passes the
shed thresholds of a 32k window and none of a 128k one. Nemotron 3.5 Lightning
30B-A3B 4-bit on oMLX, `context_window` 32,768 against 131,072, 4 runs a side,
the order of the two alternating by round:

| `context_window` | passed | largest prompt | requests a run | wall s a run |
|---|---|---|---|---|
| 32,768 | 2/4 | 20,292–23,486 | 16–28 | 100–152 |
| 131,072 | 2/4 | 26,708–46,248 | 9–24 | 126–248 |

At 32,768 the prompt rose to about 22k tokens, the shed cut it back to about
12k, and the model went on reading. The misses are the model's own: a
`known_region` without one code (TD-214, and BF-079 twice, once at each
window). One run at 131,072 ended on an oMLX stream error ("an unrecoverable
tool call") after 9 requests, a failure of the engine's call parsing, not of
the window. So a ceiling under the window neither helped nor hurt here: the
pass rate is the same, and the smaller window is quicker only because a shed
prompt costs less prefill. The plan stays as it is (a number differs per
engine only where a measurement asks for it). Four runs a side shows no
difference, not no effect; a larger task, or one that needs facts from the
start of a long turn, could still show one.

### Every line numbered (2026-11-06)

`read` numbers every line `N: text`. Whether a number every tenth line
(and on the first line of a range) does as well was measured with a build
whose `read` did that, never committed, against main's, alternating run by
run on Nemotron 3.5 Lightning 30B-A3B 4-bit, `context_window` 24,576, 4 runs
a side. A 267-line file (`sdk/agent/src/run/request.rs`) reads as 3,319
tokens numbered every line and 2,417 every tenth line (the raw file is 2,315).

| numbered | `edit` | `fix` | `rename` | failed `edit` calls in `rename` | `cite` |
|---|---|---|---|---|---|
| every line | 4/4 | 4/4 | 4/4 | 30 | 4/4 |
| every tenth line | 4/4 | 4/4 | 3/4 | 23 | 2/4 |

The one `rename` miss was an oMLX stream error ("an unrecoverable tool
call"), not the model's. Editing does as well either way: the failed `edit`
calls differ by less than the runs differ among themselves (3 to 8 a run).
Citing does not. The `cite` task (`PROMPTBENCH_TASKS=cite`, on the `wide`
fixture) asks for the line of a constant that sits two lines past a numbered
one; with every tenth line numbered the model named the wrong line in 2 of
4 runs, with every line numbered in none. A claim about code rests on its
`file:line` (grounding's rule in the Report step), so `read` keeps numbering
every line, and the 900 tokens a read of that size would save are not taken.
`cite` stays in the bench as the guard of the numbering.


## Fixtures

`sdk/providers/tests/fixtures/engines/<engine>/` holds each engine's answers
(`generic/` holds the recordings of servers that have no adapter, named by
server: `tgi-info.json`, `litellm-models.json`, …; `lulu engine check
--record` against an unadapted server writes under `generic/` unprefixed, so
rename the files by server before keeping them):
its model list, its limits endpoint, its count endpoint, and its error bodies.
Beside each file, `<file>.provenance` names where it came from:

```
provenance: docs | source | live
version: <release>
from: <docs URL, or source path@tag>
```

Splash's are `live` for `models.json` (its `limits` values and alias item from
source), `count.json` and `count-anthropic.json` (2026-12-09), and `source` for
the rest (`splash/`: numbers illustrative, the shape from the server's source at
tag `1.8.0`). All are `docs` or `source` today, except oMLX's (all but its two in-stream
memory aborts, `error-oom-stream-*.sse`, which a throwaway instance throttled
instead of aborting), `mlx_lm`'s (all but `error-generation-dead.json`,
`health-dead.json`, `models-hf-cache.json` and `chat-usage.json`), vLLM's (all but `error-oom.json` and
`error-busy.json`), which no safe request provokes, and llama.cpp's (all but
`apply-template.json`, `tokenize.json` and `chat-stream-timings-only.sse`),
recorded `live` from a running server. Ollama's `api-show-thinking-{boolean,levels,unsupported}.json` are `docs`, hand-written from the documented shape of `thinking: {values, default}` (v0.34.3) onto the trimmed `api-show.json`, and `api-show-thinking-capability-only.json` is `docs` too (a `thinking` capability and no object, as Ollama 0.40.18 answered for a `qwen35moe` model); no live `/api/show` body is committed.
`sdk/providers/tests/engine_fixtures.rs`
checks every fixture has its sidecar and every `.json` parses. An adapter's
tests replay these files from a loopback server; `lulu engine check --record`
replaces a fixture with a `live` recording without changing them.

As built (`providers::engine::check` and `lulu engine check`). The
check makes four kinds of request:

- It detects the engine afresh, with the same requests detection makes.
- It reads the engine's version where the engine names one on a native
  endpoint: Ollama `/api/version`, vLLM `/version`, `SGLang` `/server_info`,
  and llama.cpp `/props` `build_info`. Else the
  version is `unknown`.
- It reads the limits through the adapter, else through the generic reading
  of the model list, and counts a one-line request.
- It sends one oversized request, of `window + 1` short words (about a token
  each) asking for one token back. That request goes only to a local server
  that is not a gateway, and only over a window the server enforces itself:
  a gateway could pass it on to a paid upstream. The report prints the word
  count sent.

Every answered read, the count and the overflow answer are saved under the
fixture names the adapters' tests use: `models.json`, `api-ps.json`,
`props.json`, `server-info.json`, `endpoints.json`, `count.json`,
`tokenize.json`, and `error-overflow.json` (or `overflow-accepted.json` when
the server took the prompt). Under the Anthropic protocol, an engine whose
own shape is OpenAI's gets `-anthropic` names for its count and overflow
answers (`count-anthropic.json`, `error-overflow-anthropic.json`), while oMLX
and the Anthropic cloud do not. Other reads answer the same in either
protocol and keep their names.
vLLM's and `SGLang`'s Anthropic count fixtures were renamed to match. Each
file gets a sidecar `provenance: live (lulu engine check)` naming the
version, the request's URL and status, the model and the day.

The end-to-end test runs the binary against a loopback that replays oMLX's
fixtures, and finds the recording byte-identical to them. The model comes
from the global `-m provider:model` (lulu's model ids carry their provider),
so there are no separate `--provider` or `--model` options.

Detection goes through the adapter's `Server`, so under the Anthropic
protocol it sends `x-api-key` rather than a bearer token. The count and the
oversized request wait up to two minutes: at the turn's two seconds a live
run against oMLX timed out its count while the model loaded. The oMLX fixture
of its refusal (262,162 tokens over 262,144) is that live recording.

**The effort sweep.** `lulu engine check --efforts` sends one fixed
prompt (a small sheep puzzle, `SWEEP_PROMPT`) at every level of `SWEEP_LEVELS`
(`none, minimal, low, medium, high, xhigh, max`) to the model, straight to the
server through the adapter's `Server`, not through the backends: they would move
or refuse a level the model does not take, and the point is to see what the
server does with each. It is `providers::engine::effort_sweep`, after the
engine check. Each probe is non-streaming, up to 4,096 tokens, and has five
minutes; one that reaches it is recorded as having had no answer and not
retried. Each answer is read for the tokens it reports (and the reasoning
tokens where it reports them), the characters of reasoning and of answer, and
the time; a refusal is kept with the server's words. A hint compares the
reasoning of the accepted levels (`reasoning_reading`), which are one sample
each at the model's default temperature: noise alone moves them by more than
1.5 times. oMLX ignores the level (five runs per setting have the same mean,
583 to 1,440 tokens inside one level), and its sweeps spread 2.15 times on
Chat Completions (2,276, 1,936, 3,233, 1,503, 2,008, 2,988, 2,497 characters,
`none` to `max`) and 1.63 times on Messages (3,195, 1,963, 2,877, 2,988,
2,073, 2,281, 2,513) with no order in either. So a spread is not a response, and the reading is, in order:

- fewer than four levels accepted: "too few to compare" (with three, one noise
  ordering in three rises or falls);
- no reasoning anywhere: "no reasoning above a blank was seen at any accepted
  level" (the model may not think, or its thinking is in a field lulu does not
  read). A blank is not thinking, so an amount under a floor counts as none, with
  one floor per unit: 32 characters (`REASONING_CHAR_FLOOR`) and 8 tokens
  (`REASONING_TOKEN_FLOOR`). A server with thinking off can still return a
  newline or two in `reasoning_content`, or a template's empty tags
  (`<think>\n\n</think>` is 17 characters and 3 to 5 tokens), and `[0, 0, 0, 0,
  0, 1, 1]` would otherwise read as a clean step at `xhigh` and `max`. The
  floors are above those and below thinking on purpose: a token is about four
  characters, so one number would call a real brief thought none (the recorded
  vLLM answer, "We need to respond to user... Final: Hi.", is 73 characters and
  22 tokens, and reads as thinking under both). The tokens the server reports
  are the amounts only when some level reaches the token floor; otherwise the
  characters of reasoning are, whether the tokens are all 0 or a blank's 1 or 2.
  If the length of the reply answers to the level by the rule below, that is
  said instead: the engine reads it and the thinking is not returned;
- all within 1.5 times of each other: "the engine may ignore the hint". This
  runs before the trend and the step, so **a real rise or fall that small reads
  here too**: `[1000, 1100, 1200, 1300, 1400]` rises on every level and is
  `Unchanged`. That is by decision. One sample per level moves by 20 to 40% on
  its own, so inside 1.5 times is the band noise fills; with the trend allowed
  there, pure noise would read as a change at four levels 15% of the time
  instead of 7 to 14%, and at seven 3.9% instead of 3.0 to 3.9%. "May ignore"
  is hedged, and an effect under 1.5 times is not one to choose a level for;
- otherwise, **the reasoning answers to the level** (the engine reads it) only
  with a *trend* or a *step* through the order of `SWEEP_LEVELS`. A trend is a
  rank correlation (Kendall's, over every pair of levels, ties counting for
  neither side) of at least 0.7 in size: for seven levels (21 pairs, tau
  = (21 - 2k) / 21 for k pairs out of order) at most three pairs out of order
  (15/21 = 0.714; four is 13/21 = 0.619), and an outlier cannot make one, since
  only the order is read. A step is a cut in the order with at least two levels
  each side whose amounts do not overlap and sit further apart than the widest
  spread inside either side: it is `none` and `minimal` thinking about nothing
  while the rest think, which a rank correlation under-reads when the sides are
  flat. The two levels a side are deliberate: **only `none` thinking nothing**
  (`[0, 500, 500, 500, 500, 500, 500]`) is one sample, and reads as the next
  item. A model that sometimes answers without thinking looks the same, and a
  second level at zero (`minimal`) makes it a switch;
- anything else (more than 1.5 times apart, with neither): "one sample per
  level cannot tell noise from a response; repeat the sweep or compare means".
  It does not say the engine ignores the hint either. The two oMLX series
  above read this way, and the recorded sweep answers are a test of it.

Pure noise (independent normal draws with a spread of 20 to 40% of the mean at
every level, simulated for this rule over 400,000 series per row) passes it
about 3 to 4% of the time at seven accepted levels (the trend alone 3.0%, the
step alone about 1 in 70 to 90: 1 in 85 for normal draws, 1 in 72 to 79 for
lognormal ones, the same at every spread from 20 to 40%), 5 to 7% at six, 7 to 12% at five and 7 to 14% at
four (about one in fourteen to one in seven). A real effect the noise hides (a
modest slope inside a wide spread) reads as inconclusive, never as a change;
one that stays within 1.5 times of the smallest level reads as unchanged, above.
The sweep does not repeat each level: that would multiply
its requests (seven of up to 4,096 tokens, five minutes each) by the repeat
count for a hint, and means over repeats are what verifying an engine does
by hand. With `--record` each answer is saved as
`chat-effort-<level>.json` (`messages-effort-<level>.json` over Messages) or
`error-effort-<level>.json`, with a `live (lulu engine check --efforts)`
sidecar. It is one model and one prompt: an engine-level answer is recorded
(`Unused`, a level list, or still unknown) only after a second model with
another template agrees, and the sweep never changes what lulu offers by
itself: the verification of each engine records the answer in its profile and
doc.

Paths named in an engine's file (`fixtures/<engine>/…`) are relative to that
folder.

## What the engines report of a cached prompt

One question applies to every engine: whether its reported prompt count
includes a cached prefix. The cut rules (`RequestCount`, "Silent truncation")
assume it does; an engine that reports only the tokens it evaluated would have
every cached turn named a cut. Anthropic adds cache tokens in, and llama.cpp,
oMLX and mlx_lm count the whole tokenized prompt (oMLX on 2026-10-03: a
repeated request reported `prompt_tokens` 3,024 with
`prompt_tokens_details.cached_tokens` 3,018; `mlx_lm` on 2026-10-10: 23,414
with 23,413 cached; Ollama on one model over Chat Completions, 2026-10-13: 53
with 51 cached; SGLang on its launch config, 2026-10-14: none reported, the
radix cache is off; llama.cpp on 2026-10-29, over both APIs and two models:
46,439 with 46,435 cached); the other engines' counts are not confirmed.
lulu reads that cached count into `Usage::cache_read_tokens` and writes it to
the daily log, one line per request.

The cost facts (`cached_tokens`, prefill speed), as measured on oMLX: `cached_tokens` and a whole-prompt count are reported on Chat
Completions (over Messages `cache_read_input_tokens` stays 0 though the
cache is hit, so the cost facts are per protocol), and the
reported `prompt_tokens_per_second` counts only the tokens evaluated, so it
is no prefill speed on a cached prompt; the real cold rate moved from about
620 to 1,880 tokens a second on one machine with its load, so a threshold
built on it needs a measured rate per run, not a constant.
Measured on llama.cpp: `cached_tokens` beside `timings.cache_n` over
a whole-prompt count on Chat Completions, and `cache_read_input_tokens` beside
an `input_tokens` of only the uncached part on Messages, which lulu adds back;
the cold prefill rate (`timings.prompt_per_second`) was about 656 tokens a
second at 46k on a 35B-A3B model and 870 at 34k on gpt-oss-20b, and on a cached
prompt it counts only the tokens evaluated.
Ollama (one model over Chat Completions) also counts the cached prefix in
its prompt (53 with 51 cached); its cost facts are unknown in the profile.
Measured on `mlx_lm`: `cached_tokens` and a whole-prompt count are
reported (23,413 of 23,414 on an exact repeat; a conversation that grows by
appending is reused, one that is edited inside the cached part is not, on a
hybrid model), and the reply carries no timing at all, so the prefill rate
(1,830 tokens a second at 23k, 1,075 at 104k, about 680 at 280k) comes from
lulu's own clock.
