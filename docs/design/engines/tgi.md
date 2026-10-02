# Hugging Face text-generation-inference (TGI)

Release read: `v3.3.7`, published 2025-12-19 (tag commit `dfb3fbe78e0d1d69251bd33065591c61bafdfaa8`)  ·  Repo: https://github.com/huggingface/text-generation-inference  ·  Docs: https://huggingface.co/docs/text-generation-inference

**Recommendation:** Give TGI a small adapter, and freeze it once written. The generic OpenAI-compatible handling is not enough, for three reasons. First, `GET /v1/models` has no numeric field, and none of lulu's native probes (`/api/tags`, `/api/v1/models`, `/api/v0/models`, `/props`) exists on TGI, so lulu learns no window at all. The window is only in `GET /info` as `max_total_tokens`. Second, the input-limit rejection ("`inputs` must have less than N tokens") matches none of the shared overflow phrases. Third, TGI has an exact chat-level count endpoint (`POST /chat_tokenize`) that the generic path cannot use. The adapter only needs to do four things:
1. Recognise TGI by the `/info` shape.
2. Report window = `max_total_tokens`, input = `max_input_tokens`, source = `/info`.
3. Count tokens with `/chat_tokenize`.
4. Classify `` `inputs` must have less than `` as overflow.

It needs no request quirks beyond leaving assistant `content` empty on tool-call turns (see Request quirks). The project is archived and in maintenance mode, so the adapter should stay at this size, get no further investment, and lulu docs should point users to vLLM or llama.cpp instead. The deciding factor: if lulu does not want to keep an adapter for a dead engine, the cheapest generic fallback is to add `/info` to the native probes and `max_total_tokens` to the key list ahead of `max_input_tokens`. Without that, the generic path would pick up `max_input_tokens`, which is one less than the window.

**Maintenance:** The last release is `v3.3.7` (2025-12-19). Its notes list "Maintenance mode" PRs #3344 and #3345 (`gh api repos/huggingface/text-generation-inference/releases/tags/v3.3.7`). The repository is **archived**: `api.github.com/repos/huggingface/text-generation-inference` reports `"archived": true`, with the last push on 2026-03-21 (docs commit b4adbf2f). The README on `main` and at the tag (README.md L1-4 @v3.3.7) opens with a CAUTION block: "text-generation-inference is now in maintenance mode. Going forward, we will accept pull requests for minor bug fixes, documentation improvements and lightweight maintenance tasks." It recommends vLLM, SGLang, llama.cpp or MLX instead (https://github.com/huggingface/text-generation-inference/blob/main/README.md). The HF docs site carries the same notice as a caution blockquote at the top of https://huggingface.co/docs/text-generation-inference/index (source: docs/source/index.md L4-7 @v3.3.7).

Scope: this covers the default CUDA/ROCm path (router + `backends/v3` + Python shards). TGI also ships llama.cpp, TensorRT-LLM, Neuron and Gaudi backends (docs/source/backends/*). Their limit sources were not read.

## Protocols served
- **OpenAI Chat Completions:** `POST /v1/chat/completions`. **OpenAI Completions:** `POST /v1/completions`. Model list: `GET /v1/models`. Route table: router/src/server.rs L2204-2244 @v3.3.7. Docs: https://huggingface.co/docs/text-generation-inference/reference/api_reference ("OpenAI Messages API", meaning Chat Completions).
- **Native TGI API:** `POST /generate`, `POST /generate_stream`, `POST /` (compat), `POST /tokenize`, `POST /chat_tokenize`, `GET /info`, `GET /health`, `GET /ping`, `GET /metrics`. Also `/vertex`, `/invocations` (SageMaker), and KServe `/v2/...` when that feature is built (server.rs L2204-2290).
- **Anthropic Messages: not served.** The router source and docs have no `/v1/messages` route and no mention of "anthropic" (grep of router/src/*.rs and docs at the tag).

## How to recognise it
Most reliable first:
1. **`GET /info`** returns the `Info` object with `"router": "text-generation-router"`, plus `max_total_tokens`, `max_input_tokens`, `max_best_of`, `max_stop_sequences`, `max_client_batch_size`, `validation_workers`, `version`, `sha` and `docker_label`. Sources: router/src/lib.rs `struct Info` L261-299; server.rs L2122-2143 (`router: env!("CARGO_PKG_NAME")`); router/Cargo.toml `name = "text-generation-router"`. No other engine in scope serves this shape. **Version caveat:** `version` is `env!("CARGO_PKG_VERSION")`, and at tag v3.3.7 the workspace version is still `"3.3.6-dev0"` (Cargo.toml `[workspace.package]` @v3.3.7). So a v3.3.7 build likely reports `"3.3.6-dev0"`. Do not key on the version string.
2. **`system_fingerprint`** in every chat completion and chunk has the form `"{version}-{docker_label or "native"}"` (server.rs L1201). For the official images that is `3.3.6-dev0-sha-<7 hex>` (DOCKER_LABEL=`sha-${GITHUB_SHA_SHORT}`: .github/workflows/build.yaml L224 @v3.3.7). A source build gives `...-native`.
3. **`GET /v1/models`** returns exactly one item with `"created": 0` and `owned_by` equal to the model id, i.e. `owned_by == id` (server.rs `openai_get_model_info` L176-187). This is distinctive but weaker, since other engines could produce the same.
4. **Chat completion `id` is `""`**, an empty string (lib.rs L737 and L817, `id: String::new()`).
5. **Response headers.** On non-streaming `/generate` and `/v1/chat/completions` (built in `generate_internal`, server.rs L377-412): `x-compute-type`, `x-compute-time`, `x-compute-characters`, `x-total-time`, `x-validation-time`, `x-queue-time`, `x-inference-time`, `x-time-per-token`, `x-prompt-tokens`, `x-generated-tokens`. On streams, only `x-compute-type`, `x-compute-characters` and `X-Accel-Buffering: no` (server.rs L525-530). The router source sets no `Server` header.

## Limits
- **Enforced window:** `GET /info` → `max_total_tokens` (lib.rs Info L281-282). It is per server process; one model is served per process, and it is fixed at startup. It counts **prompt + generated** tokens. The launcher docs say: users "can send either a prompt of `1000` and ask for `512` new tokens, or send a prompt of `1` and ask for `1511`" (https://huggingface.co/docs/text-generation-inference/reference/launcher, MAX_TOTAL_TOKENS; launcher/src/main.rs L684-695). When the operator does not set it, the shard computes it during warmup (server/text_generation_server/models/flash_causal_lm.py `warmup` L1566-1577 @v3.3.7):
  - with chunking support: `min(num_blocks * BLOCK_SIZE, tokenizer.model_max_length, config.max_position_embeddings)`, i.e. capped by free-VRAM KV-cache capacity, by the tokenizer limit, and by the training maximum;
  - without chunking support: `sum(batch.cache_lengths)` of the warmup batch.

  The router adopts the shard's values (backends/v3/src/lib.rs `connect_backend` L59-107, backends/v3/src/main.rs L165-181). `/info` always carries a value, because it is a non-optional `usize`.
- **Training maximum:** not exposed over HTTP. It is read from the model's `config.json` (`max_position_embeddings`, falling back to `max_seq_len` and then `n_positions`: launcher/src/main.rs `impl From<RawConfig> for Config` L356-359) and used only to cap the defaults. lulu never sees it, so there is no risk of confusing it with the window.
- **Input limit:** `GET /info` → `max_input_tokens` (lib.rs L279-280). It is checked separately from the window (validation.rs L181-187). The default is `max_total_tokens - 1` (flash_causal_lm.py L1578-1579; launcher docs: "Default to min(max_allocatable, max_position_embeddings) - 1"). The operator may set it lower, e.g. the classic 1024/2048 split. The launcher requires `max_input_tokens < max_total_tokens` (launcher/src/main.rs L2157-2163; backends/v3/src/main.rs L182-186).
- **Output cap:** there is no separate server-wide output cap. When `max_tokens` (or its alias `max_completion_tokens`) is omitted, the default is **`max_total_tokens - input_length`**, i.e. the rest of the window (validation.rs `validate_input` L160-168: "Use the maximum possible number of tokens as default"). The OpenAPI schema advertises `default = "1024"` for `max_tokens` (lib.rs L866-868; docs/openapi.json), but the source does not do that. Internally, generation runs in chunks of at most `DEFAULT_GENERATION_LENGTH = 1024` (validation.rs L25), and the router re-queues the request after each chunk until the total is reached (infer/mod.rs L164-191).
- **What the window counts:** prompt + generated (`total_tokens = input_length + max_new_tokens`, validation.rs L170-179).

## Enforcement
- **Rejected up front, with HTTP 422**, in `Validation::validate_input` (validation.rs L133-202), in this order:
  1. `input_length + chunk > max_total_tokens` → `MaxTotalTokens`. **Caveat:** `chunk` is `min(max_tokens, 1024)` when `max_tokens` is given (L152-159), not the requested `max_tokens`. With an 8k window, a 6000-token prompt and `max_tokens: 4000` is accepted. When `max_tokens` is omitted, `chunk = min(window - input, 1024)`, so the check fails only when the prompt alone exceeds the window.
  2. `input_length > max_input_tokens` → `InputLength`. With the default `max_input = window - 1`, this fires when the prompt is exactly `window` tokens and `max_tokens` is omitted. With an operator-set lower `max_input_tokens`, it is the usual rejection.
- **Stopped during generation:** after each 1024-token chunk ends with `Length`, the router appends the generated text to the prompt and re-validates (infer/mod.rs L164-191). If re-validation fails (the window is full), it ends the stream normally with the text so far and `finish_reason: "length"`. So an over-long `max_tokens` that passed the check is cut silently at the window, with no error. On chat routes, `finish_reason` is `"length"`, `"stop"` (EOS, mapped by `format(true)`) or `"stop_sequence"` (not mapped to `"stop"`) (lib.rs `FinishReason` L1412-1439).
- **No silent prompt truncation** on chat routes: `try_into_generate` sets `truncate: None` (lib.rs L1024). Only native `/generate` accepts a `truncate` parameter, which keeps the last N tokens (validation.rs L146-150, L321-329, L190-191).
- KV cache full at runtime causes no error: the request waits in the queue until blocks free up (backends/v3/src/queue.rs L320-327, "Over budget: not enough free blocks", pushed back to the front).

## Token counting
- **`POST /chat_tokenize`** (server.rs `get_chat_tokenize` L190-218) takes the full `/v1/chat/completions` body (`ChatRequest`). It runs the same `try_into_generate` as chat: it applies the chat template, injects tools and the tool prompt as a grammar, and uses `add_special_tokens: false` (lib.rs L941-1036). It then tokenizes with the validation tokenizer, the same one validation counts with. The response (lib.rs `ChatTokenizeResponse` L1482-1489, `SimpleToken` L1398-1407) is `{"tokenize_response": [{"id","text","start","stop"}...], "templated_text": "<rendered prompt>"}`. **Count = `tokenize_response.length`.** This is exact for the chat request including the template and tools, and equals `input_length` in validation.
- **`POST /tokenize`** (server.rs L1306-1326) takes a `GenerateRequest` `{"inputs": "...", "parameters": {...}}` with raw text, no template. `add_special_tokens` is forced to `true` (lib.rs L1344-1347, `#[serde(default = "default_true", skip)]`). It returns a bare array of `SimpleToken`. `parameters.truncate` is honoured.
- Both run on the CPU tokenizer worker and never touch the model. If no fast tokenizer is available, the documented 404 example is `{"error": "No fast tokenizer available"}` (server.rs L1310-1313).

## Error bodies
Every non-stream error uses `ErrorResponse {"error": "<Display of InferError>", "error_type": "<kind>"}` (lib.rs L1516-1519). The status mapping is in server.rs `impl From<InferError> for (StatusCode, Json<ErrorResponse>)` L2404-2425: Generation→424, Overloaded→429, Validation→422, Template/MissingTemplateVariable/Tool→422, Incomplete*/StreamSerialization→500. The **OpenAI routes use the same bare shape on non-stream errors**, not the OpenAI `{"error":{...}}` object.

**(a) Over the window**, HTTP **422**, `error_type: "validation"` (InferError::ValidationError "Input validation error: {0}", infer/mod.rs L414-415):
- `MaxTotalTokens` (validation.rs L999-1000):
  `{"error":"Input validation error: `inputs` tokens + `max_new_tokens` must be <= 32768. Given: 32000 `inputs` tokens and 1024 `max_new_tokens`","error_type":"validation"}`
  **This matches** lulu's phrase "`max_new_tokens` must be <=". The second number is the chunk, not the requested `max_tokens`.
- `InputLength` (validation.rs L1001-1002):
  `{"error":"Input validation error: `inputs` must have less than 32767 tokens. Given: 32768","error_type":"validation"}`
  **This does NOT match** any shared phrase: it contains no "maximum context", "too many tokens", "exceeds the maximum", or context+exceed wording. An adapter needs the phrase "`inputs` must have less than".
- **In a stream** (`"stream": true`), validation runs inside the SSE generator, so the response is **HTTP 200** and the error comes as one event, followed by `[DONE]` (infer/mod.rs `into_openai_event` L445-455, server.rs L1241-1244):
  ```
  data: {"error":{"message":"Input validation error: `inputs` tokens + `max_new_tokens` must be <= 32768. Given: 32000 `inputs` tokens and 1024 `max_new_tokens`","http_status_code":422}}

  data: [DONE]
  ```
  The native `/generate_stream` instead uses `ErrorResponse` as event data (server.rs `impl From<InferError> for Event` L2428-2436). Errors from template or tool-grammar building happen before the stream starts and return a normal 422 (server.rs L1192-1193).

**(b) Out of memory / capacity:**
- **Concurrency limit, not memory:** HTTP **429** `{"error":"Model is overloaded","error_type":"overloaded"}` when more than `max_concurrent_requests` (default 128) are in flight (infer/mod.rs L112-121 semaphore `try_acquire_owned`, L412-413; server.rs L2408). In a chat stream it is the `{"error":{"message":"Model is overloaded","http_status_code":422}}` event. **Note:** `into_openai_event` always says 422, whatever the real kind (infer/mod.rs L449-451). There is no queue-length limit.
- **CUDA OOM during generation:** the Python shard's exception interceptor aborts the gRPC call with `INTERNAL` and `message=str(err)` (server/text_generation_server/interceptor.py L25-40 @v3.3.7). The router wraps it as `ClientError::Generation` "Server error: {0}" (backends/v3/src/client/mod.rs L36-37, L42-47) → `InferError::GenerationError` "Request failed during generation: {0}" (backends/v3/src/backend.rs `send_errors` L540-552). The body is HTTP **424** `{"error":"Request failed during generation: Server error: CUDA out of memory. Tried to allocate ...","error_type":"generation"}`. It **matches** lulu's "out of memory" phrase; the status is 424, not 507. Every request in the failed batch gets this error. `torch.OutOfMemoryError` subclasses `RuntimeError` (pytorch torch/csrc/Exceptions.cpp, read on `main`, not pinned), and the interceptor calls `shutdown_callback()` for any `RuntimeError` (interceptor.py L29-31). So the shard shuts down after an OOM, and later requests fail. `GET /health` then returns 503 `{"error":"unhealthy","error_type":"healthcheck"}` (server.rs L230-243).
- **OOM at warmup** (startup, not HTTP): `RuntimeError("Not enough memory to handle {num_tokens} prefill tokens. You need to decrease `--max-batch-prefill-tokens`")` (flash_causal_lm.py L1549-1553), or router `V3Error::NotEnoughMemory` "Not enough memory to handle `max_total_tokens={0}`" (backends/v3/src/lib.rs L98-100, L180-181). The server never comes up, so lulu sees a connection failure.

## Request quirks
- `max_completion_tokens` is accepted as a serde alias of `max_tokens` (lib.rs L866). `max_tokens: 0` gives 422 "`max_new_tokens` must be strictly positive" (validation.rs L285-287).
- `stream_options.include_usage` is supported: a final chunk with `choices: []` and `usage` (lib.rs `StreamOptions` L1062-1069; chat.rs L265-296). Non-stream `usage` is always present (lib.rs L748-752).
- `tool_choice`: `"auto"` (the default, also for `null`), `"none"`, `"required"`, or `{"type":"function","function":{"name":...}}`. **Any other string is treated as a function name** (lib.rs `From<ToolTypeDeserializer>` L1126-1141). Tool calling is grammar-constrained JSON. With `auto`, a synthetic `no_tool` function is added (infer/tool_grammar.rs L29-53). If the model picks it, the router regenerates without tools (server.rs L1220-1229 stream, L1264-1282 non-stream). `tool_choice` naming a missing tool gives 422 "Tool error: Tool with name X not found" (tool_grammar.rs L13-18).
- At most **one tool call per response** (`index: 0` only, chat.rs L106-117). Tool-call responses use `finish_reason` `"stop"` or `"length"`, never `"tool_calls"` (chat.rs L97-100; lib.rs L1433-1438).
- `strict` on tools is silently ignored: `FunctionDefinition` has only `description`, `name`, `arguments` (alias `parameters`) (lib.rs L1179-1185), and unknown fields are not denied.
- `tools` and `response_format` together give 422 "Tool error: Grammar and tools are mutually exclusive" (lib.rs L972-976).
- `response_format` is TGI-shaped: it is adjacently tagged `{"type": "json"|"json_object"|"regex"|"json_schema", "value": ...}` (lib.rs `GrammarType` L235-257). The OpenAI form `{"type":"json_schema","json_schema":{...}}` does not match that shape (see Open). JSON schemas must have a top-level `properties` key, or the request gets 422 "grammar is not valid: Grammar must have a 'properties' field" (validation.rs L370-376, L394-400). Grammar may be disabled at launch (`--disable-grammar-support`), which gives 422 "grammar is not supported".
- `model` is passed as a LoRA `adapter_id` unless it is `"tgi"` (lib.rs L1031). An unknown adapter id falls back to the base model (`ADAPTER_TO_INDEX.get(adapter_id, 0)`, flash_causal_lm.py L1065-1067). The response `model` echoes the request's `model` (server.rs L1197-1200). Sending `"model": "tgi"` is the documented safe value.
- **Assistant messages with tool calls:** `MessageBody` is `#[serde(untagged)]` and tries `Content` first (lib.rs L1245-1258). An assistant turn that carries both `content` (even `""`) and `tool_calls` parses as `Content`, and its `tool_calls` are dropped. Send `content` absent or `null` on tool-call turns. Tool-result messages lose `tool_call_id` in the template (`From<Message> for TextMessage` sets it to `None`, lib.rs L1294-1320).
- `temperature: 0` switches to greedy (lib.rs L966-970). `n` and `logit_bias` are marked UNUSED (lib.rs L844-851, L870-875). There are no reasoning fields in `ChatRequest`.
- There is no extra-body knob for the context size: the window is fixed at launch (`--max-total-tokens`, `--max-input-tokens`).

## Open for the live check
1. Does a v3.3.7 image report `"version": "3.3.6-dev0"` in `/info` and `system_fingerprint` (workspace version not bumped at the tag)? What `docker_label` does the release image carry?
2. Does an OpenAI-style `response_format: {"type":"json_schema","json_schema":{...}}`, or `{"type":"json_object"}` with no `value`, give a 422 deserialization error, and with what body (axum's `Json` rejection is plain text, not `ErrorResponse`)?
3. What exact text does a generation-time CUDA OOM produce on a current image, and does the shard really exit afterwards (the `RuntimeError` → `shutdown_callback` path)?
4. Does a request with `max_tokens` larger than the remaining window, which passes validation through the 1024-chunk check, end with `finish_reason: "length"` at the window and no error, as the re-queue loop suggests?
5. Is `owned_by` always the full model id (e.g. a local path when TGI was launched from a directory)?
6. Do the TGI llama.cpp, TRT-LLM, Neuron and Gaudi backends fill `/info` `max_total_tokens` the same way? Not read.
7. Is a `Server` response header added by any layer (axum/hyper, or the official image)? The router source sets none.

## Draft fixtures
All in `fixtures/tgi/`, each with a `.provenance` sidecar:
- `info.json`: `GET /info` (the limit endpoint). source: router/src/lib.rs `Info` L261-299 + server.rs L2122-2143 @v3.3.7
- `models.json`: `GET /v1/models`. source: router/src/server.rs `openai_get_model_info` L176-187 @v3.3.7
- `count.json` / `count.request.json`: `POST /chat_tokenize` response and request. source: router/src/server.rs `get_chat_tokenize` L199-218, lib.rs `ChatTokenizeResponse` L1482 @v3.3.7 (token ids illustrative, Qwen2.5)
- `error-overflow.json`: 422 MaxTotalTokens. source: router/src/validation.rs L999-1000 + server.rs L2404-2425 @v3.3.7
- `error-overflow-input.json`: 422 InputLength (not caught by the shared classifier). source: router/src/validation.rs L1001-1002 @v3.3.7
- `error-overflow-stream.txt`: in-stream overflow event (HTTP 200). source: router/src/infer/mod.rs `into_openai_event` L445-455 + server.rs L1241-1244 @v3.3.7
- `error-oom.json`: 424 generation OOM. source: backends/v3/src/backend.rs `send_errors` L540-552 + interceptor.py L36-40 @v3.3.7 (torch text version dependent)
- `error-overloaded.json`: 429 concurrency. source: router/src/infer/mod.rs L412-413 + server.rs L2408 @v3.3.7
- `health-unhealthy.json`: 503 after shard failure. source: router/src/server.rs `health` L230-243 @v3.3.7
- `chat-completion.json`: non-stream chat response (recognition: `id: ""`, `system_fingerprint`). source: router/src/lib.rs L585-594, L737; server.rs L1201 @v3.3.7
