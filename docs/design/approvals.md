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

## A frontend's shell run

A frontend that runs one command itself (the desktop app's review pane running
a `git commit`) reaches the io capability's shell through `AgentOp::RunShell`
and `AgentBundle::run_shell`. The command is gated as a call named `bash` with
`{"command", "timeout"}`, so the mode, the rules and the session rules the user
kept judge it as they judge the model's, and it asks over the same inline
route. It is never an ungated handle: with no gate that allows it, or a channel
that defers, nothing runs (`ShellError::Denied` or `Deferred`). What runs is
what the gate left in the arguments. The answer is the `bash` tool's result
string, so the frontend shows it as a step. This is not the CLI's `!cmd`, which
is the user typing a command and runs ungated.

## As data

With no provider, the context's default channel defers. The run ends
`RunEnd::Deferred`, listing the calls. `Runner::resume` takes the caller's
`CallDecision`s (approve, approve with edited arguments, deny with a reason)
plus the unchanged history.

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
