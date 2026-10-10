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
  are sealed: they have a hidden supertrait that only the derive implements.
  The derive is the way to get them; the seal is not for use by hand.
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

## Exemptions

- **MCP proxy tools** (`mcp__<server>__<tool>`) take their schema from an
  external server, so they are exempt from the derives. Their parameter
  descriptions are backfilled from the server's schema
  (`capabilities/mcp/src/dynamic_tools.rs`), and `check_tool_metadata` still
  checks that every parameter has one.
- **The MCP capability's own management tools** (`mcp_list_servers`,
  `mcp_list_tools`, `mcp_call_tool`, and the rest) are not exempt. They are
  `#[tool]` methods with derived arguments and results, and they are in the
  MCP golden snapshot.

## Results that pass a backend's answer through

The code tools (`capabilities/code`) forward the io backend's answer as it
was received, wrapped in `capabilities_core::RawEnvelope<T>`. `RawEnvelope`
takes its schema from the envelope `T` names (`ToolResponse<T>`), but its
value is not checked against that schema, so a backend answer of any shape
reaches the model unchanged. The snapshot for those tools records the
envelope, which the io backend produces.
