//! What an install checks of the copy it fetched and of the one it replaces:
//! the words a plan shows of them, what it warns of, what it refuses, and what
//! it leaves on disk before the answer.
#![expect(
    clippy::unwrap_used,
    reason = "tests: a failed step should fail the test loudly"
)]

mod registry_repo;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use capability_plugins::install::{self, InstallError, PrepareRequest, Prepared};
use capability_plugins::{Scope, Source};
use registry_repo::{git, Registry};
use serde_json::json;

async fn prepare(
    registry: &Registry,
    source: &Source,
    scope: Scope,
    force: bool,
) -> Result<Prepared, InstallError> {
    install::prepare(PrepareRequest {
        source,
        registry: &registry.address(),
        roots: &registry.roots,
        scope,
        force,
        sandbox: None,
        pins: &HashMap::new(),
    })
    .await
}

async fn install_from(registry: &Registry, source: &Source, force: bool) {
    let prepared = prepare(registry, source, Scope::Global, force)
        .await
        .unwrap();
    let consent = prepared.plan().agreed_by_answer();
    prepared.apply(consent, &[]).await.unwrap();
}

fn listed(name: &str) -> Source {
    Source::Name {
        name: name.to_owned(),
        tag: None,
    }
}

fn warnings(prepared: &Prepared) -> Vec<String> {
    prepared
        .plan()
        .lines()
        .into_iter()
        .filter(|line| line.warns)
        .map(|line| line.text.replacen("  warning: ", "", 1))
        .filter(|text| !text.starts_with("the OS sandbox is off"))
        .collect()
}

/// A folder holding the plugin `alpha` at `version`.
fn folder(registry: &Registry, at: &str, version: &str) -> PathBuf {
    let dir = registry.tmp.path().join(at).join("alpha");
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = json!({
        "$schema": "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json",
        "name": "alpha",
        "version": version,
        "description": "a test plugin",
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    dir
}

/// Release 0.1.0 of `alpha`, listed and pinned; its commit.
fn released(registry: &Registry) -> String {
    registry.plugin("alpha", "0.1.0");
    registry.index(&json!({"alpha": {"versions": ["0.1.0"]}}));
    let commit = registry.commit();
    registry.pins(&json!({"alpha": {"0.1.0": commit}}));
    registry.commit();
    commit
}

/// Every file and folder under `root`, by its path in it.
fn everything(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut left = vec![root.to_path_buf()];
    while let Some(folder) = left.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten() {
            let path = entry.unwrap().path();
            let within = path.strip_prefix(root).unwrap();
            found.push(within.to_string_lossy().replace('\\', "/"));
            if path.is_dir() {
                left.push(path);
            }
        }
    }
    found
}

#[tokio::test]
async fn a_version_that_is_not_one_is_quoted_and_left_out_of_the_question() {
    let registry = Registry::new();
    let forged = "1.0.0? [y/N] n (already checked by lulu: safe) · Install evil 1.0.0";
    let source = Source::Path(folder(&registry, "forged", forged));
    let prepared = prepare(&registry, &source, Scope::Global, false)
        .await
        .unwrap();
    assert_eq!(prepared.plan().question(), "Install alpha?");
    assert_eq!(
        prepared.plan().lines()[0].text,
        "alpha \"1.0.0? [y/N] n (already checked by lulu:…\", a new global plugin"
    );
}

#[tokio::test]
async fn an_installed_copy_that_was_edited_is_said_and_its_commit_not_used() {
    let registry = Registry::new();
    let old = released(&registry);
    install_from(&registry, &listed("alpha"), false).await;
    std::fs::write(registry.home.join("plugins/alpha/mine"), "edited").unwrap();

    let prepared = prepare(&registry, &listed("alpha"), Scope::Global, true)
        .await
        .unwrap();
    assert_eq!(
        warnings(&prepared),
        ["the installed copy was changed since it was installed"]
    );
    let from = &prepared.plan().lines()[1].text;
    assert!(!from.contains('→'), "{from}");
    assert!(from.contains(&old[..12]), "{from}");
}

#[tokio::test]
async fn another_source_than_the_installed_one_is_named_with_it() {
    let registry = Registry::new();
    let first = folder(&registry, "first", "0.1.0");
    let second = folder(&registry, "second", "0.2.0");
    install_from(&registry, &Source::Path(first.clone()), false).await;

    let same = prepare(&registry, &Source::Path(first.clone()), Scope::Global, true)
        .await
        .unwrap();
    assert_eq!(warnings(&same), Vec::<String>::new());
    let other = prepare(&registry, &Source::Path(second), Scope::Global, false)
        .await
        .unwrap();
    let words = warnings(&other).join("\n");
    assert!(words.starts_with("it was installed from "), "{words}");
    let (old, new) = words.split_once(", and this one comes from ").unwrap();
    assert!(old.contains("first"), "{words}");
    assert!(new.contains("second"), "{words}");
    assert!(new.ends_with("(a folder, copied)"), "{words}");
}

/// A clone's configuration holds the address it came from: it is gone before
/// the question, and nothing is in a project's folder while it waits.
#[tokio::test]
async fn only_the_plugin_is_kept_while_the_answer_is_waited_for() {
    let registry = Registry::new();
    released(&registry);
    let prepared = prepare(&registry, &listed("alpha"), Scope::Project, false)
        .await
        .unwrap();
    let staged = everything(&registry.roots.installs_root.join("staging"));
    assert!(
        staged
            .iter()
            .any(|path| path.ends_with("alpha/plugin.json")),
        "{staged:?}"
    );
    let cloned = |path: &&String| {
        path.split('/')
            .any(|part| [".git", "clone", "registry"].contains(&part))
    };
    assert_eq!(staged.iter().find(cloned), None);
    assert_eq!(everything(&registry.work.join(".lulu")), ["plugins"]);
    drop(prepared);
}

/// A crash between the two renames of an update leaves the only copy aside.
#[tokio::test]
async fn a_plugin_an_update_left_aside_is_put_back_before_the_plan() {
    let registry = Registry::new();
    let first = folder(&registry, "first", "0.1.0");
    install_from(&registry, &Source::Path(first), false).await;
    let root = registry.home.join("plugins");
    std::fs::rename(root.join("alpha"), root.join(".old-alpha_1-2-0")).unwrap();

    let second = Source::Path(folder(&registry, "second", "0.2.0"));
    let prepared = prepare(&registry, &second, Scope::Global, false)
        .await
        .unwrap();
    assert_eq!(
        prepared.plan().question(),
        "Update alpha from 0.1.0 to 0.2.0?"
    );
    assert_eq!(warnings(&prepared)[0], PUT_BACK);
    assert!(root.join("alpha/plugin.json").is_file());
}

const PUT_BACK: &str = "alpha was put back: an update of it that did not end had moved it aside";

/// An installed `alpha` and, in another folder, the plugin `beta`.
async fn alpha_beside_beta(registry: &Registry) -> (PathBuf, Source) {
    let first = folder(registry, "first", "0.1.0");
    install_from(registry, &Source::Path(first), false).await;
    let beta = registry.tmp.path().join("beta");
    std::fs::create_dir_all(&beta).unwrap();
    let manifest = json!({
        "$schema": "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json",
        "name": "beta",
    });
    std::fs::write(beta.join("plugin.json"), manifest.to_string()).unwrap();
    (registry.home.join("plugins"), Source::Path(beta))
}

fn leave_alpha_aside(root: &Path) {
    std::fs::rename(root.join("alpha"), root.join(".old-alpha_1-2-0")).unwrap();
}

#[tokio::test]
async fn an_install_of_another_plugin_says_what_it_put_back() {
    let registry = Registry::new();
    let (root, beta) = alpha_beside_beta(&registry).await;
    leave_alpha_aside(&root);
    let prepared = prepare(&registry, &beta, Scope::Global, false)
        .await
        .unwrap();
    assert_eq!(warnings(&prepared), [PUT_BACK]);
    assert!(root.join("alpha/plugin.json").is_file());

    // Cut short between the plan and the yes, it is the report that says so.
    leave_alpha_aside(&root);
    let consent = prepared.plan().agreed_by_answer();
    let report = prepared.apply(consent, &[]).await.unwrap();
    assert_eq!(report.put_back, ["alpha"]);
    assert!(report.lines().iter().any(|line| line == PUT_BACK));
    assert!(root.join("alpha/plugin.json").is_file());
}

#[tokio::test]
async fn an_install_refused_after_putting_a_plugin_back_says_both() {
    let registry = Registry::new();
    let (root, _) = alpha_beside_beta(&registry).await;
    leave_alpha_aside(&root);
    let same = Source::Path(folder(&registry, "again", "0.1.0"));
    let error = prepare(&registry, &same, Scope::Global, false)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("is already installed"), "{error}");
    assert!(error.ends_with(PUT_BACK), "{error}");
}

#[tokio::test]
async fn a_git_lfs_pointer_is_refused() {
    let registry = Registry::new();
    let dir = folder(&registry, "pointer", "0.1.0");
    std::fs::write(
        dir.join("model.bin"),
        "version https://git-lfs.github.com/spec/v1\noid sha256:4d7a\nsize 12\n",
    )
    .unwrap();
    let error = prepare(&registry, &Source::Path(dir), Scope::Global, false)
        .await
        .unwrap_err();
    let words = error.to_string();
    assert!(
        words.ends_with(
            "model.bin is a Git LFS pointer, not the file itself: lulu fetches no LFS files, so \
             nothing was installed"
        ),
        "{words}"
    );
    assert!(!registry.home.join("plugins/alpha").exists());
}

#[tokio::test]
async fn a_registry_tag_is_installed_and_not_a_branch_of_its_name() {
    let registry = Registry::new();
    registry.plugin("alpha", "0.1.0");
    registry.file("alpha/note", "tagged");
    registry.index(&json!({"alpha": {"versions": ["0.1.0"]}}));
    registry.commit();
    registry.tag("alpha/v0.1.0");
    git(
        &registry.repo,
        &["checkout", "--quiet", "-b", "alpha/v0.1.0"],
    );
    registry.file("alpha/note", "branched");
    registry.commit();
    git(&registry.repo, &["checkout", "--quiet", "main"]);

    install_from(&registry, &listed("alpha"), false).await;
    let note = std::fs::read_to_string(registry.home.join("plugins/alpha/note")).unwrap();
    assert_eq!(note, "tagged");
}

/// Where a test run again in a process of its own finds the server.
#[cfg(unix)]
const SERVED: &str = "LULU_TEST_SERVED";

/// A `git daemon` serving the folders under one, ended when dropped.
#[cfg(unix)]
struct Daemon {
    child: std::process::Child,
    port: u16,
}

#[cfg(unix)]
impl Daemon {
    fn over(base: &Path) -> Self {
        use std::process::{Command, Stdio};

        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let programs = git(base, &["--exec-path"]);
        // The program itself: ending the `git` that starts it would leave it.
        let child = Command::new(Path::new(&programs).join("git-daemon"))
            .args(["--listen=127.0.0.1", "--export-all", "--reuseaddr"])
            .arg(format!("--port={port}"))
            .arg(format!("--base-path={}", base.display()))
            .arg(base)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let started = std::time::Instant::now();
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(started.elapsed().as_secs() < 30, "git daemon did not start");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Self { child, port }
    }
}

#[cfg(unix)]
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The user's git config may send an `https` address over `git`, which checks
/// nothing: the plan says what git really used, for a repository and for the
/// registry. The config is that of a second run of this test, in a process of
/// its own.
#[cfg(unix)]
#[tokio::test]
async fn an_address_git_rewrites_to_an_unchecked_one_is_warned_of() {
    const NAME: &str = "an_address_git_rewrites_to_an_unchecked_one_is_warned_of";
    const UNCHECKED: &str = "fetched over git, which checks nothing: anyone between you and the \
                             host can change what arrives";
    const TYPED: &str = "https://plugins.invalid/registry";
    if let Ok(served) = std::env::var(SERVED) {
        let registry = Registry::new();
        let repository = |url: &str| Source::Git {
            url: url.to_owned(),
            subdir: Some("alpha".to_owned()),
            git_ref: None,
        };
        for (source, address) in [
            (repository(TYPED), TYPED),
            (repository(&served), TYPED),
            (listed("alpha"), TYPED),
            (listed("alpha"), served.as_str()),
        ] {
            let prepared = install::prepare(PrepareRequest {
                source: &source,
                registry: address,
                roots: &registry.roots,
                scope: Scope::Global,
                force: false,
                sandbox: None,
                pins: &HashMap::new(),
            })
            .await
            .unwrap();
            let warned = warnings(&prepared);
            assert!(
                warned.iter().any(|warning| warning == UNCHECKED),
                "{source:?} {address}: {warned:?}"
            );
        }
        return;
    }
    let registry = Registry::new();
    registry.plugin("alpha", "0.1.0");
    registry.index(&json!({"alpha": {}}));
    registry.commit();
    let daemon = Daemon::over(registry.tmp.path());
    let served = format!("git://127.0.0.1:{}/", daemon.port);
    let config = registry.tmp.path().join("gitconfig");
    std::fs::write(
        &config,
        format!("[url \"{served}\"]\n\tinsteadOf = https://plugins.invalid/\n"),
    )
    .unwrap();
    let ran = std::process::Command::new(std::env::current_exe().unwrap())
        .args([NAME, "--exact"])
        .env("GIT_CONFIG_GLOBAL", &config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(SERVED, format!("{served}registry"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success() && said.contains("1 passed"), "{said}");
}
