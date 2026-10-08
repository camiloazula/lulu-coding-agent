# LM Studio

Release read: LM Studio 0.4.25, Build 1 (2026-09-19, per https://lmstudio.ai/changelog/lmstudio)  ·  Repo: closed source (docs source: https://github.com/lmstudio-ai/docs; SDK: https://github.com/lmstudio-ai/lmstudio-js tag `release-247dabc`)  ·  Docs: https://lmstudio.ai/docs/developer

**Evidence grades.** The server is closed source. "Docs" below means lmstudio.ai documentation. "SDK" means the open lmstudio-js types at `release-247dabc` (they describe the app's prediction config but are not the HTTP server). "Bug report" means a user report in the official tracker https://github.com/lmstudio-ai/lmstudio-bug-tracker: real observed bodies, but **not** first-party and from earlier 0.4.x builds. Everything resting only on a bug report is repeated under "Open for the live check".

## Protocols served
- **OpenAI**: `GET /v1/models`, `POST /v1/chat/completions`, `/v1/responses`, `/v1/embeddings`, `/v1/completions` (docs: https://lmstudio.ai/docs/developer/openai-compat, "Supported endpoints").
- **Anthropic Messages**: `POST /v1/messages`, added in 0.4.1 (docs: https://lmstudio.ai/docs/developer/anthropic-compat; https://lmstudio.ai/docs/developer/api-changelog "LM Studio 0.4.1"). **No `/v1/messages/count_tokens`** is documented (the Anthropic page lists only `/v1/messages`).
- **Native v1**: `POST /api/v1/chat`, `GET /api/v1/models`, `POST /api/v1/models/load`, `/unload`, `/download`, `/download/status` (docs: https://lmstudio.ai/docs/developer/rest).
- **Native v0 (legacy)**: `GET /api/v0/models`, `GET /api/v0/models/{model}`, `POST /api/v0/chat/completions`, `/completions`, `/embeddings` (docs: https://lmstudio.ai/docs/developer/rest/endpoints, marked "Heads Up ... now has a v1 REST API").
- Default port 1234 (all docs examples).

## How to recognise it
1. `GET /api/v1/models` returns `{"models":[{"type","publisher","key","display_name",...,"loaded_instances":[...],"max_context_length",...}]}` (docs: https://lmstudio.ai/docs/developer/rest/list). Unique shape; best signal.
2. `GET /api/v0/models` returns `{"object":"list","data":[{..."compatibility_type","state":"loaded"|"not-loaded","max_context_length"}]}` (docs: rest/endpoints).
3. `GET /v1/models` `owned_by: "organization_owner"` for every model (bug reports #1998, #1323, #2139 show server-logged responses; not in docs).
4. `X-Powered-By: Express` response header (bug report #2322 capture).
- **Trap: the server answers 200 to unknown paths and methods** (bug report #1323, and the log line `Unexpected endpoint or method. (GET /models). Returning 200 anyway` in #1998). A probe for another engine's endpoint (`/props`, `/api/ps`, `/api/version`) can return 200 here. Lulu must recognise engines by **response shape**, never by status alone, and should probe `/api/v1/models` before others.

## Limits
- **Enforced window: `GET /api/v1/models` -> `models[i].loaded_instances[j].config.context_length`** ("The maximum context length for the model in number of tokens", docs rest/list). **Per loaded instance**; a model can have several instances, each with its own `context_length` and `parallel` ("Maximum number of parallel predictions the instance can handle"). The `id` of the instance is what the OpenAI `model` field selects (instance `id` equals `key` in the docs example).
  - `loaded_instances: []` means **not loaded**. With Just-in-Time loading on (a server setting, docs https://lmstudio.ai/docs/developer/core/server/settings), the first request loads it with the model's saved or default settings; the default context length is 8k tokens since 0.4.16 Build 2 (changelog). Lulu cannot know the window until after the load; re-read `/api/v1/models` after the first request, or load explicitly.
  - Lulu can choose the window: `POST /api/v1/models/load {"model": ..., "context_length": N}` (docs https://lmstudio.ai/docs/developer/rest/load; response echoes `load_config.context_length` when `echo_load_config: true`), or per request on `POST /api/v1/chat` `context_length` only. The OpenAI and Anthropic endpoints cannot set it (docs rest overview, "Specify context length in the request": only `/api/v1/chat`).
  - The value the engine actually got can differ from the one requested: MLX "context auto-fit" overrides it to a memory-fitted value (bug reports #2191, #2250, #2318, #2404), and 0.4.24 fixed "the Loaded Instances UI showing an incorrect context length" (changelog). Read back after load.
  - `GET /api/v0/models`: the docs show only `max_context_length` and `state`. A `loaded_context_length` field for loaded models is **not** in first-party docs; third-party clients parse it as optional (Zed `crates/lmstudio/src/lmstudio.rs` `ModelEntry.loaded_context_length: Option<u64>`; Cline `LMStudioProvider.tsx` prefers `loaded_context_length ?? max_context_length`). Treat as unverified.
  - `GET /v1/models` carries **no** context length (bug report #2139 feature request; shape in #1998).
- **Training maximum**: `max_context_length` in `/api/v1/models` ("Maximum context length supported by the model") and `/api/v0/models` (docs rest/list, rest/endpoints). Never the window. The v0 chat response also has `model_info.context_length` (docs rest/endpoints, `POST /api/v0/chat/completions` example shows `4096`), which appears to be the loaded value; unverified.
- **Input limit**: none documented separately.
- **Output cap**: OpenAI `max_tokens` is the documented field (docs openai-compat/chat-completions "Supported payload parameters"); `max_completion_tokens` is not listed. `/api/v1/chat` uses `max_output_tokens` (docs rest/chat). Anthropic `max_tokens`. Default when omitted is **not documented**; the SDK's `maxTokens: false` means "predict as many tokens as it wants" (SDK `LLMPredictionConfig`; docs typescript parameters table).
- **What the window counts**: prompts + responses ("This will include both the prompts and the responses", SDK `packages/lms-shared-types/src/llm/LLMLoadModelConfig.ts` lines 7-14).

## Enforcement
- The app has a per-model **Context Overflow** policy: `stopAtLimit` (stop, `stopReason: "contextLengthReached"`), `truncateMiddle` ("Keep the system prompt and the first user message, truncate middle"), `rollingWindow` ("Maintain a rolling window and truncate past messages") (SDK `LLMPredictionConfig.ts` lines 3-20; `LLMPredictionStats.ts` 23-39). The OpenAI/Anthropic request bodies have no field for it, so the model's saved setting applies. **Which is the default at 0.4.25 is not confirmed** (an older lmstudio-js `lms-kv-config/src/schema.ts` defaulted to `truncateMiddle`, but that package is gone from the current tag). With either truncating policy the prompt is cut **silently**.
- Observed failure modes (bug reports, earlier builds):
  - Stop at Limit + `stream: true` on `/v1/chat/completions`: **HTTP 200**, SSE `event: error` with `Input does not fit in context length. The input has 31430 tokens, but the context length only supports 30000 tokens.` (#2322, 0.4.21). So the rejection is **up front on the prompt**, but arrives as a 200 stream.
  - GGUF path, prompt larger than the loaded context: HTTP 200 stream with **zero content deltas** and no error (#2339).
  - `The number of tokens to keep from the initial prompt is greater than the context length (n_keep: 8485 >= n_ctx: 8192). Try to load the model with a larger context length, or provide a shorter input.` (#2256 MLX, #2205), seen in logs and in client UIs.
  - `Context size has been exceeded.` aborting **all** parallel requests on a model when one fills the shared (unified) KV cache (#1757; a commenter suggests disabling Unified KV Cache). Same llama.cpp message as llamacpp.md.
- v0 responses report `stats.stop_reason` (`eosFound`, `maxPredictedTokensReached`, ...; docs rest/endpoints examples), and `finish_reason: "length"` pairs with `maxPredictedTokensReached` in the v0 completions example. What OpenAI `finish_reason` `contextLengthReached` maps to is not documented.

## Token counting
- **No HTTP count or tokenize endpoint** in any documented list (rest, rest/endpoints, openai-compat, anthropic-compat). Tokenization exists only in the SDKs over LM Studio's websocket protocol: `model.tokenize(text)` and `getContextLength()` (docs https://lmstudio.ai/docs/typescript/tokenization and .../model-info/get-context-length). Raw text; the docs show applying the template first for chats.
- After a request: OpenAI `usage.prompt_tokens`; `/api/v1/chat` `stats.input_tokens` ("Includes formatting, tool definitions, and prior messages in the chat", docs rest/chat); since 0.3.17 counts include system prompt and tool definitions (api-changelog).

## Error bodies
No error format is documented. 0.3.18 notes "Errors returned from streaming endpoints now follow the correct format expected by OpenAI clients" (api-changelog).

(a) Over the window (bug report #2322, 0.4.21, Stop at Limit, streaming): HTTP 200, `Content-Type: text/event-stream`:
```
event: error
data: {"error":{"message":"Input does not fit in context length. The input has 31430 tokens, but the context length only supports 30000 tokens."},"message":"Input does not fit in context length. The input has 31430 tokens, but the context length only supports 30000 tokens."}
```
Non-streaming body and status: unknown.

(b) Out of memory / capacity: nothing documented. Reports: MLX silently loads with a smaller context instead of failing (#2191); `Context size has been exceeded.` when the shared KV fills (#1757, #2201). 0.4.21 Build 2 "Improved llama.cpp model-load error messages" (changelog), text not published.

## Request quirks
- `tool_choice`: `"auto"`, `"none"`, `"required"` (required is "llama.cpp only") (api-changelog 0.3.15). Object form (named function) not documented. Anthropic `tool_choice: {"type":"any"}` appears in the docs example (anthropic-compat/messages).
- `stream_options.include_usage` supported since 0.3.18 (api-changelog).
- Reasoning: for gpt-oss, `choices.message.reasoning` / `choices.delta.reasoning` (api-changelog 0.3.23); `/v1/responses` `reasoning.effort`; `/api/v1/chat` `reasoning` = `off|low|medium|high|on`, which errors if the model does not support the value (docs rest/chat). Allowed values per model: `/api/v1/models` `capabilities.reasoning.allowed_options` (docs rest/list).
- `strict` on tools: undocumented.
- Auth: when "Require Authentication" is on, `Authorization: Bearer <token>` or `x-api-key` (docs anthropic-compat).
- JIT loading means a typo'd `model` may trigger a load rather than a 404 (docs server settings, "Just in Time Model Loading"); not confirmed.

## Open for the live check
1. Does `GET /api/v0/models` include `loaded_context_length` for a loaded model on 0.4.25? Does it equal `/api/v1/models` `loaded_instances[].config.context_length`?
2. Default Context Overflow policy on 0.4.25 for a freshly downloaded GGUF model and for MLX.
3. Over-window on `/v1/chat/completions` non-streaming: status code and exact body. Streaming: still 200 + `event: error`? Is the GGUF empty-stream case (#2339) still present?
4. Same for `/v1/messages`: error shape (Anthropic or OpenAI style)?
5. `finish_reason` / `stop_reason` when generation stops with `contextLengthReached`.
6. Default output cap when `max_tokens` is omitted.
7. Does `/v1/models` still report `owned_by: "organization_owner"`, and is `X-Powered-By: Express` still sent?
8. Does `max_completion_tokens` work or is it ignored?
9. With `parallel` > 1 and unified KV, is `loaded_instances[].config.context_length` the whole shared pool or per request?
10. OOM at load through the API: status and body.
11. What does `POST /v1/chat/completions` do with `reasoning_effort` for a model whose `/api/v1/models` `capabilities.reasoning.allowed_options` are only `off` and `on` (and for one that lists `low`, `medium`, `high`): is it ignored, an error, or mapped (`none` to off)? lulu keeps such a model's request unchanged until this is measured (#356, #222).

## Draft fixtures
In `fixtures/lmstudio/`:
- `api-v1-models.json`: `GET /api/v1/models`. docs: https://lmstudio.ai/docs/developer/rest/list (verbatim example).
- `api-v0-models.json`: `GET /api/v0/models`. docs: https://lmstudio.ai/docs/developer/rest/endpoints (verbatim example).
- `models.json`: `GET /v1/models`. bug report: lmstudio-bug-tracker #1998 (server log of the response), 0.4.15.
- `error-overflow.txt`: SSE error event for a prompt over the window. bug report: lmstudio-bug-tracker #2322, 0.4.21.
- No `count.json` (no count endpoint) and no `error-oom.json` (no documented or observed body).
