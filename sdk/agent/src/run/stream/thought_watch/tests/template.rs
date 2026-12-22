//! The loops the template bar reads: one fixed line and one line that is the
//! same sentence with a new name, path, number or phrase in it. The chorus
//! adds one for the fixed line and takes one for the new one, so its score
//! stays where it is however long the loop goes on
//! (`docs/design/engines.md`, "A thought that repeats itself is stopped
//! before its limit").
//!
//! Each is a lead of real prose and then the loop, which runs to at least
//! 16 KB with no name coming round.

use super::chorus::fresh;
use super::shapes::{Shape, LEAD_GROUNDING, LEAD_ZH};
use super::*;

/// How far into its loop a copy of one fixed line and one template line is
/// cut at the latest: the seventh copy is the first whose new line is a
/// template line, and the bar is 40 of them, so the cut is in the 46th copy.
const TEMPLATE_ROOM: usize = 4_600;

const FIXED: &str = "The check says 11 but I see 5.";

/// Every loop the template bar reads.
pub(super) fn template_loops() -> Vec<Shape> {
    let lead = LEAD_GROUNDING;
    vec![
        Shape::looped(
            "2 lines: a fixed one and a new name",
            lead,
            150,
            TEMPLATE_ROOM,
            |number| format!("{FIXED}\nMaybe lulu-{} is the sixth one.\n", fresh(number)),
        ),
        Shape::looped(
            "2 lines: a fixed one and a new path",
            lead,
            150,
            TEMPLATE_ROOM,
            |number| {
                format!(
                    "{FIXED}\nMaybe the grep also matched capabilities/{}/src/{}.rs.\n",
                    fresh(number),
                    fresh(number + 7)
                )
            },
        ),
        Shape::looped(
            "2 lines: a fixed one and a new number",
            lead,
            150,
            TEMPLATE_ROOM,
            |number| format!("{FIXED}\nMaybe the real count is {}.\n", 17 + number * 37),
        ),
        Shape::looped(
            "2 lines: a fixed one and a new phrase",
            lead,
            150,
            TEMPLATE_ROOM,
            |number| {
                format!(
                    "{FIXED}\nMaybe it also counts the {} {}.\n",
                    fresh(2 * number),
                    fresh(2 * number + 1)
                )
            },
        ),
        Shape::looped(
            "2 lines in Chinese: a fixed one and a new English name",
            LEAD_ZH,
            150,
            TEMPLATE_ROOM,
            |number| {
                format!(
                    "检查说有 11 处，可是我只看到 5 个。\n也许 lulu-{} 是第六个。\n",
                    fresh(number)
                )
            },
        ),
    ]
}

/// A loop of one fixed line and one template line is the template bar's: the
/// cut says so, with the bar's 40 lines and the bytes since the score rose
/// from nothing, and the chorus is nowhere near its own bar.
#[test]
fn a_fixed_line_and_a_template_line_are_cut_by_the_template_bar() {
    for shape in template_loops() {
        let mut watch = ThoughtWatch::new();
        let keep = pieces(&shape.text, 61)
            .into_iter()
            .find_map(|piece| watch.feed(piece))
            .unwrap_or_else(|| panic!("{}: no cut", shape.name));
        let hit = watch.fired().expect("a layer decided");
        assert_eq!(hit.rule, RepeatRule::StaleTemplate, "{}", shape.name);
        assert_eq!(hit.copies, 40, "{}: {hit:?}", shape.name);
        assert!(
            keep >= shape.loop_at && hit.period > 0,
            "{}: kept {keep}, {hit:?}",
            shape.name
        );
        let peak = watch.view().stale.expect("a peak");
        assert!(
            peak.template >= 40 && peak.template_at >= keep && peak.chorus < 10,
            "{}: {peak:?}",
            shape.name
        );
    }
}
