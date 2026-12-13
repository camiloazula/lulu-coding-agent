#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use crate::feedback::render_reads;
use async_trait::async_trait;
use capabilities_core::{
    FinishHooks, RequestEdit, RequestHooks, ToolGates, ToolResultHooks, TurnHooks,
};
use serde_json::json;
use std::time::Duration;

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
    // a read so the turn "did work", then a DENIED write (the run loop's
    // `{"code":"error","error":...}` refusal) — must not satisfy wrote_anything()
    let mut rd = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut rd)
        .await;
    let mut denied = r#"{"code":"error","error":"denied: needs approval"}"#.to_string();
    cap.after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut denied)
        .await;
    // claims an edit, but the only write was denied → bounce
    assert!(matches!(
        cap.before_finish(&ctx, "I edited the file to fix it.")
            .await,
        OutputVerdict::Retry(_)
    ));
}

/// A temporary workspace holding the (existing) `files`, and a context rooted
/// in it: the test-file refusal only concerns a file that is there.
fn workspace_with(files: &[&str]) -> (tempfile::TempDir, CapabilityContext) {
    let dir = tempfile::tempdir().expect("workspace");
    for file in files {
        let path = dir.path().join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).unwrap();
        std::fs::write(path, "x\n").unwrap();
    }
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    (dir, ctx)
}

#[tokio::test]
async fn test_acl_only_blocks_after_a_failing_test() {
    let cap = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["src/foo_test.rs"]);
    cap.before_turn(&ctx).await.unwrap();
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
    let mut bash = r#"{"code":"ok","data":{"exit":1,"output":"FAILED"}}"#.to_string();
    cap.after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut bash)
        .await;
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut eargs).await,
        ToolGate::Deny { .. }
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

/// The package names `command` asks the registries about.
fn named(command: &str) -> Vec<String> {
    parse_install_packages(command)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

/// A redirect is no package: `2>&1` was read as a package named `2` eighteen
/// times in eight trials, each refused as "not found on `PyPI`".
#[test]
fn a_redirect_is_not_a_package() {
    assert_eq!(named("pip install numpy 2>&1 | tail -5"), ["numpy"]);
    assert_eq!(named("pip3 install -q a b 2>/dev/null"), ["a", "b"]);
    assert_eq!(named("python3 -m pip install x > /tmp/log 2>&1"), ["x"]);
    assert_eq!(named("uv pip install x && python y.py"), ["x"]);
    assert_eq!(named("npm install lodash 2>&1"), ["lodash"]);
    assert_eq!(
        named("cargo add serde --features derive 2>&1 | tail"),
        ["serde"]
    );
    for line in [
        "pip install numpy &> log.txt",
        "pip install numpy >log",
        "pip install numpy 2>>err.log",
        "pip install numpy >& out",
        "pip install numpy > out.txt 2>&1",
        "pip install numpy 2>&1 | tee install.log",
        "pip install numpy 2>&1-",
        "pip install numpy &",
        "pip install numpy; echo done",
        "pip install numpy || echo failed",
        "pip install numpy\necho done",
    ] {
        assert_eq!(named(line), ["numpy"], "{line}");
    }
    // A redirect before the packages is no package either.
    assert_eq!(named("pip install 2>&1 numpy"), ["numpy"]);
    assert_eq!(named("pip install > log numpy"), ["numpy"]);
    // A heredoc's delimiter and its body are no words.
    assert_eq!(
        named("pip install numpy <<EOF\n2\nflask\nEOF\nnpm i react"),
        ["numpy", "react"]
    );
    assert!(
        named("cat <<EOF > requirements.txt\nnumpy\nEOF\npip install -r requirements.txt")
            .is_empty()
    );
}

/// What is not a registry package name is never looked up.
#[test]
fn what_is_not_a_registry_name_is_not_a_package() {
    for line in [
        // flags and their values
        "pip install -r requirements.txt",
        "pip install --requirement requirements.txt",
        "pip install --index-url https://example.org/simple",
        "pip install --extra-index-url https://example.org/simple",
        "pip install -e .",
        "pip install --editable ./pkg",
        "pip install --target dir",
        "pip install --target=dir",
        "pip install -c constraints.txt",
        "pip install --no-cache-dir",
        // paths
        "pip install .",
        "pip install ./pkg",
        "pip install ../x",
        "pip install /abs/path/pkg",
        "pip install ~/pkg",
        "pip install sub/dir",
        "pip install pkg-1.0-py3-none-any.whl",
        "pip install pkg-1.0.tar.gz",
        "pip install pkg.zip",
        "npm install ./local-pkg",
        "npm install foo.tgz",
        // urls and version-control references
        "pip install git+https://github.com/x/y",
        "pip install git+ssh://git@github.com/x/y.git@main",
        "pip install https://example.org/x.whl",
        "pip install 'pkg @ https://example.org/pkg.zip'",
        "npm install github:user/repo",
        "npm install user/repo",
        // a number, an empty word, a marker
        "pip install 2",
        "pip install 3.11",
        "pip install ''",
        "pip install \"\"",
        "pip install ';python_version<\"3.9\"'",
        "pip install python_version",
        "pip install sys_platform=='win32'",
        // a variable or a glob stands for something the line does not say
        "pip install $PKG",
        "pip install pkg*",
        // not an install
        "pip list",
        "npm install",
        "echo pip install nothing-real >/dev/null; ls",
    ] {
        assert!(named(line).is_empty(), "{line}: {:?}", named(line));
    }
    // A requirement with a marker is its name.
    assert_eq!(
        named("pip install 'colorama; sys_platform == \"win32\"'"),
        ["colorama"]
    );
    // A version specifier or an extra is stripped to the name.
    assert_eq!(
        named("pip install 'requests==2.31' 'uvicorn[standard]>=0.20' 'a~=1' 'b<2' 'c!=3'"),
        ["requests", "uvicorn", "a", "b", "c"]
    );
    assert_eq!(
        named("npm i @scope/pkg@1.2 left-pad@latest"),
        ["@scope/pkg", "left-pad"]
    );
    assert!(named("npm i @scope").is_empty());
}

/// A line the tokenizer does not model is not read: the check never refuses a
/// command it could not read in full.
#[test]
fn an_unmodelled_line_names_no_package() {
    for line in [
        "pip install $(cat requirements.txt)",
        "pip install `cat requirements.txt`",
        "pip install \"$(echo flask)\"",
        "pip install flask $((1+1))",
        "pip install flask > >(tee log)",
        "f() { pip install flask; }",
        "pip install $'it\\'s'",
    ] {
        assert!(named(line).is_empty(), "{line}");
    }
}

/// A private index is not ours to check: a command that names one, in any
/// spelling and anywhere in it, has no name checked, nor does a line that
/// assigns an index variable.
#[test]
fn a_command_with_an_index_names_no_package() {
    for line in [
        "pip install --index-url https://example.org/simple numpy",
        "pip install --index-url=https://example.org/simple numpy",
        "pip install numpy --index-url https://example.org/simple",
        "pip install --extra-index-url https://example.org/simple numpy",
        "pip install --extra-index-url=https://example.org/simple numpy",
        "pip install -i https://example.org/simple numpy",
        "pip install numpy -i https://example.org/simple",
        "pip install --no-index numpy",
        "pip install --find-links ./wheels numpy",
        "pip install --find-links=./wheels numpy",
        "pip install -f ./wheels numpy",
        "pip --index-url https://example.org/simple install numpy",
        "uv pip install --index-url https://example.org/simple numpy",
        "uv add --index https://example.org/simple numpy",
        "uv add --index=https://example.org/simple numpy",
        "npm install --registry https://example.org lodash",
        "npm install --registry=https://example.org lodash",
        "cargo add --registry private serde",
        "cargo add --registry=private serde",
        "PIP_INDEX_URL=https://example.org/simple pip install numpy",
        "PIP_EXTRA_INDEX_URL=https://example.org/simple pip install numpy",
        "UV_INDEX_URL=https://example.org/simple uv pip install numpy",
        "npm_config_registry=https://example.org npm install lodash",
        "export PIP_INDEX_URL=https://example.org/simple; pip install numpy",
        "export PIP_INDEX_URL=https://example.org/simple\npip install numpy",
    ] {
        assert!(named(line).is_empty(), "{line}: {:?}", named(line));
    }
    // Another command of the line, with no index, is still read.
    assert_eq!(
        named("pip install --index-url https://x/simple a && npm i lodash"),
        ["lodash"]
    );
}

/// A flag is read only when it is known: a switch, a flag with its value as
/// the next word, or `--flag=value`. An unknown flag means no name of that
/// command is checked, since a value cannot be told from a package.
#[test]
fn a_command_with_an_unknown_flag_names_no_package() {
    for line in [
        "uv add --group dev x",
        "poetry add -G dev x",
        "poetry add --group dev x",
        "pip install --config-settings k=v -e .",
        "pip install --config-settings k=v numpy",
        "pip install --report r.json x",
        "pip install x --report r.json",
        "pip install --constraints=c.txt --some-new-flag numpy",
        "pip install -qU numpy",
        // A flag that is a switch in one tool and takes a value in another.
        "pip install -w dir numpy",
        "pip install -p numpy",
        "npm install -E lodash",
        "cargo add -p member serde",
        "pip install --",
    ] {
        assert!(named(line).is_empty(), "{line}: {:?}", named(line));
    }
    // The known ones keep their name, before or after it.
    for (line, names) in [
        ("pip install --upgrade numpy", vec!["numpy"]),
        ("pip install -U numpy", vec!["numpy"]),
        ("pip install -q numpy", vec!["numpy"]),
        ("pip install numpy --break-system-packages", vec!["numpy"]),
        ("pip install --user --no-cache-dir numpy", vec!["numpy"]),
        ("pip install numpy --upgrade scipy", vec!["numpy", "scipy"]),
        ("npm install --save-dev x", vec!["x"]),
        ("npm i -D @scope/name@1.2", vec!["@scope/name"]),
        ("npm install -g typescript", vec!["typescript"]),
        ("pnpm add -D vitest", vec!["vitest"]),
        ("yarn add --dev jest", vec!["jest"]),
        ("cargo add serde --features derive", vec!["serde"]),
        ("cargo add --features derive serde", vec!["serde"]),
        ("cargo add -F derive serde", vec!["serde"]),
        ("cargo add serde --features=derive", vec!["serde"]),
        (
            "cargo add --dev --offline pretty_assertions",
            vec!["pretty_assertions"],
        ),
        ("pip install --target dir numpy", vec!["numpy"]),
        ("pip install --target=dir numpy", vec!["numpy"]),
        ("pip install -r requirements.txt numpy", vec!["numpy"]),
        ("pip install --some-new=flag numpy", vec!["numpy"]),
    ] {
        assert_eq!(named(line), names, "{line}");
    }
}

/// A registry that says which packages exist and remembers what it was asked.
struct Registry {
    missing: Vec<String>,
    asked: Mutex<Vec<String>>,
}

impl Registry {
    fn new(missing: &[&str]) -> Arc<Self> {
        Arc::new(Self {
            missing: missing.iter().map(ToString::to_string).collect(),
            asked: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait]
impl PackageRegistry for Registry {
    async fn exists(&self, _ecosystem: Ecosystem, name: &str) -> Option<bool> {
        self.asked.lock().unwrap().push(name.to_string());
        Some(!self.missing.iter().any(|missing| missing == name))
    }
}

async fn install_gate(registry: &Arc<Registry>, command: &str) -> ToolGate {
    let cap = GroundingCapability::with_registry(registry.clone());
    let ctx = CapabilityContext::detached();
    let mut args = json!({ "command": command });
    cap.before_tool_egress(&ctx, "bash", false, &mut args).await
}

#[tokio::test]
async fn the_package_gate_asks_about_the_packages_and_nothing_else() {
    let registry = Registry::new(&[]);
    let gate = install_gate(&registry, "pip install numpy 2>&1 | tail -5").await;
    assert!(matches!(gate, ToolGate::Proceed));
    assert_eq!(registry.asked(), ["numpy"]);
    // Not an install: nobody is asked.
    let registry = Registry::new(&[]);
    install_gate(&registry, "ls 2>&1 | head").await;
    assert!(registry.asked().is_empty());
}

#[tokio::test]
async fn the_package_gate_refuses_a_name_the_registry_does_not_have() {
    let registry = Registry::new(&["numpyy"]);
    let ToolGate::Deny { reason, .. } =
        install_gate(&registry, "pip install numpyy 2>&1 | tail").await
    else {
        panic!("a package the registry does not have is refused");
    };
    assert_eq!(
        reason,
        "`numpyy` is not a package on PyPI: the registry has nothing by that name. Check the \
         spelling, or take it out of the command, then run the command again."
    );
    let registry = Registry::new(&["serdee"]);
    let ToolGate::Deny { reason, .. } = install_gate(&registry, "cargo add serdee").await else {
        panic!("refused");
    };
    assert!(reason.contains("not a package on crates.io"), "{reason}");
}

/// A refusal reaches the model as a tool result and is later cut to its first
/// 199 bytes, `denied: ` included (`error_essentials`): the instruction must
/// be in what is left, with a long path or a long name.
#[tokio::test]
async fn the_gate_refusals_keep_their_instruction_when_the_result_is_cut() {
    fn kept(reason: &str) -> String {
        let result = capabilities_core::error_envelope(&format!("denied: {reason}"));
        let essentials = capabilities_core::error_essentials(&result).expect("a failure");
        let value: Value = serde_json::from_str(&essentials).unwrap();
        value["summary"].as_str().unwrap().to_string()
    }

    // The package refusal, with a name as long as npm allows.
    let long_name = "a".repeat(214);
    let registry = Registry::new(&[long_name.as_str()]);
    let ToolGate::Deny { reason, .. } =
        install_gate(&registry, &format!("npm install {long_name}")).await
    else {
        panic!("refused");
    };
    let summary = kept(&reason);
    assert!(summary.starts_with("denied: `"), "{summary}");
    assert!(
        summary.contains("is not a package on npm: the registry has nothing by that name."),
        "{summary}"
    );
    assert!(
        summary.ends_with("then run the command again."),
        "the whole sentence is kept: {summary}"
    );
    assert!(!summary.contains(&long_name), "{summary}");

    // The test-file refusal, with a path of over 300 bytes and a command of
    // over 80 characters: the instruction comes first and is kept.
    let cap = GroundingCapability::new();
    let path = format!("tests/{}it.rs", "deeply/nested/".repeat(22));
    assert!(path.len() > 300);
    let (_dir, ctx) = workspace_with(&[path.as_str(), "tests/it.rs"]);
    let long_command = format!("cargo test --workspace {}", "--nocapture ".repeat(10));
    assert!(long_command.chars().count() > 80);
    let mut failed = r#"{"code":"ok","data":{"exit":1,"output":"FAILED"}}"#.to_string();
    cap.after_tool(
        &ctx,
        "bash",
        &json!({ "command": long_command }),
        &mut failed,
    )
    .await;
    let mut args = json!({ "path": path, "old_str": "a", "new_str": "b" });
    let ToolGate::Deny { reason, .. } = cap.before_tool(&ctx, "edit", false, &mut args).await
    else {
        panic!("a test file is refused after a failing test");
    };
    let summary = kept(&reason);
    assert!(
        summary.starts_with("denied: fix the code under test, not the test: `"),
        "{summary}"
    );
    // The first 199 bytes and the `…` that says it was cut.
    assert!(
        summary.len() <= 199 + '…'.len_utf8(),
        "{} bytes: {summary}",
        summary.len()
    );
    assert!(!summary.contains(&path), "{summary}");
    // A short path and command are shown whole, and the refusal says what to do
    // instead.
    cap.after_tool(
        &ctx,
        "bash",
        &json!({"command": "cargo test"}),
        &mut r#"{"code":"ok","data":{"exit":1,"output":"FAILED"}}"#.to_string(),
    )
    .await;
    let mut args = json!({ "path": "tests/it.rs", "old_str": "a", "new_str": "b" });
    let ToolGate::Deny { reason, .. } = cap.before_tool(&ctx, "edit", false, &mut args).await
    else {
        panic!("refused");
    };
    assert_eq!(
        reason,
        "fix the code under test, not the test: `tests/it.rs` is a test file and `cargo test` \
         is still failing. If the test itself is wrong, say so in your answer and leave the file \
         as it is."
    );
}

/// The package refusal fits the 199-byte cut whole with the longest registry
/// name: the name it shows is cut, the sentence is not.
#[tokio::test]
async fn the_package_refusal_fits_the_cut_whole_on_every_registry() {
    let name = "a".repeat(300);
    for (command, registry_name) in [
        (format!("pip install {name}"), "PyPI"),
        (format!("npm install {name}"), "npm"),
        (format!("cargo add {name}"), "crates.io"),
    ] {
        let registry = Registry::new(&[name.as_str()]);
        let ToolGate::Deny { reason, .. } = install_gate(&registry, &command).await else {
            panic!("refused: {command}");
        };
        assert!(reason.len() <= 199, "{} bytes: {reason}", reason.len());
        assert!(
            format!("denied: {reason}").len() <= 199,
            "{} bytes with the prefix: {reason}",
            reason.len()
        );
        assert!(reason.ends_with("then run the command again."), "{reason}");
        assert!(
            reason.contains(&format!("is not a package on {registry_name}:")),
            "{reason}"
        );
        assert!(!reason.contains(&name), "{reason}");
    }
}

/// A `bash` call that ran `command` and exited `exit`, heard by `cap`.
async fn bash_exited(cap: &GroundingCapability, command: &str, exit: i32) {
    let ctx = CapabilityContext::detached();
    let mut result = json!({"code": "ok", "data": {"exit": exit, "output": "out"}}).to_string();
    cap.after_tool(&ctx, "bash", &json!({ "command": command }), &mut result)
        .await;
}

async fn edit_gate(
    cap: &GroundingCapability,
    ctx: &CapabilityContext,
    tool: &str,
    path: &str,
) -> ToolGate {
    let mut args = json!({ "path": path, "old_str": "a", "new_str": "b", "content": "c" });
    cap.before_tool(ctx, tool, false, &mut args).await
}

/// The test-file refusal follows the failed check: it stays until a check of
/// that kind passes (a passing `cargo build` does not answer a failed `cargo
/// test`), and a new failure replaces it.
#[tokio::test]
async fn the_test_file_refusal_lifts_when_a_check_of_its_kind_passes() {
    let cap = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["tests/it.rs"]);
    cap.before_turn(&ctx).await.unwrap();
    let mut rd = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "tests/it.rs"}), &mut rd)
        .await;
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Proceed
    ));
    bash_exited(&cap, "cargo test", 101).await;
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    // Another kind of check passing does not lift it.
    bash_exited(&cap, "cargo build", 0).await;
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    // A check that never ran is no answer either.
    bash_exited(&cap, "just verify", 127).await;
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    // The kind that failed, passing, lifts it.
    bash_exited(&cap, "cargo test --workspace", 0).await;
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Proceed
    ));
    // A build or lint failure sets it too, whatever the command.
    bash_exited(&cap, "cargo clippy", 101).await;
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    // A new failure replaces the old one: only its kind lifts it.
    bash_exited(&cap, "cargo test", 101).await;
    bash_exited(&cap, "cargo clippy", 0).await;
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    bash_exited(&cap, "cargo test", 0).await;
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Proceed
    ));
}

/// A command that only mentions a runner and exits 1 (`grep -rn pytest src`)
/// is no failed check: the test file stays editable, and a real passing
/// `pytest` afterwards leaves a claim accepted.
#[tokio::test]
async fn a_failing_command_that_mentions_a_runner_does_not_hold_the_test_file() {
    for command in [
        "grep -rn pytest src",
        "cat Makefile.bak",
        "ls cargo test",
        "echo \"just a note\"",
    ] {
        let cap = GroundingCapability::new();
        let (_dir, ctx) = workspace_with(&["tests/it.rs"]);
        cap.before_turn(&ctx).await.unwrap();
        let mut rd = r#"{"code":"ok"}"#.to_string();
        cap.after_tool(&ctx, "read", &json!({"path": "tests/it.rs"}), &mut rd)
            .await;
        bash_exited(&cap, command, 1).await;
        assert!(
            matches!(
                edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
                ToolGate::Proceed
            ),
            "{command}"
        );
        bash_exited(&cap, "pytest", 0).await;
        assert!(matches!(
            cap.before_finish(&ctx, "All tests pass.").await,
            OutputVerdict::Accept
        ));
    }
    // A real failure does hold it, and the mention does not lift it.
    let cap = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["tests/it.rs"]);
    cap.before_turn(&ctx).await.unwrap();
    let mut rd = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "tests/it.rs"}), &mut rd)
        .await;
    bash_exited(&cap, "pytest -x", 1).await;
    bash_exited(&cap, "grep -rn pytest src", 0).await;
    bash_exited(&cap, "pip install pytest-mock", 0).await;
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
}

/// `cargo test` fails, the code is edited, and a passing `cargo build` is no
/// answer: the claim is bounced, naming `cargo test`, and an existing test file
/// is still refused, until `cargo test` itself passes.
#[tokio::test]
async fn a_passing_build_leaves_the_failed_test_standing() {
    let cap = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["tests/it.rs", "src/lib.rs"]);
    cap.before_turn(&ctx).await.unwrap();
    let mut rd = r#"{"code":"ok"}"#.to_string();
    for path in ["tests/it.rs", "src/lib.rs"] {
        cap.after_tool(&ctx, "read", &json!({ "path": path }), &mut rd)
            .await;
    }
    bash_exited(&cap, "cargo test", 101).await;
    cap.after_tool(
        &ctx,
        "edit",
        &json!({"path": "src/lib.rs"}),
        &mut r#"{"code":"ok"}"#.to_string(),
    )
    .await;
    bash_exited(&cap, "cargo build", 0).await;
    let OutputVerdict::Retry(text) = cap.before_finish(&ctx, "All tests pass.").await else {
        panic!("a build is not the test");
    };
    assert!(
        text.contains("`cargo test` failed and has not been run since"),
        "{text}"
    );
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    bash_exited(&cap, "cargo test", 0).await;
    assert!(matches!(
        cap.before_finish(&ctx, "All tests pass.").await,
        OutputVerdict::Accept
    ));
    assert!(matches!(
        edit_gate(&cap, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Proceed
    ));
}

/// A test file this turn created is the model's own: it may fix it after a
/// failing check. One that existed is still refused.
#[tokio::test]
async fn a_test_file_the_turn_created_is_never_refused() {
    let dir = tempfile::tempdir().expect("workspace");
    std::fs::write(dir.path().join("old_test.py"), "x\n").unwrap();
    let cap = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    cap.before_turn(&ctx).await.unwrap();
    let args = json!({ "path": "new_test.py", "content": "c" });
    // The gate sees no file; the write lands.
    assert!(matches!(
        cap.before_tool(&ctx, "write", false, &mut args.clone())
            .await,
        ToolGate::Proceed
    ));
    cap.after_tool(&ctx, "write", &args, &mut r#"{"code":"ok"}"#.to_string())
        .await;
    std::fs::write(dir.path().join("new_test.py"), "c\n").unwrap();
    // A write the gate let through that never landed creates nothing, and a
    // file that appeared since is not created by a later write.
    let other = json!({ "path": "other_test.py", "content": "c" });
    assert!(matches!(
        cap.before_tool(&ctx, "write", false, &mut other.clone())
            .await,
        ToolGate::Proceed
    ));
    std::fs::write(dir.path().join("other_test.py"), "made by bash\n").unwrap();
    bash_exited(&cap, "pytest", 1).await;
    for tool in ["edit", "write"] {
        let mut again =
            json!({ "path": "new_test.py", "old_str": "c", "new_str": "d", "content": "d" });
        assert!(
            matches!(
                cap.before_tool(&ctx, tool, false, &mut again).await,
                ToolGate::Proceed
            ),
            "{tool}"
        );
    }
    // A file that was there before is refused.
    let mut old = json!({ "path": "old_test.py", "old_str": "x", "new_str": "y" });
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut old).await,
        ToolGate::Deny { .. }
    ));
    let mut rewrite = other.clone();
    assert!(matches!(
        cap.before_tool(&ctx, "write", false, &mut rewrite).await,
        ToolGate::Deny { .. }
    ));
}

/// A `write` whose target does not exist creates a test, which cannot weaken
/// an existing one: it is never refused, even with the last check failing, and
/// the file it makes may be edited after. An existing test file still is not.
#[tokio::test]
async fn creating_a_new_test_file_is_never_refused() {
    let dir = tempfile::tempdir().expect("workspace");
    std::fs::create_dir(dir.path().join("tests")).unwrap();
    std::fs::write(dir.path().join("tests/old_test.rs"), "x\n").unwrap();
    let cap = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    cap.before_turn(&ctx).await.unwrap();
    bash_exited(&cap, "cargo test", 101).await;

    let args = json!({ "path": "tests/new_test.rs", "content": "c" });
    assert!(matches!(
        cap.before_tool(&ctx, "write", false, &mut args.clone())
            .await,
        ToolGate::Proceed
    ));
    cap.after_tool(&ctx, "write", &args, &mut r#"{"code":"ok"}"#.to_string())
        .await;
    std::fs::write(dir.path().join("tests/new_test.rs"), "c\n").unwrap();
    let mut edit = json!({ "path": "tests/new_test.rs", "old_str": "c", "new_str": "d" });
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut edit).await,
        ToolGate::Proceed
    ));
    // An existing test file is still refused, by edit and by write.
    for tool in ["edit", "write"] {
        let mut old = json!({
            "path": "tests/old_test.rs", "old_str": "x", "new_str": "y", "content": "y"
        });
        assert!(
            matches!(
                cap.before_tool(&ctx, tool, false, &mut old).await,
                ToolGate::Deny { .. }
            ),
            "{tool}"
        );
    }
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
    assert_eq!(r, "Files you read this turn, unchanged since: a.rs, b.rs");
}

/// One step of a turn the reads-line tests play: a tool call the capability
/// hears about (the files are not touched by it), or something that happens
/// to the workspace behind the capability's back, as a `bash` call would.
#[derive(Clone, Copy)]
enum Step<'a> {
    Call(&'a str, &'a str, &'a str),
    Disk(fn(&Path)),
}
use Step::{Call, Disk};

/// The tail as `before_request` adds it, after the given calls. The
/// workspace holds `a.rs` and `b.rs`.
async fn tail_after(steps: &[Step<'_>]) -> String {
    let dir = tempfile::tempdir().expect("temp workspace");
    for name in ["a.rs", "b.rs"] {
        std::fs::write(dir.path().join(name), "fn main() {}\n").expect("fixture");
    }
    let cap = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    cap.before_turn(&ctx).await.unwrap();
    for step in steps {
        match step {
            Call(tool, path, result) => {
                let mut result = (*result).to_string();
                cap.after_tool(&ctx, tool, &json!({ "path": path }), &mut result)
                    .await;
            }
            Disk(change) => change(dir.path()),
        }
    }
    let mut messages = vec![model::Message::user("go")];
    let (mut suffix, mut tool_defs) = (String::new(), Vec::new());
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tool_defs,
    };
    cap.before_request(&ctx, &mut edit).await;
    messages
        .iter()
        .map(model::Message::text_content)
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn the_reads_line_drops_a_file_the_model_changed_and_returns_it_on_a_read() {
    let ok = r#"{"code":"ok"}"#;
    let err = r#"{"code":"error"}"#;
    let tail = tail_after(&[Call("read", "a.rs", ok), Call("read", "b.rs", ok)]).await;
    assert!(
        tail.contains("Files you read this turn, unchanged since: a.rs, b.rs"),
        "{tail}"
    );
    let tail = tail_after(&[
        Call("read", "a.rs", ok),
        Call("read", "b.rs", ok),
        Call("edit", "a.rs", ok),
    ])
    .await;
    assert!(tail.contains("unchanged since: b.rs"), "{tail}");
    assert!(!tail.contains("a.rs"), "{tail}");
    let tail = tail_after(&[
        Call("read", "a.rs", ok),
        Call("edit", "a.rs", ok),
        Call("read", "a.rs", ok),
    ])
    .await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
    // A failed edit changed nothing.
    let tail = tail_after(&[Call("read", "a.rs", ok), Call("edit", "a.rs", err)]).await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
    // With nothing to list the line is not sent.
    let tail = tail_after(&[Call("read", "a.rs", ok), Call("write", "a.rs", ok)]).await;
    assert!(!tail.contains("unchanged since"), "{tail}");
    let tail = tail_after(&[Call("write", "new.rs", ok)]).await;
    assert!(!tail.contains("new.rs"), "{tail}");
}

/// Session 1ead766d: the list named `sandbox.rs` after a head and a tail of
/// it as if it had been read whole. A file read in part is listed with the
/// lines read; one read whole stays a bare name.
#[tokio::test]
async fn the_reads_line_names_the_lines_of_a_file_read_in_part() {
    let head_and_tail = r#"{"code":"truncated","summary":"FILE a.rs (showing 1-100, 1162-1211 of 1211 lines, 50129 bytes)","data":{"path":"a.rs","lines":1211,"excerpt_ranges":[[1,100],[1162,1211]]}}"#;
    let whole = r#"{"code":"ok","summary":"FILE b.rs (lines 1-1 of 1)","data":{"path":"b.rs","lines":1,"excerpt_ranges":[[1,1]]}}"#;
    let tail = tail_after(&[
        Call("read", "a.rs", head_and_tail),
        Call("read", "b.rs", whole),
    ])
    .await;
    assert!(
        tail.contains("unchanged since: a.rs (lines 1-100, 1162-1211 of 1211), b.rs"),
        "{tail}"
    );
    // A later read of the rest makes it whole, and bare again.
    let rest = r#"{"code":"ok","summary":"FILE a.rs (lines 101-1161 of 1211)","data":{"path":"a.rs","lines":1211,"excerpt_ranges":[[101,1161]]}}"#;
    let tail = tail_after(&[
        Call("read", "a.rs", head_and_tail),
        Call("read", "a.rs", rest),
    ])
    .await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
    assert!(!tail.contains("1211"), "{tail}");
    // One line.
    let one = r#"{"code":"ok","summary":"FILE a.rs (lines 7-7 of 90)","data":{"path":"a.rs","lines":90,"excerpt_ranges":[[7,7]]}}"#;
    let tail = tail_after(&[Call("read", "a.rs", one)]).await;
    assert!(
        tail.contains("unchanged since: a.rs (line 7 of 90)"),
        "{tail}"
    );
}

#[tokio::test]
async fn a_file_changed_behind_the_ledgers_back_leaves_the_reads_line() {
    let ok = r#"{"code":"ok"}"#;
    let reads = [Call("read", "a.rs", ok), Call("read", "b.rs", ok)];
    // Untouched files stay.
    let tail = tail_after(&reads).await;
    assert!(tail.contains("unchanged since: a.rs, b.rs"), "{tail}");
    // A rewrite through the shell (`echo … >> a.rs`) takes the file out.
    let tail = tail_after(&[
        reads[0],
        reads[1],
        Disk(|dir| {
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(dir.join("a.rs"))
                .unwrap();
            writeln!(file, "// added by sed").unwrap();
        }),
    ])
    .await;
    assert!(tail.contains("unchanged since: b.rs"), "{tail}");
    assert!(!tail.contains("a.rs"), "{tail}");
    // So does a rewrite of the same length, by its modification time.
    let tail = tail_after(&[
        reads[0],
        reads[1],
        Disk(|dir| {
            let path = dir.join("b.rs");
            let before = std::fs::metadata(&path).unwrap().modified().unwrap();
            std::fs::write(&path, "fn main() {}\n").unwrap();
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(before + Duration::from_secs(5)).unwrap();
        }),
    ])
    .await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
    assert!(!tail.contains("b.rs"), "{tail}");
    // A deleted file is not listed.
    let tail = tail_after(&[
        reads[0],
        reads[1],
        Disk(|dir| std::fs::remove_file(dir.join("a.rs")).unwrap()),
    ])
    .await;
    assert!(tail.contains("unchanged since: b.rs"), "{tail}");
    assert!(!tail.contains("a.rs"), "{tail}");
    // Read again after the change, it is listed again.
    let tail = tail_after(&[
        reads[0],
        Disk(|dir| std::fs::write(dir.join("a.rs"), "fn other() {}\n// longer\n").unwrap()),
        Call("read", "a.rs", ok),
    ])
    .await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
}

#[tokio::test]
async fn a_file_that_cannot_be_examined_is_never_listed() {
    let ok = r#"{"code":"ok"}"#;
    // Read, though the file is not there (a tool result for a path the
    // capability cannot see): there is no fingerprint to compare.
    let tail = tail_after(&[Call("read", "ghost.rs", ok)]).await;
    assert!(!tail.contains("ghost.rs"), "{tail}");
    // A symlink is never followed.
    let tail = tail_after(&[
        Disk(|dir| {
            #[cfg(unix)]
            std::os::unix::fs::symlink(dir.join("a.rs"), dir.join("link.rs")).unwrap();
            #[cfg(not(unix))]
            let _ = dir;
        }),
        Call("read", "link.rs", ok),
    ])
    .await;
    assert!(!tail.contains("link.rs"), "{tail}");
}

/// Each refusal of grounding's is lulu's own, not the user's: it is held with
/// its kind, so a frontend shows lulu's notice and not a failure. The model's
/// reason is the one the tests above pin.
#[tokio::test]
async fn every_refusal_of_grounding_is_held_with_its_kind() {
    let held_of = |gate: ToolGate| match gate {
        ToolGate::Deny { held, .. } => held,
        other => panic!("refused, not {other:?}"),
    };

    // An edit of a file there is and the model has not read.
    let cap = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["src/lib.rs"]);
    cap.before_turn(&ctx).await.unwrap();
    let mut args = json!({"path": "src/lib.rs", "old_str": "a", "new_str": "b"});
    assert_eq!(
        held_of(cap.before_tool(&ctx, "edit", false, &mut args).await),
        Some(Held::ReadFirst)
    );

    // An edit of a test file, read, while a test fails.
    let (_dir, ctx) = workspace_with(&["src/foo_test.rs"]);
    cap.before_turn(&ctx).await.unwrap();
    let mut read = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "src/foo_test.rs"}), &mut read)
        .await;
    let mut failed = r#"{"code":"ok","data":{"exit":1,"output":"FAILED"}}"#.to_string();
    cap.after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut failed)
        .await;
    let mut args = json!({"path": "src/foo_test.rs", "old_str": "a", "new_str": "b"});
    assert_eq!(
        held_of(cap.before_tool(&ctx, "edit", false, &mut args).await),
        Some(Held::TestWhileFailing)
    );

    // An install of a package the registry does not have.
    let registry = Registry::new(&["numpyy"]);
    assert_eq!(
        held_of(install_gate(&registry, "pip install numpyy").await),
        Some(Held::UnknownPackage)
    );
}
