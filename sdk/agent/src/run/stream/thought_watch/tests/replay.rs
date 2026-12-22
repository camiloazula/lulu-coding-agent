//! Replaying a saved trace record through the watch, offline: what the
//! thinking policy (which cuts) and the reply policy (which only records)
//! make of each whole thought in it, to tune the thresholds on real data
//! (`just thought-watch`).

use serde_json::Value;

use super::*;

/// The environment variable that names the record to replay.
const RECORD_VARIABLE: &str = "THOUGHT_WATCH_RECORD";

/// Every thought a trace record holds whole, in the order of its lines: the
/// versions kept as a thought of their own, and the thoughts of a turn's
/// blocks that were not cut. (A thought only kept at its ends is not
/// replayed: there is nothing to read of it.) Each is returned with where
/// the record held it.
pub(super) fn thoughts_of(record: &str) -> Vec<(String, String)> {
    let mut thoughts = Vec::new();
    for (number, line) in record.lines().enumerate() {
        let Ok(line) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let at = format!("line {}", number + 1);
        match line.get("kind").and_then(Value::as_str) {
            Some("version") => {
                if let Some(thought) = line["body"].get("thought").and_then(Value::as_str) {
                    thoughts.push((format!("{at}, kept whole"), thought.to_string()));
                }
            }
            Some("turn") => {
                let blocks = line["body"]["blocks"].as_array().into_iter().flatten();
                for (block, found) in blocks.enumerate() {
                    let whole = found["block"] == "thinking" && found["cut"] == false;
                    if let (true, Some(text)) = (whole, found["text"].as_str()) {
                        thoughts.push((format!("{at}, block {block}"), text.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    thoughts
}

/// What both policies make of one thought.
fn replayed(text: &str) -> String {
    let mut watch = ThoughtWatch::new();
    let mut cut = None;
    let mut fed = 0;
    for piece in pieces(text, 64) {
        fed += piece.len();
        if let Some(keep) = watch.feed(piece) {
            let rule = watch.fired().map(|hit| hit.rule);
            cut = Some((keep, fed, rule));
            break;
        }
    }
    let thinking = match cut {
        Some((keep, fed, rule)) => format!("CUT at {fed} ({rule:?}), kept {keep}"),
        None => "not cut".to_string(),
    };
    let (own, reply) = (
        peak_under(StalePolicy::THINKING, text),
        peak_under(StalePolicy::REPLY, text),
    );
    format!(
        "{:7} bytes; thinking: {thinking}, streak {} at {}, tally {} at {}, chorus {} at {}, template {} at {}; reply: streak {} at {}, tally {} at {}, chorus {} at {}, template {} at {}{}",
        text.len(),
        own.streak,
        own.streak_at,
        own.tally,
        own.tally_at,
        own.chorus,
        own.chorus_at,
        own.template,
        own.template_at,
        reply.streak,
        reply.streak_at,
        reply.tally,
        reply.tally_at,
        reply.chorus,
        reply.chorus_at,
        reply.template,
        reply.template_at,
        if reply.streak >= StalePolicy::REPLY.streak_words
            || reply.tally >= StalePolicy::REPLY.tally_words
            || reply.chorus >= StalePolicy::REPLY.chorus_bar
            || reply.template >= StalePolicy::REPLY.template_bar
        {
            " (would fire)"
        } else {
            ""
        }
    )
}

/// The thoughts of the golden record are read back, those kept whole and
/// those kept uncut.
#[test]
fn a_record_gives_back_its_whole_thoughts() {
    let golden =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/trace-record.jsonl");
    let record = std::fs::read_to_string(golden).expect("the golden record");
    let thoughts = thoughts_of(&record);
    assert!(
        thoughts
            .iter()
            .any(|(_, text)| text == "Say hello.\nThen stop."),
        "{thoughts:?}"
    );
    let version = r#"{"v":1,"kind":"version","key":"k","body":{"thought":"a whole one"}}"#;
    assert_eq!(
        thoughts_of(&format!("{version}\nnot json\n")),
        [("line 1, kept whole".to_string(), "a whole one".to_string())]
    );
}

/// Both policies over every whole thought of the record named by
/// `THOUGHT_WATCH_RECORD` (a `.trace` file of a session), printed one to a
/// line. Run by hand: `just thought-watch`.
#[test]
#[ignore = "reads the record named by THOUGHT_WATCH_RECORD; run by hand with `just thought-watch`"]
fn a_saved_record_run_through_the_thought_watch() {
    let Ok(path) = std::env::var(RECORD_VARIABLE) else {
        println!("set {RECORD_VARIABLE} to the trace record to replay");
        return;
    };
    let record = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let thoughts = thoughts_of(&record);
    println!("{path}: {} whole thoughts", thoughts.len());
    for (at, text) in &thoughts {
        println!("{at}: {}", replayed(text));
    }
}

/// The repository's own markdown and Rust run through the thought watch
/// (neither is a thought, and a model quotes them): the files it cuts, and
/// the highest each of the four bars rose over the rest. Run by hand:
/// `just thought-watch`. (The generated notices files, which hold one licence
/// text under each crate that carries it, are left out.)
#[test]
#[ignore = "reads the whole repository; run by hand with `just thought-watch`"]
fn the_repositorys_files_run_through_the_thought_watch() {
    fn walk(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                if !matches!(
                    path.file_name().and_then(|name| name.to_str()),
                    Some("target" | ".git")
                ) {
                    walk(&path, found);
                }
            } else if path
                .extension()
                .is_some_and(|ext| ext == "md" || ext == "rs")
                && !path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("THIRD-PARTY-NOTICES"))
            {
                found.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut worst_streak = (0, String::new());
    let mut worst_tally = (0, String::new());
    let mut worst_chorus = (0, String::new());
    let mut worst_template = (0, String::new());
    let mut cut = 0;
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let peak = peak_of(&text);
        if cut_in_pieces(&text, 64).is_some() {
            cut += 1;
            println!("CUT {}: {peak:?}", path.display());
        }
        if peak.streak > worst_streak.0 {
            worst_streak = (peak.streak, path.display().to_string());
        }
        if peak.chorus > worst_chorus.0 {
            worst_chorus = (peak.chorus, path.display().to_string());
        }
        if peak.template > worst_template.0 {
            worst_template = (peak.template, path.display().to_string());
        }
        if peak.tally > worst_tally.0 {
            worst_tally = (peak.tally, path.display().to_string());
        }
    }
    println!(
        "{} files, {cut} cut; worst streak {worst_streak:?}, worst tally {worst_tally:?}, worst chorus {worst_chorus:?}, worst template {worst_template:?}",
        files.len()
    );
}
