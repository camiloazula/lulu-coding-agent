//! `pins.json` read, and what a name resolves to with it and without it.

use tempfile::TempDir;

use super::*;

const OLD: &str = "1111111111111111111111111111111111111111";
const NEW: &str = "2222222222222222222222222222222222222222";

const INDEX: &str = r#"{
    "version": 1,
    "plugins": {
        "alpha": {"versions": ["0.2.0", "0.1.0"]},
        "beta": {"repository": "https://x/y.git", "subdir": "b", "versions": ["1.0.0"]},
        "gamma": {"repository": "git@x:z.git"}
    }
}"#;

fn commits() -> String {
    format!(
        r#"{{"version": 1, "commits": {{"alpha": {{"0.2.0": "{NEW}", "0.1.0": "{OLD}"}}}},
            "note": "a field a later registry adds"}}"#
    )
}

fn registry(index: &str, commits: Option<&str>, address: &str) -> FetchedRegistry {
    FetchedRegistry {
        index: Index::parse(index).unwrap(),
        commits: commits.map(|text| ReleaseCommits::parse(text).unwrap()),
        address: address.to_owned(),
        rules: GitRules::of_transport(Transport::of(address)),
    }
}

fn said(found: Result<ReleaseSource, RegistryError>) -> String {
    found.unwrap_err().to_string()
}

fn pinned(version: &str, commit: &str) -> Release {
    Release::Pinned {
        version: version.to_owned(),
        commit: commit.to_owned(),
    }
}

#[test]
fn a_name_resolves_to_the_commit_of_its_latest_or_named_release() {
    let registry = registry(INDEX, Some(&commits()), "https://reg/r.git");
    let latest = registry.release_of("alpha", None).unwrap();
    assert_eq!(
        latest,
        ReleaseSource {
            url: "https://reg/r.git".to_owned(),
            subdir: Some("alpha".to_owned()),
            release: pinned("0.2.0", NEW),
            rules: GitRules::of_transport(Transport::Https),
        }
    );
    for tag in ["0.1.0", "v0.1.0"] {
        let found = registry.release_of("alpha", Some(tag)).unwrap();
        assert_eq!(found.release, pinned("0.1.0", OLD), "{tag}");
    }
}

#[test]
fn a_registry_without_commits_installs_by_the_release_tag() {
    let registry = registry(INDEX, None, "https://reg/r.git");
    let found = registry.release_of("beta", None).unwrap();
    assert_eq!(found.url, "https://x/y.git");
    assert_eq!(found.subdir.as_deref(), Some("b"));
    assert_eq!(found.rules, GitRules::LISTED);
    assert_eq!(
        found.release,
        Release::Tagged {
            version: "1.0.0".to_owned(),
            tag: "beta/v1.0.0".to_owned(),
        }
    );
}

#[test]
fn a_plugin_with_no_release_is_its_default_branch() {
    for commits in [None, Some(commits())] {
        let registry = registry(INDEX, commits.as_deref(), "https://reg/r.git");
        let found = registry.release_of("gamma", None).unwrap();
        assert_eq!(found.release, Release::DefaultBranch);
        assert_eq!(found.subdir, None);
        assert_eq!(found.rules, GitRules::LISTED);
    }
}

#[test]
fn what_the_registry_does_not_list_or_pin_is_refused_by_name() {
    let registry = registry(INDEX, Some(&commits()), "https://me:secret@reg/r.git");
    assert_eq!(
        said(registry.release_of("nope", None)),
        "the registry lists no plugin named nope; `lulu plugin search` finds one"
    );
    assert_eq!(
        said(registry.release_of("beta", None)),
        "the registry lists beta 1.0.0 and pins.json has no commit for it, so it was not installed"
    );
    assert_eq!(
        said(registry.release_of("alpha", Some("9.9.9"))),
        "the registry lists no release 9.9.9 of alpha; for a tag it does not list, name the \
         repository: https://reg/r.git#alpha@9.9.9"
    );
    assert_eq!(
        said(registry.release_of("gamma", Some("1.0.0"))),
        "the registry lists no release 1.0.0 of gamma; for a tag it does not list, name the \
         repository: git@x:z.git#@1.0.0"
    );
}

#[test]
fn a_repository_a_registry_names_comes_over_an_authenticated_transport() {
    let listing =
        |url: &str| format!(r#"{{"version": 1, "plugins": {{"a": {{"repository": "{url}"}}}}}}"#);
    let resolve =
        |url: &str, address: &str| registry(&listing(url), None, address).release_of("a", None);
    let remote = "https://reg/r.git";
    for (url, transport) in [
        ("git://x/y.git", "git"),
        ("http://x/y.git", "http"),
        ("ext::sh", "an unknown transport"),
    ] {
        assert_eq!(
            said(resolve(url, remote)),
            format!(
                "index.json gives a the repository {url}, which is fetched over {transport}: a \
                 registry's plugin comes over https or ssh"
            )
        );
    }
    let folder = TempDir::new().unwrap();
    let absolute = folder.path().display().to_string().replace('\\', "/");
    for url in ["file:///tmp/x", absolute.as_str()] {
        assert_eq!(
            said(resolve(url, remote)),
            format!(
                "index.json gives a the local repository {url}, and the registry is not local: \
                 nothing was fetched"
            )
        );
        assert_eq!(
            resolve(url, "/tmp/registry").unwrap().rules,
            GitRules::LISTED_LOCAL
        );
    }
    // A relative folder would be read from wherever lulu happens to run.
    assert!(said(resolve("some/folder", "/tmp/registry")).contains("fetched over file"));
    assert_eq!(
        resolve("git@x:y.git", "/tmp/registry").unwrap().rules,
        GitRules::LISTED
    );
}

#[test]
fn a_bad_pins_file_is_refused_with_its_reason() {
    for (text, says) in [
        ("not json", "pins.json is not a list of release commits: "),
        (
            r#"{"commits": {}}"#,
            "pins.json is not a list of release commits: ",
        ),
        (
            r#"{"version": 1}"#,
            "pins.json is not a list of release commits: ",
        ),
        (
            r#"{"version": 1, "commits": {"a": "x"}}"#,
            "pins.json is not a list of release commits: ",
        ),
        (
            r#"{"version": 2, "commits": []}"#,
            "pins.json is version 2, and this lulu reads version 1",
        ),
        (
            r#"{"version": 1, "commits": {"a": {"1.0.0": "98b9d7a3c991"}}}"#,
            "pins.json gives a 1.0.0 the commit \"98b9d7a3c991\", which is not a full \
             40-character commit",
        ),
        (
            r#"{"version": 1, "commits": {"a": {"1.0.0": "main"}}}"#,
            "which is not a full 40-character commit",
        ),
    ] {
        let error = ReleaseCommits::parse(text).unwrap_err().to_string();
        assert!(error.contains(says), "{text}: {error}");
    }
}

#[test]
fn only_an_absent_pins_file_means_no_commits() {
    let checkout = TempDir::new().unwrap();
    assert_eq!(read_commits(checkout.path()).unwrap(), None);
    let file = checkout.path().join(COMMITS_FILE);
    std::fs::write(&file, commits()).unwrap();
    let read = read_commits(checkout.path()).unwrap().unwrap();
    assert_eq!(read.of("alpha", "0.1.0"), Some(OLD));
    assert_eq!(read.of("alpha", "9.9.9"), None);

    let large = vec![b' '; usize::try_from(MAX_COMMITS_BYTES).unwrap() + 1];
    std::fs::write(&file, large).unwrap();
    assert!(matches!(
        read_commits(checkout.path()),
        Err(RegistryError::CommitsTooLarge)
    ));
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(matches!(
        read_commits(checkout.path()),
        Err(RegistryError::CommitsUnreadable { .. })
    ));
}

#[cfg(unix)]
#[test]
fn a_linked_pins_file_is_an_error_even_when_it_leads_nowhere() {
    let checkout = TempDir::new().unwrap();
    let elsewhere = checkout.path().join("elsewhere.json");
    std::fs::write(&elsewhere, commits()).unwrap();
    let file = checkout.path().join(COMMITS_FILE);
    for target in [elsewhere, checkout.path().join("missing")] {
        std::os::unix::fs::symlink(&target, &file).unwrap();
        assert!(matches!(
            read_commits(checkout.path()),
            Err(RegistryError::CommitsUnreadable { .. })
        ));
        std::fs::remove_file(&file).unwrap();
    }
}
