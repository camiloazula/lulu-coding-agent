# Glossary

What each word means in lulu's docs and code, and the type that carries it.
An "Also used for" line records where the same word names something else, with
an example cited by file and symbol or heading (never a line number, which
moves with every edit); it records the collision and decides nothing. The
list only shrinks, and a type named a headword outside the files its entry
cites is counted too (`clients/cli/tests/code_standard/glossary.rs`).

**agent**: the loop that drives a model through tools: `Agent` takes ops and
sends events (`sdk/agent/src/session.rs`); built, it is an `AgentBundle`.
Also used for: lulu as a whole (`GUIDELINES.md`, its opening paragraph); the
other coding agents, the products (`README.md` "Why"); `Profile`, an agent
convention (`sdk/config/src/schema/profile.rs`).

**approval**: a person's decision on one tool call, asked while the run waits:
`ApprovalProvider` asks and `ApprovalDecision` answers
(`sdk/model/src/approval.rs`).
Also used for: `Slot("approval")`, the permission capability's slot
(`capabilities/permission/src/capability.rs`, `PermissionCapability::kind`).

**backend**: the part behind an interface: the HTTP backends (`sdk/providers`),
io's file system and shell, and memory's store, `BackendKind`
(`capabilities/memory/src/backend/mod.rs`).
Also used for: a wire protocol, `BackendProtocol`
(`sdk/model/src/provider.rs`).

**board**: a picture the app's screenshot test draws, dark and light, and
compares with its reference in `docs/design/app-screens/`: `Run::Board`
(`clients/app/tests/screenshots/suites.rs`).
Also used for: a session's jobs, `JobBoard` (`sdk/shell-jobs/src/jobs.rs`).

**budget**: the share of the context window a part of a request may use:
`capabilities_core::budget`, every threshold from `WindowPlan`
(`sdk/context-store/src/budget.rs`).
Also used for: a command's foreground time before it becomes a job
(`sdk/shell-jobs/src/jobs.rs`, its module doc).

**bundle**: an agent as built: runner, config, model, registry and
capabilities, `AgentBundle` (`sdk/agent/src/bundle.rs`).
Also used for: the macOS app, `Lulu.app` ("The app bundle",
`CONTRIBUTING.md`).

**capability**: a feature plugged into the agent: a `capability-*` crate
implementing `Capability` (`sdk/capabilities-core/src/capability.rs`), which
offers the others its resources (`provide`) and names its hooks (`hooks`);
the loaded set is `CapabilitySet` (`sdk/agent/src/runtime/capability_set.rs`).
Also used for: `CapabilityContext`, the run's context, which is not a
capability (`sdk/capabilities-core/src/context.rs`).

**client**: a program that drives the SDK: the crates under `clients/`.
Also used for: the editor in ACP (`ConnectionTo<Client>`,
`clients/acp/src/lib.rs`, `ActiveSession::client`); a live model connection
(`sdk/model/src/inference.rs`, `Model::protocol`); an HTTP client
(`sdk/keyed-http`).

**compaction**: replacing old turns with a summary in memory's store:
`CompactionCapability` (`capabilities/compaction/src/capability.rs`), a
`HistoryMaintainer`.
Also used for: the proactive shed of old tool output from one request, which
the compaction capability also does (`sdk/context-store/src/budget.rs`,
its module doc).

**conversation**: a session's messages, kept in memory's store between turns;
`sdk/agent/src/conversation.rs` loads and saves it.
Also used for: a session id, `ActiveSession::conversation`
(`clients/acp/src/lib.rs`).

**engine**: the inference server behind a provider (Ollama, vLLM, OpenAI):
`model::Engine`, chosen by `EngineChoice` (`sdk/model/src/engine.rs`).
Also used for: the redaction engine (`sdk/redaction/src/lib.rs`, its module
doc); `Engine::Anthropic` and `Engine::OpenAi`, also provider names.

**event**: a value the agent sends a frontend: `AgentEvent`
(`sdk/agent/src/session/events.rs`).
Also used for: `RunEvent` (`sdk/agent/src/runtime.rs`); `StreamEvent`
(`sdk/model/src/stream.rs`); a line of `events.jsonl` (`docs/design/sessions.md`
"What a turn did is kept beside the transcript"); a plugin hook point, as in
`HookMode`.

**fixture**: what a test is set up with, named, beside the tests that share
it: a value, a folder, or a long scenario's type with a method for each part,
`TwoWorkspaces` (`clients/app/tests/screenshots/sessions/two_workspaces.rs`).
Also used for: a recorded answer of a server, a `live` fixture
(`docs/design/engines.md`, "Engine profiles").

**flow**: a check of the app's screenshot test that drives the window and
asserts, comparing no picture: `Run::Flow`
(`clients/app/tests/screenshots/suites.rs`).
Also used for: the one path every client takes for an operation,
`capability_skills::ops::run` (`docs/design/architecture.md`, "The crates");
in the app, what changes two parts of a view: a method of the view in a file
of flows, as `clients/app/src/views/shell/closing.rs` (the same section).

**frontend**: a way a person or editor uses lulu: the TUI, ACP, one-shot and
the app (`docs/design/frontends.md` "Every frontend shows a turn the same
way"), all four reading one reducer, `agent::turn::Transcript`.
Also used for: the enum `Frontend`, `Tui` or `App`, which leaves out ACP and
one-shot (`sdk/agent/src/present/provider.rs`).

**gate**: the check a tool call passes before it runs: a `ToolGates` hook
(`sdk/capabilities-core/src/hook_traits.rs`), which answers a `ToolGate`
(`sdk/capabilities-core/src/hooks.rs`).
Also used for: the permission mode, `question::Gate`
(`sdk/agent/src/question.rs`); grounding as a draft gate on answer text
(`docs/design/acp.md`, its opening section); `just verify` (`CONTRIBUTING.md`
"The gates").

**guard**: a check of one kind of argument, from `milo-guards`: `Guard`, shell,
file, secrets or url (`capabilities/permission/src/policy/summary.rs`).
Also used for: a structural fix in the harness for a weak model
(`docs/design/weak-model-guards.md`); a drop guard, `HookStatusGuard`
(`sdk/capabilities-core/src/hook_status.rs`).

**hook**: a point where a capability acts on the run (`before_turn`,
`before_tool`, `after_tool`): a method of a hook trait the capability names
in `Capability::hooks` (`Hooks`, `sdk/capabilities-core/src/hook_traits.rs`).
Also used for: a plugin's hook, a program run at those points, `HookSpec`
(`capabilities/plugins/src/hooks.rs`); and the plugins crate's own `Hooks`, a
plugin's parsed hooks declaration (`capabilities/plugins/src/hooks.rs`), not
the core's `Hooks`.

**job**: a shell command that outlives its call, kept on the session's
`JobBoard` (`sdk/shell-jobs/src/jobs.rs`); a step names its job with
`JobLink` (`sdk/agent/src/turn/job.rs`).

**memory**: the memory capability, which owns sessions and the transcript
store: `MemoryCapability` (`capabilities/memory/src/capability.rs`),
exposing `SessionMemory` (`sdk/context-store/src/memory.rs`).
Also used for: RAM (`LimitSource::Memory`, `sdk/model/src/limits.rs`); an
in-process secret store, `MemoryStore` (`sdk/credential-store/src/lib.rs`).

**mode**: the permission mode, `manual`, `auto` or `bypass`:
`capability_permission::Mode` (`capabilities/permission/src/modes.rs`).
Also used for: how lulu runs, TUI, one-shot or ACP (`docs/configuration.md`
"Command line"); whether a provider form adds or edits, `Mode`
(`sdk/agent/src/provider_form.rs`); how a hook's command runs, `HookMode`
(`capabilities/plugins/src/hooks.rs`).

**model**: the language model a session talks to: `model::Model`
(`sdk/model/src/inference.rs`), chosen by `ModelRef`, a provider and an id
(`sdk/model/src/provider.rs`).
Also used for: the crate `sdk/model`, the whole provider-agnostic interface,
tools and approval included.

**notice**: a line lulu says in its own voice: the `→` row
(`NOTICE`, `sdk/agent/src/present.rs`) and `<lulu_notice>`
(`sdk/agent/src/text.rs`, `user_message`).
Also used for: a macOS notification, `Notice` (`clients/app/src/notify.rs`);
the third-party notices files (`THIRD-PARTY-NOTICES-lulu.md`).

**op**: an operation a frontend sends the agent: `AgentOp`
(`sdk/agent/src/session/ops.rs`).
Also used for: the `ops` modules that manage skills and plugins and answer with
a `Step` (`capabilities/skills/src/ops.rs`); `model_ops`
(`sdk/agent/src/model_ops.rs`) and `provider_ops`
(`sdk/agent/src/provider_ops.rs`).

**op loop**: the agent's loop that takes one op at a time and serves it,
`Agent::serve` and `next_op` (`sdk/agent/src/session.rs`) and `serve_op`
(`sdk/agent/src/session/serving.rs`); an op that arrives while a turn, a
compaction, a revert or a shell run waits is answered by
`Agent::serve_busy_op`, in the same file. It is not the run loop, which
drives one run (`sdk/agent/src/runtime/run_loop.rs`).

**permission**: the policy that decides whether a call runs:
`PermissionCapability` (`capabilities/permission/src/capability.rs`) fills the
approval slot and reads each call with the mode and the guards.
Also used for: the TUI's `/permissions` sheet, which sets the mode only
(`PermissionsSheet`, `clients/cli/src/panels/settings.rs`).

**plugin**: a folder of skills, MCP servers and hooks loaded without a rebuild:
`Plugin` (`capabilities/plugins/src/plugin.rs`); the guide is
`docs/plugins.md`.

**profile**: the agent convention, `agents` (`AGENTS.md`), `claude`
(`CLAUDE.md`) or `off`: `config::Profile`
(`sdk/config/src/schema/profile.rs`).
Also used for: what lulu records about an engine, `EngineProfile`
(`sdk/model/src/engine_profile.rs`).

**project**: a name and the folders a session may work in:
`agent::project::Project` (`sdk/agent/src/project.rs`), recorded as
`ProjectConfig` (`sdk/config/src/schema.rs`).
Also used for: a repository's `.lulu/` folder, as in `ProjectFile`
(`sdk/config/src/loader/project_file.rs`) and `Scope::Project`.

**provider**: a named model endpoint the user configured, `ProviderName`
(`sdk/model/src/provider_name.rs`), over one wire protocol,
`BackendProtocol`, which `GUIDELINES.md` ("Structure") calls a transport.
Also used for: the crate `sdk/providers`, the protocol backends;
`ApprovalProvider` (`sdk/model/src/approval.rs`).

**run**: one pass of the run loop, to an output, a deferral or an incomplete
end: `Runner` and `RunEnd` (`sdk/agent/src/runtime.rs`).
Also used for: a process, `jobs::Run`
(`sdk/shell-jobs/src/jobs.rs`); a finished `!cmd`, `shell::Run`
(`sdk/agent/src/shell.rs`); a run of settled reads, `steps::fold_runs`.

**sandbox**: the OS sandbox a `bash` child runs in: `capability_io::sandbox`,
entered with `sandbox::enter()` (`capabilities/io/src/sandbox.rs`).
Also used for: a separate Lulu home, "a sandbox folder" (`SECURITY.md` "Where
keys live").

**script**: what the ACP tests' fake agent plays for one test, the turn
each prompt is answered with: `Script`
(`clients/acp/src/protocol_tests/script.rs`).
Also used for: a program a shell line runs (`docs/design/approvals.md`,
"Project scripts").

**session**: a saved conversation with an id, owned by the memory capability
(`mint_session_id`, `capabilities/memory/src/identity.rs`).
Also used for: ACP's thread, `ActiveSession`, whose own id may point at another
saved conversation (`clients/acp/src/lib.rs`); the `sessions` crate,
memory's file backend.

**sheet**: a panel drawn over the screen; in the TUI every open panel is one
(`ActivePanel`, `clients/cli/src/panels/active.rs`).
Also used for: the app's popover, `Sheet` (`clients/app/src/popover.rs`);
the app's Settings or Help page, `Sheet`
(`clients/app/src/views/shell/sheet.rs`).

**skill**: a guide in `skills/<name>/SKILL.md` the model loads with
`use_skill`: `Skill`
(`capabilities/skills/src/skill.rs`), `SkillMd`
(`sdk/integrations/src/skill_md.rs`).

**slot**: a mutually exclusive place in the capability set:
`CapabilityKind::Slot` (`sdk/capabilities-core/src/capability.rs`).
Also used for: the app's text size (`Slot`, `clients/app/src/theme.rs`);
where the app paints the running line's critter (`Slot`,
`clients/app/src/views/live_mark.rs`); what the app's picture cache holds for
a size (`Slot`, `clients/app/src/pictures.rs`); the TUI's hint (`Slot`,
`clients/cli/src/keymap.rs`).

**step**: one tool call as a turn shows it, `Block::ToolCall`, or several
folded, `Block::Steps` (`sdk/agent/src/turn/block.rs`).
Also used for: an iteration ("the turn's step limit", `config` in
`docs/design/architecture.md` "The crates"); a form's next action, `Step`
(`capabilities/skills/src/ops.rs`); `EffortStep`, a level of effort;
`LoopStep`, how one iteration of the run loop leaves it, going round again or
ending the run (`sdk/agent/src/runtime/ending.rs`).

**suite**: a named list of the screenshot test's boards and flows that one
selector runs: `Suite` (`clients/app/tests/screenshots/suites.rs`).
Also used for: the bad-model suite, the tests that pin the weak-model guards
(`docs/design/weak-model-guards.md`, its opening paragraph).

**tool**: a function the model can call: `ToolDef` declares it
and `Tool<D>` adds a handler (`sdk/model/src/tool.rs`);
`ToolIdentity` names the canonical ones.
Also used for: a picture in the app's scene, `Tool`
(`clients/app/src/scene.rs`).

**trace**: a conversation's turns as a graph of typed nodes:
`agent::turn::trace::Trace` (`sdk/agent/src/turn/trace.rs`), saved as
`<id>.trace` (`TraceFile`, `sdk/context-store/src/memory.rs`).
Also used for: tracing spans and their export (`sdk/telemetry/src/lib.rs`, its
module doc).

**transcript**: the blocks a frontend shows: `agent::turn::Transcript`
(`sdk/agent/src/turn/transcript.rs`).
Also used for: the stored conversation, "the transcript store"
(`capabilities/memory/src/lib.rs`, its module doc; `TranscriptHit`,
`sdk/context-store/src/memory.rs`).

**turn**: one user message and all that follows to its final answer:
`TurnRequest` and `TurnEnd`, saved as `TurnRecord`
(`sdk/agent/src/conversation.rs`).
Also used for: one `POST /turn` to a stateless host
(`TurnRequest`, `examples/http-host/src/wire.rs`).

**view**: what draws part of the app's window (`clients/app/src/views`): the
window's root, `Shell` (`clients/app/src/views/shell.rs`), and one open
session's, `SessionView` (`clients/app/src/views/mod.rs`).
Also used for: three types named `View`: the sidebar's list
(`clients/app/src/directory.rs`), chat or trace
(`clients/app/src/views/trace/mod.rs`), the trace plane's size
(`clients/app/src/views/trace/geometry.rs`).

**window**: the model's context window: `WindowPlan::window`
(`sdk/context-store/src/budget.rs`).
Also used for: the app's OS window (`docs/design/app/foundations.md` "2. What
the terminal decided, and the window undoes"); a frontend's screen ("The asides
of a window", `Asides`, `sdk/agent/src/aside/card.rs`).

**workspace**: the folder a session works in, `SessionScope::workspace_dirs`
(`sdk/capabilities-core/src/context.rs`), which the capability that anchors
them offers as the `WorkspaceDirs` resource
(`sdk/capabilities-core/src/resources.rs`).
Also used for: the Cargo workspace (`docs/design/architecture.md` "The
layers"); a sidebar group, `Group` (`clients/app/src/directory.rs`).
