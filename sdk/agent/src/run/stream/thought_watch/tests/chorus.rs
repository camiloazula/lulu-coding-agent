//! The loops the chorus reads: a short block of fixed lines that comes round
//! with a thing or two that is new in each copy (a name, a path, a counter by
//! two, a hash). The new words are too few for the tally and the fixed lines
//! never stand together for the streak, so this is the shape of the
//! incident (`docs/design/engines.md`, "A thought that repeats itself is
//! stopped before its limit").
//!
//! Each is a lead of real prose and then the loop, which runs to at least
//! 16 KB with no name coming round, and each has the room it is cut within.

use super::shapes::{
    plugin_names, Jitter, Shape, LEAD_GROUNDING, LEAD_ZH, NEW_ROOM, SHORT_A, SHORT_B, SHORT_C,
};

/// How far into its loop a copy of two lines, one of them fixed, is cut at
/// the latest: the fixed line adds one and the new line takes one off, so
/// the score rises only where a name comes round, and the bar is reached by
/// the lines of the blank copies alone.
pub(super) const TWO_LINE_ROOM: usize = 14_500;

/// A name no copy has said: the plugin names, and then each of them again
/// with a number after it.
fn fresh(number: usize) -> String {
    let names = plugin_names();
    match number / names.len() {
        0 => names[number].to_string(),
        round => format!("{}{round}", names[number % names.len()]),
    }
}

/// Every loop the chorus reads.
pub(super) fn chorus_loops() -> Vec<Shape> {
    let lead = LEAD_GROUNDING;
    let mut shapes = vec![
        Shape::looped(
            "3 short lines + a bare name each copy",
            lead,
            150,
            NEW_ROOM,
            |number| {
                format!(
                    "{SHORT_A}\n{SHORT_B}\n{SHORT_C}\nMaybe lulu-{}.\n\n",
                    fresh(number)
                )
            },
        ),
        Shape::looped(
            "3 short lines + two new names each copy",
            lead,
            150,
            NEW_ROOM,
            |number| {
                format!(
                    "{SHORT_A}\n{SHORT_B}\n{SHORT_C}\nMaybe it counts lulu-{} and lulu-{} too.\n\n",
                    fresh(2 * number),
                    fresh(2 * number + 1)
                )
            },
        ),
        Shape::looped(
            "3 short lines + a new path each copy",
            lead,
            150,
            NEW_ROOM,
            |number| {
                format!(
                "{SHORT_A}\n{SHORT_B}\nMaybe the grep also matched capabilities/{}/src/{}.rs.\n{SHORT_C}\n\n",
                fresh(number),
                fresh(number + 7)
            )
            },
        ),
        Shape::looped("a counter by two", lead, 150, NEW_ROOM, |number| {
            format!(
                "Attempt {}: {SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n",
                2 * number + 2
            )
        }),
        Shape::looped(
            "a new commit hash each copy",
            lead,
            150,
            NEW_ROOM,
            |number| {
                let mut jitter = Jitter::seeded(7919 * (number as u64 + 1));
                let hash: String = (0..12)
                    .map(|_| char::from(b"0123456789abcdef"[jitter.below(16)]))
                    .collect();
                format!("{SHORT_A}\n{SHORT_B}\nThe last commit is {hash}.\n{SHORT_C}\n\n")
            },
        ),
        Shape::looped(
            "a new guessed number each copy",
            lead,
            150,
            NEW_ROOM,
            |number| {
                format!(
                    "{SHORT_A}\n{SHORT_B}\nMaybe the real count is {}.\n{SHORT_C}\n\n",
                    17 + number * 37
                )
            },
        ),
        Shape::looped(
            "a counter among six other numbers",
            lead,
            150,
            NEW_ROOM,
            |number| {
                format!(
                    "{SHORT_A}\nThe numbers I have are 11, 5, 3, 2, 40, 7 and pass {}.\n{SHORT_B}\n{SHORT_C}\n\n",
                    number + 1
                )
            },
        ),
        Shape::looped(
            "the incident: 3 lines and a lockfile name",
            lead,
            150,
            NEW_ROOM,
            |number| {
                format!(
                "{SHORT_A}\n{SHORT_B}\nMaybe the grep also matched lulu-{} in the lockfile.\n{SHORT_C}\n\n",
                fresh(number)
            )
            },
        ),
    ];
    shapes.extend(chinese());
    shapes.extend(two_lines());
    shapes
}

/// The same, in Chinese: the lines are said with a name or two in English.
fn chinese() -> Vec<Shape> {
    vec![
        Shape::looped(
            "Chinese, 3 lines + a new English name",
            LEAD_ZH,
            150,
            NEW_ROOM,
            |number| {
                format!(
                "检查说找到了 11 处。\n可是我数出来是 5 个插件。\n也许它把 lulu-{} 也算进去了。\n让我再看一遍。\n\n",
                fresh(number)
            )
            },
        ),
        Shape::looped(
            "Chinese, 3 lines + two new English names",
            LEAD_ZH,
            150,
            NEW_ROOM,
            |number| {
                format!(
                "检查说找到了 11 处。\n可是我数出来是 5 个插件。\n也许它把 lulu-{} 和 lulu-{} 也算进去了。\n让我再看一遍。\n\n",
                fresh(2 * number),
                fresh(2 * number + 1)
            )
            },
        ),
    ]
}

/// A copy of one fixed line and one that is new: the new line takes the point
/// off that the fixed one puts on, so the score stays where it is until a
/// name comes round. The plugin names come round after 174 copies, and the
/// loop is cut 35 copies later; with a name that never comes round it is not
/// cut (`limits.rs`).
fn two_lines() -> Vec<Shape> {
    let names = plugin_names();
    vec![Shape::looped(
        "2 lines: a fixed one and a name, 174 names then again",
        LEAD_GROUNDING,
        150,
        TWO_LINE_ROOM,
        |number| {
            format!(
                "The check says 11 but I see 5.\nMaybe lulu-{} is the sixth one.\n",
                names[number % names.len()]
            )
        },
    )]
}
