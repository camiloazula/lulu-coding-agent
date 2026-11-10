# Proposal: a resizable sidebar, corner buttons, Skills in Settings

Status: proposal, 2026-11-02. Nothing here is built. Accepted, it amends
[app.md](app.md) §7, §9 ("The Settings sheet"), §10 and §12, and the
sidebar's and the strip's module docs.

Three changes to the window's chrome, asked for after the Claude app's
layout was put beside Lulu's, and one to the SDK that the third needs to
be worth its page:

1. The sidebar's width is dragged, as the review pane's is.
2. The sidebar's foot (Open workspace, Settings, Skills, Help) goes, and
   the window's top-right corner holds what it held, as icons.
3. Skills is a section of the Settings sheet, where a skill is managed, and
   not a popover of its own.
4. Lulu gets skill folders of its own, `~/.lulu/skills` and the workspace's
   `.lulu/skills`, read under every profile, and the one place a skill is
   created and removed from inside lulu, in the TUI and the app alike.

## 1. The sidebar is dragged

Today the sidebar is 260 px (`sidebar::WIDTH`) and the review pane is 480 px
until its left edge is dragged, 320 to 760 px, and the window keeps the
pane's width (`app-state.json`). The sidebar gets the same treatment, with
the same code shape, so the two edges feel the same under the hand.

- **The edge.** The sidebar's right edge is a grab zone 6 px wide over the
  `line` rule that already separates it from the strip and the centre column
  (the pane's edge is the same zone, `pane::render`'s). The cursor is the
  column resize cursor over it, and nothing else is drawn: the rule stays
  `line` while it is dragged, as the pane's does.
- **The range.** 200 to 420 px, 260 by default (`sidebar::WIDTH_RANGE`,
  `sidebar::WIDTH` stays the default). Under 200 px the rows' titles lose
  their words and the row's one right-end slot; above 420 px the sidebar
  starts to compete with the transcript. The room rule is the pane's turned
  round: the sidebar may be as wide as the window less the pane (when it is
  open) less the 360 px the transcript is never without
  (`pane::TRANSCRIPT_LEAST`), so the two drags share one constant and neither
  can push the transcript out. Dragging the sidebar never moves the pane,
  and dragging the pane never moves the sidebar: the transcript gives. A pane
  opened later beside a sidebar widened while it was closed (or in another
  session) gives way instead: it is drawn as wide as leaves the transcript
  its 360 px, and keeps the width it was dragged to for a wider window.
- **A double click** on the edge puts the width back to 260 px, or as near
  it as the room allows. The pane's edge gets the same (back to 480 px): one
  rule for both edges. Hiding the sidebar (`⌘B`) or the rail taking its place
  mid-drag ends the drag.
- **Kept.** `sidebar_width` joins `pane_width` in `app-state.json`
  (`WindowState`), checked the same way on load (`usable`: a width that is
  not finite or not above 0 is dropped and the default is drawn; one out of
  200 to 420 px is brought into it), so a file an earlier build wrote still
  loads.
- **What reads the width** already reads it from one place:
  `Shell::sidebar_width` tells the session in front's `Workspace::set_sidebar_width`
  (the composer's measure, the pane's room, the overlays' centring), so no
  other code learns about the drag. The rail (under 1180 px, `COMPACT_BELOW`)
  is 72 px and is not dragged: the window-width rule stays as it is, and the
  kept width is what the sidebar comes back at when the window widens.
- **Not done.** No snap to hidden when dragged under 200 px (the Claude app
  does this): `⌘B` and the toggle hide the sidebar, and a drag that
  accidentally hides it is a surprise the toggle does not have. The drag
  stops at 200 px.

## 2. The foot becomes the window's corner

Today the foot of the sidebar (`sidebar::nav`, §7) is four rows: Open
workspace… `⌘O`, Settings `⌘,`, Skills, Help, under a `line` rule, about
130 px of every window that the session list does not get. The strip over
the centre column already ends in the window's corner with the review
pane's toggle (24 px, `hint`, `raised` under the pointer, a tooltip that
names the key: `sidebar::panel_toggle`), after the changes pill.

The foot goes, and the corner holds its rows as the same 24 px buttons,
left to right:

| Button | Icon (§5, `Chrome`) | Tooltip | Opens |
|---|---|---|---|
| Open workspace | a folder with a plus (`Chrome::OpenWorkspace`, new) | `Open workspace  ⌘O` | the folder chooser (`Act::OpenWorkspace`) |
| Settings | a gear (`Chrome::Settings`, new; the Settings sheet has no icon of its own today) | `Settings  ⌘,` | the Settings sheet on its last section |
| Help | a circled `?` (`Chrome::Help`, new) | `Help  ?` | the Help sheet on Keys |
| Review pane | as today (`Chrome::PaneToggle`) | `Show review pane  ⇧⌘O` | the pane |

- **Order.** The pane's toggle stays last, at the very edge, because it
  toggles the thing to its right; the three new buttons sit before it,
  after the changes pill, with a 12 px gap between the pill and the group
  and 4 px between buttons (the group reads as one thing, the pill as
  another). The strip's left half is unchanged: title, folder, branch.
- **Always there.** The strip is drawn whether or not the sidebar is, so the
  three buttons are in the corner in every state the window has: sidebar
  shown, hidden (`⌘B`) or a rail (under 1180 px). The rail never had the
  foot, so narrow windows gain nothing and lose nothing. A window of one
  session with no shell draws the strip too, so it gets them as well.
- **What the foot's removal gives back.** 130 px of list in every window:
  four to five more session rows before `▸ N more`.
- **Skills is not in the corner.** It is in Settings (§3). The foot's Skills
  row was the only place in the window that opened the Skills popover by
  name apart from `/skills` and the palette; both keep working and land in
  Settings.
- **Not a toolbar.** §12 says "No toolbar, no icons where a glyph has a
  meaning". The corner is where the window already keeps its two toggles
  (the sidebar's, the pane's) as icons with tooltips and keys, and the three
  buttons are the same component with the same rules: `hint`, no label, a
  tooltip that names the key, nothing that needs reading. The departure is
  from the foot's words to icons for Open workspace, Settings and Help; they
  are the three things every desktop app keeps under the same three icons,
  and the menu bar (File › Open workspace, Lulu › Settings…, Help) and the
  palette keep their words. §12 is amended to say so: the corner holds the
  window's toggles and its three doors, and nothing else is ever added to
  it (no "what's new", no `…` menu).
- **Create project** stays where it is (the File menu and the palette, §10):
  it was kept out of the foot for the same 30 px reason and is not a door
  the corner needs.

Alternative considered: one `…` button in the corner with a menu of the
three (the Claude app's shape). Rejected because each of the three has a
key and a one-word name, and a menu puts a click between `⌘,` and its
button for no gain; three icons are as wide as one `…` and two gaps.

## 3. Skills is a section of Settings

Today `/skills`, the palette's `Skills` row and the foot's Skills item open
a popover ("saved in your config", §10): project skills, then global ones,
then Reload under Folders; a project skill's row is a switch for its trust,
a global one is locked, and both a flip and Reload write the user's config
and rebuild the agent. That is a settings page drawn as a popover, and
the one place in the window that manages something saved outside the
Settings sheet.

- **The section.** `Section::Skills`, named `Skills`, in the Agent group
  after Capabilities (Permissions, Profiles, Capabilities, Skills):
  thirteen sections in four groups. Its icon is the palette's for a skill
  (§5). `Builtin::Skills` opens Settings on it (`Section::opened_by`), as
  `/capabilities` opens Capabilities; the palette's Settings group lists
  `Skills` as a headline row, and the palette's own Skills group (running a
  skill, `/name`) is untouched: running a skill is the composer's business,
  managing one is Settings'.
- **The page** is the popover's rows in the sheet's kit, and nothing new is
  said: the words are `capability_skills::sheet`'s, the terminal's too
  (§12: no app-only words).
  - Two runs of switch rows (`kit::rows`) under the headings **Project** and
    **Global** (`Entry::group`), one row per skill: its name in `text` over
    its description in `muted` (`skill.description`), and on the right
    **one switch, on or off, on every row, never `locked`**. The switch is
    whether the skill is in use: on, the skill is in the index the prompt
    names and `/name` and `use_skill` run it; off, it is listed here and
    nowhere else, and `/name` says `Skill <name> is off; turn it on in
    Settings › Skills` (the TUI says `in /skills`). Off is kept in the
    user's config by the skill's own folder (`capabilities.skills.configurations.off`,
    beside the trust pins; `switch_key`), so two skills of a name in two
    folders (lulu's and a convention's, a project and a global one, two
    workspaces') are switched apart, and turning one off under one profile
    leaves another profile's alone; a skill not named is on.
  - **Trust is not the switch.** It is what it is today: a project skill
    asks before it loads until it is trusted, a global one never asks. It
    is said in the row's note under the description (`Entry::detail`:
    *Asks before it loads*, *Trusted for this session*, *Trusted: loads
    without asking*; a global row's note is its folder, §4) and changed by
    a small link at the note's end, **Trust** or **Untrust**, on a project
    row only (`Entry::can_change`); a project skill with no workspace to
    key a pin by has no link and says why. The load question's *trust for
    good* answer writes the same pin.
  - A flip of the switch or of the trust writes the user's config and
    sends `AgentOp::ReloadConfig`, as the popover does; the sheet's status
    line says `Skills refreshed.` (`sheet::REFRESHED`) once the agent has
    taken it, else why not (a turn in flight, no agent), in `err`, as a
    refused field does. The sheet stays open.
  - Under them **Folders**: the roots the session reads, one row each (§4:
    lulu's two first, then the profile's: `.claude/skills` in the workspace
    and in the home for the Claude profile, `.agents/skills` and
    `.codex/skills` for Agents, none for Off), each with how many skills it
    holds, then a row of buttons with **Add skill…** (§4) and **Reload**
    (`Look for skills again`, `sheet::RELOAD_*`), and a link to
    **Profiles** under them, since the profile decides half the list.
  - An empty Project group says *No project skills in this workspace* and
    an empty Global one *No global skills*; a workspace with none at all
    still draws Folders.
  - The sheet's line under the page is `sheet::NOTE` (*Project skills ask
    before they load until you trust them; global skills are always
    trusted.*), where the popover drew it.
- **Search.** Each skill is a row of the sheet's index
  (`views/settings/index.rs`), added from the config's data as capabilities
  and MCP servers are: `Skills › <name>` with the description for its
  words, the row's id `Entry::id` (folder and name, so a project skill and
  a global one of one name are two rows). So the sheet's field and the
  palette (`Settings › Skills › name`, by three letters of a word) both land
  on a skill and mark its row. `/skills <text>` fills the sheet's search
  field with `text`, so `/skills reload` lands on Reload as it does today
  (the search's landing rules do what the popover's filter did), and
  `/skills` alone opens the page.
- **What goes.** The Skills popover (`popovers::skills`,
  `Workspace::open_skills`'s popover arm), the foot's item, and the row of
  the §9.1 table that lists Skills among the popovers. The TUI's Skills
  sheet is unchanged: it shares the model, not the shape.
- **What this fixes besides the ask.** Settings' search finds a skill (it
  could not); a skill's trust sits next to Permissions and Capabilities,
  the other things that decide what the agent may do; and "saved in your
  config" is said once by the sheet rather than by a popover that looked
  like the session-scoped ones (Model, Effort) but was not.

## 4. Lulu's own skill folders, and managing a skill from inside lulu

Today a skill is a folder with a `SKILL.md` under one of the profile's
roots (`Profile::skill_roots`: `.claude/skills` for Claude, `.agents/skills`
and `.codex/skills` for Agents, none for Off; each in the workspace's first
folder as a project skill and in the home as a global one). Lulu has no
root of its own: a skill written for lulu must borrow another agent's
folder, is then seen under that profile only, and under Off no skill is
read at all. And nothing in lulu creates or removes a skill: the sheet
trusts and reloads, the rest is the file system.

### The roots

| Root | Kind | Read under | Written by lulu |
|---|---|---|---|
| `<lulu home>/skills/<name>/SKILL.md` | global, always trusted | every profile | yes |
| `<workspace>/.lulu/skills/<name>/SKILL.md` | project, asks until trusted | every profile | yes |
| the profile's roots, as today | as today | that profile only | never |

- **Where.** The global root is in the Lulu home, so `--home` and
  `LULU_HOME` move it with the config and the sessions (the README's rule:
  everything of lulu's lives in that folder; the convention roots stay in
  the real home, as they do today). The project root is beside the
  project's `.lulu/config.yaml`, in the workspace's first folder, and is
  workspace content: untrusted until its pin, like `.claude/skills`.
- **Off keeps its meaning.** Off says no other agent's guide and no other
  agent's skills (`Profile::Off`: "No project guide and no convention
  skills."); lulu's folders are not a convention, so Off reads them. The
  Profiles page's words do not change.
- **A name clash.** The rules of `discovery::insert_skill` stay (a global
  skill wins over a project one of its name; the first root wins among
  roots of one kind), and lulu's roots come first in their kind, so a skill
  written for lulu wins over a convention skill of the same name. The cap
  of 50 skills stays per root.
- **In the SDK.** `SkillRoot` gains an origin, lulu's or the profile's
  convention (`Skill::folder` says which folder a row came from), and
  `roots_for_profile_in` lists lulu's two before the profile's. The on/off
  switch of §3 is read in one place: the capability drops a skill that is
  off from the index it gives the prompt and from the names `/name`
  completes, and `use_skill` refuses it by name (the model is told the skill is switched off and
  to do the task without it, since it cannot open Settings), so a
  model that remembers a name from an earlier turn cannot run it. Trust is
  untouched.

### Creating and removing

One rule: **lulu writes its own folders and never another agent's.** A
convention root is read-only from inside lulu (it is Claude Code's or
Codex's to manage), so the actions below exist for lulu-root skills only,
and a row from a convention root says so in its detail where an action
would be.

The operations are the skills capability's (`capability_skills::ops`,
beside `capability_skills::sheet`, which keeps the rows' words), so the
TUI, ACP and the app drive one model and say one set of words. (Built: the
first draft put them in `agent`, but `sdk/` may not depend on a capability,
and the sheet's model already lives in the skills crate where every client
reads it.) Every client goes through one flow, `ops::run(command, place)`:
the place is the config in use, the session's profile and the agent's own
workspace folders, and the answer is a `Step`: open the client's sheet, save
config [`Change`]s (the client writes them through its own config path, then
reloads the agent), ask before a removal (`Removal`, which names the skill by
its folder, and `Removal::confirm` removes that skill and no other), or say
why nothing was done. A client only draws the question and writes the config:

- **Create** (`/skills new`): refuses a name the parser would refuse
  (`validate_name`: lowercase, digits, hyphens, 64 at most), a name the
  session lists, and a name a root of that kind holds under any profile
  (lulu's folders win a clash, so the new skill would hide it), in the
  parser's words; refuses to write through a link (discovery reads no
  folder that is one) and into a folder that holds as many skills as
  discovery reads;
  writes `<root>/<name>/SKILL.md` from a template (the frontmatter with
  the name and a `description:` placeholder, then one body line that says
  what goes there), owner-only as the config is; then reloads
  (`AgentOp::ReloadConfig`) so the row appears. A project skill lulu just
  wrote is pinned trusted at once with its content hash: you wrote it, and
  the pin is to that content, so an edit by anyone asks again as the hash
  rule says. The notice names the path: `Created skill <name> at
  <path>; edit its SKILL.md.`
- **Remove** (`/skills remove`, then `Removal::confirm`): deletes the
  skill's folder under lulu's root, takes its trust pin and its off entry
  out of the config, reloads;
  `Removed skill <name>.` It is destructive, so every frontend asks first.
- **Open**: the path of a row's `SKILL.md`, for the frontend to open or
  print.

**TUI.** `/skills` keeps its sheet and gains these forms; ACP answers the
same forms itself (it has no sheet), through the same `ops::run`:

| Command | Does |
|---|---|
| `/skills` | the sheet, as today |
| `/skills <text>` | the sheet with `text` in the filter, as today (`/skills reload` lands on Reload) |
| `/skills new <name> [--project]` | creates a global skill, or a project one, and prints the path; the sheet is not opened |
| `/skills remove <name>` | asks on a card (the question card, §9.13 of tui.md), then removes |
| `/skills trust <name>`, `/skills untrust <name>` | pins a project skill trusted, or takes the pin out; the sheet's row says the state |
| `/skills on <name>`, `/skills off <name>` | turns a skill on or off without the sheet (ACP has no sheet) |

In the sheet every row is a toggle, on or off, and `enter` flips it, a
global skill's too: no row is locked. The detail line says the trust and
the folder (`Asks before it loads · .lulu/skills`, `Trusted · .claude/skills ·
managed by Claude Code`, `~/.lulu/skills · /skills remove review-pr`), so the
terminal reads what the app's note and links say, and changes the trust with
the two commands above or the load question. The Folders group lists the
roots the session reads, one row each (`~/.lulu/skills · 2 skills`,
`.lulu/skills · none`, `.claude/skills · 1 skill`, a root that does not exist
marked so), Reload last as today.

**App.** The Settings › Skills page of §3 draws the same model:

- **Folders** lists the roots as rows (name, how many skills, `missing`
  in `hint` for one that does not exist), then the buttons **Add skill…**
  and **Reload**.
- **Add skill…** opens inline under the buttons, as the provider form's
  pickers do (§9 "The Settings sheet"), not a dialog: a **Name** field, a
  choose-one **Global** (`~/.lulu/skills`, every project) / **Project**
  (`.lulu/skills` in this workspace, asks until trusted), and **Create**.
  A refused name is a refusal like a provider's: the status line says why
  in `err`, in the parser's words. On Create the row appears marked (the 2 px
  `accent` bar) and `SKILL.md` opens in the editor (`app.editor`, as the
  transcript's links open a path), so the next thing you do is write it.
- **A lulu-root row** has, at the end of its note, the actions the
  transcript's paths have: **Open in editor** and **Reveal**, and
  **Remove…**, which asks on the row (`Remove review-pr? Its folder is
  deleted.`) as Delete provider asks on its button row. A convention-root
  row has Open in editor and Reveal and says `managed by Claude Code` where
  Remove would be. The switch on every row is the on/off of §3; the note's
  links are the rest.
- The palette's `Settings › Skills › <name>` lands on the row, so `⌘K`,
  `rev`, `enter` reaches a skill's Remove in three keys.

### What it does not do

- It does not make a lulu skill visible to Claude Code or Codex; that is
  what putting it in lulu's folder means. A skill meant for every agent
  goes in a convention folder, by hand, as today.
- It does not edit `SKILL.md` inside lulu: the editor does, in the app,
  and the terminal prints the path. A skill editor in the sheet would be a
  second design.
- It does not import or copy a skill from one root to another.

## The window after

```
┌ sidebar (dragged) ─┬ strip ──────────────────────── ⊕ ⚙ ? ▯ ┐
│ ● ● ●           ▯  │ title ▾  folder  ⎇ branch   2 files +14 −3 │
│ Search     ⇧⌘F  ≡  ├───────────────────────────────────────────┤
│ PINNED             │                                           │
│ what is this proj… │   the transcript                          │
│ LULU… main       + │                                           │
│ New session        │                                           │
│ explain how aws l… │                                           │
│ hello              │                                           │
│ how do we integra… │                                           │
│ hello              │ ┌ composer ─────────────────────────────┐ │
│ explain this proj… │ │ ❯ Ask Lulu anything, or drop files    │ │
│ ▸ 10 more          │ │ ● default · model · effort   42% · ⌘K │ │
│                    │ └───────────────────────────────────────┘ │
└────────────────────┴───────────────────────────────────────────┘
          ↕ 200–420 px, kept
```

Settings › Skills:

```
┌ Settings ──────────────────────────────────────────────────── × ┐
│ Search          │ Project                                        │
│ MODEL           │ review-pr            Review a pull request  [●]│
│  Providers      │   Trusted: loads without asking · Untrust      │
│  Defaults       │ release-notes        Draft the notes        [○]│
│  Effort…        │   Asks before it loads · Trust                 │
│ AGENT           │ Global                                         │
│  Permissions    │ commit-message       Write a commit         [●]│
│  Profiles       │   ~/.lulu/skills · Open in editor · Remove…    │
│  Capabilities   │ Folders                                        │
│ ▌Skills         │ ~/.lulu/skills              2 skills           │
│ INTEGRATIONS    │ .lulu/skills                none               │
│  …              │ .agents/skills              missing            │
│                 │ [Add skill…] [Reload]              Profiles →  │
│                 │ Project skills ask before they load until you  │
│                 │ trust them; global skills are always trusted.  │
└─────────────────┴────────────────────────────────────────────────┘
```

## What it touches

| Change | Code | Spec |
|---|---|---|
| Sidebar drag | `views/sidebar.rs` (the edge, `WIDTH_RANGE`), `views/shell.rs` (`sidebar_width`, the drag state, the double click), `window_state.rs` (`sidebar_width`), the pane's double click in `views/pane/mod.rs` | §7 Sidebar, §13 "What the window keeps", §14 "How the pane is built" |
| Corner buttons | `views/sidebar.rs` (`nav` goes), `views/strip.rs` (three `panel_toggle`s), `icons.rs` (three `Chrome` icons), `keymap.rs` (`Act::Command(Builtin::Keys)` gets `Help` as its tooltip name) | §7 layout drawing and "No header, a strip", §10 (the openers), §12 "Not added" |
| Skills in Settings | `sections.rs` (`Section::Skills`, `opened_by`), `views/settings/` (the page, the index rows), `views/commands.rs` (`open_skills` opens the sheet), `popovers.rs` (`skills` goes), `help.rs`/`palette.rs` where they name the popover | §9 table (the Skills popover row), §9 "The Settings sheet", §10 (`/skills`), §11 a screen `app-settings-skills-{dark,light}.png` |
| Lulu's skill folders | `capabilities/skills` (`discovery::roots_for_profile_in`, `SkillRoot`'s origin, the Folders rows in `sheet`), `capabilities/skills` (`ops`: the forms of `/skills`, create, remove, trust, switch), `clients/cli/src/panels/skills.rs` (the detail lines, the question), `clients/acp` (the two forms advertised), the app's Skills page (Add skill…, the row actions), `README.md` (the roots, the `--home` rule) | tui.md §10 (`/skills`), app.md §9 "The Settings sheet" and §10, a new short section in [system-prompt.md](system-prompt.md) only if the skills index names folders (it does not today) |

Four pull requests: the sidebar, the corner, then lulu's folders in the SDK
and the TUI (so the app's page is built once, on the final model), then
Skills in Settings. Each stands alone. The screens of §11 that show the foot
(`app-sidebar-*`, `app-settings-*`, `app-help-*`) are taken again by the
second.

## Open points

- The three corner icons: a folder-plus, a gear and a circled `?` are the
  obvious set; §5's rule is that an icon is used where its meaning is known
  without a word, and these three are. If the gear is felt to be too much
  (one more icon in a window that has few), Settings could be the only one
  with a word, `Settings`, in `muted` at 12 px before the icons, the way the
  Claude app writes `What's new`. Proposed: icons alone, with tooltips.
- Whether `⌘O`'s button belongs in the corner at all: opening a workspace is
  rare and the corner is seen all day. It is kept because the ask was to
  move the foot, not to lose it, and it is 24 px.
- The sidebar's lower limit (200 px) is a guess from the row's shape: a
  title at 13 px keeps about 18 characters there. The hand check on the
  real rows decides it.
- Whether a project skill lulu creates should be pinned trusted at once
  (proposed) or ask once like any other workspace file. Pinning is safe
  because the pin is to the content hash; the argument against is that
  "project skills ask until you trust them" then has one exception to
  explain.
- Where a skill that is off is kept. Decided and built: a list of switch
  keys (each skill's folder), `off`, in the skills capability's
  configurations beside the trust pins (one line per skill, nothing to
  migrate). A per-skill table would be
  tidier once a skill has a third setting.
