//! A record replays to itself: the conversation's record, replayed into a
//! fresh reducer and written again by a fresh writer, is the same bytes but
//! where today's round trip is known to move. The golden record pins one
//! turn's bytes; this pins the round trip, for a plain answer, a fan and a
//! fold of reads, a compaction and a model switch between turns, a wait on
//! you allowed and one denied (the turn cancelled), a rejected draft, a
//! failed turn and a broken stream.
use super::{conversation, replayed, Rec};
use crate::turn::trace::Recorded;

/// The record's lines as the file holds them.
fn lines(rec: &Rec) -> Vec<String> {
    rec.lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap())
        .collect()
}

/// The record a fresh writer writes of `recorded` replayed.
fn round_trip(rec: &mut Rec, recorded: &Recorded) -> Rec {
    let (live, turns, _) = conversation(rec);
    let back = replayed(&live, &turns, recorded);
    let mut again = Rec::default();
    for (turn, (_, run)) in turns.iter().enumerate() {
        again.turn_ended(&back, turn, run);
    }
    again
}

#[test]
fn a_record_replayed_and_written_again_is_the_same_bytes() {
    let mut rec = Rec::default();
    conversation(&mut rec);
    let once = round_trip(&mut Rec::default(), &rec.read());
    let (written, again) = (lines(&rec), lines(&once));
    assert_eq!(again.len(), written.len());
    let moved: Vec<usize> = (0..written.len())
        .filter(|&index| again[index] != written[index])
        .collect();
    // Today's round trip moves two lines: the first turn, written before
    // the compaction and the model switch that followed it, takes them
    // back as placed after it; and the broken stream's long text, kept by
    // its two ends, is cut again.
    assert_eq!(moved, [2, 31]);
    let taken_back = written[2]
        .replacen(
            r#""asides":[]"#,
            r#""asides":[{"id":12,"kind":"context","label":"Compacted 40 messages → 6","request":null,"began":700,"ended":700,"compacting":false,"context":{"compaction":{"summary":null}},"on":null,"placed":"after"}]"#,
            1,
        )
        .replacen(
            r#""changes":[]"#,
            r#""changes":[{"id":11,"change":{"model":{"was":{"provider":"omlx","id":"a"},"is":{"provider":"omlx","id":"b"}}},"at":600,"placed":"after"}]"#,
            1,
        );
    assert_eq!(again[2], taken_back);
    assert!(written[31].contains(r#""skipped":1020"#));
    assert!(again[31].contains(r#""skipped":32"#));
    assert_eq!((written[31].len(), again[31].len()), (WRITTEN_31, AGAIN_31));
}

/// The broken stream's line as first written, and as written again.
const WRITTEN_31: usize = 4_846;
const AGAIN_31: usize = 4_836;
