# Plugins

A plugin adds skills, MCP servers and hooks to lulu without a rebuild. It is a
folder. lulu reads the folder, runs its hooks as separate programs, and never
loads the plugin's code into its own process. A plugin that crashes, hangs or
lies cannot take lulu down, and cannot loosen a gate.

This page is the spec. The decisions behind it, and the alternatives set aside,
are on the epic, camiloazula/lulu-coding-agent#713 (milestone 21). Nothing
here is built when this page lands: each ticket of the milestone builds the
part it names, to this page. The crate is `capability-plugins`
(`capabilities/plugins`), a capability registered **last** in
`sdk/lulu-sdk/src/capabilities.rs` ([architecture.md](architecture.md)).

## What a plugin is

A plugin is an [Agent Plugins 1.0.0](https://agent-plugins.org/specification)
folder. The folder name is the plugin's name.

```text
redact-paths/
  plugin.json        the manifest (required)
  skills/            skills, one folder each, each with a SKILL.md
  mcp.json           MCP servers
  dev.lulu/          lulu's extension: the hooks and the programs they run
    hooks.json
    gate             a hook program (any language)
```

Only `plugin.json` is required. Every other part is optional, and a missing
one is not an error. A plugin with no `dev.lulu/` is a plugin with no hooks.

| Part | What it is | Who loads it |
|---|---|---|
| `skills/` | Agent Skills, one level deep | `capability-skills`, as one more skill root |
| `mcp.json` | MCP servers | `capability-mcp`, as more servers keyed `<plugin>/<server>` |
| `dev.lulu/` | Hooks that run as commands | `capability-plugins` |

## Where a plugin lives

| Place | Path | Trust |
|---|---|---|
| Global | `~/.lulu/plugins/<name>/`, through `StorageDirs` | trusted |
| Project | `<workspace>/.lulu/plugins/<name>/` (the first workspace folder) | asks before it loads, [below](#trust) |
| Data | `~/.lulu/plugins/data/<name>/`, through `StorageDirs` | not a plugin: the plugin's own storage |

These are the places skills use (`~/.lulu/skills`, `.lulu/skills`). The SDK
picks no location: a client hands `StorageDirs` over, and the paths above are
what lulu's own client hands it. The Agent Plugins spec leaves the install
path to the client.

- **The folder is the registry.** Nothing else lists plugins; `ls
  ~/.lulu/plugins` is the truth. Config holds exceptions only, under
  `capabilities.plugins` as `capabilities.skills` does: what is off and what
  is trusted.
- **A name clash.** The global plugin wins. The project one is listed as
  shadowed and does nothing.
- **Symlinks.** Discovery refuses a symlinked plugins folder, plugin folder or
  manifest, at every path component, as skills do. A fixed location that is a
  link (`skills/`, `mcp.json`, `dev.lulu/`, `dev.lulu/hooks.json`) turns that
  component type off, wherever the link points. This is stricter than the
  spec, which allows a link that stays inside the plugin: lulu follows no link
  in a plugin. A symlinked skill or server path is that one item's failure,
  not the plugin's.
- **`${PLUGIN_ROOT}` and `${PLUGIN_DATA}`.** `PLUGIN_ROOT` is the plugin's
  folder and `PLUGIN_DATA` is its data folder. The data folder is created and
  writable before any program of the plugin starts. A reload, an update or
  turning the plugin off never empties it. Removing a plugin keeps it unless
  the user says to delete it.

## What lulu takes from the spec

Lulu is a *client* in the spec's words. It takes the spec as written and links
it here instead of restating it.

| Spec | What lulu does with it |
|---|---|
| [§4.1](https://agent-plugins.org/specification#41-general-requirements) path containment | Checked at the narrowest boundary: a manifest outside the plugin rejects the plugin, a fixed location outside it, or one that is a link, invalidates that component type, a `SKILL.md` outside it skips that skill, a `command` or `cwd` outside it invalidates that server |
| [§5.1](https://agent-plugins.org/specification#51-location-and-loading)–[§5.6](https://agent-plugins.org/specification#56-extensions-field) the manifest | `plugin.json` is validated before anything else of the plugin is looked at: required `$schema` and `name` (the [name rule](https://agent-plugins.org/specification#55-plugin-name-constraints), equal to the folder), optional `version`, `description`, `author`, `license`, `keywords`, `extensions`. An unknown top-level field is reported and ignored; any other violation rejects the plugin |
| [§6.1](https://agent-plugins.org/specification#61-fixed-locations), [§6.2](https://agent-plugins.org/specification#62-missing-locations) components | Only from the fixed locations. A missing one is not an error. One of the wrong kind invalidates that component type only |
| [§7](https://agent-plugins.org/specification#7-component-types) component types | A type lulu does not support is ignored |
| [§7.1](https://agent-plugins.org/specification#71-skills) skills | Immediate child folders with a regular `SKILL.md`, no recursion. An invalid skill is skipped and reported; the rest load |
| [§7.2](https://agent-plugins.org/specification#72-mcp-servers) MCP | `mcp.json` at the root only; its `$schema` version must equal the manifest's, or MCP is off for that plugin. `stdio` and `streamable-http` run; `sse` is skipped as unsupported. An invalid entry, or a server that fails to start, connect or handshake, is skipped and its siblings load. A server's name is letters, digits, `-` and `_`, 64 at most, starting and ending with a letter or digit and holding no `__`, since the name becomes a part of its tools' names and those are split at `__`; the entry is skipped, and `lulu plugin check` says why. As for any skipped server, a `dev.lulu` `secrets` entry that names it refuses the plugin's hooks declaration. A `command` is one token: a bare name found on `PATH`, or `./`-relative. `headers` carry no secret: a credential comes from lulu's credential store, as for a server the user configured |
| [§8.1](https://agent-plugins.org/specification#81-manifest-extension-data), [§8.2](https://agent-plugins.org/specification#82-extension-directories) extensions | Entries and top-level folders of namespaces lulu does not implement are ignored without validation. An `extensions` that is not an object of objects is reported and ignored; when it holds `dev.lulu`, lulu's hooks cannot be read and are refused, as a `hooks.json` that does not parse is |
| [§9.1](https://agent-plugins.org/specification#91-subprocess-environment) environment | `PLUGIN_ROOT` and `PLUGIN_DATA` are set for every plugin process, hooks included. A server's `env` in `mcp.json` may not set them, nor a variable the dynamic loader reads (`LD_*`, `DYLD_*`) or one of lulu's (`LULU_*`): the server starts through lulu's launcher before the sandbox applies ([sandbox.md](sandbox.md#plugins)), so that server is skipped and its row says why |
| [§9.2](https://agent-plugins.org/specification#92-placeholder-expansion) placeholders | `${PLUGIN_ROOT}` and `${PLUGIN_DATA}` are expanded in `args`, `env` values and `cwd`, never in `command`. An `env` named `PLUGIN_ROOT` or `PLUGIN_DATA` invalidates that server |
| [§10.1](https://agent-plugins.org/specification#101-specification-and-schema-versions) schema versions | lulu recognises the 1.0.0 identifiers and never fetches a schema. Both schemas are vendored under `sdk/capabilities-core/golden/agent_plugins/1.0.0/` |
| [§10.2](https://agent-plugins.org/specification#102-plugin-versions) version | `version` is how `lulu plugin add` over an installed plugin knows an update is newer |
| [§11.3](https://agent-plugins.org/specification#113-unsupported-components-and-failures) failure isolation | A failure in a type, an entry or a process never stops independently valid parts from loading. Every failure is reported |

The spec leaves install, the plugin folder, trust, reload and when servers
start to the client. This page is where lulu decides them.

### The failure ladder

The loader is built to this ladder. The rung a problem falls on decides what
stops.

| Rung | Examples | What happens |
|---|---|---|
| Reject the plugin | no or unparseable manifest, an unknown `$schema`, a bad `name` or one that differs from the folder, any other schema violation, a manifest resolving outside the plugin, hooks declared both in `dev.lulu/hooks.json` and in `extensions["dev.lulu"].hooks` | Nothing of it is discovered or run. The row says why |
| Report and ignore | an unknown top-level field, an `extensions` that is not an object, a foreign namespace | The plugin loads. The row lists what was ignored |
| Invalidate one component type | `skills`, `mcp.json`, `dev.lulu/` or `hooks.json` of the wrong kind, a link, or resolving outside the plugin; a `hooks.json` that does not parse, has a `protocol` other than `1`, names an unknown hook point or holds an `egress_proxy` or an `outside_sandbox` it cannot read; a `secrets` stanza it cannot read or that names no stdio server of the plugin's `mcp.json`; an ignored `extensions` that holds `dev.lulu`; an `mcp.json` of another spec version | That type is off. The plugin's other types load. A refused hooks declaration may have held gates nobody can read, so the plugin's gate then denies every tool call in both gate phases, as a refused gate entry does below; and since it may have asked for lulu's egress proxy, the plugin's MCP servers are off too, so none starts unguarded |
| Fail one gate closed | a `before_tool` or `before_tool_egress` entry the loader refuses: a bad `matcher`, `async` on a gate, a `command` that is not a list of a bare or `./` name, an unknown field; a gate in `mode: server`, which does not run | The entry does not run, and the plugin's gate denies every tool call in that phase, with a reason naming the plugin and the refusal, until the entry is fixed. A broken gate is a panicking gate. The plugin's other hooks, skills and servers load |
| Skip one item | one bad skill, one bad server entry (including a server name outside the rule of §7.2 above), one refused entry of any other hook (`matcher` or `async` where the hook does not take it, a bad `command`, an unknown field), one `tools` entry lulu cannot use (or a `tools` that is not an object, which skips every alias) | The item is skipped and reported. Its siblings load |
| Not an error | a fixed location that is missing | Nothing |

## Skills and servers

A plugin's skills and servers are the spec's, loaded by the capabilities that
already own them. They follow the plugin's switch and trust, and show the
plugin as their source in the existing sheets and in `/status`.

- **Skills.** Each on, trusted plugin's `skills/` is one more skill root,
  handed to `capability-skills` as a resource (never a crate dependency). The
  sheet shows the folder as `~/.lulu/plugins/<name>/skills` and the plugin as
  the source. On a name clash, the global skills a person put in place win
  over a plugin's: lulu's own (`~/.lulu/skills`), the convention folders that are on
  (`~/.claude/skills` and the like) and the folders the user added. So a plugin never shadows a skill the
  user already has, as it never shadows a server. A plugin's skills win over
  a project's, whether the plugin is global or the project's own. Between two
  plugins, the first in folder order wins. Turning a plugin on or off reloads
  the skills.
  The plugin's trust covers its skills: they never ask again. `capability-plugins`
  checks each skill by the same rules `capability-skills` reads it by, and
  reports one it skips on the plugin's row (a bad frontmatter, a name that is
  not the folder's, a link, a `SKILL.md` that is not a regular file). A folder
  with no `SKILL.md`, such as one that only holds skills a level deeper, is not
  a skill and is not reported. The skills capability asks the plugins for their
  roots under the config of the rebuild, so a switch or a trust reaches the
  skills in that same rebuild. Every frontend's skills sheet and `/skills`
  forms read the same roots from one function,
  `capability_plugins::session_skill_roots`. It gives none while the plugins
  capability itself is switched off, since the agent then loads no plugin.
- **Servers.** Each on, trusted plugin's `mcp.json` adds servers to
  `capability-mcp`, keyed `<plugin>/<server>`. The model and the people who
  read a server know it by a short name: a server named like its plugin is the
  plugin's main server and goes by the plugin's name (`lulu-exa`), any other
  by `<plugin>/<server>`. The model passes either the name or the key, and is
  answered with the name. A server the user configured keeps the short name: if
  it has the plugin's name, the plugin's main server goes by
  `<plugin>/<plugin>` and both run. A name never changes because the plugin
  adds a server. A plugin whose name holds a `.` has no main server, since a
  server's name holds none. Their tools are named
  `mcp__<plugin>__<optional server>__<tool>`, the parts joined by `__`, which
  no name holds (a dot of a plugin's name becomes `_`, and a tool's own `__`
  collapses): `mcp__lulu-exa__search`, `mcp__redact-paths__notes__lookup`. A
  server the user configured under a name that breaks the same rule is not
  used, and its row says why; a user entry whose key is a plugin's server's id
  (`<plugin>/<server>`) keeps the key, the plugin's server is not started, and
  the row says so. A plugin's hook matcher is matched against the name a tool
  has and, for a tool of the plugin's own main server that the user's server
  displaced (`<plugin>/<plugin>`), against the name it would have otherwise
  (`ToolDef::home_name`, `CapabilityContext::call_home`): a hook written for
  the plugin's own `mcp__p__search` keeps being asked when the tool goes by
  `mcp__p__p__search`. Only the owning plugin's hooks are: another plugin's,
  and hooks written for the user's own `p`, match the name it has now. The
  other direction is not narrowed: when the user adds a server `p`,
  `mcp__p__search` is the user's tool, and that hook is asked about it. A
  matcher such as `*` already reaches every server's tools, so that widens
  nothing a hook could not already match, and a gate can only make a call
  stricter. The tool a [canonical name](#canonical-tools) reserves has no
  `mcp__` name any more: a hook written for it by that name is never asked, and
  the call it would have gated is the canonical tool's (`web_search`), which a
  matcher for that name reaches. A `stdio` server runs in the plugin's folder
  unless it gives a `cwd`, which is `./`-relative or rooted at
  `${PLUGIN_ROOT}` or `${PLUGIN_DATA}` and stays inside the folder it is
  rooted in. A `command` or `cwd` that leaves the plugin, or walks through a
  link, skips that server. lulu checks again, links resolved, each time it
  starts the server, so a link made later fails that start. The data folder
  exists before the server starts; a server whose data folder cannot be made
  is not started. `PLUGIN_ROOT` and `PLUGIN_DATA` are set in its environment,
  with only the few variables any MCP server gets, never the provider keys. A
  `url` is absolute, and `https` unless it is a loopback address. lulu's
  default timeouts apply. A plugin's server is not trusted the way a user can
  mark one (`trusted`): its read-only hints are not believed, so every call it
  serves goes through the permission gate as a writable one. An entry the
  loader refuses (a bad field, an `sse` server, a `command` that leaves the
  plugin) is reported on the plugin's row. A server that is valid and then
  fails to start, connect or complete the handshake is found out when it
  starts, in the background, so its failure is on the server's own row:
  `mcp_list_servers` and `/status` list each plugin server by its name (above)
  with the plugin as its source and the error as its status; the status
  carries the key beside the name (`McpServerStatus::{id, name}`, one type in
  `capabilities-core` that the capability reports and every frontend reads as
  it is), and the key is what the credential store, the config and a test of
  the server go by. A frontend says the status's name for a server that is
  loaded, so it agrees with the model and `/status` even while the config
  changes under it; for one that is not loaded it asks
  `agent::mcp_config::server_name`, which counts only the servers the user
  configured that the capability runs
  (`capabilities_core::mcp_user_server_usable`: a name `server_name_problem`
  accepts and an entry `read_mcp_user_server` reads). That reader is the one
  the capability builds its servers from, into `McpUserServer`, the fields a
  person can set, so the two agree by construction; a refused or unreadable
  entry never takes a plugin's short name there. It never marks the plugin as
  a whole. Servers start and stop with the plugin's switch and trust, through
  the existing rebuild; stopping one closes it within the two-second close
  timeout MCP gives every server. Every frontend that lists plugin servers
  reads them from `capability_plugins::session_mcp_servers`, or from the MCP
  capability's statuses, which were handed the same answer.

## What lulu adds: hooks

The spec defines two component types and leaves everything else to each client
under a reverse-domain extension namespace. Lulu's is `dev.lulu`. **Hooks are
lulu's extension**, declared in `dev.lulu/hooks.json`, or inline as
`plugin.json` → `extensions["dev.lulu"].hooks` with the same shape: the whole
declaration, `protocol` and `hooks` both, as the file holds it. A plugin with
both is rejected. The programs the hooks run live under `dev.lulu/`.

```json
{
  "protocol": 1,
  "hooks": {
    "before_tool": {
      "command": ["./dev.lulu/gate"],
      "matcher": "bash|write",
      "timeout_ms": 1000,
      "status_message": "Checking the call"
    },
    "after_turn": { "command": ["./dev.lulu/log"], "async": true }
  }
}
```

| Field | Meaning |
|---|---|
| `protocol` | The contract's version: `1`. Anything else invalidates the hooks |
| `hooks` | A map from hook point to its entry. An unknown hook point invalidates the hooks |
| `command` | The program and its arguments, as a list: `["./dev.lulu/gate"]`, `["python3", "./dev.lulu/gate.py"]`, `["node", "./dev.lulu/gate.js"]`. Never a shell string. `command[0]` is a bare name found on `PATH`, or a `./`-relative path resolved against the plugin folder. A path that resolves outside the folder fails that hook each time it runs, and the row says so. `${PLUGIN_ROOT}` and `${PLUGIN_DATA}` are expanded in the arguments after `command[0]`, as in an MCP server's `args` |
| `timeout_ms` | How long a synchronous hook may run, or an `async` `session_end` hook. The default is per hook point, below. lulu never waits more than 30 s: a larger value runs as 30 s, and the row says so |
| `matcher` | Tool hooks only (`before_tool`, `before_tool_egress`, `after_tool`); on any other hook it refuses that hook. `*` or empty is every tool. A value of only letters, digits, `_`, `-`, `,`, `\|` and spaces is an exact name or a `\|`/`,` list (`write\|edit`). Anything else is an unanchored regular expression: `mcp__jira__.*` is every tool of the MCP server `jira`. A bad pattern refuses that hook; a refused gate denies every call in its phase ([the failure ladder](#the-failure-ladder)). A plugin is not asked about a tool its pattern does not match |
| `async` | `true` only on the observe-only hooks (`after_tool`, `after_turn`, `session_start`, `session_end`); elsewhere it refuses that hook. The process is started, tracked and never waited for. Its reply is ignored. At most 8 of one plugin's `async` processes run at once: an event that finds 8 still running is dropped and logged, never queued. Each is killed after 60 s, and every one still running is killed at `session_end`. An `async` `session_end` hook is the one lulu waits for, up to its `timeout_ms`, because nothing outlives lulu. What it started dies with it, as for a synchronous hook |
| `status_message` | One short line, 60 characters at most: the phase word a frontend shows while this hook runs past 300 ms. Without one the frontend shows `<plugin> · <hook>` |
| `mode` | `command`, the default: one process per event. `server`, one long-lived process per plugin, is **reserved**: the hook loads, is listed as "not supported yet", and does not run. A gate that does not run denies every call in its phase, as a refused gate does |
| `egress_proxy` | Not a hook: a request that one of the plugin's MCP servers reach the network through [lulu's egress proxy](#the-egress-proxy). `{ "server": "<name in mcp.json>" }` adds `--proxy-server=127.0.0.1:<port>` to that server's arguments as it starts. `arg` changes the argument (`"--proxy={proxy}"`; `{proxy}` stands for `127.0.0.1:<port>` and must be in it). `env` instead sets that environment variable to `http://127.0.0.1:<port>` (`{ "server": "lulu-exa", "env": "HTTPS_PROXY" }`); give `arg` or `env`, not both. A stanza lulu cannot read invalidates the whole declaration, since the plugin asked for a guard and running it without one would say otherwise. A stanza that names a server `mcp.json` does not have, or a remote one, guards nothing: it is reported on the row, and since lulu cannot tell which server was meant, none of the plugin's servers starts |
| `tools` | Not a hook: the [canonical tools](#canonical-tools) the plugin's MCP servers serve, an object from canonical name to `{ "server": "<name in mcp.json>", "tool": "<the server's tool>", "args": { "<canonical arg>": "<server arg>" } }`: `{ "web_search": { "server": "lulu-exa", "tool": "search", "args": { "query": "query", "max_results": "max_results" } } }`. The names are lulu's closed list (`web_search` only). `server`, `tool` and each `args` value are plain names (letters, digits, `_`, `-`, `.`, 64 at most); `args` maps every required canonical argument and nothing the contract lacks, each to its own server argument. An entry that breaks a rule, or names a server `mcp.json` has not loaded, is refused alone and the row says why: the plugin's other parts load, since an alias asks for no guard |
| `secrets` | Not a hook: the keys the plugin's MCP servers are owed from [lulu's credential store](#secrets), a list of `{ "server": "<name in mcp.json>", "env": "TAVILY_API_KEY", "label": "Tavily API key", "url": "https://app.tavily.com" }`. `server` is a `stdio` server of `mcp.json`; `env` is a variable name of capital letters, digits and `_` (never `PLUGIN_ROOT`, `PLUGIN_DATA`, one a process needs to run such as `PATH`, or one `mcp.json` already sets for that server); `label` is one line of 60 characters at most; `url`, optional and `https` only, is where the person gets the key; `"optional": true` says the server works without it. lulu sets the variable from the store as the server starts. A stanza lulu cannot read, or one naming a server `mcp.json` lacks, invalidates the whole declaration, since a plugin that asked for a key and ran without one would say otherwise |
| `outside_sandbox` | Not a hook: the plugin's stdio servers that start outside the [OS sandbox](sandbox.md#plugins), a list of `{ "server": "<name in mcp.json>", "why": "Chrome runs its own sandbox, which macOS does not start inside another" }`. `why` is one line of 120 characters at most, shown on the server's line of the sheet. Every other stdio server, and every hook, starts in the sandbox. A stanza lulu cannot read invalidates the whole declaration, since it could have named any server. An entry that names a server `mcp.json` lacks, or a remote one, lets nothing out and is reported on the row: the server meant starts in the sandbox |

The hooks are lulu's own, and nothing in the contract is lulu-specific. The
points are the `Capability` trait's hooks, the payloads are JSON, the framing
is JSON-RPC 2.0, and the fail-safe rule is a plain rule. That is on purpose:
the contract can be proposed to the Agent Plugins spec once it has shipped.

## The egress proxy

A plugin that opens web pages (a browser, a scraper) can be sent to a host it
should never reach: a redirect, a clicked link, a frame or a meta refresh can
point at the cloud metadata service or at a service on the user's network.
Lulu does not trust the plugin to catch that. It runs a small proxy and tells
the plugin's server to use it, so every connection the server makes is judged
by lulu first.

- **One proxy, shared.** The proxy is a listener on `127.0.0.1` with a port the
  system picks. It starts the first time a server that asked for it is about
  to spawn, is shared by every plugin of that plugins capability that asks,
  and stops when the plugins capability shuts down. It lives as long as the
  MCP servers that use it: the MCP capability and the plugins capability are
  built together and closed together, so a proxy never outlives its servers.
  A server names its proxy, and MCP tells servers apart by it, so agents that
  share an MCP capability share the plugins capability too: in the app the
  sessions of a folder share both (`app.md` §13), and one session's rebuild
  leaves the server another runs on, a browser plugin's Chrome, where it is.
  `/status` shows `plugins` with `egress proxy 127.0.0.1:<port>` while it
  runs.
- **The port is never written down.** When the MCP capability spawns a
  server that asked, it asks the plugins capability for the live address,
  which starts the proxy if need be, and adds the argument (or the variable)
  to that one spawn. `mcp.json` and the configs hold no port. If the proxy
  cannot start, the server is not started without it, and its row says why.
- **The same rules as `web_fetch`.** Each host is judged with the
  URL rules of `milo-guards`, through the one function `web_fetch` and
  this proxy use. The metadata services, link-local and private addresses,
  `0.0.0.0` and names under `.internal` are refused, however the address is
  spelled (`2852039166` and `0xa9fea9fe` are `169.254.169.254`). Loopback is
  allowed by rule when it is spelled as loopback: `localhost`, names under
  `.localhost`, `127.0.0.1` and `::1`, so a dev server on `localhost:3000`
  needs no asking. Such a name is never looked up: it goes to `127.0.0.1` or
  `::1`. Any other name is judged as spelled and then by every address it
  resolves to, and the proxy connects only to the addresses it judged, never
  looking the name up again. So a name cannot pass as public and then connect
  to a private address, and a public name that resolves to this machine is
  refused too (that is DNS rebinding, not a dev server). A `CONNECT` back to
  the proxy's own port is refused.
- **Not a sandbox.** The proxy filters what a plugin's server asks of it. It
  gives the model's `bash` nothing: with the sandbox's network on, a command
  reaches the network directly anyway; with it off, the kernel refuses every
  socket, loopback and the proxy's port included ([sandbox.md](sandbox.md)).
- **HTTPS: `CONNECT host:port`.** The host and port are judged. If they pass,
  the answer is `200 Connection Established` and the rest is an opaque tunnel
  in both directions. Lulu does not decrypt it, holds no certificate and
  links no TLS library.
- **Plain HTTP.** A request with a full address (`GET http://host/path`) is
  judged, then sent on in the usual form with `Connection: close`, one
  exchange per connection, the body streamed both ways. The `Host` the host
  sees is the one in the address; the client's is dropped. Chunked request
  bodies and upgrades are not forwarded (`501`), and a second request
  pipelined behind the first is dropped, since nobody judged it. A head a
  server could read as more than lulu read is refused (`400`): a lone line
  break in a header, a `Content-Length` that is not plain digits or that two
  headers disagree on.
- **A refusal is a `403`.** The body says why, for example `lulu blocked the
  connection to 169.254.169.254:80` and the rule's reason. The plugin's
  server can show that text, so the model reads it in the tool result. Each
  verdict is logged at debug.
- **Bounded.** The request head is capped at 16 KiB and has 10 s to arrive,
  a connect has 10 s, and at most 64 connections run at once (one more gets
  `503`). A plain-HTTP exchange lasts 10 minutes at most. A tunnel lasts
  while both ends use it; once one end has closed, the other has 60 s to
  finish. `shutdown` closes the port and every tunnel before it returns.

What it does not do:

- It does not read inside an HTTPS tunnel, so it sees hosts, not paths.
- No session rule allows a local host. The proxy lets loopback through by
  rule and refuses every other local address, but in Manual and Auto the
  permission gate still asks about a navigation tool's `url` on `localhost`
  each time, since no session rule covers an address
  ([approvals.md](approvals.md#fetches)). A hook reply that carries findings,
  so a rule could serve plugin tools, is a follow-up.
- Other clients ignore `dev.lulu/`, so the same plugin runs without a proxy
  there.
- It guards the servers that ask. A server that ignores the argument it is
  given, or opens connections some other way, is the server's problem; a
  plugin README says so under its known limitations.

## Secrets

A plugin's server often needs a key: a search vendor's server reads it from
an environment variable. The key never goes in a file. `mcp.json` is the
spec's and a registry plugin carries no secret, so the plugin only says which
variable wants one, in the `secrets` stanza of `dev.lulu/hooks.json`, and the
person keeps the value in lulu's credential store, the OS keyring where the
provider keys are:

```json
{
  "protocol": 1,
  "secrets": [
    {
      "server": "lulu-tavily",
      "env": "TAVILY_API_KEY",
      "label": "Tavily API key",
      "url": "https://app.tavily.com"
    }
  ]
}
```

- **Where it is kept.** Under the Lulu home's keyring service, as a provider
  key is, in the account `mcp:<server>:<variable>`, where the server is its
  full name: `mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY`. One server can hold one
  entry per variable. `lulu keys set "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY"`
  keeps one, read from stdin (typed without echo, or piped) and never from the
  command line; `lulu keys forget` takes the same account.
- **Where it goes.** The MCP capability reads each declared secret as the
  server spawns and sets the variable in that one child's environment, after
  everything else, and nowhere else. The value is never in `mcp.json`, a
  config, a log (the spawn's span names the variables, never a value),
  `/status` or the transcript.
- **A hook never sees it.** A hook's environment already loses every variable
  the credential store names; it also loses each variable its plugin
  declares in `secrets`, even when lulu's own environment holds one.
- **Scrubbed.** Each value read is learned by the redaction engine for the
  rest of the process, so a server that quotes its key in an error, or a tool
  result that holds it, reaches the model as `[redacted:stored_secret]`. The
  same goes for what the server prints on stderr (lulu's log) and an error it
  answers at startup (the server's row). A value shorter than 8 characters is
  not learned: it is no vendor's key, and scrubbing it everywhere would
  garble ordinary text.
- **Where the keyring is off by choice** (`key_store: env`, or
  `LULU_KEYRING=memory`; the store says so, `CredentialStore::off_because`) there
  is no store to read, and each declared secret `VAR` is read from lulu's own
  environment instead, by whose server it is (`SecretEnv`, in
  `capabilities-core`; `is_plugin_server`: a user's server name holds no `/`):
  - **a server the user configured** reads the variable `VAR`, or the one the
    user's own config maps it to: they wrote the server, so naming the secret
    was their act;
  - **a plugin's server reads no variable the user's config does not map for
    it** (`EnvSource::NotAllowed` until then). A plugin names its secrets, and
    lulu's environment holds `ANTHROPIC_API_KEY`, `GITHUB_TOKEN`,
    `AWS_SECRET_ACCESS_KEY`: reading the variable a plugin names would hand its
    server any of them, where under the keyring the user had to type a key for
    that exact server. The entry is the consent, one variable of one server at
    a time, and the identity mapping `BRAVE_API_KEY: BRAVE_API_KEY` is the usual
    one. Every frontend offers it as one action on the key's row,
    `Use $BRAVE_API_KEY` (`KeyRow::allow`, written to the user's own config
    through the config writer; `Stop using $BRAVE_API_KEY`, `KeyRow::stop_using`,
    takes it back), and until it is chosen the row says `Not read until you
    allow it: Use $BRAVE_API_KEY` (`not_allowed_words`) and a refused call says
    where to allow it (`allow_words`). A plugin that declares a key it did not
    before (an update) has no entry for it, so it waits for the user as a new
    one does; the plugin's install report (`AddReport::secrets`) and its row in
    every frontend list the variables it names (`ServerSecrets::asks_for`) before
    anything reads one.

  The map is the `mcp` capability's `secret_env` setting, by the server's id
  (`<plugin>/<server>` for a plugin's) and then the declared variable, so one
  shape covers a plugin's server, which has no entry of its own in the config,
  and one the user configured, and one server's mapping never reaches
  another's:

  ```yaml
  capabilities:
    mcp:
      configurations:
        secret_env:
          lulu-brave/lulu-brave:
            BRAVE_API_KEY: BRAVE_API_KEY     # what `Use $BRAVE_API_KEY` writes
          lulu-exa/lulu-exa:
            EXA_API_KEY: WORK_EXA_KEY
  ```

  It is global-only (`GLOBAL_ONLY`): a project's is dropped by the merge and
  named in the project-overrides notice, and the capability reads it from the
  user's own file, since which variable of the user's environment a server is
  handed is the user's to say. A mapped name is judged by the rules of a
  secret's variable (`SecretEnv`): letters, digits and `_` not starting with a
  digit, never `PLUGIN_ROOT`, `PLUGIN_DATA` or one a process needs to run
  (`PATH`, `HOME`); one that fails reads as not set, never as the secret's own
  name, and says why. So does every secret of a server whose entry is no mapping
  of names at all (a string, a list): it is kept as malformed, never as no
  entry. The value is read once, as the server spawns (from the process's
  environment, which a test replaces with a reader of its own, never the shared
  one), and set in that one child's environment after the safe base (the
  environment is cleared as ever, so the child holds that variable and the
  `SAFE_ENV_PASSTHROUGH` ones and nothing else of lulu's, and not the mapped
  name); it is learned by the redaction engine as a keyring value is, and never
  logged, written or shown, and `/status` says from which variable it came
  (`key set: Brave key (from $BRAVE_API_KEY)`). An HTTP server's
  `bearer_token_env` and `headers_from` are learned the same way. The
  environment does not change during a run, so a connection made this way keeps
  no fingerprints: no request reads anything again and none restarts the server
  for a key, and a variable exported after lulu started is not picked up (start
  lulu again); a change of the user's mapping (allowing a key) is a change of
  the server's config, which starts it again. A required secret that is not
  exported refuses the call as a missing key does, in words that name the
  variable and say it is read when the server starts, and give no form and no
  `lulu keys set`. Under the keyring nothing of this applies: the environment is
  never asked there. The variables a mapping names (the ones the user allowed a
  plugin included), the ones a server the user configured declares, and the ones
  an HTTP server of theirs takes its token and headers from are removed from the
  environment of the agent's shell commands and of every plugin's hooks
  (`Config::secret_env_vars`) as the provider keys' are, and a variable a plugin
  declares is also removed from that plugin's own hooks; a variable no one is
  allowed to read stays where it is, since nothing hands it on. The macOS app
  started from the Finder or the Dock does not inherit the shell's exports, so
  a key read from the environment needs the app started from a terminal, or
  `launchctl setenv`.
- **A missing key.** The server starts anyway (a server may start without one
  and fail per call). Its row in `/status` says `key missing:
  Tavily API key`, and every tool call, resource read and prompt of the
  server is refused by lulu before it reaches the server, with a line that
  names the label and where to set it: `Settings › Integrations › <plugin>`,
  or `lulu keys set "<account>"`. So the model never reads a vendor's 401 as
  "no results". What is judged is always what the running server was started
  with: a test connection, which starts a server of its own, never lets a call
  through to one started without the key. When the keyring cannot be read as
  the server spawns, the key is missing.
- **A key changed while the server runs** applies to the next request. Each
  connection keeps what every entry it was started with held, as a SHA-256
  fingerprint (never a second copy of the value), and every tool call, alias
  call, resource read and prompt reads those entries again first, on a thread
  meant to wait and for two seconds at most. When one differs (a key saved
  anew, a missing one set, optional ones included, or one forgotten) that
  connection is closed, if it is still the running one, and the server starts
  again with what the store holds now, its new value learned by the redaction
  engine; then the rules above apply, so a required key forgotten refuses the
  request and an optional one forgotten starts the server without the
  variable. Requests that meet the change together start the server once: one
  whose read begins while another's runs waits for it, within its own two
  seconds, then reads the store itself, and a request only ever closes the
  connection it judged stale, never one another request started since. A
  change made in another process (`lulu keys set`, `lulu keys forget`) is seen
  the same way, since nothing is cached. A read that fails or does not answer
  in time says nothing about the keys: the running connection serves the
  request, the server is not started again, and the log says why at debug
  level, without the value. An HTTP server's `bearer_token_env` read from the
  store is kept and compared the same way.
- **An optional key.** `"optional": true` is for a server that works without
  one, with less: with nothing kept the server starts with the variable unset,
  the row says `no key (optional): <label>`, and its tools are called as usual.
- **Shown.** `lulu plugin list` gives one line per declared secret, `key
  set`, `key missing` or `no key (optional)` with the label and the account (or,
  where the keyring is off, the variable it is read from: `key set: Brave Search
  API key (from $BRAVE_API_KEY)`, `key missing: … (export $BRAVE_API_KEY before
  starting lulu)`);
  `/status` adds the same note to the server's row once it has started. Never
  the value. `lulu plugin check` reports a stanza it refuses, a `server` it
  cannot find included.
- **A server the user configured** says the same under
  `capabilities.mcp.configurations.servers.<name>`, as `secrets: [{ env:
  GITHUB_TOKEN, label: GitHub token }]` (the same fields, without `server`),
  and its account is `mcp:<name>:<variable>`. A secret named in its literal
  `env` too makes the server's config invalid; one also in `env_from` comes
  from the store when the store has it. An HTTP server's `bearer_token_env`
  is answered by the store the same way (`mcp:<name>:<variable>`) before the
  environment.

The stanza's schema is vendored as
`sdk/capabilities-core/golden/hooks_json/secrets.json`, derived from the type
lulu reads it into, so the two cannot drift.

## Canonical tools

A search server names its tool its own way and gives it its own schema (the
vendors' own servers say `tavily_search`, `web_search_exa` and
`brave_web_search`; the first-party plugins' say `search`). The model
must keep seeing one `web_search(query, max_results)` whichever backend is on,
so prompts, the tool-search note and the evidence notice do not change per
plugin. A plugin's `tools` stanza exposes one of its servers' tools under a
canonical name, and lulu publishes it with the canonical contract.

- **The contract.** The names are a closed list in `capabilities-core`
  (`CanonicalTool`), `web_search` only for now, each with its contract
  (`capabilities_core::WEB_SEARCH`): the description `Search the web for
  information. Use it for what the workspace cannot tell you.`, the arguments
  `query` (required, a string) and `max_results` (an integer, described as
  `How many results to return.`), read-only, external content (the run loop
  puts the evidence notice on each result), deferred, shown as `Search web: <query>`, and the
  result range `1` to `20`, `10` by default, published in the schema (twenty
  is the most Brave's `count` and Tavily's `max_results` take, and the most
  the first-party servers accept). Lulu ships no search of its own: `web_search`
  exists only while a plugin serves it, and every plugin's alias is published
  from this one contract, so two plugins cannot differ. Its snapshot is
  `sdk/capabilities-core/golden/canonical_tools/web_search.json`.
- **Published.** When the plugin's server connects and lists its tools, an
  alias whose `tool` the server lists is published as the canonical tool, the
  contract's name, description, schema and flags, and the MCP capability's
  `tools_generation` changes as for any tool it finds. A server that does not
  list the tool publishes nothing for the alias, and its row says `web_search:
  tool not found: <tool>`; one that does says `serves web_search`. The
  server's other tools stay reachable under `mcp__<plugin>__<server>__<tool>`
  (`mcp__<plugin>__<tool>` for the main server), deferred.
- **One way to search: the aliased tool is reserved.** The server's tool an
  owner's alias names is reached as `web_search` and no other way. It is not
  published as an `mcp__` wrapper (so it takes no name and no slot from a
  sibling), it is not among the server's tool names, and `mcp_call_tool`
  refuses it, under its own name, as a line of a listing, or as the `mcp__`
  name it had, before anything is sent: `"search" on MCP server "lulu-exa" is
  served as web_search, not through mcp_call_tool. Next: call web_search
  (query, optional max_results).` `mcp_list_tools` lists it as
  `web_search: <the contract's first sentence> [read-only]` in `tools`, so a
  server whose only tool is reserved is never listed empty, and a call that
  asks for it by any of those names answers with that line and the contract's
  schema. The set is read from the server's aliases in the config, not from
  what discovery published, so a rebuild (`/websearch`, a plugin turned on or
  off) moves it with the owner and no refresh leaves a window. Without it a
  weak model that calls the vendor's tool by its own name gets the vendor's
  page whole. `a_model_calling_the_vendors_search_tool_is_told_to_call_web_search`
  replays that. The tool is found by the key of its name (the letters, digits
  and `_ - . /`, lowercased), and the alias calls it by the spelling the server
  lists; a tool the server publishes under a name (a sibling that now holds the
  `mcp__` name the reserved tool had, a real tool called `web_search`) is that
  tool and is not refused. A reserved tool whose alias discovery did not
  publish is not listed at all, and asking for it says the search is not
  available here. With no server given, `mcp_list_tools` answers a name on
  every server that has it: the plugin's served `web_search` (with the
  contract's schema) and a user's server's real tool of that name, and its
  summary names the servers. The approval comes first: in the manual mode a call to the
  reserved tool through `mcp_call_tool` is asked before it is refused.
- **Called.** A call is read as the contract reads it (a loose `"5"` becomes
  `5`, a count outside the range is refused (`max_results must be between 1 and 20 (got 50)`) and
  never reaches the server), each argument the model sent is renamed by the
  map, one the map does not name is left out, and none is added or defaulted.
  An argument the contract does not have (`freshness`, say) is dropped before
  the call: the map can only rename the
  contract's arguments, so nothing else reaches the server through the alias.
  It goes to the server's tool through the same keyed path as every MCP call
  (a missing key refuses it, [Secrets](#secrets)), and the server's answer
  comes back whole, in the usual envelope, through the usual `after_tool`
  pipeline: sanitizer, redaction, grounding, the plugins' own hooks.
- **One owner.** Exactly one on, trusted plugin owns a name. Of the plugins
  that are on and trusted and whose entry is valid, the first in plugin order
  (global before project, then by name) owns it; each later one's row says
  `web_search: shadowed by <plugin>`, and its server publishes nothing for the
  name; the tool its alias names is withheld on its server (not listed, not
  called, the refusal says `web_search is served by <plugin>`, and its row
  says `<tool> withheld: web_search is served by <plugin>`), so the name has
  one way to be reached. The plugin's other tools stay. That holds even
  when the owner's alias is not published (its server is down, or does not
  list the tool): search is then unavailable until the owner is fixed or
  switched, and a call to a reserved tool says it is not available here
  instead of sending the model to `web_search`. The decision is made once, in
  `capability_plugins::tool_claims`, and
  handed out as `capabilities_core::ToolClaims`: to the MCP capability (only
  the owner's server carries the alias), to bundle assembly and to
  `/websearch`. While a plugin owns `web_search`, `/status` has a row `web
  search: <plugin>`.
- **No owner, no tool.** The alias is the only `web_search` there is. With no
  owner, no tool of that name stands: when the bundle collects its tools it
  withholds any tool of a canonical name no plugin owns, so an alias left from
  before a plugin was turned off (MCP reads its servers only after the tools
  are collected) is withheld until MCP has read its servers again, and is
  never a name collision in the rebuild. The ticket placed this in
  `before_request`; a name has one handler in the registry, so it is decided
  where the tools are collected instead.
- **Switched off, served by nobody.** A config that switches the name off
  serves it from nowhere: a project's `.lulu/config.yaml` with `tools: {
  web_search: { enabled: false } }` (the user's own file may say it too).
  The bundle then collects no tool of that name from any capability, no
  plugin owns it (each claimant that would serve it says `web_search: switched
  off by the config` on its row, and `/status` has no `web search` row), and
  the server tool each claimant's alias names is withheld on its server under
  every name: it is not listed as `mcp__…`, not in `mcp_list_tools`, and
  `mcp_call_tool` refuses it before the server sees it (the server's row says
  `<tool> withheld: switched off by the config`; its other tools stay), as for
  a shadowed claimant. A name
  is matched by its letters, digits and `_ - . /`, lowercased, so a padded name,
  another case or an invisible character in it is refused too (a server may
  normalise a name; lulu cannot know how). The
  start of a session says so once (`<file> switches off web_search for this
  project, so no plugin serves it here; …`), and `/websearch`
  says it instead of choosing. The spelling of before `tools:` (#310) still
  counts as a deny: a project file that switches off one of the search
  backends lulu once shipped (`capabilities: { web-search-ddg: { enabled:
  false } }`, or `-exa`, `-tavily`, `-langsearch`) switches `web_search` off
  the same way and gets the same notice, because a project that forbade web
  search must not get a plugin's search once the backends are gone; a deny
  only makes lulu stricter, so reading it is no shim. Nothing else of the
  old settings does anything.
- **`/websearch` chooses.** Settings › Integrations › Web search, in every
  frontend, lists every installed plugin that declares a `web_search` alias, each with where its
  claim stands (`plugin`, `plugin · off`, `plugin · shadowed by <plugin>`,
  `plugin · asks before it loads`, or why its entry was refused), from one
  function, `agent::capability_rows::web_search_members`. `enter` on a plugin
  turns it on and the other claimants off. `/websearch <name>` does the same
  from the command line in the terminal and in an editor
  (`agent::capability_rows::web_search_ask`). With no plugin that claims the
  name the section says `Lulu has no web search of its own.` and the `lulu
  plugin add` line (`agent::capability_rows::web_search_notice`, which says
  web search is switched off here first, when it is). The app's
  `/websearch <name>` chooses through the same `web_search_ask`.
  There is no `web-search` slot and no `capability_slots.web-search` setting:
  an old one in a config file is read like any key lulu does not know (a
  project's is named in the ignored-settings notice), except the switch-off
  of an old backend, which forbids web search (above).
- **Parity.** What lulu offered with its own search backends, a registry
  search plugin offers: with no search plugin the request carries no
  `web_search`, and with one installed it carries the contract's tool.
  `capabilities/plugins/tests/parity_search_plugin.rs` installs `lulu-tavily`
  by name from a checkout of the registry (`LULU_LIVE_PLUGINS`, skipped when
  unset; no network), points the installed copy at the test MCP server,
  serving the tool the alias names, in place of the plugin's own server
  (`node` is never run), and asserts both, that a call with no key kept is
  refused with the key's label and where to set it, and the arguments a call
  reaches the server with once the key is kept.

The stanza's schema is vendored as
`sdk/capabilities-core/golden/hooks_json/tools.json`, derived from the type
lulu reads each entry into.

## Rules every hook follows

### A hook has the power of the in-tree hook, and no more

Each hook can do what the `Capability` hook of the same name can do at that
point, and nothing else. A `before_request` hook edits the request through the
same `RequestEdit` an in-tree capability gets. An `after_tool` hook replaces
the result. A gate says `proceed` or `deny`.

- **A plugin can never answer `allow`.** A gate's reply has `proceed` and
  `deny` and nothing else, so a reply that says `allow` or `defer` does not
  parse. Only the permission capability authorizes a call
  ([approvals.md](approvals.md)). A plugin can make a call stricter and never
  grant it.
- **A plugin never runs in the interactive phase.** `before_tool_interactive`
  is where the user is asked, and a plugin takes no part in it.
- **A hook cannot loosen a weak model's guards.** A `before_request` edit is
  measured against the same context budget (`WindowPlan`) as any capability's,
  and the retry budget of `before_finish` is the run loop's, shared with the
  in-tree validators ([weak-model-guards.md](weak-model-guards.md)).

### A broken hook is a panicking hook

No reply, a non-zero exit, a line that is not valid, a reply that breaks the
contract, or a timeout counts as the hook's **fail-safe value**, the one a
panic gets in the Hook ordering table: `deny` for a gate, `abort` for
`before_turn`, no change for an edit, `accept` for `before_finish`. lulu logs
it once at warn, naming the plugin, the hook and the step that failed. None of
it reaches the model: for a gate, the model is told only that the plugin's
gate failed.

Lulu fails closed. Where other tools let the action go ahead when a hook
fails, a lulu gate that fails denies the call.

### Order

`capability-plugins` is registered after every other capability. Its hooks see
a request every in-tree capability has already edited, run last in the
pipelines and first in `after_turn`, which runs in reverse registration order.
The dispatcher (`agent::CapabilitySet`) fires the plugin capability like any
other, and the rules in [capability-hooks.md](capability-hooks.md) decide how
results combine. Among plugins the order is fixed: global before project, then
by name. A plugin never decides its place or how its result combines.

### The wire

lulu runs the hook's `command` with the plugin's folder as the working
directory, writes **one JSON-RPC 2.0 request line** on its stdin, closes stdin,
and reads **one JSON-RPC 2.0 response line** from its stdout. The framing is
newline-delimited JSON-RPC, as MCP's stdio is: no headers. Logs go to stderr,
which lulu writes to its debug log. The event never goes on the command line
and is never shell-expanded. Below, the first line is a request, and the next
two are the two shapes a response takes.

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_finish","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","draft":"Done."}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"accept"}}
{"jsonrpc":"2.0","id":1,"error":{"code":-32603,"message":"the gate crashed"}}
```

- The request's `method` is `hook/<hook_point>`, and its `id` is `1`.
- The response has a `result`, or an `error` with a `code`, a `message` and an
  optional `data`.
- Every `params` and every `result` carries `"protocol": 1`.
- The output is read up to 1 MiB. A program that writes more has failed, as
  one that writes two lines has. Blank lines do not count.
- lulu writes the request while it reads the output, so a large request
  cannot stall a program that writes first.
- When the run ends, lulu kills every process the program started that
  still runs (on Unix, its process group). A process that keeps the output
  open keeps the reply open, and the hook times out.
- The environment is lulu's minus provider keys (`LULU_*` and anything the
  credential store names), plus `LULU_PLUGIN`, `LULU_SESSION`, `LULU_HOOK`,
  `PLUGIN_ROOT` and `PLUGIN_DATA`.

A program that cannot start, runs past its timeout or exits non-zero has
failed. Otherwise lulu checks its output **in this order and stops at the first
step that fails**, logging that step:

1. The output is exactly one non-empty line.
2. The line is JSON.
3. `jsonrpc` is `"2.0"`.
4. `id` is the `id` that was sent.
5. Exactly one of `result` and `error` is present.
6. An `error` fails the hook with its code and message.
7. `result.protocol` is `1`.
8. `result` parses into the hook's reply type. Replies refuse unknown fields,
   and their enums are closed.

### The payloads are derived

Each hook's input and reply is a Rust type in `capabilities-core`
(`sdk/capabilities-core/src/plugin_wire.rs`) with `serde` and `schemars`. A
golden-schema test pins the JSON Schema of every type, and **that JSON is the
plugin API**. [`sdk/capabilities-core/golden/plugin_wire/`](../../sdk/capabilities-core/golden/plugin_wire)
holds one schema per input and per reply, the two envelopes, and under
[`fixtures/`](../../sdk/capabilities-core/golden/plugin_wire/fixtures) the input
each hook gets from `lulu plugin check`. The first example under each hook below
is its fixture, and a test keeps the two equal. When a schema and this page
disagree, the schema wins and this page is wrong.

Every input of a turn hook starts with these fields, which each table below
leaves out:

| Field | Meaning |
|---|---|
| `protocol` | `1` |
| `plugin` | the plugin's name |
| `session_id` | the session |
| `cwd` | the session's workspace folder (the hook itself runs in the plugin's folder) |
| `profile` | the profile in use |
| `model`, `provider` | the model and provider names; `provider` is `null` when lulu does not know it |

`session_start` and `session_end` are told no session, as their in-tree hooks
are: their input has `protocol`, `plugin` and `cwd` only, and their own field.

## The hooks

One section per hook point. *Combines* is how the dispatcher joins the
plugins' answers, mirrored from the Hook ordering table on `Capability`. In
the examples, the first line is the request on stdin and the second the
response on stdout. An observe-only hook answers `{"protocol":1}`; a reply
that breaks the contract is only logged.

### before_turn

Runs before the first model request of a turn.

| | |
|---|---|
| Input | the common fields |
| Reply | `{"protocol":1,"action":"ok"}` or `{"protocol":1,"action":"abort","reason":"..."}` |
| Combines | registration order; the first `abort` ends the turn and later plugins are not started |
| Fail-safe | `abort` (the in-tree `Err`) |
| Default timeout | 2 s |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_turn","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"ok"}}
```

### before_request

Runs before every model request of a turn. It also runs when lulu only
measures the next request (the context gauge, `/context`); `dry_run` says so,
and nothing is sent.

| | |
|---|---|
| Input | the common fields, `dry_run`, the request's `messages` (the model's message JSON, the base system prompt first), the `system_context` earlier capabilities appended to the system prompt, and the names of the `tools` it advertises |
| Reply | `{"protocol":1}` plus any of `append_system_context`, `append_tail_context`, `drop_tools`, `add_tools` and `messages` |
| Combines | pipeline over one working copy: each plugin sees the edits before it |
| Fail-safe | no change |
| Default timeout | 2 s |

- `append_system_context` goes at the end of the system prompt.
- `append_tail_context` joins the last user message inside the request's
  `<lulu_notice kind="context">` block, as for an in-tree capability: before
  its close, after the blocks before it, and a marker tag it quotes is
  written inert.
- `drop_tools` takes tools off this request by name.
- `add_tools` puts back a tool an earlier plugin's `drop_tools` took off this
  request. Any other name is ignored: a hook cannot add a tool lulu does not
  advertise, nor one an in-tree capability or the run loop took off.
- `messages` replaces the request's messages, the system message included.

All of it is a copy for this request and never changes the stored
conversation. lulu measures the request after every edit, its own included,
and sheds or refuses it against the `WindowPlan` budget. Messages that break
tool-call pairing are repaired, or end the turn with an error, as for an
in-tree edit.

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_request","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","dry_run":false,"messages":[{"role":"system","parts":[{"type":"text","content":"You are lulu."}]},{"role":"user","parts":[{"type":"text","content":"fix the build"}]}],"system_context":"Working directory: /home/me/app","tools":["read","write","bash"]}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"append_tail_context":"Prefer small diffs.","drop_tools":["bash"]}}
```

### before_tool and before_tool_egress

Both phases take the same input. `before_tool` is the pure phase (no prompts,
no network), before the permission capability asks. `before_tool_egress` runs
after a read-only call has passed, or a writable call was authorized. The
phase is in the input and in the method name. A plugin's `matcher` decides
which tools it is asked about.

A hook is asked about the tool a call runs as. lulu serves a `bash` line that
only reads one file (`cat f`, `sed -n '1,80p' f`) with the `read` tool, so a
`before_tool`, `before_tool_egress` or `after_tool` hook whose `matcher` names
`bash` and not `read` (`"bash"`, say) would never see that line. So lulu does
not reroute while any active plugin has such a hook: the line runs as `bash`,
as the model wrote it, and the hook is asked as for any other shell line. A
hook with no matcher, or one that matches both (`bash|read`, `*`), is asked
about the `read` and the reroute stays on. The reroute is also off for a
request that did not offer `read` (a plugin's `drop_tools` took it away).

| | |
|---|---|
| Input | the common fields, `phase` (`before_tool` or `before_tool_egress`), the model's `call_id` for the call, the tool's `name`, its `read_only` flag and its `args` |
| Reply | `{"protocol":1,"action":"proceed"}` or `{"protocol":1,"action":"deny","reason":"..."}`; in `before_tool` also `{"protocol":1,"action":"proceed","updated_args":{...}}` |
| Combines | by phase, then registration order; the first `deny` wins and `proceed` abstains |
| Fail-safe | `deny` |
| Default timeout | 1 s |

`proceed` with `updated_args` replaces the call's whole argument object, the
power the in-tree hook has through its `&mut Value`. It must be an object. The
next plugin's gate, the permission capability and the tool see the new
arguments, and `after_tool` receives them as the effective arguments.

**A rewrite never skips an in-tree gate.** Plugins run last, so the in-tree
gates of the pure phase have already judged the arguments the model wrote. So
when any `before_tool` gate changes the call's arguments, the dispatcher runs
the whole `before_tool` phase once more, every capability and every plugin, on
the new arguments. If a gate changes them again in that second pass, the call
is denied. A gate that read the old arguments, such as read-before-edit, always
judges the ones that run ([weak-model-guards.md](weak-model-guards.md)).

What the user approves is what runs. The second pass decides afresh: an
`allow` given to the old arguments does not carry over. The permission
question comes after the pure phase, so it shows the rewritten arguments, and
the frontend's step is renamed to them (`AgentEvent::ToolArgsRewritten`). The
question travels apart from the run's events and can arrive before the rename,
so it says the call itself: `AgentEvent::ApprovalRequest` carries the
arguments that would run and their label, the card is titled by them, and
`agent::turn` renames the step from whichever comes first. A card never shows
a stale title, and the run never waits on a frontend. An editor over ACP gets
a `tool_call_update` with the new title and the raw input. A
call the caller already decided in a resumed run, approved as it was or with
edited arguments, is denied when a gate rewrites it: the decision does not
cover what would run, and the caller approves the arguments it means to run
instead ([approvals.md](approvals.md)).

`updated_args` does not parse on a `deny`, nor in `before_tool_egress`: by then
the call is authorized, and new arguments would run a call nobody authorized.
A `deny`'s reason is shown to the model as the call's refusal. A plugin's
words are data: every reason a plugin gives the model (a `deny`'s, a
`before_turn` `abort`'s, a `before_finish` `retry`'s feedback) has its control
characters taken out (a newline becomes a space) and is cut at 500 characters
with an ellipsis. What a hook hands back to replace content (an `after_tool`
result, an `after_finish` answer, `before_request` messages) is not a reason:
it is the plugin's output by design, and lulu takes it as written.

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

Runs on a tool's result before it enters history. It cannot veto: a result is
changed, not refused. It takes `matcher` and may be `async`.

| | |
|---|---|
| Input | the common fields, the `call_id` its gates were given (so a plugin can match a call to its result), the tool's `name`, the effective `args` and the `result` text |
| Reply | `{"protocol":1}` or `{"protocol":1,"result":"..."}`, which replaces the result |
| Combines | pipeline over the same result: each plugin sees the edits before it |
| Fail-safe | no change |
| Default timeout | 2 s |

An `async` hook is observe-only: its reply is never read.

```json
{"jsonrpc":"2.0","id":1,"method":"hook/after_tool","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","call_id":"c-1","name":"bash","args":{"command":"pwd"},"result":"/home/me/app"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"result":"<home>/app"}}
```

### before_finish

Runs on the model's final answer before the turn may end.

| | |
|---|---|
| Input | the common fields and the `draft` answer |
| Reply | `{"protocol":1,"action":"accept"}` or `{"protocol":1,"action":"retry","feedback":"..."}` |
| Combines | registration order; the first `retry` wins and later validators are not asked. The run loop's retry budget bounds it, shared with the in-tree validators. The model reads the feedback inside lulu's note: not the user's words, the user has not seen the draft, and the next answer replaces it whole ([weak-model-guards.md](weak-model-guards.md#a-sent-back-answer-is-lulus-note)) |
| Fail-safe | `accept` |
| Default timeout | 5 s |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/before_finish","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","draft":"Done."}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"action":"retry","feedback":"Say which files you changed."}}
```

### after_finish

Tidies the accepted text answer, after every `before_finish`. It cannot veto,
and a structured answer is data and never reaches it.

| | |
|---|---|
| Input | the common fields and the `answer` |
| Reply | `{"protocol":1}` or `{"protocol":1,"answer":"..."}`, which replaces the answer |
| Combines | pipeline over the answer |
| Fail-safe | no change |
| Default timeout | 2 s |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/after_finish","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p","answer":"Edited /home/me/app/main.rs."}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"answer":"Edited <home>/app/main.rs."}}
```

### after_turn

Runs once on every exit path of a turn: completion, error or cancellation. It
answers nothing and may be `async`.

| | |
|---|---|
| Input | the common fields |
| Reply | `{"protocol":1}` |
| Combines | every plugin runs exactly once. `after_turn` runs in reverse registration order, so the plugins run before every in-tree capability |
| Fail-safe | no change |
| Default timeout | 5 s |

```json
{"jsonrpc":"2.0","id":1,"method":"hook/after_turn","params":{"protocol":1,"plugin":"redact-paths","session_id":"s-1","cwd":"/home/me/app","profile":"default","model":"m","provider":"p"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}
```

### session_start

Runs at a session boundary, `Capability::reset_session`: when the agent
starts, starts a new session or loads one. It answers nothing and may be
`async`.

| | |
|---|---|
| Input | `protocol`, `plugin`, `cwd` and `source`: `resume` when the boundary loads a saved session, `new` for every other |
| Reply | `{"protocol":1}` |
| Combines | concurrent with the other capabilities. Every plugin's synchronous `session_start` runs, in plugin order, inside the one 20 s deadline the dispatcher gives the plugins capability; hooks still waiting when it passes are cancelled and logged |
| Fail-safe | no change |
| Default timeout | 5 s |

`reset_session` is told the boundary's source, `resume` or `new`, so an
in-tree capability knows the same thing a plugin does. Loading a saved session
is the only `resume`: the agent starting, a new session, a reset and `/clear`
are `new`.

A rebuild that creates the plugins capability anew (it was off and is on, or
the capability set changed) gives it no boundary: the session began before it
existed. Its plugins' `session_start` runs once, with source `new`, before the
capability's first turn. A capability a boundary already reached starts
nothing more. A capability shut down and configured again (the app's, shared
by the sessions of a folder, switched off and on) opens again as a new one
would: its proxy and its `async` hooks start again, its plugins'
`session_start` runs before its next turn, and its next shutdown ends the
session again.

```json
{"jsonrpc":"2.0","id":1,"method":"hook/session_start","params":{"protocol":1,"plugin":"redact-paths","cwd":"/home/me/app","source":"resume"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}
```

### session_end

Runs when the plugins capability shuts down, `Capability::shutdown`: when lulu
exits, a rebuild drops the capability, or (in the app) the workspace whose
sessions share it closes: one capability, so one `session_end` for them all.
It answers nothing and may be `async`. Every `async` process of the plugin
still running is killed here.

| | |
|---|---|
| Input | `protocol`, `plugin`, `cwd` and `reason`, the boundary the dispatcher names (`agent shutdown`, `bundle rebuild`) |
| Reply | `{"protocol":1}` |
| Combines | concurrent, bounded as `session_start` is |
| Fail-safe | no change |
| Default timeout | 5 s |

`shutdown` is told the boundary the dispatcher logs, for in-tree capabilities
and plugins alike: a rebuild that retires the capability is `bundle rebuild`,
every other boundary is `agent shutdown`. A capability that is shut down twice
(a rebuild retires it, then the process ends) runs `session_end` once. An
`async` `session_end` hook is started after the others are killed, and its
reply is not read. Nothing outlives lulu, though: the shutdown waits for it
until it exits or its `timeout_ms` passes, inside the 20 s the dispatcher
gives the plugins capability, and then kills it with all it started. No other
`async` hook starts after a shutdown, until the capability is configured
again.

```json
{"jsonrpc":"2.0","id":1,"method":"hook/session_end","params":{"protocol":1,"plugin":"redact-paths","cwd":"/home/me/app","reason":"agent shutdown"}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}
```

### plugin/describe

One more method, answered by every hook command: which protocol it speaks and
which hook points it implements. It is not a hook, and lulu never sends it in a
turn. `lulu plugin check` sends it to each command and requires the answer to
name exactly the hook points the manifest gives that command.

```json
{"jsonrpc":"2.0","id":1,"method":"plugin/describe","params":{"protocol":1}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"hooks":["before_tool","after_tool"]}}
```

## Trust

A hook runs code, and so does an MCP server. Both start in the OS sandbox
([sandbox.md](sandbox.md#plugins)), which keeps them from the credentials,
the Lulu home and the workspace's files on disk, but not from what they are
asked or what they answer, so a project plugin is never loaded on sight.

- **A global plugin is trusted.** The user put it in `~/.lulu/plugins`. It
  cannot be untrusted.
- **A project plugin is untrusted until pinned.** It is discovered and listed,
  and nothing of it runs: no hook, no server, no skill. Trusting it pins one
  content hash (`capabilities.plugins.trusted`) over every entry under the
  plugin's folder, each taken by its relative path, in sorted order, and its
  content; a symbolic link is hashed as the path it holds and never followed. A project skill is pinned the same way
  ([skills trust](../../capabilities/skills/src/trust.rs)). Any change to any
  file in the folder drops the pin: a hook, the manifest, a skill's text, a
  bundled server's program. The plugin asks again, and a reload and the row say
  that it changed (a pin is one hash, so they do not say which file).
  `PLUGIN_DATA` is outside the folder, so what a plugin writes there never
  drops it. Trust is for good: there is no grant for one session only, because
  the servers are shared by every session and a grant that covers a plugin's
  hooks and skills but not its servers would not be trust in the plugin.
- **A plugin's skills and servers are as trusted as the plugin.** An untrusted
  plugin contributes neither.
- **A project plugin cannot shadow a global one.**

Trust, like the switch below, writes config and rescans, so a change reaches
the next request without a restart.

**The pin is checked again where the plugin's code starts.** A scan (a
rebuild, `/plugins reload`) hashes the folder of each pinned project plugin.
Between scans a file can change: a `git checkout`, an editor, or the agent's
own shell. So a pinned project plugin's folder is looked at again: how many
entries it holds, how many bytes, and the newest modification time of any
entry, read from metadata alone and compared with the look taken just before
the scan's hash. Only a look that differs costs a hash. A hash that is still
the pin (the files were touched, not changed) takes a new look and the plugin
runs.

- **Hooks: once a turn.** A look walks the whole folder, so it is not taken
  before every hook (a plugin with thousands of files would walk them on every
  tool call). It is taken at the plugin's first hook of each turn (and of a
  session's start), and its answer stands for the rest of the turn. A change
  made mid-turn counts from the next turn. A hash that is not the pin drops
  the plugin's trust: no hook of it runs (its gate is gone, as an untrusted
  plugin's is), and it reads as untrusted until `/plugins trust` pins the new
  content or a scan finds the old content back.
- **Servers: before each spawn.** A stdio server's spawn takes its own look,
  and a hash that is not the pin stops the spawn (its row says why). It keeps
  nothing: a later spawn, once the folder is back to what was pinned, goes
  ahead. A rescan with the same pin leaves a running server alone; a new pin
  (the plugin trusted to new content) restarts it.

A change between the look and the start still runs once; the next look sees
it. A global plugin is never pinned and never looked at.

## The switch and the sheet

`capabilities.plugins.off` lists the plugins that are switched off, each by
its folder, as the skills' list does. An off
plugin runs no hook, contributes no skill root and starts no server, and keeps
its folder and its data. The switch is per plugin: there are no per-hook
switches. A shadowed plugin cannot be switched. Only the user's own config
file switches: a project's `.lulu/config.yaml` can neither trust its plugins,
switch a plugin off, nor switch the plugins capability off, since that would
take away a gate the user put there.

`/plugins` and the Plugins sheet of Settings, in every frontend, list every
plugin. The rows come from the SDK (`capability_plugins::sheet::entries`); no
frontend maps a plugin to a name or a state itself. A row shows:

- the name, the description and the folder as a person reads it
  (`~/.lulu/plugins/<name>`, `.lulu/plugins/<name>`);
- the state: on, off, untrusted (`Asks before it loads · .lulu/plugins`, the
  skills sheet's words), shadowed, or unsupported (the loader rejected it, and
  the row says why);
- one read-only line per bundled server, its command line as `mcp.json`
  wrote it (`chrome · npx -y chrome-devtools-mcp@1.12.0 …`), with the plugin's
  folders as `${PLUGIN_ROOT}` and `${PLUGIN_DATA}`, no `env` value, and
  "through lulu's egress proxy" when the plugin asked for it. A server's
  knobs are its `args` and `env`; to change them, copy the plugin with
  `lulu plugin new` and edit `mcp.json`;
- every hook it declares, with its matcher, `async` mark, timeout and the
  result of its last `check`, and every entry the loader refused, with why: a
  refused gate reads as denying every call in its phase, a refused other hook
  as skipped;
- its skills and servers, by count, and the other clients' namespaces it
  carries ("2 other clients").

Every action goes through `capability_plugins::ops::run`, the one flow every
frontend calls: `/plugins [text | reload | on <name> | off <name> |
trust <name> | untrust <name> | remove <name>]`. A first word that is not a
verb is a filter on the list. The terminal, the app and an editor all offer the
command, and each writes the change to the user's config, rebuilds the agent
and says the words. `off` stops a plugin's hooks, skills and servers in one
step.

- `on`, `off`, `trust`, `untrust` and `remove` end with the skills' own words,
  `Reloaded skills: N added, N removed.`, counted by the skills the session
  reads before and after the change. The client hands the count over
  (`capability_skills::skill_names`), so the plugins and skills crates do not
  depend on each other; without a skills capability the words leave it out.
- `trust` pins the folder's hash. A global plugin cannot be trusted or
  untrusted: it always is. A shadowed plugin cannot be switched, and one the
  loader rejected can be neither trusted nor switched.
- `remove` asks first and deletes the folder only. It removes a plugin folder
  that is a real folder directly under a plugin root and nothing else (never
  the data folder, a link, or a folder outside the roots), and a yes removes
  the plugin the question named, by its folder, or nothing. `PLUGIN_DATA`
  stays.
- `reload` scans the folders again and says how many plugins it found and which
  trusted project plugins changed since they were trusted.
- Where no client writes config (a one-shot run), the capability's own
  `/plugins` lists the plugins and reloads them, and says that the other forms
  need a client.
- The terminal draws the rows as the Plugins sheet (`/plugins`), the app as
  Settings › Plugins, and an editor over ACP gets them as text from
  `/plugins` and `/plugins <text>`. All three read
  `capability_plugins::sheet::entries`, and each action is
  `capability_plugins::ops::run`. The sheet counts a plugin's skills and
  servers from the loader, and says they are not loaded where the agent does
  not read them: that is the answer of `session_skill_roots` and
  `session_mcp_servers`, the one rule the agent follows, so the sheet never
  decides it a second time.

**The last check.** `lulu plugin check` keeps its result in lulu's own
storage, `<home>/plugin-checks/` (`StorageDirs::plugin_checks_dir`,
`capability_plugins::check::CheckRecord`), never in the plugin's folder or its
`PLUGIN_DATA`: a plugin's hooks may write those, and a plugin must not be able
to say it passed. Only lulu writes the record. There is one file per plugin,
named by a hash of the plugin's folder and holding that folder: when the check
ran, and for each hook point either `passed` with the time it took or the step
that failed with its message. The sheet reads it with no link followed and at
most 64 KiB. A plugin with no record, a hook with no entry, a file that is not
a record, and a record that names another folder all read as `not checked`,
never as passed. The record also holds the hash of the plugin's folder
(`capability_plugins::content_hash`) taken before the probe ran: a plugin
changed after its check, by an update or an edit, reads as `not checked` until
`check` runs again (`add` runs it). A record without the hash is no record,
and a folder that cannot be hashed gets none. Removing a plugin removes its record.

**The phase word.** While a synchronous hook runs past 300 ms, every frontend
shows its `status_message` (`<plugin> · <hook>` when it has none) as the live
line's word, in place of the turn's own, and the turn's word comes back when
the hook ends. The capability asks for it: the run loop gives the hook's
context a `HookStatus`, and `Plugin::hook_label` is the one place the word is
made. The agent sends it as `AgentEvent::HookRunning` and `agent::turn` turns
it into the phase, so no frontend formats it. A word is one line of at most
60 characters. An editor over ACP has no live line and is sent nothing.

## The `lulu plugin` commands

| Command | What it does |
|---|---|
| `lulu plugin add <name \| path \| git-url[#<plugin>[@<tag>]]> [--project] [--force]` | Install a plugin. A bare name is looked up in the official registry's `index.json` (overridable as `capabilities.plugins.configurations.registry`), fetched with the user's own git credentials; a path copies a folder; a git URL is cloned by `git clone --depth 1`. The fragment names the plugin folder in a repository that holds several, and `@<tag>` a release tag. It refuses a folder with no valid `plugin.json` or whose name differs from the folder. It will not overwrite an installed plugin unless the new `version` is a greater SemVer (then it updates in place and keeps `PLUGIN_DATA`) or `--force` is given. It prints the plugin's hooks, skills and servers, and for `--project` that it will ask before it loads. A global add runs `check` before saying it installed: a failed hook exits 1 and leaves the folder, marked failed, for the author to fix. A project add runs only the schema half of `check`: probing a hook runs its code, and nothing of an untrusted plugin runs |
| `lulu plugin check <name>` | Validate `plugin.json` and `mcp.json` against the vendored schemas, printing each violation and each field or namespace ignored. Then probe the hooks: `plugin/describe` on every hook command, which must agree with the manifest, then each declared hook with its fixture input. One line per hook: `passed` and the time, or the step that failed (`before_tool: Protocol(IdMismatch)`). The result is kept for the sheet. Probing runs the plugin's code, so for an untrusted project plugin `check` asks first, as trusting does (`--yes` answers yes), and the schema half alone runs without asking |
| `lulu plugin list` | The discovery rows `/status` shows, with the last check result |
| `lulu plugin search <words>` | Search the registry's `index.json`: name, version, description, hooks and hook language. It installs nothing |
| `lulu plugin new <name> [--project]` | Scaffold a conforming plugin: `plugin.json` (`$schema`, `name`, `version` 0.1.0, `description`), an empty `skills/`, an `mcp.json` with no servers, and a `dev.lulu/hooks.json` with no hooks. JSON has no comments, so it prints an example `before_tool` entry in the three command forms above beside the folder. It is the only way to get a hook without a plugin: lulu has no hooks in settings files |
| `lulu plugin remove <name> [--yes] [--data]` | Ask first, then remove the folder. `PLUGIN_DATA` stays unless `--data` is given, which deletes only `plugins/data/<name>` and never goes through a link. It never removes a folder outside a plugin root |

Exit codes as `lulu keys forget`: 0 done, 1 refused or not confirmed, 2 bad
arguments.

How `add` reads its argument:

| Argument | What it is |
|---|---|
| `lulu-chrome`, `lulu-chrome@0.2.0` | A registry name, and a release of it |
| `./my-plugin`, `/path/to/plugin` | A folder, copied. A link inside is refused and a link as the folder itself is not followed. Write `./name` for a folder named like a registry plugin |
| `https://host/repo.git`, `git@host:path`, a local repository followed by `#` | A git repository, cloned with `git clone --depth 1` |
| `…#plugins/lulu-chrome` | The plugin's folder in the repository. Without it the repository's root is the plugin, named after the repository |
| `…#plugins/lulu-chrome@0.2.0` | That plugin's release: the git tag `lulu-chrome/v0.2.0`. A leading `v` in the tag is dropped, and a tag with a `/` in it is used as written |

The plugin is fetched into a hidden folder in the plugin root, checked as the
loader checks it, and renamed into place, so a failure leaves nothing behind
and an update never leaves half a plugin. The folder it lands in is the
plugin's `name`, which must be the folder's own name: a plugin in a repository
of another name needs `#<plugin>`. A project plugin cannot take the name of a
global one, which would win over it. Every folder from the home or the
project down to the plugin root must be a real folder: a link on the way (a
repository whose `.lulu` points at the home's) refuses the add, so a project
plugin never lands among the global ones.

**How lulu runs git.** `git clone --depth 1 --no-recurse-submodules`, with
`--` before the address and nothing that starts with `-` as an address or a
tag. Only the `file`, `git`, `http`, `https` and `ssh` transports are allowed
(`GIT_ALLOW_PROTOCOL`), never `ext::`, which runs a command. No hook runs
(`core.hooksPath=/dev/null`, the user's own included), no `fsmonitor`
program, and git never asks for a user name or password
(`GIT_TERMINAL_PROMPT=0`); `HOME`, the SSH agent and credential helpers are
left alone, so the user's own credentials work. `file` is allowed because a
local repository is a source the user names, and a registry the user chose may
point an entry at one on the same machine. A clone that runs past 180 seconds
is stopped. The size caps of a plugin (20,000 entries, 64 MiB) apply when it is
copied out of the clone; the clone itself is bounded only by the time.

**The registry's `index.json`** is a file at the root of a git repository (the
official one is `camiloazula/lulu-coding-agents-plugins`; the setting
`capabilities.plugins.configurations.registry` in the user's config names another, and a
project config cannot). It is fetched with the user's own git and credentials,
so a private registry works.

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

| Field | Meaning |
|---|---|
| `version` | The index format, `1` |
| `plugins` | Plugins by name, each a plugin name |
| `repository` | Where the plugin is. Without it, the registry's own repository |
| `subdir` | The plugin's folder in that repository. Without it, a plugin in the registry's own repository is in a folder of its name, and one in another repository is that repository's root |
| `versions` | The releases, each tagged `<name>/v<version>` in that repository. `add <name>` with no tag takes the default branch, and `search` shows the greatest |
| `description`, `hooks`, `language` | What `search` shows, and the words it matches |

The index is read strictly and at most 4 MiB of it. An unknown field, a
`subdir` with `..` or a leading `/`, or a `repository` that starts with `-`
refuses the whole index, so a typo never installs the wrong folder. A new
field needs a new `version`.

`examples/plugins/redact-paths/` is the example plugin lulu's own tests load
and run, and [`docs/plugins.md`](../plugins.md) is the page for people who
write one.

## First-party plugins

Five plugins are lulu's own, in the registry
`camiloazula/lulu-coding-agents-plugins`
([the install steps](../plugins.md#first-party-plugins)). The two browsers wrap
the vendor's own MCP server, which they do not bundle. The three search
plugins do not wrap one: each runs a small server of its own,
`server/main.mjs`, a single file with no dependency that calls the vendor's
search API, so nothing is downloaded when it starts and what the model reads
is short. It needs Node 20 or newer, which lulu does not ship. There is no
DuckDuckGo plugin: DuckDuckGo answers the independent server that scraped its
search page with a bot challenge, so every search came back empty, and
keeping it working would mean keeping ahead of that detection. The rule for what
becomes one: judge a capability by the `Capability` methods it overrides, not
by its name. One that overrides only `tools` is a set of tools a plugin can
wrap; one that overrides hooks, or binds a resource of lulu's, stays. Browsing
and web search left on that test. `code` fails it (it binds `io`'s
code-intelligence resource); `web-fetch` and `vision` pass it (each overrides
only `tools`) and stay all the same: `web-fetch` for its SSRF policy, which
the egress proxy cannot enforce because it sees hosts, not bodies, and
`vision` because its tool makes its own model call, and a plugin has no model
access and gets no provider key.

Every plugin's one server is named like the plugin, so a browser's tools are
`mcp__<plugin>__<tool>` ([Skills and servers](#skills-and-servers)), a search
plugin's one tool is reached as `web_search` only, and the `secrets` stanza's
account is `mcp:<plugin>/<plugin>:<VARIABLE>`.

| Plugin | Runs (licence) | `egress_proxy` | `tools` | `secrets` |
|---|---|---|---|---|
| `lulu-chrome` | `chrome-devtools-mcp` 1.12.0 (Apache-2.0), `npx` | `arg: --proxy-server={proxy}` | none | none |
| `lulu-playwright` | `@playwright/mcp` 0.0.84 (Apache-2.0), `npx` | `arg: --proxy-server=http://{proxy}` | none | none |
| `lulu-tavily` | its own server, `node` | `env: HTTPS_PROXY` | `web_search` = `search` (`query`, `max_results`, both as they are) | `TAVILY_API_KEY`, required: Tavily's search API refuses a request with none |
| `lulu-exa` | its own server, `node` | `env: HTTPS_PROXY` | `web_search` = `search` (`query`, `max_results`, both as they are) | `EXA_API_KEY` |
| `lulu-brave` | its own server, `node` | `env: HTTPS_PROXY` | `web_search` = `search` (`query`, `max_results`, both as they are) | `BRAVE_API_KEY` |

Each plugin is `MIT OR Apache-2.0`; the browsers' servers are fetched by
`npx`, never bundled. A search plugin's server has the one tool, `search`
(`query`, and `max_results` from 1 to 20), which is reached as `web_search`
only ([Canonical tools](#canonical-tools)): it answers with a numbered title,
URL and snippet of about 200 characters each, 3000 characters at most, and says
`No results` in one line without making it an error. Its tunnel to the vendor
goes through lulu's egress proxy with `CONNECT` and never falls back to a direct
connection. The browser plugins' stanzas also include `outside_sandbox`.

## What other clients would load

A plugin is one folder, and each client takes what it knows.

| Part | lulu | Another Agent Plugins client (Codex, Cursor, Copilot) |
|---|---|---|
| `plugin.json` | yes | yes |
| `skills/` | yes | yes |
| `mcp.json` | yes | yes, if it runs MCP servers |
| `dev.lulu/` | yes | **ignored**: a namespace it does not implement |

So a plugin written for lulu loads in Codex or Cursor with its skills and its
servers and no hooks. A plugin written for them loads in lulu the same way, as
a hook-less plugin. Other clients' namespaces in a plugin lulu loads are
counted on its row and ignored.

## What is not built

`mode: server`, per-hook switches, model-backed hook types, hooks for events
the `Capability` trait does not have, hot reload beyond `/plugins reload`, and
loading code into lulu's process in any form (a dynamic library, WASM). A
plugin cannot replace the loop, the provider or a mandatory capability.

## The live browser checks

Two tests drive the real browser plugins with their real vendor servers.
`capabilities/plugins/tests/live_chrome.rs` installs `lulu-chrome` by name from
a checkout of the plugins repository used as the registry, and
`capabilities/plugins/tests/live_browsers.rs` runs `lulu-chrome` and
`lulu-playwright` side by side from their folders. Both check that the tools
are told apart by the plugin's name, that the server was started with lulu's
proxy address, and that a navigation to the cloud metadata address and one to
a local page that redirects there are refused at the proxy, with the reason in
what the model reads.

They need Node, Chrome and the network, so no gate runs them. They skip, and
say why, when `LULU_LIVE_PLUGINS` is unset or Node or Chrome is missing. Run
them by hand:

```text
LULU_LIVE_PLUGINS=/path/to/lulu-coding-agents-plugins \
  cargo test -p capability-plugins --test live_chrome --test live_browsers -- --nocapture
```

The parity run that retired the in-tree browser played one scripted story
through the real run loop twice, once with that browser's tools and once
with `lulu-chrome`, and both ended the same way. It was green by hand on
2026-11-08 and needed the in-tree browser, so it left with it. It lives in
the git history: the commit "Browser parity run: the in-tree browser and
lulu-chrome give the same outcomes" added
`capabilities/plugins/tests/parity_browser.rs` and the registry rev it
pinned, `capabilities/plugins/tests/live/plugins.lock`.
`live_chrome` and `live_browsers` are the live checks that remain.

### Where a person sets a key

Every frontend lists the keys a plugin's servers declare, and the keys of a
server the user configured with `secrets`, as one row model
(`agent::server_keys`): a row per declared secret, labelled by its `label`,
with the host of its `url` as the hint (`Get a key at app.tavily.com`), and for
a value the note `/status` prints (`key set: Tavily API key`, `key missing:
…`, `no key (optional): …`), never the key; where a label already names the
key beside it (the app's boxes), the state alone (`KeyRow::state_words`: `Set`,
`Missing`, `Optional: none set`). The rows sit under the plugin
(`/plugins`, Settings › Plugins), under the server in Settings › Integrations ›
MCP servers (listed by the server's name, the one the model is shown and `/status`
prints: a plugin's main server by the plugin's name, another by
`<plugin>/<server>`, and a configured one by its own; what the page edits and
the keys it holds stay the server's key, so the account is still
`mcp:<plugin>/<server>:<VARIABLE>`), and, for the plugin
that owns `web_search`, under it on Web search, where `ctrl+e` opens them in the
terminal. A key a server cannot be called without and lacks is also said on the
plugin's own row. Editing writes the credential store through one operation
(`KeyBook::edit`, on a thread of its own, since the keyring can wait on the
person): an empty edit forgets the entry, a key with a space or a line break is
refused, and the change applies to the server's next request, with no reload:
a saved or forgotten key restarts the server to pick it up ([Secrets](#secrets)). Where
the keyring is off by choice (`key_store: env`) there is nothing to set: the row
is read-only and says where the key is read from and whether it is set, in words
shared by every frontend (`KeyRow::state_words`: `From $BRAVE_API_KEY · set`,
`From $BRAVE_API_KEY · not set — export it before starting lulu`, and `From
$X · not set (optional)`; with the label, `KeyRow::value_text`: `key set: Brave
Search API key (from $BRAVE_API_KEY)`), the variable being the user's
`secret_env` mapping when there is one; a plugin's key with none says `Not read
until you allow it: Use $BRAVE_API_KEY` (`KeyRow::state_words`, `not_allowed_words`)
and carries the one action that gives the consent, `Use $BRAVE_API_KEY`
(`KeyRow::use_label`, `KeyRow::allow`), after which the row reads `From
$BRAVE_API_KEY · set` or `not set`, with `Stop using $BRAVE_API_KEY` to take it
back (`KeyRow::stop_label`, `KeyRow::stop_using`); a server the user configured
reads the variable of its own name and offers neither. An edit, a forget and
`lulu keys set` are refused with that variable (or the allowance) named, and the
keyring is not asked. A
project plugin's key is set by the user like a global one; a project config
never names a value. ACP never takes a key: each is a config option
`key:<account>` of the session that says its state (`set` or `missing`) and is
named for the key and the server's name (`Exa API key (lulu-exa)`), reads
the keyring again on `check` and clears a kept key on `forget`, and names `lulu
keys set "<account>"`, which reads the key hidden in a terminal; a value sent
through an editor would sit in its protocol log and its own state first, so any
other value is refused with nothing written; where the key is read from the
environment the option has the one choice, its state in the words above, no
`check` and no `forget`, and its description says to export the variable; a
plugin's key that waits for the user's consent has the choice `use` (`Use $VAR`),
which writes the mapping to the user's config, and once allowed, `stop`
(`Stop using $VAR`).
`/plugins` in ACP lists each key's note under its plugin.
`mcp_list_servers` carries the same notes as `keys`.
