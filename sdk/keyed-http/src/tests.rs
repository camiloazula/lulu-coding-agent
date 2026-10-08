use super::stays_with_the_host;

fn url(text: &str) -> reqwest::Url {
    reqwest::Url::parse(text).unwrap()
}

#[test]
fn a_redirect_stays_with_the_host_and_port_it_asked() {
    let asked = url("http://models.example.com/v1/models");
    assert!(stays_with_the_host(
        &asked,
        &url("http://MODELS.example.com/elsewhere?x=1")
    ));
    assert!(stays_with_the_host(
        &asked,
        &url("http://models.example.com:80/v1/models")
    ));
    // Up to https on the default ports is fine; the host is the same.
    assert!(stays_with_the_host(
        &asked,
        &url("https://models.example.com/v1/models")
    ));
    // Another host, a sibling name or a bare IP is another server.
    for other in [
        "http://evil.example.net/v1/models",
        "http://example.com/v1/models",
        "http://93.184.216.34/v1/models",
    ] {
        assert!(!stays_with_the_host(&asked, &url(other)), "{other}");
    }
    // The same host on another port is another service.
    for other in [
        "http://models.example.com:8080/v1/models",
        "https://models.example.com:8443/v1/models",
    ] {
        assert!(!stays_with_the_host(&asked, &url(other)), "{other}");
    }
    assert!(!stays_with_the_host(
        &url("https://models.example.com/v1/models"),
        &url("https://models.example.com:8443/v1/models")
    ));
    assert!(stays_with_the_host(
        &url("https://models.example.com:8443/a"),
        &url("https://models.example.com:8443/b")
    ));
    // A local server keeps working on its own port only.
    assert!(stays_with_the_host(
        &url("http://localhost:11434/v1/models"),
        &url("http://localhost:11434/v1/other")
    ));
    assert!(!stays_with_the_host(
        &url("http://localhost:11434/v1/models"),
        &url("http://localhost:9090/v1/models")
    ));
    // An upgrade is only from the default port to the default port.
    assert!(!stays_with_the_host(
        &url("http://models.example.com:8080/v1"),
        &url("https://models.example.com/v1")
    ));
    // Down to plain http is a downgrade, even on the same host.
    assert!(!stays_with_the_host(
        &url("https://models.example.com/v1/models"),
        &url("http://models.example.com/v1/models")
    ));
}
