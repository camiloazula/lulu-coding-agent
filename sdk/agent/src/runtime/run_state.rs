use std::collections::{HashMap, HashSet};

use std::sync::Arc;

use capabilities_core::budget::RequestCount;
use capabilities_core::history;
use model::{ToolChoice, Usage};

use super::poison::EditStreaks;
use super::work_ledger::WorkLedger;
use super::GATHERING_BUDGET;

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
    pub(super) call_counts: HashMap<String, u32>,
    pub(super) result_seen: HashMap<u64, (String, u32)>,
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
    pub(super) budgets: RetryBudgets,
    pub(super) gathering: Gathering,
    pub(super) convergence_nudged: bool,
    /// Consecutive iterations in which every tool call was refused by the
    /// repeat guard (see [`super::REFUSED_CALL_STREAK_LIMIT`]).
    pub(super) refused_streak: u32,
    pub(super) work_ledger: WorkLedger,
    /// The retry guard: failed edits per path since its last read.
    pub(super) edit_streaks: EditStreaks,
    /// Sizes this run's requests: the session's counter, or a run-local one
    /// for a run with no session (see [`super::Runner::request_count_for`]).
    pub(super) request_count: Arc<RequestCount>,
    /// A silent cut has been named this run ([`super::RunEvent::PromptCut`]).
    pub(super) prompt_cut_named: bool,
}

impl RunState {
    pub(super) fn new(
        run_id: String,
        valid_tool_names: HashSet<String>,
        use_structured: bool,
        max_repair_attempts: u32,
    ) -> Self {
        Self {
            run_id,
            total_usage: Usage::default(),
            iteration: 0,
            terminal_history_event: None,
            call_counts: HashMap::new(),
            result_seen: HashMap::new(),
            next_tool_choice: ToolChoice::Auto,
            last_tool_choice: ToolChoice::Auto,
            last_answer_without_reasoning: false,
            answer_without_reasoning: false,
            continued_text: String::new(),
            in_turn_pass: InTurnPass::Open,
            recovering: false,
            recovered_calls: 0,
            valid_tool_names,
            budgets: RetryBudgets::new(if use_structured {
                max_repair_attempts
            } else {
                0
            }),
            gathering: Gathering::default(),
            convergence_nudged: false,
            refused_streak: 0,
            work_ledger: WorkLedger::default(),
            edit_streaks: EditStreaks::default(),
            request_count: Arc::default(),
            prompt_cut_named: false,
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

/// Gathering volume in one run: what the convergence nudge and the gathering
/// budget count. A gathering call is a read/search-type tool or a `bash` call
/// that only inspects files (see [`super::is_gathering_call`]).
#[derive(Debug, Default)]
pub(super) struct Gathering {
    /// Every gathering call dispatched this run; the one-time convergence
    /// nudge fires on it.
    pub(super) total: u32,
    /// Gathering calls dispatched since the last successful write; the
    /// budget ([`GATHERING_BUDGET`]) caps it, and a write starts it over.
    pub(super) since_write: u32,
}

impl Gathering {
    /// Record one dispatched gathering call.
    pub(super) fn record(&mut self) {
        self.total += 1;
        self.since_write += 1;
    }

    /// Whether the budget is spent: no further gathering call runs, and the
    /// requests stop offering gathering tools, until a write succeeds.
    pub(super) fn budget_spent(&self) -> bool {
        self.since_write >= GATHERING_BUDGET
    }
}
