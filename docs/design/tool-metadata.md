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
- `#[tool]` takes `guards(reads = "path", writes = "path", address = "url",
  command = "command", text = "text")`: the arguments a guard reads before a
  call runs and what each holds (`model::GuardedArg`, on `ToolDef::guarded`,
  never serialized): a path the call reads or writes, an address, a shell
  line, text that leaves the machine. The run loop puts a tool's declaration on the call's context
  (`CapabilityContext::call_guarded`), and the permission gate judges the
  call by it, each argument with the matching guard, instead of by the
  tool's name ([Approvals](approvals.md)). `web_fetch`
  and Exa's `find_similar` declare their `url`, `describe_image` its `path`;
  a capability's own tests pin its declaration.
  An MCP server's tool declares nothing, so its arguments are read by key.
- `#[tool]` takes `display_only(before, after)`: the keys of the result's
  `data` that a frontend shows and the model has no use for
  (`ToolDef::display_only`, never serialized). The run loop sends the
  frontends the whole result (`RunEvent::ToolEnd`), then puts the result
  without those keys in the model's history
  (`capabilities_core::model_body`, [below](#what-the-model-reads)); the journal line and the
  result's provenance are taken from the whole result, and the spill
  threshold and the redundant-result guard see what the model sees. `write`
  and `edit` declare `before`, `after` and `truncated`, the copies of the
  file their diff is drawn from, so the model never reads a file twice
  because it changed it: an edit of a 10 KB file cost the model about 5,500
  tokens and costs about 80 (Nemotron 3.5 Lightning's tokenizer,
  2026-11-06). The bad-model suite pins it
  (`an_edits_diff_copies_reach_the_frontend_and_not_the_model`).

## What the model reads

A tool returns its envelope pretty-printed (`ToolResponse::to_json`), and the
run loop hands that to the frontends. The model reads it compact, on one line
(`capabilities_core::model_body`, which also drops the display-only keys): the
indentation and line breaks of a pretty envelope are tokens with nothing in
them. A result over the spill threshold is written to its spill file pretty
(`capabilities_core::spill_body`), so `read` can page it by line, and the
model's view is that file's head and tail. The threshold is measured on the
compact body.

`read` and `repo_map` are never spilled
(`ToolIdentity::bounds_its_own_result`): each bounds its own result to
`MAX_EXCERPT_CHARS`, the most a `read` shows at once, and a spill would show
the model a head and a tail it cannot page to the part it wanted.

A result made of many alike items carries them as text lines in one string
field, not as an array of objects, whose keys and quotes the model reads once
per item:

| Tool | Field | One line |
| --- | --- | --- |
| `repo_map` | `map` | `file: name:line, name:line, …`, one row per file |
| `repo_map` | `directories` | `directory: N files, M symbols`, when the map is folded |
| `text_search` | `hits` | `file:line: text`, unindented; with `context`, `file-line- text` around it, indented, and `--` between groups |
| `ast_search` | `hits` | `file:line: code`, or `file:line-end: code` for a match over several lines, its whitespace run together |

A hit in test code reads `file:line [test]: text`. The counts and flags beside
the lines (`count`, `truncated`, `file_count`, `symbol_count`) stay fields, so
a check such as grounding's R10 reads them as numbers. For Rust, `repo_map`
lists no `impl` blocks and no `pub const`s: an `impl $T` capture named the
trait of a trait impl, a row that read as a definition the file does not
hold, and constants were a third of the map's tokens for names a question
rarely starts from (`text_search` finds one). A TypeScript or JavaScript
`export const` stays, since that is how those languages export a function.

Measured on Nemotron 3.5 Lightning's tokenizer through oMLX's
`count_tokens` (2026-11-06), what the model reads:

| Result | Before: pretty JSON, items as objects | After: compact JSON, items as lines |
| --- | --- | --- |
| `repo_map` of `sdk/agent/src` | folded to 23 directories: 808 (the 820-symbol file list it folded, `impl` rows and constants in it, 31,836) | the whole map, 435 symbols in 88 files: 3,575 |
| `text_search`, 60 hits | 3,315 | 1,985 |
| `ast_search`, 60 hits | 7,171 | 3,903 |
| `bash`, a failed build of 65 lines | 1,514 | 1,460 |
| `read`, 267 lines | 4,109 | 4,078 |

Most of the saving is the item lines: the same 60 hits as objects cost 2,530
compact.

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
  hit limit reached, an output or excerpt clamp, a listing cut short, a body
  cut at its load-time size limit. A cap on what only a frontend is shown (the
  copies a diff is drawn from) is not one: the model's `data` is whole.
- `error`: the call did not succeed. It wins over `truncated`: a failed call
  that still carries partial `data` (a command that exited non-zero) is `error`.

A flag in `data` may repeat the code where a consumer or the model reads it
(`truncated` on `bash`, `text_search`, `ast_search`, `web_fetch`). The flag and the code must agree; a test pins the code of a
clamped result for each tool that can clamp. A frontend (TUI, ACP, one-shot)
shows `truncated` as it shows `ok`: a success, with the `data` it carries.

The system prompt's `# Tool results` section (`sdk/agent/src/prompts/SYSTEM_INSTRUCTIONS.md`) explains these codes once, before the model's first call, so no tool's description has to; a test pins it to the `ToolCode` variants.

Tools that can cap their payload, and what they return when they do:

| Tool | Cap | Code |
| --- | --- | --- |
| `bash` | output clamped to a head and a tail | `truncated` (exit 0); `error` with its `data` (non-zero exit) |
| `read` | large file's head and tail; unranged file over the read cap (no content); a range over the excerpt budget; a directory over 200 entries | `truncated` |
| `text_search`, `ast_search` | hit limit reached | `truncated` |
| `repo_map` | a pattern reached `limit_per_pattern`; a map too large to list even by directory, cut at a row | `truncated` |
| `write`, `edit` | nothing the model reads: the before/after copies for the frontend's diff may be cut at `MAX_CAPTURE_CHARS` (`truncated` in `data`, display-only), and the write itself is complete | `ok` |
| `use_skill` | skill body cut at load (`MAX_SKILL_BODY_BYTES`); support file over 64 KiB | `truncated` |
| `history_lookup` | more journal matches than it lists | `truncated` |
| `web_fetch`, `vision` | content or reply capped | `truncated` |

Checked and not capped: `web_search` (ddg, exa, tavily, langsearch, and a
plugin's alias: the result count is the caller's `max_results`, not a payload
cap), `detect_languages`,
the `mcp` management tools (server results pass through whole), and the
`code` tools (they forward the io backend's envelope unchanged, so they inherit
its code).

Each result field's description says what the model should do with it, above
all for the interpretive fields: `truncated` says the rest was not seen and how
to get it, `total_bytes` says how to measure the omitted part, and
`inspection_hint` names the structured tool to use next time. `bash` carries
no separate list of its error lines, which would repeat lines of `output`. The envelope's `summary` is orientation only; facts come from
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
  MCP golden snapshot. `mcp_list_tools` answers with a line for each tool and
  no schemas, so a server of thirty tools stays under the offload threshold; a
  call that names one tool also gets its input schema. A server that fails is
  named under `failed` and the others are still listed.

## Canonical tools

`web_search` is a canonical tool: its arguments, description, flags, display
and result range are one contract in `capabilities-core`
(`capabilities_core::WEB_SEARCH`, a `ToolContract<WebSearchArgs>`), and every
tool of that name is built from it. The in-tree DuckDuckGo tool says
`#[tool(contract = capabilities_core::WEB_SEARCH)]`, which takes the name,
description, schema, flags and display from the contract and refuses any of
them beside it; its argument type must be the contract's or it does not
compile. A plugin's alias of the name ([plugins.md](plugins.md#canonical-tools))
is published by the MCP capability with the same definition
(`CanonicalTool::tool_def`) and flags (`CanonicalTool::conform`), so it is not
exempt the way an `mcp__` proxy tool is: it carries the contract's metadata,
pinned by `sdk/capabilities-core/golden/canonical_tools/web_search.json` and
by the tests that compare both tools with the contract
(`the_tool_is_the_web_search_contract` in `capability-web-search-ddg`,
`the_alias_is_the_contract_and_its_call_is_renamed_for_the_server` in
`capability-plugins`). The keyed in-tree backends (Exa, Tavily, LangSearch)
keep their own `#[tool]` text and ranges until they are removed.

## Results that pass a backend's answer through

The code tools (`capabilities/code`) forward the io backend's answer as it
was received, wrapped in `capabilities_core::RawEnvelope<T>`. `RawEnvelope`
takes its schema from the envelope `T` names: for the code tools `T` is
`serde_json::Value`, so `RawEnvelope`'s own schema is `ToolResponse<Value>`. Its
value is not checked against that schema, so a backend answer of any shape
reaches the model unchanged. The golden snapshot for those tools records the
io backend's envelope (the `ToolResponse` of the io types), not `RawEnvelope`'s
schema.

## A `bash` call the sandbox refused

A command the OS sandbox refused a permission (it exited non-zero with
`Operation not permitted`, `Permission denied` or the like in its last lines)
has a `sandbox` field in its `data`: what the sandbox lets a command do, and
that a write elsewhere needs the user's approval. Only then; the field is
absent from every other result ([sandbox.md](sandbox.md), "A refusal is
readable").

## A `bash` call the sandbox cannot run

With the sandbox on, a command it cannot be applied to is not run, and the
call returns `code: error` whose summary is `denied: the sandbox could not be
applied` and whose error names the reason and that turning the sandbox off is
the user's choice ([sandbox.md](sandbox.md)). It has no `data`: nothing ran.

## A timed-out `bash` call

A call the timeout kills returns `code: error`, and its output is gone. Its
error names the seconds it ran, says the output was discarded, and gives the
remedy: below the maximum (600 s), a larger `timeout`; at the maximum, run the
command in the background with its output in a file and `read` that file.
Only `read` is promised for that file, because `bash` has no job tool (see
`docs/backlog.md`).

The redirect is a guard in the io capability (`capabilities/io/src/tools/bash_guard.rs`),
not in the agent's run loop:

- The run loop sees argument text and result text. Knowing that a `bash`
  call's `timeout` is its budget, and that `| tail` is a filter, is `bash`'s
  own knowledge, and `sdk/agent` must not depend on the io capability.
- io already keeps `bash`'s working directory in the session's
  `SessionState`, so the guard's slot sits there too (no process static).
- The slot holds the last `bash` call, and only if that call was killed. It
  is per session: a second session's `bash` calls never see the first's slot.

A call is refused only when all three hold: its command, with `2>&1` and
trailing pipe stages dropped, equals the killed command's; its effective
`timeout` is not larger than the killed one's; and the killed timeout is below
the maximum. The refusal is `code: error` and names the timeout to pass. At the
maximum nothing is refused, because no larger timeout exists. A command that
finished in time is never refused.

The filter rule is deliberately broad. Any trailing pipe stage with no `;`,
`&`, `|` or newline in it is a filter, not only the usual `tail`, `head`,
`grep`. So `make | tee build.log` and `producer | xargs rm` count as the same
command as `make` and `producer`: a retry through them at the same timeout is
refused, the same as a retry through `| tail`. A stage holding a separator
(`make | grep x && make test`) is part of the command and is not dropped.

How the slot changes:

- **A completed call clears it.** Any `bash` call that ran to its end clears
  the slot, whatever its exit code: a non-zero exit is a completed call.
- **A timeout replaces it.** The killed call becomes the slot's command and
  timeout, whatever was there before.
- **A refused call changes nothing.** It did not run, so the slot keeps the
  command it refused, and the same retry is refused again until a larger
  `timeout` runs or a call completes.
- **A shell error neither records nor clears it.** A `bash` call whose shell
  cannot be spawned or waited on fails with `shell error`. That is neither a
  timeout nor a completion, so the slot stays as it was.
- **A non-bash call changes nothing.** Reads, searches, edits and writes do not
  touch the slot. An edit between two identical runs does not lift the refusal:
  after `bash` timed out at 30 s, an `edit`, then the same command at 30 s
  through a pipe is still refused. The model's way past it is a larger
  `timeout`, which always runs, so it is never left without a way to run the
  command.

Pinned by `bash_guard`'s unit tests (comparison, the filter rule, timeout
comparison, state), by `tools/bash.rs` (the message at and below the maximum; a
background command outlives its call; through `run_bash`: a completed command
clears the slot, a later timeout replaces it, and the slot is per session), and
by `runtime/tests/bad_model.rs` (redirected at the same timeout, run at a larger
one, not refused at the maximum, never refused when it finishes, run again after
a completed command between two timeouts, still redirected after a write between
two timeouts).

## What `bash` reports while it runs

Not part of the tool's arguments or result, so no metadata changes: a tool
call has `CapabilityContext::tool_progress` (`capabilities_core::ToolProgress`),
and `bash` reports the whole lines its command prints as they arrive, both
streams together, up to `MAX_EXCERPT_CHARS` bytes (the budget its result is
clamped to) and never the wrapper's working-directory line. The run loop sends
each chunk as `RunEvent::ToolProgress` and the session as
`AgentEvent::ToolProgress`, between the call's start and end. The model sees
none of it: the result is still the one record of the output, and a frontend
shows the lines until the result replaces them
([frontends](frontends.md)). Pinned by `state/progress.rs` and
`state::tests::bash_reports_a_line_before_the_command_ends` (io),
`runtime/tests/streamed_tool_output.rs` (the order of events, and a secret
printed mid-run never shown raw) and
`turn/tests/progress.rs` (the reducer).
