# Ollama

Release read: v0.35.0 (2026-09-28)  ·  Repo: https://github.com/ollama/ollama  ·  Docs: https://docs.ollama.com (source in `docs/` at the tag)

All source paths below are at tag `v0.35.0` (`raw.githubusercontent.com/ollama/ollama/v0.35.0/<path>`).

**Architecture note that changes everything below.** In v0.35.0 every GGUF model is served by an upstream **llama.cpp `llama-server` subprocess** that Ollama spawns and proxies (`llm/llama_server.go` lines 1-14, `llm/server.go` `NewLlamaServer`). The pinned llama.cpp is `b11081` (`LLAMA_CPP_VERSION`). Ollama's own Go server sits in front: it picks `num_ctx`, launches `llama-server -c <num_ctx * parallel> -np <parallel> [--context-shift]` (`llm/llama_server.go` `startLlamaServer`, lines 368-380, 423; `appendContextShiftArgs` 788-799), trims chat history itself, then forwards to llama-server's `/v1/chat/completions` (most GGUF models) or `/completion` (models with Ollama renderers/parsers, Harmony, Go templates, MLX) (`llm/llama_server.go` header comment lines 3-6; `server/routes.go` `chatModeForModel` 2518-2524).

## Protocols served
Route table: `server/routes.go` `(*Server).GenerateRoutes` (starts line 1979), routes at lines 2019-2074.
- **OpenAI Chat Completions**: `POST /v1/chat/completions` (line 2063). Also `/v1/completions`, `/v1/embeddings`, `GET /v1/models`, `GET /v1/models/:model`, `POST /v1/responses`, `/v1/responses/compact`, `/v1/audio/transcriptions`.
- **Anthropic Messages**: `POST /v1/messages` (line 2074). **No** `/v1/messages/count_tokens` route (route table; also listed as unsupported in `docs/api/anthropic-compatibility.mdx` lines 387-399).
- **Native**: `POST /api/chat`, `/api/generate`, `/api/embed`, `GET /api/ps`, `POST /api/show`, `GET /api/tags`, `GET /api/version`, `GET /` (lines 2020-2057).

## How to recognise it
1. `GET /` returns the plain text `Ollama is running` with 200 (`server/routes.go` line 2021). `HEAD /` too.
2. `GET /api/version` returns `{"version":"0.35.0"}` (line 2023).
3. `GET /v1/models`: `owned_by` is the model name's namespace, which defaults to `"library"` for unqualified names (`openai/openai.go` `ToListCompletion` 510-528 uses `model.ParseName(id).Namespace`; `types/model/name.go` line 40 `defaultNamespace = "library"`; documented in `docs/api/openai-compatibility.mdx` lines 290-302). A user-namespaced model (`alice/foo`) reports `owned_by: "alice"`, so treat `library` as a strong hint, not proof.
4. `GET /api/ps` and `POST /api/show` exist with the shapes below.
- No `Server` header is set (Gin does not add one; nothing in `GenerateRoutes` sets it). Do not rely on headers.

## Limits
- **Enforced window: `GET /api/ps` -> `models[].context_length`** (`api/types.go` `ProcessModelResponse` 854-863; `server/routes.go` `PsHandler` 2422-2453; value is `r.llama.ContextLength()` at `server/sched.go` 1785, which returns the runner's `NumCtx`, `llm/llama_server.go` 336-338).
  - **Per loaded runner, per sequence.** llama-server is launched with `-c NumCtx*numParallel -np numParallel`, so each request gets `NumCtx` (`llm/llama_server.go` line 378-379). `numParallel` defaults to 1 (`envconfig/config.go` line 277, `OLLAMA_NUM_PARALLEL`).
  - **Absent when the model is not loaded.** `/api/ps` only lists loaded runners. Before the first request there is no endpoint that reports the window the next load will get (the VRAM-tier default lives only in the server struct, `server/routes.go` lines 2199-2209). Lulu must load (or send a request) first, then read `/api/ps`.
  - How `num_ctx` is chosen (highest wins): request `options.num_ctx` on the **native** API > Modelfile `PARAMETER num_ctx` > `OLLAMA_CONTEXT_LENGTH` > VRAM-tier default (`server/routes.go` `modelOptionsWithEmbeddingBatchDefault` 122-160 and `usesAutomaticNumCtx` 190-200; `api/types.go` `DefaultOptions` sets `NumCtx` from `envconfig.ContextLength()`).
  - VRAM-tier default: total VRAM >= 47 GiB -> 262144; >= 23 GiB -> 32768; else 4096 (`server/routes.go` `Serve`, lines 2199-2209; `docs/context-length.mdx` lines 7-12). Note `docs/faq.mdx` lines 25-31 still says "4096" flat; the source wins.
  - Then capped at the training max (`server/sched.go` `effectiveContext` 166-172; `llm/server.go` `NewLlamaServer` 103-106 logs `requested context size too large for model`), raised to >= 2048 for vision models and >= 4 always (`server/sched.go` `getRunner` 174-183).
  - If the automatic default OOMs at load, Ollama retries once at the next lower tier, 32768 then 4096 (`server/sched.go` 655-670, `nextLowerAutoNumCtx` 922-931). So the loaded window can be smaller than the tier. Always read `/api/ps` after load.
  - A native request whose `num_ctx` differs from the loaded runner's forces a **reload** (`server/sched.go` `needsReload` 1390, num_ctx comparison 1405-1409).
  - The OpenAI-compatible endpoint has **no way to set the window**: `ChatCompletionRequest` has no `options`/`num_ctx` field (`openai/openai.go` 110-131); docs say "The OpenAI API does not have a way of setting the context size" (`docs/api/openai-compatibility.mdx` 384-391). Same for `/v1/messages` (`anthropic/anthropic.go` `MessagesRequest`, only `max_tokens` is mapped, line 363).
- **Training maximum: `POST /api/show` -> `model_info["<arch>.context_length"]`** (GGUF KV copied verbatim: `server/routes.go` `GetModelInfo`, `modelInfo := kvData.Values()` lines 1735-1738; for cloud models it is set explicitly at line 1647). Never use it as the window. `details.context_length` in `ModelDetails` is `omitempty` and not filled by `/api/ps` or `/api/show` for local models (`api/types.go` `ModelDetails` 952-961; `PsHandler` builds details without it).
- `POST /api/show` -> `parameters` (string) shows `num_ctx` only if the Modelfile set it (`server/routes.go` 1656-1668).
- **Input limit**: none separate from `num_ctx`.
- **Output cap**: `max_tokens` (OpenAI) and `max_tokens` (Anthropic) map to `options.num_predict` (`openai/openai.go` 726-727; `anthropic/anthropic.go` line 363). `max_completion_tokens` is **not** a field and is silently ignored (`openai/openai.go` 110-131). Default `num_predict` is -1 ("until a stop condition"), which Ollama bounds to **10 x num_ctx** before sending to llama-server (`llm/llama_server.go` `openEndedGenerationContextMultiplier = 10` line 81, `boundedNumPredict` 108-120, applied at 1639 and 2007).
- **What the window counts**: prompt + generated (llama-server slot KV). Ollama's own trim compares only the rendered prompt tokens against `num_ctx` (`server/routes.go` `truncateNativeChatMessages` 3180-3190; `server/prompt.go` 56-66), leaving no room reserved for output.

## Enforcement
Defaults for every request through `/v1/chat/completions` and `/v1/messages`: `truncate` and `shift` are unset, which Ollama treats as **true** (`server/routes.go` 2881 `truncate := req.Truncate == nil || *req.Truncate`; 3060, 3067 for the native path; 2938-2939). Context shift is on for every model family except `deepseek2` (`server/sched.go` `resolveContextShift` / `supportsContextShift` 134-152).

1. **Silent history truncation (default).** Before inference, Ollama drops whole messages from the front (keeping system messages and always the last message) until the rendered prompt's token count is `<= num_ctx` (`server/routes.go` `truncateNativeChatMessages` 3151-3208; `server/prompt.go` `chatPrompt` 23-92). The only trace is a **debug-level** log line `truncating native chat messages which exceed context length` / `truncating input messages which exceed context length`. No response field reports it; `prompt_eval_count` / `usage.prompt_tokens` will just be smaller than expected. **Lulu cannot detect this from the response except by comparing its own count to `usage.prompt_tokens`.**
2. **Rendered path, single message still too long**: with context shift on, Ollama keeps the first `num_keep` tokens (default 4, +BOS) and discards about half of the rest, logging `truncating input prompt` at WARN (`llm/llama_server.go` `completionPromptForRequest` 282-322, `contextShiftPromptLimit` 324-334). With shift off it rejects with 400 and the message `the prompt is longer than the context length currently available to the model; shorten the prompt, adjust the context length in settings, or use a model with a longer context length` (lines 298-302).
3. **Native chat path, last message alone still too long**: forwarded to llama-server, which rejects when prompt tokens `>= n_ctx` with `exceed_context_size_error` (see llamacpp.md). Ollama passes the **raw llama-server JSON text** as the error string (`llm/llama_server.go` 2049-2055 and `statusErrorMessage` 1888-1900), keeping llama-server's status 400.
4. **During generation**: llama-server runs with `--context-shift`, so when the window fills mid-reply it shifts (drops old tokens) and keeps going; it does not stop with a length reason. Generation ends at EOS, at `num_predict`, or at the 10 x `num_ctx` bound, reporting `done_reason: "length"` -> OpenAI `finish_reason: "length"` -> Anthropic `stop_reason: "max_tokens"` (`llm/llama_server.go` 2120-2124; `anthropic/anthropic.go` `mapStopReason` 724-741).

## Token counting
- **No tokenize or count endpoint** in the route table (`server/routes.go` 2019-2074). Ollama tokenizes internally through llama-server's `/tokenize` (`llm/llama_server.go` line 2604) but does not expose it.
- `/v1/messages/count_tokens` is not served (docs table, `docs/api/anthropic-compatibility.mdx` 393).
- **Streaming `/v1/messages` `message_start.usage.input_tokens` is a len/4 character estimate**, not a real count (`middleware/anthropic.go` 792-799 `EstimateInputTokens`; `anthropic/anthropic.go` 1120-1135 "rough estimate of tokens (len/4)"). Final usage comes from `prompt_eval_count`.
- Real counts arrive only after a request: native `prompt_eval_count`, OpenAI `usage.prompt_tokens` (`openai/openai.go` `ToUsage` 263-273), and only after Ollama's silent trim.
- `_debug_render_only: true` (accepted on `/v1/chat/completions` too, `openai/openai.go` line 129) returns the rendered prompt without inference, but no token count.

## Error bodies
Native shape: `{"error": "<string>"}` (`docs/api/errors.mdx`). OpenAI middleware rewraps as `{"error":{"message":...,"type":...,"param":null,"code":null}}` with type `invalid_request_error` for 400, `not_found_error` for 404, else `api_error` (`openai/openai.go` `Error` 21-30, `NewError` 248-260; `middleware/openai.go` `writeError` 65-79). Anthropic middleware rewraps as `{"type":"error","error":{"type":...,"message":...},"request_id":"req_..."}` (`anthropic/anthropic.go` `NewError` 38-62; `middleware/anthropic.go` `writeError` 31-47).

(a) Over the window (only reached when the newest message alone exceeds `num_ctx`, native chat path): HTTP 400. Through `/v1/chat/completions`:
```json
{"error":{"message":"{\"error\":{\"code\":400,\"message\":\"request (9123 tokens) exceeds the available context size (8192 tokens), try increasing it\",\"n_ctx\":8192,\"n_prompt_tokens\":9123,\"type\":\"exceed_context_size_error\"}}","type":"invalid_request_error","param":null,"code":null}}
```
The `message` is llama-server's JSON body as a string. Lulu must parse it a second time. Rendered-path variant (shift disabled) has message `the prompt is longer than the context length currently available to the model; ...` (`llm/llama_server.go` 298-302).

(b) Out of memory:
- Load failure: HTTP 500 via `handleScheduleError` default branch (`server/routes.go` 3218-3231) with message from `WaitUntilRunning` (`llm/llama_server.go` 1293-1340), e.g. `llama-server process has terminated: exit status 1: <last llama-server error line>`; Ollama first retries the load (evict others, lower auto context) when the text matches an OOM substring (`llm/status.go` `outOfMemorySubstrings` 85-100; `server/sched.go` 640-676). Through OpenAI: `type: "api_error"`.
- Model too large even after eviction: `unable to load full model on GPU` (`llm/server.go` line 19, `ErrLoadRequiredFull`) is handled inside the scheduler; whether it reaches the client unchanged is not certain (see open questions).
- Runner crash mid-request: 500 `model runner has unexpectedly stopped, this may be due to resource limitations or an internal error, check ollama server logs for details` (`llm/llama_server.go` 2042-2044, also 1748-1750 for the completion path).
- Queue full: 503 `server busy, please try again.  maximum pending requests exceeded` (`server/sched.go` line 89, `handleScheduleError`).
- In a stream: an error before any output gets a real status and JSON body; after output starts it is an NDJSON line `{"error":"..."}` with status 200 already sent (`server/routes.go` `streamResponse` 2248-2278; `docs/api/errors.mdx`).

## Request quirks
- `tool_choice` is **ignored** on both `/v1/chat/completions` (not a field, `openai/openai.go` 110-131; docs line 248) and `/v1/messages` (parsed, unused; docs line 394). Forced tool use is impossible.
- `max_completion_tokens` ignored; send `max_tokens`.
- `stream_options.include_usage` supported (`middleware/openai.go` 145, 197, 212; docs line 239-240).
- Reasoning: `reasoning_effort` or `reasoning.effort` -> `think` (`openai/openai.go` 766-776, line 775); response carries `message.reasoning` / `delta.reasoning` (lines 35, 46). Anthropic: `thinking` / `output_config.effort`.
- `strict` on tools: not mentioned in docs or the request struct (tools are `api.Tool`); assume ignored.
- No context-size knob on `/v1/*`. Only the native `/api/chat` `options.num_ctx`, Modelfile, or `OLLAMA_CONTEXT_LENGTH`. Native `/api/chat` also accepts `truncate: false` (error instead of trim) and `shift: false` (`api/types.go` 157-166).
- Image tokens are estimated as 768 per image for truncation (`server/prompt.go` line 30).

## Open for the live check
1. Does `/api/ps` `context_length` equal the slot `n_ctx` llama-server really uses? llama.cpp pads per-sequence context to a multiple of 256 (`src/llama-context.cpp` in llama.cpp), so a `num_ctx` that is not a multiple of 256 may differ.
2. With the VRAM-tier default and 2+ parallel, does the OOM fallback show in `/api/ps` immediately after load?
3. Is `ErrLoadRequiredFull` ("unable to load full model on GPU") ever returned to an HTTP client, and with what status?
4. Mid-stream error on `/v1/chat/completions`: `ChatWriter.writeResponse` will try to parse `{"error":"..."}` as a ChatResponse once the status is 200. What does the client actually see?
5. Exact OOM text from a real load failure on Metal (the last llama-server stderr line).
6. Confirm `usage.prompt_tokens` < lulu's own count is a reliable sign that silent truncation happened.
7. With the KV cache reused across turns, does `prompt_eval_count` (and so `usage.prompt_tokens`) count the whole prompt, or only the tokens evaluated after the cached prefix? Lulu's cut rules assume the whole prompt.

## Draft fixtures
In `fixtures/ollama/`:
- `models.json`: `GET /v1/models`. source: `openai/openai.go` `ToListCompletion`@v0.35.0.
- `api-ps.json`: `GET /api/ps`. source: `api/types.go` `ProcessModelResponse` + `server/routes.go` `PsHandler`@v0.35.0.
- `api-show.json`: `POST /api/show`, trimmed to the keys lulu reads (training max). source: `server/routes.go` `GetModelInfo`@v0.35.0.
- `error-overflow.json`: `/v1/chat/completions` over the window (wrapped llama-server body). source: `llm/llama_server.go` `Chat`/`statusErrorMessage` + `middleware/openai.go` `writeError`@v0.35.0, inner body from llama.cpp `server-common.cpp`.
- `error-overflow-anthropic.json`: same through `/v1/messages`. source: `middleware/anthropic.go` `writeError` + `anthropic/anthropic.go` `NewError`@v0.35.0.
- `error-oom.json`: `/v1/chat/completions` after a load failure. source: `llm/llama_server.go` `WaitUntilRunning` + `server/routes.go` `handleScheduleError`@v0.35.0.
