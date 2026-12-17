//! The keymap's tests: chords gpui parses, rows, the keys app.md names, where each is bound.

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
