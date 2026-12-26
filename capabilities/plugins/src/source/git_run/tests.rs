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

/// The rules for a repository on this machine.
fn local() -> GitRules {
    GitRules::of_transport(Transport::File)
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
        ("::x", Transport::Other),
        ("a+b.c-d::x", Transport::Other),
        ("https::ssh://host/a", Transport::Other),
        // Two colons that name no helper.
        ("http://[::1]/x.git", Transport::Http),
        ("ssh://[::1]/x.git", Transport::Ssh),
        ("file:///tmp/a::b", Transport::File),
        ("/tmp/a::b", Transport::File),
        ("./a::b", Transport::File),
        ("git@[::1]:a/b", Transport::Ssh),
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
        local(),
    )
    .unwrap();
    assert_eq!(commit, run_git(&repo, &["rev-parse", "HEAD"]));
    assert_ne!(commit, first);
}

#[test]
fn a_commit_that_is_no_branchs_tip_is_fetched_with_its_files() {
    let (tmp, repo, first) = two_commits();
    let dest = tmp.path().join("fetched");
    fetch_commit(repo.to_str().unwrap(), &first, &dest, local()).unwrap();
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
        local(),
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
        local(),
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
    let error = clone_shallow(&address, None, &dir.path().join("clone"), local())
        .unwrap_err()
        .to_string();
    assert!(error.contains("not allowed"), "{error}");
    assert!(!marker.exists());
    for (url, tag) in [
        ("-uhack", None),
        ("https://x/y.git", Some("--upload-pack=x")),
    ] {
        let error = clone_shallow(url, tag, &dir.path().join("clone"), local())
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
        let dir = TempDir::new().unwrap();
        let rules = GitRules::typed(address, &dir.path().join("clone"));
        assert_eq!(rules.protocols, protocols, "{address}");
        // Nothing is left where git was asked.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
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

#[cfg(unix)]
#[test]
fn a_folder_with_two_colons_in_its_name_is_cloned() {
    let (tmp, repo, _) = two_commits();
    let named = tmp.path().join("a::b");
    std::fs::rename(repo, &named).unwrap();
    let address = named.to_str().unwrap();
    let dest = tmp.path().join("clone");
    let rules = GitRules::typed(address, &dest);
    clone_shallow(address, None, &dest, rules).unwrap();
    assert_eq!(std::fs::read_to_string(dest.join("note")).unwrap(), "new");
}

/// A repository whose `HEAD` names a branch that is not there still has its
/// tags.
#[test]
fn a_tag_is_cloned_when_head_names_a_missing_branch() {
    let (tmp, repo, first) = two_commits();
    run_git(&repo, &["tag", "v1", &first]);
    run_git(&repo, &["symbolic-ref", "HEAD", "refs/heads/gone"]);
    let folder = repo.to_str().unwrap().replace('\\', "/");
    let url = format!("file:///{}", folder.trim_start_matches('/'));
    for (address, dest) in [(folder.as_str(), "path"), (url.as_str(), "url")] {
        let dest = tmp.path().join(dest);
        let commit = clone_tag(address, "v1", &dest, local()).unwrap();
        assert_eq!(commit, first, "{address}");
        assert_eq!(std::fs::read_to_string(dest.join("note")).unwrap(), "old");
    }
}

/// Where a test run again in a process of its own finds its fixture.
const CHILD_ROOT: &str = "LULU_TEST_CHILD_ROOT";

/// The fixture's folder, when this is the process made for one test.
fn child_root() -> Option<PathBuf> {
    std::env::var_os(CHILD_ROOT).map(PathBuf::from)
}

/// Run the test `name` of this module again, in a process of its own working
/// in `dir`, with the fixture in `root` and `environment`, which no other test
/// gets.
fn run_in_a_child(name: &str, root: &Path, dir: &Path, environment: &[(&str, String)]) {
    let (_, module) = module_path!().split_once("::").unwrap();
    let ran = Command::new(std::env::current_exe().unwrap())
        .args([&format!("{module}::{name}"), "--exact"])
        .current_dir(dir)
        .envs(environment.iter().map(|(name, value)| (name, value)))
        .env(CHILD_ROOT, root)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success() && said.contains("1 passed"), "{said}");
}

/// Git is asked how it rewrites an address as the fetch will read it: a
/// rewrite for the folder the fetch is made in counts, and nothing of the
/// repository lulu runs in does.
#[test]
fn an_address_is_read_as_the_fetch_reads_it_not_as_the_current_folder_does() {
    const NAME: &str = "an_address_is_read_as_the_fetch_reads_it_not_as_the_current_folder_does";
    if let Some(root) = child_root() {
        let repo = root.join("repo");
        for (address, dest) in [(repo.to_str().unwrap(), "plain"), ("staged:repo", "staged")] {
            let dest = root.join("staging").join(dest);
            let rules = GitRules::typed(address, &dest);
            assert_eq!(rules.over(), Some(Transport::File), "{address}");
            clone_shallow(address, None, &dest, rules).unwrap();
        }
        return;
    }
    let (tmp, repo, _) = two_commits();
    // git writes a path in its config with `/`, and matches `gitdir:` against
    // the folder's real name.
    let spelled = |path: &Path| path.display().to_string().replace('\\', "/");
    let base = dunce::canonicalize(tmp.path()).unwrap();
    let root = spelled(&base);
    let repo = spelled(&repo);
    let elsewhere = format!("[url \"git://127.0.0.1:9/x\"]\n\tinsteadOf = {repo}\n");
    let current = tmp.path().join("current");
    run_git(tmp.path(), &["init", "--quiet", "current"]);
    let mut own = std::fs::read_to_string(current.join(".git/config")).unwrap();
    own.push_str(&elsewhere);
    std::fs::write(current.join(".git/config"), own).unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let staged = format!("[url \"{repo}\"]\n\tinsteadOf = staged:repo\n");
    std::fs::write(home.join("staged"), staged).unwrap();
    std::fs::write(home.join("current"), elsewhere).unwrap();
    let global = format!(
        "[includeIf \"gitdir:{root}/staging/\"]\n\tpath = {root}/home/staged\n\
         [includeIf \"gitdir:{root}/current/\"]\n\tpath = {root}/home/current\n"
    );
    std::fs::write(home.join(".gitconfig"), global).unwrap();
    run_in_a_child(
        NAME,
        &base,
        &current,
        &[
            ("HOME", spelled(&home)),
            ("GIT_CONFIG_GLOBAL", spelled(&home.join(".gitconfig"))),
            ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
        ],
    );
}

/// A repository of one SHA-1 commit in `root`, whatever the environment says,
/// and the commit.
fn sha1_repository(root: &Path) -> (PathBuf, String) {
    let repo = root.join("repo");
    run_git(root, &["init", "--quiet", "--object-format=sha1", "repo"]);
    std::fs::write(repo.join("note"), "x").unwrap();
    run_git(&repo, &["add", "note"]);
    run_git(&repo, &["commit", "--quiet", "-m", "x"]);
    let commit = run_git(&repo, &["rev-parse", "HEAD"]);
    (repo, commit)
}

/// The user's `GIT_DEFAULT_HASH` or `init.defaultObjectFormat` must not give
/// the repository a pinned commit is fetched into another object format.
#[test]
fn a_pinned_commit_is_fetched_whatever_format_git_makes_by_default() {
    const NAME: &str = "a_pinned_commit_is_fetched_whatever_format_git_makes_by_default";
    if let Some(root) = child_root() {
        let (repo, commit) = sha1_repository(&root);
        let dest = root.join("fetched");
        fetch_commit(repo.to_str().unwrap(), &commit, &dest, local()).unwrap();
        return;
    }
    let tmp = TempDir::new().unwrap();
    run_in_a_child(
        NAME,
        tmp.path(),
        tmp.path(),
        &[
            ("GIT_DEFAULT_HASH", "sha256".to_owned()),
            ("GIT_CONFIG_COUNT", "1".to_owned()),
            ("GIT_CONFIG_KEY_0", "init.defaultObjectFormat".to_owned()),
            ("GIT_CONFIG_VALUE_0", "sha256".to_owned()),
        ],
    );
}

/// git older than 2.29 has no `init --object-format`, and a fetch by commit
/// does not ask for it: a `git` that refuses it stands for one.
#[cfg(unix)]
#[test]
fn a_pinned_commit_is_fetched_by_a_git_without_object_formats() {
    use std::os::unix::fs::PermissionsExt as _;

    const NAME: &str = "a_pinned_commit_is_fetched_by_a_git_without_object_formats";
    const OLD_GIT: &str = "#!/bin/sh\n\
         for arg in \"$@\"; do\n\
         case \"$arg\" in --object-format*) echo 'error: unknown option' >&2; exit 129;; esac\n\
         done\n\
         PATH=\"$LULU_TEST_PATH\" exec git \"$@\"\n";
    if let Some(root) = child_root() {
        let path = std::env::var("LULU_TEST_PATH").unwrap();
        let repo = root.join("repo");
        let commit = std::env::var("LULU_TEST_COMMIT").unwrap();
        // Written by this process, which starts nothing meanwhile: a file
        // another thread's child holds open for writing cannot be run.
        let shim = root.join("bin/git");
        std::fs::write(&shim, OLD_GIT).unwrap();
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!path.is_empty());
        let dest = root.join("fetched");
        fetch_commit(repo.to_str().unwrap(), &commit, &dest, local()).unwrap();
        return;
    }
    let tmp = TempDir::new().unwrap();
    let (_, commit) = sha1_repository(tmp.path());
    std::fs::create_dir(tmp.path().join("bin")).unwrap();
    let path = std::env::var("PATH").unwrap();
    run_in_a_child(
        NAME,
        tmp.path(),
        tmp.path(),
        &[
            ("PATH", format!("{}/bin:{path}", tmp.path().display())),
            ("LULU_TEST_PATH", path),
            ("LULU_TEST_COMMIT", commit),
        ],
    );
}
