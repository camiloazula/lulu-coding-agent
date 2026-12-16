//! Keymap tests of the bindings: every state and keymap, what each shown key does, and the slot.

use super::*;

/// The keys sheet walks [`InputState::every`]: it is every state, once.
#[test]
fn every_input_state_is_listed_once() {
    let every = InputState::every();
    let states = input_states();
    assert_eq!(every.len(), states.len());
    for state in &states {
        assert_eq!(
            every.iter().filter(|listed| *listed == state).count(),
            1,
            "{state:?}"
        );
    }
}

#[test]
fn keys_read_in_the_grammar_words() {
    for (key, label) in [
        (Key::UP, "↑"),
        (Key::DOWN, "↓"),
        (Key::LEFT, "←"),
        (Key::RIGHT, "→"),
        (Key::ENTER, "enter"),
        (Key::SHIFT_ENTER, "shift+enter"),
        (Key::ESC, "esc"),
        (Key::TAB, "tab"),
        (Key::SHIFT_TAB, "shift+tab"),
        (Key::char(' '), "space"),
        (Key::plain(KeyCode::Delete), "delete"),
        (Key::plain(KeyCode::PageUp), "page up"),
        (Key::ctrl('u'), "ctrl+u"),
        (Key::char('?'), "?"),
    ] {
        assert_eq!(key.label(), label);
    }
    for (keys, label) in [
        (&[Key::UP, Key::DOWN][..], "↑↓"),
        (&[Key::LEFT, Key::RIGHT][..], "←→"),
        (&[Key::ESC, Key::LEFT][..], "esc/←"),
        (const { &[Key::ENTER, Key::char(' ')] }, "enter/space"),
        (
            const {
                &[
                    Key::UP,
                    Key::DOWN,
                    Key::plain(KeyCode::Home),
                    Key::plain(KeyCode::End),
                ]
            },
            "↑↓/home/end",
        ),
    ] {
        assert_eq!(Binding::new(keys, Action::Move).label(), label);
    }
}

#[test]
fn a_key_matches_its_chord_and_nothing_else() {
    let event = KeyEvent::new;
    assert!(Key::ctrl('u').matches(event(KeyCode::Char('u'), KeyModifiers::CONTROL)));
    assert!(!Key::ctrl('u').matches(event(KeyCode::Char('u'), KeyModifiers::NONE)));
    assert!(!Key::char('u').matches(event(KeyCode::Char('u'), KeyModifiers::CONTROL)));
    // A character answers in either case, and to the shift that types it.
    assert!(Key::char('y').matches(event(KeyCode::Char('Y'), KeyModifiers::SHIFT)));
    assert!(Key::char('?').matches(event(KeyCode::Char('?'), KeyModifiers::SHIFT)));
    // Enter and shift+enter are two keys; ctrl+enter is neither.
    assert!(Key::ENTER.matches(event(KeyCode::Enter, KeyModifiers::NONE)));
    assert!(!Key::ENTER.matches(event(KeyCode::Enter, KeyModifiers::SHIFT)));
    assert!(!Key::ENTER.matches(event(KeyCode::Enter, KeyModifiers::CONTROL)));
    assert!(Key::SHIFT_ENTER.matches(event(KeyCode::Enter, KeyModifiers::SHIFT)));
    // Terminals send shift+tab with or without the shift flag.
    assert!(Key::SHIFT_TAB.matches(event(KeyCode::BackTab, KeyModifiers::SHIFT)));
    assert!(Key::SHIFT_TAB.matches(event(KeyCode::BackTab, KeyModifiers::NONE)));
}

/// Every binding a hint row shows is what its keys resolve to (none is
/// shadowed by an earlier one), and the row shows every binding, in order.
#[test]
fn every_shown_binding_is_what_its_keys_do() {
    for (name, keymap) in every_keymap() {
        for binding in keymap.bindings() {
            for key in binding.keys {
                assert_eq!(
                    keymap.resolve(press(*key)),
                    Some(binding.action),
                    "{name}: {} is shown as {:?}",
                    key.label(),
                    binding.action
                );
            }
        }
        let row = keymap
            .bindings()
            .iter()
            .map(|binding| format!("{} {}", binding.label(), binding.action.words()))
            .collect::<Vec<_>>()
            .join(crate::format::HINT_SEPARATOR);
        assert_eq!(text(&keymap.hint_line(1_000)), row, "{name}");
    }
}

/// Every key the input accepts is on the keys sheet (§6.3): its hint row is
/// for a new session alone, so the sheet, which lists every key of the
/// keymap, is where each one is found, under Input or Everywhere.
#[test]
fn every_key_the_input_accepts_is_on_the_keys_sheet() {
    use crate::panels::sheet::SheetOwner;
    let sheet = crate::panels::KeysSheet::new(&[]);
    let listed: Vec<(String, String, String)> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| {
            (
                row.group.clone().unwrap_or_default(),
                row.label.clone(),
                row.description.clone(),
            )
        })
        .collect();
    let on_the_sheet = |binding: &Binding| {
        ["Input", "Everywhere"].iter().any(|group| {
            listed.contains(&(
                (*group).to_string(),
                binding.label(),
                binding.action.words().to_string(),
            ))
        })
    };
    for state in input_states() {
        let keymap = Keymap::input(state);
        for event in universe() {
            let Some(action) = keymap.resolve(event) else {
                continue;
            };
            let binding = keymap
                .bindings()
                .iter()
                .chain(keymap.choices())
                .chain(keymap.app_keys())
                .find(|binding| binding.matches(event) && binding.action == action)
                .expect("a resolved key is a binding");
            assert!(
                on_the_sheet(binding),
                "{state:?}: {event:?} does {action:?}, which the keys sheet does not list"
            );
        }
    }
}

/// Every key the status row's slot offers is accepted: the slot names the
/// binding it reads from the keymap, so pressing the key does what it says.
#[test]
fn the_slot_offers_only_keys_the_input_accepts() {
    for state in input_states() {
        let keymap = Keymap::input(state);
        for armed in [None, Some(Armed::Clear), Some(Armed::Quit)] {
            for running in [false, true] {
                if let Some(StatusHint::Key(binding)) = keymap.slot(armed, running) {
                    for key in binding.keys {
                        assert_eq!(
                            keymap.resolve(press(*key)),
                            Some(binding.action),
                            "{state:?}: the slot offers {}",
                            binding.label()
                        );
                    }
                }
            }
        }
    }
}

/// The slot is one key, the first that applies (§9.3): an armed second
/// press, nothing under a list, `esc stop` for a `!cmd` between turns (a turn's
/// live line says it, a card has its own `esc`), `ctrl+o expand`, `? keys`,
/// else nothing; and never a key the hint row draws.
#[test]
fn the_slot_is_the_first_key_that_applies() {
    let slot = |state: InputState, armed, running| Keymap::input(state).slot(armed, running);
    let words = |slot: Option<StatusHint>| match slot {
        Some(StatusHint::Key(binding)) => {
            Some(format!("{} {}", binding.label(), binding.action.words()))
        }
        _ => None,
    };
    let empty = InputState {
        empty: true,
        ..InputState::default()
    };
    // `? keys` on an empty input; nothing while typing.
    assert_eq!(words(slot(empty, None, false)).as_deref(), Some("? keys"));
    assert_eq!(slot(InputState::default(), None, false), None);
    // `ctrl+o expand` once there is a step, on an empty input and while
    // typing, before `? keys`.
    let step = InputState {
        step: true,
        ..empty
    };
    for state in [
        step,
        InputState {
            step: true,
            ..InputState::default()
        },
    ] {
        assert_eq!(
            words(slot(state, None, false)).as_deref(),
            Some("ctrl+o expand")
        );
    }
    // A card's `esc` (skip, dismiss) is on the card's own keys row: the slot
    // does not offer it, and goes on to `ctrl+o expand`.
    for state in [
        InputState {
            shell: true,
            ..step
        },
        InputState {
            aside: true,
            ..step
        },
    ] {
        for running in [false, true] {
            assert_eq!(
                words(slot(state, None, running)).as_deref(),
                Some("ctrl+o expand"),
                "{state:?} {running}"
            );
        }
    }
    // A `!cmd`'s `esc stop` between turns only, the live line saying it
    // during one.
    let command = InputState {
        command: true,
        ..step
    };
    assert_eq!(
        words(slot(command, None, false)).as_deref(),
        Some("esc stop")
    );
    assert_eq!(
        words(slot(command, None, true)).as_deref(),
        Some("ctrl+o expand"),
        "the live line says `esc stop` during a turn"
    );
    let running = InputState {
        running: true,
        ..step
    };
    assert_eq!(
        words(slot(running, None, true)).as_deref(),
        Some("ctrl+o expand"),
        "not `esc stop`"
    );
    // The command list has its keys: nothing.
    let commands = InputState {
        commands_open: true,
        ..step
    };
    assert_eq!(slot(commands, None, false), None);
    // An armed second press is first, whatever else applies, even under a
    // list.
    for state in [step, commands, command] {
        assert_eq!(
            slot(state, Some(Armed::Clear), false),
            Some(StatusHint::Armed(Armed::Clear))
        );
    }
    // Nothing for a context that is not the input's.
    for keymap in [
        Keymap::file_picker(),
        Keymap::approval(Action::Deny, true),
        Keymap::confirmation(Action::Keep),
        Keymap::detail(false),
        Keymap::detail(true),
        crate::panels::sheet::field_keymap(),
    ] {
        assert_eq!(keymap.slot(None, false), None);
    }
}

/// An empty input offers `? keys` in the slot (§9.3), a new session's as
/// any other's; `ctrl+o expand` comes first while there is a step to open,
/// and an armed press before both.
#[test]
fn an_empty_input_offers_the_keys_sheet_in_the_slot() {
    let empty = InputState {
        empty: true,
        ..InputState::default()
    };
    let keymap = Keymap::input(empty);
    assert_eq!(keymap.slot(None, false), Some(StatusHint::Key(KEYS_SHEET)));
    let with_step = Keymap::input(InputState {
        step: true,
        ..empty
    });
    assert_eq!(with_step.slot(None, false), Some(StatusHint::Key(DETAIL)));
    assert_eq!(
        keymap.slot(Some(Armed::Quit), false),
        Some(StatusHint::Armed(Armed::Quit))
    );
}

/// The slot draws the key in `text` bold and its words in `hint`, as a hint
/// row does; an armed press is bold `accent` text, key included.
#[test]
fn the_slot_is_drawn_like_a_hint() {
    let key = StatusHint::Key(DETAIL).spans();
    assert_eq!(text(&Line::from(key.clone())), "ctrl+o expand");
    assert_eq!(key[0].style.fg, Some(theme().text));
    assert!(key[0].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(key[2].style.fg, Some(theme().hint));
    for (armed, words) in [
        (Armed::Clear, "press esc again to clear"),
        (Armed::Quit, "press ctrl+c again to exit"),
    ] {
        let spans = StatusHint::Armed(armed).spans();
        assert_eq!(text(&Line::from(spans.clone())), words);
        assert_eq!(spans[0].style.fg, Some(theme().accent));
        assert!(spans[0].style.add_modifier.contains(Modifier::BOLD));
    }
}

/// Every key a row shows (a hint row, a keys row) is accepted, and every key
/// the input accepts is on the keys sheet
/// ([`every_key_the_input_accepts_is_on_the_keys_sheet`]); outside the input,
/// a key the row does not show is typing into a field or one of the app keys
/// every screen shares, which the keys sheet lists too.
#[test]
fn every_bound_key_is_shown_or_an_app_key() {
    let app_actions = [
        Action::Quit,
        Action::Interrupt,
        Action::ClearScreen,
        Action::Detail,
        Action::Palette,
    ];
    for (name, keymap) in every_keymap() {
        for event in universe() {
            // An approval's letters are shown on their rows.
            let shown = keymap
                .bindings()
                .iter()
                .chain(keymap.choices())
                .any(|binding| binding.matches(event));
            if let Some(action) = keymap.resolve(event) {
                assert!(
                    shown || app_actions.contains(&action),
                    "{name}: {event:?} does {action:?} without a hint"
                );
            }
        }
    }
    // The app keys themselves: quit and stop everywhere (§6.1), bar an
    // input with text, where `ctrl+c` clears it; clear the screen and the
    // detail view only where the input has the keyboard.
    let quit = press(Key::ctrl('q'));
    let stop = press(Key::ctrl('c'));
    let clear = press(Key::ctrl('l'));
    for (name, keymap) in every_keymap() {
        assert_eq!(keymap.resolve(quit), Some(Action::Quit), "{name}");
        let expected = if keymap.binding(Action::ClearInput).is_some() {
            Action::ClearInput
        } else {
            Action::Interrupt
        };
        assert_eq!(keymap.resolve(stop), Some(expected), "{name}");
    }
    assert_eq!(
        Keymap::input(InputState::default()).resolve(clear),
        Some(Action::ClearScreen)
    );
    assert_eq!(Keymap::approval(Action::Deny, true).resolve(clear), None);
    assert_eq!(Keymap::confirmation(Action::Keep).resolve(clear), None);
    assert_eq!(crate::panels::sheet::field_keymap().resolve(clear), None);
    // `ctrl+k` opens the palette wherever the input or the file picker has
    // the keyboard, in every state of the input; a sheet or a question
    // keeps it.
    let palette = press(Key::ctrl('k'));
    for (name, keymap) in every_keymap() {
        let expected = matches!(keymap.context(), Context::Input | Context::FilePicker)
            .then_some(Action::Palette);
        assert_eq!(keymap.resolve(palette), expected, "{name}");
    }
}
