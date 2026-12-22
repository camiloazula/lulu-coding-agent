<p align="center">
  <img src="clients/app/assets/icon.svg" width="104" alt="The LULU icon: an orange neuron with two eyes on a dark tile">
</p>

<h1 align="center">LULU</h1>

<p align="center">
  <b>A harness tailor-made for local models.</b><br>
  A fully open-source coding agent, for your terminal and your desktop.
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#made-for-local-models">Why local</a> ·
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

Small models stall, loop and say "done" too early. The harness expects that,
and handles it in code instead of hoping the prompt is enough.

| When the model | The harness |
| --- | --- |
| says "let me…" and stops | says that nothing ran, and asks for the tool call |
| writes a tool call as plain text | recovers the call, or asks for a real one |
| repeats itself | stops the stream early |
| changes code and says "tests pass" with nothing run | sends the answer back |
| has a small context window | reads the limit the server reports, or the one you set, and plans around it |

LULU detects Ollama, llama.cpp, LM Studio, vLLM, SGLang, oMLX, mlx_lm and
Splash from the server's own answers. Any other server that speaks the OpenAI
or Anthropic protocol works too, cloud or local.

## Fully open source

The agent, the terminal UI, the desktop app and the SDK are all in this
repository, under MIT or Apache-2.0.

- **Local first.** No account, and telemetry is off until you set an address
  for it. With a local model, your code stays on your machine unless a tool or a
  command the model runs sends it out ([what leaves](SECURITY.md#what-leaves-your-machine)).
- **You hold the gate.** Choose when LULU asks before it edits or runs
  something. On macOS and Linux its commands run in an OS sandbox
  ([what is guaranteed](SECURITY.md)).

## In your terminal

<p align="center">
  <img src="docs/tour.gif" width="760" alt="A session in the terminal: a request, the answer streaming in, an edit waiting for approval and then its diff, the command palette, and the settings">
</p>

The same agent runs one request and exits with `lulu -1 "explain src/main.rs"`,
and works inside editors that speak the Agent Client Protocol with `lulu acp`.

## Install

LULU is built from source; there are no prebuilt binaries. With
[Rust](https://rustup.rs) 1.99 or newer, on macOS or Linux:

```bash
cargo install --locked --git https://github.com/camiloazula/lulu-coding-agent lulu
```

Then run `lulu` in a project:

1. `/provider` adds your model server. A local one needs no key.
2. `/model` picks the model.
3. `/mode` chooses how much it asks. It starts at `auto`, which runs what the
   guards find safe and asks about the rest.
4. Type a request. `?` lists every key and command.

### The desktop app (macOS)

It also needs [`just`](https://github.com/casey/just) and Xcode's command line
tools:

```bash
git clone https://github.com/camiloazula/lulu-coding-agent && cd lulu-coding-agent
just bundle
open target/bundle/Lulu.app
```

## Learn more

- [Configuration](docs/configuration.md): models, permissions, the sandbox, MCP
  servers and skills.
- [Plugins](docs/plugins.md): add web search or a browser, or write your own.
- [SDK](sdk/lulu-sdk/README.md): build your own agent on the same core,
  from a clone of this repository.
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
