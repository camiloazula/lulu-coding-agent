//! Git for a plugin's address: the transports, a clone's limits, and the fetch
//! of one commit from a local repository.

use std::path::PathBuf;

use tempfile::TempDir;

use super::*;

/// `git` in `dir`, as a committer of its own, and what it printed.
fn run_git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A repository of two commits, `note` saying `old` then `new`: its folder and
/// the first commit.
fn two_commits() -> (TempDir, PathBuf, String) {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    run_git(&repo, &["init", "--quiet"]);
    let mut first = String::new();
    for text in ["old", "new"] {
        std::fs::write(repo.join("note"), text).unwrap();
        run_git(&repo, &["add", "note"]);
        run_git(&repo, &["commit", "--quiet", "-m", text]);
        if first.is_empty() {
            first = run_git(&repo, &["rev-parse", "HEAD"]);
        }
    }
    (tmp, repo, first)
}

#[test]
fn an_address_names_its_transport() {
    for (address, transport) in [
        ("https://github.com/a/b.git", Transport::Https),
        ("ssh://git@host/a/b", Transport::Ssh),
        ("git+ssh://host/a/b", Transport::Ssh),
        ("git@github.com:a/b.git", Transport::Ssh),
        ("host:a/b", Transport::Ssh),
        ("file:///tmp/repo", Transport::File),
        ("/tmp/repo", Transport::File),
        ("./repo", Transport::File),
        ("repo", Transport::File),
        ("dir/with:colon", Transport::File),
        (r"C:\repo", Transport::File),
        ("C:/repo", Transport::File),
        ("git://host/a", Transport::Git),
        ("http://host/a", Transport::Http),
        ("ext::sh -c true", Transport::Other),
        ("fd::7", Transport::Other),
        ("helper::https://host/a", Transport::Other),
        ("ftp://host/a", Transport::Other),
        ("HTTPS://host/a", Transport::Other),
    ] {
        assert_eq!(Transport::of(address), transport, "{address}");
    }
    for (transport, authenticated) in [
        (Transport::Https, true),
        (Transport::Ssh, true),
        (Transport::File, true),
        (Transport::Git, false),
        (Transport::Http, false),
        (Transport::Other, false),
    ] {
        assert_eq!(transport.authenticated(), authenticated, "{transport:?}");
    }
}

#[test]
fn a_shown_address_holds_no_password_or_token() {
    for (address, shown) in [
        ("https://me:ghp_secret@host/a/b.git", "https://host/a/b.git"),
        ("https://ghp_secret@host/a/b.git", "https://host/a/b.git"),
        ("http://me:p@ss@host:80/a", "http://host:80/a"),
        ("https://host/a@b", "https://host/a@b"),
        ("me:secret@host:a/b", "host:a/b"),
        ("git@host:a/b", "git@host:a/b"),
        ("/tmp/a@b", "/tmp/a@b"),
    ] {
        assert_eq!(without_credentials(address), shown, "{address}");
    }
}

#[test]
fn a_clone_says_which_commit_it_holds() {
    let (tmp, repo, first) = two_commits();
    let commit = clone_shallow(
        repo.to_str().unwrap(),
        None,
        &tmp.path().join("clone"),
        GitRules::typed("."),
    )
    .unwrap();
    assert_eq!(commit, run_git(&repo, &["rev-parse", "HEAD"]));
    assert_ne!(commit, first);
}

#[test]
fn a_commit_that_is_no_branchs_tip_is_fetched_with_its_files() {
    let (tmp, repo, first) = two_commits();
    let dest = tmp.path().join("fetched");
    fetch_commit(repo.to_str().unwrap(), &first, &dest, GitRules::typed(".")).unwrap();
    assert_eq!(std::fs::read_to_string(dest.join("note")).unwrap(), "old");
}

#[test]
fn a_commit_the_repository_does_not_have_is_not_fetched() {
    let (tmp, repo, _) = two_commits();
    let unknown = "0123456789012345678901234567890123456789";
    let error = fetch_commit(
        repo.to_str().unwrap(),
        unknown,
        &tmp.path().join("fetched"),
        GitRules::typed("."),
    )
    .unwrap_err();
    assert!(
        matches!(&error, SourceError::Fetch { commit, .. } if commit == unknown),
        "{error}"
    );
}

/// What arrives must be the commit asked for: an annotated tag's own id peels
/// to another object.
#[test]
fn what_is_checked_out_must_be_the_commit_asked_for() {
    let (tmp, repo, _) = two_commits();
    run_git(&repo, &["tag", "-a", "v1", "-m", "v1"]);
    let tag = run_git(&repo, &["rev-parse", "v1"]);
    let error = fetch_commit(
        repo.to_str().unwrap(),
        &tag,
        &tmp.path().join("fetched"),
        GitRules::typed("."),
    )
    .unwrap_err();
    assert!(matches!(error, SourceError::WrongCommit { .. }), "{error}");
    assert!(error.to_string().ends_with("so nothing was installed"));
}

#[test]
fn the_rules_for_a_listed_repository_refuse_a_local_one() {
    let (tmp, repo, first) = two_commits();
    let address = format!("file://{}", repo.display());
    for address in [address.as_str(), repo.to_str().unwrap()] {
        let cloned = clone_shallow(address, None, &tmp.path().join("a"), GitRules::LISTED);
        assert!(cloned.is_err(), "{address}");
        let fetched = fetch_commit(address, &first, &tmp.path().join("b"), GitRules::LISTED);
        assert!(fetched.is_err(), "{address}");
        let _ = std::fs::remove_dir_all(tmp.path().join("b"));
    }
}

/// A program that does not end within the limit is stopped, and said so.
#[cfg(unix)]
#[test]
fn a_run_past_its_limit_is_stopped() {
    let mut slow = Command::new("sleep");
    slow.arg("30");
    let started = Instant::now();
    assert!(output_within(slow, Duration::from_millis(200))
        .unwrap()
        .is_none());
    assert!(started.elapsed() < Duration::from_secs(30));
    let mut quick = Command::new("sh");
    quick.args(["-c", "echo printed; echo said >&2; exit 3"]);
    let done = output_within(quick, Duration::from_secs(30))
        .unwrap()
        .unwrap();
    assert_eq!(done.status.code(), Some(3));
    assert_eq!(done.stdout, b"printed\n");
    assert_eq!(done.stderr, b"said\n");
}

/// `ext::` runs a command and is no transport a plugin comes by; an address or
/// a tag that git would read as an option is refused before git starts.
#[test]
fn a_clone_takes_no_command_transport_and_no_option() {
    let dir = TempDir::new().unwrap();
    let marker = dir.path().join("ran");
    let address = format!("ext::sh -c touch% {}", marker.display());
    let error = clone_shallow(
        &address,
        None,
        &dir.path().join("clone"),
        GitRules::typed("."),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("not allowed"), "{error}");
    assert!(!marker.exists());
    for (url, tag) in [
        ("-uhack", None),
        ("https://x/y.git", Some("--upload-pack=x")),
    ] {
        let error = clone_shallow(url, tag, &dir.path().join("clone"), GitRules::typed("."))
            .unwrap_err()
            .to_string();
        assert!(error.contains("may not start with `-`"), "{error}");
    }
}

#[test]
fn a_typed_address_is_given_its_own_transport() {
    for (address, protocols) in [
        ("https://host.invalid/a.git", "https"),
        ("ssh://git@host.invalid/a.git", "ssh"),
        ("git@host.invalid:a.git", "ssh"),
        ("file:///tmp/repo", "file"),
        ("git://host.invalid/a.git", "git"),
        ("http://host.invalid/a.git", "http:https"),
        ("ftp://host.invalid/a.git", "https:ssh"),
    ] {
        assert_eq!(GitRules::typed(address).protocols, protocols, "{address}");
    }
}

#[test]
fn gits_words_hold_no_token() {
    for (said, url, shown) in [
        (
            "fatal: could not read Password for 'http://ghp_secret123@host': terminal prompts \
             disabled",
            "http://ghp_secret123@host/x.git",
            "fatal: could not read Password for 'http://host': terminal prompts disabled",
        ),
        (
            "fatal: unable to access 'https://me:pa%40ss@host/x.git/': refused (pa@ss)",
            "https://me:pa%40ss@host/x.git",
            "fatal: unable to access 'https://host/x.git/': refused (…)",
        ),
        (
            "remote: no user ghp_secret123 here",
            "https://ghp_secret123@host/x.git",
            "remote: no user … here",
        ),
        // Another address than the one asked for, as a redirect names.
        (
            "error: https://token@other.host/y said no",
            "https://host/x.git",
            "error: https://other.host/y said no",
        ),
    ] {
        assert_eq!(without_secrets(said, url), shown);
    }
}

/// The user's `GIT_DEFAULT_HASH` must not give the repository a pinned commit
/// is fetched into another object format. The variable is set for a second run
/// of this test, not for every test of this process.
#[test]
fn a_pinned_commit_is_fetched_whatever_format_git_makes_by_default() {
    const NAME: &str = "a_pinned_commit_is_fetched_whatever_format_git_makes_by_default";
    if std::env::var("GIT_DEFAULT_HASH").is_ok_and(|format| format == "sha256") {
        // The fixture's own repository must be SHA-1, as a pinned one is.
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        run_git(
            tmp.path(),
            &["init", "--quiet", "--object-format=sha1", "repo"],
        );
        std::fs::write(repo.join("note"), "x").unwrap();
        run_git(&repo, &["add", "note"]);
        run_git(&repo, &["commit", "--quiet", "-m", "x"]);
        let commit = run_git(&repo, &["rev-parse", "HEAD"]);
        let address = repo.to_str().unwrap();
        let dest = tmp.path().join("fetched");
        fetch_commit(address, &commit, &dest, GitRules::typed(".")).unwrap();
        return;
    }
    let (_, module) = module_path!().split_once("::").unwrap();
    let ran = Command::new(std::env::current_exe().unwrap())
        .args([&format!("{module}::{NAME}"), "--exact"])
        .env("GIT_DEFAULT_HASH", "sha256")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success() && said.contains("1 passed"), "{said}");
}
