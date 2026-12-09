//! What the run loop remembers of the calls it dispatched this run, so that it
//! can stop a repeat and say what the repeat would have returned: how often
//! each exact call was made (the repeat guard), the bodies it has delivered
//! (the redundant-result guard), the work ledger, and one line of each call's
//! result. All of it assumes a world that has not changed, so a change of the
//! workspace clears it; and all of it is about results the model *has*, so
//! when a result is shed from the request ([`CallMemory::on_shed`]) the call
//! is forgotten once, and the re-run the stub invites runs.
//!
//! That is one free re-run a call a run. A result of the same call shed again
//! is not forgotten and gets the stub that says to ask for less, so a model
//! with a window too small for a result cannot re-run it, have it shed and
//! re-run it again until the iteration cap: the second re-run is refused as a
//! repeat is.
//!
//! A call is named by its id, and an id names nothing alone (a provider may
//! reuse `call_0` in every response; an earlier turn's history holds ids of
//! its own), so a shed result is matched to a call of this run by the run that
//! made it and by the body it had.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use capabilities_core::budget::{Shed, ShedKind};
use capabilities_core::ToolIdentity;

use super::work_ledger::WorkLedger;

/// Prefix of a `counts` key that marks a call signature a gate denied.
const DENIED_MARK: &str = "\u{1}denied\u{0}";

/// The most bytes of the earlier result a repeat refusal repeats.
const SUMMARY_MAX_BYTES: usize = 200;

/// The most calls [`CallMemory::note_done`] keeps: a report is short.
const DONE_MAX_LINES: usize = 15;

/// One call of the run's record for the report the run writes when the model
/// gives none: the newest of its signature.
struct DoneCall {
    signature: String,
    line: String,
    /// It failed or changed the workspace: what a report must keep when the
    /// record is full, ahead of calls that only looked.
    notable: bool,
}

/// How a call's result compares with the last the same call returned
/// ([`CallMemory::same_body`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SameBody {
    /// How many results of the call in a row had this body, this one included.
    pub(super) count: u32,
    /// The workspace changed since the one before it had the body: it came
    /// back unchanged after an edit, which says the edit did not matter to
    /// it, not that nothing happened.
    pub(super) after_change: bool,
}

/// A call as its result sits in the history: its id and a hash of that body.
type Instance = (String, u64);

fn instance(call_id: &str, body: &str) -> Instance {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    body.hash(&mut hasher);
    (call_id.to_string(), hasher.finish())
}

/// What the memory keeps to forget one call by: the signature the repeat
/// guard counts it under, the result body the redundant-result guard hashed
/// (a call that ran), and the name and arguments its ledger line is keyed by.
struct Settled {
    signature: String,
    hash: Option<u64>,
    gathered: Option<u64>,
    name: String,
    args: String,
}

/// A call that settled, as [`CallMemory::settle`] takes it.
pub(super) struct Settling<'a> {
    pub(super) id: &'a str,
    /// The signature the repeat guard counts the call under.
    pub(super) signature: &'a str,
    pub(super) name: &'a str,
    /// The arguments, as the ledger keys them.
    pub(super) args: &'a str,
    /// The hash of the result body the redundant-result guard saw, for a
    /// call that ran.
    pub(super) result_hash: Option<u64>,
    /// The gathering state's name for the result (`Gathering::observe`), for a
    /// call that gathered.
    pub(super) gathered: Option<u64>,
    /// The result body as it entered the history.
    pub(super) body: &'a str,
    /// What the call returned, in one line: what a repeat is told.
    pub(super) summary: Option<String>,
}

pub(super) struct CallMemory {
    /// The run the memory is of: only a result of this run's own messages
    /// can be one of its calls.
    run: Arc<str>,
    /// How often each exact call (`name\0args`) was made this run, refused
    /// repeats included, and, under [`DENIED_MARK`], the denied ones.
    pub(super) counts: HashMap<String, u32>,
    /// How often each result body (by hash) has been delivered, and for which
    /// tool it was first.
    pub(super) result_seen: HashMap<u64, (String, u32)>,
    /// The last body each exact call (by signature) returned, by hash, and in
    /// how many results in a row it was that body. Unlike the rest, it
    /// survives a change of the workspace: a call that returns byte for byte
    /// what it returned before shows that nothing it looks at changed, which a
    /// poll of a running job is (see [`Self::same_body`]).
    same_call: HashMap<String, (u64, u32, u64)>,
    /// How many times the workspace changed this run ([`Self::clear`]): what
    /// tells whether a change came between two results of one call.
    epoch: u64,
    /// The actions done, as the model sees them in each request.
    pub(super) ledger: WorkLedger,
    /// One line of what each call (by signature) returned.
    summaries: HashMap<String, String>,
    /// Every call that settled since the workspace last changed, by the
    /// instance its result is in the history.
    settled: HashMap<Instance, Settled>,
    /// The signatures whose result was shed once this run: their one free
    /// re-run was given. Kept across changes of the workspace.
    shed_once: HashSet<String>,
    /// The results already shed, and the stub each got: the same result shed
    /// again (a request sheds the history's copy anew each time) is the same
    /// stub, and no second shed of its call.
    shed_results: HashMap<Instance, ShedKind>,
    /// The results a request of this run was already said to go without
    /// (`RunEvent::Shed`): a request built again from the history sheds
    /// them again, and that is no news. Kept across changes of the
    /// workspace.
    pub(super) shed_said: super::shed_report::ShedSaid,
    /// A request went without the result of a gathering call of this run: the
    /// window is what ends the turn's reading, and the model is told once
    /// ([`Self::take_reads_shed`]).
    reads_shed: bool,
    /// The model was told ([`Self::take_reads_shed`]). Kept across changes of
    /// the workspace: once a run.
    reads_shed_said: bool,
    /// The gathering results shed for the first time since the gathering
    /// state was last told ([`Self::take_forgotten`]).
    forgotten: Vec<u64>,
    /// A line for each call that ran, newest last, bounded, and kept across
    /// every change of the workspace (the ledger is not): what the run writes a
    /// report from when the model gives none (`final_report`).
    done: Vec<DoneCall>,
    /// How many jobs had ended the last time the run looked: a rise is a
    /// change in the world ([`Self::jobs_ended`]). Kept across changes.
    jobs_ended_seen: u64,
    /// The reads of a running job's files, for the poll guard.
    pub(super) polls: super::polling::Polls,
}

impl CallMemory {
    /// The memory of the run `run_id`.
    pub(super) fn new(run_id: &str) -> Self {
        Self {
            run: Arc::from(run_id),
            counts: HashMap::new(),
            result_seen: HashMap::new(),
            same_call: HashMap::new(),
            epoch: 0,
            ledger: WorkLedger::default(),
            summaries: HashMap::new(),
            settled: HashMap::new(),
            shed_once: HashSet::new(),
            shed_results: HashMap::new(),
            shed_said: super::shed_report::ShedSaid::new(),
            reads_shed: false,
            reads_shed_said: false,
            forgotten: Vec::new(),
            done: Vec::new(),
            jobs_ended_seen: 0,
            polls: super::polling::Polls::default(),
        }
    }

    /// `ended` jobs have ended in the session: whether that is more than the
    /// last time the run looked. A job that ended is a change in the world
    /// (the files it wrote, the port it held), where its start is none.
    pub(super) fn jobs_ended(&mut self, ended: u64) -> bool {
        let rose = ended > self.jobs_ended_seen;
        self.jobs_ended_seen = ended;
        rose
    }

    /// Note a call that ran, as one line: the call and how it ended. A call
    /// noted before under the same `signature` is replaced by this one, so a
    /// poll made thirty times is one line, the last. When the record is full the
    /// oldest call that only looked goes first, and a failure or a change goes
    /// only when nothing else is left: thirty polls must not push out the
    /// outcomes of the build, the lint and the tests.
    pub(super) fn note_done(&mut self, signature: &str, line: String, notable: bool) {
        self.done.retain(|call| call.signature != signature);
        self.done.push(DoneCall {
            signature: signature.to_string(),
            line,
            notable,
        });
        if self.done.len() > DONE_MAX_LINES {
            let at = self.done.iter().position(|call| !call.notable).unwrap_or(0);
            self.done.remove(at);
        }
    }

    /// The calls noted, oldest first.
    pub(super) fn done(&self) -> Vec<String> {
        self.done.iter().map(|call| call.line.clone()).collect()
    }

    /// The gathering results shed from a request for the first time since
    /// this was last asked: what the model no longer has, for the gathering
    /// state to forget.
    pub(super) fn take_forgotten(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.forgotten)
    }

    /// Whether the model is to be told, now and not again this run, that
    /// shedding began to drop what it read this turn.
    pub(super) fn take_reads_shed(&mut self) -> bool {
        let tell = self.reads_shed && !self.reads_shed_said;
        self.reads_shed_said |= tell;
        tell
    }

    /// Whether a gate refused a call and no other call has run since. Gathering
    /// is then open even when its streak is at the limit: the refusal may be asking
    /// for a read (the project guide), and the model cannot make the change it
    /// is told to make without it. The next call that runs forgives the
    /// refusal and the limit holds again.
    pub(super) fn gate_is_waiting(&self) -> bool {
        self.counts.keys().any(|key| key.starts_with(DENIED_MARK))
    }

    /// Count one more call of `signature`; how many there have been, this one
    /// included.
    pub(super) fn count(&mut self, signature: &str) -> u32 {
        let seen = self.counts.entry(signature.to_string()).or_insert(0);
        *seen += 1;
        *seen
    }

    /// Take back the count of one call of `signature`: it was held by a guard
    /// that asks for something before the call (the guide guard), and a call
    /// made again once that is done is no repeat of it.
    pub(super) fn uncount(&mut self, signature: &str) {
        if let Some(seen) = self.counts.get_mut(signature) {
            *seen = seen.saturating_sub(1);
        }
    }

    /// A gate refused the call of `signature`.
    pub(super) fn mark_denied(&mut self, signature: &str) {
        self.counts.insert(format!("{DENIED_MARK}{signature}"), 0);
    }

    /// A gate refused a call, and then another call ran: what the gate wanted
    /// may have happened since (the guide it asked to be read now was), so the
    /// denied call is not a repeat if it comes again. With nothing run in
    /// between, the same call is still counted, so a model re-sending a
    /// refused call is stopped.
    pub(super) fn forgive_denied(&mut self) {
        let denied: Vec<String> = self
            .counts
            .keys()
            .filter_map(|key| key.strip_prefix(DENIED_MARK))
            .map(str::to_string)
            .collect();
        for signature in denied {
            self.counts.remove(&format!("{DENIED_MARK}{signature}"));
            self.counts.remove(&signature);
        }
    }

    /// A call settled: remember what it takes to say what it returned and to
    /// forget it.
    pub(super) fn settle(&mut self, call: &Settling<'_>) {
        if let Some(line) = &call.summary {
            self.summaries
                .insert(call.signature.to_string(), line.clone());
        }
        let key = instance(call.id, call.body);
        // A new result under an id and a body an earlier one had is not the
        // one that was shed.
        self.shed_results.remove(&key);
        self.settled.insert(
            key,
            Settled {
                signature: call.signature.to_string(),
                hash: call.result_hash,
                gathered: call.gathered,
                name: call.name.to_string(),
                args: call.args.to_string(),
            },
        );
    }

    /// What a result of `call` returned, in one line, as a repeat is told it:
    /// the envelope's summary or the first line of its error, at most
    /// [`SUMMARY_MAX_BYTES`].
    pub(super) fn summarise(result: &str) -> Option<String> {
        capabilities_core::result_summary_line(result, SUMMARY_MAX_BYTES)
    }

    /// One line of what an earlier call of `signature` returned, when known.
    pub(super) fn summary_of(&self, signature: &str) -> Option<&str> {
        self.summaries.get(signature).map(String::as_str)
    }

    /// The world changed: nothing recorded is guaranteed to still hold. What
    /// each exact call last returned ([`Self::same_body`]) is kept: it is
    /// compared with the next result, not trusted.
    pub(super) fn clear(&mut self) {
        self.epoch += 1;
        self.clear_guards();
        self.polls.clear();
        self.ledger.clear();
    }

    /// A line whose only effect was to print ran: what the guards count of
    /// the calls made is stale (a poll of a job that changed is not a repeat),
    /// but nothing the ledger lists was undone.
    pub(super) fn clear_guards(&mut self) {
        self.counts.clear();
        self.result_seen.clear();
        self.summaries.clear();
        self.settled.clear();
        self.forgotten.clear();
    }

    /// The result of the exact call `signature` has the body `hash`: how many
    /// results of that call in a row have had it, this one included, and
    /// whether the workspace changed since the one before. A call that returns
    /// the same body twice with nothing changed between has nothing new to
    /// tell: the redundant-result guard answers it with a nudge, where it
    /// would otherwise take each poll of a running job for a fresh result.
    /// After a change it is not that: a test that fails the same way after an
    /// edit is a result the model needs whole.
    pub(super) fn same_body(&mut self, signature: &str, hash: u64) -> SameBody {
        let epoch = self.epoch;
        let seen = self
            .same_call
            .entry(signature.to_string())
            .or_insert((hash, 0, epoch));
        let after_change = seen.2 != epoch;
        if seen.0 == hash {
            seen.1 += 1;
        } else {
            *seen = (hash, 1, epoch);
        }
        seen.2 = epoch;
        SameBody {
            count: seen.1,
            after_change: after_change && seen.1 > 1,
        }
    }

    /// A result is being shed from the request (its body becomes a stub), and
    /// the stub that goes in its place is the answer. The first time a call's
    /// result is shed this run the call is forgotten: the model no longer has
    /// what it returned, so the repeat guard no longer counts it, the
    /// redundant-result guard no longer knows its body, the ledger no longer
    /// lists it and no summary is kept, and the stub invites a re-run
    /// ([`ShedKind::First`]). A result of the same call shed again is not
    /// forgotten, so a repeat of the call is refused as any repeat is, and
    /// its stub says to ask for less ([`ShedKind::Again`]).
    ///
    /// A result that is not a call of this run's (another run's, from the
    /// history carried into this one; one whose body is not what the call
    /// returned, as an id a provider reused) leaves everything as it is.
    pub(super) fn on_shed(&mut self, shed: &Shed) -> ShedKind {
        if shed.run_id.as_deref() != Some(&*self.run) {
            return ShedKind::First;
        }
        let key = instance(&shed.call_id, &shed.body);
        if let Some(kind) = self.shed_results.get(&key) {
            return *kind;
        }
        let Some(call) = self.settled.remove(&key) else {
            return ShedKind::First;
        };
        self.reads_shed |= ToolIdentity::parse(&call.name).is_some_and(ToolIdentity::is_gathering);
        let kind = if self.shed_once.insert(call.signature.clone()) {
            self.forget(&call);
            self.forgotten.extend(call.gathered);
            ShedKind::First
        } else {
            ShedKind::Again
        };
        self.shed_results.insert(key, kind);
        kind
    }

    fn forget(&mut self, call: &Settled) {
        self.counts.remove(&call.signature);
        self.counts
            .remove(&format!("{DENIED_MARK}{}", call.signature));
        self.summaries.remove(&call.signature);
        // The model no longer has the body it would be compared with.
        self.same_call.remove(&call.signature);
        if let Some(hash) = call.hash {
            self.result_seen.remove(&hash);
        }
        self.ledger.remove(&call.name, &call.args);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = r#"{"code":"ok","summary":"FILE a.rs (lines 1-3 of 3)"}"#;
    const ARGS: &str = "{\"path\":\"a.rs\"}";

    fn settled(memory: &mut CallMemory, id: &str, signature: &str, body: &str) {
        memory.count(signature);
        memory.settle(&Settling {
            id,
            signature,
            name: "read",
            args: ARGS,
            result_hash: Some(7),
            // Result `cN` is the gathering state's `N`.
            gathered: id.trim_start_matches('c').parse().ok(),
            body,
            summary: CallMemory::summarise(OK),
        });
        memory.ledger.record("read", ARGS, OK);
        memory.result_seen.insert(7, ("read".into(), 1));
    }

    fn shed(call_id: &str, run: &str, body: &str) -> Shed {
        Shed {
            call_id: call_id.into(),
            run_id: Some(Arc::from(run)),
            body: Arc::from(body),
        }
    }

    /// The first shed of a call's result forgets the call everywhere, and
    /// only that call's.
    #[test]
    fn the_first_shed_forgets_the_call_everywhere_and_only_that_call() {
        let mut memory = CallMemory::new("run");
        settled(&mut memory, "c1", "read\0a", "body a");
        memory.count("read\0b");
        memory.summaries.insert("read\0b".into(), "kept".into());
        assert_eq!(
            memory.summary_of("read\0a"),
            Some("FILE a.rs (lines 1-3 of 3)")
        );
        assert_eq!(
            memory.on_shed(&shed("c1", "run", "body a")),
            ShedKind::First
        );
        assert_eq!(memory.counts.get("read\0a"), None);
        assert_eq!(memory.summary_of("read\0a"), None);
        assert!(!memory.result_seen.contains_key(&7));
        assert!(memory.ledger.render().is_none());
        assert_eq!(memory.counts.get("read\0b"), Some(&1));
        assert_eq!(memory.summary_of("read\0b"), Some("kept"));
    }

    /// One free re-run a call a run: the same call's next result shed is
    /// kept in the guards and gets the stub that says to ask for less. A
    /// request that sheds the same result again gets the same answer, and
    /// forgets nothing more.
    #[test]
    fn a_call_shed_again_is_not_forgotten() {
        let mut memory = CallMemory::new("run");
        settled(&mut memory, "c1", "read\0a", "body a");
        assert_eq!(
            memory.on_shed(&shed("c1", "run", "body a")),
            ShedKind::First
        );
        assert_eq!(
            memory.on_shed(&shed("c1", "run", "body a")),
            ShedKind::First
        );
        // Re-run, and its result shed too.
        settled(&mut memory, "c2", "read\0a", "body a 2");
        assert_eq!(
            memory.on_shed(&shed("c2", "run", "body a 2")),
            ShedKind::Again
        );
        assert_eq!(memory.counts.get("read\0a"), Some(&1), "still counted");
        assert!(memory.summary_of("read\0a").is_some());
        assert!(memory.ledger.render().is_some());
        // Shed again in a later request: the same stub, no change.
        assert_eq!(
            memory.on_shed(&shed("c2", "run", "body a 2")),
            ShedKind::Again
        );
        // The free re-run survives a change of the workspace: it is per run.
        memory.clear();
        settled(&mut memory, "c3", "read\0a", "body a 3");
        assert_eq!(
            memory.on_shed(&shed("c3", "run", "body a 3")),
            ShedKind::Again
        );
    }

    /// A result of another run's (an earlier turn's saved history, carried
    /// into this one) or with another body (an id a provider reused) is not
    /// a call of this run's: its count, summary and ledger line stand.
    #[test]
    fn a_shed_result_that_is_not_this_runs_call_forgets_nothing() {
        let mut memory = CallMemory::new("run");
        settled(&mut memory, "call_0", "read\0a", "body a");
        for other in [
            shed("call_0", "an-earlier-run", "body a"),
            shed("call_0", "run", "another body under the same id"),
            Shed {
                call_id: "call_0".into(),
                run_id: None,
                body: Arc::from("body a"),
            },
            shed("recovered-1", "run", "body a"),
        ] {
            assert_eq!(memory.on_shed(&other), ShedKind::First);
            assert_eq!(memory.counts.get("read\0a"), Some(&1), "{other:?}");
            assert!(memory.summary_of("read\0a").is_some(), "{other:?}");
            assert!(memory.ledger.render().is_some(), "{other:?}");
            assert!(memory.result_seen.contains_key(&7), "{other:?}");
        }
        // The call itself is still forgotten by its own result.
        assert_eq!(
            memory.on_shed(&shed("call_0", "run", "body a")),
            ShedKind::First
        );
        assert_eq!(memory.counts.get("read\0a"), None);
    }

    /// The first result of a gathering call of this run that is shed is told
    /// once; a result of another run's, or one the memory forgot with a
    /// change, is not this turn's reading.
    #[test]
    fn shedding_this_runs_own_reads_is_told_once() {
        let mut memory = CallMemory::new("run");
        settled(&mut memory, "c1", "read\0a", "body a");
        settled(&mut memory, "c2", "read\0b", "body b");
        assert!(!memory.take_reads_shed());
        memory.on_shed(&shed("c1", "an-earlier-run", "body a"));
        assert!(!memory.take_reads_shed(), "an earlier turn's result");
        memory.on_shed(&shed("c1", "run", "body a"));
        assert!(memory.take_reads_shed());
        memory.on_shed(&shed("c2", "run", "body b"));
        assert!(!memory.take_reads_shed(), "once a run");
    }

    /// The model is told of reading that was left out, not of a change that
    /// was: a shed `write` or `bash` result is no gathering.
    #[test]
    fn shedding_a_result_that_is_no_gathering_is_not_told() {
        let mut memory = CallMemory::new("run");
        for (id, name) in [("w1", "write"), ("b1", "bash"), ("e1", "edit")] {
            memory.settle(&Settling {
                id,
                signature: &format!("{name}\0a"),
                name,
                args: ARGS,
                result_hash: None,
                gathered: None,
                body: "body",
                summary: None,
            });
            memory.on_shed(&shed(id, "run", "body"));
        }
        assert!(!memory.take_reads_shed());
    }

    /// The first shed of a call's result is handed on, once, to the gathering
    /// state to forget; the same call shed again is not (it was not
    /// forgotten), and a change of the workspace drops what was not handed
    /// on.
    #[test]
    fn the_first_shed_of_a_call_is_handed_on_once() {
        let mut memory = CallMemory::new("run");
        settled(&mut memory, "c1", "read\0a", "body a");
        settled(&mut memory, "c2", "read\0b", "body b");
        assert!(memory.take_forgotten().is_empty());
        memory.on_shed(&shed("c1", "an-earlier-run", "body a"));
        assert!(memory.take_forgotten().is_empty(), "another run's result");
        memory.on_shed(&shed("c1", "run", "body a"));
        assert_eq!(memory.take_forgotten(), vec![1]);
        assert!(memory.take_forgotten().is_empty(), "once");
        // The re-run is shed again: not forgotten, so not handed on.
        settled(&mut memory, "c3", "read\0a", "body a 2");
        memory.on_shed(&shed("c3", "run", "body a 2"));
        assert!(memory.take_forgotten().is_empty());
        memory.on_shed(&shed("c2", "run", "body b"));
        memory.clear();
        assert!(memory.take_forgotten().is_empty());
    }

    #[test]
    fn a_denied_call_is_waited_on_until_another_call_runs() {
        let mut memory = CallMemory::new("run");
        assert!(!memory.gate_is_waiting());
        memory.count("write\0a");
        memory.mark_denied("write\0a");
        assert!(memory.gate_is_waiting());
        memory.forgive_denied();
        assert!(!memory.gate_is_waiting());
        assert_eq!(memory.counts.get("write\0a"), None, "forgiven, not counted");
    }

    /// A body counts in a row per exact call, survives a change of the
    /// workspace, starts again when it differs, and is forgotten when its
    /// result is shed.
    #[test]
    fn the_same_body_counts_per_call_across_a_change() {
        let mut memory = CallMemory::new("run");
        let count = |memory: &mut CallMemory, signature, hash| memory.same_body(signature, hash);
        assert_eq!(count(&mut memory, "poll", 1).count, 1);
        assert_eq!(count(&mut memory, "poll", 1).count, 2);
        memory.clear();
        let after = count(&mut memory, "poll", 1);
        assert_eq!(after.count, 3, "kept across a change");
        assert!(after.after_change, "and says a change came between");
        let again = count(&mut memory, "poll", 1);
        assert!(!again.after_change, "nothing changed since the last");
        assert_eq!(count(&mut memory, "other", 1).count, 1, "per call");
        assert_eq!(
            count(&mut memory, "poll", 2).count,
            1,
            "a new body starts again"
        );
        assert_eq!(count(&mut memory, "poll", 1).count, 1);
    }

    /// What ran is kept across a change of the workspace, newest last, and is
    /// bounded.
    #[test]
    fn the_calls_that_ran_are_kept_across_a_change_and_bounded() {
        let mut memory = CallMemory::new("run");
        for i in 0..20 {
            memory.note_done(&format!("sig {i}"), format!("call {i}"), false);
            memory.clear();
        }
        let done = memory.done();
        assert_eq!(done.len(), DONE_MAX_LINES);
        assert_eq!(done.last().map(String::as_str), Some("call 19"));
        assert_eq!(done.first().map(String::as_str), Some("call 5"));
    }

    /// A call made again replaces its earlier line, and when the record is
    /// full the calls that only looked go before the failures and changes.
    #[test]
    fn a_repeat_replaces_its_line_and_a_full_record_drops_lookers_first() {
        let mut memory = CallMemory::new("run");
        for gate in ["clippy", "deny", "test"] {
            memory.note_done(gate, format!("{gate}: failed"), true);
        }
        for i in 0..30 {
            memory.note_done("poll", format!("poll: ok {i}"), false);
        }
        assert_eq!(memory.done().len(), 4, "thirty polls are one line");
        assert_eq!(
            memory.done().last().map(String::as_str),
            Some("poll: ok 29")
        );
        for i in 0..40 {
            memory.note_done(&format!("poll {i}"), format!("poll {i}"), false);
        }
        let done = memory.done();
        assert_eq!(done.len(), DONE_MAX_LINES);
        for gate in ["clippy: failed", "deny: failed", "test: failed"] {
            assert!(done.iter().any(|line| line == gate), "{gate} in {done:?}");
        }
    }
}
