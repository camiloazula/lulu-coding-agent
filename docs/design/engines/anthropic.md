# Anthropic (Claude API, cloud)

Release read: hosted API, docs read 2026-10-02 (API version header `anthropic-version: 2023-06-01`)  ·  Repo: n/a (closed service)  ·  Docs: https://platform.claude.com/docs/en/api/overview (docs.claude.com / docs.anthropic.com now redirect to platform.claude.com; each page has a `.md` twin, which is what was read)

## Protocols served
- **Anthropic Messages** `POST https://api.anthropic.com/v1/messages` (https://platform.claude.com/docs/en/api/messages/create).
- **Token counting** `POST /v1/messages/count_tokens` (https://platform.claude.com/docs/en/api/messages/count_tokens).
- **Models** `GET /v1/models`, paginated (https://platform.claude.com/docs/en/api/models/list).
- OpenAI Chat Completions compatibility exists as a separate Anthropic offering but was not in scope; lulu should use Messages.

## How to recognise it
1. Base URL host `api.anthropic.com` (the configured provider; no probing needed).
2. Response headers `request-id: req_…` and `anthropic-organization-id` on every response (https://platform.claude.com/docs/en/api/overview#response-headers).
3. Error bodies carry a top-level `request_id` beside `{"type":"error","error":{…}}` (https://platform.claude.com/docs/en/api/errors#error-shapes) — local engines that mimic Messages (vLLM, SGLang) do not add `request_id`.
4. `GET /v1/models` items have `type: "model"`, `display_name`, `created_at` (RFC 3339), `capabilities`, `max_input_tokens`, `max_tokens`, and the list has `first_id` / `last_id` / `has_more` (https://platform.claude.com/docs/en/api/models/list).

## Limits
- **Enforced window (per model)**: `GET /v1/models` → `data[i].max_input_tokens` — "Maximum input context window size in tokens for this model", `number or null` (https://platform.claude.com/docs/en/api/models/list, "Returns"). Paginated (`limit` 1–1000, default 20; `has_more`, `last_id` → `after_id`). Also `GET /v1/models/{model_id}` for one model (not read). If null, fall back to the published table.
- Published values (https://platform.claude.com/docs/en/about-claude/models/overview, "Compare models"; https://platform.claude.com/docs/en/build-with-claude/context-windows#context-window-sizes-by-model):
  | Model (API ID) | Context window | Max output (sync Messages) |
  |---|---|---|
  | `claude-fable-5-1` | 1M | 128K |
  | `claude-opus-5-5` | 1M | 128K |
  | `claude-sonnet-5-5` | 1M | 128K |
  | `claude-haiku-4-5-20251001` (alias `claude-haiku-4-5`) | 200K | 64K |
  | Legacy: Fable 5, Opus 5, Opus 4.8/4.7/4.6, Sonnet 5, Sonnet 4.6 | 1M | 128K |
  | Other older models incl. Sonnet 4.5 | 200K | (per model page) |
  1M is the default for those models — no beta header (context-windows page, "Context window sizes by model").
- **Training maximum**: not applicable / not published separately; the Models API value is authoritative.
- **Input limit**: the window counts "the system prompt, every message in `messages` (including tool results, images, and documents), and your tool definitions" plus the turn's output including thinking (https://platform.claude.com/docs/en/build-with-claude/context-windows#how-the-context-window-works). Cached tokens count toward it. Also a byte limit: 32 MB per Messages / count_tokens request → 413 `request_too_large` (https://platform.claude.com/docs/en/api/errors#request-size-limits); max 600 images/PDF pages (100 on 200K models).
- **Output cap**: `GET /v1/models` → `data[i].max_tokens` — "Maximum value for the `max_tokens` parameter" (models/list). `max_tokens` is **required** on Messages; there is no default (https://platform.claude.com/docs/en/api/messages/create, body param `max_tokens: number`, minimum 0). Thinking tokens are a subset of `max_tokens` (context-windows, "The context window with thinking"). Batch API: up to 300K with `output-300k-2026-03-24` beta.
- **What the window counts**: prompt + output (context-windows page).

## Enforcement
Per https://platform.claude.com/docs/en/build-with-claude/context-windows#context-window-overflow-behavior:
- **Input alone > window** → 400 `invalid_request_error` ("prompt is too long") on every model.
- **Input + `max_tokens` > window** → on Claude 4.5 models and newer the request is **accepted**; if generation reaches the window it stops with `stop_reason: "model_context_window_exceeded"`. On earlier models it is a validation error unless the `model-context-window-exceeded-2025-08-26` beta header is sent. (The stop-reasons page words the cut-off as "Sonnet 4.5 and newer": https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons#model-context-window-exceeded — the two pages disagree slightly for Opus/Haiku 4.5; irrelevant for current models.)
- So for lulu: on current models, only `prompt_tokens ≤ max_input_tokens` must hold up front; `max_tokens` may be set to the model maximum regardless of prompt size.
- `max_tokens` above the model's `max_tokens` → 400 (exact text not in docs; open).
- Stop reasons: `end_turn`, `max_tokens`, `stop_sequence`, `tool_use`, `pause_turn`, `refusal`, `model_context_window_exceeded` (messages/create, `stop_reason`).
- No silent truncation; server-side compaction / context editing are opt-in betas (context-windows, "Manage context with compaction").

## Token counting
- `POST /v1/messages/count_tokens` — body takes the same inputs as Messages: `model`, `messages`, `system`, `tools`, `tool_choice`, `thinking`, `output_config`, `cache_control` (no `max_tokens`) → `{"input_tokens": int}` = "total number of tokens across the provided list of messages, system prompt, and tools" (https://platform.claude.com/docs/en/api/messages/count_tokens, "Returns"). Whole request, with system and tools.
- It is an **estimate**; may include system-added tokens (not billed) (https://platform.claude.com/docs/en/build-with-claude/token-counting#how-to-count-message-tokens).
- Rejects server tools (web search, code execution…), MCP connector, and url/file image/document sources with `invalid_request_error` (same section).
- Free, separate RPM limit (Start 5,000 / Build 10,000 / Scale 20,000) (token-counting, "Pricing and rate limits").
- Counts depend on the model's tokenizer; Opus 4.7+ tokenizer ≈30% more tokens (token-counting, "Supported models").
- Prior-turn thinking blocks count on models that keep them (Opus 4.5+, Sonnet 4.6+, Fable/Mythos) (token-counting, "Count tokens in messages with thinking"; context-windows, "The context window with thinking").

## Error bodies
Envelope (https://platform.claude.com/docs/en/api/errors#error-shapes):
```json
{"type":"error","error":{"type":"not_found_error","message":"The requested resource could not be found."},"request_id":"req_011CSHoEeqs5C35K2UUqR7Fy"}
```
(a) **Over the window**: HTTP 400, `error.type: "invalid_request_error"`, message starts with `prompt is too long` (context-windows page). The full text is not in the docs; public reports show `prompt is too long: <N> tokens > <limit> maximum` (e.g. https://github.com/anthropics/claude-code/issues/57296). Lulu should match on `prompt is too long` and parse `N` / `limit` only opportunistically.
(b) **Capacity**: no OOM concept. 529 `overloaded_error` ("The API is temporarily overloaded"), 429 `rate_limit_error` (with `retry-after` except tier spend-cap 429s), 500 `api_error`, 504 `timeout_error` (https://platform.claude.com/docs/en/api/errors#http-errors). Mid-stream errors arrive as an SSE event (https://platform.claude.com/docs/en/build-with-claude/streaming#error-events):
```
event: error
data: {"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}
```

## Request quirks
- `max_tokens` required.
- Claude Opus 5.5: `tool_choice` `{"type":"any"}` / `{"type":"tool",…}` → 400 `tool_choice: type "tool" and "any" are not supported for this model.`; `thinking: {"type":"disabled"}` or `{"type":"enabled","budget_tokens":N}` → 400 (thinking always on; send `adaptive` or omit) (https://platform.claude.com/docs/en/models/opus-5-5/whats-new-opus-5-5). Fable 5.1 shares the first two (same page).
- Tools accept `strict: true` (count_tokens body, `tools[].strict`).
- Capabilities to check before sending: `capabilities.effort.{low,medium,high,xhigh,max}`, `capabilities.thinking.types.{adaptive,enabled}`, `capabilities.structured_outputs`, `capabilities.context_management.compact_20260112` (models/list).
- The `anthropic-beta` header on Models list is deprecated (models/list, Headers).

## Open for the live check
- Exact current `prompt is too long` message text and whether it still includes `<N> tokens > <limit> maximum`.
- Exact integer `max_input_tokens` for 1M models (1,000,000?) and whether any current model returns `null`.
- Exact 400 message when `max_tokens` exceeds the model's `max_tokens`.
- Does `count_tokens` itself reject a prompt larger than the window, or count it?

## Draft fixtures
- `fixtures/anthropic/models.json` — docs: https://platform.claude.com/docs/en/api/models/list (shape from the 200 example; `id`/limits from the models overview table)
- `fixtures/anthropic/count.json` — docs: https://platform.claude.com/docs/en/api/messages/count_tokens (200 example)
- `fixtures/anthropic/error-overflow.json` — docs: https://platform.claude.com/docs/en/api/errors#error-shapes + context-windows overflow section (message tail from public report, flagged)
- `fixtures/anthropic/error-oom.sse` (overloaded, mid-stream) — docs: https://platform.claude.com/docs/en/build-with-claude/streaming#error-events
- `fixtures/anthropic/error-overloaded.json` (529) — docs: https://platform.claude.com/docs/en/api/errors (envelope + 529 type)
