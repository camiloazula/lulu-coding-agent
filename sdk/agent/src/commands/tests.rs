#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
            Builtin::Archive
            | Builtin::Aside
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
            | Builtin::Plugins
            | Builtin::Profile
            | Builtin::Project
            | Builtin::Provider
            | Builtin::Resume
            | Builtin::Retry
            | Builtin::Sandbox
            | Builtin::Security
            | Builtin::Settings
            | Builtin::Skills
            | Builtin::Status
            | Builtin::Telemetry
            | Builtin::Thinking
            | Builtin::Title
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

/// §10: `/expand` is the terminal's alone; `/mcp`, `/retry` and `/sandbox`
/// wait for the turn in flight; every other runs at once, offered to every
/// frontend.
#[test]
fn scope_and_waits_mark_the_commands_the_spec_names() {
    let tui_only: Vec<&str> = Builtin::ALL
        .iter()
        .filter(|builtin| builtin.scope() == CommandScope::Tui)
        .map(|builtin| builtin.name())
        .collect();
    assert_eq!(tui_only, ["expand"]);
    // `/project` is the terminal's and the app's, never an editor's.
    let tui_and_app: Vec<&str> = Builtin::ALL
        .iter()
        .filter(|builtin| builtin.scope() == CommandScope::TuiAndApp)
        .map(|builtin| builtin.name())
        .collect();
    assert_eq!(tui_and_app, ["project"]);
    let waits: Vec<&str> = Builtin::ALL
        .iter()
        .filter(|builtin| builtin.waits())
        .map(|builtin| builtin.name())
        .collect();
    assert_eq!(waits, ["mcp", "retry", "sandbox"]);
}

/// A command's spec carries its row: name, description, usage, aliases and
/// scope.
#[test]
fn a_spec_carries_the_row() {
    let mode = Builtin::Mode.spec();
    assert_eq!(mode.name, "mode");
    assert_eq!(mode.aliases, ["permissions"]);
    assert_eq!(mode.input_hint.as_deref(), Some("manual | auto | bypass"));
    assert_eq!(mode.scope, CommandScope::Every);
    assert_eq!(Builtin::Expand.spec().scope, CommandScope::Tui);
    assert_eq!(Builtin::Project.spec().scope, CommandScope::TuiAndApp);
    assert_eq!(
        Builtin::Project.spec().input_hint.as_deref(),
        Some("[add <path> | remove <path> | new <name>]")
    );
    assert_eq!(Builtin::Clear.spec().input_hint, None);
}

mod plan {
    use config::{Config, ModelRef, Profile};

    use crate::commands::plan::{
        check_thinking, effort, effort_message, profile, profile_message, resume, thinking,
        thinking_message, EffortState, Resume, SettingAsk, SettingRefusal, ThinkingState,
    };
    use crate::commands::{command_parts, typed_verb, verb_at};

    fn effort_state<'a>(
        model: Option<&'a ModelRef>,
        cfg: &'a Config,
        blocker: Option<&'a str>,
    ) -> EffortState<'a> {
        EffortState {
            model,
            cfg,
            blocker,
        }
    }

    #[test]
    fn a_line_splits_at_its_first_whitespace() {
        assert_eq!(
            command_parts(" /model\topenai:test "),
            ("/model", "openai:test")
        );
        assert_eq!(
            command_parts("session\nload\tsession-id"),
            ("session", "load\tsession-id")
        );
        assert_eq!(command_parts("/clear"), ("/clear", ""));
    }

    #[test]
    fn the_verb_being_typed_is_the_word_after_a_leading_slash() {
        assert_eq!(typed_verb("/"), Some(""));
        assert_eq!(typed_verb("/mo"), Some("mo"));
        assert_eq!(typed_verb("/mode auto"), None, "the verb is finished");
        assert_eq!(typed_verb("/mode\n"), None);
        assert_eq!(typed_verb("a/b"), None);
        assert_eq!(typed_verb(" /mo"), None);
    }

    #[test]
    fn the_verb_at_the_caret_is_the_first_word_while_the_caret_is_in_it() {
        assert_eq!(verb_at("/", 1), Some(""));
        assert_eq!(verb_at("/as why", 3), Some("as"));
        assert_eq!(verb_at("/as why", 1), Some("as"), "just after the slash");
        assert_eq!(verb_at("/ why", 1), Some(""), "a slash before words");
        assert_eq!(verb_at("/as why", 4), None, "in what follows");
        assert_eq!(verb_at("/as why", 0), None, "before the slash");
        assert_eq!(verb_at("a/b", 2), None);
    }

    #[test]
    fn effort_with_nothing_typed_opens_its_section() {
        let cfg = Config::default();
        assert_eq!(
            effort("", &effort_state(None, &cfg, None)),
            SettingAsk::Open { focus: None }
        );
        // A level with no model to set it for says so.
        assert!(matches!(
            effort("high", &effort_state(None, &cfg, None)),
            SettingAsk::Notice(words) if words.contains("Choose a model first")
        ));
    }

    #[test]
    fn effort_waits_for_a_rebuild_in_flight() {
        let cfg = Config::default();
        let model: ModelRef = "openai:m".parse().expect("a model reference");
        assert_eq!(
            effort(
                "high",
                &effort_state(Some(&model), &cfg, Some("the model change"))
            ),
            SettingAsk::Notice(
                "Still waiting for the model change; the effort is unchanged.".to_string()
            )
        );
    }

    #[test]
    fn thinking_reads_on_and_off_and_says_when_there_is_no_switch() {
        let state = ThinkingState {
            has_model: true,
            current: Some("off"),
            has_switch: true,
            blocker: None,
        };
        assert_eq!(
            thinking("", &state),
            SettingAsk::Open {
                focus: Some("thinking:off".to_string())
            }
        );
        assert_eq!(thinking("ON", &state), SettingAsk::Set { value: "on" });
        assert!(matches!(
            thinking("maybe", &state),
            SettingAsk::Error(words) if words.contains("Unknown thinking")
        ));
        let none = ThinkingState {
            has_switch: false,
            current: None,
            ..state
        };
        // `--save` is gone: every switch is saved, so the word is unknown.
        assert!(matches!(
            thinking("on --save", &state),
            SettingAsk::Error(words) if words.contains("Unknown thinking")
        ));
        assert_eq!(
            check_thinking(&none),
            Err(SettingRefusal::Error(
                crate::present::THINKING_UNSUPPORTED.to_string()
            ))
        );
        let no_model = ThinkingState {
            has_model: false,
            ..state
        };
        assert!(matches!(thinking("on", &no_model), SettingAsk::Notice(_)));
        assert_eq!(check_thinking(&no_model), Err(SettingRefusal::Silent));
        let waiting = ThinkingState {
            blocker: Some("a reload"),
            ..state
        };
        assert_eq!(
            check_thinking(&waiting),
            Err(SettingRefusal::Notice(
                "Still waiting for a reload; the thinking is unchanged.".to_string()
            ))
        );
    }

    #[test]
    fn a_profile_is_read_by_name() {
        assert_eq!(profile(""), SettingAsk::Open { focus: None });
        assert_eq!(
            profile("CLAUDE"),
            SettingAsk::Set {
                value: Profile::Claude
            }
        );
        assert!(
            matches!(profile("nope"), SettingAsk::Error(words) if words.contains("Unknown profile"))
        );
        assert!(profile_message(Profile::Off).contains("it reads no guide and no skills"));
    }

    #[test]
    fn the_notices_say_the_change_is_the_default() {
        assert_eq!(
            effort_message("high", "openai", false),
            "Saved as default: effort high for openai"
        );
        assert!(effort_message("high", "openai", true).contains("thinking"));
        assert_eq!(
            thinking_message("off", "openai"),
            "Saved as default: thinking off for openai"
        );
        assert!(profile_message(Profile::Off).starts_with("Saved as default: profile off; "));
    }

    /// `/copy` is the last answer, `/copy 2` the one before; a count past
    /// the answers says how many there are, and words that are not a count
    /// say how it is used. What is copied is scrubbed of terminal controls.
    #[test]
    fn copy_reads_a_count_back_over_the_answers() {
        use crate::commands::plan::{copy, CopyAsk};
        use crate::present;
        use crate::turn::Transcript;

        let mut transcript = Transcript::new();
        assert_eq!(
            copy("", &transcript),
            CopyAsk::Notice(present::NOTHING_TO_COPY.to_string())
        );
        transcript.replay_saved("one?".to_string(), "First.".to_string());
        transcript.replay_saved("two?".to_string(), "Second \x1b[2J.".to_string());
        assert_eq!(
            copy("", &transcript),
            CopyAsk::Text {
                text: "Second [2J.".to_string(),
                copied: present::copied_last_response(11),
            }
        );
        assert_eq!(
            copy(" 2 ", &transcript),
            CopyAsk::Text {
                text: "First.".to_string(),
                copied: present::copied_response_back(2, 6),
            }
        );
        assert_eq!(
            copy("3", &transcript),
            CopyAsk::Notice(present::no_response_back(3, 2))
        );
        for words in ["0", "two", "-1"] {
            assert_eq!(
                copy(words, &transcript),
                CopyAsk::Usage(present::COPY_USAGE.to_string()),
                "{words}"
            );
        }
    }

    #[test]
    fn resume_reads_its_forms() {
        assert_eq!(resume(""), Resume::Pick { limit: 50 });
        assert_eq!(resume("list"), Resume::Pick { limit: 20 });
        assert_eq!(resume("--archived"), Resume::PickArchived { limit: 50 });
        assert_eq!(
            resume("list --ARCHIVED"),
            Resume::PickArchived { limit: 20 }
        );
        assert_eq!(resume("load abc"), Resume::Load("abc".to_string()));
        assert_eq!(resume("abc"), Resume::Load("abc".to_string()));
        assert_eq!(resume("delete abc"), Resume::Delete("abc".to_string()));
        assert_eq!(
            resume("load"),
            Resume::Usage("Usage: /resume <id>".to_string())
        );
        assert_eq!(
            resume("delete"),
            Resume::Usage("Usage: /resume delete <id>".to_string())
        );
        assert!(
            matches!(resume("what is this"), Resume::Usage(words) if words.contains("Unknown resume argument"))
        );
    }
}
