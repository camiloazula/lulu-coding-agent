# LocalAI

Release read: `v4.10.0`, published 2026-09-17 (tag commit `7ad0cbf259f0c7bf9920fe2438fc3630ecd6c672`)  ·  Repo: https://github.com/mudler/LocalAI  ·  Docs: https://localai.io
Bundled llama.cpp for the `llama-cpp` backend: `ggml-org/llama.cpp@38a5b42d9a3e82e0a586bcd1caed121f36c87a73` (`backend/cpp/llama-cpp/Makefile` line 2, `LLAMA_VERSION`). Upstream llama.cpp citations below are at that commit.

**Recommendation: own adapter (a small one).** The generic OpenAI-compatible handling finds no window on LocalAI:
- `GET /v1/models` carries only `id` and `object`.
- Of lulu's probes, only `/api/tags` answers (an Ollama emulation), and it carries no context number.
- `/api/v1/models`, `/api/v0/models` and `/props` return 404.

The enforced window is available. `POST /api/show` (Ollama emulation) returns it as `model_info["general.context_length"]`, and `GET /api/models/config-json/<name>` returns it as `context_size`. LocalAI also has an exact count endpoint (`POST /v1/tokenize`) that the generic path cannot know about. On errors, the generic classifier catches the llama.cpp overflow text, but it misses three cases:
- the opt-in compression overflow (HTTP 413);
- Metal and KV-cache allocation load failures;
- the 503 load cooldown.

LocalAI also reports `finish_reason: "stop"` when the window fills and `max_tokens` was not sent. The adapter's quirk should therefore always send `max_tokens`.

**Maintenance: actively maintained.**
- Last release: `v4.10.0` on 2026-09-17. Before it: v4.9.0 (2026-08-20), v4.8.0–4.8.2 (2026-08-05..07), v4.7.x (2026-07-14), v4.6.x (2026-07-04..06), v4.5.x (2026-06-26..30). That is roughly one minor release a month, with patch bursts.
- Commits landed on `master` on 2026-10-02, including automated llama.cpp bumps.
- The repo is not archived (`gh api repos/mudler/LocalAI`). The README at the tag contains no deprecation, maintenance-mode or archive declaration.

## Protocols served

| Protocol | Paths | Citation |
|---|---|---|
| OpenAI Chat Completions | `POST /v1/chat/completions`, `POST /chat/completions` | `core/http/routes/openai.go` lines 94-95 |
| OpenAI Completions | `POST /v1/completions`, `/completions`, `/v1/engines/:model/completions` | `core/http/routes/openai.go` lines 137-139 |
| OpenAI Models | `GET /v1/models`, `GET /models`, plus the LocalAI superset `GET /v1/models/capabilities` | `core/http/routes/openai.go` lines 276-283 |
| OpenAI Responses (Open Responses) | `RegisterOpenResponsesRoutes` | `core/http/app.go` line 591, `core/http/endpoints/openresponses/responses.go` |
| Anthropic Messages | `POST /v1/messages`, `POST /messages` | `core/http/routes/anthropic.go` lines 65, 68 |
| Ollama (emulated) | `POST /api/chat`, `/api/generate`, `/api/embed`, `/api/embeddings`; `GET`/`HEAD /api/tags`; `POST /api/show`; `GET /api/ps`; `GET`/`HEAD /api/version` | `core/http/routes/ollama.go` lines 42-85 |
| LocalAI native | `/v1/tokenize`, `/v1/detokenize`, `/version`, `/system`, `/.well-known/localai.json`, `/api/models/config-json/:name`, and more | `core/http/routes/localai.go`, `core/http/routes/ui_api.go` |

Anthropic `/v1/messages/count_tokens` is **not** registered: `routes/anthropic.go` registers only the two paths above. The Ollama routes are registered unconditionally (`core/http/app.go` line 592). The Ollama root heartbeat `GET /` → `Ollama is running` is registered only when `OllamaAPIRootEndpoint` is set (`app.go` lines 593-594, `endpoints/ollama/models.go` lines 128-131).

## How to recognise it

From most to least reliable:
1. **`GET /.well-known/localai.json`** returns a JSON object with `version`, `endpoints`, `endpoint_groups` and `capabilities` keys. It is unique to LocalAI and public even when auth is on (`core/http/routes/localai.go` lines 289-423; public in `core/http/auth/public_routes.go` line 22).
2. **`GET /version`** returns `{"version":"<Version> (<Commit>)"}` (`core/http/routes/localai.go` lines 282-286, `internal/version.go` `PrintableVersion`). A Makefile build sets `Version` from `git describe --always --tags` and `Commit` from `git rev-parse HEAD` (`Makefile` lines 38, 46-47), giving for example `"v4.10.0 (7ad0cbf2…)"`. A source build without ldflags gives `" ()"`. This route is not in the public-routes list, so it needs the API key when auth is on.
3. **`GET /v1/models` shape**: each item is exactly `{"id":…, "object":"model"}`, with **no `owned_by` and no `created`** (`core/schema/openai.go` lines 153-156; `endpoints/openai/list.go` line 32). The missing `owned_by` is a weak hint and not a proof.
4. **Streaming chat** responses carry an `X-Correlation-ID` header (`endpoints/openai/chat.go` line 502). This is weak, because other servers use the same header.
5. **Warning: LocalAI impersonates Ollama.** `GET /api/version` returns `{"version":"0.9.0"}` (`endpoints/ollama/models.go` lines 16, 121-124). `/api/tags` answers, and `GET /` may answer `Ollama is running`. Any Ollama recogniser must run *after* the LocalAI check, or it will misclassify LocalAI as Ollama.

No `Server` header is set by LocalAI code (Echo framework). Not checked live.

## Limits

### Enforced window

The window is set **per model load**. For the `llama-cpp` backend it is `n_ctx` of the single loaded llama.cpp context.

How LocalAI resolves it, in order (`core/config/model_config.go` `SetDefaults`, lines 1505 and 1567-1569; `core/config/hooks_llamacpp.go` lines 13-14 and 37-60; `core/config/gguf.go` `guessGGUFFromFile` lines 50-83; `core/config/context_fit.go` `autoContextSize` lines 106-144; `core/config/defaults.go` lines 19, 31):
1. The model YAML sets `context_size: N` (N > 0): N is used.
2. The YAML sets `context_size: -1`: the GGUF trained maximum (`MaximumContextLength`) is used, with a warning if it exceeds VRAM.
3. Otherwise, the global `--context-size` / `LOCALAI_CONTEXT_SIZE` / `CONTEXT_SIZE` value is used if set (`core/cli/run.go` line 69). It is applied before the backend hooks.
4. Otherwise, for `llama-cpp` (or an empty backend) with a parseable GGUF: `min(n_ctx_train, 8192)`. If detected per-device VRAM cannot hold that, it steps down through candidates, never below 4096.
5. Otherwise 4096. This covers an unparseable GGUF, `LOCALAI_DISABLE_GUESSING=true`, and a `-1` with no trained maximum (`hooks_llamacpp.go` lines 37-42; `core/backend/options.go` `EffectiveContextSize` lines 283-288).

The value is sent to the backend as `ModelOptions.ContextSize` (`core/backend/options.go` lines 364 and 460). The llama.cpp backend then sets `params.n_ctx = request->contextsize()` (`backend/cpp/llama-cpp/grpc-server.cpp` line 530). Upstream llama.cpp then adjusts it:
- It rounds `n_ctx` **up** to a multiple of 256 (`src/llama-context.cpp` line 288).
- LocalAI defaults to `kv_unified = true` (`grpc-server.cpp` line 581), so the per-sequence context equals `n_ctx` (`llama-context.cpp` lines 290-291).
- The server slot context is `min(n_ctx_seq, n_ctx_train)` (`tools/server/server-context.cpp` `n_ctx_slot()` lines 4027-4035).
- `fit_params = true` (`grpc-server.cpp` line 551) does **not** shrink a positive `n_ctx`. Upstream `common/fit.cpp` only fits the context when `n_ctx == 0` (lines 198, 271, 393). LocalAI always sends a positive value.
- `n_parallel` defaults to 1 (`grpc-server.cpp` line 545).

So the window the slot actually holds is `min(roundup256(context_size), n_ctx_train)`.

**Where lulu can read it.** No field holds the runtime `n_ctx`. These show the configured `context_size` after defaults (the value before the 256 round-up and the `n_ctx_train` cap):
- **`POST /api/show`** with body `{"name":"<id>"}` (or `"model"`) → JSON path `model_info["general.context_length"]`. It is set only when `ContextSize != nil && > 0` (`core/http/endpoints/ollama/models.go` `modelInfoFromModelConfig` lines 164-176; route `routes/ollama.go` line 82). It needs no admin role.
  - The key is literally `"general.context_length"`, a dotted top-level key. Lulu's generic key list has `context_length` but would only match a key named exactly that.
  - `general.architecture` is the **backend name** (`"llama-cpp"`), not the GGUF architecture. An Ollama-style `<arch>.context_length` lookup therefore misses it.
  - The config-name lookup strips everything after `:` (line 69), so `qwen3-coder-30b:latest` works. An unknown name returns 404 `{"error":"model 'x' not found"}` (`ollamaError`, `endpoints/ollama/helpers.go` lines 30-32).
- **`GET /api/models/config-json/<name>`** returns the full `ModelConfig` as JSON. The window is the top-level `context_size`, because `LLMConfig` is embedded inline (`core/config/model_config.go` lines 131, 1295; route `core/http/routes/ui_api.go` lines 1176-1192). This route needs the admin role when auth is enabled (`app.go` lines 470-475), and it is absent when the Web UI is disabled (`app.go` lines 596-597).
- `GET /v1/models`, `GET /v1/models/capabilities`, `GET /api/tags`, `GET /api/ps` and `GET /system` carry no context field (`schema/openai.go` lines 265-292; `schema/ollama.go` lines 287-322; `schema/localai.go` lines 201-212).

**If the field is absent:**
- For `llama-cpp`, the backend runs at `EffectiveContextSize` = 4096 (`options.go` lines 283-288).
- For other backends it is unknown. vLLM, for example, uses its own `max_model_len` YAML field (`core/config/model_config.go` line 1311 → `options.go` line 472 → `backend/python/vllm/backend.py` line 232, applied only if non-zero). When that field is 0, vLLM picks its own default. `context_size` is not what vLLM enforces.

**Backends:** window behaviour depends on the backend. LLM-capable backend directories present at the tag (`gh api …/git/trees/v4.10.0`):
- `backend/cpp/`: `llama-cpp`, `ik-llama-cpp`, `turboquant`, `ds4`, `bonsai`
- `backend/go/`: `llm`, `vllm-cpp`, `cloud-proxy`
- `backend/python/`: `vllm`, `vllm-omni`, `sglang`, `transformers`, `mlx`, `mlx-vlm`, `mlx-distributed`, `tinygrad`

There is no `exllama` directory at this tag. Only `llama-cpp` was read in depth. The other backends' handling of `ContextSize` and their overflow errors were not read.

### Training maximum

The GGUF `n_ctx_train` is read inside LocalAI only, by `guessGGUFFromFile` (`f.EstimateLLaMACppRun().ContextSize`, `gguf.go` line 75) and `-1` resolution (line 56). There is **no HTTP endpoint that returns it**. `/api/show`'s `general.context_length` is the *configured* window and not the GGUF `general.context_length`/`<arch>.context_length`, despite the Ollama-like name. Lulu must not read it as a training maximum.

### Input limit

There is no separate input limit for `llama-cpp`. The prompt must be **< window**: `n_tokens >= n_ctx` is rejected (see Enforcement).

### Output cap

- The request's `max_tokens` or `max_completion_tokens` is the cap. `max_completion_tokens` wins and is folded into `max_tokens` (`core/http/middleware/request.go` lines 356-368).
- **Default when omitted:** the model YAML's `max_tokens`, if set. Otherwise `0` (`core/config/generic_defaults.go` lines 81-83). The backend maps `0` to `n_predict = -1`, which means unlimited (`grpc-server.cpp` line 241). Generation then runs until EOS, a stop word or a full window. Context shift is off by default (`grpc-server.cpp` line 541), so the effective cap is `window − prompt`.
- Ollama `options.num_predict` maps to the same field (`endpoints/ollama/helpers.go` lines 48-50).
- Anthropic `/v1/messages` **requires** `max_tokens > 0`: `400 invalid_request_error "max_tokens is required and must be greater than 0"` (`endpoints/anthropic/messages.go` line 47).

### What the window counts

Prompt plus generated tokens share the slot's KV. The up-front check counts the prompt only. Generation stops when `prompt + generated + 1 >= n_ctx` (`server-context.cpp` lines 1885-1892).

## Enforcement

`llama-cpp` backend, default settings:
- **Rejected up front if the prompt alone is too big.** The check is `slot.task->n_tokens() >= slot.n_ctx` → `send_error("request (%d tokens) exceeds the available context size (%d tokens), try increasing it", ERROR_TYPE_EXCEED_CONTEXT_SIZE)` (`tools/server/server-context.cpp` lines 3206-3214). `max_tokens` is not added to the check.
  - Inputs that cannot be split, such as embeddings, take a different branch: `"input (%d tokens) is larger than the max context size (%d tokens). skipping"` (lines 3196-3204).
  - Only the `message` string crosses gRPC. LocalAI returns `grpc::Status(INTERNAL, error_json.value("message", …))` from PredictStream (`grpc-server.cpp` lines 2182-2188) and from Predict (lines 2770-2776). The upstream `n_prompt_tokens`/`n_ctx` fields (`server-task.cpp` lines 1503-1508) and the `exceed_context_size_error` type (`server-common.cpp` lines 68-69) are **lost**. Lulu can only parse the two numbers out of the message text.
- **Window fills during generation:** `ctx_shift` defaults to `false` (`grpc-server.cpp` line 541), so the slot stops with `STOP_TYPE_LIMIT`, `truncated = true` (`server-context.cpp` lines 1885-1892). The prompt is never shifted or truncated silently by llama.cpp. YAML `options: ["context_shift:true"]` would enable shifting (`grpc-server.cpp` lines 642-646).
- **`finish_reason` is decided by LocalAI, not the backend.** It is `"length"` **only** if `max_tokens > 0 && completion_tokens >= max_tokens` (`endpoints/openai/inference.go` `reachedTokenBudget` lines 20-22; used in `chat.go` lines 733-742 for streams and lines 1117-1126 otherwise). A generation cut off by a full window with no `max_tokens` reports **`"stop"`**. The backend's stop type is not propagated: no finish-reason field is read from the gRPC reply in `core/backend/llm.go`.
- **Anthropic route:** `stop_reason` is only ever `end_turn` or `tool_use`, never `max_tokens` (`endpoints/anthropic/messages.go` lines 255-290 and 659-662).
- **Opt-in LocalAI-side compression.** It applies only if the model YAML sets `compression.enabled` (`core/config/model_config.go` lines 182-189; `core/http/middleware/compression.go` lines 31-35). The budget is `context_size − (tools/functions/tool_choice/response_format token count + max_tokens)` (lines 43-70):
  - When messages exceed `trigger_at_ratio` (default 0.75) of that budget, the **older turns are replaced by a `"[COMPRESSED: …]"` system summary**, which is a silent rewrite of history (`core/services/compression/service.go` lines 77-137).
  - If the request still does not fit, LocalAI rejects it with **413** (`compression.go` lines 72-73).
  - This is off by default.

## Token counting

**`POST /v1/tokenize`** (`core/http/routes/localai.go` lines 443-447; `core/http/endpoints/localai/tokenize.go` lines 18-35).
- Request: `{"model":"<id>","content":"<text>"}` (`core/schema/tokenize.go` lines 3-6).
- Response: `{"tokens":[<int32>…]}` (lines 8-10). The count is `len(tokens)`.
- **Raw text only.** `ModelTokenize` puts the string in `PredictOptions.Prompt` and nothing else (`core/backend/tokenize.go` lines 39-40). The llama.cpp backend tokenizes `body["prompt"]` with `add_special = false` by default (`grpc-server.cpp` `TokenizeString` lines 3553-3578).
  - No chat template, no BOS, no tools.
  - To count a whole chat request, lulu must render or approximate the template itself.
- Calling it **loads the model** if needed (`tokenize.go` line 33).
- Behaviour on other backends is backend-specific and was not read.
- `POST /v1/detokenize` is the inverse.

**Usage as calibration.** Chat responses carry `usage.prompt_tokens` taken from the backend's own count of the rendered prompt (`core/backend/llm.go` lines 253-254 and 314-318; `grpc-server.cpp` lines 2217-2221). Streams emit it in a trailer chunk only if `stream_options.include_usage` is true (`chat.go` lines 772-781).

There is no Anthropic `count_tokens` endpoint.

## Error bodies

The default OpenAI-route error envelope comes from the global Echo handler (`core/http/app.go` lines 200-230, `schema.APIError` in `core/schema/openai.go` lines 11-20):
- Shape: `{"error":{"code":<http status int>,"message":"<err.Error()>","type":""}}`.
- `type` is always present and empty. `code` is the numeric HTTP status.
- If the server runs with `OpaqueErrors`, the body is empty and only the status is sent (lines 231-246).

A gRPC error string is `rpc error: code = <Code> desc = <msg>` (grpc-go v1.80.0 `internal/status/status.go` line 202). An `echo.HTTPError` string is `code=<n>, message=<msg>` (echo v4.15.1 `echo.go` lines 904-909).

### (a) Over the window

- **Non-streaming `/v1/chat/completions`, HTTP 500.** The error is passed through unchanged from `inferenceModel.Predict` (`core/backend/llm.go` lines 111-113 → `ComputeChoices` → handler):
  ```json
  {"error":{"code":500,"message":"rpc error: code = Internal desc = request (9413 tokens) exceeds the available context size (8192 tokens), try increasing it","type":""}}
  ```
  The generic classifier matches it on "exceeds the available context".
- **Streaming, HTTP 200 SSE.** The role chunk is only sent with the first token (`chat_stream_workers.go` lines 191-199), so the stream holds just:
  ```
  data: {"error":{"code":"server_error","message":"rpc error: code = Internal desc = request (9413 tokens) exceeds the available context size (8192 tokens), try increasing it","type":"server_error"}}

  data: [DONE]
  ```
  This comes from `chat.go` lines 605-625. In this event `code` is the string `"server_error"`, not a number.
- **Anthropic `/v1/messages`, non-streaming, HTTP 500:** `{"type":"error","error":{"type":"api_error","message":"model inference failed: rpc error: code = Internal desc = request (…) exceeds the available context size (…), try increasing it"}}` (`messages.go` lines 175-176, 843-852). Streaming sends `event: error` with the same `error` object (lines 482-490, `sendAnthropicSSE` lines 834-841).
- **Opt-in compression overflow, HTTP 413:** `{"error":{"code":413,"message":"code=413, message=compressed request (8120 tokens) exceeds context size (7168)","type":""}}` (`compression.go` lines 72-73; `service.go` lines 45-47).
  - Lulu's overflow patterns probably **miss** this message. It says "exceeds context size", with the verb *before* "context size" and no "the maximum"/"the available". Whether lulu's regex is order-sensitive was not checked here.
  - Inside an MCP stream iteration the same failure is sent as SSE `data: {"error":{"message":"…","type":"context_compression_error"}}` (`chat.go` line 515).

### (b) Out of memory / capacity

- **Model load failure (OOM at load), non-streaming, HTTP 500.** The chain is:
  - `loader.go` line 576: `"failed to load model with internal loader: %s"`;
  - `initializers.go` line 193: `"could not load model: %w"`;
  - backend `LoadModel`: `"Failed to load model: <path>. Error: <every GGML_LOG_LEVEL_ERROR line during load, joined with '; '>"` (`grpc-server.cpp` lines 1578-1643). When nothing was captured it reads `". Model file may not exist or be invalid."`.

  A CUDA OOM therefore contains `cudaMalloc failed: out of memory` (llama.cpp `ggml/src/ggml-cuda/ggml-cuda.cu` line 893), which the generic OOM classifier matches. Example: see `error-oom.json`. Two other failures may carry no "out of memory" text at all, so the generic OOM classifier would miss them:
  - a KV-cache allocation failure: `llama_init_from_model: failed to initialize the context: failed to allocate buffer for kv cache` (`src/llama-context.cpp` line 3763, `src/llama-kv-cache.cpp` line 288);
  - a Metal OOM: `error: failed to allocate buffer, size = … MiB` (`ggml/src/ggml-metal/ggml-metal-device.m` line 2140).

  Auto-detected backends wrap it differently: `"could not load model - all backends returned error: …"` (`initializers.go` line 554).
- **Backend process died before ready** (for example killed by the OS), HTTP 500: `"grpc service not ready: backend process exited with code <c>: <last stderr line>"` (`initializers.go` lines 210-231).
- **After a failed load:** for the cooldown window, further requests get **503** with a `Retry-After` header and `{"error":{"code":503,"message":"model \"<id>\" load is in cooldown after a recent failure; retry after 8s","type":""}}` (`pkg/model/loader.go` lines 132-140 and 536; `app.go` lines 69-80).
- **Capacity / admission, HTTP 503 + `Retry-After`.** Neither of these is OOM; both are "busy, retry":
  - per-model `limits.max_concurrent`: `{"error":{"type":"admission_rejected","message":"model \"<id>\" is at capacity (max_concurrent=N); retry after 1s"}}` (`core/http/middleware/admission.go` lines 36-48);
  - global backend slots: `"backend inference capacity reached (max_concurrent=N); retry after …"` in the standard envelope (`core/backend/global_admission.go` lines 21-22, `app.go` lines 82-89).
- **Still cold-loading** (distributed mode): **503** `{"error":{"code":"model_loading","message":…,"type":"model_loading"},"loading":{…}}` (`app.go` lines 99-119).
- **Streaming:** every one of these that happens after the SSE headers were set (load failures happen inside the stream worker) arrives as the `server_error` SSE event above, with HTTP 200.

## Request quirks

- `max_completion_tokens` is accepted and preferred over `max_tokens` (`middleware/request.go` lines 356-368). **Always send one**: without it, a full window is reported as `finish_reason: "stop"` (see Enforcement).
- `tool_choice`: accepts `"auto"`, `"none"`, `"required"`, `{"type":"function","function":{"name":…}}`, the legacy `{"type":"function","name":…}` and a double-encoded JSON string (`request.go` lines 398-450). `"none"` disables tools. `"required"` forces function mode.
- `strict` on a function is parsed into `functions.Function.Strict` (`pkg/functions/functions.go` lines 14-19). Whether it changes grammar generation was not traced.
- `grammar` (a GBNF string) and `grammar_json_functions` are LocalAI extras (`core/schema/openai.go` `OpenAIRequest`). When the model uses `use_tokenizer_template`, LocalAI suppresses its own grammar (`NoGrammar = true`, `model_config.go` `SetDefaults`). The backend's native tool parser then owns tool calls.
- `stream_options.include_usage` is honoured. It adds a trailer chunk `{"choices":[],"usage":…}` before `[DONE]` (`chat.go` lines 766-781). The final `finish_reason` chunk itself carries no usage.
- `reasoning_effort` (`none|minimal|low|medium|high`) is accepted and mapped onto the template's `enable_thinking` / `reasoning_effort` kwargs. `"none"` disables thinking (`request.go` lines 339-346). Request `metadata` (a string map) is forwarded as chat-template kwargs (lines 348-352).
- There is no request-body knob for the context size on the OpenAI or Anthropic routes. The context size is fixed per load in the model YAML. Ollama `options.num_ctx` can only *lower* the configured value, and it is clamped to int32 (`endpoints/ollama/helpers.go` lines 60-82). Whether a lower `num_ctx` reaches an already-loaded backend was not established; the model cache is keyed by model id (`pkg/model/initializers.go` `Load`).
- If auth is enabled, every route except the public list (`core/http/auth/public_routes.go`) needs the API key. Config endpoints (`/api/models/config-json`, `/system`, `/metrics`) also need the admin role.

## Open for the live check

1. Does `POST /api/show` return `general.context_length` for a GGUF model whose YAML sets no `context_size`, meaning the guessed value is stored in the loader's config at startup? Or is it absent until first load?
2. Does the guessed `context_size` survive in `/api/models/config-json/<name>` the same way?
3. The exact non-streaming overflow body on a real `llama-cpp` model: confirm `"rpc error: code = Internal desc = request (N tokens) exceeds the available context size (M tokens), try increasing it"` and HTTP 500.
4. With `max_tokens` omitted and a full window, confirm `finish_reason: "stop"`. With `max_tokens` set and a full window before reaching it, confirm it is also `"stop"`.
5. On Apple Silicon (Metal), what does a too-large `context_size` load failure body say? Does it contain any of lulu's OOM keywords?
6. `GET /version` on the official Docker images: is it `"v4.10.0 (<sha>)"` or something else (Dockerfile build args)?
7. Does a `Server` response header exist?
8. What do the non-llama.cpp LLM backends (vllm, sglang, transformers, mlx, ik-llama-cpp, turboquant, vllm-cpp) return on overflow, and does `context_size` mean anything to them?
9. Is `strict: true` on a tool enforced (grammar), or only parsed?
10. Does `/v1/tokenize` on a `use_tokenizer_template` model ever apply the template, or a BOS? The source says no.
11. Does Ollama `options.num_ctx` below the configured size change anything for an already-loaded model?

## Draft fixtures

All are in `fixtures/localai/`, and each has a `.provenance` sidecar.
- `models.json`: `GET /v1/models`. Source: `core/http/endpoints/openai/list.go@v4.10.0` + `core/schema/openai.go@v4.10.0`.
- `api-show.request.json`, `api-show.json`: `POST /api/show`, the limits endpoint, with `model_info["general.context_length"]` = 8192. Source: `core/http/endpoints/ollama/models.go@v4.10.0` + `capabilities.go` + `core/schema/ollama.go`.
- `api-tags.json`: `GET /api/tags`, the Ollama emulation lulu's probe hits, with no context field. Source: `core/http/endpoints/ollama/models.go@v4.10.0`.
- `count.request.json`, `count.json`: `POST /v1/tokenize` (raw text). Source: `core/schema/tokenize.go@v4.10.0` + `core/backend/tokenize.go`. The token ids are illustrative.
- `version.json`: `GET /version`. Source: `core/http/routes/localai.go@v4.10.0` + `internal/version.go` + `Makefile`.
- `error-overflow.json`: HTTP 500, non-streaming chat over the window. Source: `core/http/app.go@v4.10.0` + `grpc-server.cpp@v4.10.0` + llama.cpp `server-context.cpp@38a5b42d`.
- `error-overflow.sse.txt`: HTTP 200 SSE error event for the same case. Source: `core/http/endpoints/openai/chat.go@v4.10.0`.
- `error-overflow-anthropic.json`: HTTP 500 on `/v1/messages`. Source: `core/http/endpoints/anthropic/messages.go@v4.10.0`.
- `error-overflow-compression.json`: HTTP 413, opt-in compression overflow. Source: `core/http/middleware/compression.go@v4.10.0` + `core/services/compression/service.go`.
- `error-oom.json`: HTTP 500, model load failure with a CUDA OOM. Source: `pkg/model/loader.go@v4.10.0` + `pkg/model/initializers.go` + `grpc-server.cpp` + llama.cpp `ggml-cuda.cu`/`llama-context.cpp`/`llama-kv-cache.cpp@38a5b42d`.
- `error-load-cooldown.json`: HTTP 503 + `Retry-After` after a failed load. Source: `pkg/model/loader.go@v4.10.0` + `core/http/app.go`.
