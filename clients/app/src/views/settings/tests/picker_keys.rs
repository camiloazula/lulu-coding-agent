//! Pins of the keys the colour picker's surfaces answer: each key plain
//! and with ⌘, ⇧, ⌃ and ⌥ held, and keys they do not know.

use gpui::{KeyDownEvent, Keystroke};

use super::*;
use crate::views::settings::appearance::AdjustedColour;
use crate::views::settings::picker::Surface;

/// Every modifier a pin holds a key with, and none.
const HELD: [&str; 5] = ["", "cmd-", "shift-", "ctrl-", "alt-"];

/// Which way a key moved the picker's colour: by the sign of its change in
/// saturation, value and hue; `None` when it shut the picker.
type Moved = Option<[i8; 3]>;

fn sign(change: f32) -> i8 {
    if change > 0.0 {
        1
    } else if change < 0.0 {
        -1
    } else {
        0
    }
}

/// What `stroke` on `surface` did to a picker opened afresh on the
/// background of `sheet`.
fn moved(sheet: &Sheet, cx: &mut TestAppContext, surface: Surface, stroke: &str) -> Moved {
    sheet.update(cx, |settings, window, cx| {
        settings.close_picker(window, cx);
        settings.toggle_picker(AdjustedColour::Background, window, cx);
    });
    let hsv = |sheet: &Sheet, cx: &mut TestAppContext| {
        sheet.read(cx, |settings, _| {
            let open = settings.appearance.picker.as_ref()?;
            Some((open.hsv.saturation, open.hsv.value, open.hsv.hue))
        })
    };
    let before = hsv(sheet, cx).unwrap();
    let event = KeyDownEvent {
        keystroke: Keystroke::parse(stroke).unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    sheet.update(cx, |settings, window, cx| {
        settings.picker_key(surface, &event, window, cx);
    });
    let after = hsv(sheet, cx)?;
    Some([
        sign(after.0 - before.0),
        sign(after.1 - before.1),
        sign(after.2 - before.2),
    ])
}

#[gpui::test]
fn the_picker_takes_its_keys_plain_or_with_shift(cx: &mut TestAppContext) {
    let still = Some([0, 0, 0]);
    let table: [(Surface, &str, Moved); 8] = [
        (Surface::Square, "left", Some([-1, 0, 0])),
        (Surface::Square, "right", Some([1, 0, 0])),
        (Surface::Square, "up", Some([0, 1, 0])),
        (Surface::Square, "down", Some([0, -1, 0])),
        (Surface::Hue, "left", Some([0, 0, -1])),
        (Surface::Hue, "right", Some([0, 0, 1])),
        (Surface::Hue, "up", still),
        (Surface::Square, "enter", None),
    ];
    // A sheet for each key, so that what one key moved does not take the
    // next to an edge.
    for (surface, key, answer) in table {
        let sheet = sheet_at(cx, &rich_config(), NavSection::Appearance);
        for held in HELD {
            let stroke = format!("{held}{key}");
            let expected = if held.is_empty() || held == "shift-" {
                answer
            } else {
                still
            };
            assert_eq!(
                moved(&sheet, cx, surface, &stroke),
                expected,
                "{surface:?} {stroke}"
            );
        }
    }
    let sheet = sheet_at(cx, &rich_config(), NavSection::Appearance);
    for key in ["tab", "a", "escape"] {
        assert_eq!(moved(&sheet, cx, Surface::Square, key), still, "{key}");
    }
}
