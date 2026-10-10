# oMLX

Release read: 0.7.0 (tag `v0.7.0`, published 2026-09-30; GitHub's "Latest", no newer stable release exists, only `0.7.0rc1`/`dev` pre-releases before it)  ·  Repo: https://github.com/jundot/omlx  ·  Docs: https://omlx.ai

Source read: the Homebrew install at `/opt/homebrew/Cellar/omlx/0.7.0/libexec/lib/python3.11/site-packages/omlx`. `omlx/server.py` there is byte-identical to `omlx/server.py@v0.7.0` on GitHub (checked with a diff). All paths below are `omlx/<path>@v0.7.0`. A live oMLX 0.7.0 on `http://localhost:8000` was queried read-only (GET `/v1/models`, GET `/v1/models/status`, one POST `/v1/messages/count_tokens` against the model that was already loaded).

## Protocols served
- OpenAI Chat Completions: `POST /v1/chat/completions` (`server.py` `create_chat_completion`, line 3997). OpenAI text completions: `POST /v1/completions` (line 3775). OpenAI Responses: `POST /v1/responses` (line 6996).
- Anthropic Messages: `POST /v1/messages` (`create_anthropic_message`, line 6460) and `POST /v1/messages/count_tokens` (line 6870).
- oMLX's own API: `GET /v1/models/status` (line 3413), `POST /v1/models/{id}/load` and `/unload` (lines 3479, 3463), `GET /health` (line 2895), `GET /api/status` (line 2945). Also embeddings, rerank, audio and an admin UI under `/admin`.

## How to recognise it
1. `GET /v1/models`: every item has `"owned_by": "omlx"` and a `max_model_len` field (`api/openai_models.py` `ModelInfo`, lines 523-533; set in `server.py` `list_models`, lines 3370-3398). Live: `fixtures/omlx/models.json`.
2. `GET /v1/models/status` answers with a top-level `final_ceiling`, `current_model_memory`, `model_count`, `loaded_count`, `load_seconds_per_gb_estimate` and a `models[]` array whose items carry `model_context_length`, `max_context_window`, `max_tokens`, `loaded`, `is_loading`, `engine_type` (`engine_pool.py` `get_status`, lines 3926-3974, plus `server.py` lines 3430-3460). No other engine in scope has this shape.
3. `GET /health` returns `{"status": "healthy"|"loading", "default_model", "engine_pool": {...}, "mcp": ...}` (`server.py` lines 2895-2942); the `engine_pool` key is distinctive. While pinned models preload it answers 503 with `"status": "loading"`.
4. The `Server` header is `uvicorn` (live). That is generic (vLLM and others use it too), so it is a weak signal.

## Limits
- **Enforced window**: `GET /v1/models` → `data[].max_model_len`, and `GET /v1/models/status` → `models[].max_context_window`. Both come from the same function, `get_max_context_window(model_id)` (`server.py` lines 2051-2101). It is **per model**, and it does not depend on the model being loaded. It is resolved in this order:
  1. The per-model override `max_context_window` in model settings (`model_settings.py` line 312). The policy cap does not clamp it.
  2. The model's native context length from its files (see training maximum below). If `sampling.max_context_window_policy` is set, the result is `min(native, policy)`.
  3. The fallback `sampling.max_context_window`, default `32768` (`settings.py` `SamplingSettings`, lines 768-783; `server.py` `SamplingDefaults`, lines 228-245).
  
  So when nothing is configured, the enforced window **equals the training maximum**. That is what the live server shows (`max_model_len: 262144` for all four models, the same value as `model_context_length`). `max_model_len` is `null` only for the MarkItDown pseudo-model (line 3404 creates it without one); status sets `max_context_window: null` for it (lines 3428-3433). In practice it is never absent for an LLM, because tier 3 always yields a number.
- **Training maximum**: `GET /v1/models/status` → `models[].model_context_length` (`engine_pool.py` line 3959). It is read at discovery by `model_discovery._read_model_context_length` (lines 903-955) from `config.json` keys `max_position_embeddings`, `max_seq_len`, `max_seq_length`, `seq_length`, `n_positions` (lines 887-893), then the nested `text_config`/`language_config`, then `tokenizer_config.json` `model_max_length` (ignored above 1e18). It is `null` when none is found. lulu must read `max_context_window`, not this field.
- **Input limit**: the same as the window. `validate_context_window` compares **prompt tokens only** against it (lines 2123-2139). A separate memory limit also applies to the prompt: the prefill memory guard (see Enforcement). Its threshold depends on free RAM, so no endpoint reports it as a token count. `GET /v1/models/status` → `final_ceiling` (bytes) is the process memory ceiling it works against.
- **Output cap**: there is no hard cap. When the request has no `max_tokens`, the default is resolved as request > per-model `max_tokens` setting > OCR defaults > `sampling.max_tokens`, which defaults to **32768** (`server.py` `get_sampling_params`, lines 1834-1843; `settings.py` line 783). `GET /v1/models/status` → `models[].max_tokens` reports that effective default per model (lines 3437-3459; live: 32768). The request value is used as is: nothing clamps it to `window − prompt` (no such clamp exists in `server.py`).
- **What the window counts**: the prompt only, after the chat template is rendered with tools (`engine.count_chat_tokens`, `engine/batched.py` lines 928-955). Generated tokens are not counted against it.

## Enforcement
- **Prompt over the window**: rejected up front with HTTP 400 before any generation starts. Only `prompt_tokens > window` is checked. `prompt + max_tokens > window` is **not** checked (`validate_context_window`, lines 2123-2139; called for chat at line 4243, Messages at line 6733, completions at line 3804).
- **Generation reaching the window**: there is no window stop. Generation ends only on EOS, a stop sequence, or `max_tokens`, which gives `finish_reason: "length"` (`request.py` lines 43-48; `scheduler.py` lines 10118-10124). On Messages, `length` maps to `stop_reason: "max_tokens"` (`api/anthropic_utils.py` `map_finish_reason_to_stop_reason`, lines 1082-1110). A long reply can therefore run past the window. lulu must keep `prompt + max_tokens ≤ window` itself.
- **Silent truncation or shifting**: none found. The prompt is either accepted whole or rejected.
- **Memory (prefill memory guard)**: before the response starts, `engine.preflight_chat` → `Scheduler.preflight_or_raise` (`scheduler.py` lines 11089-11174) estimates the KV+SDPA peak. If that exceeds the memory ceiling it raises `PrefillMemoryExceededError`, which becomes HTTP 400 with `code: "prefill_memory_exceeded"` (`server.py` lines 1079-1126). The check runs before `StreamingResponse`, so a streaming request also gets a plain 400 (comment at lines 4366-4373, and 6739-6740 for Messages).
- **Memory abort mid-prefill**: if usage crosses the hard watermark after the request was admitted, the enforcer aborts it with `code: "prefill_memory_aborted"` (`engine_core.py` lines 880-935; `_raise_request_output_error`, lines 166-188). On a non-streaming request this is HTTP 400. On a stream it is an in-band error event after the 200.
- **Model does not fit**: loading on demand raises `ModelTooLargeError` or `InsufficientMemoryError` → HTTP 507 (`server.py` lines 1446-1449). A model being unloaded under memory pressure → 507 (lines 1561-1576). A model that is already loading or busy → 409. A full scheduler queue → 503 with `Retry-After: 1` (lines 972-995).

## Token counting
- `POST /v1/messages/count_tokens` (`server.py` lines 6870-6966). The request is Anthropic-shaped: `{model, messages, system?, tools?, tool_choice?, thinking?}` (`api/anthropic_models.py` `TokenCountRequest`, lines 210-218). The response is `{"input_tokens": N}`. It counts **a whole chat request with the template applied** (`apply_chat_template(..., add_generation_prompt=True, tools=...)`, then `encode`). Live: 288 tokens for `fixtures/omlx/count.request.json` (`count.json`).
- It is **not quite the same count** as the one the window check uses. count_tokens calls `tokenizer.apply_chat_template` directly. It skips `prepare_system_messages_for_template`, `chat_template_kwargs` (for example `enable_thinking`, `preserve_thinking`) and the engine's `_apply_chat_template`. If the template fails, it falls back to joining `role: content` lines (lines 6922-6931). Expect small differences.
- **Side effect**: it calls `get_engine_for_model` (line 6891), which **loads the model** if it is not loaded (possibly evicting another one), or returns 507/409. It also returns 503 while an oQ quantization is running (lines 6882-6886). There is no OpenAI-side tokenize endpoint.
- Usage on replies: OpenAI `usage.prompt_tokens`/`completion_tokens`, plus `prompt_tokens_details.cached_tokens`. Streams send it only with `stream_options.include_usage` (lines 5969-5990).
  - Live, 2026-10-03: the same shape in a non-streaming reply and in the stream's last chunk, with `time_to_first_token`, `prompt_eval_duration` and `prompt_tokens_per_second` beside it. `prompt_tokens` counts the whole prompt; `cached_tokens` is the part answered from the prefix cache, which works in blocks of 2,048 tokens (a byte-identical 3,024-token request cached 3,018; the same with one word changed in the system message cached 2,048).

## Error bodies
All `HTTPException`s on a `/v1/...` path, **including `/v1/messages`**, are rendered in OpenAI shape by `http_exception_handler` (`server.py` lines 901-925) via `_openai_error_body` (lines 889-898). `type` comes from `_status_to_error_type` (lines 856-871): 401 `authentication_error`, 404 `not_found_error`, 429 `rate_limit_error`, ≥500 `server_error`, otherwise `invalid_request_error`. Anthropic-shaped `{"type":"error","error":{...}}` bodies appear only inside Messages SSE streams.

(a) **Over the window**: HTTP 400 (`validate_context_window`, lines 2131-2139):
```json
{"error":{"message":"Prompt too long: 270114 tokens exceeds max context window of 262144 tokens","type":"invalid_request_error","param":null,"code":null}}
```
The message format is `Prompt too long: {n} tokens exceeds max context window of {max} tokens`. Since `code` is null, lulu must match on the message prefix `Prompt too long:`.

(b) **Out of memory**:
- Prefill guard, HTTP 400 (`_prefill_memory_openai_error_body`, lines 1055-1076; detail from lines 1023-1035; message from `scheduler.py` `_format_rejection_message`, lines 11046-11087, and `exceptions.py` `describe_ceiling_binding`, lines 43-124). The root also carries `"type":"error"`, and `error` adds `omlx_code`, `estimated_bytes` and `limit_bytes`:
```json
{"error":{"message":"oMLX prefill memory guard rejected this prompt: Prefill would require ~38.12 GB peak (current 21.40 GB + KV+SDPA 16.72 GB) but static ceiling is 32.17 GB. Raise memory_guard_tier (safe → balanced → aggressive), or reduce context length. To continue, set Memory Guard to aggressive, raise the custom memory guard ceiling, free system memory, or compact/reduce context.","type":"invalid_request_error","param":null,"code":"prefill_memory_exceeded","omlx_code":"prefill_memory_exceeded","estimated_bytes":40931041689,"limit_bytes":34539872468},"type":"error"}
```
- Abort mid-prefill: the same body with `code`/`omlx_code` set to `"prefill_memory_aborted"`, a message starting `oMLX memory guard aborted this request mid-prefill: Request aborted: process memory limit exceeded (usage …)`, and only `limit_bytes`. In a stream it arrives after the 200:
  - OpenAI SSE (`server.py` lines 5609-5613): `data: {"error": {...same fields...}, "type": "error"}` followed by `data: [DONE]`.
  - Anthropic SSE (lines 6197-6211; `api/anthropic_utils.py` `create_error_event`, lines 1284-1292): `event: error` / `data: {"type": "error", "error": {"type": "invalid_request_error", "message": "oMLX memory guard aborted …"}}`, then `event: message_stop`. Other stream failures use `"type": "api_error"`.
- Model does not fit, HTTP 507 (`server.py` lines 1446-1449; message from `exceptions.py` `ModelTooLargeError`, lines 511-536):
```json
{"error":{"message":"Model 'NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit' (17.38GB) does not fit under the static memory ceiling (12.00GB). Raise memory_guard_tier (safe → balanced → aggressive), or use a smaller model.","type":"server_error","param":null,"code":null}}
```
  `InsufficientMemoryError` is also a 507, with the message `Cannot load {model}: projected memory … would exceed the {binding} memory ceiling …` (`engine_pool.py` lines 2379-2389). A memory-pressure unload is also a 507: `Request aborted before scheduling because process memory pressure requested this model to unload. Retry with a shorter context or after memory pressure drops.` (lines 1569-1576).

## Request quirks
- `max_completion_tokens` is accepted as an alias of `max_tokens` on Chat Completions (`api/openai_models.py` lines 337-340). Anthropic `max_tokens` is **required** (`api/anthropic_models.py` `MessagesRequest`, line 189).
- `stream_options.include_usage` is honoured (`server.py` lines 5969-5990).
- `tool_choice`: on Chat Completions only `"none"` changes behaviour; it hides the tools (line 4182). No enforcement of `"required"` or a named function was found. On `/v1/messages`, `tool_choice` is parsed (`ToolChoice` allows `auto|any|tool` or any dict, lines 160-164 and 199) but never read by the handler; it is used only in count_tokens and Responses.
- `strict` on a function tool: `ToolDefinition.function` is a free `dict` (lines 252-261), so `strict` is accepted and ignored. The `strict` at line 275 belongs to `response_format.json_schema` only.
- Reasoning: Chat Completions accepts `reasoning_effort` (string or number, passed to the chat template), `enable_thinking` (top-level alias of `chat_template_kwargs.enable_thinking`; a conflict between them → 422), `thinking_budget`, and `chat_template_kwargs` (lines 358-399). Messages accepts `thinking: {type: enabled|disabled|adaptive, budget_tokens}` and `chat_template_kwargs` (`api/anthropic_models.py` lines 171-203).
- Live, 2026-10-05, on a loaded model: Chat Completions `chat_template_kwargs.enable_thinking: false` turned thinking off; sending it together with the top-level `enable_thinking` answered 422; Messages `thinking: {type: disabled}` turned it off and `{type: enabled, budget_tokens}` bounded it; `reasoning_effort` and `output_config.effort` were ignored (the model reasoned for 12 minutes at `effort off`). Recorded in epic #218, D4.
- No extra-body knob changes the context size per request. The window is server or model settings only.
- Auth: `/v1/models` and inference use `verify_inference_api_key`, but `/v1/models/status` uses `verify_api_key` (`server.py` lines 3320 and 3413-3414). A server set to `allow_unauthenticated_inference` with an API key therefore serves `/v1/models` without a key but requires one for `/v1/models/status`. A Bearer key or `x-api-key` header is accepted (lines 323-386). The window is also in `/v1/models` → `max_model_len`, which needs no extra auth.
- The `model` id must match an id or alias from `/v1/models`. An unknown id → 404 `Model '<id>' not found. Available models: …`, unless `model_fallback` is on, in which case it silently serves the default model instead (lines 1408-1444). Any request to an unloaded model loads it (it can take seconds and may evict another model). `/v1/models/status` → `loaded`/`is_loading` show the current state.

## Measured, 2026-10-10 (#225)

Live against oMLX 0.7.0 (Homebrew) on an Apple Silicon Mac, in a throwaway `--home` and workspace, model `NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit` (`nemotron_h`, 4-bit); a second model (`Ornith-1.5-9B-MLX-4bit`, a Qwen-family template) only for the effort row. The server had five models, each with the same window. Every probe had the 5-minute limit; one ran over it and says so. Each fact below says how it was measured; `fixtures/omlx/` holds the recorded answers.

| Fact | Result | How measured |
|---|---|---|
| Window and where read | 262,144 tokens, `GET /v1/models` → `max_model_len`, for all five installed models | `lulu engine check` (`window 262144 tokens (engine)`, `input unknown`, `output cap unknown`); `models.json` |
| Prompt over the window | HTTP 400, `Prompt too long: 262145 words …` shape of `error-overflow.json`, the same on Chat Completions and on Messages | `lulu engine check` over both protocols (262,145 words) |
| Prompt near the window | A 252,929-token prompt (96.5%) is taken whole: HTTP 200, `prompt_tokens` 252,929, a one-line code written at its very start came back. Prefill took 197 s for the 154,625 tokens not already cached, and the memory guard reserved 0.89 GB, nowhere near the 40.2 GB ceiling | a needle request, then `count-near-window.json`; server log |
| Silent cut | None: the prompt is taken whole or refused, at 99,298 tokens and at 252,929, the needle at the start survived both | the needle requests |
| Reply past the window | **Not stopped.** The 252,932-token prompt plus a 12,000-token reply made 264,932 tokens, 2,788 over the window; it ended only at `max_tokens` (`finish_reason: length`). lulu keeps `prompt + max_tokens ≤ window` itself | `chat-past-window.json` (340 s, over the probe limit: the request asked for a 12,000-token reply) |
| Count endpoint | Chat Completions: none (`lulu engine check` over the OpenAI protocol says so). Messages: `POST /v1/messages/count_tokens` answered 19 tokens for a one-line request and **exactly the chat `prompt_tokens`** with no tools: 99,298 and 252,929. With one tool it is **5 tokens under** (312 against 317, 1.6%), with thinking default or disabled alike. Only Nemotron's template was counted | `count-near-window.json`; paired requests |
| `tool_choice` | `"required"` and a named function are both ignored on Chat Completions: the model answered "Hello!" with no tool call. Only `"none"` changes anything (source) | paired requests, Nemotron |
| `cached_tokens` | Reported on every reply, streamed or not, in `usage.prompt_tokens_details`. The same 18,605-token request sent again reported 18,599 cached (all but the last 6 tokens). In an earlier 18,614-token run a change in the last line cached 18,432 (9 blocks of 2,048) and a change in the first word cached 0 | `chat-cold.json`, `chat-cached.json`, `chat-stream-cached.sse`; the earlier run |
| Prompt count includes the cache | Yes: `prompt_tokens` is the whole prompt (18,605 cold and cached, 252,932 with 251,904 cached) | same |
| Prefill speed | `usage` carries `prompt_eval_duration` and `prompt_tokens_per_second`. **The rate counts only the tokens evaluated:** a 99.97%-cached request reports 21 to 33 tokens a second. The real cold rate moves with the machine: 620 to 710 tok/s at 4,000 to 37,000 tokens (load average about 6), 1,880 tok/s on an earlier quiet run of 18.6k, 1,530 tok/s at 99,298, 790 tok/s for the last 154,625 tokens of the near-window prompt. A cached prompt answers its first token in 0.2 to 0.3 s | five cold runs and the near-window requests |
| Effort | **Ignored, at every level, on both APIs and on two templates.** `reasoning_effort` (Chat Completions) and `output_config.effort` (Messages), levels `none` to `max`, are all accepted (200) and none changes the reasoning: five runs each, mean output tokens 903 with no field, 1,011 at `none`, 871 at `low`, 926 at `max` (Nemotron, Chat Completions); 984, 911, 858, 939 on Messages; Ornith 9B 282, 273, 273, 306. The spread inside one level (583 to 1,440 tokens) is larger than between levels. Nothing is refused, and `none` still reasons | `lulu engine check --efforts` over both protocols (fixtures `chat-effort-*`, `messages-effort-*`), then the five-run repeats above |
| Thinking off | `chat_template_kwargs.enable_thinking: false` cut Nemotron's output from 903 to 387 tokens on average, but **one run in five still reasoned** (3,408 characters); on Ornith 9B 282 to 152. Messages `thinking: {type: disabled}` cut 984 to 215. The off switch is a request to the template, not a guarantee | the same repeats |
| Retry after a reasoning-only cut-off (#204) | Works. With a 100-token reply room on Nemotron, three runs in three: the first request carried no off switch and was cut at the limit while reasoning; the retry carried `chat_template_kwargs: {"enable_thinking": false}` and the "do not reason" nudge, and ended with `finish_reason: stop` and an answer. (At a 300-token room the first reply sometimes wrote text before the cut, and then the ordinary "continue" nudge runs instead.) The answers were 26, 26 and 25 (the right one is 25): thinking off costs this model its arithmetic | `lulu -1` through a logging proxy that printed each request body; server log |

**What the sweep's reading said.** `lulu engine check --efforts` printed "the reasoning changed with the level: the engine reads it" over both protocols. That is wrong for this engine: one sample a level, at the default temperature, differs by more than the 1.5× the reading allows from noise alone (1,503 to 3,233 characters on Chat Completions with no trend). The five-run repeats above are the measurement; the reading's rule is a code fix of its own.

**What a person should do.** Nothing: effort is not offered for oMLX (the profile's effort fact is measured `false`, and `an_engine_that_ignores_effort_offers_none` pins that). Thinking is controlled with `/thinking`, which sends the off switch above.

## Still open
- The memory guard's real bodies (`prefill_memory_exceeded` 400, `prefill_memory_aborted`, the 507s). No safe request provokes them: the near-window prompt needed 0.89 GB, and lowering the server's memory guard is a change of its settings, which `lulu engine check` never makes. `error-oom*.json/sse` stay `source`.
- Whether `max_model_len` follows a per-model `max_context_window` override set in the admin UI without a restart (changing it is a server setting).
- The count's drift on a Qwen template with tools (only Nemotron's was counted), and whether the one run in five that ignores `enable_thinking: false` is Nemotron's template or the server.

## Fixtures
Under `fixtures/omlx/`, each with a `.provenance` file:
- `models.json`: live, `GET /v1/models` (`server.py` `list_models`, lines 3320-3410).
- `models-status.json`: live, `GET /v1/models/status` (lines 3413-3460). This is the limits endpoint.
- `count.json` + `count.request.json`: live, `POST /v1/messages/count_tokens` (lines 6870-6966) against the already-loaded model.
- `error-overflow.json`: live, `lulu engine check` (2026-10-02); the same body came back on Chat Completions on 2026-10-10. HTTP 400. Written first from `validate_context_window` + `http_exception_handler` (lines 2123-2139, 901-925).
- `error-oom.json`: source, the prefill guard 400 (lines 1055-1126; `scheduler.py` lines 11046-11087). Byte values are illustrative; the limit is the live `final_ceiling`.
- `error-oom-load.json`: source, model too large, 507 (lines 1446-1449; `exceptions.py` lines 511-536). The ceiling value is illustrative.
- `error-oom-stream-openai.sse` / `error-oom-stream-anthropic.sse`: source, the in-stream memory abort (lines 5609-5613, 6197-6211; `engine_core.py` lines 880-935).
- `chat-effort-<level>.json` and `messages-effort-<level>.json` (`none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`): live, `lulu engine check --efforts` over each API, 2026-10-10. `error-effort-*` does not exist: no level was refused.
- `chat-cold.json`, `chat-cached.json`, `chat-stream-cached.sse`: live, the cost facts above, 2026-10-10.
- `chat-past-window.json` (reply text elided) and `count-near-window.json`: live, the window facts above, 2026-10-10.
