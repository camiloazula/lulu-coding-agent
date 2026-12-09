# Proposal: a Trace view of a session, drawn as a node graph

Status: built. The app's spec for the Trace view is [app.md](app.md) §16, and
for the running line §7; this page keeps the reasoning and what was weighed.
It amended [app.md](app.md) §5, §7, §14 and §15, [frontends.md](frontends.md)
(what the reducer holds) and, for saved sessions, reversed the decision on
#488 in [sessions.md](sessions.md): a session now keeps a record of what each
turn did, and a saved turn is drawn from it (§6).

Asked for after a trajectory view in another harness was put beside Lulu's
window: a timeline band over a list of typed rows, and an inspector with the
payload, the result and the timing of the row chosen. The ask: have that in
the app, not as a list but as something spatial, a graph of good-looking
typed nodes on a plane, and say whether telemetry is the way to build it.

In short:

1. **Yes to the view.** It answers what the transcript cannot: where a turn's
   time and tokens went (the model, the tools, waiting on you), what ran side
   by side, and what each request cost.
2. **Not through telemetry.** The trace has the *shape* of the telemetry
   spans, and is fed from the same places in the run, but it is a typed read
   of the turn reducer, not a read of `tracing` spans (§2).
3. **A canvas.** The session is a plane you pan and zoom: every turn a frame,
   every request, call and wait a typed node with ports, joined by curved
   edges, time running top to bottom (§4).
4. **Live sessions first.** A saved session had no steps on disk (#488), so
   the view first drew what this launch saw. Keeping a trace on disk was a
   second decision, with its cost, and is now built (§6).
5. **One more, on its own:** a running line along the top of the content
   area, the TUI's progress bar brought into the window (§10).

## 1. What lulu already knows about a turn

Three records exist, and none is the view's source as it stands.

| Record | What it holds | Why it is not enough alone |
| --- | --- | --- |
| The turn reducer, `agent::turn::Transcript` | Every block of a live turn in order: your message, thoughts, text, each tool call with its label, arguments, result, status and `elapsed_ms`, folded reads, the turn's tokens and time | No request boundaries (which model call a thought or a tool call belongs to), no wall-clock start per block, no per-request tokens or cache, no time spent waiting on an approval. Gone when the app quits |
| The telemetry spans (`session.turn` › `agent.iteration` › `gen_ai.call`, `tool.call`) | The right tree, with times, per-request tokens (cache read and creation too), the stop reason, payload sizes, the approval's decision | Strings on a process-wide subscriber; payloads only under the capture flag; they go to the log file and an OTLP sink, and nothing reads them back |
| The journal, `events.jsonl` | A line per tool run, with a timestamp and a 180-character summary | Lossy, trimmed to 400 lines, workspace-writable, no model calls at all ([sessions.md](sessions.md)) |

## 2. Why not telemetry

The spans are tempting: the tree in the telemetry crate's own doc is the tree
this view draws. Three ways to use them, and what each costs:

- **Read the OTLP sink back.** It needs a server (MLflow) for a local,
  offline-first app, and telemetry is inert until an endpoint is set. No.
- **A third layer on the subscriber that keeps closed spans in the process.**
  Cheap for times, and wrong for the rest:
  - a span's name and fields are strings that "can drift" (the crate says so);
    a window that draws a node per span would key on a string, against the
    rule that an enum is the one source of its variants;
  - the subscriber is process-wide and the app runs many sessions: spans
    interleave, and `session.id` is recorded late on the turn span;
  - payloads on spans are gated by the capture flag and shaped for export
    (redacted JSON strings); the view wants the arguments and the result the
    reducer already holds, typed;
  - the logger's level and the reload handles could silence the view;
  - telemetry knows no session and picks no location, so it could never keep
    a trace beside a session (§6).
- **A typed trace, fed where the spans are opened.** The run already stands at
  every boundary the view needs (it opens a span there). It sends an event
  there too, the reducer folds it, and the trace is a second read of the
  reducer. This is the proposal.

So telemetry and the trace are two readers of the same moments, with the same
names for the same things (turn, request, tool call). MLflow stays the way to
send a run *out*; the Trace view is the way to look at it *here*, with no
setup and nothing leaving the machine.

## 3. The trace, as the SDK holds it

The rules of a turn live once, in `agent::turn`. The trace is one more read
of that reducer, `Transcript::trace()`, so the TUI or ACP could draw it later
without a second set of rules; this proposal draws it in the app only.

```text
Trace
 └─ TraceTurn        n, began (wall clock), elapsed, tokens, how it ended
     └─ Node         id, kind, label, began_ms (from the turn's start),
                     elapsed_ms, status, request (which model call it
                     belongs to), cell (column and row in the turn), detail
     └─ Edge         from, to, kind (call, result, next)
```

`kind` is an enum, and the node's type, colour and icon come from it:

| Kind | From | What the node says |
| --- | --- | --- |
| `You` | `Block::UserBar` | The first line of your message |
| `Prompt` | `RequestStart`'s `sent` (what the request was sent) | `Initial system prompt`, or what changed since the request before: `System prompt and tools updated`; only where something did |
| `Request` | new events, below | Model name, `in → out` tokens, cache read %, time to first token, stop reason |
| `Thinking` | `Block::Thinking` | How long, first line |
| `Text` | `Block::Text` | First line; the last one of a turn is the answer |
| `Draft` | `Block::RejectedDraft` | Which capability sent it back, and why |
| `Tool` | `Block::ToolCall` | The tool's label (verb and target, never its name), size and time (`present::meta`) |
| `Fold` | `Block::Steps` | `6 files`; opens into its calls |
| `Waiting` | `ApprovalRequest` to its answer; the question card | How long the turn stood waiting on you, and the answer |
| `Hook` | `HookRunning` | A hook that ran past 300 ms, by its label |
| `Context` | `Compacting`/`Compacted` (with the model call that wrote the summary), `PromptCut`, `Shed` | What was cut, `before → after`; `Shed 2 old tool results`, the tokens freed and the calls |
| `Nudge` | `Nudged` (a guard's own message to the model, by its `NudgeKind`) | `Lulu asked again` and why: `Announced an action, made no call`; what lulu sent, as the model was sent it |
| `Setting` | `ModelChanged`, `ToolsChanged`, `SessionSettingChanged`, `SessionSettingKept` | `Model changed`, `Mode changed`, `Tool removed`, `Tools added`, `Mode kept`; was and is |
| `Unplaced` | what the reducer could not place, counted by kind | `2 events could not be placed`, the kinds on its page |
| `End` | `Stats`, `Cancelled`, `Incomplete`, `Failed` | How the turn ended |

What the reducer did not hold, and the trace needed:

- **Request boundaries.** Two events, `RequestStart { n }` and
  `RequestEnd { n, usage, first_token_ms, stop }`, sent where
  `agent.iteration` and `gen_ai.call` are opened and closed. `usage` carries
  the cache read and creation counts, which only the span had before. Every
  block between the two belongs to request `n`.
- **What a request was sent.** `RequestStart` carries it after redaction
  (`agent::sent::RequestSent`): the system prompt, the blocks the
  capabilities added to it and at the request's end, each by who added it,
  the tools, the reasoning, max tokens and tool choice, each piece by a
  version (128 bits of its SHA-256) and its text only when the session's
  last request was not sent that version. The reducer keeps each version once, to a
  bound (`KEPT_BYTES`), and a request by its versions; a Prompt node stands
  where they changed.
- **A start per block.** The reducer keeps `elapsed_ms` and an `Instant` for
  what is running. Each node keeps its offset from the turn's start, and the
  turn keeps one wall-clock time, so the inspector can say `15:44:49` and a
  zoomed-out turn can draw its time.
- **Waiting.** The time between an `ApprovalRequest` (or a question) and its
  answer, kept as a node of its own and taken out of the tool call's time, so
  "the tool was slow" and "it waited for me" are never the same node.
- **What lulu says on its own, and what changes around a turn.** `Nudged`
  is sent where a guard adds a message of its own (the guards decide; it only
  tells), `Shed` where a request is shed to fit, `ModelChanged` and
  `ToolsChanged` where a rebuild is adopted; `SessionSettingChanged` says what
  a setting was. What arrives with no turn open is kept with the turn before
  it, after its end (before the first turn: above its message); what has no
  place at all is counted, never dropped in silence. Your own `!cmd` is told
  to the reducer by the frontend that ran it (`Transcript::ran_locally`).
- **A call is one call.** A call is known by its turn, its id and how many
  of the turn's calls had that id before it (`CallRef`), since an engine may
  name its calls `call_0`, `call_1` in every reply; the model and ACP are sent
  the id alone.

None of this changes what the other frontends draw: the new events are ones
the transcript's drawing ignores.

## 4. The view: a canvas

The session is one plane. Time runs top to bottom, the way the conversation
already scrolls, so the two views of a session read in the same direction.
You move over it, in and out of it, and choose a node to read it.

```text
┌ Chat | Trace ──────────────────────────────────────────────────┐
│ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  [ − Near + ] │
│ ╭ Turn 2 · 18.4s · 41.2k → 1.1k ─────────────────────╮         │
│ ┆                 ┌ You ──────────┐                  ┆         │
│ ┆                 │ explain this… │                  ┆         │
│ ┆                 └───────○───────┘                  ┆      ─  │
│ ┆                 ┌───────○───────┐                  ┆    ───  │
│ ┆                 │ Model · req 1 │                  ┆      ─  │
│ ┆                 └───────○───────┘                  ┆   rail  │
│ ┆         ╭───────────────┼───────────────╮          ┆         │
│ ┆ ┌───────○──────┐ ┌──────○──────┐ ┌──────○───────┐  ┆         │
│ ┆ │ Read         │ │ Search      │ │ Run          │  ┆         │
│ ┆ │ index.html   │ │ "resume"    │ │ ls -la       │  ┆         │
│ ┆ └───────○──────┘ └──────○──────┘ └──────○───────┘  ┆         │
│ ┆         ╰───────────────┼───────────────╯          ┆         │
│ ┆                 ┌───────○───────┐                  ┆         │
│ ┆                 │ Model · answer│                  ┆         │
│ ┆                 └───────────────┘                  ┆         │
│ ╰────────────────────────────────────────────────────╯         │
│ ╭ Turn 3 · running ──────────────────────────────────╮         │
└────────────────────────────────────────────────────────────────┘
```

### Where it lives, and the switch

- **A mode of the centre column.** Trace takes the place of the conversation
  while it is on; the sidebar, the composer under it and the pane stay, so a
  turn can be sent and watched from the canvas. It is not a block inside the
  conversation (a plane that pans inside a list that scrolls fights it) and
  not a pane tab (the pane is 320 to 760 px, and it is where a node is read).
- **The switch is in the strip**, a two-part control with an icon and a word
  each: `Chat` and `Trace`. `Chat` and not `Conversation`: the strip is 34 px
  and the shorter word leaves the title its room. `Trace` and not `Graph`:
  it names what is shown (what ran), not how it is drawn.
- **Its icons** are two more `Chrome` shapes, each used by nothing else:
  `Chrome::ViewChat` is Lucide's `messages-square` (two bubbles; the single
  `message-circle` is the You node's) and `Chrome::ViewTrace` is `workflow`
  (two nodes joined by a line). The part in use is on `raised` with its word
  in `text` and its icon in `accent`; the other is `muted`. Under the width
  where the strip gets tight the words go and the icons stay. Each part's
  tooltip is its name alone: a control never names its key (app.md §6).
- **The other ways in.** `⇧⌘T`, the View menu's item and a palette row
  switch the view; a search hit opens its session at its turn on either view.

### The plane

- **Ground.** `bg`, with a dot grid in `line` every 24 px that moves and
  scales with the plane, so a drag is felt.
- **Pan.** Two-finger scroll, or a drag, on empty ground or on a node alike:
  at Near a fan's row is mostly cards, so a press that moves past a few
  pixels pans wherever it began, and one let go where it began is a click
  (on a node it chooses the node, on the ground it clears the choice).
- **Zoom.** Pinch, or `⌘` with the scroll wheel, about the pointer; a zoom
  control and Fit at the top right, in one row; and in the plane's own key
  context `=` in, `-` out, `0` Fit (`⌘=`, `⌘−` and `⌘0` are the window's text
  size). Zoom is in three steps (below), not a free scale.
- **Turns are frames.** Each turn is a rounded region with a 1 px dashed
  border, clear in both themes, and its title inside it at its top left
  (not a legend across the border, which a window paints over its words):
  `Turn 2 · 18.4s · 41k → 1.1k`. Frames follow each other top to bottom
  with a gap, so the whole session is one column of frames. Opening the view
  shows the last turn, its top in view (the whole session when it fits).
- **The timeline.** What is built in place of a map of the plane (app.md
  §16): a strip across the view's top with the Far step's lanes (Model,
  Tools, Waiting), every turn a block as wide as its share of the time lulu
  worked, the time between turns a fixed gap. A window on it marks the part
  of the plane in view, and a drag of it, a press on a bar (which chooses its
  node) or on a turn's name moves the plane. It took the place the turn rail
  had on the plane (the rail stays the conversation's, app.md §7): the rail
  said where the reader was among the turns, the timeline says that and where
  the time went. Whatever the view places (opening, Fit, a turn shown, the
  node chosen kept in view) is placed in the part of the view clear of the
  controls at the top.
- **Live.** A running node has the turning ring of a running step, and the
  edge into it carries a dash that moves on with the window's 80 ms tick (no
  frame callback: app.md §5). The plane follows the newest node unless the
  reader has moved it (the transcript's rule): it moves by itself only when
  a node came out of view, just so far that it is in view, and never for an
  event that adds no node or a node already in view; sending a message, or the
  `Follow` chip, makes it follow again. The chip shows at the plane's foot
  while a turn runs and the reader has moved the newest node out of view.

### The layout

A turn is not an arbitrary graph: it is a line of requests, each with a fan
of calls that join again. So the plane is spatial, and the layout is still a
rule and not a solver, with no graph library taken on:

- **Rows are steps in time.** You, request 1, the calls of its reply,
  request 2, and so on, downward. A row is as tall as a node plus the room
  an edge needs to curve (the card + 48 px).
- **The spine is the middle column.** You, every request and the end sit on
  it, so the eye follows one line down the turn.
- **Calls of one reply sit in one row**, centred on the spine. Calls that
  ran side by side are literally side by side; a reply with one call keeps
  it on the spine. More than five fold into one `Fold` node, whose page in
  the pane lists its calls, so a turn grows down and never far sideways.
- **Waiting sits on the edge** into the call it held, a small `warn` node,
  so a wait reads as a stop on the way and not as work. Several waits on one
  edge (a fold of gated calls) are one node that counts them and says their
  total (`6 waits · 12.4s`).
- **Thoughts and text ride in their request's card** (the first line of the
  text is the card's title; a request that wrote none says what it did,
  `Called 3 tools`), and are read in the request's page in the pane. A long
  turn stays short.
- **Later:** a compaction, and a side agent (`/aside`), are a branch to the
  right of the spine in a frame of their own inside the turn's.

`agent::turn` gives each node a cell (column, row); the app turns cells into
points. The reader does not drag nodes: a layout moved by
hand would have to be kept per session and defended against every new event
of a live turn.

### The nodes

A node is a card on `surface` with a 1 px `line` border and the radius of
the transcript's cards, about 220 px wide (seventeen of the chrome's letters,
so it grows with the text size, as every size of the plane does).

- **Top row:** the type, as an icon tile and one word. The tile is 24 px
  square with a 6 px radius, filled with the kind's colour at 14%, and holds
  the kind's 14 px icon in that colour; the word (`Model`, `Read`, `Run`,
  `Edit`, `Search`, `Waiting`) follows it in the same colour, Medium. At the
  right end, the status glyph when there is one to show (the turning ring,
  the circled question, the circled cross, the pause), else its time.
- **Second row:** the title in `text`, one line, cut with `…` (a path cut
  from the left, so its file's name stays), and after it what qualifies it
  in `muted`, as wide as it needs (`112 lines`, a request's `12k → 96`). A
  request's thought time and its model are the caption's and the facts
  block's, not the card's. The cards keep one height, so the rows of a turn
  line up.
- **Ports.** A 6 px ring on the top edge (in) and the bottom edge (out), in
  the edges' colour; filled with the kind's colour when the node is chosen.
- **Status** is the left edge, 2 px: nothing for done, `accent` for running,
  `warn` for waiting on you, `err` for failed, denied or stopped. Done is
  quiet: a plane of green ticks says nothing.
- **Hover** raises the border to `hint`. **Chosen:** the border and the ports
  take the kind's colour, and the edges touching it brighten.

Colours are the tokens the theme already has, so every preset and the colour
picker carry over with no new hue:

| Kind | Token | Why this one |
| --- | --- | --- |
| You | `text` on `raised` | Yours, neutral |
| Request, Thinking | `ahead` (Thinking has no fill) | The violet the meter's card already uses for what the model is sent |
| Text, the answer | `accent` | Lulu speaking |
| Tool, Fold | `tag_path` | A path and a call are the same blue |
| Waiting | `warn` | What `warn` already means in the sidebar |
| Hook, Context, Prompt, Setting | `hint` / `chip_paste` | Machinery, set back |
| Nudge | `accent` | Lulu speaking, as the answer |
| Not placed | `hint` | Said, not shown off |
| Failed, denied | `err` on the edge | Never the whole card |

### The icons

A node is known by its icon before its word is read, and at the Mid zoom the
icon is most of what is left of it. A step in the transcript has no type icon
(its glyph is its status), so this is a fourth family in `icons.rs`,
`icons::Kind`, beside `Glyph`, `Chrome` and `Page`, under the same rules:
Lucide shapes at 14 px, named in `icons.rs` only, and no shape with two
meanings. Where the app already has a shape for the same meaning, the node
takes it; the rest are new and added in `assets.rs`.

| Kind | Icon (Lucide) | Shared with |
| --- | --- | --- |
| You | `message-circle` | new |
| Prompt | `file-sliders` | new (the scroll is the skills') |
| Request | `cpu` | Settings › Defaults: the model |
| Thinking | `sparkles` | the reasoning glyph |
| Text, the answer | `text-align-start` (Lucide has no `text`) | new |
| Draft | the counter-clockwise arrow | the rejected-draft glyph |
| Tool: read | `file-text` | new |
| Tool: search | `text-search` | new (the magnifier alone stays the search field's) |
| Tool: write, edit | `file-pen-line` | new (the pencil alone stays Rename's) |
| Tool: run | `square-terminal` | new |
| Tool: web | `globe` | Settings › Web search |
| Tool: MCP | `plug` | Settings › MCP servers |
| Tool: skill | the scroll | Settings › Skills |
| Tool: any other | `wrench` | Help › What each tool does |
| Fold | `layers` | new |
| Waiting | the circled question mark | the waiting-on-you glyph |
| Hook | `webhook` | new |
| Context | `fold-vertical` | new |
| End | the circled check, the circled cross, the pause, the triangle | the glyphs for done, failed, stopped by you, stopped early |

The tool's family comes from its `ToolIdentity`, the enum the steps are
already named through (`present_step`), never from the tool's name; a tool
with no identity (an MCP tool) is `plug`.

Type is the tile on the left and status is the glyph on the right, so the
two never share a place: a failed read is a blue `file-text` tile with the
circled cross at the right end and the `err` edge.

### The edges

- A cubic curve from a node's out port to the next node's in port, 1 px in
  a quiet line colour (`hint` at 55 %: `line` is the ground's dots and
  vanishes under them), upright at both ends so it leaves and arrives
  straight.
- Three kinds, one look: request to call, call to the next request, and
  request to request when a reply made no call. The fan out of a request and
  the join into the next are what make side-by-side work visible.
- The edges of the node chosen are brighter (`muted`), and the rest stay
  back; later, so may the edges of everything on the path from You to it.
- The edge into a running node is dashed in `accent`, and the dash moves on
  with the window's 80 ms tick.

### Zoom in three steps

A card at 40% is a smudge, so zooming out changes what a node *is* rather
than shrinking it. Pan is continuous; zoom snaps between three, with no glide
between them: the window animates nothing on a frame callback of its own
(app.md §5).

| Step | A node is | A turn shows | For |
| --- | --- | --- | --- |
| Near | The full card | A few columns | Reading what happened |
| Mid | A chip: the type's icon and one word, 28 px high at the default text size, with its ports and its status edge; a wait is its glyph alone | A whole turn | The shape of a turn: fans, waits, failures |
| Far | Nothing: the frame is one block | The session | Where the time went |

At Far a frame is a block with the turn's title and four lanes drawn in it
(You, Model, Tools, Waiting): every node a bar against the turn's clock, a
model bar in two tones split where it began to write (its first text, else
the end of its last thought; the time to the first token the server reports
counts a thought or a call too, so it cannot make that split), a failed call
in `err`. The lanes are the SDK's (`TraceTurn::lanes`). That is the time
strip of the first draft of this proposal, kept where it earns its room: it
is what the graph becomes from far away. A click on a frame chooses its
turn; a double click, or `enter`, fits it.

Changing step keeps the reader's place: the turn at the middle of the view
(under the pointer, for a pinch or the wheel) stays there at the same share
of its height, and a node chosen stays in view. **Fit** takes the turn of the
node chosen (or the turn chosen, else the one in the middle) to the nearest
step at which its whole frame fits the view: Near when it fits there, else
Mid, fitting or not, since Far draws no node; and it centres the turn.

### Reading a node

- **The inspector is the pane's Steps tab.** It already shows a step whole,
  with search, copy and `←→`. A node chosen on the plane opens there; the
  tab gains a facts block over the content (type, status, started, took,
  tokens, the request it belongs to) for every kind, and a page for a node
  that has no step: a `Request` (its facts, then its reply, or the calls it
  made, each opening its call), your message, a fold (its calls), a hook or a
  cut, and the turn (the end, or a block at Far: its facts and where its time
  went). A page sits among the steps where its node is in time, and `←→`
  pass over the pages. No second inspector.
- **Hover shows a caption.** A pointer resting on a node for 350 ms, or the
  keyboard arriving on it, shows a small card beside it (to its right, to
  its left when there is no room, under it on a narrow plane, over it when
  there is no room under it; never over its node): the type's
  tile and word, the title whole and not cut, and the node's general facts,
  four at most. A request: took, tokens in and out, cache read, thought. A
  call: status, took, the size of its result, the time it waited on you.
  You: when it was sent. The end: the turn's time and tokens. At Far, a
  turn's frame shows the turn's status, time and tokens the same way. It
  matters most at Mid, where a chip is only an icon and a word.
- **The caption holds no payload.** Arguments, results and the reply are
  read in the pane; the caption is what tells you whether to open it. It
  takes no click, goes when the pointer leaves, on a press, a pan or a
  zoom, and a click on the node opens the pane and puts it away.

### Keys and the mouse

`↑↓` along the spine and from row to row (into a fan at its middle call, and
on into the next turn), `←→` within a row, `enter` opens the node in the
pane, `esc` clears a span marked on the timeline, then closes the pane,
then clears the choice, then walks the conversation's ladder (a question, a turn that runs), then leaves the view
(`agent::ladder::canvas`). The plane has a search field of its own, `Search
nodes` at its top left (`/`): it finds nodes by title and type and the plane
moves to each match. As built, the Steps tab's field is not it: that field
searches the step it shows, sits in the pane, which may be closed or in the
plane's place, and would lose the step's search if it served the plane. The switch is `⇧⌘T`;
zoom and Fit are plain keys in the plane's own key context (`=`, `-`, `0`),
since `⌘=`, `⌘−` and `⌘0` are the window's text size.

A click on a node chooses it and opens its step (or its page) in the pane
beside the plane, and the plane keeps the keyboard.
Where the pane takes the centre column's place (a window under 1280 px, or the
pane expanded), opening it would hide the plane: there a click only chooses
the node (and the caption shows), and `enter` or a double click opens it.
Beside it, the pane opening narrows the plane under the pointer: the node
chosen keeps its place on screen, and the second click of a double click
does nothing.

### Weighed and set aside

- **An outline with a time band** (the view in the screenshot): the
  cheapest, and too near what the transcript already is to be worth a switch.
- **Lanes only:** good at time, poor at what a node is; kept as the Far step.
- **A column of cards, top to bottom, no plane:** the first draft. It reads
  well and is not spatial: no sense of the session as a place.
- **Time left to right:** the second draft. A long turn becomes very wide,
  a card's title fights its neighbours for width, and the plane scrolls
  against the conversation. Top to bottom keeps cards wide and lets a turn
  grow the way a window scrolls.
- **A free graph** (a force layout, nodes dragged anywhere): pretty, and it
  throws away the one thing a turn has, its order.

## 5. How it is built in the window

- **Nodes are ordinary elements** placed absolutely on the plane at
  `cell × pitch + pan`, with the theme's `Slot`s and type scale, so text,
  hover, focus and the screenshot tests work as everywhere else.
- **The ground and the edges are painted** with `canvas` and
  `PathBuilder`, as the still ring is (`icons.rs`). A Far block's bars
  are elements, placed in pixels from their share of the turn's clock: a
  block on screen holds a few dozen.
- **Why zoom is stepped.** GPUI scales no element tree: a free zoom would
  mean painting every card and its text by hand, and losing focus, selection
  and the tests with them. Three node designs at one scale each need none of
  that, so the zoom is stepped (§8).
- **Only what is on screen is built.** A node is an element only while its
  rectangle meets the viewport (and the turn rail draws a tick a turn), so a
  session of forty turns costs what its visible part costs: a frame of forty
  turns of thirty nodes went from 36 ms with every node built to under 2 ms
  (a debug build), and a test holds it there.
- **Tests:** the reducer's trace is pinned in `agent::turn`'s tests (a
  recorded turn in, cells and edges out: a fan, waiting taken out of a call's
  time, a cancelled turn); the app has screenshot references for a short
  turn, a crowded one (a fan of twelve, long titles), one running, and each
  zoom step.

## 6. Saved sessions

A saved session was your message and the answer; its steps were not on disk,
by decision (#488). So the view first drew:

- a turn this launch ran has its trace;
- a turn replayed from disk is a frame of two nodes, your message and the
  answer, and the view says so in a quiet row, as the transcript does.

That was honest, and it was thin: the session you most want to look at is
often yesterday's. Keeping a trace reopened #488, whose reasons against a
record were its cost and its small value. The view changed the value; the
cost stands, and is paid. The record is built
([sessions.md](sessions.md), "What a turn did is kept beside the
transcript"):

- **Memory owns it**: `<id>.trace` in the home store, beside the transcript,
  never in the workspace, so it is not workspace-writable and can be drawn as
  fact. Deleted with the session; archiving moves nothing; search does not
  read it.
- **A line per turn**, in a versioned envelope memory owns (`TraceLine`,
  `TRACE_VERSION`), its body the reducer's own state at the turn's end (its
  blocks and the trace's log, `RECORD_SCHEMA`), so a turn read back is the
  state a live turn ends in and every reader is the live one. What a request
  was sent is kept once per record, by version. Text, thoughts and drafts
  keep their first lines, and their last where a request's stream broke
  during a call. That request keeps the calls the server delivered and its
  own error, and a request whose server reported no tokens says so
  (`usage_reported`), not a count of zero.
- **Payloads by reference, not by value.** Arguments up to 2 KB; a result as
  its envelope with each text cut to its first lines, and the path of its
  spill when it has one. A page says what was not kept where the record did
  not keep it.
- **Bounded** per session (2 MiB and 100 turns, cut back to the newest), and
  compaction leaves it alone: it is a record of what ran, not of what the
  model is sent.
- **Scrubbed**: memory redacts every string of a line before it is written.

A turn with no readable record (saved before the record was kept, or let go
past its bound) is still a frame of two nodes, under one quiet row over each
run of such turns (`present::UNRECORDED`).

Decided: the live view first (§7); the record followed, with the view in
hand.

## 7. Order of work

It was built in five steps, each behind the one gate, in this order:

1. **The trace in the reducer.** `RequestStart`/`RequestEnd`, a start per
   block, waiting as its own time, `Transcript::trace()` with cells and
   edges. SDK only, no drawing. The spans keep their fields; both are fed at
   the same call sites.
2. **The plane.** The `Chat | Trace` switch in the strip, the ground, pan,
   every turn a frame at Near: the cards with their `Kind` icons, the ports,
   the edges, the waiting nodes. Screenshot references.
3. **The session.** Fit, the turn rail, building only what is on screen,
   following a live turn; zoom at Mid and Far, the lanes in a Far frame.
4. **Reading a node.** The facts block on the Steps tab, a `Request` node's
   page, the hover caption, keys, search.
5. **The running line** (§10), which needs none of the above.

Not in this order of work: the record on disk and the view of a saved turn
(§6), built after it.

## 8. Decided

Decided on 2026-11-29, each as recommended above:

1. **The view is built**, as a mode of the centre column named Trace, with
   the `Chat | Trace` switch in the strip.
2. **Time runs top to bottom on one plane for the whole session.**
3. **Zoom is in three steps.** A free zoom is not taken.
4. **Nodes stay where the layout puts them.**
5. **Thoughts and text ride inside their request's card.** Reversed later
   for thoughts and rejected drafts: on the canvas nothing said the model
   had thought at all, so each thought with words and each rejected draft
   is a card under its request (`app.md` §16). The text still rides in it.
   Reversed again for thoughts on 2026-12-04: a thought card read as a step
   after the reply and doubled a thinking model's spine, so a thought rides
   in its request again, the card marks it (`sparkles` and how long it
   thought), and its words are the request page's Thinking tab. Rejected
   drafts stay cards.
6. **Saved sessions: live only, at first.** A turn replayed from disk was a
   frame of two nodes and said so. Reversed later: the record on disk (§6)
   is built, and a saved turn is drawn from it as it ran; one with no record
   is still the two nodes.
7. **The running line moves in a smooth pass** (§10).

## 9. Not done

- **No trace in the TUI or ACP.** The read is in the SDK, so either could
  draw it; neither is asked for.
- **No cost in money.** Lulu's models are mostly local; tokens and time are
  the units.
- **No comparison of two turns or two sessions**, and no export. MLflow does
  both today through `/telemetry`.
- **No editing.** The plane is a picture of what ran: no node is added,
  rewired or run again from it.
- **No tool schema page** in the inspector (the screenshot has one). The
  derived tool metadata could fill it later.
- **No way in from a turn's work row.** A click on a folded work's row in the
  conversation (`3 steps · 8.1s`) opening Trace on that turn was proposed
  with the view, and is not built.

## 10. One more: a running line over the content

Asked with the above, and independent of it: it needs nothing from the Trace
view.

The TUI already says what the conversation is doing at the top of the
terminal, with the terminal's own progress bar ([tui.md](tui.md) §4): a
running turn is indeterminate, a question waiting for you is paused and
full, a failed turn is red for 5 s, and a cancel, a denied approval and an
idle prompt show nothing. Without the line, the window has the ring on the
live line and the light on the session's title in the sidebar, and nothing at
the top of the content: a reader who has scrolled up, or is far from the live
node in Trace, has no sign that a turn runs.

- **Where.** Along the strip's bottom rule, over the centre column only,
  from the sidebar's edge to the pane's: 2 px, drawn over the 1 px `line`
  rule, so nothing moves when it comes or goes. Under Chat and under Trace
  alike. The sidebar and the pane keep their plain rule.
- **What it shows** is the TUI's bar, state for state, from the same read
  of the reducer (`agent::turn::Activity`):

  | Conversation | The line |
  | --- | --- |
  | A turn runs | A band of colour that crosses from left to right, again and again |
  | A question waits for you | Full width, `warn`, still |
  | The turn failed | Full width, `err`, for 5 s, then gone |
  | Idle, cancelled, a denied approval | Nothing: the `line` rule |

- **The band.** A third of the column wide: `accent` that rises from
  nothing, `glint` at its heart, and falls to nothing again, so the colour
  comes and goes instead of a block sliding by. It enters at the left edge,
  crosses, leaves at the right, and starts again: one pass in 2.2 s.
- **What moves it.** A smooth pass, at the display's rate: decided
  2026-11-29, with the 80 ms tick and the smooth pass side by side in the
  prototype. At the tick the band moves a twenty-eighth of the column a
  step, which on a wide window reads as a stutter, and a line this thin has
  nothing else to look at. This is the one exception to the rule that the
  window's motion follows its tick (app.md §5: the ring and the light stay
  on it), and it is kept small:
  - it runs only while the session in front has a turn running and its
    window is the active one, on a clock that moves; a window behind
    another, a session not in front, a held clock and less motion asked for
    draw the still line instead, and ask for no frame at all;
  - the line is a view of its own (`run_line::RunLine`), mounted cached in
    the shell over the strip's rule, and it alone asks for frames
    (`Window::request_animation_frame`): a frame draws the line and the
    shell around it, and takes the session from its cache;
  - a 16 ms timer for the line alone was the fallback in case a frame drew
    the whole window. In GPUI it would cost the same as a frame: any
    notification draws the window, and every view on the way from the root
    to the one notified is drawn again. What a frame costs is decided by
    where the line hangs, not by what wakes it, so the line asks for frames.
- **What a frame costs, measured.** Headless, a debug build, a window of
  1440 px with sixty sessions in the sidebar and a turn running, over a
  second (`-- line` in the screenshot tests, `only_the_line_asks_for_frames`):

  | | Line | Shell | Session | Frames that drew | Time in them | Worst frame |
  | --- | --- | --- | --- | --- | --- | --- |
  | The tick alone (the line still) | 13 | 15 | 15 | 14 | 14.0 ms | 1.9 ms |
  | The band at 60 Hz | 72 | 73 | 13 | 60 | 40.3 ms | 1.7 ms |
  | The band at 120 Hz | 132 | 134 | 14 | 120 | 63.3 ms | 1.5 ms |

  A frame is timed whole: the clock moving on, what it wakes, and the draw
  that follows, which a test window makes as it settles. The session is drawn
  at the tick and never at the frame rate; the shell, which holds the column
  the line lies in, is drawn once on every frame, the line's and the
  tick's, a frame of the line costing about 0.6 ms against about 1 ms for a
  tick's, which draws the session too. Hanging the line in a view of its own
  beside a cached shell, over the window's root, kept the shell and the
  session out of the line's frames, but a cached view drawn again draws every
  cached view inside it again: the session in front was then drawn for every
  draw of the shell alone, each step of a light on a running title in the
  sidebar among them, which the sidebar's rule (app.md §13) forbids. So the
  line hangs in the shell, as the last child of the column under the strip
  (painted after the strip's rule), and its cost is the shell's draw at the
  display's rate while a turn runs in front. Making the sidebar a cached view
  of its own would take that cost down to the line's ([backlog](../backlog.md)).
- **Still.** On a held clock, in a window behind another, and when GPUI
  reports that less motion is asked for (`App::reduce_motion`, which
  gpui-pre 0.3.9 does not yet read from the system), a running turn is a
  still line: full width, one opaque colour, `accent` mixed at 45 % onto the
  strip's ground (`Tokens::still_line`), so it reads the same over the rule
  and over the row above it.
- **One rule for both frontends.** The state (off, working, waiting,
  failed) and the 5 s a failure shows are `agent::turn::Signaller`, beside
  `Activity`: a frontend passes the activity and its own time and gets the
  state back. The TUI keeps what is its own (the bytes, the terminals it
  writes to, the keep-alive, the clear on every way out), and the app keeps
  the drawing. Each session feeds its own rule as its events arrive, so a
  failure's 5 s count from when it happened, in front or not, and one timer
  takes the red away (none on a held clock).
- **Tests.** The state is pinned once in `agent::turn`; the app gets a
  screenshot reference for each state on a held clock (`app-line-running`,
  `app-line-waiting` with the pane open, `app-line-failed` under Trace), the
  band's position as a function of time, when frames are and are not asked
  for, the line's place and width, and the numbers above.
- **Decided.** The smooth pass (2026-11-29).
