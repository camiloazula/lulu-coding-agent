# Other OpenAI-compatible local engines (short survey)

**Why these five:** they have the most use and activity as local OpenAI-compatible servers that coding agents point at. **llamafile** has 26.2k stars and released on 2026-09-15. **Lemonade** has 5.8k stars and releases weekly. **Docker Model Runner** has only 655 stars, but it ships inside Docker Desktop and its docs target Cline, Continue and Cursor. **vllm-mlx** (1.6k stars, released 2026-09-17) is the MLX server that advertises Claude Code support. **TabbyAPI** (1.45k stars, commits on 2026-09-28) is the standard ExLlamaV3 server. The others are left out for these reasons:
- GPT4All: no push since 2025-05-27.
- MLC-LLM: no GitHub releases.
- Llama Stack: an app framework, not an engine.
- RamaLama and Xinference: they mostly run llama-server or vLLM underneath, which the existing adapters already cover.
- Nexa SDK: aimed at Qualcomm NPUs.

Star, push and release data comes from `gh api repos/<org>/<repo>` and `gh api repos/<org>/<repo>/releases/latest`, run on 2026-10-02.

---

## llamafile

**Release:** `0.10.6`, published 2026-09-15. Not archived. Repo: https://github.com/Mozilla-Ocho/llamafile

**What runs underneath:** llama.cpp's own `tools/server`, compiled into the binary with patches.
- The `llama.cpp` submodule is pinned to commit `0177dcc7300bad8914bb838baabce87899812491` (`gh api repos/Mozilla-Ocho/llamafile/contents/llama.cpp?ref=0.10.6`).
- The server patches do not touch routes. They add only a sandbox and TUI callbacks: `llama.cpp.patches/patches/tools_server_server.cpp.patch` at https://raw.githubusercontent.com/Mozilla-Ocho/llamafile/0.10.6/llama.cpp.patches/patches/tools_server_server.cpp.patch
- The docs call it "llama.cpp's built-in HTTP server" (https://raw.githubusercontent.com/Mozilla-Ocho/llamafile/0.10.6/docs/running_llamafile.md L75–99).
- Server mode is reached with `--server`, or by default in "combined mode" on :8080 (same file, L125–131).

**Verdict:** the llama.cpp adapter applies unchanged. At the pinned commit the server registers `/props`, `/v1/models`, `/tokenize` and `/v1/messages/count_tokens` (https://raw.githubusercontent.com/ggml-org/llama.cpp/0177dcc7300bad8914bb838baabce87899812491/tools/server/server.cpp L236–267).

**Enforced window:** `GET /props` → `default_generation_settings.n_ctx`, the same as llama-server. It is set by `-c/--ctx-size`, where "`0` means to use the model default" (https://raw.githubusercontent.com/Mozilla-Ocho/llamafile/0.10.6/docs/cli_arguments.md L89).

**Recognition:** it cannot be told apart from llama-server. `owned_by` is `"llamacpp"` (llama.cpp@0177dcc `tools/server/server-context.cpp` L5119). This is harmless, because the same adapter applies either way.

---

## Docker Model Runner (DMR)

**Release:** `v1.2.8`, published 2026-08-12. Not archived. Repo: https://github.com/docker/model-runner. Docs: https://docs.docker.com/ai/model-runner/api-reference/

**What runs underneath:** DMR is a Go scheduler and proxy in front of per-model backend processes.
- The default backend is llama.cpp's `llama-server` (`pkg/inference/backends/llamacpp/llamacpp.go` L32, `Name = "llama.cpp"`).
- Optional backends are vLLM, SGLang, MLX and diffusers (`pkg/inference/backends/*`).
- The proxy forwards only a fixed route list: `/engines[/{backend}]/v1/{chat/completions,completions,embeddings,messages,messages/count_tokens,models}`, `rerank`, `score` and `images` (https://raw.githubusercontent.com/docker/model-runner/v1.2.8/pkg/inference/scheduling/http_handler.go L81–127).
- Any other path under `/engines` gets a 404 `not found` (same file, L67–69). **`/props` and `/tokenize` are not passed through.**
- `/v1/*` is an alias that prepends `/engines` (`pkg/middleware/alias.go`; `pkg/routing/router.go` L83–84).
- Ollama `/api/{tags,ps,show,chat,generate,…}` is emulated (`pkg/ollama/http_handler.go` L72–79). Its `/api/tags` details carry no context field (`pkg/ollama/api.go` L45–61).
- Anthropic is served at `/anthropic/v1/messages` (`pkg/anthropic/handler.go` L21).
- Documented base URL: `http://localhost:12434/engines/v1` (docs page above, "Base URLs for third-party tools").

**Verdict:** this needs a small adapter of its own, or the generic path plus one extra key. The llama.cpp adapter does not apply, because `/props` is not reachable. Token counting can still use `POST /engines/v1/messages/count_tokens`, which is forwarded to the backend.

**Window:** there are two places, and neither is guaranteed to hold the window the backend actually got.
1. **`GET /engines/v1/models` → `data[].dmr.context_window`** (https://raw.githubusercontent.com/docker/model-runner/v1.2.8/pkg/inference/models/api.go L83–89, L96–102).
   - This is the *packaged* model config's `context_size`, set by `docker model package --context-size` (`pkg/distribution/types/config.go` L104, L121).
   - The key is under `dmr`, which is not in lulu's recursion list.
2. **`GET /engines/_configure?model=<m>`** returns `[{"Backend","Model","ModelID","Mode","Config":{"context-size":N,…}}]`.
   - The outer keys are Go field names because they have no JSON tags (`pkg/inference/scheduling/api.go` L115–121, `pkg/inference/backend.go` L258–260, `http_handler.go` L525–546).
   - It holds only runtime overrides from `docker model configure` or the Ollama `num_ctx` option (`pkg/ollama/http_handler.go` L397–425).

The precedence is: runtime `context-size` > packaged `context_size` > no `--ctx-size` flag at all, which leaves llama-server's own default (`pkg/inference/backends/llamacpp/llamacpp_config.go` L76–80, L97–108). vLLM maps the same value to `--max-model-len` (`vllm_config.go` L63–65, L97–101).

**Recognition:** `owned_by: "docker"`, described as "always" in the source comment (`api.go` L74, L112–113). The `dmr` object on each model is also distinctive.

---

## Lemonade

**Release:** `v2026.40.0`, published 2026-09-30. Not archived. Repo: https://github.com/lemonade-sdk/lemonade

**What runs underneath:** `lemond`, a C++ router that spawns one backend process per model, chosen by "recipe".
- Text recipes: `llamacpp`, which launches `llama-server` with `--parallel 1`; `flm` (FastFlowLM NPU); `ryzenai-llm`; and experimental `vllm` (ROCm) and `ds4` (https://raw.githubusercontent.com/lemonade-sdk/lemonade/v2026.40.0/docs/dev/backends-reference.md L10–26, L233–235).
- Documented base URL: `http://localhost:13305/api/v1`. The prefixes `/api/v1`, `/api/v0`, `/v1` and `/v0` are all accepted (https://raw.githubusercontent.com/lemonade-sdk/lemonade/v2026.40.0/docs/api/openai.md L501, L711).

**Verdict:** generic handling covers the window. `GET <base>/models` returns `context_length`, which is the first key in lulu's list to match. `/props` is not in Lemonade's documented llama.cpp surface (`docs/api/llamacpp.md` L5–14), so the llama.cpp adapter should not be assumed.

**Enforced window:** `GET /api/v1/models` → `data[].context_length`.
- The docs define it as the "loaded value when the model is running, the configured `ctx_size`, or the discovered cloud provider context length otherwise (omitted when neither is known)" (`docs/api/openai.md` L1045, example L988–993).
- `data[].max_context_window` is the *training maximum* taken from GGUF metadata (L1044). It is not in lulu's key list, which is good.
- Cloud models may also carry `max_output_tokens` and `max_completion_tokens` (L1046–1047).
- Two cross-checks:
  - `GET /api/v1/health` → `all_models_loaded[].recipe_options.ctx_size` (https://raw.githubusercontent.com/lemonade-sdk/lemonade/v2026.40.0/docs/api/lemonade.md L1484–1594).
  - `GET /api/v1/models/{id}/options` → `resolved_ctx_size`. Here `ctx_size: -1` means automatic (L399–456).

**Token counting:** `POST /api/v1/tokenize` is forwarded to llama.cpp `/tokenize` and returns `{"tokens":[…]}`. It counts raw text and is available for the `llamacpp` recipe only (`docs/api/llamacpp.md` L370–442).

**Recognition:** `owned_by: "lemonade"` is "always" (`docs/api/openai.md` L1040). `recipe` and `checkpoint` on each model are also distinctive.

---

## vllm-mlx

**Release:** `v0.5.0`, published 2026-09-17. Not archived. Repo: https://github.com/waybarrios/vllm-mlx

**What runs underneath:** its own FastAPI server on MLX, built on `mlx-lm` and `mlx-vlm` (https://raw.githubusercontent.com/waybarrios/vllm-mlx/v0.5.0/pyproject.toml L42–44). Despite the name, it is not vLLM, and it is not `mlx_lm.server`; it has its own continuous batching and paged KV cache (README L18).
- Routes include `/v1/models`, `/v1/chat/completions`, `/v1/completions`, `/v1/responses`, `/v1/messages` and `/v1/messages/count_tokens` (https://raw.githubusercontent.com/waybarrios/vllm-mlx/v0.5.0/vllm_mlx/server.py L4151, L5231–6052).

**Verdict:** generic handling applies. Neither the vLLM adapter nor the mlx_lm adapter applies.

**Window:** none found.
- `/v1/models` items are only `{id, object, created, owned_by}` (`vllm_mlx/api/models.py` L347–360).
- `/health` and `/v1/status` carry no context field (`server.py` L3858–3990).
- A grep of `server.py` finds no `max_model_len`, `context_length` or `max_position` field.
- The output cap is configurable: `--max-tokens`, default 32768, is the default reply cap. `--max-request-tokens`, default 32768, rejects a larger client `max_tokens` with `"max_tokens exceeds server limit (N)"` (`docs/reference/cli.md` L47–48; `server.py` L199, L292–295).

**Token counting:** `POST /v1/messages/count_tokens` sums `tokenizer.encode()` over the system, message text, tool input and tool result pieces. It counts raw text, with no chat template (`server.py` L6048–6120). That makes it an undercount.

**Recognition:** `owned_by: "vllm-mlx"` (`api/models.py` L353). Embedding and reranker models use `"vllm-mlx-embedding"` and `"vllm-mlx-reranker"` (`server.py` L4160–4166).

---

## TabbyAPI (ExLlamaV3)

**Release:** none. The repo has **no GitHub releases and no tags**, and its README declares it "a rolling release" (L40–42). Read at `main`, `be74bf0a00bcb3a518e6feb7606f150c189be637`, committed 2026-09-28. Not archived. Repo: https://github.com/theroyallab/tabbyAPI

**What runs underneath:** its own FastAPI server. At this commit the only text backend is ExLlamaV3 (`backends/exllamav3/`), plus `infinity` for embeddings.

**Verdict:** generic handling works through `/props`, but **the llama.cpp adapter must not claim it on `/props` alone**:
- TabbyAPI serves a llama-server-shaped `/props` whose `default_generation_settings.n_ctx` is the loaded `max_seq_len`. The generic recursion finds it.
- It has no `/tokenize`. Its tokenizer is `POST /v1/token/encode` with `{text: str | messages[]}` → `{tokens, length}`, and that endpoint can apply the chat template (`endpoints/core/types/token.py` L26–41; `endpoints/core/router.py` L399–425).

**Enforced window:** `GET /v1/model` → `parameters.max_seq_len` (`endpoints/core/types/model.py` L11–17; `router.py` L128–135). It is mirrored in `GET /props` → `default_generation_settings.n_ctx` (https://raw.githubusercontent.com/theroyallab/tabbyAPI/be74bf0a00bcb3a518e6feb7606f150c189be637/endpoints/core/router.py L138–157).
- When the user does not set it, it defaults to the model's `max_position_embeddings`, otherwise 8192 (`backends/exllamav3/model.py` L373–380).

**Trap in `/v1/models`:** entries carry `meta.{n_ctx_train, n_ctx}` in llama-server's shape (`types/model.py` L31–42; `common/model_meta.py` `read_model_meta`).
- With an admin key, *or with auth disabled* (`common/auth.py` L192–194), the list holds **every model on disk**. Those entries have only `n_ctx_train`, taken from `config.json`, and `n_ctx` is null (`endpoints/core/utils/model.py` L18–33).
- So a generic pass that recurses into `meta` could take the **training maximum**. Only the loaded model's entry gets `n_ctx` set, and only in the non-admin listing (L36–64).

**Recognition:**
- `owned_by: "tabbyAPI"` (`types/model.py` L51).
- `GET /.well-known/serviceinfo` → `software.name: "TabbyAPI"` (`router.py` L73–99).

---

## Open for the live check

1. **DMR:**
   - When neither a runtime nor a packaged context size is set, DMR passes no `--ctx-size`. What window does the bundled llama-server then load with?
   - Do `/engines/v1/models` `dmr.context_window` or `/engines/_configure` ever reflect that default?
2. **DMR:** what root will lulu derive from the documented base `http://localhost:12434/engines/v1`?
   - If the root is `…/engines`, every probe (`/api/tags`, `/props`, …) gets a 404.
   - If the root is `…:12434`, `/api/tags` returns 200 with the Ollama list but no context. Confirm that this does not make lulu pick the Ollama adapter and call `/api/ps`, which DMR emulates in its own shape.
3. **DMR:** lulu's generic pass visits only its listed nested keys (`sdk/providers/src/context_window.rs`), so `dmr.context_window` is not read. That number is the packaged default, not the runtime size, so DMR stays without a window unless configured (see `../engines.md`).
4. **Lemonade:**
   - Is there an undocumented `/props` or bare `/tokenize` passthrough at the server root?
   - Does `context_length` really change when `/api/v1/load` passes a different `ctx_size`, as the docs say?
5. **Lemonade:** for `ryzenai-llm` and `flm`, is `context_length` present and enforced the same way as for `llamacpp`?
6. **vllm-mlx:** is any context limit enforced at all? Does an over-long prompt fail with an MLX error, or does it run until memory is exhausted?
   - Check whether `max_kv_size` in the scheduler config (`server.py` L1482–1495, L3741–3753) bounds or rotates the KV cache.
7. **TabbyAPI:** does lulu's generic pass recurse into `meta` on `/v1/models` entries? If it does, it may take `n_ctx_train` from unloaded models when auth is disabled. Prefer `/props` or `/v1/model`.
8. **TabbyAPI:** if lulu's llama.cpp adapter keys on `/props`, it will misidentify TabbyAPI. Use `owned_by: "tabbyAPI"` or `/.well-known/serviceinfo` to exclude it, and check this live.
9. **llamafile:** confirm `owned_by: "llamacpp"` on a real 0.10.6 binary, and that `/props` answers in combined mode as well as in `--server` mode.
