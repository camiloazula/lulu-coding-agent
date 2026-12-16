//! What the run loop remembers of the calls it dispatched this run, so that it
//! can stop a repeat and say what the repeat would have returned: how often
//! each exact call was made (the repeat guard), the bodies it has delivered
//! (the redundant-result guard), the work ledger, and one line of each call's
//! result. All of it assumes a world that has not changed, so a change of the
//! workspace clears it; and all of it is about results the model *has*, so
//! when a result is shed from the request ([`SeenCalls::on_shed`]) the call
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

/// The most calls [`SeenCalls::note_done`] keeps: a report is short.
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
/// ([`SeenCalls::same_body`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SameBody {
    /// How many results of the call in a row had this body, this one included.
    pub(super) count: u32,
    /// The workspace changed since the one before it had the body: it came
    /// back unchanged after an edit, which says the edit did not matter to
    /// it, not that nothing happened.
    pub(super) after_change: bool,
}

impl SameBody {
    /// A call that did not run: no result the same call returned before.
    pub(super) const NONE: Self = Self {
        count: 0,
        after_change: false,
    };
}

/// A call as its result sits in the history: its id and a hash of that body.
type Instance = (String, u64);

fn instance(call_id: &str, body: &str) -> Instance {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    body.hash(&mut hasher);
    (call_id.to_string(), hasher.finish())
}

/// What `SeenCalls` keeps to forget one call by: the signature the repeat
/// guard counts it under, the result body the redundant-result guard hashed
/// (a call that ran), and the name and arguments its ledger line is keyed by.
struct SettledCall {
    signature: String,
    hash: Option<u64>,
    gathered: Option<u64>,
    name: String,
    args: String,
}

/// A call that settled, as [`SeenCalls::settle`] takes it.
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

impl<'a> Settling<'a> {
    /// A call that did not run (refused, held, or not decodable): no result
    /// hash and nothing gathered; a repeat of it is told `body`'s summary.
    pub(super) fn not_run(
        id: &'a str,
        signature: &'a str,
        name: &'a str,
        args: &'a str,
        body: &'a str,
    ) -> Self {
        Self {
            id,
            signature,
            name,
            args,
            result_hash: None,
            gathered: None,
            body,
            summary: SeenCalls::summarise(body),
        }
    }
}

pub(in crate::run) struct SeenCalls {
    /// The run whose calls these are: only a result of this run's own messages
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
    pub(in crate::run) ledger: WorkLedger,
    /// One line of what each call (by signature) returned.
    summaries: HashMap<String, String>,
    /// Every call that settled since the workspace last changed, by the
    /// instance its result is in the history.
    settled: HashMap<Instance, SettledCall>,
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
    pub(in crate::run) shed_said: crate::run::request::shed_report::ShedSaid,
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
    pub(in crate::run) polls: crate::run::guards::polling::Polls,
}

impl SeenCalls {
    /// The calls seen in the run `run_id`, none yet.
    pub(in crate::run) fn new(run_id: &str) -> Self {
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
            shed_said: crate::run::request::shed_report::ShedSaid::new(),
            reads_shed: false,
            reads_shed_said: false,
            forgotten: Vec::new(),
            done: Vec::new(),
            jobs_ended_seen: 0,
            polls: crate::run::guards::polling::Polls::default(),
        }
    }

    /// `ended` jobs have ended in the session: whether that is more than the
    /// last time the run looked. A job that ended is a change in the world
    /// (the files it wrote, the port it held), where its start is none.
    pub(in crate::run) fn jobs_ended(&mut self, ended: u64) -> bool {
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
    pub(in crate::run) fn done(&self) -> Vec<String> {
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
    pub(in crate::run) fn gate_is_waiting(&self) -> bool {
        self.counts.keys().any(|key| key.starts_with(DENIED_MARK))
    }

    /// Count one more call of `signature`; how many there have been, this one
    /// included.
    pub(in crate::run) fn count(&mut self, signature: &str) -> u32 {
        let seen = self.counts.entry(signature.to_string()).or_insert(0);
        *seen += 1;
        *seen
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
            SettledCall {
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
    pub(in crate::run) fn summary_of(&self, signature: &str) -> Option<&str> {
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
    pub(in crate::run) fn on_shed(&mut self, shed: &Shed) -> ShedKind {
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

    fn forget(&mut self, call: &SettledCall) {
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
mod tests;
