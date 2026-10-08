# llama.cpp server (llama-server)

Release read: v0.5.0 (2026-09-23, latest non-prerelease; the daily `bNNNN` tags are marked prerelease)  ·  Repo: https://github.com/ggml-org/llama.cpp (`tools/server/`)  ·  Docs: `tools/server/README.md` at the tag

All paths below are at tag `v0.5.0` (`raw.githubusercontent.com/ggml-org/llama.cpp/v0.5.0/<path>`). `server-context.cpp` means `tools/server/server-context.cpp`. Note: Ollama v0.35.0 embeds llama-server `b11081` (see ollama.md), so the behaviour here also sits underneath Ollama.

## Protocols served
Route table: `tools/server/server.cpp` lines 251-291.
- **OpenAI Chat Completions**: `POST /v1/chat/completions` (also `/chat/completions`), line 261-262. Also `/v1/completions`, `/v1/responses`, `/v1/embeddings`, `/v1/audio/transcriptions`, `GET /v1/models`.
- **Anthropic Messages**: `POST /v1/messages` (line 268) and **`POST /v1/messages/count_tokens`** (line 285). README sections "POST /v1/messages" and "POST /v1/messages/count_tokens" (lines 1570-1640).
- **Native**: `/completion`, `/completions`, `/infill`, `/tokenize`, `/detokenize`, `/apply-template`, `GET /props`, `GET /slots`, `GET /health`, `GET /metrics`, `GET /models` (lines 251-291).
- **Count endpoints (new)**: `POST /v1/chat/completions/input_tokens` and `POST /v1/responses/input_tokens` (lines 281-284; README 1540-1566).
- Router mode (started without `-m`): `/models`, `/models/load`, `/models/unload` are added and requests are proxied to per-model child processes (`server.cpp` 244-247; `server-models.cpp`).

## How to recognise it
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
- Reasoning: `reasoning_format` (per request), `reasoning_effort` (passed to the template; `"none"` disables thinking), `chat_template_kwargs.enable_thinking` (`server-common.cpp` 1319-1357).
- `parallel_tool_calls` defaults to what the template supports (`server-common.cpp` 1297).
- `strict` on tools: not checked in the OpenAI chat parser (only the Responses converter adds it, `server-chat.cpp` 283-285); assume ignored.
- No per-request context-size knob; `n_ctx` is fixed at load (`-c`, `--kv-unified-per-slot`, `-np`).
- `n_keep`, `n_discard`, `cache_prompt`, `id_slot`, `return_progress` are accepted per request (`server-schema.cpp`; README 527).

## Open for the live check
1. With default auto `-np` (4 slots, unified KV), does a single request near `n_ctx` succeed while the other slots are idle, and does an idle slot's cached prompt get evicted (`try_clear_idle_slots`) before failing?
2. Exact `n_ctx` after `--fit` on a 36 GB Mac for a 30B-A3B Q4 model: how far below `n_ctx_train`?
3. Does `/v1/messages/count_tokens` count `tools` and `system` the same way inference does (it goes through the same converter, so expected yes)?
4. Is `finish_reason: "length"` from a full window distinguishable in any OpenAI-route field (e.g. `timings`)?
5. Confirm the object-form `tool_choice` fallback is silent (200) rather than 400.
6. Does a real build send `timings.cache_n` in the last streamed chunk beside `usage` (lulu reads `timings` only from a chunk that also carries `usage`), and does `usage.prompt_tokens` count the cached prefix (the fixture assumes it does; a build might report only the part it processed, which would make `cache_n` larger than `prompt_tokens` and the cache count clamp to it)?

## Draft fixtures
In `fixtures/llamacpp/`:
- `models.json`: `GET /v1/models`. source: `tools/server/server-context.cpp` `get_res_models` / `get_res_model_info`@v0.5.0.
- `props.json`: `GET /props` (params abbreviated). source: `tools/server/server-context.cpp` `get_res_props`@v0.5.0.
- `count.json`: `POST /v1/chat/completions/input_tokens`. source: `tools/server/server-context.cpp` `handle_count_tokens`@v0.5.0.
- `count-anthropic.json`: `POST /v1/messages/count_tokens`. docs: README "POST /v1/messages/count_tokens" + same source@v0.5.0.
- `tokenize.json`: `POST /tokenize`. docs: `tools/server/README.md` "POST /tokenize"@v0.5.0.
- `apply-template.json`: `POST /apply-template`. source: `server-context.cpp` `post_apply_template`@v0.5.0.
- `error-overflow.json`: prompt over the slot window. source: `server-context.cpp` 3205-3214 + `server-common.cpp` `format_error_response` + `server-task.cpp` `server_task_result_error::to_json`@v0.5.0.
- `error-oom.json`: KV pool exhausted. source: `server-context.cpp` 3690-3720@v0.5.0.
- `error-loading.json`: 503 while loading. source: `server-http.cpp` 307-325@v0.5.0.
- `chat-stream-cached.sse`: a streamed chat completion whose last chunk carries `usage` and `timings`. docs: `tools/server/README.md` "Timings in responses" (`cache_n` = prompt tokens reused from cache, `prompt_n` = processed, so the context holds `prompt_n + cache_n + predicted_n`) and `server-task.cpp`@v0.5.0. **Built from the docs, not recorded**: the values are illustrative and the usage object has no `prompt_tokens_details`, so it stands for a build that lacks the standard field. lulu reads `timings.cache_n` (or the standard `cached_tokens`, the larger when both come) into `Usage::cache_read_tokens` (`openai/request.rs`, `cached_prompt_tokens`).
