//! A stream's capture: kept whole while short, its start and end once long.

use super::*;

fn capture(chunks: &[&[u8]]) -> Capture {
    let mut capture = Capture::default();
    for chunk in chunks {
        capture.push(chunk);
    }
    capture
}

#[test]
fn a_short_stream_is_kept_whole_and_read_from_a_mark() {
    let capture = capture(&[b"one\n", b"two\n"]);
    let (all, end) = capture.since(0);
    assert_eq!(all, b"one\ntwo\n");
    assert_eq!(end, 8);
    let (rest, _) = capture.since(4);
    assert_eq!(rest, b"two\n");
    assert!(capture.since(8).0.is_empty());
}

#[test]
fn a_long_stream_keeps_its_start_and_its_end() {
    let mut capture = Capture::default();
    let line = vec![b'x'; 1000];
    for _ in 0..(MAX_STREAM_BYTES / 1000) {
        capture.push(&line);
    }
    capture.push(b"THE END");
    let (all, end) = capture.since(0);
    assert_eq!(end, capture.total);
    assert!(all.len() < MAX_STREAM_BYTES);
    assert!(all.ends_with(b"THE END"));
    assert!(
        String::from_utf8_lossy(&all).contains("bytes omitted"),
        "the dropped middle is said"
    );
    // A reader past the dropped middle gets the end alone.
    let (late, _) = capture.since(end - 7);
    assert_eq!(late, b"THE END");
}
