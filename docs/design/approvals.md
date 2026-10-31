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
- A `bash` call is judged first by the shell guard (see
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

The shell guard of [milo-local-guards](https://github.com/camiloazula/milo-local-guards)
(the `milo-local-guards` crate, `shell` module) judges a shell line before it
runs: `classify(line, shell, paths)` answers `Safe` or `Risky` with every
finding (a rule, a reason a prompt can show, the argument it is about). It
reads the line, never runs it, and touches neither the file system nor the
environment. What it reads and how is its own design, in that repository's
`docs/design/shell.md`; what lulu does with each rule is the per-mode table
above, in `capability-permission`'s `policy` module, and never in the guard.
A finding's `rule` on the wire (`RiskFinding::rule`) is the guard's stable
name for it (`delete`, `wipe_disk`, …).
