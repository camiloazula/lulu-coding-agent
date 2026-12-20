# The Trace view

Part of [the app design](../app.md).

## 16. The Trace view

The session as a plane of what ran: every turn a frame, every request, call
and wait a typed node, joined by curved edges, time running top to bottom,
the way the conversation scrolls. The trace's model is
[frontends.md](../frontends.md#the-trace-of-a-conversation), "The trace of a
conversation"; this section is what the window draws, and, at its end, why it
is drawn so. The trace is the turn reducer's (`agent::turn::trace`,
`Transcript::trace_at` on the window's clock, so a held clock gives fixed
times): its nodes, their cells and edges, the words a card says
(`TraceTurn::words`, `TraceTurn::title`) are the SDK's, and the window only
places and draws them (`views/trace/`).

- **A view of the centre column.** The strip's switch (§7), `⇧⌘T`, the View
  menu's Trace view and the palette's `Sessions › Trace view` put the plane in
  the transcript's place; the same again puts the chat back. The view is the
  session's (each session in the window has its own, and a new one starts on
  the chat), and a cleared conversation goes back to the chat. The live area
  stays under the plane exactly as under the transcript, the question card,
  the live line and the queued messages, and the composer under it (capped at
  760 px and centred in the column, whatever the plane's width, §7),
  so a turn is sent, watched and answered from the plane. An empty session
  shows its welcome on either view; where the pane takes the centre column's
  place (expanded) it does so on either view too.
- **The ground** is `bg` with a dot grid in `line` every 24 px that moves with
  the plane. A drag pans it, begun on empty ground or on a node alike (a fan's
  row is mostly cards): past 4 px the press is a pan, and a press let go
  where it began is a click (on the ground it clears the choice, on a node it
  chooses it). The wheel (a two-finger scroll) pans too; a wheel event that
  moves nothing, the end of a trackpad's gesture, is no pan. A mouse wheel's
  notch (whole lines, 16 px each) glides as the transcript's does (§9.4),
  in whole pixels; a press, a pinch or `⌘` with the wheel stops it. The plane is held
  so that some of the session (80 px of it, or a quarter of the view when
  that is less) always stays in view.
- **Frames.** Each turn is a frame, 14 px round, a 1 px dashed border in the
  theme's `trace_frame` (`hint` at 55 % on the dark ground and 70 % on the
  light, where `line` would vanish), and its title inside it at its top left,
  clear of the border, in `Meta` `muted`: `Turn 2 · 18.4s · 41k → 1.1k`,
  `running` in place of the time while it runs, a turn saved without a record
  its number alone. Frames follow each other down the plane, 32 px apart, each centred
  on the spine.
- **Where the plane is.** Opening the view shows the last turn, its top in
  view with the spine in the middle, or the whole session from its top when
  it all fits. The plane then moves by itself only while it follows (from
  opening until the reader pans it, and again when a message is sent) and
  only when a node came that is out of view: it comes up just so far that the
  newest node is in view, at the view's foot, and no further than keeps the
  turn's top (its title) clear of the controls while the newest card is
  whole in view (the frame's room at its foot may pass the view's foot
  then). An event that adds no node, or a
  node that comes in view, never moves it. At a new size it is placed again
  as it was placed (opened, or following); when the column narrows or widens
  under a node chosen (the pane opening beside it), the node stays where it
  was on screen, or comes whole into the safe part of the column when it is
  no longer in it. A search hit opened on the Trace view brings its turn's
  frame into view.
- **The safe part.** Content is placed clear of what is drawn over the
  plane: the one row of its controls at the top (the `Search nodes` field at
  the left, `Fit turn` and the zoom control at the right: 12 px, a control's
  height and 8 px) (`geometry::Safe`). Opening the view, showing a turn (a search hit
  opened, a press on a turn's name on the timeline), Fit, and keeping the node chosen in view (after a click,
  an arrow, a search hit, a step of zoom, the pane opening or closing beside
  the plane) all place within it, so a frame's top, border and title are
  under the controls, never under the field, and the node chosen is whole. A
  pan by hand goes where the reader takes it.
- **The timeline** (`views/trace/timeline.rs`). The view has a strip across
  its top, over the plane and its controls, in the place the conversation
  has its turn rail (§7): the session by time, and how the plane is browsed
  by it. Under two turns it is a ghost, at 45 % and with no window (the
  session is in view), whole again under the pointer, so the reader knows it
  is there before it is needed; with no turn yet it is its lanes alone. It
  is three lanes, `Model`, `Tools` and `Waiting`, each a row as tall as a
  `Meta` line with its 8 px bar in the middle, named in `Meta` `muted` at its
  left (as wide as the Far step's lane names), under a row of the turns'
  names, on `bg` with a `line` rule under it. Your message has no lane: it is
  where a turn's block begins. Every turn is a block along the lanes as wide
  as its share of the time the session's turns ran, the time between turns
  not drawn (6 px stand for it, less on a session of many); a turn is never
  narrower than 28 px, so it stays a place to press, and one saved without a
  clock is a 12 px dashed block in `hint`; a session too long for those sizes
  gets less of each and still fits. A lane's ground in a block is `raised`,
  and its bars are the Far step's (`Lanes::of`, `views/trace/lanes.rs`):
  a request in two tones split where it began to write, a call in
  `tag_path`, `accent` while it runs, `err` once it failed or was denied, a
  wait in `warn`, a nudge or the machinery a 2 px mark. Bars that would land
  on the same pixels in the same tone are one, so a long session is as many
  elements as the strip is wide. A turn's name is `Turn 3 · 48s`
  (`running` for its time while it runs, a saved turn's number alone), its
  number alone under 64 px; the turn at the middle of the plane's view is in
  `text`, a running one in `accent`, the rest `muted`. A search hit is a 2 px
  `warn` tick over its bar, and the node chosen has a ring around its bars on
  each lane it has bars on: a 2 px `text` border 1 px clear of them, round as
  they are, so it is found at a glance on a long session.
  - **The window** marks the part of the plane in view, from its top under
    the controls to its foot: a 1 px `text` border, 4 px round, on `raised`,
    3 px over and under the lanes, never narrower than 6 px. The plane and
    the strip are joined row by row (`timeline::Map`): each frame's top is
    its block's start and its foot its block's end, and each row of cards
    (and each wait's chip) is the time its nodes ran, from the first to begin
    to the last to end; between two of those points each is read from the
    other along the line through them. At Far, where no card is drawn, the
    frames alone join them.
  - **The pointer.** A press on the track waits for the pointer and gives
    the plane the keyboard; let go where it was pressed (within 3 px) it is a
    click. Dragged from inside the window (bars under it included) it pans
    the plane down the session, stops following, and goes on over the plane
    while it is held; dragged from anywhere else, or anywhere when the whole
    session is in view and the window cannot pan, it marks a span. A click on
    a bar chooses its node as a click on its card does (the pane opens on it
    beside the plane, and the plane brings it into view); a click on the
    ground outside the window clears the span marked and takes the plane
    there, the window centred on it. A press on a turn's name brings its
    frame's top under the controls, stops following and leaves the
    keyboard where it was. The pointer resting on a bar shows a tooltip,
    the node's caption in words (`Run · cargo test -p lulu`, then its facts), the plane's caption being
    for a node in view; anywhere over the track a 1 px `muted` line stands
    across the lanes where it is, so a call lines up with the request above
    it.
  - **A span** (`timeline::Range`) is marked by a drag along the track,
    from where it was pressed to where it is let go, and kept as moments
    (a turn and how far through its clock), so it stays on the same time at
    any width. It is a band in `accent_soft` over the lanes, as tall as the
    window, edged in 2 px of `accent` at its two ends, and its totals stand
    over it in the row of the turns' names, on `bg`, from its left (to its
    right when it lies in the right half): how long lulu worked in it, then
    each lane busy in it (`41s · Model 30s · Tools 9.0s · Waiting 2.2s`, calls
    side by side counted once, a lane not busy left out, `No clock` over
    saved turns alone), then a `×` in `muted` that clears it. Let go, the
    plane brings the span into view at the nearest step of zoom it fits at
    (Near, then Mid, then Far, which takes it whatever its size), in the
    middle of the view, or its top under the controls where it is taller, and
    stops following; the window then lies on the span. The rows outside it
    are not dimmed: the plane stays whole. It goes with `esc` (before the
    pane, the choice and the rest of the plane's ladder, `agent::ladder`'s
    `CanvasRung::Unmark`), its `×`, a click on the track's ground, or a node
    chosen outside it after it was marked; the plane stays where it is.
- **The layout** is the reducer's cells: a row for each step in time (the
  card's height and 48 px for the edge to curve through), the spine down the
  middle for your message, each request and the end, a reply's calls in the
  row under it side by side and centred on the spine, a card and 16 px apart,
  and more than five as one fold card on the spine that counts them
  (`Read · 6 files`). A request's rejected drafts are cards on the spine
  under it, a row each, in the order it streamed them. Its text rides inside
  its card (its first line is the title), as do its thoughts, and a fold's
  calls inside the fold: none is a card of its own. A thought is the
  reasoning of the one call, not a step after it: as a card it read as
  something that happened after the reply, its time as if added to the
  request's, and a thinking model's turn grew twice as long. The request's
  card marks it instead (below), so what the model thought is still on the
  plane, and its words are read on the request's Thinking tab.
- **A card** (`views/trace/node.rs`) is on `surface` in a 1 px `line` border
  with the transcript cards' 10 px radius, 222 px wide at the default text
  size, and every size of it follows the text size (§4). Its first row is the
  kind's tile (24 px, 6 px round, the kind's colour at 14 %, its 14 px icon in
  that colour, §5), the type's word in `Meta` Medium in that colour (`You`,
  `Model`, a call's verb, `Waiting`, `Done`), and at the right end the status
  glyph when there is one to show (the turning ring while it runs, the
  question while it waits, the circled cross when it failed or was denied,
  the pause when it was stopped), else its time in `hint`; the end has
  neither, its tile says how the turn ended. Its second row is the title in
  `text`, one line cut with `…`: your message, the first line of the text a
  request wrote (or, when it wrote none, what it did: `Called 3 tools`), a
  call's target, a path from the session's folder and cut from the left so
  its file's name stays. What qualifies it follows in `muted`, as wide as it
  needs, the title taking the rest: a request's tokens `12k → 96`, a call's
  `212 lines`. A request's model is not on the card (the caption and the
  facts block say it). A request that thought with words has a mark before
  its right end (`views/trace/node.rs`, `NodeWords::thought`): the `sparkles`
  glyph in `ahead` and how long it thought in `hint` (`✦ 508ms  16.5s`); at
  Mid the chip has the glyph alone after its word, and a reader hears it
  after the status or time (`16.5s · thought 508ms`). A rejected draft's card is
  the retry tile in `hint`, `Draft` and why it was sent back. A fold
  card says what went wrong among its calls in `muted` after its count
  (`1 failed · 2 denied`), so a failure is not hidden in it. A 2 px edge down its left side
  says its status: none when done, `accent` while it runs, `warn` while it
  waits on you, `err` once it failed, was denied or was stopped. The colours
  are the kinds' (§5's Trace table): You `text` on `raised`, a request
  `ahead`, text `accent`, a call and a fold `tag_path`, a wait `warn`, a hook
  `hint`, a cut, a shed, a change to the session and a Prompt node
  `chip_paste`, lulu's own message to the model `accent` (lulu speaking, as
  the answer is), what could not be placed `hint`. A reader of the plane hears each card's type and
  title, and its status or time, in the SDK's words (`NodeStatus::words`).
- **Edges** are painted (`views/trace/ground.rs`): a cubic from a card's out
  port, the middle of its bottom edge, to the next card's in port, the middle
  of its top edge, upright at both ends, 1 px in `hint` at 55 % (the theme's
  `trace_edge`). The ports are 6 px rings in the same colour on the ground,
  where an edge leaves or comes in. The edge into a node that runs is dashed
  in `accent`, and the dash moves on 2 px with each tick of the window (80 ms,
  §5), not on a frame of its own; on a held clock it stands still. The plane
  learns its own size as it is drawn, and asks for one more frame when that
  size changed, once, so that it is placed at it.
- **Waits** are one small `warn` node on the edge into the call they held
  (into the fold, when the call is folded), one to an edge however many: the
  question's glyph and how long the turn stood waiting on you (`3.1s`), or,
  for several, how many and their total (`6 waits · 12.4s`,
  `present::waited`), on `warn`'s tint with a `warn` rim, so a wait reads as
  a stop on the way and not as work; the frame and the plane are wide enough
  for it. **A hook** that ran long and **a cut** (a compaction, a prompt cut)
  are quiet chips aside the row they happened in, right of its cards: the
  kind's icon and its words in `muted`. A saved turn read back from its
  record is drawn as it ran. A turn saved without a record is a frame of your
  message and the answer, and one quiet row over each run of such frames says
  `present::UNRECORDED`, as the transcript does (`Plane::notices`). **A nudge**, lulu's own
  message to the model to make it go on (a reply cut at the length limit, a
  call written as text, an action announced and not made, an empty reply,
  the gathering notice, the note that earlier reads were left out of a
  request; or the same request sent again after a broken stream), sits on the spine between the request that prompted it and the
  next, in the SDK's words (`Lulu asked again`, and why: `Announced an
  action, made no call`); its page says why and what lulu sent, as the model
  was sent it. A draft a capability sent back keeps its own node and is not
  a nudge too. **A change to the session** (the model, the mode, the effort,
  the thinking switch, the profile, a default the session kept, the tools a
  rebuild added, removed or changed) is a Setting chip aside the row it
  happened in while a turn runs; **a change between turns is drawn after the
  turn it followed**, after its end inside its frame, a card a row joined to
  nothing, so nothing moves when the next turn begins; before the session's
  first turn it sits above that turn's message. Its page says was and is.
  **What a request was shed of** to fit the window is a Context chip aside
  that request's row (`Shed 2 old tool results`, `6.1k freed`), its page the
  results, the tokens and the calls; a compaction's page says the model call
  that wrote its summary (its model, its time, its tokens). A shed is said
  the first time a request goes without a result, not on every request that
  sheds the carried conversation again, and a shed or a cut is a moment: its
  page has no status or time of its own. **Your own
  `!cmd`** is a Run aside the row it ended in, or after the turn's end when
  it ran between turns, and so is a revert or a commit the Changes tab ran; it opens its step once its row is in the
  conversation, and a page of its own before (or when it was skipped). These
  reach the window's reducer alone, so the session's record does not hold
  them and a turn read back from it has no node for them (`sessions.md`).
  **What the trace could not place** (a call's end with no start, text before
  any request, a turn's event with no turn open) is counted in one quiet
  `circle-dashed` chip aside the turn's last row, `2 events could not be
  placed`, the kinds on its page: nothing is dropped in silence. **A Prompt node** sits on
  the spine just before the request it was sent with, where what that
  request was sent differs from the request before it: the conversation's
  first (`Initial system prompt`), then only when the system prompt, the tool
  set or a block added to the system prompt changed, its title naming what
  (`System prompt and tools updated`, `Tools updated`, `Context updated`),
  its card what in numbers (`1 line · −1 tool`; the first `4.2k · 24
  tools`). The blocks added at a request's end change on most requests and
  make no node: the request's page lists them. Its caption says what changed
  and since which request, never a payload. It draws no bar at Far.
- **Choosing.** The pointer raises a card's border to `hint`. A click chooses
  it: its border and its ports take its kind's colour and the edges touching
  it are brighter (`muted`). A hook or a cut aside its row is chosen the same
  way. Choosing opens the node in the pane's Steps tab (§14), beside the
  plane, and the plane keeps the keyboard: a call opens its step; a request,
  your message, a fold, a wait, a hook or a cut and a saved answer open a
  page of their own (below); the end opens the turn's page. At
  Far a click on a turn's block chooses the turn and opens the turn's page,
  and a double click on it, or `enter`, fits it, at every width. The second
  click of a double click on a node does nothing, since the plane narrowed
  under it. Where the pane would take the centre column's place (it
  is expanded) a click on a node only chooses, and shows its caption
  at once (a click on a block at Far chooses its turn and shows the turn's
  caption); a double click on a node, or `enter`, opens the pane in the
  plane's place, with the keyboard, and closing it gives the keyboard back to
  the plane. A hook or a cut aside its row is chosen, captioned and walked
  by the arrows as a card is. A node chosen that is no longer drawn gives way
  to the card it now rides in (its call folded when a sixth came: the fold),
  and one taken back is no longer chosen; its caption goes with it.
- **One walk, one selection.** The places a reader can land on are one
  sequence, the walk (`WalkStop::all`, the SDK's): your message; a Prompt
  node just before its request; each request, then its rejected drafts, each
  a card under it (its thoughts ride in it and are no stops); a reply's calls left to right, a wait just before the call it
  held; a fold, then each call it holds; a nudge where it is drawn; the
  hooks, cuts, sheds, changes and your own runs of a row after its cards;
  the end; then what happened after it, before the next turn, and what could
  not be placed. A call is known by its turn, its id and how many of the
  turn's calls had that id before it (`CallRef`): an engine that names its
  calls `call_0`, `call_1` in every reply never has a press, the walk, the
  pane or a row of the conversation land on another turn's call. A request's text and its thoughts are read on its page and are no
  stops of their own, and a turn saved without a record is its two nodes. The node the plane has chosen and the stop the
  pane shows are one selection, set in one place (`SessionView::choose_stop`)
  by a press on the plane, its arrows, `enter`, a search hit, a row of the
  conversation or of a page, and the pane's previous and next: the plane
  chooses the card drawn for the stop and brings it into the safe part, and
  the timeline names its turn in `text` once the plane has brought it to
  the middle of the view. A stop with no card of its own (a call in
  its fold, a draft's piece carried on into the next request) has its card
  chosen and the caption beside it names the stop itself, so the reader
  sees which part of the card the pane is on. A step opened on the chat is
  chosen too, and comes into view when the Trace view is put on; the chat
  keeps the pane's stop when the view goes back. Clearing the choice (`esc`,
  a click on the ground) leaves the pane as it is, and the pane opening on
  its stop again chooses it again. A step the trace has no node for (your
  own `!cmd`, a thought opened on the chat) stands right after the stop of
  the step before it in its turn, else after the turn's message; a page the
  walk does not hold (a running turn's, a node that is gone) stands after
  its turn's stops: previous and next go to the stops around them.
- **Reading a node.** The Steps tab is the inspector: there is no other. Over
  a step, whether it was opened from the plane or from the conversation, its
  Details say what the trace knows of it (`FactReader::node`, the SDK's):
  its status, when it started by the clock
  (`15:44:49`; on a held clock the held moment), how long it took, how long
  it waited on you and your answer (`3.1s, allowed`, or `allowed for this
  session`, or `denied`, in `warn`), what an allow for this session covers
  from then on (`Allowed from then on`, `cargo test`), each reason the gate
  found it risky (`Risk`, `deletes your home directory · ~`, in `warn`), the
  request it belongs to and the size of its result, two facts to a row and a long one
  (a model's name) on a row of its own. A node that is no step opens a page
  in the tab's place of a step (`StepKey::Node`, `StepKey::Turn`), with its
  word, its title and `turn N` on the rule: a request's page has its facts
  (`FactReader::request`: its model, how its stream ended, when it
  started, how long it took, its tokens in and out or `not reported`, the share
  its cache read or `not reported`, its first token, its thought, the reason it
  stopped, and, when its stream broke during a call, the server's error code and
  message and the calls it delivered) and
  then its reply whole (`Transcript::request_text`), or, when it wrote none,
  `Calls it made`, a row a call that opens its step; when it thought with
  words, a Thinking tab after Reply holds the thought whole
  (`Transcript::request_thought`, `PageTab::request`), searched as a text is; a fold's page lists its
  calls the same way; a wait's page its facts (how long it waited and your
  answer) and `The call it held`, a row that opens its step; your message's
  page and a saved answer's hold their text whole; a hook's and a cut's their
  facts; a nudge's its facts and what lulu sent; a change's was and is; a
  call a hook rewrote says so in its facts, with what the model sent and
  what ran; a Prompt node's page its facts (since which request, the system
  prompt's size and the lines that changed, the tools offered and those
  added, removed and changed by name, the blocks and whose changed, the
  reasoning and the tool choice) and four views under them as tabs, the one
  shown underlined in `chip_paste`: **Diff** (the system prompt line by line,
  the tools by name a line each and a changed tool whole, each block that
  changed, each part under its title, drawn as a step's whole diff is),
  **System prompt** (whole), **Tools** (each tool a row that folds: its
  name in bold and, folded, the first line of its description in `muted`; a
  press opens it on its description and its schema laid out in `muted`, and
  the pane keeps it open on the next Prompt node; the tools of one MCP
  server under a heading that names it and counts them, `lulu-chrome · 32
  tools`, the built-in ones under `Built in`, each heading with `Expand all`
  or `Fold all`; a search match is never folded away: the tool it is in
  opens; `PageRead::folds`, `PageRead::groups`) and **Context** (the blocks added to the
  system prompt, each under who added it and its size); the first Prompt
  node has nothing to compare with and shows no Diff. A request's page has,
  under its facts, `Sent with this request`: its system prompt, its tools and
  its blocks, each `changed here` or `unchanged since turn 1 · request 2`,
  in `chip_paste` and pressed to open the Prompt node that says it changed
  (through the one selection); its reasoning, max tokens, tool choice and
  what was added at its end with its size; then two tabs, **Reply** (its
  text or its calls, as before) and **Context for this request** (the blocks
  at its end whole, each under who added it). The tab shown is kept from one
  page of the kind to the next. Search and `y` act on the view shown. What
  the conversation no longer keeps (`KEPT_BYTES`, 8 MiB of versions, the
  least recently referred to going first) is said plainly, `Not kept: …`,
  never shown as another version; the turn's page (the end, or
  a block at Far) the turn's facts and `Where the time went`, a bar for the
  model, the tools (calls side by side counted once) and waiting on you, each
  its share and its time (`Share::all`). A page is a stop of the walk
  as a step is, and its rule says where it is (`3 of 10 · turn 1`). A page
  with a text is searched and copied as a step is; one with
  none leaves the search field off and copy inert, and `/` and `y` do
  nothing there. The facts block never breaks a word: its name column is
  as wide as its longest name, a value's box is never narrower than its
  widest word, two facts share a row only when every short value fits whole
  in half of it (else one to a row), a long value (a model's name) and a fact
  left alone take a row of their own, and a value longer than the row wraps
  at its spaces. A single word wider than the whole row (a model's id such as
  `mlx-community/Qwen3-30B-A3B-4bit` in a narrow pane, a run of text with no
  space) breaks by character as the last resort, and no value ever reaches
  past the pane; from a 320 px pane at 17 px text to a 760 px pane at 13 px.
- **Sections** (`views/pane/sections.rs`). What sits over a step or a page
  is in sections, each under a header: Details (the facts), a section for
  each fact that is a long list, `Where the time went`, `Sent with this
  request`. A header is the fold's chevron, its title in `muted`, what it
  holds in `hint` (a list's count and its server, `32 tools · lulu-chrome`)
  and at its right end a copy button that puts the section on the clipboard
  as text (a list a name a line) and says so under the content; a press on
  the header folds the section or opens it, and the pane keeps the fold from
  one step to the next. The sections sit in one box that scrolls and never
  takes more than half the window's height, so what the step or the page
  holds keeps the rest. A list too long for its fact's line (more than three
  items, or more than 48 characters: tools added, removed or changed, the
  blocks of a Prompt node, the calls a nudge discarded or a shed cut;
  `Fact::items`) is counted on its line (`32 tools`) and listed in its own
  section a row an item in the code face, the prefix its items share said
  once over them (`mcp__lulu-chrome__` and how many, `list_groups`) and each
  item after a `…`; the first eight, then `Show all 32`. The type's tile
  and word are the head's, on the rule, and the Details do not repeat them.
  What a step or a page holds sits in a box that holds still: its content
  scrolls inside it under a scrollbar (the sections' box has one too), and a
  copy button in its top right corner (`pane-content-copy`) copies the view
  shown whole, folded tools included, as `y` does.
- **The caption.** A pointer at rest on a card, a chip, a wait, an aside or a
  block at Far for 350 ms, or the keyboard arriving on it, shows a small card
  beside it (`views/trace/caption.rs`): on `surface` in a `hint` border, the
  type's tile and word, the title wrapped to two lines at most and cut with
  `…` past them, and up to four facts, each value on one line cut with `…`
  (a list counted, `Added: 32 tools`, never listed)
  (`Caption::of`): a request's time, tokens in and out, cache read and
  thought (while it runs, its time so far and its thought: the rest comes
  with its end); a call's status, time, result and the time it waited on
  you; your message's time of day (`not kept` for a turn saved without a
  record); the end's
  time and tokens; a turn's block its status, time and tokens. It holds no
  payload. It sits to the node's right, to its left when there is no room,
  under it on a narrow plane and over it when there is no room under it
  either, never over its node and never out of the safe part
  (`geometry::caption_at`); it is drawn over everything and takes no press
  and no hover of its own. It goes on a press, a pan, a step of zoom or Fit,
  when its node is opened, and when its node leaves the view (the plane
  following its turn on); one the pointer put up goes when the pointer
  leaves, and a pointer that leaves before the 350 ms are over shows none.
  One a key or a search hit put up stays when a key makes the resting
  pointer seem to leave.
- **Search.** The plane's `Search nodes` field sits at its top left, clear of
  the zoom control, and takes no press of the plane's; `/` gives
  it the keyboard. It finds nodes by their title and their type's word,
  ignoring case (`TraceTurn::find`, a folded call found as its fold, a
  thought as the request it rides in), in reading order; typing goes to the first,
  `enter` to the next (the last round to the first), each chosen, in view and
  with its caption (and shown in the pane when it is open beside the
  plane), `N of M` at the field's end. At Far a hit marks its turn,
  whose block comes into view with the turn's caption. The hits are found
  once for the words typed and again only when the trace is read again. The
  field sits in the row of controls over the safe part, so a frame placed by
  the view (opening, Fit, a turn shown) has its title under it, never
  behind it. While it has the keyboard
  every key is typing; `esc` clears it and gives the keyboard back to the
  plane. The Steps tab's own search stays the step's.
- **Live.** While a turn runs the plane is drawn again with the reducer at each
  event and each tick, as the transcript is, and follows the newest node as
  above. When the reader has moved the plane and the newest node is out of
  view, a `Follow` chip sits at the plane's foot, in the middle (a pill on
  `surface` in a `line` border, its word in `muted`); a press on it brings the
  newest node into view, the spine in the middle, and the plane follows again.
  It goes once the plane follows, and is never there while no turn runs.
- **Zoom in three steps.** Zoom snaps between Near, Mid and Far, with no glide
  and nothing drawn on a frame of its own; each step is a set of sizes
  (`geometry::TraceMetrics::at`, every one from the type and space scales, so each
  step grows with the text) and a design of the node. **Near** is the card
  above. At **Mid** a node is a chip one control high (28 px at the default
  text size), nine of the chrome's letters wide: its kind's tile and its type's
  word in its kind's colour, its ports and its status edge, no title and no
  time (a reader still hears its title and its status); rows are 24 px apart
  and a fan's chips 12 px, so a whole turn fits a window. A wait is the
  question's glyph alone on its edge, a hook or a cut its icon alone. At
  **Far** a turn has no nodes and no edges: its frame is one block on
  `surface` in a solid `line` border, every turn's the same size (twenty-six of
  the chrome's letters wide), with the turn's title at its top left and four
  lanes under it, `You`, `Model`, `Tools` and `Waiting`, each a label in
  `hint` and a track on `raised`. Every node is a bar in its lane against the
  turn's own clock (`Lanes::of`, the SDK's): your message a mark at the
  start in `muted`; a request two tones of `ahead`, the lighter
  (`trace_thinking`, `ahead` at 45 %) until it began to write (its first text,
  or when it wrote none the end of its last thought) and the full colour
  after; a call from when it ran to its end in `tag_path`, `accent` while it
  runs, `err` once it failed or was denied, `hint` when it was stopped; a
  wait on you in `warn`. A bar is never thinner than 2 px and never leaves its
  track, and the longer bars of a lane are drawn first, so a short call that
  began with a long one shows over it (of two as long, a failed or running
  one is on top). The block of a turn saved without a record is the mark and
  one bar, its answer, across the lane. The quiet row over each run of such
  turns stays one row over it at every step.
- **Changing step keeps the reader's place.** The turn at the middle of the
  view stays there, at the same share of its height, the spine back in the
  middle; a pinch or the wheel keeps the turn under the pointer under it
  instead. A node chosen comes just inside the view at Near and Mid. When the
  whole session fits the view at the new step, it is shown whole, from its
  top.
- **The zoom control and Fit** sit at the plane's top right: a
  box on `surface` in a `line` border holding `−`, the step's name and `+`
  (`−` inert at Far and `+` at Near, drawn in `line`), and `Fit turn` to its
  left in the same row, as high, 8 px apart: one row of controls, which the
  safe part keeps clear of, with the `Search nodes` field at the row's left.
  The field is as wide as a caption and gives up width first when the plane
  is too narrow for it and the controls in one row, down to nine of the
  chrome's letters; under that it keeps those and the controls sit over its
  end. Their tooltips name them (`Zoom out`, `Zoom in`), never a key. Fit
  takes the turn of the node chosen (or the turn chosen at Far, else the turn
  at the middle of the view) to Near when its whole frame fits the view less
  76 px at each side (`geometry::fit_room`), else to Mid, fitting or not (Far draws
  no node, so Fit never goes there), and puts it in the middle of the view, or
  its top in view when it is taller. A press on the control is never a press
  on the plane.
- **Pinch and `⌘` with the wheel** step the zoom, about the pointer's turn. A
  pinch steps each time it has gone a fifth larger or smaller, nothing
  carried past the step. A throw of the wheel with `⌘` held steps once, when
  it has gone 60 px: the rest of the throw and a trackpad's momentum are no
  more steps, and a throw that stopped short is forgotten when it pauses
  (250 ms), a new one begins or `⌘` is let go. A gesture that turns back
  starts again. Without `⌘` the wheel pans.
- **Keys.** A press on the plane (on its ground, a card, a block at Far or a
  control) gives it the keyboard (its own key context, `Trace`), except while
  a question waits: the question card keeps the keyboard, so its letters
  still answer, and the press still pans, chooses and steps. A press on the
  timeline's track gives the plane the keyboard too; a press on a turn's
  name there leaves the keyboard where it was.
  With the keyboard, `=` (or `+`) is a step nearer, `-` a step farther, `0`
  is Fit, `/` is the search (above), and `⌘=`, `⌘−` and `⌘0` stay the
  window's text size (a key with `⌘`, `⌃` or `⌥` is never the plane's).
  `↑↓` move along the turn, row by row,
  to the card nearest across (from the spine into a fan, its middle call; of
  four, the left of the middle two), past a turn's end into the next turn's
  first row and back; `←→` along a row, its asides last; at Far `↑↓` go from
  turn to turn. A wait sits between two rows on the edge into its card: `↑`
  from that card goes onto it, `←→` along the waits of its chip, `↓` back
  onto the card. With nothing chosen the first arrow chooses the card nearest
  the view's middle. The node chosen by a key comes just inside the view and
  shows its caption; with the pane open beside the plane on its Steps tab,
  the pane shows it at once, and with the pane closed, on Changes or Files
  (where the stop is what Steps shows when the reader goes back to it), or
  where it would take the plane's place, the key only chooses. At Far `↑↓`
  choose a turn as a click on its block does: its end is the stop chosen,
  and a turn that runs, having none, is chosen with its page. `enter` opens the stop chosen as a click does (at Far it fits the
  turn chosen, as a double click on its block does). `esc` walks the
  plane's ladder (`agent::input::ladder::canvas`): the pane closes if it is open,
  else the choice is cleared, else the conversation's ladder answers (a
  question with its safe choice, a turn that runs stops), else the chat
  comes back. Help lists them under Trace view (§6).
- **Far.** A click on a turn's block chooses that turn, and opens the turn's
  page in the pane beside the plane: its border is `accent` (the pointer
  raises the others' to `hint`). A double click on it,
  or `enter` with it chosen, is Fit on that turn. A node chosen before going
  to Far stays chosen, and its turn's block is the one marked.
- **No turn rail.** The timeline (above) takes its place on the plane: the
  turn whose frame holds the middle of the view is the one it names in
  `text` (the frame there, or the nearer across a gap: `Plane::frame_at`, as
  the zoom's anchor finds it), and it is drawn at every zoom step. The zoom
  control and the `Follow` chip cover what is under them: a card there
  neither shows the pointer nor takes a press, and the wheel still reaches
  the plane.
- **What it costs.** Only the Trace view reads the whole trace; the transcript
  pays nothing for it, and a session on the chat with the pane on a step reads
  the one turn of that step for its facts (once, when the turn has ended). A turn that ended is read once
  (`Transcript::trace_turn_at`, one turn without the others) and kept, and
  laid out once at each step (`geometry::lay_out_turn`, at its own top) and
  kept, the layouts of the last three sizes with it, so a step back and forth
  reads nothing again; the turn that runs is read and laid out again at each
  event and each tick, and the turns are stacked down the plane
  (`geometry::assemble`, which notes which cards, edges and small nodes are
  each frame's). Only what is on screen is built (`Plane::shown`): the frames
  that meet the view (with 64 px to spare) are found by where they are down
  the plane, and in them only the cards, chips and asides that meet it are
  elements and only the edges that cross it are painted, with their ports.
  The screenshot suite measures a turn of three hundred nodes
  (`three_hundred_nodes`), forty turns of thirty nodes as the reader pans
  (`forty_turns_idle`) and with a forty-first running
  (`a_running_turn_after_forty`): each checks that the cards built are the
  ones on screen, a few dozen at most, and that a frame stays under a
  ceiling, the timeline drawn with it (a turn's lanes are read again only
  when the turn changed, and bars that land on the same pixels are drawn
  once). Its tests (`reading_a_node`) open each kind from the plane, walk
  the keys, the ladder of `esc` and the search, and show the caption after a
  rest. `one_walk_one_selection` and `every_way_in_keeps_one_selection`
  (`-- walk` runs them alone) check that the pane's stop and the plane's
  choice stay the same after a press, a double click with the pane expanded,
  the pane's previous and next (across turns, onto a wait and past a thought,
  from a step and a page the walk does not hold), the plane's arrows at Near
  and at Far with the pane beside, closed and on Changes, `enter`, a search
  hit, a row of a page, a step opened on the chat, a call folding under the
  pane, and `⇧⌘O` after the choice was cleared; `/expand` on your own
  `!cmd`. `the_facts_never_break_a_word` checks on a long model id and a
  name with no space, at both ends of the pane's widths and text sizes,
  that every value ends inside the pane and that a word that fits the row
  is never narrower than its box.
- **Why it is drawn so.**
  - *A mode of the centre column*, not a block inside the conversation (a plane
    that pans inside a list that scrolls fights it) and not a pane tab (the
    pane is 320 to 760 px, and it is where a node is read). The strip's switch
    names its parts `Chat` and `Trace`: `Chat` and not `Conversation`, so the
    title keeps its room; `Trace` and not `Graph`, since it names what is shown,
    what ran, and not how it is drawn.
  - *Time runs top to bottom on one plane for the whole session*, the way the
    conversation scrolls, so the two views of a session read in one direction;
    a card keeps its width and a turn grows the way a window scrolls. Left to
    right would make a long turn very wide, set a card's title against its
    neighbours' and scroll the plane against the conversation.
  - *Nodes stay where the layout puts them*: the layout is a rule, with no graph
    library and no solver, and the reader does not drag a node, since a layout
    moved by hand would have to be kept per session and defended against every
    new event of a live turn. A free graph (a force layout, nodes dragged
    anywhere) would throw away the one thing a turn has, its order.
  - *Zoom is in three steps* because GPUI scales no element tree: a free zoom
    would mean painting every card and its text by hand and losing focus,
    selection and the tests. Three node designs at one scale each need none of
    that.
  - *Lanes are the Far step*, not a view of their own: lanes alone are good at
    time and poor at what a node is. A column of cards with no plane reads well
    and is no sense of the session as a place; an outline with a time band is
    too near what the transcript already is to be worth a switch.
  - *The trace is a typed read of the reducer*, not of the telemetry spans
    ([frontends.md](../frontends.md#the-trace-of-a-conversation) says why).
  - *What it leaves out, on purpose*: a cost in money (lulu's models are
    mostly local; tokens and time are the units), a comparison of two turns or
    sessions and an export (MLflow does both through `/telemetry`), and any
    editing: the plane is a picture of what ran, and no node is added,
    rewired or run again from it.
