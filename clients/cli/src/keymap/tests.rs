use super::test_keys::{press, universe};
use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyEventState, KeyModifiers};

fn text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

/// Every input state: each combination of the nine facts, with each redo.
fn input_states() -> Vec<InputState> {
    let mut states = Vec::new();
    for bits in 0..=511_u16 {
        for redo in [None, Some(Redo::Resume), Some(Redo::TryAgain)] {
            states.push(InputState {
                running: bits & 1 != 0,
                empty: bits & 2 != 0,
                commands_open: bits & 4 != 0,
                history: bits & 8 != 0,
                aside: bits & 32 != 0,
                answered: bits & 64 != 0,
                shell: bits & 128 != 0,
                command: bits & 256 != 0,
                redo,
                step: bits & 16 != 0,
            });
        }
    }
    states
}

/// Every keymap this module builds, in every state it can be in.
fn every_keymap() -> Vec<(String, Keymap)> {
    let mut all: Vec<(String, Keymap)> = input_states()
        .into_iter()
        .map(|state| (format!("{state:?}"), Keymap::input(state)))
        .collect();
    all.push(("file picker".into(), Keymap::file_picker()));
    for esc in [Action::Deny, Action::Close, Action::CancelEdit] {
        for session in [false, true] {
            all.push((
                format!("approval, esc {esc:?}, session {session}"),
                Keymap::approval(esc, session),
            ));
        }
    }
    for esc in [Action::Keep, Action::Close, Action::CancelEdit] {
        all.push((
            format!("confirmation, esc {esc:?}"),
            Keymap::confirmation(esc),
        ));
    }
    for esc in [Action::KeepAsking, Action::Close, Action::CancelEdit] {
        all.push((
            format!("trust confirmation, esc {esc:?}"),
            Keymap::trust_confirmation(esc),
        ));
    }
    all.push(("field".into(), crate::panels::sheet::field_keymap()));
    for revealed in [false, true] {
        all.push((
            format!("secret field, revealed {revealed}"),
            crate::panels::sheet::secret_field_keymap(revealed),
        ));
    }
    all.push(("detail".into(), Keymap::detail(false)));
    all.push(("detail, searching".into(), Keymap::detail(true)));
    all.push((
        "sheet".into(),
        Keymap::sheet(vec![
            Binding::new(&[Key::UP, Key::DOWN], Action::Move),
            Binding::new(&[Key::ESC], Action::Close),
        ]),
    ));
    all
}

mod bindings;
mod keys;
