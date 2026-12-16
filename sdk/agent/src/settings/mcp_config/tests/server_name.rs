//! How a server reads by name: a plugin's main server, a user's server of the
//! same name, and a server MCP has loaded.

use super::*;

const MAIN: &str = "lulu-exa/lulu-exa";

fn name_of_main(status: Option<&McpServerStatus>, cfg: &Config) -> String {
    server_name(MAIN, Some("lulu-exa"), status, cfg)
}

fn user_servers(entries: &[(&str, Value)]) -> Config {
    let mut cfg = Config::default();
    with_servers_mut(&mut cfg, |servers| {
        for (id, entry) in entries {
            servers.insert((*id).to_string(), entry.clone());
        }
    });
    cfg
}

/// A plugin's main server reads as the plugin's name, a user's server of that
/// name keeps it, and every other server reads as its id.
#[test]
fn a_server_reads_as_the_name_the_model_is_shown() {
    let cfg = Config::default();
    assert_eq!(name_of_main(None, &cfg), "lulu-exa");
    assert_eq!(
        server_name("lulu-exa/other", Some("lulu-exa"), None, &cfg),
        "lulu-exa/other"
    );
    assert_eq!(server_name("fs", None, None, &cfg), "fs");

    let cfg = user_servers(&[("lulu-exa", json!({"transport": "stdio", "command": "x"}))]);
    assert_eq!(
        name_of_main(None, &cfg),
        MAIN,
        "the user's server keeps the short name"
    );
    assert_eq!(server_name("lulu-exa", None, None, &cfg), "lulu-exa");
}

/// A server the capability does not run (a name it refuses, an entry it cannot
/// read) is listed but does not displace the plugin's main server, as it does
/// not for the model.
#[test]
fn a_server_the_capability_does_not_run_does_not_displace_a_plugins_main_server() {
    let stdio = json!({"transport": "stdio", "command": "x"});
    // Hand-written, with no `transport`: dropped by the capability.
    let cfg = user_servers(&[("lulu-exa", json!({"command": "x"}))]);
    assert_eq!(name_of_main(None, &cfg), "lulu-exa");
    // A secret that breaks a rule drops the entry too.
    let cfg = user_servers(&[(
        "lulu-exa",
        json!({"transport": "stdio", "command": "x",
            "secrets": [{"env": "lower", "label": "L"}]}),
    )]);
    assert_eq!(name_of_main(None, &cfg), "lulu-exa");
    // `a.b` as a user's name is refused (a `.`), though it makes the same part
    // of a tool's name as the plugin `a.b`.
    let cfg = user_servers(&[("a.b", stdio.clone())]);
    assert_eq!(server_name("a.b/a.b", Some("a.b"), None, &cfg), "a.b");
    // Refused spellings of `acme`.
    for refused in ["acme_", "_acme", "acme."] {
        let cfg = user_servers(&[(refused, stdio.clone())]);
        assert_eq!(
            server_name("acme/acme", Some("acme"), None, &cfg),
            "acme",
            "{refused}"
        );
    }
    // The same spelling it runs does displace it.
    let cfg = user_servers(&[("a_b", stdio)]);
    assert_eq!(server_name("a.b/a.b", Some("a.b"), None, &cfg), "a.b/a.b");
}

/// A loaded server says its own name, whatever the config says now: a person
/// who adds a server of the plugin's name sees the loaded name until MCP
/// reloads.
#[test]
fn a_loaded_server_keeps_the_name_it_was_given() {
    let status = |name: &str| McpServerStatus {
        id: MAIN.to_string(),
        name: name.to_string(),
        transport: STDIO,
        trusted: false,
        connected: true,
        implementation: None,
        status: "ready".to_string(),
        protocol_version: None,
        source: None,
        keys: Vec::new(),
        aliases: Vec::new(),
    };
    let cfg = user_servers(&[("lulu-exa", json!({"transport": "stdio", "command": "x"}))]);
    assert_eq!(name_of_main(Some(&status("lulu-exa")), &cfg), "lulu-exa");
    assert_eq!(name_of_main(None, &cfg), MAIN);
    let cfg = Config::default();
    assert_eq!(name_of_main(Some(&status(MAIN)), &cfg), MAIN);
}
