# Glossary

What each word means in lulu's docs and code, and the type that carries it.
An "Also used for" line records where the same word names something else, with
an example cited by file and symbol or heading (never a line number, which
moves with every edit); it records the collision and decides nothing. The
list only shrinks, and a type named a headword outside the files its entry
cites is counted too (`clients/cli/tests/code_standard/glossary.rs`).

**agent**: the loop that drives a model through tools: `Agent` takes ops and
sends events (`sdk/agent/src/op_loop.rs`); built, it is an `AgentBundle`.
Also used for: lulu as a whole (`GUIDELINES.md`, its opening paragraph);
`Profile`, an agent convention (`sdk/config/src/schema/profile.rs`).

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
compares with its reference in `clients/app/tests/screens/`: `Run::Board`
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
the loaded set is `CapabilitySet` (`sdk/agent/src/run/hooks.rs`).
Also used for: `CapabilityContext`, the run's context, which is not a
capability (`sdk/capabilities-core/src/context.rs`).

**client**: a program that drives the SDK: the crates under `clients/`.
Also used for: the editor in ACP (`ConnectionTo<Client>`,
`clients/acp/src/threads.rs`, `ActiveSession::client`); a live model connection
(`sdk/model/src/inference.rs`, `Model::protocol`); an HTTP client
(`sdk/keyed-http`).

**compaction**: replacing old turns with a summary in memory's store:
`CompactionCapability` (`capabilities/compaction/src/capability.rs`), a
`HistoryMaintainer`.
Also used for: the proactive shed of old tool output from one request, which
the compaction capability also does (`sdk/context-store/src/budget.rs`,
its module doc).

**conversation**: a session's messages, kept in memory's store between turns;
`sdk/agent/src/conversation.rs` loads and saves it, and the app holds the
current session's as `Conversation`
(`clients/app/src/session_data/conversation.rs`).
Also used for: a session id, `ActiveSession::conversation`
(`clients/acp/src/threads.rs`).

**engine**: the inference server behind a provider (Ollama, vLLM, OpenAI):
`model::Engine`, chosen by `EngineChoice` (`sdk/model/src/engine.rs`).
Also used for: the redaction engine (`sdk/redaction/src/lib.rs`, its module
doc); `Engine::Anthropic` and `Engine::OpenAi`, also provider names.

**event**: a value the agent sends a frontend: `AgentEvent`
(`sdk/agent/src/op_loop/events.rs`).
Also used for: `RunEvent` (`sdk/agent/src/run/event.rs`); `StreamEvent`
(`sdk/model/src/stream.rs`); a line of `events.jsonl`
(`sdk/context-store/src/memory.rs`); a plugin hook point, as in
`HookMode`.

**fixed line**: a line a text had already said three times, which the chorus
and the template bar count: `StaleMeter`
(`sdk/agent/src/run/stream/stale_meter.rs`).

**fixture**: what a test is set up with, named, beside the tests that share
it: a value, a folder, or a long scenario's type with a method for each part,
`TwoWorkspaces` (`clients/app/tests/screenshots/sessions/two_workspaces.rs`).
Also used for: a recorded answer of a server, a `live` fixture
(`sdk/providers/tests/fixtures/engines/`).

**flow**: a check of the app's screenshot test that drives the window and
asserts, comparing no picture: `Run::Flow`
(`clients/app/tests/screenshots/suites.rs`).
Also used for: the one path every client takes for an operation,
`capability_skills::ops::run` (`capabilities/skills/src/ops.rs`);
in the app, what changes two parts of a view: a method of the view in a file
of flows, as `clients/app/src/views/shell/closing.rs`.

**frontend**: a way a person or editor uses lulu: the TUI, ACP, one-shot and
the app (`docs/architecture.md` "Frontends"), all four reading one reducer, `agent::turn::Transcript`.

**gate**: the check a tool call passes before it runs: a `ToolGates` hook
(`sdk/capabilities-core/src/hooks/hook_traits.rs`), which answers a `ToolGate`
(`sdk/capabilities-core/src/hooks/hook_values.rs`).
Also used for: grounding as a draft gate on answer text
(`capabilities/grounding/src/rules.rs`); `just verify` (`CONTRIBUTING.md`
"The gates").

**guard**: a check of one kind of argument, from `milo-guards`: `Guard`, shell,
file, secrets or url (`capabilities/permission/src/policy/summary.rs`).
Also used for: a structural fix in the harness for a weak model
(`docs/architecture.md`, "Weak-model guards"); a drop guard, `HookStatusGuard`
(`sdk/capabilities-core/src/hooks/hook_status.rs`).

**hole**: a place in a template that what varies fills: in a skeleton, a run
of spaced words said fewer than three times, and numbers, `Skeleton`
(`sdk/agent/src/run/stream/stale_meter/template.rs`); in a tool's label, a `{key}` filled
from the call's arguments, `ToolTarget` (`sdk/model/src/tool_display.rs`).

**hook**: a point where a capability acts on the run (`before_turn`,
`before_tool`, `after_tool`): a method of a hook trait the capability names
in `Capability::hooks` (`Hooks`, `sdk/capabilities-core/src/hooks/hook_traits.rs`).
Also used for: a plugin's hook, a program run at those points, `HookSpec`,
which a plugin declares in its `PluginHooks`
(`capabilities/plugins/src/hooks.rs`).

**install plan**: what installing a plugin would do, shown before anyone
agrees to it, with the question that follows: `InstallPlan`
(`capabilities/plugins/src/install/plan.rs`).

**iteration**: one request of the run loop and what its reply leads to (a
tool batch, a finish call, a text answer, a retry): `iteration_stages`
(`sdk/agent/src/run/driver.rs`) runs its stages in order, and each goes on or
leaves the loop with a `LoopNext` (`sdk/agent/src/run/close.rs`). The config's
`max_iterations` bounds a run, and a hook reads which iteration it is in from
`RunScope` (`sdk/capabilities-core/src/context.rs`).

**job**: a shell command that outlives its call, kept on the session's
`JobBoard` (`sdk/shell-jobs/src/jobs.rs`); a step names its job with
`JobLink` (`sdk/agent/src/turn/job.rs`).

**memory**: the memory capability, which owns sessions and the transcript
store: `MemoryCapability` (`capabilities/memory/src/capability.rs`),
exposing `SessionMemory` (`sdk/context-store/src/memory.rs`).
Also used for: RAM (`LimitSource::Memory`, `sdk/model/src/limits.rs`); an
in-process secret store, `MemoryStore`
(`sdk/credential-store/src/memory_store.rs`).

**mode**: the permission mode, `manual`, `auto` or `bypass`:
`capability_permission::Mode` (`capabilities/permission/src/modes.rs`).
Also used for: how lulu runs, TUI, one-shot or ACP (`docs/configuration.md`
"Command line"); how a hook's command runs, `HookMode`
(`capabilities/plugins/src/hooks.rs`).

**model**: the language model a session talks to: `model::Model`
(`sdk/model/src/inference.rs`), chosen by `ModelRef`, a provider and an id
(`sdk/model/src/provider.rs`).
Also used for: the crate `sdk/model`, the whole provider-agnostic interface,
tools and approval included.

**notice**: a line lulu says in its own voice: the `→` row
(`NOTICE`, `sdk/agent/src/present.rs`) and `<lulu_notice>`
(`sdk/agent/src/present/text.rs`, `user_message`).
Also used for: the third-party notices files (`THIRD-PARTY-NOTICES-lulu.md`).

**op**: an operation a frontend sends the agent: `AgentOp`
(`sdk/agent/src/op_loop/ops.rs`).
Also used for: the `ops` modules that manage skills and plugins and answer with
a `SkillFormNext` (`capabilities/skills/src/ops.rs`) or a `PluginFormNext`
(`capabilities/plugins/src/ops.rs`); `model_ops`
(`sdk/agent/src/settings/model_ops.rs`) and `provider_ops`
(`sdk/agent/src/settings/provider_ops.rs`).

**op loop**: the agent's loop that takes one op at a time and serves it,
`Agent::serve` and `next_op` (`sdk/agent/src/op_loop.rs`) and `serve_op`
(`sdk/agent/src/op_loop/serving.rs`); an op that arrives while a turn, a
compaction, a revert or a shell run waits is answered by
`Agent::serve_busy_op`, in the same file. It is not the run loop, which
drives one run (`sdk/agent/src/run/driver.rs`).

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
`agent::commands::project::Project` (`sdk/agent/src/commands/project.rs`), recorded as
`ProjectConfig` (`sdk/config/src/schema/project_config.rs`).
Also used for: a repository's `.lulu/` folder, as in `ProjectFile`
(`sdk/config/src/loader/project_file.rs`) and `Scope::Project`.

**provider**: a named model endpoint the user configured, `ProviderName`
(`sdk/model/src/provider_name.rs`), over one wire protocol,
`BackendProtocol`, which `GUIDELINES.md` ("Structure") calls a transport.
Also used for: the crate `sdk/providers`, the protocol backends;
`ApprovalProvider` (`sdk/model/src/approval.rs`).

**release commit**: the commit a registry says one release of a plugin is,
which is what gets installed: `ReleaseCommits`
(`capabilities/plugins/src/registry/release_commits.rs`).

**run**: one pass of the run loop, to an output, a deferral or an incomplete
end: `Runner` (`sdk/agent/src/run/api.rs`) and `RunEnd` (`sdk/agent/src/run.rs`).
Also used for: a finished `!cmd`, `commands::shell::ShellRun`
(`sdk/agent/src/commands/shell.rs`); a run of settled reads, `steps::fold_runs`.

**sandbox**: the OS sandbox a `bash` child runs in: `capability_io::sandbox`,
entered with `sandbox::enter()` (`capabilities/io/src/sandbox.rs`).
Also used for: a separate Lulu home, "a sandbox folder" (`SECURITY.md` "Where
keys live").

**script**: what the ACP tests' fake agent plays for one test, the turn
each prompt is answered with: `Script`
(`clients/acp/src/protocol_tests/script.rs`).
Also used for: a program a shell line runs (`capabilities/permission/src/policy/scripts.rs`).

**session**: a saved conversation with an id, owned by the memory capability
(`mint_session_id`, `capabilities/memory/src/identity.rs`).
Also used for: ACP's thread, `ActiveSession`, whose own id may point at another
saved conversation (`clients/acp/src/threads.rs`); the `sessions` crate,
memory's file backend.

**sheet**: a panel drawn over the screen; in the TUI every open panel is one
(`ActivePanel`, `clients/cli/src/panels/active.rs`), each drawn as a `Sheet`
(`clients/cli/src/panels/sheet.rs`).
Also used for: the app's popover, `PopoverSheet`
(`clients/app/src/session_data/popover_rows.rs`); the app's Settings or Help
page, `ShownSheet` (`clients/app/src/views/shell/sheet.rs`).

**skeleton**: what is left of a line when its holes are blank: its other
spaced words, in their order, `Skeleton`
(`sdk/agent/src/run/stream/stale_meter/template.rs`).

**skill**: a guide in `skills/<name>/SKILL.md` the model loads with
`use_skill`: `Skill`
(`capabilities/skills/src/skill.rs`), `SkillMd`
(`sdk/integrations/src/skill_md.rs`).

**slot**: a mutually exclusive place in the capability set:
`CapabilityKind::Slot` (`sdk/capabilities-core/src/capability.rs`).

**spaced word**: the characters of a line that whitespace sets apart, without
the marks around them (a path or a hyphenated name is one), or one character of
a script written without spaces: `SpacedWord`
(`sdk/agent/src/run/stream/stale_meter/template.rs`).

**stale meter**: the reader of a stream's words that says when it has
stopped saying anything new, on four bars: a streak (a hundred words in a row
that close a gram of four words said four times already), a tally (a gram
already said three times raises it and any other gram lowers it), a chorus
(a line of three words or more already said three times raises it, and a line
never said before, of any length, lowers it) and a template bar (a template line
after a fixed line raises its own skeleton's score, a new line that is no
template line lowers each, and the bar is reached by one skeleton's or by a
quarter of all of theirs together): `StaleMeter`
(`sdk/agent/src/run/stream/stale_meter.rs`). A thought's meter cuts at any bar;
a reply's only records.

**step**: one tool call as a turn shows it, `Block::ToolCall`, or several
folded, `Block::Steps` (`sdk/agent/src/turn/block.rs`).
Also used for: `EffortStep`, a level of effort.

**suite**: a named list of the screenshot test's boards and flows that one
selector runs: `Suite` (`clients/app/tests/screenshots/suites.rs`).
Also used for: the bad-model suite, the tests that pin the weak-model guards
(`sdk/agent/src/run/tests/bad_model.rs`).

**template line**: a line said fewer than three times whose skeleton the text
had already said three times, which the template bar counts: `StaleMeter`
(`sdk/agent/src/run/stream/stale_meter.rs`).

**thought watch**: what reads a stream's thinking for a loop: the exact rule
(the reply's watch too, `RepeatWatch`), the stale meter and the wordless run:
`ThoughtWatch` (`sdk/agent/src/run/stream/thought_watch.rs`).

**tool**: a function the model can call: `ToolDef` declares it
and `Tool<D>` adds a handler, a `ToolFn` (`sdk/model/src/tool.rs`);
`ToolIdentity` names the canonical ones.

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
(`sdk/agent/src/conversation/turn_record.rs`).
Also used for: one `POST /turn` to a stateless host
(`TurnRequest`, `examples/http-host/src/wire.rs`).

**view**: what draws part of the app's window (`clients/app/src/views`): the
window's root, `Shell` (`clients/app/src/views/shell.rs`), and one open
session's, `SessionView` (`clients/app/src/views/session/mod.rs`).

**window**: the model's context window: `WindowPlan::window`
(`sdk/context-store/src/budget.rs`).
Also used for: the app's OS window (`clients/app/src/window_data/window_state.rs`).

**workspace**: the folder a session works in, `SessionScope::workspace_dirs`
(`sdk/capabilities-core/src/context.rs`), which the capability that anchors
them offers as the `WorkspaceDirs` resource
(`sdk/capabilities-core/src/resources.rs`).
Also used for: the Cargo workspace (`docs/architecture.md` "The
layers"); a sidebar group, `WorkspaceGroup`
(`clients/app/src/window_data/directory.rs`).
