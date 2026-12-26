<p align="center">
  <img src="clients/app/assets/icon.svg" width="104" alt="The LULU icon: an orange neuron with two eyes on a dark tile">
</p>

<h1 align="center">LULU</h1>

<p align="center">
  <b>A harness tailor-made for local models.</b><br>
  A fully open-source coding agent, for your desktop, your terminal and your editor.
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#made-for-local-models">Made for local models</a> ·
  <a href="#app-terminal-editor">App, terminal, editor</a> ·
  <a href="#whats-inside">What's inside</a> ·
  <a href="docs/configuration.md">Docs</a> ·
  <a href="#licence">MIT or Apache-2.0</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-dark.png">
    <img src="docs/screenshots/app-light.png" width="900" alt="The desktop app on a local Ollama model: sessions grouped by project, a finished turn that added a flag, and the diff of the change in the review pane">
  </picture>
</p>

## Made for local models

On your own machine the context window is small, every prompt token takes
time, and each model server has its own rules. LULU's harness is designed
around those facts.

- **Small requests.** LULU's own instructions and its core tools come to about
  10 KB of every request. Other tools are listed by name and load when the
  model calls one, so the window goes to your code.
- **A stable start.** LULU keeps the start of each request the same where it
  can and puts what changes at the end, so your server can reuse its prompt
  cache.
- **Knows your server.** LULU recognises Ollama, llama.cpp, LM Studio, vLLM,
  SGLang, oMLX, mlx_lm and Splash from their own answers. It reads the window
  the server enforces, or takes the one you set, and uses the engine's own
  setting for thinking where it has one.
- **Fits the window.** Once the window is known, every request is sized to it,
  with room for the reply set aside first. A long tool result goes to a file, with an
  excerpt left in its place, and a long session is summarised before the
  window fills.
- **Answers from evidence.** LULU records what each turn read, changed and
  ran. A claim that tests pass, a count of matches or a `file:line` reference
  is checked against that record.

Any other server that speaks the OpenAI or Anthropic protocol works too, cloud
or local.

## App, terminal, editor

The same agent, three ways to use it.

- **Desktop app.** Several sessions at once, grouped by project. Each
  file changed with the edit tools is listed for you to review, revert or
  commit. Run `lulu-app`: it is the picture at the top.
- **Terminal UI.** Run `lulu` in any project folder. `lulu -1 "explain src/main.rs"`
  answers once and exits.
- **Editor, over ACP.** `lulu acp` serves any editor that speaks the Agent
  Client Protocol, such as Zed.

<p align="center">
  <img src="docs/tour.gif" width="760" alt="A session in the terminal: a request, the answer streaming in, an edit waiting for approval and then its diff, the command palette, and the settings">
</p>

## What's inside

### Capabilities

LULU's tools and safeguards are capabilities, built in and listed under
`/capabilities`.

| Capability | What it does |
| --- | --- |
| `io` | Reads, writes and edits files, searches text, and runs commands. |
| `code` | Maps the symbols of a repository and searches code by its structure. |
| `workspace-context` | Tells the model the date, the folder, the branch and which guide to read (`AGENTS.md` or `CLAUDE.md`). |
| `memory` | Saves sessions and recalls earlier turns. |
| `compaction` | Summarises older turns as the window fills. |
| `tool-search` | Loads a tool when the model needs it. |
| `grounding` | Checks answers and package installs against evidence. |
| `sanitizer` | Trims noisy tool output before the model reads it. |
| `permission` | Decides what runs, what asks and what is refused. |
| `redaction` | Scrubs the secrets it recognises from what the model is sent. |
| `web-fetch` | Reads a web page as clean text. |
| `vision` | Describes an image file, with a vision model. |
| `skills` | Loads your `SKILL.md` guides when they fit. |
| `mcp` | Adds the tools of your MCP servers. |
| `plugins` | Adds skills, MCP servers and hooks from plugin folders. |

### Guards

Four guards from [milo-guards](https://github.com/camiloazula/milo-guards) check
commands, file paths, secrets and fetches before they happen. They run offline
and ask no model.

| Guard | What it reads |
| --- | --- |
| `shell` | Each command in a line, with its flags, paths and redirects. |
| `file` | The path of each read, write and edit. |
| `secrets` | Keys and passwords on their way into a file or a command. |
| `url` | The address of each fetch. |

They also read the arguments of MCP tools. In `manual` and `auto` a finding asks
you first. In `bypass` it runs, except the most destructive commands, which are
refused: that catches a mistake, not a line written to get past it.

### Plugins

Install one with `lulu plugin add <name>`, or [write your own](docs/plugins.md).
These need Node.js.

| Plugin | What it adds |
| --- | --- |
| `lulu-tavily`, `lulu-exa`, `lulu-brave` | Web search with Tavily, Exa or Brave Search. |
| `lulu-chrome` | Browsing in your installed Chrome, with a profile of its own. |
| `lulu-playwright` | Browsing in a Playwright browser. |

## Fully open source

The agent, the terminal UI, the desktop app and the SDK are all in this
repository, under MIT or Apache-2.0.

- **Local first.** No account, and telemetry is off until you set an address
  for it. With a local model, your code stays on your machine unless a tool or a
  command the model runs sends it out ([what leaves](SECURITY.md#what-leaves-your-machine)).
- **You hold the gate.** Choose when LULU asks before it edits or runs
  something. On macOS and Linux its commands run in an OS sandbox; on Windows
  there is none, so the gate is all that holds them
  ([what is guaranteed](SECURITY.md)).

## Install

One command builds each from source, with [Rust](https://rustup.rs) 1.99 or
newer. There are no ready-made downloads.

The terminal UI and the editor server:

```bash
cargo install --locked --git https://github.com/camiloazula/lulu-coding-agent lulu
```

The desktop app:

```bash
cargo install --locked --git https://github.com/camiloazula/lulu-coding-agent lulu-app
```

Then run `lulu` or `lulu-app` in a project:

1. `/provider` adds your model server. A local one needs no key.
2. `/model` picks the model.
3. `/mode` chooses how much it asks. It starts at `auto`, which runs what the
   guards find safe and asks about the rest.
4. Type a request. In the terminal, `?` lists every key and command.

On Windows, also install [Git for Windows](https://gitforwindows.org): LULU runs
commands with [its `bash`](docs/configuration.md#the-shell).

On Linux the app needs the system libraries that the `apt-get install` line in
[`ci.yml`](.github/workflows/ci.yml) names. On a Mac,
[`just bundle`](CONTRIBUTING.md#the-app-bundle) builds `Lulu.app` from a clone,
for the Dock and for notifications.

### Platforms

| | Terminal and editor | Desktop app |
| --- | --- | --- |
| macOS | yes | yes |
| Linux | yes | builds and opens, tested mostly on macOS |
| Windows | yes, with Git for Windows and no OS sandbox | builds and passes its tests, not tried by hand |

## Learn more

- [Configuration](docs/configuration.md): models, permissions, the sandbox, MCP
  servers and skills.
- [Plugins](docs/plugins.md): add web search or a browser, or write your own.
- [SDK](sdk/lulu-sdk/README.md): build your own agent on the same core,
  from a clone of this repository.
- [Architecture](docs/architecture.md): how the pieces fit together.
- [Security](SECURITY.md): what LULU guarantees, and how to report a problem.
- [Contributing](CONTRIBUTING.md): build it, test it, send a change.

## Licence

Copyright (c) 2026 Camilo Azula. Licensed under either of
[Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option. Unless you
explicitly state otherwise, any contribution intentionally submitted for
inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.

Third-party notices for each binary are in
[THIRD-PARTY-NOTICES-lulu.md](THIRD-PARTY-NOTICES-lulu.md) and
[THIRD-PARTY-NOTICES-lulu-app.md](THIRD-PARTY-NOTICES-lulu-app.md), and
[NOTICE](NOTICE) records what is adapted from other projects.

<sub>LULU edits the files and runs the commands the model proposes, under the
permission mode you choose, and sends what it gathers to the endpoints you
configure. You are responsible for what you point it at and for what it does on
your behalf. It is provided "as is", without warranty of any kind, and the
author accepts no liability for any loss or damage arising from its use. The
licence texts have the full terms.</sub>
