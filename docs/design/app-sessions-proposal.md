# Sessions and workspaces in the app: a proposal

A proposal, not a spec. It reads the sidebar as it is built (`app.md` §7 and
§13, the Sidebar board), sets it beside how Codex, the Claude app, Zed,
Conductor and Cursor list sessions and organise workspaces, and says what
lulu should do instead. When a part of it is adopted it moves into `app.md`
and this file loses that part.

**Decided 2026-10-20** (Camilo): build it as §5 says, Sonnet writing and Opus reviewing each PR; by workspace is the default and by time the second view; **pin is deferred** (not in PR 3) until a day of use with archive and the activity sort still asks for it; the worktree session comes last. The tickets are milestone 15, "Sessions sidebar".

One reading to confirm: "the right panel" is taken here as the panel that
lists sessions and workspaces, which is the **sidebar** on the left. The
review pane on the right (Steps, Changes) is touched in §6 only, because two
of the peers give it a part in how a workspace is organised.

## 1. What is wrong today

The sidebar's model is: one group per open folder; in each, the **open**
sessions first (the ones with an agent loaded), then the **saved** ones under
TODAY, YESTERDAY, LAST 7 DAYS, OLDER, the newest eight and `Show all (N)`;
sessions arranged by drag; an unread pill on the folder's header. It was
built one ticket at a time (#458, #517, #519, #521) and each piece is sound.
Together they read badly:

1. **Two axes in one column.** "Open or saved" is an implementation fact: an
   agent is loaded or it is not. Nobody chose it, and it is what sorts the
   list. Click a session under YESTERDAY and it jumps above TODAY; close it
   and it drops back under its day. No peer shows "open". Every one of them
   shows one list of sessions with the state on the row.
2. **The day headings repeat per folder.** With two workspaces the column
   reads TODAY, YESTERDAY, LAST 7 DAYS, OLDER, then TODAY, OLDER again
   (the Sidebar board shows exactly this). A heading that appears twice is no
   longer a heading. Codex and the Claude app group by project **or** by
   time, never both at once.
3. **No attention axis.** What waits on you (`⊘`) and what finished while you
   were away (`✓`) sits wherever its folder sits, and the folder's header
   carries a count. With three workspaces and a dozen sessions you scan the
   whole column to find the one that needs an answer. Codex added an
   Activity view and an Unread section for exactly this; the most-asked
   Claude app sidebar request is a running section on top of the project
   groups; Conductor added workspace status and mark-as-unread.
4. **The workspace is a folder, so sessions in it collide.** Every session of
   a workspace shares one working tree and one branch (the header's). Two
   sessions in the same folder edit the same files, and the branch beside the
   folder's name is whichever the last one checked out. Every peer makes a
   git worktree the unit of parallel work: a thread, session, workspace or
   agent that has its own checkout and its own branch.
5. **The only way to be done with a session is Delete.** The list grows:
   `Show all (42)` after three weeks. Every peer has archive, and most have
   pin.
6. **Mechanisms that cost more than they give.** `Show all` kept per
   workspace in `app-state.json`; drag-arrangement of sessions with an
   `order` of up to 500 ids; `⌘1…9` counting rows that move as sessions run
   and are opened; the unread pill on the header, which says a number where a
   row could say which session.

What works and stays: the row (30 px, glyph, title, meta that is the state or
the time), its menu and keys, Rename in the row, Delete's ask and refusal,
search over titles and transcripts, notifications and the dock badge, the
Close asks, the strip, the empty session, `⌘N` and `⌘O`.

## 2. What the others do

| | Unit | Grouping | Attention | Done with it | Isolation | Right pane |
|---|---|---|---|---|---|---|
| **Codex app** (OpenAI, 2026) | a chat; a project is one or more local folders; chats without a project under Recents | by project, or chronological; collapsible sections; pinned projects and chats; move chats to a project | an Activity view (chats you engaged with recently and that require attention); Unread chats in the command menu; PR status badges on rows | Archive a chat, Archive all in a project; restore from Settings; managed worktrees cleaned by a keep-count | a worktree per chat; handoff local ⇄ worktree ⇄ cloud | Changes with a file tree and inline comments; files, terminal, browser |
| **Claude app** (Anthropic, 2026) | a session | sections Pinned, Routines, Sessions and custom groups; group by date, project, state, custom; sort by recency, name, created | a state glyph on the row; unread; OS notification when a session you are not looking at finishes | Archive (and auto-archive once a PR merges); Archived under the Sessions page | a worktree toggle before the session starts, a branch prefix | split view (`⌘`-click a session), `ctrl-tab` between recent sessions |
| **Zed** (agent panel) | a thread | a Threads sidebar grouped by project; the row is title, status indicator, which agent runs it; terminal threads in the same list | the status indicator; running threads cannot be archived | Archive moves it to Thread History (chronological, every project); archiving a worktree thread saves its git state and removes the worktree, restoring brings it back | a worktree picker in the title bar; new worktrees detached so a branch is never shared | the thread itself; `ctrl-tab` switcher |
| **Conductor** (Melty Labs) | a workspace: one worktree, one branch, "the unit of delegation"; a project is one repo | workspaces under their repo; pinned; auto-named (cities), the branch renamed by the agent after the first message | Workspace status; mark as unread; a Checks tab (git status, CI, comments, todos) | Archive to keep the sidebar focused; restore from History with its chat | always: a workspace is a worktree | Diff viewer, terminal, Checks |
| **Cursor** (Agents Window) | an agent | one list across repos and environments (local, worktree, cloud, SSH), each row a task and its status | the status on the row | archive | a worktree per agent | diffs, commit, PR |

Where they agree, after a year of shipping sidebars:

- **One list, state on the row.** Open or loaded is never shown.
- **One grouping axis at a time**, and the project is the default; time is
  the alternative, not an inner level.
- **Attention is a surface of its own** laid over the grouping: Activity,
  Unread, a state glyph, a status filter.
- **Pin and archive, not delete.** Archive is reversible and keeps the
  conversation; delete stays in the menu.
- **A worktree is the unit of parallel work.** The branch belongs to the
  session, the folder is the project it belongs to.
- **The right pane reviews the work** (diff, checks), it does not list it.

And where they went wrong, so lulu need not: Codex lost worktree threads from
the project-grouped view for months (issues #10522, #25119, #26875: a thread
in a worktree is a thread of its project, and must be listed under it); the
Claude app detaches a pinned session from its project, and users ask for it
back (#70104, #101671); Zed's history was once cut loose from its projects
(#55005); Conductor's auto-named cities are the thing every review of it
mentions first.

## 3. The proposal

Six rules, in the spirit of `app.md` §3:

1. **A session is a row and its state is on the row.** Open never shows. A
   workspace's sessions are one list, **by last activity**: a session that
   runs, waits or was just used is on top because it is active, not because
   an agent is loaded. Clicking a session does not move it; sending in it
   does.
2. **One axis.** The column is grouped **by workspace** (the default) or **by
   time** (Today, Yesterday, Last 7 days, Older across every workspace, each
   row then naming its workspace). Never both.
3. **Needs you comes first.** A section at the top of the column lists, across
   every workspace, the sessions waiting on you, stopped early, or done since
   you last looked. It **mirrors** them (the row stays in its workspace too)
   and is gone when it is empty.
4. **Pin and archive.** Pin keeps a session at the top of its workspace;
   archive takes it out of the column, kept and searchable, with an Archived
   list to bring it back. Delete stays in the menu, last and in `err`.
5. **A session may own a worktree.** New session in a worktree gives it a
   checkout and a branch of its own under the workspace's folder; it is listed
   under its workspace, with its branch on the row. The branch in the strip is
   the session's.
6. **Nothing is arranged by hand but the workspaces.** Pin replaces dragging
   sessions; `order` and `show_all` leave `app-state.json`.

### 3.1 The column

```
┌ sidebar ──────────────────┐
│ ● ● ●                  ⌷  │
│ 🔍 Search sessions   ⇧⌘F ⌥│   ⌥ = view menu: by workspace / by time / Archived
│                           │
│ NEEDS YOU                 │   mirror of every workspace's ⊘ ▲ ✓ rows
│ ⊘ Refactor the bridge     │   waiting on you · coco-mcp
│ ✓ Explain capabilities/   │   done · lulu-coding-agent
│                           │
│ LULU-CODING-AGENT  main + │   header: name, branch, new session; … menu
│ ★ Sidebar sessions design │   pinned, on top
│ ⠋ Explain capabilities/   │   running 14s
│ ▌ Markdown in the app's   │   just now        ← in front, accent bar
│ ⎇ Shell card words        │   ⎇ lulu/shell-card · 2h      ← a worktree session
│   What files did I link?  │   5h
│   Chips wrap under 760    │   yesterday
│   ▸ 38 more               │
│                           │
│ COCO-MCP-INSTALL bridge + │
│ ⊘ Refactor the bridge     │   waiting on you
│   What is this project    │   24 days ago
│ ───────────────────────── │
│ Open workspace…        ⌘O │
│ Settings  Skills  Help    │
└───────────────────────────┘
```

- **Needs you** (`hint`, 11 px, as every heading): the rows of every
  workspace whose state is `waiting on you`, `stopped early` or `done`
  (unseen), newest activity first, each with its workspace's name in the meta
  after the state (`waiting on you · coco-mcp`). A click opens the session;
  `done` clears as it does today (the session in front, the window in front),
  `stopped early` clears with the next turn, `waiting on you` with the answer.
  The section is not drawn when empty. The header's unread pill goes: the
  section is the count. The dock badge stays what it is.
- **A workspace group**: the header as today (name, branch, `+`, the `…` menu
  under the pointer), then its sessions in one list by last activity: pinned
  first (`★` in `hint` where the state glyph goes, the state glyph taking the
  place while a pinned session runs or waits), then the rest. No day headings
  inside a group. The newest six are shown, then `▸ N more`, which unfolds and
  reads `▾ Show fewer`; the fold is not kept between launches (it is one click
  and the search reaches everything).
- **By time** (the view menu): the same rows under Today, Yesterday, Last 7
  days, Older across every workspace, newest first, each row's meta naming its
  workspace after the time (`2h · lulu-coding-agent`), the workspace headers
  gone and `+` on the search row. The choice is kept (`app-state.json`,
  `group_by`). This is the view for "what did I do today across everything";
  by workspace is the default because the work is per folder.
- **The row** stays 30 px and one line: glyph, title, meta; under the pointer
  the meta gives way to the pencil and `…` as today. Two additions: a
  worktree session's glyph, when it is idle, is `⎇` (`hint`), and its meta
  reads its branch before the time (`⎇ lulu/shell-card · 2h`), cut from the
  left when long; a pinned idle session's glyph is `★`. State wins over both
  (`⠋` while it runs, `⊘` while it waits).
- **Last activity** is the newer of the transcript's save time and the agent's
  last event (a turn that started, a question that arrived). A session clicked
  open and not written in keeps its place.
- **The menu** of a row (`…`, right click, `⌘.`): Rename `F2`, Pin / Unpin,
  Reveal folder, Copy session id, a separator, Archive, Close (open sessions),
  Delete… in `err`. The header's menu: New session, New session in a worktree
  `⌥⌘N`, Reveal folder, a separator, Archive all done, Close workspace.
- **The view menu** (`⌥` on the search row's right; the View menu and the
  palette too): By workspace, By time, a separator, Archived (§3.3).
- **Keys**: `⌘1…9` counts the workspace groups' rows only (Needs you is a
  mirror and would double them), in the order drawn. `ctrl-tab` and
  `ctrl-shift-tab` cycle the sessions in the order they were last in front,
  as Zed and the Claude app do; a chooser pops after the key is held, as a
  window switcher does. `⌘⇧A` archives the session in front.
- **The rail** under 1180 px stays as built: Needs you's rows first (their
  state icons), then each workspace's initial and its rows.

### 3.2 Pin

A pin is a session id in `app-state.json` (`pinned`, in order pinned). A
pinned session is first in its workspace group, above the active ones. It is
not detached from its workspace and there is no Pinned section: the two
peers that made one got the complaint "where did it go" (the Claude app) or
had to say pinning "only changes where it appears" (Codex). A pin outlives
the session's close and the app's quit; archiving or deleting a session
unpins it. The row's meta reads the time or the state as any row's; `★` is
the glyph. Pin replaces dragging a session: the `order` list leaves
`app-state.json` and `arranging.rs` keeps the workspace moves only.

### 3.3 Archive

Archive is the memory capability's, as the title is (`sessions.md`: one
owner; the app adds nothing to what is saved): `SessionMemory::set_archived
(id, bool)`, kept as `<id>.archived` beside `<id>.title` with the same
owner-only mode, read into `SessionMeta::archived`, removed with the session.
`agent::sessions::archive` says the outcome in one set of words for every
frontend, as `delete` does, and refuses while a turn runs or waits (Zed's
rule: running threads cannot be archived; lulu's reason is the same as
Delete's, the save would list it again). An open session is closed when it is
archived.

- The TUI's `/resume` list and ACP's `/resume list` leave archived sessions
  out, and `/resume --archived` (or `all`) shows them; `/archive` archives the
  current session and starts a new id, as `/clear` does.
- The app's column leaves them out of every view; search (`⇧⌘F`, the
  palette's Sessions group) finds them and marks the row `archived` in its
  meta, so a thing you remember is never lost. **Archived** in the view menu
  shows the column as archived sessions only, by time across workspaces, each
  row's menu Restore, Reveal folder, Copy session id, Delete…; `esc` or the
  menu goes back. **Archive all done** on a header archives the workspace's
  sessions that are idle and not pinned (Codex's "archive all local threads
  in a project"), after one ask that counts them.
- No auto-archive: lulu has no PR flow to hang it on. Memory's 7-day orphan
  sweep and `Delete…` stay the only things that remove.

### 3.4 A session in a worktree

What every peer converged on, and what the app's one-agent-per-session
design already makes cheap: each agent's io capability is rooted in its
session's folder (`LocalIo::with_workspace`), and `git_branch` already reads a
linked worktree's `.git` file. What is missing is making one and listing it
under its workspace.

- **Making one.** New session in a worktree (`⌥⌘N`, the header's menu, the
  palette) runs `git worktree add` under `<workspace>/.lulu/worktrees/<name>`
  on a new branch `lulu/<name>` from the workspace's `HEAD`, where `<name>`
  is the session's short id until the session is titled, and the branch is
  renamed to `lulu/<title-slug>` by `/title` and Rename while the branch has
  no commit of its own and is not pushed (so Conductor's "the agent names
  the branch" happens without a model call: the title is what the branch is
  about). `agent::worktree` writes `.lulu/` to the repository's `.git/info/exclude`
  once, so a repository that does not ignore it (this one does, in its
  `.gitignore`) never sees the worktrees as untracked files; the picker's walk
  leaves hidden folders out already. The code lives in
  `agent` (`agent::worktree`: add, name, list, remove), since the TUI gets
  `lulu --worktree` from the same functions; the app calls it off the window's
  thread. The session's `cwd` is the worktree, so the memory capability lists
  it under that path.
- **Listing.** A worktree session belongs to its **workspace**, not to a
  group of its own: `sessions::same_directory` learns that a path under
  `<workspace>/.lulu/worktrees/` is the workspace's (the Codex bug, three
  issues long, is this test missing). Its row carries `⎇` and its branch
  (§3.1); the strip's branch is the session's; the header's branch stays the
  folder's.
- **Leaving it.** Archiving or deleting a worktree session asks what to do
  with the worktree when it has changes that are not committed (Keep the
  files / Remove) and removes it silently when it is clean and its branch is
  merged or has no commit; the branch is kept either way (Zed saves the git
  state, Conductor archives the workspace; lulu keeps the branch, which is
  the state). Closing a session leaves the worktree alone. A session opened
  from a saved transcript whose worktree folder is gone says so in a notice
  and runs in the workspace's folder.
- **Not now:** a worktree whose base is another branch (a picker), handoff of
  a session between the folder and a worktree (Codex), a PR from the pane.
  The Changes tab already shows the session's io record, which is the diff of
  a worktree session's branch when it started clean.

### 3.5 What goes

- The open-before-saved split (`directory::entries` keeps the open sessions'
  state, loses their place).
- The day headings inside a workspace group (`Age` stays for the by-time
  view).
- `show_all` and `order` in `app-state.json` (`pinned`, `group_by`,
  `collapsed` workspaces arrive; the file's reader is lenient already).
- Dragging a session (dragging a workspace stays).
- The header's unread pill (Needs you says which).

## 4. Where it lands

| Layer | Change |
|---|---|
| `capabilities-core` | `SessionMeta::archived`, `SessionMemory::set_archived`; the file backend's `<id>.archived` beside `<id>.title`, removed with the session, pruned with it |
| `agent` | `agent::sessions::archive` (words, the refusal while a turn runs or waits, the close before); `agent::worktree` (add under `.lulu/worktrees`, name from the title, list, remove, the asks' words); `/archive`, `/resume --archived`; `title::set` renames an unpushed, commit-less worktree branch |
| `capability-workspace-context` | nothing: the request's branch is read from the session's cwd already, a linked worktree's included |
| `cli` | `/resume` leaves archived out; `--archived`; `/archive`; `lulu --worktree` |
| `acp` | `/resume list` the same |
| `app` `directory.rs` | sections (Needs you, workspace groups, or by-time groups, or Archived); one list per workspace by last activity, pinned first; `same_directory` folds a worktree into its workspace |
| `app` `window_state.rs` | `pinned`, `group_by`, `collapsed`; `show_all` and `order` leave |
| `app` `views/sidebar.rs`, `shell/rows.rs` | the sections and their headings, the `★` and `⎇` glyphs, the branch in the meta, the `N more` fold, the view menu, Pin / Archive in the row's menu, the header's new items |
| `app` `views/shell*` | `ctrl-tab` switcher, `⌥⌘N`, `⌘⇧A`, the worktree asks on a card of the window's (the Close ask's) |
| `app.md` §7, §13 | rewritten for the above; the Sidebar boards redrawn (`tests/screenshots/sidebar.rs`); Help's Sidebar keys |

## 5. In what order

Each is a PR; the first alone fixes most of §1.

1. **One list, Needs you.** `directory.rs` sorts a workspace's sessions by
   last activity, pinned aside; the day headings leave the groups; Needs you
   mirrors the `⊘ ▲ ✓` rows; the unread pill goes; `⌘1…9` counts the groups'
   rows. App only; boards and tests redrawn. (§1 items 1, 2, 3.)
2. **Archive.** Memory capability, `agent::sessions::archive`, `/archive` and
   `/resume --archived` in the TUI and ACP, Archive and Archive all done in
   the app, the Archived view, search marking archived rows. (§1 item 5.)
3. **Pin, by-time view, less state.** `pinned` and `group_by` in
   `app-state.json`; `show_all`, `order` and session dragging leave; the view
   menu; `ctrl-tab`. (§1 item 6.)
4. **A session in a worktree.** `agent::worktree`, `⌥⌘N`, the row's branch,
   the fold of `.lulu/worktrees/` into its workspace, the asks on leaving,
   `lulu --worktree`. (§1 item 4.)
5. **Live check.** Three workspaces, two worktree sessions, a day of use;
   what the column still gets wrong goes to `docs/backlog.md`.

## 6. The review pane, briefly

Conductor and Codex give the right pane a third tab beside the diff: Checks
(git status, CI, review comments, todos) and files. Lulu's pane has Steps and
Changes, and the gates are a starter chip. Nothing here changes the pane; a
**Gates** tab (the justfile's `verify`, `check`, `test`, `lint` run from the
pane with their output, so a session's work is checked where it is reviewed)
is the one addition the survey suggests, and it belongs to its own proposal
after the sessions land, since it needs the shell card's recorded run.

## 7. Decisions taken here, to be overturned if you see it differently

- **Needs you mirrors, Pin stays in place.** Both chosen against detaching,
  on the peers' complaints. The cost is a row drawn twice while a session
  waits; the gain is that nothing ever leaves its workspace.
- **By workspace is the default, by time the alternative.** Not the Claude
  app's four-way group-by with three sorts: two views cover what lulu's
  sidebar is for, and a third axis can be added when a day of use asks for
  it.
- **Archive is the memory capability's**, not the app's, because the TUI's
  `/resume` list has the same growth and `sessions.md` has one owner.
- **A worktree session is listed under its workspace**, never as a workspace
  of its own, which also keeps `⌘O` meaning a folder you chose.
- **The branch is named from the title**, not by a model call: the test model
  is weak and the title is already the session's one name.
- **The rail stays** as built; it is not what this proposal is about.

## Sources

- Codex app: [overview](https://developers.openai.com/codex/app), [projects
  and chats](https://learn.chatgpt.com/docs/projects), [changelog](https://developers.openai.com/codex/changelog)
  (Activity view 2026-07-30, Unread chats 2026-06-11, collapsible sections
  2026-04-20, archive all in a project 2026-03-24, worktree handoff and
  cleanup 2026-02-27 to 2026-03-03, PR badges 2026-02-27); worktree threads
  lost from the project view: openai/codex [#10522](https://github.com/openai/codex/issues/10522),
  [#25119](https://github.com/openai/codex/issues/25119), [#26875](https://github.com/openai/codex/issues/26875);
  sort within projects only [#31836](https://upd.dev/openai/codex/issues/31836).
- Claude app: [desktop docs](https://code.claude.com/docs/en/desktop)
  (sessions, split view, worktrees, group and sort, archive); the sidebar's
  own sections and views as this session reads them (Pinned, Routines,
  Sessions; group by date, project, state, custom; sort by recency, name,
  created; status active, archived); requests anthropics/claude-code
  [#98957](https://github.com/anthropics/claude-code/issues/98957) (a running
  section as a mirror), [#70104](https://github.com/anthropics/claude-code/issues/70104),
  [#101671](https://github.com/anthropics/claude-code/issues/101671) (pins
  and group order).
- Zed: [agent panel](https://zed.dev/docs/ai/agent-panel), [parallel agents](https://zed.dev/docs/ai/parallel-agents);
  history cut from projects zed-industries/zed [#55005](https://github.com/zed-industries/zed/issues/55005).
- Conductor: [docs](https://conductor.build/docs), [workspaces and branches](https://conductor.build/docs/concepts/workspaces-and-branches),
  [workflow](https://conductor.build/docs/concepts/workflow), [changelog](https://conductor.build/changelog)
  (Pinned 2025-12-05, Mark as unread 2025-12-13, Workspace status 2026-02-11,
  Group by repo 2026-02-12, Better archiving 2026-02-03, New sidebar
  2026-03-24).
- Cursor: [Agents Window](https://cursor.com/docs/agent/agents-window),
  [the 2.0 parallel agents](https://alternativeto.net/news/2025/10/cursor-2-0-introduces-composer-its-first-coding-model-and-parallel-agent-workflows).
