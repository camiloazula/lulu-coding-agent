# Projects

A project is a name and the folders a session may work in: a **primary** folder
and any number of other **sources**. Without one, a folder is what it has
always been: lulu started in it works in it alone. A project is the user's
record of their machine, never the repository's, and every frontend reads one
record.

This page lands with the record and the rule (#613); "What the agent gets" and
"What each frontend does" land in tickets #614–#616 of epic #612, and the last
of those removes this note.

## The record

A project is an entry of `projects:` in the Lulu home's `config.yaml`
(`~/.lulu`, or the `--home` / `LULU_HOME` override):

```yaml
projects:
  - name: lulu
    folders:
      - /Users/me/Development/lulu-coding-agent   # the primary
      - /Users/me/Development/milo-local-guards   # a source
```

- `name` is what the sidebar's header and the status sheet call it. `folders`
  are absolute paths; the first is the primary. A project with one folder is
  just a name for it.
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
  primary an earlier entry already has) is skipped, and the frontend says so
  once at start, in `agent::project`'s words (`project::unusable`), as it says
  what a project file may not set. A folder that is not there today (a disk
  not mounted) does not skip its entry. The app's dialog saves through
  `project::set`, which adds an entry or replaces the first with the same
  primary (dropping any later one, which was skipped), and `project::remove`;
  `set` refuses, in the same words, an entry with no name, no folders, a
  relative folder, or a folder that is not a folder on this machine.

## A folder finds its project

`agent::project::Project::find(config, folder)` is the one rule, for every
frontend:

1. The defined project whose primary is `folder` (compared as the file system
   names them, `canonicalize` where it can), or whose primary owns the worktree
   `folder` is (`agent::worktree::of_cwd`: `<primary>/.lulu/worktrees/<name>`,
   the worktree's own folder; a worktree of a worktree walks up to the primary
   the first was made from). Skipped entries are never found, and the folder is
   absolute.
2. Else an **implicit** project: named after the folder, with that one folder.
   Nothing is written for it. This is the whole of what a session was before
   projects existed, so a frontend with no `projects:` entry changes nothing.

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
a list of workspace folders (`CapabilityContext::workspace_dirs`,
`LocalIo::with_workspace`), with the first as the one relative paths and the
shell start from; a project is what fills it with more than one.

- **Permission** judges a path inside any source as inside the workspace: the
  sources widen what the agent may write, which is why the record is the
  user's.
- **Workspace context** names the working directory and its branch as before,
  then each other source with its branch (`- Other source folder: <path>
  (branch <name>)`), so the model knows they exist and reaches them by
  absolute path. It names no project: a capability reads the folders, never
  `agent` ([system prompt](system-prompt.md)).
- **The guide file** (`AGENTS.md`, `CLAUDE.md`) and the **project config**
  (`.lulu/config.yaml`) are the primary's only: one project, one voice, and a
  second repository's instructions would be a second untrusted author.
- **The shell** starts in the first source; relative paths resolve there
  (`io`'s rule). `@` (the file picker) scans the first source
  ([backlog](../backlog.md)).
- **Sessions** record the folder they ran in, as before (`SessionMeta::cwd`);
  the memory capability knows no project. A frontend that groups sessions by
  folder groups them by primary, and a worktree's under its primary, as it
  did.
- **`/status`** (every frontend, through `agent::status_report`) has a
  `project` row and a `sources` row when the project is defined.

## What each frontend does

- **The terminal** resolves the project for the folder it starts in (after
  `--worktree` has moved it) and builds the io capability on the sources. The
  welcome names the project when it is defined. There is no command to define
  one: the record is edited in `config.yaml`, or in the desktop app.
- **ACP** changes nothing on the wire: `session/new` and `session/load` carry
  one folder, as the protocol has them, and the agent's folder finds the
  project.
- **The desktop app**'s sidebar workspace is a project: its header shows the
  project's name (the folder's, for an implicit one) and the primary's branch,
  Open workspace (`⌘O`) still opens a folder, and **Create project** (name and
  folders) and the header's **Edit project…** write the record
  ([app.md](app.md) §7).
