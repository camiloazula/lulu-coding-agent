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
the service `lulu-coding-agent` (for the default home; another home, `--home` or
`LULU_HOME`, has a service of its own, `lulu-coding-agent:<canonical path>`, so a
lulu in such a sandbox neither reads nor overwrites your keys; a sandbox made
only with another `HOME` is still the default home and shares them; and the
keyring is per OS user, so this separates lulu's homes, it does not hide the
entries from other programs run as you) and the account `provider:<name>`. The
config file `config.yaml` in the Lulu home (`~/.lulu`) cannot be given a key by lulu: it records
only whether a provider has one (`has_keyring_secret`), and the one place a
key is written is an older file's own plaintext key, kept in place until the
keyring verifies it. lulu fetches a key at start-up for the providers
that record one, and for no other, so a keyless local server never touches
the keyring. A plaintext key an older config file holds is moved into the
keyring on the first start: it is written, read back and compared, and only
then removed from the file; a key that does not verify stays where it was and
is tried again at the next start. When no keyring is available (or in a
non-interactive run it does not answer within 15 seconds) lulu never
falls back to writing a key to a file, by design: the key is unset, and the environment variables
`ANTHROPIC_API_KEY` / `OPENAI_API_KEY` still serve the providers named
`anthropic` and `openai`. A project's `.lulu/config.yaml` cannot choose which keyring
entry is read or written. `LULU_KEYRING=memory` keeps keys in memory only (nothing
reaches the keyring; a key in the file stays there). Deleting a sandbox folder
leaves its keyring entries behind: `/status` shows the `keyring service` they
are under. Search-provider keys are still kept in the config
file, owner-only.

## What leaves your machine

A model request goes to the `base_url` of the provider its model belongs to,
carrying that provider's key and no other provider's: a key from the
environment is never sent to another provider's endpoint. lulu writes no model
provider's key to a log, and to a file only the plaintext key an older config
already held, kept until the keyring verifies it (search keys are the
exception above). Search, fetch, browser and MCP traffic leaves the machine
too: see the README's "What to know before pointing it at a workspace".
Telemetry is off until you configure an endpoint, and only your own config
file can: a project's `telemetry.*` settings are ignored, with a notice naming
the file and the keys.

A project's `.lulu/config.yaml` can still change where a model request goes:
it may set a provider's `base_url`. Read a repository's config before you
trust it near a key or a private prompt (closing this is in
`docs/backlog.md`).

## Supported versions

Nothing is released yet. Fixes go to `main` only; build from source with
`cargo install --locked` and update by running the same command again.

## Dependencies

Every dependency is audited against the RustSec database with `cargo deny`
in CI, and Dependabot opens a pull request when an advisory lands on a
crate in `Cargo.lock`.
