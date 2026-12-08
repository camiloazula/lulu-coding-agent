# Writing a plugin

A plugin adds skills, MCP servers and hooks to lulu without a rebuild. It is a
folder. lulu reads the folder and runs its hooks as separate programs. It
never loads a plugin's code into its own process, so a plugin that crashes,
hangs or lies cannot take lulu down, and cannot loosen a gate.

This page is for the person who writes a plugin. The rules lulu follows to
load one are in [design/plugins.md](design/plugins.md), and that page wins
when the two disagree. A small, complete plugin is in
[`examples/plugins/redact-paths/`](../examples/plugins/redact-paths).

## What a plugin can and cannot do

A plugin can:

- **Teach the model** with skills: folders of instructions the model reads when
  they fit the task.
- **Add tools** with MCP servers: programs the model can call.
- **Watch and change a turn** with hooks: lulu runs your program at fixed
  points. Your program can change the request, rewrite or refuse a tool call,
  rewrite a tool's result, ask the model to try its answer again, or tidy the
  final answer.

A plugin cannot:

- **Allow a tool call.** A gate answers `proceed` or `deny`, nothing else. Only
  the permission capability lets a call through, so a plugin can make lulu
  stricter and never looser.
- **Take part when the user is asked.** Plugins do not run in the phase where
  lulu asks the user to approve a call.
- **Run inside lulu.** There is no dynamic library, no WASM, and no way to
  replace the loop, the model provider or a built-in capability.
- **Run with the model's secrets.** A hook's environment has no provider keys.
- **Reach past its own folders.** Hooks and MCP servers run in lulu's OS
  sandbox, when it is on: they read your disk but not your keys and logins
  or lulu's own folder, they write their data folder (`PLUGIN_DATA`) and the
  temp folders, and a hook has no network. A server that starts a browser
  can be let out ([below](#every-host-is-judged-by-lulu)).
- **Run unasked from a project.** A plugin that comes with a project does
  nothing until the user trusts it.

## Make one

```sh
lulu plugin new my-plugin          # in ~/.lulu/plugins
lulu plugin new my-plugin --project
```

This writes a plugin that conforms and does nothing yet: a `plugin.json`, an
empty `skills/`, an `mcp.json` with no servers, and a `dev.lulu/hooks.json`
with no hooks. Fill in what you need, then run:

```sh
lulu plugin check my-plugin
```

It checks the files against the Agent Plugins schemas, then runs every hook
once with a made-up event and tells you which ones answered correctly.

## The folder

```text
redact-paths/
  plugin.json        the manifest (required)
  skills/            skills, one folder each, each with a SKILL.md
  mcp.json           MCP servers
  dev.lulu/          lulu's own part: the hooks and the programs they run
    hooks.json
    bin/hook         a hook program (any language)
```

The folder name is the plugin's name. Only `plugin.json` is required. A missing
part is not an error.

lulu looks in two places. The folders are the whole list: no file records what
is installed.

| Where | Path | Trust |
|---|---|---|
| Global | `~/.lulu/plugins/<name>/` | trusted: you put it there |
| Project | `<workspace>/.lulu/plugins/<name>/` | asks before it loads |

If a project plugin has the name of a global one, the global one wins and the
project one does nothing.

A plugin's own storage is `~/.lulu/plugins/data/<name>/`. lulu makes it before
any of your programs run. An update, a reload or turning the plugin off never
empties it; only `lulu plugin remove --data` deletes it. In a hook's `command`
arguments, `${PLUGIN_ROOT}` is the plugin's folder and `${PLUGIN_DATA}` its
storage. Both are also set in the program's environment as `PLUGIN_ROOT` and
`PLUGIN_DATA`, beside `LULU_PLUGIN`, `LULU_SESSION` and `LULU_HOOK`.

lulu follows no symbolic link inside a plugin. A link where a part should be
turns that part off.

## The manifest

`plugin.json` is the [Agent Plugins 1.0.0](https://agent-plugins.org/specification)
manifest:

```json
{
  "$schema": "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json",
  "name": "redact-paths",
  "version": "0.1.0",
  "description": "Hides the home folder in tool results and refuses rm -rf.",
  "license": "MIT OR Apache-2.0"
}
```

`$schema` and `name` are required. The name is 1 to 64 lowercase letters,
digits, `-` and `.`. It starts and ends with a letter or a digit, has no `--`
or `..`, and must equal the folder's name. `version` is how `lulu plugin add`
knows an update is newer. A field the schema does not know is reported and
ignored. Any other mistake rejects the plugin, and lulu runs nothing of it.

## Skills and servers

Skills live in `skills/<name>/SKILL.md`, one folder deep. A broken skill is
skipped and the rest load. Servers live in `mcp.json`: `stdio` and
`streamable-http` servers run, `sse` is skipped. A server's name uses
letters, digits, `-` and `_` (64 at most), starts and ends with a letter or
digit, and never holds `__`. A server named otherwise is skipped, and
`lulu plugin check` says why. A key declared for a skipped server refuses the
plugin's hooks declaration. A server named like its plugin is the plugin's
main server, and its tools are named `mcp__<plugin>__<tool>`; another server's
are `mcp__<plugin>__<server>__<tool>`. The model passes `server` as the main
server's name (the plugin's) or `<plugin>/<server>` (which also names the main
server); the plugin's name alone reaches only its main server. Every call goes through the permission
gate as if it could write. A server's `env` may not set a variable the
dynamic loader reads (`LD_*`, `DYLD_*`) or one of lulu's (`LULU_*`), and its
`npx` or `uvx` keeps its downloads in the plugin's data folder, not in your
home's caches. The full rules are in
[design/plugins.md](design/plugins.md#skills-and-servers).

A server that needs a key never gets it from a file. Name the variable it
reads in `dev.lulu/hooks.json`, and the person keeps the value in lulu's
keyring:

```json
{
  "protocol": 1,
  "secrets": [
    { "server": "lulu-tavily", "env": "TAVILY_API_KEY", "label": "Tavily API key", "url": "https://app.tavily.com" }
  ]
}
```

lulu sets the variable when it starts that server, and nowhere else: not in
your hooks, not in a log. The person sets the key with
`lulu keys set "mcp:<plugin>/<server>:TAVILY_API_KEY"`, with your plugin and
server names; until then the server
starts, its row says `key missing`, and lulu refuses its tool calls with a
line saying where to set it. Add `"optional": true` when the server works
without one. [The spec](design/plugins.md#secrets) has the rules.

## Hooks

A hook is **any program that reads one JSON-RPC line and writes one**. lulu
starts it for one event, writes the request on its standard input, closes it,
and reads the answer from its standard output. The program ends. Logs go to
standard error, and lulu writes them to its debug log.

You declare hooks in `dev.lulu/hooks.json`:

```json
{
  "protocol": 1,
  "hooks": {
    "before_tool": {
      "command": ["./dev.lulu/bin/hook"],
      "matcher": "bash",
      "status_message": "Checking for rm -rf"
    },
    "after_tool": { "command": ["./dev.lulu/bin/hook"] }
  }
}
```

| Field | Meaning |
|---|---|
| `protocol` | The contract's version: `1` |
| `hooks` | A map from hook point to its entry |
| `command` | The program and its arguments, as a list. Never a shell string. `command[0]` is a bare name found on `PATH`, or a `./`-relative path in the plugin |
| `matcher` | Tool hooks only. `*` or empty is every tool. Letters, digits, `_`, `-`, `,`, `\|` and spaces make an exact name or a list (`write\|edit`). Anything else is a regular expression: `mcp__jira__.*` is every tool of the MCP server `jira` |
| `timeout_ms` | How long the hook may run. lulu never waits more than 30 s |
| `async` | `true` only for `after_tool`, `after_turn`, `session_start` and `session_end`: lulu starts the program and does not read its answer. At most 8 of a plugin's run at once; a further event is dropped. Each is killed after 60 s. lulu waits only for an `async` `session_end`, up to its timeout |
| `status_message` | A short phrase, 60 characters at most, that the screen shows while the hook runs past 300 ms |
| `mode` | `command` (the default). `server` is reserved and not built yet: such a hook does not run, and a gate in this mode denies every call in its phase |

You can put the same declaration inline in `plugin.json`, under
`extensions["dev.lulu"].hooks`. Use one place or the other: a plugin with both
is rejected.

### Any language

The command is the only thing lulu knows about your program. One example each:

| Language | `command` |
|---|---|
| Python | `["python3", "./dev.lulu/gate.py"]` |
| TypeScript | `["node", "./dev.lulu/gate.js"]` (compile with `tsc` first), or `["bun", "./dev.lulu/gate.ts"]` |
| Go | `["./dev.lulu/bin/gate"]` (`go build -o dev.lulu/bin/gate`) |
| Rust | `["./dev.lulu/bin/hook"]` (`cargo build --release`, then copy the binary) |

Every program handles the same three steps. Read one line, answer by the
method it names, write one line. A hook that implements several points can be
one program: it looks at `method`. Answer a method you do not implement, or a
line you cannot read, with a JSON-RPC `error` line rather than a crash: lulu
treats both the same way, but the error says what went wrong. The example's
hook does this.

### What it costs

lulu starts your program for each event it declares. The start is the price:

- A Python or Node program pays its interpreter's start, roughly 30 to 80 ms,
  every time.
- A built program (Go, Rust) pays a few milliseconds.
- `before_tool` runs on **every tool call** that its `matcher` accepts. A slow
  start there shows up as a pause before each call. Narrow the `matcher` first:
  `"bash"` asks the hook about shell calls only.
- `after_turn`, `session_start` and `session_end` run once per turn or session.
  Made `async`, they cost the turn nothing.

When an interpreter's start is too much for a hook on every call, build the
hook as a program. `mode: server`, one long-lived process per plugin, is
reserved for this. It is not built yet.

### How lulu checks the answer

The request is one line:

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_finish","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","draft":"Done."}}
```

The answer is one line, a `result` or an `error`:

```json
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"accept"}}
{"jsonrpc":"2.0","id":1,"error":{"code":-32603,"message":"the gate crashed"}}
```

lulu reads the answer in a fixed order and stops at the first step that fails:

1. The output is exactly one non-empty line (at most 1 MiB).
2. The line is JSON.
3. `jsonrpc` is `"2.0"`.
4. `id` is the `id` it sent, which is always `1`.
5. Exactly one of `result` and `error` is there.
6. An `error` fails the hook.
7. `result.protocol` is `1`.
8. `result` is the hook's reply type. Replies refuse unknown fields.

Every `params` and every `result` carries `"protocol": 1`.

### A broken hook is a panicking hook

If your program cannot start, runs past its timeout, exits with a non-zero
code, or answers anything that fails a step above, lulu uses the hook's
**fail-safe value** and logs which plugin, which hook and which step:

| Hook | Fail-safe value |
|---|---|
| `before_tool`, `before_tool_egress` | `deny` |
| `before_turn` | `abort` the turn |
| `before_finish` | `accept` |
| every other hook | no change |

Where other tools let the action go ahead when a hook fails, a lulu gate that
fails denies the call. The model is told only that the plugin's gate failed,
never why. A gate you declare wrong (a bad `matcher`, a bad `command`) denies
every call in its phase until you fix it, so a typo cannot open a gate. A
`hooks.json` lulu cannot read at all denies every call in both gate phases,
since it may have held gates. Any other hook declared wrong is skipped.

### Check it

Every hook command also answers `plugin/describe`: which protocol it speaks
and which hook points it implements.

```json
{"jsonrpc":"2.0","id":1,"method":"plugin/describe","params":{"protocol":1}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"hooks":["before_tool","after_tool"]}}
```

`lulu plugin check` sends this first and requires the answer to name exactly
the hook points the command is declared for.

## Every hook

Each hook below shows what lulu sends and what a program may answer. The first
example under each hook is exactly what `lulu plugin check` sends. The
authoritative description of every field is the JSON schema in
[`sdk/capabilities-core/golden/plugin_wire/`](../sdk/capabilities-core/golden/plugin_wire),
and a test keeps the examples on this page equal to it.

Every input of a turn hook starts with these fields, left out of the tables
below:

| Field | Meaning |
|---|---|
| `protocol` | `1` |
| `plugin` | the plugin's name |
| `session_id` | the session |
| `cwd` | the session's workspace folder (the hook itself runs in the plugin's folder) |
| `profile` | the profile in use |
| `model`, `provider` | the model and provider names; `provider` is `null` when lulu does not know it |

### before_turn

Before the first model request of a turn.

| | |
|---|---|
| Input | the common fields |
| Reply | `{"protocol":1,"action":"ok"}` or `{"protocol":1,"action":"abort","reason":"..."}` |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_turn","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"ok"}}
```

### before_request

Before every model request. `dry_run` is true when lulu only measures the
request and sends nothing.

| | |
|---|---|
| Input | the common fields, `dry_run`, the request's `messages`, the `system_context` earlier capabilities added, and the names of the `tools` it advertises |
| Reply | `{"protocol":1}` plus any of `append_system_context`, `append_tail_context`, `drop_tools`, `add_tools` and `messages` |

The edits are a copy for this one request. They never change the saved
conversation, and lulu measures the result against the context budget like any
other edit. `add_tools` can only put back a tool an earlier plugin dropped.

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_request","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","dry_run":false,"messages":[{"role":"system","parts":[{"type":"text","content":"You are lulu."}]},{"role":"user","parts":[{"type":"text","content":"fix the build"}]}],"system_context":"Working directory: /home/me/app","tools":["read","write","bash"]}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"append_tail_context":"Prefer small diffs.","drop_tools":["bash"]}}
```

### before_tool and before_tool_egress

`before_tool` runs before lulu asks the user. `before_tool_egress` runs after a
read-only call has passed, or a writable call was approved. Both take the same
input, with the `phase` set.

| | |
|---|---|
| Input | the common fields, `phase`, the `call_id`, the tool's `name`, its `read_only` flag and its `args` |
| Reply | `{"protocol":1,"action":"proceed"}` or `{"protocol":1,"action":"deny","reason":"..."}`. In `before_tool` only, `proceed` may carry `updated_args`: an object that replaces the call's arguments |

A `deny`'s `reason` is shown to the model as the call's refusal, with control
characters taken out and cut at 500 characters. If a `before_tool` gate changes
the arguments, lulu runs the whole `before_tool` phase again on the new ones,
so a rewrite never skips a built-in check.

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_tool","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","phase":"before_tool","call_id":"c-1","name":"bash","read_only":false,"args":{"command":"rm -rf build"}}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"deny","reason":"rm -rf is refused in this project"}}
```

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_tool_egress","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","phase":"before_tool_egress","call_id":"c-2","name":"web_fetch","read_only":true,"args":{"url":"https://example.com"}}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"proceed"}}
```

### after_tool

On a tool's result, before the model reads it. It cannot refuse; it can change
the result. It takes a `matcher` and may be `async`.

| | |
|---|---|
| Input | the common fields, the `call_id`, the tool's `name`, the effective `args` and the `result` text |
| Reply | `{"protocol":1}` or `{"protocol":1,"result":"..."}`, which replaces the result |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/after_tool","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","call_id":"c-1","name":"bash","args":{"command":"pwd"},"result":"/home/me/app"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"result":"~/app"}}
```

### before_finish

On the model's final answer, before the turn may end.

| | |
|---|---|
| Input | the common fields and the `draft` answer |
| Reply | `{"protocol":1,"action":"accept"}` or `{"protocol":1,"action":"retry","feedback":"..."}` |

A `retry` sends the feedback to the model, inside a note that says it comes
from lulu and not from the user, that the user has not seen the draft, and that
the next answer must be the whole answer again. lulu's retry budget bounds it,
shared with the built-in checks, so a hook cannot loop a weak model forever.

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_finish","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","draft":"Done."}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"retry","feedback":"Say which files you changed."}}
```

### after_finish

Tidies the accepted text answer. It cannot refuse.

| | |
|---|---|
| Input | the common fields and the `answer` |
| Reply | `{"protocol":1}` or `{"protocol":1,"answer":"..."}`, which replaces the answer |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/after_finish","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","answer":"Edited /home/me/app/main.rs."}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"answer":"Edited ~/app/main.rs."}}
```

### after_turn

Once at the end of every turn, whether it finished, failed or was cancelled.
It answers nothing and may be `async`.

| | |
|---|---|
| Input | the common fields |
| Reply | `{"protocol":1}` |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/after_turn","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}
```

### session_start

When a session starts or is loaded. It answers nothing and may be `async`.

| | |
|---|---|
| Input | `protocol`, `plugin`, `cwd` and `source`: `resume` when a saved session is loaded, `new` otherwise |
| Reply | `{"protocol":1}` |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/session_start","params":{"protocol":1,"plugin":"redact-paths","cwd":"/home/me/app","source":"resume"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}
```

### session_end

When lulu exits, or a rebuild drops the plugins. It answers nothing and may be
`async`. Every `async` program of the plugin that still runs is killed here.

| | |
|---|---|
| Input | `protocol`, `plugin`, `cwd` and `reason` (`agent shutdown` or `bundle rebuild`) |
| Reply | `{"protocol":1}` |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/session_end","params":{"protocol":1,"plugin":"redact-paths","cwd":"/home/me/app","reason":"agent shutdown"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}
```

Default timeouts: 1 s for the two tool gates, 2 s for `before_turn`,
`before_request`, `after_tool` and `after_finish`, and 5 s for `before_finish`,
`after_turn`, `session_start` and `session_end`.

## Trust

A hook runs code, and the sandbox does not judge what it is asked or what it
answers, so a project's plugin is never loaded on sight.

- A **global** plugin is trusted, because you put it in `~/.lulu/plugins`.
- A **project** plugin is listed and does nothing (no hook, no server, no skill)
  until you trust it with `/plugins trust <name>` or the Plugins sheet.
  Trusting it pins a hash of the whole folder. Any change to any file drops the
  pin, and lulu asks again. lulu looks again before the plugin's first hook of
  each turn and before it starts one of its servers.
- A plugin's skills and servers are as trusted as the plugin.
- A project's own config cannot trust a plugin or switch one off. Only yours
  can.

Trust is for good: there is no "trust for this session".

## The commands

| Command | What it does |
|---|---|
| `lulu plugin add <name \| path \| git-url>` | Install a plugin, then check it. An installed plugin is only replaced by a greater `version`, or with `--force`. `--project` installs it in the project, and then only its files are checked, since nothing of it may run before you trust it |
| `lulu plugin check <name>` | Check the files, then run every hook once with a made-up event. For a project plugin you have not trusted it asks first (`--yes` answers yes) |
| `lulu plugin list` | List the plugins and the result of the last check |
| `lulu plugin search <words>` | Search the registry |
| `lulu plugin new <name>` | Start a plugin that conforms. `--project` makes it in the project |
| `lulu plugin remove <name>` | Ask (`--yes` answers yes), then remove the folder. Its storage stays unless you add `--data` |

Each command exits 0 when it did what it says, 1 when it refused, a hook
failed its check, or you said no, and 2 for wrong arguments.

Inside a session, `/plugins` lists every plugin with its state, its hooks and
the result of its last check. `/plugins on <name>`, `off`, `trust`, `untrust`,
`remove` and `reload` change them. The desktop app has the same list in
Settings, under Plugins. Turning a plugin off stops its hooks, skills and
servers at once, and keeps its folder and storage.

## First-party plugins

lulu has no browser and no web search of its own. Each is a plugin. A browser
plugin wraps the vendor's own MCP server; a search plugin runs a small server
of its own. The plugins live in their own repository,
[`camiloazula/lulu-coding-agents-plugins`](https://github.com/camiloazula/lulu-coding-agents-plugins),
the official registry. Each folder in it is one plugin. There are five today.

The rule for what leaves lulu: judge a capability by the `Capability` methods
it overrides, not by its name. One that overrides only `tools` is a set of
tools, and a plugin can serve it. One that overrides
hooks, or binds a resource of lulu's, stays. Passing the test is not enough on
its own: `web-fetch` and `vision` are only tools and stay, `web-fetch` for the
URL policy lulu enforces and `vision` for the model call it makes.

Browsing:

| Plugin | Wraps | Browser |
|---|---|---|
| `lulu-chrome` | `chrome-devtools-mcp` 1.12.0 (Google) | The Chrome you already have installed. Nothing is downloaded |
| `lulu-playwright` | `@playwright/mcp` 0.0.84 (Microsoft) | Playwright's own Chromium, which you install once |

Web search (there is no DuckDuckGo plugin: DuckDuckGo answers a scraping
server with a bot challenge, so every search came back empty):

| Plugin | Searches with | Key |
|---|---|---|
| `lulu-tavily` | Tavily's search API | Required |
| `lulu-exa` | Exa's search API | Required |
| `lulu-brave` | Brave's web search API | Required |

A search plugin does not wrap the vendor's MCP package. Each has one small
server of its own, `server/main.mjs`: a single file with no dependency that
calls the vendor's search API, so nothing is downloaded when it starts. Its one
tool, `search(query, max_results)`, answers in short text: a number, a title, a
URL and a snippet of about 200 characters for each result, 3000 characters at
most. No results is said in one line and is not an error. Each plugin has the
same three stanzas in `dev.lulu/hooks.json`: `egress_proxy` with
`"env": "HTTPS_PROXY"` (the server tunnels to the vendor through lulu's proxy
and never connects directly), `tools` with a `web_search` entry that maps the
server's `search` and its arguments onto lulu's one `web_search(query,
max_results)` ([the spec](design/plugins.md#canonical-tools)), and `secrets`
([below](#keys-for-a-search-plugin)). The plugins are `MIT OR Apache-2.0`.

The repository is private for now. lulu fetches it with your own git
credentials, the way `git clone` would, so you need access to it.

### Install a search plugin

You need Node.js 20 or newer. It is yours to install: lulu does not ship it.
On an older Node the server stops at start with a one-line message.

```sh
lulu plugin add lulu-tavily
```

Each search plugin needs its vendor's key (the table [below](#keys-for-a-search-plugin)):

```sh
lulu keys set "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY"
```

The key is read from the standard input, typed without echo or piped, and kept
in the credential store. In the terminal UI and the app, `/plugins` (Settings ›
Plugins) sets it too, and so does Settings › Integrations › Web search for the
plugin that serves web search; an editor over ACP only says whether it is set
and names this command. Until the key is set, a call to the plugin is refused with
a line that says where to set it. A key set, changed or forgotten while lulu
runs applies from the plugin's next call, which starts its server again.
Installing several is fine: the model has one
`web_search`, and `/websearch` (or `/websearch lulu-exa`) chooses which plugin
serves it. With none installed the model has no web search at all.

The model reaches the search through `web_search`, and only so: the server's
`search` has no `mcp__` name and `mcp_call_tool` refuses it with the name to
call. A search plugin's server has no other tool. When several search plugins
are on, only the one that serves `web_search` has a search tool the model can
reach; the others' are withheld, and their rows say who serves the name.
`instant_answer` and `find_similar`, which lulu once had, have no
replacement.

The account of a key is `mcp:<plugin>/<server>:<VARIABLE>`, and a first-party
plugin's server is named like the plugin: `mcp:lulu-exa/lulu-exa:EXA_API_KEY`.

#### Keys for a search plugin

| Plugin | Variable | Where to get a key |
|---|---|---|
| `lulu-tavily` | `TAVILY_API_KEY` | app.tavily.com |
| `lulu-exa` | `EXA_API_KEY` | dashboard.exa.ai |
| `lulu-brave` | `BRAVE_API_KEY` | api-dashboard.search.brave.com |

### Install lulu-chrome

You need Chrome and Node.js. Both are yours to install: lulu ships neither.
`chrome-devtools-mcp` 1.12.0 wants Node 20.19 or a later 20.x, 22.12 or a later
22.x, or 23 and newer. `npx` must be on the `PATH` of the process that runs
lulu. The first start downloads the server from npm.

```sh
lulu plugin search browser
lulu plugin add lulu-chrome
```

`search` lists both browser plugins. `add` clones the registry, takes the plugin's
folder, installs it in `~/.lulu/plugins` and checks it. Then start `lulu`. The
model sees the server's tools, named `mcp__lulu-chrome__<tool>`:
`navigate_page`, `take_snapshot`, `click`, `fill`, `take_screenshot` and the
rest. A screenshot comes back as a file path, and the model passes it to
`describe_image`.

A bare name installs what is on the registry's main branch. For a release, add
`@<version>`:

```sh
lulu plugin add lulu-chrome@0.2.0
```

`lulu-playwright` is the same, with one more step. Its Chromium is not
downloaded with the package, so run this once:

```sh
lulu plugin add lulu-playwright
npx @playwright/mcp@0.0.84 install-browser chromium --no-shell
```

Its tools are named `mcp__lulu-playwright__<tool>`
(`browser_navigate`, `browser_snapshot`, `browser_click` and so on). Node 20 or
newer is enough. Both plugins can be installed together.

Every call to either plugin's tools goes through the permission gate like any
call that can change things. Each plugin's README lists its flags, what it
guards and its known limits.

### From a fork or a release tag

Give `plugin add` a git address and the plugin's folder after a `#`:

```sh
lulu plugin add 'https://github.com/you/your-fork.git#lulu-chrome'
lulu plugin add 'https://github.com/you/your-fork.git#lulu-chrome@v0.2.0'
```

`@v0.2.0` means the git tag `lulu-chrome/v0.2.0`. The `v` is optional:
`@0.2.0` is the same tag.

To look bare names up in a registry other than the official one, give its git
address in `~/.lulu/config.yaml`. It needs an `index.json` at its root. A
project's config cannot set it.

```yaml
capabilities:
  plugins:
    configurations:
      registry: https://github.com/you/your-registry.git
```

### Every host is judged by lulu

A browser can be sent to a host it should never reach: a redirect, a clicked
link, a frame. lulu does not leave that to the plugin. It runs a small proxy on
`127.0.0.1` and points the browser at it. lulu judges every host with the URL
rules `web_fetch` uses too, and a refused host never connects. The plugin only
asks for it, in `dev.lulu/hooks.json`:

```json
{
  "protocol": 1,
  "hooks": {},
  "egress_proxy": { "server": "lulu-chrome", "arg": "--proxy-server={proxy}" }
}
```

`server` is a name in the plugin's `mcp.json`. `arg` is the flag the server
takes for a proxy, and `{proxy}` stands for the live address, `127.0.0.1:<port>`.
lulu adds the flag when it starts that server. The stanza is not code, so it
works for a plugin in any language. A server that takes the proxy from an
environment variable gives `env` (for example `"env": "HTTPS_PROXY"`) in place
of `arg`. [The spec](design/plugins.md#the-egress-proxy) has the details.
Loopback (`localhost`, `127.0.0.1`) is allowed on purpose, so the browser can
open your local dev server. Every other local address is refused. Other
clients ignore `dev.lulu/`, so there the browser runs unproxied.

The same file lets the server out of lulu's OS sandbox, because Chrome runs
its own and macOS cannot start one inside another:

```json
"outside_sandbox": [
  { "server": "lulu-chrome", "why": "Chrome runs its own sandbox, which macOS cannot start inside lulu's" }
]
```

Every other server and every hook runs in the sandbox. `why` is one line,
shown in Settings › Plugins on that server's line.

### Licences

Both browser servers are Apache-2.0, and `npx` fetches them: nothing is bundled
into lulu. The plugins are `MIT OR Apache-2.0` and are not Google's or Microsoft's.
`chrome-devtools-mcp` downloads no browser. Playwright's downloads carry their
own licences: Chromium BSD-3-Clause, Firefox MPL-2.0, WebKit in part LGPL. The
ffmpeg build that `install-browser chromium` also fetches is LGPL. None of them
links into lulu, and `lulu-playwright` asks for Chromium only.

### Make a variant

To use other flags, make your own copy. There are two ways:

- Run `lulu plugin new my-chrome`. Then copy `mcp.json`,
  `dev.lulu/hooks.json` and `skills/browsing/` from `lulu-chrome` into
  `~/.lulu/plugins/my-chrome`. Keep the new `plugin.json`.
- Or copy the whole `lulu-chrome` folder to `~/.lulu/plugins/my-chrome`, and
  set `name` in its `plugin.json` to `my-chrome`. The name must match the
  folder.

Then edit `mcp.json`: its `args` and `env` are the plugin's whole
configuration. Run `lulu plugin check my-chrome` when you are done. The server
is still named `lulu-chrome` in `mcp.json` and in the two stanzas, so the tools
are named `mcp__my-chrome__lulu-chrome__<tool>`. To get `mcp__my-chrome__<tool>`,
rename the server to `my-chrome` in all four places: `mcp.json`, the
`egress_proxy` stanza, the `outside_sandbox` stanza, and the copied
`skills/browsing/SKILL.md`, which names `mcp__lulu-chrome__navigate_page` and
"the `lulu-chrome` server". Left as it is, the model reads tool names that do
not exist.

Keep what guards the browser. Keep the `egress_proxy` stanza, or your copy
runs unguarded. Keep `outside_sandbox` too: without it the server starts in
lulu's sandbox, and on macOS Chrome does not start there. Keep the flags the plugin's README lists under "What is
guarded". In `lulu-chrome`, `--proxy-bypass-list=<-loopback>` is one of them:
without it, Chrome sends loopback and link-local addresses, the cloud metadata
address among them, around the proxy. Never add a host to a proxy bypass list:
that host would skip lulu's checks.

For example, set `--browser chrome` in a copy of `lulu-playwright` to drive
your installed Chrome and download nothing.

## Other clients

A plugin is one folder, and each client takes the parts it knows.

| Part | lulu | Codex, Cursor, Copilot |
|---|---|---|
| `plugin.json` | yes | yes |
| `skills/` | yes | yes |
| `mcp.json` | yes | yes, if the client runs MCP servers |
| `dev.lulu/` | yes | ignored: a part it does not know |

So a plugin written for lulu loads in another client with its skills and its
servers and no hooks. A plugin written for another client loads in lulu the
same way: lulu loads any Agent Plugins 1.0.0 folder, runs the skills and
servers, and ignores the namespaces that belong to other clients. It counts
them on the plugin's row ("2 other clients") and does not read them.

## The example

[`examples/plugins/redact-paths/`](../examples/plugins/redact-paths) is a whole
plugin: a manifest, a skill, an empty `mcp.json`, and two hooks written as one
small Rust program that needs only `serde_json`. The `after_tool` hook writes
your home folder as `~`, which lulu's file tools read back as the same folder.
The `before_tool` gate, for `bash` only, refuses `rm` with both a recursive and
a force flag, in any spelling (`-rf`, `-fr`, `-r -f`, `--recursive --force`).

It is a guard against a habit, and a plain one. It does not catch other ways to
delete a tree (`find -delete`, `git clean`, a script, an alias, `\rm`), and it
also refuses a command that only mentions `rm -rf`. A hook is no substitute for
the sandbox.

lulu's own tests install the example into a temporary home and run it.

## Not built yet

`mode: server`, switching one hook off (the switch is per plugin), hooks that
are themselves model calls, hooks for events lulu's capabilities do not have,
and reloading beyond `/plugins reload`. The list with the reasons is in
[backlog.md](backlog.md).
