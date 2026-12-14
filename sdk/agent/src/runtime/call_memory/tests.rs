//! What the run loop remembers of its calls: sheds, denied calls, bodies, the record's bound.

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
