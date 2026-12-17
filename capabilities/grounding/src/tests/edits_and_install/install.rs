//! Install lines: the packages they name, and the package gate's refusals.

use super::*;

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

/// A refusal reaches the model as a tool result and is later cut, when over
/// 200 bytes, to its first 197 bytes and a `…`, `denied: ` included
/// (`error_essentials`): the instruction must be in what is left, with a long
/// path or a long name.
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
    let capability = GroundingCapability::new();
    let path = format!("tests/{}it.rs", "deeply/nested/".repeat(22));
    assert!(path.len() > 300);
    let (_dir, ctx) = workspace_with(&[path.as_str(), "tests/it.rs"]);
    let long_command = format!("cargo test --workspace {}", "--nocapture ".repeat(10));
    assert!(long_command.chars().count() > 80);
    let mut failed = r#"{"code":"ok","data":{"exit":1,"output":"FAILED"}}"#.to_string();
    capability
        .after_tool(
            &ctx,
            "bash",
            &json!({ "command": long_command }),
            &mut failed,
        )
        .await;
    let mut args = json!({ "path": path, "old_str": "a", "new_str": "b" });
    let ToolGate::Deny { reason, .. } =
        capability.before_tool(&ctx, "edit", false, &mut args).await
    else {
        panic!("a test file is refused after a failing test");
    };
    let summary = kept(&reason);
    assert!(
        summary.starts_with("denied: fix the code under test, not the test: `"),
        "{summary}"
    );
    // The first 197 bytes and the `…` that says it was cut.
    assert!(
        summary.len() <= capabilities_core::MAX_SUMMARY_BYTES,
        "{} bytes: {summary}",
        summary.len()
    );
    assert!(!summary.contains(&path), "{summary}");
    // A short path and command are shown whole, and the refusal says what to do
    // instead.
    capability
        .after_tool(
            &ctx,
            "bash",
            &json!({"command": "cargo test"}),
            &mut r#"{"code":"ok","data":{"exit":1,"output":"FAILED"}}"#.to_string(),
        )
        .await;
    let mut args = json!({ "path": "tests/it.rs", "old_str": "a", "new_str": "b" });
    let ToolGate::Deny { reason, .. } =
        capability.before_tool(&ctx, "edit", false, &mut args).await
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

/// The package refusal is at most 199 bytes with the longest registry name, so
/// the later cut never reaches it: the name it shows is cut, the sentence is
/// not.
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
