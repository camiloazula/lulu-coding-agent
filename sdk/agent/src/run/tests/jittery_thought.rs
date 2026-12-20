//! Thoughts that loop without copying themselves line for line, as the
//! deltas of a stream: a lead of prose that says nothing twice, and then the
//! loop. The exact rule reads neither; the thought watch's stale meter and
//! its wordless run do.

/// `count` words of made-up prose that never says one run of four twice,
/// from the `from`th on.
pub(super) fn fresh_prose(from: usize, count: usize) -> String {
    const CONSONANTS: &[u8] = b"bcdfgklmnprstvz";
    const VOWELS: &[u8] = b"aeiou";
    let mut text = String::new();
    for word in from..from + count {
        let number = word * 7919 % (75 * 75 * 75);
        for part in [number, number / 75, number / 5625] {
            let syllable = part % 75;
            text.push(char::from(CONSONANTS[syllable / 5]));
            text.push(char::from(VOWELS[syllable % 5]));
        }
        text.push(if word % 12 == 11 { '\n' } else { ' ' });
    }
    text
}

/// The lead: four deltas of about a hundred words.
fn lead() -> Vec<String> {
    (0..4).map(|part| fresh_prose(part * 105, 105)).collect()
}

/// A thought that goes round three lines in an order that changes, with a
/// counter in front and a blank line or two or three between the copies:
/// 40 copies, one to a delta.
pub(super) fn jittery_thought() -> Vec<String> {
    const LINES: [&str; 3] = [
        "The grounding check says the search found 11 hits for plugins.",
        "But I counted the plugin crates in the manifest and there are 5.",
        "Let me look at the grep output again and work out the pattern.",
    ];
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [1, 0, 2],
        [0, 2, 1],
        [2, 1, 0],
        [1, 2, 0],
        [2, 0, 1],
    ];
    let mut deltas = lead();
    for copy in 0..40 {
        let lines: Vec<&str> = ORDERS[copy % 6].iter().map(|at| LINES[*at]).collect();
        let blanks = "\n".repeat(1 + copy % 3);
        deltas.push(format!(
            "Attempt {}: {}\n{blanks}",
            copy + 1,
            lines.join("\n")
        ));
    }
    deltas
}

/// A thought that ends in a flood of dots: 40 deltas of 128 of them.
pub(super) fn flooding_thought() -> Vec<String> {
    let mut deltas = lead();
    deltas.extend((0..40).map(|_| ".".repeat(128)));
    deltas
}
