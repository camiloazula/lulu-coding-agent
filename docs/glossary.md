# Glossary

What each word means in lulu's docs and code, the type that carries it, and where one word names more than one thing.
An "Also used for" line records a collision with a `file:line` example. It does not decide a rename.

One word, one meaning. A new word that names something already here uses this name; a word used for something else gets an entry or a new word.

**agent**: the loop that drives a model through tools, and the `Agent` that
takes ops and sends events (`sdk/agent/src/session.rs:138`). The crate is
`sdk/agent`; the built agent is `AgentBundle`.
Also used for: lulu as a whole ("The agent holds no session",
`sdk/agent/src/session.rs:133`); the model ("The model's commands",
`GUIDELINES.md:91`); `Profile` ("An agent convention profile",
`sdk/config/src/schema/profile.rs:14`).

**approval**: a person's decision on one tool call, asked while the run waits.
`ApprovalProvider` asks, `ApprovalDecision` answers
(`sdk/model/src/approval.rs:66`, `:30`); the agent relays `ApprovalAnswer`
(`sdk/agent/src/session/ops.rs:288`).
Also used for: the slot `Slot("approval")` (`docs/design/approvals.md:3`).

**backend**: the part behind an interface. Four families: the HTTP backends in
`sdk/providers`; io's file system and shell backend (`capabilities/io`);
memory's store, `BackendKind` (`capabilities/memory/src/backend`); the
`sessions` crate (`capabilities/sessions/src/lib.rs:1`).
Also used for: a wire protocol, `BackendProtocol` (`sdk/model/src/provider.rs:19`).

**budget**: the share of the context window a part of a request may use.
`capabilities_core::budget` (`sdk/capabilities-core/src/budget.rs`); every
threshold comes from `WindowPlan` (`:227`).
Also used for: a command's foreground budget before it becomes a job
(`sdk/capabilities-core/src/jobs.rs:5`).

**bundle**: an agent as built: runner, config, model, registry, capabilities.
`AgentBundle` (`sdk/agent/src/bundle.rs:164`).
Also used for: the macOS app, `Lulu.app` (`CONTRIBUTING.md`, "The app bundle").

**capability**: a feature plugged into the agent: a `capability-*` crate
implementing `Capability` (`sdk/capabilities-core/src/capability.rs:443`).
The loaded set is `CapabilitySet` (`sdk/agent/src/runtime/capability_set.rs:25`).
Also used for: `CapabilityContext`, the run's context, which is not a
capability (`sdk/capabilities-core/src/context.rs:87`).

**client**: a program that drives the SDK: the crates under `clients/`.
Also used for: the editor in ACP (`ConnectionTo<Client>`,
`clients/acp/src/lib.rs:103`); a live model connection
(`sdk/model/src/inference.rs:159`); an HTTP client (`sdk/keyed-http`).

**compaction**: replacing old turns with a summary in memory's store.
`CompactionCapability` (`capabilities/compaction/src/lib.rs:31`) behind
`HistoryMaintainer` (`sdk/capabilities-core/src/history_maintenance.rs:177`).
Also used for: shedding old tool output from one request, which lives in
`budget` and is not compaction (`sdk/capabilities-core/src/budget.rs:1`).

**conversation**: a session's messages, kept in memory's store between turns.
The layer that loads and saves it is `sdk/agent/src/conversation.rs`.
Also used for: a session id (`ActiveSession::conversation`,
`clients/acp/src/lib.rs:106`); the app's per-session view state,
`Conversation` (`clients/app/src/conversation.rs:42`).

**engine**: the inference server behind a provider (Ollama, vLLM, OpenAI).
`model::Engine` (`sdk/model/src/engine.rs:16`), chosen by `EngineChoice` (`:126`).
Also used for: the redaction engine (`sdk/redaction/src/lib.rs:1`); the
variants `Engine::Anthropic` and `Engine::OpenAi`, which are also providers.

**event**: a value the agent sends out: `AgentEvent`
(`sdk/agent/src/session/events.rs:9`).
Also used for: `RunEvent`, from the run loop (`sdk/agent/src/runtime.rs:124`);
`StreamEvent`, a piece of a model reply (`sdk/model/src/stream.rs:25`); a
line of `events.jsonl` (`docs/design/sessions.md:670`); a plugin hook point
("One process per event", `capabilities/plugins/src/hooks.rs:102`).

**frontend**: a way a person or editor uses lulu: TUI, ACP, one-shot and the
app (`docs/design/frontends.md:5`). All four read one reducer, `agent::turn`.
Also used for: the enum `Frontend { Tui, App }`, which leaves out ACP and
one-shot (`sdk/agent/src/present.rs:2753`).

**gate**: the check a tool call passes before it runs: `ToolGate`
(`sdk/capabilities-core/src/hooks.rs:109`).
Also used for: the permission mode, `question::Gate`
(`sdk/agent/src/question.rs:87`); a plugin's refusal, `GateRefusal`
(`capabilities/plugins/src/hooks.rs:270`); grounding's read-before-edit gates
(`capabilities/grounding/src/lib.rs:20`); ACP's draft gate
(`docs/design/acp.md:19`); `just verify` (`CONTRIBUTING.md:30`).

**guard**: a check of one kind of argument: `Guard` (shell, file, secrets,
url; `capabilities/permission/src/policy/summary.rs:23`), from `milo-guards`.
Also used for: a weak-model guard, a structural fix (`docs/design/weak-model-guards.md:1`);
`GuardedKind`, an argument kind a tool declares (`sdk/model/src/tool.rs:84`);
a drop guard, `HookStatusGuard` (`sdk/capabilities-core/src/hook_status.rs:78`).

**hook**: a point where a capability acts on the run (`before_turn`,
`before_tool`, `after_tool`): a method of `Capability`
(`sdk/capabilities-core/src/capability.rs:443`).
Also used for: a plugin's hook, a program run at the same points (`HookSpec`,
`capabilities/plugins/src/hooks.rs:111`); the "a hook is running" word,
`HookStatus` (`sdk/capabilities-core/src/hook_status.rs:26`).

**job**: a shell command that outlives its call, kept on the session's
`JobBoard` (`sdk/capabilities-core/src/jobs.rs:701`).
Also used for: the step it belongs to, `JobLink` (`sdk/agent/src/turn/job.rs:51`).

**memory**: the memory capability: it owns sessions and the transcript store.
`MemoryCapability` (`capabilities/memory/src/capability.rs:51`), exposing
`SessionMemory` (`sdk/capabilities-core/src/memory.rs:383`).
Also used for: RAM (`docs/design/engines.md:39`, `LimitSource::Memory`,
`sdk/model/src/limits.rs:12`); the memory file backend, `FileMemory`
(`capabilities/memory/src/lib.rs:38`, `docs/backlog.md:904`); a secret store,
`MemoryStore` (`sdk/credential-store/src/lib.rs:286`); recall of past turns
(`capabilities/memory/src/lib.rs:18`).

**mode**: the permission mode, `manual`, `auto` or `bypass`:
`capability_permission::Mode` (`capabilities/permission/src/modes.rs:45`).
Also used for: how lulu runs, TUI, one-shot or ACP (`README.md:183`); a
provider form's new or edit state (`sdk/agent/src/provider_form.rs:465`); how
a hook runs, `HookMode` (`capabilities/plugins/src/hooks.rs:101`).

**model**: the language model a session talks to: the trait `model::Model`
(`sdk/model/src/inference.rs:156`), chosen by `ModelRef`, a provider and an id
(`sdk/model/src/provider.rs:112`).
Also used for: the crate `sdk/model`; a model's settings, `ModelSettings`
(`sdk/model/src/settings.rs:54`); what lulu knows of one, `ModelFacts`
(`sdk/agent/src/model_facts.rs:62`) and `ModelInfo`
(`sdk/providers/src/context_window.rs:39`).

**notice**: a line lulu says in its own voice: the `→` row
(`sdk/agent/src/present.rs:23`) and `<lulu_notice>` (`sdk/agent/src/text.rs:12`).
Also used for: a macOS notification, `Notice` (`clients/app/src/notify.rs:78`);
the third-party notices files (`THIRD-PARTY-NOTICES-lulu.md`).

**op**: an operation a frontend sends the agent: `AgentOp`
(`sdk/agent/src/session/ops.rs:18`).
Also used for: the `ops` modules that manage skills and plugins and answer
with a `Step` (`capabilities/skills/src/ops.rs:1`); `model_ops` and
`provider_ops` (`sdk/agent/src/model_ops.rs`).

**permission**: the policy that decides whether a call runs.
`PermissionCapability` (`capabilities/permission/src/lib.rs:111`) holds the
approval slot, the modes and the guards.
Also used for: the TUI's `/permissions` sheet, which sets the mode only
(`PermissionsSheet`, `clients/cli/src/panels/settings.rs:30`).

**plugin**: a folder of skills, MCP servers and hooks loaded without a
rebuild: `Plugin` (`capabilities/plugins/src/plugin.rs:82`); the guide is
`docs/plugins.md`.
Also used for: a plugin's place, `Scope` global or project
(`capabilities/plugins/src/plugin.rs:13`).

**profile**: the agent convention: `agents` (`AGENTS.md`), `claude`
(`CLAUDE.md`) or `off`: `config::Profile` (`sdk/config/src/schema/profile.rs:16`).
Also used for: what lulu records about an engine, `EngineProfile`
(`sdk/model/src/engine_profile.rs:171`).

**project**: a name and the folders a session may work in, a primary and other
sources: `agent::project::Project` (`sdk/agent/src/project.rs:31`); the user's
record is `ProjectConfig` (`sdk/config/src/schema.rs:254`).
Also used for: a repository's own `.lulu/config.yaml`, "a project's config"
(`README.md:649`, `ProjectFile`, `sdk/config/src/loader/project_file.rs:21`),
which is not a `projects:` entry; the codebase ("what the project IS",
`capabilities/workspace-context/src/lib.rs:7`); `Scope::Project`
(`capabilities/plugins/src/plugin.rs:17`).

**provider**: a named model endpoint the user configured, over one wire
protocol: `ProviderName` (`sdk/model/src/provider_name.rs:23`),
`ProviderConfig` (`sdk/config/src/schema/provider.rs:11`); the protocol is
`BackendProtocol` (`sdk/model/src/provider.rs:19`).
Also used for: a transport (`GUIDELINES.md:46`) and a wire protocol
(`docs/design/model-ref.md:8`), two words for one idea; the crate
`sdk/providers`; `ApprovalProvider` (`sdk/model/src/approval.rs:66`).

**run**: one pass of the run loop, from a request to an output, a deferral or
an incomplete end: `Runner` (`sdk/agent/src/runtime.rs:685`), `RunEnd` (`:574`);
its id is `CapabilityContext::run_id` (`sdk/capabilities-core/src/context.rs:94`).
Also used for: a spawned process with kept output, `jobs::Run`
(`sdk/capabilities-core/src/jobs.rs:259`); a finished `!cmd`, `shell::Run`
(`sdk/agent/src/shell.rs:266`); the app's `RunLine`
(`clients/app/src/views/run_line.rs:90`); `steps::fold_runs`
(`docs/design/frontends.md:185`).

**sandbox**: the OS sandbox a `bash` child runs in: `capability_io::sandbox`
(`capabilities/io/src/sandbox.rs`), entered with `sandbox::enter()` (`:82`).
Also used for: a separate Lulu home ("Running an agent in a sandbox",
`README.md:520`); the example slot `Slot("sandbox")`
(`sdk/capabilities-core/src/capability.rs:119`); `SandboxedSpawn`, for a
plugin's server (`sdk/capabilities-core/src/plugin_mcp_servers.rs:134`).

**session**: a saved conversation with an id, owned by the memory capability
(`mint_session_id`, `capabilities/memory/src/identity.rs`).
Also used for: per-session state, `SessionState`
(`sdk/capabilities-core/src/session_state.rs:18`); a session open in the app's
window, `Slot` (`clients/app/src/views/shell.rs:130`); the boundary a hook
sees, `SessionSource` (`sdk/capabilities-core/src/plugin_wire.rs:709`); the
crate `capabilities/sessions`; ACP's thread, `ActiveSession`
(`clients/acp/src/lib.rs:101`).

**sheet**: a panel drawn over the screen; in the TUI every open panel is one
(`ActivePanel`, `clients/cli/src/panels/active.rs:17`).
Also used for: the app's popover, `Sheet` (`clients/app/src/popover.rs:192`);
the app's Settings or Help page, `Sheet`
(`clients/app/src/views/shell/sheet.rs:94`), `SettingsSheet`
(`clients/app/src/views/settings/mod.rs:335`).

**skill**: a `SKILL.md` guide the model loads with `use_skill`: `Skill`
(`capabilities/skills/src/skill.rs:44`), `SkillMd`
(`sdk/capabilities-core/src/skill_md.rs:44`).
Also used for: a skill folder a plugin brings, `PluginSkillRoot`
(`sdk/capabilities-core/src/plugin_skill_roots.rs:15`).

**slot**: a mutually exclusive place in the capability set:
`CapabilityKind::Slot` (`sdk/capabilities-core/src/capability.rs:115`).
Also used for: a text size (`clients/app/src/theme.rs:633`); a cached picture
(`clients/app/src/pictures.rs:131`); the status row's hint
(`clients/cli/src/keymap.rs:895`); an open session (see session).

**step**: one tool call as a turn shows it: `Block::ToolCall`
(`sdk/agent/src/turn/block.rs:146`), grouped by `Block::Steps` (`:166`).
Also used for: an iteration, so `agent.max_iterations` is "the turn's step
limit" (`docs/design/architecture.md:221`); what a client does next in a
form, `Step` (`capabilities/skills/src/ops.rs:168`,
`capabilities/plugins/src/ops.rs:156`, `sdk/agent/src/ladder.rs:185`,
`sdk/agent/src/present.rs:544`); a level of effort, `EffortStep`
(`sdk/model/src/inference.rs:141`).

**tool**: a function the model can call: `ToolDef` declares it
(`sdk/model/src/tool.rs:9`), `Tool<D>` adds its handler (`:269`),
`ToolIdentity` names the canonical ones
(`sdk/capabilities-core/src/tool_identity.rs:16`).
Also used for: an icon kind, `Tool` (`clients/app/src/scene.rs:64`); a switch
under `tools:`, `ToolSwitch` (`sdk/config/src/schema.rs:59`).

**trace**: a conversation's turns as a graph of typed nodes:
`agent::turn::trace::Trace` (`sdk/agent/src/turn/trace.rs:116`).
Also used for: the saved record `<id>.trace`, `TraceFile`
(`sdk/capabilities-core/src/memory.rs:252`); the app's Trace view, `TraceState`
(`clients/app/src/views/trace/mod.rs:162`); tracing spans
(`sdk/telemetry/src/lib.rs:1`).

**transcript**: the blocks a frontend shows: `agent::turn::Transcript`
(`sdk/agent/src/turn/transcript.rs:184`).
Also used for: the stored conversation ("the transcript store",
`TranscriptHit`, `sdk/capabilities-core/src/memory.rs:78`); the app's list of
rows, `TranscriptState` (`clients/app/src/views/transcript.rs:65`).

**turn**: one user message and all that follows to its final answer: requests,
tool calls, hooks. `TurnRequest` (`sdk/agent/src/conversation.rs:128`),
`TurnEnd` (`:157`); a settled turn is saved as `TurnRecord` (`:223`).
Also used for: the turn as a frontend shows it, `TurnView`
(`sdk/agent/src/turn/turns.rs:21`); one `POST /turn` to a stateless host
(`examples/http-host/src/wire.rs:20`); `TraceTurn` (`sdk/agent/src/turn/trace.rs:135`).

**view**: a screen of the app, or a way to look at a thing. Three enums are
named `View`: the sidebar's column (`clients/app/src/directory.rs:599`), chat
or trace (`clients/app/src/views/trace/mod.rs:68`), and the trace plane's size
(`clients/app/src/views/trace/geometry.rs:1006`).
Also used for: a root, `Workspace` (`clients/app/src/views/mod.rs:114`) and
`Shell` (`clients/app/src/views/shell.rs:227`), both the window's root view;
the review panel, `Pane` (`clients/app/src/views/pane/mod.rs:215`).

**window**: the model's context window: `WindowPlan::window`
(`sdk/capabilities-core/src/budget.rs:228`).
Also used for: the app's OS window (`docs/design/app.md:19`); "the asides of a
window" (`sdk/agent/src/aside/card.rs:45`).

**workspace**: the folder a session works in. Code reads it as
`workspace_dirs` (`sdk/capabilities-core/src/context.rs:190`) and
`capabilities_core::workspace_fs` (`sdk/capabilities-core/src/workspace_fs.rs`).
Also used for: a project's folders, its sources (`docs/design/projects.md:87`);
a sidebar group, `Group` (`clients/app/src/directory.rs:83`); a session's view
in the app, `Workspace` (`clients/app/src/views/mod.rs:114`,
`docs/design/architecture.md:197`); the `workspace-context` capability.
