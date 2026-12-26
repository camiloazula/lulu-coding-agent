//! A plan's sandbox, question, consent and the lines no install in a test
//! reaches.

use capabilities_core::sandbox::{Settings, PLATFORM_HAS_SANDBOX};

use super::*;
use crate::install::parts_listing::OutsidePart;

fn subject() -> PlanSubject {
    PlanSubject {
        name: "a".to_owned(),
        scope: Scope::Global,
        kind: PlanKind::New,
        from: "owner/repo#a".to_owned(),
        release: PlanRelease::Pinned,
        version: Some("0.2.0".to_owned()),
        commit: Some("b".repeat(40)),
        parts: PartsListing::default(),
        sandbox: PlanSandbox::On,
        warnings: Vec::new(),
        changes: PlanChanges::default(),
        trusted_already: false,
    }
}

fn outside(server: &str) -> OutsidePart {
    OutsidePart {
        server: server.to_owned(),
        why: "it starts a browser".to_owned(),
    }
}

#[test]
fn the_sandbox_is_off_unavailable_or_on() {
    let on = Settings::default();
    let off = Settings {
        enabled: false,
        ..Settings::default()
    };
    let available = Support::Available {
        mechanism: "Seatbelt",
    };
    let unavailable = Support::Unavailable {
        reason: "no Landlock".to_owned(),
    };
    assert_eq!(
        PlanSandbox::of(Some(&on), available.clone()),
        PlanSandbox::On
    );
    for settings in [None, Some(&off)] {
        for support in [available.clone(), unavailable.clone()] {
            assert_eq!(
                PlanSandbox::of(settings, support).warning(&[]).as_deref(),
                Some("the OS sandbox is off: its hooks and servers run with your full access")
            );
        }
    }
    let here = PlanSandbox::of(Some(&on), unavailable);
    let words = |outside: &[&str]| {
        let outside: Vec<String> = outside.iter().map(|name| (*name).to_owned()).collect();
        here.warning(&outside).unwrap()
    };
    // A platform with a sandbox starts nothing it cannot put in it; one
    // without runs everything.
    let unavailable = "the OS sandbox is unavailable here (no Landlock): its hooks and servers";
    if PLATFORM_HAS_SANDBOX {
        assert_eq!(words(&[]), format!("{unavailable} will not start"));
        assert_eq!(
            words(&["a"]),
            format!("{unavailable} will not start, but a, which runs outside it")
        );
        assert_eq!(
            words(&["a", "b"]),
            format!("{unavailable} will not start, but a, b, which run outside it")
        );
    } else {
        assert_eq!(words(&["a"]), format!("{unavailable} run without one"));
    }
}

/// The platform without a sandbox says so of every plan.
#[cfg(lulu_no_sandbox)]
#[test]
fn a_build_without_a_sandbox_warns_that_it_is_unavailable() {
    let sandbox = PlanSandbox::of(
        Some(&Settings::default()),
        capability_io::sandbox::support(),
    );
    assert_eq!(
        sandbox.warning(&[]).as_deref(),
        Some(
            "the OS sandbox is unavailable here (unavailable on Windows): its hooks and servers \
             run without one"
        )
    );
}

#[test]
fn a_consent_answers_its_own_plan_only() {
    let plan = InstallPlan::new(subject(), "hash".to_owned());
    // The same content, shown again.
    let again = InstallPlan::new(subject(), "hash".to_owned());
    let consent = plan.agreed_by_answer();
    assert!(plan.is_agreed_by(&consent));
    assert!(!again.is_agreed_by(&consent));
}

#[test]
fn flags_agree_to_a_server_outside_the_sandbox_only_when_they_say_so() {
    const YES: ConsentFlags = ConsentFlags {
        yes: true,
        outside_sandbox: false,
    };
    const OUTSIDE_ONLY: ConsentFlags = ConsentFlags {
        yes: false,
        outside_sandbox: true,
    };
    const BOTH: ConsentFlags = ConsentFlags {
        yes: true,
        outside_sandbox: true,
    };
    let inside = InstallPlan::new(subject(), "hash".to_owned());
    assert!(inside.agreed_by_flags(YES).is_ok());
    let outside_plan = InstallPlan::new(
        PlanSubject {
            parts: PartsListing {
                outside_sandbox: vec![outside("chrome"), outside("other")],
                ..PartsListing::default()
            },
            ..subject()
        },
        "hash".to_owned(),
    );
    for plan in [&inside, &outside_plan] {
        let error = plan.agreed_by_flags(OUTSIDE_ONLY).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the install was not agreed to, so nothing was installed"
        );
    }
    let error = outside_plan.agreed_by_flags(YES).unwrap_err();
    assert_eq!(
        error.to_string(),
        "chrome, other would run outside the OS sandbox, which --yes does not agree to: pass \
         --allow-outside-sandbox as well"
    );
    let consent = outside_plan.agreed_by_flags(BOTH).unwrap();
    assert!(outside_plan.is_agreed_by(&consent));
    assert_eq!(
        outside_plan.question(),
        "Install a 0.2.0? Its servers chrome, other run outside the OS sandbox."
    );
}

#[test]
fn a_plugin_with_no_version_is_named_without_one() {
    let plan = InstallPlan::new(
        PlanSubject {
            version: None,
            kind: PlanKind::Replace {
                before: Before::default(),
            },
            ..subject()
        },
        "hash".to_owned(),
    );
    assert_eq!(plan.question(), "Replace a no version with no version?");
    assert_eq!(
        plan.lines()[0].text,
        "a no version → no version, replacing the global plugin (--force)"
    );
}
