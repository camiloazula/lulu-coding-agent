# redact-paths

A complete [Agent Plugins 1.0.0](https://agent-plugins.org/specification)
plugin, and the one lulu's own tests install and run. It does two small things:

- After a tool runs, it writes your home folder as `~`: `/Users/me/app/main.rs`
  becomes `~/app/main.rs`, so the model never reads your user name. lulu's
  file tools read `~` as the same folder, so the model can still use the path.
  Another user's home folder stays as it is, since `~` would be the wrong one.
- Before a `bash` call, it refuses `rm` with both a recursive and a force flag
  (`-rf`, `-fr`, `-r -f`, `--recursive --force`). The model is told why.

The refusal is a habit guard, not a sandbox. It does not catch `find -delete`,
`git clean`, a script, an alias or a variable that holds `rm`, `\rm`, or
shortened flags (`--rec --for`). It also refuses a command that only mentions
`rm -rf`, such as `echo rm -rf`.

## What is in the folder

| Path | What it is |
|---|---|
| `plugin.json` | The manifest: `$schema`, `name`, `version`, `description`, `license` |
| `skills/path-hygiene/SKILL.md` | A skill that tells the model to write `~` and delete without `rm -rf` |
| `mcp.json` | MCP servers: none, which the spec allows |
| `dev.lulu/hooks.json` | lulu's hooks: `after_tool`, and `before_tool` for `bash` |
| `dev.lulu/hook/` | The hook program, a small Rust crate (`redact-paths-hook`) that needs only `serde_json` |

The writing for plugin authors is [docs/plugins.md](../../../docs/plugins.md).

## What another client loads

Codex, Cursor or Copilot read `plugin.json`, the skill in `skills/`, and the
servers in `mcp.json` (none here). They ignore `dev.lulu/`, which belongs to
lulu. In another client this plugin is a single skill.

## Build and install

`hooks.json` names the program `./dev.lulu/bin/hook`. The repository does not
hold a binary, so build it and put it there:

```sh
cargo build -p redact-paths-hook --release
mkdir -p examples/plugins/redact-paths/dev.lulu/bin
cp target/release/redact-paths-hook examples/plugins/redact-paths/dev.lulu/bin/hook
lulu plugin add examples/plugins/redact-paths
```

`lulu plugin add` copies the folder to `~/.lulu/plugins/redact-paths`, then
runs the check: it asks the program which hooks it implements and runs each one
once. Add `--project` to install it in the current project instead. Then only
the files are checked, since the program runs nothing until you trust the
plugin, and it asks before it loads.

The folder also holds the crate's sources, which `add` copies along. A plugin
of your own would ship only the built program.

## Tests

`cargo test -p redact-paths-hook` runs the program's unit tests, which also
read its replies with lulu's own types. Then it installs the example into a
temporary home and runs a turn through the real run loop with a scripted
model: the gate refuses `rm -rf build` and shows the model why, `ls` goes
through, and a file that names your home folder reaches the model with `~`.
