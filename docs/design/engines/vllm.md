# vLLM

Release read: v0.30.0 (published 2026-09-22, latest non-prerelease per `api.github.com/repos/vllm-project/vllm/releases/latest`)  ·  Repo: https://github.com/vllm-project/vllm  ·  Docs: https://docs.vllm.ai/en/stable/serving/openai_compatible_server/

All source paths below are at tag `v0.30.0` (`raw.githubusercontent.com/vllm-project/vllm/v0.30.0/<path>`).

## Protocols served
- **OpenAI Chat Completions** `POST /v1/chat/completions` — `vllm/entrypoints/openai/chat_completion/api_router.py:41-80` (`create_chat_completion`). Also `/v1/completions`, `/v1/responses`.
- **Anthropic Messages** `POST /v1/messages` and **`POST /v1/messages/count_tokens`** — `vllm/entrypoints/anthropic/api_router.py:51-119`. The Messages request is translated to a chat-completion request (`vllm/entrypoints/anthropic/serving.py:482-483` sets both `max_tokens` and `max_completion_tokens` from the Anthropic `max_tokens`).
- **Native / vLLM-specific**: `GET /v1/models` (`vllm/entrypoints/openai/models/api_router.py:20-25`), `POST /tokenize`, `POST /detokenize` (`vllm/entrypoints/serve/tokenize/api_router.py:35-83`), `GET /version`, `GET /load` (`vllm/entrypoints/serve/instrumentator/basic.py:30-56`), `GET /health` (`vllm/entrypoints/serve/instrumentator/health.py:22`).
- An experimental Rust frontend ships in-tree (`rust/README.md`: "experimental, and is not feature-complete", enabled with `VLLM_USE_RUST_FRONTEND=1`). Its routes (`rust/src/server/src/routes/`) have no `/v1/messages`, and its overflow text differs (see Error bodies). Everything else here is the default Python frontend.

## How to recognise it
1. `GET /v1/models` → every base-model item has `"owned_by": "vllm"` **and** a `max_model_len` integer and a `permission` list of `model_permission` objects (`ModelCard`, `vllm/entrypoints/serve/engine/protocol.py:105-113`; built in `vllm/entrypoints/openai/models/serving.py:64-77`). LoRA adapter items also carry `owned_by: "vllm"` and a `parent`, but `max_model_len: null` (`serving.py:153-163`). The `max_model_len` field on a model card is the strongest single signal.
2. `GET /version` → `{"version": "<VLLM_VERSION>"}` (`basic.py:53-56`). Shape is not unique to vLLM (SGLang has a `/version` too), so use it only to confirm.
3. `POST /tokenize` response has the trio `count`, `max_model_len`, `tokens` (`vllm/entrypoints/serve/tokenize/protocol.py:157-161`).
4. Error bodies use `{"error": {"message", "type": "BadRequestError", "param", "code": 400}}` with a CamelCase `type` and an **integer** `code` (`vllm/entrypoints/serve/engine/protocol.py:79-87`, `error_response.py:14-96`).
5. `Server` header: the app runs under plain uvicorn (`vllm/entrypoints/launchers/launcher.py:95-100`, no `server_header` override), so expect uvicorn's default `server: uvicorn` — shared with SGLang and most Python servers; weak signal. (uvicorn default per https://www.uvicorn.org/settings/ `--no-server-header`.)

## Limits
- **Enforced window**: `GET /v1/models` → `data[i].max_model_len` (integer, per server: one value for all base-model cards, read live from `model_config.max_model_len`, `models/serving.py:66-71`). Also echoed by `POST /tokenize` → `max_model_len` (`tokenize/serving.py:123`). It is the request window *prompt + output*: the config doc says "Model context length (prompt and output)" (`vllm/config/model.py:215-227`), and the validator uses it as `max_total_tokens` (`chat_completion/protocol.py:617-635`). With `--max-model-len -1`/`auto` the engine shrinks it to what fits in KV memory and syncs the smaller value back to the API process (`vllm/v1/engine/core.py:316-330`; `vllm/v1/engine/core_client.py:803-812` `_apply_ready_response`: `min(frontend value, engine value)`), so `/v1/models` reports the effective window. If `max_model_len` is absent or `null` on an item, that item is a LoRA adapter — use its `parent` base model's value.
- **Training maximum**: never exposed over HTTP. vLLM derives a default from the HF config (`max_position_embeddings` and friends, capped by `sliding_window` and tokenizer `model_max_length`, scaled by RoPE factors) in `_get_and_verify_max_len` (`vllm/config/model.py:2393-2544`). A user value above the derived one is rejected at startup unless `VLLM_ALLOW_LONG_MAX_MODEL_LEN=1` (`model.py:2517-2543`). So `max_model_len` is always ≤ training max unless that env var is set.
- **Input limit**: no separate field. Effective input limit = `max_model_len − requested output tokens` (`TokenizeParams.max_input_tokens`, `vllm/renderers/params.py:216-222`). When the request sends no output cap, input limit = `max_model_len`.
- **Output cap and default**: `max_completion_tokens` wins over `max_tokens` when both are sent (`chat_completion/protocol.py:618-623`; `max_tokens` is marked deprecated at `:222-226`). The effective cap is `min(max_model_len − prompt_len, requested-or-default, override, platform cap)` (`get_max_tokens`, `vllm/entrypoints/serve/utils/api_utils.py:169-205`). With nothing requested the default is `max_model_len − prompt_len`, unless the model's `generation_config.json` has `max_new_tokens` (or `--override-generation-config` sets it), which becomes a server-wide default/limit (`vllm/config/model.py:330-336`, `get_diff_sampling_param` `:1728-1767`; `chat_completion/serving.py:172-178`). No HTTP endpoint exposes that generation-config cap.
- **What the window counts**: prompt + generated. Generation stops with `FINISHED_LENGTH_CAPPED` when `request.num_tokens >= max_model_len` or `num_output_tokens >= max_tokens` (`vllm/v1/core/sched/utils.py:94-114`), mapped to `finish_reason: "length"` (`vllm/v1/request.py:398-405`).

## Enforcement
- **Rejected up front, prompt + requested output > window.** `TokenizeParams._token_len_check` raises when `len(prompt_tokens) > max_model_len − max_output_tokens` (`vllm/renderers/params.py:494-519`). `max_output_tokens` is `max_completion_tokens`, else `max_tokens`, else **0** (`chat_completion/protocol.py:617-635`) — so with no output cap only the prompt is checked against the full window.
- **`max_tokens` alone > window** is rejected before tokenizing (`TokenizeParams.__post_init__`, `params.py:237-249`).
- The tokenizer is called with `max_length = max_input_tokens + 1` and truncation on (`get_encode_kwargs`, `params.py:327-352`), so for an oversize prompt the reported count is usually capped at `max_input_tokens + 1` and the message says "at least" (`params.py:502-512`). lulu cannot read the true prompt size from this error.
- A coarse character pre-check runs on rendered text before tokenizing (`_text_len_check`, `params.py:354-382`; called from `vllm/renderers/base.py:677-681`): text longer than `max_input_tokens × tokenizer.max_chars_per_token` is rejected with a characters-based variant of the message.
- No silent truncation unless the client opts in with vLLM's `truncate_prompt_tokens` (+ `truncation_side`) (`chat_completion/protocol.py:278-286`).
- When generation reaches the window: `finish_reason: "length"` (OpenAI) / `stop_reason: "max_tokens"` (Anthropic route, `anthropic/serving.py:135-137, 641-642`).
- **KV cache exhaustion at runtime** is not an error: the scheduler preempts the lowest-priority running request (frees its blocks, resets it, puts it back on the waiting queue) and retries (`vllm/v1/core/sched/scheduler.py:726-794`, `_preempt_request` `:1477-1517`). The client sees only latency.
- **Model/KV does not fit at startup**: server refuses to start (`_check_enough_kv_cache_memory`, `vllm/v1/core/kv_cache_utils.py:872-909`), so a running vLLM can always hold one full-window request.
- **Admission control** (only if `max_num_queued_reqs` / `max_num_queued_tokens` are configured): HTTP 503 (`vllm/v1/engine/async_llm.py:323-352`, `vllm/exceptions.py:145-172`).

## Token counting
- **`POST /tokenize`** (`tokenize/api_router.py:35-58`, `tokenize/protocol.py`):
  - Chat form (whole request with template): `{"model", "messages", "tools"?, "add_generation_prompt": true (default), "continue_final_message", "add_special_tokens": false (default), "chat_template", "chat_template_kwargs", "return_token_strs"}` (`TokenizeChatRequest`, `protocol.py:46-151`). Tools are rendered through the template (`tokenize/serving.py:73-86`). Reasoning toggles must go in `chat_template_kwargs` (e.g. `enable_thinking`); there is no `reasoning_effort` field here, unlike the chat request (`chat_completion/protocol.py:589-598`).
  - Raw text form: `{"model", "prompt", "add_special_tokens": true (default), "return_token_strs"}` (`TokenizeCompletionRequest`, `protocol.py:20-43`).
  - Response: `{"count", "max_model_len", "tokens", "token_strs"}` (`protocol.py:157-161`).
  - No length limit: `max_total_tokens=None` (`protocol.py:38-43, 146-151`), so it counts prompts larger than the window.
- **`POST /detokenize`**: `{"model", "tokens": [int]}` → `{"prompt": str}` (`protocol.py:164-180`).
- **`POST /v1/messages/count_tokens`** (Anthropic shape): request `{"model", "messages", "system", "tools", "tool_choice", "chat_template_kwargs"}` → `{"input_tokens", "context_management": {"original_input_tokens"}}` (`anthropic/protocol.py:261-297`; `anthropic/serving.py:1021-1050`). It renders through the normal chat path with `max_total_tokens = max_model_len`, so a prompt larger than the window returns the overflow error instead of a count (inference from `serving.py:1027-1031` + `chat_completion/protocol.py:617-635`; confirm live).
- `GET /tokenizer_info` only with `--enable-tokenizer-info-endpoint` (`tokenize/api_router.py:86-99`).

## Error bodies
Shape (all OpenAI-side routes): `ErrorResponse` = `{"error": {"message": str, "type": str, "param": str|null, "code": int}}` (`vllm/entrypoints/serve/engine/protocol.py:79-87`). HTTP status = `error.code`. Messages pass through `sanitize_message` (strips paths/addresses, `exception_handling/utils.py:7-15`). `VLLMValidationError.__str__` appends ` (parameter=…, value=…)` (`vllm/exceptions.py:48-55`).

(a) **Over the window** — HTTP 400, `type: "BadRequestError"`, `param: "input_tokens"` (`error_response.py:41-44`; message `params.py:507-517`):
```json
{"error":{"message":"This model's maximum context length is 40960 tokens. However, you requested 4096 output tokens and your prompt contains at least 36865 input tokens, for a total of at least 40961 tokens. Please reduce the length of the input prompt or the number of requested output tokens. (parameter=input_tokens, value=36865)","type":"BadRequestError","param":"input_tokens","code":400}}
```
Variants:
- Without "at least" when the tokenizer did not hit its cap (same template, `params.py:505`).
- `max_tokens` > window (`params.py:242-249`): `"max_tokens=50000 cannot be greater than max_model_len=max_total_tokens=40960. Please request fewer output tokens. (parameter=max_tokens, value=50000)"`, `param: "max_tokens"` (or `max_completion_tokens`). The odd `max_model_len=max_total_tokens=` comes from the f-string `{max_total_tokens=}`.
- Character pre-check (`params.py:364-375`): `"This model's maximum context length is N tokens. However, you requested M output tokens and your prompt contains C characters (more than X characters, which is the upper bound for Y input tokens). … (parameter=input_text, value=C)"`.
- Anthropic route: same message and status, wrapped as `{"type":"error","error":{"type":"BadRequestError","message":"…"}}` (`anthropic/api_router.py:39-48`, `anthropic/protocol.py:13-24`). Note `error.type` is vLLM's `BadRequestError`, not Anthropic's `invalid_request_error`.
- Experimental Rust frontend: `"this model's maximum context length is {max_model_len} tokens, but the prompt contains {prompt_len} input tokens"` (`rust/src/text/src/error.rs:20-24`, `rust/src/chat/src/error.rs:73-77`). Response envelope not read.
- Lulu's matcher should key on the substring `maximum context length` (present in all variants, case-insensitive).

(b) **Out of memory / capacity**:
- KV cache full at runtime: **no error** — preemption + requeue (see Enforcement).
- Engine crashed (e.g. CUDA OOM inside EngineCore): `EngineDeadError` → HTTP 500 `{"error":{"message":"EngineCore encountered an issue. See stack trace (above) for the root cause.","type":"InternalServerError","param":null,"code":500}}` (`vllm/v1/engine/exceptions.py:12-21`; handler `exception_handling/handlers/vllm_error.py:28-68`; mapping `error_response.py:62-66`). The server then terminates (`terminate_if_errored`).
- Request-level internal failure (e.g. KV load failure) → `finish_reason == "error"` → `GenerationError("Internal server error")`, HTTP 500 (`generate/base/serving.py:204-211`; `vllm/exceptions.py:122-127`). In a stream it arrives as an SSE `data:` line carrying the same `ErrorResponse` JSON with `type: "InternalServerError"`, `code: 500` (`generate/base/serving.py:187-221`; `chat_completion/serving.py:903-907`).
- Queue limits (opt-in): HTTP 503 `{"error":{"message":"The engine is currently busy and cannot accept new requests. Please try again later or on a different instance.","type":"Service Unavailable","param":null,"code":503}}`; the token-backlog variant says "The engine has reached its prefill token backlog limit. …" (`vllm/exceptions.py:145-172`, `error_response.py:37-40`).
- Model does not fit at startup: server does not come up (`kv_cache_utils.py:872-909`), so lulu sees connection refused, not a body.

## Request quirks
- `tool_choice`: `"none" | "auto" | "required" | {"type":"function","function":{"name"}}` (`chat_completion/protocol.py:238-244`). Default is `"none"`, but becomes `"auto"` when `tools` is present and `tool_choice` is absent (`:927-930`). `"auto"` without `--enable-auto-tool-choice --tool-call-parser` → 400 `"\"auto\" tool choice requires --enable-auto-tool-choice and --tool-call-parser to be set"`; `"required"`/named without a parser → `tool_choice=… requires --tool-call-parser to be set` (`vllm/renderers/online_renderer.py:198-226`). So tools that work at all require server flags; lulu should surface that 400 clearly.
- `strict` on tools: `FunctionDefinition` not read here; unknown fields are accepted and ignored (`OpenAIBaseModel` `extra="allow"`, `engine/protocol.py:37-39`). Open for the live check.
- `stream_options` only with `stream: true`, else 400 `"Stream options can only be defined when \`stream=True\`."` (`chat_completion/protocol.py:797-808`). `include_usage` is honoured; `--enable-force-include-usage` forces it on (`api_utils.py:289-301`).
- `max_completion_tokens` preferred; `max_tokens` accepted (deprecated).
- Reasoning: response field `reasoning` (request messages may send `reasoning_content`, renamed to `reasoning`) (`chat_completion/protocol.py:72, 534-556`); `reasoning_effort` ∈ none…max and `include_reasoning` (`:245-259`); setting `reasoning_effort` also sets `chat_template_kwargs.enable_thinking` (`:597-598`).
- Context knob per request: none for the window (fixed at launch by `--max-model-len`); `truncate_prompt_tokens` + `truncation_side` exist for opt-in truncation.
- Extra unknown fields are logged at debug level and ignored (`engine/protocol.py:37-76`).

## Open for the live check
- Does an oversized chat prompt usually produce the "at least N" form (i.e. does the chat path tokenize with `max_length = max_input_tokens + 1`)? Confirm the exact message on a live server.
- Prompt exactly equal to `max_model_len` with no `max_tokens`: passes validation, then default `max_tokens` = 0 — does the request error or return empty?
- Does `/v1/messages/count_tokens` return the overflow 400 for a prompt over the window (inferred), while `/tokenize` counts it?
- Is `strict` in tool definitions accepted silently or rejected?
- Exact `Server` header value on a default `vllm serve`.
- Rust frontend (`VLLM_USE_RUST_FRONTEND=1`): error envelope and whether `/v1/models` still carries `max_model_len`.

## Draft fixtures
- `fixtures/vllm/models.json` — source: `vllm/entrypoints/serve/engine/protocol.py:90-118` + `vllm/entrypoints/openai/models/serving.py:64-77` @v0.30.0
- `fixtures/vllm/tokenize.json` (count endpoint, chat form) — source: `vllm/entrypoints/serve/tokenize/protocol.py:157-161` @v0.30.0
- `fixtures/vllm/count-anthropic.json` (Anthropic count_tokens) — source: `vllm/entrypoints/anthropic/protocol.py:261-297` + `serving.py:1043-1048` @v0.30.0
- `fixtures/vllm/error-overflow.json` — source: `vllm/renderers/params.py:494-517` + `error_response.py` @v0.30.0
- `fixtures/vllm/error-overflow-max-tokens.json` — source: `vllm/renderers/params.py:237-249` @v0.30.0
- `fixtures/vllm/error-overflow-anthropic.json` — source: `vllm/entrypoints/anthropic/api_router.py:39-48` @v0.30.0
- `fixtures/vllm/error-oom.json` (engine dead, 500) — source: `vllm/v1/engine/exceptions.py:12-21` @v0.30.0
- `fixtures/vllm/error-busy.json` (503 queue full) — source: `vllm/exceptions.py:145-157` @v0.30.0
