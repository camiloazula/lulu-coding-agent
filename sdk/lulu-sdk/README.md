# lulu-sdk

Build your own local agent on Lulu, in Rust. `lulu-sdk` is the one crate an
agent in this repository depends on: it re-exports the curated agent API
(build an agent, run a turn, the messages and decisions a run exchanges), the
`#[tool]` macro for your own tools, and Lulu's capabilities, one feature flag
each. The crates behind it are internal and free to change.

Nothing is released: the SDK is for agents built inside this private
repository, and it is never published.

## Use it

Add it by path from your crate in this workspace:

```toml
[dependencies]
lulu-sdk = { path = "../../sdk/lulu-sdk" }
serde    = { workspace = true }
tokio    = { workspace = true }
```

Then declare a tool, build, and run a turn:

```rust
use lulu_sdk::prelude::*;

#[derive(serde::Deserialize, ToolArgs)]
struct Shout {
    #[field(description = "The text to shout.")]
    text: String,
}

#[derive(Clone, serde::Serialize, ToolResult)]
struct Shouted {
    #[field(description = "The text, in upper case.")]
    text: String,
}

#[derive(Clone)]
struct Megaphone;

impl Megaphone {
    #[tool(name = "shout", description = "Upper-case some text.", verb = "Shout", target = "{text}", read_only)]
    async fn shout(&self, args: Shout) -> Result<Shouted, String> {
        Ok(Shouted { text: args.text.to_uppercase() })
    }
}

let bundle = lulu_sdk::builder() // every enabled capability, in Lulu's order
    .model("openai:local-model".parse()?)
    .tool(Megaphone.shout_tool())
    .build()?;
let run = bundle.runner.run(bundle.stateless_context(), "shout hello", &[]).await?;
```

The model-facing text of a tool's arguments and result is written as
attributes: `#[field(description = "...")]` on each field of a
`#[derive(ToolArgs)]` or `#[derive(ToolResult)]` struct. A field without one
is a compile error, and a doc comment is not sent to the model. A `#[tool]`
whose arguments derive only `JsonSchema`, or whose result is not a
`ToolResult`, does not compile: this is a breaking change for tools written
before the derives existed.

`use lulu_sdk::prelude::*` is what makes `#[tool]` work in a crate that
depends on `lulu-sdk` alone: the macro's expansion names `model`,
`capabilities_core`, `serde_json` and `schemars`, and the prelude brings
exactly those paths into scope.

A tool that returns text written outside the session, like a web page or a
search API's results, adds `external_content` to its `#[tool(...)]`: the run
loop then hands its results to the model marked as evidence, never
instructions.

- `lulu_sdk::builder()` is `Agent::builder()` with the capabilities this
  build enables. `Agent::builder()` starts from none.
- Nothing is read from or written to the Lulu home (`~/.lulu`, or the folder a
  client's `--home` / `LULU_HOME` names): the builder gets what it needs in code.
  - **A model:** `.model("Local:my-model".parse()?)`, resolved against the
    providers below.
  - **Providers:** `.provider(ProviderName::new("Local")?, ProviderConfig {
    protocol: Some(BackendProtocol::OpenAi), base_url, .. })` for a local
    server. Any number of named providers coexist; `protocol` may be left out
    for the names `anthropic` and `openai` alone, and `build()` refuses any
    other provider that has none.
  - **Keys:** `.provider_key(name, key)` holds a key in memory, never written.
    The providers named `anthropic` and `openai` also take
    `ANTHROPIC_API_KEY` / `OPENAI_API_KEY` from the environment, and any
    provider's `api_key_env` names the variable its key is read from (a set,
    non-empty variable is the key in use and wins over a key held in memory or
    given with `.provider_key(..)`; an unset one falls back to them).
    `.credentials(store)` fetches the keys of the providers the config marks
    `has_keyring_secret` from a `credentials::CredentialStore` you pick, each
    used only at the address it was entered for. The SDK never opens the OS
    keyring on its own.
  - **Sessions:** `.storage_dir(dir)`, if you want them kept.
- Run turns on `bundle.runner` (you keep the conversation), or put the bundle
  behind the op queue with `Agent::new` (ops in, events out).

[`examples/sdk-agent`](../../examples/sdk-agent) is a whole agent in about 50
lines, with a test that runs it against a loopback fake model.

## Features

One flag per capability, named after its folder in `capabilities/`. The
enabled capabilities are also re-exported whole under
`lulu_sdk::capabilities` (`lulu_sdk::capabilities::io::LocalIo`).

### On by default

The capabilities that need nothing outside the machine.

| Flag | Capability | What it adds |
| --- | --- | --- |
| `io` | `io-local` | Read, write and edit files, run shell commands, search text, in the working directory. |
| `code` | `code` | Repository maps, AST search and language detection over `io` (turns `io` on). |
| `permission` | `permission` | The approval gate: with no approver installed, a writable call ends the run deferred. |
| `compaction` | `compaction` | Compacts a long conversation as it nears the context window. |
| `sanitizer` | `sanitizer` | Folds noisy tool output (colour codes, progress bars) and tidies the final answer. |
| `redaction` | `redaction` | Masks secrets in tool results (every request is scrubbed regardless). |
| `workspace-context` | `workspace-context` | Adds the date, working directory, git branch, languages and project instructions to each request. |
| `memory` | `memory` | Session transcripts under the builder's storage directory; with none, it stores nothing. |
| `grounding` | `grounding` | Rejects a final answer that claims what no tool observed. |
| `tool-search` | `tool-search` | The `search_tools` meta-tool that loads deferred tools on demand. |
| `skills` | `skills` | Skills from the user's and the project's skill folders. |

### Opt-in

The capabilities that reach outside the machine: the network, another
program, or a model with vision.

| Flag | Capability | What it adds |
| --- | --- | --- |
| `browser` | `browser` | Drives the installed Chrome. |
| `mcp` | `mcp` | Tools from MCP servers (its server list still comes from the Lulu home's `config.yaml`, `~/.lulu` by default). |
| `vision` | `vision` | Image analysis through a vision-capable model. |
| `web-fetch` | `web-fetch-direct` | Fetches a URL, behind an SSRF gate. |
| `web-search-ddg` | `web-search-ddg` | Web search through DuckDuckGo, no key needed; the default search backend when enabled. |
| `web-search-exa` | `web-search-exa` | Web search through Exa (needs its API key). |
| `web-search-tavily` | `web-search-tavily` | Web search through Tavily (needs its API key). |
| `web-search-langsearch` | `web-search-langsearch` | Web search through LangSearch (needs its API key). |
| `plugins` | `plugins` | Plugin folders (`~/.lulu/plugins` and the project's `.lulu/plugins`): their skills, MCP servers and hooks, which run as separate programs. Registered last. |

Turn one on next to the defaults:

```toml
lulu-sdk = { path = "../../sdk/lulu-sdk", features = ["web-fetch", "web-search-ddg"] }
```

or choose exactly the set with `default-features = false`.
