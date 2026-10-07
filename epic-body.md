This is the tracking issue and the **single source of decisions** for the roadmap “Context window per engine”, milestone **Context window per engine**. There is no roadmap file: this page is the roadmap. Every ticket is written so an implementing agent can pick it up alone: it names the files, the behaviour and the tests. Read this page and `GUIDELINES.md` (its rules win) first.

## Why
Local engines differ in what they accept, honour and charge for. Two measured failures: on oMLX a model reasoned for 12 minutes at `effort off` (2026-10-05), because oMLX ignores the effort hint; and a session repeated one paragraph word for word until `max_tokens` ended it (2026-10-04). lulu has the window and the reply split as scattered constants and no per-engine knowledge of how thinking is controlled.

## Objectives
1. **Know each engine.** One `EngineProfile` per engine, every fact tagged with where it came from (measured live, documented, unknown). Unknown means today's behaviour.
2. **One plan.** Decide before a request is sent how much of the window each part may take (system, tools, history, thinking, reply, tool results), computed in one place from the model's limits and the engine's profile.
3. **Thinking is controlled per engine.** A request says what it means (off, effort, capped); each engine's adapter writes it the way that engine honours.
4. **Thinking and effort are two controls** in every client: thinking on/off, and effort level only while it is on.
5. **Bounded thinking and replies.** A thinking allowance in the plan, a client-side cut-off for engines with no cap, and an early stop for a repeating reply.
6. **Show the plan** in every frontend, in the same words.

## Success criteria
- [x] Only the ten engines with an adapter are supported; the other five engine names are gone (#219).
- [ ] The engine table exists with a source on every field (#199).
- [ ] One `WindowPlan` replaces the scattered constants; at first its numbers equal today's (#200).
- [ ] A request carries off / effort / capped and the wire bodies are unchanged (#201).
- [ ] On oMLX `thinking off` really turns thinking off, and the length-limit retry uses the same switch (#203, #204).
- [ ] The TUI and ACP expose thinking and effort as separate settings with the same semantics (#214).
- [ ] A thinking allowance bounds reasoning on engines with a cap, and client-side on any engine without one (#205, #206).
- [ ] A repeating reply stops early; a normal reply is untouched (#207).
- [ ] Every other supported engine has a thinking adapter written from its specs, tagged *documented*; live verification is epic #230 (#208).
- [ ] Per-engine thresholds, which need measurements, are in epic #230 (#209 moved there).
- [ ] `/status`, `/context` and ACP's `/settings` show the plan rows (#210).

## Order of work (each is one PR; main takes PRs only)
Milestone **Context window per engine**. Tick a box when its PR merges; this issue is closed by #211 with the milestone. The order is a chain that forks once and rejoins. Each item ends with what it waits for; the tickets repeat it as `Depends on`.

```
#219 → #199 → #200 → #201 → #202 → #203 ─┬→ #204 → #205 → #206 → #207 → #208 ─┬→ #210 → #211
                                          └→ #214 ────────────────────────────────────┘
```

The numbers are reading order, not build order: #214 is numbered 6 but is not a prerequisite of #204–#209.
- [x] #219 1. Support only the ten engines that have an adapter — first; run before epic #172 starts
- [x] #199 2. EngineProfile: what lulu knows about each engine — after #219
- [x] #200 3. WindowPlan: one place for how the window is split — after #199
- [ ] #201 4. A request says what it means: off, effort or capped — after #200
- [ ] #202 5. The engine writes the thinking setting (oMLX first) — after #201
- [ ] #203 6. Thinking is its own on/off setting; off really turns it off — after #202 and #174 (epic #172)
- [ ] #214 7. Separate reasoning effort from thinking on/off controls across clients — after #203 and #182 (epic #172); runs beside #204–#209
- [ ] #204 8. The length-limit retry uses the engine's off switch — after #203
- [ ] #205 9. A thinking allowance in the plan — after #204
- [ ] #206 10. Client-side thinking cut-off for engines with no cap — after #205
- [ ] #207 11. Stop a repeating reply early — after #206
- [ ] #208 12. Write the other engines' thinking adapters from their specs — after #207
- [ ] #210 13. Show the plan in every frontend — after #208 and #214
- [ ] #211 14. Close the milestone — after #210 (so after #214 too)

## How this epic runs
One agent runs it from the first unticked box to the last, with no one to ask. One ticket, one PR, one branch. Work in your own git worktree with your own `CARGO_TARGET_DIR` (for example `git worktree add ../lulu-<epic> origin/main` and `export CARGO_TARGET_DIR=../lulu-<epic>-target`), never in the main checkout and never in another agent's worktree: the other epic's agent may be running at the same time.

**Taking the next ticket:** the first unticked item whose blockers are all ticked. A blocker in the other epic counts as ticked when its issue is closed. If the next item waits on the other epic, take the next unblocked item of this one; if none is left, stop and report which ticket waits for which. Read this page (all of it the first time), `GUIDELINES.md` (its rules win), the ticket, and the design doc it names.

| Step | What |
|---|---|
| 1 | Branch from an up-to-date `main`. Record `just debt`. |
| 2 | Build the ticket with its tests. Check every *Done when* line against the code before moving on. A test must fail with the change removed (the mutation check: remove the fix, see the test fail, restore, touch and rebuild). |
| 3 | Run the gates with `~/.cargo/bin` first on `PATH`: `cargo lint` by hand first, then `just verify`, `just deny`, `just msrv`, the visual check on TUI changes, and `just debt`. Fix until green. |
| 4 | Review: a subagent on Opus 5.5 (`claude-opus-5-5`, high effort) gets the diff, the ticket, the design doc and `GUIDELINES.md`, and reviews as a reviewer would (correctness, tests that fail with the change removed, every frontend the same, no bar lowered). Apply what it finds and rerun step 3. At most two rounds, then record what is still open in the PR body and go on. |
| 5 | `just coverage`. Push, open the PR with the gate results, and squash-merge it as soon as the local gates (steps 3 and 5) are green: **do not wait for CI, do not read it, do not poll it** (the GitHub Actions budget is limited, so the local run is the verification). `git pull --ff-only` on `main`, then tick the box here. |

**Resuming after an interruption (a restart, a sleep, a crash):** before starting any ticket, look for unfinished work of this epic: `git worktree list`, `git branch -a`, `gh pr list --state open`, and the epic's boxes. If a branch, worktree or open PR exists for the next ticket, continue that ticket from where it stopped (rerun the gates, then finish step 4 and 5) instead of starting a new branch. If a PR was merged but its box is not ticked, tick it. Never delete another agent's worktree or branch.\n\n**When something is not covered, or a ticket is ambiguous: do not stop.** Pick the option closest to the ground rules and the decisions below (a measured answer over a guess, the smaller change, every frontend the same). Write the choice and the reason in the PR body and as a comment on the ticket. A decision listed below is not the agent's to change: if one turns out wrong, build to it, record the deviation in the PR body and carry on; a person reviews it later.

**The only reasons to stop and report:**
- A permission is denied (a push, a merge, a command). Do not look for another way round; say what was denied and why it is needed.
- A step would be destructive or outward-facing beyond the PR flow: deleting data, force-pushing, a release, a tag, publishing a package.
- A ticket's *Done when* cannot be met without breaking a ground rule. Mark the ticket blocked with the reason, go on to the next unblocked one, and report at the end.

**Tickets that need a clean review: #206** (the client-side thinking cut-off: stream handling and history validity). For this one, step 4's “at most two rounds, then go on” does not apply: the Opus review must come back with no open finding before the PR is merged. More rounds are allowed. If a finding is still open after four rounds, do not merge: mark the ticket blocked with the reason, go on to the next unblocked one, and report it at the end.\n\n**Ground rules:** models: the agent that develops runs on Sonnet 5.5 (`claude-sonnet-5-5`) at high effort, and the reviewer on Opus 5.5 (`claude-opus-5-5`) at high effort, with no other model for any step; Rust only (no Python, bash or JS in the repository); never lower a bar (the coverage floor, lints, `just debt`, deleting or weakening tests, the `GUIDELINES.md` size budget); no network in tests; no tool trailers in commits or PR bodies; nothing is released (no tags, no crates.io, no public packages). Watch background gates and agents while they run; never wait silently on one that looks stuck.

**Running beside #172:** rebase on `main` before every PR; the later PR resolves the conflicts. The cross-epic blockers are written on the tickets (#203 waits for #174; #214 waits for #182), and they run one way only, so neither agent can wait on the other forever.

State between PRs lives only in `main`, this page and the PRs. When the last box is ticked, move what the epic left behind to `docs/backlog.md` and close this issue.

## Decisions
**D1 · Unknown is today's behaviour.** An engine with no recorded fact keeps today's request. Nothing is guessed (#199, #202, #208).
**D2 · Facts carry their source.** Each `EngineProfile` field is tagged measured live, documented or unknown. This epic writes *documented* facts from each engine's specs and runs no live engine, apart from oMLX's already-measured row; turning documented into measured is epic #230 (Engine verification).
**D3 · One request instruction.** `CompletionRequest` carries a reasoning instruction (off, effort level, capped) in place of `thinking: Option<String>`. The run loop's `answer_without_reasoning` flag (#198) becomes `Off` (#201).
**D4 · The adapter writes the setting.** How to write off / cap / effort lives in the engine adapter, beside `adjust_request` (`sdk/providers/src/engine.rs`). oMLX, measured 2026-10-05: Chat Completions `chat_template_kwargs.enable_thinking: false` (send that or the top-level `enable_thinking`, never both: 422); Messages `thinking: {type: disabled}` and `{type: enabled, budget_tokens}`; `reasoning_effort` and `output_config.effort` are ignored (#202).
**D5 · Thinking and effort are two settings.** `off` is not an effort level. Effort is sent only while thinking is `on`; the toggle never clears the stored level. Whether an engine has an independent toggle is a field of `EngineProfile`, not a per-provider flag. A leftover `effort.<provider> = "off"` is an invalid level and falls back to the default, with no migration (#203, #214).
**D6 · Saved per provider name.** The saved `thinking` and `effort` defaults are stored per provider *name* (D8 of #172).
**D7 · The thinking allowance.** `reasoning_budget` lives in the model's config beside `context_window`, default a quarter of the reasoning reply. The plan sends it through the engine's cap and sets `max_tokens` to the answer's room plus the allowance, not the whole output cap (#205).
**D8 · A client-side cut-off for any engine.** Count thinking tokens as they stream; past the allowance, drop the half-reply cleanly (history stays valid, no broken tool call) and ask again with reasoning off. It supersedes #197 (#206).
**D9 · Per-engine thresholds need a measurement.** The plan differs per engine only where a recorded measurement says it should. Those tickets are in epic #230 (#209 moved there), after the engines are measured.
**D10 · One wording everywhere.** Status and welcome show `thinking: on · effort: <level>`, `thinking: off`, or `effort: <level>` only on an engine with no independent toggle; `/status`, `/context` and ACP use the same words (#214, #210).
**D12 · The supported engines.** Ten engines have an adapter: Ollama, llama.cpp, LM Studio, vLLM, SGLang, oMLX, mlx_lm, Anthropic, OpenAI, OpenRouter. Anything else is `Generic`, under either wire protocol. LiteLLM, TGI, KoboldCpp, LocalAI and Jan are removed (#219). No new engine is added until one has been measured; the generic improvements built for the removed ones stay (#219).
**D13 · Adapters fail soft.** An engine adapter writes a thinking setting only from a fact the profile holds (measured or documented). If the engine rejects the field it wrote (HTTP 400 or 422 naming it), the request is retried once without it and a line is logged (#202, #208).
**D11 · How each PR runs.** Every PR keeps its tests and the mutation check (remove the fix, see the test fail, restore, touch and rebuild). When the milestone closes, what is left goes to `docs/backlog.md` and `docs/design/engines.md` is updated (#211).
















