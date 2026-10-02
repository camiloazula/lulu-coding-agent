# SGLang

Release read: v0.5.21 (published 2026-10-02, latest non-prerelease per `api.github.com/repos/sgl-project/sglang/releases/latest`)  ·  Repo: https://github.com/sgl-project/sglang  ·  Docs: https://docs.sglang.io/docs/basic_usage/native_api

All paths below are under `python/sglang/srt/` at tag `v0.5.21` (`raw.githubusercontent.com/sgl-project/sglang/v0.5.21/python/sglang/srt/<path>`).

## Protocols served
- **OpenAI Chat Completions** `POST /v1/chat/completions` (`entrypoints/http_server.py:1777-1784`), plus `/v1/completions`, `/v1/responses`, `/v1/embeddings`.
- **Anthropic Messages** `POST /v1/messages` and **`POST /v1/messages/count_tokens`** (`entrypoints/http_server.py:2062-2082`; handlers in `entrypoints/anthropic/serving.py`). Messages are converted to a chat-completion request and run through the OpenAI handler (`anthropic/serving.py:740-787`).
- **Ollama-compatible** `POST /api/chat`, `POST /api/generate`, `GET /api/tags`, `POST /api/show` (paths overridable by `SGLANG_OLLAMA_*_ROUTE` env vars) (`http_server.py:2016-2059`).
- **Native**: `/generate`, `GET /model_info` (+ deprecated `/get_model_info`), `GET /server_info` (+ deprecated `/get_server_info`), `POST /tokenize` = `POST /v1/tokenize`, `POST /detokenize` = `POST /v1/detokenize`, `GET /health`, `/health_generate`, `/ready`, `/ping` (`http_server.py:692-875, 1811-1844, 2095`). No `/version` route; the version is inside `/server_info`.

## How to recognise it
1. `GET /` (and `HEAD /`) returns the JSON string `"SGLang is running"` (`http_server.py:2027-2033`). Caveat: if `SGLANG_OLLAMA_ROOT_ROUTE` is set, that route returns `"Ollama is running"` instead and `/` is not registered (`:2018-2025`).
2. `GET /v1/models` items have `"owned_by": "sglang"` and a `max_model_len` integer (`ModelCard`, `entrypoints/openai/protocol.py:81-90`; built in `http_server.py:1898-1927`). Unlike vLLM there is no `permission` array.
3. `GET /server_info` has `"frontend": "python"` and `"version"` plus `max_total_num_tokens` / `max_req_input_len` (`http_server.py:841-874`; `managers/scheduler.py:1827-1840`).
4. Error bodies are **flat** OpenAI-ish objects with `"object": "error"` at the top (`ErrorResponse`, `protocol.py:100-105`), not wrapped in `{"error": …}` (except in SSE, see below).
5. **Ollama trap**: SGLang answers `/api/tags` and `/api/show` like Ollama. Distinguish by `details.format == "sglang"` and the digest `"sha256:sglang000…"` (`entrypoints/ollama/serving.py:289-349`). Probe `/v1/models` (`owned_by`) or `/` before trusting an Ollama detection.
6. `Server` header: plain uvicorn (`http_server.py:2705-2820`, no `server_header` argument), so uvicorn's default `server: uvicorn`. Weak signal, shared with vLLM.

## Limits
- **Enforced window (per server, one model)**: `GET /v1/models` → `data[0].max_model_len` = `tokenizer_manager.model_config.context_len` (`http_server.py:1905-1911`); same on `GET /v1/models/{model}` (`:1930-1952`). LoRA items carry `max_model_len: null` and a `parent` (`:1914-1925`). `context_len` = `--context-length` if set, else derived from the HF config (`configs/model_config.py:1109-1141` `_derive_context_length`). A value above the derived one is rejected unless `SGLANG_ALLOW_OVERWRITE_LONGER_CONTEXT_LEN=1` (`:1113-1133`).
- **Tighter scheduler limit (KV pool)**: the scheduler also enforces `max_req_input_len = min(context_len − 1, kv_capacity − 1) − 5` (`managers/tp_worker.py:538-557` `get_worker_info`), and caps output with `max_req_len = min(context_len − 1, kv_capacity − 1)` (`managers/scheduler.py:2515-2538`). When the KV pool holds fewer tokens than `context_len`, the real window is smaller than `/v1/models` says. The value is exposed only in `GET /server_info` → top-level `max_req_input_len` and `max_total_num_tokens` (`http_server.py:860-866` spreads `scheduler_info`; `scheduler.py:1833-1838`). Lulu should take `min(max_model_len, max_req_input_len + 1)` as the usable prompt bound when `/server_info` answers.
- **Training maximum**: not exposed directly. `--context-length` is reported raw in `/server_info` (resolved server args, `server_args.py:260-266`; field `arg_groups/fields/model.py:102-109`, `null` when unset). Do not use it as the window.
- **`/tokenize` `max_model_len` is NOT the window**: it is `tokenizer.model_max_length` (from `tokenizer_config.json`), falling back to `context_len` only when that number does not fit in 64 bits (`entrypoints/openai/serving_tokenize.py:46-52`). Many tokenizers report a value larger than the served context. Lulu must ignore it for limits.
- **Ollama `/api/show`** reports `context_len` as `model_info["<family>.context_length"]` and `parameters: "num_ctx <n>"` (`ollama/serving.py:322-347`) — same number as `/v1/models`.
- **Input limit**: prompt must be `< context_len` (tokenizer manager, `managers/tokenizer_manager.py:1290-1304`) **and** `< max_req_input_len` (scheduler, `managers/utils.py:245-273`, called at `scheduler.py:3032-3041`). With a big KV pool the second is `context_len − 6`.
- **Output cap and default**: `max_new_tokens = max_completion_tokens or max_tokens` (`protocol.py:1132`); both default to `None` (`:862-871`). With none sent, the scheduler sets `max_new_tokens = min(2^30, max_req_len − input_len − 1)`, further capped by `SGLANG_MAX_NEW_TOKENS_LIMIT` and by KV memory (`scheduler.py:2515-2558`). So the default is "fill the window" (≈ `context_len − input − 2`).
- **What the window counts**: prompt + generated (total check `tokenizer_manager.py:1306-1331`; scheduler cap `scheduler.py:2531-2538`). Hitting `max_new_tokens` ends with `finish_reason` type `"length"` (`managers/schedule_batch.py:306-315`).

## Enforcement
- **Prompt alone ≥ `context_len`** → rejected (`tokenizer_manager.py:1291-1304`), or with `--allow-auto-truncate` the prompt is **silently cut to the first `context_len` tokens** (keeps the head, drops the tail: `del input_ids[_max_req_len:]`, `:1292-1299`). The flag defaults to false (`arg_groups/fields/serving.py:247-250`).
- **Prompt + `max_new_tokens` > `context_len`** → rejected (`:1306-1331`), or with `--allow-auto-truncate` `max_new_tokens` is lowered to fit (`:1313-1321`). `validate_total_tokens` is hard-wired `True` (`:556`). `num_reserved_tokens` (non-zero only for EAGLE speculative decoding) is added to the input count first (`:1287-1288`; `managers/utils.py:463-479`).
- **Prompt ≥ `max_req_input_len`** (KV-limited) → aborted in the scheduler with status 400 (`managers/utils.py:258-273`; `schedule_batch.py:2130-2149` default `status_code=BAD_REQUEST`), or truncated with `--allow-auto-truncate`.
- **Prompt does not fit KV memory at all** → abort 400 "Request prompt exceeds the KV memory budget: input_len=N." (`scheduler.py:2552-2556`).
- Streaming: tokenizer-manager rejections surface before HTTP 200 because the handler awaits the first chunk (`entrypoints/openai/serving_chat.py:1886-1894`), so they are a normal 400 JSON. Scheduler aborts arrive later, as an SSE error event inside a 200 stream (`serving_chat.py:2023-2042`).
- **KV cache full during decode**: requests are *retracted* (KV freed, put back in the queue) and resumed later — no error to the client (`scheduler.py:4200-4237`; `schedule_batch.py:3297-3335`). Errors only when retraction cannot help: the last request still does not fit → 500 "Out of memory even after retracting all other requests in the decode batch. Aborting the last request." (`schedule_batch.py:3354-3366`); disaggregated decode without KV backup → 503 "Retracted under decode memory pressure without a KV backup. Retry later." (`:3337-3348`); beam groups → 500 (`:3314-3324`).
- **Queue full** (only with `--max-queued-requests`): 503 "The request queue is full." (`scheduler.py:3333-3377`).

## Token counting
- **`POST /tokenize`** (alias `/v1/tokenize`) (`http_server.py:1811-1826`; `protocol.py:1631-1673`; `serving_tokenize.py:39-120`):
  - Chat form, whole request with template: `{"model", "messages", "tools", "tool_choice", "reasoning_effort", "chat_template_kwargs", "continue_final_message"}` plus any extra chat fields (`extra="allow"`, forwarded into a `ChatCompletionRequest`, `protocol.py:1657-1665`). Rendered by the chat handler's `_process_messages` (`serving_tokenize.py:92-120`).
  - Raw text: `{"model", "prompt": str | [str], "add_special_tokens": true}`. Exactly one of `prompt` / `messages` (`protocol.py:1651-1655`).
  - Response: `{"tokens": [int], "count": int, "max_model_len": int}` (lists for a list prompt) — `max_model_len` here is the tokenizer's, see Limits.
  - No length check: counts prompts larger than the window.
- **`POST /detokenize`**: `{"model", "tokens", "skip_special_tokens": true}` → `{"text": str | [str]}` (`protocol.py:1676-1690`).
- **`POST /v1/messages/count_tokens`** (Anthropic): request `{"model", "messages", "system", "thinking", "tool_choice", "tools"}` → `{"input_tokens": int}` (`anthropic/protocol.py:340-357`; `anthropic/serving.py:1415-1476`). Renders the chat template; no window check.

## Error bodies
OpenAI routes: `create_error_response` → `ORJSONResponse({"object":"error","message","type","param","code"}, status)` (`entrypoints/openai/serving_base.py:195-211`). `ValueError` from validation is caught in the chat handler and returned with `type: "BadRequestError"`, 400 (`serving_chat.py:2244-2250`, `:1891-1894`). `HTTPException` (5xx aborts) becomes `type: str(status_code)` e.g. `"500"` (`serving_base.py:109-112`). SSE errors: `data: {"error": {<same flat object>}}` with `type` = HTTPStatus *name* (e.g. `"BAD_REQUEST"`) (`serving_base.py:213-227`; `serving_chat.py:2031-2040`).

(a) **Over the window** (HTTP 400):
- Prompt alone (`tokenizer_manager.py:1301-1304`):
  ```json
  {"object":"error","message":"The input (41012 tokens) is longer than the model's context length (40960 tokens).","type":"BadRequestError","param":null,"code":400}
  ```
- Prompt + `max_tokens` (`tokenizer_manager.py:1323-1331`):
  ```json
  {"object":"error","message":"Requested token count exceeds the model's maximum context length of 40960 tokens. You requested a total of 42096 tokens: 38000 tokens from the input messages and 4096 tokens for the completion. Please reduce the number of tokens in the input messages or the completion to fit within the limit.","type":"BadRequestError","param":null,"code":400}
  ```
- KV-limited scheduler bound (`managers/utils.py:268-273`), non-stream: same envelope, message `"Input length (40958 tokens) exceeds the maximum allowed length (40954 tokens). Use a shorter input or enable --allow-auto-truncate."`; stream: `data: {"error": {"object":"error","message":"Input length …","type":"BAD_REQUEST","param":null,"code":400}}` in a 200 response.
- Anthropic route: `{"type":"error","error":{"type":"BadRequestError","message":"…"}}` with HTTP 400 — the upstream 4xx `type` overrides the Anthropic enum (`anthropic/serving.py:1336-1383`, `:1367-1372`). Messages over 500 chars are cut with "…" (`:161-181`).
- Matcher keywords: `context length` (both tokenizer messages) and `maximum allowed length` (scheduler).

(b) **Out of memory / capacity**:
- Last request cannot fit even after retraction, non-stream (HTTPException path, `tokenizer_manager.py:1808-1826` → `serving_base.py:109-112`):
  ```json
  {"object":"error","message":"Out of memory even after retracting all other requests in the decode batch. Aborting the last request.","type":"500","param":null,"code":500}
  ```
  Stream: `data: {"error": {"object":"error","message":"Out of memory even after …","type":"INTERNAL_SERVER_ERROR","param":null,"code":500}}`.
- Queue full: `{"object":"error","message":"The request queue is full.","type":"503","param":null,"code":503}` (HTTP 503).
- Ordinary KV pressure: no error, retraction + requeue.
- Anthropic route maps 5xx to `api_error` / `overloaded_error` (503) with message forced to `"Internal server error"` (`anthropic/serving.py:74-85, 161-170`).

## Request quirks
- `tool_choice` default is `"auto"` even with no tools (`protocol.py:883-885`). `"required"` or a named tool with no tools → 400 "Tools cannot be empty if tool choice is set to required." / "…to a specific tool." (`serving_chat.py:1044-1053`). Tool calls are parsed only when the server runs with `--tool-call-parser` (`serving_chat.py:281, 1335-1358`); `/model_info` reports `tool_call_parser` and `reasoning_parser` (`http_server.py:806-811`), so lulu can check before sending tools.
- `strict` on a function is accepted (`Function.strict: bool = False`, `protocol.py:769-776`).
- `stream_options.include_usage` honoured; `--stream-response-default-include-usage` forces usage on (`entrypoints/openai/utils.py:250-264`; `arg_groups/fields/serving.py:263-266`).
- `max_completion_tokens` preferred; `max_tokens` deprecated but accepted (`protocol.py:862-871`).
- Reasoning: `reasoning_effort` (strings none…max or a float 0–0.99; `"none"` sets `enable_thinking=false`) (`protocol.py:899-911`), `separate_reasoning`, `stream_reasoning` (`:938-939`); split only when `--reasoning-parser` is set.
- No per-request window knob; window fixed at launch (`--context-length`). `--allow-auto-truncate` changes overflow from error to silent head-keeping truncation — lulu cannot see that from the API except via `/server_info` → `allow_auto_truncate` (open: exact key placement).
- `model` accepts `base-model:adapter` for LoRA (`serving_base.py:39-52`).
- In-tree Rust server exists (`rust_server/`, referenced by `managers/utils.py:468-470`); `/server_info.frontend` distinguishes it. Not read.

## Open for the live check
- Exact JSON layout of `GET /server_info` (flat keys like `context_length`, `allow_auto_truncate`, or nested by arg group?) — `resolved_dict` "expanding nested records" (`server_args.py:260-266`) leaves this unclear.
- Is `max_req_input_len` in `/server_info` the per-DP-rank-0 value and stable after startup?
- Does `GET /` return the JSON-quoted string `"SGLang is running"` (FastAPI default) — yes by default, confirm content-type.
- Streaming overflow from the scheduler: confirm the first SSE event is the error (HTTP 200), and whether any chunk sits between it and `data: [DONE]` (`serving_chat.py:2041-2236`; the fixture assumes none).
- Typical gap between `/tokenize` `max_model_len` (tokenizer) and `/v1/models` `max_model_len` on a real model.
- Real `Server` header.

## Draft fixtures
- `fixtures/sglang/models.json` — source: `entrypoints/openai/protocol.py:81-97` + `entrypoints/http_server.py:1898-1927` @v0.5.21
- `fixtures/sglang/model-info.json` — source: `entrypoints/http_server.py:790-828` @v0.5.21
- `fixtures/sglang/tokenize.json` — source: `entrypoints/openai/protocol.py:1668-1673` + `serving_tokenize.py:46-81` @v0.5.21
- `fixtures/sglang/count-anthropic.json` (Anthropic count_tokens) — source: `entrypoints/anthropic/protocol.py:354-357` @v0.5.21
- `fixtures/sglang/error-overflow.json` (prompt + max_tokens) — source: `managers/tokenizer_manager.py:1323-1331` + `serving_base.py:195-211` @v0.5.21
- `fixtures/sglang/error-overflow-prompt.json` (prompt alone) — source: `managers/tokenizer_manager.py:1301-1304` @v0.5.21
- `fixtures/sglang/error-overflow-scheduler.sse` (KV-limited, streaming) — source: `managers/utils.py:268-273` + `serving_chat.py:2031-2040` + `serving_base.py:213-227` @v0.5.21
- `fixtures/sglang/error-overflow-anthropic.json` — source: `entrypoints/anthropic/serving.py:1336-1413` @v0.5.21
- `fixtures/sglang/error-oom.json` — source: `managers/schedule_batch.py:3354-3366` + `tokenizer_manager.py:1808-1826` + `serving_base.py:109-112` @v0.5.21
- `fixtures/sglang/error-busy.json` — source: `managers/scheduler.py:3333-3377` @v0.5.21
- `fixtures/sglang/ollama-show.json` — source: `entrypoints/ollama/serving.py:310-349` @v0.5.21 (for the Ollama-impersonation trap)
