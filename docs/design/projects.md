# Projects

A project is a name and the folders a session may work in: a **primary** folder
and any number of other **sources**. Without one, a folder is what it has
always been: lulu started in it works in it alone. A project is the user's
record of their machine, never the repository's, and every frontend reads one
record.

## The record

A project is an entry of `projects:` in the Lulu home's `config.yaml`
(`~/.lulu`, or the `--home` / `LULU_HOME` override):

```yaml
projects:
  - name: lulu
    folders:
      - /Users/me/Development/lulu-coding-agent   # the primary
      - /Users/me/Development/milo-guards   # a source
```

- `name` is what the sidebar's header and the status sheet call it. `folders`
  are absolute paths; the first is the primary. A project with one folder is
  just a name for it.
- `guides` (optional) says whose guide files count: `primary` (the default) or
  `all` ([Guide files](#guide-files)). It is the user's, set here and nowhere
  else: the project merge drops the whole `projects:` key, so a repository's
  `.lulu/config.yaml` cannot set it. An unknown value reads as `primary`.
- The record is the user's alone (`config::Config::projects`,
  `config::ProjectConfig`). A repository's `.lulu/config.yaml` may not set it:
  the folders are what the agent may write, which is a permission, and a cloned
  file names no permission (`SECURITY.md`); the project merge drops the key,
  the start notice names it with the other settings a project file may not
  set, and a test pins both. A save writes the document's own list (a merged
  view holds the global one's, since the merge never takes a project's), so
  `save_user_config` keeps it with the rest of the global document and the
  desktop app edits it through the same serialized writer as a provider.
- An entry the SDK cannot use (no name, no folders, a relative folder, a
  folder inside another of its own folders, a primary an earlier entry already
  has) is skipped, and the frontend says so
  once at start, in `agent::project`'s words (`commands::project::unusable`), as it says
  what a project file may not set. A folder that is not there today (a disk
  not mounted) does not skip its entry. The app's dialog and the terminal's
  `/project` save through `commands::project::set` (the terminal's `/project add` and
  `remove` tidy the path first: quotes, a trailing `/` and `..` go, and an
  existing folder is named as the file system names it), which adds an entry or replaces the
  first with the same primary (dropping any later one, which was skipped), and
  `commands::project::remove`; `set` refuses, in the same words, an entry with no name,
  no folders, a relative folder, a folder that is not a folder on this machine,
  a folder listed twice, the primary listed again as a source, and a folder
  inside, or containing, another one the project lists (a search would find each
  hit in it twice). A replaced entry keeps every field it has but its name and
  folders (`set` clones it and changes those two), so a field a later change
  adds (`guides`, which the dialog and `/project` do not edit) is not lost by
  a rename or a folder edit, so saving never turns `guides: all` back to the
  default. `commands::project::owning_primary(folder)`
  is the folder a project is found by for a session in `folder`: the primary a
  worktree is of, else the folder itself.

## A folder finds its project

`agent::commands::project::Project::find(config, folder)` is the one rule, for every
frontend:

1. The defined project whose primary is `folder` (compared as the file system
   names them, `canonicalize` where it can), or whose primary owns the worktree
   `folder` is (`agent::sessions::worktree::of_cwd`: `<primary>/.lulu/worktrees/<name>`,
   the worktree's own folder; a worktree of a worktree walks up to the primary
   the first was made from). Skipped entries are never found, and the folder is
   absolute.
2. Else an **implicit** project: named after the folder, with that one folder.
   Nothing is written for it. A frontend with no `projects:` entry changes
   nothing: this is the whole of what a session is without projects.

Only the primary finds a project. Being another project's source does not: lulu
started in a library folder that project `lulu` lists works in the library
alone. Being a subfolder of a primary does not either; a project is found by
its primary, exactly, and a worktree by its own folder.

## What the agent gets

The project's **sources for a session** (`Project::sources(cwd)`) are the
folder the session runs in, first, then every other folder of the project. For
a session in a worktree of the primary, the worktree stands in for the primary
and the primary itself is left out, wherever the list names it: the other
sources are not branched, so they stay as they are. The SDK has always carried
a list of workspace folders (`SessionScope::workspace_dirs`,
`LocalIo::with_workspace`), with the first as the one relative paths and the
shell start from; a project is what fills it with more than one.

- **Permission** judges a path inside any source as inside the workspace: the
  sources widen what the agent may write, which is why the record is the
  user's.
- **Workspace context** names the working directory and its branch
  (and the main checkout, when it is a linked worktree, and the other checkouts of the repository below it, [system prompt](system-prompt.md)), then each other source with its branch (`- Other source folder: <path>
  (branch <name>)`), so the model knows they exist and reaches them by
  absolute path, and one line more that says so: relative paths and commands
  start in the working directory, another source folder is reached by its
  absolute path, and the search tools cover every folder when given no
  `path` (it names no tool: a session may not have them all). A project of one folder has neither the source lines nor
  that one, so its prompt is what it was. It names no project: a capability
  reads the folders, never `agent` ([system prompt](system-prompt.md)).
- **The guide files** (`AGENTS.md`, `CLAUDE.md`) are the primary's by default,
  and each source's with `guides: all` ([Guide files](#guide-files)). The
  **project config** (`.lulu/config.yaml`) is the primary's only: one project,
  one voice, and a second repository's instructions would be a second
  untrusted author.
- **The shell** starts in the first source; relative paths resolve there
  (`io`'s rule).
- **`@`** (the file picker, `agent::file_picker`) scans every folder the
  session started with (the app reads them from the agent it started, not from
  the file, which a save since may have changed; `scan_project`): the primary's files are listed as they always were, relative
  to it, and a file of another folder is listed under that folder's name
  (`lib/src/parser.rs`) and written into the text by its absolute path, which the
  loader and the read tools take from anywhere. With nothing typed after the `@`
  each other folder is a row of its own, and a query that begins with a folder's
  path is inside that folder alone. The primary's rows come first within the
  picker's limit.
- **The search tools** cover every folder. With no `path`, `text_search` and
  `ast_search` search the primary first and then each source with the hits the
  limit has left (a source after a full limit is counted, not read, by
  `text_search`, and not searched by `ast_search`). The hits keep the shape
  `file:line: text`; a file in a source is named by its absolute path
  (`result_paths`), so no heading says which folder it is in. A result of more
  than one folder carries a total for each folder (`folders`, `<folder>: N`);
  a capped one's `next` names the folders to narrow to, as values for `path`;
  and a zero's scope (`zero_result_scope.folders`, with `scanned_root` still the
  primary's) lists every folder searched, so a zero says nothing of one it does
  not name. A `path` narrows the search to that folder and the result is the
  single-folder one. `repo_map` keeps the primary's map with its whole budget
  and adds `other_folders`, one row per source with its main languages (`<folder>:
  Rust 90%, TOML 10%`); a `path` maps that folder alone. The tools' `path`
  descriptions say so in generic words, with no text that depends on the
  project (they are in the cached prompt prefix). The "did you mean" hints of a
  `read` of a path nothing is at (`near_file`) look in every folder: the same
  path below another folder is named by its absolute path, and close names are
  looked for in each (names from another folder are said to be in that folder,
  by its path, not in "that folder").
- **What stays the primary's alone:** `detect_languages` and the welcome's
  language line, the status probe (`status_report`'s project row), memory
  recall (it keys on the session's folder), the project's skills and plugins,
  and the project's `.lulu/config.yaml` (the guide files are the primary's by
  default, [above](#guide-files)). Each is one voice or one
  fact about the folder lulu started in, and a source's would be a second author.
- **Sessions** record the folder they ran in (`SessionMeta::cwd`);
  the memory capability knows no project. A frontend that groups sessions by
  folder groups them by primary, and a worktree's under its primary.
- **`/status`** (every frontend, through `agent::status_report`) has a
  `project` row and a `sources` row when the project is defined, and the
  workspace-context capability adds a `guide` row naming the root guides the
  prompt names (`none` without one; `AGENTS.md (sources' guides off)` when the
  project has sources whose guides are not read).

## Guide files

A guide is a file named for the session's profile: `AGENTS.md` under the
`agents` profile, `CLAUDE.md` under `claude` (the `off` profile has none). The
prompt names guides and never inlines them; the model `read`s them, and the
write guard makes sure it did ([weak-model guards](weak-model-guards.md#the-project-guide)).
What counts is a rule of the project, not of the file system:

- **Root guides, named at start.** The root of each folder whose guides count
  is looked at once, when the capability is configured: the primary's, and with
  `guides: all` each source's. The prompt has one line per root guide that
  exists (`- Project guide: ...` for the primary, `- Guide of the source folder
  <dir>: ...` for a source) and one fixed line, the same for every workspace of
  a profile: `Subfolders may have their own <name>; lulu asks you to read it
  before you change files there`. Nothing walks a tree, so the block is the same
  bytes whatever a root holds below it, and a guide added or removed in a
  subfolder never changes a request's start (the cache-stable part of the
  prompt, [system prompt](system-prompt.md)).
- **Nested guides, found when a file is changed.** On a `write` or `edit` of a
  file, the folders from the file up to its folder's root are looked at for a
  guide: that is a handful of `stat`s each time, not a scan, and there is no
  cap to hit. A change waits for two reads: the **root guide** of the file's
  folder, and the **nearest guide** above the file (the deepest one, which
  builds on the root's; the root's own is never the nearest). A file with no
  guide above it but the root's needs only the root's.
- **Primary or all.** With `guides: primary` (the default) only the primary's
  guides count: a file in a source folder waits for nothing, and a source's
  `AGENTS.md` is not in the prompt. With `all`, each source folder is a folder
  like the primary: its root guide is named by its path and its files wait for
  it and for the nearest nested one. The folder that covers a file is the
  deepest one of the project that holds it, so a source listed inside the
  primary (`folders: [/p, /p/lib]`) is source-level too. A guide is known by its
  real path, never by its name: reading a source's `AGENTS.md` unlocks nothing
  in the primary. A repository nested in a folder (a `.git` below its root, a
  submodule) is another author's, as a source is, and acts as one: with `all`
  it is a root of its own, so its files wait for its root guide and the nearest
  one and not the outer folder's; with `primary` its files wait for nothing.
  With `all`, a read of a guide that is not the primary's carries a `note`
  saying which folder it is for, so the model does not carry one folder's
  conventions to another.
- **The other convention's file.** A folder with no file of the profile's
  convention but one of the other's (a `CLAUDE.md` under `agents`) uses that
  one, and the prompt says which it is. It is on by default and the capability
  setting `guide_fallback` turns it off (`capabilities.workspace-context.
  configurations.guide_fallback: false`, also `0`, `no`, `off`). A project file
  may turn it off but never back on over the user's off (`NARROW_ONLY`: the
  project merge keeps only an off value of it). Whether a guide is a fallback is
  decided by the name that matched, not by the file it leads to. A guide that
  is a symlink to a file in the same folder is that file (the `read` tool
  refuses a link as the last component, so the guide is named by the real
  file); a link to anywhere else is no guide, and an empty file is skipped. A
  guide is only `stat`ed on a change, never read, so a file with nothing but
  blanks counts. A `read` is recorded as a guide read when it is the file
  `find_in` gives for its folder, so `agents.md` on a case-folding disk and the
  file a link `AGENTS.md` leads to count, by name or not.
- **One refusal.** A change that waits for the root guide, the nearest one, or
  a file the read-before-edit gate wants is refused once, naming everything it
  waits for (`Held::GuideFirst` carries the guide files, `ReadFirst` is merged
  into the same refusal). The refusal names the files and never carries their
  text.
- **The record survives.** The guides read are kept by their real paths in the
  session's state, so a compaction does not lose them, and a resume rebuilds
  them from the session's journal the first time a turn runs in the process
  (as grounding rebuilds what it showed); a journal that lost its oldest lines
  to its bound asks again, which is safe.
- **Frontends.** The terminal's welcome row names the root guide, by name when
  the primary has the only one and as a count (`2 guides`) otherwise.

## What each frontend does

- **The terminal** resolves the project for the folder it starts in (after
  `--worktree` or `--session` has moved it: a saved session runs in the folder
  it was saved in, [sessions.md](sessions.md#a-saved-session-runs-where-it-was-saved))
  and builds the io capability on the sources. The
  welcome names the project when it is defined. `/project` shows it, and
  `/project add <path>`, `remove <path>` and `new <name>` edit the record
  (`agent::commands::project::command`, in the SDK's words and refusals), saved to the
  user's `config.yaml`; a running session keeps the folders it started with, so
  a save says to restart lulu, and `/project` says which folders are in effect
  while they differ from the saved ones. The name is reserved: a skill or plugin
  command called `project` is hidden, and the start says so once
  (`commands::project::hidden_command_notice`). The record can still be edited in
  `config.yaml` or in the desktop app.
- **ACP** changes nothing on the wire: `session/new` and `session/load` carry
  one folder, as the protocol has them, and the agent's folder finds the
  project. It does not list `/project` (`CommandScope::TuiAndApp`): an editor
  has its own way to name the folders it works in.
- **The desktop app**'s sidebar workspace is a project: its header shows the
  project's name (the folder's, for an implicit one) and the primary's branch.
  **Open project…** (`⌘O`, the sidebar's button) is the same dialog as **Create
  project** and **Edit project…** (name and folders) in its Open mode: only the
  primary is required, a folder picked and opened with nothing else changed is
  an implicit project and writes nothing, and a record is written only when the
  project is named or given folders; a primary that has a record opens the dialog
  filled in. `/project` opens the dialog from the composer. The session header's
  chip shows the project's name and how many folders it has beyond the primary
  (`lulu +1 folder`) and is a menu: Switch project (before the session's first
  message only), Edit project… and Reveal folder ([app.md](app.md) §7, §9.20).
