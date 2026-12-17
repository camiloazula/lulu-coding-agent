//! The keys the terminal reads before the shell does: a paste and a copy,
//! held as they are on this platform.

use super::*;

/// Every modifier a pin holds a key with, and none.
const HELD: [&str; 6] = ["", "cmd-", "shift-", "ctrl-", "alt-", "ctrl-shift-"];

/// The strokes of `keys` that `reads`, each with each of [`HELD`].
fn read(keys: &[&str], reads: fn(&gpui_kit::Keystroke) -> bool) -> Vec<String> {
    keys.iter()
        .flat_map(|key| HELD.iter().map(move |held| format!("{held}{key}")))
        .filter(|stroke| reads(&gpui_kit::Keystroke::parse(stroke).unwrap()))
        .collect()
}

#[test]
fn a_paste_is_cmd_v_on_a_mac_and_ctrl_shift_v_or_shift_insert_elsewhere() {
    let pastes = read(&["v", "insert", "c", "x"], is_paste);
    if cfg!(target_os = "macos") {
        assert_eq!(pastes, ["cmd-v"]);
    } else {
        assert_eq!(pastes, ["ctrl-shift-v", "shift-insert"]);
    }
}

#[test]
fn a_copy_is_ctrl_shift_c_off_a_mac_and_none_on_one() {
    let copies = read(&["c", "v", "insert", "x"], is_copy);
    if cfg!(target_os = "macos") {
        assert!(copies.is_empty());
    } else {
        assert_eq!(copies, ["ctrl-shift-c"]);
    }
}
