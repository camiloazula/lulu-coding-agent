//! The grants' tests: which findings name a path, a grant's call, the foreground budget.

use super::*;

fn risk(rule: &str, target: Option<&str>) -> model::RiskFinding {
    model::RiskFinding {
        rule: rule.to_string(),
        reason: "writes beyond the workspace".to_string(),
        target: target.map(str::to_string),
        instead: None,
    }
}

#[test]
fn only_a_write_or_a_delete_names_a_path_to_grant() {
    // Absolute on this platform: Windows needs a drive.
    let drive = if cfg!(windows) { "C:" } else { "" };
    let home = PathBuf::from(format!("{drive}/home/me"));
    let cwd = PathBuf::from(format!("{drive}/work/project"));
    let paths = approved_paths(
        &[
            risk("overwrite", Some("~/out/report.txt")),
            risk("delete", Some("'../build'")),
            risk("read_secret", Some("~/.ssh/id_rsa")),
            risk("elevated", None),
            risk("overwrite", Some("~")),
            risk("overwrite", Some("'~/quoted'")),
        ],
        &cwd,
        Some(&home),
    );
    assert_eq!(
        paths,
        vec![
            home.join("out/report.txt"),
            cwd.join("../build"),
            home.clone(),
            cwd.join("~/quoted")
        ]
    );
}

#[test]
fn separators_after_the_tilde_stay_under_the_home_folder() {
    let drive = if cfg!(windows) { "C:" } else { "" };
    let home = PathBuf::from(format!("{drive}/home/me"));
    let cwd = PathBuf::from(format!("{drive}/work/project"));
    assert_eq!(
        approved_paths(
            &[
                risk("delete", Some("~//out")),
                risk("overwrite", Some("~///etc/x"))
            ],
            &cwd,
            Some(&home),
        ),
        vec![home.join("out"), home.join("etc/x")]
    );
    if let Some(own) = std::env::home_dir() {
        assert_eq!(parse_writable("~//cache"), vec![own.join("cache")]);
    }
}

#[test]
fn a_grant_is_for_its_call_and_its_line_once() {
    let mut ctx = crate::CapabilityContext::detached();
    grant(&ctx, "call-1", "cp a /tmp/a", vec![PathBuf::from("/tmp/a")]);
    ctx.call.id = std::sync::Arc::from("call-1");
    assert!(take_grants(&ctx, "cp b /tmp/a").is_empty(), "another line");
    grant(&ctx, "call-1", "cp a /tmp/a", vec![PathBuf::from("/tmp/a")]);
    assert_eq!(
        take_grants(&ctx, "cp a /tmp/a"),
        vec![PathBuf::from("/tmp/a")]
    );
    assert!(take_grants(&ctx, "cp a /tmp/a").is_empty(), "taken once");
    // Any other call's grant goes with the first take: none waits.
    grant(&ctx, "call-2", "x", vec![PathBuf::from("/tmp/b")]);
    ctx.call.id = std::sync::Arc::from("call-3");
    assert!(take_grants(&ctx, "y").is_empty());
    ctx.call.id = std::sync::Arc::from("call-2");
    assert!(
        take_grants(&ctx, "x").is_empty(),
        "cleared by the other take"
    );
}
#[test]
fn the_foreground_budget_is_a_whole_number_of_seconds_in_range() {
    let mut cfg = config::Config::default();
    assert_eq!(foreground_secs(&cfg), DEFAULT_FOREGROUND_SECS);
    for (value, expected) in [
        (serde_json::json!(90), 90),
        (serde_json::json!("30"), 30),
        (serde_json::json!(" 45 "), 45),
        (serde_json::json!(300), 300),
        // Out of range (the hard limit is 600: no budget reaches it),
        // not a number, or no number at all: the default.
        (serde_json::json!(0), DEFAULT_FOREGROUND_SECS),
        (serde_json::json!(301), DEFAULT_FOREGROUND_SECS),
        (serde_json::json!(600), DEFAULT_FOREGROUND_SECS),
        (serde_json::json!(-5), DEFAULT_FOREGROUND_SECS),
        (serde_json::json!("soon"), DEFAULT_FOREGROUND_SECS),
        (serde_json::json!(true), DEFAULT_FOREGROUND_SECS),
    ] {
        cfg.set_capability_config_value(CAPABILITY, FOREGROUND_SECS, value.clone());
        assert_eq!(foreground_secs(&cfg), expected, "{value}");
    }
}
