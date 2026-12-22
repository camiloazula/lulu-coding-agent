//! The keymap's tests: chords gpui parses, rows, the keys the window names,
//! where each is bound.

use super::*;
use Context::Files;

#[test]
fn every_chord_is_a_stroke_gpui_parses_and_none_is_bound_twice() {
    let mut seen = std::collections::HashSet::new();
    for binding in BINDINGS {
        for chord in binding.chords {
            assert!(
                gpui_kit::Keystroke::parse(chord.stroke).is_ok(),
                "{}",
                chord.stroke
            );
            assert!(seen.insert(chord.stroke), "{} is bound twice", chord.stroke);
        }
    }
}

/// A row is a typed key or chords, never both and never neither; its
/// label is spelled from its stroke, so the two cannot drift.
#[test]
fn a_row_is_typed_or_chorded_and_a_chord_is_spelled_from_its_stroke() {
    for binding in BINDINGS {
        assert_ne!(
            binding.typed.is_empty(),
            binding.chords.is_empty(),
            "{}",
            binding.word
        );
        if let [chord] = binding.chords {
            assert_eq!(binding.label(), chord_label(chord.stroke));
            if !matches!(chord.act, Act::Command(_)) {
                assert_eq!(binding.word, chord.act.name(), "one name per item");
            }
        }
    }
    for (stroke, label) in [
        ("cmd-k", "⌘K"),
        ("cmd-shift-o", "⇧⌘O"),
        ("cmd-shift-f", "⇧⌘F"),
        ("shift-tab", "⇧⇥"),
        ("cmd-enter", "⌘⏎"),
        ("cmd-,", "⌘,"),
        ("cmd-=", "⌘="),
        ("cmd--", "⌘−"),
        ("cmd-0", "⌘0"),
        ("cmd-[", "⌘["),
        ("cmd-]", "⌘]"),
    ] {
        assert_eq!(chord_label(stroke), label);
    }
}

/// `Binding::label` writes a row of more than one chord as its first chord
/// without the `1`, then `1…9`: the one such row is ⌘1 to ⌘9.
#[test]
fn a_row_of_chords_is_the_digits_one_to_nine() {
    let rows: Vec<&Binding> = BINDINGS.iter().filter(|row| row.chords.len() > 1).collect();
    for row in &rows {
        let strokes: Vec<&str> = row.chords.iter().map(|chord| chord.stroke).collect();
        let digits: Vec<String> = (1..=9).map(|digit| format!("cmd-{digit}")).collect();
        assert_eq!(
            strokes, digits,
            "{}: `label` writes a row of chords as ⌘1…9",
            row.word
        );
        assert_eq!(row.label(), "⌘1…9");
    }
    assert_eq!(rows.len(), 1);
}

#[test]
fn app_md_names_these_keys() {
    for (builtin, key) in [
        (Builtin::Settings, "⌘,"),
        (Builtin::Keys, "?"),
        (Builtin::Mode, "⇧⇥"),
        (Builtin::Exit, "⌘Q"),
    ] {
        assert_eq!(command_key(builtin).as_deref(), Some(key), "{builtin:?}");
    }
    for (act, key) in [
        (Act::Palette, "⌘K"),
        (Act::AttachFiles, "⌘U"),
        (Act::NewSession, "⌘N"),
        (Act::NewWorktreeSession, "⌥⌘N"),
        (Act::OpenWorkspace, "⌘O"),
        (Act::SearchSessions, "⇧⌘F"),
        (Act::Switch(4), "⌘1…9"),
        (Act::ReviewPane, "⇧⌘O"),
        (Act::Terminal, "⌃`"),
        (Act::Commit, "⌘⏎"),
        (Act::CloseTop, "⌘W"),
        (Act::CloseWorkspace, "⇧⌘W"),
        (Act::ArchiveSession, "⇧⌘A"),
        (Act::ToggleSidebar, "⌘B"),
        (Act::TraceView, "⇧⌘T"),
        (Act::TextSize(TextStep::Larger), "⌘="),
        (Act::TextSize(TextStep::Smaller), "⌘−"),
        (Act::TextSize(TextStep::Reset), "⌘0"),
        (Act::RecentNext, "⌃⇥"),
        (Act::RecentPrevious, "⌃⇧⇥"),
        (Act::Go(Way::Back), "⌘["),
        (Act::Go(Way::Forward), "⌘]"),
    ] {
        assert_eq!(
            for_act(act).map(Binding::label).as_deref(),
            Some(key),
            "{act:?}"
        );
    }
}

/// Only the commands a binding is marked with have a key.
#[test]
fn a_command_has_the_key_its_binding_is_marked_with() {
    let keyed: Vec<Builtin> = Builtin::ALL
        .into_iter()
        .filter(|builtin| command_key(*builtin).is_some())
        .collect();
    let marked: Vec<Builtin> = Builtin::ALL
        .into_iter()
        .filter(|builtin| {
            BINDINGS
                .iter()
                .any(|binding| binding.command == Some(*builtin))
        })
        .collect();
    assert_eq!(keyed, marked);
    assert_eq!(keyed.len(), 4);
}

/// `@` shows the `@` list, whose keys Help lists under File picker.
#[test]
fn the_file_pickers_keys_are_in_the_keymap() {
    let keys: Vec<String> = BINDINGS
        .iter()
        .filter(|binding| binding.context == Files)
        .map(Binding::label)
        .collect();
    assert_eq!(keys, ["↑ ↓", "enter", "⇥", "esc"]);
}

/// A step takes a size one along, and goes nowhere at an end of the range
/// or, for Reset, at the default.
#[test]
fn a_text_step_goes_one_size_along_and_stops_at_the_ends() {
    let size = |px: u32| TextSize::new(px).expect("in range");
    assert_eq!(TextStep::Larger.from(size(14)), Some(size(15)));
    assert_eq!(TextStep::Smaller.from(size(14)), Some(size(13)));
    assert_eq!(TextStep::Larger.from(TextSize::MAX), None);
    assert_eq!(TextStep::Smaller.from(TextSize::MIN), None);
    assert_eq!(TextStep::Reset.from(size(16)), Some(TextSize::DEFAULT));
    assert_eq!(TextStep::Reset.from(TextSize::DEFAULT), None);
}

#[test]
fn a_chord_a_widget_could_want_is_bound_in_the_workspace_not_everywhere() {
    assert_eq!(Act::CycleMode.context(), Some(WORKSPACE));
    assert_eq!(Act::Commit.context(), Some(WORKSPACE));
    assert_eq!(Act::Terminal.context(), Some(WORKSPACE));
    assert_eq!(Act::Command(Builtin::Exit).context(), None);
    assert_eq!(Act::Palette.context(), None);
}

/// Every modifier a reader's table holds a key with, and none.
const HELD: [&str; 5] = ["", "cmd-", "shift-", "ctrl-", "alt-"];

fn stroke(spelled: &str) -> gpui_kit::Keystroke {
    gpui_kit::Keystroke::parse(spelled).unwrap()
}

#[test]
fn a_key_by_name_is_the_same_key_whatever_is_held() {
    let names = [
        ("enter", Some(KeyName::Enter)),
        ("escape", Some(KeyName::Escape)),
        ("tab", Some(KeyName::Tab)),
        ("space", Some(KeyName::Space)),
        ("left", Some(KeyName::Left)),
        ("right", Some(KeyName::Right)),
        ("up", None),
        ("a", None),
        ("f2", None),
    ];
    for (key, name) in names {
        for held in HELD {
            let keystroke = stroke(&format!("{held}{key}"));
            assert_eq!(KeyName::of(&keystroke), name, "{held}{key}");
            for each in [KeyName::Enter, KeyName::Escape, KeyName::Left] {
                assert_eq!(each.is(&keystroke), name == Some(each), "{held}{key}");
            }
        }
    }
}

#[test]
fn the_text_a_key_typed_is_what_the_platform_says() {
    let mut question = stroke("shift-/");
    question.key_char = Some("?".to_string());
    assert_eq!(typed_text(&question), Some("?"));
    assert_eq!(typed_text(&stroke("shift-/")), None);
}

/// What `reads` answers for each of `keys` with each of [`HELD`], the
/// strokes it answers `None` for left out.
fn answered<T>(keys: &[&str], reads: fn(&gpui_kit::Keystroke) -> Option<T>) -> Vec<(String, T)> {
    keys.iter()
        .flat_map(|key| HELD.iter().map(move |held| format!("{held}{key}")))
        .filter_map(|spelled| reads(&stroke(&spelled)).map(|answer| (spelled, answer)))
        .collect()
}

#[test]
fn a_sidebar_row_takes_its_keys_plain_but_tab_the_menu_and_delete() {
    let keys = [
        "up",
        "down",
        "tab",
        "escape",
        "left",
        "right",
        "f2",
        "backspace",
        "delete",
        "menu",
        "f10",
        ".",
        "a",
        "enter",
    ];
    let back = |back| RowKey::Tab { back };
    let mut expected: Vec<(String, RowKey)> = [
        ("up", RowKey::Up),
        ("down", RowKey::Down),
        ("tab", back(false)),
        ("cmd-tab", back(false)),
        ("shift-tab", back(true)),
        ("ctrl-tab", back(false)),
        ("alt-tab", back(false)),
        ("escape", RowKey::Escape),
        ("left", RowKey::Fold),
        ("right", RowKey::Unfold),
        ("f2", RowKey::Rename),
        ("cmd-backspace", RowKey::Delete),
        ("cmd-delete", RowKey::Delete),
        ("cmd-.", RowKey::Menu),
    ]
    .into_iter()
    .map(|(spelled, key)| (spelled.to_string(), key))
    .collect();
    for held in HELD {
        expected.push((format!("{held}menu"), RowKey::Menu));
        expected.push((format!("{held}f10"), RowKey::Menu));
    }
    let mut found = answered(&keys, row_key);
    expected.sort_by(|one, other| one.0.cmp(&other.0));
    found.sort_by(|one, other| one.0.cmp(&other.0));
    assert_eq!(found, expected);
}

#[test]
fn the_selection_grows_with_shift_and_takes_all_with_cmd_a() {
    let found = answered(&["up", "down", "a", "left"], selection_key);
    assert_eq!(
        found,
        [
            ("shift-up".to_string(), SelectionKey::Extend { back: true }),
            (
                "shift-down".to_string(),
                SelectionKey::Extend { back: false }
            ),
            ("cmd-a".to_string(), SelectionKey::All),
        ]
    );
}

#[test]
fn a_popover_takes_its_keys_whatever_is_held_and_text_unless_cmd_or_ctrl() {
    let keys = ["escape", "up", "down", "enter", "backspace", "f2"];
    let mut found = answered(&keys, |keystroke| {
        popover_key(keystroke).map(|answer| format!("{answer:?}"))
    });
    let mut expected: Vec<(String, String)> = Vec::new();
    for held in HELD {
        for (key, answer) in [
            ("escape", PopoverKey::Escape),
            ("up", PopoverKey::Up),
            ("down", PopoverKey::Down),
            ("enter", PopoverKey::Enter),
            ("backspace", PopoverKey::Backspace),
        ] {
            expected.push((format!("{held}{key}"), format!("{answer:?}")));
        }
    }
    found.sort_by(|one, other| one.0.cmp(&other.0));
    expected.sort_by(|one, other| one.0.cmp(&other.0));
    assert_eq!(found, expected);
    for (spelled, typed) in [
        ("g", Some("g")),
        ("shift-g", Some("G")),
        ("alt-g", Some("©")),
    ] {
        let mut keystroke = stroke(spelled);
        keystroke.key_char = typed.map(str::to_string);
        assert_eq!(
            popover_key(&keystroke),
            typed.map(PopoverKey::Typed),
            "{spelled}"
        );
    }
    for spelled in ["cmd-g", "ctrl-g"] {
        let mut keystroke = stroke(spelled);
        keystroke.key_char = Some("g".to_string());
        assert_eq!(popover_key(&keystroke), None, "{spelled}");
    }
}

#[test]
fn a_question_takes_the_arrows_enter_a_letter_and_no_other_key() {
    for held in HELD {
        let read = |key: &str| format!("{:?}", question_key(&stroke(&format!("{held}{key}"))));

        assert_eq!(
            read("up"),
            format!("{:?}", QuestionKey::Move { down: false })
        );
        assert_eq!(
            read("down"),
            format!("{:?}", QuestionKey::Move { down: true })
        );
        assert_eq!(read("enter"), format!("{:?}", QuestionKey::Enter));
        for key in ['y', 'a', 'n'] {
            assert_eq!(
                read(&key.to_string()),
                format!("{:?}", QuestionKey::Letter(key)),
                "{held}{key}"
            );
        }
        for key in ["1", "escape", "f2"] {
            assert_eq!(
                read(key),
                format!("{:?}", QuestionKey::Other),
                "{held}{key}"
            );
        }
    }
}

#[test]
fn the_trace_and_the_pane_take_their_keys_by_name() {
    let traced = [
        ("=", TraceKey::Nearer),
        ("+", TraceKey::Nearer),
        ("-", TraceKey::Farther),
        ("0", TraceKey::Fit),
        ("up", TraceKey::Up),
        ("down", TraceKey::Down),
        ("left", TraceKey::Left),
        ("right", TraceKey::Right),
        ("enter", TraceKey::Enter),
        ("/", TraceKey::Find),
        ("escape", TraceKey::Escape),
    ];
    for (key, expected) in traced {
        assert_eq!(trace_key(&stroke(key)), Some(expected), "{key}");
    }
    let paned = [
        ("escape", PaneKey::Escape),
        ("left", PaneKey::Left),
        ("right", PaneKey::Right),
        ("up", PaneKey::Up),
        ("down", PaneKey::Down),
        ("enter", PaneKey::Enter),
        ("/", PaneKey::Find),
        ("y", PaneKey::Copy),
    ];
    for (key, expected) in paned {
        assert_eq!(pane_key(&stroke(key)), Some(expected), "{key}");
    }
    // What is held is the view's to judge: the readers name the key.
    assert_eq!(trace_key(&stroke("shift-up")), Some(TraceKey::Up));
    assert_eq!(pane_key(&stroke("cmd-y")), Some(PaneKey::Copy));
    for other in ["a", "tab", "space", "1"] {
        assert_eq!(trace_key(&stroke(other)), None, "{other}");
        assert_eq!(pane_key(&stroke(other)), None, "{other}");
    }
}

#[test]
fn a_row_menu_and_the_colour_picker_take_their_keys_by_name() {
    let menu = [
        ("escape", MenuKey::Leave),
        ("up", MenuKey::Up),
        ("down", MenuKey::Down),
        ("enter", MenuKey::Choose),
    ];
    for (key, expected) in menu {
        assert_eq!(menu_key(&stroke(key)), Some(expected), "{key}");
    }
    let picker = [
        ("enter", PickerKey::Enter),
        ("left", PickerKey::Left),
        ("right", PickerKey::Right),
        ("up", PickerKey::Up),
        ("down", PickerKey::Down),
    ];
    for (key, expected) in picker {
        assert_eq!(picker_key(&stroke(key)), Some(expected), "{key}");
    }
    for other in ["a", "tab", "space"] {
        assert_eq!(menu_key(&stroke(other)), None, "{other}");
        assert_eq!(picker_key(&stroke(other)), None, "{other}");
    }
    assert_eq!(menu_key(&stroke("left")), None);
    assert_eq!(picker_key(&stroke("escape")), None);
}
