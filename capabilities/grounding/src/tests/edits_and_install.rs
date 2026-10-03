use super::*;
use crate::hooks::render_reads;
use serde_json::json;

#[tokio::test]
async fn write_then_edit_is_allowed() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // model writes a new file this turn
    let mut w = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "write", &json!({"path": "src/new.rs"}), &mut w)
        .await;
    // editing it afterwards must NOT be blocked by read-before-edit
    let mut eargs = json!({"path": "src/new.rs", "old_str": "a", "new_str": "b"});
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut eargs).await,
        ToolGate::Proceed
    ));
}

#[tokio::test]
async fn denied_write_does_not_count_as_a_change() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // a read so the turn "did work", then a DENIED write (agent-level
    // `{"error":...}` envelope) — must not satisfy wrote_anything()
    let mut rd = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut rd)
        .await;
    let mut denied = r#"{"error":"denied: needs approval"}"#.to_string();
    cap.after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut denied)
        .await;
    // claims an edit, but the only write was denied → bounce
    assert!(matches!(
        cap.before_finish(&ctx, "I edited the file to fix it.")
            .await,
        OutputVerdict::Retry(_)
    ));
}

#[tokio::test]
async fn test_acl_only_blocks_after_a_failing_test() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // read the test file so read-before-edit is satisfied
    let mut rd = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "src/foo_test.rs"}), &mut rd)
        .await;
    let mut eargs = json!({"path": "src/foo_test.rs", "old_str": "a", "new_str": "b"});
    // no failing verify yet → editing the (read) test file is allowed
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut eargs).await,
        ToolGate::Proceed
    ));
    // now a test fails this turn → editing the test file is blocked
    let mut bash = r#"{"code":"ok","data":{"exit":1,"key_lines":["FAILED"]}}"#.to_string();
    cap.after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut bash)
        .await;
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut eargs).await,
        ToolGate::Deny(_)
    ));
}

#[test]
fn ecosystem_urls() {
    assert_eq!(
        Ecosystem::Pypi.url("flask"),
        "https://pypi.org/pypi/flask/json"
    );
    assert_eq!(
        Ecosystem::Npm.url("@types/node"),
        "https://registry.npmjs.org/@types/node"
    );
    assert_eq!(
        Ecosystem::Crates.url("serde"),
        "https://crates.io/api/v1/crates/serde"
    );
}

#[test]
fn parse_install_handles_each_ecosystem() {
    assert_eq!(
        parse_install_packages("pip install flask requests"),
        vec![
            (Ecosystem::Pypi, "flask".into()),
            (Ecosystem::Pypi, "requests".into())
        ]
    );
    assert_eq!(
        parse_install_packages("npm i react"),
        vec![(Ecosystem::Npm, "react".into())]
    );
    assert_eq!(
        parse_install_packages("yarn add @types/node@18"),
        vec![(Ecosystem::Npm, "@types/node".into())]
    );
    assert_eq!(
        parse_install_packages("cargo add serde"),
        vec![(Ecosystem::Crates, "serde".into())]
    );
    assert_eq!(
        parse_install_packages("uv pip install httpx"),
        vec![(Ecosystem::Pypi, "httpx".into())]
    );
    assert_eq!(
        parse_install_packages("python -m pip install numpy==1.26"),
        vec![(Ecosystem::Pypi, "numpy".into())]
    );
}

#[test]
fn parse_install_strips_versions_and_skips_non_packages() {
    // version/extra specs are stripped to the base name
    assert_eq!(
        parse_install_packages("pip install 'flask>=2' rich[jupyter]"),
        vec![
            (Ecosystem::Pypi, "flask".into()),
            (Ecosystem::Pypi, "rich".into())
        ]
    );
    // -r <file>, paths, urls, git sources are not packages
    assert!(parse_install_packages("pip install -r requirements.txt").is_empty());
    assert!(parse_install_packages("pip install -e .").is_empty());
    assert!(parse_install_packages("npm install ./local-pkg").is_empty());
    assert!(parse_install_packages("pip install git+https://github.com/x/y").is_empty());
    // bare `npm install` (from package.json) names nothing
    assert!(parse_install_packages("npm install").is_empty());
}

#[test]
fn parse_install_stops_at_trailing_flags() {
    // `--features derive` must NOT be read as a package named "derive"
    assert_eq!(
        parse_install_packages("cargo add serde --features derive"),
        vec![(Ecosystem::Crates, "serde".into())]
    );
    // leading upgrade/quiet flags are skipped, the package is still found
    assert_eq!(
        parse_install_packages("pip install -U -q black"),
        vec![(Ecosystem::Pypi, "black".into())]
    );
}

#[test]
fn parse_install_handles_chained_commands() {
    let pkgs = parse_install_packages("cd /tmp && pip install flask && echo done");
    assert_eq!(pkgs, vec![(Ecosystem::Pypi, "flask".into())]);
}

#[test]
fn test_path_heuristics() {
    assert!(is_test_path("sdk/agent/src/runtime/tests.rs"));
    assert!(is_test_path("foo/bar_test.go"));
    assert!(is_test_path("src/app.test.ts"));
    assert!(is_test_path("tests/integration.rs"));
    assert!(is_test_path("pkg/conftest.py"));
    assert!(!is_test_path("src/lib.rs"));
    assert!(!is_test_path("src/contest_results.rs")); // not a test file
}

#[test]
fn the_reads_are_listed_only_when_there_are_some() {
    assert_eq!(render_reads(&[]), None);
    let r = render_reads(&["a.rs".into(), "b.rs".into()]).expect("a list");
    assert!(r.contains("Files you have read this turn"));
    assert!(r.contains("a.rs, b.rs"));
}
