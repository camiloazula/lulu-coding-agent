# Splash

Release read: 1.8.0 (tag `1.8.0`)  ·  Repo: https://github.com/incoai/splash

**Read from source and docs only; nothing here was run.** Every fact below comes from the files at tag `1.8.0`, cited as `raw.githubusercontent.com/incoai/splash/1.8.0/<path>:<lines>`, and every fixture under `fixtures/splash/` is `source`. Splash runs on Apple silicon only (an M3 or newer, macOS 26.4 or later; `README.md:18`), so it was not run where this was written. The profile's facts are all *documented*, never measured, and the engine is named ahead of the "measured first" rule (`engines.md`, "Anything else is generic") by decision, with every fact documented-only and the fixtures `source`.

## Protocols served
- OpenAI Chat Completions: `POST /v1/chat/completions` and text completions `POST /v1/completions`; OpenAI Responses `POST /v1/responses` (`server/server.py:1026-1031`).
- Anthropic Messages: `POST /v1/messages` and `POST /v1/messages/count_tokens` (`server/server.py:1032-1038`).
- Count endpoints on both: `POST /v1/chat/completions/count_tokens` and `POST /v1/messages/count_tokens` (`server/server.py:1027-1028`, `1035-1038`). Also `POST /tokenize` and `POST /apply-template` (`server.py:1039-1045`), which lulu does not use.
- Its own: `GET /health`, `GET /ready` (public), `GET /status`, `GET /metrics`, `GET /v1/models`, `GET /v1/models/{id}` (`server.py:1008-1025`).
- One model is resident (the list's `models[].description` says `Splash resident model`); aliases name the same model.

## How to recognise it
1. `GET /v1/models`: every item has `"owned_by": "splash"` (`server/server.py:571-591`). That settles it: no other engine in scope uses it, and no header or probe is needed. The list is `{"object":"list","data":[…],"models":[{"name","description":"Splash resident model","release_date":""}]}` (`server.py:608-619`); `models` is a second, differently shaped list, which lulu ignores. Fixture: `fixtures/splash/models.json`.
2. Each `data` item also has `max_model_len` and `context_length` (both the server's `max_context`), `vision`, `input_modalities`, `limits{request_bytes, images, image_bytes, image_aspect, pdf_bytes, pdf_pages}` (`server.py:593-606`) and `reasoning{thinks, efforts, default}`. An alias is its own item, with `root` naming the served id.
3. The `Server` header should be `Splash`: `version_string` returns it (`server.py:518-519`) and Python's `BaseHTTPRequestHandler` builds the header from it. That is inferred from the standard library, not seen on the wire, and detection does not depend on it (the tests send `uvicorn` and `BaseHTTP/0.6` as well).
4. Every response carries `Connection: close` (`server.py:371-385`): one request per connection.

## Limits
- **Enforced window**: `GET /v1/models` → `data[].max_model_len`, the same for the served id and each alias (`server.py:578-579`); equal to `context_length`. It is the server's `max_context`, set by `--max-context` (`server/serve_options.py:629-640`): automatic by default, up to the model's native window, and more only when the model has YaRN, which Splash then turns on for every request. lulu reads `max_model_len` as the window (`omlx_limits`, which finds an item by id, so an alias works).
- **Input limit**: no separate field. A prompt at or over the window is refused (see Enforcement); the window and the prompt limit are the same number.
- **Output cap**: none reported. Neither the list nor the count endpoint gives one.
- **Training maximum**: not reported.
- **Attachment limits** (`limits{…}`): `request_bytes` 128 MiB by default (`serve_options.py:36`, `--max-request-size`), `images` 64, `image_bytes` 32 MiB (`server/images.py:49`), `image_aspect` 200 (`images.py:37`), `pdf_bytes` 64 MiB (`server/documents.py:18-19`), `pdf_pages` 64 (the image span limit, `documents.py:21`, `protocol.py:50`). lulu reads none of them.

## Enforcement
- **Prompt over the window**: HTTP 400, before generation (see Error bodies). The class is `ContextLengthError` (`server/errors.py:68-83`), raised for a prompt that reaches `max_context` (`tokens >= self.max_context`, `server/frontend.py:423-426`, `1184-1185`), so a prompt of exactly the window is refused; the maximum its message names is `max_context - 1`, one below the window. The check is on the prompt alone: a `max_tokens` past what the prompt leaves is clamped to it, not refused (`frontend.py:1180-1190`).
- **Generation reaching the window**: the engine stops there (profile: `stops_at_window` documented true): a request's output budget is at most what its prompt leaves of the window (`server/frontend.py:1186-1190`, `server/backend.py:582-590`).
- **Silent truncation**: none found. A prompt is taken whole or refused.
- **Memory**: a prompt that fits the window but not the server's memory (or its SSD cache's quota) is refused the same way: HTTP 400, the same code `context_length_exceeded`, worded `prompt does not fit in this server's memory: N tokens > M tokens it holds for this request now; <remedy>` (`server/errors.py:118-163`, `CapacityError`, a subclass of `ContextLengthError` so that coding agents compact and retry). lulu treats it as the overflow it is worded as: it compacts and retries, as it does for any `ContextOverflow`. The second number there is what memory holds right now, not the model's window. lulu's shared overflow rule matches neither Splash wording as one that names the window, so none is learned from either, and no wrong window is remembered (fixtures `error-overflow*.json`, `error-capacity*.json`; `tier2_tests.rs`, `splash`).
- **Busy**: every 503 carries `Retry-After` (`server/errors.py:11-26` `RETRY_STATUSES`, `server.py:371-374`). `frontend request capacity is exhausted` (`code: frontend_overloaded`) is the ingress queue full (`server.py:636-650`). lulu retries a 5xx and honours `Retry-After` (`http/retry.rs`); the body is not an overflow or out-of-memory (fixture `error-busy.json`).

## Token counting
- `POST /v1/chat/completions/count_tokens` takes the Chat body and `POST /v1/messages/count_tokens` the Messages body (which needs `model`, not `max_tokens`); both answer `{"input_tokens": N}` (`server/dialects/openai.py:20-23`, `dialects/anthropic.py:33-38`), images included (`docs/api.md:23-24`, `194-201`). The count is the prompt's tokens as the engine would serve it, template applied, without inference. `docs/api.md:403` says a final assistant message is still counted there though a real request refuses it.
- The count endpoints are admitted apart from generation (`prompt_only=True`, `server.py:1027-1038`), so a count does not take a generation's slot.
- Not yet compared with a reply's `usage.prompt_tokens` (see Open for the live check).

## Error bodies
OpenAI paths (`ErrorDialect.payload`, `server/errors.py:166-183`):
```json
{"error":{"message":"prompt exceeds the context window: 270114 tokens > 262143 maximum input tokens","type":"invalid_request_error","code":"context_length_exceeded"}}
```
Messages (`AnthropicErrors.payload`, `server/dialects/anthropic.py:798-820`; the message in Anthropic's wording, `errors.py:85-94`, which Claude Code reads to compact):
```json
{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 270114 tokens > 262143 maximum input tokens"}}
```
The memory refusal has the same shapes with the `does not fit` wording above (`error-capacity.json`, `error-capacity-anthropic.json`). A 503 is `type: server_error` on the OpenAI paths and `overloaded_error` on Messages (`anthropic.py:803-810`). lulu's shared rules already classify all of these: the code `context_length_exceeded` and the phrase `prompt is too long` are overflow, no out-of-memory phrase matches either memory wording, and a 5xx is retried. No classifier changed for Splash.

## Request quirks
- **Reasoning, Chat Completions**: `reasoning_effort` is `none`, `minimal`, `low`, `medium`, `high`, `xhigh` or `max`; `off` is `none` (`docs/api.md:93-96`). A level the model's template does not tell apart is served as the nearest alias, not refused with a 400 (`docs/server.md`, "Default reasoning effort"). `thinking_token_budget` caps the thinking (`docs/api.md:99`). `enable_thinking` and `chat_template_kwargs.enable_thinking` also exist and may not differ.
- **Reasoning, Messages**: `thinking: {type: disabled}` and an omitted `thinking` ask for no reasoning; `{type: enabled, budget_tokens: N}` (N at least 1,024; it caps the thinking, and a budget at or over `max_tokens` sets no cap) and `{type: adaptive}` reason at `output_config.effort`, one of `low`, `medium`, `high` (the default), `xhigh`, `max` (`docs/api.md:164-182`). Flint, whose model decides each turn, and Inkling 2, which still reasons briefly at `none`, have no off switch.
- **How lulu writes thinking off.** The adapter writes the same fields as vLLM's (`thinking.rs`, `vllm`): `reasoning_effort: "none"` and `thinking_token_budget` on Chat Completions, `thinking: {type: disabled}` and `{type: enabled, budget_tokens}` on Messages (a budget under 1,024 or not below `max_tokens` is not written). **A decision: Messages thinking is off when `thinking` is omitted.** The adapter writes `thinking` only to turn thinking off or to cap it (a cap is `enabled` with a budget); it never writes `thinking` just to turn reasoning on. Splash treats an omitted `thinking` as `disabled` (above), so a Messages request that carries no `thinking` field does not reason on Splash, and an effort level sent in `output_config.effort` takes effect only under `enabled` or `adaptive`, which a person sets themselves (their own `thinking` in `extra_body` is left as written). The fail-soft retry covers a field Splash refuses. For the same reason the Messages profile records no effort control (`thinking.rs`, `effort_on`, as for llama.cpp over Messages): a level sent alone in `output_config.effort` would be served at `none`, so lulu offers no effort level there, and Chat Completions keeps its levels.
- **Effort levels**: `data[].reasoning.efforts` lists the levels the model's template tells apart (empty and `thinks: null` for a model that does not think). lulu keeps it per model, for the protocol the provider speaks (`effort_levels.rs`): the levels of Chat's or of Messages' own scale it contains. A model with `efforts: []` is offered none.
- **Assistant prefill on Messages is a 400**: a final assistant message is refused, `a final assistant message (prefill) is not supported; end messages with a user turn` (`server/dialects/anthropic.py:125-132`).
- **Auth**: not read here (see Open for the live check).

## Open for the live check
- The `Server` header on the wire (`Splash`, inferred above).
- The real `/v1/models` values for a model and an alias (the fixture's numbers are made up).
- A count against a reply's `usage.prompt_tokens`, on both protocols, with and without tools and thinking.
- Both cost facts (`cached_tokens` reported; the prompt count including the cached prefix): the profile's `cost` is unknown.
- The thinking rows (`off`, `cap`, `effort`, `toggle`) on two chat templates, on both protocols.
- Flint and Inkling 2, which have no off switch: what `reasoning_effort: "none"` and `thinking: disabled` do on them.
- Auth with a bearer key and with `x-api-key`.

## Fixtures
Under `fixtures/splash/`, each with a `.provenance` file, all `source` (numbers illustrative, shape from source):
- `models.json`: `GET /v1/models`, a served id and an alias (`server.py:571-619`).
- `count.json`, `count-anthropic.json`: `{"input_tokens": 13}` from the two count endpoints.
- `error-overflow.json`, `error-overflow-anthropic.json`: a prompt over the window (`errors.py:68-94`, `166-183`; `anthropic.py:798-820`).
- `error-capacity.json`, `error-capacity-anthropic.json`: a prompt over what memory holds (`errors.py:118-163`).
- `error-busy.json`: the 503 `frontend_overloaded` (`server.py:636-650`).
