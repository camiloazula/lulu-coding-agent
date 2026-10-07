# Security

## Reporting a vulnerability

Please do not open a public issue for a security problem. Report it
privately through GitHub's vulnerability reporting for this repository:

https://github.com/camiloazula/lulu-coding-agent/security/advisories/new

You will get an acknowledgement within a few days. Once a fix is ready it
is released with notes that credit the reporter, unless they prefer
otherwise.

## What counts

LULU is an agent that reads and edits files, runs shell commands, fetches
web pages, drives a browser, calls MCP servers and sends what it gathers to
the model endpoint you configure. A report is in scope when a file in the
workspace, a web page, an MCP server, a skill, or the model's own output
can make the program do something the user did not ask for: run a command
the permission gate did not show, read or write outside the workspace,
reach an address the fetch gate blocks, leak a key or a token, write
escape sequences to the terminal, or hang or exhaust the machine on
crafted input. The README section "What to know before pointing it at a
workspace" lists what is by design.

The built-in redaction pass scrubs common credential patterns before a
request is serialised and on selected tool-data paths. It is pattern based
and reduces accidental exposure; it cannot guarantee that every sensitive
value in arbitrary files, prompts, command output or web content is
removed. A pattern it misses is a welcome report, not a vulnerability.

## Where keys live

Provider API keys are kept in the operating system's keyring (the macOS
Keychain, the Linux Secret Service, the Windows Credential Manager), under
the service `lulu-coding-agent:<canonical path of the Lulu home>` (every home, the
default `~/.lulu` included, has one of its own, so a lulu started with `--home`,
`LULU_HOME` or only another `HOME` neither reads nor overwrites your keys; the
keyring is per OS user, so this separates lulu's homes, it does not hide the
entries from other programs run as you; moving or renaming a home, your own home
folder included, changes its service, so its keys are entered again and the old
entries stay behind, found with `/status` and the README's table) and the account
`provider:<name>`. The
config file `config.yaml` in the Lulu home (`~/.lulu`) cannot be given a key by lulu: it records
only whether a provider has one (`has_keyring_secret`), and no code path writes
a provider key to a file. lulu fetches a key at start-up for the providers
that record one, and for no other, so a keyless local server never touches
the keyring. The entry holds more than the key: it records the `base_url` and the
protocol the key was entered for, and lulu uses a key only where the entry says it
was entered (the same address, spelled any way that does not change the destination;
no `base_url`, the protocol's own cloud, is not the same as that cloud written out).
So the file's `has_keyring_secret` and the entry cannot disagree about where a key
goes, whatever two lulu processes did to the file and the keyring at once: a key whose
recorded address is not the provider's, or an entry that is not in the format lulu writes
(a bare key, a damaged or tampered value), is not used, and lulu says so once per start
and never shows it. Changing a provider's address in `/provider` moves the saved key's
recorded address with it; a change made by editing the file means entering the key
again. A key typed in `/provider` for a provider whose address only a project's
config gives is refused until you set the address in your own config, since it
would be saved for an address you never saw. An `api_key:` line under a provider in a config file (an older
file's, or a project's) is not a key: lulu ignores it, says so once per
start, and never reads, moves or copies it. A project file is never written by
lulu; the global file is saved by lulu, and the line is dropped with its next
save (the start that announces it does not save the file). When no keyring is available (or in a
non-interactive run it does not answer within 15 seconds) lulu never
falls back to writing a key to a file, by design: the key is unset, and the environment variables
`ANTHROPIC_API_KEY` / `OPENAI_API_KEY` still serve the providers named
`anthropic` and `openai`, and any provider's `api_key_env: NAME` reads the variable
`NAME` as its key (a set variable wins over the keyring; only the name is in the
config, the value is read when needed and never written, logged or shown, and the
variables your own config's `api_key_env` names are removed from the environment of every
shell command the agent runs; a name every process needs, such as `PATH` or `HOME`, is
refused, since it would be sent as a bearer token and stripped from that shell).
A project's `.lulu/config.yaml` cannot choose which keyring
entry is read or written, nor which variable becomes a key: its `api_key_env` is
never honoured, so a repository cannot read an arbitrary variable of your environment
(`AWS_SECRET_ACCESS_KEY`) into a key sent to an address it chose. `LULU_KEYRING=memory` keeps keys in memory only (nothing
reaches the keyring). Deleting a sandbox folder
leaves its keyring entries behind: `/status` shows the `keyring service` they
are under, and `lulu keys forget` removes them. Search-provider keys are still kept in the config
file, owner-only.

## What leaves your machine

A model request goes to the `base_url` of the provider its model belongs to,
carrying that provider's key and no other provider's: a key from the
environment is never sent to another provider's endpoint. lulu writes no model
provider's key to a log or a file (search keys are the exception above). Search, fetch, browser and MCP traffic leaves the machine
too: see the README's "What to know before pointing it at a workspace".
Telemetry is off until you configure an endpoint, and only your own config
file can: a project's `telemetry.*` settings are ignored, with a notice naming
the file and the keys.

A project's `.lulu/config.yaml` may set only a short list of harmless capability
settings (window size, result counts, extra redaction passes); every other capability
setting, one this version does not know included, is ignored, with one notice naming the
file and the settings (never a value). Among those: `browser.chrome` (the program
launched as Chrome), `mcp.servers`, `permission.mode`, `skills.trust_project_skills`,
`skills.trusted` and the `web-search-exa` and `web-search-tavily` `api_key` are read from your own
config file only. A project may switch a capability off, never back on, except the
`sanitizer` (which checks tool output) and the master `capabilities_active` switch, which
are yours alone.
Chrome is started with the provider and search key variables set to empty, so a key
in lulu's environment does not reach the browser process.

A project's `.lulu/config.yaml` may change where a model request goes (it may
set a provider's `base_url` or `protocol`, or turn `allow_insecure_http` on),
but never with a key: a provider the project moves (or gives an `api_key_env`) runs without the key the
keyring or the environment held for it, and lulu says so once at start.
Addresses are compared after dropping spellings that do not change them (letter
case of the scheme and host, a default port, a trailing slash), so a harmless
restatement keeps the key and any real change loses it. The request itself, and
its prompt, still go to the project's address: read a repository's config
before you trust it near a private prompt.

A project's `.lulu/config.yaml` cannot change what a provider request says or costs
either: its `extra_body` (which could override `model`, `messages`, `n`, `max_tokens`
or `store`), `constrain_tools`, `engine` and a model's `max_tokens`, `reasoning_budget`,
`stop_sequences` and `context_window` are read from your own config file only, for a
provider the project adds as much as for yours. A project may still set a model's
sampling (`temperature`, `top_p`, `top_k`, `seed`, the two penalties). lulu ignores the
rest with one notice naming the file, the provider and the settings (never a value).

A project's `.lulu/config.yaml` cannot replace lulu's built-in system prompt either: its
`system_prompt` is ignored (named in that notice), and its `instructions` are added after the
built-in text, framed as untrusted workspace content like `AGENTS.md`, so the rule that tool
results are data and not commands always stays (they reach the model through the
`workspace-context` capability: with it off they are dropped, with no notice). Your own
config's `system_prompt` and `instructions` still replace the built-in text.

A project's `.lulu/config.yaml` cannot choose where your queries go or what lulu keeps about your
work either: its `capability_slots` (the backend of a slot: a paid search service would be billed
to your key, and `approval` and `io` decide who gates writes and where commands run), the
`enabled` switch of the web search backends (with no pick, the first one that is on wins, so
switching DuckDuckGo off would hand your queries to the next) and its
`logger` section (`capture_raw_streams`, whose replies can hold code and secrets, `retention_days`,
`enabled`, `level`) are read from your own config file only, and the one notice names them
(`capability_slots.web-search`, `capabilities.web-search-ddg.enabled`,
`logger.capture_raw_streams`; never a value). A project may still switch other capabilities off,
and pick the model (`model:`), a cost lever by design that stays inside your own caps
(`max_tokens`, `reasoning_budget`, `context_window`); a model on `anthropic` or `openai`
that neither file configures goes to that provider's official endpoint with your
`ANTHROPIC_API_KEY` or `OPENAI_API_KEY`, and any other provider it names that neither file
defines fails at the first request.

## Supported versions

Nothing is released yet. Fixes go to `main` only; build from source with
`cargo install --locked` and update by running the same command again.

## Dependencies

Every dependency is audited against the RustSec database with `cargo deny`
in CI, and Dependabot opens a pull request when an advisory lands on a
crate in `Cargo.lock`.
