//! A session's trace record: reading lines, trimming to its bounds, appends, two writers.

use super::*;
use serde_json::json;

fn turn(run: &str, refs: &[&str], pad: usize) -> TraceLine {
    TraceLine::new(TraceEntry::Turn {
        run: run.to_string(),
        refs: refs.iter().map(|key| (*key).to_string()).collect(),
        body: json!({ "pad": "x".repeat(pad) }),
    })
}

fn key(n: u8) -> String {
    format!("{n:032x}")
}

fn version(key: &str, pad: usize) -> TraceLine {
    TraceLine::new(TraceEntry::Version {
        key: key.to_string(),
        body: json!({ "text": "v".repeat(pad) }),
    })
}

fn after(run: &str) -> TraceLine {
    TraceLine::new(TraceEntry::After {
        run: run.to_string(),
        body: json!({ "changes": [] }),
    })
}

fn text(lines: &[TraceLine]) -> String {
    lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap() + "\n")
        .collect()
}

fn runs(lines: &str) -> Vec<String> {
    parse(lines)
        .lines
        .iter()
        .filter_map(|line| match &line.entry {
            TraceEntry::Turn { run, .. } => Some(run.clone()),
            _ => None,
        })
        .collect()
}

fn held(names: &[&str]) -> HashSet<String> {
    names.iter().map(ToString::to_string).collect()
}

#[test]
fn a_line_is_known_by_its_envelope_alone() {
    let line = serde_json::to_string(&turn("r", &[], 0)).unwrap();
    assert!(line.starts_with(&prefix("turn")), "{line}");
    let line = serde_json::to_string(&version(&key(7), 1)).unwrap();
    assert_eq!(version_key(&line), Some(key(7).as_str()));
    assert_eq!(is_trace_leftover("s1.trace.lock"), Some("s1"));
    assert_eq!(is_trace_leftover("s1.trace.123-456-0.tmp"), Some("s1"));
    assert_eq!(is_trace_leftover("s1.trace"), None);
}

#[test]
fn what_does_not_read_is_counted_and_passed_over() {
    let good = serde_json::to_string(&turn("r", &[], 0)).unwrap();
    let other = good.replace("\"v\":1", "\"v\":99");
    let content = format!("{good}\nnot json\n{other}\n{{\"v\":1,\"kind\":\"turn\"\n");
    let file = parse(&content);
    assert_eq!(file.lines.len(), 1);
    assert_eq!(file.skipped, 3);
}

#[test]
fn a_trim_keeps_the_newest_turns_the_transcript_holds_and_what_they_need() {
    let content = text(&[
        version(&key(1), 0),
        turn("one", &[&key(1)], 0),
        after("one"),
        version(&key(2), 0),
        turn("gone", &[&key(2)], 0),
        turn("two", &[&key(1)], 0),
        turn("two", &[&key(1)], 0),
    ]);
    let kept = trimmed(&content, Some(&held(&["one", "two"])));
    assert_eq!(
        runs(&kept),
        ["one", "two"],
        "a turn given twice is kept once"
    );
    assert!(kept.contains(&key(1)));
    assert!(!kept.contains(&key(2)), "{kept}");
    assert!(
        kept.contains("\"kind\":\"after\""),
        "what came after survives"
    );
    // A transcript that cannot be read holds every run.
    assert_eq!(runs(&trimmed(&content, None)), ["one", "gone", "two"]);
}

/// A thought a turn keeps whole is a version line whose body is the thought's
/// text, which its turn refers to: it goes when the turn does, and stays while
/// the turn does.
#[test]
fn a_thought_kept_whole_goes_with_its_turn() {
    let thought = |key: &str, text: &str| {
        TraceLine::new(TraceEntry::Version {
            key: key.to_string(),
            body: serde_json::Value::String(text.to_string()),
        })
    };
    let content = text(&[
        thought(&key(1), "the thought of the old turn"),
        turn("old", &[&key(1)], 0),
        thought(&key(2), "the thought of the new turn"),
        turn("new", &[&key(2)], 0),
    ]);
    let kept = trimmed(&content, Some(&held(&["new"])));
    assert_eq!(runs(&kept), ["new"]);
    assert!(kept.contains("the thought of the new turn"), "{kept}");
    assert!(!kept.contains("the thought of the old turn"), "{kept}");
    let both = trimmed(&content, Some(&held(&["old", "new"])));
    assert!(both.contains("the thought of the old turn"), "{both}");
}

/// The bound holds in bytes, versions and after-lines counted, and the
/// oldest turns go first.
#[test]
fn a_trim_holds_the_byte_bound_counting_every_line() {
    let big = usize::try_from(TRACE_MAX_BYTES / 16).unwrap();
    let mut lines = Vec::new();
    for n in 0..12u8 {
        lines.push(version(&key(n), big));
        let run = format!("r{n}");
        lines.push(turn(&run, &[&key(n)], 1_000));
        lines.push(after(&run));
    }
    let names: Vec<String> = (0..12).map(|n| format!("r{n}")).collect();
    let kept = trimmed(&text(&lines), Some(&names.iter().cloned().collect()));
    let bytes = u64::try_from(kept.len()).unwrap();
    assert!(bytes <= TRACE_MAX_BYTES * TRIM_TO_PERCENT / 100, "{bytes}");
    let left = runs(&kept);
    assert!(!left.is_empty() && left.len() < 12, "{left:?}");
    assert_eq!(left.last().map(String::as_str), Some("r11"));
}

/// One turn past the bound alone keeps the record a record: the newest
/// turn stays, the older go, and its versions go as far as they must.
#[test]
fn an_oversized_newest_turn_is_kept_and_the_record_is_never_empty() {
    let huge = usize::try_from(TRACE_MAX_BYTES * 4 / 5).unwrap();
    let content = text(&[
        turn("old", &[], 10),
        version(&key(1), usize::try_from(TRACE_MAX_BYTES / 2).unwrap()),
        turn("new", &[&key(1)], huge),
    ]);
    let kept = trimmed(&content, Some(&held(&["old", "new"])));
    assert_eq!(runs(&kept), ["new"]);
    assert!(u64::try_from(kept.len()).unwrap() <= TRACE_MAX_BYTES);
    assert!(
        !kept.contains("\"kind\":\"version\""),
        "its version did not fit"
    );
    let alone = text(&[turn("only", &[], huge)]);
    assert_eq!(runs(&trimmed(&alone, Some(&held(&["only"])))), ["only"]);
}

fn store_with(id: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let record = trace_file_path_in(dir.path(), id).unwrap();
    let transcript = log_path_in(dir.path(), id).unwrap();
    let session = json!({ "type": "session", "id": id, "at": "2026-12-02T00:00:00Z" });
    let messages = json!({
        "type": "messages", "at": "2026-12-02T00:00:00Z", "from": 0,
        "messages": [{ "role": "user", "run_id": "r1" }],
    });
    std::fs::write(&transcript, format!("{session}\n{messages}\n")).unwrap();
    (dir, record, transcript)
}

fn written(lines: &[TraceLine]) -> Vec<String> {
    lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap())
        .collect()
}

#[test]
fn an_append_starts_on_a_line_of_its_own_and_writes_a_version_once() {
    let (_dir, record, transcript) = store_with("s");
    std::fs::write(&record, "{\"v\":1,\"kind\":\"tu").unwrap();
    let lines = [version(&key(1), 1), turn("r1", &[&key(1)], 0)];
    write(&record, &transcript, &written(&lines)).unwrap();
    write(&record, &transcript, &written(&lines)).unwrap();
    let file = parse(&std::fs::read_to_string(&record).unwrap());
    assert_eq!((file.lines.len(), file.skipped), (3, 1));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&record).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

/// A version a trim let go is written again when a turn refers to it.
#[test]
fn a_version_a_trim_let_go_is_written_again() {
    let (_dir, record, transcript) = store_with("s");
    let kept = text(&[turn("r1", &[], 0)]);
    std::fs::write(&record, kept).unwrap();
    write(
        &record,
        &transcript,
        &written(&[version(&key(1), 1), turn("r1", &[&key(1)], 0)]),
    )
    .unwrap();
    assert!(std::fs::read_to_string(&record).unwrap().contains(&key(1)));
}

/// The hundred-and-first turn cuts the record back to the newest
/// seventy-five, by the transcript's runs; one that cannot be read keeps
/// every run.
#[test]
fn the_turn_bound_cuts_the_record_back() {
    let (_dir, record, transcript) = store_with("s");
    std::fs::write(&transcript, "not a transcript").unwrap();
    for n in 0..=TRACE_MAX_TURNS {
        write(
            &record,
            &transcript,
            &written(&[turn(&format!("r{n}"), &[], 0)]),
        )
        .unwrap();
    }
    let left = runs(&std::fs::read_to_string(&record).unwrap());
    assert_eq!(left.len(), TRACE_MAX_TURNS * 3 / 4);
    assert_eq!(left.last(), Some(&format!("r{TRACE_MAX_TURNS}")));
}

#[cfg(unix)]
#[test]
fn a_link_in_the_records_place_is_not_followed() {
    let (dir, record, transcript) = store_with("s");
    let elsewhere = dir.path().join("elsewhere");
    std::fs::write(&elsewhere, "").unwrap();
    std::os::unix::fs::symlink(&elsewhere, &record).unwrap();
    assert!(write(&record, &transcript, &written(&[turn("r1", &[], 0)])).is_err());
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "");
}

/// Two writers of one record, each taking the lock: no line is lost, the
/// cut-backs included.
#[test]
fn two_writers_lose_no_line() {
    let (dir, record, transcript) = store_with("s");
    std::fs::write(&transcript, "unreadable").unwrap();
    let lock_path = trace_lock_path_in(dir.path(), "s").unwrap();
    let writer = |name: &'static str| {
        let (record, transcript, lock_path) =
            (record.clone(), transcript.clone(), lock_path.clone());
        std::thread::spawn(move || {
            for n in 0..30 {
                let _held = lock(&lock_path).unwrap();
                let line = written(&[turn(&format!("{name}{n}"), &[], 0)]);
                write(&record, &transcript, &line).unwrap();
            }
        })
    };
    let (first, second) = (writer("a"), writer("b"));
    first.join().unwrap();
    second.join().unwrap();
    assert_eq!(runs(&std::fs::read_to_string(&record).unwrap()).len(), 60);
}
