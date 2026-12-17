//! What a key and a paste write to the shell: text, editing, cursor and function keys, alt.

use super::*;

fn press(stroke: &str) -> Keystroke {
    Keystroke::parse(stroke).expect("a stroke")
}

/// A key that types `text`, as the platform reports it.
fn typed(key: &str, text: &str) -> Keystroke {
    Keystroke {
        key: key.to_string(),
        key_char: Some(text.to_string()),
        ..Keystroke::default()
    }
}

fn bytes(stroke: &str) -> Option<Vec<u8>> {
    encode(&press(stroke), TermMode::NONE)
}

#[test]
fn typed_text_is_left_to_the_text_input() {
    for (key, text) in [
        ("a", "a"),
        ("a", "A"),
        ("space", " "),
        ("e", "é"),
        ("1", "!"),
    ] {
        assert_eq!(
            encode(&typed(key, text), TermMode::NONE),
            None,
            "{text}: the input handler writes it, so this must not"
        );
    }
    assert_eq!(
        encode(&press("shift"), TermMode::NONE),
        None,
        "a modifier alone"
    );
}

/// A key with modifiers that typed `text`, as the platform reports it.
fn composed(stroke: &str, key: &str, text: &str) -> Keystroke {
    Keystroke {
        key: key.to_string(),
        key_char: Some(text.to_string()),
        modifiers: press(stroke).modifiers,
    }
}

#[test]
fn a_character_made_with_altgr_is_text_not_a_control_byte() {
    // Windows reports AltGr as Ctrl+Alt: `@` on the Q key of a German
    // layout, `\` and `|` on a French or German one, `{` and `[`.
    for (key, text) in [("q", "@"), ("7", "{"), ("8", "["), ("ß", "\\"), ("<", "|")] {
        let stroke = composed("ctrl-alt-a", key, text);
        for mac in [false, true] {
            assert_eq!(
                encode_for(&stroke, TermMode::NONE, mac),
                None,
                "{text} through AltGr"
            );
        }
    }
    // A Ctrl+Alt chord that made no character is still Meta and control.
    assert_eq!(bytes("ctrl-alt-a"), Some(vec![0x1b, 1]));
}

#[test]
fn option_on_a_mac_is_text_when_it_composes_and_meta_when_it_does_not() {
    // German layout: Option-L is `@`, Option-5 is `[`, Option-7 is `|`.
    for (key, text) in [("l", "@"), ("5", "["), ("7", "|"), ("b", "∫")] {
        assert_eq!(
            encode_for(&composed("alt-a", key, text), TermMode::NONE, true),
            None,
            "Option-{key} typed {text}"
        );
    }
    // Option made nothing of the key: it is Meta, as on any terminal.
    assert_eq!(
        encode_for(&composed("alt-a", "b", "b"), TermMode::NONE, true),
        Some(b"\x1bb".to_vec())
    );
    assert_eq!(
        encode_for(&composed("alt-shift-a", "b", "B"), TermMode::NONE, true),
        Some(b"\x1bB".to_vec())
    );
    // Off a Mac, Alt composes nothing: Meta, with the character it types.
    assert_eq!(
        encode_for(&composed("alt-a", "b", "b"), TermMode::NONE, false),
        Some(b"\x1bb".to_vec())
    );
    assert_eq!(
        encode_for(&composed("alt-shift-a", "1", "!"), TermMode::NONE, false),
        Some(b"\x1b!".to_vec())
    );
}

#[test]
fn the_editing_keys_write_what_a_shell_expects() {
    assert_eq!(bytes("enter"), Some(b"\r".to_vec()));
    assert_eq!(bytes("backspace"), Some(vec![0x7f]));
    assert_eq!(bytes("tab"), Some(b"\t".to_vec()));
    assert_eq!(bytes("shift-tab"), Some(b"\x1b[Z".to_vec()));
    assert_eq!(bytes("escape"), Some(vec![0x1b]));
    assert_eq!(bytes("delete"), Some(b"\x1b[3~".to_vec()));
    assert_eq!(bytes("pageup"), Some(b"\x1b[5~".to_vec()));
    assert_eq!(bytes("pagedown"), Some(b"\x1b[6~".to_vec()));
    assert_eq!(bytes("insert"), Some(b"\x1b[2~".to_vec()));
}

#[test]
fn the_cursor_keys_follow_the_mode_the_program_asked_for() {
    for (key, plain, application) in [
        ("up", "\x1b[A", "\x1bOA"),
        ("down", "\x1b[B", "\x1bOB"),
        ("right", "\x1b[C", "\x1bOC"),
        ("left", "\x1b[D", "\x1bOD"),
        ("home", "\x1b[H", "\x1bOH"),
        ("end", "\x1b[F", "\x1bOF"),
    ] {
        assert_eq!(
            encode(&press(key), TermMode::NONE),
            Some(plain.as_bytes().to_vec()),
            "{key}"
        );
        assert_eq!(
            encode(&press(key), TermMode::APP_CURSOR),
            Some(application.as_bytes().to_vec()),
            "{key} in application mode"
        );
    }
}

#[test]
fn a_modified_cursor_key_carries_its_modifier() {
    assert_eq!(bytes("ctrl-left"), Some(b"\x1b[1;5D".to_vec()));
    assert_eq!(bytes("shift-right"), Some(b"\x1b[1;2C".to_vec()));
    assert_eq!(bytes("alt-up"), Some(b"\x1b[1;3A".to_vec()));
    assert_eq!(bytes("ctrl-shift-end"), Some(b"\x1b[1;6F".to_vec()));
    assert_eq!(
        encode(&press("ctrl-left"), TermMode::APP_CURSOR),
        Some(b"\x1b[1;5D".to_vec()),
        "a modifier wins over application mode"
    );
    assert_eq!(bytes("ctrl-delete"), Some(b"\x1b[3;5~".to_vec()));
}

#[test]
fn the_function_keys_write_xterms_sequences() {
    assert_eq!(bytes("f1"), Some(b"\x1bOP".to_vec()));
    assert_eq!(bytes("f4"), Some(b"\x1bOS".to_vec()));
    assert_eq!(bytes("f5"), Some(b"\x1b[15~".to_vec()));
    assert_eq!(bytes("f10"), Some(b"\x1b[21~".to_vec()));
    assert_eq!(bytes("f12"), Some(b"\x1b[24~".to_vec()));
    assert_eq!(bytes("shift-f1"), Some(b"\x1b[1;2P".to_vec()));
    assert_eq!(bytes("ctrl-f5"), Some(b"\x1b[15;5~".to_vec()));
}

#[test]
fn control_and_a_letter_write_a_control_character() {
    assert_eq!(bytes("ctrl-a"), Some(vec![1]));
    assert_eq!(bytes("ctrl-c"), Some(vec![3]));
    assert_eq!(bytes("ctrl-d"), Some(vec![4]));
    assert_eq!(bytes("ctrl-l"), Some(vec![12]));
    assert_eq!(bytes("ctrl-z"), Some(vec![26]));
    assert_eq!(bytes("ctrl-shift-c"), Some(vec![3]));
    assert_eq!(bytes("ctrl-["), Some(vec![0x1b]));
    assert_eq!(bytes("ctrl-\\"), Some(vec![0x1c]));
    assert_eq!(bytes("ctrl-space"), Some(vec![0]));
    assert_eq!(bytes("ctrl-alt-a"), Some(vec![0x1b, 1]));
    assert_eq!(bytes("ctrl-backspace"), Some(vec![0x08]));
}

#[test]
fn alt_is_meta_and_writes_escape_first() {
    assert_eq!(bytes("alt-b"), Some(b"\x1bb".to_vec()));
    assert_eq!(bytes("alt-f"), Some(b"\x1bf".to_vec()));
    assert_eq!(bytes("alt-shift-b"), Some(b"\x1bB".to_vec()));
    assert_eq!(bytes("alt-enter"), Some(b"\x1b\r".to_vec()));
    assert_eq!(bytes("alt-backspace"), Some(b"\x1b\x7f".to_vec()));
    assert_eq!(bytes("alt-space"), Some(b"\x1b ".to_vec()));
}

#[test]
fn a_key_with_command_held_stays_the_apps() {
    for stroke in [
        "cmd-c",
        "cmd-v",
        "cmd-k",
        "cmd-enter",
        "cmd-left",
        "cmd-shift-t",
    ] {
        assert_eq!(bytes(stroke), None, "{stroke}");
    }
}

#[test]
fn a_paste_is_bracketed_when_the_program_asked_and_has_no_escape_in_it() {
    assert_eq!(
        paste("ls -l", TermMode::BRACKETED_PASTE),
        b"\x1b[200~ls -l\x1b[201~".to_vec()
    );
    assert_eq!(
        paste("a\x1b[201~b", TermMode::BRACKETED_PASTE),
        b"\x1b[200~a[201~b\x1b[201~".to_vec(),
        "an escape in the text cannot end the paste"
    );
    assert_eq!(
        paste("one\ntwo\r\nthree", TermMode::NONE),
        b"one\rtwo\rthree".to_vec()
    );
    assert_eq!(
        paste("one\ntwo", TermMode::BRACKETED_PASTE),
        b"\x1b[200~one\ntwo\x1b[201~".to_vec(),
        "inside brackets the lines stay lines"
    );
}

// The keys the terminal reads before the shell does: a paste and a copy,
// held as they are on this platform.

/// Every modifier a pin holds a key with, and none.
const HELD: [&str; 6] = ["", "cmd-", "shift-", "ctrl-", "alt-", "ctrl-shift-"];

/// The strokes of `keys` that `reads`, each with each of [`HELD`].
fn read(keys: &[&str], reads: fn(&Keystroke) -> bool) -> Vec<String> {
    keys.iter()
        .flat_map(|key| HELD.iter().map(move |held| format!("{held}{key}")))
        .filter(|stroke| reads(&Keystroke::parse(stroke).unwrap()))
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
