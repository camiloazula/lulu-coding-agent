//! The settings, their status words, and the output that reads as the sandbox's refusal.

use super::*;

#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn the_declared_defaults_are_the_settings_defaults() {
    use capabilities_core::CapabilitySettingDefault;
    let defaults = Settings::default();
    for setting in super::super::SETTINGS {
        let expected = match setting.key() {
            super::super::SANDBOX => CapabilitySettingDefault::Boolean(defaults.enabled),
            super::super::NETWORK => CapabilitySettingDefault::Boolean(defaults.network),
            super::super::SECRETS => CapabilitySettingDefault::Boolean(defaults.secrets),
            super::super::PROCESSES => CapabilitySettingDefault::Boolean(defaults.processes),
            super::super::WRITABLE => CapabilitySettingDefault::Text(""),
            super::super::FOREGROUND_SECS => CapabilitySettingDefault::PositiveInteger(
                capabilities_core::sandbox::DEFAULT_FOREGROUND_SECS,
            ),
            other => panic!("an unknown sandbox setting {other}"),
        };
        assert_eq!(setting.default(), expected, "{}", setting.key());
    }
    assert_eq!(super::super::SETTINGS.len(), 6);
}

#[test]
fn the_settings_are_read_from_the_config_as_booleans_or_words() {
    let mut cfg = config::Config::default();
    assert_eq!(Settings::from_config(&cfg), Settings::default());
    cfg.set_capability_config_value(
        super::super::CAPABILITY,
        super::super::SANDBOX,
        serde_json::json!(false),
    );
    cfg.set_capability_config_str(super::super::CAPABILITY, super::super::NETWORK, "false");
    cfg.set_capability_config_str(super::super::CAPABILITY, super::super::SECRETS, "maybe");
    cfg.set_capability_config_str(
        super::super::CAPABILITY,
        super::super::WRITABLE,
        "/a\n/b, ,relative",
    );
    let settings = Settings::from_config(&cfg);
    assert!(!settings.enabled);
    assert!(!settings.network);
    assert!(
        settings.secrets,
        "a word that is no boolean keeps the default"
    );
    assert_eq!(
        settings.writable,
        vec![
            PathBuf::from("/a"),
            PathBuf::from("/b"),
            PathBuf::from("relative")
        ]
    );
}

#[test]
fn the_status_words_say_what_the_sandbox_does() {
    use super::super::Support;
    let seatbelt = Support::Available {
        mechanism: "Seatbelt",
    };
    assert_eq!(
        Settings::default().status_words(&seatbelt, true),
        "on (Seatbelt) · network on · credentials hidden · signals any process"
    );
    let dirs = dirs();
    let tight = Settings {
        network: false,
        secrets: false,
        processes: false,
        writable: vec![dirs.home, PathBuf::from("relative")],
        ..Settings::default()
    };
    assert_eq!(
        tight.status_words(&seatbelt, true),
        "on (Seatbelt) · network off · credentials readable · signals own processes only · also writable: 1 folder"
    );
    assert_eq!(
        tight.skipped_writable(),
        ["relative is not an absolute path"]
    );
    let off = Settings {
        enabled: false,
        ..Settings::default()
    };
    assert_eq!(off.status_words(&seatbelt, true), "off");
    let windows = Support::Unavailable {
        reason: Support::WINDOWS.to_string(),
    };
    assert_eq!(
        Settings::default().status_words(&windows, true),
        "unavailable on Windows"
    );
}

#[test]
fn a_writable_entry_that_holds_the_home_is_not_granted() {
    let dirs = dirs();
    let settings = Settings {
        writable: [Some(PathBuf::from("/")), std::env::home_dir()]
            .into_iter()
            .flatten()
            .collect(),
        ..Settings::default()
    };
    let plan = plan(&dirs, &settings);
    assert!(!plan.write_dirs.iter().any(|dir| dir.parent().is_none()));
    if let Some(home) = std::env::home_dir().and_then(|home| dunce::canonicalize(&home).ok()) {
        assert!(!plan.write_dirs.contains(&home));
    }
}

#[test]
fn only_a_permission_refusal_or_an_offline_lookup_reads_as_the_sandbox() {
    use super::super::refused_by_sandbox as refused;
    assert!(refused("touch: x: Operation not permitted\n", true));
    assert!(!refused(
        "git@github.com: Permission denied (publickey).\n",
        true
    ));
    assert!(!refused(
        "curl: (6) Could not resolve host: example.com\n",
        true
    ));
    assert!(refused(
        "curl: (6) Could not resolve host: example.com\n",
        false
    ));
    assert!(!refused("error: test failed\n", false));
}
