//! Server configs: parsing, and the bearer token and headers a server is sent.

use super::*;

#[test]
fn parses_stdio_and_http_servers() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        fs:
          transport: stdio
          command: npx
          args:
            - -y
            - '@modelcontextprotocol/server-filesystem'
          env_from:
            TOKEN: MCP_TOKEN
        docs:
          transport: http
          url: https://mcp.example.test/mcp
          bearer_token_env: DOCS_MCP_TOKEN
",
    )
    .unwrap();
    let parsed = parse_server_configs(&cfg);
    assert_eq!(parsed.len(), 2);
    assert!(matches!(parsed["fs"], ServerConfig::Stdio { .. }));
    assert!(matches!(parsed["docs"], ServerConfig::Http { .. }));
}

/// A server in a log line or a failed assertion says its names, not the token,
/// header value or `env` value a person gave it.
#[test]
fn a_servers_debug_never_prints_a_token_a_header_value_or_an_env_value() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        gateway:
          transport: http
          url: http://127.0.0.1:7341
          bearer_token: tok-SECRET-1
          headers:
            X-Api-Key: hdr-SECRET-2
        local:
          transport: stdio
          command: serve
          env:
            API_KEY: env-SECRET-3
",
    )
    .unwrap();
    let parsed = parse_server_configs(&cfg);
    let shown = format!("{:?} {:#?}", parsed["gateway"], parsed["local"]);
    for secret in ["tok-SECRET-1", "hdr-SECRET-2", "env-SECRET-3"] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
    for kept in [
        "Http",
        "Stdio",
        "X-Api-Key",
        "API_KEY",
        "[redacted]",
        "serve",
    ] {
        assert!(shown.contains(kept), "{kept} missing from {shown}");
    }
}

#[test]
fn an_http_server_takes_a_bearer_token_value() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        gateway:
          transport: http
          url: http://127.0.0.1:7341
          bearer_token: coco_secret
",
    )
    .unwrap();
    let parsed = parse_server_configs(&cfg);
    assert!(matches!(
        &parsed["gateway"],
        ServerConfig::Http { bearer_token: Some(token), bearer_token_env: None, .. }
            if token == "coco_secret"
    ));
}

fn config_for(
    bearer_token: Option<&str>,
    bearer_token_env: Option<&str>,
    headers_from: &[(&str, &str)],
    env: &'static [(&'static str, &'static str)],
) -> Result<Option<String>, String> {
    let headers_from = headers_from
        .iter()
        .map(|(key, source)| ((*key).to_string(), (*source).to_string()))
        .collect();
    http_transport_config(
        "http://127.0.0.1:7341",
        bearer_token,
        bearer_token_env,
        &BTreeMap::new(),
        &headers_from,
        |name| {
            env.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_string())
        },
    )
    .map(|config| config.auth_header)
    .map_err(|error| error.to_string())
}

/// A header name the `http` crate refuses fails the connect with the same
/// sentence, written in the config or read from a variable.
#[test]
fn a_header_name_that_cannot_be_sent_is_named_from_either_map() {
    let refused = |headers: &[(&str, &str)], headers_from: &[(&str, &str)]| {
        let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect()
        };
        http_transport_config(
            "http://127.0.0.1:7341",
            None,
            None,
            &map(headers),
            &map(headers_from),
            |_| Some("value".to_string()),
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
    };
    let words = "invalid MCP HTTP header name `bad header`: invalid HTTP header name";
    assert_eq!(
        refused(&[("bad header", "value")], &[]),
        Err(words.to_string())
    );
    assert_eq!(
        refused(&[], &[("bad header", "VALUE")]),
        Err(words.to_string())
    );
}

#[test]
fn the_bearer_token_value_is_sent_as_the_authorization_header() {
    assert_eq!(
        config_for(Some("coco_secret"), None, &[], &[]),
        Ok(Some("coco_secret".to_string()))
    );
}

#[test]
fn the_bearer_token_value_wins_over_its_env_var() {
    assert_eq!(
        config_for(
            Some("from-config"),
            Some("TOKEN_VAR"),
            &[],
            &[("TOKEN_VAR", "from-env")]
        ),
        Ok(Some("from-config".to_string()))
    );
}

#[test]
fn an_empty_bearer_token_value_falls_back_to_its_env_var() {
    assert_eq!(
        config_for(
            Some(""),
            Some("TOKEN_VAR"),
            &[],
            &[("TOKEN_VAR", "from-env")]
        ),
        Ok(Some("from-env".to_string()))
    );
}

#[test]
fn the_bearer_token_env_var_is_read_when_there_is_no_value() {
    assert_eq!(
        config_for(None, Some("TOKEN_VAR"), &[], &[("TOKEN_VAR", "from-env")]),
        Ok(Some("from-env".to_string()))
    );
}

#[test]
fn no_token_sends_no_authorization_header() {
    assert_eq!(config_for(None, None, &[], &[]), Ok(None));
}

#[test]
fn an_unset_bearer_token_env_var_fails_the_connect_and_names_it() {
    assert_eq!(
        config_for(None, Some("TOKEN_VAR"), &[], &[]),
        Err("bearer token env `TOKEN_VAR` is not set".to_string())
    );
}

#[test]
fn an_unset_headers_from_env_var_fails_the_connect_and_names_it() {
    assert_eq!(
        config_for(None, None, &[("X-Api-Key", "KEY_VAR")], &[]),
        Err("header `X-Api-Key` env `KEY_VAR` is not set".to_string())
    );
    assert!(config_for(None, None, &[("X-Api-Key", "KEY_VAR")], &[("KEY_VAR", "k")]).is_ok());
}

/// A config saved before the editor refused them can hold a token where a
/// variable's name goes; the message about it never repeats it.
#[test]
fn a_token_where_a_variable_name_goes_is_never_repeated() {
    let token = "coco_Zk3-9f0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d";
    let said = config_for(None, Some(token), &[], &[]).unwrap_err();
    assert_eq!(
        said,
        "bearer token env is not an environment variable name; put the token in Bearer token"
    );
    assert!(!said.contains(token) && !said.contains("coco_"));

    let said = config_for(None, None, &[("X-Api-Key", token)], &[]).unwrap_err();
    assert_eq!(
        said,
        "header `X-Api-Key` env is not an environment variable name"
    );
    assert!(!said.contains(token));

    // A token-like name that is a valid variable name is a name, and said.
    assert_eq!(
        config_for(None, Some("coco_abc123"), &[], &[]).unwrap_err(),
        "bearer token env `coco_abc123` is not set"
    );
}

/// The unset variable reaches the server's status, in place of the bare
/// "Auth required" the server answers a request with no credentials.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unset_bearer_token_env_var_shows_in_the_servers_status() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        gateway:
          transport: http
          url: http://127.0.0.1:1
          bearer_token_env: LULU_TEST_MCP_TOKEN_THAT_IS_NEVER_SET
",
    )
    .unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    let statuses = capability.server_statuses();
    assert_eq!(
        statuses[0].status,
        "error: bearer token env `LULU_TEST_MCP_TOKEN_THAT_IS_NEVER_SET` is not set"
    );
    assert!(!statuses[0].connected);
}

/// What the server sees on the wire: the token goes out once, as
/// `Authorization: Bearer <token>`, with no second `Bearer` in front.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bearer_token_value_reaches_the_server_as_an_authorization_header() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(std::sync::Mutex::new(String::new()));
    let seen_by_server = Arc::clone(&seen);
    // The server says when the header arrives: the test waits for that, not
    // for discovery to give up on the 401, whose pace is the client's.
    let arrived = Arc::new(tokio::sync::Notify::new());
    let arrived_at_server = Arc::clone(&arrived);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut buf = vec![0u8; 8192];
            let read = stream.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..read]).to_lowercase();
            if request.contains("authorization:") {
                *seen_by_server.lock().unwrap() = request;
                arrived_at_server.notify_one();
            }
            let _ = stream
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await;
        }
    });
    let cfg: config::Config = serde_yaml::from_str(&format!(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        gateway:
          transport: http
          url: {url}
          bearer_token: coco_secret
"
    ))
    .unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    tokio::time::timeout(Duration::from_secs(30), arrived.notified())
        .await
        .expect("the server saw no Authorization header");
    let request = seen.lock().unwrap().clone();
    assert!(
        request.contains("authorization: bearer coco_secret\r\n"),
        "the request carried: {request}"
    );
}
