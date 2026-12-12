//! Tests of the gate's mode: the default a config seeds, and each session's own.

use super::*;

/// A gate no config reached asks the most; a config that names no mode
/// starts sessions in `auto`.
#[test]
fn an_unconfigured_gate_is_manual_and_an_unset_mode_is_auto() {
    let permission = PermissionCapability::default();
    assert_eq!(permission.default_mode(), Mode::Manual);
    permission.configure(&config::Config::default());
    assert_eq!(permission.default_mode(), Mode::Auto);
}

#[test]
fn configure_seeds_the_default_mode_and_a_chosen_mode_wins() {
    let mut cfg = config::Config::default();
    cfg.set_permission_mode("bypass");
    assert_eq!(cfg.permission_mode().as_deref(), Some("bypass"));
    let permission = PermissionCapability::default();
    let (fresh, chosen) = (CapabilityContext::detached(), CapabilityContext::detached());
    in_mode(&chosen, Mode::Auto);

    permission.configure(&cfg);

    assert_eq!(permission.default_mode(), Mode::Bypass);
    assert_eq!(
        permission.mode(&fresh),
        Mode::Bypass,
        "no choice: the default"
    );
    assert_eq!(
        permission.mode(&chosen),
        Mode::Auto,
        "a session's choice stays"
    );
    let declared = permission.live_settings();
    assert_eq!(declared.len(), 1);
    assert_eq!(declared[0].name, MODE_SETTING);
    assert_eq!(declared[0].default, "bypass");
    assert_eq!(declared[0].values, ["manual", "auto", "bypass"]);
}

/// Two sessions of one capability keep their own mode: one in `bypass`
/// runs a write, the other still asks.
#[tokio::test]
async fn two_sessions_keep_their_own_mode() {
    let permission = PermissionCapability::default();
    let (bypass_asked, default_asked) =
        (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let bypassed = ctx_with(Arc::new(CountingApproval {
        calls: bypass_asked.clone(),
    }));
    let asking = ctx_with(Arc::new(CountingApproval {
        calls: default_asked.clone(),
    }));
    in_mode(&bypassed, Mode::Bypass);
    for ctx in [&bypassed, &asking] {
        let gate = permission
            .before_tool_interactive(ctx, "write", false, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Allow));
    }
    assert_eq!(bypass_asked.load(Ordering::SeqCst), 0, "bypass never asks");
    assert_eq!(
        default_asked.load(Ordering::SeqCst),
        1,
        "the other still asks"
    );
}
