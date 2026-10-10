# Tool metadata

Every tool lulu builds describes its arguments and its result to the model
with derived, attribute-only metadata. This page is the rule as the code
enforces it.

## The derives

- `#[derive(ToolArgs)]` marks a tool's arguments; `#[derive(ToolResult)]`
  marks the payload inside a tool's result envelope (`ToolResponse<T>`).
- Both derive on a non-generic struct with named fields. Each field needs
  `#[field(description = "...")]`. A field without one is a compile error, and
  so is a `#[field]` with an empty description. `#[field]` also takes `min`,
  `max` and `default`, which feed the schema.
- The traits (`capabilities_core::ToolArgs`, `capabilities_core::ToolResult`)
  are sealed: they have a hidden supertrait, `sealed::Sealed`. The derives
  implement it for a tool's own types. Inside `capabilities-core` it is also
  implemented by hand for `ToolResponse<T>` and `RawEnvelope<T>`, so the result
  envelope and the pass-through envelope are results too. The seal is not for
  use by hand anywhere else.
- `#[tool]` requires its argument type to be `ToolArgs` and the `Ok` type of
  its return to be `ToolResult`. A tool built by hand, such as
  `history_lookup`, makes the same compile-time check itself.

## Where the model-facing text lives

- A field's text is its `#[field(description)]`. A struct or enum's text is
  `#[schemars(description = "...")]` on the item; on an enum, each variant with
  text carries its own.
- Rustdoc (`///`) is for developers. The derive does not copy doc comments
  into the schema, and where a schemars description is present it wins over
  rustdoc, so a doc comment is never what the model reads.

## What is sent, and what is snapshotted

- `#[tool]` sends the model only the argument schema, as the tool's
  parameters. The result schema is not sent with the tool.
- Each result schema is recorded in a golden snapshot, so a change to
  model-facing text shows in the PR diff. The capabilities with built-in tools
  keep a `golden_schemas` test (`src/golden_schemas.rs`) that compares its tools'
  argument and result schemas with `tests/golden/<name>.json` through
  `capabilities_core::check_golden`.
- To update a snapshot after an intended change, run
  `UPDATE_GOLDEN=1 cargo test -p <crate> golden_schemas`, then review the diff.
  Never regenerate a snapshot to hide a diff; fix the cause.

## One meaning of `code`

The envelope's `code` (`ToolCode`) means one thing for every tool:

- `ok`: the call ran and `data` is the whole result.
- `truncated`: the call ran and succeeded, but its payload was capped, so
  `data` is only part of the result. Every capped payload is `truncated`: a
  hit limit reached, an output or excerpt clamp, a capture cap, a listing cut
  short, a body cut at its load-time size limit.
- `error`: the call did not succeed. It wins over `truncated`: a failed call
  that still carries partial `data` (a command that exited non-zero) is `error`.

A flag in `data` may repeat the code where a consumer or the model reads it
(`truncated` on `bash`, `text_search`, `ast_search`, `write`, `edit`,
`web_fetch`). The flag and the code must agree; a test pins the code of a
clamped result for each tool that can clamp. A frontend (TUI, ACP, one-shot)
shows `truncated` as it shows `ok`: a success, with the `data` it carries.

Tools that can cap their payload, and what they return when they do:

| Tool | Cap | Code |
| --- | --- | --- |
| `bash` | output clamped to a head and a tail | `truncated` (exit 0); `error` with its `data` (non-zero exit) |
| `read` | large file's head and tail; unranged file over the read cap (no content); a range over the excerpt budget; a directory over 200 entries | `truncated` |
| `text_search`, `ast_search` | hit limit reached | `truncated` |
| `repo_map` | a pattern reached `limit_per_pattern` | `truncated` |
| `write`, `edit` | before/after capture over `MAX_CAPTURE_CHARS` (the write itself is complete) | `truncated` |
| `use_skill` | skill body cut at load (`MAX_SKILL_BODY_BYTES`); support file over 64 KiB | `truncated` |
| `history_lookup` | more journal matches than it lists | `truncated` |
| `web_fetch`, `browser`, `vision` | content, page text or reply capped | `truncated` |

Checked and not capped: `web_search` (ddg, exa, tavily, langsearch: the result
count is the caller's `max_results`, not a payload cap), `detect_languages`,
the `mcp` management tools (server results pass through whole), and the
`code` tools (they forward the io backend's envelope unchanged, so they inherit
its code).

Each result field's description says what the model should do with it, above
all for the interpretive fields: `truncated` says the rest was not seen and how
to get it, `total_bytes` says how to measure the omitted part, `key_lines` says
to start from them on a failure, and `inspection_hint` names the structured tool
to use next time. The envelope's `summary` is orientation only; facts come from
`data`.

## Exemptions

- **MCP proxy tools** (`mcp__<server>__<tool>`) take their schema from an
  external server, so they are exempt from the derives. Their parameters are the
  server's schema; a property with no description is filled in from its
  `title`, else its name (`backfill_param_descriptions`,
  `capabilities/mcp/src/dynamic_tools.rs`), and `check_tool_metadata` still
  checks that every parameter has one. The exemption is tested in
  `proxy_tool_is_built_from_the_server_schema_without_the_derives`.
- **The MCP capability's own management tools** (`mcp_list_servers`,
  `mcp_list_tools`, `mcp_call_tool`, and the rest) are not exempt. They are
  `#[tool]` methods with derived arguments and results, and they are in the
  MCP golden snapshot.

## Results that pass a backend's answer through

The code tools (`capabilities/code`) forward the io backend's answer as it
was received, wrapped in `capabilities_core::RawEnvelope<T>`. `RawEnvelope`
takes its schema from the envelope `T` names: for the code tools `T` is
`serde_json::Value`, so `RawEnvelope`'s own schema is `ToolResponse<Value>`. Its
value is not checked against that schema, so a backend answer of any shape
reaches the model unchanged. The golden snapshot for those tools records the
io backend's envelope (the `ToolResponse` of the io types), not `RawEnvelope`'s
schema.
