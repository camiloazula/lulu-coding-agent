//! The egress proxy's tests: connect targets, refused addresses and header tokens.

use super::*;

fn paths() -> Paths {
    workspace_guard_paths(&[])
}

fn at(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

#[test]
fn a_connect_target_is_a_plain_host_and_a_port() {
    assert_eq!(
        split_authority("example.com:443"),
        Some(("example.com".to_owned(), 443))
    );
    assert_eq!(
        split_authority("[::1]:8080"),
        Some(("::1".to_owned(), 8080))
    );
    assert_eq!(
        split_authority("2852039166:443"),
        Some(("2852039166".to_owned(), 443))
    );
    for bad in [
        "example.com",
        "example.com:",
        "example.com:+443",
        "example.com:99999",
        ":443",
        "::1:443",
        "[::1]",
        "[::1]443",
        "[nope]:443",
        "[fe80::1%en0]:443",
        "example.com?x:443",
        "example.com#x:443",
        "user@example.com:443",
        "example.com/x:443",
        "exa mple.com:443",
        "ex%61mple.com:443",
    ] {
        assert_eq!(split_authority(bad), None, "{bad}");
    }
}

#[test]
fn loopback_is_known_by_its_spelling_and_never_looked_up() {
    let both = Some(vec![at("127.0.0.1:3000"), at("[::1]:3000")]);
    for name in ["localhost", "LOCALHOST", "localhost.", "app.localhost"] {
        assert_eq!(loopback_candidates(name, 3000), both, "{name}");
    }
    assert_eq!(
        loopback_candidates("127.0.0.1", 3000),
        Some(vec![at("127.0.0.1:3000")])
    );
    assert_eq!(
        loopback_candidates("::ffff:127.0.0.1", 3000),
        Some(vec![at("[::ffff:127.0.0.1]:3000")])
    );
    for other in [
        "localhost..",
        "localhostx",
        "notlocalhost",
        "localhost.example.com",
        "169.254.169.254",
        "::ffff:169.254.169.254",
        "0.0.0.0",
        "::",
        "2130706433",
    ] {
        assert_eq!(loopback_candidates(other, 3000), None, "{other}");
    }
}

#[tokio::test]
async fn every_spelling_of_a_refused_address_is_refused_without_a_lookup() {
    let own = at("127.0.0.1:1");
    for host in [
        // The metadata service, as decimal, hex, octal and short forms.
        "2852039166",
        "0xa9fea9fe",
        "0251.0376.0251.0376",
        "169.254.43518",
        "::ffff:169.254.169.254",
        "::ffff:a9fe:a9fe",
        "fd00:ec2::254",
        // This machine spelled in ways only some clients read as it.
        "0x7f000001",
        "2130706433",
        "0177.0.0.1",
        "0.0.0.0",
        "::",
        "localhost..",
        // Private and link-local, and local names.
        "10.1.2.3",
        "fe80::1",
        "printer.local",
        "metadata.google.internal",
        "metadata.google.internal.",
        "intranet",
    ] {
        let verdict = judged(host, 80, "http", own, &paths()).await;
        assert!(
            matches!(verdict, Err(Denied::Rule(_))),
            "{host}: {verdict:?}"
        );
    }
}

#[test]
fn a_public_name_that_resolves_to_this_machine_is_refused() {
    let refused = judge_resolved(
        "https",
        "rebind.example.com",
        443,
        &[at("93.184.216.34:443"), at("127.0.0.1:443")],
        &paths(),
    );
    let Err(Denied::Rule(why)) = refused else {
        panic!("{refused:?}");
    };
    assert!(why.starts_with("the name resolves to 127.0.0.1: "), "{why}");
    for private in ["169.254.169.254:443", "[::ffff:10.0.0.1]:443", "[::1]:443"] {
        assert!(
            judge_resolved("https", "x.example.com", 443, &[at(private)], &paths()).is_err(),
            "{private}"
        );
    }
    assert_eq!(
        judge_resolved("https", "x.example.com", 443, &[], &paths()),
        Err(Denied::Unresolved("the name does not resolve".to_owned()))
    );
    assert_eq!(
        judge_resolved(
            "https",
            "x.example.com",
            443,
            &[at("93.184.216.34:443"), at("[2606:2800:220:1::1]:443")],
            &paths()
        ),
        Ok(())
    );
}

#[tokio::test]
async fn the_proxy_will_not_tunnel_to_itself() {
    let own = at("127.0.0.1:4555");
    for host in ["127.0.0.1", "localhost", "::1", "::ffff:127.0.0.1"] {
        let verdict = judged(host, 4555, "https", own, &paths()).await;
        assert!(
            matches!(&verdict, Err(Denied::Rule(why)) if why.contains("egress proxy itself")),
            "{host}: {verdict:?}"
        );
    }
    assert!(judged("localhost", 4556, "https", own, &paths())
        .await
        .is_ok());
}

#[test]
fn tokens_are_what_methods_and_header_names_are_made_of() {
    for good in ["GET", "M-SEARCH", "X-Thing_1", "a!#$%&'*+-.^_`|~"] {
        assert!(is_token(good), "{good}");
    }
    for bad in ["", "GE T", "GET\n", "X:Y", "Ä", "(x)"] {
        assert!(!is_token(bad), "{bad}");
    }
}
