# Glossary

What each word means in lulu's docs and code, and the type that carries it.
An "Also used for" line records where the same word names something else, with
a `file:line` example; it records the collision and decides nothing.

**agent**: the loop that drives a model through tools: `Agent` takes ops and
sends events (`sdk/agent/src/session.rs:138`); built, it is an `AgentBundle`.
Also used for: lulu as a whole (`GUIDELINES.md:3`); the model acting through
tools (`README.md:45`); `Profile`, an agent convention
(`sdk/config/src/schema/profile.rs:14`).

**approval**: a person's decision on one tool call, asked while the run waits:
`ApprovalProvider` asks and `ApprovalDecision` answers
(`sdk/model/src/approval.rs:66`, `:30`).
Also used for: `Slot("approval")`, the permission capability's slot
(`capabilities/permission/src/lib.rs:161`).

**backend**: the part behind an interface: the HTTP backends (`sdk/providers`),
io's file system and shell, and memory's store, `BackendKind`
(`capabilities/memory/src/backend/mod.rs:25`).
Also used for: a wire protocol, `BackendProtocol`
(`sdk/model/src/provider.rs:19`).

**budget**: the share of the context window a part of a request may use:
`capabilities_core::budget`, every threshold from `WindowPlan`
(`sdk/capabilities-core/src/budget.rs:227`).
Also used for: a command's foreground time before it becomes a job
(`sdk/capabilities-core/src/jobs.rs:5`).

**bundle**: an agent as built: runner, config, model, registry and
capabilities, `AgentBundle` (`sdk/agent/src/bundle.rs:164`).
Also used for: the macOS app, `Lulu.app` ("The app bundle",
`CONTRIBUTING.md:72`).

**capability**: a feature plugged into the agent: a `capability-*` crate
implementing `Capability` (`sdk/capabilities-core/src/capability.rs:443`); the
loaded set is `CapabilitySet` (`sdk/agent/src/runtime/capability_set.rs:25`).
Also used for: `CapabilityContext`, the run's context, which is not a
capability (`sdk/capabilities-core/src/context.rs:87`).

**client**: a program that drives the SDK: the crates under `clients/`.
Also used for: the editor in ACP (`ConnectionTo<Client>`,
`clients/acp/src/lib.rs:103`); a live model connection
(`sdk/model/src/inference.rs:159`); an HTTP client (`sdk/keyed-http`).

**compaction**: replacing old turns with a summary in memory's store:
`CompactionCapability` (`capabilities/compaction/src/lib.rs:31`), a
`HistoryMaintainer`.
Also used for: the proactive shed of old tool output from one request, which
the compaction capability also does (`sdk/capabilities-core/src/budget.rs:18`).

**conversation**: a session's messages, kept in memory's store between turns;
`sdk/agent/src/conversation.rs` loads and saves it.
Also used for: a session id, `ActiveSession::conversation`
(`clients/acp/src/lib.rs:106`).

**engine**: the inference server behind a provider (Ollama, vLLM, OpenAI):
`model::Engine` (`sdk/model/src/engine.rs:16`), chosen by `EngineChoice`
(`:126`).
Also used for: the redaction engine (`sdk/redaction/src/lib.rs:1`);
`Engine::Anthropic` and `Engine::OpenAi`, also provider names.

**event**: a value the agent sends a frontend: `AgentEvent`
(`sdk/agent/src/session/events.rs:9`).
Also used for: `RunEvent` (`sdk/agent/src/runtime.rs:124`); `StreamEvent`
(`sdk/model/src/stream.rs:25`); a line of `events.jsonl`
(`docs/design/sessions.md:670`); a plugin hook point, as in `HookMode`.

**frontend**: a way a person or editor uses lulu: the TUI, ACP, one-shot and
the app (`docs/design/frontends.md:5`), all four reading one reducer,
`agent::turn::Transcript`.
Also used for: the enum `Frontend`, `Tui` or `App`, which leaves out ACP and
one-shot (`sdk/agent/src/present.rs:2753`).

**gate**: the check a tool call passes before it runs: `ToolGate`
(`sdk/capabilities-core/src/hooks.rs:109`).
Also used for: the permission mode, `question::Gate`
(`sdk/agent/src/question.rs:87`); grounding as a draft gate on answer text
(`docs/design/acp.md:19`); `just verify` (`CONTRIBUTING.md:35`).

**guard**: a check of one kind of argument, from `milo-guards`: `Guard`, shell,
file, secrets or url (`capabilities/permission/src/policy/summary.rs:23`).
Also used for: a structural fix in the harness for a weak model
(`docs/design/weak-model-guards.md:1`); a drop guard, `HookStatusGuard`
(`sdk/capabilities-core/src/hook_status.rs:78`).

**hook**: a point where a capability acts on the run (`before_turn`,
`before_tool`, `after_tool`): a method of `Capability`
(`sdk/capabilities-core/src/capability.rs:443`).
Also used for: a plugin's hook, a program run at those points, `HookSpec`
(`capabilities/plugins/src/hooks.rs:111`).

**job**: a shell command that outlives its call, kept on the session's
`JobBoard` (`sdk/capabilities-core/src/jobs.rs:701`); a step names its job with
`JobLink` (`sdk/agent/src/turn/job.rs:51`).

**memory**: the memory capability, which owns sessions and the transcript
store: `MemoryCapability` (`capabilities/memory/src/capability.rs:51`),
exposing `SessionMemory` (`sdk/capabilities-core/src/memory.rs:383`).
Also used for: RAM (`LimitSource::Memory`, `sdk/model/src/limits.rs:12`); an
in-process secret store, `MemoryStore` (`sdk/credential-store/src/lib.rs:286`).

**mode**: the permission mode, `manual`, `auto` or `bypass`:
`capability_permission::Mode` (`capabilities/permission/src/modes.rs:45`).
Also used for: how lulu runs, TUI, one-shot or ACP (`README.md:183`); whether a
provider form adds or edits, `Mode` (`sdk/agent/src/provider_form.rs:465`); how
a hook's command runs, `HookMode` (`capabilities/plugins/src/hooks.rs:101`).

**model**: the language model a session talks to: `model::Model`
(`sdk/model/src/inference.rs:156`), chosen by `ModelRef`, a provider and an id
(`sdk/model/src/provider.rs:112`).
Also used for: the crate `sdk/model`, the whole provider-agnostic interface,
tools and approval included.

**notice**: a line lulu says in its own voice: the `→` row
(`sdk/agent/src/present.rs:23`) and `<lulu_notice>`
(`sdk/agent/src/text.rs:12`).
Also used for: a macOS notification, `Notice` (`clients/app/src/notify.rs:78`);
the third-party notices files (`THIRD-PARTY-NOTICES-lulu.md`).

**op**: an operation a frontend sends the agent: `AgentOp`
(`sdk/agent/src/session/ops.rs:18`).
Also used for: the `ops` modules that manage skills and plugins and answer with
a `Step` (`capabilities/skills/src/ops.rs:1`); `model_ops` and `provider_ops`
(`sdk/agent/src/model_ops.rs`).

**permission**: the policy that decides whether a call runs:
`PermissionCapability` (`capabilities/permission/src/lib.rs:111`) fills the
approval slot and reads each call with the mode and the guards.
Also used for: the TUI's `/permissions` sheet, which sets the mode only
(`PermissionsSheet`, `clients/cli/src/panels/settings.rs:30`).

**plugin**: a folder of skills, MCP servers and hooks loaded without a rebuild:
`Plugin` (`capabilities/plugins/src/plugin.rs:82`); the guide is
`docs/plugins.md`.

**profile**: the agent convention, `agents` (`AGENTS.md`), `claude`
(`CLAUDE.md`) or `off`: `config::Profile`
(`sdk/config/src/schema/profile.rs:16`).
Also used for: what lulu records about an engine, `EngineProfile`
(`sdk/model/src/engine_profile.rs:171`).

**project**: a name and the folders a session may work in:
`agent::project::Project` (`sdk/agent/src/project.rs:31`), recorded as
`ProjectConfig` (`sdk/config/src/schema.rs:254`).
Also used for: a repository's `.lulu/` folder, as in `ProjectFile`
(`sdk/config/src/loader/project_file.rs:21`) and `Scope::Project`.

**provider**: a named model endpoint the user configured, `ProviderName`
(`sdk/model/src/provider_name.rs:23`), over one wire protocol,
`BackendProtocol`, which `GUIDELINES.md:41` calls a transport.
Also used for: the crate `sdk/providers`, the protocol backends;
`ApprovalProvider` (`sdk/model/src/approval.rs:66`).

**run**: one pass of the run loop, to an output, a deferral or an incomplete
end: `Runner` (`sdk/agent/src/runtime.rs:685`), `RunEnd` (`:574`).
Also used for: a process, `jobs::Run`
(`sdk/capabilities-core/src/jobs.rs:259`); a finished `!cmd`, `shell::Run`
(`sdk/agent/src/shell.rs:266`); a run of settled reads, `steps::fold_runs`.

**sandbox**: the OS sandbox a `bash` child runs in: `capability_io::sandbox`,
entered with `sandbox::enter()` (`capabilities/io/src/sandbox.rs:82`).
Also used for: a separate Lulu home ("Running an agent in a sandbox",
`README.md:520`).

**session**: a saved conversation with an id, owned by the memory capability
(`mint_session_id`, `capabilities/memory/src/identity.rs`).
Also used for: ACP's thread, `ActiveSession`, whose own id may point at another
saved conversation (`clients/acp/src/lib.rs:101`); the `sessions` crate,
memory's file backend.

**sheet**: a panel drawn over the screen; in the TUI every open panel is one
(`ActivePanel`, `clients/cli/src/panels/active.rs:20`).
Also used for: the app's popover, `Sheet` (`clients/app/src/popover.rs:192`);
the app's Settings or Help page, `Sheet`
(`clients/app/src/views/shell/sheet.rs:94`).

**skill**: a `SKILL.md` guide the model loads with `use_skill`: `Skill`
(`capabilities/skills/src/skill.rs:44`), `SkillMd`
(`sdk/capabilities-core/src/skill_md.rs:44`).

**slot**: a mutually exclusive place in the capability set:
`CapabilityKind::Slot` (`sdk/capabilities-core/src/capability.rs:115`).
Also used for: the app's text size (`clients/app/src/theme.rs:633`) and open
session (`clients/app/src/views/shell.rs:130`); the TUI's hint
(`clients/cli/src/keymap.rs:895`).

**step**: one tool call as a turn shows it, `Block::ToolCall`, or several
folded, `Block::Steps` (`sdk/agent/src/turn/block.rs:146`, `:166`).
Also used for: an iteration ("the turn's step limit",
`docs/design/architecture.md:221`); a form's next action, `Step`
(`capabilities/skills/src/ops.rs:168`); `EffortStep`, a level of effort.

**tool**: a function the model can call: `ToolDef` declares it
(`sdk/model/src/tool.rs:9`) and `Tool<D>` adds a handler (`:269`);
`ToolIdentity` names the canonical ones.
Also used for: a picture in the app's scene, `Tool`
(`clients/app/src/scene.rs:64`).

**trace**: a conversation's turns as a graph of typed nodes:
`agent::turn::trace::Trace` (`sdk/agent/src/turn/trace.rs:116`), saved as
`<id>.trace` (`TraceFile`, `sdk/capabilities-core/src/memory.rs:252`).
Also used for: tracing spans and their export (`sdk/telemetry/src/lib.rs:1`).

**transcript**: the blocks a frontend shows: `agent::turn::Transcript`
(`sdk/agent/src/turn/transcript.rs:184`).
Also used for: the stored conversation, "the transcript store"
(`capabilities/memory/src/lib.rs:7`, `TranscriptHit`,
`sdk/capabilities-core/src/memory.rs:78`).

**turn**: one user message and all that follows to its final answer:
`TurnRequest` (`sdk/agent/src/conversation.rs:128`), `TurnEnd` (`:157`), saved
as `TurnRecord` (`:223`).
Also used for: one `POST /turn` to a stateless host
(`examples/http-host/src/wire.rs:20`).

**view**: what draws part of the app's window (`clients/app/src/views`).
Also used for: three types named `View`: the sidebar's list
(`clients/app/src/directory.rs:599`), chat or trace
(`clients/app/src/views/trace/mod.rs:68`), the trace plane's size
(`clients/app/src/views/trace/geometry.rs:1006`).

**window**: the model's context window: `WindowPlan::window`
(`sdk/capabilities-core/src/budget.rs:228`).
Also used for: the app's OS window (`docs/design/app.md:39`); a frontend's
screen ("The asides of a window", `sdk/agent/src/aside/card.rs:45`).

**workspace**: the folder a session works in, `workspace_dirs`
(`sdk/capabilities-core/src/context.rs:190`).
Also used for: the Cargo workspace (`docs/design/architecture.md:9`); a sidebar group,
`Group` (`clients/app/src/directory.rs:83`); a session's view in the app,
`Workspace` (`docs/design/architecture.md:198`).
