# Jan

Release read: `v0.8.4`, published 2026-07-23 (llama.cpp engine: Jan does not pin one; it downloads the newest `janhq/llama.cpp` release at runtime, which at this date is `b9967`, published 2026-07-22)  ·  Repo: https://github.com/janhq/jan  ·  Docs: https://jan.ai/docs/desktop/api-server , https://jan.ai/docs/desktop/local-engine/llama-cpp , https://jan.ai/docs/desktop/local-engine/mlx

**Recommendation:** Lulu needs a thin Jan adapter. Generic handling alone fails to find a window, and the planned llama.cpp adapter cannot reach `/props` through Jan:
- The desktop API server (`:1337/v1`) is Jan's own Rust proxy. It builds `GET /v1/models` itself, with only `id/object/created/owned_by`, so there is no context field.
- The proxy routes only `/chat/completions`, `/completions`, `/embeddings`, `/messages`, `/messages/count_tokens`, `/models`, `/orchestrations` and the docs pages. Everything else (`/props`, `/tokenize`, `/slots`, `/health`, `/api/*`) gets `404 Not Found`.

What the adapter should do:
- Recognise Jan by `owned_by: "llama.cpp"` / `"mlx"` / `"remote"` with `created: 1`.
- Report the window as **unknown**, and learn it from the `n_ctx` in the first `exceed_context_size_error`. That body passes through from llama.cpp unchanged.
- Count exactly through `POST /v1/messages/count_tokens`. It passes through to llama.cpp for local llama.cpp models.
- Parse error bodies without trusting `Content-Type`, because the proxy drops the upstream headers on errors.
- Classify the router's `"model name=<id> failed to load"` (HTTP 500) as a load failure or possible OOM.

The CLI `jan serve` (`:6767/v1`) is a different case. It is the llama.cpp **router itself**, with no Jan proxy in front, so the llama.cpp adapter covers it. Its `/props` and `/tokenize` need the `model` id (query or body), because it runs in router mode.

**Maintenance:**
- Last release: `v0.8.4`, 2026-07-23. Earlier releases: v0.8.0 2026-05-22, v0.8.1 05-29, v0.8.2 06-01, v0.8.3 06-24 (`gh api repos/janhq/jan/releases`).
- No release in the 10 weeks since v0.8.4, but the project is clearly active: `main` had several commits on 2026-10-02.
- Main is preparing v0.8.5. Commit #9109 says "build 0.8.5 from source with the in-process CUDA + Vulkan engine", and #9110 updates the "pre-release checklist for v0.8.5". The engine layout described here may change in the next release.
- Not archived. No maintenance or deprecation declaration found in the README. The MLX engine is labelled "experimental" in the docs (`docs/src/pages/docs/desktop/local-engine/mlx.mdx@v0.8.4`).

## Protocols served

Two different servers can be "Jan":

**A. Desktop Local API Server (Jan's proxy).** Default `http://127.0.0.1:1337/v1`: host `127.0.0.1`, port `1337`, prefix `/v1` (`web-app/src/hooks/useLocalApiServer.ts@v0.8.4` L58-79; docs https://jan.ai/docs/desktop/api-server). It is a hyper server in `src-tauri/src/core/server/proxy.rs@v0.8.4`, function `proxy_request` (L1286). After the prefix is stripped by `remove_prefix` (`src-tauri/utils/src/path.rs@v0.8.4` L72-85), the routing `match` (L1570-2563) handles exactly these routes:
- `POST /messages` (Anthropic Messages) (L1572-1768).
- `POST /orchestrations` (Jan-specific, server-side MCP tool loop) (L1770-2097).
- `POST /chat/completions`, `POST /completions`, `POST /embeddings` and `POST /messages/count_tokens`. These need `model` in the body (L2099-2340).
- `GET /models`, built by Jan (L2342-2428).
- `GET /openapi.json`, `GET /`, `GET /docs/swagger-ui*.css|js` and `GET /favicon.ico` (L2430-2535).
- Anything else hits the catch-all `_ =>` arm and gets **404 `Not Found`** (L2537-2563).

`remove_prefix` returns the path unchanged when it does not start with the prefix. So un-prefixed paths such as `/chat/completions` also match the same arms (inferred from the code, not documented).

Upstream targets, chosen per request from the body's `model`:
1. A **remote provider** whose configured `models` list contains the id, or whose name is the `provider/` prefix (L2187-2253). Remote providers are also listed in `/v1/models` with `owned_by: "remote"`.
2. An **MLX** session with that `model_id` (macOS only), at `http://127.0.0.1:<port>/v1<path>` (L2260-2291).
3. Otherwise, the single **llama.cpp router** process at `http://127.0.0.1:<random port>/v1<path>` (`router_upstream` L832-843, L2291-2295). That is `llama-server --models-preset router.preset.ini --models-max N --host 127.0.0.1 --port <random>` (`src-tauri/plugins/tauri-plugin-llamacpp/src/router.rs@v0.8.4` `router_args` L114-130; `extensions/llamacpp-extension/src/index.ts@v0.8.4` `startRouter` L678-780, random port L714).

The router port and API key are random and internal (`index.ts` L714-720), so lulu cannot reach llama.cpp's native endpoints behind the desktop proxy.

**B. CLI `jan serve <model>`.** Default `http://127.0.0.1:6767/v1` (`src-tauri/src/bin/jan-cli.rs@v0.8.4` `ServeArgs` L141-190, port default L151). For llama.cpp models it starts the **llama.cpp router directly on that port** (`ensure_router_and_load` L993-1072 calls `llamacpp_router::start_router(..., port, ...)`) and then `POST /models/load`. There is no Jan proxy in front, so every llama.cpp endpoint is served, including `/props`, `/tokenize`, `/v1/messages` and `/v1/messages/count_tokens`. That behaviour belongs to the llama.cpp research file. For MLX models it runs Jan's `mlx-server` on the port (jan-cli.rs L900-925).

**MLX backend (desktop and CLI, macOS 14+ only).** This is Jan's own Swift server, `mlx-server/Sources/MLXServer/Server.swift@v0.8.4` `buildRouter` L43-235. It serves:
- `GET /health`
- `GET /v1/models`, one item with `owned_by: "mlx"`
- `POST /v1/chat/completions`
- `POST /v1/messages`
- `POST /v1/cancel`

There is no tokenize or count route. Docs call it "experimental" (https://jan.ai/docs/desktop/local-engine/mlx).

## How to recognise it

Most to least reliable:
1. **Desktop proxy, `GET /v1/models`.** Every item has `"created": 1` and `owned_by` is `"llama.cpp"` (with a dot), `"mlx"` or `"remote"` (proxy.rs L2342-2390). llama.cpp's own router answers `owned_by: "llamacpp"` (no dot) with a real timestamp (`janhq/llama.cpp tools/server/server-models.cpp@b9967` L1685-1690). `created: 1` together with those `owned_by` values is distinctive. Fixture: `models.json`.
2. **`GET /openapi.json`.** It needs no API key and skips the host check (proxy.rs whitelist L1469-1477). It returns Jan's static spec with `info.title` = `"Jan API Server Endpoints"` and paths `/models`, `/chat/completions`, `/messages`, `/orchestrations` (`src-tauri/static/openapi.json@v0.8.4`; handler L2430-2470). `GET /` returns a Swagger UI HTML page titled "API Docs" (L2472-2508).
3. **Negative probe.** `GET /props` (and `/health`) returns 404 with the plain-text body `Not Found` (catch-all, L2537-2563), while `/v1/models` works. A bare llama.cpp would answer `/props` with JSON.
4. **Headers.**
   - Jan's own responses carry `Access-Control-Allow-Methods: GET, POST, PUT, DELETE, OPTIONS, PATCH` and `Vary: Origin` on every response, including errors (`add_cors_headers_with_host_and_origin` L2932-2960).
   - Successful proxied responses copy the upstream headers except `access-control-*` and `content-length` (L2842-2850). They are therefore likely to carry llama.cpp's `Server: llama.cpp` (`server-http.cpp@b9967` L117) on top of Jan's CORS headers. Unverified, see the live check.
   - Jan's own builder sets no `Server` header.
5. **CLI `jan serve`.** It is indistinguishable from a llama.cpp router (`owned_by: "llamacpp"`, `/v1/models` items with `status`), so treat it as llama.cpp.

## Limits

- **Enforced window (desktop, llama.cpp).** The window is the per-slot `n_ctx` of the model's llama-server child process. **Jan's proxy exposes no endpoint for it.** It is set by Jan's router preset (`extensions/llamacpp-extension/src/preset.ts@v0.8.4` `generatePreset`):
  - Auto-fit is **off** by default. The `fit` setting defaults to `false` (`extensions/llamacpp-extension/settings.json@v0.8.4`, key `fit`), and `migrateFitOff` forces it off for older installs (`index.ts` L434-436, L985-1000).
  - With fit off, `[*] ctx-size` is the global `ctx_size` or **8192** (`DEFAULT_CTX_SIZE`, preset.ts L62, L158-170). A per-model `ctx-size` comes from `model.yml` `ctx_size` (L375-384). That is fed from the per-model "Context Size" setting `ctx_len` (`index.ts` `MODEL_SETTINGS_YAML_MAPPING.ctx_len` L208-215), which defaults to **8192** (`web-app/src/lib/predefined.ts@v0.8.4` L2-13; migration v16 seeds 8192, `web-app/src/hooks/useModelProvider.ts@v0.8.4` L740-757). An explicit `0` means "native" (training length) (preset.ts L158-160).
  - The engine setting "Parallel Sequences" defaults to `1` (settings.json key `parallel`). Jan writes `parallel = 1 + 1` because it reserves one background slot for thread auto-titling (`RESERVED_BACKGROUND_SLOTS`, preset.ts L50-54, L203-207). This happens whenever the "auto generate title" setting is on, and it defaults to on (`index.ts` `readAutoGenerateTitleSetting` L292-303, used at L709).
  - `kv_unified` defaults to `"auto"`, so the flag is omitted (preset.ts L329-334).
  - In llama.cpp b9967, KV is unified only when the slot count is auto (`common/arg.cpp@b9967` `--kv-unified` help: "default: enabled if number of slots is auto"; `tools/server/server.cpp@b9967` L146-150). Without it, `n_ctx_seq = n_ctx / n_seq_max` (`src/llama-context.cpp@b9967` L253-258).
  - **Consequence (needs the live check):** on a default install, each slot, and so each API request, gets about **4096 tokens** (8192 / 2), not 8192. The UI token counter uses the same per-slot number: `getModelProps` reads the router's `/props?model=<id>` → `default_generation_settings.n_ctx` (`index.ts` L869-915).
  - The window applies per loaded model and per slot. It changes only when the preset is regenerated and the model is reloaded (`refreshRouterPreset` L789-845).
- **Enforced window (MLX).** `--ctx-size` is passed to `mlx-server` (`src-tauri/plugins/tauri-plugin-mlx/src/commands.rs@v0.8.4` L92-95; default 4096 in `extensions/mlx-extension/src/index.ts@v0.8.4` L295). But `mlx-server` only **logs** it: `ctxSize` is used nowhere except `log(...)` (`mlx-server/Sources/MLXServer/MLXServerCommand.swift@v0.8.4` L19-20, L36). There is no server-side window check. Jan's UI reports 4096 regardless (`getModelProps` L829-835).
- **Training maximum.** The proxy never exposes it. Jan reads GGUF metadata internally (`read_gguf_metadata`, tauri-plugin-llamacpp `gguf/`). llama.cpp caps the slot window at `n_ctx_train` (`server-context.cpp@b9967` L1253-1257). Behind `jan serve`, the router's `/v1/models` and `/props?model=` expose llama.cpp's fields (see the llama.cpp file).
- **Input limit.** None separate from the window in Jan's code.
- **Output cap.**
  - The proxy does not inject `max_tokens` for llama.cpp. The engine-wide `n_predict` defaults to `-1` (unlimited) and is emitted only when changed (settings.json key `n_predict`; preset.ts L229-236). With `max_tokens` omitted, llama.cpp generates until EOS or until the slot fills (llama.cpp behaviour).
  - For MLX, `max_tokens ?? n_predict` is passed through as given (Server.swift L99); the default when both are absent is not settled.
  - Per-model sampling defaults (temperature, top_k, ...) live in the preset (preset.ts L485-504), not in the request.
- **What the window counts.** It counts prompt plus generated tokens, because it is llama.cpp's slot KV (llama.cpp file). Context shift is **off** by default (`ctx_shift` false, settings.json; preset.ts L306-309 writes `context-shift = true` only when enabled).

## Enforcement

- **llama.cpp (desktop).** Jan does not check sizes. The child llama-server enforces the window, and the proxy relays its answer:
  - Non-2xx responses keep their status and body. Only CORS headers are added, and the upstream `Content-Type` is dropped (proxy.rs L2826-2840).
  - With context shift off (the default), a prompt of at least `n_ctx` tokens is rejected up front with **400 `exceed_context_size_error`** (`server-context.cpp@b9967` L3100-3106). The check is on the prompt alone.
  - Generation that fills the slot ends with `finish_reason: "length"` (llama.cpp behaviour, see the llama.cpp file).
  - With context shift on, the check becomes `input (...) is larger than the max context size (...). skipping` (L3090-3097), and generation shifts instead of stopping.
- **`/v1/messages` errors.** On **any** non-2xx from upstream `/v1/messages`, Jan re-sends the request to upstream `/v1/chat/completions` after `transform_anthropic_to_openai` (proxy.rs L2692-2823; transform L223-300). That transform **drops `max_tokens`** (commented out at L273). If the fallback also fails, the client gets the fallback's status and body. That is llama.cpp's chat-completions error, OpenAI-shaped `{"error":{...}}`, not an Anthropic `{"type":"error"}`. If the fallback succeeds, its response is converted back to Anthropic shape (`transform_and_forward_stream` / `forward_non_streaming`, L3206, L3496). A rejected overflow therefore costs two prompt tokenisations.
- **MLX.** There is no server-side rejection (see Limits). Jan's own UI client turns `finish_reason == "length"` into the message "the request exceeds the available context size." (`extensions/mlx-extension/src/index.ts` L38, L409-412, L481-484). That happens in Jan's chat UI only, not in the API server.

## Token counting

- **Desktop proxy.** `POST /v1/messages/count_tokens` (Anthropic body with `model`) is routed like chat: to the llama.cpp router, to MLX, or to a remote provider (proxy.rs L2099-2340). Before forwarding, the body is only stripped of a Claude Code billing header (L2134). The llama.cpp child answers `{"input_tokens": N}`. It counts the **whole chat request with the chat template applied**: the Anthropic body is converted to OAI, run through `oaicompat_chat_params_parse`, then tokenised (`server-context.cpp@b9967` `handle_count_tokens` L5281-5330). Fixtures: `count.request.json`, `count.json`.
  - For an **MLX** model there is no such route in `mlx-server`, so the call gets the Swift server's 404 (body unverified).
  - llama.cpp's OpenAI-shaped `/v1/chat/completions/input_tokens`, plus `/tokenize`, `/detokenize` and `/apply-template`, are **not routed** by Jan. They return 404 `Not Found`.
- **CLI `jan serve`.** All llama.cpp counting endpoints are available (llama.cpp file). Router mode needs `model` in the body.

## Error bodies

(a) **Over the window (llama.cpp model, desktop proxy).** llama.cpp's body passes through byte-for-byte, with HTTP 400 and **no `Content-Type` header** (proxy.rs L2826-2840). It is built by `server_task_result_error::to_json` (`server-task.cpp@b9967` L1524-1531) and `format_error_response` (`server-common.cpp@b9967` L17-59). Fixture: `error-overflow.json`.
```json
{"error":{"code":400,"message":"request (5210 tokens) exceeds the available context size (4096 tokens), try increasing it","type":"exceed_context_size_error","n_prompt_tokens":5210,"n_ctx":4096}}
```
The same body comes back for `/v1/messages`, through the chat-completions fallback described above.

(b) **Out of memory / model will not load.**
- The router autoloads on request. Jan notes "Router runs with models_autoload=true" (`index.ts` L879), and llama.cpp's `router_validate_model` calls `ensure_model_ready` (`server-models.cpp@b9967` L1497-1517).
- If the child process dies while loading, for example from OOM, `ensure_model_ready` throws `"model name=<id> failed to load"` (L1205-1207). `ex_wrapper` turns that into **500 `server_error`** (`server.cpp@b9967` L54-84), and Jan passes it through unchanged.
- The body contains **no memory wording**, so lulu's OOM phrases will not match. Fixture: `error-oom.json`.
```json
{"error":{"code":500,"message":"model name=janhq/Jan-code-4b-gguf failed to load","type":"server_error"}}
```
- Jan watches the router's stdout and stderr for OOM lines: `ErrorOutOfDeviceMemory`, `ErrorOutOfHostMemory`, or "failed to allocate … buffer of size" (`router.rs` `is_oom_line` L38-46). It reports them to the desktop UI through `on_error` callbacks, not to API clients.
- KV-cache exhaustion or OOM during generation is llama.cpp behaviour (llama.cpp file).
- MLX errors are 400 `{"error":{"message":"<localizedDescription>","type":"invalid_request_error","code":null}}` for any failure (Server.swift L127-142). `type_name` is encoded as `type` (`OpenAITypes.swift@v0.8.4` `ErrorDetail` CodingKeys L333-343); whether a `null` `code` is emitted or omitted is unverified. A mid-stream MLX failure emits the non-SSE line `error: {"message":"..."}` (Server.swift L456-463).

**Errors Jan's proxy builds itself.** All are `text` bodies with no `Content-Type`, plus CORS headers:

| Status | Body | When | Source (proxy.rs) |
|---|---|---|---|
| 404 | `Not Found` | unrouted path (`/props`, `/tokenize`, `/health`, `/api/tags`, `/api/v1/models`, `/api/v0/models`, ...) or any path containing `/configs` | L2537-2563, L1543-1552 |
| 401 | `Invalid or missing authorization token` | API key set; neither `Authorization: Bearer` nor `X-Api-Key` matches | L1514-1541 |
| 403 | `Invalid host header` | `Host` not trusted | L1479-1492 |
| 400 | `Missing host header` | no `Host` header | L1493-1504 |
| 400 | `Request body must contain a 'model' field` | no `model` in body | L2313-2325, L1743-1755 |
| 400 | `Invalid JSON body: <serde error>` | body is not JSON | L2328-2339 |
| 503 | `No models are available` | no MLX match and the llama.cpp router is not running | L2265-2280 |
| 404 | `No running session found for model '<id>'` | `/messages` only, router not running | L1724-1739 |
| 502 | `Proxy request to model failed: <reqwest error>` | upstream unreachable, or the reqwest timeout fired | L2904-2915 |
| 500 | `Internal routing error` / `Internal proxy error` | internal | L2565-2582, L2918-2928 |

Fixtures: `error-unrouted-path.txt`, `error-no-models.txt`, `error-unauthorized.txt`.

An **unknown model id** on a local route is forwarded to the router, because the router is normally up. The router answers **400** `{"error":{"code":400,"message":"model '<id>' not found","type":"invalid_request_error"}}` (`server-models.cpp@b9967` L1503-1505). This differs from the docs' troubleshooting line "404 Not Found: The model ID ... does not match" (https://jan.ai/docs/desktop/api-server).

## Request quirks

- **Auth and host checks.**
  - The API key is optional. The default is empty, so there is no check (`useLocalApiServer.ts` L84; proxy.rs L1514). When a key is set, it is accepted as `Authorization: Bearer <key>` **or** `X-Api-Key: <key>` (L1516-1531).
  - The `Host` header must be `localhost`, `127.0.0.1`, `0.0.0.0` or `host.docker.internal` (any port), or listed in Trusted Hosts (`src-tauri/utils/src/http.rs@v0.8.4` `is_valid_host` L19-70). `[::1]` is **not** in the default list.
  - Binding to `0.0.0.0` trusts all hosts (proxy.rs L3033-3040).
  - CORS only matters for browsers.
- **Timeout.** The reqwest client has a **total** timeout of `proxy_timeout` seconds, default **600** (proxy.rs L3050-3055; `useLocalApiServer.ts` L79). That deadline probably covers the whole streamed body too, so a stream longer than 10 minutes may be cut (see the live check). An autoload of the model counts against the same timeout.
- **Body rewrites (chat/completions).** `normalize_openai_tools_in_chat_body` rewrites tool JSON schemas (L60-200):
  - It adds `type: "string"` to description-only leaves.
  - It adds `properties: {}` to `type: object` without properties.
  - It expands bare-string sub-schemas.
  - It **removes** `format` values `date`, `time` and `date-time`.
  - It **removes** `pattern`s that contain `\d \w \s` (and their capitals).

  Nothing else is changed. There is no `stream_options` injection and no model-id mapping. Local llama.cpp gets no sampling injection (defaults live in the preset). MLX gets the stored sampling defaults for omitted keys (`inject_sampling_defaults`, L2612-2627).
- **`/messages` fallback.** It drops `max_tokens` and anything `convert_messages` does not map (L223-300, L387-600). Requests that llama.cpp's `/v1/messages` rejects get silently retried as chat completions without an output cap.
- **Server-side tool execution.** "Execute Tools on Server" is off by default. When on, non-streaming `/chat/completions` and `/messages` run Jan's MCP orchestration loop instead of a plain proxy, and can return **422** `{"error":"max_turns reached while resolving tool calls","last_response":...}` (L2083-2097; docs "Execute Tools on Server").
- **Routing to a model.**
  - Routing uses the `model` id only. It must be Jan's model id, which is the directory path under `llamacpp/models/` and may contain `/`, for example `janhq/Jan-code-4b-gguf` (preset.ts L96-128).
  - `models_max` defaults to `1` (settings.json key `models_max`). Asking for a different model evicts the loaded one and cold-loads the new one inside the request.
  - The fallback embedder `sentence-transformer-mini` is installed at startup (`index.ts` `bootstrapDefaultEmbedder` L515-540) and **appears in `/v1/models`**. Lulu must not choose it as a chat model.
- **SSE.** Successful streams pass through untouched, chunk by chunk (L2879-2902). The exception is when a remote provider converter is active, which only applies to remote providers (L2860-2876).
- **`jan serve` (CLI).** If `--api-key` is not given, the router gets a random UUID key (`jan-cli.rs` L1024-1029), and the CLI does not print it. Clients then need the user to pass `--api-key`; `jan launch` defaults to `jan` (L79-84). Also, `--ctx-size` / `--fit` are **ignored** for llama.cpp models in `jan serve` (`let _ = (n_gpu_layers, ctx_size, fit, ...)` at L949). The window comes from the desktop-generated `router.preset.ini`.

## Open for the live check

1. On a default desktop install (parallel=1 + reserved slot, `kv_unified` auto, ctx 8192), does an over-4096-token request get `exceed_context_size_error` with `"n_ctx":4096`? That would confirm per-slot halving.
2. Does a successful proxied response carry `Server: llama.cpp`, and does Jan's own `/v1/models` response carry no `Server` header?
3. Does the 600 s reqwest timeout cut a long SSE stream, or a slow cold autoload, with `502 Proxy request to model failed: ...`?
4. What exact body and status come back when a model OOMs during an autoload through the proxy? Expected 500 `failed to load`. And is there an OOM path that produces a different body, such as a child crash mid-request?
5. For a `/v1/messages` overflow, what does the client finally receive (status, body), and how long does the double attempt take?
6. Is MLX's `code: null` emitted or omitted, what is its 404 body for `/v1/messages/count_tokens`, and does an over-long prompt to MLX fail or degrade?
7. Does `GET /props` with no prefix still 404, and do un-prefixed `/chat/completions` calls route like `/v1/chat/completions`?

## Draft fixtures

All under `fixtures/jan/`, each with a `<file>.provenance` beside it:
- `models.json`: desktop proxy `GET /v1/models`. Source: `src-tauri/src/core/server/proxy.rs@v0.8.4` L2342-2428.
- `count.request.json` / `count.json`: `POST /v1/messages/count_tokens` through the proxy. Source: `janhq/llama.cpp tools/server/server-context.cpp@b9967` `handle_count_tokens`; passthrough per proxy.rs@v0.8.4 L2842-2900.
- `error-overflow.json`: 400 `exceed_context_size_error`, relayed. Source: `server-context.cpp@b9967` L3101-3106, `server-task.cpp@b9967` L1524-1531, proxy.rs@v0.8.4 L2826-2840.
- `error-oom.json`: 500 `failed to load` on autoload. Source: `server-models.cpp@b9967` L1178-1210, `server.cpp@b9967` L54-84.
- `error-unrouted-path.txt`: 404 `Not Found` for `/props` and other unrouted paths. Source: proxy.rs@v0.8.4 L2537-2563.
- `error-no-models.txt`: 503. Source: proxy.rs@v0.8.4 L2265-2280.
- `error-unauthorized.txt`: 401. Source: proxy.rs@v0.8.4 L1514-1541.
- No `limits.json`: the desktop proxy has no limits endpoint.
