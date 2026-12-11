# The transcript

Part of [the app design](../app.md).

## 15. The transcript

How the transcript differs from the first design, and what it adds:

- **Rows, not turns.** The list (`MessageScroller`, gpui-component's virtual
  list that follows its tail and offers a jump button) holds one row per
  block of a turn (your message, each thought, answer text and step, the
  footer), one for a work that is folded and one per step of an opened fold
  of reads, so a session of two thousand steps costs the rows in view.
  `plan.rs` says which rows exist and how much space sits above each (28 px
  between turns, 12 px inside a turn, 6 px between one step and the next,
  and between the work row and the work's first row when that is a step or a
  thought (a thought is drawn as a step); 12 px when the work opens on a line
  of narration or a rejected draft, as anywhere else in a turn); after an event only the rows that
  changed are measured again. The reducer's turns are read once per batch of
  events into a frame that shares every block the batch left alone
  (`frame.rs`), because `Transcript::turns` costs the whole conversation per
  call; a turn that is done is read again only if the reducer gave it another
  block (a command's output lands in the turn before it), and a new
  conversation resets the list. The frame also holds where each turn's work
  ends in its blocks (`FrameTurn::work`, `agent::turn::work_end`), bounded by
  where the turn itself ended (`TurnView::body`): a `!cmd` printed after the
  turn, kept with it, is neither work nor one of the steps its work row counts.
- **The turn rail.** A conversation of two turns or more has the turn rail
  (§7) at the list's right edge, left of its scrollbar: the turn whose rows
  hold the middle of the list's view is current, and a press on a dot
  scrolls to that turn's first row, its message (nothing opens). The list
  stops following the end, and `Latest` shows, when that
  row is above the last screenful; a turn in the last screenful leaves the
  list at its end, still following what streams in. Which turn is in
  the middle is read from the rows in view and the heights the list already
  measured (`ScrollerState::in_view`); the turns are summed up by the SDK
  (`Transcript::turn_summary`), each turn that ended once, and nothing is
  read for a conversation of one turn, so the 2,000-step session pays
  nothing for it.
- **The gutter.** The rows end at the turn rail's gutter, not at the
  composer's right edge, in a column narrower than about 890 px (the measure,
  760 px, and a gutter at each side: beside an open pane, in a small window,
  or at 1100 px with the sidebar open): the part of the rail that hears the
  pointer at rest
  (20 px from the column's edge, clear of the scrollbar, then 8 px of
  room, then 4 px before the rail's 26 px reach) and the 8 px a
  row's hover tint reaches past its words, 66 px at the default
  text size and more with the text, derived from the rail's own sizes
  (`rail::Metrics::gutter`) so the two cannot drift and the rail at rest
  takes no row's pointer. In a wider column the centred measure ends further
  in than that and the gutter is empty room ("The column", below). It is
  there in every session, with one turn or
  fifty, rail or none, so nothing re-flows when a second turn begins; a
  right-aligned meta, a fold row or a card in the list ends before it, and a
  bubble is held to the column inside it. The live area and the composer
  keep the column's margin and measure. The rail
  under the pointer (its wider, unpainted hit area) may reach a few
  pixels past the gutter over the rows.
- **Images.** A message's image parts are not in the reducer's blocks (it holds
  the words), so the conversation keeps them beside it, one list of pictures per
  turn (`Conversation::pictures`, filled when a turn begins with images and
  when a saved session is replayed: a user message's image parts are what the
  agent recorded with it, through the memory capability's store, as the TUI
  reads them). Each is a thumbnail in a row under the words, in a 144 × 96 px
  box of its own whatever the image or its state, so a decode that ends never
  changes the row's height. A `Picture` is the part's media type and base64 with
  a hash of both, **taken off the window's thread** (it reads up to 6.7 MB of
  base64) the first time the picture is drawn; what is drawn is a copy decoded
  and cut down to 320 px (the pane's: 1600 px) off the window's thread, kept in
  `pictures::Cache` by that hash and size, so an image sent twice or drawn on
  every frame is decoded once. One cache serves every session of the app (a
  GPUI global, so an image seen in two sessions is decoded once), holds 96 MB
  of bitmaps and lets go of the oldest; each image it lets go of, or holds when
  the app ends, is released from the GPU as well (`App::drop_image`: GPUI keeps
  a painted image's texture until it is told to drop it). Only a row that is
  drawn asks for its copy. The limits of what may be attached are the SDK's
  image loader's, applied when the image is dropped (§9.1); an image part that
  is here has passed them, so nothing here checks a size or a format again, and
  one that cannot be decoded says `can't show this image`. A click opens it in
  the pane (§14). After `/resume` the thumbnails come from the saved image
  parts; history keeps image parts as they were, and a turn that compaction
  replaced by its summary is one turn of words, so it has no thumbnail.
- **Folding.** What folds is a turn's work, never the turn. A done turn
  splits where its answer begins (`agent::turn::TurnView::work`):
  your message first, then the work, everything between your message and the
  answer: the thoughts, steps and narration up to the last step, and the
  thoughts, blank text and rejected drafts that directly follow it, so a thought
  after the last step is in the fold, never a row of its own between the
  work row and the answer; then the answer, the problem if it ended in one,
  and the footer (a `!cmd`
  printed into the turn after it ended stays after the footer: it is not
  work). When the work is three rows or more (the rule is every frontend's,
  `agent::turn::folds_work` and `WORK_FOLDS_AT`; the app counts its rows, a
  fold of reads one row, a thought one, a narration one) it is drawn as one row,
  `▸ 52 steps · +167 −5 · 5m 59s` (`turn::work_row`: the facts as
  `agent::present::WorkFacts` says them, `+A` in `ok` and `−D` in `err`, the rest in
  `muted`, `raised` under the pointer; nothing for a saved turn, which has no
  steps), between your message and the answer. A click opens the work in
  place: the row turns `▾` and the work's own rows, the ones the turn
  showed while it ran, stand under it behind a 1 px `line` rule 6 px from the column's edge
  (`Row::inside`; the rule runs through the space above each row so it is one
  line), the answer under them; another click shuts it. It is
  `Opened.turns`, "work open", so a search hit in the turn opens the work
  (`reveal_turn`). Work of fewer rows is left as it is, and a turn with no
  step has no work row: message, answer, footer. The last turn folds as the
  others do, once it is done (`TurnView::done`, the turn's idle, not the
  footer): its steps are in view while it runs, even while a question waits on
  you, and are one work row the moment its answer is complete. Its answer, its
  footer and what you were reading stay: the rows of the work leave the list in
  one splice, so a reader at the end stays at the end; one reading the answer
  keeps their place in it, even when its last words, the footer and the fold
  come in one frame (`plan::change` keeps a row whose place is in both lists
  and measures it again); and one who scrolled up into the work has the work
  row at the top of the view (the list moves the view to it when the rows
  under the reader go, as when a click shuts it), never taken to the end. A turn that ended in a problem (`FrameTurn::problem`: a stop,
  an early end, a failure, the agent gone) stays open while it is the last turn
  (`plan::foldable_work`), and folds its work like any other once the next turn
  begins, keeping its message and its problem block, which stands where the
  answer would be; an earlier such turn is folded, as before. What you open by a
  click on a work row is `Opened.turns` and is kept, the last turn's too, even
  after the next turn begins; a search hit (`reveal_turn`) opens the work only of
  a turn that folds now, so a running turn, or the last that ended in a problem,
  is not remembered as opened. A resumed session shows its last turn folded on load, as a turn that just finished (its turns read back from the record are done). Your message and the answer never fold. A saved
  turn with no record of its steps has neither a work row nor steps; the
  notice above each run of them (§13) is unchanged. There is no first-sentence
  summary in the list: it was the folded turn's, and a first sentence is not
  a summary (`TurnView::summary` stays, as the body of the notification a
  finished turn posts).
- **Copy, part by part.** Every part of a turn you can see copies on its own,
  from a 20 px copy icon at its end that shows while the pointer is over the
  part (`button::Copier`, a GPUI group per part): your message (your words
  alone, left of the bubble at its foot: the room there is always free, and
  the control shows while the pointer is over the bubble or the control), each answer block (the
  Markdown as the model wrote it, not the app's links, at its bottom right), a
  fenced block of it (the code alone, in its top-right corner, the Markdown
  library's place for it, beside the language it names there; it shows while
  the pointer is over the answer), a step (its target, the path or the
  command, after it, with open in editor for a path) and a thought (its text,
  after `▸`). A folded work has none: open it first. The copy is scrubbed of
  what a terminal would obey, as `/copy`'s is. Once pressed it is `ok`'s
  check, labelled `Copied`, for 1.5 s (a timer, not the window's tick), one
  part at a time; its click goes no further, so copying a message does not
  show it whole. The icon's room is kept while it is hidden, so hovering never
  moves a row, and it fits a 20 px line. Showing only under the pointer is
  the one place a control is hover-only: the keyboard's way to the same text
  is `/copy N` for an answer (§10), `↑` in the composer for your messages,
  and the pane's `y` for a step's content. Three or more settled reads or
  searches in a row are one row, at the places `agent::turn::steps::fold_spans`
  gives (the one rule `fold_runs` also follows); the fold row is `✓ Read 3
  files ▸ 31ms` and a click opens the members one level in.
- **Steps.** The meta is `present`'s: `+1 −1 · 12ms` for an edit (`+12` for a
  new file, which has nothing removed), `112 lines · 12ms`, `running 14s ·
  output in the pane` for a `Run` and a `Wait`, in whole seconds as the TUI's live line
  counts them (`present::whole_seconds`). A `write` over a file that was
  there says `Edit`, as the TUI's row does. A settled `Run` shows its time
  only, not the first design's `41 lines · 18.2s`: no size is defined for a run that
  worked. A failure's reasons sit under the row behind a 2 px `line` rule.
  Hover shows open in editor on a row whose target is a path, and a copy of
  the target (a path or a command) on every row; the path itself is a link. A click on a step opens it in the pane (§14); an
  edit's chevron at the end of its row shows its diff under it, as the Light
  board does.
- **Links open files in the pane, never programs.** A click on a path opens
  the file in the pane's viewer (§14); its head's Open in editor, and a row's
  hover button, hand it to the editor. A path comes from the model (a step's
  target, a code span in its answer), so a link opens only a regular file
  inside the workspace, resolved without following links
  (`capabilities_core::workspace_fs`); the editor gets it as text: `open -t`, the default text
  editor (Notepad on Windows; Linux has none, §13 "Platforms"), until Settings ›
  Editor names one. A folder, an application bundle, a
  path outside the workspace or a link does not open. An answer's `lulu-file:`
  link is followed only if the app itself made it from a code span that names
  such a file; one the model wrote is not.
- **Diffs** (§9.7) are drawn under their edit when the person asks for
  them (chevron or click), closed by default: the Done board shows them
  closed (under the folded work of its last turn), the Light board open, and
  the app does both. What the rows are is
  `agent::turn::diff`'s plan, the TUI's own, drawn in both: one row of
  context, a hunk headed by the definition it sits in (`⋯ fn keys · lines
  2–4`) unless it starts the file, a fold after twelve rows that says `… 21
  more lines` (code rows, never a header), a new file's first three rows;
  clicking the fold shows the whole diff with the three rows of context of a
  unified diff, as the TUI's detail view does. Syntax colours are
  gpui-component's tree-sitter highlighter over the file as the call saw it
  and as it left it, for the grammars `Cargo.toml` enables (Rust, Bash,
  Python, JavaScript, TypeScript, TSX, Go, C, C++, Java, CSS, HTML, TOML,
  diff; JSON always); any other file is drawn in `text`. A diff is drawn
  again in the theme in force. Enabling the grammars holds `capability-io`'s
  ast-grep at 0.45.2, which shares tree-sitter 0.26 with gpui-component (the
  `links` key allows one tree-sitter in the lockfile; ast-grep 0.45.3 and later
  ask for tree-sitter 0.27, which gpui-component 0.7.3 does not accept).
- **Answer** (§9.8). A code span that names an existing file of the
  project (`path` or `path:line`) is a link; fenced code is on `surface`
  with the syntax colours. The links are made once, when an answer's text
  changes, never while drawing.
- **The column** (#515, then the capped column). The transcript's rows, the
  live area and the composer share one measure, held to 760 px
  (`views::MEASURE`, `empty::WIDTH`: the welcome's block, so the composer
  keeps its width when the first message goes) and centred in the centre
  column. #515 took the 880 px cap off the transcript because the text and the
  box it answers sat on two measures; capping the composer with it passes the
  same test, text and box share one width at 1100 and at 1800 px, and the
  measure is the shorter one: a line of prose is about 115 characters, not 265
  at 1,800 px. The column's left edge is `views::column_side`, the margin
  (`COLUMN_MARGIN`, 16 px) or what centres 760 px, whichever is more, and the
  rows, the live area (`views::centred`) and the composer all start there, so
  they start on one line at every width. Below 760 px and the margins nothing
  is capped and the layout is the old one: the 16 px margin at the left, the
  rail's gutter at the right. The turn rail stays at the list's right edge,
  by the scrollbar, not at the column's: in a column under about 1,400 px its
  caption reaches into the column, over the bubbles, while the pointer is on
  the rail. What the cap costs: the empty sides (234 px each at a 1,228 px
  column, 520 at 1,800); a `Run` row shows about 75 characters of its command
  where it showed 135, cut with `…` as before, hover copies the whole and a
  click opens the step in the pane; fenced code past about 95 columns scrolls
  sideways, a diff shows about 90 columns and cuts a longer row at the block's
  edge, as it does in a narrow window (its whole is one click away in the
  pane, which expands to the window); a table wraps its cells and one too wide
  scrolls; answers are about one and a half times as tall at 1,228 px.
  Nothing breaks out of the column. If the cut hurts, the escape the design
  names is the app's own blocks (a diff) keeping their left edge and growing
  right to the rail's gutter; fenced code and tables are drawn inside the
  Markdown library and cannot follow.
- **The bubble.** Your message is a bubble at the column's right edge
  (`turn::user_bubble`): as wide as its words and no wider than 78% of the
  column's content (`Paint::measure`, the width the rows have between the
  column's side and the gutter), on `surface`, 12 px round, 14 px across and
  8 px down inside, no accent bar: the side and the ground say whose words
  they are, and the right edge is an index of the turns. The `@path`s in it
  are `tag_path` and a `/command` `accent`, as before; lulu shows no time on a
  message. The copy control ("Copy, part by part") is left of it, 6 px away,
  bottom-aligned. A message of more than six lines shows its first five and
  `… N more lines` in `hint` inside the bubble (the terminal's rule, tui.md
  §9.4; lines are the message's own, a line that wraps counts as one, so a
  message of one long paragraph shows whole); a click on it shows the whole
  message and the control then says `Show less` (`Opened.messages`).
  Thumbnails sit inside, under the words (`images::row`). A pasted block is
  drawn in the same face as the rest of the message: the mono rows the design
  sketched for a paste are not done, since the message holds its words and not
  what was a paste.
- **The Markdown scale** (#515). The app owns it, in `theme::text_view_style`
  (and `theme_config` for what is a colour of the theme), and no view names a
  size: body Inter 14 px on a 22 px line (`Slot::Body`), blocks 10 px
  apart, h1 18 px, h2 16 px, h3 to h6 14 px (the library draws every heading
  semibold in `text` and puts about a line above and a little under it),
  inline code on `raised` in `text` (the library draws it in the theme's mono
  at 0.875 of the body, 12.25 px where the design says 13), fenced code on
  `surface` in a 1 px `line` border with an 8 px radius (the diff block's), a
  table in a `line` border with its header row in `hint`, links in `accent` (the
  theme's `link`; they were `tag_path` blue; a file path is a link, so the same
  chip in `accent`, underlined by the library at 0.4 opacity, which no style
  turns off), a block quote's 2 px `line` bar and its `muted` text and the
  rule's 1 px `line` as the library draws them. What the library cannot style is
  inline code's size, the link underline, a list marker's colour, a list's
  indent and item gap, a heading's gaps and the muted h6.
- **Footer.** `24.8s · 6.1k in · 412 out` on every turn that ended, and on the
  last turn
  ` · N files changed` from the io capability's record (`AgentOp::WorkingSet`,
  asked when a turn ends). It is the session's count, so earlier turns do not
  carry it. It links to the Changes tab (§14).
- **Reasoning** (§9.5). `◇ Thought for 3s ▸`; a click reads all of it in the
  pane's Steps tab (§14); live, `◇ Thinking…` and the
  last three rows.
- **Live area.** Under the list while a turn runs: the critter (§4, 44 px, in the
  scene of the phase, §5), the word for what
  the turn does (`agent::turn::Phase`) with the light crossing it, the time in
  whole seconds and the tokens. It has no Stop of its own: the composer's send
  button is a square Stop while a turn runs (§9.1), and `esc` stops too. The light starts at the first
  letter each time the word changes and stops while a question waits. Messages
  queued behind the turn are rows under it with edit (the text goes back to
  the composer, ahead of what is typed) and remove. `Workspace::queue_message`
  holds one, and the composer sends the queue when the turn ends.
- **Nothing animates on a frame callback, but the running line, the critter and
  the neurons.** The ring, the light and the clocks move with one 80 ms tick of
  the window (as the TUI's), which runs only while a turn does: a library
  animation asks for a frame at the display's rate and draws the whole window
  each time. Three things ask for frames continuously, each a cached view of its
  own that draws nothing of the session: the running line's band (§5, §7)
  and the critter on the live line (§5, `views::live_mark`) while a turn runs,
  and the neurons under an empty session (§9.16), on their own 33 ms timer.
- **gpui-kit 0.7.3** (#495). gpui-kit, gpui-pre and gpui-component-macros are
  pinned exactly (`=0.7.3`, `=0.3.9`, `=0.7.3`). Moving from 0.6.1 changed what
  some of the references draw (Help and Settings are unchanged);
  they were re-blessed after every diff was read:
  - an answer's Markdown is drawn at the 14 px §4 gives it (0.6.1 drew it at
    13 px), with a taller line and a deeper list indent;
  - the composer's text, typed or placeholder, moved 8 px to the left, onto the
    left edge of the tray's other text (the `Editor`'s inset changed);
  - on the Context boards (both themes, and the limits board) the `Compact now`
    button's label moved about 1 px, and on the Sidebar and Sidebar narrow
    boards, which show notification cards, the `Open session` label of the second card did, by the same amount;
  - on the States board the transcript's scrollbar thumb is longer (the
    list is a little shorter).
- **Inline code in a wrapped paragraph** (#495). #451 saw `TextView` in 0.6.1
  draw the word before an inline code span on a line of its own;
  [longbridge/gpui-kit#3046](https://github.com/longbridge/gpui-kit/pull/3046)
  ("prevent inline-code fragments from wrapping twice", in 0.6.2) is the
  upstream fix that matches it, and the app's Markdown styling has no
  workaround. The headless renderer did **not** reproduce the symptom on 0.6.1
  (the new paragraph on the Done board at 1100 px, and the turn still at 1280
  px, both drew correctly there), so the Done board's paragraph with two spans
  that wraps is a reference for how it looks on 0.7.3, not a proof that it
  fails on 0.6.1; the symptom was seen in the real window only.
- **ast-grep.** `capability-io` moved from 0.44 to the exact `=0.45.2`, the
  last release asking for tree-sitter ^0.26.3 (0.45.3 and later ask for
  ^0.27.0). `deny.toml` lost the `bzip2-1.0.6` allowance, whose crate
  (`libbz2-rs-sys`) is no longer in the graph, and its GPUI-tree ignores were
  re-checked against 0.7.3 (all three crates are still in the tree).
- **Scripted sessions.** A window on a held clock does not tick, and
  `Workspace::advance_clock` lets a script give its steps the times a board
  reads, so the screenshots are the same on every run. The tests assert on
  the rows by id, on their `aria` label, value and expanded state, and on what
  a click does.
- **The palette's and the Files dialog's filter.** Both are 15 px
  (`Slot::Filter`). `Command` fixes the size of the field it draws, so
  the palette turns its own field off (`searchable(false)`) and draws an
  `Input` of its own in the header, which feeds the same query to the same
  rows and clears on `esc` before it closes. The Files dialog moved the
  project to the footer and the current folder into the filter as a muted
  prefix; the picker's state, the multiple selection and what `enter` writes
  are as before. `FileEntry` gained `len`, the size the walk already read,
  for a file's row.
- **Only open-ended overlays have a filter (#530).** Since #523 every popover
  drew a filter row; now `popover::Sheet` has a `filterable` the builder sets
  (Model; Skills was one until it moved to Settings), and `views::popover`
  draws the row only for those. On
  the others a letter jumps to the next choosable row whose label starts with
  it (`Sheet::type_char`), and `space` does nothing. Help's
  Popovers rows gained `letters`; a popover's own keys row leaves it out. The
  choice is an argument of `Sheet::new` (`popover::Filter`). The Mode,
  Profile, Effort, Clear and Status sheets lost their filter row; the new
  `app-effort-popover` board pins one without it (and its 8 px of list
  padding), `app-model-popover` keeps its own (the headless `commands` flow
  asserts the Status sheet has no filter row, that letters jump on it, and that
  Skills has one).
- **The provider and model switchers.** The tray's model fact, which opened
  the one centred popover left (every provider a group, a filter row, a
  detail line and a keys row), is now two facts with a rule between them,
  the provider and the model, each opening a menu over itself (§9.12): the
  provider menu lists the providers, the model menu one provider's models
  under a search field, and the row in use is ticked in `accent`.
  A provider that does not work is marked in `err` with the alert icon,
  from SDK state the TUI and ACP can read too
  (`agent::model_ops::provider_problem`, `ModelListState::problem`). The
  reasoning fact lost its sentence for one or two words behind a brain
  (`agent::reasoning_brief_shown`, `present::effort_title`: `xhigh` is
  `Extra`), and its menu names its levels by their titles and leaves out a
  locked row while another can be chosen. The dots between the tray's facts
  went with it. The `app-provider-popover` board is new; the model and
  effort boards were redrawn as menus, and every board's tray changed.
