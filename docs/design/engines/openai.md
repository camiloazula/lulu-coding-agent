# OpenAI (cloud API)

Release read: hosted API, docs read 2026-10-02  ·  Repo: n/a (closed service)  ·  Docs: https://developers.openai.com/api/docs (platform.openai.com/docs answers 403 to non-browser fetches; the developers.openai.com pages have `.md` twins, which is what was read)

## Protocols served
- **OpenAI Chat Completions** `POST https://api.openai.com/v1/chat/completions` (https://developers.openai.com/api/reference/resources/chat — "Create chat completion"). Still supported on current models (each model page lists `v1/chat/completions: Supported`, e.g. https://developers.openai.com/api/docs/models/gpt-6-astra), but OpenAI recommends Responses for new work (https://developers.openai.com/api/reference/chat-completions/overview).
- **Responses** `POST /v1/responses` (native, preferred by OpenAI).
- **Models** `GET /v1/models` (https://developers.openai.com/api/reference/resources/models/methods/list).
- **Input token count** `POST /v1/responses/input_tokens` (https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens).
- No Anthropic Messages endpoint.

## How to recognise it
1. Base URL host `api.openai.com` (configured provider; no probing needed).
2. `GET /v1/models` items have only `id`, `created`, `object: "model"`, `owned_by`, optional `shutdown_date` (models/list "Returns"). No context fields — a model card with `max_model_len` is a local engine, not OpenAI.
3. Error `code` is a **string** (e.g. `"server_is_overloaded"`, `"context_length_exceeded"`), unlike vLLM/SGLang's integer `code` (https://developers.openai.com/api/docs/guides/error-codes).

## Limits
- **Enforced window**: **not exposed by any API.** `GET /v1/models` returns no context or output fields (models/list). Lulu needs a built-in table keyed by model id. Per-model pages list three numbers ("context window", "Maximum input tokens", "max output tokens"):
  | Model id | Context window | Max input | Max output | Source |
  |---|---|---|---|---|
  | `gpt-6-astra` (flagship) | 1,050,000 | 922,000 | 128,000 | https://developers.openai.com/api/docs/models/gpt-6-astra |
  | `gpt-6.1-sol` | 1,050,000 | 922,000 | 128,000 | …/models/gpt-6.1-sol |
  | `gpt-6-sol` | 1,050,000 | 922,000 | 128,000 | …/models/gpt-6-sol |
  | `gpt-6-luna` | 1,050,000 | 922,000 | 128,000 | …/models/gpt-6-luna |
  | `gpt-5.6-sol` / `-terra` / `-luna` | 1,050,000 | 922,000 | 128,000 | …/models/gpt-5.6-sol etc. |
  | `gpt-5.5` (snapshot `gpt-5.5-2026-04-23`) | 1,050,000 | not listed | 128,000 | …/models/gpt-5.5 |
  | `gpt-4.1` | 1,047,576 | not listed | 32,768 | …/models/gpt-4.1 |
  Catalog: https://developers.openai.com/api/docs/models. Note 922,000 + 128,000 = 1,050,000: the input cap is the window minus the max output.
- **Training maximum**: not published separately.
- **Input limit**: "Maximum input tokens" on the model page, separate from the window on GPT-5.6/6.x models (table above).
- **Output cap**: Chat Completions `max_completion_tokens` — "upper bound … including visible output tokens and reasoning tokens"; `max_tokens` is "deprecated in favor of `max_completion_tokens`, and is not compatible with o-series models" (chat reference, Body Parameters). Both optional; default when omitted is not stated in the reference (open). Hidden formatting tokens also count against these caps (https://developers.openai.com/api/docs/guides/token-counting, "Understand output token counts").
- **What the window counts**: "input, output, and reasoning tokens" (https://developers.openai.com/api/docs/guides/conversation-state#managing-the-context-window); "the prompt and the generated output combined must be no more than the model's maximum context length" (https://developers.openai.com/api/docs/concepts, "Tokens").

## Enforcement
- Responses API: `truncation: "disabled"` (default) → "If the input size will exceed the context window size for a model, the request will fail with a 400 error"; `"auto"` drops items from the beginning of the conversation (input_tokens reference, `truncation`). Chat Completions has no truncation knob.
- Conversation-state guide: "Tokens generated in excess of the context window limit may be truncated in API responses" (conversation-state, "Managing the context window").
- Whether Chat Completions rejects prompt + `max_completion_tokens` > window up front, or only prompt > max input, is **not stated** in current docs (open).
- `finish_reason: "length"` when the max tokens limit is reached (chat reference, Returns → `finish_reason`).

## Token counting
- `POST /v1/responses/input_tokens` — takes the **Responses** request shape (`model`, `input`, `instructions`, `tools`, `tool_choice`, `reasoning`, `text`, `conversation`, `previous_response_id`, `truncation`, …), not Chat Completions `messages`; returns `{"object": "response.input_tokens", "input_tokens": N}` (input_tokens reference, Returns + example). Counts the whole request including role/boundary formatting tokens, tools, images, files (https://developers.openai.com/api/docs/guides/token-counting). Lulu speaking Chat Completions must translate `messages` → Responses `input` items (roles map directly in the docs' multi-turn example).
- No `/tokenize`. Rate limits / pricing of the count endpoint not stated in the pages read (open).

## Error bodies
Envelope (OpenAI): `{"error": {"message", "type", "param", "code"}}` (shape as in the docs' examples, e.g. 400 `invalid_request_error` with `param`; https://developers.openai.com/api/docs/guides/error-codes).

(a) **Over the window**: HTTP 400, `type: "invalid_request_error"`, `code: "context_length_exceeded"`. The code and its meaning are documented (Agents API errors table: "Input exceeds the model's context window", https://developers.openai.com/api/docs/guides/agents-api/errors). The message text is not in the docs; public reports show the current wording `"Your input exceeds the context window of this model. Please adjust your input and try again."` (https://github.com/openai/codex/issues/9686, https://github.com/BerriAI/litellm/issues/43013) and an older `"This model's maximum context length is N tokens. …"` wording. Lulu should key on `error.code == "context_length_exceeded"`, then on either phrase.

(b) **Capacity**: 503 `type: "service_unavailable_error"`, `code: "server_is_overloaded"` — "the requested model does not have enough capacity"; honour `Retry-After` (error-codes, "503 - Model temporarily overloaded"). 429 variants: rate limit, `slow_down` (`rate_limit_error`), `credit_balance_exhausted`, spend/usage limits (error-codes table). 500 server error.

## Request quirks
- Use `max_completion_tokens`, not `max_tokens` (chat reference).
- `reasoning_effort`: `none | minimal | low | medium | high | xhigh | max`; "Not all reasoning models support every value" (chat reference). Per model: `gpt-6-astra` low…max (no `none`); `gpt-6-sol`/`gpt-6-luna` none…max; `gpt-5.5` none…xhigh (model pages).
- **Tools on Chat Completions are restricted on new models**: `gpt-6.1-sol` — "Chat Completions is supported without tool calling"; `gpt-6-sol`, `gpt-6-luna` — "Chat Completions supports function calling only with `reasoning_effort` set to `none`" (model pages). A coding agent on Chat Completions must check this per model.
- `tool_choice`: `none | auto | required | {"type":"function","function":{"name"}}`; default `none` without tools, `auto` with tools (chat reference).
- Function `strict: true` supported (chat reference, tools → function → `strict`).
- `stream_options` only with `stream: true`; `include_usage` adds a final chunk with `choices: []`; `include_obfuscation` defaults on (chat reference).
- `finish_reason`: `stop | length | tool_calls | content_filter | function_call` (chat reference).

## Open for the live check
- Exact Chat Completions 400 body for an over-window request on a current model (`message` wording, `param`).
- Does Chat Completions reject prompt + `max_completion_tokens` > window, or only prompt > "Maximum input tokens"?
- Default output cap when `max_completion_tokens` is omitted (model max? remaining window?).
- `owned_by` values on current models (`"system"`, `"openai"`?) — docs example shows only a placeholder.
- Rate limit / cost of `/v1/responses/input_tokens`.

## Draft fixtures
- `fixtures/openai/models.json` — docs: https://developers.openai.com/api/reference/resources/models/methods/list (shape; ids from the models catalog; `owned_by` and `created` illustrative)
- `fixtures/openai/count.json` — docs: https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens (example response)
- `fixtures/openai/error-overflow.json` — docs: error envelope + `context_length_exceeded` code (https://developers.openai.com/api/docs/guides/agents-api/errors); message from public reports, flagged
- `fixtures/openai/error-oom.json` (503 overloaded) — docs: https://developers.openai.com/api/docs/guides/error-codes (type + code); message wording borrowed from the documented turn-error example, flagged
