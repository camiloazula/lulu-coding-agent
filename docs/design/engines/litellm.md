# LiteLLM proxy

Release read: `v1.103.2`, published 2026-10-01 (latest non-prerelease; `v1.104.0-rc.*` / `v1.105.0-dev.*` ignored)  ·  Repo: https://github.com/BerriAI/litellm  ·  Docs: https://docs.litellm.ai

**Recommendation:** add a thin `litellm` adapter. The generic path already works in part: `GET <base>/models` returns a top-level `max_input_tokens` per model, the generic key list contains that key, and overflow messages from known upstreams still reach lulu inside LiteLLM's message. The adapter is still needed for four reasons:
1. The number's source is mixed. It can come from the operator's config, from a limit discovered from the upstream, from LiteLLM's cloud price map, or from a training maximum. The generic path would label it as the window the engine enforces. LiteLLM itself enforces no window by default.
2. `error.code` is always the HTTP status as a string (`"400"`), so lulu's code check never fires. LiteLLM's own `litellm.ContextWindowExceededError` marker is the reliable overflow signal, and it also covers upstream wordings that lulu's phrase list does not know.
3. `/utils/token_counter` and `/v1/messages/count_tokens` give a cl100k_base / ChatML estimate. They must never be offered as an exact count.
4. The upstream error body arrives as an escaped JSON string inside one message. Unwrapping it gives cleaner server words and keeps classification per field.

**Maintenance:** last stable `v1.103.2` (2026-10-01). Very actively maintained: stable releases come out weekly, `main` was pushed 2026-10-02, and the repo is not archived (`gh api repos/BerriAI/litellm`). The release-cycle page says "Support for older versions ends when new stable versions release weekly" (https://docs.litellm.ai/docs/proxy/release_cycle). No deprecation of the proxy was found. Two smaller notes:
- The `/v1/messages` route's docstring calls it a "BETA endpoint" and points to `/anthropic/v1/messages` (`litellm/proxy/anthropic_endpoints/endpoints.py` `anthropic_response()` L100-107).
- `expose_router_debug_in_errors` defaults to `True`. The code comment says it is "planned to flip to False (redact by default) in a future major release" (`litellm/__init__.py` L212-221).

LiteLLM is a gateway, not an inference engine. Every limit below is either a published fact, the operator's config, or something it read from the upstream. The window that is actually enforced lives in the upstream engine (vLLM, llama.cpp, Ollama, oMLX and so on).

## Protocols served

- **OpenAI Chat Completions:** `POST /v1/chat/completions`, also `/chat/completions` (`litellm/proxy/proxy_server.py` L11279, `chat_completion()` L11299).
- **OpenAI models:** `GET /v1/models` and `/models` (`model_list()` L10930-10934), plus `GET /v1/models/{model_id}` (L11158-11170).
- **Anthropic Messages:** `POST /v1/messages` (`litellm/proxy/anthropic_endpoints/endpoints.py` L95-100). This is the "unified" route. It translates the Anthropic shape to any provider, local OpenAI-compatible upstreams included: "All LiteLLM supported providers" (https://docs.litellm.ai/docs/anthropic_unified). `POST /v1/messages/count_tokens` (L264-332).
- **Native LiteLLM endpoints:**
  - `GET /model/info` and `/v1/model/info` (`proxy_server.py` L15370-15380)
  - `GET /v2/model/info` (`model_info_v2()` L14619)
  - `GET /model_group/info`
  - `POST /utils/token_counter` (L13295-13301)
  - `GET /utils/supported_openai_params`
  - `GET /health/readiness` (`litellm/proxy/health_endpoints/_health_endpoints.py` L1840)
  - Raw provider pass-throughs such as `/anthropic/*` (the docstring above).
- **Auth:** every model and LLM route has `Depends(user_api_key_auth)`. With a master key set, lulu must send `Authorization: Bearer <key>`.

## How to recognise it

Most to least reliable:

1. **Error message prefix `litellm.`** Every mapped exception prefixes its message, for example `litellm.ContextWindowExceededError:`, `litellm.BadRequestError:`, `litellm.APIError:` (`litellm/exceptions.py` L231, L556, L824). The body is `{"error":{"message","type","param","code"}}` with `code` as a numeric string (`litellm/proxy/_types.py` `ProxyException.to_dict()` L4137-4147).
2. **Response headers on LLM calls and their errors:** `x-litellm-version`, `x-litellm-call-id`, `x-litellm-model-id`, `x-litellm-response-cost`, among others (`litellm/proxy/common_request_processing.py` `get_custom_headers()` L1646-1747). The error path merges them in (`_handle_llm_api_exception()` L3571-3592). Open question: whether `GET /v1/models` carries them.
3. **`GET /v1/models` item shape:**
   - Each item has `"created": 1677610602` (`DEFAULT_MODEL_CREATED_AT_TIME`, `litellm/constants.py` L1824, overridable by env) and `"owned_by": "openai"` for every model, whatever the real provider (`proxy_server.py` L11083, L11136 pass `provider="openai"`; `litellm/proxy/utils.py` L8333).
   - Items may carry top-level `mode`, `max_input_tokens` and `max_output_tokens` (`litellm/types/proxy/model_listing.py` `ModelInfoResponse`).
   - `owned_by` alone is not distinctive. The fixed `created` together with `max_input_tokens` is.
4. **`GET /v1/model/info`** answers `{"data":[{"model_name","litellm_params","model_info"}]}` (`model_info_v1()`). It needs auth.
5. **`GET /health/readiness`** (no auth) answers `{"status":"healthy","db":"Not connected"}` (`_health_endpoints.py` L1840-1862). `litellm_version` appears only in `/health/readiness/details` (auth) or with `allow_public_health_readiness_details` (L1740-1758). Weak signal.

Server header: not settled from source. It is served by uvicorn (Open for the live check).

## Limits

### Enforced window

LiteLLM has none of its own. The upstream engine enforces the window, and LiteLLM relays it. What LiteLLM advertises:

- **`GET /v1/models` → `data[].max_input_tokens`** (and `max_output_tokens`), per public model name. Built in `create_model_info_response()` (`litellm/proxy/utils.py` L8312-8390). Precedence:
  1. **Widest configured or discovered value across the group's deployments** (`listing_info.max_input_tokens`, L8376-8380). "Widest" is chosen on purpose (L8268-8285).
  2. **Otherwise the cost-map entry** for the deployment's underlying model, or else for the listed name (`_resolve_listing_model_info()` L8242-8277).
  3. **Absent:** no key at all (`NotRequired`). Lulu then knows nothing.
  4. **Wildcard routes** (`openai/*`, `*`) skip the deployment lookup and use the cost map only (`Router.get_model_listing_info()` docstring, `litellm/router.py` L10194-10212).
- **`GET /v1/model/info` → `data[].model_info.max_input_tokens`**, plus `max_tokens` and `max_output_tokens`, per deployment (`model_info_v1()` L15380-15584). The merge in `_enrich_model_info_with_litellm_data()` (L13859-13926) is:
  - **Config `model_info` keys win.**
  - **Discovered upstream limits** fill keys the config leaves `None`. They override the cost map.
  - **The cost map** (`litellm.get_model_info`) fills the rest (L13911-13924).

  `max_tokens` here is the legacy field. The cost map's spec says to set it to `max_output_tokens` if the provider gives one, else to `max_input_tokens` (`model_prices_and_context_window.json` L12-14). For discovered limits it is the context length. It is not a reliable window.
- **Discovered upstream limits** (new and important):
  - At startup and every 300 s, the proxy calls `GET <api_base>/v1/models` on each deployment whose provider is `hosted_vllm`, `openai`, `text-completion-openai` or `openai_like` (`MODEL_INFO_DISCOVERY_PROVIDERS`, `litellm/llms/openai_like/model_info.py` L15-17).
  - It runs on a scheduler at `proxy_server.py` L1414-1423 and `ProxyStartupEvent.refresh_model_info()` L9648-9651, which calls `Router.arefresh_model_info()` (`router.py` L10120-10181).
  - For the matching `id` it reads `max_model_len`, `context_length`, `max_input_tokens` and `max_output_tokens` (`_ModelCard`, `model_info.py` L28-51):
    - context = `max_model_len or context_length`
    - `max_input_tokens = min(max_input_tokens or context, context)`
    - `max_output_tokens = min(max_output_tokens or context, context)`
    - `max_tokens = context`
  - Against vLLM this is the real enforced `--max-model-len`. Against llama.cpp, Ollama's `/v1`, or LM Studio's `/v1`, nothing matches at top level, so nothing is discovered.
  - Cache TTL is 2×300 s. A failure is cached for 60 s (L86-91; `router.py` L986-989).
- **Ollama deployments** (`ollama/`, `ollama_chat/`) not in the static map use `POST <api_base>/api/show` and take the first `model_info` key containing `context_length`. That is the GGUF **training maximum**, not `num_ctx` (`litellm/llms/ollama/common_utils.py` `_get_max_tokens()` L161-168, `get_runtime_model_info()` L170-216).
- **Meaning if absent:** neither the config, the discovery, nor the cost map knew the model. Lulu must fall back to its own defaults or the upstream's native endpoints, which LiteLLM does not proxy.

### Which number lulu may trust

The value in `max_input_tokens` has no source tag. Treat it as source **Advertised** (shown as unverified; `../engines.md`), never **Engine**, unless the operator vouches for it. It can be any of these:
- **Operator config:** trustworthy if the operator matched it to the upstream.
- **vLLM `max_model_len`:** the true enforced window.
- **The cost map:** for cloud models a published vendor fact, which the cloud API does enforce. For local models it is a stale guess. For example, `ollama/llama3.1` is listed at 8192 / 8192 / 8192 (`model_prices_and_context_window.json` L40738), which is neither Ollama's `num_ctx` nor Llama 3.1's 128k training maximum.
- **A family baseline from a "fallback generalization" rule:** for example Claude models get 200000 input / 64000 output (`fallback_generalizations` block, L60574). The rule "carries no pricing and only a conservative family-baseline context window" (`litellm/utils.py` `is_generalized_model_info()` L3091-3101).
- **A GGUF training maximum** (Ollama).

The proxy downloads the cost map from GitHub `main` at startup unless `LITELLM_LOCAL_MODEL_COST_MAP=True` (`litellm/__init__.py` L420-423; `litellm/litellm_core_utils/get_model_cost_map.py` L1-8). The value can therefore change without a release.

### Training maximum

LiteLLM never exposes `max_position_embeddings` or `n_ctx_train` as such. It reaches LiteLLM's numbers only through:
- Ollama `/api/show` (see above);
- the HuggingFace path in `litellm.get_max_tokens` / `_get_max_position_embeddings()`, which fetches `huggingface.co/<model>/raw/main/config.json` for the `huggingface` provider only (`litellm/utils.py` L5306-5334, L5678-5700, and L5817-5830 in `_get_model_info_helper`). That value goes into `max_tokens` with `max_input_tokens=None`.

### Input limit

`max_input_tokens` is the only input limit. It is also the field the opt-in pre-call check compares against (see Enforcement).

### Output cap

- **Advertised:** `max_output_tokens` (cost map, config, or discovered). For discovered vLLM limits it equals the whole window, not an output default (`model_info.py` L40-47).
- **In the Anthropic-shaped list:** the field is named `max_tokens` (`litellm/llms/anthropic/common_utils.py` `_anthropic_model_entry()` L1729-1730).
- **Default when `max_tokens` is omitted on `/v1/chat/completions` to an OpenAI-compatible upstream** (`hosted_vllm`, `openai`, `lm_studio` and so on): LiteLLM adds none. `max_tokens` and `max_completion_tokens` pass through as sent (`litellm/llms/openai/chat/gpt_transformation.py` `get_supported_openai_params()` L144-176, `_map_openai_params()` L196-218), so the upstream's own default applies.
- **Two exceptions:**
  - `litellm --max_tokens N` **overwrites** `max_tokens` on every request (`litellm/proxy/proxy_cli.py` L734; `common_request_processing.py` L2003-2004).
  - A deployment-level `litellm_params.max_tokens` acts as a default the request overrides (`router.py` L3624-3630: `{**litellm_params, ..., **kwargs}`).

### What the window counts

It depends on the upstream. LiteLLM's own pre-call check counts the prompt only (see Enforcement).

## Enforcement

- **Default: relay only.** The request goes upstream. The upstream's rejection or truncation is mapped and relayed.
  - An upstream `finish_reason` is passed through. `"length"` becomes `stop_reason:"max_tokens"` on `/v1/messages` (`litellm/llms/anthropic/experimental_pass_through/adapters/transformation.py` L1410-1419).
  - A silent truncation by the upstream (for example Ollama) stays silent.
- **Opt-in rejection up front:** `router_settings.enable_pre_call_checks: true` (default `False`, `router.py` L758, L819, L877).
  - For each deployment it reads `max_input_tokens`: config, then discovered, then cost map (`get_router_model_info()` L10446-10570, merge L10562-10568).
  - It counts the **prompt only** with LiteLLM's estimator. `max_tokens` is not added.
  - If `input_tokens > max_input_tokens` it drops the deployment (`_pre_call_checks()` L12205-12290). If none remain, it raises `ContextWindowExceededError` "No models have context window large enough for this call." (L12360-12379).
  - Docs: https://docs.litellm.ai/docs/routing ("Pre-Call Checks").
  - So a LiteLLM-side overflow is only as accurate as the advertised number and the cl100k estimate.
- **Fallbacks and retries:**
  - `context_window_fallbacks` can reroute an overflow to another model group (`router.py` L7269-7301).
  - Other errors go through the normal retries and fallbacks. `num_retries` defaults to `openai.DEFAULT_MAX_RETRIES` (L1032-1036).
  - Single-deployment groups are not cooled down by default (`litellm/router_utils/cooldown_handlers.py` L144-152).
  - With several deployments, cooldowns can turn later requests into HTTP **429** "No deployments available": `ProxyException.__init__` rewrites the code to 429 (`_types.py` L4130-4133).

## Token counting

- **`POST /utils/token_counter`** (auth) (`proxy_server.py` `token_counter()` L13295-13418).
  - Request (`TokenCountRequest`, `_types.py` L3676-3690):
    - `model` (a proxy model name)
    - `prompt` (raw text) **or** `messages` (chat)
    - optional `tools`, `system`, and `contents` (Gemini)
  - Response (`TokenCountResponse`, `litellm/types/utils.py` L4261-4275): `{total_tokens, request_model, model_used, tokenizer_type, original_response, error, error_message, status_code}`.
  - **Not the upstream's chat template.** `messages` are counted the OpenAI ChatML way: 3 tokens per message, plus each string field, plus 1 per `name`, plus 3 for reply priming. Tool definitions are counted by `_format_function_definitions` + 9 (`litellm/litellm_core_utils/token_counter.py` `_MessageCountParams` L374-396, `token_counter()` L399-470, `_count_messages()` L499-546, `_count_extra()` L549-580).
  - Tokenizer (`litellm/utils.py` `_select_tokenizer_helper()` L2258-2277, `huggingface_tokenizer_kind()` L2287-2297):
    - `model_info.custom_tokenizer` (a HuggingFace repo) if configured (docs: https://docs.litellm.ai/docs/proxy/configs, "custom_tokenizer");
    - otherwise HuggingFace llama3 / llama2 / cohere / claude tokenizers, chosen by a name substring (`llama-3`, `llama-2`, ...);
    - otherwise **tiktoken `cl100k_base`** (`litellm/litellm_core_utils/default_encoding.py` L56-59).
    - So a Qwen or Mistral model behind `hosted_vllm` is counted with cl100k_base: **an estimate**.
  - Text over 4,000,000 characters is counted from 16 samples and extrapolated (`token_counter.py` L583-604; `litellm/constants.py` L429-434, L336).
  - `model_used` is the deployment's `litellm_params.model` without its provider prefix (L13348-13352).
  - `call_endpoint` (a query parameter, default `false`) routes to a provider counting API: Anthropic, OpenAI `/v1/responses/input_tokens`, Vertex, Bedrock, Gemini. The OpenAI counter applies only when the provider is `openai` and an API key is set. On error it falls back to the local estimate unless `disable_token_counter` is set (`_try_provider_token_count()` L13236-13283; `litellm/llms/openai/responses/count_tokens/token_counter.py` L26-110).
- **`POST /v1/messages/count_tokens`** (auth) takes an Anthropic-shaped body (`model`, `messages`, `tools`, `system`). It answers `{"input_tokens": N}`, calling the same function with `call_endpoint=True` (`anthropic_endpoints/endpoints.py` L264-332; docs https://docs.litellm.ai/docs/anthropic_count_tokens). For `hosted_vllm` / `ollama` / `lm_studio` deployments no provider counter applies, so the result is the same local estimate.
- **Verdict for lulu:** no exact count endpoint for local upstreams. Do not offer either endpoint as exact. An adapter may treat it as an estimate at best, which lulu can already do itself.

## Error bodies

**Non-streaming envelope** (all OpenAI routes): HTTP status = the exception's status. The body is built by `openai_exception_handler()` (`proxy_server.py` L1727-1739) from `ProxyException.to_dict()` (`_types.py` L4137-4147):

```python
error_dict = {"message": self.message, "type": self.type, "param": self.param, "code": self.code}  # code = str(HTTP status)
return JSONResponse(status_code=status_code, content={"error": error_dict}, headers=headers)
```

`_handle_llm_api_exception()` (`common_request_processing.py` L3537-3669) sets:
- the status from the exception's `status_code` when it is between 400 and 599, else 500;
- `type` from `openai_error_type()`: the exception's own `type`, else `invalid_request_error` for status < 500, `internal_server_error` for status ≥ 500, with special cases for 401/403/429;
- `param` from `openai_error_param()`, which gives `null` when absent (`litellm/proxy/common_utils/openai_error_payload.py` L39-57);
- the message, run through `redact_internal_details_from_client_message()` (`litellm/_logging.py` L130-135).

`openai_code` (for example the upstream's `context_length_exceeded`) is stored but **not serialized**. `error.code` is always the status string.

**How the message is built** for OpenAI-compatible upstreams (`hosted_vllm`, `lm_studio`, `llamafile`, `openai`, `litellm_proxy`, ...; dispatch at `exception_mapping_utils.py` L2454-2461):
- The upstream's raw response text becomes the provider exception's message (`litellm/llms/custom_httpx/llm_http_handler.py` `_handle_error()` L6175-6206 → `OpenAIGPTConfig.get_error_class()` L713-718).
- `_map_openai_exception()` then classifies it (`litellm/litellm_core_utils/exception_mapping_utils.py` L270-519).

### (a) Over the window

When the upstream text contains any of LiteLLM's known substrings, the result is `ContextWindowExceededError`, HTTP **400**, type `invalid_request_error` (`is_error_str_context_window_exceeded()` L77-108, raise at L312-319; class `litellm/exceptions.py` L534-556). The known substrings:
- "this model's maximum context length is"
- "exceeds the available context size" (llama.cpp)
- "is longer than the model's context length"
- "input tokens exceed the configured limit"
- "current length is … while limit is" (Cerebras)
- "maximum input length is … tokens"
- and others in the same function.

Message chain: `litellm.ContextWindowExceededError: litellm.BadRequestError: ContextWindowExceededError: Hosted_vllmException - <raw upstream body>`. With default settings the router appends:
- `\nmodel=<group>. context_window_fallbacks=None. fallbacks=None.\n\nSet 'context_window_fallback' - https://docs.litellm.ai/docs/routing#fallbacks` (`router.py` L7295-7301);
- `. Received Model Group=<group>\nAvailable Model Group Fallbacks=None` (L7386-7388).

See `fixtures/litellm/error-overflow.json`.

If no substring matches, an upstream 400 becomes `litellm.BadRequestError: Hosted_vllmException - <raw>`, still HTTP 400, and the upstream text is still inside (L418-426).

LiteLLM's own pre-call rejection: HTTP 400, message `litellm.ContextWindowExceededError: litellm.BadRequestError: litellm._pre_call_checks: Context Window exceeded for given call. No models have context window large enough for this call.\nModel=…, Max Input Tokens=…, Got=…` (`fixtures/litellm/error-overflow-precall.json`).

### (b) Out of memory or capacity

LiteLLM has no OOM type. The upstream status is mapped:
- 500 → `litellm.InternalServerError: InternalServerError: <P>Exception - <raw>`, type `internal_server_error`, code `"500"` (`exceptions.py` L759-790);
- 502 → `BadGatewayError`;
- 503 → `litellm.ServiceUnavailableError: …`, code `"503"`;
- 504 → `Timeout`;
- any other status (for example **507**) → `litellm.APIError: APIError: <P>Exception - <raw>`, status preserved, type `internal_server_error` (`exception_mapping_utils.py` L418-509; `exceptions.py` L810-832).

The upstream wording survives inside the message. Two text checks run before the status mapping:
- Text containing "rate limit", "service tier capacity exceeded", or a bare "429" on a 429 becomes a **429** `RateLimitError` (L40-74, L303-311).
- "Request too large" also becomes 429 (L387-395).

See `fixtures/litellm/error-oom.json` (upstream body illustrative).

### Streaming

- **Error before the first chunk:** returned as a normal JSON error with that status, not SSE. The upstream call raises before streaming starts, or the first SSE chunk is an error, which `create_response()` turns into `JSONResponse(status_code=…, content={"error": …})` (`common_request_processing.py` L949-1004).
- **Error after chunks were sent** (`/v1/chat/completions`): one frame `data: {"error": {"message", "type", "param", "code"}}\n\n` with **no `data: [DONE]`** (`proxy_server.py` `async_data_generator()` L9557-9565). Details:
  - `type` is `getattr(e,"type","None")`, so it can be `null` or the string `"None"`.
  - `code` is the status string.
  - Mid-stream 5xx failures are wrapped as `litellm.MidStreamFallbackError: …`, with the upstream status or else 503 (`litellm/litellm_core_utils/streaming_handler.py` L2271-2319; `exceptions.py` L1119-1190).
  - Mid-stream 4xx is raised as is.
  - See `fixtures/litellm/stream-error.txt`.
- **Anthropic route errors:** `{"type":"error","error":{"type":<by status: 400 invalid_request_error, 413 request_too_large, 429 rate_limit_error, 500 api_error, 529 overloaded_error, else api_error>,"message":…}}`, plus `request_id` if the client sent `x-request-id` (`anthropic_endpoints/endpoints.py` L40-58; `litellm/anthropic_interface/exceptions/exception_mapping_utils.py` L15-24, `create_error_response()`, `transform_to_anthropic_error()`). See `fixtures/litellm/error-overflow-messages.json`. Anthropic SSE streams use `serialize_error` → `data: {"error": proxy_exc.to_dict()}` (`common_request_processing.py` L3930-3932).

### How lulu's current classifier (`sdk/providers/src/http/error.rs`) fares

- **Overflow:** `code == "400"`, so the code check never fires. The message check does fire when the embedded upstream text has one of lulu's phrases ("maximum context", "maximum model length", "exceeds the available context", ...). The pre-call message matches through "context window" + "exceed" (lowercased).
- **Failure risk:** an upstream wording LiteLLM recognises but lulu does not. Example: Cerebras "Current length is X while limit is Y". LiteLLM still marks it `litellm.ContextWindowExceededError`, which lulu does not check.
- **Merged fields:** LiteLLM puts the whole upstream JSON into one message string. Lulu's "judge each field separately" guard (`is_context_overflow` doc comment) is therefore defeated: the upstream's `code`, `type` and advice text all sit in one field. oMLX's prefill guard is still safe, because the OOM check runs first and matches "memory guard".
- **OOM:** 507 is preserved, and the phrases survive inside the message, so this works.

## Request quirks

- **`drop_params`:** a parameter outside the provider's supported list raises `litellm.UnsupportedParamsError` (HTTP 400) unless `drop_params` is enabled: `litellm_settings: drop_params: true`, or `drop_params` per request or deployment (`litellm/utils.py` `_check_valid_arg()` L3626-3640; `exceptions.py` L944-962). For OpenAI-compatible upstreams the supported list is broad: `max_tokens`, `max_completion_tokens`, `stream_options`, `tools`, `tool_choice`, `parallel_tool_calls`, `response_format`, `reasoning_effort`, ... (`gpt_transformation.py` L144-176). `hosted_vllm` adds `reasoning_effort` and `thinking` (`litellm/llms/hosted_vllm/chat/transformation.py` `get_supported_openai_params()` L80-83).
- **`max_completion_tokens`** passes through unchanged to OpenAI-compatible upstreams. No mapping to `max_tokens` was found for `hosted_vllm` / `openai`, so the upstream must accept it.
- **`strict` tools:** for `hosted_vllm`, `strict` and `additionalProperties` are silently stripped from tool schemas, and `custom` tools are converted to function tools (`hosted_vllm/chat/transformation.py` `map_openai_params()` L85-99).
- **`thinking`:** `{"type":"enabled","budget_tokens":N}` becomes `reasoning_effort` for `hosted_vllm` (L101-107).
- **`stream_options`:** on `acompletion` streams, the proxy adds `stream_options.include_usage=true` upstream when every deployment supports it. It then strips the injected usage-only chunk if the client did not ask for it (`common_request_processing.py` `_stream_usage_tracking_updates()` L475-503; `proxy_server.py` L9439-9446). `general_settings.always_include_stream_usage: true` forces usage for every client. Sending `include_usage: true` yourself always works.
- **`max_tokens` on `/v1/messages`** is a required positional argument of the Anthropic handler (`litellm/llms/anthropic/experimental_pass_through/messages/handler.py` L424). The docs also list it as required (https://docs.litellm.ai/docs/anthropic_unified).
- **No knob sets the upstream's context size.** Extra body fields reach the upstream only as provider-specific parameters, and not all of them pass through (Open).

## Open for the live check

1. Does `GET /v1/models` carry a `server` header and any `x-litellm-*` headers? What exactly is the `server` header (uvicorn)?
2. For a `hosted_vllm` deployment against vLLM, does `/v1/models` show the discovered `max_input_tokens` right after startup? Does it include `mode`? Does `_add_path_to_api_base` handle an `api_base` ending in `/v1` without producing `/v1/v1/models`?
3. The exact overflow message tail with default proxy settings: are the `context_window_fallbacks=None…` and `Received Model Group=…` suffixes both present? Is a Docker/proxy default for `num_retries` added?
4. Does `/v1/messages` to a non-Anthropic upstream produce the same `litellm.ContextWindowExceededError` message chain inside the Anthropic envelope?
5. What does `/v1/messages` return when `max_tokens` is omitted: a 400 or a 500 (`TypeError`)?
6. For an `ollama_chat/<model>` deployment not in the static map, does `/v1/models` advertise the `/api/show` training maximum? Which `api_base` does `get_model_info` use when called without one from the listing?
7. Do the lulu native probes (`<root>/api/tags`, `/api/v1/models`, `/api/v0/models`, `/props`) all 404 on the proxy? Could any be caught by a pass-through route?
8. Is the `/utils/token_counter` count for `"Hello, how are you?"` 13 (cl100k + ChatML overhead), as hand-computed in `count.json`?
9. Is the mid-stream error frame's `type` `null` or the string `"None"` for real upstream failures, and does a `[DONE]` follow in practice?
10. Does `max_completion_tokens` reach vLLM, llama.cpp and Ollama upstreams unchanged, or is it rewritten anywhere for `openai/` deployments?

## Draft fixtures

All under `fixtures/litellm/`, each with a `.provenance` sidecar:
- `models.json`: `GET /v1/models` with one discovered-vLLM entry and one cost-map entry. Source: `litellm/proxy/utils.py` `create_model_info_response()`@v1.103.2.
- `models-anthropic.json`: `GET /v1/models` with an `anthropic-version` header. Source: `litellm/llms/anthropic/common_utils.py` L1716-1762@v1.103.2.
- `model-info.json`: `GET /v1/model/info`, trimmed. Source: `litellm/proxy/proxy_server.py` `model_info_v1()` / `_enrich_model_info_with_litellm_data()`@v1.103.2.
- `count.request.json` and `count.json`: `POST /utils/token_counter`. Source: `proxy_server.py` `token_counter()`, `litellm/types/utils.py` `TokenCountResponse`@v1.103.2.
- `count-anthropic.json`: `POST /v1/messages/count_tokens`. Source: `anthropic_endpoints/endpoints.py` L264-332@v1.103.2.
- `error-overflow.json`: upstream overflow relayed (400). Source: `exception_mapping_utils.py`, `exceptions.py`, `_types.py`@v1.103.2. The embedded upstream text is from LiteLLM's own test.
- `error-overflow-precall.json`: LiteLLM's opt-in pre-call rejection (400). Source: `router.py` `_pre_call_checks()`@v1.103.2.
- `error-overflow-messages.json`: the same overflow on `/v1/messages`. Source: `anthropic_endpoints/endpoints.py` L40-58@v1.103.2.
- `error-oom.json`: upstream 507 relayed. Source: `exception_mapping_utils.py` else-branch + `APIError`@v1.103.2. The upstream text is illustrative.
- `stream-error.txt`: mid-stream SSE error frame. Source: `proxy_server.py` `async_data_generator()` L9557-9565@v1.103.2. The message is illustrative.
