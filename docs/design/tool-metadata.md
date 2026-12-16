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
  `max` and `default`, which feed the schema, and `values`
  ([below](#closed-sets-of-values)).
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
  (`CallScope::guarded`), and the permission gate judges the
  call by it, each argument with the matching guard, instead of by the
  tool's name ([Approvals](approvals.md)). `web_fetch`
  declares its `url`, `describe_image` its `path`;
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
  file their diff is drawn from (`wait` and `stop` declare `of_job`, the
  number of the job they are about, and `bash` declares `again`, that its
  result is the status of a job's command sent again, for the frontends'
  [link to the step that started it](#what-a-wait-and-a-stop-show)), so the model never reads a file twice
  because it changed it: an edit of a 10 KB file costs the model about 80
  tokens, where reading the file again to see the edit costs about 5,500
  (Nemotron 3.5 Lightning's tokenizer, measured 2026-11-06). The bad-model suite pins it
  (`an_edits_diff_copies_reach_the_frontend_and_not_the_model`). What the
  model does read of an edit of a prose file (`.md`, `.markdown`, `.txt`,
  `.rst`) is `elsewhere`: up to 6 other lines of the file (`N: text`) that
  name in backticks what the old or the new block names, so an edit that
  turns a claim around sees the lines still saying the old one (session
  1ead766d marked a finding UNVERIFIED at line 128 and left lines 11 and 149
  saying it was mitigated).

## Closed sets of values

A small model follows a schema better than prose, and an engine that decodes
under a grammar can enforce an `enum`, so an argument that takes one of a few
words says so in its schema and not in its description.

- A string field whose values are a fixed list is `values = LIST` on its
  `#[field]`. `LIST` is any expression `serde_json::json!` takes, usually a
  `&[&str]` constant, and becomes the property's `enum` as written. The macro
  does not check it against the field's type: the author keeps the two in
  step. Only a deferred tool carries a long list: `repo_map`, advertised on
  every request, takes `languages` as plain strings, since 26 names would be
  paid for each time.
- A field whose values are a Rust enum is typed by it. The enum derives
  `JsonSchema` with `#[schemars(inline)]` (the property carries the `enum`
  itself, not a `$ref` to a definition), and carries no doc comment, which
  would become model-facing text.
- Where the list lives is decided by who owns it. `ast_search.language` and
  `repo_map.languages` name the languages in
  `capabilities_core::CODE_LANGUAGES`: the code capability is
  backend-agnostic and reaches the io backend through
  `capabilities_core::CodeIntelligence`, so the contract of the request owns
  the list, and `capability-io`'s language table (`LANGUAGES`, whose `short`
  is the spelling) is held equal to it, in either direction and in order, by
  `the_advertised_language_names_are_the_tables_canonical_names`. Only
  `ast_search.language` carries it as an `enum`. `ast_search.limit` takes its
  range from `capabilities_core::AST_SEARCH_MAX_LIMIT` (1 to 500), which the
  io backend clamps with: a `limit` of 0 is read as 1. The schema has no
  `default` for it, since under OpenAI strict tools an optional field with a
  non-null default becomes required; the description says the default, and a
  test ties its number to `AST_SEARCH_DEFAULT_LIMIT`.
  `history_lookup.kind` is `capabilities_core::history::LookupKind`, the one
  enum the argument, the echoed result and the lookup share.
- An unadvertised form is not refused. The schema's `enum` is guidance and a
  grammar's constraint, never checked by lulu: `language` is decoded into a
  `String`, and the backend's parser (`parse_language`, case-insensitive, with
  `rs`, `py`, `ts` and the rest) decides. A name that parser does not know is
  an error for `ast_search`, whose text lists the names to use within
  `MAX_ERROR_BYTES`. `repo_map` drops an unknown name beside known ones, and
  when every name is unknown returns the same error, since a map of nothing
  (`file_count: 0`) reads as "no code here". A blank name (`""`, `"  "`) is no
  name: a list of only blanks is an empty list, which maps the default
  languages, and a blank beside a real unknown name is not in the error.
  `history_lookup` reads `kind` in
  any case and `last_passed_command` as `last_successful_test`, and reads a
  numeric `value` as its text; the schema shows the four names only.

## What the model reads

A tool returns its envelope pretty-printed (`ToolResponse::to_json`), and the
run loop hands that to the frontends. The model reads it compact, on one line
(`capabilities_core::model_body`, which also drops the display-only keys): the
indentation and line breaks of a pretty envelope are tokens with nothing in
them. A result over the spill threshold is written to its spill file
(`capabilities_core::spill_body`) so that `read` can page it by line, and the
model's view is that file's head and tail. The threshold is measured on the
compact body. That excerpt is part of the result, so it says so: its `code`
reads `truncated` where the tool said `ok`, with a `next` that names the spill
file, and a `data` flag `"truncated": false` reads `true` (the lifted texts are
the tool's own words and are left as they are). The spill file keeps the
envelope as the tool made it, whole.

The spill file is the envelope pretty-printed, one key a line, with each text
value of several lines moved under it as the lines themselves, below a line
that names it:

```
{
  "code": "truncated",
  "summary": "the first 200 of 1234 hit(s), 310 file(s) searched",
  "next": "`hits` holds the first 200 of 1234 matching lines. To see the others, …",
  "data": {
    "hits": "[the lines below `--- data.hits ---`]",
    "count": 200,
    …
  }
}

--- data.hits ---
sdk/agent/src/a.rs:12: fn one()
sdk/agent/src/a.rs:40: fn two()
```

A JSON string is one line however many lines its text has, and `read` shows
a clamped head and tail of one line, so a text left in place (a fetched page,
a command's output, a list of hits) could not be paged at all. The body stays
JSON; nothing parses a spill file, and grounding's check of a quote against
it (R11) now compares with the text as it was, not with its JSON escapes.
The manifest's hash is of the file as written (`tool_offload`), not of the
result as the tool returned it, or the freshness check would read every such
spill as tampered with and the recall would drop it. A text under its heading
is not escaped, so a fetched page can hold a line that looks like a heading or
like the body; the notice on external content covers a `read` of the spill as
it covers the result.
`next` is before `data` in the envelope so that it is in the head the model
is shown.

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
| `repo_map` | `files` | the paths of a folded map's files as `read` takes them, one row per directory, `, ` between them, largest directory first, in at most `FILE_NAMES_CHARS` (3,000 chars, about 750 tokens) and what the digest leaves of the budget |
| `text_search`, `ast_search` | `folders` | `folder: N`, one row per folder searched, only when a project's search went into more than one |
| `repo_map` | `other_folders` | `folder: Rust 90%, TOML 10%`, one row per folder of the project besides the workspace root, only when the call gave no `path`; a bounded look at the folder (3 levels, 400 entries), a hint rather than a count |
| `text_search` | `hits` | `file:line: text`, unindented (the engine can also give `file-line- text` context around a hit, `--` between groups; the tool asks for none) |
| `ast_search` | `hits` | `file:line: code`, or `file:line-end: code` for a match over several lines, its whitespace run together |
| `mcp_list_tools` | `tools` and `via_mcp_call_tool`, for each server | `<name>: <what it does>`, then ` [read-only]` for a tool that only reads; a tool that serves a canonical name is listed as that name ([below](#the-mcp-management-tools)) |

A file or directory a result names is written as the path the file tools
take, so that the next call can send it as it stands: relative to the primary
workspace root when it lies under that root (`.` for the root itself), and
absolute otherwise (a second source folder of a project, or a path outside the
workspace). This holds for every path the model reads out of a result of
`text_search` (hits and their context lines, and the places `next` names),
`ast_search`, `repo_map` (the rows of `map`, `directories` and `files`, and the example
`next` and the summary write out) and `detect_languages` (`location`), whatever
`path` the call searched. `ResultPaths` (`capabilities/io/src/tools/result_paths.rs`)
is the one place that applies it, through `workspace_fs::ToolSpelling`, the
inverse of `workspace_fs::tool_path`: the engine finds a file relative to the
directory it searched, which is all it knows and what `is_test_context` opens
the file by, and a formatter writes each path it shows through `ResultPaths`.
A place under the root counts in either spelling of it (`/var/…` and
`/private/var/…` on macOS), and a first component of `~` is written `./~` so
the tools do not read it as the home folder. The echoes of the directory
searched (`scanned_root`, `root`) are the resolved path. A summary is
cut at `MAX_SUMMARY_BYTES` (200, `capabilities_core`), and a location cut in two is a path a model may copy, so
`detect_languages`'s summary names as many ecosystems as fit, each with its
whole location, then `and N more`; `data.ecosystems` keeps all of them.

A hit in test code reads `file:line [test]: text`. The mark is decided by the
file's path from the workspace root that holds it (a `tests` segment, a test
file's name; the primary root's is the path the line shows), so a file is
marked the same from whichever folder was searched; a file under no root is
judged by its path from the search root, never by an absolute path, and a
`#[cfg(test)]` module is found by opening the file
(`ResultPaths::is_test_context`). The counts and flags beside
the lines (`count`, `truncated`, `file_count`, `symbol_count`) stay fields, so
a check such as grounding's R10 reads them as numbers. For Rust, `repo_map`
lists no `impl` blocks and no `pub const`s: an `impl $T` capture named the
trait of a trait impl, a row that read as a definition the file does not
hold, and constants were a third of the map's tokens for names a question
rarely starts from (`text_search` finds one). A TypeScript or JavaScript
`export const` stays, since that is how those languages export a function.

Measured on Nemotron 3.5 Lightning's tokenizer through oMLX's
`count_tokens` (2026-11-06), what the model reads in each shape; lulu sends
the second:

| Result | Pretty JSON, items as objects | Compact JSON, items as lines |
| --- | --- | --- |
| `repo_map` of `sdk/agent/src` | folded to 23 directories: 808 (the 820-symbol file list it folded, `impl` rows and constants in it, 31,836) | the whole map, 435 symbols in 88 files: 3,575 |
| `text_search`, 60 hits | 3,315 | 1,985 |
| `ast_search`, 60 hits | 7,171 | 3,903 |
| `bash`, a failed build of 65 lines | 1,514 | 1,460 |
| `read`, 267 lines | 4,109 | 4,078 |

Most of the saving is the item lines: the same 60 hits as objects cost 2,530
in compact JSON.

## Where the model-facing text lives

- A field's text is its `#[field(description)]`. A struct or enum's text is
  `#[schemars(description = "...")]` on the item; on an enum, each variant with
  text carries its own.
- A description's first sentence is what the discovery note shows for a
  deferred tool, cut at 100 characters (`short_desc` in `capability-tool-search`).
  So it is a complete one-liner of at most 100 characters, and the rest of the
  description follows in later sentences.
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

## What a test pins

The words a small model reads are written by hand, so a test holds the kinds
of defect a review found. It is `tool_metadata_tests.rs`, in
`clients/cli/src/registration/` (run it with `cargo test -p lulu --bin lulu
tool_metadata_tests`): the `lulu` binary is where every capability is
registered and instantiated with no network, so a tool a new capability adds
is read without the test changing. It reads every tool as an agent registers
it, the deferred ones too; the MCP management tools in both states (no server,
a server: `McpCapability::management_tools`); and `web_search` from its
contract (`CanonicalTool::tool_def`), which no capability registers. An MCP
server's own tools are exempt. For each tool it fails with a message that names
the tool, the rule and the text:

1. **Description size**: at most 350 bytes (the longest is `ast_search`'s, which
   carries its examples).
2. **What the note shows**: the line of the discovery note is whole. A tool
   with a `group` is shown as the group's label, which is at most 100
   characters and keeps to rules 3 and 4; any other tool that is deferred in
   any state is shown as the first sentence of its description
   (`capability_tool_search::short_desc`, the function itself), which is not
   cut: at most 100 characters.
3. **No stray whitespace or backtick**: no description, of a tool or an
   argument, and no group label, has a line break, a tab, two spaces in a row, a
   space at either end or an odd number of backticks (one stray backtick turns
   code into text and text into code for the rest, and rule 4 with it).
4. **Named arguments exist**: a backticked word that is a bare lowercase
   identifier (`[a-z][a-z0-9_]*`) is an argument of the tool, a value of one of
   its `enum`s (an array's `items` too), a tool, a field of the result envelope
   (`code`, `summary`, `next`, `data`, `error`), `true`, `false` or `null`, or an
   entry of the test's allow-list, each with its reason. An entry no text needs
   fails the test. A snake_case word (an underscore in it) outside backticks
   fails too: a rename would miss it.
5. **Argument shape**: at most 5 arguments; each is a string, an integer, a
   number, a boolean, an array of strings or a string `enum`. A free-form
   object is for `arguments` of `mcp_call_tool` and `mcp_get_prompt` only; no
   `$ref`, `oneOf`, `anyOf`, `allOf` or nested object.
6. **Every argument is described**, in at most 200 bytes.

The test also runs each rule on a tool made to break it, and checks that the
guard reads the deferred tools and both MCP states. The total size of the
advertised set is `clients/cli/tests/request_size.rs`'s, and the golden
snapshots above pin the exact words.

## One meaning of `code`

The envelope's `code` (`ToolCode`) means one thing for every tool:

- `ok`: the call ran and `data` is the whole result.
- `truncated`: the call ran and succeeded, but its payload was capped, so
  `data` is only part of the result, and the envelope's `next` says how to
  get the rest ([below](#a-capped-result-says-what-to-do-next)). Every capped
  payload is `truncated`: a hit limit passed, an output or excerpt clamp, a
  listing cut short, a body cut at its load-time size limit. A cap on what
  only a frontend is shown (the copies a diff is drawn from) is not one: the
  model's `data` is whole.
- `error`: the call did not succeed. It wins over `truncated`: a failed call
  that still carries partial `data` (a command that exited non-zero) is `error`.

A call the run loop did not run, or whose tool failed outside its result (an
argument that did not decode, a denial, a refused repeat, an unknown tool, an
`Err` a tool returned), answers in the same envelope: `code` `error` and an
`error`, with no `summary`. `capabilities_core::error_envelope` is the one
place that shape is built. It cuts nothing, unlike `ToolResponse::error`: the
text is whole, the person reads the same string, and a caller puts what the
model must act on first (the unknown-tool refusal, before its list of tools)
and bounds what it can (a denial's findings). A refusal by the run loop is not a result a
tool made, so it has no `summary`. A frontend shows it as any other failure,
and a later request carries it cut to its `code` and the first line of its
`error`.

A flag in `data` may repeat the code where a consumer or the model reads it
(`truncated` on `bash`, `text_search`, `ast_search`, `web_fetch`). The flag and the code must agree; a test pins the code of a
clamped result for each tool that can clamp. A frontend (TUI, ACP, one-shot)
shows `truncated` as it shows `ok`: a success, with the `data` it carries.

The system prompt's `# Tool results` section (`sdk/agent/src/bundle/prompts/SYSTEM_INSTRUCTIONS.md`) explains these codes once, before the model's first call, so no tool's description has to; a test pins it to the `ToolCode` variants.

Tools that can cap their payload, and what they return when they do:

| Tool | Cap | Code |
| --- | --- | --- |
| `bash` | output clamped to a head and a tail | `truncated` (exit 0); `error` with its `data` (non-zero exit) |
| `read` | large file's head and tail; unranged file over the read cap (no content); a range over the excerpt budget; a directory over 200 entries | `truncated` |
| `text_search` | more lines matched than the hit limit keeps (a search that finds exactly its limit is whole) | `truncated` |
| `ast_search` | hit limit reached | `truncated` |
| `repo_map` | a pattern reached `limit_per_pattern`; a map too large to list even by directory, cut at a row | `truncated` |
| `write`, `edit` | nothing the model reads: the before/after copies for the frontend's diff may be cut at `MAX_CAPTURE_CHARS` (`truncated` in `data`, display-only), and the write itself is complete | `ok` |

What a `read` shows is told by `data.excerpt_ranges`, the line ranges the
excerpt holds, whole lines only: `[[1, 100], [214, 263]]` for the head and tail
of a 263-line file, with the lines between them not shown. `data.excerpt_range`
stays as the first line to the last shown, and so spans the gap when there are
two ranges; read `excerpt_ranges` for what was seen. A line cut by the
clamp's `…[N chars omitted` marker is not whole and is left out of its range,
so a file of one very long line has no range (`[]`), as does a directory
listing. A range over the budget is not clamped that way: it stops at the
last line that fits (`lines 3-6 of 10; asked 3-10, stopped at 12000
characters`), so what it shows has no hole. The summary of a head and tail
names the ranges too (`FILE a.rs (showing 1-100, 1162-1211 of 1211 lines,
50129 bytes)`). The journal keeps the ranges (`HistoryEvent.coverage`), the task
state names them (`Cargo.toml (lines 1-100, 214-263 of 263)`), and grounding
holds a claim of having read the whole to them (R13).
| `use_skill` | skill body cut at load (`MAX_SKILL_BODY_BYTES`); support file over 64 KiB | `truncated` |
| `history_lookup` | more journal matches than it lists | `truncated` |
| `mcp_list_tools` | no `server` named, more than one answered, and their lines together over three quarters of the window's offload budget (3,000 characters at the largest): counts only | `truncated` |
| `web_fetch`, `vision` | content or reply capped | `truncated` |

Checked and not capped: `web_search` (a plugin's alias: the result count is the caller's `max_results`, not a payload
cap), `detect_languages`,
the `mcp` management tools but `mcp_list_tools` (server results pass through whole), and the
`code` tools (they forward the io backend's envelope unchanged, so they inherit
its code).

## A capped result says what to do next

The model is never sent a result schema, so a field's description cannot tell
it what a cap means: what a capped result does not say itself, the model does
not know. `ToolResponse::truncated` therefore takes the remedy as an argument
(`next`), and a tool that caps without one does not compile. `next` is the
call to make, with the tool, the argument and a value where one is known, or
it says that there is no rest to get. It is serialized only with `truncated`,
before `data`, and the system prompt names it once.

| Tool | Cap | What `next` says |
| --- | --- | --- |
| `read` | a file too large to read whole | up to the 32 MiB ceiling, `start_line` 1 and `end_line` 250, and `grep -n` through `bash` to find a line (`text_search` skips a file over 1 MiB, so it is not named); over the ceiling a range is refused too, so `head -n 400 file \| tail -n 200` and `grep -n` through `bash` |
| `read` | a long file's head and tail | the first range of the lines left out, ending where its lines still fit the 12,000-character excerpt |
| `read` | a range over the excerpt budget | the excerpt is the range's lines from its start that fit the budget, with no hole, and `next` starts at the line after them (`start_line` k+1, `end_line` where those lines fit); for one line, a piece of it through `bash`, `head -n N file \| tail -n 1 \| head -c to \| tail -c 3000` (`text_search` shows only the start of a line) |
| `read` | a directory over 200 entries | a listing cannot be paged: `read` a subdirectory, or `text_search` in it |
| `bash` | output clamped | only when running it twice changes nothing: the command again into a file to `read`, or through `grep`; otherwise not again |
| `text_search` | more matches than it keeps | the same `pattern` with `path` set to one of the places the matches are in, each with its count; for a search of several folders of a project (no `path`), the folders the matches are in, each with its count |
| `ast_search` | hit limit | `limit` 500 below the ceiling; at it, a narrower `path` or `pattern` |
| `repo_map` | a pattern's limit, or a map cut at a row | `path` set to a directory, one row of `directories` written out as the value to send, or a larger `limit_per_pattern` |
| `web_fetch` | page over 50,000 characters | the rest cannot be fetched: say so, or fetch the sub-page that holds it (not the same address with another `#`) |
| `describe_image` | reply cut at its token limit | a `prompt` that asks for one thing |
| `use_skill` | body or support file cut | `read` the file on disk by line range |
| `history_lookup` | more matches than it lists | the older ones cannot be paged: `history_lookup` again with `kind` "search" and a `value` only that event holds, or `kind` "file" and one file's path |
| `mcp_list_tools` | every server's lines too long | `mcp_list_tools` again with `server` set to one of the names, each with its number of tools, as many as fit whole in `MAX_NEXT_BYTES` and the rest counted |

A remedy is cut at `MAX_NEXT_BYTES` (600), so a tool that builds a list into
one fits the list to it: `text_search` drops the places that do not fit whole
and says how many more there are, since a path cut in two is one a model may
send. A frontend does not draw `next`: it is the model's.

A shell line in a remedy names the file by its absolute path, since `bash`
keeps the directory of an earlier `cd`, and uses `head`, `tail` and `grep`
only: the manual mode runs those without a question and asks about `sed` and
`cut` ([approvals](approvals.md)). `policy/reach/tests/placing.rs` in
`capability-permission` pins that the three lines run.

`text_search` has no hit-limit or glob argument, on purpose (a weak model
mixed them up with `path`), so a capped search would have no exit. Its search
does not stop at the limit: past it, it counts matching lines and keeps none,
which costs the full walk a search with no hit already makes. The result then
holds `total`, and `next` lists up to six places one level under the deepest
directory that holds every match, most matches first, each written as a
`path` that can be sent as it stands. One file holding every match (the
search of one file is that case) has no narrower `path`, and `next` says to
`read` it, by the path the file tools take.

A search that finds nothing keeps the scope it ran under in
`zero_result_scope`; its `globs` and `exclude` are left out when empty, which
they always are, since the tool passes no glob.

A search that finds nothing under a folder that holds other checkouts of the
repository (linked git worktrees, which no search enters) also says so, in
`worktrees_not_searched` of `text_search` and `ast_search`, and of the zero
reason of `repo_map`: how many, the first three by the path the file tools take,
and that `path` set to one searches it. It is computed only for a zero and left
out of any other result, and no tool has an argument for it; a call rooted in a
worktree is how one is asked for ([weak-model guards](weak-model-guards.md#other-checkouts-of-the-repository-are-left-out)).

`next` is the capped result's remedy, so the summary of a capped `repo_map`
keeps to the facts (the counts, how many directories or files are listed, a
pattern that stopped at its limit). The one map with no `next` is a map folded
whole, which is `ok`: its summary is the only place that tells the model to call
again, with one directory written out as the value to send, as `next` writes
it. The row of the directory scanned is never the example: it is the `path`
the call gave. The summary is cut at 200 bytes, so the example is the first
directory whose sentence fits, and a sentence with no example is used when
none does; a path is never cut in two.

A failed call has no `next`: its `error` says why, also when it carries
clamped `data`.

Each tool's tests pin its remedy.

Each result field's description is for a developer and for the snapshot, and
says what a field means, above all the interpretive ones: `truncated` says
the rest was not seen, `total_bytes` says how to measure the omitted part, and
`inspection_hint` names the structured tool to use next time. `bash` carries
no separate list of its error lines, which would repeat lines of `output`. The envelope's `summary` is orientation only; facts come from
`data`.

## `search_tools`

Every tool a search loads is advertised, schema and all, on every later
request, so the cheapest call must not be the one that loads the most.
`search_tools` takes one optional argument, `query`: words for what the model
needs to do. The matching is `find` in `capability-tool-search`, in seven rules:

1. **Tokens.** A tool's name tokens are the lowercase runs of letters and digits
   of its name, camelCase also split (`mcp__chrome__list_pages` is `mcp`,
   `chrome`, `list`, `pages`). Its description tokens are the runs of its
   description. An unlisted tool (`ToolDef::unlisted`, a capability with
   nothing configured) can only report that, so a worded search is not for
   it: it has no tokens, is not counted in the catalog's size in rule 4, and
   is found by its exact name only (rule 3), so "list the files" loads no
   `mcp_list_*` tool and none of the tools it matches is pushed out by one. A
   call by its name outside `search_tools` still runs and loads it. The words
   of `query` are its lowercase runs, not split at camelCase (`GitHub` is
   `github`, and finds a server named `github`); a word of fewer than 3
   characters is dropped, and only the first 16 distinct words are used, so a
   pasted file as `query` costs no more than a sentence.
2. **A word matches a token** when they are equal once one trailing `s` is
   dropped from each (`page`, `pages`), or when the word has 4 or more
   characters and the token starts with it (`screen` is `screenshot`). Nothing
   else matches, in a name either: `use` is not in `use_skill`'s `skill`, `web`
   is not in `webp`, `read` is not in `already`.
3. **An exact name wins.** A query that, trimmed of whitespace and backticks, is
   the name of a hidden tool (`use_skill`, `` `use_skill` ``,
   `mcp__chrome__take_screenshot`) loads that tool and nothing else.
4. **Common words.** A word is common when it matches (a name token or a
   description token of) more than half of the hidden catalog (every tool a
   worded search can load: the unlisted ones are not counted); with fewer than
   two tools none is.
   A common word such as "the" would otherwise reach tools nobody asked for, and
   each tool loaded is paid for on every later request.
5. **Score.** A tool scores 2 for every word that matches one of its name
   tokens, else 1 for every word that matches one of its description tokens.
   First with the words that are not common. Only if no tool scored, again with
   the common words, counting name tokens only: a server's name alone still
   finds its tools, and "the" alone finds nothing.
6. **Load** the tools whose score is more than half of the best score
   (`score * 2 > best`), best first, at most `MAX_LOADED_PER_SEARCH` (8). Every
   other tool that scored is named under `not_loaded`, best first.
7. **Nothing scored** is the no-match answer below.

What loads, on the real descriptions of the deferred built-in tools, the MCP
management tools of a configured server, and a browser server of thirty tools
(42 hidden tools), pinned by `the_acceptance_queries_on_a_real_catalog`:

| Query | Loads | Named |
| --- | --- | --- |
| `read the web page` | `web_fetch` (4: "web" in its name 2, "read" and "page" in its description 1 each) | `web_search` and `mcp_read_resource` (2), the browser's page tools (2), and the rest that scored |
| `search the web` | `web_search` | `ast_search`, `web_fetch`, `history_lookup` |
| `image` | `describe_image` | `web_fetch` |
| `screenshot` | `mcp__chrome__take_screenshot` (2) | `describe_image` (1, not more than half), `take_snapshot` |
| `the` | nothing: the no-match answer, with the names listed | |
| `use the` | `use_skill` ("the" is common; "use" is not, and is in its name) | the tools whose description says "use" |
| `use_skill`, `` `use_skill` `` | `use_skill` | |
| `mcp__chrome__take_screenshot` | that tool | |
| `chrome` | the first 8 of its 30 tools | the other 22 |
| `chrome navigate` | `mcp__chrome__navigate_page` | |
| `pages` | the 7 tools whose name has `page` or `pages` | `web_fetch` and the tools whose description says `page` |
| `db` | nothing: the answer says a word needs 3 or more letters | |

Two rows depend on the catalog. With a browser server, "page" is a browser word
and `the page` loads its page tools, not `web_fetch`; without one it loads
`web_fetch`, and `screenshot` loads `describe_image`. And "use" is common only
when more than half of the descriptions hold it: with the 12 built-in tools
`use a screenshot` is `screenshot`, but with 42 "use" is not common and scores
for `use_skill`, whose name has it, and for every description that says "Use
it".

A `query` that is missing, empty, blank or made only of words under three
characters loads nothing (the last says that a word needs 3 or more letters).
So does one that matches nothing, which includes a query of only common words.
Both answer with code `ok`, no `loaded`, and
`not_loaded` holding the names of the tools that can be loaded (those the
discovery note lists; a tool left out of the note, `ToolDef::unlisted`, is
neither found by words nor offered by name). The summary says what to do: call
one of them by name, or search with words (and, for a query that matched
nothing, quotes the query, cut at 40 bytes). When only unlisted tools are
hidden, there is nothing to list: the summary says that no tool can be listed
and that a tool can still be called by its name. With nothing hidden, the
summary says that everything is already available. Calling a hidden tool by
name loads it too
([`ToolResultHooks::after_tool`](capability-hooks.md)), so the list is enough to go
on.

`not_loaded` holds at most 40 names (`MAX_NAMED`) in every answer, matched-too
and listing alike, and the summary says how many were left out (`(and N more)`
in a listing, `names the first 40 (and N more)` after a load): with a hundred
tools hidden the whole list would pass the offload threshold and be spilled.
The summary of a load names no tool, since the names are in `data.loaded` and a
summary is cut at 200 bytes: `Loaded N tool(s), callable now.`, then how many
more matched and are named under `not_loaded`.

`query` is `Option<String>` with no serde default, so its schema is `type:
string`, with no `default` key: under OpenAI strict tools a field with a schema
default is sent as required. Pinned by `the_query_is_optional_and_has_no_schema_default`
and the capability's golden snapshot; the words the model reads are pinned by
`search_tools_says_what_an_empty_query_does`.

## `history_lookup`

The tool takes two arguments, not a command language in one string: `kind`,
required, one of `last_failed_command`, `last_successful_test`, `file` and
`search`; and `value`, the file path for `file` or the exact text for
`search`. A `value` given with the other two kinds is ignored, and `file` or
`search` without one (or with an empty one) is an error that says to add
`value`, with a call to copy. `value` is a plain string with an empty default,
not an `Option`: argument coercion reads the words "None", "null" and "nil" as
null for an optional field with no default, and a search for the text `None`
is a real one, so the default keeps them as text. A real `null` is no value.
The schema says `type: string, default: ""` and the field is not required
(under OpenAI strict tools a field with a default is sent as required, and the
model sends an empty `value` for the kinds that take none). The result echoes what was looked up (`kind`,
and `value` when the kind took one) beside `result`.

The kinds are one enum, `capabilities_core::history::LookupKind`: the tool's
`kind` argument, its echoed `kind` and the lookup all use it. The lookup itself
takes a typed query (`LookupQuery`, built by `LookupQuery::new(kind, value)`),
and there is no parser from a string: nobody types one, since the slash
commands and recall read the journal through `task_state_from_events` and
never look a query up. The tool's display target is `Recall` + `{kind}[ {value}]`.

## Exemptions

- **MCP proxy tools** (`mcp__<plugin>__<optional server>__<tool>`, or `mcp__<server>__<tool>` for a server the user configured) take their schema from an
  external server, so they are exempt from the derives. Their parameters are the
  server's schema; a property with no description is filled in from its
  `title`, else its name (`backfill_param_descriptions`,
  `capabilities/mcp/src/dynamic_tools.rs`), and `check_tool_metadata` still
  checks that every parameter has one. The exemption is tested in
  `proxy_tool_is_built_from_the_server_schema_without_the_derives`.
- **The MCP capability's own management tools** (`mcp_list_servers`,
  `mcp_list_tools`, `mcp_call_tool`, and the rest) are not exempt. They are
  `#[tool]` methods with derived arguments and results, and they are in the
  MCP golden snapshot. [The section below](#the-mcp-management-tools) says
  what the model reads of them.

## The MCP management tools

The model is sent a tool's argument schema and description and never its
result schema, and every tool advertised on a request is one more a weak model
can pick wrongly. So the seven tools are written for it:

- **Which are advertised.** With no server configured all seven are deferred
  and unlisted: they can only say that nothing is configured, and neither the
  tool list nor the discovery note names them. With a server, `mcp_list_tools`
  and `mcp_call_tool` stay advertised, and the other five (`mcp_list_servers`,
  `mcp_list_resources`, `mcp_read_resource`, `mcp_list_prompts`,
  `mcp_get_prompt`) are deferred but listed, on one line of the discovery note
  (`ToolDef::group`: `MCP server status, resources and prompt templates`). A
  deferred tool still runs when called by name. `management_tools_are_hidden_with_no_server_and_two_are_advertised_with_one`
  pins both sets.
- **A description says when to use the tool**, and which tool to use next
  (`mcp_read_resource` takes its URI "from `mcp_list_resources`"). It does not
  say anything the model cannot act on, such as that a call needs approval.
  `the_management_tools_say_when_to_use_them` pins the text, and an argument's
  description names the tool its value comes from.
- **A listing is lines, and a line starts with the name to call.**
  `mcp_list_tools` answers, for each server, with `count` and up to two
  strings, a tool a line, `<name>: <description>`, and ` [read-only]` at the
  end for a tool that only reads (a trusted server and a read-only hint). `tools`
  holds the tools that have an `mcp__` name, listed by it: call each directly.
  `via_mcp_call_tool` holds those that have none, listed by the server's own
  name: call each with `mcp_call_tool`. The server's tool that serves a
  canonical name (`web_search`) is in `tools`, listed as that name with the
  contract's first sentence, never under its own name
  ([plugins.md](plugins.md#canonical-tools)). A field is absent when empty, so the
  model never joins a prefix and a name, and nothing is glued to a name that
  it would copy into `tool`. `count` is the total of both. The description is
  the first sentence, cut at 60 characters. A listing has no schemas. A call
  that names one tool (`tool`) lists only that tool and adds that server's
  `input_schema`. A server that fails is named under `failed` and the others
  are still listed.
- **A listing is sized for one server.** One server of about thirty tools fits
  under the largest offload threshold (`OFFLOAD_THRESHOLD`, 4,000 characters),
  even when every line carries the mark. The threshold a result is offloaded at
  scales with the model's window (`WindowPlan::offload_chars`, from 1,000 to
  4,000 characters), so on a smaller window the listing is spilled, and `read`
  pages the spill file by line. A call for every server, when more than one
  answered and their lines together pass three quarters of that budget
  (`listing_budget`, counted in characters: 3,000 at the largest), gives each
  server's `count` and no lines, with code `truncated`. The budget is a cap on
  the size of this tool's result, as `repo_map`'s is on its map, taken from the
  window plan the call's context carries and not a threshold of its own. Its
  `next` says to call `mcp_list_tools` again with `server` set to one of the
  names, each with its count: those that fit whole in `MAX_NEXT_BYTES`, a name too
  long being skipped and the ones left out counted (`, and N more`). A `tool`
  that no server has is still said so there. One server named is always listed
  whole, whatever its size.
- **`mcp_list_tools` reads the name as the model saw it.** Its `tool` takes the
  server's own name, the `mcp__` name of a discovered tool, or a line of a
  listing copied whole: the text is trimmed of whitespace and backticks, loses
  a trailing ` [read-only]`, and, when it holds `: `, is also read as the part
  before the first one, whichever is a listed tool. An `mcp__` name resolves to
  its server's tool unless the `server` given has a published tool of that very
  name, which wins. A `server` that is not the `mcp__` name's is given the name
  unchanged, and answers: lulu does not steer the model to another server. With
  no `server`, an `mcp__` name selects its server. It only reads, so a wrong
  guess costs nothing.
- **`mcp_call_tool` cleans nothing.** The person approves a call from the
  `tool` text as the model wrote it, so it is sent as written, or it is the
  `mcp__` name of the given server's published tool, which resolves (a
  published tool of that very name wins; another server's `mcp__` name is a
  literal). A `tool` that is not a tool of the server but would name one once
  cleaned as above (a copied line, backticks, the mark) is refused before
  anything is sent: `No tool "<given>" on MCP server "S". Pass tool "<clean
  name>".` The model sends the clean name, and the approval shows what runs.
  The check asks the server for its tools, and only for text that cleaning
  would change; when the server cannot be asked, the call is sent as written,
  which is still what the person approved.
- **A `tool` no server lists is never an empty answer.** `mcp_list_tools`
  then lists the selected servers whole, without a schema, and the summary
  says so: `no tool "X" on "S": its N tools are listed`. When every selected
  server failed, none was asked and none is listed: the summary says that no
  server answered and points at `failed`. With no server configured nothing
  failed either, and the summary says that no MCP server is configured.
- **A server goes by a name, and the model may pass the name or the id.** A
  server the user configured goes by its own name. A plugin's goes by the
  plugin's name when it is named like its plugin (its main server), else by
  `<plugin>/<server>`; when the user has a server of the plugin's name, the
  plugin's main server goes by `<plugin>/<plugin>`, and both run. Every
  answer says the name (`mcp_list_servers` `name`, the keys of the listings,
  the `server` of a result, the errors), and a `server` argument is read as a
  name, else as the full id, exactly. A name that is not configured says which
  one was meant when the server's name inside its plugin, or the parts of its
  tools' names (`acme__search`), or a tool's name pasted as the server
  (`mcp__acme__search__find`, `mcp__acme__search`) read as exactly one (the
  plugin's own name is a server's name only for its main server, and
  names that one): `No MCP server "<given>". Pass server "<name>".` When it fits two, or
  none, nothing is guessed: `No MCP server "<given>". Next: call
  mcp_list_servers to see the servers.` A configured server whose name breaks
  the rule (letters, digits, `-` and `_`, at most 64, starting and ending with
  a letter or digit, no `__`) is not used: `mcp_list_servers` and the MCP sheet
  show it with that reason, and a call to it is answered with it.
- **A call the server refused says what to do next.** A server answers
  JSON-RPC invalid params to bad arguments and to a tool it does not have.
  When `mcp_call_tool` gets that code, it asks the server for its tools (only
  then) and tells the two apart. A listed tool: `The server rejected the
  arguments: <what it said>. Next: call mcp_list_tools with server "S" and tool
  "T" to get the tool's argument schema.` A tool not listed: `No tool "T" on
  MCP server "S". Next: call mcp_list_tools with server "S" to see its tools.`
  A server that cannot be asked: `The server refused the call: <what it said>.
  Next: see the server's tools with mcp_list_tools, server "S".`, which
  promises nothing of the tool. A reply marked `isError` is a tool that
  failed as often as a wrong name or arguments, and asking the server for its
  tools on each would cost a round trip on every plain failure, so nothing is
  asked: the server's words stay in `data`, and the error adds `If the tool
  name or its arguments were wrong, see the server's tools with mcp_list_tools,
  server "S".` In an error a server name or tool name is repeated whole (a
  summary, and the lead of a listing's `next`, may shorten one for display,
  never inside a call to make); the server's words
  are what is cut to fit `MAX_ERROR_BYTES` (400), keeping at least 60 bytes.
  When a name cannot fit whole, the sentence gives it up and does not write a
  cut one the model would copy: the next call loses its `tool` part, then its
  `server`, ending `call mcp_list_servers to see the servers`. The deferred
  `mcp__` tool has its schema already, and a failure there reads as the
  server's error.

## Canonical tools

`web_search` is a canonical tool: its arguments, description, flags, display
and result range are one contract in `capabilities-core`
(`capabilities_core::WEB_SEARCH`, a `ToolContract<WebSearchArgs>`), and every
tool of that name is built from it. Lulu ships no search tool of its own: the
name exists only as a plugin's alias of it ([plugins.md](plugins.md#canonical-tools)),
which the MCP capability publishes with the same definition
(`CanonicalTool::tool_def`) and flags (`CanonicalTool::conform`), so it is not
exempt the way an `mcp__` proxy tool is: it carries the contract's metadata,
pinned by `sdk/capabilities-core/golden/canonical_tools/web_search.json` and
by the tests that compare the published tool with the contract
(`the_alias_is_the_contract_and_its_call_is_renamed_for_the_server` and, with
the real `lulu-tavily` declaration, `parity_search_plugin`, both in
`capability-plugins`). The server's tool behind the alias is reserved for the
name: no `mcp__` wrapper, listed by `mcp_list_tools` as `web_search`, refused by
`mcp_call_tool` with `served as web_search … Next: call web_search (query,
optional max_results).` (`capability-mcp`, `capabilities/mcp/src/tests/reserved.rs`).

## Results that pass a backend's answer through

The code tools (`capabilities/code`) forward the io backend's answer as it
was received, wrapped in `capabilities_core::RawEnvelope<T>`. `RawEnvelope`
takes its schema from the envelope `T` names: for the code tools `T` is
`serde_json::Value`, so `RawEnvelope`'s own schema is `ToolResponse<Value>`. Its
value is not checked against that schema, so a backend answer of any shape
reaches the model unchanged. The golden snapshot for those tools records the
io backend's envelope (the `ToolResponse` of the io types), not `RawEnvelope`'s
schema.

## What a `bash` result says the exit code does not

The shell is `/bin/bash` when it exists (else `$SHELL`, else `/bin/sh`), so the
`${PIPESTATUS[0]}` and `[[ ]]` a model writes work and an unmatched `*.rs` is
passed on to the program, not refused as zsh does. On macOS that is bash 3.2
(no `mapfile`, no `declare -A`), which the tool's `command` description says.
The shell is started with `-c`, not as a login or interactive shell, so the
user's `~/.zshenv`, `~/.zshrc` and profile files are not read. The user's own
`!cmd` is not this shell: the frontends run it with `sh -c` in the session's
folder (`agent::commands::shell::run`). `exit` is the last command's
status, and a shell line hides three things the result therefore says in
`data.notes` (one sentence each, absent when there is nothing to say):

- **A hidden pipeline failure.** The io capability reads the exit code of
  every stage of the line's last pipeline back (`PIPESTATUS` in bash, `pipestatus`
  in zsh, none in a plain `sh`) from a line the wrapper script prints after
  the command's output and strips again, so the printed output is unchanged.
  When an earlier stage exited non-zero (141, `SIGPIPE`, is how `grep … | head`
  ends and is not counted) `data.pipe_status` lists every stage's code, and
  when the last stage still exited 0 the summary starts `exit=0 (pipe: stage 1
  exited 2): …` and a note says `exit` is the last stage's. A search stage
  (`grep`, `rg`, also behind `LANG=C`, `sudo` or `env`) that exited 1 matched
  nothing and is not named; one that exited 2 or more makes the call an error
  unless every stage after it passes lines on whole (`head`, `tail`, `cat`,
  `sort`, a filter search with no `-c`, `-n`, `-o` or `-l`) and it printed
  matches after the line's `echo` banners (its own `grep: …` error lines,
  through a `2>&1`, are not matches); then a note says its matches may be
  incomplete (`grep -rn x src tests | head` with no `tests`, `grep -s` on a
  missing file). A `| wc -l` that printed `0` stays an error. An exit of 0 whose
  stderr says `command not found`, `no matches found` or `No such file or
  directory` gets a note too: part of the line failed behind the status.
- **Why a search failed.** The error of a failed search stage (and the
  note of one that printed matches first) says why, from what is known and
  never from stderr that was thrown away (`grep -E 'eval(' -rn .
  2>/dev/null | head` once said "stderr says which" of an stderr the line had
  sent to `/dev/null`). In this order, the first that tells something wins:
  (1) the search's own `grep: …` line when the result holds it (its stderr, or
  its stdout through a `2>&1`), quoted as written; (2) a path the stage names
  that is not there, read from the words alone, with nothing run (a word with
  a glob, `$` or `~` is not judged, and a line that moves the shell is not
  read); (3) the stage run again, alone: `( cd -- <started in> && <the stage as
  the line spells it> </dev/null >/dev/null )`, stderr read, held to five
  seconds, in the same sandbox, never as a job, and in a subshell, so the
  session's folder does not move. The probe is for a search program written by
  its name (`grep`, `egrep`, `fgrep`, `rg`, `ag`, behind `NAME=value`s) and
  nothing else, and not for a stage with a `$` or a backtick outside single
  quotes or a `--pre` option. With none of these the words say that the
  error output was discarded and to run the stage on its own. A result that
  quotes grep's words adds how to write the pattern when they name a
  parenthesis, a bracket or a brace (`parentheses not balanced`, `Unmatched (
  or \(`, `unclosed group`): the character's escape toggled as the pattern
  has it (`write `eval\(` or use `-F``, `-Q` for `ag`). The words decide; no
  regex dialect is modelled, since `(` is an operator in an extended
  expression and a letter in a basic one. A job's result gets (1) and the
  static words only: nothing is run when a job ends.
- **A `head -N` that ended the output.** When the line's last stage is
  `head -n N`, `head -nN`, `head -N` or `head --lines=N` and stdout has exactly
  `N` lines, the note says the output stopped there, that counts from it are
  floors, and to use `text_search` for complete results.
- **Build output in a search.** When a `find`, `fd`, `rg` or recursive `grep`
  lists a path under a folder called `target` and that folder is ignored (a
  `.gitignore` line for it, or the `CACHEDIR.TAG` cargo writes), the note says
  the result includes build output, which `text_search` skips. A line that
  names `target` itself (`-not -path '*/target/*'`, `--exclude-dir=target`)
  is leaving it out or looking in it on purpose, and gets none.

The notes are `capability-io`'s `tools/bash_notes.rs` (the search's failure is
explained by `tools/search_failure.rs`); each is pinned there and in
`tools/bash.rs`, and the sandboxed launch path in `tests/sandbox.rs`.

## A `bash` call that went through other checkouts

A `find`, `grep -r`, `ls -R`, `tree` or `du` over a folder that holds other
checkouts of the repository (linked git worktrees) counts their copies of the
files, which the in-process tools never do. Its `data` then has
`nested_worktrees`, right after `exit`: a note of at most 500 bytes naming the
folder searched, the checkouts it went into (three, and how many more), what
that does to the output and how to leave them out. It is absent from every
result that did not go through them, and said each time one does, since each
count is made afresh. The rules for when it is left out, and the pins, are in
[weak-model guards](weak-model-guards.md#other-checkouts-of-the-repository-are-left-out).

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
applied (<brief>), so no command can run` (at most 180 characters) and whose
error holds the whole reason, fitted so the closing instructions are never cut
(400 bytes), and what still works. Neither holds a command, a setting or the
person's fix, which is theirs alone ([sandbox.md](sandbox.md), "When it cannot
be applied"). It has no `data`: nothing ran, and a failure with `data` would be
kept whole in history.

## Jobs: a `bash` command that outlives its call

A command is not killed because it is slow. A `bash` call that is still running
after its foreground budget, or that the model started with `background: true`,
carries on as the session's job; the call returns what the command has written
and says so, and the model reads the rest with `wait`. There is no
`timeout` argument, no kill that throws the output away and no guard that
redirects a retry through `| tail`: a slow `cargo test | tail -n 20` loses
nothing, since it is not killed, and `tail` prints at the end, when `wait`
returns it.

`bash`'s arguments are `command` and `background` (optional boolean). `timeout`
is not in the model's schema; `Shell::run`'s `timeout_secs` stays for the
user's own `!` shell and the app's commit, which are synchronous and killed at
their limit, never a job.

| Tool | Arguments | What it does |
| --- | --- | --- |
| `bash` | `command`, `background` | Runs the line. Still running after the foreground limit (60 s by default, `bash_foreground_secs`), or after a 2 s grace with `background: true`: returns `still running as job N after Ns`, the output so far, and a note saying `wait` and `stop`. A command that ends before then returns with `exit`. |
| `wait` | none | Blocks for up to the foreground limit. Returns the job's final output and exit code when it ends (summary `job N ended after Ns, exit=C`), or, at the cap, only the output written since the model last saw some, with `still running` and a note; the job is not stopped. It gives the result of the job it waited on, never another job's that ended unwaited (that one is given by the next `wait`, or told in the next request). With no job running, the result of the newest job that ended and was not given yet (the one the model last started, not an older one it was told of; the older is given by the next `wait`); with none: `error`, `no job is running`. |
| `stop` | none | Kills the job and the processes in its process group, and returns the output it wrote (summary `stopped job N after Ns`). With no job: `error`. A process that left the group (`setsid`, `setpgid`; GNU `timeout` does) is not reached, and the result says so. |

`wait` and `stop` are always advertised (a job is the model's to end, so there
is no state in which it must not be able to), have no arguments (`NoArgs`, a
`{}` schema) and are `read_only` and canonical: they are never gated by the
permission capability (they act on a job a command the model was already
allowed to run has started) and a call is always run by `ToolIdentity::Wait` /
`Stop`. The `bash` result has `exit` only when the command ended, and
`data.job` (the job's number) when the call is about a job (started, adopted,
re-issued); `exit` is absent from a result that says `still running`. A line
the model sent to the background (`cmd &`) has the `exit` of the shell that
started it and a `job`: that `exit` is not the command's. A line that went on
after its `&` (`./server & sleep 1 && cargo test`) has a `job` too, but the
`exit` of its last command, which is a check like any other: whoever reads a
result (the history, grounding) takes it for a command still running only when
it has a `job` and no `exit`, or when the line ends in `&` (not `&&`) or starts
with `nohup` (`capabilities_core::history::is_running_job`). The
results of `wait` and `stop` carry `data.command`, the command line of the job
they are about, so that whoever reads the end of a job (the model, grounding,
the task state) knows which command it is the end of; `exit` is there when the
job ended by itself, and absent when it was stopped or still runs. They carry
`data.of_job` too, the job's number, whether it ended, was stopped or still
runs: a field only the frontends read (`display_only`, so the model's copy goes
without it), because `data.job` cannot say it, and must not: a result with a
`job` and no `exit` reads as a command still running (`is_running_job`), which
the result of a job that ended is not.

**The limits.** The foreground budget is the setting `bash_foreground_secs`
(default 60, 1 to 300; one row beside the sandbox settings in the capability's
page and `config.yaml`, read at `configure`), taken by every session's next
command. The setting stops at half the hard limit, so that no value can leave
a command unable to become a job. The grace of `background: true` is 2 s: a
command that fails to start or ends at once comes back whole, and anything
slower is the job. `wait` blocks for the same budget as the foreground has. A
command that cannot become a job (one runs already, or it is the user's `!`
shell) is killed at the hard limit, 600 s, and the call returns `code: error`,
`killed at the Ns limit`, **with the output it wrote before the kill** in
`data`; the error says what to do (the model's: run it with `background` true,
then `wait`; or, when a job runs, `wait` for that job or `stop` it first, and
names it. The user's `!` shell has no `background`, and is told to narrow the
command or run it in a terminal).

**One job at a time.** The board (`capabilities_core::jobs::JobBoard`, kept in
the session's `SessionState`, so one session's job is not another's and it
survives a rebuild of the agent) holds one running job and the last eight that
ended. A second job is not made: a plain command that outlives its budget while
a job runs stays in the foreground, runs on to the hard limit (and is killed
there, with its output, if it does not end) and returns a note naming the
running job, `wait` and `stop`; a command sent with `background: true` while a
job runs is **refused at once, before anything starts**, with an error naming
the job, `wait` and `stop`, so that the model is never held for the hard limit
by a request that could not be a job.

**A job knows its run.** `JobBoard::register` takes the id of the run that
started it (`RunScope::id`: the agent's run loop for one model
turn's pass), and the board's `JobReport` and `Finished` keep it as `run_id`.
It is how a job is tied to who asked for it: what the board says of it
(whether the next request is told of its end, and what a stopped turn takes
with it) depends on it, below. A run that `wait`s on the job (even when it
times out) or sends its command again is recorded on it as interested
(`JobReport::interested`, `JobBoard::note_waited` and `note_interest`); the job
stays the starter's, and only a stop of that run ends it.

**The same command again is the job.** A `bash` call whose command, as
`bash_guard::is_the_jobs` compares it (`2>&1` and trailing filter stages like
`| tail -n 20` taken off), is the running
job's returns that job's status (as `wait` would, without blocking) and starts
nothing: a model that re-sends the build it started never runs it twice.

**A process the line sent to the background is the job.** `cmd > log 2>&1 &`
ends its shell at once and leaves the command running in the shell's process
group. When the shell has exited, the group is still alive
(`process::GroupWatch`, which does not count a zombie) and the line itself
sends something to the background (the shell line parser sees an `&`,
`ShellLine::backgrounds`; `&&`, `&>`, `2>&1` and an `&` in a quote are not
it), and no job runs, the group is registered as the job
(`JobOrigin::Adopted`) and the call returns with its own exit code and a note
saying it is job N; its output stays what the group writes into the pipes while
they are open. What a program leaves running for itself, with no `&` in the
line (a Gradle or a dotnet build server, `sccache`: `./gradlew build` ends and
the daemon stays), is not a job: the call returns at once with the shell's
result and a note that a process was left that nothing tracks, and the run is
let go (nothing waits for the pipes the daemon holds, and they go on being
read until they close, so the daemon is not killed by a closed pipe). The
same note, with another reason, is given when a job already runs and the `&`
line cannot be a second one (it names the job; the call returns at once, also
when the process holds the pipes, for no job can be it), and, with a third, for
the user's own `!` shell, which has no jobs. How long a left group is watched
costs little: it
is looked at every 100 ms for the first five seconds and every second after,
through the one process found in it, and a released run is not looked at at
all.

**Where a job's effects go.**

- The shell's working directory is moved only by a command that ends in its
  call. A job that ends later does not move `bash_cwd` (`finish_output`'s
  `moves_cwd`), whatever it `cd`'d to.
- The sandbox and the permission decision are taken when the command starts,
  and the job keeps them for its life; what the sandbox allows is said in the
  result of the `wait` that sees it end.
- There is no cap on a job's lifetime: a dev server may run for the session.
  What ends a job is `stop`, the command itself, or the session.
- Teardown always kills: a session boundary (`NewSession`, `ResetSession`,
  loading another session), the agent's shutdown and `Drop` of the last handle
  to the run send `SIGKILL` to the job's process group at once (`stop` then
  waits up to 2 s for the group to be gone), and send it again at each look
  while something runs in the group (a child forked across the kill, which
  macOS does not stop), so no server started under the
  line outlives lulu. Nothing is signalled for a run that is over, whose group
  id may be another process's by now. A process that left the group with
  `setsid` or `setpgid` (GNU `timeout` does, to signal its child) is not in it,
  and escapes `stop` and these kills; `stop`'s result says so. A rebuild of
  the agent for a model or a config switch keeps the session's state, and so
  its job. A cancelled call kills the whole process group of a command that is
  not yet a job.
- Stop means stop. A job outlives the call that started it and a turn that
  ends or **fails** (the next message resumes the turn and can `wait` for
  it), but not a turn the user stops: a stop is `AgentOp::Cancel`, which
  aborts the turn's task, and dropping the run loop drops its
  `AfterTurnGuard`, which kills the job whose `run_id` is the run's, or one of
  the runs of the unfinished turn the run resumes (`JobBoard::end_run`, a
  `SIGKILL` to the group) before the journal's
  `TurnCancelled` line is written, and awaits the group being gone before the
  cleanup the session layer waits for, so "Cancelled" reaches the user after
  it. The line names the job (`command`, `status: job_stopped`), and the turn's
  saved marker and the note that resumes it say so
  ([sessions.md](sessions.md)). The session layer calls it again for the run
  as the turn is recorded cancelled (idempotent), which closes the window where
  the stop lands after the loop returned and before the task ended. A job
  ended this way is never news (the next request does not say it ended) and
  never a `wait` result: nobody is left to be told, and it is marked
  `Finished::stopped_with_turn`. A `wait` or a `stop` that finds it the newest
  ended job says that the stop ended it and that it has no result, and does not
  look past it for an older result (which could be a stale run of the same
  command); the journal digest lists the call that started it as
  `stopped with the turn`, not `running`. The jobs of the stopped runs that
  ended on their own before the stop are only marked told, so no news reopens
  them, and stay waitable: the next message resumes the turn and its `wait`
  still gives their result. The job is filed as ended at
  once, while its group is going down, so it does not hold the board's one slot
  against the next turn's job. The same stop sees the jobs of a run that is
  stopped after the run loop's own teardown has begun: the session layer's call
  returns what it ended, and journals the `TurnCancelled` line and names the
  job in the saved marker when the run's own teardown did not. **The stopped
  run and the failed run it resumes are one user turn.** A failed turn keeps
  its job and the next message resumes the turn under a new run id; when the
  run that resumes it begins, it tells the board the runs of the turn it
  resumes (`JobBoard::join_turn`, from `Recovery::runs`), and its stop, in
  the guard and in the session layer's late call alike, ends the job of any of
  them, journalled under the stopped run and named in the marker as for its
  own job. A **retry** and a turn whose recovery is spent resume nothing, and
  a failed turn's job they leave is not theirs. A turn that
  **panics** is a failure, not a stop: the guard's drop on unwind leaves its
  job running, as a failed turn's. **A deny is not a stop.** Denying a call
  ends the turn, but it is the call that is refused, not the work.
  `AgentOp::answer_approval` sends the answer and then a stop, so the user can
  say why in the next message, and that stop is its own op,
  `AgentOp::CancelDenied`, not `AgentOp::Cancel`. The agent tells the board
  (`JobBoard::note_denied`) before it aborts the turn on that op, and `end_run`
  of that run ends nothing, in the guard and in the session layer's late call
  alike; the turn is recorded cancelled and resumed, and only its job
  stays, like a failed turn's. Every `Cancel` (Esc, the stop button) is a stop
  and ends the jobs, whatever was answered before it: nothing is remembered
  between ops, so a deny answered with no stop after it, in a turn that goes
  on, leaves a later `Cancel` of that turn a stop.
- What a stop does not reach, said plainly: off Unix only the shell is killed
  and what it started survives (there is no Job Object, `process.rs`); a
  process that left the group (`setsid`, `setpgid`, GNU `timeout`) is out of
  reach; a run let go (`Left::Helper`, a daemon a build left; `Left::Untracked`,
  an `&` line refused as a second job) is on no board and is not ended; a job
  a run outside the stopped run's turn started (an earlier, completed turn's)
  that the stopped run only waited on belongs to that turn and survives; a lulu that is killed or crashes signals nothing,
  and the group is orphaned until it exits.

**The model is told, not polled.** The run loop adds what the model must hear
and a tool call cannot carry: a job that ended unnoticed, an answer given while
one runs, the poll of its log ([weak-model guards](weak-model-guards.md#polling-a-job)).
Only for a job **the run counts as its own**: one it started, one that a run of
the unfinished turn it resumes started (a failed turn keeps its job, and the
next message runs under a new id), or one it took an interest in by waiting on
it or sending its command again (`JobReport::run_id` and `interested`). The news
of any other job, which ended while no one looked, is never a message to the
model and never reopens a finished answer (`JobBoard::take_news` takes the
run's own ids and splits the news as `own` and `other`); the run records it as
`NudgeKind::JobEndedEarlier` in the trace and the log, and `wait` still gives
the result when the model asks. A job an unrelated earlier run left running
does not hold this run's answer either. The trace says of `JobEndedEarlier`,
and of `JobStopped`, that it was recorded and not sent to the model
(`NudgeKind::recorded_only`), and the log names the job (id, command, how it
ended) and holds none of its output.
`AgentOp::OneShot` marks a session whose process ends with its prompt (`lulu
-1`): a job still running when the turn ends is stopped with a notice, however
the turn ends, a failed one included (no next message will resume it).

**The descriptions** are short and local: `bash` says "A command still running
after the foreground limit (60 s by default) becomes a background job: then
`wait` for it.", and the
`background` argument says what it starts and to `wait`; `wait` and `stop` say
what they return. None advises `&`, `nohup` or a log file to `read`: the job is
the tool for that, and a command that backgrounds itself with `&` is adopted
anyway.

Pinned by `capabilities/io/src/tools/jobs/tests/` (a fast command with
`background`, a server that never ends and `stop`, `wait` at its cap and at the
end, cancel kills the group, a session's teardown, the working directory left
alone by a late job, a second command at the hard limit, a second
`background` refused at once, `wait` giving the result of its own job, the
same command again, an adopted `&`, a helper a program starts for itself left
untracked), `sdk/shell-jobs/src/jobs.rs` (the run, the board, a result
taken by its job, a run that is over never signalled, a released run let go,
a sink attached to a run, the board's subject, `job_label`, a stopped run's
job ended with its group and no news, another run's job left running, the jobs
of the turn a stopped run resumes ended with it and an earlier turn's left
running, news split by run),
`process.rs` (`GroupWatch`), `bash.rs`'s
tests (the hard limit keeps the partial output, the user's shell is not told
of `background`), the golden schema
`tests/golden/io.json` and `golden_schemas.rs` (`background` and no `timeout`),
and the run-loop side by `run/tests/bad_model/jobs/` (a stopped turn
ends its job; an earlier run's job is no news, after an answer or a tool call,
and `wait` still gives it) and `bad_model/recovery/jobs.rs` (the journal names it; stopping the resumed run
ends the job the failed run left, in the guard and in the late call).

## What a `wait` and a `stop` show

The two tools take no arguments, so a step that read only the call would say
`Wait for the background job` and nothing of which command it waits for. The
step names it, in three places that each take it from one source:

- **The label.** `Runner::tool_label` is fixed when the call starts, and a
  `wait` or a `stop` is given the board's subject
  (`JobBoard::subject`: the running job, else the newest one that ended and
  whose result was not given, the one the tool is about to act on) through
  `capabilities_core::job_label`: `Wait for just verify…`, `Stop just verify`.
  The text is `command_label`, the rule a `Run` row's headline follows, so each
  frontend cuts it by width as it cuts a `Run`. The turn record saves the
  label, so a replay reads the same; a result's `data.command` sets it again
  (`agent::turn::job::settle_label`) for a record made before the label named the
  job, and for a run with no capabilities. With no job the label is the static
  `Wait for the background job`.
- **The output while it waits.** `wait` attaches a line reporter to the job's
  run (`ShellProcess::attach`, the reporter `bash` uses) for the time it blocks, from the
  end of what the model has been shown (`JobBoard::unseen_cursor`, which does
  not move it), so the step streams the job's lines as `bash` did and a line the
  model was given before is not shown again across two waits. The stream is
  display only: the result clamps a large output to a head and a tail, and a
  line it cuts may have been shown as it came. The reporter is let go when the call returns or is cancelled
  (`ShellProcess::detach`); the run then keeps writing to its own record. `stop` has
  nothing to stream: the job ends in the call.
- **The link.** `data.of_job` of a result, and `data.job` of the `bash` result
  that started the job, tie a `wait` or a `stop` to its `bash` step
  (`agent::turn::job`). The same command sent again while its job runs gives
  the job's status with `data.again` (display only, declared by `bash`), and
  only such a result joins the step that started the job: a later `bash` step
  that starts a job of the same number and command, as a resumed session does
  (its numbers begin at 1 again), is a start of its own. The command the step
  shows is the one the linked `bash` step sent, whole; a result's
  `data.command` is kept cut in a saved record, so it speaks only when no
  step is linked. A step with no result yet takes the nearest earlier
  `bash` step that carries a job: one runs at a time, so it is the one.

## What `bash` reports while it runs

Not part of the tool's arguments or result, so no metadata changes: a tool
call has `CallScope::progress` (`capabilities_core::ToolProgress`),
and `bash` reports the whole lines its command prints as they arrive, both
streams together, up to `MAX_EXCERPT_CHARS` bytes (the budget its result is
clamped to) and never the wrapper's working-directory line. The run loop sends
each chunk as `RunEvent::ToolProgress` and the session as
`AgentEvent::ToolProgress`, between the call's start and end. A `wait` reports
the lines of the job it waits on the same way ([above](#what-a-wait-and-a-stop-show)).
The model sees none of it: the result is still the one record of the output, and a frontend
shows the lines until the result replaces them
([frontends](frontends.md)). Pinned by `state/progress.rs` and
`state::tests::bash_reports_a_line_before_the_command_ends` (io),
`tools/jobs/tests/carrying_on.rs` (`wait` reports a job's lines once), `run/tests/streamed_tool_output.rs` (the order of events, and a secret
printed mid-run never shown raw) and
`turn/tests/progress.rs` (the reducer).
