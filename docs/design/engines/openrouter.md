# OpenRouter

Release read: hosted service, no source release. API `v1` (path-selected, no version headers or date pinning: https://openrouter.ai/docs/api_reference/versioning); OpenAPI spec https://openrouter.ai/openapi.json, `openapi: 3.1.0`, `info.version: "1.0.0"`, single server `https://openrouter.ai/api/v1`; newest API changelog entry "August 19, 2026" (https://openrouter.ai/docs/changelog). All docs read 2026-10-02 (pages via `https://openrouter.ai/docs/<page>.md` and the full dump `https://openrouter.ai/docs/llms-full.txt`). No live API endpoint was called.  ·  Repo: none (closed service)  ·  Docs: https://openrouter.ai/docs

**Recommendation: lulu needs its own (thin) `openrouter` adapter; the generic OpenAI-compatible path talks to it but gets the limits and errors wrong.** The reasons:
1. **Limits.** The generic path takes the model's top-level `context_length`, which is the catalog maximum ("Maximum context window size in tokens"). A request is routed to one provider endpoint, and that endpoint's `context_length` can be smaller, while its `max_prompt_tokens` can cap input separately. The generic path also drops the output cap (`top_provider.max_completion_tokens`, or the per-endpoint `max_completion_tokens`). Routing variants such as `:nitro` and `:floor` never appear in the list, so a lookup by id finds nothing for them. `GET /model/{author}/{slug}` resolves variants and aliases.
2. **Silent truncation.** Every endpoint with a context of 8,192 tokens or less runs middle-out context compression by default. Compression drops or truncates messages from the middle of the prompt. The adapter has to send `plugins: [{"id":"context-compression","enabled":false}]` on every request.
3. **Errors.** `error.code` is the numeric HTTP status, so the generic `code == "context_length_exceeded"` check never fires. The stable overflow signal is `error.metadata.error_type == "context_length_exceeded"` (or `error.error_type` on `/messages`). The generic classifier does not read that field. It only catches an overflow when the upstream provider's `message` happens to contain one of its phrases.
4. **Counting and OOM.** There is no count endpoint, so the adapter offers none. Usage is always reported in native-tokenizer counts. A hosted router has no OOM: capacity problems come back as typed 502/503/529/429 errors.

**Maintenance:** The service and API are active. The API changes continuously under `v1`, and breaking changes are announced in the changelog under a **Breaking** tag (https://openrouter.ai/docs/api_reference/versioning). Deprecations that touch fields lulu uses or could use:
- `max_tokens` is "deprecated, use max_completion_tokens" in the spec (`#/components/schemas/ChatRequest/properties/max_tokens`), though the Parameters page still documents both.
- `stream_options.include_usage` and `usage: {include: true}` are deprecated no-ops, because usage is now always included (https://openrouter.ai/docs/cookbook/administration/usage-accounting, `#/components/schemas/ChatStreamOptions`).
- `route` is deprecated (`#/components/schemas/DeprecatedRoute`).
- `include_reasoning` is a deprecated alias (https://openrouter.ai/docs/api_reference/parameters#include-reasoning).
- The `:extended` variant is deprecated and has no endpoints (https://openrouter.ai/docs/guides/routing/model-variants/extended).
- The old `transforms: ["middle-out"]` parameter appears nowhere in the current spec or docs. The feature is now the `context-compression` plugin.

Nothing marks `context_length`, `top_provider.*`, `per_request_limits`, or the `/endpoints` fields as deprecated.

## Protocols served
- **OpenAI Chat Completions** at `POST /api/v1/chat/completions`, the primary surface. "OpenRouter's request and response schemas are very similar to the OpenAI Chat API" (https://openrouter.ai/docs/api_reference/overview). Spec path `/chat/completions` (relative to server `https://openrouter.ai/api/v1`).
- **Anthropic Messages** at `POST /api/v1/messages`, spec path `/messages`, "Creates a message using the Anthropic Messages API format" (openapi.json `paths./messages.post`). For Claude Code, the Anthropic base URL is `https://openrouter.ai/api` (https://openrouter.ai/docs/cookbook/coding-agents/claude-code-integration). There is no `/messages/count_tokens` path in the spec. `MessagesRequest.required` is `["model","messages"]`, so `max_tokens` is optional, unlike upstream Anthropic.
- Also served: OpenAI Responses (`/api/v1/responses`), legacy `/api/v1/completions`, and the native catalog endpoints `GET /api/v1/models`, `GET /api/v1/model/{author}/{slug}`, `GET /api/v1/models/{author}/{slug}/endpoints`, `GET /api/v1/models/count` (counts models, not tokens), `GET /api/v1/models/user`, and `GET /api/v1/generation?id=` (openapi.json `paths`).

## How to recognise it
lulu's rule bans using the `openrouter.ai` host as a signal. The signals below come from the server's answers, most reliable first.
1. **`GET <base>/models` item shape.** Each item carries `canonical_slug`, `top_provider` (an object with `context_length`, `max_completion_tokens`, `is_moderated`), `pricing` (string prices: `prompt`, `completion`, `request`, `image`), `per_request_limits`, `architecture.tokenizer`/`instruct_type`, and `links.details` = `"/api/v1/models/<id>/endpoints"`. All of these except `pricing`'s inner keys are `required` in `#/components/schemas/Model`. The root carries `total_count` and `links.next` (both required in `#/components/schemas/ModelsListResponse`). Items have **no** `object`/`owned_by`, and the root has no `object: "list"`. That absence differs from every OpenAI-style server. The combination `canonical_slug` + `top_provider` + `links.details` is the cheapest strong test, and lulu's generic path already fetches this list.
2. **`X-Generation-Id` response header** on chat completions, completions, responses and messages (https://openrouter.ai/docs/api_reference/streaming, "The generation ID is returned in the `X-Generation-Id` response header for all endpoints").
3. **SSE keep-alive comment** `: OPENROUTER PROCESSING` (https://openrouter.ai/docs/api_reference/streaming#additional-information). It arrives only occasionally, so it is good confirmation but not a probe.
4. **Chat response fields.** `choices[].native_finish_reason`, `usage.cost`, `usage.is_byok` (https://openrouter.ai/docs/api_reference/overview#completionsresponse-format), and `id` prefixed `gen-` (same page's example, `"id": "gen-xxxxxxxxxxxxxx"`; mid-stream example `"id":"gen-abc123"`). Caveat: the spec's `ChatResult` example uses `"id": "chatcmpl-123"` and its schema has no `provider` property. The docs show a top-level `provider` only on mid-stream error chunks (https://openrouter.ai/docs/api_reference/errors-and-debugging#mid-stream-errors). Treat `gen-` and `provider` as weak signals until a live check confirms them.
5. **Error envelopes** with a numeric `error.code` equal to the HTTP status plus `error.metadata.error_type` from the closed `ApiErrorType` enum (`#/components/schemas/ApiErrorType`). These are distinctive but only appear on failure.

## Limits
- **Enforced window.** It is per provider endpoint, and the API has no per-request "routed window" field:
  - `GET /api/v1/models/{author}/{slug}/endpoints` → `data.endpoints[].context_length` (integer, required) is each provider's total window. `#/components/schemas/PublicEndpoint`.
  - The provider-integration contract defines it: "`max_context_length` (text), the total context window: input and output tokens combined" (https://openrouter.ai/docs/guides/community/for-providers).
  - The request goes to whichever endpoint routing picks. By default that is price-weighted load balancing with fallbacks (https://openrouter.ai/docs/guides/routing/provider-selection#price-based-load-balancing-default-strategy). The window that actually applies is therefore the chosen endpoint's.
  - The safe value for lulu is the **minimum `context_length` over the endpoints that can be chosen**: `status == 0`, filtered by any `provider.only/order/ignore` lulu sends. The alternative is pinning a provider and using its number.
  - `GET /api/v1/models` → `data[].context_length` ("Maximum context window size in tokens", https://openrouter.ai/docs/guides/overview/models#model-object-schema) and `data[].top_provider.context_length` ("Provider-specific context limit", "Configuration details for the primary provider") are summaries. The top-level number is the model-level maximum, and the docs do not say it equals the smallest endpoint window. `context_length` is nullable in the spec (`"type": ["integer","null"]`), and so is `top_provider.context_length`. When null, the value is unknown: lulu must not fall back to a default (https://openrouter.ai/docs/api_reference/versioning#nullable-response-fields, "Read `null` as 'not set'").
  - Catalog variants (`:free`) are separate entries with their own `context_length`, and "a `:free` entry can have a shorter context window than its base". Do not strip the suffix (https://openrouter.ai/docs/guides/routing/model-variants/overview). Routing variants (`:nitro`, `:floor`, …) are never list entries and inherit the base model's numbers (same page). `GET /api/v1/model/{author}/{slug}` resolves both, plus aliases (https://openrouter.ai/docs/guides/overview/models#single-model-lookup).
  - `~author/family-latest` ids report the current target's numbers (llms-full "Latest Model Resolution", https://openrouter.ai/docs/guides/routing/routers/latest-resolution).
- **Training maximum.** Not exposed. OpenRouter publishes only served limits. `hugging_face_id` (nullable, `#/components/schemas/Model`) points at an HF repo whose config would hold `max_position_embeddings`, but lulu should not fetch it. No OpenRouter field is a training maximum, and `context_length` is not one either.
- **Input limit.** It is separate and optional:
  - `endpoints[].max_prompt_tokens` (integer or null, required key; `#/components/schemas/PublicEndpoint`). Providers declare `max_prompt_length` "only when it differs from the context window" (https://openrouter.ai/docs/guides/community/for-providers).
  - Also `data[].per_request_limits.prompt_tokens` on the model ("Maximum prompt tokens per request"; `#/components/schemas/PerRequestLimits`, object or null). The Models page describes the same field as "Rate limiting information (null if no limits)".
- **Output cap.**
  - `top_provider.max_completion_tokens` and `endpoints[].max_completion_tokens` (nullable). "Input and output tokens share the model's context window, so `max_completion_tokens` is a ceiling for `max_tokens`, not a guaranteed output size" (https://openrouter.ai/docs/guides/overview/models#top-provider-object).
  - Also `per_request_limits.completion_tokens`.
  - On the request side, `max_tokens`/`max_completion_tokens` accept "1 or above … The maximum value is the context length minus the prompt length" (https://openrouter.ai/docs/api_reference/parameters#max-tokens). Overview comment: `max_tokens?: number; // Range: [1, context_length)`.
  - **Default when omitted: not documented as a number.** The docs only say a "default output limit" exists (https://openrouter.ai/docs/guides/features/service-tiers) and that billing pre-holds "up to a fixed per-request cap (the cap is used when `max_tokens` is not set)" (https://openrouter.ai/docs/api_reference/limits#in-flight-spending-budget). Presumably the provider's default applies. Unconfirmed.
  - Reasoning tokens count against `max_tokens` on most providers (https://openrouter.ai/docs/guides/best-practices/reasoning-tokens#reasoning-tokens-and-max_tokens).
- **What the window counts: prompt + generated.** The typed error reads "The combined input and output tokens exceed the model's context window" (https://openrouter.ai/docs/api_reference/errors-and-debugging#token-and-length-limits). Compression is sized on "total required tokens (input + completion)" (https://openrouter.ai/docs/guides/features/message-transforms).

## Enforcement
- **Silent truncation (the important case).**
  - "All OpenRouter endpoints with 8k (8,192 tokens) or less context length will default to using context compression. To disable this, pass `plugins: [{"id": "context-compression", "enabled": false}]`" (https://openrouter.ai/docs/guides/features/message-transforms).
  - Compression "work[s] by removing or truncating messages from the middle of the prompt, until the prompt fits". When the message count is over a provider limit (Claude: 100000 messages), it keeps half from the start and half from the end.
  - With compression enabled, OpenRouter may even **switch to another model** whose context is at least half the required tokens, or else to "the model with the highest available context length" (same page).
  - The plugin schema confirms it: `enabled` "Defaults to true", engine enum `["middle-out"]` (`#/components/schemas/ContextCompressionPlugin`, `ContextCompressionEngine`).
  - The only way to see it after the fact is the opt-in header `X-OpenRouter-Metadata: enabled`. The response's `openrouter_metadata.pipeline[]` then carries `{"type":"context_compression","name":"context-compression","data":{"engine":"middle-out","input_type":"messages","original_count":42,"compressed_count":30}}` (https://openrouter.ai/docs/guides/features/router-metadata#response-shape).
- **Rejection.**
  - "If context compression is disabled and your total tokens exceed the model's context length, the request will fail with an error message suggesting you either reduce the length or enable context compression" (https://openrouter.ai/docs/guides/features/message-transforms). The test is prompt + completion (`max_tokens`) against the window.
  - The typed error is `context_length_exceeded` → HTTP **400** (not 413; 413 `payload_too_large` is body size) (https://openrouter.ai/docs/api_reference/errors-and-debugging#token-and-length-limits).
  - Before commit it is a normal JSON error with that status. That covers failures raised before the request reaches a provider and "a non-2xx upstream status" at connection time (https://openrouter.ai/docs/api_reference/streaming#errors-before-the-response-is-committed).
  - The docs do not say whether OpenRouter counts the tokens itself and rejects up front, or forwards the request and relays the provider's 400. See open questions.
- **Fallback.** "Context length validation errors" can trigger fallback to the next model in `models`/`fallbacks` (https://openrouter.ai/docs/guides/routing/model-fallbacks#fallback-behavior). Provider-level fallback also runs before any token is sent (https://openrouter.ai/docs/api_reference/errors-and-debugging#pre-stream-errors).
- **Routing by `max_tokens`.** "If you set a `max_tokens`, then OpenRouter will only route to providers that support a response of that length" (https://openrouter.ai/docs/guides/routing/provider-selection). A large `max_tokens` narrows the endpoint set; one larger than every endpoint's cap presumably leaves no endpoint (404/503, unverified).
- **Window fills during generation.** `finish_reason: "length"` (normalized set `tool_calls, stop, length, content_filter, error`; https://openrouter.ai/docs/api_reference/overview#finish-reason). The mid-stream list also names "the context window fills up while producing output" as an error cause (https://openrouter.ai/docs/api_reference/errors-and-debugging#mid-stream-errors).
- **Error turned into success (Responses API only?).** The errors page lists "Error code transformations": `context_length_exceeded` / `max_tokens_exceeded` / `token_limit_exceeded` / `string_too_long` → "Success", finish reason `length`. The table sits under the Responses API section, and the streaming page attributes it to "OpenAI Responses API" only (llms-full, Streaming → "API-specific behavior"). Whether Chat Completions ever does this is unconfirmed.

## Token counting
- **No count or tokenize endpoint** for Chat or Messages. The spec has no such path, and `/models/count` returns `{"data":{"count":150}}` (a model count). No docs page mentions `count_tokens`.
- **Usage is always returned, in native-tokenizer counts.**
  - "Usage data is always returned for non-streaming." When streaming, usage comes "exactly once in the final chunk before the [DONE] message". That chunk has a **non-empty** `choices` that repeats `finish_reason`. "Token counts are calculated using the model's native tokenizer" (https://openrouter.ai/docs/api_reference/overview, https://openrouter.ai/docs/api_reference/streaming#the-final-usage-chunk-chat-completions).
  - `stream_options.include_usage` and `usage.include` are deprecated no-ops (https://openrouter.ai/docs/cookbook/administration/usage-accounting).
- **After the fact.** `GET /api/v1/generation?id=<gen id>` returns `native_tokens_prompt`, `native_tokens_completion`, `native_tokens_reasoning`, `native_tokens_cached` ("as reported by provider") and `tokens_prompt`/`tokens_completion` (`#/components/schemas/GenerationResponse`). Elsewhere, `tokens_prompt`/`tokens_completion` "are OpenRouter's own token estimates, not the provider's token counters" (llms-full, Broadcast page, https://openrouter.ai/docs/guides/features/broadcast).
- **Pre-flight.** lulu can only estimate, or calibrate from the previous turn's `usage.prompt_tokens`. `architecture.tokenizer` names the tokenizer family (e.g. `"GPT"`, `"Claude"`, `"Llama3"`) and could pick a local estimator.

## Error bodies
The general shape (https://openrouter.ai/docs/api_reference/errors-and-debugging) is:
```ts
type ErrorResponse = { error: { code: number; message: string; metadata?: Record<string, unknown> } };
```
"The HTTP Response will have the same status code as `error.code`". Provider errors add `metadata.error_type` (typed) and `metadata.provider_code` (upstream code, omitted on 500s). On a 500, the `message` is masked.

**(a) Over the window.** Status 400, `error_type: "context_length_exceeded"`. The docs give **no literal message text** for this case. The envelope below is the documented provider-error shape (example on the same page: `{"error":{"code":429,"message":"Rate limit exceeded","metadata":{"error_type":"rate_limit_exceeded","provider_code":"rate_limited"}}}`) filled with the overflow row:
```json
{"error":{"code":400,"message":"<upstream or OpenRouter text, undocumented>","metadata":{"error_type":"context_length_exceeded","provider_code":"<upstream code>"}}}
```
- On `/messages`: `{"type":"error","error":{"type":"invalid_request_error","message":"…","error_type":"context_length_exceeded"},"request_id":"gen-…"}` (https://openrouter.ai/docs/api_reference/errors-and-debugging#anthropic-messages-apiv1messages).
- On `/responses`: `code: "invalid_prompt"` plus top-level `error_type`.

**(b) OOM / capacity.** A hosted router has no OOM. The analogues are:
- 502 `provider_unavailable` ("upstream provider returned an invalid or empty response"). Spec example `{"error":{"code":502,"message":"Provider returned error"}}`.
- 503 `provider_overloaded`, or "There is no available model provider that meets your routing requirements". Spec example `{"error":{"code":503,"message":"Service temporarily unavailable"}}`.
- 529 `{"error":{"code":529,"message":"Provider returned error"}}` (ProviderOverloadedResponse).
- 504 `timeout`; 524 `{"error":{"code":524,"message":"Request timed out. Please try again later."}}`.
- 429 `rate_limit_exceeded` with `Retry-After` (also possible on 503).
- 404 "No allowed providers are available for the selected model. Providers serving openai/gpt-4o-mini: openai, but your request's provider.only preference permits only: azure." (https://openrouter.ai/docs/guides/features/router-metadata#no-providers-available-404).
- 402 `{"error":{"code":402,"message":"This request would exceed your available credits given your current in-flight requests. …","metadata":{"reason":"in_flight_budget_exhausted","limit_source":"openrouter_in_flight_budget","remedy_hint":"…"}}}`. Variant `reason: "weight_exceeds_budget"`: the single request's `max_tokens`-based estimate is too big, so retrying will not help (https://openrouter.ai/docs/api_reference/limits#in-flight-spending-budget).
- Sources for statuses and examples: openapi.json `paths./chat/completions.post.responses.{502,503,524,529}` examples; https://openrouter.ai/docs/api_reference/errors-and-debugging#rate-limiting-and-availability.

**In-stream errors.** "OpenRouter sends you the HTTP `200 OK` status and headers as soon as the provider accepts the request"; every later failure is in the body (https://openrouter.ai/docs/api_reference/errors-and-debugging#mid-stream-errors). The SSE chunk:
```
data: {"id":"gen-abc123","object":"chat.completion.chunk","created":1234567890,"model":"openai/gpt-4o","provider":"OpenAI","error":{"code":429,"message":"Rate limit exceeded","metadata":{"error_type":"rate_limit_exceeded"}},"choices":[{"index":0,"delta":{"content":""},"finish_reason":"error"}]}
```
It "can be the first and only event in the stream" (https://openrouter.ai/docs/api_reference/streaming#errors-after-the-response-is-committed-mid-stream). Non-streaming, a 200 can carry `choices[0].finish_reason: "error"` with `choices[0].error` (and partial content), or "a `200 OK` whose JSON body holds only an `error` object and no `choices`".

**Docs conflict:** the Streaming page's mid-stream example has `"error":{"code":"server_error",…}` (a string) and `"provider":"openai"`, while the Errors page types `code: number`. Parse `code` as either.

**How lulu's generic classifier fares** (`sdk/providers/src/http/error.rs`):
- `is_context_overflow` reads `error.code` as a string, so a numeric `400` gives `""`, and it never looks at `metadata.error_type`. Overflow is caught only if the provider's `message` happens to contain a known phrase.
- `is_out_of_memory` never fires, which is correct.
- 429 is handled.
- Mid-stream `provider_overloaded` is caught as transient through the substring "overloaded" on the raw event.
- 502/503/529/504 fall to plain `Http` errors.

## Request quirks
- **Context compression.** Always send `"plugins":[{"id":"context-compression","enabled":false}]` so overflow is an error, not silent middle-out truncation (https://openrouter.ai/docs/guides/features/message-transforms). Optionally send `X-OpenRouter-Metadata: enabled` to audit routing and compression (https://openrouter.ai/docs/guides/features/router-metadata).
- **Output tokens.** `max_tokens` is marked deprecated in favour of `max_completion_tokens`, with the same semantics; "some providers enforce a minimum of 16" (`#/components/schemas/ChatRequest`). Setting `max_tokens` filters endpoints to those that can produce that many tokens and raises the in-flight credit hold. Send what is needed, not window − prompt.
- **Usage.** `stream_options.include_usage` (which lulu always sends) is accepted but deprecated and has no effect. The final usage chunk repeats `finish_reason` on a non-empty `choices`, so the decoder must not treat it as a second terminal event (https://openrouter.ai/docs/api_reference/streaming#the-final-usage-chunk-chat-completions).
- **SSE comments.** Lines starting `:` (`: OPENROUTER PROCESSING`) must be skipped. lulu's `sse.rs` already ignores comments.
- **`provider` object** (`#/components/schemas/ProviderPreferences`; https://openrouter.ai/docs/guides/routing/provider-selection): `order`, `only`, `ignore`, `allow_fallbacks` (default true), `require_parameters` (default false), `sort`, `quantizations`, `data_collection`, `zdr`, `max_price`, `preferred_min_throughput`, `preferred_max_latency`, `enforce_distillable_text`, `options`.
  - With `require_parameters: false`, a provider that does not support a parameter silently ignores it. Only `tools`, `response_format` and `verbosity` act as a soft routing preference.
  - `require_parameters: true` is the way to guarantee tools and `tool_choice` are honoured.
- **`tool_choice`.** Accepts `none | auto | required | {type:"function",function:{name}}` plus server-tool choices (`#/components/schemas/ChatToolChoice`). Per endpoint, `supports_tool_choice` = `{none, auto, required, function}` booleans say which values "passed testing" (`#/components/schemas/ToolChoiceSupport`). `tool_choice` in `supported_parameters` only means the parameter is accepted.
- **Reasoning.** The `reasoning` object takes `effort` (`max|xhigh|high|medium|low|minimal|none`) or `max_tokens`, plus `exclude` and `enabled`. `reasoning_effort` is a shorthand (https://openrouter.ai/docs/guides/best-practices/reasoning-tokens#controlling-reasoning-tokens; `#/components/schemas/ChatRequest/properties/reasoning`). Per-model defaults are in `data[].reasoning` (`default_effort`, `supported_efforts`, `mandatory`; `#/components/schemas/Model` example).
- **Unsupported parameters** are ignored, not rejected: "If the chosen model doesn't support a request parameter … then the parameter is ignored" (https://openrouter.ai/docs/api_reference/overview).
- **`/models` list.** Defaults to text-output models only. Without `offset`/`limit` it returns the full list (https://openrouter.ai/docs/guides/overview/models#query-parameters). `GET /api/v1/models/user` (bearer) filters by the account's provider, privacy and guardrail settings, which is closer to what can actually serve lulu's key.
- **Sticky routing.** `session_id` routes all requests of a session to the same provider "to maximize prompt cache hits" (`#/components/schemas/ChatRequest/properties/session_id`). As a side effect it keeps the enforced window stable across turns.
- **Retry-After** on 429/503 (and 402 in-flight) (https://openrouter.ai/docs/api_reference/errors-and-debugging#retry-after-header).

## Open for the live check
1. Does OpenRouter tokenize and pre-filter endpoints by prompt length (so a long prompt is routed only to endpoints whose `context_length` fits), or does it forward and relay the provider's 400? This decides whether the enforced window is min(endpoint) or max(endpoint).
2. What is the exact `error.message` for an over-window request with compression disabled? Does it carry `metadata.error_type: "context_length_exceeded"`, and does `provider_code` appear?
3. Is top-level `context_length` always ≥ every endpoint's `context_length`, or does it equal `top_provider.context_length`? Is `top_provider` the endpoint routing picks first?
4. What is the default output cap when `max_tokens` is omitted: the endpoint's `max_completion_tokens`, the provider default, or OpenRouter's "fixed per-request cap"?
5. Does Chat Completions ever turn `context_length_exceeded` into a 200 with `finish_reason: "length"`, as the Responses API does?
6. Is `per_request_limits` ever non-null today, and is it enforced (and with what error)?
7. Does every chat response carry `id` = `gen-…`, a top-level `provider`, and the `X-Generation-Id` header? The spec example shows `chatcmpl-123` and no `provider` field.
8. Is mid-stream `error.code` a number (Errors page) or a string like `"server_error"` (Streaming page example)?
9. What does a request with `max_tokens` above every endpoint's `max_completion_tokens` return: 404 "No allowed providers…", 503, or 400?
10. Does `/api/v1/messages` behave like Anthropic for overflow (400 `invalid_request_error` + `error_type`) and accept omitted `max_tokens`?
11. Does `GET /api/v1/models` answer without an `Authorization` header? The spec's global security is `apiKey`; the docs' curl examples send none.

## Draft fixtures
In `fixtures/openrouter/`, each with a `.provenance` sidecar (`provenance: docs`):
- `models.json` (`GET /api/v1/models`). docs: https://openrouter.ai/openapi.json `#/components/schemas/ModelsListResponse` example.
- `model.json` (`GET /api/v1/model/{author}/{slug}`). docs: openapi.json `#/components/schemas/ModelResponse` example.
- `endpoints.json` (`GET /api/v1/models/{author}/{slug}/endpoints`, the per-provider limits). docs: openapi.json `paths./models/{author}/{slug}/endpoints.get.responses.200` schema example.
- `generation.json` (`GET /api/v1/generation?id=`, native token counts after the fact; there is no count endpoint, so no `count.json`). docs: openapi.json `#/components/schemas/GenerationResponse` example.
- `chat-response.json` (recognition: `gen-` id, `native_finish_reason`, `usage.cost`). docs: https://openrouter.ai/docs/api_reference/overview example, comments removed.
- `error-overflow.json`. docs: the errors page envelope plus the typed-code row `context_length_exceeded`/400. **The message text is the table's description, not a verified wire message.**
- `error-midstream.sse` (verbatim mid-stream chunk, `finish_reason: "error"`). docs: https://openrouter.ai/docs/api_reference/errors-and-debugging#mid-stream-errors.
- `error-in-200.json` (non-streaming provider error embedded in a 200). docs: same page, Chat Completions skin section.
- `error-capacity.json` (503) and `error-overloaded.json` (529), the capacity analogues; there is no OOM, so no `error-oom.json`. docs: openapi.json `/chat/completions` 503/529 response examples.
- `error-no-providers.json` (404). docs: https://openrouter.ai/docs/guides/features/router-metadata#no-providers-available-404.
- `error-messages-skin.json` (Anthropic-skin SSE error event with `error_type`). docs: https://openrouter.ai/docs/api_reference/errors-and-debugging#anthropic-messages-apiv1messages.

