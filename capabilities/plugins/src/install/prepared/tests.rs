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
        over: Vec::new(),
    }
}

/// The warnings of a plugin git really fetched `over` these transports.
fn over(over: &[Transport]) -> Vec<String> {
    let provenance = Provenance {
        over: over.to_vec(),
        ..listed("https://example.com/r.git", PlanRelease::Pinned)
    };
    source_warnings("a", &provenance)
}

#[test]
fn an_address_that_checks_nothing_is_warned_of() {
    assert!(over(&[]).is_empty());
    assert!(over(&[Transport::Https, Transport::Ssh, Transport::File]).is_empty());
    // The plugin's repository, or the registry's though the plugin's is checked.
    assert_eq!(over(&[Transport::Http]), [UNCHECKED_HTTP]);
    assert_eq!(over(&[Transport::Https, Transport::Git]), [UNCHECKED_GIT]);
}

#[test]
fn a_release_nothing_holds_to_its_content_is_warned_of() {
    let https = "https://example.com/r.git";
    assert_eq!(
        source_warnings("a", &listed(https, PlanRelease::DefaultBranch)),
        ["the registry lists no release of a: this is its default branch as it is now"]
    );
    assert_eq!(
        source_warnings("a", &listed(https, PlanRelease::Tag("a/v0.2.0".to_owned()))),
        ["this registry pins no commits: whoever owns the repository can move the tag a/v0.2.0"]
    );
}
