# The sandbox

The model's shell commands run in an OS sandbox: Seatbelt on macOS, Landlock
on Linux, through the [`nono`](https://crates.io/crates/nono) crate. The kernel
refuses a file a command may not write, whatever the command line said, and
with the network off, any connection. What it does not stop is listed under
[Limits](#limits). Windows has no sandbox yet ([Platforms](#platforms)).

The guards and the sandbox do two different jobs. The guards
(`milo-guards`, through `capability-permission`) read a command line before it
runs, say why it is dangerous and let the user decide
([approvals.md](approvals.md)). The sandbox asks nothing: it limits what any
command can reach while it runs, including what a line does not show (a
`build.rs`, a test, a `just` recipe, a script). Both read the same workspace
folders.

The decisions behind this page, and the alternatives set aside, are on the
epic, camiloazula/lulu-coding-agent#704.

## What runs in it

| Command | Sandboxed |
|---|---|
| The model's `bash` call | yes |
| A frontend's shell run (`AgentOp::RunShell`: the app's review-pane commit) | yes: it is a `bash` call |
| The user's `!cmd` | no: the user's own command and the ungated escape hatch ([approvals.md](approvals.md), "Fail-safe") |
| ACP's `!cmd` in the editor's own terminal | no: the editor's process, outside lulu's reach |
| MCP stdio servers, and a browser plugin's Chrome | no (not yet: [Left for later](#left-for-later)) |

## How it is applied

lulu never sandboxes its own process: a sandbox cannot be lifted once applied,
and the frontend has to go on writing its sessions, config and logs. The child
is lulu's own program started again in launcher mode
(`capabilities/io/src/sandbox.rs`):

1. `Inner::bash` builds a **plan** (`sandbox::Plan`: a version, a random
   nonce, the program and its arguments, the folders the command may read and
   write, the paths it may not write, the network, the processes) and starts
   the program `enter()` recorded with the plan in `LULU_SANDBOX_PLAN`, the
   same working directory, pipes and scrubbed environment as before.
2. The launcher refuses a plan of another version or with a field it does not
   know (a lulu replaced on disk while a frontend runs must not drop a
   restriction it cannot read). It starts a session of its own (`setsid`), so
   the command has no controlling terminal and cannot open `/dev/tty` to type
   into lulu's (TIOCSTI); the new session's group is its pid, which the
   timeout kills. It turns the plan into nono's `CapabilitySet`, calls
   `Sandbox::apply_auto`, removes `LULU_SANDBOX_PLAN` from the environment,
   sets `LULU_SANDBOXED=<mechanism>` and `exec`s `$SHELL -c <command>`. The
   shell replaces the launcher: same pid, so the timeout, the kill of the
   group and `kill_on_drop` hold as before.
3. A launcher that cannot apply the plan never `exec`s. It writes
   `\x1elulu-sandbox <nonce>: <reason>` on stderr and exits 125, and the
   call's result is the refusal below. The command never sees the nonce (the
   plan leaves the environment before `exec`), so a command that exits 125 and
   prints a line like it is read as the command it is.

This is what `nono run` does itself (apply, then `exec`). `pre_exec` was set
aside: it is `unsafe` (forbidden workspace-wide), and Seatbelt's
`sandbox_init` allocates, which is not safe after a `fork` of a multithreaded
process.

**Every program built on the SDK calls `capability_io::sandbox::enter()`
first in `main`** (`lulu`, the app, the examples;
`lulu_sdk::capabilities::io::sandbox::enter` from the SDK). That one call
handles launcher mode, where it never returns, and records the program as the
launcher. A program cannot be named the launcher without being able to act as
one. A program that never calls it has no launcher, and with the sandbox on
its commands are refused, not run bare. A host that isolates commands itself
(a container, a unit-test binary) builds its backend with
`LocalIo::without_sandbox()`; the sandbox's own tests are
`capabilities/io/tests/sandbox.rs`, a test binary without libtest that is its
own launcher.

### lulu inside lulu

macOS refuses to apply a second, different Seatbelt profile inside a sandboxed
process (`sandbox_init`: `Operation not permitted`), so a lulu started by a
sandboxed command (lulu running lulu's tests) cannot tighten its own sandbox.
Its launcher then runs the command under the sandbox it is already in, on
three conditions: the refusal is `apply`'s own (not a path nono could not
read), `LULU_SANDBOXED` says a lulu launcher set the sandbox up, and a probe
proves it: creating a new file in the home folder, which no lulu plan grants,
fails (were it made, the probe is removed and the command does not run). The
outer sandbox still holds, and nothing inside can lift it. Any other refusal
stays a refusal. Landlock stacks, so
on Linux the inner sandbox applies as well. While the sandbox is applied the
launcher points stderr at `/dev/null`, because macOS prints its own refusal
there and the launcher reports every refusal itself.

## What a command may touch

| | What | Why |
|---|---|---|
| Read | everywhere (`/`) | a build reads compilers, headers, `/etc`, the toolchains |
| Read and write | the session's sources (`CapabilityContext::workspace_dirs`, the list the guards' `Paths` read) | the work |
| | the temp folder (`std::env::temp_dir()`), `/tmp`, `/private/tmp` | every build and test writes there |
| | `/dev` on macOS; `/dev/null`, `/dev/zero`, `/dev/full`, `/dev/tty`, `/dev/pts`, `/dev/shm` on Linux | `> /dev/null`, terminals |
| | the [folders a build writes](#folders-a-build-writes), where they exist | toolchains' caches |
| | each folder in `sandbox_writable` ([Settings](#settings)) | the user's own additions: a target folder outside the checkout (`$CARGO_TARGET_DIR` is not granted on its own: the program under test can live there) |
| | a worktree source's git directory and its repository's common one (`.git/worktrees/<n>`, `objects`, `refs`), when git's back-link from the repository names this worktree | `git add` and `git commit` in a worktree session. A `.git` file is text anyone can write; one that points anywhere else grants nothing |
| Never written | a `.lulu` folder at any depth under a source, there or not, and the Lulu home | lulu's own files ([approvals.md](approvals.md), "lulu's own files"): a project config in a subfolder is found by a lulu started there |
| | a source's `.git/config`, `.git/hooks`, `.git/modules` and every `config.worktree`, there or not, and a worktree's; the `.git` file itself where `.git` is not a folder | they make git run a program, or (the `.git` file) name what the next plan grants (`core.fsmonitor`, `core.hooksPath`, a filter, a hook), and git runs outside the sandbox: lulu's own `git status` (the app asks every 20 s), the user's next commit |
| Execute | everything readable | |

The denies are Seatbelt rules written after the grants (Seatbelt applies the
last matching rule), and they hold through a symlink or a hard link to the
path (both tested). Landlock has no deny inside a grant, so on Linux what
protects these paths is the guards' `Protected` set, as before the sandbox.
lulu's own git reads also pass `-c core.fsmonitor=false`.

A folder that does not exist when the command starts is not granted: nono
grants existing paths only. A denied path need not exist.

Because the root's `.git/config` is read-only, at a source's root
`git init`, `git config`, `git remote add` and `git push -u` (which records
the upstream) are refused; `git init` below the root (`cargo new demo`) and
every other git command work. Run those with `!` or turn the sandbox off.

**Two workspaces are refused outright**, because a sandbox that may write them
protects nothing: a source that is the disk's root or holds the home folder.
**A launcher the command could write is refused** too: lulu running from a
folder its commands may write (its own `target/` when it works on itself)
would let a command replace the program that sandboxes the next one. Run an
installed lulu there.

### Folders a build writes

Measured on macOS by running, inside the sandbox: `cargo new` then
`cargo build` and the program; `git init`, `git commit`, `git log` in a fresh
repository; `npm init` and `npm install left-pad`; `python3 -m venv` and the
venv's Python; and lulu's own test suites (`cargo test -p capability-io -p
agent -p lulu`). Each passed with this list and nothing else under `$HOME`:

| Under `$HOME` | Written by |
|---|---|
| `.cargo/registry`, `.cargo/git` | cargo's downloads and their checkouts |
| `.npm` | npm's cache |
| `.cache` | XDG caches (pip, uv, sccache and others) |
| `Library/Caches`, `Library/Logs` (macOS) | the macOS caches and logs a tool keeps |

`~/.cargo/bin` and `~/.rustup` are not: a program written there later runs
outside the sandbox (`cargo install`, a toolchain), which is the user's call
(`!cmd`). A toolchain `rust-toolchain.toml` asks for and you do not have is
installed with `!rustup toolchain install`.

## Credentials

With `sandbox_secrets` on (the default), a command may not read the user's
keys and logins, and does not see the variables that hold them. The guards
still ask before a line that names a secret file (`ReadSecret`): the sandbox
is the second lock, for what a script reads without saying so.

| Hidden under `$HOME` | What |
|---|---|
| `.ssh` | keys; `known_hosts`, `known_hosts2` and `config` stay readable, so `git push` over SSH works through the agent (`SSH_AUTH_SOCK`) |
| `.gnupg`, `.password-store`, `.local/share/keyrings`, `Library/Keychains` (macOS) | signing keys and password stores |
| `.aws`, `.azure`, `.config/gcloud`, `.gcloud`, `.kube`, `.vault-token`, `.terraform.d/credentials.tfrc.json` | cloud logins |
| `.docker/config.json`, `.git-credentials`, `.netrc`, `.config/gh`, `.config/hub`, `.config/op`, `.config/rclone`, `.s3cfg`, `.pgpass` | registry, git, GitHub, 1Password, storage and database logins |
| `.cargo/credentials.toml`, `.cargo/credentials`, `.pypirc`, `.gem/credentials` | package registry tokens |
| `.claude/.credentials.json`, `.codex/auth.json` | other coding agents' logins |
| the Lulu home | lulu's own config (search keys), sessions and logs |

Not `~/.docker` as a whole (Docker's socket lives there) and not `~/.npmrc`,
which holds settings every `npm install` reads: a token kept there stays
readable. A tool whose login is hidden (`aws`, `kubectl`, `gh`) fails inside
the sandbox; run it with `!` or turn credential hiding off for it.

Each hidden path is hidden as named and where a link sends it
(`~/.ssh -> /data/keys` hides `/data/keys`), under `$HOME` and under the
account's own home from the user database, which differ when a tool sets
`HOME` elsewhere. A readable `ssh` file must be a plain file: a
`known_hosts` that is a link to a key is not read.

**Variables.** Every command already runs without `config::SECRET_ENV_VARS`
and each provider's `api_key_env`. With credential hiding on, a command also
runs without `GH_TOKEN`, `GITHUB_TOKEN`, `GITLAB_TOKEN`, the AWS secrets,
`AZURE_CLIENT_SECRET`, `HUGGINGFACE_API_TOKEN`, `HF_TOKEN`, `NPM_TOKEN`,
`CARGO_REGISTRY_TOKEN`, `VAULT_TOKEN`, `OP_SERVICE_ACCOUNT_TOKEN`,
`ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`, every `*_API_KEY` and
`*_API_TOKEN` and Terraform's `TF_TOKEN_*` (`sandbox::is_secret_variable`).
A build that needs one (`GOOGLE_MAPS_API_KEY`) runs with credential hiding
off; a token kept in a shell start-up file is not hidden.

**How.** On macOS a Seatbelt deny of each hidden path comes after the read of
`/`, and an allow of each readable file after that (the last matching rule
wins). Landlock grants and never denies, so on Linux the reads are the disk
listed without the hidden paths (`sandbox::reads_without`): every folder and
file beside them, the folders that hold one split into their entries, a link
listed as what it lands on (`/bin -> usr/bin`). A folder made beside a hidden
path while the command runs is not readable to it, the split folders
themselves cannot be listed (`ls /`, `ls ~` fail), and a home with more than
1,000 entries beside its credentials is refused with a reason (turn
credential hiding off there). A writable folder that holds a hidden path (a
dotfiles repository as the workspace, `sandbox_writable: ~/.config`) is
refused on Linux, since Landlock's write includes read. **Not covered:** the
same home reached through another mount (a bind mount, `/run/host/home` in
toolbox, a snapshot tree) is read as any other folder.

## Settings

Each switch nono's sandbox has is a setting of the io capability, saved in the
Lulu home's `config.yaml` under `capabilities.io-local.configurations`, listed
under io in Settings › Capabilities (the TUI's `/capabilities`, the app's
Settings sheet) and set by `/sandbox` ([The command](#the-command)):

| Key | Label | Default | What nono does |
|---|---|---|---|
| `sandbox` | Sandbox | on | off runs commands without a sandbox |
| `sandbox_network` | Network | on | on is `NetworkMode::AllowAll`; off is `Blocked`: no connection, no DNS, no listening socket (`Operation not permitted`) |
| `sandbox_secrets` | Hide credentials | on | the credential files are unreadable ([Credentials](#credentials)) |
| `sandbox_processes` | Signal other processes | on | on is `SignalMode::AllowAll` and `ProcessInfoMode::AllowAll`: `kill` of a dev server started earlier; off is `Isolated`: a command signals only its own processes. Listing other processes (`pgrep`) is not limited on macOS; on Linux signal scoping needs Landlock 6 (kernel 6.12), and on an older kernel `/status` says off signals any process all the same |
| `sandbox_writable` | Also writable | empty | more folders a command may write, absolute, one per line, comma-separated or a YAML list (`~/` is the home folder). A relative path, a missing folder, the disk's root, the home folder or a folder that holds it or the Lulu home is left out (a sandbox that may write it protects nothing), and `/status` says so (`sandbox skips`) |

A value that is no switch (`maybe`, `2`) reads as the restrictive side: the
sandbox and credential hiding on, the network and signals to other processes
off. `true`, `false`, `yes`, `no`, `on`, `off`, `1` and `0` read in any case,
as Settings shows them.

The network is on by default because `cargo fetch`, `git push` and
`npm install` are what a coding shell does; off is for a repository you do not
trust. IPC is always `IpcMode::Full`: Python's `multiprocessing` and Node's
workers need POSIX semaphores.

```yaml
capabilities:
  io-local:
    configurations:
      sandbox_network: false
      sandbox_writable: ~/scratch, /Volumes/build
```

**The settings are global, not per session.** A change applies to every
session's next command through `configure` on the rebuild; the sandbox is not
a `LiveSetting`, and the kept-setting rule ([sessions.md](sessions.md)) does
not apply to it. A safety boundary one thread could lower for itself alone,
unseen by the others, would not be one.

**A project's config cannot set any of them.** Every key is in
`GLOBAL_ONLY` (`sdk/config/src/loader/project_overrides.rs`), as
`permission.mode` is: a cloned repository must not switch the sandbox off,
open the network, show it the user's credentials or widen what it may write.

**Bypass does not lift it.** The permission mode decides who is asked; the
sandbox decides what a command can reach.

`/status` has a `sandbox` row: `on (Seatbelt) · network on · credentials
hidden · signals any process` (with `also writable: N folders` when there are
any), `off` (said first, whatever the kernel allows), or why it cannot be on
here (`unavailable on Windows`, a kernel without Landlock).

On Linux, where Landlock cannot keep a path read-only inside a writable
folder, a Lulu home inside a writable folder (`--home ./x` in the workspace)
is refused: a command could otherwise write lulu's own config and turn the
sandbox off for the next one.

A host that isolates commands itself (`LocalIo::without_sandbox()`) is off
whatever the settings say.

## The command

`/sandbox`, the same in the TUI, ACP and the app (`agent::commands::sandbox`;
the frontends only map it):

| Form | Does |
|---|---|
| `/sandbox` | the TUI and the app open Settings › Capabilities on io; ACP says the state in `/status`'s words and the usage |
| `/sandbox on`, `off` | the master switch |
| `/sandbox network on\|off` | `sandbox_network` |
| `/sandbox secrets on\|off` (or `credentials`) | `sandbox_secrets` |
| `/sandbox processes on\|off` (or `signals`) | `sandbox_processes` |

A form waits for a turn in flight (a turn runs under the settings it started
with), then saves its switch as the default and the agent is rebuilt from it;
another lulu running takes it when it starts again. The
notice is `Sandbox network off. Applies from each session's next turn.` A
form it does not know answers its usage. On Windows every form answers
`The sandbox is unavailable on Windows: commands run without it.` and writes
nothing. `sandbox_writable` is a path list, set in Settings or the config.

## An approval widens the sandbox

When the user allows a `bash` call the guard asked about because it writes
or removes a path beyond the workspace, that one run may write the path
(`capabilities_core::sandbox::grant`, taken by the io capability for the call
with that id). Otherwise the approval would mean nothing: the kernel would
refuse what the user just allowed.

- **What is granted:** the targets of the findings that name a path written
  or removed (`overwrite`, `delete`, `permissions`), read as the shell reads
  them (`~` is the home folder, a quoted `'~/x'` is not, a relative path
  starts at the shell's folder): the path where it is there; for one that is
  not there yet, that path alone on macOS (a Seatbelt rule names it) and its
  folder on Linux (Landlock grants only what is there). Any approval is a
  write: approving a delete or a `chmod` lets the run rewrite the file too.
- **Never through a link a user could have made:** a target with any link
  on its way not owned by root widens nothing (`~/.cache/x -> ~/.zshrc`, or a
  link an earlier approved run left at the approved path), so the path the
  user approved is the path written. The system's own links (`/tmp`, `/var`,
  `/etc` on macOS) are root's; a user's own dotfile links fail safe: the
  approval runs without the grant. On macOS a new file is granted as a regular
  file only, so the run cannot make a link there either.
- **Never:** the disk's root, the home folder or a folder that holds it, the
  launcher, or a path the plan keeps read-only or hidden (the `.lulu` folders, the Lulu home,
  a repository's config and hooks, the credentials). The run says so on its
  last line: `[sandbox] the sandbox kept <path> read-only, approval or not`.
- **For that run alone.** The grant is kept for the call's id and its exact
  line, and every `bash` run takes the session's grants first thing, before
  any refusal, so none waits for a later call that reuses an id. The next
  call asks again. A call the user denied, a call the gate let run
  without asking (it named nothing beyond the workspace) and every tool but
  `bash` grant nothing. A deferred call approved later (`Decision::Approve`)
  is judged again for its findings and granted the same way.

Codex runs an approved command outside its sandbox altogether; granting the
named paths is tighter.

## A refusal is readable

A command the sandbox refused fails with the shell's `Operation not
permitted` and nothing else, which a weak local model reads as a flaky
command and retries, or escalates. So when a sandboxed command exits non-zero
with a permission refusal in its last 20 lines (`Operation not permitted`,
`Permission denied`, `Read-only file system`, `EPERM`, `EACCES`; not `ssh`'s
`Permission denied (publickey)`, which is the server's), or, with the network
off, a name that did not resolve, its result
carries one more field, `sandbox`: what the sandbox lets a command do, in the
same words every time (`sandbox::allowed_words`), and that a write elsewhere
needs the user's approval, naming the path. A command that ran outside the
sandbox, or that failed for another reason, has no such field. It is a
structural guard ([weak-model-guards.md](weak-model-guards.md)), not a
prompt rule.

## When it cannot be applied

**Fail-safe, never fail-open** (GUIDELINES). With the sandbox on, a command it
cannot be applied to does not run: no Landlock in this kernel, a profile
Seatbelt refused, no launcher in this program, a workspace or launcher refused
above. The result is:

```
denied: the sandbox could not be applied (<reason>), so no command can run in this session. Do not call `bash` again. `read`, `text_search`, `edit` and `write` still work. If the task needs a command, say so in your answer.
```

The model reads it, not the user, so it names what the model can still do and
no command it cannot run. It used to name `/sandbox off`, and in a
Terminal-Bench trial under qemu emulation (no Landlock syscalls) a weak model
typed `/sandbox off git status` and the like as shell lines, six times among
25 refused calls, until the loop guard ended the turn (#761). Turning the
sandbox off stays the user's setting: `/sandbox`, Settings › Capabilities, or
`sandbox: false` in the config, the one way for a one-shot run; `/status`
says when it cannot be applied.

Claude Code's sandbox warns and runs the command without it by default; lulu
does not. Windows is the one exception, said in its settings, its command and
`/status`.

## Limits

What the sandbox does not stop, so that nothing on this page reads as more
than it is:

- **The build caches are written by commands and read later outside them.**
  A command could change a crate's source in `~/.cargo/registry/src` or a
  checkout in `~/.cargo/git`, which cargo does not check again, and a later
  build in your own terminal runs it. They stay writable because every build needs them.
- **With the network on, a command reaches local sockets**: a Docker daemon,
  a tmux server, `ssh-agent` (`SSH_AUTH_SOCK` stays in the environment, so
  `git push` over SSH works). Those can start programs outside the sandbox.
  Turn the network off for a repository you do not trust: nono then blocks
  every socket.
- **The plugins' egress proxy is on loopback** ([plugins.md](plugins.md#the-egress-proxy)),
  so with the network on a command can reach it too. That gains it nothing:
  the proxy allows less than the direct network a command already has. With
  the network off, the kernel refuses the proxy's port like every other
  socket (`the_network_setting_cuts_the_network` connects to `127.0.0.1`).
  A sandbox mode that lets a command reach some loopback ports must never
  grant the proxy's.
- **Programs that start others for you are refused on macOS**: Launch
  Services (`open`, `open -a`) and Apple Events (`osascript` telling another
  app to run something), by denying their Mach services. Other Mach services
  stay reachable, as every macOS program needs them.
- **Linux**: no deny inside a grant (above), so a command may write a source's
  `.git` file there; the back-link check keeps what that grants to what the
  command could write already. On a kernel whose Landlock is older than ABI 3,
  `truncate` outside the grants is not refused.
- **setuid programs do not run on macOS** (`ps`, `top`, `sudo`, `login`,
  `crontab`): macOS does not let a sandboxed process `exec` one (`operation
  not permitted: ps`), whatever the profile allows; Codex's Seatbelt sandbox
  has the same limit. `pgrep` and `kill` are not setuid and work.

## Platforms

| Platform | Mechanism | Notes |
|---|---|---|
| macOS | Seatbelt (`sandbox_init`) | every row above |
| Linux | Landlock, kernel 5.13+; TCP filtering from 6.7 | `.lulu` and the Lulu home are not denied inside a writable source (see above) |
| Windows | none | nono has no Windows backend (nolabs-ai/nono#2000, NEP-0005). Commands run without a sandbox, whatever the settings say, and the settings, `/sandbox` and `/status` say `unavailable on Windows`. Re-checked by camiloazula/lulu-coding-agent#712 |

`nono` is a Unix-only dependency of `capability-io`
(`[target.'cfg(unix)'.dependencies]`): its library does not compile for
Windows. The module's Windows stand-ins keep the same signatures, and
`--cfg lulu_no_sandbox` builds them on a Mac or Linux: `just no-sandbox`, in
the gate, compiles that path and runs the tests of `capabilities-core`,
`capability-io` and `agent` on it (commands run without a sandbox, `/sandbox`
answers that it is unavailable). A real Windows target is not built here: a
`cargo check` for it stops in tree-sitter's C build scripts, which need
Windows' headers.

## Left for later

- Network through a proxy that allows a domain once the user approves it, with
  credentials injected outside the sandbox (nono-proxy; needs nono's
  supervised mode). It must not grant the plugins' egress proxy's port
  ([Limits](#limits)).
- Memory and process ceilings (`ResourceLimits`: Linux cgroups, supervised
  mode).
- The sandbox under MCP stdio servers and a browser plugin's Chrome.
