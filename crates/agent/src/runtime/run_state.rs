use std::collections::{HashMap, HashSet};

use capabilities_core::history;
use model::{ToolChoice, Usage};

use super::work_ledger::WorkLedger;
use super::GATHERING_BUDGET;

/// Mutable bookkeeping for one agent run. Keeping these counters and guards in
/// one owner makes their run-scoped lifetime explicit and leaves `run_loop`
/// responsible for orchestration rather than state declaration.
pub(super) struct RunState {
    pub(super) run_id: String,
    pub(super) finish_retries: u32,
    pub(super) total_usage: Usage,
    pub(super) iteration: u32,
    pub(super) terminal_history_event: Option<(history::HistoryKind, String)>,
    pub(super) call_counts: HashMap<String, u32>,
    pub(super) result_seen: HashMap<u64, (String, u32)>,
    pub(super) empty_turn_nudges: u32,
    pub(super) next_tool_choice: ToolChoice,
    pub(super) recovered_calls: u32,
    pub(super) valid_tool_names: HashSet<String>,
    pub(super) malformed_tool_retries: u32,
    pub(super) repair_left: u32,
    pub(super) gathering: Gathering,
    pub(super) convergence_nudged: bool,
    /// Consecutive iterations in which every tool call was refused by the
    /// repeat guard (see [`super::REFUSED_CALL_STREAK_LIMIT`]).
    pub(super) refused_streak: u32,
    pub(super) work_ledger: WorkLedger,
}

impl RunState {
    pub(super) fn new(
        valid_tool_names: HashSet<String>,
        use_structured: bool,
        max_repair_attempts: u32,
    ) -> Self {
        Self {
            run_id: crate::tool_offload::new_run_id(),
            finish_retries: 0,
            total_usage: Usage::default(),
            iteration: 0,
            terminal_history_event: None,
            call_counts: HashMap::new(),
            result_seen: HashMap::new(),
            empty_turn_nudges: 0,
            next_tool_choice: ToolChoice::Auto,
            recovered_calls: 0,
            valid_tool_names,
            malformed_tool_retries: 0,
            repair_left: if use_structured {
                max_repair_attempts
            } else {
                0
            },
            gathering: Gathering::default(),
            convergence_nudged: false,
            refused_streak: 0,
            work_ledger: WorkLedger::default(),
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
