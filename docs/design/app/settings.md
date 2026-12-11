# Commands, Settings and Help

Part of [the app design](../app.md).

## 10. Commands, Settings and Help

tui.md §10's enum is the app's: one list in `sdk/agent`; the palette and
the menu bar read it; the app advertises what the TUI advertises.

Two of the window's own acts have no command and no key: **Create project**
(`Act::CreateProject`: the File menu under Open project…, the palette's `Sessions › Create project`) and **Edit project**
(`Act::EditProject`: the palette's `Sessions › Edit project`, for the
project in front; a header's Edit project… asks for its own). Both open
the dialog of §9.20. `/project` is the same dialog from the composer and the palette
(`Builtin::Project`, scope `TuiAndApp`: the terminal shows and edits the record
with it, [tui.md](../tui.md) §10, and ACP does not list it); it is Edit project for a folder
with a record and Create project for one with none. Typed with words after it
(`/project add <path>`), it says `In the app, /project opens the project dialog; add and remove folders there.`
and opens the dialog. A worktree's dialog is its owning primary's. A skill or plugin command named `project` is hidden, as in the terminal, and said so once at the start.

`/model`, `/mode`, `/effort`, `/thinking`, `/profile` and `/context` open
the tray's popovers. `/settings`, `/provider`, `/capabilities`, `/mcp`,
`/websearch`, `/logger`, `/telemetry`, `/skills`, `/security` and `/sandbox` open the **Settings
sheet** on their section (`/websearch <name>` chooses that one instead, saved
as the default, through `agent::capability_rows::web_search_ask`, the terminal's
and the editor's flow): a sheet over the window (`⌘,`, §9.12), sections on the left in four groups, each with its icon (§5) (Model: Providers, Defaults,
Effort and thinking, Context; Agent: Permissions, Security, Profiles, Capabilities, Skills;
Integrations: MCP servers, Web search; App: Editor and
notifications, Appearance, Logs and telemetry), the section's content on
the right. Providers is a list and a form: each field saves as you leave
it, the key goes to the OS keyring and never to the file, Test connection
answers on its own line, Delete asks.

**Search.** A field heads the section list, `Search` in `hint` with the search
icon in `hint`, the palette's filter at 13 px (`sheet::search_field`, one for
both sheets), and it has the keyboard when the sheet opens, so a letter typed
searches at once, as in Help. No page field has the keyboard on open, a
provider's form from a link included (it is shown, not entered), so nothing is
taken from a form, and choosing a section (a click, or a row found that has no text box of
its own) hands the keyboard to the field. In Settings it matches an index of every row the pages draw
(`views/settings/index.rs`): each switch row, each text field and each
choose-one list by its heading, with its section, its name (the label the page
shows), its description or note where it has one, and the id the page gives
it. The rows a page always draws are one table (`index::statics`) beside the
pages; the rows that depend on the config are added from its data when the
sheet searches: each provider and each MCP server by name, each capability by
name and description, each Web search member, and the settings of a capability
(open under its row), named for
their label with the capability for description and given the setting's own id.
**A result is listed only if the sheet can land on it now, and landing puts the
sheet in a state that draws it.** A row only some providers, servers or models
draw is tied to that kind (`index::Needs`): Strict tool calls to a provider that
speaks the OpenAI protocol; an MCP server's Command, Args, Env and Env from to a
stdio server, URL, Bearer token, Bearer token from env, Headers and Headers from
to an HTTP one (their ids are shared, so the kind decides which form is open),
and the other form fields to any server; the Effort page's Thinking and
Effort rows to a default model that has them; the Context page's three limits to a model (the session in front's, or the
config's default) and its Compact the conversation row to a session in front
(`index::Needs`, `index::Front`). Landing opens one of that kind (the
open one if it is, else the first in the config), and a config with none of that
kind does not list the row. Landing never replaces a new provider's unsaved draft
(Add provider): while one is up the search lists no provider's own row, a form
row lands in the draft where the draft draws it (Strict tool calls only for an
OpenAI-protocol draft), and a row it does not draw is not listed
(`index::over_draft`). A page's rows and the table are kept in step by a
test (`the_index_and_the_pages_agree`): it draws every page, each form and each
capability's settings, and fails on anything drawn that a search can go to (a
row or field, a heading, a list of choices) that the table does not name, with a
short list of exceptions it states, on a table row no page draws, and on a row
with a text box whose box is not drawn. Matching is the palette's
(`agent::commands::fuzzy`: starts with, holds, letters apart, and a word of the
description; `palette::find_settings` is `palette::matching` over the index)
over the section, the name and the description; the sheet holds none of the
values the palette shows at the right of a row (`none` for an empty effort is
not a row's name), so it matches words only. While the field holds text the
section list gives way to the rows found, best first and grouped under their
section's name, the typed letters in `accent` medium; the first row is the one
`enter` opens, `↑ ↓` move over them (the field's own `↑ ↓` have no use on one
line) and the list scrolls to the marked row as it moves, as the `@` list's
does (§9.14), and a click opens a row too. Opening a row shows its section and
clears the field, and then goes the rest of the way: a provider or a server
opens its form; a row of a page (the index's id) is marked (a 2 px `accent` bar
at its left and no fill, so a switch's off track stays readable, the words kept
where they were) and the page scrolls the least it takes to show it
(`kit::Aim`: the element reports where it was laid out, and the next frame
moves the page's `ScrollHandle`; a row taller than the page shows its top);
a text box (Name, API key, Editor, Endpoint, an MCP server's Command and so
on) takes the keyboard, a switch, a field with no box and a list cannot, so
they are marked and in view, a list by its heading or, with none, its first
choice, which is scrolled to and not marked. The mark stays until something
is pressed or another section shows. A server's fields are in its form, so
a server of the field's transport opens (above). With no match the list says `No setting
matches`, and `enter` opens nothing. The field is not one of the page's: it
saves nothing, and the sheet's `esc` ladder starts with it (clear the field,
then an open list or question, then a field being edited, then the sheet). Everything the TUI's sheets say
(tui.md §9.12, the key and address rules included) holds; only the shape
changes. The tray's popovers save as they choose, as the sheet does.

`/keys` and `/help` open the **Help sheet**: Keys (every binding by
context, the key first on each row), Commands (every slash
command with key, alias and description), What each tool does
(each tool's label and description, read from the started agent's tools:
`Catalog`), About (the app icon, 72 px: the tile rounded as the icon's is, with the mark in it, §4; then the version, the tagline `agent::present::TAGLINE`, and at the foot a licence line, `MIT OR Apache-2.0 · Third-party notices`, which opens `THIRD-PARTY-NOTICES-lulu-app.md` in the repository, on `main`, in the browser).
One sheet at a time: opening it again shows the section asked for, and
asking for Settings replaces it. Its search field heads the section list and
has the keyboard whichever section is on show (About too), so letters narrow
the lists at once; it takes `esc` (clear the search, then close). The one field
narrows Keys, Commands and What each tool does together, by the words of a
row (`help::keeps`: every word of the query somewhere in the row, without
case), and with text in it the list is what the three kept, each under its
section's heading and only if it kept a row, so `⌘O` finds its binding and
`/settings` its command from the same field (the Keys rows still under their
context); with none, `No key, command or tool matches`. About is not
searched: a search leaves it for the rows found and `esc` brings it back. The
lists no longer have a filter of their own, and a section chosen starts
unsearched. Every key and every command is
built, so Keys marks no row and the sheet has no "not available" notice
for a command, and a command with no arm in
`Workspace::run_builtin` does not compile. The Help menu, the
corner's Help button and `?` on an empty composer open it too (`?` is typed
anywhere else). The list scrolls; the first design's `… 9 more` is that scroll. A skill runs
from the palette's Skills group or as `/name`.

`/status`, `/skills`, `/clear`, `/copy`, `/title` and `/archive` do what the terminal does with
them, reached through the SDK and the one dispatcher
(`Workspace::run_builtin`, `views/sheets.rs`), from the composer and the
palette:

- **`/title <words>`** names the session the sidebar lists (#517): the
  words and the notice are `agent::title::set`'s, as the TUI's and an editor's
  (`Session titled: <name>`); with nothing saved yet it says to send a message
  first. The sidebar's Rename is the same call.
- **`/archive`** puts the session away as the terminal's does
  (`agent::sessions::archive_current`: `Archived <title>`, or why not, in the
  SDK's words; with nothing saved yet it says to send a message first, and while
  a turn runs or waits it refuses, `Session <id> is in use…`) and clears the
  view as `/clear` does, the saved session kept and marked. Opening an archived
  session, from the sidebar or its search, takes it out of the archive and the
  tray says `Restored <title>` (the agent's load does it,
  `AgentOp::LoadSession`).
- **`/status`** opens a read-only popover (§9.12, "read only") of `agent::status_report`'s rows, the groups of the terminal's
  sheet in its order (Project, Model, Limits, OpenAI, Capabilities, Checks,
  then Warnings), each fact a labelled row: `changed files` is among the
  capabilities', counted from the io capability's record alone
  ([frontends.md](../frontends.md)). The agent is asked (`AgentOp::StatusSnapshot`)
  and the popover says `reading the status…` until it answers; it opens on the
  first warning. A fact's value wraps, so it is read whole; the line under the
  list is `report.note()` (`No warnings: …` or `Warnings: …`). Facts are rows the
  cursor stops on, and `enter` does nothing.
- **`/skills [text]`** and the palette's row open the Settings sheet on
  **Skills** (below, "The Settings sheet"); `text` is the sheet's search, so
  `/skills reload` lands on Reload. The forms `new <name> [--project]`,
  `remove <name>`, `trust`, `untrust`, `on` and `off <name>`, and `folder add`,
  `remove`, `on` and `off <path>`, are carried out on the page as the terminal
  carries them out, in the skills capability's words (`capability_skills::ops`);
  `remove <name>` asks on the skill's row, and `folder remove` asks nothing. The
  first design's Skills popover is gone: a skill is managed where the other
  settings are.
- **`/plugins [text | form]`** opens Settings on Plugins, its search holding
  `text`, or carries out a form of
  `capability_plugins::ops` (`reload`, `on`, `off`, `trust`, `untrust`,
  `remove <name>`) on the page, as the terminal carries it out: the change is
  saved as the default and every running agent rebuilt from it, so the
  plugin's hooks, skills and servers follow in one step; `remove` asks on the
  plugin's row.
- **Settings › Plugins** (the Agent group, after Skills) lists the plugins the
  session in front finds and the ones the registry offers. The header has the
  title, **Refresh** (it looks in the plugin folders again, as `/plugins
  reload` does, and asks the registry for its index again) and **Add plugin**,
  a split button. Its face opens the Add panel at the top of the page: one
  text box (a name from the registry, a folder or a git address), **Global** or
  **Project** (Project only when the session has a project), **Install**
  (it reads `Installing…` while it runs) and the install's report, the lines of
  `AddReport` (in `err` when the check failed or nothing was installed). Its
  chevron opens a menu: **New plugin…** (a name box, then
  `install::new_plugin`; the new plugin's row opens, with its folder: no file
  manager is started unasked) and **Open plugins folder**. The
  menu hangs from the split button's bottom right corner, right edges aligned;
  a click outside it, the chevron again or `esc` closes it. Under **Project** and **Global** (each only when it has a plugin;
  with none the page says `No plugins yet. Install one from the registry
  below, or with Add plugin.`) each plugin is a row two lines of text high
  (54 px): a 32 px tile with
  two letters, the first of each of the name's first two parts (`lulu-brave`
  is `LB`, so the plugins of one family do not all wear its letter), tinted by
  a stable hash of the name over eight theme tokens (`Tokens::tint`); the name
  with the one state the switch cannot say beside it (`Entry::pill`, the most
  pressing first: `Check failed`, `Asks before it loads`, `Needs key`, and
  `Shadowed` or `Not supported` for a plugin with no switch; a plugin that
  asks says that before its key, which is of no use until it loads); its
  description on one line, ending in an ellipsis; and its switch. Each fact is
  said once: the switch says on and off (being off is never a pill, and the
  name of a plugin that is off is in `muted`), and a missing key is the pill,
  never words after the description, where they would be the first cut. The pointer lights the whole
  row, and a click opens it in place as one card (`surface`, a `line` border;
  a closed row keeps the border's room, so its tile and name stay put; every
  row stands 8 px off the next, opened or closed, so two opened cards are as
  far apart as two closed rows). An opened plugin lulu may remove has **Uninstall** (the trash
  icon and the word, a plain button) beside its switch: the click is the
  answer, so it removes the plugin at once. The card is
  a grid of lines, each a 72 px label in `hint` and its value beside it,
  starting under the plugin's name, and only the lines the plugin has:
  **State** (a plugin with no switch: why, in full, `Not supported: …` or
  `Shadowed by a global plugin of the same name`, since its row's one line
  cuts a long reason); **Trust** (a project plugin: `Asks before it loads` or `Loads without
  asking`, with **Trust** or **Untrust** at the right); **Key** (one per key
  its servers are owed, below); **Hooks** (one muted line per hook: matcher,
  timeout or `async`, the last check; a failed check and a refused entry in
  `err`); **Runs** (one per server it bundles: its name, the pill `egress
  proxy` when lulu guards it, its command line in the code face on `sunk`,
  read-only, with `${PLUGIN_DATA}` for its data folder, and under it why it
  runs outside the OS sandbox when it does); **Contains** (its skills and
  servers by count, with what would load them said once when the agent reads
  none, `1 skill · 1 server · loads when switched on`, or `not loaded` when no
  switch of the plugin's would, as with the plugins capability off, then one
  muted line for
  each thing the loader found about them, `type invalid: MCP is off: …`); and
  **Folder** (the plugin's own folder in the code face). A typed `/plugins
  remove` asks on the row, and the answer that removes is the red one
  (**Remove** or **Keep**), so red on this page means something is wrong. Under **From the registry**, with the registry's name
  (`camiloazula/lulu-coding-agents-plugins`) at the right of its title, are the
  registry's plugins that are installed in neither scope: a tile, the name
  with its latest version, the description and **Install** (global, from the
  index the page holds; the row then moves up into Installed). The index is
  fetched off the UI thread (a `git clone` through the person's own
  credentials: seconds, and it may fail) and kept for the page's life; while
  it loads the section says `Looking in the registry…`, and when it fails one
  quiet line says why and that Refresh tries again. An install runs on the
  bridge and reloads the plugins and the agent when it ends. The rows are
  `capability_plugins::sheet::entries`, the registry's are
  `sheet::available`, and the installs are `install::add`; the page maps
  nothing itself. The app sets `RegistryFeed::Network` when it starts, and a
  test sets `RegistryFeed::fixed`, so no test reads the network. It follows
  the settings pages' scale (`Slot`, `Type`, `space`) and its sentence-case
  headings. A crowded list keeps each plugin's lines apart
  (`a_crowded_plugins_page_keeps_its_lines_apart`), and the boards
  `app-plugins` (three project plugins in three states, a global one,
  `redact-paths` opened, and the registry's rows) and `app-plugins-empty` (no
  plugin, the registry's rows) show it in both themes. A plugin whose server is owed a key (`agent::server_keys`) shows it in its opened row, on a **Key** line: a masked box that names the key while it is empty, under it the key's state in a word (`KeyRow::state_words`: `Set`, `Missing`, `Optional: none set`) and the address to get it at, in `err` when the server cannot be called without it or the keyring cannot be read, and **Forget** beside a kept key. Where the keyring is off by choice (`key_store: env`) the Key line is one read-only line instead, `KeyRow::state_words` (`From $BRAVE_API_KEY · set`, `From $BRAVE_API_KEY · not set — export it before starting lulu`, in `err` while the server cannot be called without it), with the address to get it at under it, and no box, no eye and no Forget: the variable is the key's own name (for a server the user configured), or the one `capabilities.mcp.configurations.secret_env` maps it to in the user's own config, and a server reads it once, when it starts. A **plugin's** key is read from no variable until the user allows it: the line says `Not read until you allow it: Use $BRAVE_API_KEY` and the button of that name beside it (`KeyRow::use_label`) writes the mapping to the user's own config and rebuilds the agent; once allowed the button reads `Stop using $BRAVE_API_KEY` and takes it back. The plugin's opened row also has an **Asks for** line (`ServerSecrets::asks_for`: `lulu-exa/local: EXA_API_KEY (Exa API key)`) naming the variables its servers declare, before anything reads one. The flow is checked by `a_plugins_key_under_env_waits_for_use` (no board). A missing one is the row's `Needs key` pill (`warn`; quiet while the plugin is off, since it calls nothing, and behind `Asks before it loads` for a plugin not yet trusted). The board `app-plugins-keys` has one plugin with a key set and one without. The same boxes are on the MCP servers page (a plugin's server is listed after the configured ones, by the name the model is shown and `/status` prints, `agent::mcp_config::server_name`: the name MCP gave a server that is loaded, else a plugin's main server by the plugin's name, another by `plugin/server`, the main server by `plugin/plugin` when a configured server that MCP runs has the plugin's name; the row and its accessible label say the name, while what the row opens and the keys it holds stay the server's id; its form its keys) and under a plugin on Web search, each under a label that names the key, so the empty box says what to do with it (`Paste the key`, `Paste a new key`). The words `/status` and the terminal print (`key missing: <label>`) are for where nothing names the key beside them. `Chrome::Refresh`
  (Lucide's `refresh-cw`) is the Refresh button's icon; the plus is
  `Chrome::Add`'s and the chevron `Glyph::Unfolded`'s.
- **`/clear`** sends `AgentOp::NewSession`, as the terminal does (it stops a
  running turn and answers with `SessionCleared`), and clears the view at
  once: the transcript, the cards, the queue and the pane go, and the session
  has no id until its next message reserves one (the saved session stays as
  it was, and the next one starts its own record of the files its tools
  change). Until the agent answers, the old turn's events are dropped and
  nothing is sent (a message written meanwhile is queued), so a message queued
  behind the turn can never run under the old id. The tray says `Conversation cleared.`. While a turn
  runs it asks first, in a popover ("asks first") whose focused row is `Keep
  the conversation`; `Clear the conversation` stops the turn. When the agent
  has stopped, the view is cleared all the same and the tray says `The local
  view was cleared, but the agent is unavailable.`.
- **`/copy`** puts the last answer on the clipboard, scrubbed of what a
  terminal would obey (`sanitize_text`), and the tray says `Copied last
  response to clipboard (N chars).`, or `Nothing to copy yet.`. `/copy N`
  copies the answer N from the end (`Transcript::answer_back`: `/copy 2` is the
  one before the last; a turn counts only when it has an answer, so one of
  steps alone, or one that stopped short, whose last words were narration, is
  passed over by `/copy` and `/copy N` alike), `Copied response 2 from the end
  to clipboard (N chars).`; the decision and its words are the SDK's
  (`commands::plan::copy`), so the TUI reads them the same. It is the
  keyboard's way to what the copy controls of §15 copy under the pointer.
