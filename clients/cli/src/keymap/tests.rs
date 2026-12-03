use super::test_keys::{press, universe};
use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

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

/// The keys sheet walks [`InputState::every`]: it is every state, once.
#[test]
fn every_input_state_is_listed_once() {
    let every = InputState::every();
    let states = input_states();
    assert_eq!(every.len(), states.len());
    for state in &states {
        assert_eq!(every.iter().filter(|s| *s == state).count(), 1, "{state:?}");
    }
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
                if let Some(Slot::Key(binding)) = keymap.slot(armed, running, &[]) {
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
    let slot = |state: InputState, armed, running| Keymap::input(state).slot(armed, running, &[]);
    let words = |slot: Option<Slot>| match slot {
        Some(Slot::Key(binding)) => Some(format!("{} {}", binding.label(), binding.action.words())),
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
            Some(Slot::Armed(Armed::Clear))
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
        assert_eq!(keymap.slot(None, false, &[]), None);
    }
}

/// The slot leaves out a key the hint row draws (§9.3): the new session's
/// row says `? keys`, so the slot has nothing; a key the row does not draw
/// (too narrow, or not on it) is still offered.
#[test]
fn the_slot_leaves_out_what_the_hint_row_draws() {
    let empty = InputState {
        empty: true,
        ..InputState::default()
    };
    let keymap = Keymap::input(empty);
    let row = keymap.hint_bindings(200);
    assert!(row.contains(&KEYS_SHEET));
    assert_eq!(keymap.slot(None, false, &row), None);
    // A hint row too narrow for `? keys` keeps its ends: the slot offers it.
    let narrow = keymap.hint_bindings(35);
    assert!(!narrow.contains(&KEYS_SHEET), "{narrow:?}");
    assert_eq!(
        keymap.slot(None, false, &narrow),
        Some(Slot::Key(KEYS_SHEET))
    );
    // `ctrl+o expand` is the next key to offer when the row draws `? keys`.
    let with_step = Keymap::input(InputState {
        step: true,
        ..empty
    });
    let row = with_step.hint_bindings(200);
    assert_eq!(with_step.slot(None, false, &row), None);
    // An armed press is offered whatever the row draws.
    assert_eq!(
        keymap.slot(Some(Armed::Quit), false, &row),
        Some(Slot::Armed(Armed::Quit))
    );
}

/// The slot draws the key in `text` bold and its words in `hint`, as a hint
/// row does; an armed press is bold `accent` text, key included.
#[test]
fn the_slot_is_drawn_like_a_hint() {
    let key = Slot::Key(DETAIL).spans();
    assert_eq!(text(&Line::from(key.clone())), "ctrl+o expand");
    assert_eq!(key[0].style.fg, Some(theme().text));
    assert!(key[0].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(key[2].style.fg, Some(theme().hint));
    for (armed, words) in [
        (Armed::Clear, "press esc again to clear"),
        (Armed::Quit, "press ctrl+c again to exit"),
    ] {
        let spans = Slot::Armed(armed).spans();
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

#[test]
fn esc_is_bound_only_where_the_ladder_gives_it_a_step() {
    let esc = press(Key::ESC);
    let input = |running, commands_open| {
        Keymap::input(InputState {
            running,
            empty: false,
            commands_open,
            history: false,
            aside: false,
            answered: false,
            shell: false,
            command: false,
            redo: None,
            step: false,
        })
        .resolve(esc)
    };
    assert_eq!(
        input(false, false),
        Some(Action::ClearInput),
        "an idle input: clear, on the second press"
    );
    assert_eq!(input(true, false), Some(Action::Stop));
    assert_eq!(input(false, true), Some(Action::Close));
    assert_eq!(input(true, true), Some(Action::Close), "close before stop");
    // A `!cmd` going is stopped by `esc` on an input no turn runs under.
    let command = Keymap::input(InputState {
        command: true,
        empty: true,
        ..InputState::default()
    });
    assert_eq!(command.resolve(esc), Some(Action::Stop));
    assert_eq!(Keymap::file_picker().resolve(esc), Some(Action::Close));
    assert_eq!(
        Keymap::approval(Action::Deny, true).resolve(esc),
        Some(Action::Deny)
    );
    assert_eq!(
        Keymap::confirmation(Action::Keep).resolve(esc),
        Some(Action::Keep)
    );
    assert_eq!(
        crate::panels::sheet::field_keymap().resolve(esc),
        Some(Action::CancelEdit)
    );
    // `esc` clears only the last step of the ladder: an idle input with
    // text and nothing open over it (no list, no shell card, no aside).
    for state in input_states() {
        let clears = !state.empty
            && !state.running
            && !state.command
            && !state.commands_open
            && !state.shell
            && !state.aside;
        let keymap = Keymap::input(state);
        assert_eq!(
            keymap.resolve(esc) == Some(Action::ClearInput),
            clears,
            "{state:?}"
        );
        if clears {
            let row = text(&keymap.hint_line(1_000));
            assert!(row.ends_with("esc esc/ctrl+c clear"), "{row}");
        }
    }
    for (name, keymap) in every_keymap() {
        if keymap.context() != Context::Input {
            assert_ne!(keymap.resolve(esc), Some(Action::ClearInput), "{name}");
        }
    }
}

/// `ctrl+c` clears an input with text, running or not; on an empty input it
/// is the app key that stops or quits. `ctrl+u` no longer touches the input.
#[test]
fn ctrl_c_clears_an_input_that_has_something_to_clear() {
    let ctrl_c = press(Key::ctrl('c'));
    let ctrl_u = press(Key::ctrl('u'));
    for state in input_states() {
        let expected = if state.empty {
            Action::Interrupt
        } else {
            Action::ClearInput
        };
        let keymap = Keymap::input(state);
        assert_eq!(keymap.resolve(ctrl_c), Some(expected), "{state:?}");
        assert_eq!(keymap.resolve(ctrl_u), None, "{state:?}");
    }
}

#[test]
fn the_input_prefixes_and_question_mark_act_only_on_an_empty_input() {
    let prefixes = [
        ('/', Action::Commands),
        ('@', Action::Files),
        ('!', Action::Shell),
        ('?', Action::Keys),
    ];
    for state in input_states().into_iter().filter(|s| !s.commands_open) {
        let keymap = Keymap::input(state);
        for (ch, action) in prefixes {
            let event = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::SHIFT);
            if state.empty {
                assert_eq!(keymap.resolve(event), Some(action), "{state:?}");
            } else {
                assert_eq!(keymap.resolve(event), None, "{state:?}");
                assert!(keymap.is_typing(event), "{ch} is typed: {state:?}");
            }
        }
    }
}

#[test]
fn shift_tab_belongs_to_the_input_alone() {
    let shift_tab = press(Key::SHIFT_TAB);
    for (name, keymap) in every_keymap() {
        let expected = (keymap.context() == Context::Input).then_some(Action::CycleMode);
        assert_eq!(keymap.resolve(shift_tab), expected, "{name}");
    }
}

/// `ctrl+o` opens the detail view (§6.1) where `ctrl+r` used to unfold
/// reasoning: the input while there is a step to open, shown on its row
/// as `ctrl+o expand`, and the file picker. With no step the input leaves
/// it unbound. `ctrl+r` no longer unfolds anything: only a secret field's
/// editor binds it, to show or hide the text typed there.
#[test]
fn ctrl_o_opens_the_detail_view_and_ctrl_r_does_nothing() {
    let ctrl_o = press(Key::ctrl('o'));
    let ctrl_r = press(Key::ctrl('r'));
    for (name, keymap) in every_keymap() {
        let expected = match keymap.context() {
            Context::Input => name.contains("step: true"),
            Context::FilePicker => true,
            _ => false,
        }
        .then_some(Action::Detail);
        assert_eq!(keymap.resolve(ctrl_o), expected, "{name}");
        let expected_r = match name.as_str() {
            "secret field, revealed false" => Some(Action::RevealField),
            "secret field, revealed true" => Some(Action::HideField),
            _ => None,
        };
        assert_eq!(keymap.resolve(ctrl_r), expected_r, "{name}");
    }
    for state in input_states() {
        let keymap = Keymap::input(state);
        assert_eq!(
            keymap.binding(Action::Detail).is_some(),
            state.step,
            "shown exactly when bound: {state:?}"
        );
        assert!(!keymap.app_keys().contains(&DETAIL), "{state:?}");
        let row = text(&keymap.hint_line(1_000));
        assert_eq!(row.contains("ctrl+o expand"), state.step, "{row}");
    }
}

/// `ctrl+o expand` comes right after `ctrl+k everything` where the row
/// shows that, and before the history and `shift+tab mode` in every state.
#[test]
fn ctrl_o_expand_sits_before_the_history_and_the_mode() {
    let row = |state: InputState| text(&Keymap::input(state).hint_line(1_000));
    assert_eq!(
        row(InputState {
            empty: true,
            history: true,
            step: true,
            ..InputState::default()
        }),
        "/ commands  ·  @ files  ·  ! shell  ·  ? keys  ·  ctrl+k everything  ·  \
         ctrl+o expand  ·  ↑↓ history  ·  shift+tab mode"
    );
    assert_eq!(
        row(InputState {
            running: true,
            history: true,
            step: true,
            ..InputState::default()
        }),
        "enter queue for after this turn  ·  shift+enter new line  ·  ctrl+o expand  ·  \
         ↑↓ history  ·  shift+tab mode  ·  ctrl+c clear  ·  esc stop"
    );
    assert_eq!(
        row(InputState {
            commands_open: true,
            step: true,
            ..InputState::default()
        }),
        "↑↓ move  ·  enter run  ·  tab complete  ·  ctrl+o expand  ·  shift+tab mode  ·  \
         ctrl+c clear  ·  esc close"
    );
    for state in input_states().into_iter().filter(|state| state.step) {
        let keymap = Keymap::input(state);
        let actions: Vec<Action> = keymap.bindings().iter().map(|b| b.action).collect();
        let at = |action| actions.iter().position(|a| *a == action);
        let expand = at(Action::Detail).expect("shown");
        assert!(expand < at(Action::CycleMode).expect("mode"), "{state:?}");
        if let Some(history) = at(Action::History) {
            assert!(expand < history, "{state:?}");
        }
        if let Some(palette) = at(Action::Palette) {
            assert_eq!(expand, palette + 1, "{state:?}");
        }
    }
}

/// The narrow-width rule is unchanged (§7): a row too wide keeps its last
/// key, then its first, then the others that fit, in order. On a terminal
/// `columns` wide the row has `columns - 4` cells (the content column), so
/// `ctrl+o expand` shows on the empty input from 108 columns (the full
/// tier, its history dropped first), and while typing from 82 columns (the
/// `esc esc/ctrl+c clear` way out is long), or where `shift+enter new line`
/// no longer fits but it does (57 to 63 columns).
#[test]
fn a_narrow_input_row_keeps_its_ends_and_ctrl_o_expand_where_it_fits() {
    let empty = Keymap::input(InputState {
        empty: true,
        history: true,
        step: true,
        ..InputState::default()
    });
    let typing = Keymap::input(InputState {
        history: true,
        step: true,
        ..InputState::default()
    });
    for (columns, on_empty, on_typing) in [
        (120, true, true),
        (108, true, true),
        (107, false, true),
        (100, false, true),
        (82, false, true),
        (81, false, false),
        (64, false, false),
        // Too narrow for `shift+enter new line`, room for `ctrl+o expand`.
        (63, false, true),
        (57, false, true),
        (56, false, false),
    ] {
        let width = columns - 4;
        for (keymap, shown, first, last) in [
            (&empty, on_empty, "/ commands", "shift+tab mode"),
            (&typing, on_typing, "enter send", "esc esc/ctrl+c clear"),
        ] {
            let row = text(&keymap.hint_line(width));
            assert!(crate::ui_text::display_width(&row) <= width, "{row}");
            assert!(row.starts_with(first), "{columns}: {row}");
            assert!(row.ends_with(last), "{columns}: {row}");
            assert_eq!(row.contains("ctrl+o expand"), shown, "{columns}: {row}");
        }
    }
}

#[test]
fn the_rows_read_as_the_spec_writes_them() {
    assert_eq!(
        text(&Keymap::file_picker().hint_line(200)),
        "↑↓ move  ·  tab insert  ·  enter insert and keep typing  ·  ctrl+c clear  ·  \
         esc close"
    );
    assert_eq!(
        text(&Keymap::approval(Action::Deny, true).hint_line(200)),
        "↑↓ move  ·  enter choose  ·  esc deny"
    );
    assert_eq!(
        text(&Keymap::confirmation(Action::Keep).hint_line(200)),
        "enter delete  ·  esc keep"
    );
    assert_eq!(
        text(&crate::panels::sheet::field_keymap().hint_line(200)),
        "enter save the field  ·  esc cancel the edit  ·  ctrl+u clear the field"
    );
    assert_eq!(
        text(&Keymap::detail(false).hint_line(200)),
        "↑↓ scroll  ·  ←→ previous or next step  ·  / search  ·  y copy  ·  \
         esc back to the conversation"
    );
    assert_eq!(
        text(&Keymap::detail(true).hint_line(200)),
        "↑↓ scroll  ·  enter next match  ·  ctrl+u clear the field  ·  esc close the search"
    );
    let running = Keymap::input(InputState {
        running: true,
        empty: false,
        commands_open: false,
        history: true,
        aside: false,
        answered: false,
        shell: false,
        command: false,
        redo: None,
        step: false,
    });
    assert_eq!(
        text(&running.hint_line(200)),
        "enter queue for after this turn  ·  shift+enter new line  ·  ↑↓ history  ·  \
         shift+tab mode  ·  ctrl+c clear  ·  esc stop"
    );
    let idle = Keymap::input(InputState {
        empty: true,
        ..InputState::default()
    });
    assert_eq!(
        text(&idle.hint_line(200)),
        "/ commands  ·  @ files  ·  ! shell  ·  ? keys  ·  ctrl+k everything  ·  shift+tab mode"
    );
    let commands = Keymap::input(InputState {
        commands_open: true,
        ..InputState::default()
    });
    assert_eq!(
        text(&commands.hint_line(200)),
        "↑↓ move  ·  enter run  ·  tab complete  ·  shift+tab mode  ·  ctrl+c clear  ·  \
         esc close"
    );
}

/// After a turn ended on a problem (§9.10), `enter` on the empty input is
/// that problem's key, first on the row; typed text, a running turn or the
/// command list take `enter` back.
#[test]
fn enter_on_an_empty_input_answers_the_last_problem() {
    let enter = KeyEvent::from(KeyCode::Enter);
    for (redo, action, words) in [
        (Redo::Resume, Action::Resume, "resume"),
        (Redo::TryAgain, Action::TryAgain, "try again"),
    ] {
        let idle = Keymap::input(InputState {
            empty: true,
            redo: Some(redo),
            ..InputState::default()
        });
        assert_eq!(idle.resolve(enter), Some(action));
        assert!(
            text(&idle.hint_line(200)).starts_with(&format!("enter {words}  ·  / commands")),
            "{}",
            text(&idle.hint_line(200))
        );
        let running = Keymap::input(InputState {
            running: true,
            empty: true,
            redo: Some(redo),
            ..InputState::default()
        });
        assert_eq!(running.resolve(enter), None, "a running turn: {redo:?}");
        let typed = Keymap::input(InputState {
            redo: Some(redo),
            ..InputState::default()
        });
        assert_eq!(typed.resolve(enter), Some(Action::Send));
    }
    let plain = Keymap::input(InputState {
        empty: true,
        ..InputState::default()
    });
    assert_eq!(plain.resolve(enter), None, "no problem, nothing to redo");
}

#[test]
fn a_hint_is_its_keys_in_bold_text_and_its_words_in_hint() {
    let line = Keymap::file_picker().hint_line(200);
    let key = &line.spans[0];
    assert_eq!(key.content, "↑↓");
    assert_eq!(key.style.fg, Some(theme().text));
    assert!(key.style.add_modifier.contains(Modifier::BOLD));
    let words = &line.spans[2];
    assert_eq!(words.content, "move");
    assert_eq!(words.style.fg, Some(theme().hint));
    let separator = &line.spans[3];
    assert_eq!(separator.content, "  ·  ");
    assert_eq!(separator.style.fg, Some(theme().hint));
}

/// Too narrow for the whole row: the way out (last) stays, then the first
/// key, then the others that still fit, in order.
#[test]
fn a_narrow_row_keeps_the_way_out_and_the_first_key() {
    let keymap = Keymap::file_picker();
    assert_eq!(text(&keymap.hint_line(9)), "esc close");
    assert_eq!(text(&keymap.hint_line(25)), "↑↓ move  ·  esc close");
    assert_eq!(
        text(&keymap.hint_line(40)),
        "↑↓ move  ·  tab insert  ·  esc close"
    );
    assert!(crate::ui_text::line_width(&keymap.hint_line(4)) <= 4);
}

/// `ctrl+l` is bound to `ctrl+l` alone (§6.1): its label is that key, and
/// `cmd+k` and `meta+k` do nothing anywhere.
#[test]
fn clear_the_screen_is_ctrl_l_alone() {
    for (name, keymap) in every_keymap() {
        if let Some(clear) = keymap
            .app_keys()
            .iter()
            .find(|binding| binding.action == Action::ClearScreen)
        {
            assert_eq!(clear.label(), "ctrl+l", "{name}");
        }
        for modifiers in [KeyModifiers::SUPER, KeyModifiers::META] {
            let pressed = KeyEvent::new(KeyCode::Char('k'), modifiers);
            assert_eq!(keymap.resolve(pressed), None, "{name}: {modifiers:?}+k");
        }
    }
    let input = Keymap::input(InputState::every()[0]);
    assert_eq!(
        input.resolve(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL)),
        Some(Action::ClearScreen)
    );
}

/// A letter typed with caps lock on arrives as the key's own lowercase code
/// with `CAPS_LOCK` in its state: it is typed uppercase. Shift with it is
/// already the character the terminal means, and a chord stays a chord.
#[test]
fn caps_lock_types_uppercase_letters() {
    let caps = |code, modifiers| {
        let mut event = KeyEvent::new(code, modifiers);
        event.state = KeyEventState::CAPS_LOCK;
        with_caps_lock(event).code
    };
    assert_eq!(
        caps(KeyCode::Char('a'), KeyModifiers::NONE),
        KeyCode::Char('A')
    );
    assert_eq!(
        caps(KeyCode::Char('é'), KeyModifiers::NONE),
        KeyCode::Char('É')
    );
    assert_eq!(
        caps(KeyCode::Char('A'), KeyModifiers::SHIFT),
        KeyCode::Char('A')
    );
    assert_eq!(
        caps(KeyCode::Char('1'), KeyModifiers::NONE),
        KeyCode::Char('1')
    );
    assert_eq!(
        caps(KeyCode::Char('c'), KeyModifiers::CONTROL),
        KeyCode::Char('c')
    );
    assert_eq!(caps(KeyCode::Enter, KeyModifiers::NONE), KeyCode::Enter);
    // Without caps lock nothing changes.
    let plain = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
    assert_eq!(with_caps_lock(plain), plain);
    // `ß` has no one-character uppercase: it is typed as it is.
    assert_eq!(
        caps(KeyCode::Char('ß'), KeyModifiers::NONE),
        KeyCode::Char('ß')
    );
}
