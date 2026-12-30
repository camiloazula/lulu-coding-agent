# Configuration

How to set lulu up: the files it reads, providers and keys, the permission
mode, the sandbox, MCP servers, engines, and what a project's own config may
set. What lulu guarantees about keys, the sandbox and a project's config is in
[SECURITY.md](../SECURITY.md); this page says how to change each setting.

- [Settings and files](#settings-and-files)
- [Where lulu keeps things](#where-lulu-keeps-things)
- [A separate home for one agent](#a-separate-home-for-one-agent)
- [Command line](#command-line)
- [Environment variables](#environment-variables)
- [Providers and models](#providers-and-models)
- [Keys](#keys)
- [Local engines](#local-engines)
- [Reasoning effort](#reasoning-effort)
- [Permission modes](#permission-modes)
- [The shell](#the-shell)
- [The sandbox](#the-sandbox)
- [Projects](#projects)
- [Profiles](#profiles)
- [Capabilities](#capabilities)
- [MCP servers](#mcp-servers)
- [Appearance, logs and telemetry](#appearance-logs-and-telemetry)
- [A project's config](#a-projects-config)

## Settings and files

Most settings have a place in the settings sheet: `/settings` in the terminal
UI, Settings in the desktop app, one tab or page each. What you change there is
saved to your own config file, `config.yaml` in the Lulu home, as YAML. You can
edit the file by hand.

| Key | What it sets |
| --- | --- |
| `model` | The selected model, as a `provider` and an `id`. |
| `providers` | Each provider you named: protocol, address, key, engine, per-model settings ([Providers and models](#providers-and-models)). |
| `key_store` | Where provider keys are kept, `keyring` (the default) or `env` ([Keys](#keys)). |
| `profile` | The agent convention: `agents` (the default), `claude` or `off` ([Profiles](#profiles)). |
| `capabilities_active`, `capabilities`, `capability_slots`, `tools` | Which capabilities are on, their settings, which backend fills a slot, and tools switched off by name ([Capabilities](#capabilities)). |
| `instructions` | Text that replaces lulu's built-in instruction list. |
| `system_prompt` | Text that replaces lulu's built-in one-line definition. |
| `projects` | Named groups of folders a session may work in ([Projects](#projects)). |
| `ui` | `theme` and `diff_palette` of the terminal UI ([Appearance, logs and telemetry](#appearance-logs-and-telemetry)). |
| `app` | The desktop app's own settings: `editor`, `notifications`, `sound` and `appearance`. |
| `agent` | `max_iterations`: how many model requests one turn may take before it is asked to report and ends (100 when unset). |
| `logger`, `telemetry` | Local log files and optional span export. |

A repository can carry a `.lulu/config.yaml` of its own; [A project's
config](#a-projects-config) says what it may set.

## Where lulu keeps things

The Lulu home is `~/.lulu`:

| Path | Holds |
| --- | --- |
| `config.yaml` | Your settings. |
| `sessions/` | Each saved session: its log, `<id>.jsonl`, and its index. |
| `logs/` | The daily log files, `lulu.log.<date>`, and with `logger.capture_raw_streams` the raw model streams, `lulu.raw.<date>`. |
| `skills/` | Lulu's own global skills. |
| `plugins/` | Installed plugins, and their data folders. |
| `plugin-checks/` | The result of each plugin's last check. |
| `plugin-installs/` | What each plugin was installed from, the locks that keep two installs apart, and in `staging/` what an install has fetched and you have not answered yet. |
| `plugin-trust/` | What each trusted project plugin held when it was trusted. |

The first start writes each capability's default settings into `config.yaml`.
The file is written anew: its comments and any key the schema does not know
are dropped, and a `config.yaml` that is a symlink is replaced by a regular
file (the file it pointed to is left as it was).

A workspace has a `.lulu/` of its own:

| Path | Holds |
| --- | --- |
| `config.yaml` | The project's config. |
| `skills/`, `plugins/` | The project's skills and plugins. |
| `sessions/<id>/` | What a session spilled out of the conversation: large tool output, artifacts, the events journal and images. |
| `worktrees/<name>` | The git worktrees `lulu --worktree` makes. |

`/status` shows the home in force on its `home` row.

## A separate home for one agent

`--home <PATH>` (or `LULU_HOME`) moves everything that lives in `~/.lulu` to
another folder, so an agent run has its own config, sessions, logs and skills:

```bash
LULU_HOME=/tmp/agent-1 lulu -1 "summarise the open TODOs"
lulu --home ./sandbox acp
```

The folder is created if it is missing, and the first start there writes its
own default config. The flag wins over the variable, a relative path starts at
the working directory, and a path that is a file or cannot be created exits
with status 2 before anything runs. The title of every sheet that saves names
the file it writes (`saved to /tmp/agent-1/config.yaml`).

What does not move: the workspace's own `.lulu/` (project config, project
skills, spilled output) and the other agents' global skill roots in your real
home (`~/.claude`, `~/.agents`, `~/.codex`), which the new home reads.

Each home keeps its provider keys in a keyring service of its own (`/status`
shows it on the `keyring service` row), so a new home starts with none of your
keys, and moving or renaming a home means entering its keys again
([SECURITY.md](../SECURITY.md#where-keys-live)). For a key without a keyring, see
[Keys](#keys).

Deleting a home folder, or moving one, leaves its keyring entries behind.
`lulu keys forget` removes them:

```sh
lulu keys forget --home ./sandbox            # a home that still exists, or whose path you remember
lulu keys forget --service 'lulu-coding-agent:/tmp/agent-1' Groq   # the folder is gone: name the service `/status` showed and the providers (needed where the keyring cannot list)
lulu keys forget Groq 'Local Ollama'         # only these providers, of the home in force
```

It lists the entries, asks before it removes them (`--yes` skips the question
and is the only way through without a terminal), never reads or prints a key,
and never creates a home. With no providers named it removes those the home's
`config.yaml` marks as holding a key and every `provider:<name>` and
`mcp:<server>:<variable>` entry the keyring lists under the service (the macOS
Keychain and the Linux Secret Service can list; where the platform cannot, it
says so and works from the marks and the names you give). `--service` is refused
(exit 2) unless it starts with `lulu-coding-agent:`, so it cannot be aimed at
another program's entries. `lulu keys forget --help` has the exit codes.

## Command line

One binary, three ways to run it:

| Invocation | What it does |
| --- | --- |
| `lulu` | The interactive terminal UI. |
| `lulu --one-shot <PROMPT>` (`-1`) | Run one request without the UI, print the answer, exit. |
| `lulu acp` | Serve an editor that speaks the Agent Client Protocol over stdio. |

| Option | What it does |
| --- | --- |
| `--model <MODEL>` (`-m`) | Select a model as `provider:model` in any mode. A provider name may contain spaces, so quote it: `-m "Local Ollama:qwen3"`. Global, so `lulu --model <MODEL> acp` and `lulu acp --model <MODEL>` both work. |
| `--session <ID>` (`-s`) | Resume a saved conversation in the terminal UI or one-shot mode, in the folder it was saved in, whatever folder `lulu` starts from (one whose folder is gone is refused). ACP clients manage their own sessions, so it cannot be combined with `acp`. With `--session`, the one-shot prompt `/retry` runs that conversation's last question again. |
| `--permission-mode <MODE>` | `manual`, `auto` or `bypass`, for one one-shot run, without changing the configured default. One-shot denies every approval, so `--permission-mode manual` keeps a run read-only even when the configuration says `bypass`. |
| `--worktree` | Run the terminal UI or a one-shot in a git worktree of its own, `.lulu/worktrees/<name>` on a new branch `lulu/<name>` made from the folder `lulu` starts in, so two sessions in one repository do not edit the same files. Not with a subcommand or `--session`. lulu runs no hook from the repository's hooks folder when it makes, renames or removes a worktree, so what a `post-checkout` hook would do, such as installing dependencies, you run by hand. |
| `--home <PATH>` | Move the Lulu home ([A separate home for one agent](#a-separate-home-for-one-agent)). Global. |

Subcommands: `lulu engine check` ([Local engines](#local-engines)), `lulu keys
set` and `lulu keys forget` ([Keys](#keys)), and `lulu plugin` (add, check,
list, search, new, remove; [plugins.md](plugins.md)).

### Slash commands that change settings

Slash commands open a sheet or act on the conversation. `/keys` (or `?` on an
empty input) lists every key and command with its description, argument hints
and aliases, including the commands loaded capabilities and discovered skills
contribute. These reach a setting:

| Command | Opens |
| --- | --- |
| `/settings` | Settings, on the tab last used. |
| `/provider` (`/providers`), `/model`, `/effort`, `/thinking` | Providers, the model and its per-model settings, reasoning effort, thinking on or off. |
| `/mode` (`/permissions`), `/profile` | The permission mode and the agent convention. The mode, the effort, thinking and the profile apply to the session at once and are saved as the default, so a new session starts with them. |
| `/security`, `/sandbox` | Security: the sandbox's switches, the permission mode, what the guards watch, the protected places and where keys are kept. |
| `/capabilities`, `/mcp`, `/skills`, `/plugins`, `/websearch` | Capabilities, MCP servers, skills, plugins, and the plugin that serves `web_search`. |
| `/logger`, `/telemetry` | Local logging and span export. |
| `/project` | This project's folders (terminal and app). |

### In the terminal

| Type or press | What it does |
| --- | --- |
| `?` on an empty input, `/keys` | Lists every key and command. |
| `ctrl+k` | The palette: commands, settings, skills and recent sessions. |
| `ctrl+o`, `/expand` | The last step in full: output, diff, reasoning. |
| `!<command>` | Runs your own shell command, without the approval gate and outside the sandbox. `enter` then saves its output into the conversation, `esc` leaves it out. |
| `/aside <question>` | A side question, answered once on a card without touching the conversation. |
| `/resume`, `/clear` | Browse saved sessions; start over. |
| `/compact`, `/retry` | Free context; run the last question again from scratch. |

A turn that stops before finishing says so, and your next message resumes it.

### In an editor

An editor that speaks the Agent Client Protocol launches `lulu acp`. It shows
each step, an edit as a diff, and lulu's permission questions; rejecting one
stops the turn. The permission mode, model, reasoning effort and profile are
session settings there, most slash commands work under the same names, and saved
sessions reopen from the editor's thread list.

## Environment variables

| Variable | Effect |
| --- | --- |
| `LULU_HOME` | The Lulu home, instead of `~/.lulu`. `--home` wins. |
| `LULU_KEYRING` | `keyring`, `memory` or `unavailable` (in any case), for one run ([Keys](#keys)). |
| `LULU_BASH` | Windows: the `bash.exe` lulu runs commands with ([The shell](#the-shell)). |
| `ANTHROPIC_API_KEY`, `OPENAI_API_KEY` | The key of the providers named `anthropic` and `openai`. |
| the name a provider's `api_key_env` gives | That provider's key. |
| the names MCP servers and plugins read their secrets from | Read when the server starts, under `key_store: env` ([MCP servers](#mcp-servers)). |
| `COLORTERM`, `NO_COLOR` | 24-bit colour when `COLORTERM` says so, 256 colours otherwise, none with `NO_COLOR` set. |

## Providers and models

Two wire protocols, over HTTP, and any number of providers you name on top of
them. A provider has a `protocol` (`anthropic-compatible` or
`openai-compatible`), its own `base_url`, and a model is written
`<provider>:<model>` (`Local Ollama:qwen3:latest`; a name may contain spaces,
so quote it for `-m`). Nothing is configured at the first start, not even the
clouds: you add the providers you use. A local server (Ollama, llama.cpp,
vLLM, oMLX and the like) gets a name of its own, the protocol it speaks and its
`base_url`. The names `anthropic` and `openai` are the clouds: added with no
`protocol` and no `base_url`, they reach Anthropic's and OpenAI's own
endpoints.

```yaml
providers:
  Local Ollama:
    protocol: openai-compatible
    base_url: http://localhost:11434/v1
    models:
      qwen3:latest:
        temperature: 0.2
        context_window: 32768
model:
  provider: Local Ollama
  id: qwen3:latest
```

The setup path is the terminal UI: `/provider` lists the providers; `Add
provider` opens a form for the name, protocol, base URL, API key, API key
variable, strict tool calls (`constrain_tools`) and engine, and `enter` on a
provider edits the same fields (renaming one moves its key, its model and its
saved effort with it; `ctrl+d` deletes one). Then `/model` and choose a model;
`ctrl+e` on a model in `/model` opens its provider's form too. A local server
that needs no key needs none here. `Test connection` on the form asks the
server for its models with the key and address typed there and says what came
back (`reachable · 12 models`, `401: the key was refused`, a timeout after
10 s); it saves nothing and sends the key to no address but the one it was
typed or saved for.

A model's own settings, under `providers.<name>.models.<id>`: `temperature`,
`max_tokens`, `top_p`, `top_k`, `seed`, `stop_sequences`, `presence_penalty`,
`frequency_penalty`, `context_window`, `reasoning_budget` and `stream_watchdog`;
`/model` › `Model settings` edits all but the last. `stream_watchdog` is set in
the file only, on a provider or a model: `{silence_secs: 180, hard_limit_secs:
600}` are the defaults. `silence_secs: 0` never cuts a silent stream; raise it
for a server that hides its reasoning. A provider's own `allow_insecure_http`
accepts an `http` `base_url` beyond loopback and private addresses.

![The settings sheet on its Providers tab: each provider you named with its protocol, its address and whether it has an API key](screenshots/providers.png)

![A provider's form in the settings sheet, scrolled to show the API key variable, Strict tool calls and Engine rows and the Test connection action](screenshots/provider-form.png)

![The settings sheet on its Model tab: each provider's models, the one in use, and the provider's base URL](screenshots/panel.png)

## Keys

Enter a provider's key in `/provider`. It goes to the OS keyring (macOS
Keychain, Linux Secret Service, Windows Credential Manager), never to a file,
and is sent only to the address and protocol it was entered for. Change a
provider's address in `/provider`, which moves the key with it; an address
changed by editing the file leaves the key unused, and lulu says at start to
enter it again. An `api_key:` line in a config file is not a key and is
ignored: enter the key in `/provider`, and remove the line from a project's file
yourself. What lulu guarantees about keys is in
[SECURITY.md](../SECURITY.md#where-keys-live).

### From the environment

`ANTHROPIC_API_KEY` and `OPENAI_API_KEY` serve the providers named `anthropic`
and `openai`, and any provider can name a variable of its own with
`api_key_env: GROQ_KEY` (the form's `API key variable` row): a set, non-empty
variable is that provider's key and wins over the keyring, an unset one falls
back to it (or, with `key_store: env`, to nothing), and the config records only
the name. That is the headless path for a custom provider:
`GROQ_KEY=… lulu -1 "…"`. A name is letters, digits and `_`, not starting with
a digit, and not a variable every process needs (`PATH`, `HOME`, `SHELL`,
`LANG`, `LC_*` and the like); another is ignored, with a notice.

### With no keyring

On a headless Linux box with no Secret Service, a CI runner, a container, or a
locked Keychain with nobody to unlock it, lulu never falls back to a file. Once
it has found out (a failed read or write, or a selected model that cannot run
without a key; a setup that needs no key never opens the keyring), `/provider`
and `/model` show `keyring unavailable` and take no key, `/status` has a
`keyring` row, and a provider's key must come from the environment (a custom
provider needs an `api_key_env`). `lulu -1`, `lulu acp` and `lulu engine check`
wait 15 seconds at most for a keyring that neither answers nor refuses, then go
on with the environment's keys and say so.

`LULU_KEYRING` decides for one run and wins over `key_store`: `keyring`,
`memory` or `unavailable`, in any case. `unavailable` behaves as a machine with
no keyring, for trying it out; `memory` keeps keys in memory only (a key typed
in `/provider` is refused), for tests and machines where the keyring must not
be touched.

### Keeping the keyring out of it

Set `key_store: env` (Settings › Security, or `/security keys env`; `keyring` is
the default). Saved to your own config (a project's is ignored), it applies at
the next start: lulu then never touches the OS keyring, takes no key in
`/provider` (a key typed after choosing it, before the restart, is refused too),
and every provider key comes from its `api_key_env`. The keys of MCP servers and
plugins (`secrets`) are read from the environment too, when the server starts;
see [MCP servers](#mcp-servers). The Security page shows what is in force when
it differs from what is saved.

### Server and plugin keys

An MCP server's or plugin's secret is kept in the same keyring, by its account
`mcp:<server>:<variable>`, and set from stdin, never the command line:

```sh
lulu keys set "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY"
```

`lulu keys set` takes an MCP account only; provider keys are entered in
`/provider`. The [plugin guide](plugins.md) lists the variables each first-party
plugin takes.

## Local engines

A `base_url` can point at any server that speaks one of the two protocols. lulu
works out which engine is behind it and reads that engine's own limits. It knows
these engines:

- Local servers: oMLX, Ollama, LM Studio, llama.cpp's server (and llamafile),
  mlx_lm.server, vLLM, SGLang and Splash.
- A gateway: OpenRouter.
- The two clouds: Anthropic and OpenAI.

Any other server is read generically: its model list, the window it names in
its answers, and the window an overflow error names.

With the provider's `engine` left at `auto` (the default), lulu detects the
engine from the server's own answers when a model loads: its model list, and on
a local or private network a few distinctive requests. Never from a port or a
model name. It then asks the engine for the window it enforces: oMLX's, vLLM's,
SGLang's and Splash's `max_model_len`, Ollama's loaded `num_ctx`, LM Studio's
loaded length, llama.cpp's slot `n_ctx`. That is often far below the model's
training maximum, and it is what lulu budgets against.

`/provider` › the provider › `Engine` (or `ctrl+e` on one of its models in
`/model`) names the engine instead, which skips detection. Naming one that has a
usual address fills an empty base URL with it. `/model` › `Engine and limits`
(and `/status`) shows the engine, the window, input limit and output cap, each
with where it came from, and the engine's own setting for its window, with the
model's training maximum on a row of its own where the engine names one (LM
Studio, llama.cpp and Ollama).

Two servers need care. Ollama drops the oldest messages of a prompt that does
not fit, without saying so: raise its `num_ctx` (or `OLLAMA_CONTEXT_LENGTH`)
for longer conversations. mlx_lm.server enforces no window at all: set
`context_window` yourself.

To cap the window by hand, for a machine that runs out of memory before the
window does, set `context_window` in `/model` › `Model settings`. A configured
value wins over anything the engine reports (an implausible one, 0 or above 100
million, is ignored).

oMLX ignores `tool_choice` `required` and `any` on both protocols, so on oMLX a
retry that asks for a tool call is a plain request.

### `lulu engine check`

`lulu engine check` points lulu at one server and reports what it found: the
engine, each limit with its source; whether its count endpoint answers; and how
it answers one request over its window. That request goes only to a local server
that is not a gateway, over a window the server enforces itself.

```bash
lulu -m "Local Ollama:qwen3-coder" engine check
```

`--base-url URL` checks that server instead of the provider's own; the
provider's key goes only to the address it was saved for, so the same address in
another spelling keeps it, any other gets none, and a notice on stderr says so.
`--record DIR` saves every answer in the layout the adapters' tests read.

`--efforts` also sends one fixed prompt at every reasoning-effort level (`none`
to `max`), straight to the server, and prints what it did with each: accepted,
with how much it reasoned, or refused, in the server's own words, and whether
the reasoning changed with the level. That is seven requests of up to 4,096
tokens, each allowed five minutes, so it costs tokens on a paid endpoint and
runs only when asked. With `--record` the answers are saved too. It measures one
model with one prompt.

## Reasoning effort

lulu offers `/effort` and sends a reasoning effort only for levels it can back.
It finds them, in order: the engine takes none (oMLX and mlx_lm.server read no
effort hint; llama.cpp over the Anthropic protocol ignores it); the model's own
list publishes them (Anthropic, OpenRouter, LM Studio, llama.cpp and Ollama list
levels per model); you declare them under the provider. Otherwise it offers none
and sends none, and `/effort` says so. That includes OpenAI's own cloud, which
publishes no levels in its model list: it gets an effort only once you declare
levels for it.

Servers differ here: a model's chat template decides which levels it takes (a
vLLM Qwen build takes `low`, `medium` and `xhigh` and answers `high` with a
400), so a list typed into lulu would be wrong for some of them. To turn effort
on for a provider whose levels lulu cannot find, say what its models take in
your own config (a project's config cannot):

```yaml
providers:
  Local vLLM:
    effort_levels: [low, medium, xhigh]
```

Names the provider's protocol does not have are ignored, and a level you did not
declare is moved to the nearest one you did. `lulu engine check --efforts` finds
out what a server does with each level. `/thinking on|off` switches thinking
where the engine has a switch.

## Permission modes

The mode decides who is asked before a tool call runs. There are three, and the
mode starts at `auto`:

| Mode | What it does |
| --- | --- |
| `manual` | Every write, every file read beyond the workspace (`read /etc/hosts`) and every command that changes the machine or reads beyond the workspace (`cat /etc/passwd`) is shown before it runs. A command or a read that stays inside the workspace (`ls`, `git status`) runs without a question. |
| `auto` (the default) | The shell and file guards let a safe command or edit run and ask about a risky one, and a separate model screens what no guard reads, asking whenever it cannot tell. In `auto` a write beyond the workspace asks, and allowing it for the session allows that folder. |
| `bypass` | Never asks. It refuses a few destructive kinds of command outright instead, which catches a model's mistake, not a line written to get past it. |

Change it with `/mode` (`/mode manual`, `/mode auto`, `/mode bypass`), on the
Security page, or with `Shift+Tab`, which cycles the modes. The mode you pick
applies to the session at once and is kept as the default for new sessions;
in the config file it is `capabilities.permission.configurations.mode`. A
spelling lulu does not know reads as `manual`. For one one-shot run,
`--permission-mode` sets it without changing the default. A project's config
cannot set the mode. What each mode runs, asks about and refuses is in
[SECURITY.md](../SECURITY.md#what-counts).

## The shell

The model's `bash` tool runs `/bin/bash` on macOS and Linux (`$SHELL`, else
`/bin/sh`, where there is none), and lulu runs your `!` commands with `sh`. On
Windows lulu runs both with the `bash.exe` of
[Git for Windows](https://gitforwindows.org), which you install yourself. An
editor that runs `!` in a terminal of its own is asked for `sh`, and on Windows
for that `bash.exe`.
lulu takes the first of:

1. `LULU_BASH`;
2. `bin\bash.exe` of the Git whose `git.exe` is on `PATH`;
3. `Git\bin\bash.exe` under `%ProgramFiles%`, `%ProgramW6432%`,
   `%ProgramFiles(x86)%` or `%LocalAppData%\Programs`;
4. a `bash.exe` on `PATH`.

Each must be a full path to a file named `bash.exe`, outside `%SystemRoot%`
(where WSL's launcher is) and `WindowsApps` (a Store stub); a `LULU_BASH` that
is not is passed over. PowerShell and cmd are never the shell. With no bash,
neither the model's commands nor your `!` commands run, and `/status` and a
notice at start say so.

Also on Windows:

- `~` in the model's commands is your profile folder (`USERPROFILE`), the one
  the file tools and the permission gate read `~` as: lulu sets `HOME` to it.
  Keep your `.gitconfig` there: the model's `git` does not read one under a
  different `HOMEDRIVE`.
- The file tools take Windows paths (`C:/x`, `C:\x` or relative). They do not
  translate `/c/x`, which they read as a folder `c` of the current drive; when
  it is not found, the error names the `C:/x` spelling.

## The sandbox

On macOS (Seatbelt) and Linux (Landlock) the model's shell commands run in an
OS sandbox. Its switches are settings of the io capability, on Settings ›
Security, or `/sandbox`:

```yaml
capabilities:
  io-local:
    configurations:
      sandbox: false                    # commands run without it
      sandbox_network: false            # no connection from a command
      sandbox_writable: ~/scratch       # more folders it may write
      bash_pass_env: DATABASE_URL, GOOGLE_MAPS_API_KEY   # secret variables commands keep
```

| Key | Default | Switch |
| --- | --- | --- |
| `sandbox` | on | `/sandbox on\|off` |
| `sandbox_network` | on | `/sandbox network on\|off` |
| `sandbox_secrets` | on (secret variables kept back, credential files unreadable) | `/sandbox secrets on\|off` |
| `sandbox_processes` | on (signals to other processes allowed) | `/sandbox processes on\|off` |
| `sandbox_writable` | empty | Settings or the file: absolute folders (`~/` is the home folder), comma-separated, one per line or a YAML list |
| `bash_pass_env` | empty | The file only: variable names, comma-separated, one per line or a YAML list |

`sandbox: false` is the way through on a machine that cannot apply a sandbox (a
Linux kernel without Landlock, a container under emulation) for a one-shot run,
which takes no `/sandbox` command. Windows has no sandbox: commands run without
one ([SECURITY.md](../SECURITY.md#windows)). A project's config cannot change any
of these.

`sandbox_secrets` also keeps [secret
variables](../SECURITY.md#secret-variables) such as `DATABASE_URL`, `PGPASSWORD`
and `GITHUB_TOKEN` out of the model's commands and plugins' hooks, with the
sandbox on or off and on Windows (where only the file sets it). A command that
needs one gets it when `bash_pass_env` lists its name, whole and in any case,
with no wildcards. A hook gets none, and a provider or search key never comes
back.

With `sandbox` off, `sandbox_network`, `sandbox_processes` and
`sandbox_writable` change nothing. With network off,
a command on macOS makes no connection at all, local ones included; on Linux it
makes no TCP connection, but Unix sockets, and on newer kernels UDP, still work.
A folder in `sandbox_writable` must be absolute (or start with `~/`) and exist; the disk's root, your home
folder and a folder that holds it or the Lulu home are skipped, and `/status`
says so. What
the sandbox covers and what it does not is in
[SECURITY.md](../SECURITY.md#what-the-sandbox-does-not-stop).

Some commands fail in the sandbox by design: `cargo install` and `rustup`, which
write outside the build caches; tools whose login is hidden (`gh`, `aws`,
`kubectl`); and on macOS, at a repository's root, `git init`, `git config`,
`git remote add` and `git push -u`. Run them yourself with `!`.

`bash_foreground_secs`, beside the sandbox's keys (60; 1 to 300), is how long a
command runs before it carries on as a background job.

## Projects

A project is a name and the folders a session may work in: a **primary** folder
and any number of other sources. Without one, lulu works in the folder it
starts in alone.

```yaml
projects:
  - name: app
    folders:
      - /home/me/app          # the primary
      - /home/me/shared-lib   # a source
    guides: primary           # or all
```

lulu finds a project by its primary folder, or a git worktree of it
(`<primary>/.lulu/worktrees/<name>`). Starting it in one of the other sources,
or in a subfolder, does not. The sources are part of the workspace: the model
may write them, and the search tools cover them all. The shell starts in the
folder lulu started in.

`guides` says whose guide files count: the primary's (the default), or every
folder's with `all`. lulu names them to the model and asks it to read the guide
before it changes files under it. The project config (`.lulu/config.yaml`) is
always the primary's alone.

Edit a project with `/project` (`add <path>`, `remove <path>`, `new <name>`) in
the terminal UI, or **Open project…** (`⌘O`) in the desktop app. A running
session keeps the folders it started with. An entry lulu cannot use (no name,
no folders, a relative folder, one folder inside another, a primary already
taken) is skipped, and lulu says so at start. Only your own config holds
`projects`; a repository cannot add a folder.

## Profiles

The profile is the agent convention lulu follows in a workspace: `agents`
(`AGENTS.md`, with `.agents/skills` and `.codex/skills`; the default), `claude`
(`CLAUDE.md` and `.claude/skills`) or `off` (no project guide and no convention
skills). Set it with `/profile agents|claude|off`, on the Profile tab or as
`profile:` in the config; a new session starts with it. The profile's guide is
named in each request, not copied into it, so the model reads it when it needs
it. A project's config may set the profile.

A folder with no guide of the profile's convention but one of the other's (a
`CLAUDE.md` under `agents`) uses that one.
`capabilities.workspace-context.configurations.guide_fallback: false` turns that
off.

## Capabilities

Features are capabilities ([architecture.md](architecture.md#the-crates) lists
them).
`/capabilities` (Settings › Capabilities) turns each on or off and shows the
settings of the ones that have any. In the file:

```yaml
capabilities:
  skills:
    enabled: true
    configurations: {}
capabilities_active: true        # the master switch
capability_slots: { web-fetch: web-fetch-direct }
tools:
  web_search: { enabled: false }   # nobody serves web_search
```

Slot capabilities are mutually exclusive backends for a role (`approval`, `io`,
`web-fetch`); `capability_slots` names the one in use. `tools` switches a
canonical tool off by name, whoever would serve it.

Skills are folders holding a `SKILL.md`, managed with `/skills`: `new <name>
[--project]`, `remove`, `trust`, `untrust`, `on`, `off <name>`, and `folder add`,
`remove`, `on`, `off <path>` for the folders skills are read from. Lulu's own
folders are `~/.lulu/skills` and the workspace's `.lulu/skills`; a project skill
asks before it loads until you trust it. Plugins are managed with `/plugins` and
`lulu plugin`; web search is a plugin, `lulu plugin add lulu-tavily` (or
`lulu-brave`, `lulu-exa`), and browsing is `lulu-chrome` or `lulu-playwright`.
How to write and install plugins is in [plugins.md](plugins.md).

## MCP servers

`/mcp` (the terminal UI) and Settings › MCP servers (the desktop app) add servers
of the Model Context Protocol and edit them in one form. The servers live in
`capabilities.mcp.configurations.servers` of `~/.lulu/config.yaml`; a project's
config cannot add one. A server's name is its key under `servers`: letters,
digits, `-` and `_`, up to 64 characters, starting and ending with a letter or
digit, and never `__` (it becomes a part of its tools' names,
`mcp__<name>__<tool>`); a server named otherwise is not used, and its row says
why. A stdio server is a command lulu starts; on Windows a bare name is looked
for on `PATH` as `PATHEXT` says, so `npx` finds `npx.cmd`. An HTTP server is a
URL, and what it needs to let lulu in:

```yaml
capabilities:
  mcp:
    configurations:
      servers:
        gateway:
          transport: http
          url: http://127.0.0.1:7341
          bearer_token: coco_...           # the token itself
          # bearer_token_env: COCO_TOKEN   # or the NAME of a variable that holds it
          headers: { X-Client: lulu }      # more headers
          headers_from: { X-Api-Key: GATEWAY_KEY }   # NAME: variable
```

- **Bearer token** is the token itself, sent as `Authorization: Bearer <token>`.
  The forms show it as `••••••••` and never read it back; it is saved in
  `config.yaml` in your Lulu home. Paste the token without `Bearer `.
- **Bearer token from env** is the name of an environment variable, read each
  time lulu connects. A terminal launch sees your shell's variables; the desktop
  app started from the Dock has no shell, so use Bearer token there. Bearer token
  wins when both are set.
- A variable named in `bearer_token_env` or `headers_from` that is not set fails
  the connect, and the server's status says which (``error: bearer token env
  `COCO_TOKEN` is not set``) instead of a bare "Auth required". lulu's keyring
  answers `bearer_token_env` first: a token kept with
  `lulu keys set "mcp:gateway:COCO_TOKEN"` wins over the environment.

### Secrets from the keyring

A stdio server that reads a key from its environment can get it from the OS
keyring instead of a file or your shell: `secrets: [{ env: GITHUB_TOKEN, label:
GitHub token }]` under the server, and `lulu keys set
"mcp:<server>:GITHUB_TOKEN"` ([Server and plugin keys](#server-and-plugin-keys)).
lulu sets the variable when it starts the server and nowhere else, and
scrubs the value from what the model reads. Until a value is kept, `/status` says
`key missing: GitHub token` and the server's tool calls are refused with a line
saying where to set it; add `optional: true` for a server that works without one.

Under `key_store: env` (see [Keys](#keeping-the-keyring-out-of-it);
`LULU_KEYRING=memory` reads the environment too) the value comes from lulu's own
environment instead. A server you configured reads the variable of the same name
(`GITHUB_TOKEN`), or the one your own config maps it to, by the server's id and
then the variable. A plugin's server reads nothing until you say so: the plugin
names its variable, and lulu reads only a variable you map for that one server.
The row says `Not read until you allow it: Use $BRAVE_API_KEY` until you choose
that action (Settings › Plugins or MCP servers, `/plugins` in the terminal, the
key's option in an editor), which writes the mapping below to your own config;
`Stop using $BRAVE_API_KEY` takes it back.

```yaml
capabilities:
  mcp:
    configurations:
      secret_env:
        lulu-brave/lulu-brave:
          BRAVE_API_KEY: BRAVE_API_KEY    # read from $BRAVE_API_KEY
        lulu-exa/lulu-exa:
          EXA_API_KEY: WORK_EXA_KEY       # read from $WORK_EXA_KEY
```

It is read once, when the server starts (export it before you start lulu). The
variables a plugin asks for are listed when you install it (`lulu plugin add`)
and in its row, before you choose anything. Settings shows `From $BRAVE_API_KEY ·
set` or `not set — export it before starting lulu`, and `lulu keys set` refuses
and names the variable. The macOS app started from the Finder or the Dock does
not inherit your shell's exports: start it from a terminal (`open -a Lulu` there,
or `lulu-app`), or set the variable for the login session with `launchctl setenv
NAME value`, and start the app again.

### Images

A tool that answers with a picture (a png, jpeg, gif or webp block) has it saved
in the session's folder, as `.lulu/sessions/<id>/images/<tool>-<n>.<ext>`, and
the result names the path; the model passes it to `describe_image`. A picture
over 8 MiB is refused with a line and no file. Change the limit, in bytes, with
`capabilities.mcp.configurations.max_image_bytes` (up to 64 MiB).

## Appearance, logs and telemetry

Colours follow the terminal. `ui.theme` is `auto` (ask the terminal for its
background; dark on Windows), `dark` or `light`; `ui.diff_palette: colour-blind-safe` draws diffs
in blue and orange (`standard` is the default). 24-bit colour is used when
`COLORTERM` says so, 256 colours otherwise, and none at all with `NO_COLOR` set.
The desktop app's appearance, editor, notifications and sound are under `app`
and Settings.

```yaml
logger:
  enabled: true              # the daily log files in the Lulu home's logs/
  level: info
  retention_days: 14
  capture_raw_streams: false # also save each model reply's raw stream
telemetry:
  endpoint: ""               # an OTLP endpoint; empty means no export
  capture_payloads: false    # export prompts and tool data too
```

`/logger` and `/telemetry` edit these live. Telemetry exports nothing until an
endpoint is set.

## A project's config

A workspace's `.lulu/config.yaml` takes the same keys, and a repository can carry
one, so lulu reads only part of it: the model pick, `instructions` (added after
lulu's built-in prompt, never replacing it), the profile, the UI settings, a
provider's address and a model's sampling, a short list of harmless capability
settings, and a capability or `web_search` switched off, never on. Every other
value is ignored, and lulu says so at start in a notice that names the file and
the settings, never a value. The full lists, and what happens to your key when a
project moves a provider's address, are in
[SECURITY.md](../SECURITY.md#what-a-projects-config-may-set).
