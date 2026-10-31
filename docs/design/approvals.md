# Approvals

A writable tool call goes through one gate (`capability-permission`, the
authority of `Slot("approval")`) and is decided by one of two routes.

## Inline

The session layer installs an `ApprovalProvider` that asks the user while the
run waits.

- An answer may allow for the session. Permission keeps the call's
  `capabilities_core::SessionRule`, named on `ApprovalRequest` and kept in its
  `SessionState`, never saved.
  - The rule is the tool.
  - For `bash`, the rule exists only in a positive shape: a program (no runner
    or interpreter), a subcommand or not, then plain flags only (`cargo test`,
    `ls`).
  - The skills' trust prompt keeps its own rule: the skill, kept by `skills`.
  - A frontend's revert (`revert`, see [Sessions](sessions.md)) has none:
    each puts back a different file, so every one is asked and the question
    offers allow once and deny only.
- A deny is never kept. The TUI and ACP also stop the turn.
- A `bash` call is judged first by `guard-shell` (see
  [Dangerous commands](#dangerous-commands)), with the findings and the
  per-mode table below. The findings travel as data
  (`model::RiskFinding`) on `ApprovalRequest` and the SDK's question, and every
  frontend shows one row per finding under the command (`deletes your home
  directory · ~`). A risky line has no session rule: its question offers
  allow once and deny only, however the line is shaped (`git push --force`
  has the shape of `git push`), and a rule kept for a safe line never covers
  a risky one. The table lives in one place, `capability-permission`'s
  `policy` module:

  | Mode | Safe line | Risky line |
  |---|---|---|
  | Default | asks; a session rule may cover it | asks, with the findings |
  | Auto | runs, with no question and no classifier request | asks, with the findings; the classifier is not consulted |
  | Bypass | runs | runs, unless a finding is of `WipeDisk`, `StopSystem`, `Delete` or `SystemSettings`: then it is denied without asking |

  The Bypass denial is an ordinary gate outcome, so the tool result is
  `denied: <reason> (<target>)` for each such finding (joined by `; `), the
  turn continues and the step shows as failed, in the reducer's words, in
  every frontend. Every other rule (`Elevated`, `RunDownloaded`, `GitDiscard`,
  `GitHistory`, `GitRemote`, `Overwrite`, `Permissions`, `RunInput`,
  `Unknown`, `Unreadable`) runs in Bypass. Bypass promises never to
  interrupt, not to accept anything: these four are the rules where a weak
  local model being wrong once costs a disk, a home directory or a running
  system. The user's own `!cmd` stays ungated, the escape hatch. A tool other
  than `bash` has no line to judge and is decided as before (in Auto, by the
  classifier).
- The line is read with the grammar of the program the io capability runs it
  with (`capabilities_core::shell_program`, `$SHELL` else `/bin/sh`), from the
  folder its shell is in now (`capabilities_core::shell_cwd`, moved by each
  `cd`), the user's home and the workspace folders, spelled as the file system
  names them. A call with no command to read is risky (`Unreadable`).

## A frontend's shell run

A frontend that runs one command itself (the desktop app's review pane running
a `git commit`) reaches the io capability's shell through `AgentOp::RunShell`
and `AgentBundle::run_shell`. The command is gated as a call named `bash` with
`{"command", "timeout"}`, so the mode, the rules and the session rules the user
kept judge it as they judge the model's, and it asks over the same inline
route. It is never an ungated handle: with no gate that allows it, or a channel
that defers, nothing runs (`ShellError::Denied` or `Deferred`). The guard
judges it like the model's call (a risky run asks with its findings, and
Bypass denies the four rules). What runs is what the gate left in the
arguments. The answer is the `bash` tool's result
string, so the frontend shows it as a step. This is not the CLI's `!cmd`, which
is the user typing a command and runs ungated.

## As data

With no provider, the context's default channel defers. The run ends
`RunEnd::Deferred`, listing the calls. `Runner::resume` takes the caller's
`CallDecision`s (approve, approve with edited arguments, deny with a reason)
plus the unchanged history.

- The deferred call carries what made the gate ask: `DeferredCall::risks` is
  the same findings an inline question shows (empty for a safe line, and for
  every call listed behind the deferred one, which no gate has seen), so a
  caller shows the question without judging the line itself. The findings
  travel with the deferral through the gate (`ToolGate::Defer`), never beside
  it. The gate itself is unchanged: a risky line still defers, and Bypass
  still denies.
- A resume runs the unanswered calls (original ids, same gates) with the
  decision on `CapabilityContext::call_decision`, which permission honours
  before modes or rules.
- A batch stops at its first deferred call: no later call in it runs or is
  gated.
- A later call the caller denied is answered at once (`denied: {reason}`), and
  every other later call is listed with the deferred one. So `RunEnd::Deferred`
  is exactly the calls the history leaves unanswered.
- Tool handlers see the decision too. An `ApproveWith` call runs the edited
  arguments; history keeps the original call beside the result.
- Never mutate history to record a decision; a resume appends results.
- A host that keeps no session uses `AgentBundle::stateless_context` (fresh,
  unregistered), never `session_context("")` (kept for the process's life).

## Fail-safe, never fail-open

- With no approval channel installed, a writable call defers; it does not run.
- A gate outcome other than allowed never reaches tool execution.
- A tool's empty or zero result is never proof of absence.
- The CLI's `!cmd` bang-shell is the user's own action. It runs without an
  approval gate; do not add one.

## Dangerous commands

`sdk/guard-shell` judges a shell line before it runs: `classify(line, shell,
paths)` answers `Safe` or `Risky` with every finding (a rule, a reason a prompt
can show, the argument it is about). It reads the line, never runs it, and
touches neither the file system nor the environment.

- The line is split with the grammar of the shell that runs it (tree-sitter's
  bash, PowerShell and batch grammars) into one unit per program. Every branch
  counts, whether or not it would run: `false && rm -rf ~` is risky. Where a
  grammar reads differently from the shell, the shell wins: a POSIX line's
  backslash-newlines are joined first (`r\<newline>m` is `rm`), cmd's built-ins
  also split arguments at `,` `;` `=`, PowerShell's `--%` ends at `|`, and a
  cmd "comment" that hides a command cannot be read.
- Wrappers come off (`sudo`, `env`, `nice`, `timeout`, `xargs`, `find -exec`,
  `Start-Process`, `start`), and a script handed to a shell (`bash -c`, `eval`,
  `cmd /c`, `powershell -Command`, `Invoke-Expression`) is split in its own
  grammar, to a depth limit.
- Rules read a unit's program, flags, operands and redirects, never the raw
  text: `echo "rm -rf /"` is safe.
- A path is judged by where it resolves against the working directory (moved by
  any `cd` earlier in the line, but not one inside a subshell or a nested
  script), the home directory and the workspace folders. A wildcard part
  stands for one entry, so a `..` after it still climbs
  (`src/*/../../../x`); a PowerShell provider path (`FileSystem::C:\x`) is
  its provider's own path. A variable that names
  a place (`$HOME`, `%TEMP%`, `$env:TEMP`) stops naming it once the line sets
  it anywhere (`TMPDIR=$HOME`, `set TEMP=…`, `unset HOME`).
  Inside a workspace or a temporary directory is the agent's own; the home
  directory, a system folder, the root of a disk, the workspace itself, its
  `.git`, keys and shell startup files are not. Windows paths compare without
  case, the same on every host.
- What cannot be read is risky, never safe: a program or script known only
  when it runs (`$CMD`, `eval "$x"`, `iex $s`, `-EncodedCommand`), code handed
  to an interpreter (`python3 -c`, `node -e`, a script piped into one), a .NET
  call that deletes, writes or starts a program, a path built at run time or
  by a brace list, a line the grammar cannot parse, shells or a parse tree
  nested too deep.
- A link judges its target too (`ln ~/.zshrc z` is risky, since a later write
  to `z` lands on the startup file), and a script the same line writes and
  then runs is risky however it was written: a redirect, a download
  (`curl -o`, `curl -O`, `wget`), a copy or `tee`
  (`curl -fsSLo i.sh URL && sh i.sh`). Git config that makes git run a command
  (`-c alias.x=!…`, `core.pager`, `core.sshCommand`, and `git config` setting
  them; reading them is fine) is risky. A wildcard part starting with `.` can
  match `.git`, and a pattern whose last part is a catch-all (`*`, `?*`,
  `*/*`) takes the whole folder, while one that picks names (`*.log`,
  `*/*.o`) touches files inside it. A `find` acts on the folder it searches
  when its name filter can match `.git` or when it negates or alternates its
  filters (`!`, `-not`, `-o`).
- `perl -pi -e` is an in-place edit like `sed -i`, judged by the files it
  edits, when its code is only substitutions (`s/a/b/g`, `tr/…/…/`) that run
  nothing; an `/e` flag, `@{[…]}`, backticks or any other code make it
  risky.
- A listing piped into a delete hands on what it picks: `ls *.bak | xargs rm`
  and `Get-ChildItem *.log | Remove-Item` delete files in the workspace, while
  a whole folder listed (`ls | xargs rm -rf`) is as much as the folder.
