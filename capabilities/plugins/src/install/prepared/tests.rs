//! What a plan warns of where a plugin comes from: the addresses that check
//! nothing and the releases nothing holds to their content.

use super::*;

const UNCHECKED_HTTP: &str = "fetched over http, which checks nothing: anyone between you and the \
                              host can change what arrives";
const UNCHECKED_GIT: &str = "fetched over git, which checks nothing: anyone between you and the \
                             host can change what arrives";

fn listed(url: &str, release: PlanRelease) -> Provenance {
    Provenance {
        origin: Origin::Registry {
            registry: "unused".to_owned(),
            name: "a".to_owned(),
        },
        url: Some(url.to_owned()),
        subdir: None,
        requested: None,
        commit: None,
        release,
    }
}

fn typed(url: &str) -> Provenance {
    Provenance {
        origin: Origin::Repository,
        ..listed(url, PlanRelease::DefaultBranch)
    }
}

#[test]
fn an_address_that_checks_nothing_is_warned_of() {
    let https = "https://example.com/r.git";
    let warnings =
        |registry: &str, provenance: &Provenance| source_warnings(registry, "a", provenance);
    assert!(warnings(https, &listed(https, PlanRelease::Pinned)).is_empty());
    // The registry's own address, though the plugin's is checked.
    assert_eq!(
        warnings("http://example.com/r", &listed(https, PlanRelease::Pinned)),
        [UNCHECKED_HTTP]
    );
    // One the person typed; the registry is not read for it.
    assert_eq!(
        warnings("http://example.com/r", &typed("git://example.com/a")),
        [UNCHECKED_GIT]
    );
    assert!(warnings("git://example.com/r", &typed(https)).is_empty());
}

#[test]
fn a_release_nothing_holds_to_its_content_is_warned_of() {
    let https = "https://example.com/r.git";
    assert_eq!(
        source_warnings(https, "a", &listed(https, PlanRelease::DefaultBranch)),
        ["the registry lists no release of a: this is its default branch as it is now"]
    );
    assert_eq!(
        source_warnings(
            https,
            "a",
            &listed(https, PlanRelease::Tag("a/v0.2.0".to_owned()))
        ),
        ["this registry pins no commits: whoever owns the repository can move the tag a/v0.2.0"]
    );
}
