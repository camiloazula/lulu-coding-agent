//! What a key and a paste write to the shell (`app.md` §14, The Terminal tab): xterm's
//! encoding of the keys a shell and its editors use, as bytes. Pure, so its
//! tests read the bytes and need no window.
//!
//! Only the named keys and the chords are encoded here. A key that types a
//! character (`a`, `é`, and `@` on the `Q` key of a German layout, by `AltGr`
//! or `Option`) is not: the platform's text input delivers it, composed as the
//! layout and the input method make it (`Terminal`'s input handler), and
//! writing it here as well would write it twice.

use alacritty_terminal::term::TermMode;
use gpui_kit::Keystroke;

const ESC: u8 = 0x1b;

/// The bytes `keystroke` writes to the shell, or `None` when it writes none:
/// a key the app keeps for itself (`⌘` held), a modifier alone, a key that
/// types text (the text input's, see the module), or one this encoding has no
/// sequence for. `mode` is what the program running in the terminal asked for
/// (application cursor keys).
#[must_use]
pub(crate) fn encode(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    encode_for(keystroke, mode, cfg!(target_os = "macos"))
}

/// [`encode`], with whether `Option` composes characters on this platform
/// (a Mac: `Option-L` is `@` on a German layout, `Option-B` is `∫` on a US
/// one) in the arguments, so that a test can say either.
fn encode_for(keystroke: &Keystroke, mode: TermMode, option_composes: bool) -> Option<Vec<u8>> {
    let modifiers = keystroke.modifiers;
    if modifiers.platform {
        return None;
    }
    let key = keystroke.key.as_str();
    // The parameter xterm gives a modified key: 1, plus 1 for shift, 2 for
    // alt and 4 for control.
    let parameter = 1
        + u8::from(modifiers.shift)
        + 2 * u8::from(modifiers.alt)
        + 4 * u8::from(modifiers.control);
    let modified = parameter > 1;
    let application = mode.contains(TermMode::APP_CURSOR);

    let named = |sequence: &[u8]| Some(sequence.to_vec());
    let escaped = |bytes: &[u8]| {
        let mut sequence = vec![ESC];
        sequence.extend_from_slice(bytes);
        Some(sequence)
    };
    // `ESC [ 1 ; m final`, or the bare `ESC [ final` (`ESC O final` in
    // application mode).
    let cursor_key = |final_byte: u8| {
        if modified {
            Some(format!("\x1b[1;{parameter}{}", final_byte as char).into_bytes())
        } else if application {
            Some(vec![ESC, b'O', final_byte])
        } else {
            Some(vec![ESC, b'[', final_byte])
        }
    };
    // `ESC [ n ; m ~`.
    let tilde = |number: u8| {
        if modified {
            Some(format!("\x1b[{number};{parameter}~").into_bytes())
        } else {
            Some(format!("\x1b[{number}~").into_bytes())
        }
    };
    // F1 to F4: `ESC O P`, with a modifier `ESC [ 1 ; m P`.
    let low_function = |final_byte: u8| {
        if modified {
            Some(format!("\x1b[1;{parameter}{}", final_byte as char).into_bytes())
        } else {
            Some(vec![ESC, b'O', final_byte])
        }
    };

    match key {
        "enter" if modifiers.alt => named(b"\x1b\r"),
        "enter" => named(b"\r"),
        "escape" => named(&[ESC]),
        "backspace" if modifiers.alt => named(b"\x1b\x7f"),
        "backspace" if modifiers.control => named(&[0x08]),
        "backspace" => named(&[0x7f]),
        "tab" if modifiers.shift => named(b"\x1b[Z"),
        "tab" if modifiers.alt => named(b"\x1b\t"),
        "tab" => named(b"\t"),
        "up" => cursor_key(b'A'),
        "down" => cursor_key(b'B'),
        "right" => cursor_key(b'C'),
        "left" => cursor_key(b'D'),
        "home" => cursor_key(b'H'),
        "end" => cursor_key(b'F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => low_function(b'P'),
        "f2" => low_function(b'Q'),
        "f3" => low_function(b'R'),
        "f4" => low_function(b'S'),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        _ if modifiers.control => {
            // `AltGr` arrives as `Ctrl+Alt` on Windows: when the key made a
            // character of its own (`@`, `\`, `{`), that is text.
            if modifiers.alt && composes(keystroke) {
                return None;
            }
            control(key).and_then(|byte| {
                if modifiers.alt {
                    escaped(&[byte])
                } else {
                    Some(vec![byte])
                }
            })
        }
        _ if modifiers.alt => {
            // Option or Alt is Meta, `ESC` before the key, unless it made a
            // character the key does not type without it: on a Mac, Option
            // always makes one (`å`, `@` on a German layout), and that is
            // text, which a shell is then sent as typed. So `Option-B` is
            // word-back on a Mac only where the layout makes nothing of it;
            // off a Mac `Alt` composes nothing and is always Meta.
            if option_composes && composes(keystroke) {
                return None;
            }
            let bare = bare(keystroke);
            let base = if option_composes {
                bare
            } else {
                printable_text(keystroke).map(str::to_string).or(bare)
            }?;
            escaped(base.as_bytes())
        }
        // Text, which the text input delivers.
        _ => None,
    }
}

/// What the key types alone: its character (upper case under `Shift`), a
/// space for the space bar, nothing for a key with no character.
fn bare(keystroke: &Keystroke) -> Option<String> {
    let key = keystroke.key.as_str();
    if key == "space" {
        return Some(" ".to_string());
    }
    if key.chars().count() != 1 {
        return None;
    }
    Some(if keystroke.modifiers.shift {
        key.to_uppercase()
    } else {
        key.to_string()
    })
}

/// Whether the key made a character other than the one it types alone: the
/// modifiers (`Option`, `AltGr`) composed it.
fn composes(keystroke: &Keystroke) -> bool {
    printable_text(keystroke).is_some_and(|text| bare(keystroke).as_deref() != Some(text))
}

/// The text a key types, when it types any.
fn printable_text(keystroke: &Keystroke) -> Option<&str> {
    keystroke
        .key_char
        .as_deref()
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

/// The control character `Ctrl` and `key` make: `Ctrl-a` is 1 and `Ctrl-z`
/// 26, `Ctrl-[` is `ESC`, `Ctrl-space` and `Ctrl-@` are NUL.
fn control(key: &str) -> Option<u8> {
    let mut chars = key.chars();
    let first = chars.next()?;
    if chars.next().is_some() {
        return (key == "space").then_some(0);
    }
    match first {
        'a'..='z' => Some(first as u8 - b'a' + 1),
        'A'..='Z' => Some(first as u8 - b'A' + 1),
        '@' | ' ' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '/' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

/// What pasting `text` writes. A program that asked for bracketed paste gets
/// the text between `ESC [ 200 ~` and `ESC [ 201 ~`, with the escapes in it
/// taken out so that it cannot end the paste itself; any other gets the text
/// with its line ends as the Return key writes them.
#[must_use]
pub(crate) fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let mut bytes = b"\x1b[200~".to_vec();
        bytes.extend(text.replace('\x1b', "").into_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
        bytes
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// Whether `keystroke` is a paste: `⌘V` on a Mac, `Ctrl+Shift+V` and
/// `Shift+Insert` elsewhere (`Ctrl+V` is the shell's).
pub(crate) fn is_paste(keystroke: &Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    match keystroke.key.as_str() {
        "v" if cfg!(target_os = "macos") => {
            modifiers.platform && !modifiers.control && !modifiers.alt && !modifiers.shift
        }
        "v" => modifiers.control && modifiers.shift && !modifiers.alt,
        "insert" => {
            !cfg!(target_os = "macos") && modifiers.shift && !modifiers.control && !modifiers.alt
        }
        _ => false,
    }
}

/// `Ctrl+Shift+C`, off a Mac, the key that copies in a terminal.
pub(crate) fn is_copy(keystroke: &Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    !cfg!(target_os = "macos")
        && modifiers.control
        && modifiers.shift
        && !modifiers.alt
        && keystroke.key == "c"
}

#[cfg(test)]
mod tests;
