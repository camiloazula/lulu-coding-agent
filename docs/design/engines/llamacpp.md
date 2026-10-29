# llama.cpp server (llama-server)

Release read: v0.5.0 (2026-09-23, latest non-prerelease; the daily `bNNNN` tags are marked prerelease)  ·  Measured live: b11960 (0.8.0, commit `8642541b2`), 2026-10-29, #221, see [Measured](#measured-221)  ·  Repo: https://github.com/ggml-org/llama.cpp (`tools/server/`)  ·  Docs: `tools/server/README.md` at the tag

All paths below are at tag `v0.5.0` (`raw.githubusercontent.com/ggml-org/llama.cpp/v0.5.0/<path>`). `server-context.cpp` means `tools/server/server-context.cpp`. Note: Ollama v0.35.0 embeds llama-server `b11081` (see ollama.md), so the behaviour here also sits underneath Ollama.

## Protocols served
Route table: `tools/server/server.cpp` lines 251-291.
- **OpenAI Chat Completions**: `POST /v1/chat/completions` (also `/chat/completions`), line 261-262. Also `/v1/completions`, `/v1/responses`, `/v1/embeddings`, `/v1/audio/transcriptions`, `GET /v1/models`.
- **Anthropic Messages**: `POST /v1/messages` (line 268) and **`POST /v1/messages/count_tokens`** (line 285). README sections "POST /v1/messages" and "POST /v1/messages/count_tokens" (lines 1570-1640).
- **Native**: `/completion`, `/completions`, `/infill`, `/tokenize`, `/detokenize`, `/apply-template`, `GET /props`, `GET /slots`, `GET /health`, `GET /metrics`, `GET /models` (lines 251-291).
- **Count endpoints (new)**: `POST /v1/chat/completions/input_tokens` and `POST /v1/responses/input_tokens` (lines 281-284; README 1540-1566).
- Router mode (started without `-m`): `/models`, `/models/load`, `/models/unload` are added and requests are proxied to per-model child processes (`server.cpp` 244-247; `server-models.cpp`).

## How to recognise it
0. **Default address**: `127.0.0.1:9931` at b11960 (`--port`, default 9931, `LLAMA_ARG_PORT`; README at `8642541b2` line 455). Older builds and the Docker examples use 8080; lulu's preset for a new provider is `http://localhost:9931/v1` (`providers::engine::preset_base_url`). llamafile's combined mode still listens on 8080 (others.md).
1. **`Server: llama.cpp` response header** on every response (`server-http.cpp` line 180, `set_default_headers`).
2. `GET /v1/models` -> `data[].owned_by == "llamacpp"` and a `meta` object with `n_ctx` and `n_ctx_train` (`server-context.cpp` `get_res_model_info` 4543-4563; router mode `server-models.cpp` line 2086 also uses `"llamacpp"`). The same response also carries an Ollama-style `models` array (`get_res_models`, 4565-4597).
3. `GET /props` returns `default_generation_settings`, `total_slots`, `build_info` (`get_res_props` 4599-4644).
4. Unknown paths return 404 `{"error":{"message":"File Not Found","type":"not_found_error","code":404}}` (`server-http.cpp` 199-212).

## Limits
- **Enforced window: `GET /props` -> `default_generation_settings.n_ctx`**, or `GET /v1/models` -> `data[0].meta.n_ctx`. Both are `n_ctx_slot()` (`server-context.cpp` 4200 `slot_n_ctx`, used at 4556 and 4606).
  - **Per slot.** `n_ctx_slot()` = `llama_n_ctx_seq(ctx)`, capped by `--kv-unified-per-slot` and by the training max (`server-context.cpp` 4027-4035). Each slot's `n_ctx` is also in `GET /slots` -> `[].n_ctx` (slot `to_json`, 686-692; `/slots` is on by default, `common/common.h` line 671 `endpoint_slots = true`).
  - `n_ctx_seq` = total `n_ctx` when the KV cache is unified, else `n_ctx / n_parallel` rounded to 256 (`src/llama-context.cpp` 291-305).
  - **Default parallelism is auto**: server sets `n_parallel = -1` (`common/arg.cpp` line 1400), which becomes **4 slots with `kv_unified = true`** (`tools/server/server.cpp` 156-161). So by default every slot reports the **whole** pool as its `n_ctx`, but four concurrent requests share that pool. `total_slots` in `/props` tells lulu how many share it (`get_res_props` line 4614).
  - Default total context: `-c 0` = "loaded from model" (training max) (`common/arg.cpp` 1636-1645; `common/common.h` line 450), **but** `--fit` is on by default and may shrink unset context to fit device memory, down to a floor of 4096 (`common/common.h` 476-478; `common/arg.cpp` 2864). So the live `n_ctx` can be far below training max; always read it.
  - Router mode: `GET /props` without `?model=` returns a dummy with `"n_ctx": 0` (`server-models.cpp` 1947-1965). Lulu must call `GET /props?model=<id>`. `/v1/models` there lists `status.value` (`loaded`, `unloaded`, `loading`, `sleeping`, `downloading`) and only merges `meta` from the child when it is running (`server-models.cpp` 2037-2110; README 1797-1880). **Absent / 0 means "not loaded", not "unlimited".**
  - `meta` can be `null` while the model is loading (README line 1249).
- **Training maximum: `GET /v1/models` -> `data[0].meta.n_ctx_train`** (`get_res_model_info` 4557). Never the window.
- **Input limit**: none separate; the prompt must be strictly smaller than the slot `n_ctx` (see Enforcement).
- **Output cap**: request `max_tokens`, `max_completion_tokens` or `n_predict` (aliases of one field, `server-schema.cpp` 44-48; `n_predict` wins if both given, `server-common.cpp` 1065-1066). Default when omitted: server `-n` = **-1 (no limit)** (`common/common.h` line 449; `server-context.cpp` 1818). Anthropic `/v1/messages` without `max_tokens` gets **4096** (`server-chat.cpp` 585-590).
- **What the window counts**: prompt + generated tokens in the slot's KV (`server-context.cpp` 1886 checks `prompt.n_tokens() + 1 >= n_ctx` during generation).

## Enforcement
1. **Prompt rejected up front, prompt only**: when prompt tokens `>= slot.n_ctx` the task fails with `ERROR_TYPE_EXCEED_CONTEXT_SIZE` (`server-context.cpp` 3205-3214, message `request (%d tokens) exceeds the available context size (%d tokens), try increasing it`). `max_tokens` is **not** added to the check. (Embedding/non-splittable tasks get `input (%d tokens) is larger than the max context size (%d tokens). skipping`, 3195-3203; `can_split()` 441-447 is true for normal generation.)
2. **Generation stops when the window fills** with context shift **off, the default** (`common/common.h` line 571 `ctx_shift = false`; README line 170 "default: disabled"): the slot stops with `STOP_TYPE_LIMIT` and `truncated = true` (`server-context.cpp` 1886-1893). OpenAI `finish_reason: "length"` (`server-task.cpp` `to_json_oaicompat_chat` 414-428: anything that is not word/EOS stop is `length`), Anthropic `stop_reason: "max_tokens"` (`server-task.cpp` 732-734). **Same value as hitting `max_tokens`**; lulu cannot tell them apart from the reason alone (`/completion` exposes `truncated`, README line 674).
3. With `--context-shift` on: generation drops `n_discard` (default half of the non-kept tokens) and continues (`server-context.cpp` `pre_decode` 2909-2965). Never silent on the prompt: the prompt check in 1. still applies. Context shift is force-disabled for multimodal (`server-context.cpp` 1174-1176).
4. **KV pool exhausted by concurrent slots** (unified KV, default): decode retries with smaller batches, then fails every active slot with `Context size has been exceeded.` as a **500 `server_error`** (`server-context.cpp` 3690-3720, retry loop 3727-3734).

## Token counting
- **`POST /v1/chat/completions/input_tokens`**: body = a full chat completions request (messages, tools, template kwargs). Applies the chat template exactly as inference does (`oaicompat_chat_params_parse`) and tokenizes with special tokens. Response `{"input_tokens": N, "object": "response.input_tokens"}` (`server-context.cpp` `handle_count_tokens` 5488-5536; README 1553-1566). Counts media for multimodal.
- **`POST /v1/messages/count_tokens`**: Anthropic body, converted to OpenAI then counted the same way. Response `{"input_tokens": N}` (no `object`) (same function; README 1616-1638).
- `POST /v1/responses/input_tokens`: Responses body (same function).
- `POST /apply-template`: chat body -> `{"prompt": "<rendered string>"}` (`server-context.cpp` 5060-5070).
- `POST /tokenize`: raw text. `{"content": "...", "add_special": false, "parse_special": true, "with_pieces": false}` -> `{"tokens": [ids]}` (`server-context.cpp` 5084-5122; README 677-718). Raw text only; no template.

## Error bodies
Shape for every error: `{"error": {"code": <http>, "message": "...", "type": "..."}}`, HTTP status = `code` (`server-common.cpp` `format_error_response` 36-75; `server-context.cpp` `server_res_generator::error` 4243-4246). Keys come out alphabetically (nlohmann json). The **same OpenAI-style body is used on `/v1/messages`**, not Anthropic's `{"type":"error",...}` shape (the Anthropic route uses the same `handle_completions_impl` and `res->error`).

(a) Over the window: HTTP 400, type `exceed_context_size_error`, plus `n_prompt_tokens` and `n_ctx` (`server-common.cpp` 68-71; `server-task.cpp` `server_task_result_error::to_json` 1501-1508):
```json
{"error":{"code":400,"message":"request (9123 tokens) exceeds the available context size (8192 tokens), try increasing it","n_ctx":8192,"n_prompt_tokens":9123,"type":"exceed_context_size_error"}}
```
With `stream: true` the first result is checked before headers are sent, so this still arrives as a normal 400 JSON response, not an SSE event (`server-context.cpp` 4381-4392; the prompt check runs before the stream's "begin" event at 3416-3424).

(b) Out of memory / capacity:
- KV pool full during decode (unified KV, concurrent slots): HTTP 500 `{"error":{"code":500,"message":"Context size has been exceeded.","type":"server_error"}}` (`server-context.cpp` 3695 and `send_error` default type). If streaming already started, an SSE line `data: {"error":{...}}` for OpenAI routes, or `event: error` with the same JSON for `/v1/messages` (`server-context.cpp` 4415-4423).
- Model failed to load (including OOM): the single-model server **exits** (`server.cpp` line 478 "exiting due to model loading error"); no HTTP body. While loading: 503 `{"error":{"code":503,"message":"Loading model","type":"unavailable_error"}}` (`server-http.cpp` 307-325).
- Router mode: a failed child shows `status.failed: true` and `exit_code` in `GET /models` (README 1840-1848; `server-models.cpp` 2063-2066).

## Request quirks
- `tool_choice`: only the **strings** `"auto"`, `"none"`, `"required"`. Any other string -> `Invalid tool_choice: ...` (400 via `invalid_argument`) (`common/chat.cpp` 345-356). An **object** (`{"type":"function","function":{"name":...}}`) fails `json_value<std::string>` and silently falls back to `"auto"` with a server log warning (`server-common.cpp` 1161; `server-common.h` `json_value` 43-55). Anthropic `{"type":"tool",...}` and `{"type":"any"}` both become `"required"` (`server-chat.cpp` 567-580), so a named tool is not enforced.
- Tools require `--jinja`; it is **on by default** (`common/common.h` line 638 `use_jinja = true`), else 400 `tools param requires --jinja flag` (`server-common.cpp` 1163-1169).
- `max_tokens` and `max_completion_tokens` both accepted (aliases).
- `stream_options.include_usage` supported (`server-schema.cpp` 26-28).
- Reasoning: `reasoning_format` (per request), `reasoning_effort` (passed to the template; `"none"` disables thinking), `chat_template_kwargs.enable_thinking` (`server-common.cpp` 1319-1357). **Corrected by the live check:** `"none"` sets `enable_thinking = false` and drops the level (`server-common.cpp` 1497-1505 at `8642541b2`), so it turns thinking off only on a template that reads `enable_thinking`; gpt-oss's harmony template does not, and thinks. The per-request reasoning budget turns it off on every template measured (see Measured).
- Reasoning budget (read at `8642541b2`): `thinking_budget_tokens` or `reasoning_budget_tokens` per request (`server-common.cpp` 1517-1531; `-1` = the server's `--reasoning-budget`, default unlimited; `0` = end the reasoning at once). It is set only when the template has thinking end tags; the sampler forces the first end tag when the budget runs out (`server-schema.cpp` 352-395).
- Messages (`server-chat.cpp` 614-622 at `8642541b2`): only `thinking: {type: enabled, budget_tokens}` is mapped, to `thinking_budget_tokens` (10,000 when the budget is left out); `{type: disabled}` and `output_config.effort` are dropped. `chat_template_kwargs` and `extra_params` pass through (lines 607-638).
- `GET /props` -> `chat_template_caps` (at `8642541b2`): `supports_reasoning_effort` and `reasoning_effort_levels`, the levels among `minimal, low, medium, high, xhigh, max` whose render differs from an unknown level's (`common/jinja/caps.cpp` 593-642). It says what the template renders, not what the model was trained on.
- `parallel_tool_calls` defaults to what the template supports (`server-common.cpp` 1297).
- `strict` on tools: not checked in the OpenAI chat parser (only the Responses converter adds it, `server-chat.cpp` 283-285); assume ignored.
- No per-request context-size knob; `n_ctx` is fixed at load (`-c`, `--kv-unified-per-slot`, `-np`).
- `n_keep`, `n_discard`, `cache_prompt`, `id_slot`, `return_progress` are accepted per request (`server-schema.cpp`; README 527).

## Measured (#221)

Run on 2026-10-29 against `llama-server` b11960 (0.8.0, commit `8642541b2`, Homebrew) on an Apple M5 Pro with 48 GiB, launched as `llama-server -m <gguf> --alias <name>` with no other flag (four slots, unified KV, `--fit` on, `--jinja` on, context shift off), and with `-c 8192` for the window probes. Two models with different chat templates:

- `ornith-1.5:35b`: `qwen35moe` Q4_K_M, the GGUF Ollama keeps for that model, loaded straight from Ollama's store. A Qwen-style template that reads `enable_thinking` and not `reasoning_effort` (`/props` `chat_template_caps`: `supports_reasoning_effort: false`, `reasoning_effort_levels: []`). Window on a default launch: **262,144** (its `n_ctx_train`; `--fit` kept it on 48 GiB).
- `gpt-oss-20b`: `ggml-org/gpt-oss-20b-GGUF`, MXFP4. The harmony template, which writes the level into the system message as `Reasoning: <level>` (default `medium`) and reads no `enable_thinking` (`supports_reasoning_effort: true`, `reasoning_effort_levels: [minimal, low, medium, high, xhigh, max]`). Window on a default launch: **131,072** (its `n_ctx_train`).

Through `lulu engine check` (window, count, overflow, the effort sweep) in a throwaway `--home` and workspace, over a Chat Completions provider (`base_url: http://localhost:9931/v1`) and a Messages one (`http://localhost:9931`), plus curl probes for what the check does not send. Every probe had the 5-minute limit; none reached it. **A † marks a number that rests on the day's runs and has no recorded fixture.** The others are backed by the fixtures they name.

| Fact | Result | How it was measured |
|---|---|---|
| Window | `n_ctx` of a slot, from `/props` and `/v1/models` `meta.n_ctx`; read by the adapter on both APIs | `engine check`: 262,144 (ornith), 131,072 (gpt-oss), 8,192 on a `-c 8192` launch with `n_ctx_train` 262,144 beside it (`props.json`, `props-gpt-oss.json`, `props-ctx-8192.json`, `models-ctx-8192.json`). On 48 GiB `--fit` left both models at their training maximum, so open question 2 has its answer for this machine only. |
| Prompt over the window | HTTP 400 `exceed_context_size_error` with `n_prompt_tokens` and `n_ctx`, the same OpenAI-shaped body on `/v1/messages` | `engine check` overflow probe, 262,145 words: "request (262155 tokens) exceeds the available context size (262144 tokens)" on both APIs (`error-overflow.json`, `error-overflow-anthropic.json`); 131,073 words on gpt-oss, the same shape. |
| Prompt + `max_tokens` over the window | **accepted**: only the prompt is checked | A 4,896-token prompt (the reply's `prompt_tokens`) with `max_tokens: 8192` on the `-c 8192` launch answered 200 (`chat-reply-past-window-accepted.json`). |
| History over the window | **refused whole, never cut** | 37 messages, 9,515 tokens by the server's refusal, on the `-c 8192` launch: HTTP 400 with the overflow body on both APIs (`error-history-over-window.json`). |
| Stop at the window | **the reply stops at the window**, reported as a length stop | `ignore_eos` on a 5,468-token prompt with no `max_tokens`, `-c 8192`: the reply stopped at 2,724 tokens, prompt + reply = 8,192; `finish_reason: "length"` (`chat-stops-at-window.json`) and, over Messages with `max_tokens: 100000`, `stop_reason: "max_tokens"` (`messages-stops-at-window.json`). No other field marks it (`timings` has no `truncated`): only `prompt_tokens + completion_tokens == n_ctx` tells it from a `max_tokens` stop. |
| Count endpoint | `POST /v1/chat/completions/input_tokens` and `POST /v1/messages/count_tokens`, equal to what inference counts | `engine check`: 13 tokens for its one-line request on both (`count.json`, `count-anthropic.json`). With a system prompt and one tool: 274 counted, 274 in the reply's usage, on both APIs (†). The count is of the body it is sent: the window probes counted their bodies without `reasoning_effort: "none"`, and came out 2 under the reply (the template's empty think block, `<think>\n\n</think>`), so a count must carry the request's thinking fields to match. |
| Cached prefix | reported, and counted in the prompt | A 46,439-token prompt sent twice (ornith): `prompt_tokens` 46,439 with `cached_tokens` 46,435 and `timings.cache_n` 46,435; over Messages `input_tokens` 4 with `cache_read_input_tokens` 46,435, which lulu adds back to 46,439 (`Usage::input_tokens`). gpt-oss: 33,634 with 33,633 cached, the same on both APIs (†). Streamed, the last chunk carries `usage` and `timings` together (`chat-stream-cached.sse`, 2,480 of 2,481). |
| Prefill speed | about 656 tokens a second cold at 46k (ornith), 870 at 34k (gpt-oss), 1,131 at 5.5k (ornith) | `timings.prompt_per_second` on the cold requests above (†). On a cached prompt `prompt_per_second` counts only the tokens evaluated (4 of 46,439 at 77 a second), so it is no prefill rate there; `prompt_n` and `cache_n` say which. |
| KV pool full (concurrent slots) | HTTP 500 `{"error":{"code":500,"message":"Context size has been exceeded.","type":"server_error"}}` for every request in flight | Four requests at once, about 3,400 prompt tokens each with `ignore_eos`, on the `-c 8192` launch: each failed after the decode retries halved the batch to 1 (`error-oom.json`). |
| While loading | HTTP 503 `{"error":{"message":"Loading model","type":"unavailable_error","code":503}}` | `GET /health` and a chat request during a restart (`error-loading.json`). |
| `tool_choice` as an object | silently `auto` (HTTP 200, a server-log warning); an unknown string is a 400 `Invalid tool_choice: bogus` | curl (†); open question 5. |

### Thinking off and the cap

The fixed sweep prompt (the sheep puzzle), `max_tokens` 4,096, reasoning counted by `/tokenize` on the reply's `reasoning_content` (or Messages `thinking` blocks) because the server reports no reasoning tokens:

| Setting | ornith (Qwen-style) | gpt-oss (harmony) |
|---|---|---|
| Chat `reasoning_effort: "none"` | off: 0 in every reply (3 sweeps, 3 probes) | **thinks**: 213 to 447 tokens in 3 probes, 817 to 1,901 characters in 4 sweeps |
| Chat `chat_template_kwargs.enable_thinking: false` | off, 3 of 3 | **thinks**, 216 to 437 tokens, 3 of 3 |
| Chat `thinking_budget_tokens: 0` | off, 10 of 10 (and 3 of 3) | off, 10 of 10 (and 3 of 3) |
| Chat `"none"` + budget 0 (what lulu writes) | off, 5 of 5 (`chat-thinking-off.*` is gpt-oss's) | off, 5 of 5 (`chat-thinking-off.json`) |
| Messages `thinking: {type: disabled}` | **thinks** (dropped by the converter) | **thinks** |
| Messages `thinking: {type: enabled, budget_tokens: 0}` | off, 10 of 10 and 5 of 5 | off, 10 of 10 and 5 of 5 (`messages-thinking-off.json`) |
| Messages `chat_template_kwargs.enable_thinking: false` | off, 3 of 3 | thinks, 3 of 3 |
| Chat budget 64 (`thinking_budget_tokens` or `reasoning_budget_tokens`) | stopped at 63, 16 of 16 | of 16 requests: 8 stopped at 64, 4 overran to 240 to 499, and **4 answered HTTP 500** ("The model produced output that does not match the expected peg-native format", `error-thinking-budget-64.json`, recorded on a further run) |
| Chat budget 256 | within it, 10 of 10 | within it, 10 of 10 (`chat-thinking-budget-256.json`) |
| Messages budget 256 | within it, 10 of 10 | within it in 9 of 10; one ran to 1,055 (`messages-thinking-budget-256.json`) |

So the off switch that holds on both templates is the budget of 0, and lulu writes it (`providers::engine::thinking`, `llama_cpp`): Chat Completions `Off` is `reasoning_effort: "none"` (the template's own switch where it has one) with `thinking_budget_tokens: 0`, Messages `Off` is `thinking: {type: enabled, budget_tokens: 0}`, and `Capped(n)` is that budget on each. Without thinking the answers slip now and then: ornith missed the puzzle in 1 of 8 with `"none"` alone and 2 of 13 with the pair, gpt-oss in 2 of 15 over Messages (†). A cap is honoured on both, loosely on gpt-oss, and a small one (64) fails some replies there with a 500 the fail-soft retry does not catch (it is not a refusal of a field). The plan's allowance can shrink that small near the window's end, so the adapter writes no cap under 256 (`LLAMA_CPP_MIN_BUDGET`; 256 never failed in 20): such a request is today's, bounded by `max_tokens`. Only non-streamed requests were probed for the 500; lulu streams, and whether the failure there comes after a 200 is not measured.

### Effort

`lulu engine check --efforts`, three sweeps per model and API (one sample a level each; every level accepted, none refused, on both models and APIs):

| Level | ornith Chat (chars, runs 1/2/3) | ornith Messages | gpt-oss Chat | gpt-oss Messages |
|---|---|---|---|---|
| none | 0 / 0 / 0 | 299 / 479 / 644 | 1,478 / 1,901 / 817 | 1,293 / 808 / 1,305 |
| minimal | 741 / 664 / 1,152 | 521 / 643 / 545 | 252 / 205 / 190 | 927 / 1,749 / 864 |
| low | 442 / 517 / 501 | 411 / 561 / 356 | 223 / 267 / 231 | 464 / 363 / 767 |
| medium | 512 / 1,170 / 766 | 570 / 481 / 571 | 1,160 / 867 / 2,232 | 669 / 966 / 931 |
| high | 509 / 461 / 700 | 509 / 473 / 524 | 1,681 / 3,297 / 2,766 | 779 / 832 / 1,072 |
| xhigh | 1,023 / 480 / 493 | 460 / 521 / 630 | 975 / 1,722 / 405 | 1,562 / 994 / 1,220 |
| max | 596 / 467 / 898 | 658 / 623 / 626 | 1,290 / 1,426 / 948 | 814 / 587 / 595 |

Run 1 of each is recorded (`chat-effort-<level>-ornith.json`, `messages-effort-<level>-ornith.json`, `chat-effort-<level>-gpt-oss.json`, `messages-effort-<level>-gpt-oss.json`). The sweep's own reading was "one sample per level cannot tell noise from a response" on eleven of the twelve and "the engine may ignore the hint" on one (ornith, Messages, run 2), so means were taken where it mattered: five samples a level on gpt-oss over Chat Completions, reasoning tokens (†):

| Level | unset | none | minimal | low | medium | high | xhigh | max |
|---|---|---|---|---|---|---|---|---|
| mean (median) | 261 (263) | 303 (311) | 70 (63) | 74 (84) | 257 (245) | 1,507 (714) | 601 (496) | 566 (432) |

and on gpt-oss over Messages (`output_config.effort`): `low` 371 (321), `high` 253 (228) (†).

- **Over Chat Completions the level reaches the template, and the template decides.** gpt-oss's honours `low`, `medium` and `high` in order, with `minimal` the same as `low`; `xhigh` and `max` are written into its prompt as they are (`Reasoning: max`), levels it was not trained on, and land between `medium` and `high` with no order; `none` is the template's default (`medium`), since llama.cpp drops the level and the template ignores `enable_thinking`. ornith's template reads no level: only `none` changes anything, by turning thinking off.
- **Over Messages no level reaches the server**: the converter drops `output_config.effort`, and neither model's reasoning followed it (ornith's `none` thought too).
- **The engine publishes the levels per model**, in `/props` `chat_template_caps.reasoning_effort_levels`: `[]` for ornith, which matches it, and all six for gpt-oss, which over-claims (the probe lists every level the template renders differently, and this template renders any string). lulu reads the list with the window (`effort_levels::llama_cpp_effort_levels`, from `props.json` and `props-gpt-oss.json`): ornith's `[]` with `supports_reasoning_effort: false` is no effort control, so no level is offered, declared or not; a list naming every level probed, as gpt-oss's does, is no answer, because it does not say which levels the model was trained on, so the person's `effort_levels` apply and without them the model is unknown (#356, step 4). A template that tells its levels apart publishes them, and they are offered.
- **What to declare**: for gpt-oss, `effort_levels: [low, medium, high]` on a Chat Completions provider (the three the model was trained on; `minimal` adds nothing over `low`). The level reaches the server beside the thinking allowance: the profile records both a cap and the hint honoured, so a request carries `reasoning_effort` and `thinking_budget_tokens` together (`effort::request_reasoning`; vLLM the same). The sweeps above measured the level with no budget, and the budget with no level; the two together were not run. For a template like ornith's, none: `/thinking off` is the only control it has, and it works (lulu reads that from `/props` and offers no level). Over Messages, none for any model: the level is dropped, and lulu offers none there (the profile records the hint as ignored over Messages, `thinking::effort_on`).
- **The profile** records the effort hint as honoured (`effort: Measured(true)`): the engine passes it to the template on Chat Completions, and a template that reads it (gpt-oss's) follows it. Over Messages the profile reads it as ignored (`effort: Measured(false)`, `thinking::effort_on`), since the converter drops the level. No engine-wide level list is written: the two templates disagree.

### End to end

`lulu -m <provider>:<model> -1 "Read notes.txt and tell me its second line."` in the throwaway home answered `beta` after a `read` call on both models and both APIs (†).

### Not measured

- A model-load out-of-memory: the single-model server exits with no HTTP body (`server.cpp` line 478 at v0.5.0); not provoked, to keep the machine's memory safe. `--fit` is on by default to avoid it.
- Router mode (started without `-m`): not run. The adapter's `?model=` reading is tested against the recorded single-model answers only.
- Context shift on (`--context-shift`): not run; the profile records the default, off.

## Open for the live check

The questions the spec left, answered by the run above:

1. With default auto `-np` (4 slots, unified KV), does a single request near `n_ctx` succeed while the other slots are idle, and does an idle slot's cached prompt get evicted before failing? **Yes**: on the `-c 8192` launch, with earlier prompts cached in other slots, one reply ran to the whole 8,192 (`chat-stops-at-window.json`). Four requests in flight that together outgrow the pool all fail with the 500 above.
2. Exact `n_ctx` after `--fit` on a 36 GB Mac for a 30B-A3B Q4 model? Not on 36 GB: on 48 GiB both models kept their training maximum (262,144 and 131,072).
3. Does `/v1/messages/count_tokens` count `tools` and `system` the same way inference does? **Yes**, 274 = 274 on both APIs (†).
4. Is `finish_reason: "length"` from a full window distinguishable in any OpenAI-route field? **No**; only `prompt_tokens + completion_tokens == n_ctx`.
5. Is the object-form `tool_choice` fallback silent (200) rather than 400? **Yes, silent**; a log line only.
6. Does a real build send `timings.cache_n` in the last streamed chunk beside `usage`, and does `usage.prompt_tokens` count the cached prefix? **Yes to both**, and b11960 sends `prompt_tokens_details.cached_tokens` too (`chat-stream-cached.sse`).

## Fixtures

In `fixtures/llamacpp/`. Recorded live on 2026-10-29 (b11960), each with a `live` sidecar naming the request, the model and the day:

- `models.json`, `props.json` (ornith, default launch), `props-gpt-oss.json`, `models-ctx-8192.json` and `props-ctx-8192.json` (ornith with `-c 8192`): `engine check`. `model_path` in `/props` is replaced by `<local model path>`.
- `count.json`, `count-anthropic.json`, `error-overflow.json`, `error-overflow-anthropic.json`: `engine check`.
- `chat-effort-<level>-{ornith,gpt-oss}.json`, `messages-effort-<level>-{ornith,gpt-oss}.json`: `engine check --efforts`, run 1.
- `chat-thinking-off`, `messages-thinking-off`, `chat-thinking-budget-256`, `messages-thinking-budget-256`, `error-thinking-budget-64` (each `.json` with its `.request.json`): curl, gpt-oss.
- `chat-stops-at-window.json`, `messages-stops-at-window.json`, `chat-reply-past-window-accepted.json`, `error-history-over-window.json`, `error-oom.json`: curl, ornith on `-c 8192`.
- `error-loading.json`: curl during a restart.
- `chat-stream-cached.sse`: curl, gpt-oss, the second of two identical streamed requests.

Still from the spec (not recorded in this run): `apply-template.json`, `tokenize.json` (`source`/`docs`), and `chat-stream-timings-only.sse` (`docs`), a stream with `timings.cache_n` and no `prompt_tokens_details`, kept for a build that sends only the timings.
