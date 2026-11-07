# The sandbox

The model's shell commands run in an OS sandbox: Seatbelt on macOS, Landlock
on Linux, through the [`nono`](https://crates.io/crates/nono) crate. The kernel
refuses what a command may not touch, whatever the command line said. Windows
has no sandbox yet ([Platforms](#platforms)).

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
| MCP stdio servers, the browser capability's Chrome | no (not yet: [Left for later](#left-for-later)) |

## How it is applied

lulu never sandboxes its own process: a sandbox cannot be lifted once applied,
and the frontend has to go on writing its sessions, config and logs. The child
is lulu's own program started again in launcher mode
(`capabilities/io/src/sandbox.rs`):

1. `Inner::bash` builds a **plan** (`sandbox::Plan`: the program and its
   arguments, the folders the command may read and write, the network, the
   processes) and starts `std::env::current_exe()` with the plan in
   `LULU_SANDBOX_PLAN`, the same working directory, pipes, process group and
   scrubbed environment as before.
2. The launcher turns the plan into nono's `CapabilitySet`, calls
   `Sandbox::apply_auto`, removes `LULU_SANDBOX_PLAN` from the environment,
   sets `LULU_SANDBOXED=<mechanism>` and `exec`s `$SHELL -c <command>`. The
   shell replaces the launcher: same pid, so the timeout, the kill of the
   process group and `kill_on_drop` hold as before.
3. A launcher that cannot apply the plan never `exec`s. It writes
   `\x1elulu-sandbox: <reason>` first on stderr and exits 125, and the call's
   result is the refusal below. A command that exits 125 on its own is not read
   as one: the record separator starts the launcher's line and no other.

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
Its launcher then runs the command under the sandbox it is already in: only
when its refusal is that one and `LULU_SANDBOXED` says a lulu launcher set it
up. The outer sandbox still holds, and nothing inside can lift it. Any other
refusal, or one outside a lulu sandbox, stays a refusal. Landlock stacks, so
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
| | `$CARGO_TARGET_DIR`, when it is set | a target folder outside the checkout |
| | each folder in `sandbox_writable` ([Settings](#settings)) | the user's own additions |
| Never written | each source's `.lulu`, the Lulu home | lulu's own files ([approvals.md](approvals.md), "lulu's own files") |
| Execute | everything readable | |

The `.lulu` folders and the Lulu home are denied inside a writable source with
a Seatbelt rule written after the grants (Seatbelt applies the last matching
rule). Landlock has no deny inside a grant, so on Linux what protects them is
the guards' `Protected` set, as before the sandbox.

A folder that does not exist when the command starts is not granted: nono
grants existing paths only.

### Folders a build writes

Measured on macOS by running, inside the sandbox: `cargo new` then
`cargo build` and the program; `git init`, `git commit`, `git log` in a fresh
repository; `npm init` and `npm install left-pad`; `python3 -m venv` and the
venv's Python; and lulu's own test suites (`cargo test -p capability-io -p
agent -p lulu`). Each passed with this list and nothing else under `$HOME`:

| Under `$HOME` | Written by |
|---|---|
| `.cargo/registry`, `.cargo/git` | cargo's downloads and their checkouts |
| `.rustup` | a toolchain `rust-toolchain.toml` asks for |
| `.npm` | npm's cache |
| `.cache` | XDG caches (pip, uv, sccache and others) |
| `Library/Caches`, `Library/Logs` (macOS) | the macOS caches and logs a tool keeps |

`~/.cargo/bin` is not one: `cargo install` writes a program that later runs
outside the sandbox, which is the user's call (`!cmd`, or an approval).

## Settings

The sandbox is on, with every feature, for every command. Its switches (the
sandbox itself, the network, credentials, processes and more writable folders)
are settings of the io capability: camiloazula/lulu-coding-agent#706.

## When it cannot be applied

**Fail-safe, never fail-open** (GUIDELINES). With the sandbox on, a command it
cannot be applied to does not run: no Landlock in this kernel, a profile
Seatbelt refused, no launcher in this program. The result is:

```
denied: the sandbox could not be applied (<reason>), so the command was not run. `/sandbox off` runs commands without it; that is the user's choice, not a retry.
```

Claude Code's sandbox warns and runs the command without it by default; lulu
does not. Windows is the one exception, said in its settings, its command and
`/status`.

## Platforms

| Platform | Mechanism | Notes |
|---|---|---|
| macOS | Seatbelt (`sandbox_init`) | every row above |
| Linux | Landlock, kernel 5.13+; TCP filtering from 6.7 | `.lulu` and the Lulu home are not denied inside a writable source (see above) |
| Windows | none | nono has no Windows backend (nolabs-ai/nono#2000, NEP-0005). Commands run without a sandbox, and the setting, `/sandbox` and `/status` say `unavailable on Windows`. Re-checked by camiloazula/lulu-coding-agent#712 |

`nono` is a Unix-only dependency of `capability-io`
(`[target.'cfg(unix)'.dependencies]`): its library does not compile for
Windows. The module's Windows stand-ins keep the same signatures.

## Left for later

- Network through a proxy that allows a domain once the user approves it, with
  credentials injected outside the sandbox (nono-proxy; needs nono's
  supervised mode).
- Memory and process ceilings (`ResourceLimits`: Linux cgroups, supervised
  mode).
- The sandbox under MCP stdio servers and the browser's Chrome.
