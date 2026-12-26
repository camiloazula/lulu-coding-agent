//! The sandbox settings' tests: the keys, what is hidden, the switches and the blocked words.
use super::*;

#[test]
fn every_sandbox_key_has_a_description_and_the_foreground_budget_none() {
    for key in [SANDBOX, NETWORK, SECRETS, PROCESSES, WRITABLE] {
        assert!(description(key).ends_with('.'), "{key}");
    }
    assert_eq!(description(FOREGROUND_SECS), "");
    assert_eq!(description("nope"), "");
}

#[test]
fn what_the_sandbox_hides_is_found_wherever_the_home_is() {
    use std::path::Path;
    for hidden in [
        "/home/ana/.ssh/id_ed25519",
        "/Users/ana/.aws/credentials",
        "/Users/ana/.config/gcloud/credentials.db",
        "/Users/ana/.docker/config.json",
        "/Users/ana/.SSH/id_rsa",
        "/proc/self/environ",
        "/sys/kernel/notes",
        "/dev/stdin",
        "/work/lulu/.lulu/sessions/a.json",
    ] {
        assert!(
            hides(Path::new(hidden), &[Path::new("/work/lulu/.lulu")]),
            "{hidden}"
        );
    }
    // A Lulu home spelled either way.
    assert!(hides(
        Path::new("/data/home/.lulu/keys"),
        &[Path::new("/home/.lulu"), Path::new("/data/home/.lulu")]
    ));
    for seen in [
        "/work/app/src/main.rs",
        "/Users/ana/.config/starship.toml",
        "/Users/ana/.docker/daemon.json",
        "/Users/ana/projects/ssh/notes.md",
        "/Users/ana/.sshd/notes.md",
        "/devices/list.txt",
    ] {
        assert!(!hides(Path::new(seen), &[]), "{seen}");
    }
}

fn with(key: &str, value: serde_json::Value) -> Settings {
    let mut cfg = config::Config::default();
    cfg.set_capability_config_value(CAPABILITY, key, value);
    Settings::from_config(&cfg)
}

#[test]
fn a_switch_reads_as_the_page_shows_it_and_an_unreadable_one_closes() {
    use serde_json::json;
    for (value, on) in [
        (json!(false), false),
        (json!("False"), false),
        (json!("no"), false),
        (json!("off"), false),
        (json!(0), false),
        (json!("TRUE"), true),
        (json!("yes"), true),
    ] {
        assert_eq!(with(NETWORK, value.clone()).network, on, "{value}");
    }
    // A word that is no switch: the restrictive side, never the open one.
    assert!(!with(NETWORK, json!("maybe")).network);
    assert!(!with(PROCESSES, json!(2)).processes);
    assert!(with(SANDBOX, json!("perhaps")).enabled);
    assert!(with(SECRETS, json!([])).secrets);
}

#[test]
fn the_writable_folders_may_be_a_list_or_lines() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let file_a = dir.path().join("a");
    std::fs::create_dir(&file_a).unwrap();
    let gone = dir.path().join("gone");
    let listed = with(
        WRITABLE,
        json!([file_a.to_str().unwrap(), gone.to_str().unwrap()]),
    );
    assert_eq!(listed.writable, vec![file_a.clone(), gone.clone()]);
    assert_eq!(
        listed.usable_writable(),
        vec![dunce::canonicalize(&file_a).unwrap()]
    );
    assert_eq!(
        listed.skipped_writable(),
        [format!("{} is not a folder", gone.display())]
    );
}

#[test]
fn the_passed_variables_may_be_text_or_a_list_and_blanks_are_dropped() {
    use serde_json::json;
    for value in [
        json!("DATABASE_URL, GOOGLE_MAPS_API_KEY"),
        json!(" DATABASE_URL ,,\n\n GOOGLE_MAPS_API_KEY,\n"),
        json!(["DATABASE_URL", " ", "GOOGLE_MAPS_API_KEY", 7]),
    ] {
        assert_eq!(
            with(PASS_ENV, value.clone()).pass_env,
            ["DATABASE_URL", "GOOGLE_MAPS_API_KEY"],
            "{value}"
        );
    }
    for value in [json!(""), json!(true), json!({"DATABASE_URL": true})] {
        assert!(with(PASS_ENV, value.clone()).pass_env.is_empty(), "{value}");
    }
    assert!(Settings::default().pass_env.is_empty());
}

#[test]
fn a_writable_folder_that_holds_the_home_protects_nothing_and_is_left_out() {
    // The disk's root (`/`, or the home's drive) and the home itself.
    let home = std::env::home_dir();
    let root = home
        .as_deref()
        .and_then(|home| home.ancestors().last())
        .map(PathBuf::from);
    let settings = Settings {
        writable: [root, home].into_iter().flatten().collect(),
        ..Settings::default()
    };
    assert!(settings.usable_writable().is_empty());
    let skipped = settings.skipped_writable();
    assert_eq!(skipped.len(), settings.writable.len(), "{skipped:?}");
    assert!(
        skipped.iter().all(|why| why.contains("protects nothing")),
        "{skipped:?}"
    );
}

#[test]
fn off_is_said_before_why_the_kernel_could_not_apply_it() {
    let off = Settings {
        enabled: false,
        ..Settings::default()
    };
    let unavailable = Support::Unavailable {
        reason: "no Landlock in this kernel".to_string(),
    };
    assert_eq!(off.status_words(&unavailable, true), "off");
    assert_eq!(
        Settings::default().status_words(&unavailable, true),
        "no Landlock in this kernel"
    );
    let landlock = Support::Available {
        mechanism: "Landlock",
    };
    let isolated = Settings {
        processes: false,
        ..Settings::default()
    };
    assert!(isolated
        .status_words(&landlock, false)
        .contains("signals any process (this kernel cannot keep them in the sandbox)"));
}

#[test]
fn a_blocked_sandbox_says_why_with_or_without_a_mechanism() {
    let seatbelt = Support::Available {
        mechanism: "Seatbelt",
    };
    assert_eq!(
        Settings::blocked_words(&seatbelt, "it is blocked"),
        "on (Seatbelt), but commands cannot run: it is blocked"
    );
    let none = Support::Unavailable {
        reason: "unavailable on Windows".to_string(),
    };
    assert_eq!(
        Settings::blocked_words(&none, "it is blocked"),
        "on, but commands cannot run: it is blocked"
    );
}

#[test]
fn a_refusal_reads_as_its_reason_then_its_fix() {
    let said = Refusal::said("no Landlock in this kernel");
    assert_eq!(said.brief, said.why);
    assert_eq!(said.to_string(), "no Landlock in this kernel");
    let fixed = Refusal {
        brief: "a few words".to_string(),
        why: "the whole reason".to_string(),
        fix: Some("Do this.".to_string()),
    };
    assert_eq!(fixed.to_string(), "the whole reason. Do this.");
}

#[test]
fn nothing_is_blocked_until_a_check_is_recorded() {
    // This libtest binary never calls `enter`, so none is recorded.
    assert_eq!(blocked(&[], &Settings::default()), None);
}
