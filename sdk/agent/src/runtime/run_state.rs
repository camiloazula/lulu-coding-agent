use std::collections::HashSet;

use std::sync::Arc;

use capabilities_core::budget::RequestCount;
use capabilities_core::history;
use model::{ToolChoice, ToolDef, Usage};

use super::call_memory::CallMemory;
use super::poison::EditStreaks;
use super::{GATHERING_BUDGET, GATHERING_NOTICE_AT};

/// The meta-tool that loads the tools a request does not advertise.
const TOOL_SEARCH: &str = "search_tools";

/// The tools the model can call now: the ones the request it is answering
/// advertised, which is not every tool the run has registered (the gathering
/// tools leave once their budget is spent, a deferred tool is not advertised
/// until it is loaded). What a list of tools in a message to the model names.
#[derive(Debug, Default)]
pub(super) struct Advertised {
    names: Vec<String>,
    /// Tools the request leaves out can be loaded: some are deferred and
    /// `search_tools` is among the advertised.
    more_to_load: bool,
}

impl Advertised {
    /// What `tools`, the tools of a request, advertise, out of `all`, every
    /// tool the run has.
    pub(super) fn of_request(tools: &[ToolDef], all: &[ToolDef]) -> Self {
        let names: Vec<String> = tools.iter().map(|tool| tool.name.clone()).collect();
        let more_to_load = names.iter().any(|name| name == TOOL_SEARCH)
            && all
                .iter()
                .any(|tool| tool.deferred && !tool.unlisted && !names.contains(&tool.name));
        Self {
            names,
            more_to_load,
        }
    }

    /// What the first request of a run will advertise, as far as is known
    /// before it is built: the tools that are not deferred.
    pub(super) fn before_the_first_request(all: &[ToolDef]) -> Self {
        let advertised: Vec<ToolDef> = all.iter().filter(|tool| !tool.deferred).cloned().collect();
        Self::of_request(&advertised, all)
    }

    /// Whether the request offered a tool called `name`.
    pub(super) fn offers(&self, name: &str) -> bool {
        self.names.iter().any(|offered| offered == name)
    }

    /// The names, comma separated.
    pub(super) fn list(&self) -> String {
        self.names.join(", ")
    }

    /// What the model reads when it calls a tool that does not exist.
    pub(super) fn unknown_tool(&self, name: &str) -> String {
        let more = if self.more_to_load {
            format!(" More can be loaded with `{TOOL_SEARCH}`.")
        } else {
            String::new()
        };
        format!(
            "unknown tool: {name}. Call a tool by its exact name, or answer if you already \
             have enough.{more} The tools you can call now: {}.",
            self.list()
        )
    }
}

/// Where a turn's one in-turn compaction stands (see `in_turn_compaction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InTurnPass {
    /// Not asked for yet.
    Open,
    /// Asked for, with nothing to run: no conversation it could swap safely.
    Spent,
    /// A pass ran (its `Compacting` notice was sent) and left the
    /// conversation as it was: it failed or changed nothing.
    Failed,
    /// A pass ran and compacted the conversation.
    Compacted,
}

impl InTurnPass {
    /// Whether the turn may still ask for the pass.
    pub(super) fn is_open(self) -> bool {
        self == Self::Open
    }

    /// What a refusal for size, or an overflow that ends the turn, says of
    /// the pass when one ran: that it was tried and did not help, or that
    /// the conversation was compacted and the request is still too large.
    /// Nothing when no pass ran.
    pub(super) fn refusal_words(self) -> Option<&'static str> {
        match self {
            Self::Open | Self::Spent => None,
            Self::Failed => Some(crate::present::COMPACTION_TRIED),
            Self::Compacted => Some(crate::present::COMPACTED_STILL_FULL),
        }
    }
}

/// Mutable bookkeeping for one agent run. Keeping these counters and guards in
/// one owner makes their run-scoped lifetime explicit and leaves `run_loop`
/// responsible for orchestration rather than state declaration.
pub(super) struct RunState {
    pub(super) run_id: String,
    pub(super) total_usage: Usage,
    pub(super) iteration: u32,
    pub(super) terminal_history_event: Option<(history::HistoryKind, String)>,
    /// What the guards remember of the calls dispatched: the repeat guard's
    /// counts, the redundant-result guard's bodies, the work ledger and a line
    /// of each result.
    pub(super) memory: CallMemory,
    /// The tools the last request advertised.
    pub(super) advertised: Advertised,
    pub(super) next_tool_choice: ToolChoice,
    /// The tool choice the last request was sent with, so a request re-sent
    /// after a broken stream asks for the same thing.
    pub(super) last_tool_choice: ToolChoice,
    /// Whether the request just sent asked for an answer without reasoning:
    /// a re-send of it (after an overflow or a broken stream) asks the same.
    pub(super) last_answer_without_reasoning: bool,
    /// The next request asks without reasoning. Set when a reply was cut off
    /// at the length limit with nothing but reasoning in it: asking again at
    /// the same effort spends the same budget on the same reasoning. Taken by
    /// the next request, so it never persists.
    pub(super) answer_without_reasoning: bool,
    /// The text of a reply cut off at the length limit, which the model was
    /// asked to continue: the answer is this followed by the continuation.
    /// Used once, by the next free-text reply, and cleared when the model
    /// calls a tool instead.
    pub(super) continued_text: String,
    /// Where the turn's one in-turn compaction stands: a turn asks at most
    /// once.
    pub(super) in_turn_pass: InTurnPass,
    /// The run resumes an unfinished turn (see [`super::run_loop::Recovery`]):
    /// ending incomplete again is the second strike.
    pub(super) recovering: bool,
    pub(super) recovered_calls: u32,
    pub(super) valid_tool_names: HashSet<String>,
    /// The reply being judged is a stream whose delivered calls were put back
    /// into its text (`quoted_call`): tags in it are quotes the server took
    /// for a call, not an attempt at one.
    pub(super) call_text_restored: bool,
    pub(super) budgets: RetryBudgets,
    pub(super) gathering: Gathering,
    /// Consecutive iterations in which every tool call was refused by the
    /// repeat guard (see [`super::REFUSED_CALL_STREAK_LIMIT`]).
    pub(super) refused_streak: u32,
    /// The retry guard: failed edits per path since its last read.
    pub(super) edit_streaks: EditStreaks,
    /// Sizes this run's requests: the session's counter, or a run-local one
    /// for a run with no session (see [`super::Runner::request_count_for`]).
    pub(super) request_count: Arc<RequestCount>,
    /// A silent cut has been named this run ([`super::RunEvent::PromptCut`]).
    pub(super) prompt_cut_named: bool,
    /// The versions this run's session last sent: the session's, or a
    /// run-local one for a run with no session (see
    /// [`super::Runner::last_sent_for`]).
    pub(super) last_sent: Arc<std::sync::Mutex<super::sent::LastSent>>,
}

impl RunState {
    pub(super) fn new(
        run_id: String,
        valid_tool_names: HashSet<String>,
        use_structured: bool,
        max_repair_attempts: u32,
    ) -> Self {
        let memory = CallMemory::new(&run_id);
        Self {
            run_id,
            total_usage: Usage::default(),
            iteration: 0,
            terminal_history_event: None,
            memory,
            advertised: Advertised::default(),
            next_tool_choice: ToolChoice::Auto,
            last_tool_choice: ToolChoice::Auto,
            last_answer_without_reasoning: false,
            answer_without_reasoning: false,
            continued_text: String::new(),
            in_turn_pass: InTurnPass::Open,
            recovering: false,
            recovered_calls: 0,
            valid_tool_names,
            call_text_restored: false,
            budgets: RetryBudgets::new(if use_structured {
                max_repair_attempts
            } else {
                0
            }),
            gathering: Gathering::default(),
            refused_streak: 0,
            edit_streaks: EditStreaks::default(),
            request_count: Arc::default(),
            prompt_cut_named: false,
            last_sent: Arc::default(),
        }
    }

    pub(super) fn begin_iteration(&mut self) -> u32 {
        self.iteration += 1;
        self.iteration
    }

    pub(super) fn record_usage(&mut self, usage: &Usage) {
        self.total_usage.input_tokens += usage.input_tokens;
        self.total_usage.output_tokens += usage.output_tokens;
    }
}

/// The retry budgets of one run's terminal paths: how often a turn that ended
/// without a real answer may be sent back to the model before the loop
/// accepts what it has (or, for a structured run, gives up). Each counter
/// belongs to one guard; the limits live next to the guards that read them.
#[derive(Debug, Default)]
pub(super) struct RetryBudgets {
    /// Structured-output repairs left (counts down; zero on a text run).
    pub(super) repair_left: u32,
    /// Times a text that looked like a malformed tool call was sent back.
    pub(super) malformed_tool_retries: u32,
    /// Times an empty terminal turn was nudged for an answer.
    pub(super) empty_turn_nudges: u32,
    /// Times a `before_finish` veto sent the answer back.
    pub(super) finish_retries: u32,
    /// Times a reply that announced an action with no tool call was nudged.
    pub(super) stall_nudges: u32,
    /// Tool calls that ran since the last stall nudge. At
    /// [`super::STALL_PROGRESS_CALLS`] the model did more than the call the
    /// nudge forced, so the next stall is a new one and is nudged again, up to
    /// [`super::STALL_NUDGE_LIMIT`]. Short of it a second stall ends the turn.
    pub(super) ran_since_stall_nudge: u32,
    /// Times a reply cut off at the length limit was sent back to continue.
    pub(super) max_tokens_continues: u32,
    /// Times a request was sent again after its stream broke in a tool call.
    pub(super) truncated_resends: u32,
}

impl RetryBudgets {
    /// Fresh budgets for a run with `repair_left` structured repairs.
    pub(super) fn new(repair_left: u32) -> Self {
        Self {
            repair_left,
            ..Self::default()
        }
    }
}

/// Gathering volume in one run: what the gathering budget counts. A
/// gathering call is a read/search-type tool or a `bash` line that starts as a
/// read (see [`super::is_gathering_call`]).
#[derive(Debug, Default)]
pub(super) struct Gathering {
    /// Gathering calls dispatched since the last change of the workspace; the
    /// budget ([`GATHERING_BUDGET`]) caps it, and a change starts it over.
    pub(super) since_write: u32,
    /// The notice at [`GATHERING_NOTICE_AT`] has been given since the last
    /// change: one notice per budget.
    noticed: bool,
}

impl Gathering {
    /// Record one dispatched gathering call. A call that runs past a spent
    /// budget (a read the edit guard waits for, a read while a gate's refusal
    /// waits) is exempt from it and not counted, so the count is never more
    /// than the budget, and what the notice and the refusal say of it is
    /// what the budget does: `made` calls have run, `left` more will.
    pub(super) fn record(&mut self) {
        if !self.budget_spent() {
            self.since_write += 1;
        }
    }

    /// The workspace changed: the budget starts over, and so does its notice.
    pub(super) fn restart(&mut self) {
        *self = Self::default();
    }

    /// Whether the budget is spent: no further gathering call runs, and the
    /// requests stop offering gathering tools, until the workspace changes.
    pub(super) fn budget_spent(&self) -> bool {
        self.since_write >= GATHERING_BUDGET
    }

    /// The notice to give now, once per budget: the calls made so far and the
    /// calls left, when the count has reached [`GATHERING_NOTICE_AT`] and some
    /// are left. Giving it uses it up until the budget starts over.
    pub(super) fn notice(&mut self) -> Option<(u32, u32)> {
        if self.noticed || self.since_write < GATHERING_NOTICE_AT || self.budget_spent() {
            return None;
        }
        self.noticed = true;
        Some((self.since_write, GATHERING_BUDGET - self.since_write))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, deferred: bool, unlisted: bool) -> ToolDef {
        let mut def = ToolDef::new(name, "d", serde_json::json!({"type": "object"}));
        def.deferred = deferred;
        def.unlisted = unlisted;
        def
    }

    /// The list is the request's tools, in its order; deferred tools a request
    /// leaves out are mentioned only when `search_tools` can load them.
    #[test]
    fn an_unknown_tool_lists_what_the_request_advertised() {
        let all = [
            tool("read", false, false),
            tool("bash", false, false),
            tool("search_tools", false, false),
            tool("page_open", true, false),
            tool("hidden", true, true),
        ];
        let no_read = [all[1].clone(), all[2].clone()];
        let loadable = Advertised::of_request(&no_read, &all);
        assert_eq!(
            loadable.unknown_tool("frob"),
            "unknown tool: frob. Call a tool by its exact name, or answer if you already have \
             enough. More can be loaded with `search_tools`. The tools you can call now: bash, \
             search_tools."
        );

        // The deferred tool is loaded: nothing is left to load but the
        // unlisted one, which `search_tools` does not offer.
        let loaded = [all[1].clone(), all[2].clone(), all[3].clone()];
        assert_eq!(
            Advertised::of_request(&loaded, &all).unknown_tool("frob"),
            "unknown tool: frob. Call a tool by its exact name, or answer if you already have \
             enough. The tools you can call now: bash, search_tools, page_open."
        );

        // Without `search_tools` among the advertised there is no way to load.
        let without = [all[0].clone(), all[1].clone()];
        let text = Advertised::of_request(&without, &all).unknown_tool("frob");
        assert!(!text.contains("search_tools"), "{text}");

        // Before the first request: the tools not deferred.
        assert_eq!(
            Advertised::before_the_first_request(&all).list(),
            "read, bash, search_tools"
        );
    }

    /// What the model must act on comes first and the list, which can be
    /// long, comes last, so a frontend or a later cut that keeps the start of
    /// the refusal keeps the instruction: with 60 names of 20 characters the
    /// instruction sentence is still before the list.
    #[test]
    fn the_instruction_comes_before_a_long_list() {
        let tools: Vec<ToolDef> = (0..60)
            .map(|i| tool(&format!("tool_{i:010}_name"), false, false))
            .collect();
        assert!(tools.iter().all(|tool| tool.name.len() == 20));
        let said = Advertised::of_request(&tools, &tools).unknown_tool("frob");
        assert!(said.len() > capabilities_core::MAX_ERROR_BYTES, "{said}");
        let envelope = capabilities_core::error_envelope(&said);
        let value: serde_json::Value = serde_json::from_str(&envelope).expect("JSON");
        let error = value["error"].as_str().expect("an error");
        assert_eq!(error, said, "the refusal is whole");
        let instruction = error
            .find("Call a tool by its exact name")
            .expect("the instruction");
        let list = error
            .find("The tools you can call now: ")
            .expect("the list");
        assert!(instruction < list, "{error}");
    }

    /// One notice a budget: not before two thirds, once, not when the budget
    /// is already spent, and a change starts the next budget.
    #[test]
    fn the_gathering_notice_comes_once_a_budget() {
        let mut gathering = Gathering::default();
        for _ in 0..GATHERING_NOTICE_AT - 1 {
            gathering.record();
            assert_eq!(gathering.notice(), None);
        }
        gathering.record();
        assert_eq!(
            gathering.notice(),
            Some((GATHERING_NOTICE_AT, GATHERING_BUDGET - GATHERING_NOTICE_AT))
        );
        gathering.record();
        assert_eq!(gathering.notice(), None, "once");
        gathering.restart();
        assert!(!gathering.budget_spent());
        for _ in 0..GATHERING_NOTICE_AT {
            gathering.record();
        }
        assert!(gathering.notice().is_some(), "the next budget has its own");

        // A batch that jumps past two thirds is told what is left; one that
        // spends the budget is not told of a budget with nothing left.
        let mut jumped = Gathering::default();
        for _ in 0..GATHERING_NOTICE_AT + 3 {
            jumped.record();
        }
        assert_eq!(
            jumped.notice(),
            Some((
                GATHERING_NOTICE_AT + 3,
                GATHERING_BUDGET - GATHERING_NOTICE_AT - 3
            ))
        );
        let mut spent = Gathering::default();
        for _ in 0..GATHERING_BUDGET {
            spent.record();
        }
        assert!(spent.budget_spent());
        assert_eq!(spent.notice(), None);
        // A call that runs past the spent budget (a read the edit guard waits
        // for, a read while a gate's refusal waits) is exempt and not counted:
        // the count never passes the budget, so "{budget} have run" and the
        // notice's `made` and `left` say what the budget did.
        for _ in 0..5 {
            spent.record();
        }
        assert_eq!(spent.since_write, GATHERING_BUDGET);
        // An exempt call under the budget is an ordinary one: it is counted,
        // and `left` is what will run.
        let mut near = Gathering::default();
        for _ in 0..GATHERING_NOTICE_AT {
            near.record();
        }
        assert_eq!(
            near.notice(),
            Some((GATHERING_NOTICE_AT, GATHERING_BUDGET - GATHERING_NOTICE_AT))
        );
    }
}
