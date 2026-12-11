# Ollama

Release read: v0.35.0 (2026-09-28)  ·  Repo: https://github.com/ollama/ollama  ·  Docs: https://docs.ollama.com (source in `docs/` at the tag)

All source paths below are at tag `v0.35.0` (`raw.githubusercontent.com/ollama/ollama/v0.35.0/<path>`).

**Architecture note that changes everything below.** In v0.35.0 every GGUF model is served by an upstream **llama.cpp `llama-server` subprocess** that Ollama spawns and proxies (`llm/llama_server.go` lines 1-14, `llm/server.go` `NewLlamaServer`). The pinned llama.cpp is `b11081` (`LLAMA_CPP_VERSION`). Ollama's own Go server sits in front: it picks `num_ctx`, launches `llama-server -c <num_ctx * parallel> -np <parallel> [--context-shift]` (`llm/llama_server.go` `startLlamaServer`, lines 368-380, 423; `appendContextShiftArgs` 788-799), trims chat history itself, then forwards to llama-server's `/v1/chat/completions` (most GGUF models) or `/completion` (models with Ollama renderers/parsers, Harmony, Go templates, MLX) (`llm/llama_server.go` header comment lines 3-6; `server/routes.go` `chatModeForModel` 2518-2524).

## Protocols served
Route table: `server/routes.go` `(*Server).GenerateRoutes` (starts line 1979), routes at lines 2019-2074.
- **OpenAI Chat Completions**: `POST /v1/chat/completions` (line 2063). Also `/v1/completions`, `/v1/embeddings`, `GET /v1/models`, `GET /v1/models/:model`, `POST /v1/responses`, `/v1/responses/compact`, `/v1/audio/transcriptions`.
- **Anthropic Messages**: `POST /v1/messages` (line 2074). **No** `/v1/messages/count_tokens` route (route table; also listed as unsupported in `docs/api/anthropic-compatibility.mdx` lines 387-399).
- **Native**: `POST /api/chat`, `/api/generate`, `/api/embed`, `GET /api/ps`, `POST /api/show`, `GET /api/tags`, `GET /api/version`, `GET /` (lines 2020-2057).

## How to recognise it
1. `GET /` returns the plain text `Ollama is running` with 200 (`server/routes.go` line 2021). `HEAD /` too.
2. `GET /api/version` returns `{"version":"0.35.0"}` (line 2023).
3. `GET /v1/models`: `owned_by` is the model name's namespace, which defaults to `"library"` for unqualified names (`openai/openai.go` `ToListCompletion` 510-528 uses `model.ParseName(id).Namespace`; `types/model/name.go` line 40 `defaultNamespace = "library"`; documented in `docs/api/openai-compatibility.mdx` lines 290-302). A user-namespaced model (`alice/foo`) reports `owned_by: "alice"`, so treat `library` as a strong hint, not proof.
4. `GET /api/ps` and `POST /api/show` exist with the shapes below.
- No `Server` header is set (Gin does not add one; nothing in `GenerateRoutes` sets it). Do not rely on headers.

## Limits
- **Enforced window: `GET /api/ps` -> `models[].context_length`** (`api/types.go` `ProcessModelResponse` 854-863; `server/routes.go` `PsHandler` 2422-2453; value is `r.llama.ContextLength()` at `server/sched.go` 1785, which returns the runner's `NumCtx`, `llm/llama_server.go` 336-338).
  - **Per loaded runner, per sequence.** llama-server is launched with `-c NumCtx*numParallel -np numParallel`, so each request gets `NumCtx` (`llm/llama_server.go` line 378-379). `numParallel` defaults to 1 (`envconfig/config.go` line 277, `OLLAMA_NUM_PARALLEL`).
  - **Absent when the model is not loaded.** `/api/ps` only lists loaded runners. Before the first request there is no endpoint that reports the window the next load will get (the VRAM-tier default lives only in the server struct, `server/routes.go` lines 2199-2209). Lulu must load (or send a request) first, then read `/api/ps`.
  - How `num_ctx` is chosen (highest wins): request `options.num_ctx` on the **native** API > Modelfile `PARAMETER num_ctx` > `OLLAMA_CONTEXT_LENGTH` > VRAM-tier default (`server/routes.go` `modelOptionsWithEmbeddingBatchDefault` 122-160 and `usesAutomaticNumCtx` 190-200; `api/types.go` `DefaultOptions` sets `NumCtx` from `envconfig.ContextLength()`).
  - VRAM-tier default: total VRAM >= 47 GiB -> 262144; >= 23 GiB -> 32768; else 4096 (`server/routes.go` `Serve`, lines 2199-2209; `docs/context-length.mdx` lines 7-12). Note `docs/faq.mdx` lines 25-31 still says "4096" flat; the source wins.
  - Then capped at the training max (`server/sched.go` `effectiveContext` 166-172; `llm/server.go` `NewLlamaServer` 103-106 logs `requested context size too large for model`), raised to >= 2048 for vision models and >= 4 always (`server/sched.go` `getRunner` 174-183).
  - If the automatic default OOMs at load, Ollama retries once at the next lower tier, 32768 then 4096 (`server/sched.go` 655-670, `nextLowerAutoNumCtx` 922-931). So the loaded window can be smaller than the tier. Always read `/api/ps` after load.
  - A native request whose `num_ctx` differs from the loaded runner's forces a **reload** (`server/sched.go` `needsReload` 1390, num_ctx comparison 1405-1409).
  - The OpenAI-compatible endpoint has **no way to set the window**: `ChatCompletionRequest` has no `options`/`num_ctx` field (`openai/openai.go` 110-131); docs say "The OpenAI API does not have a way of setting the context size" (`docs/api/openai-compatibility.mdx` 384-391). Same for `/v1/messages` (`anthropic/anthropic.go` `MessagesRequest`, only `max_tokens` is mapped, line 363).
- **Training maximum: `POST /api/show` -> `model_info["<arch>.context_length"]`** (GGUF KV copied verbatim: `server/routes.go` `GetModelInfo`, `modelInfo := kvData.Values()` lines 1735-1738; for cloud models it is set explicitly at line 1647). Never use it as the window. `details.context_length` in `ModelDetails` is `omitempty` and not filled by `/api/ps` or `/api/show` for local models (`api/types.go` `ModelDetails` 952-961; `PsHandler` builds details without it).
- `POST /api/show` -> `parameters` (string) shows `num_ctx` only if the Modelfile set it (`server/routes.go` 1656-1668).
- **Input limit**: none separate from `num_ctx`.
- **Output cap**: `max_tokens` (OpenAI) and `max_tokens` (Anthropic) map to `options.num_predict` (`openai/openai.go` 726-727; `anthropic/anthropic.go` line 363). `max_completion_tokens` is **not** a field and is silently ignored (`openai/openai.go` 110-131). Default `num_predict` is -1 ("until a stop condition"), which Ollama bounds to **10 x num_ctx** before sending to llama-server (`llm/llama_server.go` `openEndedGenerationContextMultiplier = 10` line 81, `boundedNumPredict` 108-120, applied at 1639 and 2007).
- **What the window counts**: prompt + generated (llama-server slot KV). Ollama's own trim compares only the rendered prompt tokens against `num_ctx` (`server/routes.go` `truncateNativeChatMessages` 3180-3190; `server/prompt.go` 56-66), leaving no room reserved for output.

## Enforcement
Defaults for every request through `/v1/chat/completions` and `/v1/messages`: `truncate` and `shift` are unset, which Ollama treats as **true** (`server/routes.go` 2881 `truncate := req.Truncate == nil || *req.Truncate`; 3060, 3067 for the native path; 2938-2939). Context shift is on for every model family except `deepseek2` (`server/sched.go` `resolveContextShift` / `supportsContextShift` 134-152).

1. **Silent history truncation (default).** Before inference, Ollama drops whole messages from the front (keeping system messages and always the last message) until the rendered prompt's token count is `<= num_ctx` (`server/routes.go` `truncateNativeChatMessages` 3151-3208; `server/prompt.go` `chatPrompt` 23-92). The only trace is a **debug-level** log line `truncating native chat messages which exceed context length` / `truncating input messages which exceed context length`. No response field reports it; `prompt_eval_count` / `usage.prompt_tokens` will just be smaller than expected. **Lulu cannot detect this from the response except by comparing its own count to `usage.prompt_tokens`.**
2. **Rendered path, single message still too long**: with context shift on, Ollama keeps the first `num_keep` tokens (default 4, +BOS) and discards about half of the rest, logging `truncating input prompt` at WARN (`llm/llama_server.go` `completionPromptForRequest` 282-322, `contextShiftPromptLimit` 324-334). With shift off it rejects with 400 and the message `the prompt is longer than the context length currently available to the model; shorten the prompt, adjust the context length in settings, or use a model with a longer context length` (lines 298-302).
3. **Native chat path, last message alone still too long**: forwarded to llama-server, which rejects when prompt tokens `>= n_ctx` with `exceed_context_size_error` (see llamacpp.md). Ollama passes the **raw llama-server JSON text** as the error string (`llm/llama_server.go` 2049-2055 and `statusErrorMessage` 1888-1900), keeping llama-server's status 400.
4. **During generation**: llama-server runs with `--context-shift`, so when the window fills mid-reply it shifts (drops old tokens) and keeps going; it does not stop with a length reason. Generation ends at EOS, at `num_predict`, or at the 10 x `num_ctx` bound, reporting `done_reason: "length"` -> OpenAI `finish_reason: "length"` -> Anthropic `stop_reason: "max_tokens"` (`llm/llama_server.go` 2120-2124; `anthropic/anthropic.go` `mapStopReason` 724-741).

## Token counting
- **No tokenize or count endpoint** in the route table (`server/routes.go` 2019-2074). Ollama tokenizes internally through llama-server's `/tokenize` (`llm/llama_server.go` line 2604) but does not expose it.
- `/v1/messages/count_tokens` is not served (docs table, `docs/api/anthropic-compatibility.mdx` 393).
- **Streaming `/v1/messages` `message_start.usage.input_tokens` is a len/4 character estimate**, not a real count (`middleware/anthropic.go` 792-799 `EstimateInputTokens`; `anthropic/anthropic.go` 1120-1135 "rough estimate of tokens (len/4)"). Final usage comes from `prompt_eval_count`.
- Real counts arrive only after a request: native `prompt_eval_count`, OpenAI `usage.prompt_tokens` (`openai/openai.go` `ToUsage` 263-273), and only after Ollama's silent trim.
- `_debug_render_only: true` (accepted on `/v1/chat/completions` too, `openai/openai.go` line 129) returns the rendered prompt without inference, but no token count.

## Error bodies
Native shape: `{"error": "<string>"}` (`docs/api/errors.mdx`). OpenAI middleware rewraps as `{"error":{"message":...,"type":...,"param":null,"code":null}}` with type `invalid_request_error` for 400, `not_found_error` for 404, else `api_error` (`openai/openai.go` `Error` 21-30, `NewError` 248-260; `middleware/openai.go` `writeError` 65-79). Anthropic middleware rewraps as `{"type":"error","error":{"type":...,"message":...},"request_id":"req_..."}` (`anthropic/anthropic.go` `NewError` 38-62; `middleware/anthropic.go` `writeError` 31-47).

(a) Over the window (only reached when the newest message alone exceeds `num_ctx`, native chat path): HTTP 400. Through `/v1/chat/completions`:
```json
{"error":{"message":"{\"error\":{\"code\":400,\"message\":\"request (9123 tokens) exceeds the available context size (8192 tokens), try increasing it\",\"n_ctx\":8192,\"n_prompt_tokens\":9123,\"type\":\"exceed_context_size_error\"}}","type":"invalid_request_error","param":null,"code":null}}
```
The `message` is llama-server's JSON body as a string. Lulu must parse it a second time. Rendered-path variant (shift disabled) has message `the prompt is longer than the context length currently available to the model; ...` (`llm/llama_server.go` 298-302).

(b) Out of memory:
- Load failure: HTTP 500 via `handleScheduleError` default branch (`server/routes.go` 3218-3231) with message from `WaitUntilRunning` (`llm/llama_server.go` 1293-1340), e.g. `llama-server process has terminated: exit status 1: <last llama-server error line>`; Ollama first retries the load (evict others, lower auto context) when the text matches an OOM substring (`llm/status.go` `outOfMemorySubstrings` 85-100; `server/sched.go` 640-676). Through OpenAI: `type: "api_error"`.
- Model too large even after eviction: `unable to load full model on GPU` (`llm/server.go` line 19, `ErrLoadRequiredFull`) is handled inside the scheduler; whether it reaches the client unchanged is not certain (see open questions).
- Runner crash mid-request: 500 `model runner has unexpectedly stopped, this may be due to resource limitations or an internal error, check ollama server logs for details` (`llm/llama_server.go` 2042-2044, also 1748-1750 for the completion path).
- Queue full: 503 `server busy, please try again.  maximum pending requests exceeded` (`server/sched.go` line 89, `handleScheduleError`).
- In a stream: an error before any output gets a real status and JSON body; after output starts it is an NDJSON line `{"error":"..."}` with status 200 already sent (`server/routes.go` `streamResponse` 2248-2278; `docs/api/errors.mdx`).

## Request quirks
- `tool_choice` is **ignored** on both `/v1/chat/completions` (not a field, `openai/openai.go` 110-131; docs line 248) and `/v1/messages` (parsed, unused; docs line 394). Forced tool use is impossible.
- `max_completion_tokens` ignored; send `max_tokens`.
- `stream_options.include_usage` supported (`middleware/openai.go` 145, 197, 212; docs line 239-240).
- Reasoning: `reasoning_effort` or `reasoning.effort` -> `think` (`openai/openai.go` 766-776, line 775); response carries `message.reasoning` / `delta.reasoning` (lines 35, 46). Anthropic: `thinking` / `output_config.effort`. What a model does with the value is per model: see "Thinking per model" below. A person's own `reasoning` object or `reasoning_effort` is left as set, and lulu writes nothing over `/v1/messages`.
- `strict` on tools: not mentioned in docs or the request struct (tools are `api.Tool`); assume ignored.
- No context-size knob on `/v1/*`. Only the native `/api/chat` `options.num_ctx`, Modelfile, or `OLLAMA_CONTEXT_LENGTH`. Native `/api/chat` also accepts `truncate: false` (error instead of trim) and `shift: false` (`api/types.go` 157-166).
- Image tokens are estimated as 768 per image for truncation (`server/prompt.go` line 30).

## Thinking per model (`/api/show`, documented 2026-12-10)

`POST /api/show` publishes a model's thinking controls as a top-level
`thinking` object, `{"values": [...], "default": ...}`. It is the
`Thinking *model.Thinking` field of `api.ShowResponse` (`api/types.go`; type in
`types/model/thinking.go`: `Values []any`, `Default any`), present in v0.34.3
(the first release with it: v0.34.2's `ShowResponse` has no such field, and
v0.34.3-rc0's has) and in v0.35.0, the release this page was read at. The docs
describe it at `docs.ollama.com/capabilities/thinking` and the compatibility
mapping at `docs.ollama.com/api/openai-compatibility`, both read 2026-12-10.
`values` holds booleans (the model turns thinking on and off) and model-defined
level names (gpt-oss: `["low", "medium", "high"]`, default `"medium"`); a
model whose `values` is `[false]` does not think. The `thinking` field is
`omitempty`: an answer without it is a model that publishes no control (an
Ollama older than v0.34.3, or a model that declares none). `capabilities`, a
list of strings in the same answer, may still name `thinking`; see "A thinking
capability with no `thinking` object" below.

The `/v1/chat/completions` route reads `reasoning_effort` (or `reasoning.effort`)
by what the model published: a boolean-only model maps a recognised effort to
`think: true` and `none` to `think: false`; gpt-oss cannot be disabled (`none`
becomes `low`); a model with no metadata keeps the old aliases (`minimal` to
`low`, `xhigh` and `ultra` to `max`).

lulu reads the object once per model, with the limits reading
(`read_engine_limits`), and keeps it per endpoint and model like the clouds'
(`providers::engine::listed_thinking::ollama_thinking`), tagged *documented*:
the published answer, not a live run of the request. The read is fail-soft, and
`/api/show` and `/api/version` are asked beside `/api/ps` (two extra requests, in
parallel with `/api/ps`; the first turn's wait for the engine reading, up to 2
seconds, now includes them), and neither loads the model: a model `/api/ps` does not list yet
still has its controls (and no window). A failed read changes
nothing; a good answer replaces what was kept, and one that says nothing (no
usable `thinking` object, and no `thinking` capability on a server that
publishes the object) forgets it, so a tag pulled again does not keep the old
model's facts. They refresh at the
next reading (a model load or a model switch), not mid-session once the window
has settled.
Over `/v1/messages` nothing is kept or written.

| `thinking.values` | off | toggle | effort | `Off` is written as | Levels offered |
|---|---|---|---|---|---|
| absent, not an array, or empty, and `capabilities` has no `thinking` (or the version is older, or unread) | unknown | unknown | unknown (the engine's row) | nothing: today's request | the person's declared `effort_levels`, else none |
| absent, not an array, or empty, `capabilities` lists `thinking`, and `/api/version` is 0.34.3 or later | documented yes | yes | the engine's row (documented yes) | `reasoning_effort: "none"` | the person's declared `effort_levels`, else none |
| `false` and `true` only (boolean model) | documented yes | yes | documented no | `reasoning_effort: "none"` | none (unsupported) |
| `false` and named levels | documented yes | yes | documented yes | `reasoning_effort: "none"` | the levels the protocol names, from the list |
| named levels, no `false` (gpt-oss) | documented no | no | documented yes | nothing: it cannot be disabled | the levels the protocol names, from the list |
| `[true]` | documented no | no | documented no | nothing | none (unsupported) |
| `[false]` | documented no | no | documented no | nothing | none (unsupported) |

The cap is unknown for every row: Ollama has no thinking-budget field.
`reasoning_effort: "none"` is written for `Off` only when the body has no
`reasoning_effort` and no `reasoning` object of the person's own and no
thinking flag of theirs; a level goes out as it always did, from
`effort_levels_of`. The levels are the entries of `values` that name one of the
`OpenAI` protocol's levels, weakest first (`published_levels`: a name the
protocol has none for is dropped, and a list with none left is no answer). A
boolean-only model has no levels entry, and its effort fact (documented no) is
read through `profile_for`, so `effort_levels_of` answers unsupported for it
whatever the person declared: no level is offered or sent.

### A thinking capability with no `thinking` object

Ollama 0.40.18 (2026-12-10) answers `ornith-1.5:35b` (`qwen35moe`) with
`"capabilities": ["tools", "thinking", "completion", "vision"]` and no
`thinking` object. The docs say such a model "might conduct thinking based on
its existing behavior", but they say nothing of what a request that turns
thinking off does. The source does: the OpenAI route maps
`reasoning_effort: "none"` to `think: false` unconditionally, whatever the
model published (`openai/openai.go`, `ThinkingFromReasoningEffort`), and the
run recorded under "Measured" below saw `none` give no reasoning in three runs
on this very model. So when `capabilities` lists `thinking`, the answer has
no usable `thinking` object, and the server's `GET /api/version` names v0.34.3
or later (`ollama_thinking` in `listed_thinking.rs`), lulu offers the on/off
switch and nothing else:

- off and toggle: *documented* yes, so `Off` is `reasoning_effort: "none"`,
  written by the same path as for a boolean model (Chat Completions only, never
  over a person's own `reasoning` or `reasoning_effort`, nothing over
  `/v1/messages`). The tag is *documented* and not *measured*: the mapping is
  the source's, and the run covers one model family, not every model that
  lists the capability.
- levels: none published (`ollama_effort_levels` has no entry for it), and the
  effort fact stays the engine row's own (documented yes), as for a model with
  no metadata. Unlike a boolean-only model, whose own object says it takes no
  effort, nothing says that here, so a person's declared `effort_levels` still
  apply and no level is invented.
- cap: unknown, as for every row.

**The version gate.** Before v0.34.3 `ShowResponse` has no `thinking` field at
all, so a missing object says nothing there: every thinking model lists the
capability and none has an object, and gpt-oss, which cannot be disabled (v0.34.2
still runs the harmony parser with `think: false`), would be given a switch it
does not have. The version is read from `GET /api/version` (`{"version":
"0.40.18"}`; a `-rc` suffix is ignored), asked in the same parallel join as
`/api/ps` and `/api/show` with the same 2 second, fail-soft budget (no extra
wait, one more request). A version below 0.34.3, one that does not answer, and
one that is not three numbers are the same: no control, today's request. No
model name or family is checked. A reading that could not read the version (a
timeout while the server loads the model, say) and whose answer has no usable
`thinking` object decides nothing: what an earlier reading kept for the model
(its switch and its levels) stays, so a transient failure does not silently
turn thinking back on for a session that had it off. A version that was read
(even an older one) or an answer with an object decides as above and replaces
or forgets what was kept.

A `thinking` object that lists a value always wins, whatever the version (gpt-oss
lists `capabilities` with `thinking` and levels without `false`: still no off
switch). An object that lists no usable value is as absent. A model that does
not list `thinking` and has no object stays unknown, and so does one whose
`capabilities` is not a list of strings.

**Known risk.** On a current Ollama a missing object is a real signal for most
models, but not for all: a model run through a Go template that Ollama does not
recognise (an unrecognised template digest), a renderer or parser that
publishes no metadata, and a remote model may list `thinking` with no object
and still not honour `think: false`. lulu cannot tell these from `qwen35moe`
without a model-name check, which it does not make. The cost is bounded, and
is not a loop:

- With the switch, a reasoning request on such a model whose list publishes no
  effort level is cut at the reasoning allowance and asked again with thinking
  off, for the rest of the turn, as on every engine that has an off switch
  (#206, "The client-side thinking cut-off" in `engines.md`). A model whose
  list does publish levels (`thinking.values` with `low`, `medium`, ...) has
  its level sent and is no longer cut at the allowance: the level is the
  engine's control, and the length backstop and the repeat watch bound it. A
  model that ignores `none` costs one wasted request: the re-ask thinks again
  and goes on the told path (the stop is named to the model) and, past that,
  `max_tokens`.
- A template that ignores `.Think` streams its thinking as content. The thinking
  watch does not see it; the text's repeat watch and `max_tokens` bound it.
- The switch shows in the app and `/thinking off` is accepted for the model, so
  a person can be shown a control that does nothing on it. A person's declared
  `effort_levels` are unaffected.

`default` is not stored: nothing reads it. A model whose default is off while
lulu's thinking is on would think less than asked; acting on that (writing
`reasoning_effort` for a boolean model's `On`) is a follow-up, not part of this
reading.

Not measured: this is the documented shape and the source's, written from
`api/types.go`, `types/model/thinking.go` and the docs; no live `/api/show` body
is kept (it carries the chat template and local paths). The local Ollama 0.40.18
(2026-12-10) answers `ornith-1.5:35b` with no `thinking` object but with the
`thinking` capability, so that model has the on/off switch (above); a model
with neither, and an Ollama older than v0.34.3 (which has no `thinking` object
for any model), stay unknown. Level
names outside the protocol's vocabulary are dropped; an Ollama that answers 400
naming `reasoning_effort` costs one retry without it (fail soft, D13).

## Measured (live, 2026-10-13, #220)

Run on one local Ollama 0.35.0 server (`localhost:11434`), model `ornith-1.5:35b`
(`qwen35moe`, Q4_K_M, 35.5B, 22.6 GB), through `lulu engine check` (window, overflow and the effort sweep) and one curl probe (`history-cut.json`), in a throwaway `--home` for lulu.
 Fixtures: `sdk/providers/tests/fixtures/engines/ollama/`, provenance `live`
(`chat-effort-*`, `api-ps-live.json`, `error-overflow.json`, `history-cut.json`,
`api-version.json`). **One model only.** The profile is one row for every model the
engine serves, so no Ollama fact in `engine_profile` changed in this run: each
result below is recorded here, and it becomes a profile fact once it is checked over Messages too and, for a template-dependent fact, a second model confirms it (the rule in engines.md, "Engine profiles (#199)").

| Fact | Result | How it was measured |
|---|---|---|
| Window (loaded) | **32,768** tokens, `/api/ps` `context_length` | `engine check` before the load: window unknown, as the spec says. One native `/api/generate` call loaded the model, then `/api/ps` read 32,768. That is the 32,768 tier the spec gives for 23–47 GiB of VRAM; the machine's memory was not read, so the tier is inferred. `OLLAMA_CONTEXT_LENGTH` was not checked for. |
| Training maximum | 262,144 | `/api/show` `model_info`, `qwen35moe.context_length`. Not the window. |
| Count endpoint | none | `engine check`: "no count endpoint for this protocol". the spec-side fact `counts_requests` is documented false; the run saw no count endpoint. |
| Lone message over the window | HTTP 400, `exceed_context_size_error` ("request (32779 tokens) exceeds the available context size (32768 tokens)") | `engine check` overflow probe: one 32,769-word user message over `/v1/chat/completions`. The body is `error-overflow.json`. |
| History over the window | **the count fell: the server cut the history** (no error) | 25 user messages of about 1,620 tokens each (one such message measured at 1,622 tokens) plus a short last message, about 40,500 tokens sent over `/v1/chat/completions`, `max_tokens: 4`, non-streaming. `usage.prompt_tokens` came back **32,172**; the cut's reply was `finish_reason: length` at the 4-token cap. Recorded: `history-cut.json`. Which messages were dropped is not observed: oldest-first is the spec's claim (Enforcement item 1), and the reply, which was asked to be one word, came back as reasoning cut short, so nothing here shows the last message survived. on this one probe the cut was seen over Chat Completions; the profile row keeps `silent_cut` documented. |
| Cached prefix | counted in the prompt | Six of the seven effort probes repeated the same prompt: `prompt_tokens` 53 with `cached_tokens` 51 each, so the cache was reused and the prompt count includes the cached part. The seventh (`none`) had 55 prompt tokens and 0 cached; the 2-token difference is not explained here. Measured over Chat Completions on this model only: the profile keeps the cost facts unknown, because the Messages path was not probed. |
| Stop at the window | not measured | Stopping on a reply past the window needs a generation that long. `stops_at_window` stays documented. |
| Thinking cap | not measured | No thinking-budget field was probed. Stays unknown. |

### Thinking and effort

`lulu engine check --efforts` run three times against the same model (21 requests, fixed prompt):

| Level | Reasoning chars (run 1 / 2 / 3) | Result |
|---|---|---|
| none | 0 / 0 / 0 | accepted |
| minimal | 432 / 381 / 524 | accepted |
| low | 1138 / 501 / 555 | accepted |
| medium | 667 / 479 / 722 | accepted |
| high | 482 / 550 / 328 | accepted |
| xhigh | 479 / 538 / 440 | accepted |
| max | 601 / 430 / 407 | accepted |

- **Off:** `reasoning_effort: "none"` produced no reasoning in all three runs on this model. That makes it a working off switch here. It is **not recorded** in the engine's profile row: the `off` and `toggle` facts stay unknown there, because the row is one for every Ollama model and this run has only one. A model whose `/api/show` lists `false` beside another value has the switch per model since 2026-12-10 ("Thinking per model" above, documented, not run): `Off` is `reasoning_effort: "none"` for it. A model whose `/api/show` has no `thinking` object but lists the `thinking` capability, which is this one on Ollama 0.40.18, has the same switch since 2026-12-10, documented and not run on any other model ("A thinking capability with no `thinking` object" above). For a model with neither, `/thinking off` stays refused as before. The next measured step is `engine check --efforts` on a second model.
- **Effort:** all seven levels were accepted, none refused. Every non-`none` level produced reasoning, but the amount did not follow the level: `low` was the largest in run 1 only, and no level was consistently the highest across the three runs. The effort hint is honoured as on/off on this model; the spread among the other levels is noise here. The profile keeps `effort` documented (`reasoning_effort` becomes `think`), and a model with no `thinking` object in its `/api/show` (this one) publishes no level list, so lulu offers no effort levels for it until a person declares `effort_levels`. The seven accepted levels are what they can declare. A model that lists named levels in `thinking.values` is offered those ("Thinking per model" above).

### Not measured (still unknown or documented)

- `stops_at_window`.
- The thinking cap.
- Off and toggle on any model: measured on this one only (above).
- Open questions 1–5 and 7 below.

## Measured (live, 2026-12-10): a levels model cut at the allowance

From a session trace (record 87), `qwen4:latest` on Ollama, whose `/api/show`
`thinking.values` is `false, low, medium, high, xhigh, max` (published to
`low`..`xhigh` for the protocol), so the profile had the switch and the effort
documented true and the cap unknown. With a window of 40,960 the plan gave a
reply of 8,192, an allowance of 2,048 (a quarter of it) and `max_tokens` of
10,240. Requests 2, 5, 7, 9 and 11 of one turn were stopped at 2,049 tokens
(the allowance, not the level: after `/effort` went from `xhigh` to `medium` the
next turn's first request was cut at 2,050 too); each was asked again with
thinking off and answered in 147 to 203 tokens, the next step asked for the
level again, and the turn never finished. The model's uncut thoughts ran 185 to
1,599 tokens. The cause was the client's cut, not the model: a model whose list
publishes levels takes its level, so the run now leaves such a request to the
engine, and a cut elsewhere sticks for the turn (#206, `engines.md`).

## Open for the live check

The ticket's questions, with the answers from this run:

1. Does `/api/ps` `context_length` equal the slot `n_ctx`? Not checked. The loaded window was 32,768, a multiple of 256, so this run cannot show the padding rule.
2. Does the OOM fallback show in `/api/ps` after a load with 2+ parallel? Not checked.
3. Is `ErrLoadRequiredFull` returned to a client, and with what status? Not checked.
4. Mid-stream error on `/v1/chat/completions`: what the client sees. Not checked.
5. The exact OOM text from a real load failure on Metal. Not checked (no OOM was triggered).
6. Is `usage.prompt_tokens` < lulu's own count a reliable sign of a silent cut? The cut showed as `usage.prompt_tokens` 32,172 against about 40,500 sent (25 times the 1,622-token count of one message; not a sum of counts). Whether lulu's own count would fall under its threshold (a report under half of what was sent, `engines.md`, "Silent truncation") was not compared, so this stays open.
7. Does `prompt_eval_count` count the whole prompt when the cache is reused? Yes, over Chat Completions on this model: 53 prompt tokens with 51 cached (see Measured). Messages and other models were not checked.

## Fixtures

In `sdk/providers/tests/fixtures/engines/ollama/`. The files recorded on 2026-10-13 are marked `live` in their provenance.

- `models.json`: `GET /v1/models`, still the `source` fixture: the live list has only `ornith-1.5:35b`, and the adapter tests read `qwen3-coder:30b` from the older one.
- `api-version.json`: `GET /api/version`, live.
- `api-ps-live.json`: `GET /api/ps` with `ornith-1.5:35b` loaded, live. Read by the limits test beside the earlier `api-ps.json` (`source`, kept because other tests read its `qwen3-coder:30b` entry).
- `api-show.json`: `POST /api/show`, still the trimmed `source` fixture. The live response was not kept: it carries the full chat template and local model-file paths, which must not be committed.
- `api-show-thinking-{boolean,levels,unsupported}.json`: `POST /api/show` bodies with a `thinking` object, `docs` provenance (version v0.34.3). Hand-written from the documented shapes (`{"values": [true, false], "default": true}`, `{"values": ["low", "medium", "high"], "default": "medium"}`, `{"values": [false]}`) on the trimmed `api-show.json` body; none is a recording, and no live `/api/show` body is committed. `api-show.json` itself is the no-metadata case (its `capabilities` are `completion` and `tools`).
- `api-show-thinking-capability-only.json`: a `qwen35moe` `/api/show` body whose `capabilities` list `thinking` and which has no `thinking` object, `docs` provenance (version v0.40.18). Hand-written to the shape that Ollama answered for `ornith-1.5:35b`, not a recording (the live body carries the chat template and local paths).
- `error-overflow.json`: `/v1/chat/completions` over the window, live (`n_ctx` 32,768).
- `history-cut.json`: the history probe response (`usage.prompt_tokens` 32,172), live; the request is described in its provenance.
- `chat-effort-{none,minimal,low,medium,high,xhigh,max}.json`: the seven effort probes, live.
- `error-overflow-anthropic.json`, `error-oom.json`: still drafts from `source` (not recorded in this run).
