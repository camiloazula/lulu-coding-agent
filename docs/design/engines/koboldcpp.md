# KoboldCpp

Release read: `v1.122.1`, published 2026-09-26  ·  Repo: https://github.com/LostRuins/koboldcpp  ·  Docs: https://github.com/LostRuins/koboldcpp/wiki and the bundled API spec `embd_res/kcpp_docs.embd` (served by the engine at `GET /api` and `/docs`, `koboldcpp.py` lines 7120-7129; online copy linked from the engine as https://lite.koboldai.net/koboldcpp_api, `koboldcpp.py` line 7086)

**Recommendation: give KoboldCpp its own thin adapter.** The generic OpenAI-compatible path ends up with no window for KoboldCpp. `GET /v1/models` items carry no context field. KoboldCpp also fakes Ollama's `/api/tags`, returning the same model id and no window. Lulu's `merge_context_windows` (`sdk/providers/src/openai.rs`) takes the *first* discovered entry whose id matches, which is that `/api/tags` item, and keeps its `None`. The correct `n_ctx` that `/props` returns later is never used. Even with the window known, KoboldCpp never rejects an oversized request. It silently cuts the front of the prompt, which is where the system prompt and tools are. So lulu must keep its own budget, using the exact count endpoint `/api/extra/tokencount` (it accepts `messages`). The adapter's jobs:
- recognise the engine from `owned_by: "koboldcpp"` or `/api/extra/version`;
- read the window from `/api/extra/true_max_context_length`;
- count with `/api/extra/tokencount`;
- always send `max_tokens`;
- treat `usage.prompt_tokens` smaller than its own count as "truncated".

A separate generic fix also helps: make `merge_context_windows` prefer a discovered entry that has a window. With that fix, the generic path would read `/props` → `n_ctx`, which is the right number.

**Maintenance: actively maintained.** The latest release is `v1.122.1` (2026-09-26). Earlier releases: `v1.121` (2026-09-15), `v1.120` (2026-08-29), `v1.119` (2026-08-16), `v1.118.1` (2026-08-01), roughly one every 2 to 3 weeks (`gh api repos/LostRuins/koboldcpp/releases`). The repo is not archived and was last pushed 2026-10-02. No maintenance-mode or deprecation statement was found in the repo description or releases.

## Protocols served
All of these are routes in `KcppServerRequestHandler` (`koboldcpp.py`, class at line 5512, `do_GET` at 6779, `do_POST` at 7187). Routes match on `clean_path.endswith(...)`, so a `/v1/...` route also answers under any prefix.
- **OpenAI**:
  - `POST /v1/chat/completions` (also `/chat/completions`): api_format 4, line 7756.
  - `POST /v1/completions` (also `/v1/completion`, `/completions`): format 3, line 7754.
  - `GET /v1/models` (also `/models`): lines 6930-6940.
  - `POST /v1/responses`: format 8, line 7775. It is converted into a chat request (`transform_genparams`, line 4983: "Delegate to the chat-completions transform").
  - `/v1/embeddings`, `/v1/audio/*`, `/v1/images/*`.
- **Anthropic Messages**: `POST /v1/messages` (also `/messages`), format 9, line 7777. It is translated to the chat path in `transform_genparams` (api_format 9 branch, about line 4985). There is **no** `/v1/messages/count_tokens` route: grep found none, and an unknown POST path falls through to 404 at line 8408.
- **Native KoboldAI API**:
  - `POST /api/v1/generate` (line 7749) and `/api/extra/generate/stream` (line 7751).
  - Config and info: `/api/v1/config/max_length`, `/api/v1/config/max_context_length`, `/api/extra/true_max_context_length`, `/api/extra/version`, `/api/extra/perf`.
  - Tokens: `/api/extra/tokencount`, `/api/extra/tokenize`, `/api/extra/detokenize`.
- **Ollama emulation**:
  - `GET /api/tags` and `/api/ps` (line 7003): hard-coded fake metadata.
  - `GET /api/version`, returning `{"version":"0.7.0"}` (line 7008, "NOT the kcpp version").
  - `POST /api/show` (line 7550): fake, `model_info: {}`.
  - `POST /api/generate` (format 6, line 7771) and `/api/chat` (format 7, line 7773).
- **llama.cpp emulation**: `GET /props` (lines 7088-7112) and `GET /slots`, which always returns 501 (lines 7114-7118).

## How to recognise it
1. `GET /api/extra/version` returns `{"result":"KoboldCpp","version":"1.122.1",...capability flags}`. This is the most reliable signal: `get_capabilities()` at lines 1520-1538 and `KcppVersion = "1.122.1"` at line 84. The docs example is the same: `kcpp_docs.embd`, `/api/extra/version`. No auth is needed.
2. `GET /v1/models`: each item has `"owned_by":"koboldcpp"` and `"root":"koboldcpp"`. The `id` is `koboldcpp/<model file stem>`, from `friendlymodelname = "koboldcpp/" + sanitize_string(...)` at line 12710. The routing is at lines 6930-6940.
3. The `Server` header is `KoboldCppServer 1` (`server_version = "KoboldCppServer"`, `sys_version = "1"` at lines 5513-5514). Python's `BaseHTTPRequestHandler` sends `server_version + " " + sys_version`. The router proxy class `KcppProxyHandler` sets the same values (lines 5240-5241).
4. `GET /.well-known/serviceinfo` returns `{"software":{"name":"KoboldCpp","version":...}}` (line 7086).
5. Weaker signals:
   - `GET /v1` returns the HTML "KoboldCpp OpenAI compatible endpoint is running!" (line 7160).
   - A 404 body starts "Error: KoboldCpp HTTP Server is running, but this endpoint does not exist" (lines 7173-7177).
   - The Ollama emulation's `/api/tags` reports `"family":"koboldcpp"`. Never treat it as real Ollama.

## Limits
- **Enforced window.** This is global `maxctx`, set from `--contextsize`/`--ctx-size`/`-c`.
  - Default 16384 (`default_maxctx`, line 74), allowed range 256 to 524288 (line 13514). It is assigned at lines 12777-12779.
  - It is **per load** (one model, one context), not per slot or per request.
  - Where to read it, in order of preference:
    - `GET /api/extra/true_max_context_length` → `.value` (lines 6852-6853, "do not advertise this to horde").
    - `GET /props` → `.n_ctx`, also in `.default_generation_settings.n_ctx` (lines 7088-7112).
    - `GET /api/v1/config/max_context_length` → `.value`. It returns `min(maxctx, hordemaxctx or maxctx)` (lines 6840-6841). This is the value AI Horde sees, and it can be *lower* than the true window when `--hordemaxctx` is set.
  - The C++ side clamps it once more at load: non-GGUF (legacy) formats are capped at 16384 (`gpttype_adapter.cpp` lines 3083-3093). `/api/extra/true_max_context_length` still reports the uncapped `maxctx` in that legacy case.
  - A request can lower the window for itself with a body field `max_context_length`, or `options.num_ctx` on Ollama routes. The value is clamped to `maxctx` (`koboldcpp.py` lines 2227 and 2308-2313, line 4937). It can never be raised.
  - In router mode, `/v1/models` lists the admin-dir configs too (lines 6936-6939). `/props` still describes only the loaded model.
- **Training maximum**: not served over HTTP.
  - The GGUF `n_ctx_train` is used only internally to scale RoPE when `--contextsize` exceeds it (`CalcGradientAIRopeFreqBase`, `gpttype_adapter.cpp` lines 2883-2895, used at about lines 3656-3670).
  - So KoboldCpp accepts a window *above* the training maximum. No HTTP field gives lulu the training maximum, so nothing can be mistaken for it.
- **Input limit**: no separate one. The prompt is cut to `window − max_length` (see Enforcement).
- **Output cap.**
  - On the OpenAI routes, `max_length` comes from `max_tokens`, then `max_completion_tokens`, then a default. The default is the chat adapter's `max_length` when present, else `--defaultgenamt`. A value ≤ 0 is replaced by that default (`transform_genparams`, lines 4673-4679). A raw `max_length` key in the body overrides all of these (line 4677).
  - The `--defaultgenamt` default is 2048 (`default_genlen`, line 66). It is clamped to [64, 32768] and to ≤ `contextsize/2` (lines 12781-12782).
  - On Anthropic routes, `max_tokens` is used directly, with the same default (about line 4986).
  - In `generate()`, `--genlimit` (default 0, off) caps every request (lines 2325-2326).
  - Then, if `max_length >= window − hardlimit`, it is cut to `window − hardlimit`. `hardlimit = max(min(window−4,16), int(window·r))`, where `r = 0.2` when the counted text input is under 25% of the window, else 0.35 (`calculate_min_remain_hardlimit`, lines 3491-3494; applied at lines 2314-2329).
  - Net effect: one reply is at most about 80% of the window (small prompts) or 65% (large or multimodal prompts). This happens silently, with only a console warning.
  - `GET /api/v1/config/max_length` returns `maxhordelen`: 1024 unless `--hordegenlen` is set (lines 121, 6837-6838, 12722-12724). It is a Horde setting, **not** the server's output cap or default.
- **What the window counts**: prompt plus generated output. The C++ trim keeps `prompt_tokens + n_predict ≤ n_ctx` (`gpttype_adapter.cpp` lines 6111-6125). Injected "memory" counts too. In the non-jinja path, memory is where the tools list goes. It is added by `AppendDedicatedMemoryAndNegativePrompt` (lines 4250-4295).

## Enforcement
- **Nothing is rejected for size.** In `gpttype_generate`, when `embd_inp.size() + n_predict > nctx`, the oldest prompt tokens are dropped (`offset = embd_inp.size() - nctx + n_predict`) and the BOS token is put back in front ("truncate to front of the prompt if its too long", `gpttype_adapter.cpp` lines 6111-6125).
- Memory (KoboldCpp's pinned prefix, which holds the tools list in non-jinja mode) is kept at the front, and the main prompt is trimmed further to make room (lines 4278-4293).
- In practice, the **start of the chat is cut first**: the system prompt and, in jinja mode, the tool definitions rendered by the template.
- ContextShift and FastForward (on by default; `--noshift` and `--nofastforward` turn them off, lines 13574 and 13580) only reuse the KV cache across turns (`DoContextShifting`, lines 2751-2851). They do not change what the model finally sees.
- Generation cannot run past the window, because room for `n_predict` was reserved.
- `finish_reason` values (lines 5709 and 6001):
  - `"length"`: native `OUT_OF_TOKENS`, meaning `max_length` was reached.
  - `"stop"`: `EOS_TOKEN_HIT` or `CUSTOM_STOPPER`.
  - `"tool_calls"`: when tool calls are parsed (line 5775).
  - Internally `"error"` (`ERROR_ENCOUNTERED`, -2), which becomes an HTTP 500 on OpenAI routes (see Error bodies).
  - Native enum: `expose.h` lines 21-28.
- Anthropic `stop_reason` values: `end_turn`, `max_tokens`, `tool_use`. Anything else becomes `stop_sequence`, including an internal error (lines 5853 and 8023).
- **How to detect truncation**: `usage.prompt_tokens` is the token count actually in context after the trim. It is `current_context_tokens.size() − generated` (`gpttype_adapter.cpp` lines 7524-7525). If it is smaller than lulu's own count, the server truncated.

## Token counting
- **Endpoint**: `POST /api/extra/tokencount`, also `POST /api/extra/tokenize`, which is the same handler (lines 7245-7262).
  - Request: `{"prompt": "<text>", "special": true}` or `{"messages": [...]}`.
  - Response: `{"value": N, "ids": [...], "prompt": "<the text that was counted>"}`.
  - On a bad body: 400 with `{"value": -1}`.
  - Docs: `kcpp_docs.embd`, `/api/extra/tokencount` (the docs omit the `prompt` echo field).
- **What it counts**:
  - With `prompt`: the raw text, with BOS when `special` is true (the default).
  - With `messages` and no `prompt`: the handler runs `transform_genparams(genparams, 4, args.jinja)` (line 7254). That is the same chat templating the chat endpoint uses, so the count includes the template.
- **Caveats**:
  - (1) In non-jinja mode, tools go into `memory`, not into `prompt` (lines 4770-4775). The count leaves them out.
  - (2) In non-jinja mode, if the body includes `tools`, the chat transform calls `determine_tool_json_to_use` on the last message. That runs a real model generation of up to 300 tokens (lines 4532 and 4855). A count request with `tools` can therefore generate text.
  - (3) The chat route turns jinja off when tools are present and `--jinja_tools` is not set (lines 7864-7867). The count route does not, so its templating can differ from what is generated.
  - Lulu should send `messages` without `tools`.
- **Availability**:
  - The count route needs the API password if one is set: `secure_endpoint`, 401 with `{"detail":{"error":"Unauthorized",...}}` (lines 6603-6615).
  - It does not take the generation lock, so it answers during a generation.
- **Detokenize**: `POST /api/extra/detokenize` with `{"ids":[...]}` returns `{"result":"...","success":true}` (lines 7264-7276).

## Error bodies
- **(a) Over the window**: there is no error. The prompt is truncated from the front (see Enforcement), and the reply is a normal 200. Lulu's overflow matchers will never fire. The only signal is the smaller `usage.prompt_tokens`.
- **(b) Out of memory / capacity**:
  - If a decode fails at runtime (for example the backend cannot allocate), the C++ prints "Failed to predict at token position %d! Check your context buffer sizes!" and returns `ERROR_ENCOUNTERED` (`gpttype_adapter.cpp` lines 6847-6858).
  - On `/v1/chat/completions` and `/v1/completions`, that becomes **HTTP 500** with this body (`make_openai_generation_error`, `koboldcpp.py` lines 5671-5673; status at lines 7914-7927):
    ```json
    {"error": {"message": "The model failed to generate a response.", "type": "server_error", "param": null, "code": "server_error"}}
    ```
    Any Python exception during generation gives the same body (lines 6465-6473). It never says "out of memory", so lulu's OOM matchers will not fire: it is a generic server error.
  - With `X-KoboldCpp-Keepalive: true` on a non-streamed request, after 15 s the server commits HTTP 200 and sends padding spaces. A later error then arrives as this same JSON body with **status 200** (lines 6482-6494 and 7921-7926).
  - On `/v1/messages`, a failed generation is **not** turned into an error. It returns 200 with empty text and `stop_reason: "stop_sequence"`, because the error branch only covers formats 3 and 4 (lines 5710 and 5853).
  - A model that does not fit fails at load time, before the server is up. There is no HTTP body.
- **SSE**: once a stream has started, the error is written as `data: {"error":{...same...}}\n\ndata: [DONE]\n\n` and the connection closes (lines 7914-7920).
- **Busy**: **HTTP 503** with `{"detail": {"msg": "Server is busy; please try again later.", "type": "service_unavailable"}}` (lines 7662-7669).
  - It only happens when the queue is full. `--multiuser` defaults to 10, so up to 9 requests wait on the lock before a 503 (lines 71, 7652-7661, 13571).
  - Lulu's `is_transient_overload` lowercases the body and matches "server is busy", so this is retried.
- **Rate limit** (`--ratelimit`): 503 with `{"detail":{"msg":"You are sending requests too quickly. Please try again in N seconds.","type":"service_unavailable"}}` (lines 7638-7648).
- **Payload over `--maxrequestsize`** (default 32 MB): **500** with `{"detail":{"msg":"Payload is too big. Max payload size is 32MB.","type":"bad_input"}}` (lines 7194-7202).

## Request quirks
- **Tool calling** has two modes:
  - **Default (no `--jinja_tools`)**: tools are emulated.
    - The tools list is put into memory as `### Available Tools:` with compressed schemas (lines 4771-4776 and `compress_tools_array`).
    - A grammar-constrained poll generation, max 300 tokens, decides yes or no and picks the tool. `tool_choice` `"auto"` and `"required"` are honoured, and `"none"`/null skips tools (`determine_tool_json_to_use`, lines 4451-4557).
    - A GBNF grammar then forces a JSON array with one call, `id` `"call_001"` (lines 4863-4876). Expect **at most one tool call per turn**, and higher latency because of the extra poll.
    - A dict `tool_choice` (a named function) is passed through to `extract_tool_info_from_tool_array`.
  - **With `--jinja --jinja_tools`**: the model's own chat template renders the tools. Output is parsed by llama.cpp's native parser (`native_parse_toolcall_tags`, lines 4045-4083). There, a dict `tool_choice` is turned into `"required"` (lines 4061-4067), and temperature is capped at 1.0 (default 0.5) (lines 4765-4767).
  - `/api/extra/version` → `.jinja` tells whether `--jinja` is on (line 1534). Nothing reports `--jinja_tools`.
  - A streamed request with tools is buffered and then fake-streamed, with `: keepalive` comment padding while it waits (lines 5900-5921, 7929 onwards).
- **`strict`**: not read anywhere in `koboldcpp.py` (grep). It is ignored and does not cause an error.
- **`stream_options.include_usage`**: honoured. A final chunk with `choices: []` and `usage` comes before `[DONE]` (lines 6364-6372 and 8157-8158).
- **`max_tokens` vs `max_completion_tokens`**: both are accepted, and `max_tokens` wins (line 4676). Always send one. The fallback default is about 2048 at most, and any value is silently reduced to about 65-80% of the window.
- **Reasoning**:
  - Think blocks are split into `message.reasoning_content` (chat only). With `encapsulate_thinking: false` they stay inline (lines 5728-5745 and 5791-5795).
  - `reasoning_effort` (`none`/`minimal`/`low`/`medium`/`high`) sets a thinking budget of 0/10/25/50/75% of `max_length` (lines 2332-2345). It is also passed to the jinja template (lines 4749-4750). `chat_template_kwargs` is merged into the template kwargs.
- **Context knob**: a body field `max_context_length` lowers the effective window for that request; it cannot raise it (lines 2227 and 2308-2313). No extra-body knob makes the window bigger.
- **Auth**: `/v1/models` and `/props` need no auth. The count routes do need it when `--password` is set.

## Open for the live check
- Does a real CUDA/Metal out-of-memory during decode reach the `Failed to predict` path (HTTP 500 generic body), or does ggml abort the whole process (connection reset)?
- In legacy (non-GGUF) mode, `/api/extra/true_max_context_length` reports `maxctx` while the C++ clamps it to 16384. Confirm this mismatch only applies to legacy formats (`file_format != GGUF_GENERIC`).
- Does `usage.prompt_tokens` on a truncated request equal `n_ctx − max_length` exactly, so it can serve as a reliable truncation signal, including when ContextShift and FastForward reuse the cache?
- Does a `/api/extra/tokencount` count with `messages` match `usage.prompt_tokens` for the same untruncated chat request (BOS, generation prompt, no tools)?
- Which `sanitize_string` characters change in the model id? (The fixture assumes `[A-Za-z0-9._-]` passes through unchanged.)
- With `--jinja_tools`, can the native parser return more than one tool call in a turn, and are the ids unique (`call_<random 5 digits>`)?

## Draft fixtures
All files are in `fixtures/koboldcpp/`, and each has a `.provenance` sidecar.
- `models.json`: `GET /v1/models`, also `/api/v1/models`. Source: `koboldcpp.py@v1.122.1` lines 6930-6940.
- `props.json`: `GET /props`. Source: `koboldcpp.py@v1.122.1` lines 7088-7112.
- `true-max-context-length.json`: `GET /api/extra/true_max_context_length`. Source: lines 6852-6853.
- `max-context-length.json`: `GET /api/v1/config/max_context_length`. Source: lines 6840-6841.
- `max-length.json`: `GET /api/v1/config/max_length` (the Horde value, not the output cap). Source: lines 6837-6838.
- `version.json`: `GET /api/extra/version`. Source: `get_capabilities()`, lines 1520-1538.
- `api-tags.json`: `GET /api/tags`, the Ollama emulation with hard-coded fake metadata. Source: lines 7003-7007.
- `api-v0-models.404.txt`: the 404 text/html body for an unknown path such as `/api/v0/models`. Source: lines 7173-7177.
- `count.request.json`: docs, `embd_res/kcpp_docs.embd@v1.122.1`, `/api/extra/tokencount` example.
- `count.json`: the response shape from source (lines 7245-7262), with ids from the docs example.
- `error-generation-failed.json`: HTTP 500 for a generation failure, including a decode/alloc failure. Source: lines 5671-5673 and 7914-7927.
- `error-generation-failed.sse.txt`: the same error inside an SSE stream. Source: lines 7914-7920.
- `error-busy.json`: HTTP 503 busy. Source: lines 7662-7669.
- No `error-overflow.json`, because KoboldCpp has no overflow error. It truncates silently.
