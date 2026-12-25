//! `/sandbox`: the notice, the key each form saves, what a switch says, and Windows.

use super::*;

#[test]
fn the_notice_gives_the_reason_the_fix_and_where_to_look() {
    let refusal = Refusal {
        brief: "a few words".to_string(),
        why: "this program runs from /work/lulu/target/debug/lulu-app".to_string(),
        fix: Some("Run an installed lulu.".to_string()),
    };
    assert_eq!(
        notice_of(&refusal),
        "The sandbox is on, but commands cannot run: this program runs from \
         /work/lulu/target/debug/lulu-app. Run an installed lulu. See /security."
    );
    // A reason with no fix, as the kernel words it, keeps one full stop.
    assert_eq!(
        notice_of(&Refusal::said("Landlock not available.")),
        "The sandbox is on, but commands cannot run: Landlock not available. See /security."
    );
    let hostile = Refusal::said("run from /work/a\u{1b}[2Jb");
    assert!(!notice_of(&hostile).contains('\u{1b}'));
}

#[test]
fn nothing_is_said_while_no_check_is_recorded() {
    // This libtest binary never calls `enter`, so nothing can be asked.
    assert_eq!(start_notice(&Config::default(), &[]), None);
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn each_form_names_the_key_it_saves() {
    assert_eq!(parse("", &Config::default()), SandboxAsk::Open);
    assert_eq!(parse("  ", &Config::default()), SandboxAsk::Open);
    let cases = [
        ("off", keys::SANDBOX, false),
        ("ON", keys::SANDBOX, true),
        ("network off", keys::NETWORK, false),
        ("secrets on", keys::SECRETS, true),
        ("credentials off", keys::SECRETS, false),
        ("processes off", keys::PROCESSES, false),
        ("signals on", keys::PROCESSES, true),
    ];
    for (arg, key, on) in cases {
        match parse(arg, &Config::default()) {
            SandboxAsk::Set {
                key: got, on: was, ..
            } => assert_eq!((got, was), (key, on), "{arg}"),
            other => panic!("{arg}: {other:?}"),
        }
    }
    for bad in [
        "maybe",
        "network",
        "network maybe",
        "disk off",
        "off now please",
    ] {
        assert_eq!(
            parse(bad, &Config::default()),
            SandboxAsk::Error(USAGE.to_string()),
            "{bad}"
        );
    }
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn a_saved_switch_says_it_applies_to_every_session() {
    let SandboxAsk::Set { said, .. } = parse("network off", &Config::default()) else {
        panic!("a set");
    };
    assert_eq!(
        said,
        "Sandbox network off. Applies from each session's next turn."
    );
}

/// While the sandbox is off a saved switch that needs it changes nothing yet:
/// the reply says it applies when Sandbox is on. Hiding credentials applies
/// all the same, and says so, as the switch itself and any switch with the
/// sandbox on do.
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn a_switch_saved_while_the_sandbox_is_off_says_it_applies_when_it_is_on() {
    let mut cfg = Config::default();
    apply(&mut cfg, keys::SANDBOX, false);
    let said = |arg: &str, cfg: &Config| match parse(arg, cfg) {
        SandboxAsk::Set { said, .. } => said,
        other => panic!("{arg}: {other:?}"),
    };
    assert_eq!(
        said("network off", &cfg),
        "Sandbox network off. Applies when Sandbox is on."
    );
    assert_eq!(
        said("secrets on", &cfg),
        "Hiding credentials from commands and hooks on. Applies from each session's next turn."
    );
    assert_eq!(
        said("credentials off", &cfg),
        "Hiding credentials from commands and hooks off. Applies from each session's next turn."
    );
    assert_eq!(
        said("processes off", &cfg),
        "Signals to other processes off. Applies when Sandbox is on."
    );
    assert_eq!(
        said("on", &cfg),
        "Sandbox on. Applies from each session's next turn."
    );
    assert_eq!(
        said("off", &cfg),
        "Sandbox off. Applies from each session's next turn."
    );
    apply(&mut cfg, keys::SANDBOX, true);
    assert_eq!(
        said("network off", &cfg),
        "Sandbox network off. Applies from each session's next turn."
    );
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn a_change_is_what_the_io_capability_reads() {
    let mut cfg = Config::default();
    assert!(Settings::from_config(&cfg).enabled);
    apply(&mut cfg, keys::SANDBOX, false);
    apply(&mut cfg, keys::NETWORK, false);
    let settings = Settings::from_config(&cfg);
    assert!(!settings.enabled && !settings.network);
}

#[cfg(any(not(unix), lulu_no_sandbox))]
#[test]
fn every_form_says_the_sandbox_is_unavailable_on_windows() {
    for arg in ["", "off", "network off", "nonsense"] {
        assert_eq!(
            parse(arg, &Config::default()),
            SandboxAsk::Say(UNAVAILABLE.to_string()),
            "{arg}"
        );
    }
}
