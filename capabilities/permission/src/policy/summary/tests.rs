//! What each guard's finding does in each mode, the words that say it, and the guards.

use super::*;

#[test]
fn every_guard_asks_in_manual_and_auto_and_only_the_shell_denies_in_bypass() {
    for guard in Guard::ALL {
        assert_eq!(
            on_finding(Mode::Manual, guard),
            OnFinding::Asks,
            "{guard:?}"
        );
        assert_eq!(on_finding(Mode::Auto, guard), OnFinding::Asks, "{guard:?}");
        let in_bypass = on_finding(Mode::Bypass, guard);
        if guard == Guard::Shell {
            assert!(matches!(in_bypass, OnFinding::RunsBarDenied(_)));
        } else {
            assert_eq!(in_bypass, OnFinding::Runs, "{guard:?}");
        }
    }
}

#[test]
fn exactly_seven_shell_rules_deny_in_bypass() {
    let denied = denied_in_bypass();
    assert_eq!(
        denied,
        [
            "delete",
            "wipe_disk",
            "system_settings",
            "stop_system",
            "send_secret",
            "drop_data",
            "destroy_resources",
        ]
    );
    assert_eq!(
        on_finding(Mode::Bypass, Guard::Shell).words(),
        "runs without asking, but denies delete, wipe_disk, system_settings, \
         stop_system, send_secret, drop_data, destroy_resources"
    );
}

#[test]
fn the_facts_name_every_mode_and_every_guard() {
    let facts = facts(Mode::Auto);
    assert_eq!(facts.mode, "auto");
    let modes: Vec<&str> = facts.modes.iter().map(|mode| mode.id).collect();
    assert_eq!(modes, ["manual", "auto", "bypass"]);
    let guards: Vec<&str> = facts.guards.iter().map(|guard| guard.name).collect();
    assert_eq!(guards, ["shell", "file", "secrets", "url"]);
    assert!(facts
        .guards
        .iter()
        .all(|guard| guard.on_finding == "asks before it runs"));
    assert_eq!(facts.denied_in_bypass.len(), 7);
    let bypass = self::facts(Mode::Bypass);
    assert_eq!(bypass.guards[1].on_finding, "runs without asking");
}

/// A delete of lulu's own folders is the shell's `Delete`, which `Bypass`
/// denies; a write there is not denied anywhere. Manual and Auto ask for
/// all three.
#[test]
fn protected_places_ask_in_manual_and_auto_and_bypass_refuses_the_delete_only() {
    use ProtectedAct::{Delete, WriteByCommand, WriteByTool};
    let outcomes = |mode| -> Vec<(ProtectedAct, Outcome)> {
        protected(mode)
            .into_iter()
            .map(|fact| (fact.act, fact.outcome))
            .collect()
    };
    for mode in [Mode::Manual, Mode::Auto] {
        assert_eq!(
            outcomes(mode),
            [
                (Delete, Outcome::Asks),
                (WriteByCommand, Outcome::Asks),
                (WriteByTool, Outcome::Asks),
            ],
            "{mode:?}"
        );
    }
    assert_eq!(
        outcomes(Mode::Bypass),
        [
            (Delete, Outcome::Refused),
            (WriteByCommand, Outcome::Runs),
            (WriteByTool, Outcome::Runs),
        ]
    );
    assert_eq!(facts(Mode::Bypass).protected, protected(Mode::Bypass));
}

#[test]
fn the_words_say_what_happens() {
    assert_eq!(OnFinding::Asks.words(), "asks before it runs");
    assert_eq!(OnFinding::Runs.words(), "runs without asking");
}

#[test]
fn the_secrets_guard_is_judged_on_the_rules_that_ask_only() {
    let judged = one_finding_each(Guard::Secrets);
    assert_eq!(judged.len(), 9);
    assert!(judged.iter().all(|(name, _)| *name != "email"));
}

#[test]
fn the_guards_are_the_milo_guards_features_the_workspace_names() {
    let manifest = include_str!("../../../../../Cargo.toml");
    let line = manifest
        .lines()
        .find(|line| line.starts_with("milo-guards = "))
        .expect("the workspace names milo-guards");
    let features = line
        .split("features = [")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("the workspace names the guards' features");
    let named: Vec<&str> = features
        .split(',')
        .map(|feature| feature.trim().trim_matches('"'))
        .filter(|feature| !feature.is_empty())
        .collect();
    let mut guards: Vec<&str> = Guard::ALL.iter().map(|guard| guard.name()).collect();
    guards.sort_unstable();
    let mut named = named;
    named.sort_unstable();
    assert_eq!(guards, named);
}
