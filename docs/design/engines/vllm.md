# vLLM

Release read: v0.30.0 (published 2026-09-22, latest non-prerelease per `api.github.com/repos/vllm-project/vllm/releases/latest`)  ·  Repo: https://github.com/vllm-project/vllm  ·  Docs: https://docs.vllm.ai/en/stable/serving/openai_compatible_server/

All source paths below are at tag `v0.30.0` (`raw.githubusercontent.com/vllm-project/vllm/v0.30.0/<path>`).

**Live check, 2026-10-08 (#223), against vLLM 0.31.0** (`GET /version`; `system_fingerprint: vllm-0.31.0-d894e556`): see "Measured" below. Where the live server and the v0.30.0 reading below disagree, the section says so and the live answer wins. Source paths cited in "Measured" are from the installed 0.31.0 package.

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
- `max_tokens` > window (`params.py:242-249`): `"max_tokens=50000 cannot be greater than max_model_len=max_total_tokens=40960. Please request fewer output tokens. (parameter=max_tokens, value=50000)"`, `param: "max_tokens"` (or `max_completion_tokens`). The odd `max_model_len=max_total_tokens=` comes from the f-string `{max_total_tokens=}`. (**Live, 0.31.0, it says `max_model_len=32768`**: see "Measured".)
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

## Measured

Setup: `vllm serve RedHatAI/Qwen3.8-27B-INT4 --max-model-len 32768 --gpu-memory-utilization 0.85 --max-num-seqs 16 --max-num-batched-tokens 4096 --enable-auto-tool-choice --tool-call-parser qwen3_coder --reasoning-parser qwen3` on Linux, 0.31.0, prefix caching on (default), KV cache 211,171 tokens (`vllm:cache_config_info`). The model is a reasoning model whose chat template thinks by default. Lulu was run from a throwaway `LULU_HOME` and workspace; the thinking probes were `curl` requests with one fixed prompt each (below), because `lulu engine check` has no thinking probe. The host reports a GTX 1080 (8 GB) with no vLLM process on it, and vLLM's platform detection was not read, so the speeds below belong to this setup only. Raw answers are the `live` fixtures in `sdk/providers/tests/fixtures/engines/vllm/`.

Prompts: *bat* = "A bat and a ball cost 1.10 in total. The bat costs 1.00 more than the ball. How much does the ball cost? Answer in one sentence." (`max_tokens` 4000, easy); *prime* = "Write a Python function that returns the n-th prime, and explain its time complexity in two sentences." (`max_tokens` 4000, a long think). Reasoning tokens are `usage.completion_tokens_details.reasoning_tokens`.

### `lulu engine check`
`-m VLLM:RedHatAI/Qwen3.8-27B-INT4 engine check --record DIR` (the `openai-compatible` provider, and again with an `anthropic-compatible` one on the same URL): engine detected as vLLM, version 0.31.0 (`/version`), window 32,768 (engine), input and output cap unknown, count 55 tokens for the one-line request (`POST /tokenize` over Chat Completions, `POST /v1/messages/count_tokens` over Messages), and the oversized request (32,769 words, `max_tokens` 1) refused with HTTP 400 read as a context overflow naming 32,768. Detection, the window and the counts are as the research above says.

### Limits and enforcement
| Question | Answer | How it was measured |
|---|---|---|
| Window, and where it is read | 32,768 = `--max-model-len`, from `GET /v1/models` → `data[0].max_model_len`; the card has `owned_by: "vllm"`, `parent: null` and a `permission` list. `/tokenize` echoes it. | `/v1/models` and `/tokenize` against the launch flag. |
| Does it count prompt + reply, and does the reply stop at it? | Yes to both. A 32,750-token prompt with no `max_tokens` got 18 tokens and `finish_reason: "length"`, `total_tokens` 32,768. | One request, 68.6 s (the prompt is the cost). |
| Over the window, no `max_tokens` | 400 `BadRequestError`, `param: "input_tokens"`: "…you requested 0 output tokens and your prompt contains at least 32769 input tokens, for a total of at least 32769 tokens…". | 40,000-word prompt (really 40,052 tokens). |
| Over the window, `max_tokens: 1` | The same wording with 1 output token and "at least 32768 input tokens … at least 32769 tokens" (`value=32768`). The count is cut at `max_input_tokens + 1`, as the source says: the true size (40,052) is not in the message. | Same prompt; the check's own request is the recorded `error-overflow.json`. |
| `max_tokens` above the window | 400, `param: "max_tokens"`: "max_tokens=50000 cannot be greater than max_model_len=32768. Please request fewer output tokens. (parameter=max_tokens, value=50000)". **The v0.30.0 text read above, `max_model_len=max_total_tokens=…`, is not what 0.31.0 says.** | 10-word prompt, `max_tokens` 50000. |
| A prompt of exactly the window, no `max_tokens` (an open question) | 400, `param: "max_tokens"`: "max_tokens must be at least 1, got 0." It does not return an empty reply, and its words do not contain "maximum context length", so it is an invalid request to lulu, not an overflow. Lulu always sends `max_tokens`, so it cannot meet this one. | A prompt of exactly 32,768 tokens by `/tokenize`. |
| Messages route over the window | 400 `{"type":"error","error":{"type":"BadRequestError","message":…}}`, the same message. `error.type` is vLLM's, not Anthropic's. | `POST /v1/messages`. |
| Silent truncation | None: every oversized prompt was refused (no `truncate_prompt_tokens` was sent). | The requests above. |
| Out of memory | **Not measured.** A crash of the engine (HTTP 500) would end the run, and the server's KV cache holds 211,171 tokens, more than 6 full windows, so a request cannot exhaust it. `error-oom.json` stays from the source. | Reasoned from `kv_cache_size_tokens`. |
| Queue full (503) | **Not measured**: the server has no queue limit set. `error-busy.json` stays from the source. | The launch flags. |

### Counting
`POST /tokenize` (chat form, whole request with the template) counts a prompt larger than the window (40,052 tokens for the 40,000-word one, HTTP 200) and agrees with the reply's `usage.prompt_tokens` (32,750 and 32,768 for the two window-filling prompts). `POST /v1/messages/count_tokens` answers `{"input_tokens": 55, "context_management": {"original_input_tokens": 55}}`, and for a prompt over the window answers the overflow 400 above instead of a count (inferred in the research above, now confirmed). The count of the one-line request was 55 on both routes.

### Thinking
Requests as sent, Chat Completions unless stated; the model is the one above.

| Request | Result |
|---|---|
| nothing (default) | thinks. *bat*: 46, 70 and 97 reasoning tokens. *prime*: 3,477 (stop) and 4,000 (hit `max_tokens`, no answer). |
| `reasoning_effort: "none"` | **off.** 0 reasoning tokens in every run (*bat* 3 of 3, *prime* 1 of 1), and `prompt_tokens` 51 against 91: the template renders its no-think form. vLLM turns `none` into `enable_thinking: false` (`chat_completion/protocol.py` 586). |
| `chat_template_kwargs: {enable_thinking: false}` | off, the same. Both together: off, no conflict. |
| `include_reasoning: false` | **not an off switch**: the field is hidden, the thinking still runs (82 reasoning tokens). |
| `reasoning_effort: "low"` / `"medium"` | accepted. *bat*: low 94, 81, 109 and medium 94, 93, 112 (the same as default). *prime*: low 785 and 569, medium 737, against 3,477+ at default. |
| `reasoning_effort: "xhigh"` | accepted, the template's default. *bat*: 80, 205, 89. |
| `reasoning_effort: "high"` / `"max"` | **400** from this model's chat template, not from vLLM: `{"error":{"message":"Unexpected reasoning effort high. Supported types are xhigh (default), medium, and low.","type":"BadRequestError","param":null,"code":400}}`. The levels a model takes are its template's list. |
| `reasoning_effort: "bogus"` | 400 from vLLM's schema: `type: "Bad Request"`, `param: "body.reasoning_effort"`, the accepted set `none, minimal, low, medium, high, xhigh, max`. |
| `thinking_token_budget: n` | **a cap**, exact to one token. *prime*: n=100 → 99 reasoning tokens, n=400 → 399, n=0 → 0, each followed by a full answer (`finish_reason: "stop"`); *bat* n=50 → 31 (it finished first). Needs a server launched with a reasoning parser (`v1/engine/input_processor.py` 175-182 rejects it otherwise; that launch was not measured). |
| `thinking_budget: n` | **ignored**: n=100 → 3,687 reasoning tokens. Not a vLLM field. |
| Messages `thinking: {type: "disabled"}` | off: one text block, no thinking block (`entrypoints/anthropic/serving.py` 604-607 sets `reasoning_effort: "none"`). |
| Messages `thinking: {type: "enabled", budget_tokens: 1024}`, `max_tokens` 3000 | capped: a thinking block of about 1,000 tokens (3,966 characters) then the answer (`serving.py` 608-609 sets `thinking_token_budget`). Under 1,024 → 400 (`budget_tokens: Field(ge=1024)`); not below `max_tokens` → 400. |
| Messages `output_config: {effort: "low"}` | thinking cut to 2,860 characters, against the whole 3,000-token allowance spent thinking at default (`stop_reason: "max_tokens"`, 10,274 characters, no answer). |

**Effort is honoured, coarsely, on this model:** `none` is off, and `low` and `medium` are one band that thinks about a fifth as long as the `xhigh` default on a long think (and no different on an easy one). Lulu's own default level is `low`, which the model takes; a person who picks `high` or `max` for this model is sent a 400 by its template.

**Time limits.** The *prime* prompt at `xhigh`, 4000 `max_tokens`, did not return within the 5-minute limit on two tries ("thinking did not stop within 5 minutes at the default effort"). The server was also working on my other probes at the time (a 31,000-token prefill and a window-filling request), so the time is not clean: the same level on the idle server answered *bat* in 3.0, 7.0 and 3.3 s, and the unbounded *prime* default answered in under 5 minutes twice before. Not retried a third time.

### Cost
- **`cached_tokens`: not reported by default.** `usage.prompt_tokens_details` is `null` in a non-streamed reply and absent from the streamed usage chunk (`chat-stream-usage.sse`). The server reports it only when launched with `--enable-prompt-tokens-details` (`entrypoints/openai/chat_completion/serving.py` 91-97 returns no details without the flag; the flag was not tried). Prefix caching itself works: a 16,008-token prompt sent twice raised `vllm:prompt_tokens_cached_total` by 15,680 the second time.
- **The reported prompt count includes the cached prefix.** The same two requests both reported `prompt_tokens` 16,008, the second with 15,680 of them served from the cache. Lulu's cut rules, which assume this, hold for vLLM.
- **Prefill speed** (uncached, one request on an idle server, `max_tokens` 1, thinking off): 4,372 tokens in 3.4 s (about 1,280 a second), 14,553 in 17.0 s (860), 29,344 in 50.0 s (590): it slows as the prompt grows. Decode ran at about 30 tokens a second on short replies (205 tokens in 7.0 s).

### Request quirks
- `strict: true` in a tool definition is accepted and the tool is called (`finish_reason: "tool_calls"`, arguments `{"city": "Paris"}`): not rejected, whether or not it is honoured (not tested). Tools work here because the server was launched with `--enable-auto-tool-choice --tool-call-parser qwen3_coder`.
- `Server` header: `uvicorn`, as predicted.
- The reasoning text is the `reasoning` field of the message (and `reasoning_content` is not sent), as the research above says.

### Not checked
The experimental Rust frontend; a server launched without a reasoning parser (the answer to `thinking_token_budget`, and so the real wording the fail-soft retry matches, is vLLM's source text, not a recording); `--enable-prompt-tokens-details`; the OOM (500) and queue-full (503) bodies; a model other than this one (its template's effort list, and whether it thinks by default); and the exact `strict` behaviour.

## Open for the live check
Answered on 2026-10-08 (see "Measured"): the "at least N" form is what the chat path answers; a prompt of exactly `max_model_len` with no `max_tokens` is a 400 ("max_tokens must be at least 1, got 0"); `/v1/messages/count_tokens` answers the overflow 400 for a prompt over the window while `/tokenize` counts it; `strict` in a tool definition is accepted; the `Server` header is `uvicorn`.

Still open:
- Rust frontend (`VLLM_USE_RUST_FRONTEND=1`): error envelope and whether `/v1/models` still carries `max_model_len`.
- The out-of-memory (500, engine dead) and queue-full (503) bodies: no safe way to provoke them on this server.
- A server launched without `--reasoning-parser`: the real answer to `thinking_token_budget` (the fail-soft retry's wording is the source's), and with `--enable-prompt-tokens-details`: the real `cached_tokens`.
- A second model: whether its template lists effort levels, and which.

## Fixtures
`sdk/providers/tests/fixtures/engines/vllm/` (paths in older sections of this file, `fixtures/vllm/…`, are relative to `sdk/providers/tests/fixtures/engines/`). Each has a `.provenance` sidecar.

`live`, from vLLM 0.31.0 on 2026-10-08 (`lulu engine check --record`, or `curl` where the check does not send the request):
- `models.json`, `tokenize.json`, `version.json`, `error-overflow.json` (all from `lulu engine check`); `count-anthropic.json` and `error-overflow-anthropic.json` (`lulu engine check` over the Messages protocol).
- `error-overflow-max-tokens.json`, `error-no-room.json` (a prompt of exactly the window, no `max_tokens`), `error-effort-unlisted.json` (`high` to this model's template), `error-effort-invalid.json` (a level vLLM's schema refuses), `chat-reasoning.json` (a default reply with the `reasoning` field and `reasoning_tokens`), `chat-stream-usage.sse` (the streamed usage chunk with no `prompt_tokens_details`).

Still from the source, at v0.30.0, because they could not be provoked:
- `error-oom.json` (engine dead, 500): `vllm/v1/engine/exceptions.py:12-21`.
- `error-busy.json` (503 queue full): `vllm/exceptions.py:145-157`.
