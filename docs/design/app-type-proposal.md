# Proposal: one face, one scale

Status: proposal, 2026-11-07, built the same day in one PR (the four of §4
landed together, since the first made the rest mechanical). It replaced
the **Type** rule of [app.md](app.md) §4 and amended §9.6, §9.8 and §9.10,
and `theme.rs` holds the scale the views read (`Slot`, `Type`). Two things
changed on the way from the page to the code, both noted where they sit:
the weights (§2: two, not three, because the embedded faces have two) and
the `@path` in your message (§3: coloured, not mono, because a run of a
`StyledText` cannot change size).

Asked for after Lulu's window was put beside the Claude desktop app and the
DeepSeek harness: both read as one clean page, Lulu reads as two apps in
one window. The cause is not the faces chosen (Inter and Geist Mono are the
right two) but the rule that decides which one a piece of text gets, and
the absence of any rule for its size.

## 1. What is wrong today

The §4 rule says: Inter 13 px for the UI, Geist Mono 12.5 px for *everything
the TUI drew in cells*. That second clause carries the terminal's layout
into the window. On one screen of a finished turn (`app-done-dark.png`):

| Text | Face | Size |
| --- | --- | --- |
| The user's message | Geist Mono | 12.5 |
| A folded turn's title | Geist Mono bold | 12.5 |
| A folded turn's summary (same row) | Inter | 13 |
| Thought for 3s, Read, Edit, Run rows | Geist Mono | 12.5 |
| The answer's prose | Inter | 14 |
| The turn's footer | Geist Mono | 12 |
| The composer and its placeholder | Geist Mono | 12.5 |
| The tray's model name | Geist Mono | 12.5 |
| The tray's mode and `agents` | Inter | 12.5 |
| The window title | Inter semibold | 13 |

So the eye changes face every two rows, and the sizes it meets going down
the column are 12.5, 13, 12.5, 14, 12, 12.5. A monospace face at 12.5 px is
also wider and lower-contrast than Inter at 14, which is why the user's own
message, the thing they just typed, is the hardest line on the screen to
read, and why the composer feels like a terminal pasted under a document.

Across the app the sizes are scattered rather than scaled. Call sites of
`text_size` in `clients/app/src`:

| Size | Call sites |
| --- | --- |
| 12 px | 53 |
| 12.5 px | 35 |
| 13 px | 33 |
| 11 px | 25 |
| 11.5 px | 2 |
| 10, 15, 18, 30 px | 1 each |

Half-pixel steps (11.5, 12.5) sit next to whole ones, and 11, 12, 12.5 and
13 all mean "secondary text" somewhere. Line heights are set in nine places,
four ways (20 px, 18 px, 16 px, relative 1.5, relative 1.6). Weight is
semibold in 36 places, medium in 13, bold in 8, with no rule for which.

The two harnesses in the comparison do the opposite:

- **Claude desktop**: one sans face everywhere (the system face), one body
  size (about 15 px at a 1.5 line), one secondary size for the sidebar and
  the meta rows, and mono *only inside* code spans, code blocks and the
  branch name. The user's turn, the plan, the question card and the
  composer are all the body face at the body size.
- **DeepSeek harness**: the same shape. Sans at about 16 px for prose and
  the composer, a smaller sans for the sidebar and the status row, mono
  confined to the code block, where it gets its own card with a label.

Neither uses mono as a *layout* device. Mono there means "this is code, a
path, a command or a hash", nothing else.

## 2. The rule

**Inter is the face of the window. Geist Mono is the face of code.** A
piece of text is mono only when it is something the user might copy
character for character: a path, a command, a diff, a fenced or inline
code span, a hash, a model id, a key name in a keycap. Rows, titles, typed
messages, summaries, labels, footers, placeholders and the composer are
Inter. That the TUI drew it in a cell is no longer a reason.

**Five sizes, whole pixels, each with its line height.** `theme.rs` names
them and every view reads them; no view writes `text_size(px(…))` with a
literal again.

| Name | Size / line | Face | Used for |
| --- | --- | --- | --- |
| `TITLE` | 18 / 24 | Inter semibold | An answer's h1, a sheet's title, the empty session's greeting |
| `HEADING` | 16 / 22 | Inter semibold | An answer's h2, a settings section's title |
| `BODY` | 14 / 22 | Inter | An answer's prose, the user's message, the composer, a question card's prompt and choices, a popover's rows, a dialog's text, h3 and below (semibold) |
| `UI` | 13 / 18 | Inter | Everything in the chrome: sidebar rows, the window title, step rows (Read, Edit, Run), folded turn titles and summaries, tray, settings rows, palette rows, toasts, tooltips, buttons |
| `META` | 12 / 16 | Inter | What qualifies a row: a turn's footer, timings, `+1 −1`, the branch, the sidebar section heads (uppercase), a code block's language label, the Commands hint |

Mono takes the slot of the text around it, one pixel smaller than Inter in
the same slot, which reads even (Geist Mono has the larger x-height), and
never under 12: a code span in `BODY` prose is mono 13, a path in a `UI`
step row is mono 12, a fenced block is mono 13 on the body's line, a diff is
mono 12 on the chrome's. `Slot::code_size` computes it and `Type::code`
applies it, so a view asks for a slot and never computes a size.

The 11 px and 10 px sizes go. Nothing in a desktop window at 1× needs text
under 12 px; where 11 was used for density (the sidebar's branch, counts,
the keycap) the row keeps its height and the text becomes `META`. The
overlay filter's 15 px is a slot of its own (`FILTER`), since it is the
first thing in a dialog and sits alone.

**Two weights.** The page first said three: regular, medium and semibold.
The embedded files are Inter and Geist Mono in Regular and Medium only, so
every "semibold" and "bold" in the code was already drawn as Medium, and
asking for three would have named a difference nobody could see. Regular
for text, medium (`theme::STRONG`) for titles, headings, a row's name beside
its value (`Read` beside `3 files`, a setting's label) and the focused
choice. Bold goes; where it marked the TUI's verbs, medium does the same
work at Inter's contrast. Italic stays for comments in code and nothing
else.

**One secondary colour per slot, not per view.** `META` is `hint`, a `UI`
row's value is `muted`, body is `text`. Today those pairings are re-decided
in each file; they move beside the size in `theme.rs` so a slot is a size, a
line, a face, a weight default and a colour together, and a view composes
`.slot(Slot::Meta)` rather than four calls.

## 3. What changes on screen

The transcript becomes one column of Inter with mono islands:

- **The user's turn** is `BODY` Inter, the same size as the answer under
  it, in `text`, with its orange bar kept. An `@path` inside it keeps its
  colour (`tag_path`) and stays Inter: the message is one `StyledText`, and
  a run of one can change face and colour but not size, so a mono run would
  sit at 14 px beside Inter 14 and read larger, not even. This is the single
  largest readability win: the user's own words stop being the smallest,
  widest text on screen.
- **A folded turn's row** is one face: title in `UI` medium, summary in `UI`
  `muted`, the `3 steps · 8.1s` in `META`. Today the title is mono bold and
  the summary Inter in the same row.
- **Step rows** (`Thought for 3s`, `Read 3 files`, `Edit path`, `Run cmd`)
  are `UI` Inter with the verb medium, and only the path and the command are
  mono, as a code span is: `Edit` in Inter, `clients/cli/src/tui/shell.rs`
  in mono, `+1 −1 · 12ms` in `META`. The row's 20 px height stays, so
  nothing moves.
- **The live area** and the **question card** are `BODY`/`UI` Inter; the
  card's choices are `BODY` so a question reads at the same size as the
  answer it interrupts (today it drops to mono 12).
- **The footer** (`24.8s · 6.1k in · 412 out · 2 files changed`) is `META`
  Inter, `hint`.
- **The composer** is `BODY` Inter at 22 px lines, as the Claude app's and
  DeepSeek's are, so what is typed matches what will be shown. Its
  placeholder is the same in `hint`. A fenced block or an `@path` typed in
  it is not styled while typing; it becomes mono once sent, in the turn.
- **The tray** is `UI` Inter throughout; the model id, being an id, is mono
  `CODE_IN_UI`. Today `auto` and `agents` are Inter and the model is mono
  12.5 between them, three faces on one row.
- **The sidebar** is `UI` for rows, `META` uppercase for section heads,
  `META` mono for the branch. The 22 size call sites in `sidebar.rs` become
  three slot names.
- **Code blocks** keep Geist Mono and their card, and gain what DeepSeek's
  has and the backlog already lists: the language label in `META` and the
  copy control at the card's top edge, outside the text.
- **Settings, Help, the palette, dialogs** take `UI` rows, `HEADING`
  section titles and `BODY` explanatory text, which removes the 11 and 12.5
  px rows they use now.

Nothing in the layout moves except where a size changes a row's natural
height, and the slots were chosen so the rows that have fixed heights (step
rows 20 px, sidebar rows 30 px, tray) keep them.

## 4. How it lands

Planned as one PR per band, in this order, because the first makes the rest
mechanical; built as one, since the mechanical part took an afternoon and a
guard test that is red between PRs guards nothing:

1. **The scale** (`theme.rs`): the six slots (`Slot`, with `size`, `line`
   and `code_size`), the `Type` extension of `Styled` (`slot`, `code`,
   `sans`, `strong`, `regular`, `emphasis`, `mark`), `STRONG`, and a test
   that reads every `.rs` file under `clients/app/src` and fails on a
   `text_size(`, `line_height(`, `font_family(` or `FontWeight::` outside
   `theme.rs`.
2. **The transcript** (`views/transcript/*`): user turn, folded rows, step
   rows, live area, cards, footer.
3. **Composer and tray** (`views/composer.rs`, `views/tray.rs`).
4. **The chrome** (`views/sidebar.rs`, `views/strip.rs`, settings, help,
   palette, files, popovers, toasts, dialogs).
5. **The spec**: §4's Type paragraph replaced by §2 of this page, §9 rows
   updated, this file left as the decision's record.

The PR ran `just verify` and regenerated `docs/design/app-screens`, so the
review sees the before and after.

## 5. The vertical rhythm, added the same day

With the faces settled, the next thing beside the Claude and DeepSeek
panels was spacing: their rows are one height (32 to 34 px), their section
heads sit on a clear gap, their panels keep one inset. Lulu's rows were 28
and 30, its heads sat on 12 px, its panels on 12 or 14, and the paddings
were 5, 7, 9, 14 and 22 in places. `theme::space` names a 4 px grid: `XS`
4, `S` 8, `M` 12, `L` 16, `XL` 24, a `ROW` the pointer picks at 32 and a
`CONTROL` (a button, a toolbar's button, a fold row, a search field) at 28.
Sidebar rows, the pane's file rows, the settings nav, popover rows and the
archived list are `ROW`; section heads sit 16 under what is above them and
8 over their first row; the pane, popovers, the inspector and the settings
page take `L` or `XL` insets; the palette's filter row grows from 27 to 36.
Inside a row, 6 and 10 stay as half steps: the gap between an icon and its
word is not rhythm. No guard test for spacing, since `px(` also sets widths
and radii; §4 of `app.md` carries the rule.

## 6. Left out, deliberately

- **Changing the faces.** Inter and Geist Mono stay. The system face
  (SF on macOS) would match the Claude app closer but costs the embedded,
  identical-everywhere rendering Coco chose and Lulu kept.
- **A user font-size setting.** The scale is in `theme.rs` constants, so a
  setting becomes a multiplier later; nothing here makes it harder, and
  nothing here needs it.
- **The TUI.** It draws in cells and is unchanged; the rule being removed
  is the one that made the app imitate it.
