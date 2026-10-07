use std::collections::HashSet;

use capabilities_core::CommandScope;

use super::Builtin;

/// `ALL` is the enum: each variant once, in declaration order (so a
/// variant's ordinal is its index), and as many as there are variants.
#[test]
fn all_lists_every_variant_once() {
    /// The variant declared last. The match is exhaustive, so a new variant
    /// does not compile until it is placed here; one declared after
    /// `Websearch` must also become what this returns (by hand).
    const fn last() -> Builtin {
        match Builtin::Websearch {
            Builtin::Aside
            | Builtin::Browser
            | Builtin::Capabilities
            | Builtin::Clear
            | Builtin::Compact
            | Builtin::Context
            | Builtin::Copy
            | Builtin::Effort
            | Builtin::Exit
            | Builtin::Expand
            | Builtin::Keys
            | Builtin::Logger
            | Builtin::Mcp
            | Builtin::Mode
            | Builtin::Model
            | Builtin::Profile
            | Builtin::Provider
            | Builtin::Resume
            | Builtin::Retry
            | Builtin::Settings
            | Builtin::Skills
            | Builtin::Status
            | Builtin::Telemetry
            | Builtin::Thinking
            | Builtin::Websearch => Builtin::Websearch,
        }
    }
    for (index, builtin) in Builtin::ALL.iter().enumerate() {
        assert_eq!(*builtin as usize, index, "{builtin:?}");
    }
    // The last variant's ordinal counts them: a variant inserted before the
    // last and left out of `ALL`, or a shorter `ALL`, fails here.
    assert_eq!(Builtin::ALL.len(), last() as usize + 1);
    let distinct: HashSet<Builtin> = Builtin::ALL.into_iter().collect();
    assert_eq!(distinct.len(), Builtin::ALL.len());
}

/// No two commands share a name, no two share an alias, and no alias is
/// another command's name: every word runs one command.
#[test]
fn every_name_and_alias_is_unique() {
    let mut words = HashSet::new();
    for builtin in Builtin::ALL {
        assert!(words.insert(builtin.name()), "/{} twice", builtin.name());
    }
    for builtin in Builtin::ALL {
        for alias in builtin.aliases() {
            assert!(
                words.insert(alias),
                "/{alias} (an alias of /{}) is another command's word",
                builtin.name()
            );
        }
    }
}

/// Every word is a bare lowercase name: no slash, no space, no capital, so
/// a lookup by the typed verb, lowercased and without its slash, finds it.
#[test]
fn every_word_is_a_bare_lowercase_name() {
    for builtin in Builtin::ALL {
        for word in std::iter::once(builtin.name()).chain(builtin.aliases().iter().copied()) {
            assert!(!word.is_empty(), "{builtin:?}");
            assert!(
                word.chars().all(|c| c.is_ascii_lowercase()),
                "/{word} ({builtin:?})"
            );
        }
        for keyword in builtin.keywords() {
            assert!(
                !Builtin::ALL.iter().any(|other| other.matches(keyword)),
                "{keyword} is a name, not a keyword ({builtin:?})"
            );
        }
    }
}

/// `ALL` is alphabetical by name: the order a list shows them.
#[test]
fn all_is_in_name_order() {
    let names: Vec<&str> = Builtin::ALL.iter().map(|builtin| builtin.name()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
}

/// A verb finds its command by name or alias, with or without the slash,
/// in any case; an unknown or empty one finds nothing.
#[test]
fn for_verb_finds_a_name_or_an_alias() {
    assert_eq!(Builtin::for_verb("mode"), Some(Builtin::Mode));
    assert_eq!(Builtin::for_verb("/permissions"), Some(Builtin::Mode));
    assert_eq!(Builtin::for_verb(" /Help "), Some(Builtin::Keys));
    assert_eq!(Builtin::for_verb("quit"), Some(Builtin::Exit));
    assert_eq!(Builtin::for_verb("sessions"), Some(Builtin::Resume));
    assert_eq!(Builtin::for_verb("doctor"), None);
    assert_eq!(Builtin::for_verb("/"), None);
    assert_eq!(Builtin::for_verb(""), None);
}

/// §10: `/expand` is the terminal's alone; `/mcp` and
/// `/retry` wait for the turn in flight; every other runs at once, offered
/// to every frontend.
#[test]
fn scope_and_waits_mark_the_commands_the_spec_names() {
    let tui_only: Vec<&str> = Builtin::ALL
        .iter()
        .filter(|builtin| builtin.scope() == CommandScope::Tui)
        .map(|builtin| builtin.name())
        .collect();
    assert_eq!(tui_only, ["expand"]);
    let waits: Vec<&str> = Builtin::ALL
        .iter()
        .filter(|builtin| builtin.waits())
        .map(|builtin| builtin.name())
        .collect();
    assert_eq!(waits, ["mcp", "retry"]);
}

/// `--save` comes off a command's words in any case and any place.
#[test]
fn the_save_flag_comes_off_the_words() {
    assert_eq!(super::split_save_flag("auto --save"), (vec!["auto"], true));
    assert_eq!(super::split_save_flag("--SAVE high"), (vec!["high"], true));
    assert_eq!(super::split_save_flag("cycle"), (vec!["cycle"], false));
    assert_eq!(super::split_save_flag(""), (Vec::<&str>::new(), false));
}

/// A command's spec carries its row: name, description, usage, aliases and
/// scope.
#[test]
fn a_spec_carries_the_row() {
    let mode = Builtin::Mode.spec();
    assert_eq!(mode.name, "mode");
    assert_eq!(mode.aliases, ["permissions"]);
    assert_eq!(
        mode.input_hint.as_deref(),
        Some("default | auto | bypass | cycle [--save]")
    );
    assert_eq!(mode.scope, CommandScope::Every);
    assert_eq!(Builtin::Expand.spec().scope, CommandScope::Tui);
    assert_eq!(Builtin::Clear.spec().input_hint, None);
}
