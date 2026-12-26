# Writing a plugin

A plugin adds skills, MCP servers and hooks to lulu without a rebuild. It is a
folder. lulu reads the folder and runs its hooks as separate programs. It
never loads a plugin's code into its own process, so a plugin that crashes,
hangs or lies cannot take lulu down, and cannot loosen a gate.

This page is for the person who writes a plugin. It holds the rules lulu
follows to load and run one. A small, complete plugin is in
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
- **Run with the model's secrets.** A hook's environment has no provider keys
  and, unless the user turned credential hiding off, no [secret
  variables](../SECURITY.md#secret-variables).
- **Reach past its own folders.** Hooks and MCP servers run in lulu's OS
  sandbox, when it is on: they read your disk but not your keys and logins
  or lulu's own folder, they write their data folder (`PLUGIN_DATA`) and the
  temp folders, and a hook has no network. A server that starts a browser
  can be let out ([below](#the-sandbox-your-programs-run-in)).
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
empties it; only `lulu plugin remove --data` deletes it. `${PLUGIN_ROOT}` is
the plugin's folder and `${PLUGIN_DATA}` its storage. lulu expands both in a
hook's `command` arguments and in a server's `args`, `env` values and `cwd`,
never in the program's name. Every process of a plugin also has them in its
environment, as `PLUGIN_ROOT` and `PLUGIN_DATA`.

lulu follows no symbolic link inside a plugin. A link where a part should be
turns that part off. This is stricter than the Agent Plugins specification,
which allows a link that stays inside the plugin.

With a different home (`--home`), `~/.lulu` here means that folder. A project's
plugins are read from its first workspace folder.

### When something is wrong

lulu stops as little as it can, and reports every problem on the plugin's row.

| Problem | What happens |
|---|---|
| No or unreadable manifest, an unknown `$schema`, a bad or mismatched `name`, any other schema violation, hooks declared in two places | The plugin is rejected. Nothing of it runs |
| An unknown top-level manifest field, another client's namespace | The plugin loads. The row lists what was ignored |
| `skills`, `mcp.json`, `dev.lulu/` or `hooks.json` of the wrong kind, a link, or outside the plugin; an `mcp.json` of another spec version | That part is off |
| A `hooks.json` that does not parse, has a `protocol` other than `1`, names an unknown hook point, or holds a stanza lulu cannot read | The hooks are off, the gates deny every tool call, and the plugin's MCP servers do not start |
| A refused `before_tool` or `before_tool_egress` entry | That gate denies every call in its phase until you fix it |
| One bad skill, server, other hook or `tools` entry | That item is skipped. The rest load |
| A missing part | Nothing: it is not an error |

lulu loads at most 100 plugins. A `plugin.json` is at most 256 KiB, and
`mcp.json` and `hooks.json` at most 1 MiB.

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
knows an update is newer. The schema also allows `author`, `keywords` and
`extensions`. A field the schema does not know is reported and ignored. Any other mistake rejects the plugin, and lulu runs nothing of it.

## Skills and servers

Skills live in `skills/<name>/SKILL.md`, one folder deep. A broken skill is
skipped and the rest load. A folder's name is the skill's name. Where two
skills share a name, the user's own global skill wins over a plugin's, a
plugin's wins over a project's, and between two plugins the first in order wins.

Servers live in `mcp.json`: `stdio` and `streamable-http` servers run, `sse` is
skipped. The `$schema` version of `mcp.json` must equal the manifest's.

- **Names.** A server's name uses letters, digits, `-` and `_` (64 at most),
  starts and ends with a letter or digit, and never holds `__`. A server named
  otherwise is skipped, and `lulu plugin check` says why. A key declared for a
  skipped server refuses the plugin's hooks declaration. A server named like
  its plugin is the plugin's main server. Its tools are named
  `mcp__<plugin>__<tool>`; another server's are
  `mcp__<plugin>__<server>__<tool>`. A dot in the plugin's name becomes `_`,
  and a plugin whose name holds a dot has no main server. The model passes
  `server` as the main server's name (the plugin's) or `<plugin>/<server>`
  (which also names the main server).
- **A user's server comes first.** If the user configured a server with your
  plugin's name, it keeps the name and your main server goes by
  `<plugin>/<plugin>`.
- **`command` and `cwd`.** A `command` is one token: a bare name found on
  `PATH`, or a `./`-relative path ([on Windows](#on-windows)). A `stdio`
  server runs in the plugin's folder unless it gives a `cwd`, which is `./`-relative or starts at
  `${PLUGIN_ROOT}` or `${PLUGIN_DATA}` and stays inside that folder.
- **Addresses.** A `url` is absolute, and `https` unless it is loopback.
  `headers` carry no secret.
- **Environment.** A server gets only the few variables any MCP server gets,
  never provider keys. Its `env` may not set `PLUGIN_ROOT`, `PLUGIN_DATA`, a
  variable the dynamic loader reads (`LD_*`, `DYLD_*`) or one of lulu's
  (`LULU_*`). Its `npx` or `uvx` keeps its downloads in the plugin's data
  folder, not in your home's caches.
- **Permission.** Every call goes through the permission gate as if it could
  write. lulu does not believe a plugin server's read-only hints.

A server that fails to start or connect is reported on its own row (`/status`
and `mcp_list_servers`), and its siblings load.

## Keys for your server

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

| Field | Meaning |
|---|---|
| `server` | A `stdio` server of your `mcp.json` |
| `env` | The variable: capital letters, digits and `_`, not starting with a digit. Not `PLUGIN_ROOT`, `PLUGIN_DATA`, one a process needs to run (`PATH`, `HOME`), or one `mcp.json` already sets |
| `label` | What a person reads, one line of 60 characters at most |
| `url` | Optional, `https`: where to get the key |
| `optional` | `true` when the server works without it |

A stanza lulu cannot read, or one naming a server `mcp.json` lacks, turns the
hooks declaration off, as above.

lulu sets the variable when it starts that server, and nowhere else: not in
your hooks, not in a log. The value is scrubbed from what the model reads, so
a server that quotes its key in an error does not leak it (a value under 8
characters is not scrubbed). The person sets the key with
`lulu keys set "mcp:<plugin>/<server>:TAVILY_API_KEY"`, with your plugin and
server names, or in the plugin's row. Until then the server starts, its row
says `key missing`, and lulu refuses its tool calls with a line saying where to
set it. A key set or changed applies to the next call: lulu starts the server
again.

A user who keeps keys out of the keyring (`key_store: env`) has the value read
from their environment. A plugin's server reads nothing until the user allows
that variable for it
([configuration.md](configuration.md#secrets-from-the-keyring)).

## One web search: canonical tools

lulu has a closed list of tool names it publishes with its own contract, so the
model sees the same tool whichever backend serves it. The list is `web_search`:
`query` (required) and `max_results` (1 to 20, default 10), read-only. To serve
it, map one of your server's tools in `dev.lulu/hooks.json`:

```json
{
  "protocol": 1,
  "tools": {
    "web_search": {
      "server": "my-search",
      "tool": "search",
      "args": { "query": "query", "max_results": "max_results" }
    }
  }
}
```

`args` maps each contract argument to your tool's argument. It must map every
required one, and nothing the contract lacks. Names are letters, digits, `_`,
`-` and `.`, 64 at most. A broken entry is skipped with its reason on the row.

- Your tool is reached as `web_search` only. It has no `mcp__` name, and
  `mcp_call_tool` refuses it.
- One plugin serves the name: the first that is on, trusted and valid, global
  before project, then by name. `/websearch` chooses another. A shadowed
  plugin's mapped tool is withheld; its other tools stay.
- A config that sets `tools: { web_search: { enabled: false } }` leaves
  `web_search` to nobody.
- lulu renames the arguments, drops any the contract does not have, adds none,
  and passes your answer back whole.

## The egress proxy

A plugin that opens web pages can be sent to a host it should never reach: a
redirect, a clicked link, a frame. lulu runs a small proxy on `127.0.0.1` and
judges every connection your server makes through it, with the URL rules of
`web_fetch`. Ask for it in `dev.lulu/hooks.json`:

```json
{
  "protocol": 1,
  "hooks": {},
  "egress_proxy": { "server": "lulu-chrome", "arg": "--proxy-server={proxy}" }
}
```

`server` is a server of `mcp.json`. When lulu starts it, lulu adds `arg`, with
`{proxy}` replaced by `127.0.0.1:<port>` (the default `arg` is
`--proxy-server={proxy}`). A server that takes the proxy from an environment
variable gives `env` (for example `"env": "HTTPS_PROXY"`) in place of `arg`; it
is set to `http://127.0.0.1:<port>`. Give one, not both. The stanza is not
code, so it works for any language. A stanza lulu cannot read turns the hooks
declaration off; one naming no local server stops all the plugin's servers,
and if the proxy cannot start, the server does not either.

- Loopback (`localhost`, `127.0.0.1`, `::1`) is allowed, so a browser can open
  your dev server. Private, link-local and cloud-metadata addresses are
  refused, however they are spelled, and so is a public name that resolves to
  one.
- HTTPS goes through `CONNECT` as an opaque tunnel: lulu sees the host and the
  port, not the path. Plain HTTP is forwarded one request per connection, with
  no chunked request bodies and no upgrades.
- A refusal is a `403` whose body says why.
- At most 64 connections run at once.
- It guards only a server that uses it. A server that ignores the flag is not
  guarded, and neither is the same plugin in another client.

## The sandbox your programs run in

Where the user's sandbox is on (macOS and Linux), every hook and every `stdio`
server of a plugin runs inside it.

| | Hook | Server |
|---|---|---|
| Read | the disk, without the user's credentials and the Lulu home; your plugin's folder | the same |
| Write | your `PLUGIN_DATA`, the temp folders, device files | the same |
| Caches | `PLUGIN_DATA/.cache` (`XDG_CACHE_HOME`, `npm_config_cache`, `UV_CACHE_DIR`, `PIP_CACHE_DIR`) | the same |
| Network | none (on Linux, no TCP where the kernel can filter it) | yes |

No plugin program writes the workspace: a hook changes a turn through its
reply, and a server through tool calls the permission gate sees. A sandbox
that cannot be applied runs nothing: the hook fails, the server does not start.

A `stdio` server that cannot run sandboxed (Chrome starts its own sandbox,
which macOS cannot nest) is named, with one line of at most 120 characters
saying why:

```json
"outside_sandbox": [
  { "server": "lulu-chrome", "why": "Chrome runs its own sandbox, which macOS cannot start inside lulu's" }
]
```

The line is shown to the user on the server's row, in the plan of an install
and in the list before a trust. A hook can never be declared out.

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
| `mode` | `command` (the default). `server` is reserved: such a hook does not run, and a gate in this mode denies every call in its phase |

Beside `protocol` and `hooks`, the file may hold the stanzas
[`secrets`](#keys-for-your-server), [`tools`](#one-web-search-canonical-tools),
[`egress_proxy`](#the-egress-proxy) and
[`outside_sandbox`](#the-sandbox-your-programs-run-in).

A `bash` line that only reads one file (`cat f`) is normally served by the
`read` tool. While one of your tool hooks matches `bash` and not `read`, lulu
runs the line as `bash`, so your hook sees it.

You can put the same declaration inline in `plugin.json`, under
`extensions["dev.lulu"].hooks`. Use one place or the other: a plugin with both
is rejected.

### On Windows

A `command` works for hooks and `stdio` servers alike:

- A bare name is looked for on `PATH` as `PATHEXT` says (`.com`, `.exe`,
  `.bat`, `.cmd`), so `npx` finds `npx.cmd`.
- `./dev.lulu/bin/hook` runs `hook.exe` when only that is there.
- A `.py` or `.js` script is not a program: name its interpreter
  (`["python", "./dev.lulu/gate.py"]`).

There is no sandbox: your programs run with all the user's rights.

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
hook as a program.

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

The program runs in your plugin's folder, with lulu's environment minus the
keys, `LULU_*` and, while credential hiding is on, [secret
variables](../SECURITY.md#secret-variables), plus `LULU_PLUGIN`,
`LULU_SESSION`, `LULU_HOOK`, `PLUGIN_ROOT` and `PLUGIN_DATA`. When it ends, lulu kills every process it started that still
runs; one that keeps the output open makes the hook time out.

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

A plugin's words to the model (a `deny` or `abort` reason, a `retry`'s
feedback) have control characters taken out and are cut at 500 characters. A
replaced result, answer or message is your output, taken as written.

### Order

Plugins run after lulu's own capabilities, global plugins before project ones,
then by name. So your hook sees a request lulu has already edited. `after_turn`
runs in the reverse order, so plugins run first there. A plugin does not choose
its place.

### Check it

Every hook command also answers `plugin/describe`: which protocol it speaks
and which hook points it implements.

```json
{"jsonrpc":"2.0","id":1,"method":"plugin/describe","params":{"protocol":1}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"hooks":["before_tool","after_tool"]}}
```

`lulu plugin check` sends this first and requires the answer to name exactly
the hook points the command is declared for. lulu keeps the result, and the
Plugins list shows it. A plugin changed after its check reads as `not checked`.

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
| Combines | the first `abort` ends the turn; later plugins are not started |
| Default timeout | 2 s |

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
| Combines | each plugin sees the edits before it |
| Default timeout | 2 s |

`append_system_context` goes at the end of the system prompt.
`append_tail_context` joins lulu's notice on the last user message. `add_tools`
can only put back a tool an earlier plugin dropped. `messages` replaces every
message, the system message included.

The edits are a copy for this one request. They never change the saved
conversation, and lulu measures the result against the context budget like any
other edit.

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
| Combines | the first `deny` wins; `proceed` abstains |
| Default timeout | 1 s |

A `deny`'s `reason` is shown to the model as the call's refusal, with control
characters taken out and cut at 500 characters. If a `before_tool` gate changes
the arguments, lulu runs the whole `before_tool` phase again on the new ones,
so a rewrite never skips a built-in check; a second change denies the call.
The user is asked about the new arguments. A call the user already decided is
denied if a gate rewrites it. `updated_args` is not allowed on a `deny` or in
`before_tool_egress`.

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_tool","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","phase":"before_tool","call_id":"c-1","name":"bash","read_only":false,"args":{"command":"rm -rf build"}}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"deny","reason":"rm -rf is refused in this project"}}
```

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_tool","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","phase":"before_tool","call_id":"c-3","name":"write","read_only":false,"args":{"path":"notes.txt","content":"todo"}}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"proceed","updated_args":{"path":"docs/notes.txt","content":"todo"}}}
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
| Combines | each plugin sees the edits before it |
| Default timeout | 2 s |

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
| Combines | the first `retry` wins; later plugins are not asked |
| Default timeout | 5 s |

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
| Combines | each plugin sees the edits before it |
| Default timeout | 2 s |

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
| Default timeout | 5 s |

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
| Default timeout | 5 s |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/session_start","params":{"protocol":1,"plugin":"redact-paths","cwd":"/home/me/app","source":"resume"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}
```

### session_end

When lulu exits, or a rebuild drops the plugins. It answers nothing and may be
`async`. Every `async` program of the plugin that still runs is killed here.
All plugins' `session_start` hooks, and all their `session_end` hooks, share
one 20 s deadline.

| | |
|---|---|
| Input | `protocol`, `plugin`, `cwd` and `reason` (`agent shutdown` or `bundle rebuild`) |
| Reply | `{"protocol":1}` |
| Default timeout | 5 s |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/session_end","params":{"protocol":1,"plugin":"redact-paths","cwd":"/home/me/app","reason":"agent shutdown"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}
```

## Trust

A hook runs code, and the sandbox does not judge what it is asked or what it
answers, so a project's plugin is never loaded on sight.

- A **global** plugin is trusted, because you put it in `~/.lulu/plugins`.
- A **project** plugin is listed and does nothing (no hook, no server, no skill)
  until you trust it with `/plugins trust <name>` or the Plugins sheet.
  Trusting it pins a hash of the whole folder. Any change to any file in it
  drops the pin, and lulu asks again. lulu looks again before the plugin's first hook of
  each turn and before it starts one of its servers. `PLUGIN_DATA` is outside
  the folder, so what a plugin writes there never drops the pin.
- A plugin's skills and servers are as trusted as the plugin.
- A project's own config cannot trust a plugin or switch one off. Only yours
  can.

Trust is for good: there is no "trust for this session".

Before it pins anything, lulu lists the plugin: its hooks and their commands,
its servers and how each starts, the names (never the values) of the variables
and headers they are given, the tools of lulu's its server answers for, any
server outside the sandbox, its skills and the keys it asks for, with the same
warnings as [the plan of an install](#what-add-asks). Then it asks. The
terminal asks under the list and takes `y` for yes: Enter does not trust, so a
key pressed for something else trusts nothing. An editor offers **Trust** and
**Keep asking**, and the app asks on the plugin's row.
Only the content that was listed is pinned: a folder that changes while the
question is open is not trusted, and `/plugins trust` lists it again.

lulu keeps the list in `~/.lulu/plugin-trust`. When a trusted plugin has
changed, trusting it again also says what is new or gone and which files
differ. `/plugins untrust` and removing the plugin forget the list.

## The commands

| Command | What it does |
|---|---|
| `lulu plugin add <name \| path \| git-url>` | Show what would be installed and ask ([below](#what-add-asks)), then install the plugin and check it. An installed plugin is only replaced by a greater `version`, or with `--force`. `--project` installs it in the project, and then only its files are checked, since nothing of it may run before you trust it |
| `lulu plugin check <name>` | Check the files, then run every hook once with a made-up event. For a project plugin you have not trusted it asks first (`--yes` answers yes) |
| `lulu plugin list` | List the plugins and the result of the last check |
| `lulu plugin search <words>` | Search the registry |
| `lulu plugin new <name>` | Start a plugin that conforms. `--project` makes it in the project |
| `lulu plugin remove <name>` | Ask (`--yes` answers yes), then remove the folder. Its storage stays unless you add `--data` |

`add` takes one of these:

| Argument | What it is |
|---|---|
| `lulu-chrome`, `lulu-chrome@0.2.0` | A registry name, and a release of it |
| `./my-plugin`, `/path/to/plugin` | A folder, copied. A link inside it is refused |
| `<git-url>`, `<git-url>#<folder>`, `<git-url>#<folder>@<tag>` | A git repository (`https`, `ssh`, `git` or a local one), the plugin's folder in it, and a release |

The folder's name must be the plugin's `name`. A plugin is at most 20,000
entries and 64 MiB. lulu clones with your git credentials, runs no git hook,
never prompts for a password and gives up after 180 seconds. A project plugin
cannot take a global plugin's name.

lulu fetches no Git LFS files: a plugin that holds a pointer file in place of
one is refused.

An address says how git reaches it, and lulu treats them by what each checks:

| Transport | Typed by you, or your registry | Named by a registry's index |
|---|---|---|
| `https`, `ssh` | yes | yes |
| A folder of this machine (`file://` or a path) | yes | only when the registry is a folder of this machine |
| `git://`, `http://` | yes, with a warning: they check nothing, so anyone between you and the host can change what arrives | no |
| Anything else (`ext::`, `fd::`, other schemes) | no | no |

A fetch keeps to the address's own transport, so a redirect cannot send it on:
an `https` address is not followed to `http` or `git`, and an `http` one may go
to `https`. lulu reads the address as your git config rewrites it
(`url.insteadOf`), asking as the fetch will read it and not as the folder you
run lulu in does, and the warning names what git really uses. A repository a
registry's index names may use only `https` and `ssh`.

Each command exits 0 when it did what it says, 1 when it refused, a hook
failed its check, or you said no, and 2 for wrong arguments.

### What add asks

`add` fetches the plugin into a folder of lulu's home
(`~/.lulu/plugin-installs/staging`) and reads it. Nothing of the plugin runs
and no installed plugin changes. Then it prints the **plan**: the name and
version, where it comes from and at which commit, its hooks, servers, skills
and keys, the tools of lulu's its server answers for (`web_search`), what
differs from the installed one, and the warnings. Then it asks. Only a yes
installs, and it installs exactly what the plan shows.

The plan warns when:

- the OS sandbox is off, or cannot be used here;
- part of the plugin is refused, and so off;
- an argument of a hook or a server holds `..`, so it may reach outside the
  plugin's folder;
- the installed copy was changed since it was installed, or came from another
  source;
- a release has another commit than the one installed, or a tag or the
  transport can be changed by someone else;
- the update makes a trusted project plugin ask again;
- a line is too long to show whole.

A plugin's own words are shown so that they cannot pass for lulu's: a character
that draws nothing is marked `�`, a line break `⏎`, a run of spaces is one
space, and a version that is not a short SemVer is quoted.

| Flag | What it does |
|---|---|
| `--yes` | Install without asking |
| `--allow-outside-sandbox` | Also agree to a server that runs outside the OS sandbox. `--yes` alone never agrees to that: at a terminal lulu asks about it, and with no terminal it refuses |

When standard input is not a terminal there is nobody to ask, so `add` installs
only with `--yes`, and with `--allow-outside-sandbox` too when the plan names a
server outside the sandbox. The terminal UI has no install command. The app
shows the same plan and asks under it.

## What an install is tied to

- **A release is a commit.** A registry with a `pins.json` gives the commit of
  each release, and that commit is what lulu fetches, not the tag. A release it
  lists without a commit is not installed, and a `pins.json` that cannot be
  read is an error. A registry without the file is installed from by tag (never
  a branch of the same name), and the plan warns that the tag can be moved.
- **Commits are 40 hex digits.** Only SHA-1 repositories can be pinned.
- **The plan is what is placed.** lulu hashes the fetched folder when it makes
  the plan. A yes to it installs only that content, and only if the installed
  plugin is still as the plan saw it.
- **lulu keeps a record** in `~/.lulu/plugin-installs` of where each plugin
  came from, its commit, its version and its hash. The plugin's row shows it
  as **Source** and says whether the folder has changed since. A later install
  warns when the folder changed, when it comes from another source, and when a
  registry gives the installed version another commit.
- **An update that is interrupted loses nothing.** The old folder is kept until
  the new one is in place. When the new one never got there, the next install
  into the same plugin folder puts the old one back and says so, and so does a
  removal by name before it removes it.
- **A project plugin is trusted by the hash of its folder** ([Trust](#trust)),
  not by where it came from.

None of this covers what is outside the plugin's folder: a file a hook or a
server names elsewhere, and what a server downloads when it starts.
`npx -y package@version` fetches code from npm that no commit of the plugin
pins, and both browser plugins start that way.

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
max_results)` ([canonical tools](#one-web-search-canonical-tools)), and `secrets`
([below](#keys-for-a-search-plugin)). The plugins are `MIT OR Apache-2.0`.

The repository is public. lulu fetches it the way `git clone` would.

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
No plugin serves `instant_answer` or `find_similar`.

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
folder, shows its plan and asks, installs it in `~/.lulu/plugins` and checks it.
Its server runs outside the sandbox, so the question names it, and an install
with no terminal needs `--yes --allow-outside-sandbox`. Then start `lulu`. The
model sees the server's tools, named `mcp__lulu-chrome__<tool>`:
`navigate_page`, `take_snapshot`, `click`, `fill`, `take_screenshot` and the
rest. A screenshot comes back as a file path, and the model passes it to
`describe_image`.

A bare name installs the latest release the registry lists, or its default
branch when it lists none. For a release, add `@<version>`:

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
address in `~/.lulu/config.yaml`. It needs an `index.json` at its root
([below](#a-registry-of-your-own)). A project's config cannot set it.

```yaml
capabilities:
  plugins:
    configurations:
      registry: https://github.com/you/your-registry.git
```

### A registry of your own

A registry is a git repository with an `index.json` at its root:

```json
{
  "version": 1,
  "plugins": {
    "lulu-chrome": {
      "description": "Drive the user's Chrome through its MCP server.",
      "repository": "https://github.com/me/plugins.git",
      "subdir": "plugins/lulu-chrome",
      "versions": ["0.1.0", "0.2.0"],
      "hooks": ["before_tool_egress"],
      "language": "typescript"
    }
  }
}
```

`plugins` maps each name to where it is. `repository` defaults to the
registry's own; `subdir` defaults to a folder of the plugin's name in the
registry, or to the root of another repository. Each release in `versions` is
the git tag `<name>/v<version>`; a plugin that lists none is taken from the
default branch. `description`, `hooks` and `language` are what `search` shows.
lulu reads at most 4 MiB and reads strictly: an unknown field, a `subdir` with
`..` or a leading `/`, or a `repository` starting with `-` refuses the whole
index.

A `pins.json` beside it gives the commit of each release
([above](#what-an-install-is-tied-to)):

```json
{
  "version": 1,
  "commits": {
    "lulu-chrome": { "0.2.0": "98b9d7a3c991cdff360b146cdb2f7b0fe23e8f59" }
  }
}
```

### What guards the browser

Both browser plugins ask for [the egress proxy](#the-egress-proxy), so lulu
judges every host the browser connects to, and both are declared
[outside the sandbox](#the-sandbox-your-programs-run-in), because Chrome runs
its own.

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
