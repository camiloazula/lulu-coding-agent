use std::collections::HashSet;

use std::sync::Arc;

use capabilities_core::budget::RequestCount;
use model::{ToolChoice, ToolDef, Usage};

use crate::bundle::effort::Ceiling;

use super::guards::gathering::Gathering;
use super::guards::poison::EditStreaks;
use super::reply::incomplete::IncompleteReason;
use super::tools::seen_calls::SeenCalls;

/// The meta-tool that loads the tools a request does not advertise.
const TOOL_SEARCH: &str = "search_tools";

/// The tools the model can call now: the ones the request it is answering
/// advertised, which is not every tool the run has registered (the gathering
/// tools leave once a streak of calls with nothing new ends gathering, a deferred tool is not advertised
/// until it is loaded). What a list of tools in a message to the model names.
#[derive(Debug, Default)]
pub(super) struct Advertised {
    names: Vec<String>,
    /// Tools the request leaves out can be loaded: some are deferred and
    /// `search_tools` is among the advertised.
    more_to_load: bool,
    /// The list is what a request offered, not a guess made before one: a
    /// resumed run has made no request, and the one its deferred calls were
    /// made under may have left tools out.
    from_request: bool,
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
            from_request: true,
        }
    }

    /// What the first request of a run will advertise, as far as is known
    /// before it is built: the tools that are not deferred.
    pub(super) fn before_the_first_request(all: &[ToolDef]) -> Self {
        let advertised: Vec<ToolDef> = all.iter().filter(|tool| !tool.deferred).cloned().collect();
        Self {
            from_request: false,
            ..Self::of_request(&advertised, all)
        }
    }

    /// Whether the request offered a tool called `name`.
    pub(super) fn offers(&self, name: &str) -> bool {
        self.names.iter().any(|offered| offered == name)
    }

    /// Whether a request offered a tool called `name`, known: [`Self::offers`]
    /// for a list made from a request, and never for the guess made before the
    /// first (a resumed run's), which cannot say what a plugin took off the
    /// request the deferred calls were made under.
    pub(super) fn confirms(&self, name: &str) -> bool {
        self.from_request && self.offers(name)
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
/// one owner makes their run-scoped lifetime explicit and leaves the loop
/// (`driver::drive`) responsible for orchestration rather than state declaration.
pub(super) struct RunState {
    pub(super) run_id: String,
    /// The runs whose job news is this run's own: this run, and the runs of
    /// the unfinished turn it resumes (a failed turn keeps its job for the
    /// next message, which runs under a new id; a stop of this run ends the
    /// jobs of them all: [`capabilities_core::jobs::JobBoard::join_turn`]).
    pub(super) own_runs: Vec<String>,
    pub(super) total_usage: Usage,
    pub(super) iteration: u32,
    /// What the guards remember of the calls dispatched: the repeat guard's
    /// counts, the redundant-result guard's bodies, the work ledger and a line
    /// of each result.
    pub(super) seen_calls: SeenCalls,
    /// The tools the last request advertised.
    pub(super) advertised: Advertised,
    /// What the next request asks for, and what the last was sent with.
    pub(super) request: NextRequest,
    /// Where the turn's one in-turn compaction stands: a turn asks at most
    /// once.
    pub(super) in_turn_pass: InTurnPass,
    /// The run resumes an unfinished turn (see [`super::open::open_run::Recovery`]):
    /// ending incomplete again is the second strike.
    pub(super) recovering: bool,
    /// What the run keeps of a reply's text from one iteration to the next.
    pub(super) carried: CarriedText,
    pub(super) valid_tool_names: HashSet<String>,
    pub(super) budgets: RetryBudgets,
    /// The answers checks sent back this run, to judge the rewrite against.
    pub(in crate::run) sent_back: super::reply::bounce::SentBack,
    pub(super) gathering: Gathering,
    /// Consecutive iterations in which every tool call was refused by a
    /// guard of the run (see [`super::REFUSED_CALL_STREAK_LIMIT`]).
    pub(super) refused_streak: u32,
    /// The retry guard: failed edits per path since its last read.
    pub(super) edit_streaks: EditStreaks,
    /// What this run's session keeps of the requests it sends.
    pub(super) sent: SessionSent,
    /// The last tool the model called, for the log line at the iteration limit.
    pub(super) last_tool: String,
    /// The model's answer was held once for a job it never waited on
    /// ([`super::tools::job_news`]).
    pub(super) job_answer_held: bool,
    /// The turn's final report, when the model is asked for one.
    pub(super) report: FinalReport,
}

/// What the next request asks for, and what the request just sent was sent
/// with, so that a re-send of it asks the same.
pub(super) struct NextRequest {
    /// The tool choice the next request is sent with.
    pub(super) tool_choice: ToolChoice,
    /// The tool choice the last request was sent with, so a request re-sent
    /// after a broken stream asks for the same thing.
    pub(super) last_tool_choice: ToolChoice,
    /// The one-request ceiling the request just sent was built under
    /// ([`Self::once_ceiling`]): a re-send of it (after an overflow or a
    /// broken stream) asks the same.
    pub(super) last_once_ceiling: Ceiling,
    /// What the run does if the request just sent has its thinking stopped
    /// (`thinking_guard`): ask again without reasoning, or tell the model.
    pub(super) last_thinking_recovery: super::stream::thinking_stop::ThinkingRecovery,
    /// How far the next request alone lowers its reasoning: `Off` after a
    /// reply was cut off at the length limit with nothing but reasoning in it
    /// (asking again at the same effort spends the same budget on the same
    /// reasoning), and the step a loop-guard stop lowered it to. Taken by the
    /// next request, so it never persists; what lasts the turn is
    /// [`Self::thinking_ceiling`].
    pub(super) once_ceiling: Ceiling,
    /// How far this turn has lowered the reasoning of every request, after a
    /// stream was stopped for thinking past its limit and the engine could go
    /// on with less (`recover_thinking_stop`). It sticks for the rest of the
    /// turn, so the next request does not ask for what was just stopped; a
    /// new turn starts unlowered.
    pub(super) thinking_ceiling: Ceiling,
}

/// What the run keeps of a reply's text from one iteration to the next: the
/// text a length-limit continuation carries, the calls recovered from text,
/// and whether the reply being judged had its delivered calls put back into
/// its text.
pub(super) struct CarriedText {
    /// The text of a reply cut off at the length limit, which the model was
    /// asked to continue: the answer is this followed by the continuation.
    /// Used once, by the next free-text reply, and cleared when the model
    /// calls a tool instead.
    pub(super) continued_text: String,
    pub(super) recovered_calls: u32,
    /// The reply being judged is a stream whose delivered calls were put back
    /// into its text (`quoted_call`): tags in it are quotes the server took
    /// for a call, not an attempt at one.
    pub(super) call_text_restored: bool,
}

/// What this run's session keeps of the requests it sends: their sizes,
/// whether a silent cut was named, and the versions last sent.
pub(super) struct SessionSent {
    /// Sizes this run's requests: the session's counter, or a run-local one
    /// for a run with no session (see [`super::Runner::request_count_for`]).
    pub(super) request_count: Arc<RequestCount>,
    /// A silent cut has been named this run ([`super::RunEvent::PromptCut`]).
    pub(super) prompt_cut_named: bool,
    /// The versions this run's session last sent: the session's, or a
    /// run-local one for a run with no session (see
    /// [`super::Runner::last_sent_for`]).
    pub(super) last_sent: Arc<std::sync::Mutex<super::request::sent_parts::LastSent>>,
}

/// The turn's final report: whether the model is being asked for it, and the
/// requests spent on it.
pub(super) struct FinalReport {
    /// The turn ran out of steps (or of calls the guards allow) and the model
    /// is being asked for a report with its tools withdrawn
    /// ([`super::finish::final_report`]).
    pub(in crate::run) reporting: Option<super::finish::final_report::ReportFor>,
    /// Requests spent on that report: bounded, so a model that keeps calling
    /// tools instead of reporting ends the turn on the summary the run writes
    /// from the calls it made (`final_report::fallback_report`).
    pub(super) requests: u32,
}

impl RunState {
    pub(super) fn new(
        run_id: String,
        valid_tool_names: HashSet<String>,
        use_structured: bool,
        max_repair_attempts: u32,
    ) -> Self {
        let seen_calls = SeenCalls::new(&run_id);
        Self {
            own_runs: vec![run_id.clone()],
            run_id,
            total_usage: Usage::default(),
            iteration: 0,
            seen_calls,
            advertised: Advertised::default(),
            request: NextRequest {
                tool_choice: ToolChoice::Auto,
                last_tool_choice: ToolChoice::Auto,
                last_once_ceiling: Ceiling::Unlowered,
                last_thinking_recovery:
                    super::stream::thinking_stop::ThinkingRecovery::ReasoningOff,
                once_ceiling: Ceiling::Unlowered,
                thinking_ceiling: Ceiling::Unlowered,
            },
            in_turn_pass: InTurnPass::Open,
            recovering: false,
            carried: CarriedText {
                continued_text: String::new(),
                recovered_calls: 0,
                call_text_restored: false,
            },
            valid_tool_names,
            budgets: RetryBudgets::new(if use_structured {
                max_repair_attempts
            } else {
                0
            }),
            sent_back: super::reply::bounce::SentBack::default(),
            gathering: Gathering::default(),
            refused_streak: 0,
            edit_streaks: EditStreaks::default(),
            sent: SessionSent {
                request_count: Arc::default(),
                prompt_cut_named: false,
                last_sent: Arc::default(),
            },
            last_tool: String::new(),
            job_answer_held: false,
            report: FinalReport {
                reporting: None,
                requests: 0,
            },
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
    /// Replies in a row cut while a call was being written and gone on from
    /// ([`super::stream::cut_reply`]); reset by a request that ended uncut.
    pub(super) cuts_in_a_row: u32,
    /// Streams stopped for their thinking whose recovery lowered the reasoning
    /// (a level down, or off): never reset in a turn, since each one was
    /// followed by a request that may have gone well and the next one stopped
    /// again. At [`super::THINKING_STOP_LIMIT`] the turn ends incomplete. A
    /// stop that only tells the model is counted by `cuts_in_a_row`, and a
    /// stop while the final report is asked for by neither.
    pub(super) thinking_stops: u32,
    /// What those cuts add up to if the turn ends on them: the one reason
    /// they all share, or [`IncompleteReason::CutOff`] when they differ.
    cut_reason: Option<IncompleteReason>,
}

impl RetryBudgets {
    /// Counts one more reply cut for `reason`; the reason the turn gives if it
    /// ends on these cuts: their own when they are all of one kind (a length
    /// cut twice, a drop twice), the generic one when they differ.
    pub(super) fn count_cut(&mut self, reason: IncompleteReason) -> IncompleteReason {
        self.cuts_in_a_row += 1;
        let total = match self.cut_reason {
            None => reason,
            Some(earlier) if earlier == reason => reason,
            Some(_) => IncompleteReason::CutOff,
        };
        self.cut_reason = Some(total);
        total
    }

    /// A request ended uncut: the cuts before it no longer count.
    pub(super) fn reset_cuts(&mut self) {
        self.cuts_in_a_row = 0;
        self.cut_reason = None;
    }

    /// Fresh budgets for a run with `repair_left` structured repairs.
    pub(super) fn new(repair_left: u32) -> Self {
        Self {
            repair_left,
            ..Self::default()
        }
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
}
