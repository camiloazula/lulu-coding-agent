# Components

Part of [the app design](../app.md).

## 9. Components

Each of tui.md §9's components, what the app draws for it, and the
gpui-component widget behind it (gpui-kit 0.7.3 → gpui-component 0.7.3). Where the column says own, no
gpui-component widget fits and the app draws it from `div`s and tokens.

Steps' words, the problem titles, footers and notices are `agent::present`'s;
the app says nothing of its own except its chrome.

### 9.1 Input

The composer: `surface`, 10 px radius, full width. Attachments as thumbnails on a row above the text (an image shows itself, a long paste its name and size, each with a remove; a press on an image's card opens it whole in a lightbox, an overlay of §9.12, closed by `esc`, the scrim or `⌘W`, with its name, format, size and weight on its title row); then the text, one to eight rows, typed text in its colours, with the `+` at its left and the send button at its right (§5); then the tray (§7). The `+` is a 30 px square icon button (`muted`, `raised` under the pointer and while its menu is open, tooltip `Add files and more` while its menu is closed) that opens the **Add menu** over the box (§9.12): Add files or photos (`⌘U`, beside it), Add folder, Slash commands, Skills `▸` and Plugins `▸`, each of the last two a submenu (below, "The Add menu"). Files and images drop onto it or paste into it. `enter` sends or queues; `⇧enter` a new line. Placeholder `Ask Lulu anything, or drop files here`; disabled under a question with `Answer the question above to continue`

**Widget:** `Editor` (gpui-component's input in editor mode, the only mode that colours ranges; see below) with the TUI's typed-text colouring; the tray's facts are own buttons

### 9.2 Hint row

None (§6)

### 9.3 Status line

The tray (§7)

**Widget:** own row in the composer

### 9.4 Your message, and the turn

A turn is the unit: your message, its work, its answer and its footer.

**Your message** is a bubble at the column's right edge (§15): as wide as its words and no wider than 78% of the column, on `surface`, 12 px round, no bar; it never folds. A message over six lines shows its first five and `… N more lines` in `hint`, a click shows it whole (`Show less` cuts it again); a message that carried images shows a thumbnail each in a row under its words inside the bubble (§15), and a click opens the image whole in the pane (§14).

**The work** is everything between your message and the answer: the thoughts, steps and narration, up to the first text with something in it after the turn's last step, so a thought after the last step is work too (`agent::turn::TurnView::work_blocks`); the answer is that text and what follows, in full Markdown (§9.8), then the footer, with `N files changed` linking to the Changes tab on the last turn. A finished turn whose work is three rows or more shows its work as one row, the last turn the moment its answer is done: `▸ N steps · +A −D · time` in `muted` (a turn replayed from its record has them as it had them live; a saved turn with no record has no steps, so no work row, and the notice `Saved without a record of the steps: only what you said and what lulu answered.` is said once above each run of such turns, §13); a click opens the work's own rows in place, the same rows the turn showed while it ran, behind a 1 px `line` rule between your message and the answer, the row's `▸` turned `▾`, and another click shuts them. Less than three rows are left as they are, a turn with no step has no work row, and a turn that still runs, or waits on you (a question or an approval card), is not finished: its steps stay in view as they come. A turn that ended in a problem (stopped by you, stopped early, failed, the agent gone) shows your message, its work and the problem block where the answer would be (§9.10), which never folds; its work is open while it is the last turn, so what went wrong can be read from its steps, and folds like any other once the next message begins. A click on the work row of the last turn opens it, and what you opened stays open, through every redraw and once the next turn begins. 28 px of space lies between turns. A click that opens or shuts a row leaves the rows in view where they are, the clicked one with them: a reader at the end is held there, not taken to the new end, and the way back shows

**Scrolling.** A trackpad moves the list as its pixels come. A mouse wheel reports whole lines, several at once when it spins, and the list would jump by all of them in one frame: each notch instead glides (`views/transcript/glide.rs`), the list moving by a part of what is left at each frame, fast first and slowing (what is left shrinks to about a third every 40 ms), so a notch of three lines is over in under a fifth of a second and adds up to the same distance. A notch the other way drops what was left and turns back at once; a trackpad's scroll, the way back to the end or a jump to a turn stops a glide; a notch at an end the list cannot pass goes on to what holds it.

**Widget:** GPUI's `list` over a `ListState` the transcript owns (`views/transcript/scroller.rs`: gpui-kit's `MessageScroller` drawn here, since it cannot hold the reader's place), over own rows

### 9.5 Reasoning

`◇ Thought for 3s ▸` in hint; live, `◇ Thinking…` and its last three rows; click opens it in the pane

**Widget:** own row

### 9.6 Step

One row: glyph, verb medium, target muted (a path or a command in mono), meta hint. A path in the target is a link to the editor, except on a failed step (the file may not exist), where it is plain mono text; hover shows open-in-editor for a path that is a link and a copy of the target on any row (§15); a running `Run` or `Wait` says `output in the pane`, where its command shows and the lines it has printed so far, then its result once it ends (§14); a `Wait` or a `Stop` names the command of the job it is about, `Wait for just verify` (the words in the UI face, the command in mono as a `Run`'s, cut by width), and the `Run` that sent a command to the background wears a small `background` tag after its command; click opens the step in the pane; three reads fold

**Widget:** own row

### 9.7 Edit and diff

A `surface` block with a 1 px `line` border: number, sign, code in syntax colours; row and word tints; hunk headers; folded after 12 rows with the whole in the pane

**Widget:** `SyntaxHighlighter` (tree-sitter) over the diff's lines

### 9.8 Assistant text

Markdown in Inter 14 px on a 22 px line (`Body`), in the app's own scale: headings h1 18 px, h2 16 px, h3 and below 14 px, semibold in `text`; a 10 px gap between blocks; inline code on `raised` in `text`, in mono one pixel under the body (13 px); fenced code in `surface` with a 1 px `line` border and syntax colours; links in `accent` (a path that exists is one: the same chip in `accent`, with the library's faint underline); lists, a block quote behind a 2 px `line` bar in `muted`, a rule and a table in `line` under a `hint` header (§15); the footer under it

**Widget:** `TextView::markdown`, styled in `theme::text_view_style`

### 9.9 Notice

`→ ` and one line in muted

**Widget:** own row

### 9.10 Problem states

A block: glyph and medium title in its colour, the cause, then buttons: Resume / Start over / Try another model…; Try again / Compact the conversation / Cap the context window…; the first is primary. `enter` on an empty composer is still the first button

**Widget:** own block, own button (`cards/card_button.rs`)

### 9.11 Question card

In the live area: `warn` border, title by verb, the mode's reason and `why am I asked?`, the preview (a diff, `$ command in dir`, or one line), the choices as buttons with their letter (a revert's question has two, Allow once and Deny: no rule covers a revert, so it never offers to allow it for the session; neither does a command the gate judged risky, which also shows a `warn` row under the command for each finding, `<reason> · <target>`, the target only where the finding has one). A question in another session shows as a notification with Allow once / Deny / Open session (§13)

**Widget:** own card; the notification is own too (`views/toast.rs`) and, with the window behind, gpui's system one

### 9.12 Sheet

Every choice from the tray (the mode, the provider, the model, the effort and thinking, the profile) is a **menu** over its fact, not a centred popover, and so is the composer's Add menu over its `+`: a `surface` sheet with a `line` border, 8 px radius and a shadow, 220 px wide (the provider's 240 px, the Add menu's 260 px, the model's 320 px), its bottom 6 px over the fact and its left edge on the fact's (over the model when the tray shows no reasoning or no provider, over the mode when it drops the profile), no scrim, no title, detail line or keys row; a row is the choice's icon where it has one (the mode's shield or bolt), its name and an `accent` tick on the one in use (the one mark of the row in use in every menu, the sidebar's too: no row is filled), `raised` under the pointer and under the keyboard, what it means is its tooltip, a locked row is `hint` (and left out of the effort menu while another row there can be chosen); a group's name over its rows only where every row has a group, and a rule between groups (no name over a group of one row that repeats it). The **model** menu lists one provider's models, as a plain list: the provider in use's, or the one chosen on the provider menu, which opens it; over the list a search field (a magnifier in `hint`, `Search models` in `hint` until something is typed, a 2 px `accent` caret, a `line` rule under it) takes every letter typed, and the list is what scrolls, never taller than the room above the fact less a 24 px margin. A menu opens above its fact, as the tray is at the bottom of the window; where the composer is not (the welcome's, in the middle of the column, §9.16) and the list whole would be cut above while there is more room below, it drops from under the fact instead (`popover::Side`), and so do its submenu, the `/` and `@` lists (§9.14) and the meter's card, a list never taller than the room on the side it opens on. A filtered list chooses its side once, for the list at its tallest, so it does not change sides as it is typed to. The **project** menu of the welcome's setup row (§9.16) is the same menu hung from the project button: each project open in the sidebar with its branch in `hint` mono on the right and the `accent` tick on the one the session is in, then, under a rule, `Open folder…` with `⌘O`; 300 px. A provider that lists no model has one row instead: its reason, in `err` behind the alert icon when it failed, or `loading models…`, `no models`, with `fix in Providers` as its tooltip, and a press opens Providers on it. The **provider** menu lists every provider by name, one that does not work in `err` with the alert icon after its name and its reason as its tooltip, and, under a rule, `Providers…` behind the gear, which opens that Settings section. It has the keyboard as a popover does; a press outside closes it, and a press on its own fact closes it without opening it again. Two shapes otherwise. A **popover** (`/status`, and `/clear` while a turn runs): 540 px, `surface`, `hint` border, an **overlay**: centred in the window, both ways, on a scrim (`scrim`) over all of it, the sidebar and the strip too (it is drawn deferred, anchored at the window's corner, so it covers the window whichever view draws it), never taller than the window less a 24 px margin, so its list is what scrolls and it cannot leave the window at any size; a press on the scrim closes it and is not passed to what is under it (the tray's facts and the meter under it cannot be pressed while it is open). Every overlay, the palette, the image lightbox, the commit dialog, the recent sessions chooser and the Close ask too, is this one shell (`popover::overlay`, with a placement: centred, or centred at a fixed tallest height so its top stays put) and shows one at a time; a title row with its scope; rows in groups; a detail line (the focused row's, else the sheet's note, as the TUI's: `/status` the Warnings note); a keys row (the image lightbox has none: `esc` is its one key).

A **sheet** for Settings and Help (§10), on the same overlay (`popover::PanelAnchor::Margin`) drawn by `Shell` (`views/shell/sheet.rs`): centred in the window, 1040 × 720 at most and never nearer than 40 px to its edges, and under 760 px of window width it fills the window with no margin and no rounding; 10 px radius, `surface`, a `line` border and the popovers' shadow; sections on the left (220 px, both pages) under a search field (§10), each with its icon (§5: 14 px, before its name, in the row's text colour), content on the right, no title bar, a 24 px close `×` at the page's top right (the panel toggles' button, `sidebar::corner_button`, tooltip `Close`), fields that save as you leave them. One sheet at a time: Settings asked for while Help is up replaces it, and the other way round; asked for again, it shows the section asked for. Overlays show one at a time too, so opening a sheet (the one place `Shell` makes it, whoever asked: `⌘,`, the menu bar, the palette, a link) first closes what else is up, as `esc` would: the session's palette, the composer's `/` list (its text kept), tray popover, meter card, image lightbox, `@` list (its text kept) and the pane's commit dialog or question, and the shell's own, a row's menu, the `⌃⇥` chooser, a title being renamed, and a Close ask, which is kept, as `esc` keeps it. Nothing is left drawn behind the scrim, and when the sheet closes the keyboard is in the composer. It closes on `esc` (after the search field's text, then what is open in it, §6), `⌘W`, the `×` and a press on the scrim, a field in hand being saved or refused as leaving it does (a settings sheet saves as it goes, so a press on the scrim loses nothing). It is modal: it is drawn beside the window's root, outside the key context the conversation's chords are bound in, so `⌘N`, `⌘O`, `⌘1…9`, `⌘K` and `⌘B` are not heard while it is up, and `⌘,`, `⌘W`, `esc`, `⌘Q` and the menu bar's Settings, Help and About are; `⌘Q` goes through the session in front, which guards a revert or a commit queued for the end of the turn (the first `⌘Q` with one queued closes the sheet, so that the guard's notice is seen, and the second quits); a turn goes on underneath, and a question that arrives does not take the keyboard from it, with the review pane open too (the pane gives way without moving the keyboard; the window tells the session, `SessionView::surface_open`, as it does for the palette, and `esc` that did reach the conversation under a sheet denies nothing: the ladder counts the sheet as a surface), while the sidebar's row and the system notification still say it. `⌘,`, the menu bar and the other openers find the one main window (closing it quits the app), bring it forward and open the sheet on it. Choice, toggle, value, link, action and locked rows as in the TUI; a toggle is a switch on its row's right with no word (the Settings pages' rows, §9 "The Settings sheet")

**Widget:** own popover shell (`views/composer/popover.rs`, its menu and where it hangs in `popover/menu.rs` and `popover/hang.rs`) over a `popover_rows::PopoverSheet` model; Settings and Help are pages of that sheet with their own sections and controls (`views/settings/kit.rs` and `kit/`) and gpui-component's `Switch` and `Input`

### 9.13 Palette

The overlay of §9.12 on its scrim, 640 px, centred in the window at its tallest (at the default text size: a 36 px filter row, the 430 px list, a 40 px keys row; `palette::tallest(size)`), and its top stays there as the list shrinks while you type, so the filter never moves; filter, groups (Commands, Settings, Skills, Sessions across every project, matching titles and transcript text), rows; a command's key beside its name as a bordered `kbd`, the alias at the end of its description; a keys row, read from the keymap's Palette rows. `⌘K` opens it, on every group. Commands are picked into the text by the `/` list (below), not by the palette: `/` in the composer and the Add menu's Slash commands both show that list. Matching is the TUI's (`agent::commands::fuzzy`: starts with, holds, letters apart, then an alias, a value, a word of a description under `⌘K`; the typed letters, the slash included, in `accent`; a name typed whole takes the focus), so with `mo` `/mode` comes before `/model` (the table is alphabetical) and `/status` follows, whose description names a model. Sessions: the 200 newest of every project are listed (read again each time the palette opens and when a session is saved), matched by title with the same rules; a hit in a transcript comes from the memory capability's search (`SessionMemory::search_transcripts`, run 150 ms after the typing pauses, so what was just said is found) and quotes the words around it; five sessions when the filter is empty, eight when it is not. `enter` runs, opens or loads, `tab` completes a command or skill into the composer, `esc` clears the filter and then closes. `tab` puts the command at the start of the text, before what is written (in place of a word a leading slash starts), the caret after it.

**The `/` list** (`views/composer/slash_menu.rs`), the one way to pick a command into the text: a `/` typed at the start of the composer, or the Add menu's Slash commands (which writes the `/` at the start, before what is written with a space, the caret after it), and while the caret is in the word after that leading slash (`agent::commands::verb_at`: up to the first whitespace, so `/as why` lists `/aside` with the caret after `as`) a list shows over the composer's top edge, 6 px above it, as wide as the box up to 560 px and 320 px tall at most before it scrolls: the commands and skills the word matches, ranked as the palette ranks them (`palette_entries::matching` in `PaletteScope::Commands`), each row the name with the typed letters in `accent`, what it does in `muted` on one line, and on the right `Skill` or a command's key. It has no filter of its own: the composer's text is the filter and keeps the keyboard. `↑↓` move round the ends, `enter`, `⇥` or a press puts the focused one in place of the word as `/model ` with its space, what followed kept and the caret after the command, and runs nothing; `enter` again sends the line. It follows the caret, which may move without an edit, and goes when the caret leaves the word. `esc` hides it until the next edit, and `⌘W` closes it before the session; nothing matching hides it; a line put in by code (a recalled message) does not show it; a sheet opening closes it, the text kept. A command line sent from the composer (`enter` on text that starts with `/` and a verb) is never chat: a builtin goes to the window (`SessionView::run`), any other verb, a skill, to the agent as `AgentOp::Slash` (its outcome is a notice or a prompt that starts a turn); a skill chosen with `enter` in `⌘K` goes into the composer. A session chosen opens in the window (`Shell::open_session`); a setting opens the Settings sheet where it shows it: the rows are `Section › Row` over §10's fifteen sections, named by `nav_sections::NavSection`, the one list the window's navigation reads too. With an empty filter the Settings group lists one headline row for each section (with the value the tray holds, where it holds one); with text in it the group also finds every other row the sheet's index holds (§10: `views/settings/index.rs`, the one source the sheet's search reads too), by a query of three characters or more that starts a word of the row's own name, after the `Section › ` (or by the row's whole name, however short: a server called `gh`) (`PaletteEntry::tail`: never by letters apart, never by the section's name, so `e` or `pr` lists none of it and Sessions stay in view), and `enter` goes to that row as the sheet's own search does; only rows the sheet can land on now are listed (§10). The filter is the first and largest thing in it: a search icon in `hint`, the typed text at 15 px (`TextRole::Filter`, the Files dialog's too) and a placeholder in `hint`

**Widget:** `Command` (`filterable(false)`, `searchable(false)`, the TUI's rules) under a header of its own: an `Input` at `TextRole::Filter`, because `Command` fixes the size of the field it draws itself; a bordered key cap of its own (`views/keycap.rs`)

### 9.14 `@` list

The list of §9.13's `/` list (`views/composer/composer_list.rs`), over the composer's top edge, 6 px above it (under its bottom edge where the composer is in the middle of the column and the room is below), as wide as the box up to 560 px and 320 px tall at most (less in a short window, 8 px from its edge) before it scrolls; it has no filter, title or footer of its own: the text keeps the keyboard and is the filter. It shows while the caret is in a mention, an `@` that starts a word (the start of the text or after whitespace: `me@home` is an address) up to the caret, whatever put the caret there (typing, a press, an arrow, a recalled message), while nothing else is over the composer and no question waits, and lists what follows the `@` (`agent::input::file_picker::Picker` driven inline, `follow` on every edit and every frame, the terminal's state and rules): the top level with nothing typed, folders first; a folder's contents after `dir/`; else the names that start with it, hold it or have its letters apart, best first, 20 at most. A mention just started reads the project again off the window's thread (`workspace_fs::walk_nofollow`, six folders deep, 5,000 entries, hidden files, build folders and the repository's own nested linked worktrees left out), so a file made a moment ago is found. Each row is a folder's or a file's icon in `hint`, then the path in mono at the body size, the folder it sits in `muted` and the part the mention matched in `accent` bold; the focused row in `raised`. `↑↓` move (stopping at the ends), `enter` or a press writes the focused row in place of the mention up to the caret as `@path` and a space, the text after the caret kept and the caret after the space, so the list goes; `⇥` writes it without the space, the caret against it; a folder is written `@dir/` either way and the list goes on inside it. A path's spaces, backslashes and a leading `~` are written escaped as a dropped file's are (`agent::input::file_picker::mention`), so the model reads the file and the composer colours it whole. `esc` hides the list until the text changes (the ladder's first rung, `agent::ladder`'s surface, above a running turn's stop), and `⌘W` closes it before the session. A popover, the palette, the meter's card, the lightbox or a question coming up takes it away; a sheet opening closes it, the text kept. Help lists its keys under File picker

**Widget:** `views::files` (the rows and the keys) and `views::composer_list` (the panel), over `agent::input::file_picker::Picker` (`follow`, `rows`, `move_focus`, `choose`, `close`), which the terminal drives the same way, its goldens unchanged

### 9.15 Detail view

The review pane's Steps tab (§14)

**Widget:** own panel (§14 says why not `Dock`)

### 9.16 Welcome

None. An empty session is drawn as the welcome: the centre column holds one block, 760 px wide at most and a little above the middle of the column, with, from the top, lulu's **mark** (§4; the outlined look, 56 px wide and 44 px high, centred, 16 px above the setup row, on the welcome's ground; the composer stays where it was without it, since the block's room under it grows by the mark's height and its gap, and the neurons' quiet middle reaches up over it too), a **setup row**, the composer with its tray (the same `ComposerShown`, so its editor, focus, text, history and attachments are the ones it has at the bottom; its text wraps at the block's width, which is the measure of a transcript's column too, `views::column::MEASURE`) and under it the **chip**. Every other state has the layout of §7 (the transcript over the composer at the bottom), and the first message goes from the welcome to it: the setup row and the chip go, and the composer comes down to the bottom at the same width: the measure, 760 px, centred. The pane beside does not end it: the welcome keeps the column left of the pane, its block in the middle of that column and the neurons under that column only; the pane expanded takes the column, the welcome with it, and closed or put back beside, the welcome is there again. The setup row (`views/empty/setup.rs`) is 13 px `muted` text, its controls 28 px tall and 4 px in from the box's edges: at the left the **project** button (the open folder icon in `accent`, the project's name medium in `text`, cut with an ellipsis before it pushes the branch or the box out of the row, a chevron in `hint`; a press opens the project menu of §9.12, listing every project open in the sidebar with its branch and, under a rule, `Open folder…` with `⌘O`, which does what `⌘O` does; choosing another project, a row addressed by its folder and not by its place in the list, replaces the empty session with a session of that project (`Shell::begin_session` with a carry: it reuses an empty session already there that is not in a worktree and has nothing written in its composer, else starts an agent), which takes what the composer holds, its text and its images and long pastes under the chips they had, and closes the empty one left behind, so the sidebar keeps no stray `New session`), then the session's **branch** (the git branch icon and its name in mono, read only: its worktree's, else the project's) and, at the right end, the **Worktree** box (16 px, a `hint` outline, filled `accent` with a tick when ticked, with its label in one 28 px hit area). The box always shows the truth: it is ticked while the session is in a worktree of its project. Ticking it starts a session in a worktree of its own (`Shell::begin_tree_session` with a carry, as `⌥⌘N` starts one), which takes what the composer holds and closes the plain empty one; unticking is `begin_session` in the project with a carry, and closes the empty worktree one; closing an empty session in a worktree leaves its clean worktree nobody's, so it is removed with its branch (`abandon_all`, §7). What goes along is read from the empty session when the new one is there, not when the move was asked for, so what is typed while it starts goes too, with the caret at the end of the text; a session that has said something since is left as it is, nothing is taken from it and it keeps the front, and the new session stays empty beside it. One move of a session is on its way at a time: while it is, the row is busy (the project button and the box in `hint`, no press) and a second move of that session asked of the window is ignored; a start already on its way for the same place (`⌘N` there) takes the first carry asked for. In a folder that is not a repository the box is disabled (`hint`, no press, the words of the `⌥⌘N` refusal as its tooltip). The window knows the projects and the branch, not the session: it hands them down as a `Setup` when they change (`Shell::setup`, before the session draws, as the sidebar's width is), and a choice is asked of the window once the session's update is over. The chip is the one thing the project suggests, with no group label, centred under the composer: a review of the files the last session changed (from the io capability's record), only when it changed some; otherwise there is none, and the welcome is the setup row and the composer alone. It is as wide as its words, on `surface` with a `line` border and `raised` under the pointer, an `accent` arrow at its left; one click sends it. It is on the keyboard too: `tab` in the composer of an empty session goes to it (it has a `hint` border while it holds the keys, as any focused box), `enter` runs it and `esc` or `tab` returns to the composer (the window's tab stop is taken away on the chip, `keymap::bind`); Help lists it under Composer. The welcome's ground is `sunk`, the sidebar's colour, and the strip over it is `sunk` too, so the window reads as one surface; a session with turns is on `bg` again. Behind the block lies a field of neurons drawn as a ghost (`views::neurons` over `neuron_field::NeuronField`): cells at three depths, the far ones small and faint, the middle ones and five near ones larger with a membrane and a nucleus, each with tapering, forking dendrites and one or two long, winding axons to a neighbour, all in `muted` mixed into `sunk` (at most 10 %), the middle where the block is quieter still (the ground at 72 % laid softly over it). Every two seconds or so a cell fires: its body glows, a signal runs down its axons to the next cell, which may fire in turn, and out along its dendrites to a flash at their tips, in `accent` with a `glint` heart (`glint` with an `accent` heart in a light set); the lit fibres fade over about three seconds and each depth drifts a few pixels by its own amount. The pointer wakes the cell it passes, and each key typed in the composer lights a cell a little way past one side of its box or the other, at its height. The session draws no ground of its own while empty: the field is its ground, a view of its own mounted cached in the shell under it, which moves thirty frames a second only while the empty session is in front of the active window on a moving clock with no less motion asked for (`App::reduce_motion`), so a frame draws the field and the shell and never the session. The resting cells are built once for a size and a look as solid triangles, with no tessellation, and are a cached view of their own drawn again only when a depth has drifted a quarter pixel; a frame builds only the light. Otherwise the field stands still as it was, or, on a held clock or with less motion from the start, with every sixth cell lit, as the boards show it. The same window size gives the same field; a far or middle cell's place and shape come from its own cell of a grid, so a window that grows keeps them, and the field is built for the size rounded up to 64 px, so a window being resized builds it again only every 64 px and goes on from the old one's time. No version, tagline or path: those are About's (§10); the project is the setup row's and the sidebar's

**Widget:** own

### 9.17 Aside

A card in the live area, `line` border, `Aside` and `not saved`, the answer, then Keep in the conversation / Dismiss as buttons

**Widget:** own card

### 9.18 Shell card

The same card: the run's row with `open in the pane`, the output's tail, then Save into the conversation (primary) / Skip

**Widget:** own card

### 9.19 Context meter card

A press on the meter or `/context` opens it over the meter, its right edge on the meter's, 300 px: a `surface` card with a `line` border, 10 px radius and the menus' shadow. `14% of context used` (the percent strong, the words `muted`) with `~39.1K / 262K` on the right; a 4 px bar on the `raised` track, each part its share of the window in its colour; a row for each part, a 10 px swatch, its name and its count on the right: System prompt (`muted`), Tool definitions (`ahead`), Messages (`tag_path`). Under the parts, a rule and one row, `Context details…` behind the gear (`agent::present::CONTEXT_DETAILS`), `hint` with `raised` under the pointer, the shape of the provider menu's `Providers…` row (§9.12), inset 5 px from the card's sides and foot as a menu item is, its gear in line with the swatches: a press closes the card and opens Settings on the Context page (§10). No title or keys; it never has the keyboard. `esc`, `⌘W`, a press outside it or a second press on the meter closes it

**Widget:** `views::meter`, what it says `request_parts::Card`

### 9.20 Project dialog

An overlay of §9.12, centred, 480 px, that writes the user's record of a project ([projects.md](../projects.md)).

**Open project** (`⌘O`, the File menu, the sidebar's button, the welcome's `Open project…`, the project chip's Switch project) is the same dialog in its Open mode, titled `Open project` with Open for its button, and it is all that opens: no platform chooser comes up over it, so the way to a project of a main folder and others is in view. Its form is **Main folder** (the folder in mono with `~` for the home, or `No folder chosen` in `hint`, and its **Choose…** button, which says `Change…` once a folder is chosen and replaces the main folder, the project of the new one with it), **Other folders** (one row each with a remove `×`, and **Add folder…**, off until a main folder is chosen) and then **Name**; only the main folder is required, and Open is dimmed and does nothing until it is chosen (`Draft::can_confirm`; `enter` in the name with none says `Choose a folder to open.`). With no folder chosen the keyboard is on Choose…, ringed in `accent`, and `enter` or space asks for the platform's folder chooser; the folder chosen gives the keyboard to the Name, which holds the folder's name selected, where `enter` opens. So the quick path is `⌘O`, `enter`, a folder picked, `enter`. With the dialog already up `⌘O` is Choose…, asking for the main folder's chooser (one at a time). Pick a folder and press Open with nothing else changed and the folder is opened as the implicit project it is, with no write to the config; naming the project or adding a folder writes the record (`Draft::writes_record`) and then opens the main folder. A main folder that already has a record fills the dialog in with it (Edit project's, Open for its button): opened as it is, nothing is written. Otherwise it is titled `Create project` (from the File menu or the palette's `Sessions › Create project`, empty, or from a header whose folder no project has) or `Edit project` (a header's Edit project…, or `Sessions › Edit project` for the project in front, when the record exists). Opening it closes what else is up, a sheet included, as a sheet opening does. A **Name** field (the record's name, or the folder's for a new one; it has the keyboard, `enter` saves; in Open project it comes last, after the folders); then **Folders**, one 30 px row each in mono with `~` for the home, the first marked `primary` in `hint` and each other with a remove `×`; **Add folder…** opens the platform's folder chooser, and with no folder yet it picks the primary (the dialog then becomes that folder's record if it has one); a chooser that answers after its dialog closed adds nothing. Cancel, and Create or Save (primary). A save runs off the window's thread (`Saver::save_project`): it reads the file's `projects:` again through the SDK's loader, since the window does not watch the file and an entry removed by hand must stay removed, applies `agent::commands::project::set` to that list, and writes it through the saver's config writer, as a provider is saved. A refusal is said under the name in `err`, in the SDK's words (`The project is not saved: it has no name.`; a folder not on this machine adds that such an entry can be kept in `config.yaml`), as is a file that could not be written (`agent::present::config_not_saved`), and nothing is written. After a save the projects are named again from the file, a primary not in the sidebar is opened as a project, and, when the folders changed, the session in front says `Saved project "lulu". Its folders apply to new sessions.` (`agent::present`: a running session's folders were fixed when it started; a rename alone says nothing). `esc`, `⌘W`, Cancel and the scrim cancel. No Delete: a record is removed in `config.yaml`

**Widget:** `views/shell/project.rs` (its draw in `views/shell/project/dialog.rs`) over `project_dialog::Draft`, which holds the name, the folders and the refusal, with its own tests


### The composer, the tray and the popovers

How they are built:

- **The text is an `Editor`, not a `Textarea`.** gpui-component's textarea
  cannot colour ranges of its text; only the editor mode takes decorations, so
  the composer is an editor with its line numbers, folding, auto-close and
  smart indent off. What each char is comes from `agent::typed` (the TUI
  calls it too); the app only gives each its token. `⇧enter`
  keeps the previous line's indent, an editor habit. Its height is estimated
  from the lines and the width (one to eight rows), not measured.
- **`↑` and `↓`** walk the history only from the first row going up and the
  last going down, or while already walking; the end of the walk is an empty
  composer, as in the TUI. As there too (`agent::input::typed::SentHistory`), a
  message sent twice in a row is one entry, the last 2,000 are kept, and an
  entry brings back the images sent under its exact text.
- **Attachments** are chips in the text as in the TUI (`[Image #N]`, `[Pasted
  text #N · …]`, coloured only while held) and cards on a row above it, each
  with a remove that takes the chip and one adjacent blank out of the text and
  touches nothing else in it. A press on an image's card, not on its remove,
  opens the image whole in a lightbox: an overlay of §9.12, closed by `esc`, a
  press on the scrim or `⌘W`, with its name, format, size and weight on its
  title row. It is one more overlay on the shared shell, and opening it closes
  the others. A dropped or pasted image is an image part when sent, through the
  SDK's one image loader; any other dropped file is an `@path` mention at the
  caret (a space in the path written `\ `, so it is read; `@` opens the file
  dialog, §9.14); a lone path to an image pasted as text is an attachment; a
  long paste (over 3 lines or 800 chars) is held and swapped for its text when
  sent. A message with an image is always a turn for the model, even if it
  starts with a `/command`.
- **`enter` while a turn runs queues**: the message waits above the box as a
  `↳` row with edit and remove, and goes when the turn ends. Edit puts the
  message back under its chips, images included, when nothing is being
  written; otherwise the draft stays and the message is left in the history.
  `esc` walks the ladder (`agent::ladder`, under the question card below): a popover, the
  `/` or `@` list, a
  question's safe choice, the shell card, the aside card, a running turn, then
  the text on the second press within two seconds; the grey send button under a
  question does nothing. `tab` indents nothing in a message.
- **One session per window**: a setting chosen or a message sent before the
  first reply shares the one reservation of the session's id, so a choice made
  in the same breath as a message lands on the session the message runs in.
- **The tray's transient words** are for what a fact cannot say: the armed
  `esc`, `enter queues while the turn runs` (`the queue is full: 100
  messages wait` once 100 wait), a refusal, a saved default, a
  command the app does not have. A choice that works says nothing: the
  tray's own fact moving is the answer, shown at once and put back if the agent
  refuses.
- **The model menu's `enter` swaps the running agent and saves the model as
  the default**, as the TUI's model sheet does on `enter`, and as every other
  setting menu saves its choice. The provider menu chooses nothing by
  itself: a provider chosen opens the model menu on its models (the lists
  the provider menu fetched are handed on), and the model chosen there is
  the swap. The tray's provider stays the one in use until then.
  The lists are fetched live and read again while one loads; what each
  answers is noted as its provider's health, which the tray and the
  provider menu mark (§7). The model in use is the one the session runs,
  not the saved default. The row of a provider that lists no model says why, in
  the reason alone (`present::ActionWords::App`'s words: no terminal key), and
  links to Providers, a Settings section, which opens on that provider: keys are entered there and are
  kept in the OS keyring, never in the config file.
- **Only open-ended overlays have a filter.** A filter earns its room
  where the length of the list depends on the user's data and can grow
  without limit; a fixed set or a read-only report has nothing to narrow, and
  a filter row over three choices invites typing into nothing. The ruling:

  | Overlay | Filter |
  |---|---|
  | Palette (§9.13) | yes |
  | Files (§9.14) | yes |
  | Model (its search field) | yes |
  | Provider | no |
  | Mode | no |
  | Profile | no |
  | Effort | no |
  | Clear, and every asks-first sheet | no |
  | Status (read only, it scrolls) | no |
  | Meter card (§9.19) | no |
  | Image lightbox | no |
  | Commit dialog | no |
  | Add menu, and its Skills and Plugins submenus | no |

  A sheet's `filterable` is set by the builder that makes it
  (`session_data/tray_popovers.rs`, as `Filtering::Words` or `Filtering::Off`,
  an argument of `PopoverSheet::new` so a new builder cannot compile without
  choosing; Model is open), never derived from how many rows it has, and the
  filter row is drawn only for an open one. A popover's rows, filter and focus are an
  `agent::input::sheet::List`, the TUI's sheet's: the filter is matched trimmed,
  and a row named by a click holds the focus even when locked.
  On a sheet without a filter, letters never filter: a letter moves the focus
  to the next row that can be chosen whose label starts with it (any case,
  wrapping past the end, a locked row skipped; a letter nothing starts with
  leaves the focus), as a macOS menu does; repeating a letter walks the rows
  that share it. `space` does nothing there (the Add menu's submenus' switches
  flip on `enter`);
  `↑↓`, `enter` and `esc` are as everywhere. The terminal keeps its letter filter on
  every sheet (tui.md §9.12). Help's Popovers rows say it: letters search the
  model list and jump elsewhere.
- **Commands**: `/model`, `/mode`, `/effort`, `/thinking` and `/profile` open
  their popover (their arguments are not read yet); `/context` opens
  the meter's card and `/compact` compacts, `/aside`, `/retry` and `!cmd` the cards', the setting
  commands Settings', `/resume` the sidebar's search, and `/status`, `/skills`,
  `/clear` and `/copy` are §10's. Every command the terminal lists is in the app.
- A menu's focused row is `raised` alone (no `›`), and the menu hangs over
  its fact (§9.12). A popover hung from the
  composer's box would grow past the window's edge whenever the composer sat
  mid-window or the window was short; with the composer at the bottom, the
  tray's choices are menus, the model's included, and a menu's list
  scrolls inside the room above its fact. With the composer in the middle of
  the column (the welcome, §9.16) a menu that would be cut above drops under
  its fact where the room is. `esc`, a press outside or a second
  press on the fact closes it.

### The Add menu

The composer's `+` (§9.1) opens a menu over the composer's box (its bottom
6 px over the box's top edge, its left edge on the `+`'s; under the box when
the composer is in the middle of the column and the room is below), the tray's
menus' shape (§9.12), 260 px; `app-add-menu-dark.png` and `-light.png` are
its references. It took the place of the tray's `Commands` button, which
only opened the palette. Each row is an icon, its name and, on the right,
its key or the submenu's chevron:

- **Add files or photos** (`⌘U`, `Act::AttachFiles`, also in the File menu)
  opens the platform's file chooser, any number of files; what it answers is
  attached as a drop is: an image as its `[Image #N]` chip and card, any
  other file as an `@path` mention at the caret. A cancelled chooser adds
  nothing; either way the text has the keyboard after.
- **Add folder** opens the chooser on folders; each is an `@folder/`
  mention, the `/` written as the `@` list writes one, and the agent reads
  it as the folder's listing (`agent::at_expand`, which already took a
  folder, inside the workspace or not), so nothing new was needed in the SDK.
  A folder dropped on the composer is mentioned the same way.
- **Slash commands** writes a `/` at the start of the text, before what is
  written, and shows the `/` list (§9.13), as a `/` typed there does: the
  one chosen goes in place of the slash's word and nothing runs.
- **Skills `▸`** and **Plugins `▸`** each open a submenu beside their row,
  240 px, its bottom on the row's: a switch for each skill or plugin the
  session finds (`capability_skills::sheet::entries` and
  `capability_plugins::sheet::entries`, read when it opens, project skills
  first as Settings › Skills lists them), what it does as its tooltip, drawn
  as Settings' small switch (`ok` on, `hint` off, so an off switch shows on
  a lit row too) but answering nothing itself, so the menu keeps the
  keyboard; a plugin that cannot be switched (shadowed, refused) is locked,
  its state its tooltip; `No skills` or `No plugins` when there is none; and
  under a rule `Manage skills…` or `Manage plugins…` behind the gear, which
  closes the menu and opens that Settings page. A switch goes through its
  capability's one flow (`ops::run(Command::Switch)`, `/skills on|off`,
  `/plugins on|off`), is written to the user's config as the page's switch
  is, and the agents rebuild from it (`settings::jobs::reload_agent`); the
  submenu stays open and redraws from the file, and a refusal or a failed
  rebuild is said in the tray. Switches, not ticks: a skill or a plugin is
  on or off, as on its page. Skills take the Skills section's scroll and
  Plugins its piece (`PageIcon`), the same meanings.

One row is lit at a time, and none when the menu opens: the pointer moves
the highlight (there is no second hover tint), and the keys go on from it;
the first `↓` lands on the first row and the first `↑` on the last
(`PopoverSheet::quiet`, which the tray's menus do not use: theirs open on the
choice in use). On Skills or Plugins, `→` or `enter` opens the submenu with
the keyboard and its first row lit, and in it `←` or `esc` closes it alone
and gives the keyboard back to the menu; the pointer on the row opens it
without taking the keyboard, and on another row closes it, except on its
way to the submenu: while the pointer stays inside the triangle from where
it left the row to the submenu's near edge (`add_menu::heading_for`), the
rows it crosses neither light nor close the submenu, as a macOS menu does.
A submenu that had the keyboard (a press on one of its rows) gives it back
to the menu when the other replaces it. A press outside both closes both;
a press on the `+` closes the menu without opening it again; the `+`'s
tooltip is not shown while its menu is open. The choosers are asked through
a test seam (`platform::Choosers`), so the window tests answer them without
a system dialog.

Window tests (`tests/screenshots/add_menu.rs`) pin the menu's lit rows (the
first on opening, the pointer's beside it, `↓` from the first), the menu's
place over the `+` and the box's top edge, the pointer's crossing of Slash
commands on its way to the submenu, an off switch's `line` track on a lit row,
and the keyboard's passing from a submenu to the menu that replaces it, so
`esc` always reaches the one open.

### The context meter's card

The meter is a pill of a ring and its percent; a press on it, or
`/context`, opens a card (§9.19) of what the next request carries.
`app-context-card-dark.png` and `-light.png` are its references. How it
is built:

- **One card, and a way to the details.** The card is the one quick view of
  the context, and the rest (a stacked bar of four parts, what compacting
  would free, Compact now and Engine and limits…) is
  Settings › Context (§10), which the card's one row, `Context details…`,
  opens. `/compact` still compacts (`AgentOp::Compact`; the transcript
  gets its `Compacted` notice and the meter its new count from the agent's
  events, and a refusal is a notice above the conversation), from the
  composer and from that page's button. The card has no button but that row
  and never takes the keyboard; it is one of the surfaces `esc` and `⌘W` close
  first, and opening a menu, the palette, the `@` picker or the lightbox
  closes it.
- **The parts come with the count.** `AgentEvent::ContextUsage` carries a
  `ContextSplit` (system prompt, tool definitions, messages) that adds up to
  its `used_tokens`: between turns the breakdown `/context` lists, during a
  turn each counted request (`RunEvent::RequestCounted`) split by the run's
  estimate and scaled to the count. So the card is never a second report
  fetched when it opens, its rows always add up to its figure, and it follows
  a running turn as the ring does. Only the agent's events move the meter
  and the card. A live test asserts the card's parts equal the real agent's
  `/context` report, and that `/compact` makes both smaller.
- **The words are the SDK's.** The part names (`ContextSplit::parts`) and the
  `~39.1K` counts (one decimal below a hundred of a unit, `K` and `M`,
  `present::approx_tokens` and `present::context_used`) are `agent`'s, so
  another frontend shows the same words.
- **Colours from the tokens.** The parts are `muted`, `ahead` and `tag_path`,
  the bar's track `raised`, the ring's track `hint`; no colour is the card's
  own.

### The Settings sheet

The sheet (`clients/app/src/views/settings/`, its sections and commands in
`window_data/nav_sections.rs`) is built as follows.

- **Everything the TUI's sheets reach is the SDK's.** The provider form's rows
  are `agent::provider_form` (the key field with every reason a key is not
  used, the variable, the engine and protocol pickers, and `Form`, the model
  both clients drive), the key rules and the key write are
  `agent::provider_ops` (`KeyJob`, run on a thread of its own: the key field
  says `saving…` and nothing else changes until the keyring answers, as in the
  TUI), capabilities are `agent::capability_rows`, the MCP form is
  `agent::mcp_config`, the logs' fields are
  `agent::settings_fields`, effort, mode and profile are `agent::choices` and
  `agent::commands::plan`. Moving them out of `clients/cli` changed no golden
  screen. So the words are the TUI's: the
  list says `no API key` where it says `no key needed`, and a key the
  keyring holds for another address says `key not used (entered for another
  address)` in the list and `not set` in the field, with the reason under it.
  A project config that moves a provider's address shows `key not used
  (project config)` and the same `Not used in this project: …` note as the
  TUI.
- **A page is drawn in two steps.** Each page keeps its state in a part of
  `SettingsSheet` (`ProvidersPageState`, `PluginsPageState` and the like). A
  frame first makes the page's `Shown` (`ProvidersShown::of`,
  `PluginsShown::of`, …), which does every write the frame needs (the boxes
  it brings, a list read again) in the order the page draws them; then
  `Shown::draw` draws the page from it and the sheet, which it only reads.
  Permissions and Profiles write nothing in a frame and have no `Shown`: the
  sheet draws them as they are. The window draws three of its parts the same
  way: the composer (`ComposerShown`, `views/composer/composer_shown.rs`),
  the turn rail (`RailShown`, `views/rail/rail_shown.rs`) and the welcome
  (`WelcomeShown`, `views/empty.rs`, which makes the composer's). Each `of`
  does the frame's writes on the session view in the order the part draws
  them, and its `draw` only reads. A page too long for one file has a folder of
  its parts beside it, such as `providers/`, `appearance/`, `picker/`,
  `mcp_servers/`, `plugins/`, `index/` and `kit/`.
- **Rows.** A page is rows of two kinds (`views/settings/kit.rs`). A **switch
  row** (`kit::row`: Capabilities, the headless switch, the Effort page's
  Thinking, the Editor page's Notifications and Sound, Logs' Logging, Export
  spans and Capture payloads, a provider's Strict tool calls, an MCP server's
  trust, a capability's boolean settings) has the name in `text` over its
  description in `muted`, both on
  the left and wrapping, and the control on the right, vertically centred. A
  run of rows (`kit::rows`) has a `line` rule between one row and the next,
  none after the last. The switch carries no `on` or `off` word: its colour
  (`ok` when on) is the state, and its accessibility label is the row's name.
  A capability that cannot be turned off keeps `locked` in italic `hint`
  (`kit::locked_word`) where its switch would be. The Effort page's Effort row
  and the Logs page's Level row are the same row with a single select
  (gpui-component's `Select`, 160 px) where the switch would be, as are the
  Defaults page's Provider and Model rows (320 px, the Model's searchable); the Level
  row says under its name what the chosen level logs, and its drop-down of
  the six names opens over the page, the chosen one checked. A **text field**
  (`kit::field`: every box, and the Editor page's macOS row, which holds a
  line and buttons) has its label in `muted` over the box
  and the note under it in its tone, all as wide as the page less 24 px, so
  nothing wraps in a label column of its own (there is none). A row of
  buttons is as it was. The Providers and MCP servers lists keep their
  300 px and the form beside them; only the form's rows follow this. A
  choose-one list (`kit::choice`, the `●`/`○` rows: Permissions, Profiles,
  a server's transport) is not a switch row and is
  drawn as before, as is its `locked` row.
- **A secret.s box** (`kit::secret_box`: a provider's API key, a key a
  server is owed, a capability's secret setting, an MCP server's bearer
  token) is masked as typed and has an eye at its end (`Chrome::Reveal`, in
  `muted`, `{key}-reveal`, tooltip and accessibility label `Show what was
  typed`): a press shows what was typed in clear and turns it into
  `Chrome::Conceal` (`Hide what was typed`), which masks it again. The press
  keeps the keyboard in the box and is not a leaving of it, so it saves
  nothing. As the TUI's `ctrl+r show` (tui.md §6), the reveal is part of the
  edit: leaving the box (`enter`, the focus moving away, a press outside it),
  saved or not, masks it again, and a stored secret is never read back into
  it, so there is nothing of it to show.
- **Providers** is a 300 px list (name over its key words, `err` when the key
  is not used, `+ Add provider`, `saved to ~/.lulu/config.yaml · API keys in
  the OS keyring`) and the form of the chosen provider. A text field saves
  when it is left (`enter` or the focus moving away) if it changed; a refusal
  puts the saved value back and says why on the status line under the page; the
  key field is masked and empty again once saved. The two pickers (Protocol,
  Engine) open inline under their field instead of in a drop-down. A new
  provider holds its fields until `Create provider`. `Delete provider…` asks
  on the button row, with what the deletion does not undo (`Still resolves:
  cloud default, no saved key.`), and says `<name> comes from this project's
  config; remove it there.` instead for a provider only the project declares.
  Deleting the provider that served the model in use says `pick another in the
  Model popover` where the TUI says `the Model tab` (`present::ActionWords`).
  Test connection answers on its own line next to the button when it
  passes (`reachable · 12 models`) or is being asked. A failure is a pill
  under the button row (`provider-test-problem`: a dot, one short line of what
  is wrong and where, `Not reachable at localhost:9090`, and `▸` when there
  are raw words behind it), the same pill an MCP server's `Error` is
  (`kit::problem_pill`); pressed, it shows those words, as the transport or
  the server said them, in the mono face under it (`provider-test-details`).
  The details close when another provider is chosen or the test runs again.
- **Defaults** is the saved default model as two selects under the page's
  note: **Provider** (`defaults-provider`) and **Model** (`defaults-model`).
  The Provider select only chooses whose models the Model select lists (a
  provider that does not work has its name in `err` with the faulty glyph
  (§5) after it); it saves nothing, and the page starts again from the
  default's provider each time it is opened. The Model select lists that
  provider's models, read live as the model popover reads them, and is
  searched: a search field is at the top of its menu, and what is typed
  narrows the models (case-insensitively, anywhere in the id). Choosing a
  model saves it as the default at once, with its provider, and says nothing;
  only a failure speaks. While the list loads the Model select is shut and
  says `loading models…`, and for a provider that lists none or fails, `no
  models`; the default's own id is the select's item whenever its provider is
  the one browsed, so it shows what is saved even when the server is down.
  Under the rows, a provider that fails has its `defaults-problem` pill (the
  same pill as above; pressed, `defaults-problem-details` shows the raw words)
  and **Fix in Providers** (`default-fix`) opens its form; one that lists none
  has the button alone. `esc` in an open searchable menu (the Model's, the Appearance Font's) shuts the
  menu and not the sheet. **Effort and
  thinking**, **Permissions** and **Profiles** choose the saved defaults, with
  the TUI's rows (the effort is for the default model's provider), except
  Effort and thinking, which is two rows and nothing else: **Thinking**
  (`effort-thinking`), `Turns reasoning on or off.` and a switch, and
  **Effort** (`effort-effort`), `How much the model reasons; kept while
  thinking is off.` and a select of the levels (`agent::choices`). Where the
  engine or model offers no switch or no level, the row says `locked` and its
  description is the TUI's reason. The page names no provider or model: it
  sets the default. The tray's popovers choose for the session in front of
  you, as lists. A saved default rebuilds the
  agent from the config, as the TUI's `ReloadConfig` does.
- **Context** (`views/settings/context.rs`) is what the session in front sends
  and what it may send, in three blocks, each under a heading in `hint` (a
  heading is not a row a search goes to; the rows under it are). **This
  session** is drawn only while a session is in front: `14% used` (the
  percent at the heading size, strong, `warn` past the proactive mark) with
  `~39.1K / 262K` on the right, then `Window: 262,144 tokens, reported by the
  engine` (`agent::present::limit_words`, how the window was known: reported
  by the engine, set in config, and the rest), the card's bar (§9.19), a row
  for each part with its swatch and count on the right (System prompt with
  `~0.3K of it is the workspace and skills` under it, Tool definitions,
  Messages with `3 turns`), the plan's three rows (`agent::present::plan_rows`:
  Reply room, Thinking allowance, Tool result cap), `Compacts itself at ~209K,
  80% of the window` (`WindowPlan::compact_trigger`), and the row **Compact
  the conversation**: what compacting now would do (`Folds 4 turns (~12.3K)
  into a summary of ~1.2K and frees ~11.1K`, or `Nothing to compact yet.`)
  and, when there is something to fold, a `Compact now` button that runs
  `/compact` through the window (`SessionView::compact_then`; the sheet says
  `Compacted 42 messages → 6` or the refusal under the page, and is the only
  place that does: no notice in the conversation. While one runs the button
  is replaced by `Compacting the conversation…`, so a second press sends
  nothing). The row is drawn as soon as a session is in front and reads
  `reading…` until the agent's report arrives; a report the agent failed to
  give is asked for again at the next draw. The figures
  are the card's (`request_parts::Card`, the tray's last count); the rest is the
  agent's own report of the next request (`AgentOp::ContextReport`, what
  `/context` reads), asked when the page is drawn and again whenever the count
  moves, a save rebuilt the agent or a compaction ended. **Limits for this
  model** are three boxes saved as each is left, through the terminal's call
  (`agent::settings::model_ops::sampling::save`, then the agent is rebuilt as a default
  is): **Context window**, **Reply room** (`max_tokens`) and **Thinking
  budget** (`reasoning_budget`), the names the terminal's Model settings use
  too (`SamplingField::label`; the plan's rows beside them say `Reply room` and
  `Thinking allowance`), for the model of the session in front, or the default
  model when the session has none or none is in front (a note over them says
  which). What the boxes show, the `Window:` line and the hints are read from
  the config of the session's own folder (the user's file with that folder's
  project config over it, `Saver::config_in`). A blank box is automatic: its
  placeholder is `automatic · 262,144` and the hint under it says what
  automatic gives (`Blank is automatic: 262,144 tokens, reported by the
  engine.`), read from the model's facts with that one field blank and the
  others as configured (`settings::model_ops::sampling::automatic`), so a blank box's
  hint is what is in force. A project's config cannot set these three (the
  loader keeps them to the user's own file, `project_providers`), so nothing
  overrides a blank box. A save changes that one field of the user's own file
  and nothing else, so what a project's config sets is never copied into it;
  for a setting a project may set (the terminal's Model settings: temperature,
  top p and the like) the verdict on an override is read from the session
  folder's project file (`settings::model_ops::sampling::project_settings`), not
  compared between merged configs: where it sets the field to something other
  than what was typed (or the box was cleared) the session keeps the project's
  value, and the save says so (`setting_overridden`: `… saved in your config,
  but this project's config sets it to 0.9, which wins here`). The terminal's
  Model settings say the same words as the page: a refusal, a limit saved and
  an override. A value the resolver
  would ignore is refused, with words that say why, and saves nothing: not a
  whole number, `0` for a reply room or thinking budget, a window outside 1 to
  100,000,000 tokens. With no model at all the block says `no model yet:
  choose one in Defaults`. **Compaction** is the
  compaction capability's own row and switch, the Capabilities page's, saved
  by the same call (`toggle_cap`), and absent where the app has no registry.
  The plan's thresholds (where compaction fires, where old output is shed) are
  the plan's and are shown, never edited. `/context` still opens the card; the
  section has no slash command of its own.
- **Skills** (`views/settings/skills.rs`)
  lists the skills of the session in front, by its profile and folder, under
  **Project** and **Global**: every skill a switch row, on or off, a global
  one too (none is locked); its note says its trust and folder (`Asks before
  it loads · .lulu/skills`), then **Trust** or **Untrust** for a project
  skill, **Open in editor** and **Reveal** for any, and **Remove…** for one
  in lulu's own folders, which asks on the row (`Remove skill <name>? Its
  folder is deleted.`, Remove and Keep). Under **Folders**, each folder the
  session lists, lulu's first, then every convention's (`off` unless the profile
  or the user turned it on), then the ones the user added. A convention's, or
  one the user added, is a switch row with its words (how many skills it holds,
  `none`, `missing`, `off`) as the quiet note under its name; the switch turns
  it on and off in the config, and its skills come in or go with it. A folder
  the user added also has a plain **Remove** beside the switch: it asks
  nothing, since no file is touched and the folder can be added back. Lulu's
  own folders and a plugin's keep a row with their words alone, as a plugin's
  skills follow the plugin. **Add folder** and **Reload** end the rows. The
  Add folder row (`Choose a folder to read skills from`) has a plain **Add
  folder…** that opens the system's folder chooser, folders only and one, one
  chooser at a time, and refuses while a key is being saved. What a chosen folder
  comes to is `capability_skills::ops::pick`, the same for any frontend with a
  chooser: a folder inside the session's first project folder is added as a
  project folder by its path from the project (so picking a repository's
  content never makes it always trusted), any other as a global one, and with no
  project every one is global; one already listed is not added twice, an off
  folder with a switch is switched on, and one that is on, lulu's own or a
  plugin's is refused in words that name its row (`<label> is listed already.`,
  `<label> is lulu's own folder; lulu always reads it.`, `<label> is a plugin's
  folder; its skills follow the plugin.`), said in the status line; so are the
  project itself, which is no skills folder, a folder in another of the
  project's folders (`<path> is in <folder>, another folder of this
  project; lulu reads project skills only in <first>.`: as a global folder its
  content would be always trusted), and a folder whose spelling the
  config would read back as another one (inside the workspace, one named `~`
  would come back as the home's). The answer is dropped when the sheet is gone. The typed form
  `/skills folder add <path>` keeps its own rule (an absolute path is global).
  Under **Add a skill**, a Name, where it goes (Global: lulu's own folder in
  the Lulu home; Project: the project's
  `.lulu/skills`, trusted to what lulu writes) and **Create skill** (or
  `enter` in the Name field), which writes it and opens its `SKILL.md` in the
  editor (`app.editor`; when nothing opens it, the status line says so). The
  words and every change are `capability_skills::sheet` and
  `capability_skills::ops::run`, the terminal's and the editor's too; a change
  is written and the agent rebuilt, as every page's is, and nothing is written
  or removed while a key is being saved. `/skills remove <name>` asks on the
  skill's row and brings it into view. The skills are read once (`FoundSkills`) and
  kept until the page changes them, the session in front changes, or the
  section is opened again, not at each draw. The search finds each skill and
  folder by name (`index::skill_rows`, from what the page last read), and the
  Add folder row. A long path wraps at its slashes inside
  its row (a single name wider than the row is cut at the row's edge), and a
  crowd of folders keeps each row, its switch and its Remove apart
  (`a_crowded_skills_page_keeps_its_folders_apart`); the boards `app-skills` and
  `app-skills-crowded` show both.
- **Security** (`views/settings/security.rs`) is the SDK's page
  (`agent::commands::security::page`, the words the terminal's Security tab and
  an editor's `/security` report show) in five groups. **Sandbox**: io's
  sandbox settings as switches and text rows (`sandbox`, `sandbox_network`,
  `sandbox_secrets`, `sandbox_processes`, `sandbox_writable`), saved as the
  Capabilities page saves them (`settings::capability_rows::set_setting`), under a note
  that says whether the sandbox is in force here and by what. When it is on but
  refuses every command (the app run from a binary inside its own workspace,
  such as `target/debug/lulu-app`), the note says so in a few words and a first
  fact row, `Commands cannot run`, gives the reason with the fix on its detail
  line; the settings below stay. While `sandbox`
  is off the four under its switch have no effect, and the page's model marks
  them (`SecurityRow::dormant`): each is drawn dimmed (`theme::dimmed`) with its saved
  value, its switch disabled (`kit::switch_disabled`) and the writable field not
  editable (`kit::input_box_disabled`), and the group's line `Applies when
  Sandbox is on.` stands under them (`security-footnote`); turning Sandbox on
  gives the rows back as saved. Where the platform has no sandbox these rows are
  not listed, and nothing is dimmed. **Permission
  mode**: the Permissions page's choose-one list again (`security-mode`),
  saved as the same default. **Guards** and **Protected places** only state
  facts (what each guard reads and what the mode in force does on its finding,
  lulu's own folders and what that mode does with a delete or a write there:
  Manual and Auto ask, Bypass refuses a delete and runs a write), as plain rows
  under a heading the search finds; nothing in them can be changed. The page
  is the session in front's: its own mode (what `⇧⇥` or the composer set, not
  only the saved default) and its project's folders, and a choice of mode here
  is that session's, saved as the default too. It is built once and kept
  while the config, the registry, the mode and the folder are as they were,
  since building it reads the disk. **Keys** is a choose-one list of where
  provider keys are kept (`security-keys`: `OS keyring` or `Environment`,
  `key_store` in the user's own config), saved without rebuilding the agent
  and saying it applies at the next start; under it an `In force now` fact while
  this run differs from the saved choice (a change not yet started, or
  `LULU_KEYRING`, which wins), then the keyring and its service as facts (the
  keyring row says `off (key_store: env; …)` where it is off by choice, not that
  the machine has none). Under `Environment` a plugin's or MCP server's declared secrets are read from lulu's own environment too (see the plugin keys under Plugins). The choice is read from the file's YAML alone, once at
  start (`boot` hands the one read of the user's config on), so a file that does
  not load as a whole keeps it, and one that cannot be read keeps keys on the
  environment, with a notice at start. `/security` and a bare `/sandbox` open the page;
  `/sandbox <on|off>` as before. Boards: `app-settings-security` (the top) and
  `app-settings-security-guards` (scrolled to its end); the top again with Sandbox
  off, `app-settings-security-sandbox-off`.
- **Capabilities** are switches, in the capability's own groups (`Core`,
  `Context`, `Tools`, `Search and web`), each with its own name and
  description; a capability that cannot be turned off says `locked`; one with
  settings has a `Settings` button that shows them under its row, a locked one
  too. io's row keeps only `bash_foreground_secs` there and says `The
  sandbox's settings are on Security.` with an **Open Security** button
  (`capability-security-open`); the sandbox's switches are on Security (below). A number a
  setting refuses (not a whole number, `0`, above its cap) is a refusal like the
  providers': the box shows the saved value again and the status line says why
  in `err`, in the SDK's words (the label, then why: `… must be between 1 and 20.`,
  `agent::settings::capability_rows::set_setting`); an empty box is not a refusal
  but a clear, back to the setting's default. **Web search**
  chooses the one web search uses among the plugins that declare a
  `web_search` alias (each with where its claim stands, from
  `agent::settings::capability_rows::web_search_members`, as the TUI lists them; choosing
  a plugin turns the other claimants off), says `Lulu has no web search of
  its own.` and the `lulu plugin add` line when no plugin does (or, while the
  config switches web search off here, that it does:
  `agent::settings::capability_rows::web_search_notice`), and holds the keys of a
  plugin's server under its row (masked, never read back). **MCP servers** is a
  list (transport, trust and how each is doing; a server that failed has its
  name in `err` and the faulty glyph (§5) after it in place of the word
  `error`, and no error text: the list stays short) and the
  server's form. Over the form's fields is a **Status** row: `Connected`,
  `Not connected`, `Not loaded` or, for a server that failed, an `Error` pill
  (`kit::problem_pill`, shared with the Defaults and Providers pages) that shows
  what the server said, whole and in the mono face, when it is pressed. Beside it is **Test**, which connects to that server alone and lists
  its tools (`McpCapability::test_server`; what is loaded stays as it is). A
  test that fails puts its error in the pill; one that passes says how many
  tools it found, and has MCP read the servers again if the list said the
  server failed. The form has the TUI's fields, notices and delete question; an HTTP server's **Bearer
  token** is a masked box (`••••••••` when set, kept as saved; typing after
  the mask or an empty box changes it) and **Bearer token from env** the name
  of a variable, which a Dock launch has no shell to set; a change is written and then
  MCP reads the servers again. What must not change under a running turn says
  `Finish or cancel the current turn before …`.
- **Editor and notifications** and **Logs and telemetry** keep the app's own
  preferences in the Lulu home's config through the config writer:
  `app.editor`, `app.notifications`, `app.sound` (a new `app:` section in
  `sdk/config`; a project's config cannot set it, the merge drops it, since
  `app.editor` names the program a path opens in). The editor
  is an application's name or its bundle's path (`open -a`), empty is the
  default text editor (`open -t`), and one that starts with `-` is refused (on
  Linux and Windows it is a command, §13 "Platforms");
  the transcript's links read it at once. Notifications and sound are saved and read by the code that posts a
  notification (§13). Under the Notifications switch a row, **macOS**, says
  what the system allows Lulu to post (`authorization::Authorization`, the one
  place that asks): *macOS allows notifications for Lulu*; *Notifications for
  Lulu are turned off in macOS* with **Open System Settings…** (the
  Notifications pane on Lulu's row, by bundle id); *macOS has not answered yet*
  with **Ask macOS** (before the first answer), and with **Ask macOS** and
  **Open System Settings…** when macOS answered with an error and no decision
  (below); and outside an app bundle (`cargo run`, the headless boards)
  *Notifications need the Lulu app: build it with just bundle*, with no button.
  With Lulu's own switch off the row says *Lulu's notifications are off* and
  the app does not ask macOS. There is no "not asked yet" state: the only call
  is `requestAuthorization`, which prompts the first time and then reports the
  answer: `granted` is Allowed; `granted` false with no error is turned off;
  `granted` false with an error is the error case. Reading the settings
  without asking (`getNotificationSettings`), or the error itself, would need
  `unsafe`, and the workspace forbids `unsafe`. The error case was seen from
  the bundle: the handler fires within 40 ms with an error and `granted` false
  while usernoted's alert panel (the prompt) comes to the front; what the
  error means is unconfirmed, which is why that row
  offers both buttons. **Only three things ask**: launch (with the switch on,
  the default, once per launch), turning the switch on, and **Ask macOS**,
  so the first real notification is never the one that asks. Opening Settings
  and the app coming to the front do not: macOS raises its prompt again each
  time it is asked while the person has not answered, which would be a prompt
  on every focus; they redraw the last answer, so a change made in System
  Settings shows after the next ask or launch. Logs and telemetry are the TUI's
  Logs tab: the switch, the level (a select under the switch), the telemetry
  fields, applied at once, and a Log files row naming the folder the daily
  files go to, with a folder icon button (`kit::icon_button`, 30 px) whose
  tooltip is `Show in Finder` (`Show in Explorer` on Windows, `Show in file
  manager` on Linux).
- **Appearance** (`views/settings/appearance.rs` and `appearance/`, the look of §4) is one page,
  and every control on it is one `AppearanceLook` put in force and saved as
  `app.appearance` (`SettingsSheet::set_look`). Its rows, in order:
  - **Colour mode**: three pictures (`kit::picture`, ids `colour-mode` 0 to 2,
    labelled System, Light and Dark), each 88 × 56 in a 6 px box on a `line`
    border inside a 2 px ring that is `text` when chosen. The drawing is the
    room in that mode, and System is the two modes' halves. A picture has no
    word under it: its label is its tooltip and its accessibility label.
  - **Theme**: a select of the presets (200 px), each item an `Aa` chip in that
    preset's own colours, then icon buttons: **Import a theme from the
    clipboard** (`Chrome::Import`), **Copy this theme** (`Chrome::Copy`) and,
    only while a colour is adjusted, **Put <preset>'s colours back**
    (`Chrome::Revert`).
  - A note (`appearance-mode-note`) says that the three boxes below are the
    mode on show's, and that the other mode keeps its own.
  - **Accent**: a select of the preset's accents and `Custom` (130 px), which
    gives the box the keyboard (and leaving it unchanged puts the select back), then the colour pill.
  - **Background** and **Foreground**: a colour pill each.
  - **Font**: a searchable select (220 px, `Find a font`) of Inter, System and
    the installed families.
  - **Font size**: the row's words are `How large the window's text is. 14 is
    the default.` Then a select (160 px, `appearance-size-select`) of `Default
    · 14 px`, then `13 px` to `17 px`, one item for each size of
    `TextSize::RANGE`; the open list ticks the current item. While the size is
    14 the closed select shows `Default · 14 px`, otherwise the size (`16
    px`). Choosing a size saves it and puts it in force at once, and says
    nothing in the status line. `Default · 14 px` and `14 px` both give the
    default; `14 px` chosen at the default changes nothing and the select
    shows `Default · 14 px` again. The select follows `⌘=`, `⌘−` and `⌘0`
    (§10 and the View menu) at every draw, as the other selects follow their
    setting, so it never keeps a place the size has left. The size is saved as
    `app.appearance.font_size`: unset is 14 and writes nothing. The field is
    a whole number from zero, so a word, a negative number and a number with
    a fraction (`-1`, `15.5`) fail the config read. A whole number outside 13
    to 17 is drawn at the nearest bound and logged, and the file keeps it as
    it is until the next time Settings › Appearance saves, which writes the
    bound (a save of another setting writes the file's value back as it was); 14 written
    in the file is the default and is left out on that save. The size is not
    in the `lulu-theme-v1:` line, so a copied theme and an imported one keep
    the size in force.

  `kit::hex_field` is one pill, 124 px wide and as tall as a control, with round
  ends, `surface` and a 1 px `line` border that is `hint` while its box has the
  keyboard. Its left end is a 22 px button holding a 14 px round dot of the colour
  in force, so a stepped colour is seen as drawn; a press on the button opens the
  colour picker below the pill. The box is borderless and holds `#rrggbb`. A box
  shows what was given or the preset's own colour; an empty box clears it. Leaving
  a box saves it (`save_colour` parses the text and `take_colour` puts it in
  force and saves it, the same path the picker's pick takes): a colour the mode
  cannot serve, or that is not `#rrggbb`, is refused on the status line in `err`,
  and the box shows the saved colour again. A colour that was stepped is seen in its pill's dot,
  which holds the colour drawn; the row's words are unchanged. The status line says `Theme: <preset>.`,
  `Accent: <name>.`, `Accent saved for dark mode.`, `Accent is <preset>'s again
  in dark mode.` (a box cleared), `Your colour adjustments were cleared.`,
  `Font: <font>.`, `Theme copied.`, `Theme imported: <preset>.` (with `Its
  font, <name>, is not installed here, so the font stays.` when the line names
  a font that is not installed) and `<preset>'s colours are back.` for Reset.

  **The colour picker** (`views/settings/picker.rs` and `picker/`, which names no colour; the
  colour model and the paints are in `theme/colour_model.rs`) is the popover that a press
  on a colour's dot opens. It hangs under the pill, its top right corner 4 px under
  the pill's bottom right one, and is 240 px wide and 194 px tall: `surface`, a 1 px
  `hint` border, 10 px radius, 12 px padding and the popovers' shadow. Where the
  window has no room under the pill for its height and the 4 px (Foreground, at the
  smallest window, 680 × 640), it hangs over the pill instead, its bottom right
  corner 4 px over the pill's top right one; where there is room in neither, on the
  side with more. The side is chosen from the pill and the window, never by the
  panel flipping at the same corner, so it does not cover the pill. It has two
  surfaces, one above the other, 12 px apart. The square is 216 × 144 px with 6 px corners:
  saturation runs left to right and brightness bottom to top. Its handle is a 14 px
  round ring, 2 px wide in white or black (whichever shows more on the colour),
  filled with the colour. The hue strip is 216 × 12 px with round ends; its handle
  is 16 px and round, filled with the pure hue and ringed the same way. The handle
  of the surface that has the keyboard is 2 px larger. A press lands on a surface
  up to 8 px beyond its edges, and towards the other surface only half way across
  the 12 px between them, so a press is the nearer surface's. The square and the
  strip are sliders to a screen reader, with their values (`Saturation 70%,
  brightness 20%`, `224°`). The panel has no text. It opens on the colour given,
  not the one drawn, with its handles on that colour, and saves nothing. The dot
  again closes it, another colour's dot moves it there (the pick in force in the
  picker it leaves is saved first), and a press outside closes it. A press on a
  dot is that dot's, and a press in the box of the colour the picker is open on is
  the box's: the picker stays open and the box has the keyboard. The panel covers
  the rows next to it (below it, or above it where it hangs over the pill), so a
  dot under it cannot be pressed until the picker is closed.

  A press on a surface jumps the colour to that place, and a drag follows the
  pointer, outside the surface too, until the button is let go. Each change is put
  in force in every window at once, unsaved, and the colour is saved when the drag
  ends (`Accent saved for dark mode.`). Arrows move the colour: left and right change
  its saturation on the square (a hundredth of the square's width) or its hue on the
  strip (a degree), and up and down its brightness on the square; `shift` makes each
  step ten times as large. `tab` goes between the two surfaces. A held key puts each
  step in force, and the colour is saved when the key goes up. `enter` and `esc`
  close the picker, keeping the colour (`esc` before the sheet does, §6). Closing
  the picker, or the sheet, saves a colour that is in force and not saved yet. While
  it is open the handles follow a colour typed in the box, once it is taken (`enter`
  or leaving the box). A change of mode, a scroll
  of the page or leaving the section closes it.

  A background is clamped. Its handle stops at the nearest colour its mode serves,
  by the rule that typing a background is held to (§4): dark moves it straight down
  in brightness; light moves it up while the top edge serves, and otherwise left
  along the top edge towards white. During a drag the place the pointer asked for is
  remembered, so a hue that serves it again brings the colour back, while the
  handles show the colour that is in force, the nearest one the mode serves; when
  the drag ends, the colour is the one shown and the remembered place is that
  colour's. The first time a press or a key press reaches a refused place, the
  status line says why in the words typing gets, and it does not say it again on
  every move. Those words show while the button is down, and give way to
  `Background saved for dark mode.` when it is let go.

  The search index (`views/settings/index.rs`, its fixed rows in
  `index/statics.rs`) names these rows under
  Appearance: **Theme** (`A preset, its colours and the font`), **Colour mode**,
  **Accent**, **Background** and **Foreground** (each also found by its key,
  `a.accent`, `a.background`, `a.foreground`, so a typed key finds its box) and
  **Font** and **Font size**, all under the **Visual style** heading.
- **The sheet**: Settings is a sheet over the window, not a window of its
  own (below, §9.12): one at a time (opening it again shows the section asked
  for, and asking for Help replaces it, and whatever else is up closes first);
  `⌘,`, the menu item, the corner's
  Settings button, the palette's Settings rows (`Section › Row`, from
  `nav_sections::NavSection`) and the nine commands open it (`/settings` on the
  section last shown, Providers at first, kept for the run only); the model
  popover's `Providers…` link and the row of a provider that lists no model
  open Providers on that provider. It keeps no size, and an `app-state.json` an
  earlier build wrote with one still loads. `⌘W`, the `×` and a press on the
  scrim close it, and `esc` does too, after what is open in it: a list, a
  delete question, a field in hand (§6).
- **Departures from the TUI that stay the window's**: a text field saves on
  leaving, not on `enter` alone; two edits cannot overlap a key write (`Still
  waiting for API key save; nothing was changed.`); there is no `Still waiting
  for config reload`: each save sends its own reload, in order.

### The question card, the problem buttons and the cards

The question card, the buttons after a problem, the shell card and the aside
card, and how they are built:

- **The SDK holds what they are; the window holds how they look.** The
  question (`agent::question`: the choices, `ApprovalChoice::SAFE`, the title, the
  mode's reason, the preview, what a deny settles), the `!cmd` runs
  (`agent::shell`: finished, saved, skipped, the parts that go with a
  message, the card's tail), the aside (`agent::commands::aside::Asides`), the order of
  `esc` and of `enter` on an empty composer (`agent::ladder`) and the buttons
  after a problem (`agent::present::TurnProblem::ways`) are the SDK's, and the
  terminal calls the same code with its goldens unchanged. The window adds
  the buttons, the keys and who has the keyboard (`views/transcript/cards*`).
- **A revert's question has two choices.** The pane's revert (and any revert
  the agent asks) is a call named `revert` that no session rule covers
  (`SessionRule::for_call`), so the card offers Allow once (`y`) and Deny (`n`)
  and no `Allow … for this session` (`a`): each revert puts back a different
  file, and allowing one must not allow the next. The pane says what the
  revert will discard before it asks (§14), so the card is the second look.
- **The question card has the keyboard while it is up and nothing is open
  over it**: `y`, `a`, `n`, `↑↓`, `enter`, and `esc` is the safe choice, a
  deny, which stops the turn. The palette and a tray popover are open
  surfaces: while one is, the card does not take the keyboard from it and
  reads no key but `esc`, so a letter typed into a filter never answers (a
  question that arrives while one is open waits behind it), and `esc` closes
  the surface before it answers (rung 2 before rung 3). Whatever closes a
  surface hands the keyboard to the text, and the next frame gives it to the
  card, so the question is never left with keys that do nothing. The answer
  goes to the agent as the permission capability's own op
  (`AgentOp::answer_approval`); a deny settles the step through the reducer at
  once (`Prompt::settle`, the one place, which the TUI calls too), so it reads
  `└ Denied by you` before the call's own end can arrive. (A call lulu itself
  held back, `agent::Held`, is no failure and no denial: its step row reads
  `held by lulu` with the notice glyph in `muted`, not the circled cross, and
  the row under it is lulu's one line for the guard; the Trace card has no
  edge for it, shows the notice glyph at its right end, and its caption's
  `Why` fact gives the same line.) The composer is
  disabled with `Answer the question above to continue`, and the grey send
  button does nothing. The meter's card and the pane are open surfaces too: the
  pane is the TUI's detail view, so it gives way when the agent's question
  arrives (as the terminal closes its detail view), and `esc` closes the pane, then
  the palette, the meter's card or a popover, before it answers (rungs 1 and 2).
  A question the pane's own run raises (a revert, a commit) shows on the same
  card with the pane's call id; a deny there sends the stop and settles nothing
  of a turn, since none runs, and the pane's own run ends it.
- **The live line gives way to the card**: the step
  the question is about says `waiting on you` in `warn` where its ring would
  turn, and the card is the one place for the eye. The preview is the diff
  through the transcript's block (folded as it folds, `… N more lines` opens
  the rest), `$ command` with `in <dir>`, or one line. `why am I asked?`
  opens the mode's reason as a sentence and says where to change the mode,
  and under it, for a command, how the shell guard read the line
  (`Prompt::reading_rows`, in the command's face and `hint`): each program
  with what it was read as, its arguments and where each lands, and what it
  found.
  A question in another session is the sidebar's `waiting on you` marker and a
  notification (§13): the card is the front session's.
- **Problem buttons are on the latest problem only**, while nothing runs: the
  first button is primary (`Resume`, `Try again`, else `Start over`), and
  `enter` on an empty composer is the first button where the TUI has an
  `enter` for it (resume, try again): a second stall has none, here or there.
  `Resume` sends the message `continue`, `Start over` and `Try again` are
  `/retry` (the notice `Running the last question again from scratch.`, a turn
  nobody asked for), `Try another model…`, `Change provider…` and `Cap the
  context window…` open the Model popover, `Compact the conversation` is
  `/compact` through the command dispatcher, like the menu and the palette (the notice is the reducer's `Compacted`). The States screen shows two problems
  with buttons; an older problem has been answered by what came after it, so
  the app draws the buttons on the last one only.
- **`!cmd`** runs at once with no approval, in a turn or between turns. It runs
  in the folder of the session it was typed in (`SessionView::folder`, where the
  session's `bash` starts). A window has one folder for each project, so the
  same `!pwd` prints two folders, and never the one the app was started in,
  which is `/` when the Finder starts it. A session whose folder is gone ends
  the run as a failed step that says so and runs nothing. The run is its own
  process group, killed whole at the 2-minute timeout, what the shell started
  with it. Its
  card sits above the queue with the run's row, its size and `open in the
  pane` (a link to the pane once the run's row is in the conversation), the tail of the output (the
  last rows after `… N more lines`), Save into the conversation (primary) and
  Skip. `enter` on an empty composer saves, `esc` skips (rung 3), sending or
  queueing a message with the card up saves it. A saved run goes with the next
  message as a text part of its own after the words, exactly as the TUI sends
  it (the test compares the parts), cut to the window's tool-output budget; a
  run that ended during a turn waits in the card and is printed after the
  turn's rows. A run still going stops with the conversation or the window,
  or with Stop: the send button is the square Stop while a command runs (a
  click then stops it instead of sending, `enter` still sends), and
  `esc` and Stop do the same as the TUI's `esc` (tui.md §6.2, §9.18,
  `agent::commands::shell::Runs::stop`): a command going stops before the turn does, so
  with both running the first Stop (or `esc`) stops the command and the next
  stops the turn. The run is dropped, which kills the shell and what it
  started, and ends as the stopped step, printed like any run (during a turn,
  after the turn's rows) with no card, since it kept no output.
  Before the first turn a run, a notice or a kept aside belongs to a turn of
  its own that nobody asked for.
- **`/aside question`** opens its card at once and asks a side agent
  (`agent::commands::aside::ask`, the sanitizer on its answer); the card shows the
  question as typed, `Thinking`, the answer as prose or the reason, and Keep in
  the conversation (only once there is an answer) / Dismiss. `enter` on an
  empty composer keeps, `esc` dismisses (after the shell card), a newer
  question replaces it and an answer to a gone card is dropped. The composer
  keeps the keyboard throughout. `/retry` is built with the buttons and says it
  waits while a turn runs.
