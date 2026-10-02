# mlx_lm.server (mlx-lm)

Release read: mlx-lm 0.32.0 (tag `v0.32.0`, on PyPI since 2026-10-01; the tag has no GitHub Release object, and the newest GitHub "Latest" release is v0.31.3)  ·  Repo: https://github.com/ml-explore/mlx-lm  ·  Docs: https://github.com/ml-explore/mlx-lm/blob/v0.32.0/mlx_lm/SERVER.md

All paths are `mlx_lm/<file>@v0.32.0`, read from `raw.githubusercontent.com/ml-explore/mlx-lm/v0.32.0/...`. Nothing was run.

## Protocols served
- OpenAI Chat Completions: `POST /v1/chat/completions`, also `POST /chat/completions`. OpenAI text completions: `POST /v1/completions` (`server.py` `APIHandler.do_POST`, lines 1099-1113). Any other POST path → 404 with the plain-text body `Not Found`.
- `GET /v1/models` (also `/v1/models/<repo-id>` as a filter) and `GET /health` (`do_GET`, lines 1638-1648).
- No Anthropic Messages endpoint and no native API.

## How to recognise it
1. The `Server` header is `BaseHTTP/0.6 Python/3.x.y`. `APIHandler` subclasses the stdlib `http.server.BaseHTTPRequestHandler` (lines 14, 1057) and keeps its default `server_version`/`sys_version`. Uvicorn-based engines send `uvicorn`.
2. `GET /v1/models` items have exactly `{"id", "object": "model", "created"}`, with **no `owned_by`** (lines 1700-1716). The ids are Hugging Face repo ids from the local HF cache, plus the absolute path of `--model` when that is a local directory.
3. `GET /health` → `{"status": "ok"}` (200) or `{"status": "unavailable"}` (503) (lines 1651-1663).
4. Every completion carries `system_fingerprint` = `"{mlx_lm version}-{mlx version}-{platform}-{gpu arch}"` (lines 52-54), for example starting with `0.32.0-`. This is the strongest content signal, but it needs a completion.

## Limits
- **Enforced window: none.** The server never reads the model's context length and checks no prompt length. Neither `server.py` nor `generate.py` reads `max_position_embeddings` (a grep finds no hit). The KV cache is created with `make_prompt_cache(model)` and no `max_kv_size` (single path: line 951; batched path: `BatchGenerator(...)`, lines 787-793, leaves `max_kv_size=None`, which `generate.py` line 1676 passes on). The server has no `--max-kv-size` flag (the `main()` arguments, lines 1773-1935). The only bound is memory. `/v1/models` and `/health` report no window. **lulu has to get the window from somewhere else** (the user's config, or the model's `config.json` as a last resort).
- **Training maximum**: not exposed anywhere by the server. It is only in the model's `config.json` (`max_position_embeddings`), which the server does not serve.
- **Input limit**: none, apart from memory and any per-model cache behaviour (see Open).
- **Output cap**: `max_completion_tokens`, else `max_tokens`, else the CLI `--max-tokens` default of **512** (`do_POST` lines 1167-1171; `--max-tokens` default 512 at lines 1863-1868; SERVER.md "Request Fields"). It is validated as `int >= 0` (line 1230) and has no upper bound.
- **What the window counts**: not applicable. Nothing counts against a window. Generation stops on EOS, a stop word, or `max_tokens` (`finish_reason: "length"`; `generate.py` lines 1454-1461 batched, line 759 single).

## Enforcement
- **Prompt too big**: not rejected. Prefill runs on the whole prompt, in steps of `--prefill-step-size` (default 2048). There is no truncation or shifting in the server.
- **Generation past the window**: not stopped. Only `max_tokens` gives `finish_reason: "length"`. A tool-call reply ending with `stop` becomes `"tool_calls"` (lines 1522-1523).
- **Out of memory**: no guard. If an exception (for example an MLX/Metal allocation failure) is raised inside the batched generation loop (`batch_generator.next()`, line 817), it escapes `_generate`, and `_run_generate` logs `mlx_lm.server generation thread died` and sets `_generation_failed` (lines 446-451). From then on:
  - Requests in flight: their response iterator raises `RuntimeError("generation thread died")` (lines 1012-1020). By then the 200 headers have gone out (batched mode puts the context on the queue before prefill, line 740), and `handle_completion` has no `except` around the token loop (lines 1458-1570, `try/finally` only). The connection is dropped mid-body with no error event.
  - New requests: 404 `{"error": "generation thread died"}` (lines 1029-1030, 1419-1429).
  - `/health`: 503 `{"status": "unavailable"}`.
  - The server stays up but cannot serve until it is restarted.
  
  In single (non-batched) mode (`--kv-bits` set, `seed` sent, a draft model, or a model whose caches cannot merge; `_is_batchable`, lines 648-653), exceptions go through the request queue (lines 1009-1010). They become a 404 `{"error": ...}` if raised before the context is created, and otherwise surface mid-stream the same way, but the thread survives.

## Token counting
- No count or tokenize endpoint (the POST routes are listed above).
- After a completion, `usage.prompt_tokens` (= `len(ctx.prompt)`, the tokenized template output), `completion_tokens`, `total_tokens`, and `prompt_tokens_details.cached_tokens` when known (lines 1337-1345). In streams, usage comes only when `stream_options.include_usage` is true, as a final chunk with `"choices": []` and `"object": "chat.completion"` (lines 1534-1545, 1572-1594).

## Error bodies
Errors are not OpenAI-shaped. `error` is a bare string: `{"error": "<str(e)>"}`.
(a) **Over the window**: there is no such error, because nothing is enforced.
(b) **Out of memory / capacity**: there is no dedicated error. After the generation thread dies: HTTP 404 `{"error": "generation thread died"}` (lines 1419-1429) and `/health` 503 `{"status": "unavailable"}`. Any other exception from tokenizing or model loading also comes back as **HTTP 404** `{"error": "<message>"}`, for example a chat template error or a model-type error such as `Model type foo not supported.` (`utils.py` line 223).
Other statuses, all from `do_POST`: 411 `{"error": "Content-Length header is required"}`; 400 `{"error": "Invalid Content-Length header"}`, `{"error": "Invalid JSON in request body: …"}`, `{"error": "Request should be a JSON dictionary"}` (lines 1115-1157).
**Parameter validation errors send no HTTP response at all.** `validate_model_parameters` (lines 1227-1255) raises `ValueError`, and a missing `messages` raises `AssertionError` (line 1605). Neither is caught in `do_POST`, so the stdlib handler logs the traceback and closes the socket. The client sees an empty reply or connection reset. Examples: `max_tokens` not an int, `temperature` < 0, `top_p` > 1, a non-float `xtc_probability`.

## Request quirks
- `max_completion_tokens` wins over `max_tokens` (lines 1167-1171).
- **Never send `max_tokens: 0`.** Validation allows 0 (`min_val=0`, line 1230), but `BatchGenerator.insert_segments` raises `ValueError("Sequence {uid}'s max_tokens must be > 0.")` (`generate.py` lines 1670-1671). On the batched path that call has no `try` (`server.py` line 742), so it kills the generation thread (see Enforcement). This is from reading the source; confirm it live.
- `stream_options`: when it is sent, it must contain `include_usage`. The code reads `self.stream_options["include_usage"]` with `[]` (line 1536), so a missing key raises `KeyError` after all content has streamed, and the `[DONE]` is lost.
- Streams contain SSE comment lines `: keepalive {processed}/{total}` during prompt processing (lines 1411-1416). The SSE parser must ignore comment lines.
- Fields that are read: `messages`, `tools`, `role_mapping`, `stop`, `max_tokens`/`max_completion_tokens`, sampling fields, `logit_bias`, `logprobs`, `top_logprobs`, `seed`, `chat_template_kwargs`, `model`, `draft_model`, `num_draft_tokens`, `adapters`, `stream`, `stream_options` (lines 1159-1192, 1603-1616). **`tool_choice`, `parallel_tool_calls`, `response_format`, `reasoning_effort` and tool `strict` are ignored.** Reasoning is controlled only through `chat_template_kwargs` (for example `{"enable_thinking": false}`), merged over the server's `--chat-template-args` (lines 550-557).
- Reasoning comes back as `message.reasoning` / `delta.reasoning`, not `reasoning_content` (lines 1358-1359). Tool calls go in `tool_calls` (lines 1360-1361).
- **`model` triggers loading and even downloading.** `model` defaults to `"default_model"`, which maps to `--model` (lines 1161, 301, 381-389). Any other string is passed to `load()`. If it is not the model already loaded it **unloads the current one and loads that path or HF repo** (`ModelProvider.load`/`_load`, lines 317-389). If the path does not exist locally, `snapshot_download` fetches it from the Hugging Face Hub (`utils.py` `_download`, lines 264-292). lulu should send `"default_model"`, or exactly the `--model` string (the absolute path in `/v1/models` only matches when `--model` was given as that same absolute path). With `--adapter-path`, only `"default_model"` keeps the adapter.
- The default temperature is `--temp` 0.0 (lines 1839-1844; SERVER.md). The default is greedy decoding unless lulu sends a temperature.
- `Content-Length` is mandatory (411 without it). Chunked request bodies are refused.

## Open for the live check
- Does an MLX/Metal out-of-memory during prefill raise a Python exception (which kills the generation thread, as above) or abort the whole process? mlx-lm cannot settle this; it is MLX behaviour.
- Does `max_tokens: 0` really kill the generation thread on a batchable model?
- Do models whose `make_cache` builds rotating caches for sliding-window layers (for example Gemma or Mistral variants) silently drop old context on a long prompt? That is per-model code in `mlx_lm/models/`, not the server.
- Is the `Server: BaseHTTP/0.6 Python/…` header present as expected (no proxy rewriting it)?

## Draft fixtures
Under `fixtures/mlx-lm/`, each with a `.provenance` file:
- `models.json`: source, `handle_models_request` (lines 1665-1721). The ids are illustrative HF-cache repos.
- `health.json`, `health-dead.json`: source, `handle_health_check` (lines 1651-1663). 200 and 503.
- `chat-usage.json`: source, the non-stream `generate_response` shape (lines 1257-1366) with `finish_reason: "length"` and usage. This is the only token count the server offers.
- `error-generation-dead.json`: source, the 404 after the generation thread died (lines 1022-1050, 1419-1429). This is the closest thing to an OOM error.
- `error-411.json`: source, `do_POST` (lines 1115-1122).
- No `error-overflow.json`: the server has no over-window error.
