# Proposal: a calmer Plugins page

Status: proposal, 2026-11-24, accepted and built the same day in one PR. It
amended [app.md](app.md) §10 ("Settings › Plugins" and the key boxes), the
boards `app-plugins`, `app-plugins-empty` and `app-plugins-keys`, and the row
model in `capability_plugins::sheet`. What changed on the way from this page
to the code:

- The `Needs key` pill is not composed in `agent`: `Entry::pill` takes the one
  fact it needs (`needs_key`, from `agent::server_keys::missing_notice`), so
  the order of the pills stays in one place and no crate learns a new
  dependency. It is quiet while the plugin is off.
- `Entry::detail` is unchanged (the terminal draws it); the app reads
  `Entry::folder`, which already was the plugin's own folder.
- In the plugin's card the **Key** line has no label over its box, so the
  empty box names the key (`Brave Search API key`); on the MCP servers and Web
  search pages, where a label names it, the box says `Paste the key`.
- The line under a key's box is one colour (`err` when the server cannot be
  called without the key, `hint` otherwise), not two.
- The terminal and ACP say the same new words for parts (`1 skill · loads
  once trusted`); nothing else of theirs changed. The words promise nothing
  the plugin's own switch cannot keep: with the plugins capability off they
  are `not loaded`.
- The pills' order is `Check failed`, `Asks before it loads`, `Needs key`: a
  plugin that asks says that first, since its key is of no use until it
  loads.
- A plugin with no switch (rejected, shadowed) has a **State** line in its
  card that says why in full; its row's one line cuts a long reason.
- `outside the OS sandbox: <why>` is a muted line under the command, not a
  pill (the reason is a sentence), and what the loader found sits under
  **Contains**, not split between it and **Runs** (a finding does not say
  which part it is about).
- The row is 54 px (two lines of text and its padding), not 48.

## What is wrong today

Seen on a page with the registry's plugins installed, off, and opened:

1. **Each fact is said several times.** `Off` is the pill, the first word of
   the detail line and the switch. `key missing: Brave Search API key` is the
   end of the description, the box's placeholder and the red line under the
   box, under a label that already reads `Brave Search API key`. `(not loaded)`
   is said once per part on one line.
2. **The most useful word is the first one cut.** The missing key is appended
   to the description, which ends in an ellipsis: the row shows `· key…`.
3. **The tile says nothing.** Every registry plugin is `lulu-…`, so every tile
   is a 48 px `L`.
4. **The opened row has no shape.** State, folder, buttons, a form field, a
   command line and counts are one stack of grey lines with no labels, no edge
   and nothing that says where one plugin ends and the next begins.
5. **A command line is set as prose.** Chrome's seven flags wrap over four
   lines in the UI face and break inside a flag.
6. **Red is spent on the wrong thing.** `Remove…` is red on every opened row,
   so the one red that matters (a failed check, a missing key) does not stand
   out.

## The proposal

### The row

- **Tile**: 32 px, radius 8, with two letters: the first letter of the name's
  first two `-` segments (`lulu-brave` is `LB`, `redact-paths` is `RP`, `turn`
  is `T`). The tint stays the stable hash of the name. A pure function of the
  name, so it never changes as plugins come and go.
- **One state, said once.** The switch says on and off: the `Off` pill goes,
  and a plugin that is off has its name in `muted`. The pill is kept for what
  the switch cannot say, the most urgent first: `Check failed`, `Needs key`,
  `Asks before it loads`, `Shadowed`, `Not supported`.
- **`Needs key`** is a pill (`Attention`), not words appended to the
  description, so it is never cut. The description is the description only.
- The row is 48 px high as today (two lines of text), the pointer lights it and
  a click opens it.

### The opened row

The row and its detail become one card (`surface`, a `line` border, radius
10), so an opened plugin has an edge. The detail is a grid, a 72 px label
column in `hint` and the value beside it, indented under the name. Only the
rows a plugin has are drawn, in this order:

| Label | Value |
|---|---|
| **Trust** (project plugins) | `Asks before it loads` or `Loads without asking`, with **Trust** or **Untrust** at the right |
| **Key** (one per key owed) | the masked box, its placeholder `Paste a <label>`; under it the state once: `Missing` in `err` or `Set` in `muted`, then the address to get one in `hint`; **Forget** beside a kept key |
| **Hooks** | one line per hook as today; a failed check and a refused entry in `err` |
| **Runs** (one per server) | the server's name with its guards as quiet pills (`egress proxy`, `outside sandbox`), then its command line in the code face on `sunk`, wrapping between arguments |
| **Contains** | `1 skill · 1 server`, and once, when the agent does not read them, `· loads when switched on` (or the loader's reason) |
| **Folder** | the plugin's own folder (`~/.lulu/plugins/lulu-brave`), with **Reveal** and **Remove…** at the right |

- **`Remove…` is a plain button.** The question it asks on the row keeps its
  red **Remove**. Red on this page then means something is wrong.
- The loader's findings stay muted lines under the row they are about (a
  server's under **Runs**, a skill's under **Contains**).

### The key box, on all three pages

`keys.rs` draws the same box under Plugins, MCP servers and Web search, so the
fix is made once: the label names the key, the placeholder asks for it, and the
line under the box says its state in one word. `/status` and the terminal keep
`key missing: Brave Search API key`, where there is no label beside it.

## What changes in the SDK

The page maps nothing itself today, and that stays true:

- `sheet::Entry::pill` drops `Off` and gains `Needs key`. The key state is
  `agent::server_keys`'s, so the pill that knows about keys is composed in
  `agent` (one function, the three frontends call it), not in the app.
- `Entry::server_lines: Vec<String>` becomes rows (`name`, `command`,
  `guarded`, `outside`) with a `words()` that gives today's line, which the
  terminal and ACP's listing keep.
- `Entry::parts_words` says `not loaded` once.
- `Entry::detail` gives the plugin's own folder; the state words it carried
  are the Trust row's.

## Not proposed

- No accordion: several plugins may stay open, as today.
- No icons from the registry: a manifest has none, and the two letters are
  enough to tell rows apart.
- No change to the header, the Add and New panels, or the registry's rows
  beyond the tile.
