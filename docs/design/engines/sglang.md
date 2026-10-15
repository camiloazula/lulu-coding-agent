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

## Measured (live, 2026-10-14, #224)

Run against one local SGLang server: the **Metal fork** (`SGLANG_USE_MLX=1`, version
`0.0.0.dev1+gb2cb24995.d20261008`, not the v0.5.21 the spec above was read from) on an
Apple Silicon laptop, serving one model, `ornith-1.5-35B-A3B` (Qwen3.5-MoE, MLX 4-bit)
from a local overlay path. Launched with `--context-length 32768 --reasoning-parser qwen3
--tool-call-parser qwen3_coder --enable-cache-report --disable-radix-cache`. Through
`lulu engine check --efforts --record` in a throwaway `--home`, plus curl probes
(`history`, `thinking`, Messages) against the same server. Fixtures:
`sdk/providers/tests/fixtures/engines/sglang/`, provenance `live`, except `error-oom.json`
and `error-busy.json`, which stay `source` (not reproducible on purpose). **One model,
one server build.** The window, overflow, count and stop-at-window facts are the server's
own checks (`tokenizer_manager`, the scheduler), the same for every model this build serves (the spec was read from v0.5.21; this run was a Metal-fork dev build, so v0.5.21 CUDA is not confirmed), and
are recorded as measured. The thinking rows depend on the chat template and stay
documented until a second model confirms them.

| Fact | Result | How it was measured |
|---|---|---|
| Recognition | `GET /` → the JSON string `"SGLang is running"`, `content-type: application/json`, `server: uvicorn` | `root.json` (curl -i). `/v1/models` → `owned_by: "sglang"`, `max_model_len`. The Ollama emulation answers too: `/api/tags` digest `sha256:sglang000…`, `details.format: "sglang"` (`ollama-tags.json`, `ollama-show.json`). |
| Window | **32,768** = `--context-length` on `/v1/models` `max_model_len` | `models.json`. `/tokenize` reports `max_model_len` 262,144, the tokenizer's, not the window: the spec's warning holds. |
| `/server_info` | flat, 535 keys; `max_req_input_len` **32,762** = `context_len − 6`; `max_total_num_tokens` 466,981 | `server-info.json`, trimmed to the keys lulu reads (the full answer carries the launch command and internal state). Read twice, identical. With a KV pool far above the window, the scheduler bound is the `− 6` formula, as the spec says. |
| Count | `/tokenize` **13**; `/v1/messages/count_tokens` **13** for the same one-line request | `tokenize.json`, `count-anthropic.json`. `counts_requests` measured true: real requests, both routes. |
| Prompt alone over the window | HTTP 400 `The input (32779 tokens) is longer than the model's context length (32768 tokens).` | `error-overflow-prompt.json`: `engine check`'s 32,769-word probe. |
| Prompt + `max_tokens` over the window | HTTP 400 `Requested token count exceeds the model's maximum context length of 32768 tokens. You requested a total of 37143 tokens: 28951 tokens from the input messages and 8192 tokens for the completion. …` | `error-overflow.json` (Chat Completions) and `error-overflow-anthropic.json` (Messages, same text under `{"type":"error","error":{"type":"BadRequestError"}}`). 18 messages of about 1,600 tokens plus one short, `max_tokens` 8192. `enforcement` measured `RejectsPromptAndReply`, both routes. |
| Scheduler bound, streaming | HTTP **200**; the first SSE event is the error `Input length (32765 tokens) exceeds the maximum allowed length (32762 tokens). Use a shorter input or enable --allow-auto-truncate.` (`type: BAD_REQUEST`), then `data: [DONE]`, nothing between | `error-overflow-scheduler.sse`: a 32,754-word message counted at 32,765 tokens by `/tokenize`, in the band between 32,762 and 32,768, `max_tokens` 1. The draft fixture's shape was right. |
| Stop at the window | `finish_reason: length` at `total_tokens` **32,766** of 32,768 | `chat-stop-at-window.json`: 28,970 prompt tokens, no `max_tokens`, a 5,000-word story asked for. The reply got 3,796 tokens: the scheduler's "fill the window" default. `stops_at_window` was checked on Chat Completions only, so the profile keeps it unknown. |
| Silent cut | not toggled | `allow_auto_truncate: false` on `/server_info`; every overflow was refused. The flag was not switched on, so `silent_cut` stays documented `Configurable`. |
| `cached_tokens` | **not reported** on this config | `prompt_tokens_details: null` in every Chat Completions reply, `--enable-cache-report` set; the radix cache is off (`--disable-radix-cache`, it crashes on this hybrid model under MLX). Messages `usage` has `input_tokens`/`output_tokens` only. Cost stays unknown: this is the launch config, not the engine. |
| `reasoning_tokens` | reported at **`usage.reasoning_tokens`** (top level), 198 on the sweep prompt | `chat-effort-*.json`. The sweep read only `completion_tokens_details.reasoning_tokens` and printed "not reported" until the follow-up PR, which also reads this top-level field (the detailed count wins where both are sent). |
| Tool calls | `tool_calls` key present (`null`) with `--tool-call-parser qwen3_coder` | Not exercised in this run. |
| Prefill speed | not measured | The reply carries no timing. The server log shows decode at 65–80 tokens/s on the sweep prompt. No prefill rate was taken: the over-window probes were refused before prefill, and the stop-at-window run (28,970 prompt tokens) was not timed. |

### Thinking and effort

`lulu engine check --efforts`, one run (the six non-`none` answers were byte-identical; sampling settings were not pinned, so the identity is observed, not guaranteed; a repeat would add little on this build):

| Level | reasoning chars | `usage.reasoning_tokens` | answer chars | time |
|---|---|---|---|---|
| none | 0 | 0 | 221 | 1.3 s |
| minimal, low, medium, high, xhigh, max | 532 each | 198 each | 367 each | 4.2–4.3 s |

- **Off (Chat Completions):** `reasoning_effort: "none"` gave no reasoning; `reasoning_content` is present and empty. SGLang's request validator writes `chat_template_kwargs.enable_thinking: false` for `none` (`protocol.py`, independent of `--reasoning-parser`), and this template then closes the `<think>` block up front. Measured on this model; the profile row stays documented (one model, the template decides).
- **Off (Messages):** `thinking: {type: "disabled"}` → text block only, no thinking (`messages-thinking-disabled.json`). `{type: "enabled", budget_tokens: 1024}` → a thinking block (`messages-thinking-enabled.json`).
- **Effort:** all seven levels accepted, none refused, and the six non-`none` answers identical to the byte. SGLang auto-detected `effort_kwarg=None` for this template at start-up: it has no effort knob, so a level other than `none` is dropped. On this model the effort hint is on/off only. The profile keeps `effort` documented (SGLang honours it where a template takes one); for this model a person should declare no `effort_levels`, or `none` only.
- **Cap:** no working cap, from source. Chat Completions has no field. Messages accepts `budget_tokens` (floor 1,024: `budget_tokens: 64` → 400 `thinking.budget_tokens must be >= 1024`, `error-messages-budget.json`) and does not enforce it: `anthropic/serving.py` logs "accepted for SDK compatibility but the local backend has no equivalent hard-cap knob". `cap` is documented false, from that source.
- **Parsing needs the flag.** Without `--reasoning-parser`, SGLang returns `False` from `_get_reasoning_from_request` for every request: thinking arrives inline in `content` as `…</think>answer` and `reasoning_content` stays empty, so a sweep reads 0 at every level. This is from the source, not a measurement: the first sweep here died with the server, so it says nothing about parsing. The launch script now sets `--reasoning-parser qwen3` (`auto` picks `deepseek-r1` for this template, which toggles the same way).
- **The reading line** said "the reasoning differs between levels with no trend" for six identical answers plus `none`. The follow-up PR keeps the classification (one sample of the lowest level cannot tell a switch from noise) and names the shape in the printed reading.

### Not measured (still documented or unknown)

- Out of memory (`error-oom.json`) and queue full (`error-busy.json`): not provoked.
- `--allow-auto-truncate`: the head-keeping cut, and `/server_info` as the only sign of it.
- `cached_tokens` and prefill speed, on a config with the radix cache on.
- A second model with another chat template, for the thinking rows and the effort answer.
- Everything on a CUDA build of SGLang proper (v0.5.21): this run is the Metal fork.

## Second model (live, 2026-10-15, #224 follow-up)

The thinking and effort rows need a second model with a different chat template before the profile records them. Two were tried on the same server (SGLang Metal fork, same flags as above):

- **NVIDIA Nemotron 3.5 Lightning 30B-A3B (MLX 4-bit): does not load.** SGLang's MLX backend fails at start-up with `No attention attribute in layer type NemotronHBlock`. SGLang has a `nemotron_h` model implementation, but not for this checkpoint's MLX layout. Not a template result; nothing was measured.
- **Qwen3.8 35B-A3B Distill (MLX 4-bit, `qwen3_5_moe`): loads, and its thinking matches ornith.** Same window (32,768), input bound (32,762) and count (13). `reasoning_effort: "none"` gave zero reasoning; `minimal` through `max` gave identical answers (141 reasoning tokens, 394 characters) in one sweep. The fixtures are in `sdk/providers/tests/fixtures/engines/sglang/qwen38-distill/`, marked `live`.

The Distill model's chat template differs from ornith's in one place only: how earlier assistant turns render their thinking (`preserve_thinking` handling). The generation prompt, where the thinking switch sits, is the same. So this run confirms the off switch on different weights, but it is not a different template, and the rule in `docs/design/engines.md` ("a fact that depends on the chat template needs a second model") still is not met. The profile rows stay documented.

## Open for the live check

The spec's questions, with the answers from this run:

- `GET /server_info` layout: **flat** (535 top-level keys; `context_length`, `allow_auto_truncate`, `max_req_input_len` at the top). Answered.
- Is `max_req_input_len` stable after start-up: two reads a minute apart gave 32,762. One rank only; not checked across DP ranks.
- `GET /` returns the JSON-quoted string with `content-type: application/json`. Answered.
- Streaming overflow from the scheduler: HTTP 200, the error is the first event, `[DONE]` follows, nothing between. Answered.
- `/tokenize` `max_model_len` vs `/v1/models`: 262,144 vs 32,768 on this model. Answered.
- `Server` header: `uvicorn`. Answered.

## Fixtures

In `sdk/providers/tests/fixtures/engines/sglang/`, provenance `live` unless said otherwise:

- `root.json` (`GET /`), `models.json`, `server-info.json` (trimmed, see its provenance), `model-info.json`, `tokenize.json`, `count-anthropic.json`.
- `error-overflow-prompt.json` (prompt alone), `error-overflow.json` (prompt + `max_tokens`, Chat Completions), `error-overflow-anthropic.json` (same over Messages), `error-overflow-scheduler.sse` (the KV-limited bound, streaming).
- `chat-stop-at-window.json`, `chat-effort-{none,minimal,low,medium,high,xhigh,max}.json`.
- `messages-thinking-disabled.json`, `messages-thinking-enabled.json`, `error-messages-budget.json`.
- `ollama-show.json`, `ollama-tags.json` (the Ollama emulation).
- `error-oom.json`, `error-busy.json`: `source` drafts, not reproduced.
- `qwen38-distill/`: the effort sweep of the Qwen3.8 35B-A3B Distill model (second model, #224 follow-up), live; not the same template, see "Second model".
